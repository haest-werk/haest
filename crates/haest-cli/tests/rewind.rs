//! A parent cuts a conversation back over `haest --stdio`: each frame of a
//! message names that message's number (`msg`), and so does the `history`
//! reply; a `rewind` control drops what came after it from what the model
//! reads next, in this run and in a resume, and a `rewound` frame says so.
//! A number the session holds no message of, or a session a `clear` left,
//! is refused with a code while the run goes on.

mod support;

use serde_json::{Value, json};
use support::{FakeModel, Home, Parent, Reply, ty};

/// A rewind to message `to` of `session`: the frames up to its reply.
fn rewind(parent: &mut Parent, id: &str, session: &str, to: u64) -> Vec<Value> {
    let verb = json!({"v": 1, "id": id, "type": "control", "verb": "rewind", "session": session, "to": to});
    parent.send(verb);
    parent.reply(id)
}

/// The session the last frame among `frames` that names one names.
fn session_of(frames: &[Value]) -> String {
    let named = frames.iter().rev().find_map(|f| f["session"].as_str());
    named.expect("a frame naming the session").to_string()
}

/// The numbers the `history` reply gives its messages.
fn history_numbers(parent: &mut Parent, id: &str) -> Value {
    parent.send(json!({"v": 1, "id": id, "type": "history"}));
    parent.reply(id).pop().unwrap()["result"]["numbers"].clone()
}

/// A refusal's `ok` and `code`.
fn refusal(reply: &Value) -> (Option<bool>, Option<&str>) {
    (reply["ok"].as_bool(), reply["code"].as_str())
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
    let session = session_of(&parent.until(|f| ty(f) == "hello"));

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
    let refused = rewind(&mut parent, "r0", &session, 99).pop().unwrap();
    assert_eq!(refusal(&refused), (Some(false), Some("unknown_message")));

    let frames = rewind(&mut parent, "r1", &session, cut);
    assert_eq!(frames.last().unwrap()["ok"], true, "{frames:#?}");
    let told = frames.iter().find(|f| ty(f) == "rewound");
    let told = told.map(|f| (f["session"].clone(), f["to"].clone()));
    assert_eq!(told, Some((json!(session), json!(cut))), "{frames:#?}");
    parent.turn("t3", "what did I tell you?");
    let third = parent.reply("t3");
    assert_eq!(
        (msg_of(&third, "user"), msg_of(&third, "assistant")),
        (5, 6),
        "the next numbers, never a dropped one's"
    );
    assert_eq!(history_numbers(&mut parent, "h1"), json!([1, 2, 5, 6]));
    let sent = last_sent(&model);
    assert!(
        sent.contains("remember apple") && !sent.contains("banana"),
        "{sent}"
    );
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");

    // A resume keeps the cut, and the numbers.
    let [file] = home.sessions().try_into().expect("one session");
    let id = file.file_stem().unwrap().to_str().unwrap().to_string();
    let mut again = Parent::start(&home, &["--resume", &id]);
    again.until(|f| ty(f) == "hello");
    assert_eq!(history_numbers(&mut again, "h2"), json!([1, 2, 5, 6]));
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

/// A `clear` starts a session numbered from 1 again: a rewind naming the
/// session before it is refused, never applied to the new one.
#[test]
fn a_rewind_naming_the_session_before_a_clear_is_refused() {
    let home = Home::new("rewind-clear");
    let model = FakeModel::new([Reply::Text("one".into()), Reply::Text("two".into())]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &[]);
    let old = session_of(&parent.until(|f| ty(f) == "hello"));
    parent.turn("t1", "first");
    parent.reply("t1");
    parent.control("c1", "clear");
    let new = session_of(&parent.reply("c1"));
    assert_ne!(new, old);
    parent.turn("t2", "again");
    assert_eq!(msg_of(&parent.reply("t2"), "user"), 1, "numbered from 1");

    let refused = rewind(&mut parent, "r1", &old, 1);
    let reply = refused.last().unwrap();
    assert_eq!(refusal(reply), (Some(false), Some("other_session")));
    assert!(refused.iter().all(|f| ty(f) != "rewound"), "{refused:#?}");
    assert_eq!(history_numbers(&mut parent, "h1"), json!([1, 2]));
    let done = rewind(&mut parent, "r2", &new, 1).pop().unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(history_numbers(&mut parent, "h2"), json!([1]));
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");
}
