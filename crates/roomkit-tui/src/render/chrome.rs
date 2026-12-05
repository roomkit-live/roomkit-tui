//! The frame around the history: the header and the activity row with its
//! right-aligned controls.

use roomkit_tui_protocol::RunOutcome;
use unicode_width::UnicodeWidthStr;

use super::text::{columns, fit, format_duration, pad};
use super::{BackToBottomTarget, Line, Tone, View, frame, line, link_text, span, spinner};
use crate::LogoTile;
/// A logo row's colored pieces, when they spell `written`, the row as the
/// application set it: a row written after its pieces is drawn as text.
pub(super) fn spelling<'t>(
    tiles: Option<&'t Vec<LogoTile>>,
    written: &str,
) -> Option<&'t Vec<LogoTile>> {
    tiles.filter(|tiles| tiles.iter().map(|t| t.text.as_str()).collect::<String>() == written)
}

/// A logo's row, `width` columns wide: its colored pieces when it has some,
/// else `text` in the branding tone.
pub(super) fn logo_row(text: &str, tiles: Option<&Vec<LogoTile>>, width: usize) -> Line {
    let Some(tiles) = tiles else {
        return vec![span(pad(text, width), Tone::Primary)];
    };
    let mut left = width;
    let mut row = Line::with_capacity(tiles.len() + 1);
    for tile in tiles {
        let piece = fit(&tile.text, left);
        left = left.saturating_sub(piece.width());
        row.push(span(piece, tile.color.map_or(Tone::Text, Tone::Mark)));
    }
    row.push(span(" ".repeat(left), Tone::Text));
    row
}

pub(super) fn header(view: &View<'_>, cols: usize, rows: usize) -> Vec<Line> {
    let brand = &view.options.branding;
    let title = view
        .session
        .snapshot
        .as_ref()
        .map_or("Connecting…", |s| s.title.as_str());
    let mut lines = Vec::new();
    if cols >= 56 && rows >= 20 && !brand.logo.is_empty() {
        let logo_rows = brand.logo.len().min(5);
        let logo = &brand.logo[..logo_rows];
        let logo_width = logo.iter().map(|s| fit(s, 16).width()).max().unwrap_or(0);
        let title_row = logo_rows.saturating_sub(2) / 2;
        for (index, mark) in logo.iter().enumerate() {
            let (detail, tone) = match index.checked_sub(title_row) {
                Some(0) => (format!("{}  ·  {title}", brand.name), Tone::Primary),
                Some(1) => (brand.subtitle.clone(), Tone::Muted),
                _ => (String::new(), Tone::Muted),
            };
            let mut row = vec![span(" ", Tone::Primary)];
            let tiles = spelling(brand.logo_tiles.get(index), mark);
            row.extend(logo_row(mark, tiles, logo_width));
            row.push(span(format!("   {detail}"), tone));
            lines.push(row);
        }
    } else {
        lines.push(vec![
            span(format!(" {}", brand.name), Tone::Primary),
            span(format!(" · {title}"), Tone::Muted),
        ]);
    }
    lines.push(line("─".repeat(cols), Tone::Border));
    lines
}

/// The most rows a notice takes below the activity row or a card.
pub(super) const NOTICE_ROWS: usize = 5;

/// The activity row, with the notice beside the status when it fits there on
/// one line, left of the row's controls; otherwise the notice follows on rows
/// of its own, wrapped at words, at most [`NOTICE_ROWS`] and `room`, the rows
/// the screen leaves it: a provider's refusal says on a second line what to
/// change. Without room, the notice stays beside the status, cut at the
/// controls.
pub(super) fn activity(view: &View<'_>, cols: usize, room: usize) -> Vec<Line> {
    let mut row = status(view);
    let notice = view.session.notice.as_str();
    if notice.is_empty() {
        return vec![row];
    }
    let beside = format!(" · {notice}");
    let used: usize = row.iter().map(|span| columns(&span.text)).sum();
    let width = beside_controls(view, cols, may_show_back(view));
    let fits = !notice.contains('\n') && used + columns(&beside) <= width;
    if fits || room == 0 {
        row.extend(link_text(vec![span(beside, Tone::Muted)]));
        return vec![row];
    }
    let mut rows = vec![row];
    rows.extend(notice_rows(
        notice,
        cols,
        room.min(NOTICE_ROWS),
        Tone::Muted,
    ));
    rows
}

/// `notice` in `tone`, wrapped at words, at most `most` rows,
/// the last one ending in `…` when more is left out. A web address carries
/// its whole destination on every row it wraps onto, so that a terminal
/// opens all of it from any of them.
pub(super) fn notice_rows(notice: &str, cols: usize, most: usize, tone: Tone) -> Vec<Line> {
    let width = cols.saturating_sub(1);
    let linked = link_text(vec![span(notice, tone)]);
    let mut wrapped = crate::content::wrap(&[linked], width, true);
    if wrapped.len() > most {
        wrapped.truncate(most);
        if let Some(last) = wrapped.last_mut() {
            let kept = frame(vec![std::mem::take(last)], width.saturating_sub(1), None);
            *last = kept.spans.into_iter().next().unwrap_or_default();
            last.push(span("…", Tone::Muted));
        }
    }
    wrapped
        .into_iter()
        .map(|row| [vec![span(" ", Tone::Muted)], row].concat())
        .collect()
}

/// The notice row of a screen of its own, such as a form or a panel: the
/// notice wrapped on at most `room` rows, one at least, else a blank row.
pub(super) fn screen_notice(notice: &str, cols: usize, room: usize) -> Vec<Line> {
    if notice.is_empty() {
        return vec![line(" ", Tone::Warning)];
    }
    notice_rows(notice, cols, room.clamp(1, NOTICE_ROWS), Tone::Warning)
}

/// The status of the run: working, stopping or how it ended, and for how long.
fn status(view: &View<'_>) -> Line {
    let session = view.session;
    let (text, tone) = if session.interrupting() {
        let spinner = spinner(view.options, view.elapsed);
        (
            format!("{spinner} Stopping · waiting for the host"),
            Tone::Warning,
        )
    } else if session.is_executing() {
        (
            format!("{} Working", spinner(view.options, view.elapsed)),
            Tone::Accent,
        )
    } else {
        match session.execution_outcome() {
            Some(RunOutcome::Completed) => ("✓ Execution Completed".into(), Tone::Success),
            Some(RunOutcome::Interrupted) => ("− Execution Interrupted".into(), Tone::Warning),
            Some(RunOutcome::Failed) if session.run_exceeded_context() => {
                let mut label = String::from("× Context limit exceeded");
                if let Some(hint) = session
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.model.as_ref())
                    .and_then(|m| m.context_limit_hint.as_deref())
                {
                    label.push_str(" · ");
                    label.push_str(hint);
                }
                (label, Tone::Error)
            }
            Some(RunOutcome::Failed) => match session.run_stop_reason() {
                Some(reason) => (format!("! {}", reason.label()), Tone::Warning),
                None => ("× Execution Failed".into(), Tone::Error),
            },
            Some(_) => ("• Execution Finished".into(), Tone::Muted),
            None => ("○ Ready".into(), Tone::Muted),
        }
    };
    let mut row = vec![span(format!(" {text}"), tone)];
    if session.active_run().is_some() || session.run_outcome().is_some() {
        let finished = session.run_outcome().is_some();
        let duration = session.run_elapsed(view.elapsed).map_or_else(
            || "elapsed unknown".into(),
            |duration| format_duration(duration, finished),
        );
        row.push(span(format!(" · {duration}"), Tone::Muted));
    }
    row
}

pub(super) fn attachments(view: &View<'_>, cols: usize) -> Vec<Line> {
    let images = &view.session.images;
    if images.is_empty() {
        return Vec::new();
    }
    let labels = images
        .iter()
        .enumerate()
        .map(|(i, image)| format!("[Image {} · {}×{}]", i + 1, image.width, image.height))
        .collect::<Vec<_>>()
        .join(" ");
    let text = fit(&format!(" {labels} · Alt+Backspace remove last"), cols);
    vec![line(text, Tone::Primary)]
}

/// Whether the activity row may offer the way back to the latest activity:
/// while browsing history or following a tool, before the history is laid out.
fn may_show_back(view: &View<'_>) -> bool {
    view.session.scroll > 0 || view.session.has_tool_focus()
}

/// The columns the activity row's controls leave its status and notice,
/// a blank column apart from them.
fn beside_controls(view: &View<'_>, cols: usize, more_below: bool) -> usize {
    let reserved: usize = labels(view, cols, more_below)
        .iter()
        .map(|(label, _)| label.width())
        .sum();
    if reserved == 0 {
        cols
    } else {
        cols.saturating_sub(reserved + 1)
    }
}

/// The labels of the activity row's controls, each saying whether it opens
/// the background work.
fn labels(view: &View<'_>, cols: usize, more_below: bool) -> Vec<(String, bool)> {
    let back = more_below.then_some(match cols {
        80.. => " ↓ Back to bottom · Ctrl+End ",
        36.. => " ↓ Back to bottom ",
        _ => " ↓ Bottom ",
    });
    let mut controls = Vec::new();
    if let Some(status) = &view.session.background {
        let available = cols.saturating_sub(back.map_or(0, str::width) + 1);
        if available >= 8 {
            let label = if status.command == "voice" {
                let label = if status.label.starts_with("Mic › ") {
                    "Mic · listening"
                } else {
                    &status.label
                };
                let full = format!(" {label} · Ctrl+G ");
                if full.width() <= available {
                    full
                } else {
                    " Ctrl+G ".into()
                }
            } else if available >= 24 {
                format!(" {} · F6 ", status.label)
            } else {
                " Jobs F6 ".into()
            };
            controls.push((fit(&label, available), true));
        }
    }
    controls.extend(back.map(|label| (label.to_string(), false)));
    controls
}

/// Right-aligned controls on the activity row: background work and, while
/// browsing history, the way back to the latest activity.
pub(super) fn controls(
    view: &View<'_>,
    row: &mut Line,
    cols: usize,
    screen_row: usize,
    more_below: bool,
) -> (Option<BackToBottomTarget>, Vec<super::ActionTarget>) {
    let controls = labels(view, cols, more_below);
    let reserved: usize = controls.iter().map(|(label, _)| label.width()).sum();
    if reserved == 0 {
        return (None, Vec::new());
    }
    let start = cols.saturating_sub(reserved);
    let mut clipped = frame(vec![std::mem::take(row)], start.saturating_sub(1), None);
    let used = clipped.lines[0].width();
    *row = clipped.spans.remove(0);
    row.push(span(" ".repeat(start - used), Tone::Text));
    place_controls(view, row, controls, start, screen_row)
}

fn place_controls(
    view: &View<'_>,
    row: &mut Line,
    controls: Vec<(String, bool)>,
    mut column: usize,
    screen_row: usize,
) -> (Option<BackToBottomTarget>, Vec<super::ActionTarget>) {
    let session = view.session;
    let clickable = view.options.selection == crate::SelectionMode::CopyOnSelect;
    let (mut back, mut actions) = (None, Vec::new());
    for (label, background) in controls {
        let end = column + label.width();
        row.push(span(
            label,
            if background {
                Tone::Accent
            } else {
                Tone::Selected
            },
        ));
        if let (true, Some(snapshot)) = (clickable, &session.snapshot) {
            let conversation = snapshot.conversation.clone();
            match (&session.background, background) {
                (Some(status), true) => actions.push(super::ActionTarget {
                    conversation,
                    command: status.command.clone(),
                    arguments: status.arguments.clone(),
                    panel: None,
                    sidebar: false,
                    row: screen_row,
                    start: column,
                    end,
                }),
                (_, false) => {
                    back = Some(BackToBottomTarget {
                        conversation,
                        row: screen_row,
                        start: column,
                        end,
                    });
                }
                _ => {}
            }
        }
        column = end;
    }
    (back, actions)
}
