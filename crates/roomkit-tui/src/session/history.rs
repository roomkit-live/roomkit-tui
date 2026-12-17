//! History: the snapshot, streamed text and items. Run boundaries are in
//! `runs`.

use roomkit_tui_protocol::{
    ActorId, ConversationId, Item, Message, MessageId, RowPosition, RunId, Snapshot,
};

use super::bounds::{bound_in_place, bound_item, bound_labels, bounded, trim_items};
use super::history_order::{insert, place_reasoning, replace};
use super::measures::ContextGauge;
use super::steering::{Handed, remember};
use super::unread::{is_output_of, place};
use super::{ObservedRun, Session};

/// A draft can outlive its row in a bounded view.
#[derive(Debug)]
pub(super) struct StreamingDraft {
    message: MessageId,
    actor: ActorId,
    run: RunId,
    position: Option<RowPosition>,
}

/// Blank so far, as what a model streams before a tool call, a draft takes no
/// room on screen: its text starts where the turn's output ends, below what
/// came since, and a finished answer takes its draft's place.
fn blank_draft_to_the_end(
    items: &mut Vec<Item>,
    handed: Option<&Handed>,
    message: &MessageId,
    actor: &ActorId,
) {
    let blank = items.iter().rposition(|item| {
        matches!(item, Item::Message(m) if m.position.is_none() && m.id == *message && m.actor == *actor && m.text.trim().is_empty())
    });
    if let Some(at) = blank {
        let draft = items.remove(at);
        items.insert(place(handed, items), draft);
    }
}

impl Session {
    /// Add one explicitly requested page without resetting the active run,
    /// drafts or permissions. Reject obsolete replies and non-advancing cursors.
    /// Only this snapshot gets the extra space, in addition to the live limit.
    pub fn prepend_history(
        &mut self,
        room: &ConversationId,
        before: u64,
        mut page: crate::TimelinePage,
    ) -> bool {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return false;
        };
        if snapshot.conversation != *room
            || snapshot.history_before != Some(before)
            || page.before.is_some_and(|next| next >= before)
        {
            return false;
        }
        page.items.retain(|item| !matches!(item, Item::Unknown));
        for item in &mut page.items {
            bound_item(item, self.limits.text_bytes.get());
        }
        // A start in this page can have a completion in the live view. Keep
        // the completion's content in the slot where the call actually began.
        let old = snapshot.items.len();
        let prefix = page.items.len();
        for mut item in snapshot.items.drain(..) {
            if let Some(start) = page.items[..prefix]
                .iter_mut()
                .find(|start| start.same_identity(&item))
            {
                item.preserve_call_position(start);
                *start = item;
            } else {
                page.items.push(item);
            }
        }
        self.requested_items += page.items.len().saturating_sub(old);
        snapshot.items = page.items;
        snapshot.history_before = page.before;
        true
    }

    /// Whether this message in the current snapshot is still receiving text from a live run.
    pub fn is_message_streaming(&self, message: &Message) -> bool {
        self.drafts.iter().any(|draft| {
            draft.message == message.id && draft.actor == message.actor && self.is_live(&draft.run)
        })
    }

    pub(super) fn on_snapshot(&mut self, mut snapshot: Snapshot) {
        if let Err(error) = snapshot.validate() {
            self.report_error(error.to_string());
            return;
        }
        if self
            .snapshot
            .as_ref()
            .is_some_and(|old| old.conversation != snapshot.conversation)
        {
            self.live_runs.clear();
            self.images.clear();
            self.forget_steering();
            self.keep_draft();
            self.draft_epoch = self.draft_epoch.wrapping_add(1);
        }
        bound_labels(&mut snapshot);
        snapshot.items.retain(|item| !matches!(item, Item::Unknown));
        for item in &mut snapshot.items {
            bound_item(item, self.limits.text_bytes.get());
        }
        self.requested_items = 0;
        trim_items(&mut snapshot, self.limits.items.get());
        self.restore_input_history(&snapshot);
        let preserve_timing = self.is_current(&snapshot.conversation)
            && self.observed_run.as_ref().is_some_and(|run| {
                snapshot.active_run.as_ref() == Some(&run.id) && run.outcome.is_none()
            });
        if !preserve_timing {
            self.observed_run = snapshot.active_run.clone().map(|id| ObservedRun {
                id,
                started_at: None,
                outcome: None,
                duration: None,
            });
        }
        self.last_run = snapshot.active_run.clone();
        self.restore_runs(snapshot.active_run.as_ref());
        self.forget_unread_of_ended_turn();
        self.snapshot = Some(snapshot);
        self.reset_view_state();
        self.refresh_menu();
    }

    /// A replacement snapshot invalidates every transient projection of the
    /// previous one; the draft and the selected conversation's recall are kept.
    fn reset_view_state(&mut self) {
        self.operation = None;
        self.forget_thoughts();
        self.gauge = ContextGauge::default();
        self.drafts.clear();
        self.permission_scroll = 0;
        self.permission_choice = 0;
        self.deciding.clear();
        self.interrupting = None;
        self.pending.clear();
        self.action_choices = None;
        self.forget_waited_send();
        self.scroll = 0;
        self.approval_drawn = None;
        // The host tells the questions still asked again after a snapshot.
        self.questions.clear();
        self.question_drawn = None;
        self.expanded_tools.clear();
        self.focused_tool = None;
        self.picker = None;
        self.form = None;
        self.application_info = None;
        self.background = None;
        self.exit_warning = None;
        self.sidebar = None;
        self.panel = None;
        self.notice.clear();
        self.error.clear();
        self.quit_until = None;
    }

    pub(super) fn on_text_delta(
        &mut self,
        conversation: &ConversationId,
        message: MessageId,
        actor: ActorId,
        run: &RunId,
        text: &str,
        position: Option<RowPosition>,
    ) {
        if !self.is_current(conversation)
            || (self.last_run.as_ref() != Some(run) && !self.is_live(run))
        {
            return;
        }
        self.text_comes(run);
        let position = self.streams(run, &actor, &message, position);
        let thought = position.and_then(|_| self.open_thought(run));
        self.update_text(run, &message, actor, text, position);
        if let Some(snapshot) = &mut self.snapshot {
            if let Some(thought) = thought {
                place_reasoning(&mut snapshot.items, &thought, &message);
            }
            if trim_items(
                snapshot,
                self.limits.items.get().saturating_add(self.requested_items),
            ) {
                self.forget_missing_tools();
            }
        }
    }

    fn update_text(
        &mut self,
        run: &RunId,
        message: &MessageId,
        actor: ActorId,
        text: &str,
        position: Option<RowPosition>,
    ) {
        let limit = self.limits.text_bytes.get();
        let Some(snapshot) = &mut self.snapshot else {
            return;
        };
        let handed = self.handed.as_ref().filter(|handed| handed.run == *run);
        blank_draft_to_the_end(&mut snapshot.items, handed, message, &actor);
        // The streamed message is almost always the newest item.
        if let Some(at) = snapshot.items.iter().rposition(
            |item| matches!(item, Item::Message(m) if m.id == *message && m.actor == actor),
        ) && let Item::Message(existing) = &mut snapshot.items[at]
        {
            if existing.text.len() < limit {
                existing.text.push_str(text);
                bound_in_place(&mut existing.text, limit);
            }
            if position.is_some() && position != existing.position {
                existing.position = position;
                let item = snapshot.items.remove(at);
                insert(&mut snapshot.items, item, handed);
            }
            return;
        }
        let mut draft = Message::new(message.clone(), actor, bounded(text, limit));
        draft.position = position;
        insert(&mut snapshot.items, Item::Message(draft), handed);
    }

    /// `run` streams `draft`, until the draft is finalized.
    fn streams(
        &mut self,
        run: &RunId,
        actor: &ActorId,
        message: &MessageId,
        position: Option<RowPosition>,
    ) -> Option<RowPosition> {
        if let Some(draft) = self
            .drafts
            .iter_mut()
            .find(|draft| draft.message == *message && draft.actor == *actor)
        {
            if draft.run == *run {
                draft.position = position.or(draft.position);
            } else {
                draft.run.clone_from(run);
                draft.position = position;
            }
            return draft.position;
        }
        remember(
            &mut self.drafts,
            StreamingDraft {
                message: message.clone(),
                actor: actor.clone(),
                run: run.clone(),
                position,
            },
        );
        position
    }

    /// The run that streamed `draft`, now finalized.
    fn finalizes(&mut self, actor: &ActorId, draft: &MessageId) -> Option<RunId> {
        let at = self
            .drafts
            .iter()
            .position(|entry| entry.message == *draft && entry.actor == *actor)?;
        Some(self.drafts.remove(at).run)
    }

    pub(super) fn on_message_finalized(
        &mut self,
        conversation: &ConversationId,
        draft: &MessageId,
        message: Message,
    ) {
        if !self.is_current(conversation) {
            return;
        }
        let run = self.finalizes(&message.actor, draft);
        self.answer_ended(run.as_ref());
        let limit = self.limits.text_bytes.get();
        let mut item = Item::Message(message);
        if let Some(snapshot) = &mut self.snapshot {
            let is_draft = |old: &Item| {
                matches!((old, &item), (Item::Message(o), Item::Message(m))
                    if o.id == *draft && o.actor == m.actor)
            };
            let at = snapshot.items.iter().rposition(is_draft);
            let known = snapshot
                .items
                .iter()
                .enumerate()
                .any(|(index, old)| Some(index) != at && old.same_identity(&item));
            match at {
                // In its draft's place: a message written during the answer
                // already follows it.
                Some(at) if !known => {
                    bound_item(&mut item, limit);
                    replace(
                        &mut snapshot.items,
                        at,
                        item,
                        self.handed
                            .as_ref()
                            .filter(|h| Some(&h.run) == run.as_ref()),
                    );
                    return;
                }
                Some(at) => {
                    snapshot.items.remove(at);
                }
                None => {}
            }
        }
        // No draft was seen of it: an answer all the same.
        self.add_item(conversation, item, true);
    }

    pub(super) fn on_item(&mut self, conversation: &ConversationId, item: Item) {
        if self.is_current(conversation)
            && let Item::Message(message) = &item
        {
            self.finalizes(&message.actor, &message.id);
        }
        let of_turn = self
            .handed
            .as_ref()
            .is_some_and(|handed| is_output_of(handed, &item));
        self.add_item(conversation, item, of_turn);
    }

    /// Add `item`, or update the one it replaces, above what the turn has not
    /// read if it is `of_turn`.
    fn add_item(&mut self, conversation: &ConversationId, mut item: Item, of_turn: bool) {
        if !self.is_current(conversation) || matches!(item, Item::Unknown) {
            return;
        }
        bound_item(&mut item, self.limits.text_bytes.get());
        let Some(snapshot) = &mut self.snapshot else {
            return;
        };
        if let Some(at) = snapshot
            .items
            .iter()
            .rposition(|old| old.same_identity(&item))
        {
            item.preserve_call_position(&snapshot.items[at]);
            replace(
                &mut snapshot.items,
                at,
                item,
                self.handed.as_ref().filter(|_| of_turn),
            );
            return;
        }
        if let Item::Tool { run, .. } = &item {
            self.call_starts(run);
        }
        let Some(snapshot) = &mut self.snapshot else {
            return;
        };
        let handed = self.handed.as_ref().filter(|_| of_turn);
        insert(&mut snapshot.items, item, handed);
        if trim_items(
            snapshot,
            self.limits.items.get().saturating_add(self.requested_items),
        ) {
            self.forget_missing_tools();
        }
    }
}
