//! One hub's job table: the jobs in start order, each with its rolling output.

use std::time::Instant;

use haest_core::{
    run::{Recorder, RunKey},
    workspace::{DetachRef, JobFiles},
};
use tokio_util::sync::CancellationToken;

use super::{Job, JobStatus, MAX_BUFFER, MAX_FINISHED, Taken, monitor::Monitor};

pub(super) struct Entry {
    pub job: Job,
    /// Everything kept so far.
    pub output: String,
    /// How much of the whole stream the model has already been given (bytes).
    read: usize,
    /// Bytes dropped off the front of `output` (the buffer cap).
    dropped: usize,
    pub stop: CancellationToken,
    /// A durable run's job ([`super::durable`]); None for one on pipes.
    pub detached: Option<Detached>,
    /// The turn that started it, as the hub counts the conversation's
    /// turns ([`Jobs::begin_turn`]); 0: none this process ran.
    pub turn: u64,
    /// The durable run that started it: a turn of that run (its resume)
    /// takes it as its own.
    pub run: Option<RunKey>,
    /// The subagent that started it, by id ([`ToolContext::subagent`](haest_core::ToolContext::subagent)):
    /// its notices go to that subagent while it runs. None: main's.
    pub owner: Option<String>,
    /// A Monitor's: each line it prints is told as it comes.
    pub monitor: Option<Monitor>,
    /// T93 yield: the exit notice is held in `pending` instead of told, so
    /// a foreground call that finishes in-window stays one inline result.
    pub muted: bool,
    /// The yielding call took this job's end inline: `finish` drops the
    /// held notice and notes the owing told instead of telling it.
    pub settled_inline: bool,
    /// A muted job's held exit notice (and its durable owing), flushed by
    /// `unmute` when the job outlives the yielding call.
    pub pending: Option<(String, Option<Owed>)>,
    /// T168: a Monitor's or a yielded Bash call's (T93), whose news the
    /// model awaits ([`JobHub::awaiting`](super::JobHub::awaiting)). Set when
    /// added, cleared once its end is said or the call took it inline.
    pub awaited: bool,
}

/// What the table keeps of a durable run's job: its call's recorder, and
/// how far into its output file the buffer reaches.
pub(super) struct Detached {
    /// The Bash call's: a read is noted on it, so a resume knows what the
    /// model has seen.
    pub recorder: Recorder,
    /// The output file's offset the buffer's end stands for.
    pub file_end: u64,
    /// The output file's offset the model has read to.
    pub read_to: u64,
    /// The workspace's count of cuts of the file `file_end` and `read_to`
    /// are of: an offset of another count is into another file.
    pub cuts: u64,
    /// Fired when the hub lets the job go ([`super::JobHub::release_all`]):
    /// its watch ends, and it runs on.
    pub release: CancellationToken,
    /// An ended job's files, kept while the model has not read all it
    /// printed: a later process takes it on from them. Removed once read.
    pub leftover: Option<Leftover>,
}

/// An ended job's files, and what removes them.
pub(super) struct Leftover {
    pub detach: DetachRef,
    pub files: JobFiles,
}

/// EXPERIMENTAL: the notice of a durable run's job's end, sent to the model
/// and not taken in yet: noted told once it is
/// ([`JobHub::taken_in`](super::JobHub::taken_in)), or once take read
/// the ended job.
pub(super) struct Owed {
    pub id: String,
    pub notice: String,
    /// The job's Bash call's: the telling is noted on it.
    pub recorder: Recorder,
    /// The notice holds all the job printed that the model had not read:
    /// its files go once it is taken in.
    pub whole: bool,
}

impl Leftover {
    /// Removed, on a task of its own (a hub's calls are not async).
    pub(super) fn remove(self) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = self.detach.remove(&self.files).await;
            });
        }
    }
}

impl Entry {
    /// Whether it holds output the model has not been given.
    pub(super) fn has_unread(&self) -> bool {
        self.read < self.dropped + self.output.len()
    }

    /// `n` bytes of its output went by unheard (a watch far behind its
    /// file): what the buffer holds goes with them, and the model is told
    /// how much it missed.
    pub(super) fn skip(&mut self, n: usize) {
        self.dropped += self.output.len() + n;
        self.output.clear();
    }

    pub(super) fn append(&mut self, chunk: &str) {
        self.output.push_str(chunk);
        if self.output.len() <= MAX_BUFFER {
            return;
        }
        let mut cut = self.output.len() - MAX_BUFFER;
        while !self.output.is_char_boundary(cut) {
            cut += 1;
        }
        self.output.drain(..cut);
        self.dropped += cut;
    }

    /// What has not been read, without marking it read: the end-of-job
    /// notice carries it as a tail (there is no read-back tool, T94 S5).
    pub(super) fn unread(&self) -> (String, usize) {
        // Both offsets are ends of whole chunks, so `from` is a character boundary.
        let from = self.read.saturating_sub(self.dropped);
        let missed = self.dropped.saturating_sub(self.read);
        let fresh = self.output.get(from..).unwrap_or_default().to_string();
        (fresh, missed)
    }

    pub(super) fn take(&mut self) -> Taken {
        let (fresh, missed) = self.unread();
        self.read = self.dropped + self.output.len();
        Taken {
            job: self.job.clone(),
            fresh,
            missed,
        }
    }

    fn ended(&self) -> bool {
        self.job.exit_code.is_some()
    }
}

#[derive(Default)]
pub(super) struct Jobs {
    /// Start order, so the first finished ones are the oldest.
    entries: Vec<Entry>,
    next: u64,
    /// The conversation's turn now, counted from 1 ([`Self::begin_turn`]);
    /// 0 before the first.
    turn: u64,
}

impl Jobs {
    /// One of the conversation's turns begins: a job started from now on is
    /// its own, and with `run` (a durable run's turn, a resume of it
    /// included) so is every job that run started before, in this process
    /// or one before it.
    pub(super) fn begin_turn(&mut self, run: Option<&RunKey>) {
        self.turn += 1;
        let turn = self.turn;
        let ours = |e: &&mut Entry| run.is_some() && e.run.as_ref() == run;
        self.entries
            .iter_mut()
            .filter(ours)
            .for_each(|e| e.turn = turn);
    }

    /// Whether a job the current turn started still runs.
    pub(super) fn running_this_turn(&self) -> bool {
        let this_turn = |e: &Entry| e.turn == self.turn && e.job.status == JobStatus::Running;
        self.turn > 0 && self.entries.iter().any(this_turn)
    }

    pub(super) fn running(&self) -> Vec<Job> {
        self.entries
            .iter()
            .filter(|e| e.job.status == JobStatus::Running)
            .map(|e| e.job.clone())
            .collect()
    }

    /// Whether a Monitor still runs, or its end is still to be told
    /// ([`JobHub::monitoring`](super::JobHub::monitoring)).
    pub(super) fn monitoring(&self) -> bool {
        self.entries.iter().any(|e| e.monitor.is_some())
    }

    /// Whether news the model awaits is still to come from a job
    /// ([`JobHub::awaiting`](super::JobHub::awaiting)).
    pub(super) fn awaiting(&self) -> bool {
        self.entries.iter().any(|e| e.awaited)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.job.id == id)
    }

    pub(super) fn get_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.job.id == id)
    }

    pub(super) fn add(
        &mut self,
        command: String,
        description: String,
        stop: CancellationToken,
        owner: Option<String>,
        monitor: Option<Monitor>,
        muted: bool,
    ) -> Job {
        self.next += 1;
        let job = Job {
            id: format!("b{}", self.next),
            command,
            description,
            status: JobStatus::Running,
            exit_code: None,
            started: Instant::now(),
        };
        let awaited = muted || monitor.is_some();
        self.entries.push(Entry {
            job: job.clone(),
            output: String::new(),
            read: 0,
            dropped: 0,
            stop,
            detached: None,
            turn: self.turn,
            run: None,
            owner,
            monitor,
            muted,
            settled_inline: false,
            pending: None,
            awaited,
        });
        job
    }

    /// A job another process started, under its own id, with `unread` (what
    /// the model has not seen of its output) in the buffer and `missed`
    /// bytes before it that the buffer could not hold. Later ids follow it.
    pub(super) fn adopt(&mut self, job: Job, unread: String, missed: usize, entry: AdoptedEntry) {
        self.see_id(&job.id);
        self.entries.push(Entry {
            job,
            output: unread,
            read: 0,
            dropped: missed,
            stop: entry.stop,
            detached: entry.detached,
            // Not a turn of this process's, until its run's turn begins.
            turn: 0,
            run: Some(entry.run),
            // The process that started it is gone, and its subagents too.
            owner: None,
            monitor: None,
            muted: false,
            settled_inline: false,
            pending: None,
            awaited: entry.awaited,
        });
    }

    /// An id another process gave: the next new one comes after it.
    pub(super) fn see_id(&mut self, id: &str) {
        let n = id.strip_prefix('b').and_then(|n| n.parse::<u64>().ok());
        self.next = self.next.max(n.unwrap_or(0));
    }

    /// Job `id` out of the table: one that never started, or one let go.
    pub(super) fn remove(&mut self, id: &str) -> Option<Entry> {
        let at = self.entries.iter().position(|e| e.job.id == id)?;
        Some(self.entries.remove(at))
    }

    /// Keep the last [`MAX_FINISHED`] that ENDED (a killed job still dying is kept:
    /// its end has yet to be reported). Returns the files the forgotten ones
    /// kept, for the caller to remove.
    #[must_use = "a forgotten job's files are the caller's to remove"]
    pub(super) fn forget_old_finished(&mut self) -> Vec<Leftover> {
        let ended = self.entries.iter().filter(|e| e.ended()).count();
        let mut excess = ended.saturating_sub(MAX_FINISHED);
        let mut leftovers = Vec::new();
        self.entries.retain_mut(|e| {
            let forget = excess > 0 && e.ended();
            if forget {
                excess -= 1;
                leftovers.extend(e.detached.as_mut().and_then(|d| d.leftover.take()));
            }
            !forget
        });
        leftovers
    }
}

/// How an adopted job is held: its stop, and its durable part (None once it
/// ended).
pub(super) struct AdoptedEntry {
    pub stop: CancellationToken,
    pub detached: Option<Detached>,
    /// The durable run that started it.
    pub run: RunKey,
    /// A yielded Bash call's job, still running: the model awaits its end.
    pub awaited: bool,
}
