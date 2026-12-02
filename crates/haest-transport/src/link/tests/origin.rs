//! Whose a turn is: a host that relays a person and other agents over one
//! connection says so per turn, and never more than its grant allows.

use super::*;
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
    let noted = origins.lock().unwrap().clone();
    noted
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
