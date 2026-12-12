//! A `history` reply as the first frame draws it: its messages read with
//! their numbers ([`Transcript::read`]), cut where the ring's own frames of
//! them start ([`split`]), and turned into the events the renderer draws a
//! message by ([`events`]).

use std::collections::{HashMap, HashSet};

use haest::{
    LoopEvent, Message, ToolCall, ToolOutput,
    core::messages::went_by,
    session::{Body, Frame},
    wire::Outbound,
};
use serde::Deserialize;
use serde_json::{Map, Value};

/// The conversation's messages, as a `history` reply gives them.
#[derive(Debug)]
pub(super) struct Transcript {
    /// The last frame of the stream they include.
    seq: u64,
    /// Each with its number in the session (what a frame's `msg` names);
    /// None for one the session holds no number of.
    messages: Vec<(Message, Option<u64>)>,
    /// The session numbers its messages: a haest before 0.10 sends no
    /// numbers, and a conversation that keeps none sends each as `null`.
    numbered: bool,
}

impl Transcript {
    /// The `{"seq", "messages", "numbers"}` of a `history` reply; None for
    /// one without a seq or messages. A message this haest cannot read (a
    /// kind a newer one added) is left out, with its number.
    pub(super) fn read(reply: &Value) -> Option<Self> {
        let seq = reply.get("seq")?.as_u64()?;
        let messages = reply.get("messages")?.as_array()?;
        let numbers = reply.get("numbers").and_then(Value::as_array);
        let number = |i: usize| numbers?.get(i)?.as_u64();
        let messages = (messages.iter().enumerate())
            .filter_map(|(i, m)| Some((Message::deserialize(m).ok()?, number(i))))
            .collect();
        Some(Self {
            seq,
            messages,
            numbered: numbers.is_some_and(|n| n.iter().any(Value::is_u64)),
        })
    }
}

/// Of `history`, the messages from before what `frames` (the stream from
/// the start of the ring) hold of them; of `frames`, what is drawn after
/// those. The ring's frames draw a message as it went by, so they are kept
/// from the first message of `history` they hold on, every frame with it;
/// when they hold none, the main turns' frames only past the history's
/// seq, and from before it the frames no history carries ([`still_open`]).
/// Either way no message is drawn twice, and the ring's gap is no news:
/// the history fills it. A message the session holds no number of (a
/// compaction's summary, a result made up for a call a stop cut) never
/// went by as one, and is left out.
pub(super) fn split(history: Transcript, frames: Vec<Frame>) -> (Vec<Message>, Vec<Frame>) {
    let Transcript {
        seq,
        messages,
        numbered,
    } = history;
    let held: HashSet<u64> = (frames.iter())
        .filter(|f| f.path.is_main())
        .filter_map(|f| f.msg)
        .collect();
    let from = (messages.iter()).position(|(_, n)| n.is_some_and(|n| held.contains(&n)));
    let after = if from.is_some() { 0 } else { seq };
    let earlier = (messages.into_iter().take(from.unwrap_or(usize::MAX)))
        .filter(|(_, n)| n.is_some() || !numbered)
        .map(|(m, _)| m)
        .collect();
    let over: HashSet<u64> = (frames.iter())
        .filter(|f| f.seq <= after)
        .filter_map(ended)
        .collect();
    let frames = (frames.into_iter())
        .filter(|f| match &f.body {
            Body::Wire(Outbound::Gap { .. }) => false,
            // The answer to a request of this terminal's (the inventory):
            // not the stream's, so not in the history.
            Body::Wire(Outbound::Reply(_)) => true,
            _ => f.seq > after || still_open(f, &over),
        })
        .collect();
    (earlier, frames)
}

/// The approval ask `f` ends (answered or withdrawn), if it ends one.
fn ended(f: &Frame) -> Option<u64> {
    match &f.body {
        Body::Wire(
            Outbound::ApprovalAnswered { ask, .. } | Outbound::ApprovalWithdrawn { ask },
        ) => Some(*ask),
        _ => None,
    }
}

/// `f`, from before the history's seq, holds what the terminal still has
/// open, and no history carries it: an approval ask (and the question that
/// is its terminal's side) not among the asks `over` by then, so it waits
/// to be answered here; a question of the terminal's own; a subagent's
/// work. An ask that is over, and its end, are drawn no more.
fn still_open(f: &Frame, over: &HashSet<u64>) -> bool {
    match &f.body {
        Body::Wire(Outbound::ApprovalAsk(a)) => !over.contains(&a.ask),
        Body::Wire(Outbound::Ask(q)) => q.approval.is_none_or(|n| !over.contains(&n)),
        Body::Wire(Outbound::ApprovalAnswered { .. } | Outbound::ApprovalWithdrawn { .. }) => false,
        _ => !f.path.is_main(),
    }
}

/// `messages` as the events the renderer draws them by, as they went by
/// ([`went_by`]): a person's input, the loop's own nudge as its notice (a
/// quiet nudge only before a reply that showed), an answer (never one the
/// loop kept from the human), and a tool's result with the call it answers
/// (its block). What only the stream carried is not in a history,
/// so a block from it lacks it: what a tool tells the terminal alone (a
/// diff, a command's exit code) and how long the call took; and no line
/// ends a turn.
pub(super) fn events(messages: Vec<Message>) -> Vec<LoopEvent> {
    let mut calls: HashMap<String, ToolCall> = HashMap::new();
    let shown: Vec<bool> = (0..messages.len())
        .map(|at| went_by(&messages, at))
        .collect();
    (messages.into_iter().zip(shown))
        .filter_map(|(message, shown)| shown.then_some(message))
        .filter_map(|message| match message {
            Message::User(message) if message.nudge.is_some() => Some(LoopEvent::Guard {
                text: message.content,
            }),
            Message::User(message) => Some(LoopEvent::User { message }),
            Message::Assistant(message) => {
                calls.extend(message.tool_calls().map(|c| (c.id.clone(), c.clone())));
                Some(LoopEvent::Assistant { message })
            }
            Message::Tool(message) => {
                let call = (calls.remove(&message.tool_call_id)).unwrap_or_else(|| ToolCall {
                    id: message.tool_call_id.clone(),
                    name: message.tool_name.clone(),
                    input: Map::new(),
                });
                let content = message.content.clone();
                let output = if message.is_error {
                    ToolOutput::error(content)
                } else {
                    ToolOutput::text(content)
                };
                Some(LoopEvent::ToolResult {
                    call,
                    message,
                    output,
                    duration_ms: 0,
                })
            }
            // A change to the tool list, and a kind newer than this haest.
            _ => None,
        })
        .collect()
}
