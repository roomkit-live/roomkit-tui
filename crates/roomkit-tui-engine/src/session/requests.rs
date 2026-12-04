//! Request routing. Control requests are answered at once; commands and
//! submissions are validated, then started in a room this view reserved.

use roomkit::ConversationStore;
use roomkit::model::EventContent;
use roomkit_tui_protocol::limits::{
    MAX_FORM_FIELDS, MAX_FORM_NAME_BYTES, MAX_FORM_VALUE_BYTES, MAX_LABEL_BYTES,
    MAX_OPERATION_ID_BYTES, MAX_SEARCH_QUERY_BYTES, MAX_TEXT_BYTES,
};
use roomkit_tui_protocol::{
    Command, Decision, ErrorCode, Event, PermissionId, Rejection, Request, RunId, Snapshot,
};

use super::serve::{CatchUnwind, Pending, View, send};
use super::switching::Frames;
use super::{AdapterError, CommandHandler, CommandResult, SessionConfig, StopRun};
use crate::CommandExecution;
use crate::activity::{Active, Work};
use crate::cost::Costs;
use crate::execution::Interrupter;

/// What application code returned for a request.
#[allow(
    clippy::large_enum_variant,
    reason = "One value per request, moved once out of its future"
)]
pub(crate) enum Step {
    Handled {
        request: Request,
        result: Option<Result<CommandResult, Rejection>>,
    },
    Images {
        request: Request,
        reserved: Active,
        content: Option<Result<EventContent, Rejection>>,
    },
    Switched {
        request: Request,
        replacement: Result<(SessionConfig, Snapshot, Costs), AdapterError>,
        /// What its snapshot will not hold of the work under way there.
        catch_up: Vec<Event>,
    },
}

/// Requests answered without waiting for application code.
pub(super) fn is_control(request: &Request) -> bool {
    matches!(
        request.command,
        Command::Decide { .. } | Command::Interrupt { .. } | Command::AnswerQuestion { .. }
    )
}

/// Interrupt `run` through whichever of `works` runs it: each accepts only
/// its own run. Several are asked at once, so one busy elsewhere, as in its
/// host's admission, does not delay the others' answer; a single one is
/// asked directly, its answer reaching the view as before.
async fn first_to_stop(works: Vec<Interrupter>, run: RunId) -> Result<(), &'static str> {
    if let [work] = works.as_slice() {
        return work.interrupt(run).await;
    }
    let mut asked = tokio::task::JoinSet::new();
    for work in works {
        let run = run.clone();
        asked.spawn(async move { work.interrupt(run).await });
    }
    let mut refusal = "This execution has already ended";
    while let Some(answer) = asked.join_next().await {
        match answer {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => refusal = error,
            Err(_) => {}
        }
    }
    Err(refusal)
}

/// Stop `run` through `works`, else through the host.
async fn stop(
    works: Vec<Interrupter>,
    run: RunId,
    host_stop: Option<StopRun>,
) -> Result<(), String> {
    let refused = if works.is_empty() {
        "This execution has already ended".to_owned()
    } else {
        match first_to_stop(works, run).await {
            Ok(()) => return Ok(()),
            Err(error) => error.to_owned(),
        }
    };
    match host_stop {
        Some(stop) => stop.await,
        None => Err(refused),
    }
}

fn panicked() -> Rejection {
    Rejection::new(
        ErrorCode::Failed,
        "The application command failed unexpectedly; inspect host diagnostics",
    )
}

impl<'h, S: ConversationStore, H: CommandHandler> View<'h, S, H> {
    /// Route a request; returns application code to await, if any.
    pub fn receive(&mut self, request: Request) -> Result<Option<Pending<'h>>, AdapterError> {
        let config = &self.session.config;
        let operation = request.operation.as_str();
        if request.conversation.as_str() != config.conversation()
            || operation.is_empty()
            || operation.len() > MAX_OPERATION_ID_BYTES
        {
            let error = Rejection::invalid("Unknown conversation or invalid operation identity");
            return self.reply(&request, Some(error)).map(|()| None);
        }
        match &request.command {
            Command::Decide {
                permission,
                decision,
            } => {
                self.decide(&request, permission, *decision)?;
                Ok(None)
            }
            Command::Interrupt { run } => {
                self.interrupt(&request, run.clone())?;
                Ok(None)
            }
            Command::AnswerQuestion { question, answers } => {
                self.answer_question(&request, question.clone(), answers.clone())?;
                Ok(None)
            }
            Command::CompleteInput { .. }
            | Command::Search { .. }
            | Command::Invoke { .. }
            | Command::SubmitForm { .. } => self.invoke(request),
            Command::Submit { .. } | Command::SubmitImages { .. } | Command::Answer { .. } => {
                self.submit(request)
            }
            _ => {
                let error = Rejection::new(
                    ErrorCode::Unsupported,
                    "This host does not support this request",
                );
                self.reply(&request, Some(error)).map(|()| None)
            }
        }
    }

    /// Answer the request `permission` with `decision`, and store it unless
    /// this view's work stores it as it ends.
    fn decide(
        &self,
        request: &Request,
        permission: &PermissionId,
        decision: Decision,
    ) -> Result<(), AdapterError> {
        let config = &self.session.config;
        let scope = (config.conversation(), config.agent.as_str());
        let group = config.group_name();
        let approvals = &self.session.channel.approvals;
        let answer = approvals.decide_in(scope, group, permission, decision, &config.sender);
        if let Ok(room) = &answer {
            self.store_decisions_of(room);
        }
        self.reply(request, answer.err())
    }

    /// Stores what was decided for `room`, unless this view's work runs
    /// there, which stores its decisions as it ends: another run has no such
    /// end, and no view may ever open that room.
    fn store_decisions_of(&self, room: &str) {
        let Ok(room) = roomkit::model::RoomId::new(room) else {
            return;
        };
        let working = self.work.as_ref().is_some_and(Interrupter::is_live);
        if room.as_str() == self.session.config.conversation() && working {
            return;
        }
        let (kit, channel) = (self.session.kit.clone(), self.session.channel.clone());
        let mut config = self.session.config.clone();
        config.room = room;
        tokio::spawn(async move {
            let _ = crate::approval_history::persist(&kit, &channel, &config).await;
        });
    }

    /// Answer from a separate task: a stopping engine can take a moment.
    fn interrupt(
        &self,
        request: &Request,
        run: roomkit_tui_protocol::RunId,
    ) -> Result<(), AdapterError> {
        // The view's own work first, then the turns of its steered messages,
        // then the host, for a run this view did not start.
        let works: Vec<_> = self
            .work
            .iter()
            .chain(self.steering.iter().filter(|work| work.is_live()))
            .cloned()
            .collect();
        let host_stop = self.handler.stop_run(&self.session.config, &run);
        if works.is_empty() && host_stop.is_none() {
            let error = Rejection::unavailable("This attachment has no active execution");
            return self.reply(request, Some(error));
        }
        let (host, id) = (self.host.clone(), request.id);
        tokio::spawn(async move {
            let error = stop(works, run, host_stop)
                .await
                .err()
                .map(Rejection::unavailable);
            let _ = send(&host, Event::Reply { request: id, error });
        });
        Ok(())
    }

    fn invoke(&mut self, request: Request) -> Result<Option<Pending<'h>>, AdapterError> {
        if let Err(error) = invocation(&request, &self.session.config) {
            return self.reply(&request, Some(error)).map(|()| None);
        }
        let busy = self
            .session
            .channel
            .busy(self.session.config.conversation());
        let allowed = match &request.command {
            Command::CompleteInput { .. } | Command::Search { .. } => true,
            Command::Invoke { name, .. } => self.handler.allow_while_busy(name),
            Command::SubmitForm { name, .. } => self.handler.allow_form_while_busy(name),
            _ => false,
        };
        if busy && !allowed {
            let error = Rejection::busy("A request is still executing");
            return self.reply(&request, Some(error)).map(|()| None);
        }
        let (handler, config) = (self.handler, self.session.config.clone());
        Ok(Some(Box::pin(async move {
            let call = CatchUnwind(Box::pin(handler.handle(request.clone(), config)));
            let result = call.await;
            Step::Handled { request, result }
        })))
    }

    fn submit(&mut self, request: Request) -> Result<Option<Pending<'h>>, AdapterError> {
        if let Some(reason) = &self.session.config.submission_error {
            let error = Rejection::new(ErrorCode::Unavailable, reason.clone());
            return self.reply(&request, Some(error)).map(|()| None);
        }
        if let Err(error) = super::turn::validate(&request, &self.session.config) {
            return self.reply(&request, Some(error)).map(|()| None);
        }
        let reserved = match self
            .session
            .channel
            .reserve(self.session.config.conversation(), Work::Turn)
        {
            Ok(reserved) => reserved,
            Err(held) => {
                // A turn holds the room: the message may go to it.
                let target = (!held.hosting)
                    .then(|| self.steering_target(&request))
                    .flatten();
                if let Some(run) = target {
                    return self.steer(&request, run).map(|()| None);
                }
                let error = Rejection::busy("A request is still executing");
                return self.reply(&request, Some(error)).map(|()| None);
            }
        };
        self.start_submission(request, reserved)
    }

    /// Start the validated submission `request` in the room this view
    /// reserved: a turn at once, or once the application prepared its images.
    fn start_submission(
        &mut self,
        request: Request,
        reserved: Active,
    ) -> Result<Option<Pending<'h>>, AdapterError> {
        let message = match &request.command {
            Command::SubmitImages { message, .. } => message.clone(),
            Command::Submit { text, .. } => {
                let content = roomkit::model::TextContent::new(text.clone()).into();
                self.start_turn(&request, content, reserved)?;
                return Ok(None);
            }
            Command::Answer { .. } => {
                self.start_answer(&request, reserved)?;
                return Ok(None);
            }
            _ => return Ok(None),
        };
        let (handler, config) = (self.handler, self.session.config.clone());
        Ok(Some(Box::pin(async move {
            let prepare = handler.prepare_images(&message.text, &message.images, &config);
            let content = CatchUnwind(Box::pin(prepare)).await;
            Step::Images {
                request,
                reserved,
                content,
            }
        })))
    }

    /// Act on what application code returned.
    pub fn complete(
        &mut self,
        step: Step,
        frames: &mut Frames,
    ) -> Result<Option<Pending<'h>>, AdapterError> {
        match step {
            Step::Handled { request, result } => match result.unwrap_or_else(|| Err(panicked())) {
                Ok(result) => self.handled(request, result, frames),
                Err(error) => self.reply(&request, Some(error)).map(|()| None),
            },
            Step::Images {
                request,
                reserved,
                content,
            } => {
                match content.unwrap_or_else(|| Err(panicked())) {
                    Ok(content) => self.start_turn(&request, content, reserved)?,
                    Err(error) => self.reply(&request, Some(error))?,
                }
                Ok(None)
            }
            Step::Switched {
                request,
                replacement,
                catch_up,
            } => {
                self.switched(&request, replacement, catch_up)?;
                Ok(None)
            }
        }
    }

    fn handled(
        &mut self,
        mut request: Request,
        result: CommandResult,
        frames: &mut Frames,
    ) -> Result<Option<Pending<'h>>, AdapterError> {
        match result {
            CommandResult::Events(events) => {
                self.reply(&request, None)?;
                self.publish(events)?;
                Ok(None)
            }
            CommandResult::Submit(text) => {
                let agent = self.session.config.agent.as_str().into();
                request.command = Command::Submit { agent, text };
                self.submit(request)
            }
            CommandResult::Execute(execution) => self.execute(request, execution),
            CommandResult::Switch(config) => self.switch(request, *config, frames),
        }
    }

    /// Start host work in a room this view reserves. A run identity longer
    /// than terminals track would leave the view unable to show or stop it.
    fn execute(
        &mut self,
        request: Request,
        execution: CommandExecution,
    ) -> Result<Option<Pending<'h>>, AdapterError> {
        let room = self.session.config.conversation();
        let last = self.session.channel.last_run(room);
        if let Some(error) = execution.refusal(last.as_ref()) {
            return self.reply(&request, Some(error)).map(|()| None);
        }
        let Ok(reserved) = self.session.channel.reserve(room, Work::Host) else {
            let error = Rejection::busy("Cannot start another execution while busy");
            return self.reply(&request, Some(error)).map(|()| None);
        };
        self.reply(&request, None)?;
        let (channel, operation) = (self.session.channel.clone(), request.operation);
        let persist = self.session.history_writer();
        let work = execution.start(channel, &self.session.config, operation, reserved, persist);
        self.work = Some(work);
        Ok(None)
    }
}

/// Bounds and advertisement of an application command.
fn invocation(request: &Request, config: &SessionConfig) -> Result<(), Rejection> {
    match &request.command {
        Command::CompleteInput { name }
            if config.advertises(name)
                && config
                    .input_actions
                    .iter()
                    .any(|a| a.complete && a.command == *name) =>
        {
            Ok(())
        }
        Command::Search {
            name,
            search,
            query,
        } if config.advertises(name) => {
            if search.is_empty()
                || search.len() > MAX_LABEL_BYTES
                || query.len() > MAX_SEARCH_QUERY_BYTES
            {
                return Err(Rejection::invalid("Invalid or oversized search query"));
            }
            Ok(())
        }
        Command::Invoke { name, arguments } if config.advertises(name) => {
            if arguments.len() > MAX_TEXT_BYTES {
                return Err(Rejection::invalid("Command arguments exceed 64 KiB"));
            }
            Ok(())
        }
        Command::SubmitForm { name, form, values } if config.advertises(name) => {
            let oversized = form.is_empty()
                || form.len() > MAX_LABEL_BYTES
                || values.len() > MAX_FORM_FIELDS
                || values.iter().any(|(key, value)| {
                    key.len() > MAX_FORM_NAME_BYTES || value.len() > MAX_FORM_VALUE_BYTES
                });
            if oversized {
                return Err(Rejection::invalid("Invalid or oversized form submission"));
            }
            Ok(())
        }
        _ => Err(Rejection::invalid(
            "Unknown conversation or application command",
        )),
    }
}
