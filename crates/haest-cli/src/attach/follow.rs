//! The background session's stream, followed while the prompt is open: the
//! first frame drawn once it is whole, or once it waited long enough
//! ([`Catching`]), then each frame shown as it comes (as [`View::frame`]
//! says), the prompt's requests sent, and the session's end said. Each
//! approval ask is asked here as one process asks it ([`Asker`]) until it
//! closes.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

use haest::{
    LoopEvent,
    core::error::report,
    mods::{ApprovalAnswer, ApprovalRequest},
    session::{Body, Frame},
    transport::{TransportError, UnixPeer},
    wire::{Answer, ApprovalAsk, Level, Outbound, Reply, Request, UNREAD},
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{
    first::{Catching, Taken},
    view::{Shown, View},
};
#[cfg(doc)]
use crate::render::Renderer;
use crate::{
    mods,
    term::{Answering, Reader, Term},
};

/// The stream, shown as it goes by.
pub(super) struct Following {
    pub(super) term: Arc<Mutex<Term>>,
    pub(super) view: Arc<Mutex<View>>,
    /// The human has left: the end of the stream is no news.
    pub(super) left: Arc<AtomicBool>,
    /// The first frame, until it is drawn; then the answers it no longer
    /// waits for.
    pub(super) first: Catching,
    /// Set once the first frame is shown: keys typed before it wait for
    /// this, so a line is read below the history it was typed against.
    pub(super) first_shown: watch::Sender<bool>,
    /// Who reads the terminal: the prompt, or one approval ask.
    pub(super) reader: Arc<Reader>,
    /// Where an approval's answer typed here goes, for the session.
    pub(super) answers: mpsc::UnboundedSender<Request>,
    /// The approval asks asked here, each until it closes (answered,
    /// withdrawn, or the stream ends): dropped, its asker stops.
    pub(super) asking: HashMap<u64, DropGuard>,
    /// Cancelled as the terminal detaches on a second Ctrl+C: every ask
    /// asked here stops then, giving the terminal back.
    pub(super) detaching: CancellationToken,
    /// The lines this terminal sent, and those the session gave back
    /// unread.
    pub(super) unread: Arc<Unread>,
}

/// The lines this terminal sent as turns, and those the session gave back
/// unread (`unread`: no turn read them, the person having stopped first or
/// a second try also having ended before reading them), for the
/// prompt to put back where the human types. Only the terminal that sent a
/// line gets it back: a reply goes to its sender alone.
#[derive(Default)]
pub(super) struct Unread {
    /// The line each request sent, by the request's id, until its reply,
    /// with its place in the order sent. Its own copy: the terminal's
    /// ([`Renderer::sent`]) only says which input not to write again, and
    /// an input with the same text (another terminal's, or a slash
    /// command's that no line claims) ends it.
    sent: Mutex<HashMap<String, (u64, String)>>,
    /// How many lines were sent: the next one's place in the order sent.
    count: AtomicU64,
    /// The lines given back, each with its place in the order sent.
    lines: Mutex<Vec<(u64, String)>>,
    came: tokio::sync::Notify,
}

impl Unread {
    /// Request `request` sent `line` as a turn.
    fn sent(&self, request: &str, line: String) {
        let at = self.count.fetch_add(1, Ordering::Relaxed);
        self.sent
            .lock()
            .unwrap()
            .insert(request.to_owned(), (at, line));
    }

    /// `reply` came: the line its request sent is no longer waited for,
    /// and one refused `unread` is given back.
    fn replied(&self, reply: &Reply) {
        let line = self.sent.lock().unwrap().remove(&reply.id);
        let unread = !reply.ok && reply.code.as_deref() == Some(UNREAD);
        if let (true, Some(sent)) = (unread, line) {
            self.lines.lock().unwrap().push(sent);
            self.came.notify_one();
        }
    }

    /// Resolves once a line came back since this was last awaited.
    pub(super) async fn came(&self) {
        self.came.notified().await;
    }

    /// The lines that came back since the last take, each with its
    /// request's id (its place in the order sent), in the order sent.
    pub(super) fn take(&self) -> Vec<(u64, String)> {
        let mut lines = std::mem::take(&mut *self.lines.lock().unwrap());
        lines.sort_by_key(|(id, _)| *id);
        lines
    }
}

impl Following {
    /// Show what `peer` sends and send it what the prompt asks (`requests`,
    /// each with the line typed for it, if it is input) and the approvals'
    /// answers typed here (`answered`), until the session ends or the
    /// prompt is done (`requests` closed); `ended` says the session ended.
    pub(super) async fn run(
        mut self,
        mut peer: UnixPeer,
        mut requests: mpsc::Receiver<(Request, Option<String>)>,
        mut answered: mpsc::UnboundedReceiver<Request>,
        ended: watch::Sender<bool>,
    ) {
        // Whether the session ended (else the human left).
        let session_ended = loop {
            let deadline = self.first.deadline();
            let give_up = deadline.unwrap_or_else(tokio::time::Instant::now);
            tokio::select! {
                frame = peer.recv() => match frame {
                    None => break true,
                    Some(Ok(frame)) => {
                        let taken = self.first.take(frame, tokio::time::Instant::now());
                        self.show_taken(taken);
                    }
                    Some(Err(TransportError::NotAFrame(_))) => {}
                    Some(Err(e)) => {
                        let first = self.first.flush();
                        self.show_taken(first);
                        self.say(Level::Error, &report(&e));
                        break true;
                    }
                },
                () = tokio::time::sleep_until(give_up), if deadline.is_some() => {
                    let first = self.first.give_up();
                    self.show_taken(first);
                }
                request = requests.recv() => match request {
                    Some((request, typed)) => {
                        let Ok(id) = peer.send(request).await else {
                            break true;
                        };
                        if let Some(line) = typed {
                            self.unread.sent(&id, line.clone());
                            self.term.lock().unwrap().sent(id, line);
                        }
                    }
                    None => break false,
                },
                Some(answer) = answered.recv() => {
                    if peer.send(answer).await.is_err() {
                        break true;
                    }
                }
            }
        };
        // Nothing is asked any more: the asks still open stop here.
        self.asking.clear();
        if session_ended {
            // What the first frame had when the stream stopped.
            let first = self.first.flush();
            self.show_taken(first);
        }
        // The stream may stop in the middle of an answer: what is held of it
        // is drawn.
        self.term.lock().unwrap().ended();
        if !session_ended {
            return;
        }
        ended.send_replace(true);
        if !self.left.load(Ordering::Relaxed) {
            let text = "The background session has ended: press Enter to leave.";
            self.say(Level::Warning, text);
        }
    }

    /// What the first frame says to show of a frame that came.
    fn show_taken(&mut self, taken: Taken) {
        match taken {
            Taken::Nothing => {}
            Taken::Frame(frame) => self.show(&frame),
            Taken::First(first) => {
                for ev in &first.earlier {
                    self.show_earlier(ev);
                }
                for frame in &first.frames {
                    self.show(frame);
                }
                self.first_shown.send_replace(true);
            }
        }
    }

    /// One frame, as [`View::frame`] says, shown now. A reply ends the wait
    /// for the line its request sent
    /// ([`Renderer::replied`](crate::render::Renderer::replied)), and one
    /// refused `unread` gives that line back to the prompt; an approval ask
    /// is asked here until it closes.
    fn show(&mut self, frame: &Frame) {
        match &frame.body {
            Body::Wire(Outbound::Reply(reply)) => {
                self.term.lock().unwrap().replied(&reply.id);
                self.unread.replied(reply);
            }
            Body::Wire(Outbound::ApprovalAsk(a)) => self.ask(frame, a),
            Body::Wire(
                Outbound::ApprovalAnswered { ask, .. } | Outbound::ApprovalWithdrawn { ask },
            ) => {
                self.asking.remove(ask);
            }
            _ => {}
        }
        let now = Instant::now();
        let shown = self.view.lock().unwrap().frame(frame);
        self.draw(shown, |term| term.frame(frame, now));
    }

    /// Approval ask `a`, frame `frame` of the stream, asked here until it
    /// closes ([`Asker`]).
    fn ask(&mut self, frame: &Frame, a: &ApprovalAsk) {
        let closed = self.detaching.child_token();
        self.asking.insert(a.ask, closed.clone().drop_guard());
        let asker = Asker {
            term: self.term.clone(),
            reader: self.reader.clone(),
            view: self.view.clone(),
            answers: self.answers.clone(),
        };
        tokio::spawn(asker.ask(frame.clone(), a.clone(), closed));
    }

    /// One message from before what the stream's ring holds, as
    /// [`View::event`] says, drawn as the transcript it is
    /// ([`Renderer::earlier`](crate::render::Renderer::earlier)).
    fn show_earlier(&self, ev: &LoopEvent) {
        let shown = self.view.lock().unwrap().event(ev);
        self.draw(shown, |term| term.earlier(ev));
    }

    /// What `shown` says, the frame drawn by `frame`.
    fn draw(&self, shown: Shown, frame: impl FnOnce(&mut Term)) {
        match shown {
            Shown::Frame => frame(&mut self.term.lock().unwrap()),
            Shown::FrameThen(level, text) => {
                frame(&mut self.term.lock().unwrap());
                self.say(level, &text);
            }
            Shown::Line(level, text) => self.say(level, &text),
            Shown::Nothing => {}
        }
    }

    fn say(&self, level: Level, text: &str) {
        self.term.lock().unwrap().notice(level, text);
    }
}

/// One approval ask the session asked, asked at this terminal as one
/// process asks it (`mods::at_the_terminal`, PLAN D94): the open prompt
/// gives way to it, its question is drawn, and only a line typed once
/// that could be read answers it (`ask.rs`). A line the prompt took is
/// input, a `y` too.
struct Asker {
    term: Arc<Mutex<Term>>,
    reader: Arc<Reader>,
    view: Arc<Mutex<View>>,
    answers: mpsc::UnboundedSender<Request>,
}

impl Asker {
    /// Asks `a`, frame `frame` of the stream, until it is answered here
    /// (the answer goes to `answers`) or `closed` (answered elsewhere,
    /// withdrawn, the stream ended, or the terminal detaches).
    async fn ask(self, frame: Frame, a: ApprovalAsk, closed: CancellationToken) {
        let mut req =
            ApprovalRequest::new(a.tool_name, a.description).with_input_preview(a.preview);
        if let Some(id) = a.tool_call_id {
            req = req.with_tool_use_id(id);
        }
        let term = &*self.term;
        let say = |text: &str| term.lock().unwrap().notice(Level::Info, text);
        let question = |text: &str, asked| Answering::at_once(term, &frame, text, asked);
        let asked = mods::at_the_terminal(&self.reader, term, &req, say, question);
        let Some(answer) = closed.run_until_cancelled(asked).await else {
            return;
        };
        self.view.lock().unwrap().answered_here(a.ask);
        let answer = wire(answer);
        let _ = self
            .answers
            .send(Request::ApprovalAnswer { ask: a.ask, answer });
    }
}

/// An approval's answer as the wire says it: a deny, or one the wire has
/// no word for yet, is a deny.
fn wire(answer: ApprovalAnswer) -> Answer {
    match answer {
        ApprovalAnswer::Allow => Answer::Allow,
        ApprovalAnswer::AllowAlways => Answer::Always,
        _ => Answer::Deny,
    }
}

#[cfg(test)]
mod tests;
