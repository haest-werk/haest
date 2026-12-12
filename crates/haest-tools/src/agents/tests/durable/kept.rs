//! A member that went on from its durable run after a restart, and ended,
//! is resumable like any other when its ended turns are on disk (T144 F7).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    Message,
    fs::MemFs,
    run::{MemoryRunStore, RunStoreRef},
};
use serde_json::json;

use super::{
    super::{
        fake::Host,
        support::{Rig, agent},
    },
    agent_call, budgeted, input, key, now, records, say, suspended_foreground,
};
use crate::agents::{AgentRef, MAIN_AGENT, Sidechains, SubagentCaps};

/// Whether `req`'s history holds a user message with `text`.
fn told(req: &haest_core::provider::ProviderRequest, text: &str) -> bool {
    (req.messages.iter()).any(|m| matches!(m, Message::User(u) if u.content.contains(text)))
}

/// The member the first process cut off goes on from its durable run in
/// the second, answers, and is then resumed by a message on its whole
/// history: its brief and what it did before the cut.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_that_went_on_from_its_durable_run_is_resumable() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    suspended_foreground(&store, |r| agent_call(r, &at, None)).await;

    let seen: Arc<Mutex<Vec<(bool, bool)>>> = Arc::default();
    let log = seen.clone();
    let sub = now(move |req, _| {
        log.lock()
            .unwrap()
            .push((told(req, "find txt"), told(req, "go on")));
        say("found a.txt")
    });
    let fs = Arc::new(MemFs::new());
    let host = Host {
        sidechains: Some(Sidechains::new(fs, "/s/1.d/agents")),
        ..Host::default()
    };
    let caps = SubagentCaps {
        resumes: 2,
        ..budgeted()
    };
    let mut r = Rig::with_host(now(|_, _| say("-")), sub, caps, host);
    let s = store.clone();
    r.adjust(move |d| d.with_run_store(s.clone()));
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let ctx = agent_call(&r, &at, Some(records(&store, &key())));
    let again = tool.execute(spawn, &ctx).await.unwrap();
    assert_eq!(again.content, "found a.txt");

    let said = r.deliver(agent(MAIN_AGENT), "scout-1", "go on");
    assert!(said.is_ok(), "{said:?}");
    assert!(r.hub.settled(Duration::from_secs(10)).await);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.last(), Some(&(true, true)), "{seen:?}");
}
