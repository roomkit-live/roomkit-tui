//! Message presentation using the host's identity for this view.

use roomkit_tui_protocol::Message;

use unicode_width::UnicodeWidthStr;

use super::text::input_gutter;
use super::{Line, Tone, View, line, span};
use crate::Steering;

pub(super) fn render(view: &View<'_>, message: &Message, cols: usize) -> Vec<Line> {
    let (session, options) = (view.session, view.options);
    let Some(snapshot) = &session.snapshot else {
        return Vec::new();
    };
    let own =
        options.highlight_own_messages && snapshot.local_actor.as_ref() == Some(&message.actor);
    let gutter = if own {
        input_gutter(&options.input_prompt)
    } else {
        String::new()
    };
    let voice = message.actor.as_str().starts_with("voice:");
    let mut lines = Vec::new();
    if own {
        lines.push(line(" ".repeat(cols), Tone::Input));
    } else if voice {
        let name = match session.actor_name(&message.actor) {
            "voice:gpt-live" => "GPT-Live",
            label => label.trim_start_matches("voice:"),
        };
        let cut = message.text.starts_with("⏸ ");
        if cut || message.text.starts_with("🔊 ") {
            let mut header = vec![
                span(crate::terminal::VOICE_WAVEFORM, Tone::Muted),
                span(format!("{name} · audio"), Tone::Accent),
            ];
            if cut {
                header.push(span(" · interrupted", Tone::Muted));
            }
            lines.push(header);
        } else {
            lines.push(line(format!(" ● {name}"), Tone::Accent));
        }
    } else {
        lines.push(line(
            format!(" ● {}", session.actor_name(&message.actor)),
            if message.actor == snapshot.selected_agent {
                Tone::Primary
            } else {
                Tone::Accent
            },
        ));
    }
    let width = cols.saturating_sub(4 + gutter.width());
    // Older conversations exposed the speaker glyph to the coding model, which
    // could imitate it. Only the host-assigned voice author owns a speaker badge.
    let cleaned;
    let message = if snapshot.local_actor.as_ref() != Some(&message.actor)
        && let Some(body) = message
            .text
            .strip_prefix(if voice && message.text.starts_with("⏸ ") {
                "⏸"
            } else {
                "🔊"
            })
        && (body.is_empty() || body.starts_with(char::is_whitespace))
    {
        cleaned = {
            let mut m = message.clone();
            m.text = body.trim_start().to_owned();
            m
        };
        &cleaned
    } else {
        message
    };
    let mut content = view
        .renderers
        .message_body(message, width, options.markdown);
    if own && content.is_empty() {
        content.push(Vec::new());
    }
    for (index, mut text) in content.into_iter().enumerate() {
        if own {
            // Reuse the composer's foreground/background pair, including its
            // monochrome contrast. Preserve Markdown emphasis and visible text.
            for part in &mut text {
                part.tone = if message.id.as_str().starts_with("voice-input-") {
                    Tone::InputPrompt
                } else {
                    Tone::Input
                };
            }
            text.insert(
                0,
                span(
                    if index == 0 {
                        gutter.clone()
                    } else {
                        " ".repeat(gutter.width())
                    },
                    Tone::InputPrompt,
                ),
            );
            text.insert(0, span("  ", Tone::Input));
            let used = text.iter().map(|part| part.text.width()).sum::<usize>();
            text.push(span(" ".repeat(cols.saturating_sub(used)), Tone::Input));
        } else {
            if voice {
                for part in &mut text {
                    if part.tone == Tone::Text {
                        part.tone = Tone::Accent;
                    }
                }
            }
            text.insert(0, span("   ", Tone::Text));
        }
        lines.push(text);
    }
    if own {
        lines.push(line(" ".repeat(cols), Tone::Input));
    }
    if let Some(steering) = session.steering(&message.id) {
        let cut = session.handed_to_a_live_turn() == Some(&message.id);
        let cut = if cut { " · Ctrl+S to cut it now" } else { "" };
        lines.push(line(
            format!("   ↳ {}{cut}", steering_note(steering)),
            Tone::Muted,
        ));
    }
    lines
}

/// Where a message sent during a turn went (RMK-1161).
fn steering_note(steering: Steering) -> &'static str {
    match steering {
        Steering::Handed => "sent to the running turn",
        Steering::Read => "read by the turn",
        Steering::OwnTurn => "answered in its own turn",
    }
}
