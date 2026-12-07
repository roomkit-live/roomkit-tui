//! What a host offers the composer: commands, choices, modes and prefixes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::limits::{MAX_LABEL_BYTES, MAX_MODE_DESCRIPTION_BYTES, MAX_MODE_LABEL_BYTES, MAX_MODES};

/// A host command advertised to the input composer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CommandSpec {
    /// Command name without its leading slash; one whitespace-free word.
    pub name: String,
    /// Short human-readable help.
    pub description: String,
    /// Button label when this is the host's next setup step in an empty conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_label: Option<String>,
    /// Argument hint, such as `[model]`.
    pub arguments: String,
    /// Optional first-argument choices supplied by the host.
    pub choices: Vec<String>,
}

impl CommandSpec {
    /// A command without arguments or choices.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            arguments: String::new(),
            choices: Vec::new(),
            setup_label: None,
        }
    }

    /// Set the argument hint, such as `[model]`.
    #[must_use]
    pub fn with_arguments(mut self, arguments: impl Into<String>) -> Self {
        self.arguments = arguments.into();
        self
    }

    /// Set the first-argument choices offered by completion.
    #[must_use]
    pub fn with_choices(mut self, choices: Vec<String>) -> Self {
        self.choices = choices;
        self
    }
}

/// Human-readable columns for a saved agent in a profile catalogue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfileSummary {
    /// Group heading, such as “Project agents” or “Global agents”.
    pub group: String,
    /// The agent's purpose, if supplied.
    pub purpose: String,
    /// Display name of the selected model.
    pub model: String,
    /// Display name of the connection serving the model.
    pub connection: String,
}

impl AgentProfileSummary {
    /// Whether these display fields fit within a choice's secondary-text limits.
    pub fn fits(&self) -> bool {
        [&self.group, &self.purpose, &self.model, &self.connection]
            .iter()
            .all(|field| field.len() <= 512)
    }
}

/// Display fields for a saved provider connection. Authentication is a method label only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfileSummary {
    /// Provider, subscription or local runtime name.
    pub kind: String,
    /// Display address of the service, or where a local model runs.
    pub endpoint: String,
    /// How credentials are supplied, without credential values.
    pub authentication: String,
}

/// How to present a host action in a model library. Action values remain opaque.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ModelLibraryEntry {
    /// A catalogue to browse, paired with its related actions by provider brand.
    Source {
        /// Display name of the catalogue.
        name: String,
        /// Runtime or model format.
        runtime: String,
        /// Whether this installation can browse this catalogue.
        available: bool,
    },
    /// Open installed models for this source.
    Installed,
    /// Broaden the source's search.
    SearchAll,
    /// Open transfers.
    Transfers,
    /// Navigate back without selecting a model.
    Back,
    /// Open the catalogue from an installed-model list.
    Browse,
    /// A searchable repository, model variant or installed checkpoint.
    Item {
        /// Compact human-readable name.
        name: String,
        /// Publisher, capabilities or file information.
        detail: String,
        /// Size or download count when supplied.
        metric: String,
        /// Availability or the action triggered by selection.
        status: String,
    },
    /// Unrecognized presentation from a newer host.
    #[serde(other)]
    Unknown,
}

impl ModelLibraryEntry {
    /// Whether the display fields fit the limit for secondary text.
    pub fn fits(&self) -> bool {
        match self {
            Self::Source { name, runtime, .. } => name.len() <= 512 && runtime.len() <= 512,
            Self::Item {
                name,
                detail,
                metric,
                status,
            } => [name, detail, metric, status]
                .iter()
                .all(|s| s.len() <= 512),
            _ => true,
        }
    }
}

/// Presentation of an action within a settings page. The command and its value remain authoritative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SettingRole {
    /// An action above the scrolling contents.
    Toolbar,
    /// Refresh this catalogue in place from a toolbar control.
    Refresh,
    /// Return to the parent screen.
    Back,
    /// Removal or another destructive action.
    Destructive,
    /// A setting or configuration entry.
    #[default]
    #[serde(other)]
    Row,
}

/// Group, action placement and short state supplied by the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SettingEntry {
    /// Section heading.
    pub group: String,
    /// Presentation of this action.
    pub role: SettingRole,
    /// Optional state such as Enabled or Disconnected.
    pub status: String,
    /// The current value when this row switches a setting on or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// When present, the switch invokes this argument and the row opens its original choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_action: Option<String>,
}

/// An application-owned choice: its display text is separate from its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Choice {
    /// Opaque argument passed back to the advertised command.
    pub value: String,
    /// Human-readable primary label.
    pub label: String,
    /// Secondary context, such as a date or summary.
    pub description: String,
    /// Last activity of a conversation, in Unix milliseconds, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_ms: Option<i64>,
    /// Optional structured display information. The opaque choice value still owns the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_profile: Option<Box<AgentProfileSummary>>,
    /// Optional identifier for a locally bundled provider mark on a connection or setup action.
    /// Frontends ignore unrecognized identifiers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_brand: Option<String>,
    /// Optional settings page presentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<Box<SettingEntry>>,
    /// Optional model library presentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_library: Option<Box<ModelLibraryEntry>>,
    /// Optional provider catalogue columns for a saved connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_profile: Option<Box<ProviderProfileSummary>>,
}

impl Choice {
    /// A value and its label, without secondary text.
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: String::new(),
            last_activity_ms: None,
            agent_profile: None,
            provider_profile: None,
            provider_brand: None,
            model_library: None,
            setting: None,
        }
    }

    /// Group this choice and optionally show its current state.
    #[must_use]
    pub fn with_setting(
        mut self,
        group: impl Into<String>,
        role: SettingRole,
        status: impl Into<String>,
    ) -> Self {
        self.setting = Some(Box::new(SettingEntry {
            group: group.into(),
            role,
            status: status.into(),
            checked: None,
            switch_action: None,
        }));
        self
    }

    /// Present an on/off choice while keeping its original command argument.
    #[must_use]
    pub fn with_setting_switch(mut self, group: impl Into<String>, checked: bool) -> Self {
        self.setting = Some(Box::new(SettingEntry {
            group: group.into(),
            role: SettingRole::Row,
            status: if checked { "Enabled" } else { "Disabled" }.into(),
            checked: Some(checked),
            switch_action: None,
        }));
        self
    }

    /// Add a separate switch to a settings row that opens details.
    #[must_use]
    pub fn with_inline_switch(mut self, argument: impl Into<String>, checked: bool) -> Self {
        if let Some(setting) = &mut self.setting {
            setting.checked = Some(checked);
            setting.switch_action = Some(argument.into());
        }
        self
    }

    /// Whether the optional catalogue data fits the display field limits.
    pub fn profile_details_fit(&self) -> bool {
        self.setting.as_ref().is_none_or(|s| {
            s.group.len() <= 128
                && s.status.len() <= 128
                && s.switch_action.as_ref().is_none_or(|v| v.len() <= 1024)
        }) && self
            .model_library
            .as_deref()
            .is_none_or(ModelLibraryEntry::fits)
            && self.provider_brand.as_ref().is_none_or(|s| s.len() <= 64)
            && self
                .agent_profile
                .as_deref()
                .is_none_or(AgentProfileSummary::fits)
            && self.provider_profile.as_deref().is_none_or(|p| {
                [&p.kind, &p.endpoint, &p.authentication]
                    .iter()
                    .all(|field| field.len() <= 512)
            })
    }

    /// Set the presentation for a model library action.
    #[must_use]
    pub fn with_model_library(mut self, entry: ModelLibraryEntry) -> Self {
        self.model_library = Some(Box::new(entry));
        self
    }

    /// Associate this choice with a known provider mark.
    #[must_use]
    pub fn with_provider_brand(mut self, brand: impl Into<String>) -> Self {
        self.provider_brand = Some(brand.into());
        self
    }

    /// Set the secondary context.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

/// Host-defined interaction modes. Their meaning and policy belong to the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModeState {
    /// Advertised command that accepts a mode's opaque value.
    pub command: String,
    /// Host-confirmed selected value.
    pub selected: String,
    /// Modes in keyboard cycling order.
    pub choices: Vec<Choice>,
}

impl ModeState {
    /// Modes cycled through `command`, with `selected` confirmed by the host.
    pub fn new(
        command: impl Into<String>,
        selected: impl Into<String>,
        choices: Vec<Choice>,
    ) -> Self {
        Self {
            command: command.into(),
            selected: selected.into(),
            choices,
        }
    }

    /// Whether a terminal accepts these modes beside `commands`: their command
    /// is advertised, the choices are bounded, distinct and non-empty, and the
    /// selected value is one of them. A terminal ignores a mode change that
    /// does not fit and refuses a snapshot whose mode does not.
    pub fn fits(&self, commands: &[CommandSpec]) -> bool {
        let mut values = BTreeSet::new();
        commands.iter().any(|command| command.name == self.command)
            && !self.choices.is_empty()
            && self.choices.len() <= MAX_MODES
            && self.choices.iter().all(|choice| {
                !choice.value.is_empty()
                    && choice.value.len() <= MAX_LABEL_BYTES
                    && choice.label.len() <= MAX_MODE_LABEL_BYTES
                    && choice.description.len() <= MAX_MODE_DESCRIPTION_BYTES
                    && choice.profile_details_fit()
                    && values.insert(&choice.value)
            })
            && values.contains(&self.selected)
    }
}

/// A composer prefix invoking an advertised host command, without a model call.
/// The host owns the meaning and execution policy. A leading backslash escapes
/// an advertised prefix into ordinary message text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct InputAction {
    /// One character that is neither alphanumeric, whitespace, a control nor
    /// the `\` escape, distinct from the terminal command prefix.
    pub prefix: char,
    /// Advertised command receiving the remaining text verbatim.
    pub command: String,
    /// Whether the host offers first-argument choices on demand for this prefix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
    /// Short input-mode guidance supplied by the application.
    pub description: String,
}

impl InputAction {
    /// A prefix that sends the remaining composer text to `command`.
    pub fn new(prefix: char, command: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            prefix,
            complete: false,
            command: command.into(),
            description: description.into(),
        }
    }

    /// Offer a selector while the person types the first argument.
    #[must_use]
    pub fn with_completion(mut self) -> Self {
        self.complete = true;
        self
    }
}
