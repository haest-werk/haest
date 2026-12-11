//! One attached haest: its frames reduced to what the views show.

use std::collections::BTreeMap;

use haest::core::{LoopEvent, messages::Message};
use haest::session::{Body, Frame};
use haest::wire::{Access, Answer, Outbound, State};

use super::{
    agents::{AgentTree, MAIN},
    stream::Stream,
    timeline::Timeline,
};

mod ask;
mod wire;

pub use ask::{Ask, AskId, CallKey};

/// The connection to it.
#[derive(Debug, Clone, PartialEq)]
pub enum Conn {
    /// Asked to follow it; its `hello` has not arrived.
    Connecting,
    /// Following its stream.
    Live,
    /// The socket went away (or never answered), and why.
    Lost(String),
}

/// One attached haest.
#[derive(Debug, Clone)]
pub struct SessionModel {
    /// The stream id: the socket's name, fixed for the haest's life.
    pub sid: String,
    /// The session file's id now (a cleared conversation has a new one).
    pub session: String,
    /// The model it runs, as `provider:model`.
    pub model: String,
    /// Its process id.
    pub pid: u32,
    /// What its socket lets a peer do.
    pub access: Access,
    /// When it started, ms since the epoch.
    pub started_ms: u64,
    /// Running a turn, or idle.
    pub state: State,
    /// The effort it runs at; `None` is the model's own default.
    pub effort: Option<String>,
    /// What the conversation has cost so far, when the provider says.
    pub usd: Option<f64>,
    /// Some of `usd` is haest's estimate of a call cut before its provider
    /// counted it.
    pub usd_estimated: bool,
    /// Inputs waiting for the next turn.
    pub queued: usize,
    /// Of `queued`, the inputs sent for a turn of their own (a person's, a
    /// peer's); the rest arrived for a turn nobody asked for, or the turn
    /// gate holds it for a person's next message.
    pub inputs: usize,
    /// The conversation's message count.
    pub messages: usize,
    /// The connection to it.
    pub conn: Conn,
    /// Main and its subagents.
    pub tree: AgentTree,
    /// Each agent's stream, by agent id.
    pub streams: BTreeMap<String, Stream>,
    /// Each agent's turns, by agent id.
    pub timelines: BTreeMap<String, Timeline>,
    /// The asks waiting for a human, oldest first.
    pub asks: Vec<Ask>,
    /// The last stream frame applied.
    pub last_seq: u64,
    /// Frames up to this seq are already in the history the stream was
    /// rebuilt from.
    ignore_through: u64,
    /// A gap arrived and `history` has not yet answered: the frames lost.
    pub gap: Option<Option<u64>>,
    /// The newest frame's time: "now" for a stream that is replayed.
    pub last_ts: u64,
}

impl SessionModel {
    /// A haest just attached to: nothing seen yet.
    pub fn new(sid: impl Into<String>, access: Access) -> Self {
        let mut streams = BTreeMap::new();
        streams.insert(MAIN.to_string(), Stream::new());
        let mut timelines = BTreeMap::new();
        timelines.insert(MAIN.to_string(), Timeline::new());
        Self {
            sid: sid.into(),
            session: String::new(),
            model: String::new(),
            pid: 0,
            access,
            started_ms: 0,
            state: State::Idle,
            effort: None,
            usd: None,
            usd_estimated: false,
            queued: 0,
            inputs: 0,
            messages: 0,
            conn: Conn::Connecting,
            tree: AgentTree::new(),
            streams,
            timelines,
            asks: Vec::new(),
            last_seq: 0,
            ignore_through: 0,
            gap: None,
            last_ts: 0,
        }
    }

    /// The short id people read: the first 8 chars of the stream id.
    pub fn short_id(&self) -> &str {
        short(&self.sid)
    }

    /// Whether a request can go to it now: a command socket, connected.
    pub fn can_command(&self) -> bool {
        self.access == Access::Command && self.conn == Conn::Live
    }

    /// `agent`'s stream, once it has one.
    pub fn stream(&self, agent: &str) -> Option<&Stream> {
        self.streams.get(agent)
    }

    fn stream_mut(&mut self, agent: &str) -> &mut Stream {
        self.streams.entry(agent.to_string()).or_default()
    }

    fn timeline_mut(&mut self, agent: &str) -> &mut Timeline {
        self.timelines.entry(agent.to_string()).or_default()
    }

    /// One frame from the stream. Connection frames other than `gap` are
    /// the link's business and change nothing here; a frame already folded
    /// into history, or already applied, is skipped.
    pub fn apply(&mut self, frame: &Frame) -> bool {
        if let Body::Wire(Outbound::Gap { missed, .. }) = &frame.body {
            self.gap = Some(*missed);
            self.stream_mut(MAIN).lost(*missed);
            for timeline in self.timelines.values_mut() {
                timeline.lost();
            }
            return true;
        }
        if matches!(
            frame.body,
            Body::Wire(Outbound::Hello(_) | Outbound::Reply(_))
        ) {
            return false;
        }
        if frame.seq <= self.ignore_through || frame.seq <= self.last_seq {
            return false;
        }
        self.last_seq = frame.seq;
        self.last_ts = self.last_ts.max(frame.ts);
        let agent = agent_of(frame);
        match &frame.body {
            Body::Loop(ev) => self.event(&agent, ev, frame.ts),
            Body::Wire(w) => self.wire(&agent, w, frame),
        }
        true
    }

    fn event(&mut self, agent: &str, ev: &LoopEvent, ts: u64) {
        match ev {
            LoopEvent::ModelStart { .. } => self.tree.streaming(agent, true),
            LoopEvent::Assistant { .. } | LoopEvent::TurnEnd { .. } => {
                self.tree.streaming(agent, false)
            }
            LoopEvent::ToolResult { .. } if agent == MAIN => {
                // A question only the terminal asks (a haest whose socket
                // watches) is answered once a tool runs on: the wire says
                // nothing else of it.
                if let Some(ix) = self
                    .asks
                    .iter()
                    .position(|a| matches!(a.id, AskId::Terminal(_)))
                {
                    self.asks.remove(ix);
                }
            }
            _ => {}
        }
        if agent == MAIN && matches!(ev, LoopEvent::TurnEnd { .. }) {
            // Nor does it outlive its turn. An approval ask stays: the wire
            // ends each one (a subagent's may outlive main's turn).
            self.asks.retain(|a| matches!(a.id, AskId::Approval(_)));
        }
        self.stream_mut(agent).event(ev);
        // How the person goes on, under main's turn only: the composer
        // writes to main, and a subagent's turn stops at a turn cap too
        // (`max_repeats`, `max_turn_tokens`).
        if agent == MAIN
            && let LoopEvent::TurnEnd {
                limit: Some(limit), ..
            } = ev
            && let Some(hint) = limit.next_turn_hint()
        {
            self.stream_mut(agent).hint(hint);
        }
        self.timeline_mut(agent).event(ev, ts);
    }

    /// `history`'s answer to a gap: main's stream starts over from its
    /// messages, and frames up to `seq` are skipped from now on.
    pub fn apply_history(&mut self, seq: u64, messages: &[Message]) {
        let missed = self.gap.take().flatten();
        self.streams
            .insert(MAIN.to_string(), Stream::from_history(messages, missed));
        self.ignore_through = self.ignore_through.max(seq);
        self.last_seq = self.last_seq.max(seq);
    }

    /// haest-gui answered an ask; it stays, marked, until the haest confirms.
    pub fn answering(&mut self, ask: AskId, answer: Answer) {
        if let Some(a) = self.asks.iter_mut().find(|a| a.id == ask) {
            a.answering = Some(answer);
        }
    }

    /// haest-gui's answer never reached the haest: the ask is open again.
    pub fn unanswered(&mut self, ask: AskId) {
        if let Some(a) = self.asks.iter_mut().find(|a| a.id == ask) {
            a.answering = None;
        }
    }

    /// The haest took the answer, or refused it (answered elsewhere,
    /// withdrawn): either way the ask is gone.
    pub fn answered(&mut self, ask: AskId) {
        self.asks.retain(|a| a.id != ask);
    }

    /// The approval asks haest-gui may answer here (command access, live).
    pub fn answerable(&self, ask: &Ask) -> bool {
        matches!(ask.id, AskId::Approval(_)) && self.can_command()
    }

    /// An approval ask waits on `call` (and haest-gui has not answered it
    /// yet): its card says so.
    pub fn holds(&self, call: CallKey<'_>) -> bool {
        self.asks.iter().any(|a| {
            a.answering.is_none()
                && a.agent == call.agent
                && a.tool_call_id.as_deref() == Some(call.call_id)
        })
    }
}

/// Who a frame is about: `main`, or the subagent's id (its path's last segment).
pub fn agent_of(frame: &Frame) -> String {
    frame.path.segments().last().unwrap_or(MAIN).to_string()
}

/// The first 8 chars of an id.
pub fn short(id: &str) -> &str {
    let end = id.char_indices().nth(8).map_or(id.len(), |(i, _)| i);
    &id[..end]
}

/// Every ask waiting across `sessions`, oldest first, with its session.
pub fn approval_queue<'a>(
    sessions: impl IntoIterator<Item = &'a SessionModel>,
) -> Vec<(&'a SessionModel, &'a Ask)> {
    let mut queue: Vec<_> = sessions
        .into_iter()
        .flat_map(|s| s.asks.iter().map(move |a| (s, a)))
        .collect();
    queue.sort_by_key(|(s, a)| (a.arrived_ts, s.sid.clone()));
    queue
}
