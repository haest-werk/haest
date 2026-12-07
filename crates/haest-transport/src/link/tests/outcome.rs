//! A turn's reply says how the turn ended as the stream's `turn_end` does,
//! for a peer that reads only the reply (`haest ctl send`).

use haest_core::{
    Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    caps::TurnCaps,
    remedy::Limit,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_session::start;
use serde_json::json;

use super::{Peer, position, turn, ty};
use crate::testing::{answers, hub, session};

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
