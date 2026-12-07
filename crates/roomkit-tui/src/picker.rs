use std::time::Duration;

use roomkit_tui_protocol::{Choice, Command, RequestId, SearchSpec, SettingRole};

use crate::{editor::Editor, session::bounded};

/// Pause after the last edit before a search sends its query.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(250);

/// A picker whose host answers each query, instead of a local filter.
#[derive(Clone, Debug)]
pub(crate) struct Search {
    id: String,
    placeholder: String,
    /// The query changed since it was last scheduled.
    edited: bool,
    /// When the current query is due to be sent.
    due: Option<Duration>,
    /// The latest query sent, which alone may fill the results.
    latest: Option<(RequestId, String)>,
    /// The latest query is still unanswered.
    waiting: bool,
    error: Option<String>,
}

/// A host-owned choice catalogue with a local filter and keyboard selection.
/// Filtering never changes the application's opaque values.
#[derive(Clone, Debug)]
pub struct ChoicePicker {
    /// Advertised command to invoke when an entry is confirmed.
    pub(crate) command: String,
    /// Selector heading supplied by the application.
    pub(crate) title: String,
    /// Current filter, independent of the conversation draft.
    pub(crate) filter: Editor,
    /// Index into the currently filtered matches.
    pub(crate) selected: usize,
    pub(crate) pending: Option<RequestId>,
    choices: Vec<Choice>,
    search: Option<Search>,
}

pub(crate) fn bounded_choices(choices: Vec<Choice>) -> Vec<Choice> {
    choices
        .into_iter()
        .take(500)
        .filter(|choice| choice.value.len() <= 1024)
        .map(|mut choice| {
            choice.label = bounded(&choice.label, 256);
            choice.description = bounded(&choice.description, 512);
            choice.setting = choice.setting.filter(|s| {
                s.group.len() <= 128
                    && s.status.len() <= 128
                    && s.switch_action.as_ref().is_none_or(|v| v.len() <= 1024)
            });
            choice.model_library = choice.model_library.filter(|entry| entry.fits());
            choice.provider_brand = choice.provider_brand.filter(|brand| brand.len() <= 64);
            if let Some(profile) = &mut choice.agent_profile {
                for field in [
                    &mut profile.group,
                    &mut profile.purpose,
                    &mut profile.model,
                    &mut profile.connection,
                ] {
                    *field = bounded(field, 512);
                }
            }
            if let Some(profile) = &mut choice.provider_profile {
                for field in [
                    &mut profile.kind,
                    &mut profile.endpoint,
                    &mut profile.authentication,
                ] {
                    *field = bounded(field, 512);
                }
            }
            choice
        })
        .collect()
}

impl ChoicePicker {
    pub(crate) fn new(command: String, title: String, choices: Vec<Choice>) -> Self {
        Self {
            command,
            title: bounded(&title, 256),
            choices: bounded_choices(choices),
            filter: Editor::default(),
            selected: 0,
            pending: None,
            search: None,
        }
    }

    pub(crate) fn keeps_open(&self, argument: &str) -> bool {
        self.choices.iter().any(|c| {
            c.setting.as_ref().is_some_and(|s| {
                s.switch_action.as_deref() == Some(argument)
                    || (c.value == argument && s.role == SettingRole::Refresh)
            })
        })
    }

    /// Whether the host is replacing the entries of the open settings catalogue.
    pub fn refreshes(&self, command: &str, choices: &[Choice]) -> bool {
        let has_refresh = |cs: &[Choice]| {
            cs.iter().any(|c| {
                c.setting
                    .as_ref()
                    .is_some_and(|s| s.role == SettingRole::Refresh)
            })
        };
        self.command == command
            && !self.is_search()
            && has_refresh(&self.choices)
            && has_refresh(choices)
    }

    pub(crate) fn refresh(&mut self, title: &str, choices: Vec<Choice>) {
        let selected = self.entries().get(self.selected).map(|c| c.value.clone());
        self.title = bounded(title, 256);
        self.choices = bounded_choices(choices);
        let entries = self.entries();
        self.selected = entries
            .iter()
            .position(|c| Some(&c.value) == selected.as_ref())
            .unwrap_or_else(|| self.selected.min(entries.len().saturating_sub(1)));
    }

    /// A search answered by its host, which sends its opening query at once.
    pub(crate) fn search(spec: SearchSpec) -> Self {
        let mut filter = Editor::default();
        filter.insert(&bounded(&spec.query, 256));
        Self {
            command: spec.command,
            title: bounded(&spec.title, 256),
            filter,
            selected: 0,
            pending: None,
            choices: Vec::new(),
            search: Some(Search {
                id: spec.id,
                placeholder: bounded(&spec.placeholder, 256),
                edited: false,
                due: Some(Duration::ZERO),
                latest: None,
                waiting: false,
                error: None,
            }),
        }
    }

    /// Matching choices in host order, searchable by label, description or value.
    /// Advertised command receiving the chosen value.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// Selector heading.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Text typed to filter the choices.
    pub fn filter(&self) -> &str {
        self.filter.text()
    }

    /// Index of the highlighted entry among [`Self::entries`].
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Whether the host answers what is typed, rather than a local filter.
    pub fn is_search(&self) -> bool {
        self.search.is_some()
    }

    /// Hint for an empty search query.
    pub fn placeholder(&self) -> &str {
        self.search
            .as_ref()
            .map_or("", |search| &search.placeholder)
    }

    /// Whether the results do not answer what is typed yet: the query waits
    /// for a pause in typing or for the host's answer.
    pub fn searching(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| search.edited || search.due.is_some() || search.waiting)
    }

    /// Why the host refused the latest query.
    pub fn search_error(&self) -> Option<&str> {
        self.search.as_ref()?.error.as_deref()
    }

    /// Record an edit of the filter: the selection starts over, and a search
    /// sends the new query after a pause.
    pub(crate) fn filter_changed(&mut self) {
        self.selected = 0;
        if let Some(search) = &mut self.search {
            search.edited = true;
        }
    }

    /// The query to send at `now`, once typing paused for [`SEARCH_DEBOUNCE`].
    pub(crate) fn search_query(&mut self, now: Duration) -> Option<Command> {
        let search = self.search.as_mut()?;
        if std::mem::take(&mut search.edited) {
            search.due = Some(now + SEARCH_DEBOUNCE);
        }
        if search.due.is_none_or(|due| due > now) {
            return None;
        }
        search.due = None;
        let query = self.filter.text();
        if search
            .latest
            .as_ref()
            .is_some_and(|(_, sent)| sent == query && search.error.is_none())
        {
            return None;
        }
        Some(Command::Search {
            name: self.command.clone(),
            search: search.id.as_str().into(),
            query: query.into(),
        })
    }

    /// The connection took a query: only its answer may fill the results.
    pub(crate) fn searched(&mut self, request: RequestId, search: &str, query: &str) {
        if let Some(state) = self.search.as_mut().filter(|state| state.id == search) {
            state.latest = Some((request, query.to_owned()));
            state.waiting = true;
            state.error = None;
        }
    }

    /// Show `choices` if they answer the latest query of this search.
    pub(crate) fn answered(&mut self, request: RequestId, search: &str, choices: Vec<Choice>) {
        if let Some(state) = self.search.as_mut().filter(|state| {
            state.id == search && state.latest.as_ref().is_some_and(|(id, _)| *id == request)
        }) {
            state.waiting = false;
            self.choices = bounded_choices(choices);
            self.selected = 0;
        }
    }

    /// The host refused `request`: shown if it was the latest query.
    pub(crate) fn refused(&mut self, request: RequestId, message: &str) {
        if let Some(state) = self
            .search
            .as_mut()
            .filter(|state| state.latest.as_ref().is_some_and(|(id, _)| *id == request))
        {
            state.waiting = false;
            state.error = Some(bounded(message, 512));
            self.choices.clear();
        }
    }

    /// Choices matching the filter, in host order. A search shows its host's
    /// results as they are.
    pub fn entries(&self) -> Vec<&Choice> {
        if self.search.is_some() {
            return self.choices.iter().collect();
        }
        let query = self.filter.text().to_lowercase();
        self.choices
            .iter()
            .filter(|choice| {
                [&choice.label, &choice.description, &choice.value]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect()
    }

    pub(crate) fn navigate(&mut self, backwards: bool) {
        let count = self.entries().len();
        if count > 0 {
            self.selected = if backwards {
                (self.selected + count - 1) % count
            } else {
                (self.selected + 1) % count
            };
        }
    }

    pub(crate) fn selected_command(&self) -> Option<Command> {
        self.entries()
            .get(self.selected)
            .map(|choice| Command::Invoke {
                name: self.command.clone(),
                arguments: choice.value.clone(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_keeps_opaque_values_separate_from_labels_and_cycles_matches() {
        let mut picker = ChoicePicker::new(
            "resume".into(),
            "Previous conversations".into(),
            vec![
                Choice::new("opaque-1", "Project review").with_description("2026-10-29"),
                Choice::new("opaque-2", "Résumé du module").with_description("2026-10-28"),
            ],
        );
        picker.filter.insert("RÉSUMÉ");
        assert_eq!(
            picker.selected_command(),
            Some(Command::Invoke {
                name: "resume".into(),
                arguments: "opaque-2".into()
            })
        );
        picker.filter.set(String::new());
        picker.navigate(true);
        assert_eq!(picker.selected, 1);
        picker.navigate(false);
        assert_eq!(picker.selected, 0);
        picker.filter.insert("does not exist");
        assert!(picker.selected_command().is_none());
    }
}
