//! A `history` record (the model edited its history): replay starts over
//! from its messages, a rewind to a message before it undoes it, and the
//! pairing check that guards what goes into one.

use super::{
    interrupted::{calls, line, result, shape},
    *,
};
use crate::session::repair::{Unpaired, check_pairs};

fn edit(messages: Vec<Message>) -> String {
    serde_json::to_string(&SessionRecord::History { t: 0, messages }).unwrap()
}

/// What came before the edit is gone; what came after it follows it.
#[test]
fn a_history_record_replays_to_the_edited_history_and_what_follows() {
    let edited = vec![
        Message::user("the task, shortened"),
        calls(&["A"]),
        result("A"),
    ];
    let text = [
        line(Message::user("the task")),
        line(Message::user("a long aside")),
        line(calls(&["A"])),
        line(result("A")),
        edit(edited.clone()),
        line(Message::user("next")),
    ]
    .join("\n");
    let back = replay(&text);
    let mut want = edited;
    want.push(Message::user("next"));
    assert_eq!(back.messages, want);
    assert_eq!(back.corrupt_lines, 0);
    // The messages it kept as they were keep their numbers.
    assert_eq!(
        back.numbers.of(&back.messages),
        [None, Some(3), Some(4), Some(5)]
    );
}

/// A rewind to a message written before the edit drops the edit with the
/// messages after that one; a rewind to one after it keeps it.
#[test]
fn a_rewind_before_a_history_record_drops_it_and_one_after_keeps_it() {
    let file = [
        line(Message::user("one")),
        line(Message::user("two")),
        edit(vec![Message::user("edited")]),
        line(Message::user("three")),
    ]
    .join("\n");
    let rewound = |to: u64| {
        let rewind = serde_json::to_string(&SessionRecord::Rewind { t: 0, to }).unwrap();
        shape(&replay(&format!("{file}\n{rewind}")).messages)
    };
    assert_eq!(rewound(1), ["u:one"]);
    assert_eq!(rewound(2), ["u:edited"]);
    assert_eq!(rewound(3), ["u:edited", "u:three"]);
}

/// What the answers used stays spent: the ones an edit and a rewind
/// dropped count with the one still there.
#[test]
fn a_replay_counts_every_answer_the_dropped_ones_too() {
    let answer = |text: &str| Message::Assistant(crate::testing::text_answer(text));
    let file = [
        line(Message::user("one")),
        line(answer("cut by the edit")),
        edit(vec![Message::user("edited")]),
        line(answer("kept")),
        line(Message::user("two")),
        line(answer("cut by the rewind")),
        serde_json::to_string(&SessionRecord::Rewind { t: 0, to: 3 }).unwrap(),
    ]
    .join("\n");
    let back = replay(&file);
    assert_eq!(shape(&back.messages), ["u:edited", "a:"]);
    assert_eq!(back.answer_count, 3);
    let usage = &back.answer_usage;
    assert_eq!((usage.input, usage.output), (30, 15));
}

/// The session began at its first record's time, whatever came after.
#[test]
fn a_replay_starts_the_session_at_its_first_records_time() {
    let at = |t: u64, text: &str| {
        let message = Message::user(text);
        serde_json::to_string(&SessionRecord::Message {
            t,
            n: None,
            message,
        })
        .unwrap()
    };
    let header = serde_json::to_string(&SessionRecord::from(SessionHeader {
        session_id: "s".into(),
        conversation_id: "c".into(),
        cwd: "/".into(),
        created_ms: 1_000,
    }))
    .unwrap();
    let file = [header.clone(), at(5_000, "one"), at(9_000, "two")].join("\n");
    assert_eq!(replay(&file).started_ms, Some(5_000));
    assert_eq!(replay(&header).started_ms, None, "the header has no t");
}

/// A user message with an image.
fn with_image(data: &str) -> Message {
    Message::User(crate::messages::UserMessage {
        content: "look".into(),
        media: vec![crate::messages::MediaPart {
            kind: crate::messages::MediaKind::Image,
            media_type: "image/png".into(),
            data: data.into(),
            name: "shot.png".into(),
        }],
        nudge: None,
    })
}

/// A history record holds media as placeholders, the bytes once in the
/// file: replay gives each the data of the message that brought it.
#[test]
fn a_history_records_media_come_back_from_the_message_that_brought_them() {
    let image = with_image(&"AAAA".repeat(1000));
    let placed = crate::media::placeholder::placeheld(&image).into_owned();
    let record = edit(vec![placed, Message::user("edited")]);
    assert!(!record.contains("AAAA"), "{record}");
    let file = [line(image.clone()), line(Message::user("aside")), record].join("\n");
    let back = replay(&file);
    assert_eq!(back.messages, [image, Message::user("edited")]);
    assert_eq!(back.corrupt_lines, 0);
}

/// Media no message before it holds: the record is corrupt, counted, and
/// the history before it stands.
#[test]
fn a_history_record_naming_media_no_message_holds_is_corrupt() {
    let elsewhere = crate::media::placeholder::placeheld(&with_image("BBBB")).into_owned();
    let file = [
        line(with_image("AAAA")),
        edit(vec![elsewhere]),
        line(Message::user("next")),
    ]
    .join("\n");
    let back = replay(&file);
    assert_eq!(back.corrupt_lines, 1);
    assert_eq!(back.messages, [with_image("AAAA"), Message::user("next")]);
}

#[test]
fn a_history_record_is_written_under_its_own_type() {
    let record: serde_json::Value = serde_json::from_str(&edit(vec![Message::user("x")])).unwrap();
    assert_eq!(record["type"], "history");
    assert_eq!(record["messages"][0]["role"], "user");
}

#[test]
fn check_pairs_takes_a_paired_history_and_counts_what_is_off() {
    let paired = vec![
        Message::user("go"),
        calls(&["A", "B"]),
        result("A"),
        result("B"),
    ];
    assert_eq!(check_pairs(paired.clone()), Ok(paired));

    // B's result is gone, and C's has no call before it.
    let off = vec![
        Message::user("go"),
        calls(&["A", "B"]),
        result("A"),
        result("C"),
    ];
    assert_eq!(
        check_pairs(off),
        Err(Unpaired {
            results: 1,
            calls: 1
        })
    );
    let orphan = vec![Message::user("go"), result("A")];
    assert_eq!(
        check_pairs(orphan),
        Err(Unpaired {
            results: 1,
            calls: 0
        })
    );
}
