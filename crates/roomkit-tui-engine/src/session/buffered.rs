//! Run boundaries a turn reports itself when the channel is not streaming.

use roomkit_tui_protocol::{Event, RunId, RunOutcome};

use crate::ConversationChannel;

/// A run announced by the turn itself when the channel is not streaming.
/// Dropped unfinished, as when the turn panics, it reports a failure.
pub(super) struct Buffered<'a> {
    channel: &'a ConversationChannel,
    room: &'a str,
    run: Option<RunId>,
}

impl<'a> Buffered<'a> {
    pub(super) fn start(
        channel: &'a ConversationChannel,
        room: &'a str,
        run: Option<RunId>,
    ) -> Self {
        if let Some(run) = &run {
            let started = Event::RunStarted {
                conversation: room.into(),
                run: run.clone(),
                answers: None,
            };
            channel.publish(room, started);
        }
        Self { channel, room, run }
    }

    /// Publish the same ending as the operation when no stream reports the run.
    pub(super) fn finish(mut self, verdict: &super::verdict::Verdict) {
        let Some(run) = self.run.take() else {
            return;
        };
        if let Some(end) = &verdict.ending {
            end.report(self.channel, self.room, &run);
        }
        self.end(run, verdict.outcome);
    }

    fn end(&self, run: RunId, outcome: RunOutcome) {
        let event = Event::RunFinished {
            conversation: self.room.into(),
            run,
            outcome,
        };
        self.channel.publish(self.room, event);
    }
}

impl Drop for Buffered<'_> {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            self.end(run, RunOutcome::Failed);
        }
    }
}
