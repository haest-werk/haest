//! The composer on the screen: its text in rows of the pane's width under
//! the prompt's `❯ ` (the accent: where the human's turn starts), and where
//! the caret is. A character that would act on the terminal (a pasted
//! escape) shows as its escape.

use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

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

/// Where a tab goes to: the next multiple of this many columns, as on a
/// terminal and at the line prompt.
const TAB_STOP: usize = 8;

/// The columns a character (a grapheme cluster) takes in the pane at
/// `column`: a tab up to the next stop, anything else drawn inert (one with
/// an escaped part takes its escape's).
pub(super) fn columns(cluster: &str, column: usize) -> usize {
    if cluster == "\t" {
        TAB_STOP - column % TAB_STOP
    } else {
        inert(cluster).width()
    }
}

impl Composer {
    /// Its layout at `width` columns. The text goes a character (a grapheme
    /// cluster) at a time, measured as the terminal draws it (`⚠️`, a sign
    /// and a variation selector, takes two columns; so does a flag, two
    /// code points of one column each; a tab goes to the next stop, drawn
    /// as spaces), and a character that does not fit
    /// at the end of a row goes to the next one whole. Each row's width is
    /// kept as it grows, so the text is gone through once.
    pub(in crate::tui) fn layout(&self, width: u16) -> Layout {
        let room = usize::from(width.saturating_sub(LEAD).max(1));
        let mut rows = vec![String::new()];
        // The last row's width.
        let mut column = 0;
        let mut caret = None;
        for (i, cluster) in self.text.grapheme_indices(true) {
            // Before the first character at or after the caret: after the
            // one it is inside, while what was just typed joins one.
            let caret_here = caret.is_none() && i >= self.caret;
            // A CR before a newline is in its cluster: shown, then the row ends.
            if let Some(cr) = cluster.strip_suffix('\n') {
                let row = rows.len() - 1;
                if caret_here {
                    caret = Some((row, column));
                }
                rows[row].push_str(&inert(cr));
                rows.push(String::new());
                column = 0;
                continue;
            }
            let mut wide = columns(cluster, column);
            if column > 0 && column + wide > room {
                rows.push(String::new());
                column = 0;
                wide = columns(cluster, column);
            }
            let row = rows.len() - 1;
            if caret_here {
                caret = Some((row, column));
            }
            // The buffer draws no control character: a tab is its spaces.
            if cluster == "\t" {
                rows[row].extend(std::iter::repeat_n(' ', wide));
            } else {
                rows[row].push_str(&inert(cluster));
            }
            column += wide;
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
