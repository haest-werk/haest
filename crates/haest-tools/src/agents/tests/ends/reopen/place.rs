//! T198: a member that asks for a place of its own (`isolation`) works
//! there, and so do the agents it starts; a resume and a restart bring it
//! back to it; what it left there is told below its answer.

use std::sync::{Arc, Mutex};

use haest_core::{AssistantPart, fs::MemFs, provider::ProviderRequest};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Host, Rig, now, say},
    },
    NAME, answers,
    disk::{DIR, resume},
    has_call, reopenable,
};
use crate::agents::{
    AgentDirectory, AgentError, AgentRef, AgentToolOptions, Isolation, Sidechains, SpawnInput,
    SpawnOutcome, SubagentCaps, agent_tools,
    tests::{script::call, support::Script},
};

const PLACE: &str = "/own/place";

/// A conversation whose host gives a member that asks for it `place`, and
/// keeps its ended members on `fs`.
fn rig(fs: &Arc<MemFs>, place: Option<&'static str>, sub: Script) -> (Rig, Arc<Lifecycle>) {
    let lifecycle = Arc::new(Lifecycle {
        place,
        ..Lifecycle::default()
    });
    let host = Host {
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        lifecycle: Some(lifecycle.clone()),
        ..Host::default()
    };
    let caps = SubagentCaps {
        max_concurrent: 4,
        max_depth: 2,
        ..reopenable(2)
    };
    (
        Rig::with_host(now(|_, _| say("ok")), sub, caps, host),
        lifecycle,
    )
}

async fn start(r: &Rig) -> Result<SpawnOutcome, AgentError> {
    let input = (SpawnInput::new("p").with_description(NAME))
        .with_name(NAME)
        .with_isolation(Isolation::Worktree);
    (r.hub)
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await
}

/// Where each start said its member would work.
fn places(lifecycle: &Lifecycle) -> Vec<Option<String>> {
    let starts = lifecycle.starts().into_iter();
    starts
        .map(|start| start.cwd.map(|cwd| cwd.display().to_string()))
        .collect()
}

fn is_told_its_place(r: &Rig) -> Vec<bool> {
    let systems = r.parent.provider.sub_systems.lock().unwrap().clone();
    let said = format!("Your working directory is {PLACE}, not the one named above");
    systems.iter().map(|s| s.contains(&said)).collect()
}

#[tokio::test(start_paused = true)]
async fn a_member_comes_back_to_its_place_after_a_resume_and_a_restart() {
    let fs = Arc::new(MemFs::new());
    let (first, lifecycle) = rig(&fs, Some(PLACE), answers());
    start(&first).await.unwrap();
    resume(&first, NAME).await;
    let place = Some(PLACE.to_owned());
    assert_eq!(places(&lifecycle), [None, place.clone()]);
    assert_eq!(is_told_its_place(&first), [true, true]);
    drop(first);

    let (again, lifecycle) = rig(&fs, Some(PLACE), answers());
    assert_eq!(again.hub.restore_ended().await, 1);
    resume(&again, NAME).await;
    assert_eq!(places(&lifecycle), [place]);
    assert_eq!(is_told_its_place(&again), [true]);
}

#[tokio::test(start_paused = true)]
async fn what_it_left_there_is_told_below_its_answer() {
    let (r, lifecycle) = rig(&Arc::default(), Some(PLACE), answers());
    let out = start(&r).await.unwrap();
    assert!(
        out.text.ends_with("\n\n[work left in /own/place]"),
        "{}",
        out.text
    );
    assert_eq!(out.left.as_deref(), Some(PLACE.as_ref()));
    assert_eq!(
        lifecycle.ends()[0].answer,
        out.text,
        "the host hears it too"
    );
}

/// The agents it starts would else change the files it was kept from.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_it_starts_works_in_its_place() {
    let cwds: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = cwds.clone();
    let sub = now(move |req: &ProviderRequest, _| -> Vec<AssistantPart> {
        if !req.system.contains(&format!("agent \"{NAME}\"")) {
            let there = req.system.contains(PLACE);
            seen.lock().unwrap().push(there);
            return say("helped");
        }
        if has_call(req, "c1") {
            return say("done");
        }
        let help = json!({"description": "help", "prompt": "help"});
        vec![call("c1", "Agent", help)]
    });
    let (r, lifecycle) = rig(&Arc::default(), Some(PLACE), sub);
    start(&r).await.unwrap();
    assert_eq!(places(&lifecycle), [None, Some(PLACE.to_owned())]);
    assert_eq!(*cwds.lock().unwrap(), [true]);
}

/// Never in its starter's files instead, without a word.
#[tokio::test(start_paused = true)]
async fn a_host_with_no_place_for_it_refuses_it() {
    let (r, lifecycle) = rig(&Arc::default(), None, answers());
    let why = start(&r).await.unwrap_err().to_string();
    assert!(why.contains("`isolation`"), "{why}");
    assert_eq!(lifecycle.ends().len(), 1, "the run it had is over");
    assert!(is_told_its_place(&r).is_empty(), "it never ran");
}

#[tokio::test]
async fn the_tool_takes_isolation_only_where_it_is_offered() {
    let (r, lifecycle) = rig(&Arc::default(), Some(PLACE), answers());
    let tool = |on: bool| {
        let opts = AgentToolOptions::default().with_isolation(on);
        agent_tools(r.hub.clone(), AgentRef::main(), opts)[0].clone()
    };
    let ask = |word: &str| {
        let asked = json!({"description": "a", "prompt": "p", "isolation": word});
        crate::testkit::input(asked)
    };
    let ctx = crate::testkit::shut_ctx();
    let (on, off) = (tool(true), tool(false));
    let param = |t: &haest_core::ToolRef| t.parameters()["properties"]["isolation"].clone();
    assert_eq!(param(&on)["enum"], json!(["worktree"]));
    assert!(param(&off).is_null());

    // Sharing the caller's files instead would be a surprise.
    assert!(off.execute(ask("worktree"), &ctx).await.is_err());
    assert!(on.execute(ask("remote"), &ctx).await.is_err());
    assert!(lifecycle.starts().is_empty());
    on.execute(ask("worktree"), &ctx).await.unwrap();
    let asked = lifecycle.starts()[0].input.isolation;
    assert_eq!(asked, Some(Isolation::Worktree));
}
