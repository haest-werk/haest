//! The calls made for asks the client holds no call for, as the client
//! is told them: their ids across opens of a session, and their session.

use std::collections::HashSet;

use crate::{
    state::{ClientCaps, Relay, subagent_session},
    testing::{Told, main_session, telling},
};

use super::*;

/// One open of the session: session/new, session/load and session/resume
/// each make a prompter, under the session's one id.
fn open() -> AcpPrompter {
    AcpPrompter {
        tell: Arc::default(),
        hub: Hub::new("acp-1"),
        relay: Relay::channel().1,
        announced: Announced::default(),
    }
}

/// The `tool_call`s in `told`: the calls made.
fn made_calls(told: &[Told]) -> Vec<&Told> {
    told.iter()
        .filter(|(_, u)| u["sessionUpdate"] == "tool_call")
        .collect()
}

/// A call made for an ask has an id no other call of its session has had:
/// session/load and session/resume open a session again under its id, and
/// the client may still hold the calls made for asks in an earlier open.
#[tokio::test]
async fn a_call_made_for_an_ask_has_an_id_no_open_of_its_session_gave() {
    let req = ApprovalRequest::new("/w/.haest/mods/fresh.js", "load it?");
    let (first, again) = (open(), open());
    let told = telling(ClientCaps::default(), async |tell| {
        for open in [&first, &first, &again] {
            drop(open.call_for(tell, &req));
        }
    })
    .await;
    let ids: Vec<String> = made_calls(&told)
        .iter()
        .map(|(_, u)| u["toolCallId"].to_string())
        .collect();
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!((ids.len(), unique.len()), (3, 3), "{ids:?}");
}

/// The call made for a subagent's ask (on a call the client does not hold)
/// is on the subagent's own session, where its calls are, for a client
/// that takes subagents, and is told how the ask ended there; for one that
/// does not, it is on the conversation's.
#[tokio::test]
async fn a_call_made_for_a_subagents_ask_is_on_the_subagents_session() {
    let mut req = ApprovalRequest::new("Bash", "run it?")
        .with_input_preview("make")
        .with_tool_use_id("call_0");
    req.subagent = Some("sub".into());
    for subagents in [true, false] {
        let caps = ClientCaps {
            subagents,
            ..ClientCaps::default()
        };
        let told = telling(caps, async |tell| drop(open().call_for(tell, &req))).await;
        let on = if subagents {
            subagent_session(&main_session(), "sub")
        } else {
            main_session()
        };
        let sessions: Vec<&str> = told.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(sessions, [&*on.0, &*on.0], "made, then ended: {told:#?}");
        assert_eq!(made_calls(&told).len(), 1, "{told:#?}");
    }
}
