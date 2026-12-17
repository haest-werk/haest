use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use haest::{
    Message, StopReason, ToolResultMessage,
    core::fs::{Fs, MemFs},
    core::session::SessionRecord,
    runtime::{BuildOptions, RuntimeInputs, World, build},
    session::{Hub, SessionPrompter},
    settings::Settings,
};

use super::*;
use crate::term::TermUi;

/// A conversation whose session file is in `fs`, under `/data/sessions`:
/// its hooks, and that file.
async fn hooks_over(fs: &Arc<MemFs>) -> (RuntimeHooks, PathBuf) {
    let settings = Settings {
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_keys(|k: &str| (k == "OPENROUTER_API_KEY").then(|| "k".to_string()));
    let ui = TermUi::new(false);
    let asks = SessionPrompter::new(Hub::new("t"));
    let rt = build(inputs, ui, asks, BuildOptions::default())
        .await
        .unwrap();
    let file = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
    (rt.hooks().clone(), file)
}

/// A tool call's answer, as the session file records it.
fn answer(text: &str) -> SessionRecord {
    let result = ToolResultMessage {
        tool_call_id: "c".into(),
        tool_name: "Bash".into(),
        content: text.into(),
        is_error: true,
        media: vec![],
    };
    SessionRecord::Message {
        t: 1,
        n: None,
        message: Message::Tool(result),
    }
}

/// The second Ctrl+C exits promptly, but first the cancelled turn gets a
/// moment to answer its tool calls, and what the session writer holds lands.
#[tokio::test]
async fn the_second_ctrl_c_lands_the_turns_answers_before_haest_exits() {
    // Two answers the test writes: one held before the second Ctrl+C, one
    // the cancelled turn writes after it.
    const QUEUED: &str = "answer 1";
    const LATE: &str = "answer 2";
    let fs = Arc::new(MemFs::new());
    let (hooks, file) = hooks_over(&fs).await;
    hooks.append(&answer(QUEUED));
    let turn = hooks.clone();
    let ends = async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        turn.append(&answer(LATE));
    };
    wind_down(ends, &hooks, (None, None), false, Duration::from_secs(5)).await;
    let file = fs.read_to_string(&file).await.unwrap();
    assert!(file.contains(QUEUED) && file.contains(LATE), "{file}");

    let started = Instant::now();
    wind_down(
        std::future::pending(),
        &hooks,
        (None, None),
        false,
        Duration::from_millis(50),
    )
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a turn that never ends holds the exit only for the grace"
    );
}

/// [`job_wrapper`]'s whole path in this test binary.
const WRAPPER: &str = "run::interrupts::tests::job_wrapper";

/// Run as a durable job's wrapper, this test binary serves it here.
#[test]
fn job_wrapper() {
    haest::workspace::testing::serve_job_wrapper(WRAPPER);
}

/// A durable turn's job, started through Bash in `dir`: the hub, the
/// job's process and its files, as its call recorded them.
async fn durable_job(
    dir: &Path,
    call_id: &str,
    command: &str,
) -> (
    JobHub,
    haest::core::workspace::DetachRef,
    haest::core::workspace::DetachedProcess,
    haest::core::workspace::JobFiles,
) {
    use haest::{
        core::{
            ChildEnv, ToolContext,
            run::{MemoryRunStore, RunKey},
            tool::{JsonMap, Tool},
            workspace::Workspace,
        },
        tools::{BashOptions, BashTool, DurableJobs, NoInbox},
        workspace::RealWorkspace,
    };
    let jobs = JobHub::new(NoInbox);
    let lease = Duration::from_secs(5);
    jobs.set_durable(Some(DurableJobs::new(dir.join("jobs")).with_lease(lease)));
    let path = std::env::var("PATH").unwrap_or_default();
    let ws = RealWorkspace::new(ChildEnv::new([("PATH", path)]))
        .with_job_wrapper(haest::workspace::testing::job_wrapper(WRAPPER));
    let detach = ws.detach().unwrap();
    let (store, run) = (MemoryRunStore::new(), RunKey::new("s/1"));
    let ctx = ToolContext::new(dir, ws)
        .with_durable_run(run.clone(), store.clone())
        .with_tool_call_id(call_id);
    let bash = BashTool::new(BashOptions::default().with_jobs(jobs.clone()));
    let input = serde_json::json!({"command": command, "run_in_background": true});
    let input: JsonMap = serde_json::from_value(input).unwrap();
    bash.execute(input, &ctx).await.unwrap();
    let states: Vec<serde_json::Value> = (store.lines(&run).iter())
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|r| r["state"].clone())
        .collect();
    let of = |job: &str, field: &str| {
        let state = states.iter().find(|s| s["job"] == job).unwrap();
        state[field].clone()
    };
    let process = serde_json::from_value(of("started", "process")).unwrap();
    let files = serde_json::from_value(of("starting", "files")).unwrap();
    (jobs, detach, process, files)
}

/// The second Ctrl+C under a supervisor suspended the turn: a durable
/// turn's job runs on for the resume. At a terminal it ended the turn:
/// the job is killed.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_ctrl_c_lets_a_suspended_durable_turns_job_run_on() {
    use haest::core::workspace::DetachedState;

    let fs = Arc::new(MemFs::new());
    let (hooks, _) = hooks_over(&fs).await;
    let dir = std::env::temp_dir().join(format!("haest-wind-down-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let (jobs, detach, process, files) = durable_job(&dir, "c1", "sleep 20").await;
    wind_down(async {}, &hooks, (Some(&jobs), None), true, QUIT_GRACE).await;
    assert!(jobs.running().is_empty(), "let go");
    let state = detach.state(&process, &files).await;
    // This test's own job: killed while it is still the same process.
    detach.kill(&process, &files).await;
    assert_eq!(state, DetachedState::Running, "it runs on");

    let (jobs, detach, process, files) = durable_job(&dir, "c2", "sleep 20").await;
    wind_down(async {}, &hooks, (Some(&jobs), None), false, QUIT_GRACE).await;
    let killed = detach.kill(&process, &files).await;
    assert!(!killed, "killed by the second Ctrl+C already");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Main's first model call starts a background subagent, its next one
/// answers; the subagent's model call waits until it is stopped.
#[derive(Clone, Default)]
struct Spawner(Arc<std::sync::atomic::AtomicUsize>);

impl haest::core::Provider for Spawner {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: haest::core::ProviderRequest) -> haest::core::ProviderStream {
        use haest::core::{AssistantMessage, AssistantPart, ToolCall};
        use std::sync::atomic::Ordering;
        let sub = req.system.contains("# You are a subagent");
        let first = !sub && self.0.fetch_add(1, Ordering::SeqCst) == 0;
        let cancel = req.cancel.clone();
        haest::core::answer_stream(move |_| async move {
            let mut m = AssistantMessage::start("scripted", "m");
            if sub {
                cancel.cancelled().await;
                m.stop_reason = StopReason::Aborted;
            } else if first {
                let input = serde_json::json!({"description": "scout", "prompt": "find it", "run_in_background": true});
                m.content.push(AssistantPart::ToolCall(ToolCall {
                    id: "call-1".into(),
                    name: "Agent".into(),
                    input: input.as_object().cloned().unwrap_or_default(),
                }));
                m.stop_reason = StopReason::ToolUse;
            } else {
                m.content.push(AssistantPart::text("carry on"));
            }
            m
        })
    }
}

/// The second Ctrl+C at a terminal ended the turn: its durable
/// background subagent is done with (noted handed in the session file
/// before haest exits), so no resume takes it on again.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_ctrl_c_after_an_ended_turn_is_done_with_its_subagents() {
    use haest::{core::LoopEvent, core::ResolvedModel, settings::BuiltinTools};

    let fs = Arc::new(MemFs::new());
    let settings = Settings {
        durable: true,
        agents: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let model = Spawner::default();
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
    let asks = SessionPrompter::new(Hub::new("t"));
    let mut rt = build(inputs, TermUi::new(false), asks, BuildOptions::default())
        .await
        .unwrap();
    let file = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let agents = rt.subagents().clone();
    let at = Instant::now();
    while agents.running().is_empty() && at.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(agents.running(), ["scout-1"]);

    wind_down(
        async {},
        rt.hooks(),
        (None, Some(&agents)),
        false,
        QUIT_GRACE,
    )
    .await;
    let text = fs.read_to_string(&file).await.unwrap();
    assert!(text.contains(r#""agent":"handed""#), "{text}");
}
