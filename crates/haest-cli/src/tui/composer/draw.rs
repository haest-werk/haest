//! The composer on the screen: its text in rows of the pane's width under
//! the prompt's `> `, and where the caret is. A character that would act
//! on the terminal (a pasted escape) shows as its escape.

use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::Composer;
use crate::render::inert;

/// What the first row starts with, as at the line prompt.
pub(in crate::tui) const PREFIX: &str = "> ";

/// What every further row starts with, so the text lines up.
const INDENT: &str = "  ";

/// The composer's text in rows, and the caret's row and column in them.
struct Layout {
    rows: Vec<String>,
    caret: (usize, u16),
}

impl Composer {
    /// Rows are measured whole, as the terminal measures them: a variation
    /// selector widens the character before it (`⚠️` takes two columns),
    /// and the two go to the next row together.
    fn layout(&self, width: u16) -> Layout {
        let room = usize::from(width.saturating_sub(2).max(1));
        let mut rows = vec![String::new()];
        let mut caret = None;
        for (i, c) in self.text.char_indices() {
            let last = rows.len() - 1;
            if c == '\n' {
                if i == self.caret {
                    caret = Some((last, rows[last].width()));
                }
                rows.push(String::new());
                continue;
            }
            let mut buf = [0; 4];
            let shown = inert(c.encode_utf8(&mut buf));
            let before = rows[last].len();
            rows[last].push_str(&shown);
            if before > 0 && rows[last].width() > room {
                let mut from = before;
                if c.width() == Some(0) {
                    from = rows[last][..before]
                        .char_indices()
                        .next_back()
                        .map_or(before, |(at, _)| at);
                }
                let next = rows[last].split_off(from);
                rows.push(next);
            }
            if i == self.caret {
                let row = rows.len() - 1;
                let at = rows[row].len() - shown.len();
                caret = Some((row, rows[row][..at].width()));
            }
        }
        let caret = caret.unwrap_or_else(|| {
            let column = rows.last().map_or(0, |r| r.width());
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

    /// How many rows it takes at `width` columns.
    pub(in crate::tui) fn height(&self, width: u16) -> u16 {
        u16::try_from(self.layout(width).rows.len()).unwrap_or(u16::MAX)
    }

    /// Drawn in `area` (the rows around the caret when not all fit), and
    /// where the caret is on the screen.
    pub(in crate::tui) fn render(&self, area: Rect, buf: &mut Buffer) -> Position {
        let Layout { rows, caret } = self.layout(area.width);
        let height = usize::from(area.height.max(1));
        let first = (caret.0 + 1).saturating_sub(height);
        for (y, (i, row)) in (area.y..).zip(rows.iter().enumerate().skip(first).take(height)) {
            let lead = if i == 0 { PREFIX } else { INDENT };
            let text = format!("{lead}{row}");
            buf.set_stringn(area.x, y, text, area.width.into(), Style::default());
        }
        let row = u16::try_from(caret.0 - first).unwrap_or(0);
        Position::new(area.x + 2 + caret.1, area.y + row)
    }
}
