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
    style::Color,
};
use ratatui_crossterm::CrosstermBackend;

use crate::markdown;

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

    /// `cells` cells from `at` erased in the background `bg`: they show
    /// it, and hold no character a copy would take.
    fn fill(&mut self, at: Position, cells: u16, bg: markdown::Color) -> io::Result<()>;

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

/// This process's terminal, through stdout; with `NO_COLOR` set
/// (`no_color`), its cells are drawn in no colour.
pub(super) struct Live {
    out: CrosstermBackend<io::Stdout>,
    no_color: bool,
}

impl Live {
    pub(super) fn new(no_color: bool) -> Self {
        Self {
            out: CrosstermBackend::new(io::stdout()),
            no_color,
        }
    }
}

/// `cells` drawn on `out`; with `no_color`, each in its modifiers alone.
/// haest drops the colours itself: crossterm's own `NO_COLOR` writes an
/// empty SGR (`ESC [ ; m`) for each change of colour, which resets the
/// bold or dim the cell just set.
fn draw<'a, W: Write>(
    out: &mut CrosstermBackend<W>,
    cells: impl Iterator<Item = (u16, u16, &'a Cell)>,
    no_color: bool,
) -> io::Result<()> {
    if !no_color {
        return out.draw(cells);
    }
    let cells: Vec<(u16, u16, Cell)> = cells
        .map(|(x, y, cell)| {
            let mut cell = cell.clone();
            cell.fg = Color::Reset;
            cell.bg = Color::Reset;
            (x, y, cell)
        })
        .collect();
    out.draw(cells.iter().map(|(x, y, cell)| (*x, *y, cell)))
}

/// The size of the terminal [`Live`] draws on, stdout's, columns then rows:
/// never the controlling terminal's, where that is another.
pub(super) fn live_size() -> io::Result<(u16, u16)> {
    crate::modes::size(libc::STDOUT_FILENO)
}

impl Screen for Live {
    fn size(&mut self) -> io::Result<Size> {
        let (width, height) = live_size()?;
        Ok(Size { width, height })
    }

    /// Asked, and waited for (up to 2 s at a terminal that never answers)
    /// with the runtime's other tasks moved off this thread.
    fn cursor(&mut self) -> io::Result<Position> {
        let (x, y) = super::blocking(crossterm::cursor::position)?;
        Ok(Position { x, y })
    }

    fn draw<'a>(&mut self, cells: impl Iterator<Item = (u16, u16, &'a Cell)>) -> io::Result<()> {
        draw(&mut self.out, cells, self.no_color)
    }

    /// A scroll region from the top row down to `bottom`, and a line feed
    /// at its last row for each row: what every terminal saves into its
    /// scrollback (Codex's insert_history does the same), where a scroll
    /// command (`CSI S`) may not be.
    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()> {
        if bottom == 0 || n == 0 {
            return Ok(());
        }
        write!(self.out, "\x1b[1;{bottom}r")?;
        queue!(self.out, MoveTo(0, bottom - 1))?;
        for _ in 0..n {
            self.out.write_all(b"\n")?;
        }
        self.out.write_all(b"\x1b[r")
    }

    fn clear_from(&mut self, row: u16) -> io::Result<()> {
        queue!(self.out, MoveTo(0, row), Clear(ClearType::FromCursorDown))
    }

    fn clear_row(&mut self, at: Position) -> io::Result<()> {
        queue!(self.out, MoveTo(at.x, at.y), Clear(ClearType::UntilNewLine))
    }

    /// `ECH` in the background ([`markdown::erase`]); nothing with
    /// `NO_COLOR`, where a background is a color.
    fn fill(&mut self, at: Position, cells: u16, bg: markdown::Color) -> io::Result<()> {
        if self.no_color {
            return Ok(());
        }
        queue!(self.out, MoveTo(at.x, at.y))?;
        let erase = markdown::erase(bg, usize::from(cells));
        self.out.write_all(erase.as_bytes())
    }

    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()> {
        queue!(self.out, MoveTo(at.x, at.y))?;
        if shown {
            queue!(self.out, Show)
        } else {
            queue!(self.out, Hide)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.out)
    }

    /// Synchronized output (`?2026`); a terminal without it ignores it.
    fn sync(&mut self, on: bool) -> io::Result<()> {
        self.out.write_all(if on { SYNC_ON } else { SYNC_OFF })?;
        if on {
            Ok(())
        } else {
            Backend::flush(&mut self.out)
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

    /// Its cells hold no erased state: blank cells in the background.
    fn fill(&mut self, at: Position, cells: u16, bg: markdown::Color) -> io::Result<()> {
        let mut blank = Cell::new(" ");
        blank.set_bg(super::transcript::ratatui_color(bg));
        let row = (at.x..at.x.saturating_add(cells)).map(|x| (x, at.y, &blank));
        let Ok(()) = Backend::draw(self, row);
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

#[cfg(test)]
mod tests {
    use ratatui_core::{
        buffer::Cell,
        style::{Color, Modifier},
    };
    use ratatui_crossterm::CrosstermBackend;

    /// A bold red cell and a dim one after it.
    fn cells() -> [Cell; 2] {
        let mut bold = Cell::new("a");
        bold.set_fg(Color::Red).modifier = Modifier::BOLD;
        let mut dim = Cell::new("b");
        dim.modifier = Modifier::DIM;
        [bold, dim]
    }

    /// Each SGR sequence `out` holds, its parameters.
    fn sgr(out: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(out)
            .split('\x1b')
            .filter_map(|seq| seq.strip_prefix('[')?.split_once('m'))
            .map(|(codes, _)| codes.to_owned())
            .collect()
    }

    /// With `NO_COLOR`, the cells are drawn with their modifiers and no
    /// colour, and nothing in between resets those modifiers.
    #[test]
    fn with_no_color_cells_keep_their_modifiers_and_lose_their_colour() {
        let mut written = Vec::new();
        let cells = cells();
        let at = cells
            .iter()
            .enumerate()
            .map(|(x, c)| (u16::try_from(x).unwrap(), 0, c));
        super::draw(&mut CrosstermBackend::new(&mut written), at, true).unwrap();
        let text = String::from_utf8_lossy(&written);
        let before_b = &written[..text.find('b').unwrap()];
        let codes = sgr(before_b);
        assert!(
            codes.iter().any(|c| c == "1"),
            "bold: {codes:?} in {text:?}"
        );
        assert!(
            codes.iter().all(|c| !c.is_empty()
                && !c.starts_with(';')
                && c.split(';')
                    .all(|n| !matches!(n.parse::<u8>(), Ok(30..=49 | 90..=107)))),
            "no colour and no reset: {codes:?} in {text:?}"
        );
    }
}
