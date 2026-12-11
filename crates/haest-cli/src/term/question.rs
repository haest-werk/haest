//! The terminal's own questions: one asked into the stream, drawn as the
//! last thing on the screen, and the line the human types to it.

use std::sync::Mutex;

use haest::{
    session::Body,
    wire::{AskKind, Envelope, Outbound, Path, Question, WIRE_V, now_ms},
};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::oneshot,
};

use super::{Term, TermUi};
use crate::{ask, render::Asked};

impl TermUi {
    /// Asks this terminal's own question, answered on the next line (see
    /// `ask.rs`): it goes into the stream, and once the terminal draws it,
    /// everything else the stream carries waits until the guard says it was
    /// answered (or drops, an ask given up), so the question stays the last
    /// thing on the screen while the human reads it. `approval`: the
    /// approval ask peers were given for the same question. While it is on
    /// the screen, the terminal's status says `asked`. `hidden`: what is
    /// typed to it never shows (an ANVIL `secret`), from its first draw on.
    /// What `asked` asks goes on its frame (`kind`), so it is drawn as such
    /// here and by every watcher: an approval as a warning, a question plain.
    pub(crate) fn ask(
        &self,
        question: &str,
        approval: Option<u64>,
        asked: Asked,
        hidden: bool,
    ) -> Answering<'_> {
        let (tell, drawn) = oneshot::channel();
        let mut ask = Question::new(question, asked.kind);
        ask.approval = approval;
        let ask = Outbound::Ask(ask);
        // Under the terminal's lock: the renderer knows which frame is the
        // question before it can draw that frame.
        let mut term = self.term.lock().unwrap();
        let hub = self.lines.hub();
        let seq = hub.publish(Path::main(), ask.clone());
        // The frame as the stream has it (its time is now, not the hub's
        // stamp: the same moment, to the millisecond or so).
        let frame = Envelope {
            v: WIRE_V,
            sid: hub.sid().to_string(),
            seq,
            ts: now_ms(),
            path: Path::main(),
            msg: None,
            body: Body::Wire(ask),
        };
        term.answering(frame, tell, asked, hidden);
        drop(term);
        Answering {
            term: &self.term,
            drawn,
            hidden,
            enter: false,
        }
    }

    /// The line the human types at `question`, drawn plain as the
    /// terminal's own question ([`Self::ask`]), ended with Enter; `hidden`:
    /// not shown as it is typed. None on Ctrl+D (keys typed before it
    /// included) or Ctrl+C, or when the question can no longer be drawn
    /// (the conversation ended). Plain: such a question (an ANVIL block's,
    /// `/theme`'s) warns of nothing; an approval, which does, is asked
    /// through [`Self::ask`] as a warning.
    ///
    /// `settle` gets the line while the question is still the last thing
    /// on the screen: what it changes (`/theme`'s colors) is in place
    /// before anything after the question is drawn, the TUI's prompt
    /// included, which the pane draws again the moment the question is
    /// over.
    pub(crate) async fn line(
        &self,
        question: &str,
        hidden: bool,
        settle: impl FnOnce(Option<&str>),
    ) -> Option<String> {
        let _terminal = self.reader.stdin().lock().await;
        // The terminal's status says a question waits, never which.
        let asking = Asked {
            kind: AskKind::Question,
            tool: None,
        };
        let mut answering = self.ask(question, None, asking, hidden);
        let line = if answering.drawn().await {
            // Listening before the read starts, which drops what was typed
            // ahead: a Ctrl+C typed once the question takes keys is never
            // lost, as a listener made after a signal never sees it.
            match signal(SignalKind::interrupt()) {
                // In the TUI's pane while it is up, as an approval is
                // answered there.
                Ok(mut interrupt) => tokio::select! {
                    line = answering.read() => line,
                    _ = interrupt.recv() => None,
                },
                Err(_) => None,
            }
        } else {
            None
        };
        settle(line.as_deref());
        answering.answered(line.as_deref());
        line
    }
}

/// Brackets the read of a question's answer ([`TermUi::ask`],
/// [`Answering::at_once`]).
pub(crate) struct Answering<'a> {
    /// The terminal it is asked on.
    term: &'a Mutex<Term>,
    /// Told once the terminal has drawn the question.
    drawn: oneshot::Receiver<()>,
    /// What is typed to it never shows.
    hidden: bool,
    /// The human ended the question's line.
    enter: bool,
}

impl<'a> Answering<'a> {
    /// Asks `question` (an `asked` one) on `term` now, as the terminal's
    /// own question, where the stream the terminal shows does not carry
    /// it: `haest attach` asks an approval the session put in its stream
    /// as `ask`, and the question's frame takes that frame's place (its
    /// number, its time). Read as [`TermUi::ask`]'s is.
    #[cfg(feature = "daemon")]
    pub(crate) fn at_once(
        term: &'a Mutex<Term>,
        ask: &haest::session::Frame,
        question: &str,
        asked: Asked,
    ) -> Self {
        let (tell, drawn) = oneshot::channel();
        let body = Body::Wire(Outbound::Ask(Question::new(question, asked.kind)));
        let frame = Envelope {
            msg: None,
            body,
            ..ask.clone()
        };
        term.lock().unwrap().answering_now(frame, tell, asked);
        Answering {
            term,
            drawn,
            hidden: false,
            enter: false,
        }
    }

    /// Waits until the terminal has drawn the question: only what is typed
    /// from then on answers it. False when it never will be (the stream the
    /// terminal shows has ended).
    pub(crate) async fn drawn(&mut self) -> bool {
        (&mut self.drawn).await.is_ok()
    }

    /// The line the human types to the question once it is drawn: in the
    /// TUI's pane while it is up, which reads the keys, else at the
    /// terminal (`ask.rs`); never shown as it is typed when the question
    /// is hidden. None as [`Self::answered`] takes it.
    pub(crate) async fn read(&self) -> Option<String> {
        let pane = self.term.lock().unwrap().pane_reply();
        match pane {
            Some(reply) => reply.await.ok().flatten(),
            None if self.hidden => ask::read_hidden().await,
            None => ask::read_answer().await,
        }
    }

    /// The read is over: `line` is what the human typed (None: stdin
    /// closed, or Ctrl+D after keys). Only Enter ended the question's line
    /// on the screen.
    pub(crate) fn answered(mut self, line: Option<&str>) {
        self.enter = line.is_some_and(|l| l.ends_with('\n'));
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        if let Ok(mut term) = self.term.lock() {
            term.answered(self.enter);
        }
    }
}
