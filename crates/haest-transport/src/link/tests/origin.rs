//! What a host that relays a person and other agents asks: whose a turn is
//! (never more than its grant allows), its controls of the conversation's
//! background work and its compaction, and what the conversation offers.

use super::*;
use haest_session::Control;

use crate::testing::Hooked;

fn turn_of(id: &str, text: &str, origin: &str) -> Value {
    json!({"v": 1, "id": id, "type": "turn", "text": text, "origin": origin})
}

/// The turns `lines` sends over a connection with `grant`, as the session
/// got them.
async fn origins_of(grant: Grant, lines: &[Value]) -> Vec<Origin> {
    let model = answers(&vec!["ok"; lines.len()]);
    let (s, _) = session(&model, hub());
    let (backend, origins) = Hooked::noting_origins(s.clone());
    let mut peer = Peer::attach(backend, grant, Start::default());
    for line in lines {
        let id = line["id"].as_str().unwrap().to_string();
        peer.send(line.clone()).await;
        let reply = peer.reply(&id).await.pop().unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
    }
    s.close().await;
    origins.lock().unwrap().clone()
}

#[tokio::test]
async fn a_person_s_connection_relays_an_agent_s_turn_as_an_agent_s() {
    let lines = [
        turn("t1", "from the person"),
        turn_of("t2", "from another agent", "agent"),
        turn_of("t3", "from the person again", "human"),
    ];
    let origins = origins_of(Grant::command(Origin::Human), &lines).await;
    assert_eq!(origins, [Origin::Human, Origin::Agent, Origin::Human]);
}

/// An agent's connection that says a turn is a person's is still an
/// agent's: saying so never gets a peer past the gate.
#[tokio::test]
async fn an_agent_s_connection_never_sends_a_person_s_turn() {
    let lines = [
        turn("t1", "plain"),
        turn_of("t2", "claims a person", "human"),
    ];
    let origins = origins_of(Grant::command(Origin::Agent), &lines).await;
    assert_eq!(origins, [Origin::Agent, Origin::Agent]);
}

/// The background work's verbs reach the session as its controls, the
/// subagent's name, the person's text and the job's id with them.
#[tokio::test]
async fn the_background_work_s_verbs_reach_the_session() {
    let (s, _) = session(&answers(&[]), hub());
    let (backend, controls) = Hooked::noting_controls(s.clone());
    let mut peer = Peer::attach(backend, Grant::command(Origin::Human), Start::default());
    let lines = [
        json!({"v": 1, "id": "a", "type": "control", "verb": "stop_agent", "name": "helper"}),
        json!({"v": 1, "id": "b", "type": "control", "verb": "message_agent",
               "name": "helper", "text": "hi", "from": "Ana"}),
        json!({"v": 1, "id": "c", "type": "control", "verb": "stop_job", "job": "b1"}),
    ];
    for line in lines {
        let id = line["id"].as_str().unwrap().to_string();
        peer.send(line).await;
        let _ = peer.reply(&id).await;
    }
    s.close().await;
    let asked = controls.lock().unwrap().clone();
    let message = Control::MessageAgent {
        name: "helper".into(),
        text: "hi".into(),
        from: Some("Ana".into()),
        origin: Origin::Human,
    };
    let want = [
        Control::StopAgent("helper".into()),
        message,
        Control::StopJob("b1".into()),
    ];
    assert_eq!(asked, want);
}

/// Where it compacts and whether it compacts idle reach the session as its
/// controls.
#[tokio::test]
async fn the_compaction_verbs_reach_the_session() {
    let (s, _) = session(&answers(&[]), hub());
    let (backend, controls) = Hooked::noting_controls(s.clone());
    let mut peer = Peer::attach(backend, Grant::command(Origin::Human), Start::default());
    let lines = [
        json!({"v": 1, "id": "a", "type": "control", "verb": "set_compact_at", "percent": 70}),
        json!({"v": 1, "id": "b", "type": "control", "verb": "set_idle_compact", "on": false}),
    ];
    for line in lines {
        let id = line["id"].as_str().unwrap().to_string();
        peer.send(line).await;
        let _ = peer.reply(&id).await;
    }
    s.close().await;
    let asked = controls.lock().unwrap().clone();
    let want = [
        Control::SetCompactPercent(70),
        Control::SetIdleCompact(Some(false)),
    ];
    assert_eq!(asked, want);
}

/// `inventory` is answered with what the session offers, on a connection
/// that may only watch too: it changes nothing.
#[tokio::test]
async fn the_inventory_request_is_answered_with_the_session_s_inventory() {
    let (s, _) = session(&answers(&[]), hub());
    let mut peer = Peer::attach(s.clone(), Grant::watch(Origin::Human), Start::default());
    peer.send(json!({"v": 1, "id": "i", "type": "inventory"}))
        .await;
    let reply = peer.reply("i").await.pop().unwrap();
    s.close().await;
    assert_eq!(reply["ok"], true, "{reply}");
    let offered: haest_wire::Inventory = serde_json::from_value(reply["result"].clone()).unwrap();
    assert_eq!(
        offered,
        haest_wire::Inventory::default(),
        "a bare agent offers nothing"
    );
}

/// `commands` is answered with the session's commands and skills, on a
/// connection that may only watch too: it changes nothing.
#[tokio::test]
async fn the_commands_request_is_answered_with_the_session_s_commands() {
    let (s, _) = session(&answers(&[]), hub());
    let mut peer = Peer::attach(s.clone(), Grant::watch(Origin::Human), Start::default());
    peer.send(json!({"v": 1, "id": "c", "type": "commands"}))
        .await;
    let reply = peer.reply("c").await.pop().unwrap();
    s.close().await;
    assert_eq!(reply["ok"], true, "{reply}");
    let offered: haest_wire::Commands = serde_json::from_value(reply["result"].clone()).unwrap();
    assert_eq!(
        offered,
        haest_wire::Commands::default(),
        "a bare agent answers none"
    );
}

/// A message to a subagent is whose its connection's turns are, never more:
/// a person's connection relays an agent's as an agent's, and an agent's
/// connection that says it is a person's is still an agent's.
#[tokio::test]
async fn a_message_to_a_subagent_is_never_more_than_its_grant() {
    let message_of = |origin: &str| {
        json!({"v": 1, "id": origin, "type": "control", "verb": "message_agent",
               "name": "helper", "text": "hi", "origin": origin})
    };
    let mut seen = Vec::new();
    for grant in [Origin::Human, Origin::Agent] {
        let (s, _) = session(&answers(&[]), hub());
        let (backend, controls) = Hooked::noting_controls(s.clone());
        let mut peer = Peer::attach(backend, Grant::command(grant), Start::default());
        for line in [message_of("agent"), message_of("human")] {
            let id = line["id"].as_str().unwrap().to_string();
            peer.send(line).await;
            let _ = peer.reply(&id).await;
        }
        s.close().await;
        let asked = controls.lock().unwrap().clone();
        seen.extend(asked.into_iter().map(|c| match c {
            Control::MessageAgent { origin, .. } => origin,
            other => panic!("{other:?}"),
        }));
    }
    let want = [Origin::Agent, Origin::Human, Origin::Agent, Origin::Agent];
    assert_eq!(seen, want);
}
