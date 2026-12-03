//! The model's answer in the transcript. Its text streams in pieces: what
//! will not change goes into the scrollback, and the rest shows in the
//! pane meanwhile, drawn again at each frame. As markdown (`markdown =
//! auto`, PLAN D78) the line mode's own [`markdown::Feed`] decides both,
//! so the pane lets out what the line mode writes, when it writes it (a
//! code line, a list item, a whole paragraph); as plain text, a line at a
//! time. Nothing in either can act on the terminal ([`inert`]).

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::{markdown, render::inert};

/// The answer being written: what it holds back of it.
pub(super) enum Answer {
    Markdown(markdown::Feed),
    /// Plain text: the line still being written.
    Plain(String),
}

impl Answer {
    /// An answer drawn as markdown (`markdown`) or as plain text.
    pub(super) fn new(markdown: bool) -> Self {
        if markdown {
            Self::Markdown(markdown::Feed::default())
        } else {
            Self::Plain(String::new())
        }
    }

    /// A piece of the answer: the rows it lets out, at `width` columns.
    pub(super) fn push(&mut self, text: &str, width: u16) -> Vec<Line<'static>> {
        match self {
            Self::Markdown(feed) => rows(&feed.push(text, usize::from(width))),
            Self::Plain(pending) => {
                pending.push_str(text);
                let whole = pending.rfind('\n').map_or(0, |at| at + 1);
                plain(&pending.drain(..whole).collect::<String>())
            }
        }
    }

    /// The answer has ended (or a thought, a tool call or the turn's end
    /// comes after it): every row it holds, at `width` columns.
    pub(super) fn finish(&mut self, width: u16) -> Vec<Line<'static>> {
        match self {
            Self::Markdown(feed) => rows(&feed.finish(usize::from(width))),
            Self::Plain(pending) => plain(&std::mem::take(pending)),
        }
    }

    /// What it holds, drawn as it stands at `width` columns; None when it
    /// holds nothing.
    pub(super) fn open(&self, width: u16) -> Option<Vec<Line<'static>>> {
        let rows = match self {
            Self::Markdown(feed) => rows(&feed.held(usize::from(width))),
            Self::Plain(pending) => plain(pending),
        };
        (!rows.is_empty()).then_some(rows)
    }
}

/// Plain answer text as rows, one per line (its last line break ends a
/// row; no text, no row).
fn plain(text: &str) -> Vec<Line<'static>> {
    if text.is_empty() {
        return Vec::new();
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    inert(text)
        .split('\n')
        .map(|line| Line::raw(line.to_owned()))
        .collect()
}

/// Markdown rows as ratatui's.
fn rows(drawn: &[markdown::Line]) -> Vec<Line<'static>> {
    drawn.iter().map(line).collect()
}

/// A markdown row as ratatui's: the same spans in the same styles. A
/// link's URL is in its text already; the pane makes no OSC 8 link of it.
fn line(row: &markdown::Line) -> Line<'static> {
    row.spans
        .iter()
        .map(|span| Span::styled(span.text.clone(), style(span.style)))
        .collect::<Vec<_>>()
        .into()
}

fn style(from: markdown::Style) -> Style {
    let mut style = Style::default();
    if let Some(fg) = from.fg {
        style = style.fg(match fg {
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

#[cfg(test)]
mod tests;
