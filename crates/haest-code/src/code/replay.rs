//! A cut-off program run again on resume ([`Replay`]): from the start, each
//! call matched by its number against what the run before the stop
//! recorded. A read runs again; a call with side effects is the same call
//! (its tool and input hash) or the program went another way.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
};

use haest_core::{
    messages::ToolCall,
    run::{RecordError, ToolRecord},
    tool::{ResumeCall, Tool, ToolOutput},
};
use tokio_util::sync::CancellationToken;

use super::resume::{Inner, Told, call_hash, calls, read, told_after};

/// What a replayed program's call does ([`Replay::step`]).
pub(crate) enum Step {
    /// Run it as usual: a read, or a call past what was recorded.
    Run,
    /// Run it again with the records it wrote (its attempt resumed): it goes
    /// on from where it stopped, or looks up what happened.
    Resume(Vec<ToolRecord>),
    /// Its tool answered from its records: it does not run.
    Answer(ToolOutput),
    /// The program went another way: it stops here.
    Diverged,
}

/// A cut-off program run again on resume.
pub(crate) struct Replay {
    /// What the run before the stop recorded of the program (its own records).
    before: Vec<Inner>,
    /// Its calls, by number.
    calls: BTreeMap<usize, Told>,
    /// The highest number on record: past it, nothing with side effects ran.
    last: usize,
    /// The records its inner calls wrote, each under its own id.
    inner: Vec<ToolRecord>,
    /// How the calls run again ended, as records.
    again: Mutex<Vec<Inner>>,
    /// Where the program went another way, and how.
    diverged: Mutex<Option<String>>,
    /// Stops the program where it went another way.
    stop: CancellationToken,
}

/// Each record of the replay's, held only to read or change it, never
/// across a call: a poisoned lock is a bug here.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("the replay's lock poisoned")
}

impl Replay {
    /// The replay of call `id` from `records` (its own and its inner calls',
    /// [`Tool::on_resume_call`]), stopped by `stop` where it goes another way.
    ///
    /// # Errors
    ///
    /// One of its own records that does not read.
    pub(crate) fn of(
        id: &str,
        records: &[ToolRecord],
        stop: CancellationToken,
    ) -> Result<Self, RecordError> {
        let (own, inner): (Vec<ToolRecord>, Vec<ToolRecord>) =
            records.iter().cloned().partition(|r| r.call_id == id);
        let before = read(&own)?;
        let calls = calls(&before);
        Ok(Self {
            last: calls.keys().last().copied().unwrap_or(0),
            before,
            calls,
            inner,
            again: Mutex::default(),
            diverged: Mutex::default(),
            stop,
        })
    }

    /// What the program's call `n` (`call`, of `tool`) does now.
    pub(crate) fn step(&self, n: usize, call: &ToolCall, tool: &dyn Tool) -> Step {
        if locked(&self.diverged).is_some() {
            return Step::Diverged;
        }
        let Some(told) = self.calls.get(&n) else {
            // Nothing with side effects ran there: a read in flight at the
            // stop, or a call past the record. Another call with side
            // effects where only a read ran is another way.
            if n > self.last || tool.read_only() {
                return Step::Run;
            }
            return self.diverge(n, &call.name, "is not the call it made there before");
        };
        let same = told.name == call.name && told.hash.as_deref() == Some(&call_hash(&call.input));
        if !same {
            return self.diverge(n, &call.name, "is not the call it made there before");
        }
        if tool.read_only() {
            return Step::Run;
        }
        let records: Vec<ToolRecord> = (self.inner.iter())
            .filter(|r| r.call_id == call.id)
            .cloned()
            .collect();
        match tool.on_resume_call(call, &records) {
            Ok(ResumeCall::Answer(out)) => Step::Answer(out),
            Ok(ResumeCall::Rerun | ResumeCall::Lookup) => Step::Resume(records),
            _ => self.diverge(
                n,
                &call.name,
                "may have run before the stop, and its tool cannot tell",
            ),
        }
    }

    fn diverge(&self, n: usize, name: &str, why: &str) -> Step {
        locked(&self.diverged).get_or_insert_with(|| format!("its call {n} ({name}) {why}"));
        self.stop.cancel();
        Step::Diverged
    }

    /// A call run again ended so: on record for the answer, should the
    /// program go another way later.
    pub(crate) fn ended(&self, end: Inner) {
        locked(&self.again).push(end);
    }

    /// Whether the program went another way: then it did not finish, and
    /// [`Self::answer`] says what its calls did.
    pub(crate) fn diverged(&self) -> bool {
        locked(&self.diverged).is_some()
    }

    /// The answer to a program that went another way: where, then each call
    /// it made before the stop and since, as [`cut_off`](super::resume::cut_off) lists them.
    pub(crate) fn answer(&self) -> String {
        let why = locked(&self.diverged).clone().unwrap_or_default();
        let opening = format!(
            "Interrupted: haest stopped before this Code program finished. On resume it ran again from the start, matching each call against the ones it had made, until {why}: it was stopped there, and did not finish."
        );
        let mut records = self.before.clone();
        records.extend(locked(&self.again).iter().cloned());
        told_after(&opening, &records)
    }
}
