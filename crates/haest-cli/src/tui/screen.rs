//! The terminal the pane is drawn on, as the few things the pane does to
//! it. The live screen writes escape sequences to stdout; the tests' is
//! ratatui's `TestBackend`, which keeps a scrollback they read.

use std::io::{self, Write};

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    queue,
    terminal::{Clear, ClearType},
};
use ratatui_core::{
    backend::Backend,
    buffer::Cell,
    layout::{Position, Size},
};
use ratatui_crossterm::CrosstermBackend;

/// What the pane does to a terminal.
pub(super) trait Screen {
    /// Its size in cells.
    fn size(&mut self) -> io::Result<Size>;

    /// Where its cursor is.
    fn cursor(&mut self) -> io::Result<Position>;

    /// These cells, each at its place.
    fn draw<'a>(&mut self, cells: impl Iterator<Item = (u16, u16, &'a Cell)>) -> io::Result<()>;

    /// Rows `0..bottom` move up `n` rows: the top `n` go into the
    /// terminal's scrollback, and `n` blank rows open at the bottom of them.
    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()>;

    /// Every row from `row` down is blanked.
    fn clear_from(&mut self, row: u16) -> io::Result<()>;

    /// The row from `at` to its end is erased: a terminal that rewraps its
    /// rows on a resize counts that row as ending at `at`, where spaces
    /// written over it would count.
    fn clear_row(&mut self, at: Position) -> io::Result<()>;

    /// The cursor to `at`, the caret `shown` there or hidden.
    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()>;

    /// What was written reaches the terminal.
    fn flush(&mut self) -> io::Result<()>;

    /// From `true` to `false`, the terminal shows nothing of what is
    /// written, then all of it at once: the pane never flickers.
    fn sync(&mut self, on: bool) -> io::Result<()>;
}

/// The terminal shows nothing of what is written from here ([`Screen::sync`]).
const SYNC_ON: &[u8] = b"\x1b[?2026h";

/// ... and all of it from here. The way out writes it too: a draw cut short
/// leaves no update held back.
pub(super) const SYNC_OFF: &[u8] = b"\x1b[?2026l";

/// This process's terminal, through stdout.
pub(super) struct Live(CrosstermBackend<io::Stdout>);

impl Live {
    pub(super) fn new() -> Self {
        Self(CrosstermBackend::new(io::stdout()))
    }
}

impl Screen for Live {
    fn size(&mut self) -> io::Result<Size> {
        let (width, height) = crossterm::terminal::size()?;
        Ok(Size { width, height })
    }

    /// Asked, and waited for (up to 2 s at a terminal that never answers)
    /// with the runtime's other tasks moved off this thread.
    fn cursor(&mut self) -> io::Result<Position> {
        let (x, y) = super::blocking(crossterm::cursor::position)?;
        Ok(Position { x, y })
    }

    fn draw<'a>(&mut self, cells: impl Iterator<Item = (u16, u16, &'a Cell)>) -> io::Result<()> {
        self.0.draw(cells)
    }

    /// A scroll region from the top row down to `bottom`, and a line feed
    /// at its last row for each row: what every terminal saves into its
    /// scrollback (Codex's insert_history does the same), where a scroll
    /// command (`CSI S`) may not be.
    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()> {
        if bottom == 0 || n == 0 {
            return Ok(());
        }
        write!(self.0, "\x1b[1;{bottom}r")?;
        queue!(self.0, MoveTo(0, bottom - 1))?;
        for _ in 0..n {
            self.0.write_all(b"\n")?;
        }
        self.0.write_all(b"\x1b[r")
    }

    fn clear_from(&mut self, row: u16) -> io::Result<()> {
        queue!(self.0, MoveTo(0, row), Clear(ClearType::FromCursorDown))
    }

    fn clear_row(&mut self, at: Position) -> io::Result<()> {
        queue!(self.0, MoveTo(at.x, at.y), Clear(ClearType::UntilNewLine))
    }

    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()> {
        queue!(self.0, MoveTo(at.x, at.y))?;
        if shown {
            queue!(self.0, Show)
        } else {
            queue!(self.0, Hide)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.0)
    }

    /// Synchronized output (`?2026`); a terminal without it ignores it.
    fn sync(&mut self, on: bool) -> io::Result<()> {
        self.0.write_all(if on { SYNC_ON } else { SYNC_OFF })?;
        if on {
            Ok(())
        } else {
            Backend::flush(&mut self.0)
        }
    }
}

#[cfg(test)]
impl Screen for ratatui_core::backend::TestBackend {
    fn size(&mut self) -> io::Result<Size> {
        let Ok(size) = Backend::size(self);
        Ok(size)
    }

    fn cursor(&mut self) -> io::Result<Position> {
        let Ok(at) = self.get_cursor_position();
        Ok(at)
    }

    fn draw<'a>(&mut self, cells: impl Iterator<Item = (u16, u16, &'a Cell)>) -> io::Result<()> {
        let Ok(()) = Backend::draw(self, cells);
        Ok(())
    }

    /// As a terminal does it: a region of one row is no region (DECSTBM
    /// wants its top above its bottom), and nothing scrolls.
    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()> {
        if bottom >= 2 {
            let Ok(()) = self.scroll_region_up(0..bottom, n);
        }
        Ok(())
    }

    fn clear_from(&mut self, row: u16) -> io::Result<()> {
        let Ok(()) = self.set_cursor_position(Position { x: 0, y: row });
        let Ok(()) = self.clear_region(ratatui_core::backend::ClearType::AfterCursor);
        Ok(())
    }

    fn clear_row(&mut self, at: Position) -> io::Result<()> {
        let Ok(()) = self.set_cursor_position(at);
        let Ok(()) = self.clear_region(ratatui_core::backend::ClearType::UntilNewLine);
        Ok(())
    }

    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()> {
        let Ok(()) = self.set_cursor_position(at);
        let Ok(()) = if shown {
            self.show_cursor()
        } else {
            self.hide_cursor()
        };
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn sync(&mut self, _on: bool) -> io::Result<()> {
        Ok(())
    }
}
