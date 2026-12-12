//! T144: a subagent that ended is resumed by main's message however it
//! ended (an answer, an error, a stop), as in every other harness: its
//! whole history kept, the message its next turn, its new answer reaching
//! main as a message. A name that never existed still says so.

use std::sync::{Arc, Mutex};

use haest_core::{
    Message,
    caps::SubagentCaps,
    provider::{ProviderRef, ProviderRequest},
};
use haest_providers::{
    CompatOptions, CompatProvider,
    testing::{FakeHttp, FakeReply, chat_sse},
};
use serde_json::json;
use tokio::time::{Duration, sleep};

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, now, say},
    },
    MSG, NAME, answers_after, finished, main_reopens, reopenable, reopenable_no_wake, reopens_once,
    starts_in_background, stopped_early, told,
};
use crate::agents::{AgentDirectory, AgentError, MAIN_AGENT};

/// What main briefs the member with, for a history to hold.
const BRIEF: &str = "count the files";

/// What the member answers before it is resumed, and after.
const FIRST: &str = "first answer";
const SECOND: &str = "second answer";

/// Whether `req`'s history holds an assistant message saying `text`.
fn said(req: &ProviderRequest, text: &str) -> bool {
    (req.messages.iter()).any(|m| matches!(m, Message::Assistant(a) if a.text().contains(text)))
}

/// A member that answers [`FIRST`], and [`SECOND`] once main's message
/// reached it; what its resumed turn's history held is pushed to `seen`: its
/// brief, its first answer, and main's message.
fn answers_twice(seen: Arc<Mutex<Vec<(bool, bool, bool)>>>) -> Script {
    now(move |req, _| {
        if !told(req, MSG) {
            return say(FIRST);
        }
        let held = (told(req, BRIEF), said(req, FIRST), told(req, MSG));
        seen.lock().unwrap().push(held);
        say(SECOND)
    })
}

/// A member that answered, then gets main's message, goes on from its whole
/// history, and its new answer reaches main once, as a message.
#[tokio::test(start_paused = true)]
async fn an_answered_member_is_resumed_with_its_history_and_its_answer_reaches_main() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let main = main_reopens(&json!({"prompt": BRIEF}), &[json!({})]);
    let mut r = Rig::new(main, answers_twice(seen.clone()), reopenable(1));
    r.turn("go").await;
    let results = r.tool_results();
    assert!(
        !results[0].1 && results[0].0.contains(FIRST),
        "{}",
        results[0].0
    );
    // A normal answer says nothing of resuming (the Agent description does).
    assert_eq!(results[0].0, FIRST);
    assert!(!results[1].1, "the resume is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert!(
        finished(&answers[0]) && answers[0].contains(SECOND),
        "{answers:?}"
    );
    assert_eq!(*seen.lock().unwrap(), [(true, true, true)], "its history");
    assert!(r.hub.idle());
}

/// With the default caps, nothing set (T146: resumes are on in bare too), an
/// answered member is resumed by main's message all the same.
#[tokio::test(start_paused = true)]
async fn with_the_default_caps_an_answered_member_is_resumed() {
    assert_eq!(SubagentCaps::default().resumes, 8);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let main = main_reopens(&json!({"prompt": BRIEF}), &[json!({})]);
    let mut r = Rig::new(main, answers_twice(seen.clone()), SubagentCaps::default());
    r.turn("go").await;
    let results = r.tool_results();
    assert_eq!(results[0].0, FIRST);
    assert!(!results[1].1, "the resume is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert!(
        answers.len() == 1 && finished(&answers[0]) && answers[0].contains(SECOND),
        "{answers:?}"
    );
    assert_eq!(*seen.lock().unwrap(), [(true, true, true)], "its history");
}

/// A member whose model call failed is resumed the same way: its brief is in
/// its history, main's message is its next turn, and what it answers then
/// reaches main.
#[tokio::test(start_paused = true)]
async fn a_member_that_failed_is_resumed_with_its_history() {
    let refused = FakeReply::status(402, r#"{"error":{"message":"no credit"}}"#);
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": SECOND}}]});
    let stop = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
    let http = FakeHttp::new([refused, FakeReply::sse(chat_sse(&[chunk, stop]))]);
    let model = CompatProvider::new(CompatOptions::new("local", "k"), http.clone());
    let host = Host {
        sub_model: Some(ProviderRef::new(model)),
        ..Host::default()
    };
    let main = main_reopens(&json!({"prompt": BRIEF}), &[json!({})]);
    let mut r = Rig::with_host(main, now(|_, _| say("unused")), reopenable(1), host);
    r.turn("go").await;
    let results = r.tool_results();
    assert!(results[0].1, "its model call failed: {}", results[0].0);
    assert!(!results[1].1, "the resume is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert!(
        answers.len() == 1 && finished(&answers[0]) && answers[0].contains(SECOND),
        "{answers:?}"
    );
    let sent = http.requests();
    assert_eq!(sent.len(), 2, "one failed call, one resumed");
    let body = http.last_body().to_string();
    assert!(body.contains(BRIEF) && body.contains(MSG), "{body}");
}

/// A member main stopped is resumed too: it said nothing before the stop,
/// and goes on when told.
#[tokio::test(start_paused = true)]
async fn a_stopped_member_is_resumed() {
    let member: Script = Box::new(|req, _| {
        Box::pin(async move {
            if told(&req, MSG) {
                return say(SECOND);
            }
            std::future::pending().await
        })
    });
    let mut r = Rig::new(starts_in_background(), member, reopenable_no_wake(1));
    r.turn("go").await;
    sleep(Duration::from_secs(1)).await;
    assert!(r.hub.stop(NAME), "it ran");
    let first = answers_after(&r, 1).await;
    assert!(first.len() == 1 && stopped_early(&first[0]), "{first:?}");
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && all[1].contains(SECOND), "{all:?}");
}

/// An answered member is resumed as many times as one may be, then refused
/// saying why: its resumes count however it ended.
#[tokio::test(start_paused = true)]
async fn an_answered_member_is_resumed_as_often_as_allowed_and_no_more() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut r = Rig::new(reopens_once(), answers_twice(seen), reopenable(1));
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "the resume ran");
    let refused = r.deliver(agent(MAIN_AGENT), NAME, "once more");
    assert!(
        matches!(&refused, Err(AgentError::ResumesUsedUp { name, resumes: 1 }) if name == NAME),
        "{refused:?}"
    );
}

/// A name no agent ever had is still refused as unknown, with resuming on.
#[tokio::test(start_paused = true)]
async fn a_name_that_never_existed_is_still_unknown() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut r = Rig::new(reopens_once(), answers_twice(seen), reopenable(1));
    r.turn("go").await;
    let refused = r.deliver(agent(MAIN_AGENT), "ghost", MSG);
    assert!(
        matches!(&refused, Err(AgentError::UnknownAgent { name, .. }) if name == "ghost"),
        "{refused:?}"
    );
}
