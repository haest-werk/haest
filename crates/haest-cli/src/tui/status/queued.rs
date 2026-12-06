//! The rows of the inputs that wait for a turn: one row each, cut to the
//! width, never wrapped; past [`ROWS`] of them a last row counts the rest.
//! Each says it is queued: the model has not seen it yet.

use ratatui_core::text::{Line, Span};

use super::fit::{cut_end, dim};

/// The most inputs listed; the rest are counted in one more row.
const ROWS: usize = 3;

/// What each row starts with: the input is not sent yet.
const QUEUED: &str = "queued  ";

/// The rows for `shown` (texts the conversation said, made inert), then
/// `unseen` more it only counted, then `typed`, `width` columns each.
pub(super) fn rows<'a>(
    shown: impl Iterator<Item = &'a str>,
    unseen: usize,
    typed: impl Iterator<Item = &'a str>,
    width: u16,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let typed: Vec<&str> = typed.collect();
    let mut texts: Vec<&str> = shown.collect();
    let total = texts.len() + unseen + typed.len();
    // What the conversation only counted runs before the typed lines: past
    // it, nothing is listed in order, so the tail counts all of it.
    if unseen == 0 {
        texts.extend(&typed);
    }
    // Exactly ROWS + 1 inputs show all: a "+1 more" row would take the
    // same row as the input it counts.
    let listed = if total > ROWS + 1 { ROWS } else { total }.min(texts.len());
    let mut rows: Vec<Line<'static>> = texts[..listed]
        .iter()
        .map(|text| {
            // A multi-line input shows its first line, cut like a long one.
            let first = text.lines().next().unwrap_or("");
            let more = if first.len() < text.trim_end().len() {
                " …"
            } else {
                ""
            };
            let row = cut_end(&format!("{QUEUED}{first}{more}"), width);
            Line::from(Span::styled(row, dim()))
        })
        .collect();
    if listed < total {
        let more = if listed == 0 { "" } else { "+" };
        let rest = format!(
            "{more}{} {}queued",
            total - listed,
            if listed == 0 { "" } else { "more " }
        );
        let rest = cut_end(&rest, width);
        rows.push(Line::from(Span::styled(rest, dim())));
    }
    rows
}
