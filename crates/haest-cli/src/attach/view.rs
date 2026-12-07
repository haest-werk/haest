//! What an attached terminal knows of the session as its stream goes by:
//! the approval asks open (each asked here as one process asks it, by the
//! follower: `follow.rs`), whether a turn runs (Ctrl+C stops it), which
//! answers were typed here, and the ANVIL kinds the session asks
//! ([`kinds`]). Also what a typed line means.

mod kinds;

use std::collections::HashSet;

use haest::{
    LoopEvent,
    session::{Body, Frame},
    wire::{Answer, Level, Outbound, State},
};

use self::kinds::Kinds;

/// One line typed at the attached prompt.
#[derive(Debug, PartialEq)]
pub(super) enum Line {
    /// Leave the session running: `/detach` (and the words that quit a
    /// terminal, `/exit`, `/quit`).
    Detach,
    /// End the session: `/stop`.
    Stop,
    /// What this prompt takes, then the session's own commands.
    Help,
    /// The last tool output this terminal cut short, whole: `/expand`.
    Expand,
    /// Input for the conversation, a slash command too (the session
    /// resolves it).
    Send(String),
}

/// What an answer with ANVIL questions in it says here.
const NOT_ASKED_HERE: &str = "This answer asks questions that haest attach only draws: reply at the prompt in your own words.";

/// What Ctrl+C does here ([`View::ctrl_c`]).
#[derive(Debug, PartialEq)]
pub(super) enum CtrlC {
    /// Stop the turn that runs.
    Stop,
    /// Leave the session running: a stop was asked in this turn already.
    Detach,
    /// Nothing: no turn runs.
    Nothing,
}

/// What the terminal shows of one frame.
#[derive(Debug, PartialEq)]
pub(super) enum Shown {
    /// The frame, as any watcher shows it.
    Frame,
    /// The frame, then this line.
    FrameThen(Level, String),
    /// This line instead.
    Line(Level, String),
    /// Nothing.
    Nothing,
}

#[derive(Debug, Default)]
pub(super) struct View {
    /// The ANVIL kinds the session asks its human.
    anvil: Kinds,
    /// The approval asks open.
    asks: HashSet<u64>,
    /// The asks answered here, until their answer is in the stream.
    mine: HashSet<u64>,
    /// A turn of the conversation's own runs.
    running: bool,
    /// Ctrl+C here asked the turn that runs to stop; a new turn clears it.
    stop_asked: bool,
}

impl View {
    /// The view of a session asked for its inventory by the request whose
    /// id is `inventory_request`: its reply names the ANVIL kinds the
    /// session asks.
    pub(super) fn new(inventory_request: String) -> Self {
        Self {
            anvil: Kinds::Asked {
                id: inventory_request,
                last: None,
            },
            ..Self::default()
        }
    }

    /// Ctrl+C here, as one process takes it while a turn runs: the first
    /// stops the turn of the conversation's own that runs (as the last
    /// status said), and a second in the same turn leaves the session, as
    /// one process quits there (a tool that ignores the stop must not hold
    /// the terminal hostage); the session runs on. Nothing else is stopped
    /// from here, the human's /compact included: whether an interrupt stops
    /// one depends on the session's host, which the wire does not say
    /// (PLAN G17).
    pub(super) fn ctrl_c(&mut self) -> CtrlC {
        if !self.running {
            return CtrlC::Nothing;
        }
        if std::mem::replace(&mut self.stop_asked, true) {
            CtrlC::Detach
        } else {
            CtrlC::Stop
        }
    }

    /// What `typed` means here. Every line the prompt takes is the human's:
    /// a `y` is input as any other, an approval asked here takes its answer
    /// as a question of its own, as in one process (PLAN D94).
    pub(super) fn line(typed: &str) -> Line {
        match typed.trim() {
            "/detach" | "/exit" | "/quit" => Line::Detach,
            "/stop" => Line::Stop,
            "/help" => Line::Help,
            "/expand" => Line::Expand,
            _ => Line::Send(typed.to_string()),
        }
    }

    /// Approval ask `ask` was answered here: its answer in the stream is
    /// no news.
    pub(super) fn answered_here(&mut self, ask: u64) {
        self.mine.insert(ask);
    }

    /// `frame` taken in, and what to show of it: an approval ask is open
    /// (the follower asks it), its end a line while it was open here and
    /// not answered here; main's answer with ANVIL questions of the kinds
    /// the session asks says they are not asked here; a request refused
    /// says why; a connection's other own frames are nothing.
    pub(super) fn frame(&mut self, frame: &Frame) -> Shown {
        let wire = match &frame.body {
            Body::Wire(wire) => wire,
            Body::Loop(ev) if frame.path.is_main() => return self.event(ev),
            Body::Loop(_) => return Shown::Frame,
        };
        match wire {
            Outbound::Hello(_) => Shown::Nothing,
            Outbound::Reply(reply) => match self
                .anvil
                .replied(&reply.id, reply.result.as_ref().filter(|_| reply.ok))
            {
                Some(true) => Shown::Line(Level::Info, NOT_ASKED_HERE.into()),
                Some(false) => Shown::Nothing,
                None if reply.ok => Shown::Nothing,
                None => {
                    let why = reply.error.as_deref().unwrap_or("refused");
                    Shown::Line(Level::Error, why.into())
                }
            },
            Outbound::Status(now) if frame.path.is_main() => {
                let running = now.state == State::Running;
                // A turn starts: a stop asked of the last one is done with.
                if running && !self.running {
                    self.stop_asked = false;
                }
                self.running = running;
                Shown::Frame
            }
            Outbound::ApprovalAsk(a) => {
                self.asks.insert(a.ask);
                Shown::Nothing
            }
            Outbound::ApprovalAnswered { ask, answer, .. } => {
                let open = self.close(*ask);
                // Answered here, or never asked here: no news.
                if self.mine.remove(ask) || !open {
                    return Shown::Nothing;
                }
                let text = match answer {
                    Some(Answer::Allow) => "Allowed elsewhere.",
                    Some(Answer::Always) => "Allowed elsewhere, and the same from now on.",
                    Some(Answer::Deny) => "Denied elsewhere.",
                    // A newer haest's answer, which may let the call run.
                    _ => "Answered elsewhere.",
                };
                Shown::Line(Level::Info, text.into())
            }
            Outbound::ApprovalWithdrawn { ask } => {
                let open = self.close(*ask);
                self.mine.remove(ask);
                if open {
                    Shown::Line(Level::Info, "(nobody needs that answer now)".into())
                } else {
                    Shown::Nothing
                }
            }
            // A terminal's own question on an approval ask: asked above.
            Outbound::Ask(q) if q.approval.is_some() => Shown::Nothing,
            _ => Shown::Frame,
        }
    }

    /// `ask` is no longer open: true if it was.
    fn close(&mut self, ask: u64) -> bool {
        self.asks.remove(&ask)
    }

    /// Main's `ev` taken in, as it went by or from the history, and what
    /// to show of it: an answer with ANVIL questions of the kinds the
    /// session asks says they are not asked here.
    pub(super) fn event(&mut self, ev: &LoopEvent) -> Shown {
        match ev {
            LoopEvent::Assistant { message } if self.anvil.answer(message.text()) => {
                Shown::FrameThen(Level::Info, NOT_ASKED_HERE.into())
            }
            _ => Shown::Frame,
        }
    }
}

#[cfg(test)]
mod tests;
