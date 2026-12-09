//! Publish the same run status and continuation notice for streamed and stored loop endings.
use roomkit::model::RoomEvent;
use roomkit_tui_protocol::{Event, RunId, RunOutcome, RunStopReason};

use crate::ConversationChannel;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LoopEnd {
    pub(crate) outcome: RunOutcome,
    reason: Option<RunStopReason>,
    /// The code and the built-in words of its notice.
    notice: Option<(&'static str, &'static str)>,
}

impl LoopEnd {
    /// The addressed agent can end a turn without producing a final timeline row.
    pub(crate) fn for_agent(result: &roomkit::InboundResult, agent: &str) -> Option<Self> {
        result
            .response_metadata
            .get("turns")
            .and_then(|turns| {
                turns
                    .get(agent)?
                    .get("loop_end_reason")?
                    .as_str()
                    .map(Self::from_reason)
            })
            .or_else(|| {
                result
                    .response_events
                    .iter()
                    .rev()
                    .filter(|row| row.source.channel_id.as_str() == agent)
                    .find_map(Self::from_row)
            })
    }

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
                Some((
                    "tool_round_limit",
                    "Tool round limit reached. Completed actions are retained; send a message to continue.",
                )),
            ),
            "truncated" => (
                RunOutcome::Failed,
                Some(TokenLimit),
                Some((
                    "token_limit",
                    "The model stopped at its output or context limit. Send a message to continue.",
                )),
            ),
            "empty_response" => (
                RunOutcome::Failed,
                Some(NoFinalAnswer),
                Some((
                    "no_final_answer",
                    "The model returned no final answer. Send a message to continue.",
                )),
            ),
            _ => (
                RunOutcome::Failed,
                None,
                Some((
                    "execution_incomplete",
                    "The model execution failed after partial work. Completed actions are retained.",
                )),
            ),
        };
        Self {
            outcome,
            reason,
            notice,
        }
    }

    pub(crate) fn report(
        &self,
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
        if let Some((code, text)) = self.notice {
            channel.publish(
                room,
                Event::Notice {
                    error: true,
                    conversation: room.into(),
                    text: channel.worded(code, || text.into()),
                },
            );
        }
        self.outcome
    }
}
