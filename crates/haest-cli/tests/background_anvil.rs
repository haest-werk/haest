//! ANVIL in a background session (`haest --bg`): nothing there answers a
//! block, so the model is taught none.

#![cfg(feature = "daemon")]

mod support;

use serde_json::json;
use support::{
    ControlDir, FakeModel, Home, Reply,
    background::{Background, Peer, answered},
    ctl, stderr, teaches_anvil, ty,
};

/// A background session teaches the model no ANVIL block, whatever
/// `--anvil` names, even with a broker link that may command it: `haest
/// attach` draws the blocks and asks none, and a broker link's turns are an
/// agent's, so a stamp it sends is never the human's answer. The inventory
/// names no kind either. The link is configured and never dialed: with no
/// `HAEST_BROKER_TOKEN` the run goes on without it.
#[test]
fn a_background_session_teaches_no_anvil_block() {
    let home = Home::new("bg-anvil");
    let dir = ControlDir::new("bganvil");
    let model = FakeModel::new([Reply::Text("deployed".into())]);
    home.serve(&model);
    let link = ["--broker-url", "ws://127.0.0.1:9/agents"];
    let access = ["--broker-access", "command"];
    let args = [&["--anvil", "choice"][..], &link, &access, &["deploy"]].concat();
    let (bg, _) = Background::start(&home, &dir, &args);
    let mut peer = Peer::connect(&dir, &bg.sid);
    peer.send(json!({"type": "events", "after": 0, "follow": true}));
    let seen = peer.until(|f| ty(f) == "status" && f["state"] == "idle" && f["messages"] == 2);
    assert!(answered(&seen, "deployed"), "{seen:#?}");

    let sent = model.requests();
    assert!(!teaches_anvil(&sent[0]));
    let id = peer.send(json!({"type": "inventory"}));
    let offered = &peer.reply(&id)["result"];
    assert!(offered["anvil"].is_null(), "{offered}");

    let out = ctl(&home, &dir, &["stop", bg.id()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(bg.ends(), "the background session did not end");
}
