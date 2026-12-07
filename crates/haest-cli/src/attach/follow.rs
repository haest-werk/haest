//! The background session's stream, followed while the prompt is open: the
//! first frame drawn once it is whole, or once it waited long enough
//! ([`Catching`]), then each frame shown as it comes (as [`View::frame`]
//! says), the prompt's requests sent, and the session's end said.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use haest::{
    LoopEvent,
    core::error::report,
    session::{Body, Frame},
    transport::{TransportError, UnixPeer},
    wire::{Level, Outbound, Request},
};
use tokio::sync::{mpsc, watch};

use super::{
    first::{Catching, Taken},
    view::{Shown, View},
};
use crate::term::Term;

/// The stream, shown as it goes by.
pub(super) struct Following {
    pub(super) term: Arc<Mutex<Term>>,
    pub(super) view: Arc<Mutex<View>>,
    /// The human has left: the end of the stream is no news.
    pub(super) left: Arc<AtomicBool>,
    /// The first frame, until it is drawn; then the answers it no longer
    /// waits for.
    pub(super) first: Catching,
}

impl Following {
    /// Show what `peer` sends and send it what the prompt asks (`requests`,
    /// each with the line typed for it, if it is input), until the session
    /// ends or the prompt is done (`requests` closed); `ended` says the
    /// session ended.
    pub(super) async fn run(
        mut self,
        mut peer: UnixPeer,
        mut requests: mpsc::Receiver<(Request, Option<String>)>,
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
                            self.term.lock().unwrap().sent(id, line);
                        }
                    }
                    None => break false,
                },
            }
        };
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
    fn show_taken(&self, taken: Taken) {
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
            }
        }
    }

    /// One frame, as [`View::frame`] says, shown now (an ask's grace counts
    /// from here: what draws it next takes a frame's time, not a human's).
    /// A reply ends the wait for the line its request sent
    /// ([`Renderer::replied`](crate::render::Renderer::replied)).
    fn show(&self, frame: &Frame) {
        if let Body::Wire(Outbound::Reply(reply)) = &frame.body {
            self.term.lock().unwrap().replied(&reply.id);
        }
        let now = Instant::now();
        let shown = self.view.lock().unwrap().frame(frame, now);
        self.draw(shown, |term| term.frame(frame, now));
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
