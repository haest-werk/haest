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
    AssistantMessage, ChildEnv, LoopEvent, Provider, ProviderEvent, ProviderRequest,
    ProviderStream, ResolvedModel, StopReason, WorkspaceMode,
    provider::ModelError,
    testing::{ScriptedProvider, text_answer, tool_answer},
    workspace::{DetachedProcess, JobFiles, Workspace},
};
use haest_settings::{BuiltinTools, Settings};
use haest_workspace::RealWorkspace;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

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
    let ui = Arc::new(Recorded::default());
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings(dir), world).with_models(models);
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

/// The session file's records, as JSON.
fn records(dir: &Path, id: &str) -> Vec<Value> {
    let file = dir.join("data/sessions").join(format!("{id}.jsonl"));
    let text = std::fs::read_to_string(file).unwrap();
    text.lines()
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
/// records say started, each only while it is still the same process.
struct Reap {
    dir: PathBuf,
    id: String,
}

impl Drop for Reap {
    fn drop(&mut self) {
        let file = self
            .dir
            .join("data/sessions")
            .join(format!("{}.jsonl", self.id));
        let Ok(text) = std::fs::read_to_string(file) else {
            return;
        };
        let mut files = None;
        let mut started = Vec::new();
        for r in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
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
        let Some(detach) = RealWorkspace::new(ChildEnv::default()).detach() else {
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

    // KillShell's kill reaches the job another process started.
    assert!(jobs.kill("b1"));
    assert!(gone(pid).await, "the job runs on");
    let input = rt.next_agent_turn().expect("the suspended turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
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
        let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
        assert_eq!(end.error, None, "{end:?}");
    }
    let sent = format!("{:?}", second.requests());
    assert!(
        sent.contains(
            "Background job b1 exited with code 4 while this conversation was not running"
        ),
        "{sent}"
    );
    assert!(sent.contains("bye"), "{sent}");
    let infos = ui.infos();
    assert!(
        infos
            .iter()
            .any(|i| i.contains("b1 exited with code 4 while haest was not running")),
        "{infos:?}"
    );
    assert!(!files.exists(), "reported and recorded: its files go");
}
