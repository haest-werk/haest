//! The hub's side of the yield (T93): a foreground Bash call's job, muted
//! while the call waits for it, then told inline or awaited as a job.
//! Either way it stays the model's call (T168): its own timeout ends it,
//! and once it yields the model awaits its end ([`JobHub::awaiting`]).

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{Job, JobHub, JobRecord, JobStatus};

impl JobHub {
    /// Wait until job `id` ends, `until` passes, or `cancel` fires:
    /// Some(job) when it ended (exit code set), None when still running
    /// at the deadline or cancelled -- and when the hub has forgotten
    /// the job. Polls the table; a yield wait (T93) is the caller: its
    /// deadlines are seconds, the poll is 5 ms.
    pub(crate) async fn wait(
        &self,
        id: &str,
        until: Instant,
        cancel: &CancellationToken,
    ) -> Option<Job> {
        loop {
            match self.get(id) {
                Some(job) if job.exit_code.is_some() => return Some(job),
                Some(_) => {}
                None => return None,
            }
            if cancel.is_cancelled() || Instant::now() >= until {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Job `id` outlived the yielding call (T93): unmuted, so later news
    /// is told as usual and a notice held while muted is told now; until
    /// its end is told, the model awaits it ([`awaiting`](Self::awaiting)).
    /// False when unknown.
    pub(crate) fn unmute(&self, id: &str) -> bool {
        let shared = self.shared();
        let held = {
            let mut jobs = shared.lock_jobs();
            let Some(e) = jobs.get_mut(id) else {
                return false;
            };
            e.muted = false;
            let held = e.pending.take();
            // An end held is told below; one still to come clears this
            // once told (`Shared::said_all`).
            e.awaited = held.is_none();
            held.map(|(notice, owed)| (notice, owed, e.owner.clone()))
        };
        if let Some((notice, owed, owner)) = held {
            shared.tell(owner.as_deref(), notice, owed);
        }
        true
    }

    /// Settle muted job `id` inline (T93 yield): its end is being returned
    /// by the foreground call, so a held exit notice is dropped and its
    /// durable owing noted told, and `finish` drops the notice if it has
    /// not landed yet. The table lock decides, exactly once.
    pub(crate) fn settle_muted_inline(&self, id: &str) {
        let shared = self.shared();
        let held = {
            let mut jobs = shared.lock_jobs();
            let Some(e) = jobs.get_mut(id) else {
                return;
            };
            e.settled_inline = true;
            e.muted = false;
            e.pending.take()
        };
        if let Some((_, Some(o))) = held {
            let _ = o.recorder.note(&JobRecord::Told);
        }
    }

    /// Stop job `id` for its call's timeout: it ends
    /// [`JobStatus::TimedOut`]. False when the job is unknown or no longer
    /// running.
    pub(crate) fn time_out(&self, id: &str) -> bool {
        self.shared().stop(id, JobStatus::TimedOut)
    }
}
