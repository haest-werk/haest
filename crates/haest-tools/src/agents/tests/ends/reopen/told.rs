//! What a resumed member is told of how its last turn ended: each way of
//! ending says something of its own (T144 review F3). The wording is not
//! asserted, only that the ways differ and the message is there.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    Message,
    provider::{ProviderRef, ProviderRequest},
};
use haest_providers::{
    CompatOptions, CompatProvider,
    testing::{FakeHttp, FakeReply, chat_sse},
};
use serde_json::json;
use tokio::time::sleep;

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, now, say},
    },
    MSG, NAME, answers_after, glob, main_reopens, reopenable_no_wake, reopens_once,
    starts_in_background, told,
};
use crate::agents::{AgentDirectory, MAIN_AGENT};

/// The last user message of `req`: what the resumed turn reads last.
fn last_user(req: &ProviderRequest) -> Option<String> {
    req.messages.iter().rev().find_map(|m| match m {
        Message::User(u) => Some(u.content.clone()),
        _ => None,
    })
}

/// `inner` for a member that notes what its resumed turn read last.
fn noting(seen: &Arc<Mutex<Option<String>>>, inner: Script) -> Script {
    let seen = seen.clone();
    Box::new(move |req, n| {
        if told(&req, MSG) {
            *seen.lock().unwrap() = last_user(&req);
        }
        inner(req, n)
    })
}

/// What a member resumed after its turn ended in `how` reads last.
async fn read_after(how: &str) -> String {
    let seen = Arc::new(Mutex::new(None));
    let after_msg = |req: &ProviderRequest| told(req, MSG);
    match how {
        "answered" => {
            let member = noting(&seen, now(|_, _| say("done")));
            let mut r = Rig::new(reopens_once(), member, reopenable_no_wake(1));
            r.turn("go").await;
            answers_after(&r, 1).await;
        }
        "capped" => {
            let member = noting(
                &seen,
                now(
                    move |req, n| {
                        if after_msg(req) { say("done") } else { glob(n) }
                    },
                ),
            );
            let mut r = Rig::new(reopens_once(), member, reopenable_no_wake(1));
            r.turn("go").await;
            answers_after(&r, 1).await;
        }
        "stopped" => {
            let hangs: Script = Box::new(|req, _| {
                Box::pin(async move {
                    if told(&req, MSG) {
                        return say("back");
                    }
                    std::future::pending().await
                })
            });
            let mut r = Rig::new(
                starts_in_background(),
                noting(&seen, hangs),
                reopenable_no_wake(1),
            );
            r.turn("go").await;
            sleep(Duration::from_secs(1)).await;
            assert!(r.hub.stop(NAME));
            answers_after(&r, 1).await;
            assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
            answers_after(&r, 2).await;
        }
        _ => {
            let refused = FakeReply::status(402, r#"{"error":{"message":"no credit"}}"#);
            let chunk = json!({"choices": [{"index": 0, "delta": {"content": "back"}}]});
            let stop = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
            let http = FakeHttp::new([refused, FakeReply::sse(chat_sse(&[chunk, stop]))]);
            let model = CompatProvider::new(CompatOptions::new("local", "k"), http.clone());
            let host = Host {
                sub_model: Some(ProviderRef::new(model)),
                ..Host::default()
            };
            let main = main_reopens(&json!({}), &[json!({})]);
            let mut r =
                Rig::with_host(main, now(|_, _| say("unused")), reopenable_no_wake(1), host);
            r.turn("go").await;
            answers_after(&r, 1).await;
            let body = http.last_body();
            let last = body["messages"].as_array().and_then(|m| m.last().cloned());
            return last.map_or_else(String::new, |m| m["content"].to_string());
        }
    }
    let said = seen.lock().unwrap().clone();
    said.expect("the resumed turn ran")
}

/// A member resumed after an answer, a cap, an error or a stop reads main's
/// message, and each way its last turn ended reads differently.
#[tokio::test(start_paused = true)]
async fn each_way_a_turn_ended_is_told_to_the_resumed_member_in_its_own_words() {
    let mut told_of = Vec::new();
    for how in ["answered", "capped", "stopped", "failed"] {
        let read = read_after(how).await;
        assert!(read.contains(MSG), "{how}: {read}");
        told_of.push(read);
    }
    let distinct: HashSet<&String> = told_of.iter().collect();
    assert_eq!(distinct.len(), told_of.len(), "{told_of:?}");
}
