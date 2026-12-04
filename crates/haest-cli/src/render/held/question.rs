//! The terminal's own question: from the frame that asks it, through the
//! moment it is drawn (its prompter told), to its answer; and a question
//! nothing here answers, as a line.

use std::io::Write;

use haest::{
    session::{Body, Frame},
    wire::Outbound,
};
use tokio::sync::oneshot;

use super::Held;
use crate::render::{Asked, Renderer, Status, Tone, inert};

/// The terminal's own question, from when it goes into the stream until it
/// is answered or given up.
pub(in crate::render) struct Question {
    /// Its frame, as the stream has it: written (json) or drawn from here if
    /// the terminal loses it.
    frame: Frame,
    /// Told once it is drawn; None from then on.
    drawn: Option<oneshot::Sender<()>>,
    /// What the terminal's status says while it waits.
    asked: Asked,
    /// What is typed to it never shows (an ANVIL `secret`).
    hidden: bool,
    /// How it is drawn: an approval as a warning, a question that warns of
    /// nothing (`/theme`'s) plain.
    tone: Tone,
}

/// What `frame`, an `ask`, asks.
fn asks(frame: &Frame) -> &str {
    match &frame.body {
        Body::Wire(Outbound::Ask { text, .. }) => text,
        // Only an ask is a question (`TermUi::ask` makes it).
        _ => "",
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The terminal's own question went into the stream as `frame`, an
    /// `ask`: from when it is drawn until [`answered`](Self::answered), every
    /// other line waits, so the question stays the last thing on the screen.
    /// `drawn` is told once it is on the screen, and drops untold if it never
    /// will be (the stream has ended). While it is, the terminal's status
    /// says `asked`. `hidden`: what is typed to it never shows; `tone`: how
    /// it is drawn.
    pub(crate) fn answering(
        &mut self,
        frame: Frame,
        drawn: oneshot::Sender<()>,
        asked: Asked,
        hidden: bool,
        tone: Tone,
    ) {
        if !self.ended {
            let drawn = Some(drawn);
            self.question = Some(Question {
                frame,
                drawn,
                asked,
                hidden,
                tone,
            });
        }
    }

    /// The stream this terminal shows has ended: a question not drawn yet
    /// never will be, and what is held of an answer it cut off is drawn.
    pub(crate) fn ended(&mut self) {
        self.unspin();
        self.draw_the_rest();
        self.ended = true;
        if self.question.as_ref().is_some_and(|q| q.drawn.is_some()) {
            self.question = None;
        }
    }

    /// Frame `seq` asks `text`, an `approval` or not: the terminal's own
    /// question is drawn with its line open for the answer; any other (a
    /// watcher's, or one given up before it was drawn) is a line like the
    /// rest.
    pub(in crate::render) fn asked(&mut self, seq: u64, text: &str, approval: bool) {
        if self
            .question
            .as_ref()
            .is_some_and(|q| q.frame.seq == seq && q.drawn.is_some())
        {
            self.draw_question(text);
        } else {
            self.ask(text, approval);
        }
    }

    /// Frame `seq` comes after the terminal's own question, which was not
    /// drawn: its frame was lost (the terminal fell behind the stream), so it
    /// is drawn now, before what came after it; in json mode its line is the
    /// stream's frame, as it would have been.
    pub(in crate::render) fn after_lost_question(&mut self, seq: u64) {
        let Some(q) = &self.question else {
            return;
        };
        if q.drawn.is_none() || seq <= q.frame.seq {
            return;
        }
        // Copied out: writing it borrows the renderer.
        let frame = q.frame.clone();
        if self.json {
            self.json_frame(&frame);
        } else {
            self.draw_question(asks(&frame));
        }
    }

    /// The terminal's own question on stderr, its line open for the answer
    /// (in the pane while it is up); from now on every other line waits,
    /// and the terminal's status says what it waits for.
    fn draw_question(&mut self, text: &str) {
        self.end_line();
        self.unspin();
        let (hidden, tone) = self
            .question
            .as_ref()
            .map_or((false, Tone::Warning), |q| (q.hidden, q.tone));
        if let Some(pane) = &self.pane {
            // Its blank row after a block goes in with its line, once it is
            // answered: meanwhile the pane keeps a row of its own above it.
            pane.ask(text, hidden, tone);
        } else {
            // After a block, a blank row first, as anything after one.
            self.space(false);
            let text = self.paint(tone, &inert(text));
            let _ = write!(self.err, "{text}");
            let _ = self.err.flush();
        }
        self.held.get_or_insert_with(Held::default);
        if let Some(asked) = self.question.as_ref().map(|q| q.asked.clone()) {
            self.report(Status::Blocked(asked));
        }
        self.drew_question();
    }

    /// Json mode wrote frame `seq` as it is: when it is the terminal's own
    /// question, its prompter is told.
    pub(in crate::render) fn wrote(&mut self, seq: u64) {
        if self.question.as_ref().is_some_and(|q| q.frame.seq == seq) {
            self.drew_question();
        }
    }

    /// The terminal's own question is on the screen: its prompter is told,
    /// so what is typed from now on answers it.
    fn drew_question(&mut self) {
        if let Some(drawn) = self.question.as_mut().and_then(|q| q.drawn.take()) {
            let _ = drawn.send(());
        }
    }

    /// An approval refused, since nobody could answer it here, said on
    /// stderr. In text mode its warning in the stream shows there already;
    /// with --json the stream is stdout (a file, or a program's pipe), so
    /// this is where the human at the terminal reads why.
    pub(crate) fn refused(&mut self, why: &str) {
        if self.json {
            self.note(Tone::Warning, why);
        }
    }

    /// A question nothing on this terminal reads the answer to (a watcher's
    /// view, or one given up before it was drawn): a line of its own on
    /// stderr, so the next line does not join it, as a warning when it is
    /// an `approval` and plain when it warns of nothing (an ANVIL question,
    /// `/theme`'s); or an `ask` line on stdout in json mode.
    pub(in crate::render) fn ask(&mut self, question: &str, approval: bool) {
        if self.json {
            let text = question.to_string();
            let approval = None;
            return self.json_line(haest::wire::Outbound::Ask { text, approval });
        }
        let tone = if approval { Tone::Warning } else { Tone::Plain };
        self.note(tone, question);
    }
}
