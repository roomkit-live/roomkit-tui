//! A bounded area below any screen. Existing cursor and click coordinates stay valid.
use super::{Frame, Tone, frame, line, link_text, span, text};

pub(super) fn banner(message: &str, page: usize, width: u16, height: u16) -> Frame {
    let cols = usize::from(width);
    if cols < 12 || height < 6 {
        return frame(vec![line(format!("! {message}"), Tone::Error)], cols, None);
    }
    let per_page = usize::from(height / 3).saturating_sub(2).clamp(1, 5);
    let message = link_text(line(message, Tone::Text));
    let wrapped = crate::content::wrap(&[message], cols - 4, true);
    let pages = wrapped.len().div_ceil(per_page).max(1);
    let page = page % pages;
    let title = if pages > 1 {
        format!(" Error · Esc close · F3 more ({}/{pages}) ", page + 1)
    } else {
        " Error · Esc close ".to_owned()
    };
    let mut rows = vec![line(text::rule(&title, cols, '╭', '╮'), Tone::Error)];
    for parts in wrapped.into_iter().skip(page * per_page).take(per_page) {
        let used: usize = parts.iter().map(|part| text::columns(&part.text)).sum();
        let mut row = vec![span("│ ", Tone::Error)];
        row.extend(parts);
        row.push(span(
            " ".repeat((cols - 4).saturating_sub(used)),
            Tone::Text,
        ));
        row.push(span(" │", Tone::Error));
        rows.push(row);
    }
    rows.push(line(text::rule("", cols, '╰', '╯'), Tone::Error));
    frame(rows, cols, None)
}
