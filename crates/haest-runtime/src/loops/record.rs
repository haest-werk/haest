//! Loops kept in the session file (PLAN D107), with durable turns on: each
//! loop is a `tool_state` record under the run key `loops`, its id the
//! call id, written as it starts, as each run changes it and as it ends.
//! The last record of a loop is how it stands; its prompt is written only
//! when it starts or changes, and a record without one keeps the last.
//! Durable background jobs keep theirs the same way (haest-tools'
//! `JobHub`), and a resume reads both back in one pass (haest-durable's
//! `SessionRunStore::tool_records`).
//!
//! A record is queued for the session file's writer, never awaited: a kill
//! right after a run can lose that run's record, and the resume then makes
//! the run again.

use std::collections::HashMap;

use haest_core::run::{Recorder, RunKey, RunStoreRef, ToolRecord};
use serde::{Deserialize, Serialize};

use super::{Cron, LoopTask, MIN_EVERY_MS, Pace};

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
    /// Written when the loop starts or its prompt changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    pace: SavedPace,
    /// None for a one-shot loop, which has no life of its own.
    expires: Option<u64>,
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

    /// `task` as it stands now; its prompt too when `new_prompt`.
    pub(super) fn kept(&self, task: &LoopTask, new_prompt: bool) {
        let pace = match &task.pace {
            Pace::Every(ms) => SavedPace::Every { ms: *ms },
            Pace::SelfPaced => SavedPace::SelfPaced,
            Pace::Cron { cron, recurring } => SavedPace::Cron {
                cron: cron.text().to_string(),
                recurring: *recurring,
            },
        };
        let saved = Saved {
            prompt: new_prompt.then(|| task.prompt.clone()),
            pace,
            expires: (!task.pace.once()).then_some(task.expires),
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
    /// Loops whose last record does not read as a loop's.
    pub(super) unreadable: usize,
}

/// How one loop stands after the records read so far.
enum Slot {
    Kept(LoopTask),
    Ended,
    /// Its last record does not read: neither an older state nor a guess.
    Unreadable,
}

/// The loops `records` (every tool record of a resumed session) keep.
pub(super) fn read(records: &[ToolRecord]) -> Kept {
    let key = RunKey::new(KEY);
    let mut kept = Kept::default();
    let mut order: Vec<String> = Vec::new();
    let mut slots: HashMap<String, Slot> = HashMap::new();
    for r in records
        .iter()
        .filter(|r| r.key == key.effect_key(&r.call_id))
    {
        let number = r.call_id.strip_prefix("loop-").and_then(|n| n.parse().ok());
        kept.last_id = kept.last_id.max(number.unwrap_or(0));
        let before = slots.remove(&r.call_id);
        if before.is_none() {
            order.push(r.call_id.clone());
        }
        let last_prompt = match before {
            Some(Slot::Kept(task)) => Some(task.prompt),
            _ => None,
        };
        let slot = match r.read::<Record>() {
            Ok(Record::Kept(saved)) => {
                task(&r.call_id, saved, last_prompt).map_or(Slot::Unreadable, Slot::Kept)
            }
            Ok(Record::Ended) => Slot::Ended,
            Err(_) => Slot::Unreadable,
        };
        slots.insert(r.call_id.clone(), slot);
    }
    for id in order {
        match slots.remove(&id) {
            Some(Slot::Kept(task)) => kept.tasks.push(task),
            Some(Slot::Unreadable) => kept.unreadable += 1,
            Some(Slot::Ended) | None => {}
        }
    }
    kept
}

/// The loop `id` a record kept, its prompt the record's or `last_prompt`;
/// None when it cannot be a loop of this haest's: no prompt, a fixed loop
/// under a minute, a cron expression that does not read.
fn task(id: &str, saved: Saved, last_prompt: Option<String>) -> Option<LoopTask> {
    let pace = match saved.pace {
        SavedPace::Every { ms } if ms >= MIN_EVERY_MS => Pace::Every(ms),
        SavedPace::Every { .. } => return None,
        SavedPace::SelfPaced => Pace::SelfPaced,
        SavedPace::Cron { cron, recurring } => Pace::Cron {
            cron: Cron::parse(&cron).ok()?,
            recurring,
        },
    };
    // Only a self-paced loop waits with no next run; any other would never
    // run again, and a run never writes one.
    if saved.next.is_none() && pace != Pace::SelfPaced {
        return None;
    }
    let expires = match (saved.expires, pace.once()) {
        (_, true) => u64::MAX,
        (Some(expires), false) => expires,
        (None, false) => return None,
    };
    Some(LoopTask {
        id: id.to_string(),
        prompt: saved.prompt.or(last_prompt)?,
        pace,
        expires,
        next: saved.next,
        runs: saved.runs,
        reminded: false,
        unread: false,
        dormant: false,
    })
}
