//! Publish the same run status and continuation notice for streamed and stored loop endings.
use roomkit::model::RoomEvent;
use roomkit_tui_protocol::{Event, RunId, RunOutcome, RunStopReason};

use crate::ConversationChannel;

pub(crate) struct LoopEnd {
    outcome: RunOutcome,
    reason: Option<RunStopReason>,
    notice: Option<&'static str>,
}

impl LoopEnd {
    pub(crate) fn from_row(row: &RoomEvent) -> Option<Self> {
        row.metadata
            .get("loop_end_reason")?
            .as_str()
            .map(Self::from_reason)
    }

    pub(crate) fn from_reason(reason: &str) -> Self {
        use RunStopReason::{NoFinalAnswer, TokenLimit, ToolRoundLimit};
        let (outcome, reason, notice) = match reason {
            "completed" => (RunOutcome::Completed, None, None),
            "cancelled" => (RunOutcome::Interrupted, None, None),
            "max_rounds" => (
                RunOutcome::Failed,
                Some(ToolRoundLimit),
                Some(
                    "Tool round limit reached. Completed actions are retained; send a message to continue.",
                ),
            ),
            "truncated" => (
                RunOutcome::Failed,
                Some(TokenLimit),
                Some(
                    "The model stopped at its output or context limit. Send a message to continue.",
                ),
            ),
            "empty_response" => (
                RunOutcome::Failed,
                Some(NoFinalAnswer),
                Some(
                    "The model returned no final answer after using tools. Send a message to continue.",
                ),
            ),
            _ => (
                RunOutcome::Failed,
                None,
                Some(
                    "The model execution failed after partial work. Completed actions are retained.",
                ),
            ),
        };
        Self {
            outcome,
            reason,
            notice,
        }
    }

    pub(crate) fn report(
        self,
        channel: &ConversationChannel,
        room: &str,
        run: &RunId,
    ) -> RunOutcome {
        if let Some(reason) = self.reason {
            channel.publish(
                room,
                Event::RunStopReason {
                    conversation: room.into(),
                    run: run.clone(),
                    reason,
                },
            );
        }
        if let Some(text) = self.notice {
            channel.publish(
                room,
                Event::Notice {
                    conversation: room.into(),
                    text: text.into(),
                },
            );
        }
        self.outcome
    }
}
