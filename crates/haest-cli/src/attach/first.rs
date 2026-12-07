//! The first frame an attached terminal draws (PLAN D94): the conversation
//! so far and how it stands, before its stream goes by live.
//!
//! The terminal reads the session's snapshot as it attaches; then, between
//! turns, asks its history; and follows its stream from the start of what
//! the ring keeps. What the ring holds is drawn from its frames, whole as
//! they went by (a tool call's block with what only a terminal is told: a
//! diff, an exit code, how long it took); the messages from before it come
//! from the history ([`transcript`]). So a long conversation shows from its
//! first message, with no gap and none twice; then the snapshot's state,
//! and the line that says where this terminal is.
//!
//! The session answers a history only between turns: asked while one runs,
//! it answers once that turn ends, and the turn may wait on an approval
//! this terminal is to answer. So attached while a turn runs, or as one
//! starts, the terminal draws what the ring holds without waiting: the
//! ring keeps the running turn whole, its open approval ask included, and
//! earlier turns as far as it still holds them.

mod transcript;

use haest::{
    session::{Body, Frame},
    wire::{Envelope, Level, Outbound, Snapshot, State},
};
use serde::Deserialize;

use self::transcript::Transcript;
use crate::{
    render::{SessionSpend, effort, share, spend},
    short,
};

/// What the terminal has of the first frame, until it is drawn.
#[derive(Debug)]
pub(super) struct Catching {
    /// The stream's id, for the frames the terminal makes itself.
    sid: String,
    /// The conversation as the terminal attached.
    now: Snapshot,
    /// The history the messages before the ring come from.
    earlier: Earlier,
    /// The id of the `events` request: its reply comes once the ring's
    /// frames have.
    events: String,
    /// The ring's frames are all in.
    caught_up: bool,
    /// The stream's frames so far, and any other request's reply, in order.
    frames: Vec<Frame>,
    /// The first frame is drawn: every frame now shows as it comes.
    drawn: bool,
}

/// The history the first frame draws from.
#[derive(Debug)]
enum Earlier {
    /// Not asked: a turn ran as the terminal attached.
    NotAsked,
    /// Asked by the request `id`, not answered yet.
    Asked(String),
    /// Answered: None when refused, or not a history.
    Came(Option<Transcript>),
}

/// What to show of a frame that came.
#[derive(Debug)]
pub(super) enum Taken {
    /// Nothing now: kept for the first frame, or an answer it no longer
    /// waits for.
    Nothing,
    /// The first frame, whole.
    First(First),
    /// The frame, as it came.
    Frame(Frame),
}

/// The first frame: what to draw, in order.
#[derive(Debug)]
pub(super) struct First {
    /// Messages from before what the ring holds: drawn as the transcript
    /// they are, no turn running for them
    /// ([`Renderer::earlier`](crate::render::Renderer::earlier)).
    pub(super) earlier: Vec<Frame>,
    /// Then these, each as any frame of the stream: the ring's, the
    /// snapshot's status at its place among them, the line that says this
    /// terminal attached, and what came while the first frame waited.
    pub(super) frames: Vec<Frame>,
}

impl Catching {
    /// The first frame of the stream `sid`, which was as `now` says when
    /// the terminal attached; `history`, the id of the request that asked
    /// its history (none while a turn ran); `events`, of the one that
    /// follows its stream from the start of the ring.
    pub(super) fn new(sid: String, now: Snapshot, history: Option<String>, events: String) -> Self {
        Self {
            sid,
            now,
            earlier: history.map_or(Earlier::NotAsked, Earlier::Asked),
            events,
            caught_up: false,
            frames: Vec::new(),
            drawn: false,
        }
    }

    /// `frame` came: what to show now.
    pub(super) fn take(&mut self, frame: Frame) -> Taken {
        if let Body::Wire(Outbound::Reply(reply)) = &frame.body {
            if let Earlier::Asked(id) = &self.earlier
                && *id == reply.id
            {
                if self.drawn {
                    return Taken::Nothing;
                }
                let history = reply.result.as_ref().filter(|_| reply.ok);
                self.earlier = Earlier::Came(history.and_then(Transcript::read));
                return self.first_if_ready();
            }
            if reply.id == self.events {
                self.caught_up = true;
                return self.first_if_ready();
            }
        }
        if self.drawn {
            return Taken::Frame(frame);
        }
        self.frames.push(frame);
        self.first_if_ready()
    }

    /// The first frame once the ring's frames are in and the history came,
    /// or will not come before a turn ends.
    fn first_if_ready(&mut self) -> Taken {
        let ready = self.caught_up
            && match self.earlier {
                Earlier::Asked(_) => self.turn_started(),
                Earlier::NotAsked | Earlier::Came(_) => true,
            };
        if !ready || self.drawn {
            return Taken::Nothing;
        }
        self.drawn = true;
        Taken::First(self.first())
    }

    /// A turn started after the snapshot: the history comes once it ends.
    fn turn_started(&self) -> bool {
        (self.frames.iter()).any(|f| {
            let running =
                matches!(&f.body, Body::Wire(Outbound::Status(s)) if s.state != State::Idle);
            running && f.path.is_main() && f.seq > self.now.last_seq
        })
    }

    fn first(&mut self) -> First {
        let frames = std::mem::take(&mut self.frames);
        let (earlier, mut frames) = match std::mem::replace(&mut self.earlier, Earlier::NotAsked) {
            Earlier::Came(Some(history)) => {
                let (messages, frames) = transcript::split(history, frames);
                let earlier = transcript::events(messages);
                (earlier, frames)
            }
            asked => {
                // Not answered yet: its reply is dropped when it comes.
                if let Earlier::Asked(id) = asked {
                    self.earlier = Earlier::Asked(id);
                }
                (Vec::new(), ring_alone(&self.sid, frames))
            }
        };
        // After every frame it counts.
        let at = (frames.iter())
            .position(|f| f.seq > self.now.last_seq)
            .unwrap_or(frames.len());
        let status = Body::Wire(Outbound::Status(self.now.clone()));
        frames.insert(at, self.made(self.now.last_seq, status));
        let last = frames.last().map_or(0, |f| f.seq);
        let text = attached(short(&self.sid), &self.now);
        let notice = Body::Wire(Outbound::Notice {
            level: Level::Info,
            text,
        });
        frames.push(self.made(last, notice));
        let earlier = (earlier.into_iter())
            .map(|ev| self.made(0, Body::Loop(ev)))
            .collect();
        First { earlier, frames }
    }

    /// A frame the terminal makes itself, about the conversation, at `seq`.
    fn made(&self, seq: u64, body: Body) -> Frame {
        Envelope::connection(self.sid.as_str(), seq, body)
    }
}

/// The ring's `frames` alone: a gap it starts with says what it is here.
fn ring_alone(sid: &str, mut frames: Vec<Frame>) -> Vec<Frame> {
    if let Some(first) = frames.first_mut()
        && matches!(first.body, Body::Wire(Outbound::Gap { .. }))
    {
        let text = "Earlier turns are not shown: the session gives them only between turns, and one was running as you attached. haest attach again once it ends shows them.";
        let notice = Outbound::Notice {
            level: Level::Info,
            text: text.into(),
        };
        *first = Envelope::connection(sid, first.seq, Body::Wire(notice));
    }
    frames
}

/// The line that says the terminal attached to the stream `sid`, and how
/// the conversation stands (`now`).
fn attached(sid: &str, now: &Snapshot) -> String {
    let mut about = vec![format!("session {}", now.session), now.model_spec.clone()];
    about.extend(now.effort.as_deref().map(effort));
    about.extend(SessionSpend::of(now).map(|s| spend(s.usd, s.estimated)));
    let context = now.context.zip(now.window).filter(|(_, w)| *w > 0);
    about.extend(context.map(|(used, window)| format!("context {}", share(used, window))));
    let mut state = Vec::new();
    if now.state == State::Running {
        state.push("a turn runs (Ctrl+C stops it)".to_owned());
    }
    if now.queued > 0 {
        state.push(format!("{} waiting", now.queued));
    }
    let state = if state.is_empty() {
        String::new()
    } else {
        format!(", {}", state.join(", "))
    };
    format!(
        "Attached to {sid} ({}){state}. Ctrl+D detaches and it goes on, /stop ends it, /help for more.",
        about.join(" · ")
    )
}

/// The snapshot a `snapshot` reply's `result` holds.
pub(super) fn snapshot(result: Option<&serde_json::Value>) -> Option<Snapshot> {
    Snapshot::deserialize(result?).ok()
}

#[cfg(test)]
mod tests;
