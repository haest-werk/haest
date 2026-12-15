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

/// Bash over `r`'s jobs, with TaskStop beside it ([`task_stop`]): the hub
/// says so in what it tells the model.
fn bash(r: &Rig) -> BashTool {
    r.hub.set_task_stop_offered(true);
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
    // T168 review R2: the way to make room names TaskStop only where the
    // agents can call it; elsewhere a job has to end first.
    for offered in [false, true] {
        let r = Rig::real();
        r.hub.set_task_stop_offered(offered);
        let tool = BashTool::new(BashOptions::default().with_jobs(r.hub.clone()));
        for _ in 0..MAX_JOBS {
            let v = json!({"command": "sleep 30", "run_in_background": true});
            call(&tool, &r, v).await.unwrap();
        }
        let v = json!({"command": "sleep 30", "run_in_background": true});
        let Err(ToolError::Failed(why)) = call(&tool, &r, v).await else {
            panic!("one past the cap started");
        };
        assert_eq!(why.contains("TaskStop"), offered, "{why}");
        assert_eq!(why.contains("wait for one to end"), !offered, "{why}");
        r.hub.kill_all();
    }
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

/// T169: where the host ends the run once nothing is due (`-p`), that end
/// stops a job started with `run_in_background`, so its start message
/// promises no exit notice and says how to wait for a result instead;
/// where the host serves on, it promises one. The promise is what the
/// model acts on: told it will hear of the exit, it ends its turn to wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_jobs_start_message_says_what_the_hosts_end_does_to_it() {
    for settles in [false, true] {
        let r = Rig::real();
        r.hub.set_settles_when_idle(settles);
        let tool = BashTool::new(BashOptions::default().with_jobs(r.hub.clone()));
        let v = json!({"command": "sleep 30", "run_in_background": true});
        let started = call(&tool, &r, v).await.unwrap().content;
        assert_eq!(
            started.contains("told when it exits"),
            !settles,
            "{started}"
        );
        assert_eq!(started.contains("foreground"), settles, "{started}");
        r.hub.kill_all();
    }
}

/// T169 review V2: a subagent's background job under a host that settles
/// (`-p`) is stopped by main's final answer, not the subagent's own: its
/// start message says so, says where the exit goes after the subagent's
/// answer, and promises no exit notice.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_background_job_under_print_mode_is_stopped_by_mains_answer() {
    let r = Rig::real();
    r.hub.set_settles_when_idle(true);
    let tool = BashTool::new(BashOptions::default().with_jobs(r.hub.clone()));
    let v = json!({"command": "sleep 30", "run_in_background": true});
    let ctx = r.ctx.clone().with_subagent("helper-1");
    let started = tool.execute(input(v), &ctx).await.unwrap().content;
    assert!(
        started.contains("ends with main's final answer"),
        "{started}"
    );
    assert!(
        !started.contains("ends with your final answer"),
        "{started}"
    );
    // Who hears of an exit before the run's end reads as one sentence.
    let told = "If it exits before then, you are told, while your turn runs \
                (after your final answer, main is told instead).";
    assert!(started.contains(told), "{started}");
    assert!(!started.contains("told when it exits"), "{started}");
    assert!(started.contains("foreground"), "{started}");
    r.hub.kill_all();
}

/// T168: the start message points at TaskStop only where the agent can
/// call it; a model sent to a tool it does not have gives up.
#[tokio::test(flavor = "multi_thread")]
async fn the_start_message_names_task_stop_only_where_it_is_offered() {
    let r = Rig::real();
    let without = BashTool::new(BashOptions::default().with_jobs(r.hub.clone()));
    let started = call(
        &without,
        &r,
        json!({"command": "sleep 30", "run_in_background": true}),
    )
    .await
    .unwrap();
    assert!(!started.content.contains("TaskStop"), "{}", started.content);
    r.hub.kill_all();
}
