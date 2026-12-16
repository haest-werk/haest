//! The matrix's edges, from Claude Code's tracker (#104789, #77578): what a
//! subagent leaves running when it ends still reaches the conversation.

use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use haest_core::{
    ToolRef, Tools,
    fs::{FsRef, MemFs},
    workspace::{ExecOptions, ExecResult, Workspace, WorkspaceMode},
};
use serde_json::json;
use tokio::sync::{Notify, mpsc::unbounded_channel};

use super::super::{
    fake::Host,
    support::{Rig, call, now, say, spawns},
};
use crate::{BashOptions, BashTool, JobEvents, JobHub, agents::tests::caps, monitor::MonitorTool};

/// A workspace whose every command runs until the test lets it end.
struct Gated {
    mem: MemFs,
    end: Arc<Notify>,
}

#[async_trait]
impl Workspace for Gated {
    fn mode(&self) -> WorkspaceMode {
        WorkspaceMode::Real
    }
    fn fs(&self) -> FsRef {
        FsRef::new(self.mem.clone())
    }
    async fn shell(&self, _: &str, _: ExecOptions) -> ExecResult {
        self.end.notified().await;
        ExecResult::ok("built")
    }
    async fn run(&self, _: &[String], _: ExecOptions) -> ExecResult {
        ExecResult::ok("")
    }
    fn prompt_note(&self) -> String {
        String::new()
    }
}

/// A subagent starts a background job, then ends its turn: the job's end is
/// told to the conversation's inbox (the one the host gave the job hub),
/// once, after the subagent is gone. Nothing waits on the subagent for it.
#[tokio::test]
async fn a_job_a_subagent_started_is_told_to_the_conversation_once_after_the_subagent_ended() {
    let (inbox, mut notices) = unbounded_channel::<String>();
    let jobs = JobHub::new(inbox);
    let bash = BashTool::new(BashOptions::default().with_jobs(jobs.clone()));
    let host = Host {
        sub_tools: Some(Tools::from_iter([ToolRef::new(bash)])),
        ..Host::default()
    };
    let job = call(
        "b",
        "Bash",
        json!({"command": "make", "run_in_background": true}),
    );
    let mut r = Rig::with_host(
        spawns(json!({"description": "build", "prompt": "p"}), "ok"),
        now(move |_, n| match n {
            0 => vec![job.clone()],
            _ => say("started the build"),
        }),
        caps(),
        host,
    );
    // Routed, as haest-runtime routes: the subagent is gone, so the
    // conversation is told.
    jobs.set_subagents(&r.hub);
    let end = Arc::new(Notify::new());
    let gated = Arc::new(Gated {
        mem: MemFs::from_files([(Path::new("/p/a.txt"), "a")]),
        end: end.clone(),
    });
    r.adjust(move |d| d.with_workspace(gated.clone()));
    r.turn("go").await;
    let (answer, is_error) = r.tool_results().remove(0);
    assert_eq!((answer.as_str(), is_error), ("started the build", false));
    assert!(r.hub.idle(), "the subagent is gone");
    let running = jobs.running();
    assert_eq!(running.len(), 1, "its job runs on");
    assert!(notices.try_recv().is_err(), "nothing told before it ends");

    end.notify_one();
    let notice = notices.recv().await.expect("the job's end is told");
    assert!(notice.contains(&running[0].id), "{notice}");
    crate::jobs::tests::until(3000, || jobs.running().is_empty()).await;
    assert!(notices.try_recv().is_err(), "told once");
}

/// A tool that lets the gated job end and returns once its end is
/// handled: on a runtime of one thread, the job's task tells its end (on
/// from `on_exit`, with no await between) before this call's task runs on.
#[derive(Debug)]
struct EndJob {
    end: Arc<Notify>,
    exited: Arc<Notify>,
}

#[async_trait]
impl haest_core::Tool for EndJob {
    fn name(&self) -> &str {
        "EndJob"
    }
    fn kind(&self) -> &str {
        "test.end_job"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "End the job.".into()
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type": "object", "properties": {}})
    }
    async fn execute(
        &self,
        _: haest_core::tool::JsonMap,
        _: &haest_core::ToolContext,
    ) -> Result<haest_core::ToolOutput, haest_core::ToolError> {
        self.end.notify_one();
        self.exited.notified().await;
        Ok(haest_core::ToolOutput::text("ended"))
    }
}

/// Wakes `EndJob` when a job's end is heard.
struct Exited(Arc<Notify>);

impl JobEvents for Exited {
    fn on_exit(&self, _: &crate::Job) {
        self.0.notify_one();
    }
}

/// A subagent calls `name` (Bash or Monitor) with `input`, a job it
/// starts, then ends that job: whether its next step reads a notice that
/// holds `marker` ("told"), and whether the conversation was told anything.
async fn the_subagent_s_next_step(
    name: &str,
    input: serde_json::Value,
    marker: &'static str,
) -> (String, bool) {
    let (inbox, mut notices) = unbounded_channel::<String>();
    let jobs = JobHub::new(inbox);
    let (end, exited) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    jobs.set_events(Exited(exited.clone()));
    let end_job = EndJob {
        end: end.clone(),
        exited,
    };
    let tool = match name {
        "Monitor" => ToolRef::new(MonitorTool::new(jobs.clone())),
        _ => ToolRef::new(BashTool::new(
            BashOptions::default().with_jobs(jobs.clone()),
        )),
    };
    let host = Host {
        sub_tools: Some(Tools::from_iter([tool, ToolRef::new(end_job)])),
        ..Host::default()
    };
    let start = call("b", name, input);
    let told = move |req: &haest_core::ProviderRequest| {
        req.messages
            .iter()
            .any(|m| matches!(m, haest_core::Message::User(u) if u.content.contains(marker)))
    };
    let mut r = Rig::with_host(
        spawns(json!({"description": "build", "prompt": "p"}), "ok"),
        now(move |req, n| match n {
            0 => vec![start.clone()],
            1 => vec![call("e", "EndJob", json!({}))],
            _ if told(req) => say("told"),
            _ => say("never told"),
        }),
        caps(),
        host,
    );
    jobs.set_subagents(&r.hub);
    let gated = Arc::new(Gated {
        mem: MemFs::from_files([(Path::new("/p/a.txt"), "a")]),
        end,
    });
    r.adjust(move |d| d.with_workspace(gated.clone()));
    r.turn("go").await;
    let (answer, _) = r.tool_results().remove(0);
    (answer, notices.try_recv().is_ok())
}

/// What job b1's news holds: its id, in Claude Code's block (T172).
const JOB_B1: &str = "<task-notification>\n<task-id>b1</task-id>";

/// T83: a job a subagent started that ends while the subagent runs is told
/// to that subagent (its next step reads it), not to the conversation.
#[tokio::test(flavor = "current_thread")]
async fn a_job_that_ends_while_its_subagent_runs_is_told_to_that_subagent() {
    let bash = json!({"command": "make", "run_in_background": true});
    let (answer, main_told) = the_subagent_s_next_step("Bash", bash, JOB_B1).await;
    assert_eq!(answer, "told");
    assert!(!main_told, "the conversation is not told");
}

/// T81 review V11: a Monitor a subagent started tells that subagent its
/// lines and its end while it runs, not the conversation.
#[tokio::test(flavor = "current_thread")]
async fn a_monitor_a_subagent_started_tells_that_subagent() {
    let monitor = json!({"command": "make", "description": "build"});
    let (answer, main_told) = the_subagent_s_next_step("Monitor", monitor, JOB_B1).await;
    assert_eq!(answer, "told");
    assert!(!main_told, "the conversation is not told");
}
