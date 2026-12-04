//! A tool call's block on the screen ([`tool`](super::tool) draws it), and
//! the whole of the last one whose output was cut: `/expand` writes it into
//! the transcript, in the line mode and the TUI alike; the TUI's pane keeps
//! it too, for Ctrl+O. One design for both (PLAN D84).

use std::io::Write;

use haest::{ToolCall, ToolOutput};

use super::{
    Renderer,
    tone::uncolored,
    tool::{self, Block, Look},
};
use crate::{
    markdown::{self, Line},
    palette,
    place::Place,
};

/// What says how to see a cut output whole, in the hint under it.
const EXPAND_LINE: &str = "/expand";
const EXPAND_PANE: &str = "ctrl+o to expand";

/// What `/expand` and Ctrl+O say when no output was cut.
pub(crate) const NOTHING_CUT: &str = "No tool output was cut: nothing more to show.";

/// How the screen's last row sets off what is written next: one blank row
/// on either side of a block, never two.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gap {
    #[default]
    None,
    /// The last row is blank: a block drops its own.
    Blank,
    /// A block ended: anything but another block starts after a blank row.
    Block,
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// Something other than a block goes on the screen, a blank row when
    /// `blank`: a block just before it gets its blank row after it first.
    pub(super) fn space(&mut self, blank: bool) {
        if self.gap == Gap::Block && !blank {
            self.gap = Gap::None;
            self.put_line(super::Tone::Plain, String::new());
        }
        self.gap = if blank { Gap::Blank } else { Gap::None };
    }

    /// A block other than a tool call's starts (a thought, the turn's
    /// end): a blank row before it, unless the screen's last row is one.
    pub(super) fn open_block(&mut self) {
        if self.gap != Gap::Blank {
            self.put_line(super::Tone::Plain, String::new());
        }
    }

    /// Tool blocks are `columns()` wide.
    pub(crate) fn tool_blocks(mut self, columns: fn() -> usize) -> Self {
        self.columns = columns;
        self
    }

    /// haest works at `place`: a path inside it is shown relative to it,
    /// and the pane's rows say where it is.
    pub(crate) fn at_place(mut self, place: Place) -> Self {
        self.status.at(place.clone());
        self.pane_rows = crate::tui::StatusRow::at(place.clone());
        self.place = Some(place);
        self
    }

    /// `call`'s block, once `output` answered it after `duration_ms`.
    pub(super) fn tool_result(&mut self, call: &ToolCall, output: &ToolOutput, duration_ms: u64) {
        self.end_line();
        let palette = palette::current();
        let look = Look {
            width: (self.columns)(),
            palette: &palette,
            expand: if self.pane.is_some() {
                EXPAND_PANE
            } else {
                EXPAND_LINE
            },
            place: self.place.as_ref(),
        };
        let block = tool::block(call, output, duration_ms, look);
        if let Some(whole) = &block.whole {
            self.cut = Some(whole.clone());
        }
        self.put_block(block);
    }

    /// `/expand`: the whole of the last tool output that was cut, into the
    /// transcript; a line that says so when none was.
    pub(crate) fn expand(&mut self) {
        match self.cut.clone() {
            Some(rows) => self.put_block(Block { rows, whole: None }),
            None => self.note(super::Tone::Dim, NOTHING_CUT),
        }
    }

    /// The pane that just came up keeps what Ctrl+O shows: the whole of
    /// the last output cut before it did.
    pub(super) fn hand_the_cut(&self) {
        if let (Some(pane), Some(whole)) = (&self.pane, &self.cut) {
            let whole = Some(whole.clone());
            pane.block(Block {
                rows: Vec::new(),
                whole,
            });
        }
    }

    /// `block`'s rows to stderr (above the REPL prompt while it is open,
    /// to the pane while it is up, which keeps its whole for Ctrl+O), or
    /// held while the question waits.
    pub(super) fn put_block(&mut self, mut block: Block) {
        if let Some(held) = &mut self.held {
            return held.block(block);
        }
        self.unspin();
        if self.gap == Gap::Blank && block.rows.first().is_some_and(|r| r.spans.is_empty()) {
            block.rows.remove(0);
        }
        self.gap = Gap::Block;
        if let Some(pane) = &self.pane {
            return pane.block(block);
        }
        let edge = (self.columns)().saturating_sub(1);
        let text: Vec<String> = block.rows.iter().map(|row| self.row(row, edge)).collect();
        let text = text.join("\n");
        match &self.above {
            Some(above) if above.send(text.clone()).is_ok() => {}
            _ => {
                let _ = writeln!(self.err, "{text}");
            }
        }
    }

    /// `row` as stderr shows it: styled where color shows, its modifiers
    /// alone with `NO_COLOR`, its text alone where styles do not show. A
    /// diff row's padding, there only for its background, shows only with
    /// the background; a code block's tint runs to the block's edge, at
    /// column `edge`.
    fn row(&self, row: &Line, edge: usize) -> String {
        if !self.color {
            return row.text().trim_end().to_owned();
        }
        if !self.no_color {
            return markdown::ansi(row, false) + &markdown::fill(row, edge);
        }
        let mut row = uncolored(row.clone());
        while let Some(last) = row.spans.last_mut() {
            let kept = last.text.trim_end().len();
            if kept > 0 {
                last.text.truncate(kept);
                break;
            }
            row.spans.pop();
        }
        markdown::ansi(&row, false)
    }
}

#[cfg(test)]
mod tests;
