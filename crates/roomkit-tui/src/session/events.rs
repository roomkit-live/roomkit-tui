//! Apply host events. Each event is ignored outside its conversation; the
//! host remains the authority for history, runs and decisions.

use std::time::Duration;

use roomkit_tui_protocol::limits::MAX_OPERATION_ID_BYTES;
use roomkit_tui_protocol::{
    BackgroundStatus, Choice, ConversationId, Event, FormSpec, Item, ModeState, OperationId,
    PanelSpec, RunOutcome, SidebarSpec,
};

use super::Session;
use super::bounds::{bounded, fits_label};
use crate::{ChoicePicker, FormState, OperationObservation, PanelState, SidebarState};

impl Session {
    /// Apply an event, ignoring events for other conversations and stale runs.
    pub fn apply(&mut self, event: Event) {
        self.apply_observed(event, None);
    }

    /// Apply an event at an elapsed monotonic time relative to this view's epoch.
    /// Use the same epoch for rendering and all calls. This measures observation
    /// time, including tools and human waits, not provider inference duration.
    pub fn apply_at(&mut self, event: Event, observed_at: Duration) {
        self.apply_observed(event, Some(observed_at));
    }

    fn apply_observed(&mut self, event: Event, at: Option<Duration>) {
        let observe = self.observer.is_some()
            && matches!(
                &event,
                Event::Snapshot(_)
                    | Event::TitleChanged { .. }
                    | Event::ModeChanged { .. }
                    | Event::OperationStarted { .. }
                    | Event::OperationFinished { .. }
                    | Event::RunStarted { .. }
                    | Event::RunFinished { .. }
                    | Event::PermissionRequested { .. }
                    | Event::PermissionResolved { .. }
                    | Event::QuestionAsked { .. }
                    | Event::QuestionResolved { .. }
            );
        self.apply_event(event, at);
        if observe && let Some(observer) = &self.observer {
            observer.publish(self.observation());
        }
    }

    /// A run's words, a call or its end close the reasoning before them. Blanks
    /// say nothing: a model may write them between the two.
    fn reasoning_ended_by(&mut self, event: &Event, at: Option<Duration>) {
        match event {
            Event::Item {
                conversation,
                item: Item::Tool { run, .. },
            }
            | Event::RunFinished {
                conversation, run, ..
            } => self.run_thinking_ends(conversation, run, at),
            Event::MessageFinalized {
                conversation,
                message,
                ..
            } => self.actor_thinking_ends(conversation, &message.actor, at),
            _ => {}
        }
    }

    fn apply_event(&mut self, event: Event, at: Option<Duration>) {
        self.reasoning_ended_by(&event, at);
        match event {
            Event::Snapshot(snapshot) => self.on_snapshot(snapshot),
            Event::OperationStarted {
                conversation,
                operation,
            } => self.on_operation_started(&conversation, operation),
            Event::OperationFinished {
                conversation,
                operation,
                outcome,
            } => self.on_operation_finished(&conversation, &operation, outcome),
            Event::Reply { request, error } => self.on_reply(request, error, at),
            Event::Notice {
                error,
                conversation,
                text,
            } => self.on_notice(&conversation, &text, error),
            Event::RunStopReason {
                conversation,
                run,
                reason,
            } => self.on_stop_reason(&conversation, &run, reason),
            Event::DraftPosition {
                conversation,
                message,
                actor,
                run,
                follows_index,
            } => self.on_text_delta(
                &conversation,
                message,
                actor,
                &run,
                "",
                Some(roomkit_tui_protocol::RowPosition::draft(follows_index)),
            ),
            Event::TextDelta {
                conversation,
                message,
                actor,
                run,
                text,
            } => {
                self.on_text_delta(&conversation, message, actor, &run, &text, None);
                if !text.trim().is_empty() {
                    self.run_thinking_ends(&conversation, &run, at);
                }
            }
            Event::ThinkingDelta {
                conversation,
                actor,
                run,
                text,
            } => self.on_thinking_delta(&conversation, (actor, &run), &text, at),
            Event::MessageFinalized {
                conversation,
                draft,
                message,
            } => self.on_message_finalized(&conversation, &draft, message),
            Event::Item { conversation, item } => self.on_item(&conversation, item),
            Event::RunStarted {
                conversation,
                run,
                answers,
            } => self.on_run_started(&conversation, run, answers.as_ref(), at),
            Event::MessageSteered {
                conversation,
                message,
                run,
            } => self.on_message_steered(&conversation, message, &run),
            Event::RunFinished {
                conversation,
                run,
                outcome,
            } => self.on_run_finished(&conversation, &run, outcome, at),
            Event::PermissionRequested {
                conversation,
                permission,
            } => self.on_permission_requested(&conversation, permission),
            Event::PermissionResolved {
                conversation,
                permission,
            } => self.on_permission_resolved(&conversation, &permission),
            Event::QuestionAsked {
                conversation,
                question,
            } => self.on_question_asked(&conversation, question),
            Event::QuestionResolved {
                conversation,
                question,
            } => self.on_question_resolved(&conversation, &question),
            event => self.apply_view_event(event),
        }
    }

    /// Apply an event about what the host shows around the conversation:
    /// its sidebar, title, panels, choices and forms. A model, measurement
    /// or cost event goes on to [`Self::apply_measurement`].
    fn apply_view_event(&mut self, event: Event) {
        match event {
            Event::SidebarChanged {
                conversation,
                sidebar,
            } => self.on_sidebar(&conversation, sidebar),
            Event::ApplicationInfo { conversation, text } => {
                self.on_application_info(&conversation, text);
            }
            Event::ExitWarning { conversation, text } => self.on_exit_warning(&conversation, text),
            Event::TitleChanged {
                conversation,
                title,
            } => self.on_title_changed(&conversation, title),
            Event::BackgroundChanged {
                conversation,
                status,
            } => self.on_background(&conversation, status),
            Event::Panel {
                conversation,
                panel,
            } => self.on_panel(&conversation, panel),
            Event::PanelUpdated {
                conversation,
                panel,
            } => self.on_panel_updated(&conversation, panel),
            Event::ModeChanged { conversation, mode } => self.on_mode(&conversation, mode),
            Event::InputChoices {
                conversation,
                request,
                choices,
            } => {
                if self.is_current(&conversation) {
                    self.receive_action_choices(request, choices);
                }
            }
            Event::Choices {
                conversation,
                command,
                title,
                choices,
            } => self.on_choices(&conversation, command, title, choices),
            Event::Search {
                conversation,
                search,
            } => {
                if self.is_current(&conversation) && self.advertises(&search.command) {
                    self.panel = None;
                    self.form = None;
                    self.picker = Some(ChoicePicker::search(search));
                }
            }
            Event::SearchResults {
                conversation,
                request,
                search,
                choices,
            } => {
                if self.is_current(&conversation)
                    && let Some(picker) = &mut self.picker
                {
                    picker.answered(request, &search, choices);
                }
            }
            Event::Form { conversation, form } => self.on_form(&conversation, form),
            Event::FormCompleted {
                conversation,
                form,
                panel,
            } => self.on_form_completed(&conversation, &form, panel),
            event => self.apply_measurement(event),
        }
    }

    /// The host's diagnostic for the person, bounded like any text.
    fn on_notice(&mut self, conversation: &ConversationId, text: &str, error: bool) {
        if self.is_current(conversation) {
            if error {
                self.report_error(text);
            } else {
                self.notice = bounded(text, self.limits.text_bytes.get());
            }
        }
    }

    fn on_operation_started(&mut self, conversation: &ConversationId, operation: OperationId) {
        let id = operation.as_str();
        if !self.is_current(conversation)
            || id.is_empty()
            || id.len() > MAX_OPERATION_ID_BYTES
            || self.is_executing()
        {
            return;
        }
        self.operation = Some(OperationObservation {
            id: operation,
            outcome: None,
        });
        self.observed_run = None;
        self.stop_reason = None;
        // A host action can launch an engine request from a detail panel.
        // Reveal the conversation once that operation has actually started.
        // A form submitted to wait for its completion stays for it.
        self.panel = None;
        self.picker = None;
        if !self.form_awaits_completion() {
            self.form = None;
        }
        self.notice.clear();
        self.error.clear();
    }

    fn on_operation_finished(
        &mut self,
        conversation: &ConversationId,
        operation: &OperationId,
        outcome: RunOutcome,
    ) {
        if self.is_current(conversation)
            && let Some(current) = &mut self.operation
            && current.id == *operation
            && current.outcome.is_none()
        {
            current.outcome = Some(outcome);
        }
    }

    fn on_sidebar(&mut self, conversation: &ConversationId, sidebar: Option<SidebarSpec>) {
        if !self.is_current(conversation) {
            return;
        }
        let Some(spec) = sidebar else {
            self.sidebar = None;
            return;
        };
        let Some(mut next) = SidebarState::new(spec, |name| self.advertises(name)) else {
            return;
        };
        if let Some(old) = &self.sidebar {
            next.scroll = old.scroll;
            next.focused = old.focused;
            // Preserve action identity across process and connection updates.
            if let Some(action) = old.actions().nth(old.selected) {
                let selected = next.actions().position(|a| a == action);
                next.selected = selected.unwrap_or(0);
            }
        }
        self.sidebar = Some(next);
    }

    fn on_background(&mut self, conversation: &ConversationId, status: Option<BackgroundStatus>) {
        if self.is_current(conversation)
            && status.as_ref().is_none_or(|s| {
                fits_label(&s.label) && fits_label(&s.arguments) && self.advertises(&s.command)
            })
        {
            self.background = status;
        }
    }

    fn on_panel(&mut self, conversation: &ConversationId, panel: PanelSpec) {
        if self.is_current(conversation)
            && self.advertises(&panel.command)
            && let Some(panel) = PanelState::new(panel)
        {
            self.picker = None;
            self.form = None;
            self.panel = Some(panel);
        }
    }

    fn on_panel_updated(&mut self, conversation: &ConversationId, panel: PanelSpec) {
        if self.is_current(conversation)
            && self.advertises(&panel.command)
            && let Some(current) = &mut self.panel
            && current.spec.id == panel.id
            && current.spec.command == panel.command
        {
            current.update(panel);
        }
    }

    fn on_mode(&mut self, conversation: &ConversationId, mode: ModeState) {
        if self.is_current(conversation)
            && let Some(snapshot) = &mut self.snapshot
            && mode.fits(&snapshot.commands)
        {
            snapshot.mode = Some(mode);
        }
    }

    fn on_choices(
        &mut self,
        conversation: &ConversationId,
        command: String,
        title: String,
        choices: Vec<Choice>,
    ) {
        if self.is_current(conversation) && self.advertises(&command) {
            self.panel = None;
            self.form = None;
            if let Some(picker) = self
                .picker
                .as_mut()
                .filter(|p| p.refreshes(&command, &choices))
            {
                picker.refresh(&title, choices);
            } else {
                self.picker = Some(ChoicePicker::new(command, title, choices));
            }
        }
    }

    fn on_form(&mut self, conversation: &ConversationId, form: FormSpec) {
        if !self.is_current(conversation) || !self.advertises(&form.command) {
            return;
        }
        match FormState::new(form) {
            Some(form) => {
                self.panel = None;
                self.picker = None;
                self.form = Some(form);
            }
            None => self.notice = "Invalid, oversized or unsupported host form".into(),
        }
    }

    fn on_form_completed(&mut self, conversation: &ConversationId, id: &str, panel: PanelSpec) {
        if self
            .form
            .as_ref()
            .is_some_and(|form| form.spec.id == id && form.spec.command == panel.command)
        {
            self.on_panel(conversation, panel);
        }
    }
}
