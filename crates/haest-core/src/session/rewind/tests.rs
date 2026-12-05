//! A session cut back to one of its messages: what replay keeps after a
//! `rewind` record, which cuts [`rewind_point`] takes, and when a [`Cut`]'s
//! record has landed. The numbers a cut is made on: numbers.rs.

use serde_json::json;

mod numbers;

use super::*;
use crate::{
    messages::{Message, StopReason, ToolChangeMessage, ToolResultMessage},
    run::{RunKey, input_hash, last_session_run},
    session::replay,
    testing::{text_answer, tool_answer},
};

fn line(record: &SessionRecord) -> String {
    serde_json::to_string(record).unwrap()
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

fn rewind(to: u64) -> String {
    line(&SessionRecord::Rewind { t: 1, to })
}

fn result(call: &str) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: call.into(),
        tool_name: "Read".into(),
        content: format!("read by {call}"),
        is_error: false,
        media: Vec::new(),
    }
}

fn file(lines: &[String]) -> String {
    lines.join("\n")
}

/// Two turns, numbered 1 to 4.
fn two_turns() -> Vec<String> {
    vec![user("first"), answer("one"), user("second"), answer("two")]
}

#[test]
fn a_rewind_drops_every_message_after_the_one_it_names() {
    let mut lines = two_turns();
    lines.push(rewind(2));
    let s = replay(&file(&lines));
    assert_eq!(
        s.messages,
        [
            Message::user("first"),
            Message::Assistant(text_answer("one"))
        ]
    );
    assert_eq!(s.numbered, 4, "the dropped messages keep their numbers");
    assert_eq!(s.corrupt_lines, 0);
}

#[test]
fn a_message_after_a_rewind_takes_the_next_number_never_a_dropped_one() {
    let mut lines = two_turns();
    lines.extend([rewind(2), user("third"), answer("three")]);
    let text = file(&lines);
    let s = replay(&text);
    let texts: Vec<String> = s.messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first", "one", "third", "three"]);
    assert_eq!(s.numbered, 6);
    // 3 and 4 were dropped: nothing to stop at. 5 and 6 are the new turn.
    for gone in [3, 4] {
        assert!(matches!(
            rewind_point(&text, gone),
            Err(RewindError::UnknownMessage { number }) if number == gone
        ));
    }
    assert_eq!(rewind_point(&text, 5).unwrap(), 5);
    assert_eq!(rewind_point(&text, 2).unwrap(), 2);
}

#[test]
fn a_rewind_point_refuses_a_number_the_session_has_no_message_to_stop_at() {
    let mut lines = two_turns();
    let change = ToolChangeMessage {
        changes: Vec::new(),
        baseline: None,
    };
    lines.push(message(Message::ToolChange(change)));
    let text = file(&lines);
    for number in [0, 5, 99] {
        let refused = rewind_point(&text, number);
        assert!(
            matches!(refused, Err(RewindError::UnknownMessage { number: n }) if n == number),
            "{number}: {refused:?}"
        );
    }
}

#[test]
fn a_cut_at_an_answer_or_one_result_keeps_every_result_of_its_calls() {
    let calls = tool_answer(&[
        ("c1", "Read", json!({"path": "/a"})),
        ("c2", "Read", json!({"path": "/b"})),
    ]);
    let lines = [
        user("read both"),
        message(Message::Assistant(calls)),
        message(Message::Tool(result("c1"))),
        message(Message::Tool(result("c2"))),
        answer("both read"),
        user("next"),
    ];
    let text = file(&lines);
    assert_eq!(rewind_point(&text, 2).unwrap(), 4, "at the answer");
    assert_eq!(rewind_point(&text, 3).unwrap(), 4, "at its first result");
    assert_eq!(
        rewind_point(&text, 5).unwrap(),
        5,
        "an answer with no calls"
    );
    assert_eq!(rewind_point(&text, 1).unwrap(), 1, "a user message");
}

/// A newer haest's answer holds a call of a kind this haest does not read
/// (left out as a part it does not know) before one it does. A cut at the
/// answer met the newer call's result first, matched it to no call, and
/// stopped there: `c1`, which ran, replayed as interrupted, and the rewind
/// record cut both results for a newer haest too. Every result right after
/// the answer is kept.
#[test]
fn a_cut_at_an_answer_keeps_the_results_of_calls_this_haest_does_not_read() {
    let mut newer = json!(Message::Assistant(tool_answer(&[(
        "c1",
        "Read",
        json!({"path": "/a"})
    )])));
    let hosted = json!({"type": "hosted_call", "id": "h1"});
    newer["content"].as_array_mut().unwrap().insert(0, hosted);
    let mut lines = vec![
        user("read it"),
        json!({"type": "message", "t": 1, "message": newer}).to_string(),
        message(Message::Tool(result("h1"))),
        message(Message::Tool(result("c1"))),
        user("next"),
    ];
    let point = rewind_point(&file(&lines), 2).unwrap();
    assert_eq!(point, 4);
    lines.push(rewind(point));
    let last = replay(&file(&lines)).messages.pop();
    assert_eq!(last, Some(Message::Tool(result("c1"))), "it ran");
}

#[test]
fn a_rewind_voids_a_compaction_written_after_its_point_and_keeps_one_before() {
    let compaction = line(&SessionRecord::Compaction {
        t: 1,
        summary: "S".into(),
        kept: 2,
        held_open: false,
    });
    let mut lines = two_turns();
    lines.extend([compaction, user("third"), answer("three")]);

    let mut before = lines.clone();
    before.push(rewind(2));
    let texts: Vec<String> = replay(&file(&before))
        .messages
        .iter()
        .map(text_of)
        .collect();
    assert_eq!(texts, ["first", "one"], "the compaction came after 2");

    let mut after = lines;
    after.push(rewind(4));
    let s = replay(&file(&after));
    assert_eq!(s.messages.len(), 3, "{:?}", s.messages);
    assert!(text_of(&s.messages[0]).contains("S"), "the summary stays");
    assert_eq!(text_of(&s.messages[1]), "second");
    assert_eq!(text_of(&s.messages[2]), "two");
}

#[test]
fn a_rewind_to_a_number_the_file_never_had_drops_nothing() {
    let mut lines = two_turns();
    lines.push(rewind(99));
    let s = replay(&file(&lines));
    assert_eq!(s.messages.len(), 4);
    assert_eq!(s.numbered, 4);
}

/// A durable run that stopped with its calls unanswered was gone past by a
/// plain turn; a rewind then dropped that turn's message. The run stays
/// ended: a resume never goes on with it.
#[test]
fn a_run_a_rewind_cut_short_is_never_gone_on_with() {
    let run = line(&SessionRecord::Run {
        t: 1,
        key: RunKey::new("s1/1"),
        input_hash: input_hash("go"),
        base: 0,
    });
    let calls = tool_answer(&[("c1", "Read", json!({"path": "/a"}))]);
    let lines = [
        run,
        user("go"),
        message(Message::Assistant(calls)),
        user("something else"),
        answer("done"),
        rewind(2),
    ];
    let last = last_session_run(&file(&lines)).unwrap();
    let end = last.end.expect("the rewind ended the run");
    assert_eq!(end.stop_reason, StopReason::Aborted);
}

/// A cut's record landed only when it is a whole line after what the file
/// held: a fragment a full disk left is not it, the line after one is.
#[test]
fn a_cut_has_landed_only_once_its_whole_line_follows_what_was_read() {
    let held = file(&two_turns()) + "\n";
    let cut = Cut::of(held.as_bytes(), 2, 9).unwrap();
    assert_eq!(cut.to, 2);
    let texts: Vec<String> = cut.session.messages.iter().map(text_of).collect();
    assert_eq!(texts, ["first", "one"]);
    let whole = line(&cut.record);
    let torn = format!("{held}{}", &whole[..whole.len() / 2]);
    assert!(!cut.landed_in(torn.as_bytes()));
    assert!(cut.landed_in(format!("{torn}\n{whole}\n").as_bytes()));
    // The same record already in what was read is not this one landing.
    let before = format!("{held}{whole}\n");
    let again = Cut::of(before.as_bytes(), 2, 9).unwrap();
    assert!(!again.landed_in(before.as_bytes()));
}

#[test]
fn a_rewind_record_reads_back_as_itself() {
    let record = SessionRecord::Rewind { t: 3, to: 7 };
    assert_eq!(line(&record), r#"{"type":"rewind","t":3,"to":7}"#);
    let back: SessionRecord = serde_json::from_str(&line(&record)).unwrap();
    assert_eq!(back, record);
}

fn text_of(m: &Message) -> String {
    match m {
        Message::User(u) => u.content.clone(),
        Message::Assistant(a) => a.text(),
        Message::Tool(r) => r.content.clone(),
        Message::ToolChange(_) => String::new(),
    }
}
