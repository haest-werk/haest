//! A durable run's jobs over the real workspace: real detached processes.
//! Every test kills, when it ends (passed or not), the jobs its records say
//! it started, each only while it is still the same process; and its jobs
//! have a short lease, so even a process this misses ends on its own.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use haest_core::{
    fs::FsRef,
    run::{MemoryRunStore, RunKey, RunStoreRef, ToolRecord},
    session::SessionRecord,
    testing::{Notified, mkfifo, task_notifications, waiting_at},
    tool::{JsonMap, ResumeCall, Tool, ToolContext},
    workspace::{
        DetachRef, DetachedProcess, DetachedState, ExecOptions, ExecResult, JobFiles, OutputChunks,
        Workspace, WorkspaceMode, WorkspaceRef,
    },
};
use haest_workspace::RealWorkspace;
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::{JobEnd, JobRecord, JobStart, whole_chars};
use crate::{
    BashOptions, BashTool, DurableJobs, JobHub, JobStatus, NewJob,
    jobs::tests::{HANG_MS, alive, gone, until, wait_for},
};

mod cut;
mod during;
mod newer;
mod resumed_text;
mod scripted;
mod yielded;

/// The lease of a test's jobs: one that leaks ends within seconds.
const LEASE: Duration = Duration::from_secs(5);

/// [`job_wrapper`]'s whole path in this test binary.
const WRAPPER: &str = "jobs::durable::tests::job_wrapper";

/// Run as a durable job's wrapper, this test binary serves it here.
#[test]
fn job_wrapper() {
    haest_workspace::testing::serve_job_wrapper(WRAPPER);
}

/// A conversation's durable run, its job hub and its records.
struct Rig {
    hub: JobHub,
    notices: UnboundedReceiver<String>,
    store: MemoryRunStore,
    run: RunKey,
    jobs_dir: PathBuf,
    dir: PathBuf,
    workspace: WorkspaceRef,
    _tmp: tempfile::TempDir,
}

impl Rig {
    fn new(lease: Duration) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(tmp.path()).unwrap();
        let jobs_dir = dir.join("store/jobs");
        let (hub, notices) = hub(&jobs_dir, lease);
        Self {
            hub,
            notices,
            store: MemoryRunStore::new(),
            run: RunKey::new("s1/1"),
            jobs_dir,
            workspace: RealWorkspace::new(std::env::vars().collect())
                .with_job_wrapper(haest_workspace::testing::job_wrapper(WRAPPER))
                .into(),
            dir,
            _tmp: tmp,
        }
    }

    /// Call `call_id` of the durable run.
    fn call(&self, call_id: &str) -> ToolContext {
        ToolContext::new(&self.dir, self.workspace.clone())
            .with_durable_run(self.run.clone(), self.store.clone())
            .with_tool_call_id(call_id)
    }

    /// A call outside any durable run.
    fn plain(&self) -> ToolContext {
        ToolContext::new(&self.dir, self.workspace.clone()).with_tool_call_id("plain")
    }

    /// Every tool record the run's calls wrote, in order.
    fn records(&self) -> Vec<ToolRecord> {
        self.store
            .lines(&self.run)
            .iter()
            .filter_map(|line| match serde_json::from_str(line) {
                Ok(SessionRecord::ToolState {
                    key,
                    call_id,
                    state,
                    ..
                }) => Some(ToolRecord::new(key, call_id, state)),
                _ => None,
            })
            .collect()
    }

    fn job_records(&self) -> Vec<JobRecord> {
        let records = self.records();
        records.iter().filter_map(|r| r.read().ok()).collect()
    }

    /// The first job's start and process, as recorded.
    fn first_job(&self) -> (JobStart, DetachedProcess) {
        let records = self.job_records();
        let start = records.iter().find_map(|r| match r {
            JobRecord::Starting(s) => Some(s.clone()),
            _ => None,
        });
        let process = records.iter().find_map(|r| match r {
            JobRecord::Started { process } => Some(process.clone()),
            _ => None,
        });
        (start.unwrap(), process.unwrap())
    }

    async fn launch(&self, command: &str, call_id: &str) -> crate::Job {
        let ctx = self.call(call_id);
        self.hub.launch(NewJob::new(command), &ctx).await.unwrap()
    }

    /// The next notice to the model, within [`HANG_MS`].
    async fn notice(notices: &mut UnboundedReceiver<String>) -> String {
        tokio::time::timeout(Duration::from_millis(HANG_MS), notices.recv())
            .await
            .expect("no notice came")
            .expect("the inbox closed")
    }

    /// The one `<task-notification>` block `notice` is (T172).
    fn block(notice: &str) -> Notified {
        let [n] = task_notifications(notice)
            .try_into()
            .unwrap_or_else(|_| panic!("one block: {notice}"));
        n
    }

    async fn adopt(&self, hub: &JobHub, records: &[ToolRecord]) -> crate::Adopted {
        let store = RunStoreRef::new(self.store.clone());
        hub.adopt(records, &self.workspace, &store).await
    }

    /// How the first job stands, by its recorded process and files.
    async fn state(&self) -> DetachedState {
        let (start, process) = self.first_job();
        let detach = self.workspace.detach().unwrap();
        detach.state(&process, &start.files).await
    }
}

/// A hub whose durable jobs go under `dir`, and its inbox's notices.
fn hub(dir: &std::path::Path, lease: Duration) -> (JobHub, UnboundedReceiver<String>) {
    let (tx, notices) = unbounded_channel();
    let hub = JobHub::new(tx);
    hub.set_durable(Some(DurableJobs::new(dir).with_lease(lease)));
    (hub, notices)
}

/// Every job the run's records say started is killed, while it is still
/// the same process.
impl Drop for Rig {
    fn drop(&mut self) {
        let Some(detach) = self.workspace.detach() else {
            return;
        };
        let records = self.records();
        let mut files: Option<JobFiles> = None;
        let mut started = Vec::new();
        for r in &records {
            match r.read::<JobRecord>() {
                Ok(JobRecord::Starting(s)) => files = Some(s.files),
                Ok(JobRecord::Started { process }) => {
                    if let Some(files) = files.clone() {
                        started.push((process, files));
                    }
                }
                _ => {}
            }
        }
        // On a runtime of its own, so a test on any runtime (one whose
        // clock is paused too) can drop it.
        std::thread::scope(|s| {
            s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async {
                    for (process, files) in &started {
                        detach.kill(process, files).await;
                    }
                });
            });
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_durable_runs_job_goes_to_a_file_and_is_recorded_before_it_is_reported() {
    let mut rig = Rig::new(LEASE);
    let bash = BashTool::new(BashOptions::default().with_jobs(rig.hub.clone()));
    let ctx = rig.call("call-1");
    let input: JsonMap = serde_json::from_value(json!({
        "command": "echo hi; sleep 0.3; echo bye",
        "run_in_background": true
    }))
    .unwrap();
    let out = bash.execute(input, &ctx).await.unwrap();
    assert!(
        out.content.starts_with("Started background job b1."),
        "{}",
        out.content
    );
    // Recorded before Bash answered: which job, and which process runs it.
    let (start, process) = rig.first_job();
    assert_eq!((start.id.as_str(), start.run.as_str()), ("b1", "s1/1"));
    assert_eq!(start.command, "echo hi; sleep 0.3; echo bye");
    let dir = rig.jobs_dir.join(ctx.effect_key().unwrap().as_str());
    assert_eq!(start.files.dir(), dir);
    assert!(process.pid > 0);
    assert!(start.files.output().exists(), "its output goes to a file");

    let notice = Rig::block(&Rig::notice(&mut rig.notices).await);
    assert_eq!(
        (notice.task_id.as_str(), notice.status.as_deref()),
        ("b1", Some("completed"))
    );
    assert_eq!(rig.hub.take("b1").unwrap().fresh, "hi\nbye\n");
    let ended = rig.job_records().into_iter().find_map(|r| match r {
        JobRecord::Ended { end } => Some(end),
        _ => None,
    });
    assert_eq!(
        ended,
        Some(JobEnd::Exited { code: 0 }),
        "its end is recorded"
    );
    until(HANG_MS, || !dir.exists()).await;
    assert!(
        !dir.exists(),
        "its files go once its end is recorded and read"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_outside_a_durable_run_runs_on_pipes_as_ever() {
    let mut rig = Rig::new(LEASE);
    let job = (rig.hub.launch(NewJob::new("echo plain"), &rig.plain()))
        .await
        .unwrap();
    let notice = Rig::notice(&mut rig.notices).await;
    assert!(notice.contains(&job.id));
    assert_eq!(rig.hub.take(&job.id).unwrap().fresh, "plain\n");
    assert!(rig.records().is_empty(), "nothing recorded");
    assert!(!rig.jobs_dir.exists(), "no file");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_with_no_durable_files_starts_a_durable_runs_job_on_pipes() {
    let rig = Rig::new(LEASE);
    rig.hub.set_durable(None);
    let job = rig.launch("echo piped", "call-1").await;
    until(HANG_MS, || {
        rig.hub.get(&job.id).is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    assert_eq!(rig.hub.take(&job.id).unwrap().fresh, "piped\n");
    assert!(rig.records().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_let_go_runs_on_and_a_new_hub_takes_it_on_where_the_model_read_to() {
    let rig = Rig::new(LEASE);
    // The job prints "two" only once the test lets it, so what the model
    // has read is "one" however slow the machine is.
    let gates = Gates::new(&rig.dir, &["go1"]);
    rig.launch("echo one; read -r _ < go1; echo two; sleep 30", "call-1")
        .await;
    wait_for("the job's first line in the hub", || {
        rig.hub.buffer("b1").is_some_and(|b| b.contains("one"))
    })
    .await;
    assert_eq!(rig.hub.take("b1").unwrap().fresh, "one\n");
    // A job on pipes in the same hub cannot run on: it is killed.
    let piped = rig
        .hub
        .start(NewJob::new("sleep 30"), &rig.plain())
        .unwrap();

    let released = rig.hub.release_all();
    assert_eq!(
        released.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(),
        ["b1"]
    );
    assert!(rig.hub.running().is_empty());
    assert_eq!(rig.hub.get(&piped.id).unwrap().status, JobStatus::Killed);
    assert!(rig.hub.get("b1").is_none(), "let go: no longer this hub's");
    let (start, process) = rig.first_job();
    // Let go, it prints on: "two" lands in its file with no hub to read it.
    gates.open("go1").await;
    let output = start.files.output();
    wait_for("the let-go job's second line in its file", || {
        std::fs::read_to_string(&output).is_ok_and(|s| s.contains("two"))
    })
    .await;
    assert_eq!(rig.state().await, DetachedState::Running, "it runs on");

    // Another process's hub, from the run's records.
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert_eq!(adopted.running.len(), 1);
    assert!(adopted.ended.is_empty());
    let taken = again.take("b1").unwrap();
    assert_eq!(taken.fresh, "two\n", "only what the model had not read");
    assert_eq!(taken.job.status, JobStatus::Running);
    assert!(
        notices.try_recv().is_err(),
        "a running job says nothing yet"
    );
    // A new job follows the adopted one's id.
    let next = again.launch(NewJob::new("true"), &rig.call("call-2")).await;
    assert_eq!(next.unwrap().id, "b2");

    // KillShell through the new hub takes its whole group.
    assert!(again.kill("b1"));
    wait_for("the killed job's exit in the new hub", || {
        again.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    assert_eq!(again.get("b1").unwrap().exit_code, Some(128 + 9));
    assert!(gone(process.pid as i32).await, "the job's shell runs on");
    let ends: Vec<_> = (rig.job_records().into_iter())
        .filter_map(|r| match r {
            JobRecord::Ended { end } => Some(end),
            _ => None,
        })
        .collect();
    assert!(ends.contains(&JobEnd::Killed), "{ends:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_while_nothing_held_it_is_reported_with_its_exit_and_output() {
    let rig = Rig::new(LEASE);
    rig.launch("echo out; sleep 0.3; exit 3", "call-1").await;
    rig.hub.release_all();
    let (start, _) = rig.first_job();
    let deadline = Instant::now() + Duration::from_millis(HANG_MS);
    while rig.state().await == DetachedState::Running && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(rig.state().await, DetachedState::Exited(3));

    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert_eq!(adopted.ended.len(), 1);
    let job = &adopted.ended[0];
    assert_eq!((job.status, job.exit_code), (JobStatus::Exited, Some(3)));
    let notice = Rig::notice(&mut notices).await;
    let told = Rig::block(&notice);
    assert_eq!(
        (told.task_id.as_str(), told.status.as_deref()),
        ("b1", Some("failed"))
    );
    assert!(told.summary.ends_with("exit code 3"), "{notice}");
    assert!(told.note.unwrap().contains("not running"), "{notice}");
    assert!(told.result.unwrap().ends_with("out\n"), "{notice}");
    assert!(start.files.dir().exists(), "kept till the model has it");
    // Main took the notice in: it held all the job printed.
    again.taken_in(&notice);
    until(HANG_MS, || !start.files.dir().exists()).await;
    assert!(
        !start.files.dir().exists(),
        "reported whole and taken in: its files go"
    );
    assert_eq!(again.take("b1").unwrap().fresh, "out\n");
    // Told once: a third process leaves it.
    let (third, mut told) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&third, &rig.records()).await;
    assert!(adopted.ended.is_empty() && adopted.running.is_empty());
    assert!(told.try_recv().is_err());
    let next = third.launch(NewJob::new("true"), &rig.call("call-2")).await;
    assert_eq!(next.unwrap().id, "b2", "its id stays taken");
}

/// A job that ended while nothing held it, having printed more than its
/// notice shows: its files stay until take read the rest, so a stop
/// before that leaves the job known to the next process.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_away_printing_more_than_its_notice_shows_keeps_its_files_till_read() {
    let rig = Rig::new(LEASE);
    rig.launch(
        "head -c 5000 /dev/zero | tr '\\0' x; echo; exit 3",
        "call-1",
    )
    .await;
    rig.hub.release_all();
    let (start, _) = rig.first_job();
    let deadline = Instant::now() + Duration::from_millis(HANG_MS);
    while rig.state().await == DetachedState::Running && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(rig.state().await, DetachedState::Exited(3));

    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    assert_eq!(rig.adopt(&again, &rig.records()).await.ended.len(), 1);
    let notice = Rig::notice(&mut notices).await;
    assert!(notice.contains("The end of what it printed"), "{notice}");
    again.taken_in(&notice);
    until(HANG_MS, || {
        rig.job_records()
            .iter()
            .any(|r| matches!(r, JobRecord::Told))
    })
    .await;
    assert!(
        start.files.dir().exists(),
        "not all of it read: its files stay"
    );
    // Stopped before take: the next process still knows it, silently.
    let (third, mut told) = hub(&rig.jobs_dir, LEASE);
    rig.adopt(&third, &rig.records()).await;
    assert!(told.try_recv().is_err(), "told once");
    let taken = third.take("b1").unwrap();
    assert_eq!(taken.fresh.len(), 5001);
    assert_eq!(taken.job.exit_code, Some(3));
    until(HANG_MS, || !start.files.dir().exists()).await;
    assert!(!start.files.dir().exists(), "read: its files go");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_gone_without_a_word_is_reported_as_not_known() {
    let rig = Rig::new(LEASE);
    rig.launch("sleep 30", "call-1").await;
    rig.hub.release_all();
    let (_, process) = rig.first_job();
    kill_group(process.pid as i32);
    assert!(gone(process.pid as i32).await);

    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    let job = &adopted.ended[0];
    assert_eq!((job.status, job.exit_code), (JobStatus::Lost, Some(-1)));
    let notice = Rig::notice(&mut notices).await;
    let told = Rig::block(&notice);
    assert_eq!(told.status.as_deref(), Some("failed"), "{notice}");
    assert!(told.summary.contains("not known"), "{notice}");
    assert!(told.note.unwrap().contains("not running"), "{notice}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_process_whose_start_differs_is_never_taken_for_the_job() {
    let rig = Rig::new(LEASE);
    rig.launch("sleep 30", "call-1").await;
    rig.hub.release_all();
    let (_, process) = rig.first_job();
    // The records as they would read had the system given the job's pid to
    // another process since: the same pid, another start.
    let forged: Vec<ToolRecord> = (rig.records().into_iter())
        .map(|r| match r.read::<JobRecord>() {
            Ok(JobRecord::Started { process }) => {
                let other = DetachedProcess::new(process.pid, "another start");
                let state = serde_json::to_value(JobRecord::Started { process: other }).unwrap();
                ToolRecord::new(r.key, r.call_id, state)
            }
            _ => r,
        })
        .collect();
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &forged).await;
    assert!(adopted.running.is_empty(), "not re-attached");
    assert_eq!(adopted.ended[0].status, JobStatus::Lost);
    assert!(Rig::notice(&mut notices).await.contains("not known"));
    assert!(!again.kill("b1"), "nothing to kill");
    assert!(alive(process.pid as i32), "the other process was signalled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_cut_off_is_reported_as_not_known_and_its_call_answers_so() {
    let rig = Rig::new(LEASE);
    let ctx = rig.call("call-1");
    let start = JobRecord::Starting(JobStart {
        id: "b4".into(),
        command: "make serve".into(),
        description: "serve".into(),
        files: JobFiles::new(rig.jobs_dir.join("cut-off")),
        run: rig.run.clone(),
        timeout_ms: None,
        cwd: "/w".into(),
    });
    let records = [ToolRecord::new(
        ctx.effect_key().unwrap(),
        "call-1",
        serde_json::to_value(&start).unwrap(),
    )];
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &records).await;
    assert_eq!(adopted.ended[0].status, JobStatus::Lost);
    let notice = Rig::notice(&mut notices).await;
    let told = Rig::block(&notice);
    assert_eq!(
        (told.task_id.as_str(), told.status.as_deref()),
        ("b4", Some("failed"))
    );
    let note = told.note.unwrap();
    assert!(note.contains("haest stopped while starting it"), "{notice}");
    assert!(note.contains("whether it ran is not known"), "{notice}");
    // The Bash call itself, resumed, says the same.
    let bash = BashTool::new(BashOptions::default().with_jobs(again.clone()));
    let call = haest_core::ToolCall {
        id: "call-1".into(),
        name: "Bash".into(),
        input: JsonMap::new(),
    };
    match bash.on_resume_call(&call, &records).unwrap() {
        ResumeCall::Answer(out) => {
            assert!(out.is_error);
            assert!(out.content.contains("was being started"), "{}", out.content);
        }
        other => panic!("{other:?}"),
    }
    let next = again.launch(NewJob::new("true"), &rig.call("call-2")).await;
    assert_eq!(next.unwrap().id, "b5");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bash_call_that_started_a_job_answers_from_its_records_on_resume() {
    let rig = Rig::new(LEASE);
    rig.launch("sleep 30", "call-1").await;
    let records = rig.records();
    let bash = BashTool::new(BashOptions::default().with_jobs(rig.hub.clone()));
    let call = haest_core::ToolCall {
        id: "call-1".into(),
        name: "Bash".into(),
        input: JsonMap::new(),
    };
    match bash.on_resume_call(&call, &records).unwrap() {
        ResumeCall::Answer(out) => {
            assert!(!out.is_error);
            assert!(
                out.content.starts_with("Started background job b1."),
                "{}",
                out.content
            );
            // T168: no TaskStop offered, none named.
            assert!(!out.content.contains("TaskStop"), "{}", out.content);
        }
        other => panic!("{other:?}"),
    }
    let ran = bash.on_resume_call(&call, &[]).unwrap();
    assert!(
        matches!(ran, ResumeCall::Report),
        "a command in the foreground: {ran:?}"
    );
    rig.hub.kill_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_nothing_holds_kills_itself_when_its_lease_runs_out() {
    let rig = Rig::new(Duration::from_secs(2));
    rig.launch("sleep 60", "call-1").await;
    rig.hub.release_all();
    let deadline = Instant::now() + Duration::from_millis(HANG_MS);
    while rig.state().await == DetachedState::Running && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(rig.state().await, DetachedState::Expired);
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert_eq!(adopted.ended[0].status, JobStatus::Expired);
    assert!(Rig::notice(&mut notices).await.contains("lease ran out"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watched_job_is_held_past_its_lease() {
    let mut rig = Rig::new(Duration::from_secs(2));
    rig.launch("sleep 4; echo held", "call-1").await;
    let notice = Rig::block(&Rig::notice(&mut rig.notices).await);
    assert_eq!(notice.status.as_deref(), Some("completed"), "{notice:?}");
    assert_eq!(rig.hub.take("b1").unwrap().fresh, "held\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kill_stops_a_job_that_prints_without_end() {
    // The 4 s lease bounds the test: a job the hub lost hold of ends then.
    let rig = Rig::new(Duration::from_secs(4));
    rig.launch("yes", "call-1").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (start, process) = rig.first_job();
    let asked = Instant::now();
    assert!(rig.hub.kill("b1"));
    // haest-runtime's kill_jobs waits 3 s for the jobs, then haest exits.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let ran_on = alive(process.pid as i32);
    until(20_000, || !alive(process.pid as i32)).await;
    let how = std::fs::read_to_string(start.files.exit()).unwrap_or_default();
    assert!(
        !ran_on,
        "3.5 s after the kill the job still printed; it was gone after {:?}, its exit file said {how:?}",
        asked.elapsed()
    );
}

/// A workspace whose detached jobs print without end, faster than any
/// read: every read hands back all it is asked for, and the file grows by
/// 10 MB at each look. Nothing runs; its kill and its lease are counted.
mod endless {
    use std::{
        io,
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use async_trait::async_trait;
    use haest_core::workspace::{Detach, DetachedProcess, DetachedState, JobFiles};

    #[derive(Clone, Default)]
    pub(super) struct Endless {
        size: Arc<AtomicU64>,
        holds: Arc<AtomicUsize>,
        killed: Arc<AtomicBool>,
    }

    impl Endless {
        pub(super) fn holds(&self) -> usize {
            self.holds.load(Ordering::SeqCst)
        }
        pub(super) fn killed(&self) -> bool {
            self.killed.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl Detach for Endless {
        async fn start(
            &self,
            _command: &str,
            _cwd: &Path,
            _files: &JobFiles,
            _lease: Duration,
        ) -> io::Result<DetachedProcess> {
            Ok(DetachedProcess::new(4_000_000, "endless"))
        }
        async fn state(&self, _: &DetachedProcess, _: &JobFiles) -> DetachedState {
            if self.killed() {
                DetachedState::Killed
            } else {
                DetachedState::Running
            }
        }
        async fn kill(&self, _: &DetachedProcess, _: &JobFiles) -> bool {
            !self.killed.swap(true, Ordering::SeqCst)
        }
        async fn read(&self, _: &JobFiles, _from: u64, max: usize) -> io::Result<Vec<u8>> {
            tokio::task::yield_now().await;
            Ok(vec![b'y'; max])
        }
        async fn size(&self, _: &JobFiles) -> io::Result<u64> {
            tokio::task::yield_now().await;
            Ok(self.size.fetch_add(10_000_000, Ordering::SeqCst) + 10_000_000)
        }
        async fn hold(&self, _: &JobFiles) -> io::Result<()> {
            self.holds.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        async fn remove(&self, _: &JobFiles) -> io::Result<()> {
            Ok(())
        }
    }
}

/// The real workspace, its detached jobs another [`Detach`](haest_core::workspace::Detach)'s.
struct With(WorkspaceRef, DetachRef);

#[async_trait::async_trait]
impl Workspace for With {
    fn mode(&self) -> WorkspaceMode {
        self.0.mode()
    }
    fn fs(&self) -> FsRef {
        self.0.fs()
    }
    async fn shell(&self, command: &str, opts: ExecOptions) -> ExecResult {
        self.0.shell(command, opts).await
    }
    async fn shell_streaming(
        &self,
        command: &str,
        opts: ExecOptions,
        on_output: OutputChunks,
    ) -> ExecResult {
        self.0.shell_streaming(command, opts, on_output).await
    }
    async fn run(&self, argv: &[String], opts: ExecOptions) -> ExecResult {
        self.0.run(argv, opts).await
    }
    fn prompt_note(&self) -> String {
        String::new()
    }
    fn detach(&self) -> Option<DetachRef> {
        Some(self.1.clone())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_behind_a_job_that_prints_without_end_renews_its_lease_and_hears_a_kill() {
    let rig = Rig::new(Duration::from_secs(4));
    let fake = endless::Endless::default();
    let ws = With(rig.workspace.clone(), DetachRef::new(fake.clone()));
    let ctx = ToolContext::new(&rig.dir, ws)
        .with_durable_run(rig.run.clone(), rig.store.clone())
        .with_tool_call_id("call-1");
    rig.hub.launch(NewJob::new("yes"), &ctx).await.unwrap();
    // A watch renews every second for a 4 s lease.
    until(HANG_MS, || fake.holds() >= 2).await;
    assert!(
        fake.holds() >= 2,
        "the lease was renewed {} times",
        fake.holds()
    );
    assert!(rig.hub.kill("b1"));
    until(HANG_MS, || fake.killed()).await;
    assert!(fake.killed(), "the kill never reached the job");
    until(HANG_MS, || {
        rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let taken = rig.hub.take("b1").unwrap();
    assert!(
        taken.fresh.len() <= crate::jobs::MAX_BUFFER,
        "{}",
        taken.fresh.len()
    );
    assert!(taken.missed > 0, "what it skipped is said");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kill_reaches_a_job_that_prints_faster_than_it_is_read() {
    let rig = Rig::new(Duration::from_secs(30));
    rig.launch("head -c 600000000 /dev/zero; sleep 25", "call-1")
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_, process) = rig.first_job();
    let asked = Instant::now();
    assert!(rig.hub.kill("b1"));
    until(25_000, || !alive(process.pid as i32)).await;
    let took = asked.elapsed();
    // What this shows: the kill does not wait out the job's `sleep 25`.
    // 5 s is far below that and leaves room for a loaded machine (a 1 s
    // budget once failed at 1.02 s under a full test run).
    assert!(
        took < Duration::from_secs(5),
        "the kill took {took:?} to reach the job"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_before_a_stop_is_still_known_after_the_resume() {
    let rig = Rig::new(LEASE);
    rig.launch("echo result-42; exit 3", "call-1").await;
    until(HANG_MS, || {
        rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let (start, _) = rig.first_job();
    // The turn is suspended before the model read it, and haest stops.
    rig.hub.release_all();
    let (again, _notices) = hub(&rig.jobs_dir, LEASE);
    rig.adopt(&again, &rig.records()).await;
    let read = again.take("b1");
    assert_eq!(
        read.as_ref().map(|t| (t.fresh.as_str(), t.job.exit_code)),
        Some(("result-42\n", Some(3))),
        "take no longer knows b1; its output file is {}",
        if start.files.output().exists() {
            "kept"
        } else {
            "deleted"
        }
    );
    // Read now: its files go.
    until(HANG_MS, || !start.files.dir().exists()).await;
    assert!(!start.files.dir().exists(), "read, its files stay");
    let (third, _told) = hub(&rig.jobs_dir, LEASE);
    rig.adopt(&third, &rig.records()).await;
    assert!(
        third.get("b1").is_none(),
        "read once: a third process leaves it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adopted_job_is_held_from_the_moment_it_is_adopted() {
    // The watchdog looks every second; a watch renews every 2 s.
    let lease = Duration::from_secs(8);
    let rig = Rig::new(lease);
    rig.launch("sleep 40", "call-1").await;
    rig.hub.release_all();
    // Adopted a second before the lease runs out: a watch's first renewal
    // two seconds on comes too late.
    tokio::time::sleep(Duration::from_millis(7500)).await;
    assert_eq!(
        rig.state().await,
        DetachedState::Running,
        "still within its lease"
    );
    let (again, mut notices) = hub(&rig.jobs_dir, lease);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert_eq!(adopted.running.len(), 1, "adopted as running");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let job = again.get("b1").unwrap();
    let notice = notices.try_recv().unwrap_or_default();
    assert_eq!(
        job.status,
        JobStatus::Running,
        "a job a process held was killed by its lease; the model was told: {notice}"
    );
    again.kill_all();
}

/// A run store whose first `after` flushes land and whose later ones never
/// return: a start cut off part way.
mod hangs {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use async_trait::async_trait;
    use haest_core::{
        run::{MemoryRunStore, ReplayedRun, RunKey, RunStore},
        session::{SessionRecord, SessionSink, SessionSinkRef},
    };

    #[derive(Clone)]
    pub(super) struct Hangs {
        pub(super) inner: MemoryRunStore,
        pub(super) flushes: Arc<AtomicUsize>,
        pub(super) after: usize,
    }

    struct Sink(SessionSinkRef, Hangs);

    #[async_trait]
    impl SessionSink for Sink {
        fn append(&self, record: &SessionRecord) {
            self.0.append(record);
        }
        async fn flush(&self) -> std::io::Result<()> {
            if self.1.flushes.fetch_add(1, Ordering::SeqCst) >= self.1.after {
                std::future::pending::<()>().await;
            }
            self.0.flush().await
        }
    }

    #[async_trait]
    impl RunStore for Hangs {
        fn sink(&self, key: &RunKey) -> SessionSinkRef {
            SessionSinkRef::new(Sink(self.inner.sink(key), self.clone()))
        }
        async fn load(&self, key: &RunKey) -> std::io::Result<Option<ReplayedRun>> {
            self.inner.load(key).await
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_dropped_part_way_leaves_no_job_the_hub_cannot_kill() {
    let rig = Rig::new(Duration::from_secs(20));
    let hangs = hangs::Hangs {
        inner: rig.store.clone(),
        flushes: Arc::default(),
        after: 1,
    };
    let ctx = ToolContext::new(&rig.dir, rig.workspace.clone())
        .with_durable_run(rig.run.clone(), RunStoreRef::new(hangs))
        .with_tool_call_id("call-1");
    let start = rig.hub.launch(NewJob::new("sleep 15"), &ctx);
    let dropped = tokio::time::timeout(Duration::from_millis(500), start).await;
    assert!(dropped.is_err(), "the start was not cut off");
    let (_, process) = rig.first_job();
    let running: Vec<_> = rig.hub.running().into_iter().map(|j| j.id).collect();
    let said = rig.hub.kill("b1");
    rig.hub.kill_all();
    until(HANG_MS, || !alive(process.pid as i32)).await;
    let state = rig.hub.get("b1").map(|j| (j.status, j.exit_code));
    assert!(
        !alive(process.pid as i32),
        "the hub listed {running:?} as running, the kill said {said}, the job stands as {state:?}, and its process still runs"
    );
    assert!(
        running.is_empty(),
        "a start cut off left {running:?} running"
    );
}

/// The files of a job, by name, or none when its dir is gone.
fn files_left(files: &JobFiles) -> Vec<String> {
    std::fs::read_dir(files.dir())
        .map(|d| {
            d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_the_hub_killed_leaves_no_files() {
    let rig = Rig::new(LEASE);
    rig.launch("echo unread; sleep 30", "call-1").await;
    until(HANG_MS, || {
        rig.hub.buffer("b1").is_some_and(|b| b.contains("unread"))
    })
    .await;
    let (start, process) = rig.first_job();
    // The turn ended: shut_down kills the jobs, and haest exits.
    rig.hub.kill_all();
    until(HANG_MS, || {
        rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    assert!(gone(process.pid as i32).await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let left = files_left(&start.files);
    assert!(
        left.is_empty(),
        "the session is over, the job is killed, and its files stay: {left:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_jobs_kept_file_holds_no_more_than_bash_output_can_give() {
    let rig = Rig::new(LEASE);
    rig.launch(
        "head -c 3000000 /dev/zero | tr '\\0' x; echo; echo the-end; exit 3",
        "call-1",
    )
    .await;
    until(HANG_MS, || {
        rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let (start, _) = rig.first_job();
    let size = std::fs::metadata(start.files.output()).map_or(0, |m| m.len());
    assert!(
        size <= crate::jobs::MAX_BUFFER as u64,
        "its kept file holds {size} bytes"
    );
    // The next process gives what the model had not read: the end, and
    // how much went before it.
    let (again, _notices) = hub(&rig.jobs_dir, LEASE);
    rig.adopt(&again, &rig.records()).await;
    let taken = again.take("b1").unwrap();
    let end: String = taken.fresh.chars().rev().take(40).collect();
    assert!(taken.fresh.ends_with("xx\nthe-end\n"), "ends {end:?}");
    let head = taken.fresh.lines().next().unwrap_or_default();
    assert!(
        head.contains("before this line (2000") && head.contains("was cut"),
        "{head:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_whose_end_notice_died_with_the_process_is_told_on_resume() {
    let rig = Rig::new(LEASE);
    rig.launch("echo result-42; exit 3", "call-1").await;
    until(HANG_MS, || {
        rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    // rig.notices holds the exit notice; nothing took it in. haest dies.
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    let told = notices.try_recv().unwrap_or_default();
    let block = task_notifications(&told);
    assert!(
        block.first().is_some_and(|n| n.task_id == "b1"
            && n.summary.ends_with("failed with exit code 3")
            && n.result.as_ref().is_some_and(|r| r.contains("result-42"))),
        "the resumed model is told {told:?} of b1's end (adopted: {} running, {} ended; b1 stands as {:?})",
        adopted.running.len(),
        adopted.ended.len(),
        again.get("b1").map(|j| (j.status, j.exit_code))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_away_is_told_again_when_the_first_resume_stopped_unheard() {
    let rig = Rig::new(LEASE);
    rig.launch("echo result-42; sleep 0.3; exit 3", "call-1")
        .await;
    rig.hub.release_all();
    let (start, _) = rig.first_job();
    let deadline = Instant::now() + Duration::from_millis(HANG_MS);
    while rig.state().await == DetachedState::Running && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (second, notices2) = hub(&rig.jobs_dir, LEASE);
    let first = rig.adopt(&second, &rig.records()).await;
    assert_eq!(first.ended.len(), 1);
    drop(notices2); // never taken in: the process stops
    second.release_all();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (third, mut notices3) = hub(&rig.jobs_dir, LEASE);
    rig.adopt(&third, &rig.records()).await;
    let told = notices3.try_recv().unwrap_or_default();
    assert!(
        told.contains("b1") && told.contains("result-42"),
        "the model was told {told:?} of b1's end; take knows {:?}, and its output file is {}",
        third.take("b1").map(|t| t.fresh),
        if start.files.output().exists() {
            "kept"
        } else {
            "deleted"
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_end_the_model_took_in_is_not_told_again() {
    let mut rig = Rig::new(LEASE);
    rig.launch("echo result-42; exit 3", "call-1").await;
    let notice = Rig::notice(&mut rig.notices).await;
    // Steered into main's turn with what else came.
    rig.hub.taken_in(&format!("another arrival\n\n{notice}"));
    until(HANG_MS, || {
        rig.job_records()
            .iter()
            .any(|r| matches!(r, JobRecord::Told))
    })
    .await;
    let (start, _) = rig.first_job();
    // The notice held all of it, so taking it in was the read: its files
    // go, and take has nothing left to give.
    until(HANG_MS, || !start.files.dir().exists()).await;
    assert!(!start.files.dir().exists(), "taken in whole: its files go");
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert!(
        notices.try_recv().is_err() && adopted.ended.is_empty(),
        "told again"
    );
    assert!(
        again.take("b1").is_none(),
        "its files went with the telling"
    );
}

/// The note that main took a job's end in holds the session file, so a host
/// that stops waits for it as for a watch.
#[tokio::test(flavor = "multi_thread")]
async fn a_telling_not_yet_written_is_counted_with_the_watches() {
    use std::sync::atomic::Ordering;
    let mut rig = Rig::new(LEASE);
    let gate = gate::Gate {
        inner: rig.store.clone(),
        shut: Arc::default(),
    };
    let ctx = ToolContext::new(&rig.dir, rig.workspace.clone())
        .with_durable_run(rig.run.clone(), RunStoreRef::new(gate.clone()))
        .with_tool_call_id("call-1");
    let job = NewJob::new("echo result-42");
    rig.hub.launch(job, &ctx).await.unwrap();
    let notice = Rig::notice(&mut rig.notices).await;
    wait_for("the ended job's watch to end", || rig.hub.watching() == 0).await;
    gate.shut.store(true, Ordering::SeqCst);
    rig.hub.taken_in(&notice);
    assert_eq!(rig.hub.watching(), 1, "its note is not written yet");
    gate.shut.store(false, Ordering::SeqCst);
    wait_for("the note to be written", || rig.hub.watching() == 0).await;
    let (start, _) = rig.first_job();
    assert!(!start.files.dir().exists(), "its files went before that");
}

/// A run store whose flushes wait while `shut` is set.
mod gate {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use async_trait::async_trait;
    use haest_core::{
        run::{MemoryRunStore, ReplayedRun, RunKey, RunStore},
        session::{SessionRecord, SessionSink, SessionSinkRef},
    };

    #[derive(Clone)]
    pub(super) struct Gate {
        pub(super) inner: MemoryRunStore,
        pub(super) shut: Arc<AtomicBool>,
    }

    struct Sink(SessionSinkRef, Gate);

    #[async_trait]
    impl SessionSink for Sink {
        fn append(&self, record: &SessionRecord) {
            self.0.append(record);
        }
        async fn flush(&self) -> std::io::Result<()> {
            while self.1.shut.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            self.0.flush().await
        }
    }

    #[async_trait]
    impl RunStore for Gate {
        fn sink(&self, key: &RunKey) -> SessionSinkRef {
            SessionSinkRef::new(Sink(self.inner.sink(key), self.clone()))
        }
        async fn load(&self, key: &RunKey) -> std::io::Result<Option<ReplayedRun>> {
            self.inner.load(key).await
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ends_as_the_hub_lets_go_keeps_its_files_for_the_resume() {
    use std::sync::atomic::Ordering;
    let rig = Rig::new(LEASE);
    let gate = gate::Gate {
        inner: rig.store.clone(),
        shut: Arc::default(),
    };
    let ctx = ToolContext::new(&rig.dir, rig.workspace.clone())
        .with_durable_run(rig.run.clone(), RunStoreRef::new(gate.clone()))
        .with_tool_call_id("call-1");
    let job = NewJob::new("echo result-42; sleep 0.5; exit 3");
    rig.hub.launch(job, &ctx).await.unwrap();
    gate.shut.store(true, Ordering::SeqCst);
    until(HANG_MS, || {
        rig.job_records()
            .iter()
            .any(|r| matches!(r, JobRecord::Ended { .. }))
    })
    .await;
    // haest stops as the job's end is written: the job is let go.
    assert_eq!(rig.hub.release_all().len(), 1);
    gate.shut.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (start, _) = rig.first_job();
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    let told = notices.try_recv().ok();
    let read = again.take("b1").map(|t| t.fresh);
    assert!(
        told.is_some() || read.is_some(),
        "haest left b1 running; the resume has no word of it (adopted: {} running, {} ended), take knows no b1, and its output file is {}",
        adopted.running.len(),
        adopted.ended.len(),
        if start.files.output().exists() {
            "kept"
        } else {
            "deleted"
        }
    );
}

/// Gates a job's command waits at: FIFOs in the job's directory, each read
/// for one line (`read -r _ < go1`), so the test, not the clock, decides
/// when the job goes on.
struct Gates(PathBuf);

impl Gates {
    fn new(dir: &std::path::Path, names: &[&str]) -> Self {
        for name in names {
            mkfifo(&dir.join(name));
        }
        Self(dir.to_path_buf())
    }

    /// Let the job past gate `name`, once it waits there: the wait ends at
    /// that event, and a job that never gets there within [`HANG_MS`] fails
    /// the test instead of hanging it.
    async fn open(&self, name: &str) {
        use std::io::Write as _;
        let mut fifo = waiting_at(&self.0.join(name), Duration::from_millis(HANG_MS)).await;
        fifo.write_all(b"\n").unwrap();
    }
}

/// A file cut back past its cap starts its offsets over, so the read the
/// model made before the cut (far into the old file) must not outlive the
/// one it made after it: the last read stands. The job waits at a gate
/// between each step, so the order is the test's, whatever the machine's
/// load: what it printed before the cut is read while the file is under its
/// cap (no cut can come first), the file grows past it and is cut, then
/// what it printed after the cut is read.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_read_stands_after_the_file_was_cut_back() {
    let rig = Rig::new(Duration::from_secs(30));
    let gates = Gates::new(&rig.dir, &["go1", "go2", "go3", "hold"]);
    // 60 MB is under the 64 MiB cap; 8 MB more is past it.
    rig.launch(
        "head -c 60000000 /dev/zero; echo; echo before-cut; read -r _ < go1; \
         head -c 8000000 /dev/zero; read -r _ < go2; echo after-cut-1; \
         read -r _ < go3; echo after-cut-2; read -r _ < hold",
        "call-1",
    )
    .await;
    let shown = async |text: &str| {
        let has = || rig.hub.buffer("b1").is_some_and(|b| b.contains(text));
        until(HANG_MS, &has).await;
        assert!(has(), "the job's output never showed {text:?}");
    };
    shown("before-cut").await;
    rig.hub.take("b1");
    gates.open("go1").await;
    // The watchdog's cut, seen in the file itself: the hub may skip the
    // line that says so, when more than its buffer follows it. The cut is
    // done once the file is small again and holds that line: the watchdog
    // writes the line over the old file's start, then cuts the file down
    // to it.
    let output = rig.first_job().0.files.output();
    let size = || std::fs::metadata(&output).map_or(u64::MAX, |m| m.len());
    let says_cut = || {
        size() < 60_000_000 && std::fs::read_to_string(&output).is_ok_and(|s| s.contains("[haest:"))
    };
    wait_for("the watchdog's cut and its line", says_cut).await;
    gates.open("go2").await;
    shown("after-cut-1").await;
    rig.hub.take("b1");
    gates.open("go3").await;
    shown("after-cut-2").await;
    rig.hub.release_all();
    let (again, _notices) = hub(&rig.jobs_dir, Duration::from_secs(30));
    rig.adopt(&again, &rig.records()).await;
    let taken = again.take("b1").map(|t| t.fresh);
    again.kill_all();
    let reads: Vec<u64> = (rig.job_records().into_iter())
        .filter_map(|r| match r {
            JobRecord::Read { upto, .. } => Some(upto),
            _ => None,
        })
        .collect();
    // The case itself: a read far into the old file, then a smaller one.
    assert!(
        matches!(reads[..], [before, after, ..] if before >= 60_000_000 && after < before),
        "reads recorded: {reads:?}"
    );
    assert_eq!(
        taken.as_deref(),
        Some("after-cut-2\n"),
        "reads recorded: {reads:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_is_counted_until_it_ends() {
    let rig = Rig::new(LEASE);
    rig.launch("sleep 30", "call-1").await;
    rig.launch("true", "call-2").await;
    assert!(rig.hub.watching() >= 1, "{}", rig.hub.watching());
    wait_for("the ended job's watch to end", || rig.hub.watching() == 1).await;
    assert_eq!(rig.hub.watching(), 1, "the ended job's watch ended");
    rig.hub.release_all();
    wait_for("the let-go job's watch to end", || rig.hub.watching() == 0).await;
    assert_eq!(rig.hub.watching(), 0, "the let-go job's watch ended");
}

#[test]
fn a_character_cut_between_two_reads_waits_for_its_end() {
    let mut bytes = b"caf\xC3".to_vec();
    assert_eq!(whole_chars(&mut bytes), "caf");
    assert_eq!(bytes, [0xC3]);
    bytes.extend_from_slice(b"\xA9!");
    assert_eq!(whole_chars(&mut bytes), "\u{e9}!");
    assert!(bytes.is_empty());
    let mut bad = b"a\xFFb".to_vec();
    assert_eq!(
        whole_chars(&mut bad),
        "a\u{FFFD}b",
        "a byte that is no character"
    );
}

#[expect(
    unsafe_code,
    reason = "killpg(2): a test kills its own job from outside"
)]
fn kill_group(pgid: libc::pid_t) {
    // SAFETY: the group of a job this test started, still the same process
    // (it was let go a moment ago, with a 30 s sleep).
    unsafe {
        libc::killpg(pgid, libc::SIGKILL);
    }
}
