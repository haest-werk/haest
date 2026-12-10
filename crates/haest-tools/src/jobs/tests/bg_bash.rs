//! Bash's background switch, TaskStop on the job side, and the conversation
//! half: a background job's exit wakes the model with the end of what it
//! printed (there is no read-back tool, T94 S5).

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    Agent, AgentDeps, AgentOptions, LoopEvent, Message, SharedDeps, ToolRef, Tools,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::{Tool, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{HANG_MS, Rig, until};
use crate::{
    AgentDirectory, AgentError, AgentMessage, AgentRef, AgentToolOptions, BashOptions, BashTool,
    SpawnInput, SpawnOutcome, agent_tools,
    jobs::{JobStatus, MAX_JOBS},
    testkit::input,
};

fn bash(r: &Rig) -> BashTool {
    BashTool::new(BashOptions::default().with_jobs(r.hub.clone()))
}

async fn call(tool: &dyn Tool, r: &Rig, v: Value) -> Result<ToolOutput, ToolError> {
    tool.execute(input(v), &r.ctx).await
}

/// A directory with no subagents: TaskStop's agent side finds nothing, so
/// the job side is what answers.
struct NoAgents;

#[async_trait]
impl AgentDirectory for NoAgents {
    async fn spawn(
        &self,
        _: &AgentRef,
        _: SpawnInput,
        _: &CancellationToken,
    ) -> Result<SpawnOutcome, AgentError> {
        Err(AgentError::UnknownAgent {
            name: "none".into(),
            running: Vec::new(),
        })
    }
    fn deliver(&self, _: AgentMessage) -> Result<String, AgentError> {
        Err(AgentError::UnknownAgent {
            name: "none".into(),
            running: Vec::new(),
        })
    }
    fn stop(&self, _: &str) -> bool {
        false
    }
}

/// TaskStop over `r`'s jobs (and no subagents).
fn task_stop(r: &Rig) -> ToolRef {
    let tools = agent_tools(
        NoAgents,
        AgentRef::main(),
        AgentToolOptions::default().with_jobs(r.hub.clone()),
    );
    tools
        .iter()
        .find(|t| t.name() == "TaskStop")
        .unwrap()
        .clone()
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
