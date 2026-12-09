//! A message sent while the agent's turn runs (RMK-1161). The agent steers
//! its room's turns, so RoomKit hands the message to that turn, which reads
//! it at its next step. Should the turn no longer read its queue, the
//! message waits a turn of its own after it, which this view can stop and
//! the host hears start (RMK-1232). Only a turn of this view's agent,
//! streamed to this console and not being interrupted, takes a message this
//! way; anything else in the room keeps the message busy, as before.
//!
//! RoomKit hands a running turn only its own author's next messages. Where
//! the host says the view steers any turn
//! (`SessionConfig::can_steer_any_turn`), the view hands the message to the
//! running turn itself and stores it as the room's record.

use std::sync::Arc;

use roomkit::model::{
    ChannelType, EventContent, EventSource, EventStatus, InboundMessage, InjectMessage,
    ParticipantId, RoomEvent, TextContent,
};
use roomkit::{
    CommitEventOptions, ConversationStore, InboundResult, ProcessInboundOptions, RoomKit,
    SteerOptions,
};
use roomkit_tui_protocol::{Command, Event, MessageId, OperationId, Rejection, Request, RunId};

use super::serve::View;
use super::turn;
use super::verdict::{self, Settled, Verdict};
use super::{AdapterError, CommandHandler, SessionConfig};
use crate::activity::Active;
use crate::cancellation::{self, Receiver};
use crate::execution::Interrupter;
use crate::{ConversationChannel, SessionLifecycle, TurnOutcome, projection};

/// The turns of steered messages this view can stop at once: each lasts
/// until its message's delivery ends.
const MAX_STEERING: usize = 16;

impl<S: ConversationStore, H: CommandHandler> View<'_, S, H> {
    /// The turn `request` may go to, refused a reservation because a turn
    /// holds the room: for a message to an agent that steers its room's
    /// turns, that agent's run streamed to this console, unless it is being
    /// interrupted.
    pub(super) fn steering_target(&self, request: &Request) -> Option<RunId> {
        let (channel, config) = (&self.session.channel, &self.session.config);
        if !matches!(request.command, Command::Submit { .. })
            || !agent_steers(&self.session.kit, config)
        {
            return None;
        }
        let room = config.conversation();
        let run = channel.approvals.live_run(room, config.agent.as_str())?;
        // Being stopped, it reads nothing more.
        (!channel.stopping.contains(room, &run)).then_some(run)
    }

    /// Accept the validated message for the turn `run`.
    pub(super) fn steer(&mut self, request: &Request, run: RunId) -> Result<(), AdapterError> {
        let Command::Submit { text, .. } = &request.command else {
            return Ok(());
        };
        self.steering.retain(Interrupter::is_live);
        if self.steering.len() >= MAX_STEERING {
            // Each steered message keeps its own turn stoppable.
            let error = Rejection::busy("Too many messages are waiting for the running turn");
            return self.reply(request, Some(error));
        }
        // Held before the reply: `idle` waits for the message from then on.
        let active = self
            .session
            .channel
            .activity
            .enter(self.session.config.conversation());
        let (control, controls) = cancellation::connection();
        self.steering.push(Interrupter::Engine(control));
        self.reply(request, None)?;
        let steer = Steer {
            kit: self.session.kit.clone(),
            channel: self.session.channel.clone(),
            config: self.session.config.clone(),
            lifecycle: self.session.lifecycle.clone(),
            operation: request.operation.clone(),
            turn: run,
            controls,
            _active: active,
        };
        tokio::spawn(steer.run(text.clone()));
        Ok(())
    }
}

/// Whether the view's agent steers its room's turns, as its registered
/// channel says (`AiChannelOptions::steer_room_turns`). Any other agent
/// would run a message's turn beside the running one.
pub(super) fn agent_steers<S: ConversationStore>(kit: &RoomKit<S>, config: &SessionConfig) -> bool {
    kit.get_channel(&config.agent)
        .is_some_and(|agent| agent.steers_room_turns())
}

struct Steer<S: ConversationStore> {
    kit: RoomKit<S>,
    channel: ConversationChannel,
    config: SessionConfig,
    lifecycle: Option<Arc<dyn SessionLifecycle>>,
    operation: OperationId,
    /// The turn the message is handed to.
    turn: RunId,
    /// Interruptions of the message's own turn, should it get one.
    controls: Receiver,
    _active: Active,
}

impl<S: ConversationStore> Steer<S> {
    /// Admit the message as the host admits every message, deliver it, and
    /// tell the host how it ended. Handed to the running turn, it starts no
    /// turn: no `started`. Given a turn of its own, the stream carrying that
    /// turn calls `started` before its first read (`own_turns`).
    async fn run(mut self, text: String) {
        let content = EventContent::from(TextContent::new(text));
        let outcome = match self.admit(&content).await {
            Ok(()) => self.deliver(content).await,
            Err(refusal) => {
                self.notice(&refusal.message);
                TurnOutcome::Blocked
            }
        };
        if let Some(lifecycle) = &self.lifecycle {
            lifecycle
                .finished(&self.config, &self.operation, outcome)
                .await;
        }
    }

    async fn admit(&self, content: &EventContent) -> Result<(), Rejection> {
        match &self.lifecycle {
            Some(lifecycle) => {
                lifecycle
                    .admit(&self.config, &self.operation, content)
                    .await
            }
            None => Ok(()),
        }
    }

    async fn deliver(&mut self, content: EventContent) -> TurnOutcome {
        let key = turn::idempotency_key(&self.config, &self.channel, &self.operation);
        // One view at a time commits a message it may hand over in a room,
        // by either way: the same operation sent twice at once is handed once.
        let handing = if self.config.can_steer_any_turn {
            let room = self.config.conversation();
            Some(self.channel.handing_over.of(room).await)
        } else {
            None
        };
        if handing.is_some() && self.hand_over(&content, &key).await {
            return self.record(content, key).await;
        }
        // Its own turn, should it get one, starts as any turn.
        let _own_turn = self.lifecycle.clone().map(|lifecycle| {
            let (config, operation) = (self.config.clone(), self.operation.clone());
            self.channel
                .own_turns
                .expect(&key, lifecycle, config, operation)
        });
        let admitted = self.enter(content, key).await;
        drop(handing);
        let verdict = match admitted {
            Ok(admitted) => self.settle(admitted).await,
            Err(error) => Verdict::refused(&self.channel, &error),
        };
        verdict.tell(&self.channel, self.config.conversation());
        // Decisions taken in the message's own turn are kept, as a turn's.
        let stored = crate::approval_history::persist(&self.kit, &self.channel, &self.config);
        if stored.await.is_err() {
            self.notice("Decision accepted, but its history could not be saved. This does not change tool execution.");
        }
        verdict.ended()
    }

    /// Send the message into the room under `key`, RoomKit's way: admitted
    /// once committed, its delivery to come.
    async fn enter(
        &self,
        content: EventContent,
        key: String,
    ) -> Result<InboundResult, roomkit::RoomKitError> {
        let (channel, config) = (&self.channel, &self.config);
        let mut message = InboundMessage::new(channel.id().clone(), &config.sender, content);
        message.addressed_to = Some(vec![config.agent.clone()]);
        message.idempotency_key = Some(key);
        let options = ProcessInboundOptions {
            room_id: Some(config.room.clone()),
            organization_id: config.organization.clone(),
            defer_delivery: true,
        };
        self.kit.process_inbound(message, options).await
    }

    /// Show the committed message, say which turn it went to, and wait for
    /// its delivery, which a turn of its own may extend: judged as any turn.
    async fn settle(&mut self, admitted: InboundResult) -> Verdict {
        let room = self.config.conversation().to_owned();
        let (false, Some(row)) = (admitted.blocked, admitted.event.clone()) else {
            return Verdict::judge(
                &Settled::now(admitted),
                self.config.agent.as_str(),
                |error| verdict::explained(&self.channel, &room, None, error),
            );
        };
        self.channel.row(&row);
        let event = Event::MessageSteered {
            conversation: room.as_str().into(),
            message: MessageId::new(row.id.to_string()),
            run: self.turn.clone(),
        };
        self.channel.publish(&room, event);
        // The run a turn of its own would be, which Esc may stop.
        let own = projection::run_id(&self.config.agent, &row.id);
        let (channel, controls) = (&self.channel, &mut self.controls);
        let settled = Settled::wait(admitted, own.clone(), &room, channel, controls).await;
        turn::publish_usage(&self.kit, &self.channel, &self.config, &row).await;
        let explain = |error: &roomkit::model::ErrorRecord| {
            verdict::explained(&self.channel, &room, Some(&own), error)
        };
        Verdict::judge(&settled, self.config.agent.as_str(), explain).heard_from(
            &self.channel,
            &room,
            Some(&own),
        )
    }

    /// Hand the message keyed `key` to the agent's running turn, whoever
    /// wrote the message that turn answers: whether a loop took it, which
    /// then reads it at its next stop, as its text. A message no loop takes
    /// goes RoomKit's way, and so does an operation sent again, which
    /// RoomKit answers as the replay it is.
    async fn hand_over(&self, content: &EventContent, key: &str) -> bool {
        let text = roomkit_core::rules::transcoding::text_of(content);
        if text.is_empty() {
            return false;
        }
        let (channel, config) = (&self.channel, &self.config);
        // Unknown, the key is taken as held: RoomKit reads it itself.
        let held = self.kit.store();
        let held = held.check_idempotency(&config.room, key, Some(channel.id()));
        if held.await.unwrap_or(true) {
            return false;
        }
        let options = SteerOptions {
            turn_id: None,
            organization_id: config.organization.clone(),
        };
        let directive = InjectMessage::new(text);
        let reached = self
            .kit
            .steer(&config.room, &config.agent, directive, options);
        matches!(reached.await, Ok(reached) if reached > 0)
    }

    /// Store the message the running turn took, under `key`, as the
    /// person's message to the agent, delivered, and show it. A record opens
    /// no turn and runs no hook.
    async fn record(&self, content: EventContent, key: String) -> TurnOutcome {
        let (channel, config) = (&self.channel, &self.config);
        let mut source = EventSource::new(channel.id().clone(), ChannelType::WEBSOCKET);
        source.participant_id = ParticipantId::new(config.sender.clone()).ok();
        let mut row = RoomEvent::new(config.room.clone(), source, content);
        row.status = EventStatus::Delivered;
        row.addressed_to = Some(vec![config.agent.clone()]);
        row.idempotency_key = Some(key);
        let options = CommitEventOptions {
            organization_id: config.organization.clone(),
        };
        let Ok(row) = self.kit.commit_event(&config.room, row, options).await else {
            self.notice("The running turn received this message, but it could not be saved to the conversation.");
            return TurnOutcome::Failed;
        };
        channel.row(&row);
        let room = config.conversation();
        let event = Event::MessageSteered {
            conversation: room.into(),
            message: MessageId::new(row.id.to_string()),
            run: self.turn.clone(),
        };
        channel.publish(room, event);
        TurnOutcome::Completed
    }

    fn notice(&self, text: &str) {
        let room = self.config.conversation();
        let event = Event::Notice {
            error: true,
            conversation: room.into(),
            text: text.into(),
        };
        self.channel.publish(room, event);
    }
}
