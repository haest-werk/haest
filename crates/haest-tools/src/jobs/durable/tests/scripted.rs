//! A detached job whose output file the test writes ([`Scripted`]): what
//! it prints, the workspace's cuts of it, its end. Nothing runs, so a test
//! puts a cut between any two of a reader's looks.

use std::{
    io,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use async_trait::async_trait;
use haest_core::{
    run::RunStoreRef,
    tool::ToolContext,
    workspace::{Cuts, Detach, DetachRef, DetachedProcess, DetachedState, JobFiles, WorkspaceRef},
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{LEASE, Rig, With, hub};
use crate::{Adopted, JobHub, NewJob, jobs::tests::wait_for};

/// The line a cut writes over the file's start, as the real workspace's.
const LINE: &[u8] =
    b"[haest: this job printed more than 67108864 bytes, so what came before this line was cut]\n";

/// What happens to a [`File`] once a reader's read has taken its bytes.
type OnRead = Box<dyn FnOnce(&mut File) + Send>;

/// A detached job's output file as the test writes it.
#[derive(Default)]
pub(super) struct File {
    pub(super) bytes: Vec<u8>,
    cuts: u64,
    /// A cut begun and not done: its line is over the file's start, and the
    /// file is not cut down to it yet.
    cutting: bool,
    /// How often a reader asked whether a cut was done ([`Detach::cuts`])
    /// while one was under way.
    pub(super) asks_mid_cut: usize,
    /// What the next read leaves behind it, the bytes it gives taken first:
    /// a cut, or the job's end, that comes during a read.
    pub(super) on_read: Option<OnRead>,
    /// [`Detach::cut`] fails, as one that cannot write the file does.
    pub(super) cut_fails: bool,
    pub(super) end: Option<DetachedState>,
}

impl File {
    pub(super) fn print(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// A cut begins: its line over the file's start, as the real
    /// watchdog's `printf ... 1<>` writes it.
    pub(super) fn begin_cut(&mut self) {
        self.cutting = true;
        if self.bytes.len() < LINE.len() {
            self.bytes.resize(LINE.len(), 0);
        }
        self.bytes[..LINE.len()].copy_from_slice(LINE);
    }

    /// The cut is done: the file holds its line alone.
    pub(super) fn end_cut(&mut self) {
        self.bytes.truncate(LINE.len());
        self.cuts += 1;
        self.cutting = false;
    }

    pub(super) fn cut(&mut self) {
        self.begin_cut();
        self.end_cut();
    }
}

/// The [`Detach`] of one job, whose file is the test's [`File`].
#[derive(Clone, Default)]
pub(super) struct Scripted(Arc<Mutex<File>>);

impl Scripted {
    pub(super) fn file(&self) -> MutexGuard<'_, File> {
        self.0.lock().unwrap()
    }

    pub(super) fn text(&self) -> String {
        String::from_utf8(self.file().bytes.clone()).unwrap()
    }
}

#[async_trait]
impl Detach for Scripted {
    async fn start(
        &self,
        _: &str,
        _: &Path,
        _: &JobFiles,
        _: Duration,
    ) -> io::Result<DetachedProcess> {
        Ok(DetachedProcess::new(4_000_000, "scripted"))
    }
    async fn state(&self, _: &DetachedProcess, _: &JobFiles) -> DetachedState {
        self.file().end.unwrap_or(DetachedState::Running)
    }
    async fn kill(&self, _: &DetachedProcess, _: &JobFiles) -> bool {
        let mut file = self.file();
        let running = file.end.is_none();
        if running {
            file.end = Some(DetachedState::Killed);
        }
        running
    }
    async fn read(&self, _: &JobFiles, from: u64, max: usize) -> io::Result<Vec<u8>> {
        let mut file = self.file();
        let from = usize::try_from(from).unwrap().min(file.bytes.len());
        let to = from.saturating_add(max).min(file.bytes.len());
        let bytes = file.bytes[from..to].to_vec();
        if let Some(then) = file.on_read.take() {
            then(&mut file);
        }
        Ok(bytes)
    }
    async fn size(&self, _: &JobFiles) -> io::Result<u64> {
        Ok(self.file().bytes.len() as u64)
    }
    async fn cuts(&self, _: &JobFiles) -> io::Result<Cuts> {
        let mut file = self.file();
        file.asks_mid_cut += usize::from(file.cutting);
        Ok(if file.cutting {
            Cuts::UnderWay
        } else {
            Cuts::Settled(file.cuts)
        })
    }
    async fn hold(&self, _: &JobFiles) -> io::Result<()> {
        Ok(())
    }
    async fn remove(&self, _: &JobFiles) -> io::Result<()> {
        Ok(())
    }
    async fn cut(&self, _: &JobFiles, from: u64, head: &[u8]) -> io::Result<u64> {
        let mut file = self.file();
        if file.cut_fails {
            return Err(io::Error::other("the test's cut fails"));
        }
        let from = usize::try_from(from).unwrap().min(file.bytes.len());
        file.bytes = [head, &file.bytes[from..]].concat();
        Ok(file.bytes.len() as u64)
    }
}

/// A conversation's job b1, run on [`Scripted`].
pub(super) struct Script {
    pub(super) rig: Rig,
    pub(super) job: Scripted,
    workspace: WorkspaceRef,
}

impl Script {
    pub(super) async fn launch() -> Self {
        let rig = Rig::new(LEASE);
        let job = Scripted::default();
        let workspace = WorkspaceRef::new(With(rig.workspace.clone(), DetachRef::new(job.clone())));
        let ctx = ToolContext::new(&rig.dir, workspace.clone())
            .with_durable_run(rig.run.clone(), rig.store.clone())
            .with_tool_call_id("call-1");
        rig.hub.launch(NewJob::new("a job"), &ctx).await.unwrap();
        Self {
            rig,
            job,
            workspace,
        }
    }

    /// Once the hub holds `n` bytes of b1's output.
    pub(super) async fn heard(&self, n: usize) {
        let held = || self.rig.hub.buffer("b1").is_some_and(|b| b.len() == n);
        wait_for(&format!("{n} bytes of b1's output in the hub"), held).await;
    }

    /// haest stops: b1 is let go, and its watch ends.
    pub(super) async fn stop(&self) {
        self.rig.hub.release_all();
        wait_for("the let-go job's watch to end", || {
            self.rig.hub.watching() == 0
        })
        .await;
    }

    /// Another process's hub takes b1 on from the records.
    pub(super) async fn resume(&self) -> (JobHub, UnboundedReceiver<String>, Adopted) {
        let (again, notices) = hub(&self.rig.jobs_dir, LEASE);
        let store = RunStoreRef::new(self.rig.store.clone());
        let adopted = again
            .adopt(&self.rig.records(), &self.workspace, &store)
            .await;
        (again, notices, adopted)
    }
}
