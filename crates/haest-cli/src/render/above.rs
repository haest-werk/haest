//! The open prompt: while the human may be typing, every line goes above
//! the prompt, never onto the line being typed. `haest attach` keeps the
//! prompt open while turns run, so the answer goes there too.

use std::{
    io::Write,
    sync::{Arc, mpsc::Sender},
};

use haest::{
    session::{Body, Frame},
    wire::{Outbound, State},
};
use tokio::sync::watch;

use super::{Renderer, Tone, blocks::Gap};
use crate::prompt::GiveUp;

/// What an approval that waits for the terminal is told at an open prompt
/// that does not give way to it.
pub(crate) const AT_ENTER: &str = "press Enter at the prompt to answer it";

/// What an approval that waits for the terminal is told while the question
/// before it is on the screen.
pub(crate) const AFTER_THE_QUESTION: &str = "it is asked after the question before it";

/// What an approval that waits for the terminal is told when this terminal
/// knows of no prompt or question that holds it.
pub(crate) const ONCE_FREE: &str =
    "it is asked once the terminal is free (Enter at an open prompt)";

/// The open line prompt: its printer, its read's give-way, and the lines
/// held from the give-way on.
pub(crate) struct Above {
    /// A line sent here lands above the prompt.
    printer: Sender<String>,
    give_up: Arc<GiveUp>,
    /// From the moment the read is asked to give way: rustyline ends the
    /// read at the draw that asks, and checks for SIGINT before its
    /// printer, so a line printed after that would wait there for the next
    /// read (and be lost if none came). They go under the prompt's place
    /// once it closes.
    held: Option<Vec<String>>,
}

impl Above {
    pub(crate) fn new(printer: Sender<String>, give_up: Arc<GiveUp>) -> Self {
        Self {
            printer,
            give_up,
            held: None,
        }
    }
}

/// A prompt whose read nobody asks to give way: tests that only look at
/// where lines go.
#[cfg(test)]
impl From<Sender<String>> for Above {
    fn from(printer: Sender<String>) -> Self {
        Self::new(printer, Arc::default())
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The line prompt opens on the next row, and lines go to `above` (its
    /// printer; None where the terminal has none) until it closes. An
    /// answer's line open on the screen ends first (the rest of the answer
    /// goes above the prompt); a start the last prompt closed on, not on
    /// the screen yet, goes on above this one, whole. A block just before
    /// the prompt gets its blank row, as anything after a block does. One
    /// call: no frame is drawn between that row and the switch. The spinner
    /// leaves its row: the prompt's line is rustyline's. A prompt that
    /// wakes opens on a turn drawn as running only to give way to it at
    /// once ([`Self::turn_frame`]).
    pub(crate) fn prompt_opens(&mut self, above: Option<Above>) {
        // `answer` empties `answer_line` whenever it writes to stdout: only
        // one of the two is ever open.
        if self.answer_line.is_empty() {
            self.end_line();
        }
        self.under_the_prompt();
        self.unspin();
        self.above = above;
        self.give_way_to_a_turn();
    }

    /// Whether a turn of the conversation runs, as the frames drawn here
    /// say, now and as they go on ([`Self::turn_frame`]).
    pub(crate) fn turn_runs(&self) -> watch::Receiver<bool> {
        self.turn.subscribe()
    }

    /// Before anything of `frame` is drawn: whether a turn of the
    /// conversation runs, if it says. Its own status does (any state but
    /// idle runs); so does a gap, which may have dropped the status that
    /// ended a turn, taken as none (the next turn's status says so again).
    /// A turn that runs makes the open line prompt give way first, so what
    /// it draws is held until the prompt has: in the stream's order, never
    /// after a turn short enough to be drawn whole above it (PLAN D93,
    /// review N7).
    pub(super) fn turn_frame(&mut self, frame: &Frame) {
        let runs = match &frame.body {
            Body::Wire(Outbound::Status(s)) if frame.path.is_main() => s.state != State::Idle,
            Body::Wire(Outbound::Gap { .. }) => false,
            _ => return,
        };
        self.turn.send_replace(runs);
        self.give_way_to_a_turn();
    }

    /// A turn runs, as drawn here, and the open line prompt wakes for one:
    /// it gives way now ([`Self::give_way`]). Not a watcher's prompt:
    /// `haest attach` keeps its prompt open while turns run.
    fn give_way_to_a_turn(&mut self) {
        if self.wakes && !self.watching && *self.turn.borrow() {
            self.give_way();
        }
    }

    /// The open line prompt is to give way ([`GiveUp::ask`]): every line
    /// from now on is held until it closes, then goes where it was.
    pub(crate) fn give_way(&mut self) {
        if let Some(above) = &mut self.above
            && above.held.is_none()
        {
            above.give_up.ask(&above.printer);
            above.held = Some(Vec::new());
        }
    }

    /// The open line prompt asked to give way has not, and keeps reading
    /// ([`GiveUp::keep_reading`]): what it held goes above it after all,
    /// and what waits for the terminal waits for Enter there. False when
    /// it is giving way, or none was asked.
    pub(crate) fn keep_reading(&mut self) -> bool {
        let Some(above) = &mut self.above else {
            return false;
        };
        if above.held.is_none() || !above.give_up.keep_reading() {
            return false;
        }
        for line in above.held.take().unwrap_or_default() {
            let _ = above.printer.send(line);
        }
        self.wakes = false;
        true
    }

    /// The line prompt closed, on the `line` the human gave (None when it
    /// gave none: interrupted, or the input ended): lines go to stderr
    /// again, and the rows the prompt took for `line` are drawn again as
    /// the human's turn ([`Self::echo_over_the_prompt`]), then what was
    /// held from a give-way that never came.
    pub(crate) fn prompt_closes(&mut self, line: Option<&str>) {
        self.unspin();
        let held = self.prompt_gone();
        if let Some(line) = line {
            self.echo_over_the_prompt(line);
        }
        self.write_held(held);
    }

    /// The line prompt closed on a line taken before rustyline drew
    /// anything (typed ahead at its open): it took no rows, so nothing
    /// is erased; the human's turn is drawn where the cursor is.
    pub(crate) fn prompt_closes_undrawn(&mut self, line: &str) {
        self.unspin();
        let held = self.prompt_gone();
        if !line.trim().is_empty() {
            self.echo(line);
        }
        self.write_held(held);
    }

    /// The line prompt gave way to a turn that started by itself, on
    /// `line`, which the next prompt opens on: lines go to stderr again,
    /// and the rows the prompt took are erased, so the turn is drawn where
    /// the prompt was ([`Self::erase_the_prompt`]), starting with what was
    /// held meanwhile.
    pub(crate) fn prompt_gives_way(&mut self, line: &str) {
        self.unspin();
        let held = self.prompt_gone();
        self.erase_the_prompt(line);
        self.write_held(held);
    }

    /// The line prompt is gone: nothing gives way until the next one says
    /// it does. What it held.
    fn prompt_gone(&mut self) -> Vec<String> {
        self.wakes = false;
        self.above.take().and_then(|a| a.held).unwrap_or_default()
    }

    /// `held` to stderr, in order.
    fn write_held(&mut self, held: Vec<String>) {
        for line in held {
            let _ = writeln!(self.err, "{line}");
        }
    }

    /// `text` (a line, or a block's rows) for stderr: above the open line
    /// prompt, held while it gives way.
    pub(super) fn put_stderr(&mut self, text: String) {
        match &mut self.above {
            Some(Above {
                held: Some(held), ..
            }) => held.push(text),
            Some(above) if above.printer.send(text.clone()).is_ok() => {}
            _ => {
                let _ = writeln!(self.err, "{text}");
            }
        }
    }

    /// The open prompt gives way (`on`) to a turn that starts by itself
    /// and to an approval ask (`wake_on_arrival`), or holds the terminal
    /// until Enter. Said for each read: its end turns it off.
    pub(crate) fn set_wakes(&mut self, on: bool) {
        self.wakes = on;
    }

    /// The prompt is open and what arrives waits for Enter to run: it does
    /// not give way. A watcher's prompt (`haest attach`) holds nothing: the
    /// session runs what arrives as it would with no prompt open.
    pub(crate) fn arrival_waits(&self) -> bool {
        self.prompting() && !self.wakes && !self.watching
    }

    /// When an approval ask that waits for the terminal is asked, said
    /// where this terminal knows: after the question on the screen, or once
    /// the open prompt, which does not give way, gets Enter. None: as soon
    /// as the reader lets go by itself (a prompt that gives way does at
    /// once, and the terminal between two readers is let go by the one
    /// going, or taken by one that asks first).
    pub(crate) fn ask_waits(&self) -> Option<&'static str> {
        if self.asking() {
            Some(AFTER_THE_QUESTION)
        } else if self.wakes {
            None
        } else if self.prompting() {
            Some(AT_ENTER)
        } else {
            Some(ONCE_FREE)
        }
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
            self.put_line(Tone::Plain, String::new());
        }
    }

    /// The REPL prompt is open (at the line prompt, or the pane's): the
    /// human is (or may be) typing.
    pub(crate) fn prompting(&self) -> bool {
        self.above.is_some() || self.reading
    }

    /// Answer text while the prompt is open: each whole line above it, the
    /// rest kept until its line ends ([`Self::end_line`] says the rest).
    /// Its end sets it off as a block, as an answer on stdout.
    pub(super) fn answer_above(&mut self, text: &str) {
        self.answered |= !text.is_empty();
        self.answer_line.push_str(text);
        while let Some(end) = self.answer_line.find('\n') {
            let line: String = self.answer_line.drain(..=end).collect();
            self.put_line(Tone::Plain, line.trim_end_matches('\n').to_string());
        }
        self.open_line = !self.answer_line.is_empty();
    }
}
