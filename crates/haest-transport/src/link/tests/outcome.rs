//! A turn's reply says how the turn ended as the stream's `turn_end` does,
//! for a peer that reads only the reply (`haest ctl send`), and that the
//! person's stop gave its input back unread.

use haest_core::{
    Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    caps::TurnCaps,
    remedy::Limit,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_session::start;
use haest_wire::UNREAD;
use serde_json::json;

use super::{Peer, control, position, turn, ty};
use crate::testing::{answers, hub, session};

/// A person's turn that waits behind a clear for the running turn's end,
/// then their stop: its reply is refused with code `unread`, for the
/// sender to put its own copy back, and no model call reads it. Without
/// the stop it runs.
#[tokio::test]
async fn a_turn_the_persons_stop_gave_back_is_refused_unread() {
    for stop in [true, false] {
        let model = ScriptedProvider::new([
            tool_answer(&[("c1", "Wait", json!({}))]),
            text_answer("first done"),
            text_answer("after done"),
        ]);
        let (s, go) = session(&model, hub());
        let mut peer = Peer::parent(s);
        peer.send(turn("t1", "wait")).await;
        peer.until(|f| ty(f) == "assistant").await;
        peer.send(control("c", "clear")).await;
        peer.send(turn("t2", "after the clear")).await;
        if stop {
            peer.send(control("i", "interrupt")).await;
        } else {
            go.notify_one();
        }
        let reply = peer.reply("t2").await.pop().unwrap();
        if stop {
            assert_eq!(
                (&reply["ok"], &reply["code"]),
                (&json!(false), &json!(UNREAD)),
                "{reply}"
            );
            assert_eq!(model.requests().len(), 1, "no model call after the stop");
        } else {
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["result"]["stopReason"], "end_turn", "{reply}");
        }
    }
}

/// A turn a cap stopped ends `max_tokens`, as one the model's own output
/// limit cut does: its reply carries the cap as `limit`, in the shape and
/// with the value of its `turn_end`'s.
#[tokio::test]
async fn a_turns_reply_carries_the_cap_that_stopped_it_as_its_turn_end_does() {
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "Anything", json!({}))]),
        text_answer("never"),
    ]);
    let caps = TurnCaps {
        max_turn_steps: 1,
        ..TurnCaps::default()
    };
    let shared = SharedDeps::new(model.resolver(), "/", ShutWorkspace).with_turn_caps(caps);
    let agent = Agent::new(
        AgentDeps::new(shared, Tools::new(), ""),
        AgentOptions::new("scripted:m"),
    );
    let mut peer = Peer::parent(start(agent, hub()));

    peer.send(turn("t1", "go")).await;
    let frames = peer.reply("t1").await;
    let ended = &frames[position(&frames, |f| ty(f) == "turn_end")];
    assert_eq!(ended["limit"], json!(Limit::TurnSteps(1)), "{ended}");
    let result = &frames.last().unwrap()["result"];
    assert_eq!(result["stopReason"], ended["stopReason"], "{result}");
    assert_eq!(result["limit"], ended["limit"], "{result}");
}

/// A turn no cap stopped: its reply has no `limit`, as its `turn_end` has
/// none.
#[tokio::test]
async fn a_turns_reply_leaves_out_the_limit_when_no_cap_stopped_it() {
    let (s, _) = session(&answers(&["done"]), hub());
    let mut peer = Peer::parent(s);

    peer.send(turn("t1", "go")).await;
    let frames = peer.reply("t1").await;
    let ended = &frames[position(&frames, |f| ty(f) == "turn_end")];
    let result = &frames.last().unwrap()["result"];
    assert_eq!(result["stopReason"], "end_turn", "{result}");
    for (what, frame) in [("turn_end", ended), ("reply", result)] {
        let keys = frame.as_object().expect("an object");
        assert!(!keys.contains_key("limit"), "{what}: {frame}");
    }
}
