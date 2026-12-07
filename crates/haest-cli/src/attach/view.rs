//! What an attached terminal knows of the session as its stream goes by:
//! the approval asks open (each answered on the prompt's next line, oldest
//! first), what the session does (what Ctrl+C here stops, [`Host`]), which
//! answers were typed here, and the ANVIL kinds the session asks
//! ([`kinds`]). Also what a typed line means.

mod kinds;

use std::collections::{HashSet, VecDeque};

use haest::{
    LoopEvent,
    mods::ApprovalRequest,
    session::{Body, Frame},
    wire::{Answer, Level, Outbound, State},
};

use self::kinds::Kinds;
use crate::mods::asked;

/// How an approval ask is answered here.
const ANSWER_HERE: &str = "Answer at the prompt: y (yes), a (always) or n (no).";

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
    /// The answer to the oldest approval ask open.
    Answer { ask: u64, answer: Answer },
    /// Input for the conversation, a slash command too (the session
    /// resolves it).
    Send(String),
}

/// What an answer with ANVIL questions in it says here.
const NOT_ASKED_HERE: &str = "This answer asks questions that haest attach only draws: reply at the prompt in your own words.";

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

/// Who runs the session's slash commands, and so what an interrupt sent
/// from here stops besides a turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Host {
    /// A background session (`haest --bg`, PLAN D71): every slash command
    /// runs in it, through the socket, and an interrupt stops the one that
    /// runs, a /compact too.
    #[default]
    Background,
    /// A session a terminal hosts, reached on its control socket: a
    /// /compact there is its terminal's, which alone stops it (an interrupt
    /// sent from here waits for its end, then finds nothing to stop).
    Terminal,
}

impl Host {
    /// Whether an interrupt sent from here stops what a session in `state`
    /// does.
    pub(super) fn stops(self, state: State) -> bool {
        match state {
            State::Idle => false,
            State::Running => true,
            _ => self == Self::Background,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct View {
    /// The ANVIL kinds the session asks its human.
    anvil: Kinds,
    /// The approval asks open, oldest first.
    asks: VecDeque<u64>,
    /// The asks answered here, until their answer is in the stream.
    mine: HashSet<u64>,
    /// What the conversation does, as the last status said.
    state: State,
    host: Host,
}

impl View {
    /// The view of a session `host` runs, asked for its inventory by the
    /// request whose id is `inventory_request`: its reply names the ANVIL
    /// kinds the session asks.
    pub(super) fn new(inventory_request: String, host: Host) -> Self {
        Self {
            anvil: Kinds::Asked {
                id: inventory_request,
                last: None,
            },
            host,
            ..Self::default()
        }
    }

    /// What Ctrl+C here stops now, as the last status said: the line that
    /// says it is being stopped; None while nothing runs that an interrupt
    /// from here stops ([`Host::stops`]).
    pub(super) fn stops(&self) -> Option<&'static str> {
        if !self.host.stops(self.state) {
            return None;
        }
        Some(match self.state {
            State::Running => "Stopping the turn.",
            State::Compacting => "Stopping the compaction.",
            _ => "Stopping what it does.",
        })
    }

    /// What `typed` means here. y / yes, a / always, n / no answer the
    /// oldest approval ask open, while one is; any other line is input.
    pub(super) fn line(&mut self, typed: &str) -> Line {
        let line = typed.trim();
        match line {
            "/detach" | "/exit" | "/quit" => return Line::Detach,
            "/stop" => return Line::Stop,
            "/help" => return Line::Help,
            "/expand" => return Line::Expand,
            _ => {}
        }
        if let Some(&ask) = self.asks.front()
            && let Some(answer) = answer_of(line)
        {
            self.mine.insert(ask);
            return Line::Answer { ask, answer };
        }
        Line::Send(typed.to_string())
    }

    /// `frame` taken in, and what to show of it: an approval ask is a
    /// question answered here, its end a line while it was open here and
    /// not answered here;
    /// main's answer with ANVIL questions of the kinds the session asks
    /// says they are not asked here; a request refused says why; a
    /// connection's other own frames are nothing.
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
                self.state = now.state;
                Shown::Frame
            }
            Outbound::ApprovalAsk(a) => {
                self.asks.push_back(a.ask);
                let req = ApprovalRequest::new(a.tool_name.clone(), a.description.clone())
                    .with_input_preview(a.preview.clone());
                Shown::Line(Level::Warning, format!("{}\n{ANSWER_HERE}", asked(&req)))
            }
            Outbound::ApprovalAnswered { ask, answer, .. } => {
                let open = self.asks.contains(ask);
                self.asks.retain(|a| a != ask);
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
                let open = self.asks.contains(ask);
                self.asks.retain(|a| a != ask);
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

/// An answer to an approval ask, if `line` is one.
fn answer_of(line: &str) -> Option<Answer> {
    match line.to_ascii_lowercase().as_str() {
        "y" | "yes" => Some(Answer::Allow),
        "a" | "always" => Some(Answer::Always),
        "n" | "no" => Some(Answer::Deny),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
