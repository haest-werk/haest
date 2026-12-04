//! The pane, top to bottom: the answer's line still being written, the
//! status row, where the human types (the composer, or the approval asked),
//! and the slash commands Tab completes. When it is taller than the screen
//! allows, the answer's line goes first, then the completions, then the
//! composer shrinks to the rows around its caret.

use super::{composer::Composer, transcript};
use crate::markdown;
use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::Line,
};

/// Where the human types.
pub(super) enum Input<'a> {
    Composer(&'a Composer),
    /// The approval's last line, and what was typed to it.
    Ask {
        prompt: &'a str,
        typed: &'a str,
    },
}

/// What the pane shows.
pub(super) struct Pane<'a> {
    /// The answer's line still being written.
    pub open: Vec<markdown::Line>,
    pub status: Line<'static>,
    pub input: Input<'a>,
    pub completions: Vec<&'a str>,
}

/// How many rows each part takes.
struct Rows {
    open: u16,
    input: u16,
    completions: u16,
}

impl Pane<'_> {
    fn open_rows(&self, width: u16) -> Vec<Line<'static>> {
        transcript::rows(&self.open, width)
    }

    fn ask_rows(prompt: &str, typed: &str, width: u16) -> Vec<Line<'static>> {
        transcript::rows(&[transcript::answered(prompt, typed)], width)
    }

    fn input_rows(&self, width: u16) -> u16 {
        match &self.input {
            Input::Composer(c) => c.height(width),
            Input::Ask { prompt, typed } => rows(Self::ask_rows(prompt, typed, width).len()),
        }
    }

    /// The rows each part gets within `max`.
    fn rows(&self, width: u16, max: u16) -> Rows {
        let mut r = Rows {
            open: rows(self.open_rows(width).len()),
            input: self.input_rows(width),
            completions: u16::from(!self.completions.is_empty()),
        };
        let total = |r: &Rows| 1 + r.open + r.input + r.completions;
        if total(&r) > max {
            r.open = r.open.saturating_sub(total(&r) - max);
        }
        if total(&r) > max {
            r.completions = 0;
        }
        if total(&r) > max {
            r.input = max.saturating_sub(1).max(1);
        }
        r
    }

    /// Its height at `width` columns, at most `max` rows.
    pub(super) fn height(&self, width: u16, max: u16) -> u16 {
        let r = self.rows(width, max);
        1 + r.open + r.input + r.completions
    }

    /// Drawn into `buf` (the pane's area); where the caret goes.
    pub(super) fn render(&self, buf: &mut Buffer) -> Option<Position> {
        let area = buf.area;
        let r = self.rows(area.width, area.height);
        let mut y = area.y;
        let open = self.open_rows(area.width);
        let skip = open.len().saturating_sub(usize::from(r.open));
        for line in open.iter().skip(skip) {
            buf.set_line(area.x, y, line, area.width);
            y += 1;
        }
        buf.set_line(area.x, y, &self.status, area.width);
        y += 1;
        let input = Rect::new(area.x, y, area.width, r.input);
        let caret = match &self.input {
            Input::Composer(c) => c.render(input, buf),
            Input::Ask { prompt, typed } => {
                let rows = Self::ask_rows(prompt, typed, area.width);
                let shown = &rows[rows.len().saturating_sub(usize::from(r.input))..];
                for (row, line) in (y..).zip(shown) {
                    buf.set_line(area.x, row, line, area.width);
                }
                let last = shown.last().map_or(0, Line::width);
                let x = u16::try_from(last).unwrap_or(u16::MAX);
                let x = x.min(area.width.saturating_sub(1));
                Position::new(area.x + x, y + rows_of(shown).saturating_sub(1))
            }
        };
        if r.completions > 0 {
            let y = input.bottom();
            let names: Vec<String> = self.completions.iter().map(|c| format!("/{c}")).collect();
            let dim = Style::default().add_modifier(Modifier::DIM);
            buf.set_stringn(area.x, y, names.join("  "), area.width.into(), dim);
        }
        Some(caret)
    }
}

/// A count of rows as a screen's.
fn rows(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

fn rows_of(lines: &[Line<'_>]) -> u16 {
    rows(lines.len())
}
