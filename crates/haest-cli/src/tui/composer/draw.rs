//! The composer on the screen: its text in rows of the pane's width under
//! the prompt's `❯ ` (the accent: where the human's turn starts), and where
//! the caret is. A character that would act on the terminal (a pasted
//! escape) shows as its escape.

use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::Composer;
use crate::{markdown, palette, render::inert, tui::transcript::ratatui_style};

/// What the first row starts with, as at the line prompt.
pub(in crate::tui) const PREFIX: &str = crate::render::PROMPT;

/// What every further row starts with, so the text lines up.
const INDENT: &str = "  ";

/// The columns the prefix and the indent take.
const LEAD: u16 = 2;

/// The composer's text in rows of the pane's width, and the caret's row
/// and column in them: laid out once for each draw.
pub(in crate::tui) struct Layout {
    rows: Vec<String>,
    caret: (usize, u16),
}

impl Composer {
    /// Its layout at `width` columns. Characters are measured as the
    /// terminal draws them: a character that takes no column of its own (a
    /// variation selector) goes with the one before it and is measured
    /// with it (`⚠️` takes two columns), and the two go to the next row
    /// together. Each row's width is kept as it grows, so the text is gone
    /// through once.
    pub(in crate::tui) fn layout(&self, width: u16) -> Layout {
        let room = usize::from(width.saturating_sub(LEAD).max(1));
        let mut rows = vec![String::new()];
        // The last row's width; where its last character (with what goes
        // with it) starts, and its width.
        let mut column = 0;
        let mut last = (0, 0);
        let mut caret = None;
        for (i, c) in self.text.char_indices() {
            if c == '\n' {
                if i == self.caret {
                    caret = Some((rows.len() - 1, column));
                }
                rows.push(String::new());
                (column, last) = (0, (0, 0));
                continue;
            }
            let mut buf = [0; 4];
            let shown = inert(c.encode_utf8(&mut buf));
            let row = rows.len() - 1;
            let joins = c.width() == Some(0) && !rows[row].is_empty();
            let start = if joins { last.0 } else { rows[row].len() };
            rows[row].push_str(&shown);
            let wide = rows[row][start..].width();
            let before = if joins { column - last.1 } else { column };
            // Where it starts: its row and column, and its byte in the row.
            let (at, start) = if before > 0 && before + wide > room {
                let next = rows[row].split_off(start);
                rows.push(next);
                ((row + 1, 0), 0)
            } else {
                ((row, before), start)
            };
            if i == self.caret {
                caret = Some(at);
            }
            (column, last) = (at.1 + wide, (start, wide));
        }
        let caret = caret.unwrap_or_else(|| {
            if column >= room {
                rows.push(String::new());
                (rows.len() - 1, 0)
            } else {
                (rows.len() - 1, column)
            }
        });
        let caret = (caret.0, u16::try_from(caret.1).unwrap_or(u16::MAX));
        Layout { rows, caret }
    }
}

impl Layout {
    /// How many rows it takes.
    pub(in crate::tui) fn height(&self) -> u16 {
        u16::try_from(self.rows.len()).unwrap_or(u16::MAX)
    }

    /// Drawn in `area` (the rows around the caret when not all fit), and
    /// where the caret is on the screen.
    pub(in crate::tui) fn render(&self, area: Rect, buf: &mut Buffer) -> Position {
        let (row, column) = self.caret;
        let height = usize::from(area.height.max(1));
        let first = (row + 1).saturating_sub(height);
        let shown = self.rows.iter().enumerate().skip(first).take(height);
        let accent = ratatui_style(markdown::Style::fg(palette::current().accent));
        for (y, (i, text)) in (area.y..).zip(shown) {
            let lead = if i == 0 { PREFIX } else { INDENT };
            buf.set_stringn(area.x, y, lead, area.width.into(), accent);
            let room = usize::from(area.width.saturating_sub(LEAD));
            buf.set_stringn(area.x + LEAD, y, text, room, Style::default());
        }
        let y = u16::try_from(row - first).unwrap_or(0);
        Position::new(area.x + LEAD + column, area.y + y)
    }
}
