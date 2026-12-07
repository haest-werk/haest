//! The first frame an attached terminal draws (PLAN D94): the conversation
//! so far and how it stands, before its stream goes by live.
//!
//! The terminal reads the session's snapshot as it attaches ([`ask()`]);
//! then, between turns, asks its history; and follows its stream from the
//! start of what the ring keeps. What the ring holds is drawn from its
//! frames, whole as they went by (a tool call's block with what only a
//! terminal is told: a diff, an exit code, how long it took); the messages
//! from before it come from the history ([`transcript`]). So a long
//! conversation shows from its first message the session holds, with no
//! gap and none twice; then the snapshot's state, and the line that says
//! where this terminal is.
//!
//! The session answers a history only while nothing else holds it: asked
//! while a turn, a host's job (a slash command typed at any terminal) or
//! an idle tick runs, it answers once that ends, and a turn may wait on an
//! approval this terminal is to answer. So the terminal draws what the
//! ring holds without the history when a turn runs as it attaches or
//! starts as it does (the ring keeps the running turn whole, its open
//! approval ask included), when the human's /compact runs as it attaches
//! (a job the snapshot names), and when the history has not come
//! [`HISTORY_WAIT`] after the ring's frames: a turn shows sooner, and a
//! job may never end. In place of the ring's gap it says why the earlier
//! turns are not shown ([`Alone`]).

mod alone;
mod ask;
mod transcript;

use std::time::Duration;

use haest::{
    LoopEvent,
    session::{Body, Frame},
    wire::{Envelope, Level, Outbound, Snapshot, State},
};
use tokio::time::Instant;

pub(super) use self::ask::ask;
use self::{
    alone::{Alone, ring_alone},
    transcript::Transcript,
};
use super::view::Host;
use crate::{
    render::{SessionSpend, effort, share, spend},
    short,
};

/// How long the first frame waits for the history once the ring's frames
/// are in. Between turns the session answers it at once: a wait this long
/// means something holds the session, which may go on for minutes.
const HISTORY_WAIT: Duration = Duration::from_secs(3);

/// After what the attached line says runs, where Ctrl+C here stops it.
const CTRL_C_STOPS: &str = "Ctrl+C stops it";

/// What the terminal has of the first frame, until it is drawn.
#[derive(Debug)]
pub(super) struct Catching {
    /// The stream's id, for the frames the terminal makes itself.
    sid: String,
    /// The conversation as the terminal attached.
    now: Snapshot,
    /// Who runs its slash commands: what Ctrl+C here stops.
    host: Host,
    /// The id of the `events` request: its reply comes once the ring's
    /// frames have.
    events: String,
    stage: Stage,
}

/// Where the first frame is.
#[derive(Debug)]
enum Stage {
    /// It waits: for the ring's frames (all in once the `events` reply
    /// came, at `caught_up`), and for the `history` while it is asked.
    /// `frames`, the stream's frames so far and any other request's reply,
    /// in order; `started`, a turn started after the snapshot, so the
    /// history comes once it ends.
    Waiting {
        history: Earlier,
        caught_up: Option<Instant>,
        frames: Vec<Frame>,
        started: bool,
    },
    /// It is drawn: every frame shows as it comes. `late`, the history's
    /// request when its reply has not come: that is dropped when it does.
    Drawn { late: Option<String> },
}

/// The history the first frame draws from.
#[derive(Debug)]
enum Earlier {
    /// Asked by the request `id`, not answered yet.
    Asked(String),
    /// Answered.
    Came(Transcript),
    /// Not to be had now, for this reason.
    Missing(Alone),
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
    /// Messages from before what the ring holds, as the events the
    /// renderer draws them by: drawn as the transcript they are, no turn
    /// running for them
    /// ([`Renderer::earlier`](crate::render::Renderer::earlier)).
    pub(super) earlier: Vec<LoopEvent>,
    /// Then these, each as any frame of the stream: the ring's, the
    /// snapshot's status at its place among them, the line that says this
    /// terminal attached, and what came while the first frame waited.
    pub(super) frames: Vec<Frame>,
}

impl Catching {
    /// The first frame of the stream `sid`, which was as `now` says when
    /// the terminal attached, a session `host` runs; `history`, its history
    /// as far as it is asked; `events`, the id of the request that follows
    /// the stream from the start of the ring.
    fn new(sid: String, now: Snapshot, host: Host, history: Earlier, events: String) -> Self {
        Self {
            sid,
            now,
            host,
            events,
            stage: Stage::Waiting {
                history,
                caught_up: None,
                frames: Vec::new(),
                started: false,
            },
        }
    }

    /// `frame` came, `at` that instant: what to show now.
    pub(super) fn take(&mut self, frame: Frame, at: Instant) -> Taken {
        let reply = match &frame.body {
            Body::Wire(Outbound::Reply(reply)) => Some(reply),
            _ => None,
        };
        match &mut self.stage {
            Stage::Drawn { late } => {
                if reply.is_some_and(|r| late.as_deref() == Some(r.id.as_str())) {
                    *late = None;
                    return Taken::Nothing;
                }
                Taken::Frame(frame)
            }
            Stage::Waiting {
                history,
                caught_up,
                frames,
                started,
            } => {
                if let Some(reply) = reply {
                    if matches!(history, Earlier::Asked(id) if *id == reply.id) {
                        *history = match reply.result.as_ref().filter(|_| reply.ok) {
                            Some(result) => Transcript::read(result)
                                .map_or(Earlier::Missing(Alone::Unreadable), Earlier::Came),
                            None => {
                                let why = reply.error.clone().unwrap_or_else(|| "refused".into());
                                Earlier::Missing(Alone::Refused(why))
                            }
                        };
                        return self.first_if_ready();
                    }
                    if reply.id == self.events {
                        *caught_up = Some(at);
                        return self.first_if_ready();
                    }
                }
                *started |= starts_a_turn(&frame, self.now.last_seq);
                frames.push(frame);
                self.first_if_ready()
            }
        }
    }

    /// When to stop waiting for the history: [`HISTORY_WAIT`] after the
    /// ring's frames are in, while it is asked and has not come.
    pub(super) fn deadline(&self) -> Option<Instant> {
        match &self.stage {
            Stage::Waiting {
                history: Earlier::Asked(_),
                caught_up: Some(at),
                ..
            } => Some(*at + HISTORY_WAIT),
            _ => None,
        }
    }

    /// The history did not come by the [`deadline`](Self::deadline): the
    /// first frame without it.
    pub(super) fn give_up(&mut self) -> Taken {
        self.draw(Alone::Busy)
    }

    /// The stream ended: the first frame as far as it came, if it is not
    /// drawn yet.
    pub(super) fn flush(&mut self) -> Taken {
        self.draw(Alone::Ended)
    }

    /// The first frame once the ring's frames are in and the history came,
    /// or will not come before the turn that started ends.
    fn first_if_ready(&mut self) -> Taken {
        match &self.stage {
            Stage::Waiting {
                history: Earlier::Asked(_),
                started: false,
                ..
            }
            | Stage::Waiting {
                caught_up: None, ..
            }
            | Stage::Drawn { .. } => Taken::Nothing,
            Stage::Waiting { .. } => self.draw(Alone::Running),
        }
    }

    /// The first frame, now, if it is not drawn: with the history if it
    /// came, else the ring's frames alone, saying why (`why`, while the
    /// history is still asked).
    fn draw(&mut self, why: Alone) -> Taken {
        let (history, frames) =
            match std::mem::replace(&mut self.stage, Stage::Drawn { late: None }) {
                Stage::Waiting {
                    history, frames, ..
                } => (history, frames),
                drawn => {
                    self.stage = drawn;
                    return Taken::Nothing;
                }
            };
        let (earlier, frames) = match history {
            Earlier::Came(history) => {
                let (messages, frames) = transcript::split(history, frames);
                (transcript::events(messages), frames)
            }
            Earlier::Asked(id) => {
                self.stage = Stage::Drawn { late: Some(id) };
                (Vec::new(), ring_alone(&self.sid, frames, &why))
            }
            Earlier::Missing(missing) => (Vec::new(), ring_alone(&self.sid, frames, &missing)),
        };
        let frames = self.with_how_it_stands(frames);
        Taken::First(First { earlier, frames })
    }

    /// `frames`, the snapshot's status after every frame it counts, and
    /// the line that says this terminal attached last.
    fn with_how_it_stands(&self, mut frames: Vec<Frame>) -> Vec<Frame> {
        let at = (frames.iter())
            .position(|f| f.seq > self.now.last_seq)
            .unwrap_or(frames.len());
        let status = Body::Wire(Outbound::Status(self.now.clone()));
        frames.insert(at, self.made(self.now.last_seq, status));
        let last = frames.last().map_or(0, |f| f.seq);
        let text = attached(short(&self.sid), &self.now, self.host);
        let notice = Body::Wire(Outbound::Notice {
            level: Level::Info,
            text,
        });
        frames.push(self.made(last, notice));
        frames
    }

    /// A frame the terminal makes itself, about the conversation, at `seq`.
    fn made(&self, seq: u64, body: Body) -> Frame {
        Envelope::connection(self.sid.as_str(), seq, body)
    }
}

/// `frame` says a turn started after the frame `last_seq`. Other work (the
/// human's /compact) is no turn: it holds the history as a host's job does.
fn starts_a_turn(frame: &Frame, last_seq: u64) -> bool {
    let running =
        matches!(&frame.body, Body::Wire(Outbound::Status(s)) if s.state == State::Running);
    running && frame.path.is_main() && frame.seq > last_seq
}

/// The line that says the terminal attached to the stream `sid`, and how
/// the conversation stands (`now`, a session `host` runs).
fn attached(sid: &str, now: &Snapshot, host: Host) -> String {
    let mut about = vec![format!("session {}", now.session), now.model_spec.clone()];
    about.extend(now.effort.as_deref().map(effort));
    about.extend(SessionSpend::of(now).map(|s| spend(s.usd, s.estimated)));
    let context = now.context.zip(now.window).filter(|(_, w)| *w > 0);
    about.extend(context.map(|(used, window)| format!("context {}", share(used, window))));
    let mut state = Vec::new();
    let runs = match now.state {
        State::Idle => None,
        State::Running => Some("a turn runs"),
        State::Compacting => Some("a compaction runs"),
        _ => Some("it is busy"),
    };
    if let Some(runs) = runs {
        let key = if host.stops(now.state) {
            format!(" ({CTRL_C_STOPS})")
        } else {
            String::new()
        };
        state.push(format!("{runs}{key}"));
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

#[cfg(test)]
mod tests;
