//! The pane, top to bottom: the answer's line still being written, the
//! status row, where the human types (the composer, or the approval asked),
//! and the slash commands Tab completes. When it is taller than the screen
//! allows, the answer's line goes first, then the completions, then the
//! composer shrinks to the rows around its caret. Each part comes measured
//! at the pane's width, once for each draw.

use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::Line,
};

use super::composer::Layout;

/// Where the human types.
pub(super) enum Entry {
    Composer(Layout),
    /// The approval's last line with what was typed to it, in rows.
    Ask(Vec<Line<'static>>),
}

impl Entry {
    fn height(&self) -> u16 {
        match self {
            Self::Composer(layout) => layout.height(),
            Self::Ask(rows) => count(rows.len()),
        }
    }
}

/// What the pane shows.
pub(super) struct Pane<'a> {
    /// The answer's line still being written, in rows.
    pub open: Vec<Line<'static>>,
    pub status: Line<'static>,
    pub entry: Entry,
    pub completions: Vec<&'a str>,
}

/// How many rows each part takes.
struct Heights {
    open: u16,
    entry: u16,
    completions: u16,
}

impl Pane<'_> {
    /// The rows each part gets within `max`.
    fn heights(&self, max: u16) -> Heights {
        let mut r = Heights {
            open: count(self.open.len()),
            entry: self.entry.height(),
            completions: u16::from(!self.completions.is_empty()),
        };
        let total = |r: &Heights| 1 + r.open + r.entry + r.completions;
        if total(&r) > max {
            r.open = r.open.saturating_sub(total(&r) - max);
        }
        if total(&r) > max {
            r.completions = 0;
        }
        if total(&r) > max {
            r.entry = max.saturating_sub(1).max(1);
        }
        r
    }

    /// Its height, at most `max` rows.
    pub(super) fn height(&self, max: u16) -> u16 {
        let r = self.heights(max);
        1 + r.open + r.entry + r.completions
    }

    /// Drawn into `buf` (the pane's area); where the caret goes.
    pub(super) fn render(&self, buf: &mut Buffer) -> Option<Position> {
        let area = buf.area;
        let r = self.heights(area.height);
        let mut y = area.y;
        let skip = self.open.len().saturating_sub(usize::from(r.open));
        for line in self.open.iter().skip(skip) {
            buf.set_line(area.x, y, line, area.width);
            y += 1;
        }
        buf.set_line(area.x, y, &self.status, area.width);
        y += 1;
        let entry = Rect::new(area.x, y, area.width, r.entry);
        let caret = match &self.entry {
            Entry::Composer(layout) => layout.render(entry, buf),
            Entry::Ask(rows) => {
                let shown = &rows[rows.len().saturating_sub(usize::from(r.entry))..];
                for (row, line) in (y..).zip(shown) {
                    buf.set_line(area.x, row, line, area.width);
                }
                let last = shown.last().map_or(0, Line::width);
                let x = u16::try_from(last).unwrap_or(u16::MAX);
                let x = x.min(area.width.saturating_sub(1));
                Position::new(area.x + x, y + count(shown.len()).saturating_sub(1))
            }
        };
        if r.completions > 0 {
            let y = entry.bottom();
            let names: Vec<String> = self.completions.iter().map(|c| format!("/{c}")).collect();
            let dim = Style::default().add_modifier(Modifier::DIM);
            buf.set_stringn(area.x, y, names.join("  "), area.width.into(), dim);
        }
        Some(caret)
    }
}

/// A count of rows as a screen's.
fn count(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}
