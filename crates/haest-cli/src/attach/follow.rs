//! The background session's stream, followed while the prompt is open:
//! each frame shown as it comes (as [`View::frame`] says), the prompt's
//! requests sent, and the session's end said.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use haest::{
    core::error::report,
    session::{Body, Frame},
    transport::{TransportError, UnixPeer},
    wire::{Level, Outbound, Request},
};
use tokio::sync::{mpsc, watch};

use super::view::{Shown, View};
use crate::term::Term;

/// The stream, shown as it goes by.
pub(super) struct Following {
    pub(super) term: Arc<Mutex<Term>>,
    pub(super) view: Arc<Mutex<View>>,
    /// The human has left: the end of the stream is no news.
    pub(super) left: Arc<AtomicBool>,
}

impl Following {
    /// Show what `peer` sends and send it what the prompt asks (`requests`,
    /// each with the line typed for it, if it is input), until the session
    /// ends or the prompt is done (`requests` closed); `ended` says the
    /// session ended.
    pub(super) async fn run(
        self,
        mut peer: UnixPeer,
        mut requests: mpsc::Receiver<(Request, Option<String>)>,
        ended: watch::Sender<bool>,
    ) {
        // Whether the session ended (else the human left).
        let session_ended = loop {
            tokio::select! {
                frame = peer.recv() => match frame {
                    None => break true,
                    Some(Ok(frame)) => self.show(&frame),
                    Some(Err(TransportError::NotAFrame(_))) => {}
                    Some(Err(e)) => {
                        self.say(Level::Error, &report(&e));
                        break true;
                    }
                },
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

    /// One frame, as [`View::frame`] says. A reply ends the wait for the
    /// line its request sent ([`Renderer::replied`](crate::render::Renderer::replied)).
    fn show(&self, frame: &Frame) {
        if let Body::Wire(Outbound::Reply(reply)) = &frame.body {
            self.term.lock().unwrap().replied(&reply.id);
        }
        let shown = self.view.lock().unwrap().frame(frame);
        match shown {
            Shown::Frame => self.term.lock().unwrap().frame(frame, Instant::now()),
            Shown::FrameThen(level, text) => {
                self.term.lock().unwrap().frame(frame, Instant::now());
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
