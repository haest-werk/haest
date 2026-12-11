//! A background job on the stream: the running set as it changes, what the
//! job prints, how it ended. A host shows its jobs from these frames alone.

use std::{path::Path, time::Duration};

use haest_core::{ChildEnv, WorkspaceMode, tool::ToolContext};
use haest_session::{Body, Driven, Hub};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::NewJob;
use haest_wire::{JobEnd, Outbound};
use haest_workspace::RealWorkspace;

use crate::{BuildOptions, HubUi, Runtime, RuntimeInputs, World, build, testkit::Deny};

/// A conversation in the real workspace of `dir` with Bash (and Monitor,
/// with `monitor`), its stream, and a context for its tools.
async fn real(dir: &Path, monitor: bool) -> (Runtime<HubUi>, Hub, ToolContext) {
    let settings = Settings {
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        monitor,
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let hub = Hub::new("s1");
    let inputs = RuntimeInputs::new(settings, world).with_keys(super::openrouter_key());
    let rt = build(
        inputs,
        HubUi::new(hub.clone()),
        Deny,
        BuildOptions::default(),
    );
    let rt = rt.await.unwrap();
    let ws = RealWorkspace::new(std::env::vars().collect());
    (rt, hub, ToolContext::new(dir, ws))
}

#[tokio::test]
async fn a_background_job_s_life_is_on_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (rt, hub, ctx) = real(dir.path(), false).await;
    let mut sub = hub.subscribe(0);
    let jobs = rt.jobs().expect("real bash runs background jobs");
    let job = jobs.start(NewJob::new("echo from-the-job"), &ctx).unwrap();

    let (mut sets, mut printed, mut ended) = (Vec::new(), String::new(), None);
    let read = async {
        while let Some(frame) = sub.recv().await {
            match &frame.body {
                Body::Wire(Outbound::Jobs { running }) => {
                    sets.push(running.iter().map(|j| j.id.clone()).collect::<Vec<_>>());
                }
                Body::Wire(Outbound::JobOutput { job: id, text }) if *id == job.id => {
                    printed.push_str(text);
                }
                Body::Wire(Outbound::JobEnded(end)) if end.job == job.id => {
                    ended = Some((end.how, end.code));
                }
                _ => {}
            }
            if ended.is_some() && sets.last().is_some_and(Vec::is_empty) {
                return;
            }
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), read).await;
    waited.expect("the job's frames never all came");

    assert_eq!(sets.first(), Some(&vec![job.id.clone()]), "{sets:?}");
    assert!(printed.contains("from-the-job"), "{printed:?}");
    assert_eq!(ended, Some((JobEnd::Exited, Some(0))));
}

/// T81: a host that waits for what is due (print mode) waits for a Monitor
/// still running, since its lines and its end are messages to come; a
/// plain background job, which may never end (a server), it does not.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_running_is_a_message_due_and_a_plain_job_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let (rt, _hub, ctx) = real(dir.path(), true).await;
    let jobs = rt.jobs().expect("real bash runs background jobs").clone();
    let plain = jobs.start(NewJob::new("sleep 30"), &ctx).unwrap();
    assert!(!rt.expecting(), "a plain job is no message due");

    let tools = rt.agent().deps().tools().tools();
    let monitor = tools.iter().find(|t| t.name() == "Monitor").unwrap();
    let call = serde_json::json!({"command": "sleep 30", "description": "w", "timeout_ms": 60_000});
    let call = call.as_object().unwrap().clone();
    let out = monitor.execute(call, &ctx).await.unwrap();
    assert!(!out.is_error, "{}", out.content);
    assert!(rt.expecting(), "its lines and end are still to come");

    let watch = (jobs.running().into_iter())
        .find(|j| j.id != plain.id)
        .unwrap();
    assert!(jobs.kill(&watch.id));
    // Due until its end is handled; a kill it asked for ends it unheard.
    let ended = || jobs.get(&watch.id).is_some_and(|j| j.exit_code.is_some());
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while (!ended() || rt.expecting()) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!rt.expecting(), "a killed Monitor says nothing more");
    jobs.kill_all();
    rt.shut_down().await;
}

/// T135: a plain background job's end wakes the conversation only where
/// the host runs a turn on its exit notice (on unless set off), and only a
/// job the turn started: while one runs, a text reply is no real end and
/// gets no quiet nudge. In print mode (off), and for a job an earlier turn
/// started (a server left running), the reply gets it.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_job_wakes_main_only_where_its_end_runs_a_turn() {
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let (rt, _hub, ctx) = real(dir.path(), false).await;
    let hooks = rt.agent().deps().shared().hooks().clone();
    let turn = Instant::now();
    assert!(!hooks.can_wake(turn), "nothing started yet");

    let jobs = rt.jobs().expect("real bash runs background jobs").clone();
    let plain = jobs.start(NewJob::new("sleep 30"), &ctx).unwrap();
    assert!(hooks.can_wake(turn), "its end is still to come");
    assert!(
        !hooks.can_wake(Instant::now()),
        "a job an earlier turn started is not the next turn's to wait on"
    );
    rt.set_job_ends_wake(false);
    assert!(!hooks.can_wake(turn), "print mode never waits for its end");
    rt.set_job_ends_wake(true);

    assert!(jobs.kill(&plain.id));
    let deadline = Instant::now() + Duration::from_secs(60);
    while hooks.can_wake(turn) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!hooks.can_wake(turn), "a killed job wakes nothing");
    rt.shut_down().await;
}
