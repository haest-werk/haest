//! A member that went on from its durable run after a restart, and ended,
//! is resumable like any other when its ended turns are on disk (T144 F7).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    Message,
    fs::{Fs, MemFs},
    run::{MemoryRunStore, RunStoreRef},
};
use serde_json::json;

use super::{
    super::{
        fake::Host,
        support::{Rig, Script, agent},
    },
    agent_call, budgeted, globs_then_hangs, input, key, now, records, say, suspended_foreground,
};
use crate::agents::{AgentError, AgentRef, MAIN_AGENT, Sidechains, SubagentCaps, sidechain::Meta};

const DIR: &str = "/s/1.d/agents";

/// What an earlier process left of `scout-1` on disk: it ended after being
/// resumed `reopened` times.
async fn left_by_an_earlier_process(fs: &Arc<MemFs>, reopened: u32) {
    let meta = Meta {
        depth: 1,
        description: "scout".into(),
        subagent_type: None,
        omit_context: false,
        cwd: None,
        model_spec: "fake:main-model".into(),
        last_turn: "Your last turn ended with your answer".into(),
        reopened,
    };
    let history = [Message::user("find txt")];
    let side = Sidechains::new(fs.clone(), DIR);
    side.save("scout-1", &meta, Some(&history)).await.unwrap();
}

/// The second process: its subagents answer by `sub`, its ended ones are
/// kept in `fs`, and it has restored what the first left there.
async fn second_process(sub: Script, fs: &Arc<MemFs>, store: &MemoryRunStore) -> Rig {
    let host = Host {
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        ..Host::default()
    };
    let caps = SubagentCaps {
        resumes: 2,
        ..budgeted()
    };
    let mut r = Rig::with_host(now(|_, _| say("-")), sub, caps, host);
    let s = store.clone();
    r.adjust(move |d| d.with_run_store(s.clone()));
    assert_eq!(r.hub.restore_ended().await, 1);
    r
}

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

/// The moment its durable run takes a member over, the copy kept on disk
/// goes: a kill during that run must never restart into a stale copy beside
/// an open durable run (T144 review F16).
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_run_taking_a_member_over_deletes_its_copy_on_disk() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    suspended_foreground(&store, |r| agent_call(r, &at, None)).await;
    let fs = Arc::new(MemFs::new());
    left_by_an_earlier_process(&fs, 1).await;

    let reached = Arc::new(tokio::sync::Notify::new());
    let r = second_process(globs_then_hangs(&reached), &fs, &store).await;
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let turn = tokio_util::sync::CancellationToken::new();
    let ctx = agent_call(&r, &at, Some(records(&store, &key()))).with_cancel(turn.clone());
    let watcher = async {
        reached.notified().await;
        let left = fs.read_dir(std::path::Path::new(DIR)).await;
        let left = left.unwrap_or_default();
        turn.cancel();
        left
    };
    let (_, left) = tokio::join!(tool.execute(spawn, &ctx), watcher);
    assert!(left.is_empty(), "the copy stayed on disk: {left:?}");
}

/// A member its durable run takes over counts the resumes it had before
/// (its card's): two are allowed, one was used, so the one after is the
/// last (T144 review F17).
#[tokio::test(flavor = "multi_thread")]
async fn a_member_taken_over_by_its_durable_run_keeps_its_resume_count() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    suspended_foreground(&store, |r| agent_call(r, &at, None)).await;
    let fs = Arc::new(MemFs::new());
    left_by_an_earlier_process(&fs, 1).await;

    let sub = now(|_, _| say("found a.txt"));
    let r = second_process(sub, &fs, &store).await;
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let ctx = agent_call(&r, &at, Some(records(&store, &key())));
    let again = tool.execute(spawn, &ctx).await.unwrap();
    assert_eq!(again.content, "found a.txt");

    let said = r.deliver(agent(MAIN_AGENT), "scout-1", "go on");
    assert!(said.is_ok(), "{said:?}");
    assert!(r.hub.settled(Duration::from_secs(10)).await);
    let last = r.deliver(agent(MAIN_AGENT), "scout-1", "go on");
    assert!(
        matches!(last, Err(AgentError::ResumesUsedUp { .. })),
        "{last:?}"
    );
}
