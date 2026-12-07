//! The first frame an attached terminal draws: from the history what the
//! ring lost, from the ring what it holds, none twice; and when it waits
//! for the history, and when not.

use haest::{
    AssistantMessage, AssistantPart, LoopEvent, Message, ToolCall, ToolResultMessage,
    wire::{Reply, Snapshot, State},
};
use serde_json::{Value, json};

use super::*;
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

/// What each frame of the first frame is, in the order it is drawn:
/// earlier ones first.
fn drawn(first: &First) -> Vec<String> {
    let of = |frame: &Frame| match &frame.body {
        Body::Loop(LoopEvent::User { message }) => format!("user {}", message.content),
        Body::Loop(LoopEvent::Assistant { message }) => format!("answer {}", message.text()),
        Body::Loop(LoopEvent::ToolResult { call, output, .. }) => {
            format!("{} {}", call.name, output.content)
        }
        Body::Wire(Outbound::Status(s)) => format!("status {}", s.state),
        Body::Wire(Outbound::Notice { .. }) => "notice".into(),
        Body::Wire(Outbound::Reply(r)) => format!("reply {}", r.id),
        Body::Wire(Outbound::Gap { .. }) => "gap".into(),
        other => format!("{other:?}"),
    };
    (first.earlier.iter().chain(&first.frames))
        .map(of)
        .collect()
}

/// Every frame in turn, until the first frame is whole.
fn first_of(catching: &mut Catching, frames: Vec<Frame>) -> First {
    for frame in frames {
        if let Taken::First(first) = catching.take(frame) {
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

/// The ring holds the whole conversation: all of it from the ring, as it
/// went by, nothing from the history; the snapshot's status after the
/// frames it counts, the line that says the terminal attached last.
#[test]
fn a_ring_that_holds_it_all_draws_it_all() {
    let messages = two_turns();
    let ring = (messages.iter().cloned().zip(1..))
        .map(|(m, n)| went_by(n, n, m))
        .collect::<Vec<_>>();
    let mut catching = Catching::new(
        SID.into(),
        now(State::Idle, 4),
        Some("h".into()),
        "e".into(),
    );
    let mut came = ring;
    came.push(reply(
        4,
        "h",
        Some(history(4, &messages, Some(&numbered(4)))),
    ));
    came.push(reply(4, "e", None));
    let first = first_of(&mut catching, came);
    assert!(first.earlier.is_empty());
    let all = [
        "user one",
        "answer first",
        "user two",
        "answer second",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
}

/// The ring lost the first turn: it comes from the history, the rest from
/// the ring, each message once, in order, and the gap is no news. A tool
/// result is drawn with the call it answers.
#[test]
fn what_the_ring_lost_comes_from_the_history_once() {
    let mut messages = vec![
        said("one"),
        called("c1", "ls"),
        result("c1", "Bash", "a.rs"),
    ];
    messages.extend([answered("first"), said("two"), answered("second")]);
    let gap = wire_frame(
        5,
        Outbound::Gap {
            after: 0,
            missed: Some(9),
        },
    );
    let ring = vec![
        gap,
        status(10, State::Running),
        went_by(11, 5, said("two")),
        went_by(12, 6, answered("second")),
        status(13, State::Idle),
    ];
    let mut catching = Catching::new(
        SID.into(),
        now(State::Idle, 13),
        Some("h".into()),
        "e".into(),
    );
    let mut came = ring;
    came.push(reply(13, "e", None));
    // The ring is in: the history is still waited for.
    let numbers = numbered(6);
    let answer = reply(13, "h", Some(history(13, &messages, Some(&numbers))));
    let first = first_of(&mut catching, [came, vec![answer]].concat());
    let all = [
        "user one",
        "answer ",
        "Bash a.rs",
        "answer first",
        "status running",
        "user two",
        "answer second",
        "status idle",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
    // The call's own input, from the answer that made it.
    let Body::Loop(LoopEvent::ToolResult { call, .. }) = &first.earlier[2].body else {
        panic!("a tool result");
    };
    assert_eq!(call.input["command"], "ls");
}

/// A ring that holds none of the history's messages (a resumed session
/// that ran no turn yet; a haest that numbers no message): the history
/// whole, then only what came after it.
#[test]
fn a_ring_that_holds_none_of_it_draws_the_history_then_what_came_after() {
    let messages = two_turns();
    for numbers in [Some(numbered(4)), None] {
        let ring = vec![
            wire_frame(
                1,
                Outbound::Notice {
                    level: Level::Info,
                    text: "resumed".into(),
                },
            ),
            went_by(2, 9, said("unnumbered in the history")),
            status(3, State::Idle),
        ];
        let mut catching = Catching::new(
            SID.into(),
            now(State::Idle, 2),
            Some("h".into()),
            "e".into(),
        );
        let answer = history(2, &messages, numbers.as_deref());
        let came = [ring, vec![reply(3, "e", None), reply(3, "h", Some(answer))]].concat();
        let first = first_of(&mut catching, came);
        let all = [
            "user one",
            "answer first",
            "user two",
            "answer second",
            "status idle",
            "status idle",
            "notice",
        ];
        assert_eq!(drawn(&first), all, "{numbers:?}");
    }
}

/// A message the session holds no number of (a compaction's summary)
/// never went by as one: left out. A message this haest cannot read is
/// left out with its number, and the rest still line up.
#[test]
fn a_summary_and_a_message_this_haest_cannot_read_are_left_out() {
    let summary = said("the summary of what came before");
    let mut reply_of = history(0, &[summary, said("kept"), answered("kept too")], None);
    reply_of["messages"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({"role": "hologram"}));
    reply_of["numbers"] = json!([null, 7, 8, 9]);
    let mut catching = Catching::new(
        SID.into(),
        now(State::Idle, 0),
        Some("h".into()),
        "e".into(),
    );
    let came = vec![reply(0, "e", None), reply(0, "h", Some(reply_of))];
    let first = first_of(&mut catching, came);
    let all = ["user kept", "answer kept too", "status idle", "notice"];
    assert_eq!(drawn(&first), all);
}

/// Attached while a turn runs, no history was asked: the first frame is
/// the ring's, drawn once it is in, and a gap it starts with is said as
/// what it is here, not as a terminal that fell behind.
#[test]
fn while_a_turn_runs_the_ring_alone_is_drawn_at_once() {
    let ring = vec![
        wire_frame(
            7,
            Outbound::Gap {
                after: 0,
                missed: None,
            },
        ),
        status(8, State::Running),
        went_by(9, 3, said("clean up")),
    ];
    let mut catching = Catching::new(SID.into(), now(State::Running, 9), None, "e".into());
    for frame in ring {
        assert!(matches!(catching.take(frame), Taken::Nothing));
    }
    let Taken::First(first) = catching.take(reply(9, "e", None)) else {
        panic!("drawn once the ring is in");
    };
    let all = [
        "notice",
        "status running",
        "user clean up",
        "status running",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
    let next = status(10, State::Idle);
    assert!(matches!(catching.take(next), Taken::Frame(_)));
}

/// A turn that starts after the snapshot holds the history back until it
/// ends, and it may wait on this terminal: the ring is drawn without it,
/// and its reply, when it comes, shows nothing.
#[test]
fn a_turn_started_after_the_snapshot_draws_the_ring_without_the_history() {
    let mut catching = Catching::new(
        SID.into(),
        now(State::Idle, 4),
        Some("h".into()),
        "e".into(),
    );
    let came = [reply(4, "e", None), status(5, State::Running)];
    assert!(matches!(catching.take(came[0].clone()), Taken::Nothing));
    let Taken::First(first) = catching.take(came[1].clone()) else {
        panic!("drawn without the history");
    };
    assert_eq!(drawn(&first), ["status idle", "status running", "notice"]);
    let late = reply(20, "h", Some(history(20, &two_turns(), Some(&numbered(4)))));
    assert!(matches!(catching.take(late), Taken::Nothing));
}

/// A fresh session: nothing to draw but how it stands; another request's
/// reply that came meanwhile keeps its place.
#[test]
fn a_fresh_session_draws_only_how_it_stands() {
    let mut catching = Catching::new(
        SID.into(),
        now(State::Idle, 0),
        Some("h".into()),
        "e".into(),
    );
    let came = vec![
        reply(0, "inventory", None),
        reply(0, "e", None),
        reply(0, "h", Some(history(0, &[], Some(&[])))),
    ];
    let first = first_of(&mut catching, came);
    assert_eq!(drawn(&first), ["reply inventory", "status idle", "notice"]);
}

/// The line that says the terminal attached says how the conversation
/// stands: a turn running and the inputs waiting only when there are.
#[test]
fn the_attached_line_says_a_turn_runs_only_while_one_does() {
    let mut running = now(State::Running, 0);
    running.queued = 2;
    let idle = now(State::Idle, 0);
    let (busy, free) = (attached("abcdefgh", &running), attached("abcdefgh", &idle));
    assert!(busy.contains("abcdefgh") && free.contains("abcdefgh"));
    assert!(busy.contains('2') && !free.contains('2'), "{busy}\n{free}");
    assert_ne!(busy, free);
}
