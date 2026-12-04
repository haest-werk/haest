//! Rows of the transcript, the lines that go above the pane into the
//! scrollback: the renderer's lines in their tones, the human's input as
//! it was taken, and an approval asked in the pane with what was typed to
//! it. The answer's own rows come from [`super::answer`]. Every row is a
//! [`markdown::Line`], the line mode's own, cut to the screen's width by
//! [`markdown::keep`] and made ratatui's in one place ([`ratatui`]). Every
//! line goes through [`inert`] before it is styled.

use ratatui_core::{
    style::{Color, Modifier, Style},
    text::{self, Span},
};

use super::composer::PREFIX;
use crate::{
    markdown::{self, Line},
    render::{Tone, inert},
};

/// How a tone looks.
fn style(tone: Tone) -> markdown::Style {
    match tone {
        Tone::Plain => markdown::Style::default(),
        Tone::Dim => markdown::Style::of(markdown::Modifier::DIM),
        Tone::Red => markdown::Style::fg(markdown::Color::Red),
        Tone::Yellow => markdown::Style::fg(markdown::Color::Yellow),
    }
}

/// A line of the renderer's (a notice may hold several rows) in `tone`.
pub(super) fn line(tone: Tone, text: &str) -> Vec<Line> {
    let style = style(tone);
    inert(text)
        .split('\n')
        .map(|row| Line::from(vec![markdown::Span::styled(row, style)]))
        .collect()
}

/// What the human typed, as the line prompt leaves it on the screen: after
/// its `> `, each further line indented under the first.
pub(super) fn input(text: &str) -> Vec<Line> {
    let indent = " ".repeat(PREFIX.len());
    inert(text)
        .split('\n')
        .enumerate()
        .map(|(i, row)| {
            let lead = if i == 0 { PREFIX } else { indent.as_str() };
            Line::from(vec![markdown::Span::plain(format!("{lead}{row}"))])
        })
        .collect()
}

/// The approval's last line, where it was answered, and what was typed.
pub(super) fn answered(prompt: &str, typed: &str) -> Line {
    Line::from(vec![
        markdown::Span::styled(inert(prompt), style(Tone::Yellow)),
        markdown::Span::plain(inert(typed.trim_end_matches('\n'))),
    ])
}

/// `lines` as rows of the screen at `width` columns, ratatui's.
pub(super) fn rows(lines: &[Line], width: u16) -> Vec<text::Line<'static>> {
    lines
        .iter()
        .flat_map(|l| markdown::keep(&l.spans, usize::from(width)))
        .map(|row| ratatui(&row))
        .collect()
}

/// A row as ratatui's: the same spans in the same styles. A link's URL is
/// in its text already; the pane makes no OSC 8 link of it.
fn ratatui(row: &Line) -> text::Line<'static> {
    row.spans
        .iter()
        .map(|span| Span::styled(span.text.clone(), ratatui_style(span.style)))
        .collect::<Vec<_>>()
        .into()
}

fn ratatui_style(from: markdown::Style) -> Style {
    let mut style = Style::default();
    if let Some(fg) = from.fg {
        style = style.fg(match fg {
            markdown::Color::Red => Color::Red,
            markdown::Color::Yellow => Color::Yellow,
            markdown::Color::Green => Color::Green,
            markdown::Color::Blue => Color::Blue,
            markdown::Color::Magenta => Color::Magenta,
            markdown::Color::Cyan => Color::Cyan,
        });
    }
    let modifiers = [
        (markdown::Modifier::BOLD, Modifier::BOLD),
        (markdown::Modifier::DIM, Modifier::DIM),
        (markdown::Modifier::ITALIC, Modifier::ITALIC),
        (markdown::Modifier::UNDERLINED, Modifier::UNDERLINED),
        (markdown::Modifier::CROSSED_OUT, Modifier::CROSSED_OUT),
    ];
    for (theirs, ours) in modifiers {
        if from.add.contains(theirs) {
            style = style.add_modifier(ours);
        }
    }
    style
}
