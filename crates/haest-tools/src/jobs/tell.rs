//! How a job's news reaches the model: to the subagent that started it
//! while that runs ([`JobHub::set_subagents`](super::JobHub::set_subagents)), else to
//! the inbox. A Monitor's lines go the same way as they are heard, its end
//! after them.

use std::{mem, time::Instant};

use super::{
    Job, JobOutput, JobStatus,
    durable::{self, JobRecord},
    entry::Owed,
    monitor::{self, Heard},
    task::Shared,
};
use crate::agents::WeakHub;

/// The text the model gets, through the [`Inbox`](crate::Inbox), for a job
/// that exited on its own: which job, how it ended, and the end of what it
/// printed that nobody has read -- there is no read-back tool (T94 S5),
/// so the notice carries the output, as a durable job's re-told notice
/// already did.
pub(super) fn exit_notice(job: &Job, unread: &str, missed: usize) -> (String, bool) {
    let how = format!("Background job {} {}", job.id, job.state());
    durable::told(&how, job, unread, missed)
}

impl Shared {
    /// `notice` to the model: to `owner`, the subagent that started the job,
    /// while it runs; else to the inbox, where `owed`, a durable run's job's
    /// end, is noted told once the model takes it in. A subagent reads it at
    /// its next step, so it is noted told at once.
    pub(super) fn tell(&self, owner: Option<&str>, notice: String, owed: Option<Owed>) {
        let notice = match self.route(owner, notice) {
            Ok(()) => {
                if let Some(o) = owed {
                    // Noted, not waited for, as `told` does.
                    let _ = o.recorder.note(&JobRecord::Told);
                }
                return;
            }
            Err(notice) => notice,
        };
        self.lock_owed().extend(owed);
        self.inbox.submit(notice);
    }

    /// `notice` steered into the running subagent `owner`; given back when
    /// there is none (main's job, no routing, or the subagent has ended).
    /// The hub is upgraded under the lock and called after it.
    fn route(&self, owner: Option<&str>, notice: String) -> Result<(), String> {
        let Some(owner) = owner else {
            return Err(notice);
        };
        let hub = self.agents().as_ref().and_then(WeakHub::upgrade);
        match hub {
            Some(hub) => hub.tell_running(owner, notice),
            None => Err(notice),
        }
    }

    /// Job `id`'s end is known to the model (take said how it ended): a
    /// notice of it owed is told.
    pub(super) fn told(&self, id: &str) {
        let done: Vec<Owed> = {
            let mut owed = self.lock_owed();
            let (done, rest) = mem::take(&mut *owed).into_iter().partition(|o| o.id == id);
            *owed = rest;
            done
        };
        for o in done {
            // Noted, not waited for: one lost to a kill is told again.
            let _ = o.recorder.note(&JobRecord::Told);
        }
    }

    /// `chunk` of job `id`'s output, as its run streams it: kept, handed to
    /// the host, then a Monitor's lines told.
    pub(super) fn output(&self, id: &str, chunk: &str) {
        if let Some((job, heard, owner)) = self.append(id, chunk) {
            self.events().on_output(&job, JobOutput::Chunk(chunk));
            self.tell_heard(&job, heard, owner.as_deref());
        }
    }

    /// Keep `chunk` in job `id`'s buffer; the job as it stands then, what
    /// a Monitor of it heard, and who started it. A Monitor hears nothing
    /// once it is killed: what its pipes still held is told to nobody.
    fn append(&self, id: &str, chunk: &str) -> Option<(Job, Heard, Option<String>)> {
        let mut jobs = self.lock_jobs();
        let e = jobs.get_mut(id)?;
        e.append(chunk);
        let heard = match e.monitor.as_mut() {
            Some(m) if e.job.status == JobStatus::Running => m.feed(chunk, Instant::now()),
            _ => Heard::Nothing,
        };
        Some((e.job.clone(), heard, e.owner.clone()))
    }

    /// What a Monitor of `job` heard, told to `owner` (else main); a flood
    /// stops the job, and says why.
    pub(super) fn tell_heard(&self, job: &Job, heard: Heard, owner: Option<&str>) {
        match heard {
            Heard::Nothing => {}
            Heard::Event(event) => self.tell(owner, monitor::event_notice(job, &event), None),
            Heard::Flood => {
                if self.kill(&job.id) {
                    self.tell(owner, monitor::flood_notice(job), None);
                }
            }
        }
    }

    /// Job `id` has said all it will: it is due no more, as a Monitor
    /// ([`JobHub::monitoring`](super::JobHub::monitoring)) or as a yielded
    /// call ([`JobHub::awaiting`](super::JobHub::awaiting)).
    pub(super) fn said_all(&self, id: &str) {
        if let Some(e) = self.lock_jobs().get_mut(id) {
            e.monitor = None;
            e.awaited = false;
        }
    }

    /// Job `id` ran out of its own timeout (a Monitor's, a yielded call's):
    /// it ends [`JobStatus::TimedOut`], unless something stopped it first.
    pub(super) fn timed_out(&self, id: &str) {
        let mut jobs = self.lock_jobs();
        if let Some(e) = jobs.get_mut(id)
            && e.job.status == JobStatus::Running
        {
            e.job.status = JobStatus::TimedOut;
        }
    }
}
