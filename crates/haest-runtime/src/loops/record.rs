//! Loops kept in the session file (PLAN D107), with durable turns on: each
//! loop is a `tool_state` record under the run key `loops`, its id the
//! call id, written as it starts, as each run changes it and as it ends.
//! The last record of a loop is how it stands. Durable background jobs keep
//! theirs the same way (haest-tools' `JobHub`), and a resume reads both
//! back in one pass (haest-durable's `SessionRunStore::tool_records`).
//!
//! A record is queued for the session file's writer, never awaited: a kill
//! right after a run can lose that run's record, and the resume then makes
//! the run again.

use haest_core::run::{Recorder, RunKey, RunStoreRef, ToolRecord};
use serde::{Deserialize, Serialize};

use super::{Cron, LoopTask, Pace};

/// The run key the loops' records are kept under: no turn's, so they stay
/// in the session file, never in a run file of their own.
const KEY: &str = "loops";

/// Where the loops are kept.
#[derive(Clone)]
pub(super) struct Records(RunStoreRef);

/// One record: the loop as it stands, or its end.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Record {
    Kept(Saved),
    Ended,
}

#[derive(Debug, Serialize, Deserialize)]
struct Saved {
    prompt: String,
    pace: SavedPace,
    expires: u64,
    next: Option<u64>,
    runs: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedPace {
    Every { ms: u64 },
    SelfPaced,
    Cron { cron: String, recurring: bool },
}

impl Records {
    pub(super) fn new(store: RunStoreRef) -> Self {
        Self(store)
    }

    /// `task` as it stands now.
    pub(super) fn kept(&self, task: &LoopTask) {
        let pace = match &task.pace {
            Pace::Every(ms) => SavedPace::Every { ms: *ms },
            Pace::SelfPaced => SavedPace::SelfPaced,
            Pace::Cron { cron, recurring } => SavedPace::Cron {
                cron: cron.text().to_string(),
                recurring: *recurring,
            },
        };
        let saved = Saved {
            prompt: task.prompt.clone(),
            pace,
            expires: task.expires,
            next: task.next,
            runs: task.runs,
        };
        self.note(&task.id, &Record::Kept(saved));
    }

    /// The loop `id` ended.
    pub(super) fn ended(&self, id: &str) {
        self.note(id, &Record::Ended);
    }

    fn note(&self, id: &str, record: &Record) {
        // Through the store's sink as it is now: after a /clear, the new
        // session's file.
        Recorder::for_call(&self.0, &RunKey::new(KEY), id)
            .note(record)
            .expect("a loop's record is plain JSON");
    }
}

/// What a resumed session's records hold of its loops.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// Each loop not ended, as its last record has it, in the order they
    /// were first recorded (oldest first).
    pub(super) tasks: Vec<LoopTask>,
    /// The highest loop number any record names, ended loops' too.
    pub(super) last_id: u32,
    /// Records under the key that did not read as a loop's.
    pub(super) unreadable: usize,
}

/// The loops `records` (every tool record of a resumed session) keep.
pub(super) fn read(records: &[ToolRecord]) -> Kept {
    let key = RunKey::new(KEY);
    let mut kept = Kept::default();
    let mut last: Vec<(String, Option<LoopTask>)> = Vec::new();
    for r in records
        .iter()
        .filter(|r| r.key == key.effect_key(&r.call_id))
    {
        let number = r.call_id.strip_prefix("loop-").and_then(|n| n.parse().ok());
        kept.last_id = kept.last_id.max(number.unwrap_or(0));
        let task = match r.read::<Record>() {
            Ok(Record::Kept(saved)) => match task(&r.call_id, saved) {
                Some(task) => Some(task),
                None => {
                    kept.unreadable += 1;
                    continue;
                }
            },
            Ok(Record::Ended) => None,
            Err(_) => {
                kept.unreadable += 1;
                continue;
            }
        };
        match last.iter_mut().find(|(id, _)| *id == r.call_id) {
            Some((_, slot)) => *slot = task,
            None => last.push((r.call_id.clone(), task)),
        }
    }
    kept.tasks = last.into_iter().filter_map(|(_, task)| task).collect();
    kept
}

/// The loop `id` a record kept; None when its cron expression no longer
/// reads.
fn task(id: &str, saved: Saved) -> Option<LoopTask> {
    let pace = match saved.pace {
        SavedPace::Every { ms } => Pace::Every(ms),
        SavedPace::SelfPaced => Pace::SelfPaced,
        SavedPace::Cron { cron, recurring } => Pace::Cron {
            cron: Cron::parse(&cron).ok()?,
            recurring,
        },
    };
    Some(LoopTask {
        id: id.to_string(),
        prompt: saved.prompt,
        pace,
        expires: saved.expires,
        next: saved.next,
        runs: saved.runs,
        reminded: false,
        unread: false,
    })
}
