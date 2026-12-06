//! Presentation of adjoining fragments of a spoken turn.
use roomkit_tui_protocol::{Item, Message};

use super::Line;

/// Nonverbal labels recognized in live transcriptions. The original spelling is displayed.
pub const VOCAL_CUES: &[&str] = &[
    "chuckle",
    "chuckles",
    "laugh",
    "laughs",
    "laughter",
    "sigh",
    "sighs",
    "cough",
    "coughs",
    "gasp",
    "gasps",
    "giggle",
    "giggles",
    "clears throat",
    "clear throat",
];

fn body(message: &Message) -> &str {
    if !message.actor.as_str().starts_with("voice:") {
        return &message.text;
    }
    message
        .text
        .strip_prefix("🔊 ")
        .or_else(|| message.text.strip_prefix("⏸ "))
        .unwrap_or(&message.text)
}

/// Whether this transcript marks an interruption without any audible words.
pub fn empty_cut(message: &Message) -> bool {
    message.actor.as_str().starts_with("voice:")
        && message.text.starts_with("⏸ ")
        && body(message).trim().is_empty()
}

pub(super) fn spoken(message: &Message) -> bool {
    message.id.as_str().starts_with("voice-input-") || message.actor.as_str().starts_with("voice:")
}

fn call(message: &Message) -> Option<&str> {
    let id = message.id.as_str();
    let tail = id
        .strip_prefix("voice-input-")
        .or_else(|| id.strip_prefix("voice-reply-"))?;
    tail.split_once(':').map(|(call, _)| call)
}

/// Keep the original items for history, selection and updates. A cut ends its group.
pub(super) fn run(items: &[Item], session: &crate::Session) -> usize {
    let Some(Item::Message(first)) = items.first() else {
        return 0;
    };
    if !spoken(first) || body(first).trim().is_empty() || session.steering(&first.id).is_some() {
        return 0;
    }
    let mut len = 1;
    let mut bytes = first.text.len();
    let interrupted =
        |m: &Message| m.actor.as_str().starts_with("voice:") && m.text.starts_with("⏸ ");
    if interrupted(first) {
        return 1;
    }
    for item in &items[1..] {
        let Item::Message(next) = item else { break };
        bytes = bytes.saturating_add(next.text.len() + 1);
        if bytes > roomkit_tui_protocol::limits::MAX_TEXT_BYTES
            || !spoken(next)
            || first.actor != next.actor
            || call(first) != call(next)
            || interrupted(next)
            || body(next).trim().is_empty()
            || session.steering(&next.id).is_some()
            || (first.actor.as_str().starts_with("voice:")
                && first.text.starts_with("🔊 ") != next.text.starts_with("🔊 "))
        {
            break;
        }
        len += 1;
    }
    len
}

/// The adjoining spoken fragments at the start of a timeline slice, joined for display.
/// Returns the display message and number of original items consumed, only for a multi-fragment turn.
pub fn joined_spoken_turn(items: &[Item], session: &crate::Session) -> Option<(Message, usize)> {
    let count = run(items, session);
    if count <= 1 {
        return None;
    }
    let [Item::Message(first), rest @ ..] = &items[..count] else {
        return None;
    };
    Some((joined(first, rest), count))
}

pub(super) fn joined(first: &Message, rest: &[Item]) -> Message {
    let mut joined = first.clone();
    for item in rest {
        let Item::Message(m) = item else { continue };
        let next = body(m).trim_start();
        if !joined.text.ends_with(char::is_whitespace)
            && !joined.text.ends_with(['[', '('])
            && !next.starts_with([',', '.', '!', '?', ';', ':', '…', ']', ')'])
        {
            joined.text.push(' ');
        }
        joined.text.push_str(next);
    }
    joined
}

pub(super) fn style(lines: &mut [Line]) {
    for line in lines {
        // Markdown can split a bracket and its label into separate spans.
        let text: String = line.iter().map(|span| span.text.as_str()).collect();
        let mut cues = Vec::new();
        for (start, _) in text.match_indices('[') {
            let rest = &text[start + 1..];
            let Some(end) = rest.bytes().take(32).position(|b| b == b']') else {
                continue;
            };
            if VOCAL_CUES
                .iter()
                .any(|cue| cue.eq_ignore_ascii_case(rest[..end].trim()))
            {
                cues.push(start..start + end + 2);
            }
        }
        if cues.is_empty() {
            continue;
        }
        let mut offset = 0;
        let mut cues = cues.into_iter().peekable();
        for span in std::mem::take(line) {
            let end = offset + span.text.len();
            let mut at = offset;
            while at < end {
                let (stop, italic) = match cues.peek() {
                    Some(cue) if at < cue.start => (end.min(cue.start), false),
                    Some(cue) => (end.min(cue.end), true),
                    None => (end, false),
                };
                let mut part = super::Span::new(&span.text[at - offset..stop - offset], span.tone);
                part.hyperlink.clone_from(&span.hyperlink);
                part.emphasis = span.emphasis;
                part.emphasis.italic |= italic;
                line.push(part);
                at = stop;
                if cues.peek().is_some_and(|cue| at >= cue.end) {
                    cues.next();
                }
            }
            offset = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Span, Tone};

    #[test]
    fn spoken_fragments_share_a_bubble_until_the_speaker_or_call_changes() {
        let row = |id, who, text| Item::Message(Message::new(id, who, text));
        let items = [
            row("voice-input-call:1", "me", "Mais ouais,"),
            row("voice-input-call:2", "me", " donc [chuckle ] voilà."),
            row("voice-input-next:1", "me", "Autre appel."),
            row("typed", "me", "Typed."),
            row("voice-reply-next:a", "voice:gpt-live", "🔊 Hello"),
            row("voice-reply-next:b", "voice:gpt-live", "⏸ "),
        ];
        let session = crate::Session::default();
        assert_eq!(run(&items, &session), 2);
        assert_eq!(run(&items[2..], &session), 1);
        assert_eq!(run(&items[4..], &session), 1);
        let Item::Message(first) = &items[0] else {
            unreachable!()
        };
        assert_eq!(
            joined(first, &items[1..2]).text,
            "Mais ouais, donc [chuckle ] voilà."
        );
        let Item::Message(last) = &items[5] else {
            unreachable!()
        };
        assert!(empty_cut(last));
    }

    #[test]
    fn only_the_whole_cue_is_italic_and_its_spelling_survives() {
        let mut lines = vec![vec![
            Span::new("À [chu", Tone::Text),
            Span::new("ckle ] oui [x]", Tone::Text),
        ]];
        style(&mut lines);
        let marked: String = lines[0]
            .iter()
            .filter(|s| s.emphasis.italic)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(marked, "[chuckle ]");
        assert_eq!(
            lines[0].iter().map(|s| s.text.as_str()).collect::<String>(),
            "À [chuckle ] oui [x]"
        );
    }
}
