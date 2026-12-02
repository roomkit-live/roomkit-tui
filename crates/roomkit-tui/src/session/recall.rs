//! Rebuild input recall from the selected person's persisted conversation messages.

use roomkit_tui_protocol::{Item, Snapshot};

use super::Session;

impl Session {
    /// Recall the preceding input, or move forward toward the unfinished draft.
    pub fn recall_input(&mut self, previous: bool) {
        if previous {
            self.editor.history_previous();
        } else {
            self.editor.history_next();
        }
        self.refresh_menu();
    }

    /// Whether the editor is browsing whole entries, including multiline messages.
    pub fn browsing_inputs(&self) -> bool {
        self.editor.is_browsing_history()
    }

    /// Record the current input after dispatch without clearing a native text field.
    pub fn remember_input(&mut self) {
        self.editor.remember_input();
    }

    /// Whether the current input is a recalled message with literal command prefixes.
    pub fn draft_is_literal(&self) -> bool {
        self.editor.is_restored_input()
    }

    /// Restore or edit a literal message without turning its leading prefix into a command.
    pub fn set_message_draft(&mut self, text: impl Into<String>) {
        self.editor.set_message(text.into());
        self.refresh_menu();
    }

    pub(super) fn restore_input_history(&mut self, snapshot: &Snapshot) {
        if self.snapshot.as_ref().is_some_and(|old| {
            old.conversation == snapshot.conversation && old.local_actor == snapshot.local_actor
        }) {
            return;
        }
        let entries = snapshot.items.iter().filter_map(|item| match item {
            Item::Message(message) if Some(&message.actor) == snapshot.local_actor.as_ref() => {
                Some(message.text.clone())
            }
            _ => None,
        });
        self.editor.replace_history(entries);
    }
}
