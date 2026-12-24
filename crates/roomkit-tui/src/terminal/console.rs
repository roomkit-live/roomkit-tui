//! What the Windows console reports differently from a Unix terminal: pasted
//! text arrives as one key per character, its line breaks as Enter, and a
//! character typed with AltGr as if Ctrl and Alt were held.

use std::io;
use std::time::Duration;

use crossterm::event::{Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::session::MAX_INPUT_BYTES;

/// A pasted key follows the one before it within this time; a typed one
/// takes longer.
pub(super) const FOLLOWS_WITHIN: Duration = Duration::from_millis(10);

/// Characters that arrive together and are a paste. Fewer may be keys typed
/// while a frame was drawn.
const PASTED: usize = 4;

/// The inputs `first` begins, with a paste put back together. `next` gives
/// the input that follows, or `None` once none does within
/// [`FOLLOWS_WITHIN`].
pub(super) fn gather(
    first: Input,
    mut next: impl FnMut() -> io::Result<Option<Input>>,
) -> io::Result<Vec<Input>> {
    let first = plain(first);
    if character(&first).is_none() {
        return Ok(vec![first]);
    }
    let (mut keys, mut text, mut count) = (Vec::new(), String::new(), 0);
    let mut input = Some(first);
    let mut last = None;
    while let Some(current) = input.take() {
        if let Some(c) = character(&current) {
            count += 1;
            if keys.len() < PASTED {
                keys.push(current);
            }
            // One byte past the limit is enough for the paste to be refused.
            if text.len() <= MAX_INPUT_BYTES {
                text.push(c);
            }
        } else if !released(&current) {
            last = Some(current);
            break;
        }
        input = next()?.map(plain);
    }
    let mut inputs = if count >= PASTED {
        vec![Input::Paste(text)]
    } else {
        keys
    };
    inputs.extend(last);
    Ok(inputs)
}

/// `input` without the Ctrl and Alt of AltGr. A letter or digit of ASCII
/// keeps them: no AltGr is needed for one, and a shortcut may use it.
fn plain(mut input: Input) -> Input {
    let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    if let Input::Key(key) = &mut input
        && key.modifiers.contains(alt_gr)
        && matches!(key.code, KeyCode::Char(c) if !c.is_ascii_alphanumeric() && c != ' ')
    {
        key.modifiers -= alt_gr;
    }
    input
}

/// The character a pressed key adds to a text, if it adds one.
fn character(input: &Input) -> Option<char> {
    let Input::Key(KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        ..
    }) = input
    else {
        return None;
    };
    match code {
        KeyCode::Char(c) if (*modifiers - KeyModifiers::SHIFT).is_empty() => Some(*c),
        KeyCode::Enter if modifiers.is_empty() => Some('\n'),
        KeyCode::Tab if modifiers.is_empty() => Some('\t'),
        _ => None,
    }
}

/// The view ignores the end of a key press.
fn released(input: &Input) -> bool {
    matches!(input, Input::Key(key) if key.kind == KeyEventKind::Release)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a test's own inputs end without an error"
)]
mod tests {
    use super::*;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Input {
        Input::Key(KeyEvent::new(code, modifiers))
    }

    /// The keys of `text` as the console reports them: pressed, then released.
    fn keys(text: &str) -> Vec<Input> {
        let key = |c| match c {
            '\n' => (KeyCode::Enter, KeyModifiers::NONE),
            c if c.is_uppercase() => (KeyCode::Char(c), KeyModifiers::SHIFT),
            c => (KeyCode::Char(c), KeyModifiers::NONE),
        };
        text.chars()
            .map(key)
            .flat_map(|(code, modifiers)| {
                let release = KeyEvent::new_with_kind(code, modifiers, KeyEventKind::Release);
                [press(code, modifiers), Input::Key(release)]
            })
            .collect()
    }

    fn gathered(inputs: Vec<Input>) -> Vec<Input> {
        let mut inputs = inputs.into_iter();
        let first = inputs.next().unwrap();
        gather(first, || Ok(inputs.next())).unwrap()
    }

    #[test]
    fn a_pasted_text_keeps_its_line_breaks_and_sends_nothing() {
        assert_eq!(
            gathered(keys("First line\nSecond\n")),
            [Input::Paste("First line\nSecond\n".into())]
        );
    }

    #[test]
    fn keys_typed_while_a_frame_was_drawn_stay_keys() {
        assert_eq!(
            gathered(keys("ok\n")),
            [
                press(KeyCode::Char('o'), KeyModifiers::NONE),
                press(KeyCode::Char('k'), KeyModifiers::NONE),
                press(KeyCode::Enter, KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn a_shortcut_ends_a_paste_and_follows_it() {
        let shortcut = press(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let mut inputs = keys("pasted");
        inputs.push(shortcut.clone());
        assert_eq!(
            gathered(inputs),
            [Input::Paste("pasted".into()), shortcut.clone()]
        );
        assert_eq!(gathered(vec![shortcut.clone()]), [shortcut]);
    }

    #[test]
    fn a_paste_past_the_limit_is_read_whole_and_stays_refused() {
        let mut left = MAX_INPUT_BYTES + 100;
        let key = press(KeyCode::Char('a'), KeyModifiers::NONE);
        let inputs = gather(key.clone(), || {
            left -= 1;
            Ok((left > 0).then(|| key.clone()))
        });
        let refused = "a".repeat(MAX_INPUT_BYTES + 1);
        assert!(inputs.unwrap() == [Input::Paste(refused)]);
        assert_eq!(left, 0);
    }

    #[test]
    fn a_character_typed_with_alt_gr_is_text_and_a_shortcut_is_not() {
        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        for c in ['@', '{', '€', 'ą'] {
            assert_eq!(
                gathered(vec![press(KeyCode::Char(c), alt_gr)]),
                [press(KeyCode::Char(c), KeyModifiers::NONE)]
            );
        }
        let shortcut = press(KeyCode::Char('a'), alt_gr);
        assert_eq!(gathered(vec![shortcut.clone()]), [shortcut]);
    }
}
