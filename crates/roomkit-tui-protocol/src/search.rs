//! Host-answered searches: the view sends what is typed, the host ranks results.

use serde::{Deserialize, Serialize};

/// One live search, scoped by the enclosing event's conversation.
///
/// The view sends each query as [`Command::Search`](crate::Command::Search)
/// and shows the [`Event::SearchResults`](crate::Event::SearchResults) that
/// answer its latest one. Choosing a result invokes `command` with the
/// result's value, as a [`Event::Choices`](crate::Event::Choices) entry does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SearchSpec {
    /// Opaque identity chosen by the host and echoed in every query.
    pub id: String,
    /// Advertised command receiving the queries and the chosen result.
    pub command: String,
    /// User-facing heading.
    pub title: String,
    /// Hint displayed while the query is empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    /// Query the search opens with; the view sends it at once, even empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub query: String,
}

impl SearchSpec {
    /// A search answered by `command` under the opaque identity `id`.
    pub fn new(
        id: impl Into<String>,
        command: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            command: command.into(),
            title: title.into(),
            placeholder: String::new(),
            query: String::new(),
        }
    }

    /// Set the hint displayed while the query is empty.
    #[must_use]
    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Open with `query` already typed, for example when returning to a search.
    #[must_use]
    pub fn with_query(mut self, query: impl Into<String>) -> Self {
        self.query = query.into();
        self
    }
}
