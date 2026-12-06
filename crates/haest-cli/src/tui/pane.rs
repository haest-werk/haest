//! The pane, top to bottom, as Claude Code and pi frame it: the answer's
//! line still being written, the activity row (a blank row above it while
//! it says something, as between blocks), a rule, where the human
//! types (the composer, or the approval asked), a rule, the slash commands
//! Tab completes, and the two rows that say where, with which model and at
//! what cost (PLAN D85). When it is taller than the screen allows, the
//! answer's line goes first, then the completions, then the two rows, then
//! the composer shrinks to the rows around its caret. Each part comes
//! measured at the pane's width, once for each draw. The blank row above
//! the activity goes before anything else.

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
    /// The inputs that wait for a turn, one row each, above the activity.
    pub queued: Vec<Line<'static>>,
    /// What runs, above the composer's rule.
    pub activity: Line<'static>,
    pub entry: Entry,
    pub completions: Vec<&'a str>,
    /// Where, which model, what it cost: under the composer's rule.
    pub footer: [Line<'static>; 2],
}

/// The rows the activity row and the two rules always take.
const FRAME: u16 = 3;

/// How many rows each part takes.
struct Heights {
    open: u16,
    /// The blank row above the activity row while it says something.
    gap: u16,
    queued: u16,
    entry: u16,
    completions: u16,
    footer: u16,
}

impl Heights {
    fn total(&self) -> u16 {
        FRAME + self.open + self.gap + self.queued + self.entry + self.completions + self.footer
    }
}

impl Pane<'_> {
    /// The rows each part gets within `max`.
    fn heights(&self, max: u16) -> Heights {
        let mut r = Heights {
            open: count(self.open.len()),
            gap: u16::from(self.activity.width() > 0 || !self.queued.is_empty()),
            queued: count(self.queued.len()),
            entry: self.entry.height(),
            completions: u16::from(!self.completions.is_empty()),
            footer: count(self.footer.len()),
        };
        if r.total() > max {
            r.gap = 0;
        }
        if r.total() > max {
            r.open = r.open.saturating_sub(r.total() - max);
        }
        if r.total() > max {
            r.queued = r.queued.saturating_sub(r.total() - max);
        }
        if r.total() > max {
            r.completions = 0;
        }
        if r.total() > max {
            r.footer = 0;
        }
        if r.total() > max {
            r.entry = max.saturating_sub(FRAME).max(1);
        }
        r
    }

    /// Its height, at most `max` rows.
    pub(super) fn height(&self, max: u16) -> u16 {
        self.heights(max).total()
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
        y += r.gap;
        for line in self.queued.iter().take(usize::from(r.queued)) {
            buf.set_line(area.x, y, line, area.width);
            y += 1;
        }
        buf.set_line(area.x, y, &self.activity, area.width);
        y += 1;
        rule(buf, y);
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
        let mut y = entry.bottom();
        rule(buf, y);
        y += 1;
        if r.completions > 0 {
            let names: Vec<String> = self.completions.iter().map(|c| format!("/{c}")).collect();
            buf.set_stringn(area.x, y, names.join("  "), area.width.into(), dim());
            y += 1;
        }
        for line in self.footer.iter().take(usize::from(r.footer)) {
            buf.set_line(area.x, y, line, area.width);
            y += 1;
        }
        Some(caret)
    }
}

/// A rule across the pane at row `y`: the composer's frame. It ends where
/// the transcript's blocks end, a column short of the screen's edge
/// ([`edge`]).
fn rule(buf: &mut Buffer, y: u16) {
    let area = buf.area;
    let width = edge(area.width);
    let line = "─".repeat(usize::from(width));
    buf.set_stringn(area.x, y, line, width.into(), dim());
}

/// The columns the pane's frame and rows take of `width`: as many as a
/// block in the transcript (the human's turn, a tool call), one fewer than
/// the screen's, so every right edge is one.
pub(super) fn edge(width: u16) -> u16 {
    width.saturating_sub(1).max(1)
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// A count of rows as a screen's.
fn count(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}
