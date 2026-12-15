//! T169: a job the model starts with `run_in_background`, in a conversation
//! as the runtime builds it. TaskStop stops it wherever there is a job hub,
//! subagents off too, and its start message says what the end of the run
//! does to it.

use std::{path::Path, sync::Arc};

use haest_core::{ChildEnv, ToolContext, ToolRef, WorkspaceMode, testing::ScriptedProvider};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::JobStatus;
use haest_workspace::RealWorkspace;
use serde_json::json;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// A conversation in `dir` with Bash on the real disk (so a job hub) and
/// subagents off, built as `opts` says; and a context for its tools.
async fn bash_alone(dir: &Path, opts: BuildOptions) -> (Runtime<Arc<Recorded>>, ToolContext) {
    let settings = Settings {
        agents: false,
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    };
    let model = ScriptedProvider::new([]);
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    let ui = Arc::new(Recorded::default());
    let rt = build(inputs, ui, Deny, opts).await.unwrap();
    let ctx = ToolContext::new(dir, RealWorkspace::new(std::env::vars().collect()));
    (rt, ctx)
}

/// Main's tool `name`, as the model is offered it.
fn tool(rt: &Runtime<Arc<Recorded>>, name: &str) -> Option<ToolRef> {
    let tools = rt.agent().deps().tools().callable();
    tools.iter().find(|t| t.name() == name).cloned()
}

/// Start `sleep 30` with `run_in_background`: what the model is told, and
/// the job's id.
async fn start_sleep(rt: &Runtime<Arc<Recorded>>, ctx: &ToolContext) -> (String, String) {
    let bash = tool(rt, "Bash").expect("Bash");
    let start = json!({"command": "sleep 30", "run_in_background": true});
    let out = bash.execute(start.as_object().unwrap().clone(), ctx).await;
    let id = rt.jobs().unwrap().running()[0].id.clone();
    (out.unwrap().content, id)
}

/// Before T169 a build with subagents off dropped the TaskStop it made for
/// its jobs (`BuiltinTool::of` had no word for it), so a job Bash started
/// could never be stopped, and eight of them refused a ninth for good.
#[tokio::test(flavor = "multi_thread")]
async fn with_agents_off_task_stop_is_offered_and_stops_a_background_job() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let (rt, ctx) = bash_alone(&dir, BuildOptions::default()).await;
    let stop = tool(&rt, "TaskStop").expect("TaskStop beside Bash, subagents off");
    // It names no subagent: there is none to stop.
    let said = format!(
        "{} {:?} {}",
        stop.description(),
        stop.prompt_guide(),
        stop.parameters()
    );
    assert!(!said.contains("subagent"), "{said}");
    let (started, id) = start_sleep(&rt, &ctx).await;
    assert!(started.contains("TaskStop"), "{started}");
    let input = json!({"task_id": id.clone()});
    let out = stop.execute(input.as_object().unwrap().clone(), &ctx).await;
    assert!(!out.unwrap().is_error);
    let job = rt.jobs().unwrap().get(&id).unwrap();
    assert_eq!(job.status, JobStatus::Killed);
    rt.shut_down().await;
}

/// The host that ends the run once nothing is due (`-p`) kills a job
/// started with `run_in_background` at that end, so its start message
/// promises no exit notice there and says how to wait for a result; the
/// host that serves on promises one. The model acts on the promise: told
/// it will hear of the exit, it ends its turn to wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_jobs_start_message_says_what_the_end_of_the_run_does_to_it() {
    for settles in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(tmp.path()).unwrap();
        let opts = BuildOptions::default().with_settles_when_idle(settles);
        let (rt, ctx) = bash_alone(&dir, opts).await;
        let (started, _) = start_sleep(&rt, &ctx).await;
        let promised = started.contains("told when it exits");
        assert_eq!(promised, !settles, "settles {settles}: {started}");
        let foreground = started.contains("foreground");
        assert_eq!(foreground, settles, "settles {settles}: {started}");
        rt.jobs().unwrap().kill_all();
        rt.shut_down().await;
    }
}
