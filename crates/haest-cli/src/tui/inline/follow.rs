//! The pane follows the screen: a new size, read before every write, and
//! the cursor where a terminal that rewraps its lines moved it.

use std::io;

use ratatui_core::{
    buffer::Buffer,
    layout::{Position, Rect, Size},
};

use super::{Inline, ends, tallest};
use crate::tui::screen::Screen;

impl<S: Screen> Inline<S> {
    /// The screen's size, read before every write: when it changed, the
    /// pane follows it ([`Self::resize`]) before anything is written at the
    /// old width, with the cursor where the screen says it is now. Nothing
    /// else writes meanwhile, so that is where the last write left it, as
    /// the terminal moved it.
    pub(super) fn follow_screen(&mut self) -> io::Result<()> {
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
}
