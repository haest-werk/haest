//! A durable run's detached job, watched ([`Watch`], [`follow`]).

use std::{
    panic::{self, AssertUnwindSafe},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::FutureExt;
use haest_core::{
    run::Recorder,
    workspace::{DetachRef, DetachedProcess, DetachedState, JobFiles},
};
use tokio_util::sync::CancellationToken;

use super::{
    JobEnd, JobRecord, POLL,
    unread::{keep_last, settled_cuts},
    whole_chars,
};
use crate::jobs::{MAX_BUFFER, entry::Leftover, task::Shared};

/// The longest a watched job's lease goes unrenewed.
const MAX_RENEW: Duration = Duration::from_secs(60);
/// The most read from a job's file at once.
const READ_MAX: usize = 64 * 1024;

/// A detached job, watched: its file read into the hub as it grows, its
/// lease renewed, its end reported.
pub(super) struct Watch {
    pub(super) shared: Arc<Shared>,
    pub(super) id: String,
    pub(super) detach: DetachRef,
    pub(super) process: DetachedProcess,
    pub(super) files: JobFiles,
    pub(super) recorder: Recorder,
    pub(super) lease: Duration,
    /// Where the file has been read to.
    pub(super) offset: u64,
    /// The workspace's count of cuts `offset` is of.
    pub(super) cuts: u64,
    /// A character cut off at `offset`.
    pub(super) pending: Vec<u8>,
    /// A yielded Bash call's job (T168): killed at this instant, its end
    /// told as timed out. None: it runs until it ends or is stopped.
    pub(super) deadline: Option<Instant>,
    /// Counts it among the hub's live watches
    /// ([`JobHub::watching`](crate::JobHub::watching)).
    pub(super) _live: Arc<()>,
}

/// Watch the job until it ends, `stop` fires (it is killed), its deadline
/// passes (it is killed and told timed out) or `release` fires (it runs
/// on, unwatched). A panic in the watch (a listener's) kills
/// the job and reports it ended with exit code -1, then goes on.
pub(super) async fn follow(mut watch: Watch, stop: CancellationToken, release: CancellationToken) {
    let watched = AssertUnwindSafe(watch.watch(&stop, &release))
        .catch_unwind()
        .await;
    if let Err(panic) = watched {
        watch.detach.kill(&watch.process, &watch.files).await;
        watch.shared.finish(&watch.id, None);
        panic::resume_unwind(panic);
    }
}

impl Watch {
    async fn watch(&mut self, stop: &CancellationToken, release: &CancellationToken) {
        let renew = (self.lease / 4).min(MAX_RENEW);
        // Held at once: an adopted job's lease may be near its end.
        let _ = self.detach.hold(&self.files).await;
        let mut held = Instant::now();
        loop {
            self.drain(false).await;
            let state = self.detach.state(&self.process, &self.files).await;
            if state != DetachedState::Running {
                self.drain(true).await;
                return self.ended(JobEnd::of(state), false, release).await;
            }
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                return self.time_out(release).await;
            }
            if held.elapsed() >= renew {
                let _ = self.detach.hold(&self.files).await;
                held = Instant::now();
            }
            tokio::select! {
                biased;
                () = release.cancelled() => return,
                () = stop.cancelled() => {
                    let end = if self.detach.kill(&self.process, &self.files).await {
                        JobEnd::Killed
                    } else {
                        JobEnd::of(self.detach.state(&self.process, &self.files).await)
                    };
                    self.drain(true).await;
                    return self.ended(end, true, release).await;
                }
                () = tokio::time::sleep(POLL) => {}
            }
        }
    }

    /// The job's own timeout ran out: killed, and its end recorded and told
    /// as [`JobEnd::TimedOut`] (unlike a stop's), its files kept till the
    /// model has read what it printed. One that ended first ends as it did.
    async fn time_out(&mut self, release: &CancellationToken) {
        let end = if self.detach.kill(&self.process, &self.files).await {
            JobEnd::TimedOut
        } else {
            JobEnd::of(self.detach.state(&self.process, &self.files).await)
        };
        self.drain(true).await;
        self.ended(end, false, release).await;
    }

    /// Read what the file holds past `offset` into the hub, up to the size
    /// it has now, so a job that prints faster than this reads never keeps
    /// the watch from its stop. A job far ahead is skipped to the last
    /// [`MAX_BUFFER`] bytes (what the hub could keep of it anyway), and the
    /// model is told how much it missed. A file cut back past its cap since
    /// (its count of cuts moved, or it is shorter than `offset`) is read
    /// again from its start, and the model's read starts over with it; one
    /// whose cut is under way is not read. `last`: the job has ended, so a
    /// character cut off at the end goes in as it is.
    async fn drain(&mut self, last: bool) {
        let cuts = self.cuts(last).await;
        if let (Some(cuts), Ok(size)) = (cuts, self.detach.size(&self.files).await) {
            self.read_to(size, cuts, last).await;
        }
        if last && !self.pending.is_empty() {
            let text = String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned();
            self.shared.heard(&self.id, &text, Some(self.offset));
        }
    }

    /// [`drain`](Self::drain)'s read of the file, `size` bytes at its
    /// `cuts`th cut: started over if it was cut since `offset`, skipped
    /// ahead if it is far ahead, then read up to `size`.
    async fn read_to(&mut self, size: u64, cuts: u64, last: bool) {
        let mut skipped = self.begin(size, cuts);
        while self.offset < size {
            if !self.chunk(size, last, &mut skipped).await {
                break;
            }
        }
        if let Some(n) = skipped {
            self.skip(n, self.offset);
        }
    }

    /// Start the read at `size` bytes, `cuts`th cut: over if the file was
    /// cut since `offset` (started over, the model's read with it); the
    /// bytes skipped if it is far ahead of `offset`, to be told whole
    /// once the read lands inside them.
    fn begin(&mut self, size: u64, cuts: u64) -> Option<u64> {
        if cuts != self.cuts || size < self.offset {
            self.offset = 0;
            self.pending.clear();
            self.cuts = cuts;
            self.shared.cut(&self.id, 0, cuts);
        }
        if size - self.offset > MAX_BUFFER as u64 {
            let to = size - MAX_BUFFER as u64;
            let skipped = to - (self.offset - self.pending.len() as u64);
            self.offset = to;
            self.pending.clear();
            Some(skipped)
        } else {
            None
        }
    }

    /// Read one chunk at `offset`: into the hub whole characters at a
    /// time, telling a pending skip first. False when the read failed,
    /// came back empty, or a cut came during it (the bytes moved under
    /// it: they go, and the next look starts over).
    async fn chunk(&mut self, size: u64, last: bool, skipped: &mut Option<u64>) -> bool {
        let left = usize::try_from(size - self.offset).unwrap_or(READ_MAX);
        let read = self
            .detach
            .read(&self.files, self.offset, left.min(READ_MAX));
        let Ok(mut bytes) = read.await else {
            return false;
        };
        if bytes.is_empty() || self.cuts(last).await != Some(self.cuts) {
            return false;
        }
        self.offset += bytes.len() as u64;
        if let Some(n) = skipped.take() {
            // A skip into the middle of a character drops its tail too.
            let lead = bytes
                .iter()
                .take(3)
                .take_while(|b| **b & 0xC0 == 0x80)
                .count();
            bytes.drain(..lead);
            self.skip(n + lead as u64, self.offset - bytes.len() as u64);
        }
        self.pending.extend_from_slice(&bytes);
        let text = whole_chars(&mut self.pending);
        if !text.is_empty() {
            let end = self.offset - self.pending.len() as u64;
            self.shared.heard(&self.id, &text, Some(end));
        }
        true
    }

    /// How many times the workspace has cut the file ([`settled_cuts`],
    /// never waited on: the next look sees a cut done); None while a cut is
    /// under way, so nothing is read. A job that is over (`last`) moves no
    /// more bytes: a cut it left under way never ends, and does not keep
    /// the watch from reading.
    async fn cuts(&self, last: bool) -> Option<u64> {
        let cuts = settled_cuts(&self.detach, &self.files, self.cuts, false).await;
        cuts.or(last.then_some(self.cuts))
    }

    /// `n` bytes went by unread; the hub's buffer now reaches `file_end`.
    fn skip(&self, n: u64, file_end: u64) {
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        self.shared.skipped(&self.id, n, file_end);
    }

    /// The job ended so: recorded (unless it was let go: then the next
    /// process reports it), and reported. Once its end landed, the files
    /// of a job the hub `stopped` (KillShell, or the end of its turn) are
    /// removed: nothing reads them again. Any other's go when the model has
    /// read all it printed: kept till then, cut down to what it has not
    /// read ([`keep_last`]), so a later process still has its output to
    /// give ([`JobHub::adopt`](crate::JobHub::adopt)).
    async fn ended(&mut self, end: JobEnd, stopped: bool, release: &CancellationToken) {
        if release.is_cancelled() {
            return;
        }
        let landed = (self.recorder.record(&JobRecord::Ended { end }).await).is_ok();
        let mut leftover = None;
        if landed && stopped {
            let _ = self.detach.remove(&self.files).await;
        } else if landed {
            if let Some(read_to) = self.shared.read_to(&self.id)
                && let Some(size) = keep_last(
                    &self.detach,
                    &self.files,
                    &self.recorder,
                    read_to,
                    self.cuts,
                )
                .await
            {
                self.shared.cut(&self.id, size, self.cuts);
            }
            leftover = Some(Leftover {
                detach: self.detach.clone(),
                files: self.files.clone(),
            });
        }
        let (status, code) = end.status();
        self.shared.end_kept(&self.id, Some(code), status, leftover);
    }
}
