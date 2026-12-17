//! A durable turn's background jobs in a built conversation on the real
//! disk: a turn suspended (a supervisor's SIGINT) leaves its jobs running,
//! and the resumed session takes them on again; a turn that ended takes its
//! jobs with it. Every test kills the jobs it started before it ends; a job
//! it misses runs a bounded command.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures::stream;
use haest_core::{
    AssistantMessage, ChildEnv, LoopEvent, Message, Provider, ProviderEvent, ProviderRequest,
    ProviderStream, ResolvedModel, StopReason, WorkspaceMode,
    provider::ModelError,
    testing::{Notified, ScriptedProvider, task_notifications, text_answer, tool_answer},
    workspace::{DetachedProcess, JobFiles, Workspace},
};
use haest_settings::{BuiltinTools, Settings};
use haest_workspace::RealWorkspace;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::agents::{Roles, say, spawn, suspended as members_suspended};
use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// [`job_wrapper`]'s whole path in this test binary.
const WRAPPER: &str = "tests::durable::jobs::job_wrapper";

/// Run as a durable job's wrapper, this test binary serves it here.
#[test]
fn job_wrapper() {
    haest_workspace::testing::serve_job_wrapper(WRAPPER);
}

/// This test binary as the job wrapper.
fn wrapper() -> haest_workspace::JobWrapper {
    haest_workspace::testing::job_wrapper(WRAPPER)
}

/// Every `<task-notification>` block (T172) in the user messages of the
/// last of `requests`, which holds the whole history.
fn notices(requests: &[ProviderRequest]) -> Vec<Notified> {
    let last = requests
        .last()
        .map(|r| r.messages.as_slice())
        .unwrap_or_default();
    let users = last.iter().filter_map(|m| match m {
        Message::User(u) => Some(task_notifications(&u.content)),
        _ => None,
    });
    users.flatten().collect()
}

/// A model that answers from `script` until its `stop_at`-th call (from
/// 0), which waits until the turn is stopped: a process stopped while the
/// model thinks.
#[derive(Clone)]
struct Stops {
    script: ScriptedProvider,
    stop_at: usize,
    calls: Arc<AtomicUsize>,
    asked: Arc<Notify>,
}

impl Stops {
    fn new(script: ScriptedProvider, stop_at: usize) -> Self {
        Self {
            script,
            stop_at,
            calls: Arc::default(),
            asked: Arc::default(),
        }
    }

    fn resolver(
        &self,
    ) -> impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static {
        let model = self.clone();
        move |_: &str| Ok(ResolvedModel::new(model.clone(), "m"))
    }
}

impl Provider for Stops {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if self.calls.fetch_add(1, Ordering::SeqCst) != self.stop_at {
            return self.script.stream(req);
        }
        self.asked.notify_one();
        let cancel = req.cancel.clone();
        Box::pin(stream::once(async move {
            cancel.cancelled().await;
            let mut stopped = AssistantMessage::start("scripted", "m");
            stopped.stop_reason = StopReason::Aborted;
            ProviderEvent::Done(stopped)
        }))
    }
}

/// Durable turns, real Bash with background jobs, in `dir`.
fn settings(dir: &Path) -> Settings {
    Settings {
        durable: true,
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    }
}

async fn built(
    dir: &Path,
    models: impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    built_with(settings(dir), models, resume).await
}

async fn built_with(
    settings: Settings,
    models: impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    let ui = Arc::new(Recorded::default());
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)])).with_job_wrapper(wrapper());
    let inputs = RuntimeInputs::new(settings, world).with_models(models);
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    let rt = build(inputs, ui.clone(), Deny, opts).await.unwrap();
    (rt, ui)
}

/// The model's call that starts `command` as a background job.
fn start(command: &str) -> haest_core::AssistantMessage {
    tool_answer(&[(
        "call-1",
        "Bash",
        json!({"command": command, "run_in_background": true}),
    )])
}

/// The records of the session file, then of its subagents' runs (each in
/// a file of its own), as JSON; a file not there has none.
fn records(dir: &Path, id: &str) -> Vec<Value> {
    let sessions = dir.join("data/sessions");
    let mut files = vec![sessions.join(format!("{id}.jsonl"))];
    if let Ok(runs) = std::fs::read_dir(sessions.join(format!("{id}.d/runs"))) {
        let mut runs: Vec<PathBuf> = runs.filter_map(|e| Some(e.ok()?.path())).collect();
        runs.sort();
        files.extend(runs);
    }
    let text: Vec<String> = files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .collect();
    text.iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The pid of the job the session's records say started.
fn job_pid(dir: &Path, id: &str) -> libc::pid_t {
    let started = records(dir, id).into_iter().find_map(|r| {
        let pid = &r["state"]["process"]["pid"];
        (r["state"]["job"] == "started").then(|| pid.as_i64())?
    });
    libc::pid_t::try_from(started.expect("no job started")).unwrap()
}

/// The files of the job the session's records say started.
fn job_dir(dir: &Path, id: &str) -> PathBuf {
    let files = records(dir, id).into_iter().find_map(|r| {
        let files = r["state"]["files"].as_str().map(PathBuf::from);
        (r["state"]["job"] == "starting").then_some(files)?
    });
    files.expect("no job starting")
}

#[expect(
    unsafe_code,
    reason = "kill(2) with signal 0 asks whether a pid lives; std cannot"
)]
fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Whether `pid` is gone within five seconds.
async fn gone(pid: libc::pid_t) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    !alive(pid)
}

/// Kills, when the test ends (passed or not), every job the session's
/// records (its subagents' too) say started, each only while it is still
/// the same process.
struct Reap {
    dir: PathBuf,
    id: String,
}

impl Drop for Reap {
    fn drop(&mut self) {
        let mut files = None;
        let mut started = Vec::new();
        for r in records(&self.dir, &self.id) {
            let state = &r["state"];
            if state["job"] == "starting" {
                files = serde_json::from_value::<JobFiles>(state["files"].clone()).ok();
            }
            if state["job"] == "started"
                && let (Ok(process), Some(files)) = (
                    serde_json::from_value::<DetachedProcess>(state["process"].clone()),
                    files.clone(),
                )
            {
                started.push((process, files));
            }
        }
        let ws = RealWorkspace::new(ChildEnv::default()).with_job_wrapper(wrapper());
        let Some(detach) = ws.detach() else {
            return;
        };
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                for (process, files) in &started {
                    detach.kill(process, files).await;
                }
            });
        });
    }
}

/// Run the turn of `rt` the model stops in, and suspend it once the model
/// is asked again, as a supervisor's SIGINT does.
async fn suspended(rt: &mut Runtime<Arc<Recorded>>, model: &Stops) {
    let control = rt.agent().control();
    let mut sink = |_: LoopEvent| {};
    let turn = rt.human_turn("start it", &mut sink);
    tokio::pin!(turn);
    tokio::select! {
        end = &mut turn => panic!("the turn ended: {end:?}"),
        () = model.asked.notified() => {}
    }
    control.suspend();
    let end = turn.await;
    assert_eq!(end.stop_reason, StopReason::Aborted);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_turns_job_runs_on_and_the_resumed_session_takes_it_on() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let first = Stops::new(
        ScriptedProvider::new([start("echo one; sleep 1; echo two; sleep 8")]),
        1,
    );
    let (mut rt, _) = built(&dir, first.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    suspended(&mut rt, &first).await;
    let stopped = rt.shut_down().await;
    assert_eq!(
        (stopped.jobs, stopped.released),
        (0, 1),
        "let go, not killed"
    );
    assert_eq!(
        rt.jobs().unwrap().watching(),
        0,
        "a watch still holds the session"
    );
    drop(rt);
    let pid = job_pid(&dir, &id);
    assert!(alive(pid), "the job runs on with haest gone");

    let second = ScriptedProvider::new([text_answer("on it")]);
    let (mut rt, ui) = built(&dir, second.resolver(), Resume::Id(id)).await;
    let jobs = rt.jobs().cloned().unwrap();
    let running: Vec<_> = jobs.running().into_iter().map(|j| j.id).collect();
    assert_eq!(running, ["b1"], "taken on again");
    let infos = ui.infos();
    assert!(
        infos
            .iter()
            .any(|i| i.contains("Background job b1 still runs")),
        "{infos:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !jobs.buffer("b1").is_some_and(|b| b.contains("two")) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(jobs.take("b1").unwrap().fresh, "one\ntwo\n");

    // TaskStop's kill reaches the job another process started.
    assert!(jobs.kill("b1"));
    assert!(gone(pid).await, "the job runs on");
    let input = rt.next_agent_turn().expect("the suspended turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let stopped = rt.shut_down().await;
    assert_eq!((stopped.jobs, stopped.released), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ended_takes_its_jobs_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let model = ScriptedProvider::new([start("sleep 8"), text_answer("started")]);
    let (mut rt, _) = built(&dir, model.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    let end = rt.human_turn("start it", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let pid = job_pid(&dir, &id);
    let stopped = rt.shut_down().await;
    assert_eq!((stopped.jobs, stopped.released), (1, 0));
    assert!(gone(pid).await, "the job runs on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_while_haest_was_gone_reaches_the_model_on_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let first = Stops::new(
        ScriptedProvider::new([start("sleep 1; echo bye; exit 4")]),
        1,
    );
    let (mut rt, _) = built(&dir, first.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    suspended(&mut rt, &first).await;
    assert_eq!(rt.shut_down().await.released, 1);
    drop(rt);
    let pid = job_pid(&dir, &id);
    let files = job_dir(&dir, &id);
    assert!(gone(pid).await, "the job never ended");
    assert!(files.join("exit").exists(), "it left its exit code");

    let second = ScriptedProvider::new([text_answer("on it"), text_answer("noted")]);
    let (mut rt, ui) = built(&dir, second.resolver(), Resume::Id(id)).await;
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
        assert_eq!(end.error, None, "{end:?}");
    }
    let told = notices(&second.requests());
    let b1 = told.iter().find(|n| n.task_id == "b1");
    let b1 = b1.unwrap_or_else(|| panic!("{told:?}"));
    assert_eq!(b1.status.as_deref(), Some("failed"), "{b1:?}");
    assert!(b1.summary.ends_with("failed with exit code 4"), "{b1:?}");
    assert!(b1.note.as_ref().is_some_and(|n| n.contains("not running")));
    assert!(b1.result.as_ref().is_some_and(|r| r.contains("bye")));
    let infos = ui.infos();
    assert!(
        infos
            .iter()
            .any(|i| i.contains("b1 exited with code 4 while haest was not running")),
        "{infos:?}"
    );
    // The notice held all it printed: taken in, its files go.
    let deadline = Instant::now() + Duration::from_secs(3);
    while files.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!files.exists(), "reported and taken in: its files go");
}

/// The notice of a job's end that main took in is told once: the next
/// process of the session does not tell it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_jobs_end_main_took_in_is_not_told_again_by_the_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let first = ScriptedProvider::new([
        start("echo done-42; exit 3"),
        text_answer("started"),
        text_answer("noted"),
        text_answer("noted"),
    ]);
    let (mut rt, _) = built(&dir, first.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    let end = rt.human_turn("start it", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let ended = |rt: &Runtime<Arc<Recorded>>| {
        let jobs = rt.jobs().unwrap();
        jobs.get("b1").is_some_and(|j| j.exit_code.is_some())
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ended(&rt) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Its end reaches main: steered into the turn, or a turn of its own.
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
        assert_eq!(end.error, None, "{end:?}");
    }
    let told = notices(&first.requests());
    assert!(
        told.iter().any(|n| n.task_id == "b1"
            && n.status.as_deref() == Some("failed")
            && n.summary.ends_with("failed with exit code 3")),
        "{told:?}"
    );
    rt.shut_down().await;
    drop(rt);

    let second = ScriptedProvider::new([text_answer("again?")]);
    let (mut rt, ui) = built(&dir, second.resolver(), Resume::Id(id)).await;
    let again = rt.next_agent_turn();
    assert_eq!(
        again,
        None,
        "the resume tells main again (the human hears {:?})",
        ui.infos()
    );
}

/// A subagent's job is a durable run's job as main's are: recorded in the
/// subagent's own run, it runs on when the turn is suspended, and the
/// resumed session takes it on again; the subagent, gone on, does not
/// start it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_job_runs_on_and_the_resumed_session_takes_it_on() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let with_agents = || Settings {
        agents: true,
        ..settings(&dir)
    };
    let first = Roles::new([spawn(false)], [Some(start("echo one; sleep 8")), None]);
    let (mut rt, _) = built_with(with_agents(), first.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    members_suspended(&mut rt, &first, 1).await;
    let stopped = rt.shut_down().await;
    assert_eq!(
        (stopped.jobs, stopped.released),
        (0, 1),
        "let go, not killed"
    );
    drop(rt);
    let own = dir.join(format!("data/sessions/{id}.d/runs/1%2Fscout-1.jsonl"));
    let own = std::fs::read_to_string(own).unwrap();
    assert!(
        own.lines().any(|l| l.contains("\"job\":\"started\"")),
        "recorded in the subagent's own run"
    );
    let pid = job_pid(&dir, &id);
    assert!(alive(pid), "the job runs on with haest gone");

    let main = [say("thanks"), say("noted"), say("noted")];
    let second = Roles::new(main, [say("started it")]);
    let (mut rt, ui) = built_with(with_agents(), second.resolver(), Resume::Id(id.clone())).await;
    let jobs = rt.jobs().cloned().unwrap();
    let running: Vec<_> = jobs.running().into_iter().map(|j| j.id).collect();
    assert_eq!(running, ["b1"], "taken on again");
    let infos = ui.infos();
    assert!(
        infos
            .iter()
            .any(|i| i.contains("Background job b1 still runs")),
        "{infos:?}"
    );
    assert!(jobs.kill("b1"));
    assert!(gone(pid).await, "the job runs on");
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
    }
    rt.shut_down().await;
    let starting = |r: &&Value| r["state"]["job"] == "starting";
    let started = records(&dir, &id).iter().filter(starting).count();
    assert_eq!(started, 1, "the subagent, gone on, starts it once");
}

/// T135: a resumed durable turn whose run started a background job that
/// still runs is not at a real end on a text reply: the job's end will
/// wake the conversation, so a model opted into the quiet nudge is not
/// nudged. (The job is the resumed turn's own, though another process
/// started it, and longer ago than the resume.)
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_turns_own_job_still_running_keeps_the_nudge_away() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    // Every Muse row opts in (PLAN D101); the scripted model answers it.
    let muse = || Settings {
        model_spec: "openrouter:meta/muse-ember".into(),
        ..settings(&dir)
    };
    let first = Stops::new(ScriptedProvider::new([start("sleep 20")]), 1);
    let (mut rt, _) = built_with(muse(), first.resolver(), Resume::New).await;
    let id = rt.session_id();
    let _reap = Reap {
        dir: dir.clone(),
        id: id.clone(),
    };
    suspended(&mut rt, &first).await;
    assert_eq!(rt.shut_down().await.released, 1);
    drop(rt);
    assert!(alive(job_pid(&dir, &id)), "the job runs on with haest gone");
    // haest is gone a while: the resume comes later than the job's start.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let second = ScriptedProvider::new([text_answer("Waiting on the job."), text_answer("")]);
    let (mut rt, _) = built_with(muse(), second.resolver(), Resume::Id(id)).await;
    let input = rt.next_agent_turn().expect("the suspended turn goes on");
    let mut guards = Vec::new();
    let end = rt
        .run(input.clone(), &mut |ev: LoopEvent| {
            if let LoopEvent::Guard { text } = ev {
                guards.push(text);
            }
        })
        .await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(second.requests().len(), 1, "nudged: {guards:?}");
    assert!(guards.is_empty(), "{guards:?}");
    rt.jobs().unwrap().kill_all();
    rt.shut_down().await;
}
