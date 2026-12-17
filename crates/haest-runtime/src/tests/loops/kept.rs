//! T184 / PLAN D107 in a whole conversation: with durable turns on, every
//! loop (fixed, self-paced, cron) is in the session file and a resume brings
//! them back, a run missed meanwhile made once; with them off, nothing is
//! recorded and a resume has none.

use std::sync::Arc;

use haest_core::{
    LoopEvent, StopReason,
    fs::{Fs, MemFs},
    testing::{FakeWallClock, ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::Settings;
use serde_json::json;

use super::{MIN, T0, settings, tick_at, typed_loop};
use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

fn durable(on: bool) -> Settings {
    Settings {
        durable: on,
        data_dir: "/data".into(),
        ..settings(true, "anthropic:claude-haiku-5-5")
    }
}

async fn built_over(
    fs: &Arc<MemFs>,
    settings: Settings,
    model: &ScriptedProvider,
    resume: Resume,
) -> Runtime<Arc<Recorded>> {
    let inputs =
        RuntimeInputs::new(settings, World::files(fs.clone())).with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Arc::new(Recorded::default()), Deny, opts)
        .await
        .unwrap()
}

/// A conversation over `fs` that starts a fixed loop with `/loop`, a cron
/// job and a self-paced loop through the model, then stops: its session id.
async fn three_loops(fs: &Arc<MemFs>, on: bool) -> String {
    let model = ScriptedProvider::new([
        text_answer("First run."),
        tool_answer(&[
            (
                "c",
                "CronCreate",
                json!({"cron": "*/5 * * * *", "prompt": "check the queue", "durable": true}),
            ),
            (
                "w",
                "ScheduleWakeup",
                json!({"delaySeconds": 600, "prompt": "re-check the score"}),
            ),
        ]),
        text_answer("Scheduled."),
    ]);
    let mut rt = built_over(fs, durable(on), &model, Resume::New).await;
    typed_loop(&mut rt, "10m check the deploy").await;
    let end = rt
        .human_turn("schedule the queue check", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(rt.loops.as_ref().unwrap().list().len(), 3);
    let id = rt.session_id();
    rt.shut_down().await;
    rt.hooks().flush().await;
    id
}

async fn session_text(fs: &Arc<MemFs>, id: &str) -> String {
    fs.read_to_string(&std::path::Path::new("/data/sessions").join(format!("{id}.jsonl")))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_durable_resume_brings_every_loop_back_and_makes_a_missed_run_once() {
    let wall = FakeWallClock::install(T0);
    let fs = Arc::new(MemFs::new());
    let id = three_loops(&fs, true).await;
    let text = session_text(&fs, &id).await;
    assert!(text.contains("\"callId\":\"loop-"), "recorded: {text}");

    // An hour later, a new process resumes the session.
    wall.set(T0 + 60 * MIN);
    let model = ScriptedProvider::new([
        text_answer("Deploy green."),
        text_answer("Queue empty."),
        text_answer("Score 7/10."),
    ]);
    let mut rt = built_over(&fs, durable(true), &model, Resume::Id(id)).await;
    let loops = rt.loops.clone().unwrap();
    let ids: Vec<String> = loops.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["loop-1", "loop-2", "loop-3"]);
    let infos = rt.ui().infos();
    assert_eq!(
        infos.iter().filter(|i| i.contains("goes on")).count(),
        3,
        "{infos:?}"
    );
    // Every loop missed runs: each makes one (taken in by one turn, as
    // the inbox gives what waits), then waits for its next slot.
    assert_eq!(tick_at(&mut rt, &wall, T0 + 60 * MIN).await, 1);
    let sent = format!("{:?}", model.requests()[0].messages);
    for run in [
        "[Loop loop-1 run 2 ",
        "[Loop loop-2 run 1 ",
        "[Loop loop-3 run 2 ",
    ] {
        assert_eq!(sent.matches(run).count(), 1, "{run}: {sent}");
    }
    let fixed = &loops.list()[0];
    assert_eq!(fixed.next, Some(T0 + 70 * MIN), "then on its slots");
    rt.shut_down().await;
}

#[tokio::test]
async fn with_durable_turns_off_no_loop_is_recorded_or_restored() {
    let _wall = FakeWallClock::install(T0);
    let fs = Arc::new(MemFs::new());
    let id = three_loops(&fs, false).await;
    let text = session_text(&fs, &id).await;
    assert!(
        !text.contains("\"callId\":\"loop-"),
        "nothing recorded: {text}"
    );

    let model = ScriptedProvider::new([]);
    let rt = built_over(&fs, durable(false), &model, Resume::Id(id)).await;
    assert!(rt.loops.as_ref().unwrap().list().is_empty());
    rt.shut_down().await;
}

/// `/clear` ends every loop in the old session's file: a resume of the old
/// session brings none back.
#[tokio::test]
async fn loops_cleared_away_stay_ended_in_the_old_session() {
    let _wall = FakeWallClock::install(T0);
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([text_answer("First run.")]);
    let mut rt = built_over(&fs, durable(true), &model, Resume::New).await;
    typed_loop(&mut rt, "10m check the deploy").await;
    let old = rt.session_id();
    rt.clear().await.unwrap();
    // The ends are in the old file as /clear returns: a quit right after
    // it (no shut-down to drain the old writer) loses none.
    let old_text = session_text(&fs, &old).await;
    assert!(
        old_text.contains("\"callId\":\"loop-1\",\"state\":\"ended\""),
        "{old_text}"
    );
    rt.hooks().flush().await;
    let new = session_text(&fs, &rt.session_id()).await;
    assert!(
        !new.contains("\"callId\":\"loop-"),
        "the new session keeps none: {new}"
    );
    rt.shut_down().await;

    let model = ScriptedProvider::new([]);
    let rt = built_over(&fs, durable(true), &model, Resume::Id(old)).await;
    assert!(rt.loops.as_ref().unwrap().list().is_empty());
    rt.shut_down().await;
}

/// A print-mode resume (`-p`, a host that settles when idle) keeps every
/// loop dormant: listed, never run, and the host does not wait for them,
/// as Claude Code's `-p --resume` runs no job.
#[tokio::test]
async fn a_print_mode_resume_neither_runs_nor_waits_for_the_kept_loops() {
    let wall = FakeWallClock::install(T0);
    let fs = Arc::new(MemFs::new());
    let id = three_loops(&fs, true).await;
    wall.set(T0 + 60 * MIN);
    let model = ScriptedProvider::new([]);
    let inputs =
        RuntimeInputs::new(durable(true), World::files(fs.clone())).with_models(model.resolver());
    let opts = BuildOptions {
        resume: Resume::Id(id),
        settles_when_idle: true,
        ..BuildOptions::default()
    };
    let mut rt = build(inputs, Arc::new(Recorded::default()), Deny, opts)
        .await
        .unwrap();
    assert_eq!(rt.loops.as_ref().unwrap().list().len(), 3);
    assert!(!haest_session::Driven::expecting(&rt), "-p does not wait");
    assert_eq!(tick_at(&mut rt, &wall, T0 + 60 * MIN).await, 0, "none runs");
    let infos = rt.ui().infos();
    assert!(
        infos
            .iter()
            .any(|i| i.contains("none runs in this print-mode run")),
        "{infos:?}"
    );
    rt.shut_down().await;
}
