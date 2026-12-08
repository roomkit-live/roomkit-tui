//! Validate names and generate suggestions with a host-selected provider.
use roomkit_ai::{AiContext, AiMessage, AiProvider, AiRole};

const MAX_NAME: usize = 80;

/// A title operation failed. Its display text can be shown in a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TitleError {
    /// The supplied title is empty.
    #[error("A conversation needs a name")]
    Empty,
    /// Control characters or line breaks were present.
    #[error("A conversation's name is a single line of plain text")]
    MultipleLines,
    /// The supplied name has no visible character.
    #[error("A conversation's name needs a visible character")]
    Invisible,
    /// The title exceeded the public size bound.
    #[error("A conversation's name has at most 80 characters")]
    TooLong,
    /// The provider failed to generate a suggestion.
    #[error("Model could not generate a session title")]
    Generation,
    /// The model response was truncated.
    #[error("Title model reached its output limit")]
    OutputLimit,
    /// The model returned an invalid envelope.
    #[error("Model returned an invalid title response")]
    InvalidResponse,
    /// The request exceeded the host's deadline.
    #[error("Title request timed out")]
    Timeout,
    /// Stored title could not be read.
    #[error("Could not read conversation title")]
    Read,
    /// The store failed to persist a title.
    #[error("Could not save the conversation's name")]
    Write,
}

/// A validated conversation title: one visible line of at most 80 characters.
pub fn parse_title(arguments: &str) -> Result<String, TitleError> {
    let name = arguments.trim();
    if name.is_empty() {
        return Err(TitleError::Empty);
    }
    if name.chars().any(|c| c.is_control() || reorders_text(c)) {
        return Err(TitleError::MultipleLines);
    }
    if name.chars().all(|c| c.is_whitespace() || zero_width(c)) {
        return Err(TitleError::Invisible);
    }
    if name.chars().count() > MAX_NAME {
        return Err(TitleError::TooLong);
    }
    Ok(name.into())
}

/// Bidirectional controls and line or paragraph separators: they could
/// reverse the ID printed after a name at exit, or break its line.
pub fn reorders_text(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Characters that draw nothing. Joiners belong inside emoji sequences
/// and some scripts' words; a name of them only would show blank.
fn zero_width(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')
}

/// Request a proposed title from a host-selected model. Instructions describe
/// the host's naming policy and request a JSON object with a nullable title.
pub async fn generate_title(
    provider: &(impl AiProvider + ?Sized),
    instructions: &str,
    max_tokens: u32,
    text: String,
) -> Result<Option<String>, TitleError> {
    let context = AiContext {
        system_prompt: Some(instructions.into()),
        messages: vec![AiMessage::new(AiRole::User, text)],
        max_tokens: Some(max_tokens),
        thinking_budget: Some(0),
        enable_thinking: Some(false),
        ..Default::default()
    };
    let answer = provider
        .generate(&context)
        .await
        .map_err(|_| TitleError::Generation)?;
    match parse_answer(&answer.content) {
        Err(_) if answer.finish_reason == Some(roomkit_ai::FinishReason::Length) => {
            Err(TitleError::OutputLimit)
        }
        result => result,
    }
}

fn parse_answer(content: &str) -> Result<Option<String>, TitleError> {
    let content = content.trim();
    let json = content
        .strip_prefix("```json")
        .or_else(|| content.strip_prefix("```"))
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(content);
    let value: serde_json::Value =
        serde_json::from_str(json.trim()).map_err(|_| TitleError::InvalidResponse)?;
    match value.get("title") {
        Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(name)) => parse_title(name).map(Some),
        _ => Err(TitleError::InvalidResponse),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_answer;

    #[test]
    fn titles_accept_plain_or_fenced_json_and_validate_model_text() {
        let name = Some("Budget du modèle".to_string());
        assert_eq!(
            parse_answer(r#"{"title":"Budget du modèle"}"#),
            Ok(name.clone())
        );
        assert_eq!(
            parse_answer("```json\n{\"title\":\"Budget du modèle\"}\n```"),
            Ok(name)
        );
        assert_eq!(parse_answer(r#"{"title":null}"#), Ok(None));
        for invalid in [
            "{}",
            "Sure!",
            r#"{"title":"hello\nworld"}"#,
            r#"{"title":42}"#,
        ] {
            assert!(parse_answer(invalid).is_err());
        }
    }
    #[test]
    fn a_name_is_one_trimmed_line_of_at_most_80_characters() {
        assert_eq!(
            super::parse_title("  Release notes  ").as_deref(),
            Ok("Release notes")
        );
        assert_eq!(
            super::parse_title(&"é".repeat(80)).map(|n| n.chars().count()),
            Ok(80)
        );
        assert!(super::parse_title("").is_err() && super::parse_title("   ").is_err());
        assert!(super::parse_title("two\nlines").is_err());
        for refused in [
            "\u{200B}",
            "\u{200D}\u{FEFF} ",
            "a\u{202E}b",
            "a\u{2028}b",
            "\u{2066}a",
            "a\u{061C}b",
        ] {
            assert!(super::parse_title(refused).is_err(), "{refused:?}");
        }
        // Joiners inside an emoji sequence or a word are part of the name.
        let persian = "\u{0646}\u{06CC}\u{0645}\u{200C}\u{0641}\u{0627}\u{0635}\u{0644}\u{0647}";
        for kept in ["\u{1F469}\u{200D}\u{1F4BB} review", persian] {
            assert_eq!(super::parse_title(kept).as_deref(), Ok(kept), "{kept:?}");
        }
        assert!(super::parse_title(&"x".repeat(81)).is_err());
    }
}
