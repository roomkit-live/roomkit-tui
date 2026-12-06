//! Application-owned background status and read-only detail panels.
use crate::{Choice, SidebarTone};
use serde::{Deserialize, Serialize};

/// A compact status control invoking an advertised application command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BackgroundStatus {
    /// Short visible status, supplied by the host.
    pub label: String,
    /// Advertised command to invoke on click or F6.
    pub command: String,
    /// Exact host-owned argument for that command.
    pub arguments: String,
}

impl BackgroundStatus {
    /// A status whose activation invokes `command` with `arguments`.
    pub fn new(
        label: impl Into<String>,
        command: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            command: command.into(),
            arguments: arguments.into(),
        }
    }
}

/// One labelled value in a detail panel. Paths and identifiers can use monospace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelDetail {
    /// Human-readable term.
    pub label: String,
    /// Original, selectable text.
    pub value: String,
    /// Display technical values in a fixed-width font.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub monospace: bool,
}

impl PanelDetail {
    /// A plain label and value.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            monospace: false,
        }
    }

    /// Use a fixed-width font for the value.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.monospace = true;
        self
    }
}

/// One readable block of a detail panel, with an optional status indicator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PanelSection {
    /// Heading for the section.
    pub title: String,
    /// Plain text that may contain line breaks.
    pub body: String,
    /// Optional structured equivalent of the section body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<PanelDetail>,
    /// Semantic status of this section.
    pub tone: SidebarTone,
}

impl PanelSection {
    /// Create a section carrying a plain-text description.
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            details: Vec::new(),
            tone: SidebarTone::Neutral,
        }
    }
    /// Create a section with the same content in structured and plain-text form.
    pub fn from_details(title: impl Into<String>, details: Vec<PanelDetail>) -> Self {
        let body = details
            .iter()
            .map(|d| format!("{}: {}", d.label, d.value))
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            details,
            ..Self::new(title, body)
        }
    }

    /// Set a status without prescribing a color.
    #[must_use]
    pub fn with_tone(mut self, tone: SidebarTone) -> Self {
        self.tone = tone;
        self
    }
}

/// Read-only information and explicit host actions, independent of any tool domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PanelSpec {
    /// Opaque identity; updates cannot reopen a dismissed or replaced panel.
    pub id: String,
    /// Advertised application command receiving action values.
    pub command: String,
    /// Panel heading.
    pub title: String,
    /// Bounded plain text, never interpreted as executable terminal controls.
    pub body: String,
    /// Structured alternative to the plain body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<PanelSection>,
    /// When the collection is empty, this heading accompanies the explanation in `body`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_title: Option<String>,
    /// Selectable actions; choosing one sends its exact value to the command.
    pub actions: Vec<Choice>,
    /// Argument sent when the user dismisses the panel, for host-side cleanup.
    pub dismiss: String,
}

impl PanelSpec {
    /// A panel without actions; dismissing it sends an empty argument.
    pub fn new(
        id: impl Into<String>,
        command: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            command: command.into(),
            title: title.into(),
            body: body.into(),
            sections: Vec::new(),
            empty_title: None,
            actions: Vec::new(),
            dismiss: String::new(),
        }
    }

    /// Present the body as independently titled sections when supported.
    #[must_use]
    pub fn with_sections(mut self, sections: Vec<PanelSection>) -> Self {
        self.sections = sections;
        self
    }

    /// Describe an empty collection while keeping the explanation readable by plain-text clients.
    #[must_use]
    pub fn with_empty_state(
        mut self,
        title: impl Into<String>,
        explanation: impl Into<String>,
    ) -> Self {
        self.empty_title = Some(title.into());
        self.body = explanation.into();
        self
    }

    /// Set the selectable actions.
    #[must_use]
    pub fn with_actions(mut self, actions: Vec<Choice>) -> Self {
        self.actions = actions;
        self
    }

    /// Set the argument sent when the user dismisses the panel.
    #[must_use]
    pub fn with_dismiss(mut self, dismiss: impl Into<String>) -> Self {
        self.dismiss = dismiss.into();
        self
    }
}
