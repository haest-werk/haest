//! The terminal's own question: from the frame that asks it, through the
//! moment it is drawn (its prompter told), to its answer; and a question
//! nothing here answers, as a line.

use std::io::Write;

use haest::{
    session::{Body, Frame},
    wire::{AskKind, Outbound},
};
use tokio::sync::oneshot;

use super::Held;
use crate::{
    markdown::kept_rows,
    render::{Asked, Renderer, Status, Tone, inert},
};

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
}

/// What `frame`, an `ask`, asks.
fn asks(frame: &Frame) -> &str {
    match &frame.body {
        Body::Wire(Outbound::Ask(q)) => &q.text,
        // Only an ask is a question (`TermUi::ask` makes it).
        _ => "",
    }
}

/// How a question of `kind` is drawn, at its own terminal and by a watcher
/// alike: one that warns (an approval) as a warning, one that warns of
/// nothing (an ANVIL block's, `/theme`'s) plain.
fn tone(kind: AskKind) -> Tone {
    if kind.warns() {
        Tone::Warning
    } else {
        Tone::Plain
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The terminal's own question went into the stream as `frame`, an
    /// `ask`: from when it is drawn until [`answered`](Self::answered), every
    /// other line waits, so the question stays the last thing on the screen.
    /// `drawn` is told once it is on the screen, and drops untold if it never
    /// will be (the stream has ended). While it is, the terminal's status
    /// says `asked`. `hidden`: what is typed to it never shows. It is drawn
    /// as its frame's `kind` says.
    pub(crate) fn answering(
        &mut self,
        frame: Frame,
        drawn: oneshot::Sender<()>,
        asked: Asked,
        hidden: bool,
    ) {
        if !self.ended {
            let drawn = Some(drawn);
            self.question = Some(Question {
                frame,
                drawn,
                asked,
                hidden,
            });
        }
    }

    /// [`Self::answering`], the question drawn now (a plain one: what is
    /// typed to it shows): its frame is in no stream this terminal draws
    /// (`haest attach` asks an approval the session asked).
    #[cfg(feature = "daemon")]
    pub(crate) fn answering_now(&mut self, frame: Frame, drawn: oneshot::Sender<()>, asked: Asked) {
        self.answering(frame, drawn, asked, false);
        self.draw_question();
    }

    /// The terminal's own question is asked, and not answered yet.
    pub(in crate::render) fn asking(&self) -> bool {
        self.question.is_some()
    }

    /// The stream this terminal shows has ended: a question not drawn yet
    /// never will be, and what is held of an answer it cut off is drawn.
    pub(crate) fn ended(&mut self) {
        self.unspin();
        self.draw_the_rest();
        self.ended = true;
        // No turn runs any more, whatever the last status said.
        self.turn.send_replace(false);
        if self.question.as_ref().is_some_and(|q| q.drawn.is_some()) {
            self.question = None;
        }
    }

    /// Frame `seq` asks `text`, a `kind` of question: the terminal's own
    /// question is drawn with its line open for the answer; any other (a
    /// watcher's, or one given up before it was drawn) is a line like the
    /// rest.
    pub(in crate::render) fn asked(&mut self, seq: u64, text: &str, kind: AskKind) {
        if self
            .question
            .as_ref()
            .is_some_and(|q| q.frame.seq == seq && q.drawn.is_some())
        {
            self.draw_question();
        } else {
            self.ask(text, kind);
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
        if self.json {
            // Copied out: writing it borrows the renderer.
            let frame = q.frame.clone();
            self.json_frame(&frame);
        } else {
            self.draw_question();
        }
    }

    /// The terminal's own question on stderr, its line open for the answer
    /// (in the pane while it is up); from now on every other line waits,
    /// and the terminal's status says what it waits for. Both callers hold
    /// the question; with none there is nothing to draw.
    fn draw_question(&mut self) {
        let Some(q) = &self.question else {
            return;
        };
        let (text, tone) = (asks(&q.frame).to_owned(), tone(q.asked.kind));
        let (hidden, asked) = (q.hidden, q.asked.clone());
        self.end_line();
        self.unspin();
        if let Some(pane) = &self.pane {
            // Its blank row after a block goes in with its line, once it is
            // answered: meanwhile the pane keeps a row of its own above it.
            pane.ask(&text, hidden, tone);
        } else {
            // After a block, a blank row first, as anything after one.
            self.space(false);
            // In the rows the pane draws it in: haest's words wider than
            // the terminal (a heading, a count) break at a space there
            // too, never inside a word. What the ask holds fits its rows.
            let rows = kept_rows(&inert(&text), (self.columns)()).join("\n");
            let text = self.paint(tone, &rows);
            let _ = write!(self.err, "{text}");
            let _ = self.err.flush();
        }
        self.held.get_or_insert_with(Held::default);
        self.report(Status::Blocked(asked));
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
    /// view, or one given up before it was drawn), a `kind` of question: a
    /// line of its own on stderr, so the next line does not join it, in the
    /// tone its own terminal draws it in. Never in json mode, where every
    /// frame is its line as it is (`frame`).
    pub(in crate::render) fn ask(&mut self, question: &str, kind: AskKind) {
        self.note(tone(kind), question);
    }
}
