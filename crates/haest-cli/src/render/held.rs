//! The terminal's own question, and what waits for its answer: from when the
//! question is drawn until it is answered (or given up), every other line and
//! the answer text are held, so the question stays the last thing on the
//! screen; then they follow it, in order. Its prompter is told when it is
//! drawn, and reads nothing typed before.

mod question;

use std::{collections::VecDeque, io::Write};

pub(super) use self::question::Question;
use super::{Block, Renderer, Status, Tone};

/// What came after the question while it waited, in order, shown once it is
/// answered.
#[derive(Default)]
pub(super) struct Held {
    waiting: VecDeque<Waiting>,
    /// How many of those waiting are lines.
    lines: usize,
    /// Lines let go of because too many waited.
    dropped: usize,
    /// How the turn ended, if it did meanwhile: reported once the question
    /// is answered, so the terminal's status says `blocked` until then.
    pub(super) ended: Option<Status>,
}

/// Output that waits for the question's answer.
enum Waiting {
    /// Answer text for stdout (what came in a row, in one).
    Out(String),
    /// A line for stderr (a notice may take several rows), in its tone.
    Line(Tone, String),
    /// A tool call's block for stderr.
    Block(Block),
    /// The answer so far is whole: the TUI's pane draws what it holds.
    AnswerEnd,
}

impl Waiting {
    /// The rows a line or a block takes; None for the answer's.
    fn rows(&self) -> Option<usize> {
        match self {
            Self::Line(_, line) => Some(line.split('\n').count()),
            Self::Block(block) => Some(block.rows.len()),
            Self::Out(_) | Self::AnswerEnd => None,
        }
    }
}

/// At most this many lines wait for a question's answer; past it the oldest
/// is let go of, and counted. Answer text is never let go of: it is the
/// run's output, and the file it goes into keeps all of it.
const MAX_HELD: usize = 2000;

impl Held {
    /// Answer text, after what waits.
    fn out(&mut self, text: &str) {
        match self.waiting.back_mut() {
            Some(Waiting::Out(run)) => run.push_str(text),
            _ => self.waiting.push_back(Waiting::Out(text.to_owned())),
        }
    }

    /// A line, after what waits; past [`MAX_HELD`] lines the oldest goes.
    fn line(&mut self, tone: Tone, line: String) {
        self.push_line(Waiting::Line(tone, line));
    }

    /// A tool call's block, after what waits, held as a line is.
    pub(super) fn block(&mut self, block: Block) {
        self.push_line(Waiting::Block(block));
    }

    fn push_line(&mut self, line: Waiting) {
        if self.lines >= MAX_HELD {
            self.let_the_oldest_line_go();
        }
        self.waiting.push_back(line);
        self.lines += 1;
    }

    /// The answer so far is whole, after what waits.
    pub(super) fn answer_end(&mut self) {
        self.waiting.push_back(Waiting::AnswerEnd);
    }

    /// The oldest line goes, counted as the rows it takes, and the answer
    /// text on either side of it is one again.
    fn let_the_oldest_line_go(&mut self) {
        let oldest = self.waiting.iter().position(|p| p.rows().is_some());
        let Some(i) = oldest else {
            return;
        };
        if let Some(rows) = self.waiting.remove(i).as_ref().and_then(Waiting::rows) {
            self.lines -= 1;
            self.dropped += rows;
        }
        let before = i.checked_sub(1).and_then(|b| self.waiting.get(b));
        let joins = matches!(
            (before, self.waiting.get(i)),
            (Some(Waiting::Out(_)), Some(Waiting::Out(_)))
        );
        if joins
            && let Some(Waiting::Out(after)) = self.waiting.remove(i)
            && let Some(Waiting::Out(before)) = self.waiting.get_mut(i - 1)
        {
            before.push_str(&after);
        }
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// `text` to stdout (to the pane while it is up), or held while the
    /// question waits. Into a regular file it never reaches the screen,
    /// and is not held.
    pub(super) fn put_out(&mut self, text: &str) {
        if self.inert_answer
            && let Some(held) = &mut self.held
        {
            return held.out(text);
        }
        self.unspin();
        if !text.is_empty() && (self.inert_answer || self.pane.is_some()) {
            self.space(false);
            self.answered = true;
        }
        if let Some(pane) = &self.pane {
            return pane.answer(text);
        }
        let _ = write!(self.out, "{text}");
        let _ = self.out.flush();
    }

    /// One line in its tone to stderr (above the REPL prompt while it is
    /// open, to the pane while it is up), or held while the question waits.
    pub(super) fn put_line(&mut self, tone: Tone, line: String) {
        if let Some(held) = &mut self.held {
            return held.line(tone, line);
        }
        self.unspin();
        self.space(line.is_empty());
        let Some(line) = self.pane_line(tone, line) else {
            return;
        };
        let line = self.paint(tone, &line);
        match &self.above {
            Some(above) if above.send(line.clone()).is_ok() => {}
            _ => {
                let _ = writeln!(self.err, "{line}");
            }
        }
    }

    /// The question was answered (`enter`: the human ended its line) or given
    /// up: what waited is shown, in order.
    pub(crate) fn answered(&mut self, enter: bool) {
        self.question = None;
        let Some(mut held) = self.held.take() else {
            return;
        };
        self.report_answered(held.ended.take());
        if self.pane.is_some() {
            // After a block, a blank row before the question's line.
            self.space(false);
        }
        match &self.pane {
            // The pane ends the question's line itself, before what waited.
            Some(pane) => pane.ask_over(),
            None if !enter => {
                let _ = writeln!(self.err);
            }
            None => {}
        }
        for waited in held.waiting {
            match waited {
                Waiting::Out(text) => self.put_out(&text),
                Waiting::Line(tone, line) => self.put_line(tone, line),
                Waiting::Block(block) => self.put_block(block),
                Waiting::AnswerEnd => {
                    self.pane_answer_end();
                }
            }
        }
        let lines = match held.dropped {
            0 => return,
            1 => "1 line".to_owned(),
            n => format!("{n} lines"),
        };
        self.note(Tone::Dim, &format!("({lines} not shown while haest asked)"));
    }
}

#[cfg(test)]
pub(super) mod tests;
