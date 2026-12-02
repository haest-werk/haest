//! A parent cuts a conversation back over `haest --stdio`: each frame of a
//! message names that message's number (`msg`), a `rewind` control drops
//! what came after it from what the model reads next, in this run and in a
//! resume, and a number the session holds no message of is refused with a
//! code while the run goes on.

mod support;

use serde_json::{Value, json};
use support::{FakeModel, Home, Parent, Reply, ty};

fn rewind(parent: &mut Parent, id: &str, to: u64) -> Value {
    parent.send(json!({"v": 1, "id": id, "type": "control", "verb": "rewind", "to": to}));
    parent.reply(id).pop().unwrap()
}

/// The `msg` of the first frame of type `kind`.
fn msg_of(frames: &[Value], kind: &str) -> u64 {
    let frame = frames.iter().find(|f| ty(f) == kind);
    let msg = frame.and_then(|f| f["msg"].as_u64());
    msg.unwrap_or_else(|| panic!("no {kind} frame with a msg: {frames:#?}"))
}

/// Every message the model was sent last, as JSON text.
fn last_sent(model: &FakeModel) -> String {
    model.requests().last().unwrap()["messages"].to_string()
}

#[test]
fn a_rewound_conversation_never_shows_the_model_what_came_after_the_cut() {
    let home = Home::new("rewind");
    let model = FakeModel::new([
        Reply::Text("noted: apple".into()),
        Reply::Text("noted: banana".into()),
        Reply::Text("you told me apple".into()),
        Reply::Text("still apple".into()),
    ]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &[]);
    parent.until(|f| ty(f) == "hello");

    parent.turn("t1", "remember apple");
    let first = parent.reply("t1");
    assert_eq!(msg_of(&first, "user"), 1);
    let cut = msg_of(&first, "assistant");
    assert_eq!(cut, 2);
    assert!(
        (first.iter()).all(|f| ty(f) != "text_delta" || f.get("msg").is_none()),
        "a streamed piece put no message in history"
    );
    parent.turn("t2", "remember banana");
    assert_eq!(msg_of(&parent.reply("t2"), "assistant"), 4);

    // A number the session holds no message of: refused, the run goes on.
    let refused = rewind(&mut parent, "r0", 99);
    assert_eq!(
        (refused["ok"].as_bool(), refused["code"].as_str()),
        (Some(false), Some("unknown_message")),
        "{refused}"
    );

    let done = rewind(&mut parent, "r1", cut);
    assert_eq!(done["ok"], true, "{done}");
    parent.turn("t3", "what did I tell you?");
    let third = parent.reply("t3");
    assert_eq!(
        (msg_of(&third, "user"), msg_of(&third, "assistant")),
        (5, 6),
        "the next numbers, never a dropped one's"
    );
    let sent = last_sent(&model);
    assert!(
        sent.contains("remember apple") && !sent.contains("banana"),
        "{sent}"
    );
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");

    // A resume keeps the cut.
    let [file] = home.sessions().try_into().expect("one session");
    let id = file.file_stem().unwrap().to_str().unwrap().to_string();
    let mut again = Parent::start(&home, &["--resume", &id]);
    again.until(|f| ty(f) == "hello");
    again.turn("t4", "and now?");
    assert_eq!(msg_of(&again.reply("t4"), "user"), 7);
    let sent = last_sent(&model);
    assert!(
        sent.contains("remember apple")
            && sent.contains("what did I tell you?")
            && !sent.contains("banana"),
        "{sent}"
    );
    let (code, err) = again.finish();
    assert_eq!(code, Some(0), "{err}");
}
