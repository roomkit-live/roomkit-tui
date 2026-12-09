//! The RoomKit transport channel shared by local views of a room.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use roomkit::ToolCallEvent;
use roomkit::model::{ChannelId, RoomEvent, RoomId};
use roomkit_tui_protocol::{Decision, Event, Item, Message, RunId};
use tokio::sync::broadcast;

use crate::activity::{Active, Activity, Held, Stopping, Streams, Work};
use crate::approvals::{Approvals, Details};
use crate::live_runs::LiveRuns;
use crate::own_turns::OwnTurns;
use crate::questions::{QuestionRequest, Questions};
use crate::{PermissionRequest, projection};

/// Events retained for a slow view before it must reattach.
const EVENT_BUFFER: usize = 1_024;
/// Runs whose stream told why they failed, kept until the turn that
/// delivered them asks; past this, the oldest is forgotten.
const FAILURES_TOLD: usize = 64;

/// A RoomKit transport shared by independent local client connections.
///
/// The application registers and attaches this channel. Stream reading belongs
/// to the engine, not to a view: disconnects and queue overflow never drop the
/// engine's delivery stream. Events are bounded; lagging clients must reattach.
/// Streaming exposes text before broadcast hooks judge the final row. Use
/// [`Self::buffered`] when the application's policy requires pre-display review.
#[derive(Clone, Debug)]
pub struct ConversationChannel {
    id: ChannelId,
    /// Whether the engine streams answers to it as they are written.
    streaming: bool,
    pub(crate) events: broadcast::Sender<(String, Event)>,
    pub(crate) activity: Activity,
    pub(crate) stopping: Stopping,
    pub(crate) live_streams: Streams,
    /// The runs under way in each room, for a view that attaches to one.
    pub(crate) live_runs: LiveRuns,
    pub(crate) approvals: Approvals,
    /// The writers of each room's decisions, one at a time in a room.
    pub(crate) storing_decisions: crate::approval_history::Writers,
    /// The views handing a message to a room's running turn themselves, one
    /// at a time in a room: an operation sent twice at once is handed once.
    pub(crate) handing_over: crate::approval_history::Writers,
    pub(crate) own_turns: OwnTurns,
    /// Who asked for the answer turn under way in a room: its trigger is never
    /// stored, so its stream cannot read them from the room.
    answers: Arc<Mutex<BTreeMap<String, String>>>,
    /// The questions waiting for the person in each room.
    pub(crate) questions: Questions,
    /// The runs, by room, whose stream told why they failed, so that the
    /// turn that delivered one does not tell it again.
    failures_told: Arc<Mutex<VecDeque<(String, RunId)>>>,
    wording: Option<fn(&str) -> Option<String>>,
}

/// The answer turn of a room being delivered; dropping it forgets who asked.
pub(crate) struct AnswerRequest {
    answers: Arc<Mutex<BTreeMap<String, String>>>,
    room: String,
}

impl Drop for AnswerRequest {
    fn drop(&mut self) {
        lock(&self.answers).remove(&self.room);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ConversationChannel {
    /// `sender` asks for an answer turn in `room`, which they alone may approve
    /// the tools of, until the returned guard drops.
    pub(crate) fn answer_requested_by(&self, room: &str, sender: &str) -> AnswerRequest {
        lock(&self.answers).insert(room.to_owned(), sender.to_owned());
        AnswerRequest {
            answers: self.answers.clone(),
            room: room.to_owned(),
        }
    }

    /// Who asked for the answer turn under way in `room`.
    pub(crate) fn answer_requester(&self, room: &str) -> Option<String> {
        lock(&self.answers).get(room).cloned()
    }

    /// Create a streaming transport, without registering it or starting tasks.
    pub fn new(id: ChannelId) -> Self {
        Self::with_streaming(id, true)
    }

    /// Create a transport that delivers committed rows only, for rooms with
    /// output moderation hooks. Approvals are unavailable in this mode.
    pub fn buffered(id: ChannelId) -> Self {
        Self::with_streaming(id, false)
    }

    fn with_streaming(id: ChannelId, streaming: bool) -> Self {
        let events = broadcast::channel(EVENT_BUFFER).0;
        Self {
            id,
            streaming,
            approvals: Approvals::new(events.clone()),
            events,
            activity: Activity::default(),
            stopping: Stopping::default(),
            live_streams: Streams::default(),
            live_runs: LiveRuns::default(),
            storing_decisions: Default::default(),
            handing_over: Default::default(),
            own_turns: OwnTurns::default(),
            answers: Arc::default(),
            failures_told: Arc::default(),
            wording: None,
            questions: Questions::default(),
        }
    }

    /// Tell the views why a turn failed in the application's own words, such
    /// as another language. `wording` receives a stable code and returns the
    /// whole notice, without the provider's words; `None` keeps the built-in
    /// English one. Set it before registering the channel. The codes are those of [`crate::Diagnostic`], and:
    ///
    /// - `message_blocked`: a hook or the room's state refused the message;
    /// - `execution_cancelled`: something other than the person cut the turn;
    /// - `application_failed`: the host's own callback panicked;
    /// - `tool_round_limit`, `token_limit`, `no_final_answer`: the model
    ///   stopped before its answer was complete;
    /// - `execution_incomplete`: the turn failed after partial work.
    #[must_use]
    pub fn with_failure_wording(mut self, wording: fn(&str) -> Option<String>) -> Self {
        self.wording = Some(wording);
        self
    }

    /// The host's words for `code`, else `built_in`.
    pub(crate) fn worded(&self, code: &str, built_in: impl FnOnce() -> String) -> String {
        self.wording
            .and_then(|wording| wording(code))
            .unwrap_or_else(built_in)
    }

    /// What the views are told of an engine or provider error.
    pub(crate) fn explained(
        &self,
        diagnostic: &crate::Diagnostic,
        error: &roomkit::model::ErrorRecord,
    ) -> String {
        self.worded(diagnostic.code, || {
            crate::diagnostics::told(diagnostic, error)
        })
    }

    /// Show the views of `room` the questions of `request`, which `agent`
    /// asks in its latest run there: a view's answer resolves the kit's
    /// human-input request with the text the agent reads, and a person who
    /// closes them rejects it. Call it from an `ON_USER_INPUT_REQUIRED`
    /// hook. `false` when no view can show them: `agent` has no run under
    /// way in the room, no run of the room is watched, they exceed what a
    /// terminal shows in full, or `MAX_PENDING_QUESTIONS` requests already
    /// wait in the room; the request then waits for an answer from elsewhere,
    /// or its timeout.
    pub fn ask_question(&self, room: &RoomId, agent: &ChannelId, request: QuestionRequest) -> bool {
        let Some(run) = self.asking_run(room.as_str(), agent) else {
            return false;
        };
        let question =
            roomkit_tui_protocol::Question::new(request.id, agent.as_str(), run, request.items);
        let call = request.tool_call_id;
        if !question.fits() || !self.questions.add(room.as_str(), question.clone(), call) {
            return false;
        }
        let conversation = room.as_str().into();
        self.publish(
            room.as_str(),
            Event::QuestionAsked {
                conversation,
                question,
            },
        );
        true
    }

    /// The run `agent` asks in: its latest under way in `room`, another
    /// agent's runs there aside, while a view watches the room.
    fn asking_run(&self, room: &str, agent: &ChannelId) -> Option<RunId> {
        self.last_run(room)?;
        self.live_runs.lock().last_of(room, agent)
    }

    /// The stream of `run` in `room` told why it failed.
    pub(crate) fn failure_told(&self, room: &str, run: &RunId) {
        let mut told = lock(&self.failures_told);
        if told.len() == FAILURES_TOLD {
            told.pop_front();
        }
        told.push_back((room.to_owned(), run.clone()));
    }

    /// Whether the stream of `run` in `room` told why it failed; the turn
    /// asking is the last to need it.
    pub(crate) fn take_failure_told(&self, room: &str, run: &RunId) -> bool {
        let mut told = lock(&self.failures_told);
        let at = told
            .iter()
            .position(|(r, failed)| r == room && failed == run);
        at.and_then(|at| told.remove(at)).is_some()
    }

    /// Identity used when the application registers and attaches this channel.
    pub fn id(&self) -> &ChannelId {
        &self.id
    }

    /// Wait for a one-time decision from an attached view of this room and
    /// agent, in its most recent run. The host awaits this before executing
    /// the concrete action, for example in a tool hook. Work a `CommandExecution` runs
    /// asks through [`ExecutionContext::ask_permission`](crate::ExecutionContext::ask_permission),
    /// which keeps the request in that run.
    /// Streaming delivery must be enabled. Missing views, oversized details,
    /// cancellation, timeout and disconnect all refuse the action. A request
    /// too large to show in full, beyond the pending limit, or made while
    /// approval history cannot be stored, is refused with a notice to the
    /// views, once per run and reason. This does not grant filesystem, shell
    /// or engine permissions by itself.
    pub async fn ask_permission(
        &self,
        room: &RoomId,
        agent: &ChannelId,
        request: PermissionRequest,
    ) -> Decision {
        self.ask(room.as_str(), agent.as_str(), request, None, None)
            .await
    }

    /// Ask before a concrete engine tool call. The confirmed decision is kept
    /// beside that call in the session history. A call outside a room is
    /// denied: no view can answer it.
    pub async fn ask_tool_permission(
        &self,
        event: &ToolCallEvent,
        request: PermissionRequest,
    ) -> Decision {
        // A call outside a room has no view to ask.
        let Some(room) = &event.room_id else {
            return Decision::Deny;
        };
        let call = Some(event.tool_call_id.clone());
        let (room, agent) = (room.as_str(), event.channel_id.as_str());
        self.ask(room, agent, request, call, None).await
    }

    /// Ask in the run started with `token` when given, otherwise in the
    /// scope's most recent run.
    pub(crate) async fn ask(
        &self,
        room: &str,
        agent: &str,
        request: PermissionRequest,
        tool_call_id: Option<String>,
        token: Option<u64>,
    ) -> Decision {
        if !self.streams() {
            return Decision::Deny;
        }
        let details = Details {
            title: request.title,
            detail: request.detail,
            summary: request.summary,
            tool_call_id,
            run: token,
            group: request.group,
            room: room.to_owned(),
        };
        self.approvals
            .ask(room, agent, details, request.timeout)
            .await
    }

    /// Wait until no operation or delivery is active in any room, so their
    /// decisions are stored. Call this before closing the engine.
    pub async fn idle(&self) {
        self.activity.idle().await;
    }

    /// Show the current text of a host-owned message in attached views of this room.
    /// Further publications with the same author and message ID update that row.
    /// The host supplies the stored position after committing the final text.
    pub fn present_message(&self, room: &RoomId, message: Message) {
        self.publish(
            room.as_str(),
            Event::Item {
                conversation: room.as_str().into(),
                item: Item::Message(message),
            },
        );
    }

    pub(crate) fn streams(&self) -> bool {
        self.streaming
    }

    pub(crate) fn publish(&self, room: &str, event: Event) {
        // Under one lock: a view that reads the runs under way knows which
        // of the events it is then sent they already count.
        let mut runs = self.live_runs.lock();
        let withdrawn = self.questions.ended_by(room, &event);
        runs.apply(room, &event);
        if let Event::RunStarted { run, .. } = &event {
            self.approvals.announced(room, run);
        }
        // No subscribers is normal: the engine keeps executing and persisting.
        let _ = self.events.send((room.into(), event));
        for question in withdrawn {
            let conversation = room.into();
            let _ = self.events.send((
                room.into(),
                Event::QuestionResolved {
                    conversation,
                    question,
                },
            ));
        }
    }

    /// The last run announced in `room`, while a view watches it.
    pub(crate) fn last_run(&self, room: &str) -> Option<RunId> {
        self.approvals.last_run(room)
    }

    pub(crate) fn busy(&self, room: &str) -> bool {
        self.activity.busy(room)
    }

    /// Whether work runs in `room`: a turn, a delivery or the host's own.
    pub fn is_busy(&self, room: &RoomId) -> bool {
        self.busy(room.as_str())
    }

    pub(crate) fn reserve(&self, room: &str, work: Work) -> Result<Active, Held> {
        self.activity.reserve(room, work)
    }

    /// Publish a committed row: measurements, then its item. A cancelled
    /// answer replaces the draft its interrupted stream was writing.
    pub(crate) fn row(&self, row: &RoomEvent) {
        let room = row.room_id.as_str();
        if let Some(event) = crate::measurements::event(row) {
            self.publish(room, event);
        }
        let Some(item) = projection::item(row) else {
            return;
        };
        if let Item::Message(message) = &item
            && let Some(draft) = self.cancelled_draft(row)
        {
            let conversation = room.into();
            let message = message.clone();
            let event = Event::MessageFinalized {
                conversation,
                draft,
                message,
            };
            self.publish(room, event);
            return;
        }
        let conversation = room.into();
        self.publish(room, Event::Item { conversation, item });
    }

    fn cancelled_draft(&self, row: &RoomEvent) -> Option<roomkit_tui_protocol::MessageId> {
        let cancelled = row
            .metadata
            .get("cancelled")
            .and_then(serde_json::Value::as_bool);
        let trigger = row
            .responds_to
            .as_ref()
            .filter(|_| cancelled == Some(true))?;
        let run: RunId = projection::run_id(&row.source.channel_id, trigger);
        self.stopping.take_draft(row.room_id.as_str(), &run)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "Test fixture failures are assertions")]
    use super::*;

    fn started(run: &str) -> Event {
        let (conversation, run) = ("room".into(), run.into());
        Event::RunStarted {
            conversation,
            run,
            answers: None,
        }
    }

    fn finished(run: &str) -> Event {
        let (conversation, run) = ("room".into(), run.into());
        let outcome = roomkit_tui_protocol::RunOutcome::Completed;
        Event::RunFinished {
            conversation,
            run,
            outcome,
        }
    }

    fn asked(id: &str) -> QuestionRequest {
        let item = roomkit_tui_protocol::QuestionItem::new("Port", "Which port?", Vec::new());
        QuestionRequest::new(id, vec![item])
    }

    /// A question belongs to the run of the agent asking it: another agent's
    /// run ending in the room does not withdraw it.
    #[test]
    fn a_question_keeps_to_the_run_of_the_agent_asking() {
        let channel = ConversationChannel::new(ChannelId::new("console").unwrap());
        let (room, agent) = (
            RoomId::new("room").unwrap(),
            ChannelId::new("agent").unwrap(),
        );
        channel.publish("room", started("agent:evt_1"));
        channel.publish("room", started("helper:evt_2"));
        assert!(channel.ask_question(&room, &agent, asked("q1")));
        channel.publish("room", finished("helper:evt_2"));
        assert_eq!(
            channel.questions.waiting("room"),
            1,
            "Another run withdrew it"
        );
        channel.publish("room", finished("agent:evt_1"));
        assert_eq!(channel.questions.waiting("room"), 0);
    }

    /// The limit of questions waiting in a room is read and a question added
    /// under one lock: questions asked at once never pass it.
    #[test]
    fn questions_asked_at_once_never_pass_the_limit() {
        use roomkit_tui_protocol::limits::MAX_PENDING_QUESTIONS;
        let (room, agent) = (
            RoomId::new("room").unwrap(),
            ChannelId::new("agent").unwrap(),
        );
        let mut passed = 0;
        for _ in 0..200 {
            let channel = ConversationChannel::new(ChannelId::new("console").unwrap());
            channel.publish("room", started("agent:evt_1"));
            for waiting in 1..MAX_PENDING_QUESTIONS {
                assert!(channel.ask_question(&room, &agent, asked(&format!("q{waiting}"))));
            }
            let at_once = Arc::new(std::sync::Barrier::new(8));
            let asking: Vec<_> = (0..8)
                .map(|id| {
                    let (channel, at_once) = (channel.clone(), at_once.clone());
                    let (room, agent) = (room.clone(), agent.clone());
                    std::thread::spawn(move || {
                        at_once.wait();
                        channel.ask_question(&room, &agent, asked(&format!("t{id}")))
                    })
                })
                .collect();
            let shown = asking
                .into_iter()
                .filter_map(|a| a.join().ok())
                .filter(|shown| *shown);
            let shown = shown.count();
            passed += usize::from(shown > 1);
        }
        assert_eq!(passed, 0, "Questions asked at once passed the limit");
    }

    /// Two runs failing in one room each keep their mark.
    #[test]
    fn each_failed_run_of_a_room_is_told_once() {
        let channel = ConversationChannel::new(ChannelId::new("console").unwrap());
        let (first, second) = (RunId::new("agent:one"), RunId::new("agent:two"));
        channel.failure_told("room", &first);
        channel.failure_told("room", &second);
        assert!(channel.take_failure_told("room", &first));
        assert!(channel.take_failure_told("room", &second));
        assert!(!channel.take_failure_told("room", &second), "Taken once");
        assert!(!channel.take_failure_told("other", &first));
    }
}
