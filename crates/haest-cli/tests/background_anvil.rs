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
/// `--anvil` names, with no broker link and with one of either access:
/// `haest attach` draws the blocks and asks none, and a broker link's turns
/// are an agent's, so a stamp it sends is never the human's answer. The
/// inventory names no kind either. The link is configured and never
/// dialed: with no `HAEST_BROKER_TOKEN` the run goes on without it.
#[test]
fn a_background_session_teaches_no_anvil_block() {
    let url = "ws://127.0.0.1:9/agents";
    let cases = [
        ("none", &[][..]),
        (
            "watch",
            &["--broker-url", url, "--broker-access", "watch"][..],
        ),
        (
            "command",
            &["--broker-url", url, "--broker-access", "command"][..],
        ),
    ];
    for (name, link) in cases {
        let home = Home::new(&format!("bg-anvil-{name}"));
        let dir = ControlDir::new(&format!("bganvil-{name}"));
        let model = FakeModel::new([Reply::Text("deployed".into())]);
        home.serve(&model);
        let args = [&["--anvil", "choice"][..], link, &["deploy"]].concat();
        let (bg, _) = Background::start(&home, &dir, &args);
        let mut peer = Peer::connect(&dir, &bg.sid);
        peer.send(json!({"type": "events", "after": 0, "follow": true}));
        let seen = peer.until(|f| ty(f) == "status" && f["state"] == "idle" && f["messages"] == 2);
        assert!(answered(&seen, "deployed"), "{name}: {seen:#?}");

        let sent = model.requests();
        assert!(!teaches_anvil(&sent[0]), "{name}");
        let id = peer.send(json!({"type": "inventory"}));
        let offered = &peer.reply(&id)["result"];
        assert!(offered["anvil"].is_null(), "{name}: {offered}");

        let out = ctl(&home, &dir, &["stop", bg.id()]);
        assert!(out.status.success(), "{name}: {}", stderr(&out));
        assert!(bg.ends(), "{name}: the background session did not end");
    }
}
