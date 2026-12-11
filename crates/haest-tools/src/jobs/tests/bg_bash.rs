//! Bash's background switch, TaskStop on the job side, and the conversation
//! half: a background job's exit wakes the model with the end of what it
//! printed (there is no read-back tool, T94 S5).

use std::time::Duration;

use haest_core::{
    Agent, AgentDeps, AgentOptions, LoopEvent, Message, SharedDeps, ToolRef, Tools,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::{Tool, ToolError, ToolOutput},
};
use serde_json::{Value, json};

use super::Rig;
use crate::{
    BashOptions, BashTool,
    jobs::{JobStatus, MAX_JOBS},
    task_stop_tool,
    testkit::input,
};

fn bash(r: &Rig) -> BashTool {
    BashTool::new(BashOptions::default().with_jobs(r.hub.clone()))
}

async fn call(tool: &dyn Tool, r: &Rig, v: Value) -> Result<ToolOutput, ToolError> {
    tool.execute(input(v), &r.ctx).await
}

/// TaskStop over `r`'s jobs (no subagents wired).
fn task_stop(r: &Rig) -> ToolRef {
    task_stop_tool(None::<crate::AgentDirectoryRef>, Some(r.hub.clone())).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_command_returns_at_once_and_its_exit_notice_carries_its_output() {
    let mut r = Rig::real();
    let kill = task_stop(&r);
    let started = call(
        &bash(&r),
        &r,
        // The output (42) is not in the command, which the start message
        // names only by job id.
        json!({"command": "echo $((40 + 2))", "run_in_background": "true"}),
    )
    .await
    .unwrap();
    assert!(!started.is_error);
    assert!(started.content.contains("TaskStop"), "{}", started.content);
    assert!(
        !started.content.contains("BashOutput"),
        "{}",
        started.content
    );

    let notice = tokio::time::timeout(Duration::from_secs(5), r.notices.recv())
        .await
        .expect("the exit is announced")
        .unwrap();
    assert!(
        notice.contains("42"),
        "the notice carries the output: {notice}"
    );
    assert!(!notice.contains("BashOutput"), "{notice}");

    // TaskStop still stops a running job, by either spelling of its id.
    let stopped = call(
        &bash(&r),
        &r,
        json!({"command": "sleep 30", "run_in_background": "true"}),
    )
    .await
    .unwrap();
    let id = r.hub.running()[0].id.clone();
    assert!(stopped.content.contains(&id));
    call(kill.as_ref(), &r, json!({"task_id": id.clone()}))
        .await
        .unwrap();
    assert_eq!(r.hub.get(&id).unwrap().status, JobStatus::Killed);
    let twice = call(kill.as_ref(), &r, json!({"shell_id": id})) // the deprecated spelling still stops jobs
        .await
        .unwrap();
    assert!(!twice.is_error);
    assert!(matches!(
        call(kill.as_ref(), &r, json!({})).await,
        Err(ToolError::Input(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_job_past_the_cap_is_refused_for_the_model_to_act_on() {
    let r = Rig::real();
    let tool = bash(&r);
    for _ in 0..MAX_JOBS {
        let v = json!({"command": "sleep 30", "run_in_background": true});
        call(&tool, &r, v).await.unwrap();
    }
    let v = json!({"command": "sleep 30", "run_in_background": true});
    assert!(matches!(
        call(&tool, &r, v).await,
        Err(ToolError::Failed(_))
    ));
    r.hub.kill_all();
}

fn user_texts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_job_shows_in_the_running_set_and_its_exit_wakes_the_model_with_a_new_turn() {
    let mut r = Rig::real();
    let provider = ScriptedProvider::new([
        tool_answer(&[(
            "a",
            "Bash",
            json!({"command": "sleep 0.1; echo built", "run_in_background": true}),
        )]),
        text_answer("started"),
        text_answer("noted the exit"),
    ]);
    let tools: Tools = Tools::from_iter([ToolRef::new(bash(&r))]);
    let shared = SharedDeps::new(
        provider.resolver(),
        r.dir.clone(),
        r.ctx.workspace().clone(),
    );
    let deps = AgentDeps::new(shared, tools, "system");
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    let mut events: Vec<LoopEvent> = Vec::new();
    let _ = agent.run("start the build", &mut events).await;

    // The host's inbox: the exit arrives as a turn the human did not start.
    let notice = tokio::time::timeout(Duration::from_secs(5), r.notices.recv())
        .await
        .expect("the exit is announced")
        .unwrap();
    let _ = agent.run(&notice, &mut events).await;

    let snapshots = r.events.snapshots.lock().unwrap().clone();
    assert_eq!(snapshots.first(), Some(&vec!["b1".to_string()]));
    assert_eq!(snapshots.last(), Some(&Vec::new()));
    let chunks = r.events.chunks.lock().unwrap().clone();
    let printed: String = chunks.iter().map(|(_, c, _)| c.as_str()).collect();
    assert!(printed.contains("built"));
    assert!(user_texts(agent.history()).last().unwrap().contains("b1"));
    assert!(matches!(
        agent.history().last(),
        Some(Message::Assistant(_))
    ));
}

/// M3 regression: a long-running first job that ends after 16 later jobs
/// already finished must not be forgotten before its exit notice reads
/// its output (the notice must never say "printed nothing" for it).
#[tokio::test(flavor = "multi_thread")]
async fn the_oldest_job_ending_last_still_gets_its_output_in_its_notice() {
    let mut r = Rig::real();
    let server = r.start("echo early-body; sleep 3; echo late-tail");
    for _ in 0..16 {
        let quick = r.start("true");
        let id = quick.id.clone();
        super::wait_for("a quick job ends", || {
            r.hub.get(&id).is_some_and(|j| j.exit_code.is_some())
        })
        .await;
    }
    // Drain the quick jobs' notices until the server's own arrives.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let notice = loop {
        let n = tokio::time::timeout(Duration::from_secs(30), r.notices.recv())
            .await
            .expect("the server's exit is announced")
            .unwrap();
        if n.contains(&server.command) {
            break n;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "server notice never came"
        );
    };
    assert!(
        notice.contains("\nlate-tail"),
        "the notice carries the server's output tail: {notice}"
    );
    assert!(!notice.contains("It printed nothing"), "{notice}");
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
    assert!(r.hub.kill(&id), "cleanup");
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
        &bash(&r),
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
