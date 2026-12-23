//! The yield (T93): a foreground Bash call still running at the yield
//! time goes on as a job. It stays the model's call (T168): its own
//! timeout still ends it, and its end is told.

use std::time::Duration;

use haest_core::tool::{Tool, ToolError, ToolOutput};
use serde_json::{Value, json};

use super::{Rig, until, wait_for};
use crate::{BashOptions, BashTool, JobStatus, NewJob, testkit::input};

async fn call(tool: &dyn Tool, r: &Rig, v: Value) -> Result<ToolOutput, ToolError> {
    tool.execute(input(v), &r.ctx).await
}

fn bash_with_yield(r: &Rig, yield_for: Duration) -> BashTool {
    BashTool::new(
        BashOptions::default()
            .with_jobs(r.hub.clone())
            .with_yield(yield_for),
    )
}

/// T93: a foreground call still running at the yield time returns its
/// start message at once; the job runs on and its exit is announced.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_past_the_yield_time_returns_started_and_runs_on() {
    let r = Rig::real();
    let started_at = std::time::Instant::now();
    let out = call(
        &bash_with_yield(&r, Duration::from_millis(250)),
        &r,
        json!({"command": "echo almost; sleep 30"}),
    )
    .await
    .unwrap();
    assert!(
        started_at.elapsed() < Duration::from_secs(10),
        "the call yielded, not waited: {:?}",
        started_at.elapsed()
    );
    assert!(
        out.content.contains("Started background job"),
        "{}",
        out.content
    );
    let id = r.hub.running()[0].id.clone();
    assert!(out.content.contains(&id), "{}", out.content);
    assert_eq!(linked_job(&out), Some(id.as_str()));
    assert!(r.hub.kill(&id), "cleanup");
}

/// The host's envelope names the job a call started, so a host can tie the
/// call to the job's output and end.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_start_names_its_job_for_the_host() {
    let r = Rig::real();
    let out = call(
        &bash_with_yield(&r, Duration::from_secs(10)),
        &r,
        json!({"command": "sleep 30", "run_in_background": true}),
    )
    .await
    .unwrap();
    let id = r.hub.running()[0].id.clone();
    assert_eq!(linked_job(&out), Some(id.as_str()));
    assert!(r.hub.kill(&id), "cleanup");
}

fn linked_job(out: &ToolOutput) -> Option<&str> {
    out.result.as_ref()?.get("job")?.as_str()
}

/// T93 (review S2): a job that outlived the yield and then exits on its
/// own tells its exit exactly once, unmuted.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_job_that_exits_on_its_own_tells_its_exit_once() {
    let mut r = Rig::real();
    let out = call(
        &bash_with_yield(&r, Duration::from_millis(200)),
        &r,
        json!({"command": "sleep 1; echo yielded-done"}),
    )
    .await
    .unwrap();
    assert!(
        out.content.contains("Started background job"),
        "{}",
        out.content
    );
    let notice = tokio::time::timeout(Duration::from_secs(5), r.notices.recv())
        .await
        .expect("the yielded job's exit is announced")
        .unwrap();
    assert!(notice.contains("yielded-done"), "{notice}");
    let again = tokio::time::timeout(Duration::from_millis(300), r.notices.recv()).await;
    assert!(again.is_err(), "exactly one exit notice");
}

/// T93: a command finishing inside the window returns inline as today.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_finishing_inside_the_window_returns_inline() {
    let mut r = Rig::real();
    let out = call(
        &bash_with_yield(&r, Duration::from_secs(10)),
        &r,
        json!({"command": "echo inline-result; exit 3"}),
    )
    .await
    .unwrap();
    assert!(out.content.contains("inline-result"), "{}", out.content);
    assert!(out.content.contains("[exit code 3]"), "{}", out.content);
    assert!(
        !out.content.contains("Started background job"),
        "{}",
        out.content
    );
    assert!(out.is_error, "a non-zero exit is an error result as today");
    // Muted while yielding: no exit notice follows the inline result.
    let notice = tokio::time::timeout(Duration::from_millis(300), r.notices.recv()).await;
    assert!(notice.is_err(), "no background notice for an inline finish");
}

/// T93: a call whose own timeout is tighter than the yield is killed at
/// its timeout, as a foreground call always was.
#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_tighter_than_the_yield_kills_the_command() {
    let r = Rig::real();
    let out = call(
        &bash_with_yield(&r, Duration::from_secs(30)),
        &r,
        json!({"command": "sleep 30", "timeout": 1000}),
    )
    .await
    .unwrap();
    assert!(
        out.content.contains("killed after 1000ms"),
        "{}",
        out.content
    );
    assert!(out.is_error);
    assert!(r.hub.running().is_empty(), "nothing left running");
}

/// T93: with the yield off (the default), nothing starts through the hub.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_yield_off_a_long_command_is_just_timed_out() {
    let r = Rig::real();
    let out = call(
        &BashTool::new(BashOptions::default().with_jobs(r.hub.clone())),
        &r,
        json!({"command": "sleep 30", "timeout": 1000}),
    )
    .await
    .unwrap();
    assert!(
        out.content.contains("killed after 1000ms"),
        "{}",
        out.content
    );
    assert!(r.hub.running().is_empty(), "no job was started");
}

/// T93: cancelling the turn mid-wait kills the yielded job and says so.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_mid_wait_kills_the_job_and_says_interrupted() {
    let r = Rig::real();
    r.ctx.cancel().cancel();
    let out = call(
        &bash_with_yield(&r, Duration::from_secs(30)),
        &r,
        json!({"command": "sleep 30"}),
    )
    .await
    .unwrap();
    assert!(out.content.contains("[interrupted]"), "{}", out.content);
    assert!(
        r.hub.running().is_empty(),
        "the job was killed with the wait"
    );
}

/// T168: a yielded call keeps its own timeout. Past it, the job is
/// killed, and its end is told, as the foreground call's was.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_call_is_killed_at_its_own_timeout_and_its_end_is_told() {
    let mut r = Rig::real();
    let out = call(
        &bash_with_yield(&r, Duration::from_millis(200)),
        &r,
        json!({"command": "sleep 300", "timeout": 1500}),
    )
    .await
    .unwrap();
    assert!(
        out.content.contains("Started background job"),
        "{}",
        out.content
    );
    let id = r.hub.running()[0].id.clone();
    // Its timeout is 1.5 s: a job still running at 10 s has none.
    let ended = || r.hub.get(&id).is_some_and(|j| j.exit_code.is_some());
    until(10_000, ended).await;
    assert!(ended(), "the job outlived its call's timeout");
    assert_eq!(r.hub.get(&id).unwrap().status, JobStatus::TimedOut);
    let notice = tokio::time::timeout(Duration::from_secs(5), r.notices.recv())
        .await
        .expect("its end is told")
        .unwrap();
    assert!(notice.contains(&id), "{notice}");
}

/// T168: the model awaits a yielded call's end until it is told, so a host
/// that waits for what is due waits for it; a job started with
/// `run_in_background` never counts (a server may never end), nor does a
/// call that finished inside the window.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_call_is_awaited_until_its_end_is_told_and_a_background_one_never_is() {
    let mut r = Rig::real();
    let tool = bash_with_yield(&r, Duration::from_millis(200));
    let server = json!({"command": "sleep 30", "run_in_background": true});
    call(&tool, &r, server).await.unwrap();
    call(&tool, &r, json!({"command": "echo inline"}))
        .await
        .unwrap();
    assert!(!r.hub.awaiting(), "a server, and a call answered inline");

    let out = call(&tool, &r, json!({"command": "sleep 1; echo yielded-done"}))
        .await
        .unwrap();
    assert!(
        out.content.contains("Started background job"),
        "{}",
        out.content
    );
    assert!(r.hub.awaiting(), "its end is still to come");
    let notice = tokio::time::timeout(Duration::from_secs(5), r.notices.recv())
        .await
        .expect("its end is told")
        .unwrap();
    assert!(notice.contains("yielded-done"), "{notice}");
    // Cleared once the notice is out, on the job's own task.
    wait_for("awaited no more", || !r.hub.awaiting()).await;
    r.hub.kill_all();
}

/// T168 review R1: a job killed quietly (`kill_all`, the hub dropped)
/// between the yield's wait and `unmute` is awaited no more: its end said
/// nothing, and nothing more will come. Awaited for good, it would hold a
/// `-p` run for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_killed_before_its_call_unmutes_it_is_not_awaited() {
    let r = Rig::real();
    let muted = NewJob::new("sleep 30").with_muted(true);
    let id = r.hub.start(muted, &r.ctx).unwrap().id;
    r.hub.kill_all();
    wait_for("its end", || {
        r.hub.get(&id).is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    // Its end is handled on the job's own task, just after the exit code.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(r.hub.unmute(&id));
    assert!(!r.hub.awaiting(), "a job that ended is awaited for good");
}

/// T169: a yielded call's end is awaited, by a host that ends the run once
/// nothing is due too, so its start message promises it there as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_calls_start_message_promises_its_end_where_the_host_settles_too() {
    let r = Rig::real();
    r.hub.set_settles_when_idle(true);
    let tool = bash_with_yield(&r, Duration::from_millis(200));
    let out = call(&tool, &r, json!({"command": "sleep 30"}))
        .await
        .unwrap();
    assert!(
        out.content.contains("told when it exits"),
        "{}",
        out.content
    );
    r.hub.kill_all();
}

/// T168: a yielded call the model stops says nothing more, and is awaited
/// no more.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_call_stopped_is_awaited_no_more() {
    let r = Rig::real();
    let tool = bash_with_yield(&r, Duration::from_millis(200));
    call(&tool, &r, json!({"command": "sleep 30"}))
        .await
        .unwrap();
    assert!(r.hub.awaiting());
    let id = r.hub.running()[0].id.clone();
    assert!(r.hub.kill(&id));
    wait_for("awaited no more", || !r.hub.awaiting()).await;
}
