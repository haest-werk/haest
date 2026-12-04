//! The pane's place on the screen: the bottom rows are the pane's, and
//! every finished line goes above it, into the terminal's own scrollback,
//! which survives haest. ratatui's `Terminal` keeps an inline viewport of
//! one fixed height; the pane grows and shrinks with what it shows (a
//! composer of several lines, an approval ask), so it keeps its own area
//! here, over a [`Screen`], as Codex's `custom_terminal.rs` does over
//! ratatui's.

use std::io;

use ratatui_core::{
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
    text,
};
use unicode_width::UnicodeWidthStr;

use super::{screen::Screen, transcript};
use crate::markdown::Line;

pub(super) struct Inline<S: Screen> {
    screen: S,
    /// The pane's rows.
    area: Rect,
    /// The screen's size as last seen.
    size: Size,
    /// What the pane shows: the next draw writes only what changed.
    shown: Buffer,
    /// Where the cursor was left: the caret, or the pane's first cell
    /// while the caret is hidden. A terminal that rewraps its lines on a
    /// resize moves it with them ([`Self::resize`]).
    cursor: Position,
}

impl<S: Screen> Inline<S> {
    /// The pane on `screen`, from the cursor's row ([`Self::restart`]).
    pub(super) fn new(screen: S) -> io::Result<Self> {
        let mut inline = Self {
            screen,
            area: Rect::default(),
            size: Size::default(),
            shown: Buffer::empty(Rect::default()),
            cursor: Position::default(),
        };
        inline.restart()?;
        Ok(inline)
    }

    /// The pane from the cursor's row (the next one when the cursor is not
    /// at the start of its row), with no rows yet: as it starts, and when
    /// haest goes on after Ctrl+Z, under what the shell wrote meanwhile.
    pub(super) fn restart(&mut self) -> io::Result<()> {
        self.size = self.screen.size()?;
        let at = self.screen.cursor()?;
        let top = if at.x > 0 {
            at.y.saturating_add(1)
        } else {
            at.y
        };
        self.area = Rect::new(0, top, self.size.width, 0);
        self.shown = Buffer::empty(self.area);
        self.cursor = self.area.as_position();
        Ok(())
    }

    /// The pane's rows now.
    pub(super) fn area(&self) -> Rect {
        self.area
    }

    /// The screen's width now, which lines are wrapped to and the pane is
    /// measured at: when it changed, the pane follows it first
    /// ([`Self::follow_screen`]), so [`Self::max_height`] is now's too.
    pub(super) fn width(&mut self) -> io::Result<u16> {
        self.follow_screen()?;
        Ok(self.size.width)
    }

    /// The most rows the pane may take ([`tallest`]), on the screen as
    /// last seen.
    pub(super) fn max_height(&self) -> u16 {
        tallest(self.size.height)
    }

    /// The pane `height` rows tall (up to [`Self::max_height`]), drawn by
    /// `render`, which says where the caret goes (None: hidden). Only the
    /// cells that changed are written, and a row that got shorter has its
    /// rest erased, so the terminal's row ends where its text does
    /// ([`Self::to_cursor`] counts on that).
    pub(super) fn draw(
        &mut self,
        height: u16,
        render: impl FnOnce(&mut Buffer) -> Option<Position>,
    ) -> io::Result<()> {
        self.follow_screen()?;
        self.fit(height)?;
        let mut next = Buffer::empty(self.area);
        let caret = render(&mut next);
        let (was, now) = (ends(&self.shown), ends(&next));
        let top = self.area.y;
        let written = self.shown.diff(&next).into_iter();
        self.screen
            .draw(written.filter(|&(x, y, _)| x < now[usize::from(y - top)]))?;
        for ((y, &was), &now) in (top..).zip(&was).zip(&now) {
            if now < was {
                self.screen.clear_row(Position::new(now, y))?;
            }
        }
        self.cursor = caret.unwrap_or(self.area.as_position());
        self.screen.caret(self.cursor, caret.is_some())?;
        self.screen.flush()?;
        self.shown = next;
        Ok(())
    }

    /// The pane takes `height` rows: past the screen's bottom, everything
    /// above it moves up, the top rows into the scrollback. The pane is
    /// blanked, to be drawn whole.
    fn fit(&mut self, height: u16) -> io::Result<()> {
        let height = height.clamp(1, self.max_height());
        if height == self.area.height {
            return Ok(());
        }
        let mut area = Rect {
            height,
            ..self.area
        };
        let past = area.bottom().saturating_sub(self.size.height);
        if past > 0 {
            self.screen.scroll_up(self.size.height, past)?;
            area.y = area.y.saturating_sub(past);
        }
        self.screen.clear_from(area.y)?;
        self.area = area;
        self.shown = Buffer::empty(area);
        Ok(())
    }

    /// `lines` above the pane, each wrapped to the screen's width. While
    /// there is room below the pane, they take its place and it moves down;
    /// then the rows above it scroll up, the top ones into the scrollback.
    /// The pane is drawn again by the next [`Self::draw`].
    pub(super) fn insert(&mut self, lines: &[Line]) -> io::Result<()> {
        self.follow_screen()?;
        let rows = transcript::rows(lines, self.size.width);
        let mut rows = rows.as_slice();
        if rows.is_empty() {
            return Ok(());
        }
        let room = self.size.height.saturating_sub(self.area.bottom());
        let down = usize::from(room).min(rows.len());
        if down > 0 {
            self.screen.clear_from(self.area.y)?;
            self.put(self.area.y, &rows[..down])?;
            self.area.y += u16::try_from(down).unwrap_or(room);
            self.shown = Buffer::empty(self.area);
            rows = &rows[down..];
        }
        // The pane is at the bottom now; a screenful above it at a time.
        while !rows.is_empty() && self.area.y > 0 {
            let above = self.area.y;
            let n = usize::from(above).min(rows.len());
            let count = u16::try_from(n).unwrap_or(above);
            if above < 2 {
                // A screen too short to leave the pane two rows: one row
                // is no scroll region, so the whole screen scrolls, the
                // pane with it, and the pane is drawn again whole.
                self.screen.scroll_up(self.size.height, count)?;
                self.put(above - count, &rows[..n])?;
                self.screen.clear_from(self.area.y)?;
                self.shown = Buffer::empty(self.area);
            } else {
                self.screen.scroll_up(above, count)?;
                self.put(above - count, &rows[..n])?;
            }
            rows = &rows[n..];
        }
        // Writing left the cursor after the last row: back to where
        // [`Self::follow_screen`] expects it, the pane's first cell, hidden
        // until the next draw places the caret.
        self.cursor = self.area.as_position();
        self.screen.caret(self.cursor, false)?;
        self.screen.flush()
    }

    /// `rows` drawn from row `top` down, one each. Every cell up to a row's
    /// end is written, its spaces too: the scrollback keeps the text, as
    /// the terminal's search and copy read it.
    fn put(&mut self, top: u16, rows: &[text::Line<'_>]) -> io::Result<()> {
        let width = self.size.width;
        let height = u16::try_from(rows.len()).unwrap_or(u16::MAX);
        let area = Rect::new(0, top, width, height);
        let mut buf = Buffer::empty(area);
        let mut cells = Vec::new();
        for (y, row) in (top..).zip(rows) {
            let (end, _) = buf.set_line(0, y, row, width);
            let mut x = 0;
            while x < end {
                let cell = &buf[(x, y)];
                cells.push((x, y));
                // A wide character covers the cells after it.
                let wide = u16::try_from(cell.symbol().width()).unwrap_or(1);
                x += wide.max(1);
            }
        }
        self.screen
            .draw(cells.into_iter().map(|(x, y)| (x, y, &buf[(x, y)])))
    }

    /// The screen's size, read before every write: when it changed, the
    /// pane follows it ([`Self::resize`]) before anything is written at the
    /// old width, with the cursor where the screen says it is now. Nothing
    /// else writes meanwhile, so that is where the last write left it, as
    /// the terminal moved it.
    fn follow_screen(&mut self) -> io::Result<()> {
        let size = self.screen.size()?;
        if size == self.size {
            return Ok(());
        }
        let cursor = self.screen.cursor().ok();
        self.resize(size, cursor)
    }

    /// The screen is now `size`, its cursor at `cursor` (None: where it was
    /// left). A terminal that rewraps its lines on a resize moves the
    /// cursor with them, and the pane's own rows down to it take as many
    /// rows as [`Self::to_cursor`] counts: the pane starts that far above
    /// the cursor. It stays on the screen, and is drawn again whole. What
    /// is above it is not drawn again (PLAN D24).
    fn resize(&mut self, size: Size, cursor: Option<Position>) -> io::Result<()> {
        let now = cursor.unwrap_or(self.cursor);
        let mut area = Rect {
            y: now.y.saturating_sub(self.to_cursor(size.width)),
            width: size.width,
            ..self.area
        };
        area.height = area.height.min(tallest(size.height));
        area.y = area.y.min(size.height.saturating_sub(area.height));
        self.size = size;
        self.screen.clear_from(area.y)?;
        self.area = area;
        self.shown = Buffer::empty(area);
        self.cursor = area.as_position();
        Ok(())
    }

    /// How many rows the pane takes from its top down to the cursor's row,
    /// once a terminal now `width` columns wide rewrapped it, as tmux,
    /// iTerm2, kitty, WezTerm and Ghostty do: a row wider than that takes
    /// several, and the cursor is on the one its column falls in. (A
    /// terminal that cuts its rows instead, as xterm does, keeps one row
    /// each: there, a row of the transcript above the pane is blanked for
    /// each extra row counted.)
    fn to_cursor(&self, width: u16) -> u16 {
        let width = width.max(1);
        let rows = |end: u16| end.div_ceil(width).max(1);
        let ends = ends(&self.shown);
        let at = usize::from(self.cursor.y.saturating_sub(self.area.y));
        let above: u16 = ends.iter().take(at).map(|&end| rows(end)).sum();
        let within = ends
            .get(at)
            .map_or(0, |&end| (self.cursor.x / width).min(rows(end) - 1));
        above + within
    }

    /// The pane leaves the screen: its rows blanked, the caret shown where
    /// it began, so what follows haest starts right under the transcript.
    pub(super) fn leave(&mut self) -> io::Result<()> {
        self.screen.clear_from(self.area.y)?;
        self.screen.caret(self.area.as_position(), true)?;
        self.screen.flush()
    }

    /// What is written from `true` to `false` shows at once.
    pub(super) fn sync(&mut self, on: bool) -> io::Result<()> {
        self.screen.sync(on)
    }

    /// The screen, for a test to read.
    #[cfg(test)]
    pub(super) fn screen(&self) -> &S {
        &self.screen
    }

    /// The screen, for a test to change (a resize).
    #[cfg(test)]
    pub(super) fn screen_mut(&mut self) -> &mut S {
        &mut self.screen
    }
}

/// The most rows a pane may take on a screen `height` rows tall: all but
/// two, so lines go above it through a scroll region of two rows at least
/// (a terminal ignores one of one row) and the last of them shows.
fn tallest(height: u16) -> u16 {
    height.saturating_sub(2).max(1)
}

/// Where each of `buf`'s rows ends: the column after its last cell that is
/// not blank (0: a blank row).
fn ends(buf: &Buffer) -> Vec<u16> {
    let area = buf.area;
    (area.y..area.bottom())
        .map(|y| {
            (area.x..area.right())
                .rev()
                .find(|&x| buf[(x, y)] != Cell::EMPTY)
                .map_or(0, |x| {
                    let wide = u16::try_from(buf[(x, y)].symbol().width()).unwrap_or(1);
                    x + wide.max(1)
                })
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
