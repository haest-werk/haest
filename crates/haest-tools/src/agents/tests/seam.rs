//! The member hooks: a parent's start runs before the member's first model
//! call and may refuse it; its run names the member's model, caps and deps;
//! the run's end follows every way a member can end, with its answer and spend.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    caps,
    lifecycle::{Lifecycle, Step},
    no_resumes,
    support::{CALL_USD, Rig, answer_of, answered, call, now, say, spawns},
};
use crate::agents::{
    AgentDirectory, AgentError, AgentRef, Ending, MemberCaps, SpawnInput, SubagentCaps,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A subagent model that never answers: it waits to be cancelled.
fn hangs() -> super::support::Script {
    Box::new(|_, _| Box::pin(std::future::pending()))
}

#[tokio::test(flavor = "multi_thread")]
async fn start_runs_before_the_members_first_model_call_and_end_after_it_with_its_answer_and_spend()
{
    let l = Arc::new(Lifecycle::default());
    let mut r = Rig::with_lifecycle(
        spawns(
            json!({"description": "find it", "prompt": "look"}),
            "thanks",
        ),
        now(|_, _| say("found it")),
        caps(),
        l.clone(),
    );
    r.turn("go").await;
    let steps = l.steps();
    assert_eq!(steps.len(), 2, "{steps:?}");
    let Step::Start {
        start,
        calls_before,
    } = &steps[0]
    else {
        panic!("{steps:?}")
    };
    assert_eq!(*calls_before, 0, "started before its first model call");
    assert_eq!(
        (start.model_spec.as_str(), start.input.prompt.as_str()),
        ("fake:main-model", "look")
    );
    assert_eq!(start.caps, MemberCaps::from(caps()));
    let Step::End {
        name,
        end,
        calls_before,
    } = &steps[1]
    else {
        panic!("{steps:?}")
    };
    assert_eq!(name, &start.name);
    assert_eq!(*calls_before, 1, "ended after its model call");
    assert_eq!(end.ending, Ending::Answered);
    assert_eq!(end.answer, "found it");
    assert_eq!(end.spend.model_calls, 1);
    assert!(close(end.spend.usd(), CALL_USD));
    // The answer the end heard is the one the caller got.
    assert_eq!(r.tool_results()[0], (end.answer.clone(), false));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_start_refuses_the_spawn_as_the_parents_typed_error_runs_nothing_and_frees_the_name()
 {
    let l = Arc::new(Lifecycle {
        refuse: Some("deploy"),
        ..Lifecycle::default()
    });
    let mut r = Rig::with_lifecycle(
        spawns(
            json!({"description": "deploy it", "name": "d", "prompt": "p"}),
            "ok",
        ),
        now(|_, _| say("deployed")),
        caps(),
        l.clone(),
    );
    r.turn("go").await;
    let refusal = AgentError::Refused("no deploy here".into());
    // The model reads the parent's refusal as the Agent call's input error.
    assert_eq!(r.tool_results()[0], (refusal.to_string(), true));
    // A host calling the hub gets the parent's own error back.
    let ask = |description: &str| SpawnInput {
        description: description.into(),
        prompt: "p".into(),
        name: Some("d".into()),
        ..Default::default()
    };
    let main = AgentRef::main();
    let cancel = CancellationToken::new();
    let again = r.hub.spawn(&main, ask("deploy now"), &cancel);
    assert_eq!(again.await, Err(refusal));
    assert!(r.provider_sub_tools().is_empty(), "nothing ran");
    assert!(r.hub.running().is_empty());
    assert!(
        l.ends().is_empty(),
        "no end for a member that never started"
    );
    // The name never ran, so it is free again.
    let out = r.hub.spawn(&main, ask("look"), &cancel);
    assert_eq!(out.await.unwrap().text, "deployed");
    let names: Vec<String> = (l.steps().into_iter())
        .filter_map(|s| match s {
            Step::Start { start, .. } => Some(start.name),
            Step::End { .. } => None,
        })
        .collect();
    assert_eq!(names, ["d", "d", "d"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_agent_reaches_the_end_and_a_background_answer_goes_back_only_after_it() {
    let l = Arc::new(Lifecycle::default());
    let mut r = Rig::with_lifecycle(
        spawns(
            json!({"description": "slow", "name": "slow", "prompt": "p", "run_in_background": true}),
            "ok",
        ),
        hangs(),
        no_resumes(),
        l.clone(),
    );
    r.turn("go").await;
    assert!(r.hub.stop("slow"));
    let finished = |t: &String| answered(t, "slow", "killed");
    r.settle(|r| r.texts().iter().any(finished)).await;
    let answer = r.texts().into_iter().find(finished).unwrap();
    let ends = l.ends();
    assert_eq!(
        ends.len(),
        1,
        "the end ran before the answer was handed back"
    );
    assert_eq!(ends[0].ending, Ending::Stopped);
    let result = answer_of(&answer, "slow", "killed").and_then(|n| n.result);
    assert_eq!(result.as_deref(), Some(ends[0].answer.as_str()), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_stopped_while_its_run_starts_never_runs_and_its_end_says_stopped() {
    let wait = Arc::new(tokio::sync::Notify::new());
    let l = Arc::new(Lifecycle {
        wait: Some(wait.clone()),
        ..Lifecycle::default()
    });
    let r = Rig::with_lifecycle(
        now(|_, _| say("x")),
        now(|_, _| say("ran")),
        caps(),
        l.clone(),
    );
    let hub = r.hub.clone();
    let input = SpawnInput {
        description: "late".into(),
        prompt: "p".into(),
        name: Some("late".into()),
        background: true,
        ..Default::default()
    };
    let spawn = tokio::spawn(async move {
        hub.spawn(&AgentRef::main(), input, &CancellationToken::new())
            .await
    });
    let until = Instant::now() + Duration::from_secs(5);
    while l.steps().is_empty() && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Starting counts as running: StopAgent reaches it.
    assert_eq!(r.hub.running(), ["late"]);
    assert!(r.hub.stop("late"));
    wait.notify_one();
    spawn.await.unwrap().unwrap();
    while !r.hub.idle() && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(r.provider_sub_tools().is_empty(), "no model call");
    let ends = l.ends();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].ending, Ending::Stopped);
    assert_eq!(ends[0].spend.model_calls, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_caller_reaches_its_foreground_members_end() {
    let l = Arc::new(Lifecycle::default());
    let r = Rig::with_lifecycle(now(|_, _| say("x")), hangs(), no_resumes(), l.clone());
    let cancel = CancellationToken::new();
    let (hub, caller) = (r.hub.clone(), cancel.clone());
    let input = SpawnInput {
        description: "wait".into(),
        prompt: "p".into(),
        ..Default::default()
    };
    let spawn = tokio::spawn(async move { hub.spawn(&AgentRef::main(), input, &caller).await });
    let end = Instant::now() + Duration::from_secs(5);
    while r.provider_sub_tools().is_empty() && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    cancel.cancel();
    let out = spawn.await.unwrap().unwrap();
    let ends = l.ends();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].ending, Ending::CallerCancelled);
    assert_eq!(ends[0].answer, out.text);
}

/// One subagent at a time: a seat never given back refuses every later spawn.
fn one_at_a_time() -> SubagentCaps {
    SubagentCaps {
        max_concurrent: 1,
        ..caps()
    }
}

/// A foreground call named (and described as) `name`.
fn named(name: &str) -> SpawnInput {
    SpawnInput {
        description: name.into(),
        prompt: "p".into(),
        name: Some(name.into()),
        ..Default::default()
    }
}

/// Wait (5 s at most) until `done` holds.
async fn until(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spawn_dropped_while_its_run_starts_gives_its_seat_and_its_name_back() {
    let wait = Arc::new(tokio::sync::Notify::new());
    let l = Arc::new(Lifecycle {
        wait: Some(wait.clone()),
        ..Lifecycle::default()
    });
    let r = Rig::with_lifecycle(
        now(|_, _| say("x")),
        now(|_, _| say("ran")),
        one_at_a_time(),
        l.clone(),
    );
    let (main, cancel) = (AgentRef::main(), CancellationToken::new());
    // A host's timeout around the spawn gives up while the run starts.
    let first = r.hub.spawn(&main, named("d"), &cancel);
    let first = tokio::time::timeout(Duration::from_millis(50), first).await;
    assert!(first.is_err(), "the run never started");
    assert_eq!(r.hub.running(), Vec::<String>::new());
    assert!(r.hub.idle());
    // The seat and the name are free again: the next start goes through.
    wait.notify_one();
    let out = r.hub.spawn(&main, named("d"), &cancel).await.unwrap();
    assert_eq!(out.text, "ran");
    let names: Vec<String> = (l.steps().into_iter())
        .filter_map(|s| match s {
            Step::Start { start, .. } => Some(start.name),
            Step::End { .. } => None,
        })
        .collect();
    assert_eq!(names, ["d", "d"]);
}

/// A host start that panics, or a run whose callbacks panic while the
/// member's agent is built, fails the Agent call and gives the seat and the
/// name back; a run the host started hears its end, as crashed.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_or_build_that_panics_fails_the_agent_call_and_gives_its_seat_and_its_name_back() {
    for built in [false, true] {
        let l = Arc::new(Lifecycle {
            panic: (!built).then_some("boom"),
            panic_build: built.then_some("boom"),
            ..Lifecycle::default()
        });
        let mut r = Rig::with_lifecycle(
            spawns(
                json!({"description": "boom", "name": "b", "prompt": "p"}),
                "ok",
            ),
            now(|_, _| say("ran")),
            one_at_a_time(),
            l.clone(),
        );
        // The loop catches the host's panic as a failed Agent call.
        r.turn("go").await;
        let (text, is_error) = r.tool_results()[0].clone();
        assert!(is_error && text.contains("a host bug"), "{text}");
        assert_eq!(r.hub.running(), Vec::<String>::new());
        let ends = l.ends();
        let crashed = matches!(&ends[..], [e] if matches!(e.ending, Ending::Crashed(_)));
        assert!(if built { crashed } else { ends.is_empty() }, "{ends:?}");
        let (main, cancel) = (AgentRef::main(), CancellationToken::new());
        let out = r.hub.spawn(&main, named("b"), &cancel).await.unwrap();
        assert_eq!(out.text, "ran");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreground_spawn_dropped_while_its_member_runs_stops_it_as_a_cancelled_caller_does() {
    let l = Arc::new(Lifecycle::default());
    let r = Rig::with_lifecycle(now(|_, _| say("x")), hangs(), one_at_a_time(), l.clone());
    let hub = r.hub.clone();
    let spawn = tokio::spawn(async move {
        let cancel = CancellationToken::new();
        hub.spawn(&AgentRef::main(), named("f"), &cancel).await
    });
    until(|| !r.provider_sub_tools().is_empty()).await;
    // The host drops the spawn (its timeout, a select!) while the member
    // waits on its model.
    spawn.abort();
    assert!(spawn.await.unwrap_err().is_cancelled());
    // The member stops as a cancelled caller's does: its run's end is heard,
    // and its seat comes back.
    until(|| r.hub.running().is_empty() && !l.ends().is_empty()).await;
    assert_eq!(r.hub.running(), Vec::<String>::new());
    let ends = l.ends();
    assert_eq!(ends.len(), 1, "its run's end was heard");
    assert_eq!(ends[0].ending, Ending::CallerCancelled);
    assert!(r.hub.settled(Duration::from_secs(5)).await);
    // One at a time, and the next one starts.
    let next = SpawnInput {
        background: true,
        ..named("g")
    };
    let (main, cancel) = (AgentRef::main(), CancellationToken::new());
    let out = r.hub.spawn(&main, next, &cancel).await.unwrap();
    assert!(out.text.starts_with("Started agent \"g\""), "{}", out.text);
    assert!(r.hub.stop("g"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_run_a_start_returns_names_the_members_model_caps_and_deps() {
    let l = Arc::new(Lifecycle {
        model_spec: Some("fake:node-model".into()),
        caps: Some(MemberCaps::new(1.0, 1, Duration::from_secs(60))),
        own_deps: true,
        ..Lifecycle::default()
    });
    let mut r = Rig::with_lifecycle(
        spawns(json!({"description": "loop", "prompt": "p"}), "ok"),
        now(|_, n| {
            vec![call(
                &format!("l{n}"),
                "Glob",
                json!({"pattern": format!("*.{n}")}),
            )]
        }),
        SubagentCaps {
            steps: 50,
            ..caps()
        },
        l.clone(),
    );
    r.turn("go").await;
    // Its model: the run's, not the call's or main's.
    let system = r.parent.provider.sub_systems.lock().unwrap()[0].clone();
    assert!(system.contains("- Model: fake:node-model"), "{system}");
    // Its caps: one model call, then the run's step cap stopped it.
    assert_eq!(r.provider_sub_tools().len(), 1);
    assert!(matches!(l.ends()[0].ending, Ending::Capped { .. }));
    // Its deps: their hooks kept its messages, their ledger took its spend.
    assert!(!l.kept.messages.lock().unwrap().is_empty());
    let own = l.kept.ledger.lock().unwrap().clone().unwrap();
    assert!(close(own.usd(), CALL_USD));
    // Main's two calls on the conversation's ledger, the member's on its own.
    assert!(close(r.parent.ledger.usd(), 2.0 * CALL_USD));
}

/// A host's `on_subagent` that panics on a loop event panics inside the
/// member's turn, which ends it as crashed: its run's end is still heard.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_whose_parent_panics_on_a_loop_event_still_ends_its_run() {
    let l = Arc::new(Lifecycle::default());
    let host = super::fake::Host {
        lifecycle: Some(l.clone()),
        panic_on_loop: true,
        ..super::fake::Host::default()
    };
    let r = Rig::with_host(
        now(|_, _| say("x")),
        now(|_, _| say("ran")),
        one_at_a_time(),
        host,
    );

    let out = r
        .hub
        .spawn(&AgentRef::main(), named("p"), &CancellationToken::new())
        .await
        .unwrap();

    assert!(out.text.contains("crashed"), "{}", out.text);
    let ends = l.ends();
    assert_eq!(ends.len(), 1, "its run's end was heard");
    assert!(
        matches!(&ends[0].ending, Ending::Crashed(why) if why.contains("a host bug")),
        "{:?}",
        ends[0].ending
    );
    assert_eq!(r.hub.running(), Vec::<String>::new());
}
