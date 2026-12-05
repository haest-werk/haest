//! The human's turn on the screen, set off as Claude Code sets it off: a
//! bar the block's width in the palette's tint, the accent's `❯` before its
//! first row, the text as it was typed (PLAN D85). It is a block, with a
//! blank row on either side. Where color does not show it is `❯ text`.
//!
//! In the line mode it takes the place of what the prompt left on the
//! screen (rustyline's own `❯ text`, over as many rows as it took); in the
//! TUI it goes into the transcript as the composer gives the line. A
//! watcher (`haest ctl events`) draws each input that enters the same way.

use std::{io::Write, sync::mpsc::Sender};

use unicode_width::UnicodeWidthChar;

use super::{Renderer, blocks::Gap, inert, tool::Block};
use crate::{
    markdown::{Line, Span, Style, keep, tabs},
    palette::{self, Palette},
};

/// The prompt, at the line prompt and in the composer: where the human's
/// turn starts.
pub(crate) const PROMPT: &str = "❯ ";

/// What every row after the first starts with, so the text lines up.
const INDENT: &str = "  ";

/// The columns a tab takes at rustyline's prompt.
const TAB_STOP: usize = 8;

impl<O: Write, E: Write> Renderer<O, E> {
    /// The line prompt opens on the next row, and lines go to `above` (its
    /// printer; None where the terminal has none) until it closes: the
    /// answer's line still open ends first (the rest of the answer goes
    /// above the prompt), and a block just before it gets its blank row, as
    /// anything after a block does. One call: no frame is drawn between
    /// that row and the switch.
    pub(crate) fn prompt_opens(&mut self, above: Option<Sender<String>>) {
        self.end_line();
        self.under_the_prompt();
        self.set_above(above);
    }

    /// The line prompt is, or is about to be, the row after the screen's
    /// last: a block there gets its blank row before it. `haest attach`
    /// keeps the prompt open while turns run, and the REPL's has background
    /// frames drawn above it: what a frame draws above the open prompt is
    /// set off from it the same way ([`Self::frame`]).
    pub(super) fn under_the_prompt(&mut self) {
        if self.gap == Gap::Block {
            // Never held for a question's answer: the question and the
            // prompt both read the terminal (`TermUi::stdin`), one at a
            // time. A held row would come once the question is answered,
            // under whatever it held.
            debug_assert!(
                self.held.is_none(),
                "a question's held output under the open prompt"
            );
            self.put_line(super::Tone::Plain, String::new());
        }
    }

    /// The line prompt gave `line`: the rows it took are drawn again as the
    /// human's turn, where the terminal takes escapes (an empty line leaves
    /// none).
    pub(crate) fn prompt_closed(&mut self, line: &str) {
        if !self.echoes || self.json || self.pane.is_some() {
            return;
        }
        let rows = prompt_rows(line, (self.columns)());
        let _ = write!(self.err, "\r\x1b[{rows}A\x1b[J");
        let _ = self.err.flush();
        if !line.trim().is_empty() {
            self.echo(line);
        }
    }

    /// `text`, the human's turn, as a block: drawn where the terminal
    /// takes escapes, or into the pane; false where it is not.
    pub(crate) fn echo(&mut self, text: &str) -> bool {
        if !(self.echoes || self.pane.is_some()) || self.json {
            return false;
        }
        let width = (self.columns)().saturating_sub(1).max(INDENT.len() + 1);
        let mut rows = vec![Line::default()];
        rows.extend(echo_rows(text, width, &palette::current()));
        self.put_block(Block { rows, whole: None });
        true
    }

    /// The human's turn is drawn over what the line prompt left: stderr
    /// is a terminal that takes escapes.
    pub(crate) fn with_echo(mut self, on: bool) -> Self {
        self.echoes = on;
        self
    }
}

/// `text`'s rows, `width` columns of bar each: `❯ ` in the accent before
/// the first, each line as typed (inert, tabs as spaces) in the theme's
/// text color on the bar, cut at `width` into rows under the first's text.
pub(super) fn echo_rows(text: &str, width: usize, palette: &Palette) -> Vec<Line> {
    let palette::Bar {
        on,
        text: text_color,
    } = palette.bar;
    let bar = Style {
        fg: text_color,
        ..Style::default().on(on)
    };
    let room = width - INDENT.len();
    let mut rows = Vec::new();
    for line in inert(text).split('\n') {
        let line = tabs(line, 0);
        let mut cut = keep(&[Span::styled(line, bar)], room);
        if cut.is_empty() {
            cut.push(Line::default());
        }
        for row in cut {
            let lead = if rows.is_empty() {
                Span::styled(PROMPT, Style::fg(palette.accent).on(on))
            } else {
                Span::styled(INDENT, bar)
            };
            let used = INDENT.len() + row.width();
            let mut spans = vec![lead];
            spans.extend(row.spans);
            spans.push(Span::styled(" ".repeat(width.saturating_sub(used)), bar));
            rows.push(Line::from(spans));
        }
    }
    rows
}

/// The rows rustyline's prompt took for `line` at `cols` columns, the row
/// its Enter left included: its own layout (`calculate_position`, a
/// character's width as `WcWidth` measures it), so what is erased is what
/// it drew.
fn prompt_rows(line: &str, cols: usize) -> usize {
    let cols = cols.max(1);
    let (mut row, mut col) = (0, 0);
    for c in PROMPT.chars().chain(line.chars()) {
        if c == '\n' {
            (row, col) = (row + 1, 0);
            continue;
        }
        let w = if c == '\t' {
            TAB_STOP - col % TAB_STOP
        } else {
            c.width().unwrap_or(0)
        };
        col += w;
        if col > cols {
            (row, col) = (row + 1, w);
        }
    }
    if col == cols {
        row += 1;
    }
    row + 1
}

#[cfg(test)]
mod tests;
