//! The numbers a cut is made on: the `n` a record carries (a gap where one
//! did not land), the place of a message line in a file from before `n`,
//! what a first rewind leaves for the next, and the number replay gives
//! each message back.

use super::*;
use crate::messages::{ToolChange, ToolChangeMessage};

/// A message line as haest writes it from 0.10 on: its number in `n`.
fn numbered(n: u64, m: Message) -> String {
    let record = SessionRecord::Message {
        t: 1,
        n: None,
        message: m,
    };
    let mut value = serde_json::to_value(record).unwrap();
    value["n"] = json!(n);
    value.to_string()
}

/// A compaction keeping `kept` messages, summarised as `S`.
fn compaction(kept: usize) -> String {
    line(&SessionRecord::Compaction {
        t: 1,
        summary: "S".into(),
        kept,
        held_open: false,
    })
}

/// A record that did not land leaves a gap in a numbered file: every later
/// message keeps the number it was written with, so a rewind to one of them
/// cuts where the writer meant, never one message off.
#[test]
fn a_lost_line_leaves_a_gap_never_shifts_the_numbers_after_it() {
    let lines = [
        numbered(1, Message::user("first")),
        numbered(2, Message::Assistant(text_answer("one"))),
        // Message 3 was torn by a full disk.
        r#"{"type":"message","t":1,"n":3,"message":{"role":"us"#.to_string(),
        numbered(4, Message::user("third")),
        numbered(5, Message::Assistant(text_answer("three"))),
    ];
    let text = file(&lines);
    assert_eq!(rewind_point(&text, 4).unwrap(), 4);
    assert!(matches!(
        rewind_point(&text, 3),
        Err(RewindError::UnknownMessage { number: 3 })
    ));
    let mut cut = lines.to_vec();
    cut.push(rewind(4));
    let s = replay(&file(&cut));
    let texts: Vec<String> = s.messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first", "one", "third"]);
    assert_eq!(s.numbered, 5);
}

/// The last message line was torn (a crash, a full disk) after its `n` was
/// written: the number still counts, so a resume never hands it out again.
/// One torn before its `n`, or a number deep in a body with none of its
/// own, gives nothing back.
#[test]
fn a_number_torn_at_the_tail_is_never_handed_out_again() {
    let mut lines = two_turns();
    lines.push(r#"{"type":"message","t":1,"n":5,"message":{"role":"us"#.to_string());
    let s = replay(&file(&lines));
    assert_eq!((s.numbered, s.messages.len(), s.corrupt_lines), (5, 4, 1));

    for torn in [
        r#"{"type":"message","t":1,"#,
        r#"{"type":"message","t":1,"message":{"role":"assistant","content":[{"input":{"n":99"#,
        r#"{"type":"ledger","t":1,"n":9,"#,
    ] {
        let mut lines = two_turns();
        lines.push(torn.to_string());
        assert_eq!(replay(&file(&lines)).numbered, 4, "{torn}");
    }
}

/// A file from before numbers were written counts its message lines by
/// their `type` alone: a line this haest cannot read the body of (a newer
/// haest's message shape) still counts, so no later reader that can read
/// it shifts the numbers an earlier rewind was made on.
#[test]
fn an_unnumbered_file_counts_a_message_line_it_cannot_read() {
    let future = r#"{"type":"message","t":1,"message":{"role":"narrator","content":"x"}}"#;
    let lines = [
        user("first"),
        future.to_string(),
        user("third"),
        answer("three"),
        rewind(3),
    ];
    let s = replay(&file(&lines));
    let texts: Vec<String> = s.messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first", "third"], "message 4 is the one dropped");
    assert_eq!(s.numbered, 4);
    assert_eq!(s.corrupt_lines, 0, "a newer haest's, left out on purpose");
}

/// After a cut, a rewind back past it and one to a message it dropped.
#[test]
fn rewinds_after_a_rewind_cut_from_what_is_left() {
    let mut lines = two_turns();
    lines.extend([rewind(2), user("third"), answer("three")]);
    let mut past = lines.clone();
    past.push(rewind(1));
    let texts: Vec<String> = replay(&file(&past)).messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first"]);
    let mut again = lines.clone();
    again.push(rewind(5));
    let texts: Vec<String> = replay(&file(&again)).messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first", "one", "third"]);
    // Message 3 was dropped: a record naming it (a host writing one itself)
    // keeps what is left up to the highest number below it.
    let mut dropped = lines;
    dropped.push(rewind(3));
    let texts: Vec<String> = replay(&file(&dropped))
        .messages
        .iter()
        .map(text_of)
        .collect();
    assert_eq!(texts, ["first", "one"]);
}

/// A compaction made right after a rewind, on the cut history: a resume
/// rebuilds what the live conversation had, and a later rewind that keeps
/// it keeps the summary.
#[test]
fn a_compaction_right_after_a_rewind_replays_as_it_ran() {
    let mut lines = two_turns();
    lines.extend([rewind(2), compaction(1), user("third"), answer("three")]);
    let texts: Vec<String> = replay(&file(&lines)).messages.iter().map(text_of).collect();
    assert_eq!(texts.len(), 4, "{texts:?}");
    assert!(texts[0].contains('S'), "{texts:?}");
    assert_eq!(texts[1..], ["one", "third", "three"]);
    let mut kept = lines;
    kept.push(rewind(5));
    let texts: Vec<String> = replay(&file(&kept)).messages.iter().map(text_of).collect();
    assert!(texts[0].contains('S'), "{texts:?}");
    assert_eq!(texts[1..], ["one", "third"]);
}

/// A tool change recorded with an answer that has nothing to send (its
/// parts all of a kind a newer haest added) keeps its place, and every
/// message its number. Moved past the next user message, the change took
/// that message's number and the answer's out of reach, so a peer could
/// not rewind to the user's second message.
#[test]
fn a_tool_change_before_an_empty_answer_leaves_every_number_in_place() {
    let change = Message::ToolChange(ToolChangeMessage {
        changes: vec![ToolChange::Removed {
            name: "Clock".into(),
        }],
        baseline: Some(Vec::new()),
    });
    let mut empty = json!(Message::Assistant(text_answer("x")));
    empty["content"] = json!([{"type": "verdict", "text": "a newer haest's"}]);
    let lines = [
        user("one"),
        message(change),
        json!({"type": "message", "t": 1, "message": empty}).to_string(),
        user("two"),
        answer("done"),
    ];
    let s = replay(&file(&lines));
    assert_eq!(
        s.numbers.of(&s.messages),
        [Some(1), Some(2), Some(3), Some(4), Some(5)]
    );
}

/// Each message replay gives back names its number in the file; the
/// summary of a compaction and a result made up for an interrupted call
/// have none.
#[test]
fn replay_names_each_message_by_its_number() {
    let calls = tool_answer(&[("c1", "Read", json!({"path": "/a"}))]);
    let mut lines = two_turns();
    lines.extend([
        compaction(1),
        user("third"),
        message(Message::Assistant(calls)),
    ]);
    let s = replay(&file(&lines));
    assert_eq!(
        s.numbers.of(&s.messages),
        [None, Some(4), Some(5), Some(6), None]
    );
}
