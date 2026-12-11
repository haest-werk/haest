//! Durable runs read from a whole session file ([`replay_session_run`],
//! [`last_session_run`]): several runs in one file, each with its own
//! messages, and a compaction during a run.

use super::*;
use crate::{
    messages::{Message, StopReason},
    session::SessionRecord,
    testing::text_answer,
};

fn line(record: &SessionRecord) -> String {
    serde_json::to_string(record).unwrap()
}

fn run(key: &str, base: usize) -> String {
    line(&SessionRecord::Run {
        t: 1,
        key: RunKey::new(key),
        input_hash: input_hash(key),
        base,
    })
}

fn message(m: Message) -> String {
    line(&SessionRecord::Message {
        t: 1,
        n: None,
        message: m,
    })
}

fn user(text: &str) -> String {
    message(Message::user(text))
}

fn answer(text: &str) -> String {
    message(Message::Assistant(text_answer(text)))
}

fn ended(key: &str, text: &str) -> String {
    line(&SessionRecord::RunEnd {
        t: 1,
        key: RunKey::new(key),
        end: RunEnd::new(
            crate::TurnOutcome::new(StopReason::EndTurn),
            text.into(),
            crate::messages::Usage::default(),
        ),
    })
}

fn compaction(kept: usize) -> String {
    line(&SessionRecord::Compaction {
        t: 1,
        summary: "so far".into(),
        kept,
        held_open: false,
    })
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .map(|m| match m {
            Message::User(u) => u.content.clone(),
            Message::Assistant(a) => a.text(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn each_run_in_a_file_has_its_own_messages_and_base() {
    let file = [
        user("before"),
        answer("hi"),
        run("s/1", 2),
        user("one"),
        answer("did one"),
        ended("s/1", "did one"),
        run("s/2", 4),
        user("two"),
    ]
    .join("\n");

    let first = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(first.base, 2);
    assert_eq!(texts(&first.messages), ["one", "did one"]);
    assert_eq!(first.end.map(|e| e.text), Some("did one".into()));

    let second = replay_session_run(&file, &RunKey::new("s/2")).unwrap();
    assert_eq!(
        (second.base, texts(&second.messages)),
        (4, vec!["two".into()])
    );
    assert!(second.end.is_none());

    let last = last_session_run(&file).unwrap();
    assert_eq!(last.key.as_str(), "s/2");
}

#[test]
fn a_compaction_that_kept_the_whole_run_moves_its_base_behind_the_summary() {
    let file = [
        user("a"),
        answer("b"),
        user("c"),
        answer("d"),
        run("s/1", 4),
        user("go"),
        answer("went"),
        compaction(3),
        user("more"),
    ]
    .join("\n");
    let run = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    // The summary, "d", then the run's messages.
    assert_eq!(run.base, 2);
    assert_eq!(texts(&run.messages), ["go", "went", "more"]);
}

#[test]
fn a_compaction_that_summarised_part_of_the_run_keeps_what_it_kept() {
    let file = [
        user("a"),
        run("s/1", 1),
        user("go"),
        answer("one"),
        answer("two"),
        compaction(1),
    ]
    .join("\n");
    let run = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(run.base, 1, "after the summary");
    assert_eq!(texts(&run.messages), ["two"]);
}

/// The model's edit of its history file, as `history` keeps it.
fn history(messages: Vec<Message>) -> String {
    line(&SessionRecord::History { t: 1, messages })
}

/// A history edit moves the run's start as a compaction does: behind what
/// the edit left before the run when it kept the run whole, after the first
/// message when it changed it.
#[test]
fn a_history_edit_during_a_run_moves_its_base_as_a_compaction_does() {
    let went = Message::Assistant(text_answer("went"));
    let file = [
        user("a"),
        answer("b"),
        user("c"),
        answer("d"),
        run("s/1", 4),
        user("go"),
        answer("went"),
        history(vec![
            Message::user("c, shortened"),
            Message::user("go"),
            went,
        ]),
        user("more"),
    ]
    .join("\n");
    let kept = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(kept.base, 1);
    assert_eq!(texts(&kept.messages), ["go", "went", "more"]);

    let two = Message::Assistant(text_answer("two"));
    let file = [
        user("a"),
        run("s/1", 1),
        user("go"),
        answer("one"),
        answer("two"),
        history(vec![Message::user("a"), two]),
    ]
    .join("\n");
    let changed = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(changed.base, 1, "after the first message");
    assert_eq!(texts(&changed.messages), ["two"]);
}

#[test]
fn a_line_that_does_not_parse_is_counted_and_skipped() {
    let file = [run("s/1", 0), "{not json".into(), user("go")].join("\n");
    let run = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(
        (run.corrupt_lines, texts(&run.messages)),
        (1, vec!["go".into()])
    );
    assert!(replay_session_run("", &RunKey::new("s/1")).is_none());
    assert!(last_session_run(&user("no runs")).is_none());
}

/// A run's base is where its first message is in the history
/// [`replay`](crate::session::replay) rebuilds from the same file: an
/// earlier call left with no result (a plain turn killed mid-tool) is
/// answered there, in memory, and counts.
#[test]
fn a_run_starts_where_replay_puts_its_first_message() {
    let call = |id: &str| {
        message(Message::Assistant(crate::testing::tool_answer(&[(
            id,
            "Write",
            serde_json::json!({}),
        )])))
    };
    let file = [
        user("first"),
        // A plain turn killed mid-tool: its call has no result in the file.
        call("call-1"),
        run("s/1", 3),
        user("second"),
        call("call-2"),
    ]
    .join("\n");
    let history = crate::session::replay(&file).messages;
    let run = replay_session_run(&file, &RunKey::new("s/1")).unwrap();
    assert_eq!(
        Some(&run.messages[0]),
        history.get(run.base),
        "base {} of a history of {}",
        run.base,
        history.len()
    );
    assert_eq!(run.base, 3);
}

/// A run stopped with its last answer's calls unanswered, then a turn
/// outside any run (the `durable` setting off) went on past it: the run
/// ended where it stopped, as an abort, and the later turn's messages are
/// not its own. A resume never goes on with it.
#[test]
fn a_run_a_turn_outside_any_run_went_past_ended_where_it_stopped() {
    let call = message(Message::Assistant(crate::testing::tool_answer(&[(
        "call-1",
        "Write",
        serde_json::json!({}),
    )])));
    let turn = line(&SessionRecord::Turn {
        t: 1,
        state: TurnState {
            steps: 1,
            ..Default::default()
        },
    });
    let file = [
        run("s/1", 0),
        user("first"),
        call,
        turn,
        // A plain turn: no `run` record, its input right after the call.
        user("second"),
        answer("two"),
    ]
    .join("\n");
    let last = last_session_run(&file).unwrap();
    let end = last.end.as_ref().expect("it ended where it stopped");
    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(texts(&last.messages)[0], "first");
    assert_eq!(
        last.messages.len(),
        2,
        "the plain turn's messages are not its own"
    );
    assert_eq!(last.turn.map(|t| t.steps), Some(1));

    // A tool result first, then a message (the run's own steering): still open.
    let result = message(Message::Tool(crate::messages::ToolResultMessage {
        tool_call_id: "call-1".into(),
        tool_name: "Write".into(),
        content: "ok".into(),
        is_error: false,
        media: Vec::new(),
    }));
    let call = message(Message::Assistant(crate::testing::tool_answer(&[(
        "call-1",
        "Write",
        serde_json::json!({}),
    )])));
    let file = [run("s/1", 0), user("first"), call, result, user("steer")].join("\n");
    assert!(last_session_run(&file).unwrap().end.is_none());
}

/// A run gone past by a rewind ends on the answer the human was shown,
/// never the reply to the quiet nudge the loop kept from them.
#[test]
fn a_run_gone_past_ends_on_the_answer_shown() {
    use crate::messages::{Nudge, UserMessage};

    let mut kept = text_answer("<!-- empty -->");
    kept.hidden = true;
    let messages = [
        Message::user("first"),
        Message::Assistant(text_answer("Here is the answer.")),
        Message::User(UserMessage::nudged("Act.", Nudge::Quiet)),
        Message::Assistant(kept),
    ];
    let numbered = (messages.into_iter().zip(1..)).map(|(message, n)| {
        line(&SessionRecord::Message {
            t: 1,
            n: Some(n),
            message,
        })
    });
    // The rewind keeps every message: the run, still open, was gone past.
    let file = std::iter::once(run("s/1", 0))
        .chain(numbered)
        .chain([line(&SessionRecord::Rewind { t: 1, to: 4 })])
        .collect::<Vec<_>>()
        .join("\n");
    let last = last_session_run(&file).unwrap();
    let end = last.end.as_ref().expect("it ended where it stopped");
    assert_eq!(end.text, "Here is the answer.");
}
