//! How a durable conversation stops: a suspended turn stays the session's
//! last one (no turn of main's own starts on top of it, and a host waiting
//! on background work stops waiting), and the quit counts and waits for the
//! subagents it stops, with the `durable` setting on only.

use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use futures::stream;
use haest_core::{
    AssistantMessage, LoopEvent, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    ResolvedModel, StopReason, fs::MemFs,
};
use serde_json::Value;

use super::agents::{Roles, built, count, records, say, settings, snapshot, spawn, suspended};
use crate::{
    BuildOptions, Resume, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// The run keys of the session file's runs.
fn run_keys(saved: &[Value]) -> Vec<String> {
    saved
        .iter()
        .filter(|r| r["type"] == "run")
        .filter_map(|r| r["key"].as_str().map(str::to_string))
        .collect()
}

/// A background member ends after main's turn was suspended: its answer
/// starts no turn of main's on top of the suspended one, and is no arrival
/// to wait on; the resume goes on with the suspended turn.
#[tokio::test(flavor = "multi_thread")]
async fn no_turn_of_mains_own_starts_on_top_of_a_suspended_turn() {
    let fs = Arc::new(MemFs::new());
    let first = Roles::new([spawn(true), None, say("a turn nobody asked for")], [None]);
    let (mut rt, _) = built(&fs, &first, Resume::New).await;
    let id = rt.session_id();
    suspended(&mut rt, &first, 2).await;
    // The member's answer comes after the suspend.
    rt.subagents().stop_all();
    assert!(rt.subagents().settled(Duration::from_secs(5)).await);
    assert_eq!(rt.inbox().waiting(), 1, "the answer is in the inbox");
    let next = rt.next_agent_turn();
    #[cfg(feature = "session")]
    let arrival = tokio::time::timeout(Duration::from_millis(300), rt.next_arrival())
        .await
        .is_ok();
    #[cfg(not(feature = "session"))]
    let arrival = false;
    rt.shut_down().await;
    drop(rt);
    assert_eq!(next, None, "a turn started on top of the suspended one");
    assert!(!arrival, "a session's driver would wake for good");
    let saved = records(&fs, &format!("/data/sessions/{id}.jsonl")).await;
    assert_eq!(run_keys(&saved).len(), 1);

    let second = Roles::new([say("on it")], [say("again")]);
    let (rt, _) = built(&fs, &second, Resume::Id(id.clone())).await;
    assert!(rt.unfinished_turn().is_some(), "the suspended turn is lost");
}

/// As the CLI runs it, through a session: main's turn is suspended with a
/// background answer steered in and unread. No new turn starts on the
/// answer, the session holds one run, and the resume goes on with it.
#[cfg(feature = "session")]
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_turn_stays_the_sessions_last_turn_when_an_answer_was_unread() {
    use haest_session::{Hub, Input, start};
    let fs = Arc::new(MemFs::new());
    let first = Roles::new(
        [spawn(true), None, say("a turn nobody asked for")],
        [say("found it")],
    );
    let (rt, _) = built(&fs, &first, Resume::New).await;
    let id = rt.session_id();
    let hub = rt.subagents().clone();
    let control = rt.agent().control();
    let session = start(rt, Hub::new("s1"));
    let end = {
        let turn = session.turn(Input::human("go"));
        tokio::pin!(turn);
        let ready = async {
            first.hung(1).await;
            assert!(hub.settled(Duration::from_secs(5)).await);
            // The turn's loop steers the answer in.
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        tokio::select! {
            end = &mut turn => panic!("the turn ended: {end:?}"),
            () = ready => {}
        }
        // A supervisor's SIGINT (the CLI's `Brakes::stop_turn`).
        control.suspend();
        turn.await.unwrap()
    };
    assert_eq!(end.stop_reason, StopReason::Aborted);
    // The CLI's shutdown: through the session's `with`, then the close.
    let stopped = session
        .with(|rt| Box::pin(async move { rt.shut_down().await }))
        .await
        .unwrap();
    session.close().await;
    let saved = records(&fs, &format!("/data/sessions/{id}.jsonl")).await;
    let extra = count(&saved, |r| {
        r["message"]["role"] == "assistant"
            && r["message"]["content"]
                .to_string()
                .contains("a turn nobody asked for")
    });
    assert_eq!(
        run_keys(&saved).len(),
        1,
        "a new turn ran on top: {stopped:?}"
    );
    assert_eq!(extra, 0, "main answered a turn nobody asked for");

    let second = Roles::new([say("on it")], [say("again")]);
    let (rt, _) = built(&fs, &second, Resume::Id(id.clone())).await;
    assert!(rt.unfinished_turn().is_some(), "the suspended turn is lost");
}

/// Print mode's wait for background work (the session's `settled`) ends
/// once the turn it drove was suspended, though a member still works: the
/// quit suspends the member, and the resume goes on with both.
#[cfg(feature = "session")]
#[tokio::test(flavor = "multi_thread")]
async fn the_wait_for_background_work_ends_once_the_turn_was_suspended() {
    use haest_session::{Hub, Input, start};
    let fs = Arc::new(MemFs::new());
    let first = Roles::new([spawn(true), None], [None]);
    let (rt, _) = built(&fs, &first, Resume::New).await;
    let control = rt.agent().control();
    let session = start(rt, Hub::new("s1"));
    {
        let turn = session.turn(Input::human("go"));
        tokio::pin!(turn);
        tokio::select! {
            end = &mut turn => panic!("the turn ended: {end:?}"),
            () = first.hung(2) => {}
        }
        control.suspend();
        assert_eq!(turn.await.unwrap().stop_reason, StopReason::Aborted);
    }
    let settled = tokio::time::timeout(Duration::from_secs(2), session.settled()).await;
    let stopped = session
        .with(|rt| Box::pin(async move { rt.shut_down().await }))
        .await
        .unwrap();
    session.close().await;
    assert!(
        settled.is_ok(),
        "the wait went on for a suspended turn's member"
    );
    assert_eq!((stopped.subagents, stopped.suspended), (0, 1));
}

/// Main's requests answer from `0`; a subagent's waits until its turn is
/// stopped, then takes 300 ms to end.
#[derive(Clone)]
struct Lagging(Roles);

impl Provider for Lagging {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if !req.system.contains("# You are a subagent") {
            return self.0.stream(req);
        }
        self.0.hung.fetch_add(1, Ordering::SeqCst);
        self.0.pulse.notify_waiters();
        let cancel = req.cancel.clone();
        Box::pin(stream::once(async move {
            cancel.cancelled().await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut stopped = AssistantMessage::start("scripted", "m");
            stopped.stop_reason = StopReason::Aborted;
            ProviderEvent::Done(stopped)
        }))
    }
}

/// Print mode's Ctrl+C between turns stops the subagents
/// (`SubagentHub::stop_all`) before the quit: the quit still counts each
/// one it stops and waits for it, so its run records where it stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_print_mode_stopped_is_counted_and_waited_for_at_the_quit() {
    let fs = Arc::new(MemFs::new());
    let roles = Roles::new([spawn(true), say("carry on")], []);
    let model = Lagging(roles.clone());
    let inputs = RuntimeInputs::new(settings(), World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
    let ui = Arc::new(Recorded::default());
    let mut rt = build(inputs, ui, Deny, BuildOptions::default())
        .await
        .unwrap();
    let id = rt.session_id();
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    roles.hung(1).await;
    // haest-cli's `settle`, at the Ctrl+C.
    rt.subagents().stop_all();
    let stopped = rt.shut_down().await;
    // The process exits here.
    let disk = snapshot(&fs).await;
    drop(rt);
    let session = format!("/data/sessions/{id}.jsonl");
    let own = format!("/data/sessions/{id}.d/runs/1%2Fscout-1.jsonl");
    let handed = |r: &Value| r["state"]["agent"] == "handed";
    let run_end = count(&records(&disk, &own).await, |r| r["type"] == "run_end");
    assert_eq!(count(&records(&disk, &session).await, handed), 1);
    assert_eq!(stopped.subagents, 1, "the stopped member is not counted");
    assert_eq!(run_end, 1, "its run did not record where it stopped");
}

/// Main's requests answer from `0`; a subagent's ignores its stop for 20 s.
#[derive(Clone)]
struct Stubborn(Roles);

impl Provider for Stubborn {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if !req.system.contains("# You are a subagent") {
            return self.0.stream(req);
        }
        self.0.hung.fetch_add(1, Ordering::SeqCst);
        self.0.pulse.notify_waiters();
        Box::pin(stream::once(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            ProviderEvent::Done(AssistantMessage::start("scripted", "m"))
        }))
    }
}

/// With the `durable` setting off the quit stops the subagents and waits
/// for none of them, as it did before durable runs.
#[tokio::test(flavor = "multi_thread")]
async fn with_durable_off_the_quit_does_not_wait_for_a_stopped_subagent() {
    let fs = Arc::new(MemFs::new());
    let roles = Roles::new([spawn(true), say("carry on")], []);
    let model = Stubborn(roles.clone());
    let settings = haest_settings::Settings {
        durable: false,
        ..settings()
    };
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
    let ui = Arc::new(Recorded::default());
    let mut rt = build(inputs, ui, Deny, BuildOptions::default())
        .await
        .unwrap();
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    roles.hung(1).await;
    let at = Instant::now();
    let stopped = rt.shut_down().await;
    let took = at.elapsed();
    assert_eq!(stopped.subagents, 1);
    assert!(
        took < Duration::from_secs(1),
        "the quit waited {took:?} for a subagent it had stopped"
    );
}
