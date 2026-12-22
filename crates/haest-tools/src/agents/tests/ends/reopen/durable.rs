//! A member whose durable run goes on later is that run's alone: it is
//! never also kept to be reopened (T144 review F1, F2).

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use haest_core::{
    AssistantPart, Message,
    fs::{Fs, MemFs},
    run::{MemoryRunStore, RunKey, RunStore},
};
use serde_json::json;
use tokio::{sync::Notify, time::sleep};

use super::super::super::fake::Host;
use super::{
    super::super::support::{Rig, Script, agent, call, say, spawns},
    MSG, NAME, reopenable, starts_in_background,
};
use crate::agents::{AgentError, MAIN_AGENT, Sidechains, sidechain::Meta};
use std::time::Duration;

const SCOUT: &str = "scout-1";

/// Globs, then hangs on its next call (notifying) until `go_on` is set;
/// then answers "found".
fn globs_then_hangs(reached: &Arc<Notify>, go_on: &Arc<AtomicBool>) -> Script {
    let (reached, go_on) = (reached.clone(), go_on.clone());
    Box::new(move |_, n| {
        let (reached, go_on) = (reached.clone(), go_on.clone());
        Box::pin(async move {
            if go_on.load(Ordering::SeqCst) {
                return say("found");
            }
            if n == 0 {
                return vec![call("g1", "Glob", json!({"pattern": "*.txt"}))];
            }
            reached.notify_one();
            std::future::pending::<Vec<AssistantPart>>().await
        })
    })
}

/// A durable foreground member suspended with its starter's turn goes on
/// later from its own run: it must not also be kept for a reopen (two
/// owners of one member).
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_member_suspended_with_its_caller_is_not_kept() {
    let store = MemoryRunStore::new();
    let reached = Arc::new(Notify::new());
    let go_on = Arc::new(AtomicBool::new(false));
    let main = spawns(
        json!({"description": "scout", "prompt": "find txt"}),
        "thanks",
    );
    let mut r = Rig::new(main, globs_then_hangs(&reached, &go_on), reopenable(2));
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let control = r.main.control();
    let stopper = async {
        reached.notified().await;
        control.suspend();
    };
    let turn = RunKey::new("s1/1");
    let (end, ()) = tokio::join!(r.main.run_durable(&turn, "go", &mut r.events), stopper);
    assert!(end.is_ok());
    let child = store.load(&turn.child(SCOUT)).await.unwrap().unwrap();
    assert!(
        child.end.is_none(),
        "suspended, not ended: it goes on later"
    );
    let said = r.deliver(agent(MAIN_AGENT), SCOUT, MSG);
    assert!(
        matches!(&said, Err(AgentError::Finished { .. })),
        "a member whose durable run goes on later was reopened: {said:?}"
    );
}

/// A durable background member the hub suspends (its host closes while the
/// turn is not over) is not kept either: it goes on from its run.
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_background_member_suspended_by_the_hub_is_not_kept() {
    let store = MemoryRunStore::new();
    let reached = Arc::new(Notify::new());
    let go_on = Arc::new(AtomicBool::new(false));
    let mut r = Rig::new(
        starts_in_background(),
        globs_then_hangs(&reached, &go_on),
        reopenable(2),
    );
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    r.main
        .run_durable(&turn, "go", &mut r.events)
        .await
        .unwrap();
    reached.notified().await;
    assert_eq!(r.hub.suspend_all().suspended, 1);
    assert!(r.hub.settled(Duration::from_secs(10)).await);
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(&said, Err(AgentError::Finished { .. })),
        "a suspended member was kept: {said:?}"
    );
    sleep(Duration::from_millis(50)).await;
    assert!(
        r.for_main().is_empty(),
        "a suspended member hands nothing back"
    );
}

/// A durable member suspended with the hub leaves no copy of any earlier
/// member of its name on disk: its durable run is its one owner, and a
/// restart must never offer a stale one beside it (T144 review F16).
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_member_suspended_by_the_hub_leaves_no_copy_on_disk() {
    let fs = Arc::new(MemFs::new());
    let side = Sidechains::new(fs.clone(), "/s/1.d/agents");
    // What an earlier process left under this name, never restored here.
    let stale = Meta {
        depth: 1,
        description: NAME.into(),
        subagent_type: None,
        omit_context: false,
        cwd: None,
        model_spec: "fake:m".into(),
        last_turn: String::new(),
        reopened: 0,
    };
    let history = [Message::user("stale")];
    side.save(NAME, &stale, Some(&history)).await.unwrap();

    let store = MemoryRunStore::new();
    let reached = Arc::new(Notify::new());
    let go_on = Arc::new(AtomicBool::new(false));
    let host = Host {
        sidechains: Some(side),
        ..Host::default()
    };
    let mut r = Rig::with_host(
        starts_in_background(),
        globs_then_hangs(&reached, &go_on),
        reopenable(2),
        host,
    );
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    r.main
        .run_durable(&turn, "go", &mut r.events)
        .await
        .unwrap();
    reached.notified().await;
    assert_eq!(r.hub.suspend_all().suspended, 1);
    assert!(r.hub.settled(Duration::from_secs(10)).await);
    let left = fs.read_dir(std::path::Path::new("/s/1.d/agents")).await;
    assert!(
        left.unwrap_or_default().is_empty(),
        "a copy was left on disk"
    );
}
