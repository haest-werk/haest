//! The model's answer in the transcript. Its text streams in pieces; each
//! goes into the scrollback once it is whole, drawn at the width of that
//! moment, and the rest shows in the pane meanwhile, drawn again at each
//! frame. Every row of answer text is made by [`draw`], the one place to
//! style it: markdown (`markdown = auto`, PLAN D78) or plain text.

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::{markdown, render::inert};

/// The answer being written: its text not in the scrollback yet.
#[derive(Debug, Default)]
pub(super) struct Answer {
    pending: String,
    /// Drawn as markdown; else as plain text.
    markdown: bool,
    /// Some of this answer is in the scrollback: the next block is set off
    /// from it by a blank line, as the line mode sets it off.
    drawn: bool,
}

impl Answer {
    /// An answer drawn as markdown (`markdown`) or as plain text.
    pub(super) fn new(markdown: bool) -> Self {
        Self {
            markdown,
            ..Self::default()
        }
    }

    /// A piece of the answer: the rows it makes whole, at `width` columns.
    /// Markdown is whole a block at a time; plain text a line at a time.
    pub(super) fn push(&mut self, text: &str, width: u16) -> Vec<Line<'static>> {
        self.pending.push_str(text);
        let whole = if self.markdown {
            markdown::settled(&self.pending)
        } else {
            self.pending.rfind('\n').map_or(0, |at| at + 1)
        };
        self.take(whole, width)
    }

    /// The answer has ended (or a thought, a tool call or the turn's end
    /// comes after it): every row it holds, at `width` columns.
    pub(super) fn finish(&mut self, width: u16) -> Vec<Line<'static>> {
        let rows = self.take(self.pending.len(), width);
        self.drawn = false;
        rows
    }

    /// The text up to `upto`, drawn, out of the pending text.
    fn take(&mut self, upto: usize, width: u16) -> Vec<Line<'static>> {
        if upto == 0 {
            return Vec::new();
        }
        let text: String = self.pending.drain(..upto).collect();
        let rows = self.set_off(draw(&text, width, self.markdown));
        self.drawn |= !rows.is_empty();
        rows
    }

    /// What is not whole yet, drawn as it stands at `width` columns; None
    /// when there is none.
    pub(super) fn open(&self, width: u16) -> Option<Vec<Line<'static>>> {
        if self.pending.is_empty() {
            return None;
        }
        let rows = self.set_off(draw(&self.pending, width, self.markdown));
        (!rows.is_empty()).then_some(rows)
    }

    /// `rows`, after a blank line when a block of this answer is in the
    /// scrollback already (markdown only: plain text keeps its own lines).
    fn set_off(&self, mut rows: Vec<Line<'static>>) -> Vec<Line<'static>> {
        if self.markdown && self.drawn && !rows.is_empty() {
            rows.insert(0, Line::default());
        }
        rows
    }
}

/// Answer text as rows of the transcript at `width` columns: markdown
/// drawn by the line mode's own renderer, mapped onto ratatui's styles one
/// for one; or plain text, a row per line (its last line break ends a
/// row). Either way nothing in it can act on the terminal ([`inert`]).
pub(super) fn draw(text: &str, width: u16, markdown: bool) -> Vec<Line<'static>> {
    if markdown {
        return markdown::draw(text, usize::from(width))
            .iter()
            .map(line)
            .collect();
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    inert(text)
        .split('\n')
        .map(|line| Line::raw(line.to_owned()))
        .collect()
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
