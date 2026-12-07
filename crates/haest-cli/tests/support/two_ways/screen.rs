//! What a terminal shows of the bytes haest wrote to it, cell by cell (each
//! cell's text and look) and where its cursor is, and the two ways' screens
//! compared so. Only what changes from run to run is masked ([`masks`]):
//! anything else that differs is a difference ([`diff`]).
//!
//! What the emulator (vt100 0.18.1) drops is not compared: it has no
//! strikethrough (SGR 9) and ignores OSC 8 (links), so a difference in
//! either between the two ways is not caught.

pub(crate) mod diff;
pub(crate) mod masks;

use std::{num::NonZeroU16, ops::Range};

use vt100::Color;

use crate::support::pty::{FRAME_BEGIN, FRAME_END, rfind};

/// The terminal's size: columns and rows. Rows enough that a case's turns
/// stay on the screen.
pub(crate) const COLS: u16 = 100;
pub(crate) const ROWS: u16 = 60;

/// A terminal of [`COLS`] by [`ROWS`] that was sent `bytes`.
pub(crate) fn emulated(bytes: &[u8]) -> vt100::Parser {
    emulated_sized(bytes, COLS, ROWS)
}

/// A terminal `cols` by `rows` that was sent `bytes`.
pub(crate) fn emulated_sized(bytes: &[u8], cols: u16, rows: u16) -> vt100::Parser {
    let size = |n| NonZeroU16::new(n).expect("a terminal has rows and columns");
    let mut parser = vt100::Parser::new(size(rows), size(cols), 10_000);
    parser.process(bytes);
    parser
}

/// What a terminal has shown of `bytes`: all but a frame still being drawn
/// (a [`FRAME_BEGIN`] with no [`FRAME_END`] after it), which it holds back
/// until the frame ends. What comes after the last frame shows.
pub(crate) fn drawn(bytes: &[u8]) -> &[u8] {
    match rfind(bytes, FRAME_BEGIN) {
        Some(begin) if rfind(bytes, FRAME_END).is_none_or(|end| end < begin) => &bytes[..begin],
        _ => bytes,
    }
}

/// How a cell's text is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a cell's modes as vt100 says them, each on or off on its own"
)]
pub(crate) struct Look {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Look {
    fn of(cell: &vt100::Cell) -> Self {
        Self {
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
        }
    }

    /// A blank cell in this look shows nothing: no background, no line.
    fn unseen_blank(self) -> bool {
        self.bg == Color::Default && !self.inverse && !self.underline
    }
}

/// One cell: what is in it (a blank is a space) and how it is drawn. A
/// wide character takes two columns, its cell and the one after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    pub text: String,
    pub look: Look,
    pub wide: bool,
}

/// One row of cells, without the blanks that show nothing at its end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row(pub Vec<Cell>);

impl Row {
    /// `text` in cells of `look`, a character each.
    pub(crate) fn plain(text: &str, look: Look) -> Self {
        let cell = |c: char| Cell {
            text: c.to_string(),
            look,
            wide: false,
        };
        Self(text.chars().map(cell).collect())
    }

    /// What the row says.
    pub(crate) fn text(&self) -> String {
        self.0.iter().map(|cell| cell.text.as_str()).collect()
    }

    /// `with` in place of the cells that hold `range` of [`Row::text`], in
    /// the look of the first of them.
    pub(crate) fn splice(&mut self, range: Range<usize>, with: &str) {
        let mut starts = Vec::with_capacity(self.0.len());
        let mut at = 0;
        for cell in &self.0 {
            starts.push(at);
            at += cell.text.len();
        }
        let first = starts
            .partition_point(|&s| s <= range.start)
            .saturating_sub(1);
        let end = starts.partition_point(|&s| s < range.end).max(first);
        let look = self
            .0
            .get(first)
            .map_or_else(Look::default, |cell| cell.look);
        self.0.splice(first..end, Self::plain(with, look).0);
    }

    /// Each `from` in the row as `to`.
    pub(crate) fn replace(&mut self, from: &str, to: &str) {
        if from.is_empty() {
            return;
        }
        let mut at = 0;
        while let Some(found) = self.text().get(at..).and_then(|rest| rest.find(from)) {
            let start = at + found;
            self.splice(start..start + from.len(), to);
            at = start + to.len();
        }
    }
}

/// A screen: its scrollback then its screen's rows, the blank rows at the
/// end left out, and the cursor (a row of those, and a column) unless it
/// is hidden.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Screen {
    pub rows: Vec<Row>,
    pub cursor: Option<(usize, u16)>,
}

impl Screen {
    /// What a terminal of [`COLS`] by [`ROWS`] that was sent `bytes` shows.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        Self::of_sized(bytes, COLS, ROWS)
    }

    /// What a terminal `cols` by `height` that was sent `bytes` shows.
    pub(crate) fn of_sized(bytes: &[u8], cols: u16, height: u16) -> Self {
        let mut parser = emulated_sized(bytes, cols, height);
        let screen = parser.screen_mut();
        let cursor = (!screen.hide_cursor()).then(|| screen.cursor_position());
        screen.set_scrollback(usize::MAX);
        let back = screen.scrollback();
        let mut rows = Vec::new();
        let mut left = back;
        while left > 0 {
            screen.set_scrollback(left);
            let take = left.min(usize::from(height));
            rows.extend((0..take).map(|r| row_at(screen, r, cols)));
            left -= take;
        }
        screen.set_scrollback(0);
        rows.extend((0..usize::from(height)).map(|r| row_at(screen, r, cols)));
        let end = rows
            .iter()
            .rposition(|r| !r.0.is_empty())
            .map_or(0, |i| i + 1);
        rows.truncate(end);
        let cursor = cursor.map(|(row, col)| (back + usize::from(row), col));
        Self { rows, cursor }
    }

    /// What the screen says, a line per row.
    pub(crate) fn text(&self) -> String {
        let rows: Vec<String> = self.rows.iter().map(Row::text).collect();
        rows.join("\n")
    }
}

/// Row `row` of what `screen`, `cols` wide, shows now (its scrollback as
/// set).
fn row_at(screen: &vt100::Screen, row: usize, cols: u16) -> Row {
    let row = u16::try_from(row).expect("a screen's row");
    let cells = (0..cols).filter_map(|col| screen.cell(row, col));
    let mut cells: Vec<Cell> = cells
        .filter(|cell| !cell.is_wide_continuation())
        .map(|cell| Cell {
            text: match cell.contents() {
                "" => " ".to_owned(),
                text => text.to_owned(),
            },
            look: Look::of(cell),
            wide: cell.is_wide(),
        })
        .collect();
    let shown = cells
        .iter()
        .rposition(|cell| cell.text != " " || !cell.look.unseen_blank());
    cells.truncate(shown.map_or(0, |i| i + 1));
    Row(cells)
}

/// `screen` from the row that echoes the first line typed (`❯ <line>`) on:
/// what the keys did, without how the terminal was greeted (a case of its
/// own). All of it when no line was typed. The cursor is the cut screen's,
/// or none where it was above the cut.
pub(crate) fn from_the_first_line_typed(screen: Screen) -> Screen {
    let typed = screen.rows.iter().position(|row| {
        row.text()
            .strip_prefix("❯ ")
            .is_some_and(|line| !line.trim().is_empty())
    });
    let Some(cut) = typed else {
        return screen;
    };
    Screen {
        rows: screen.rows[cut..].to_vec(),
        cursor: screen
            .cursor
            .and_then(|(row, col)| Some((row.checked_sub(cut)?, col))),
    }
}
