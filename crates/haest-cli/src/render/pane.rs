//! The renderer under the TUI's pane (`ui = "tui"`): every line it would
//! write, the answer and the terminal's own question go to the pane
//! instead ([`PaneHandle`]), which draws them; the status row there takes
//! the spinner's place. What decides what is said stays here, the same for
//! both.

use std::io::Write;

use super::{Renderer, Tone};
use crate::tui::{Handoff, PaneHandle};

impl<O: Write, E: Write> Renderer<O, E> {
    /// The pane is up (Some: the way to it) or gone (None): lines are
    /// written again. The spinner leaves its row first.
    pub(crate) fn set_pane(&mut self, pane: Option<PaneHandle>) {
        self.unspin();
        self.pane = pane;
        if let Some(pane) = &self.pane {
            pane.status(&self.pane_rows);
        }
        self.hand_the_cut();
    }

    /// Whatever is written next starts a row of its own: the answer's line
    /// ended, the spinner off its row.
    pub(crate) fn fresh_row(&mut self) {
        self.end_line();
        self.unspin();
    }

    /// The prompt in the pane waits for a line (`on`), or no longer does:
    /// what arrives meanwhile waits for Enter, as at the line prompt,
    /// unless it wakes ([`Self::set_wakes`]).
    pub(crate) fn set_reading(&mut self, on: bool) {
        self.reading = on;
    }

    /// What arrives while the pane's prompt reads starts its turn by
    /// itself (`on`, `wake_on_arrival = auto`), or waits for Enter.
    pub(crate) fn set_wakes(&mut self, on: bool) {
        self.wakes = on;
    }

    /// The prompt is open and what arrives waits for Enter to run: at the
    /// line prompt always, in the pane unless it wakes.
    pub(crate) fn arrival_waits(&self) -> bool {
        self.above.is_some() || (self.reading && !self.wakes)
    }

    /// The human's answer to the question in the pane, once given; None
    /// when there is no pane to answer in.
    pub(crate) fn pane_reply(&self) -> Option<tokio::sync::oneshot::Receiver<Option<String>>> {
        self.pane.as_ref().map(PaneHandle::reply)
    }

    /// haest exits now: the pane puts what it holds of the answer into the
    /// transcript and leaves the screen; the receiver says when it has.
    /// None when there is no pane.
    pub(crate) fn pane_leave(&self) -> Option<std::sync::mpsc::Receiver<()>> {
        self.pane.as_ref().map(PaneHandle::leave)
    }

    /// What the pane never took (it left first), written as the line mode
    /// writes it.
    pub(crate) fn replay(&mut self, handoff: Handoff) {
        match handoff {
            Handoff::Line(tone, line) => self.put_line(tone, line),
            Handoff::Block(block) => self.put_block(block),
            Handoff::Answer(text) => self.answer(&text),
            Handoff::AnswerEnd => self.end_answer(),
            // The pane's own: its question is over with it.
            _ => {}
        }
    }

    /// The answer's text so far is whole: the pane draws what it holds of
    /// it, before anything after (held with the rest while a question
    /// waits). False when there is no pane.
    pub(super) fn pane_answer_end(&mut self) -> bool {
        if self.pane.is_none() {
            return false;
        }
        if let Some(held) = &mut self.held {
            held.answer_end();
            return true;
        }
        self.unspin();
        if let Some(pane) = &self.pane {
            pane.answer_end();
        }
        true
    }

    /// `line` to the pane, if it is up; else handed back.
    pub(super) fn pane_line(&self, tone: Tone, line: String) -> Option<String> {
        match &self.pane {
            Some(pane) => {
                pane.line(tone, line);
                None
            }
            None => Some(line),
        }
    }
}
