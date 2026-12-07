//! The first frame an attached terminal draws: from the history what the
//! ring lost, from the ring what it holds, none twice ([`history`]); and
//! when it waits for the history, and when not ([`waits`]).

mod history;
mod waits;

use haest::{
    AssistantMessage, AssistantPart, Message, ToolCall, ToolResultMessage,
    wire::{Reply, Snapshot, State},
};
use serde_json::{Value, json};

use super::{ask::not_asked, *};
use crate::render::tests::{loop_frame, status_of, wire_frame};

/// The stream's id, as the frames of `render::tests` have it.
const SID: &str = "s";

fn said(text: &str) -> Message {
    Message::user(text)
}

fn answered(text: &str) -> Message {
    let mut message = AssistantMessage::start("p", "m");
    message
        .content
        .push(AssistantPart::Text { text: text.into() });
    Message::Assistant(message)
}

/// An answer that runs `command` in the call `id`.
fn called(id: &str, command: &str) -> Message {
    let mut message = AssistantMessage::start("p", "m");
    let input = json!({ "command": command }).as_object().cloned().unwrap();
    message.content.push(AssistantPart::ToolCall(ToolCall {
        id: id.into(),
        name: "Bash".into(),
        input,
    }));
    Message::Assistant(message)
}

/// The result of the call `id` of the tool `name`.
fn result(id: &str, name: &str, text: &str) -> Message {
    Message::Tool(ToolResultMessage {
        tool_call_id: id.into(),
        tool_name: name.into(),
        content: text.into(),
        is_error: false,
        media: Vec::new(),
    })
}

/// A `history` reply's result: `messages` current to frame `seq`, numbered
/// `numbers` (none: a haest before 0.10).
fn history(seq: u64, messages: &[Message], numbers: Option<&[Option<u64>]>) -> Value {
    let mut reply = json!({ "seq": seq, "messages": messages });
    if let Some(numbers) = numbers {
        reply["numbers"] = json!(numbers);
    }
    reply
}

/// Numbers 1 to `n`.
fn numbered(n: u64) -> Vec<Option<u64>> {
    (1..=n).map(Some).collect()
}

/// Frame `seq` of the stream: `message` going by, message `n` of the
/// session.
fn went_by(seq: u64, n: u64, message: Message) -> Frame {
    let ev = match message {
        Message::User(message) => LoopEvent::User { message },
        Message::Assistant(message) => LoopEvent::Assistant { message },
        other => panic!("no event for {other:?}"),
    };
    loop_frame(seq, ev).with_msg(n)
}

fn status(seq: u64, state: State) -> Frame {
    wire_frame(seq, Outbound::Status(status_of(state, "m")))
}

/// A gap at the start of the ring: it lost frames.
fn gap(seq: u64) -> Frame {
    let missed = None;
    wire_frame(seq, Outbound::Gap { after: 0, missed })
}

/// The reply to request `id`, done, with `result`.
fn reply(seq: u64, id: &str, result: Option<Value>) -> Frame {
    let done = Reply::done(id);
    let done = match result {
        Some(result) => done.with_result(result),
        None => done,
    };
    wire_frame(seq, Outbound::Reply(done))
}

/// The conversation as it stood at frame `last_seq`, `state`.
fn now(state: State, last_seq: u64) -> Snapshot {
    let mut now = status_of(state, "m");
    now.last_seq = last_seq;
    now
}

/// The first frame of a session that stood as `now` says, its history
/// asked by the request `h` and its stream by `e`.
fn asked(now: Snapshot) -> Catching {
    let history = Earlier::Asked("h".into());
    Catching::new(SID.into(), now, Host::Background, history, "e".into())
}

/// What each part of the first frame is, in the order it is drawn:
/// earlier ones first.
fn drawn(first: &First) -> Vec<String> {
    let event = |ev: &LoopEvent| match ev {
        LoopEvent::User { message } => format!("user {}", message.content),
        LoopEvent::Assistant { message } => format!("answer {}", message.text()),
        LoopEvent::ToolResult { call, output, .. } => format!("{} {}", call.name, output.content),
        other => format!("{other:?}"),
    };
    let frame = |frame: &Frame| match &frame.body {
        Body::Loop(ev) => event(ev),
        Body::Wire(Outbound::Status(s)) => format!("status {}", s.state),
        Body::Wire(Outbound::Notice { .. }) => "notice".into(),
        Body::Wire(Outbound::Reply(r)) => format!("reply {}", r.id),
        Body::Wire(Outbound::Gap { .. }) => "gap".into(),
        Body::Wire(Outbound::ApprovalAsk(a)) => format!("ask {}", a.ask),
        Body::Wire(Outbound::Ask(q)) => format!("question {:?}", q.approval),
        Body::Wire(Outbound::ApprovalAnswered { ask, .. }) => format!("answered {ask}"),
        Body::Wire(Outbound::ApprovalWithdrawn { ask }) => format!("withdrawn {ask}"),
        other => format!("{other:?}"),
    };
    (first.earlier.iter().map(event))
        .chain(first.frames.iter().map(frame))
        .collect()
}

/// The text of the first frame's first notice.
fn first_notice(first: &First) -> String {
    (first.frames.iter())
        .find_map(|f| match &f.body {
            Body::Wire(Outbound::Notice { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// What `catching` shows of `frame`, which came now: only a test of the
/// wait reads when, and it says its own instant.
fn take(catching: &mut Catching, frame: Frame) -> Taken {
    catching.take(frame, Instant::now())
}

/// Every frame in turn, until the first frame is whole.
fn first_of(catching: &mut Catching, frames: Vec<Frame>) -> First {
    for frame in frames {
        if let Taken::First(first) = take(catching, frame) {
            return first;
        }
    }
    panic!("the first frame never came");
}

/// Four messages, two turns.
fn two_turns() -> Vec<Message> {
    vec![
        said("one"),
        answered("first"),
        said("two"),
        answered("second"),
    ]
}

/// The line that says the terminal attached says how the conversation
/// stands: a turn running and the inputs waiting only when there are.
#[test]
fn the_attached_line_says_a_turn_runs_only_while_one_does() {
    let mut running = now(State::Running, 0);
    running.queued = 2;
    let idle = now(State::Idle, 0);
    let line = |now: &Snapshot| attached("abcdefgh", now, Host::Background);
    let (busy, free) = (line(&running), line(&idle));
    assert!(busy.contains("abcdefgh") && free.contains("abcdefgh"));
    assert!(busy.contains('2') && !free.contains('2'), "{busy}\n{free}");
    assert_ne!(busy, free);
}

/// Attached while the human's /compact runs, the line says so, unlike a
/// turn and unlike idle; with the key that stops it only where an
/// interrupt from here does (a background session), never where it does
/// nothing (a terminal's session, whose /compact that terminal stops).
#[test]
fn the_attached_line_says_a_compaction_runs_and_its_key_only_where_it_stops_it() {
    let compacting = now(State::Compacting, 0);
    let line = |now: &Snapshot, host| attached("abcdefgh", now, host);
    let here = line(&compacting, Host::Background);
    let elsewhere = line(&compacting, Host::Terminal);
    let idle = line(&now(State::Idle, 0), Host::Background);
    let running = line(&now(State::Running, 0), Host::Background);
    assert!(here != idle && here != running, "{here}");
    assert!(elsewhere != idle && elsewhere != running, "{elsewhere}");
    assert!(here.contains(CTRL_C_STOPS), "{here}");
    assert!(!elsewhere.contains(CTRL_C_STOPS), "{elsewhere}");
    let terminal_running = line(&now(State::Running, 0), Host::Terminal);
    assert_eq!(running, terminal_running, "a turn stops from any terminal");
}
