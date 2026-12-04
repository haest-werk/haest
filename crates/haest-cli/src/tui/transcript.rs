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

use crate::{
    markdown::{self, Line},
    render::{Tone, inert},
};

/// A line of the renderer's (a notice may hold several rows) in `tone`.
pub(super) fn line(tone: Tone, text: &str) -> Vec<Line> {
    let style = tone.style();
    inert(text)
        .split('\n')
        .map(|row| Line::from(vec![markdown::Span::styled(row, style)]))
        .collect()
}

/// A question's last line in its `tone`, where it was answered, and what
/// was typed.
pub(super) fn answered(prompt: &str, typed: &str, tone: Tone) -> Line {
    Line::from(vec![
        markdown::Span::styled(inert(prompt), tone.style()),
        markdown::Span::plain(inert(typed.trim_end_matches('\n'))),
    ])
}

/// `lines` as rows of the pane at `width` columns, ratatui's. A row's fill
/// is blank cells in its background, to a column short of the screen's
/// edge as in the scrollback: the pane is drawn again as it changes, and
/// its rows go into the scrollback through [`filled`], their fill erased.
pub(super) fn rows(lines: &[Line], width: u16) -> Vec<text::Line<'static>> {
    let edge = usize::from(width.saturating_sub(1));
    filled(lines, width)
        .into_iter()
        .map(|Row { mut line, fill }| {
            let end = line.width();
            if let Some(fill) = fill.filter(|f| f.start(end) < edge) {
                let start = fill.start(end);
                line.spans.push(Span::raw(" ".repeat(start - end)));
                let bg = Style::default().bg(ratatui_color(fill.bg));
                line.spans.push(Span::styled(" ".repeat(edge - start), bg));
            }
            line
        })
        .collect()
}

/// A row for the scrollback: ratatui's line, and the background it takes
/// past its text ([`Line::fill`]).
pub(super) struct Row {
    pub(super) line: text::Line<'static>,
    pub(super) fill: Option<markdown::Fill>,
}

/// `lines` as rows of the screen at `width` columns, each with its fill.
/// A line cut into rows has its fill on each; a row the cut starts begins
/// at the screen's first column, so its fill starts after its text.
pub(super) fn filled(lines: &[Line], width: u16) -> Vec<Row> {
    lines
        .iter()
        .flat_map(|l| {
            let rows = markdown::keep(&l.spans, usize::from(width));
            rows.into_iter().enumerate().map(|(i, row)| Row {
                line: ratatui(&row),
                fill: l.fill.map(|fill| markdown::Fill {
                    from: if i == 0 { fill.from } else { 0 },
                    ..fill
                }),
            })
        })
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

/// `from` as ratatui's style.
pub(in crate::tui) fn ratatui_style(from: markdown::Style) -> Style {
    let mut style = Style::default();
    if let Some(fg) = from.fg {
        style = style.fg(ratatui_color(fg));
    }
    if let Some(bg) = from.bg {
        style = style.bg(ratatui_color(bg));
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

pub(in crate::tui) fn ratatui_color(from: markdown::Color) -> Color {
    match from {
        markdown::Color::Red => Color::Red,
        markdown::Color::Yellow => Color::Yellow,
        markdown::Color::Green => Color::Green,
        markdown::Color::Blue => Color::Blue,
        markdown::Color::Magenta => Color::Magenta,
        markdown::Color::Cyan => Color::Cyan,
        markdown::Color::Indexed(n) => Color::Indexed(n),
        markdown::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
