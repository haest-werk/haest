//! Rows of the transcript, the lines that go above the pane into the
//! scrollback: the renderer's lines in their tones, the human's input as
//! it was taken, and an approval asked in the pane with what was typed to
//! it. The answer's own rows come from [`super::answer`]. Every line goes
//! through [`inert`] before it is styled.

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::composer::PREFIX;
use crate::render::{Tone, inert};

/// How a tone looks.
pub(super) fn style(tone: Tone) -> Style {
    let plain = Style::default();
    match tone {
        Tone::Plain => plain,
        Tone::Dim => plain.add_modifier(Modifier::DIM),
        Tone::Red => plain.fg(Color::Red),
        Tone::Yellow => plain.fg(Color::Yellow),
    }
}

/// A line of the renderer's (a notice may hold several rows) in `tone`.
pub(super) fn line(tone: Tone, text: &str) -> Vec<Line<'static>> {
    let style = style(tone);
    inert(text)
        .split('\n')
        .map(|row| Line::from(Span::styled(row.to_owned(), style)))
        .collect()
}

/// What the human typed, as the line prompt leaves it on the screen: after
/// its `> `, each further line indented under the first.
pub(super) fn input(text: &str) -> Vec<Line<'static>> {
    let indent = " ".repeat(PREFIX.len());
    inert(text)
        .split('\n')
        .enumerate()
        .map(|(i, row)| {
            let lead = if i == 0 { PREFIX } else { indent.as_str() };
            Line::raw(format!("{lead}{row}"))
        })
        .collect()
}

/// The approval's last line, where it was answered, and what was typed.
pub(super) fn answered(prompt: &str, typed: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(inert(prompt).into_owned(), style(Tone::Yellow)),
        Span::raw(inert(typed.trim_end_matches('\n')).into_owned()),
    ])
}
