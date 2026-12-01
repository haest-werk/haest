//! A cut-off program run again on resume ([`Replay`]): from the start, each
//! call matched against what the run before the stop recorded. A read runs
//! again. A call that runs beside the others (a subagent's) is matched by
//! its tool and input hash, whatever order the program makes its calls in
//! now: one on record is the same call (answered, or gone on with), one on
//! no record is a new call. Any other call with side effects must come
//! after every call with side effects on record, or the program went
//! another way.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard},
};

use haest_core::{
    messages::ToolCall,
    run::{RecordError, ToolRecord},
    tool::{ResumeCall, Tool, ToolOutput},
};
use tokio_util::sync::CancellationToken;

use super::resume::{Fared, Inner, Told, call_hash, calls, read, told_after};

/// The most calls [`Replay::unmade`] names; the rest are counted.
const UNMADE_SHOWN: usize = 12;

/// What a replayed program's call does ([`Replay::step`]).
pub(crate) enum Step {
    /// Run it as usual: a read, or a call that is on no record.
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
    /// The Code call's id: an inner call's is `<id>.<n>`.
    id: String,
    /// What the run before the stop recorded of the program (its own records).
    before: Vec<Inner>,
    /// Its calls, by number.
    calls: BTreeMap<usize, Told>,
    /// The records its inner calls wrote, each under its own id.
    inner: Vec<ToolRecord>,
    /// Which calls on record this run has made again, and the number the
    /// next call on no record gets.
    places: Mutex<Places>,
    /// How the calls run again ended, as records.
    again: Mutex<Vec<Inner>>,
    /// Where the program went another way, and how.
    diverged: Mutex<Option<String>>,
    /// Stops the program where it went another way.
    stop: CancellationToken,
    /// Cancelled first there: that stop is final, and nothing goes on with
    /// the program's calls later.
    for_good: CancellationToken,
}

struct Places {
    matched: BTreeSet<usize>,
    next: usize,
}

/// Each record of the replay's, held only to read or change it, never
/// across a call: a poisoned lock is a bug here.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("the replay's lock poisoned")
}

impl Replay {
    /// The replay of call `id` from `records` (its own and its inner calls',
    /// [`Tool::on_resume_call`]), stopped by `stop` where it goes another
    /// way, `for_good` cancelled first.
    ///
    /// # Errors
    ///
    /// One of its own records that does not read.
    pub(crate) fn of(
        id: &str,
        records: &[ToolRecord],
        stop: CancellationToken,
        for_good: CancellationToken,
    ) -> Result<Self, RecordError> {
        let (own, inner): (Vec<ToolRecord>, Vec<ToolRecord>) =
            records.iter().cloned().partition(|r| r.call_id == id);
        let before = read(&own)?;
        let calls = calls(&before);
        let last = calls.keys().last().copied().unwrap_or(0);
        Ok(Self {
            id: id.to_string(),
            before,
            calls,
            inner,
            places: Mutex::new(Places {
                matched: BTreeSet::new(),
                next: last + 1,
            }),
            again: Mutex::default(),
            diverged: Mutex::default(),
            stop,
            for_good,
        })
    }

    /// The number of `call` (of `tool`) in this run, and whether a call on
    /// record has it: the first call on record with its tool and input
    /// that the program has not made again (two such are interchangeable),
    /// else a number past every one on record. None for a call with side
    /// effects that does not run beside the others, while a call with side
    /// effects on record is still to be made again: it is new ground, and
    /// came too early.
    fn place(&self, call: &ToolCall, tool: &dyn Tool) -> Option<(usize, bool)> {
        let hash = call_hash(&call.input);
        let mut places = locked(&self.places);
        let same = |n: &usize, told: &Told| {
            told.name == call.name
                && told.hash.as_deref() == Some(&hash)
                && !places.matched.contains(n)
        };
        let found = (self.calls.iter()).find_map(|(n, told)| same(n, told).then_some(*n));
        let alone = !tool.read_only() && !tool.runs_together();
        let waits = |n: &usize, told: &Told| told.effects && !places.matched.contains(n);
        if alone && found.is_none() && self.calls.iter().any(|(n, told)| waits(n, told)) {
            return None;
        }
        match found {
            Some(n) => {
                places.matched.insert(n);
                Some((n, true))
            }
            None => {
                places.next += 1;
                Some((places.next - 1, false))
            }
        }
    }

    /// What the program's call `call` (of `tool`) does now, and its number
    /// in the records ([`Self::place`]). `call.id` is set from the number.
    pub(crate) fn step(&self, call: &mut ToolCall, tool: &dyn Tool) -> (usize, Step) {
        if locked(&self.diverged).is_some() {
            return (0, Step::Diverged);
        }
        let Some((n, made_before)) = self.place(call, tool) else {
            let what = format!("a call of {}", call.name);
            let why = "has side effects, and came before the program had made again every call with side effects it had made before the stop";
            return (0, self.diverge(&what, why));
        };
        call.id = format!("{}.{n}", self.id);
        if tool.read_only() || !made_before {
            return (n, Step::Run);
        }
        let fared = self.calls[&n].fared;
        let records: Vec<ToolRecord> = (self.inner.iter())
            .filter(|r| r.call_id == call.id)
            .cloned()
            .collect();
        let step = on_record(tool, call, records, fared).unwrap_or_else(|why| {
            let what = format!("its call {n} ({})", call.name);
            self.diverge(&what, &why)
        });
        (n, step)
    }

    fn diverge(&self, what: &str, why: &str) -> Step {
        locked(&self.diverged).get_or_insert_with(|| format!("{what} {why}"));
        self.for_good.cancel();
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

    /// haest's own line for a replay that did not make again every call
    /// with side effects it had made before the stop: each one's tool, its
    /// inputs' names and how it fared then. None when it made them all.
    pub(crate) fn unmade(&self) -> Option<String> {
        let places = locked(&self.places);
        let unmade: Vec<&Told> = (self.calls.iter())
            .filter(|(n, told)| told.effects && !places.matched.contains(n))
            .map(|(_, told)| told)
            .collect();
        if unmade.is_empty() {
            return None;
        }
        let fared = |f: Fared| match f {
            Fared::Ok => "ok",
            Fared::Failed => "failed",
            Fared::MayHaveRun => "may have run",
        };
        let mut list: Vec<String> = (unmade.iter().take(UNMADE_SHOWN))
            .map(|c| format!("{} {{{}}} ({})", c.name, c.keys.join(", "), fared(c.fared)))
            .collect();
        if unmade.len() > UNMADE_SHOWN {
            list.push(format!("+{} more", unmade.len() - UNMADE_SHOWN));
        }
        Some(format!(
            "[resumed: this program ran again from the start, and did not make again {} call(s) it had made before the stop, each with its inputs' names and how it fared then: {}]",
            unmade.len(),
            list.join("; ")
        ))
    }
}

/// What a replay does with `call`, a call on record with side effects that
/// its `tool` runs beside the others, from the `records` it wrote under its
/// own id and how its record says it `fared`: its tool answers it, goes on
/// with it or runs it again ([`Tool::on_resume_call`]), and one refused
/// before it started anything runs as a new call.
///
/// [`CodeTool`](super::CodeTool) asks this of every such call on record
/// before it runs a program again (with the call's id and name: its input
/// is not on record), so a replay never stops here after it has gone on
/// with a call before this one.
///
/// # Errors
///
/// Why the replay cannot go past this call: its tool can only report it,
/// or its record does not read.
pub(crate) fn on_record(
    tool: &dyn Tool,
    call: &ToolCall,
    records: Vec<ToolRecord>,
    fared: Fared,
) -> Result<Step, String> {
    match tool.on_resume_call(call, &records) {
        Ok(ResumeCall::Answer(out)) => Ok(Step::Answer(out)),
        Ok(ResumeCall::Rerun | ResumeCall::Lookup) => Ok(Step::Resume(records)),
        // It ended failed and wrote no record of its own: it was refused
        // before it started anything, so it runs as a new call.
        Ok(_) if records.is_empty() && fared == Fared::Failed => Ok(Step::Run),
        Ok(_) => Err(cannot_tell(fared).to_string()),
        Err(e) => Err(format!("left a record that cannot be read ({e})")),
    }
}

/// Why a call on record whose tool neither answers nor goes on stops the
/// replay, by how its record says it fared.
fn cannot_tell(fared: Fared) -> &'static str {
    match fared {
        Fared::MayHaveRun => {
            "had started before the stop and may have run, and its tool cannot tell"
        }
        Fared::Ok => "finished before the stop, and its tool kept nothing to answer it from again",
        Fared::Failed => "failed before the stop, and its tool cannot tell how far it got",
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use haest_core::{
        run::RunKey,
        tool::{JsonMap, ToolContext, ToolError},
    };
    use serde_json::{Value, json};

    use super::*;

    /// A tool beside the others that keeps no record of its own: on resume
    /// it can only be reported.
    struct Fan;

    #[async_trait]
    impl Tool for Fan {
        fn name(&self) -> &str {
            "Fan"
        }
        fn kind(&self) -> &str {
            "test.fan"
        }
        fn description(&self) -> String {
            "Fan".into()
        }
        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }
        fn runs_together(&self) -> bool {
            true
        }
        async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::text("fan"))
        }
    }

    /// A replay of Code call `c1` whose one call on record, of Fan, is `record`.
    fn replay_of(record: &Inner) -> Replay {
        let key = RunKey::new("job").effect_key("c1");
        let state = serde_json::to_value(record).unwrap();
        let records = [ToolRecord::new(key, "c1", state)];
        let (stop, for_good) = (CancellationToken::new(), CancellationToken::new());
        Replay::of("c1", &records, stop, for_good).unwrap()
    }

    fn fan_call() -> ToolCall {
        ToolCall {
            id: String::new(),
            name: "Fan".into(),
            input: JsonMap::new(),
        }
    }

    /// The sentence a stopped replay opens with never says "may have run"
    /// of a call whose record says how it ended.
    #[test]
    fn where_a_replay_stopped_says_how_the_call_fared() {
        let hash = Some(call_hash(&JsonMap::new()));
        let (name, keys) = ("Fan".to_string(), Vec::new());
        let start = Inner::Start {
            n: 1,
            name: name.clone(),
            keys: keys.clone(),
            hash: hash.clone(),
        };
        let replay = replay_of(&start);
        let (n, step) = replay.step(&mut fan_call(), &Fan);
        assert!(n == 1 && matches!(step, Step::Diverged));
        let said = replay.answer();
        assert!(
            said.contains("its call 1 (Fan) had started before the stop and may have run"),
            "{said}"
        );

        let ok = true;
        let end = Inner::End {
            n: 1,
            name,
            keys,
            ok,
            hash,
        };
        let replay = replay_of(&end);
        assert!(matches!(
            replay.step(&mut fan_call(), &Fan).1,
            Step::Diverged
        ));
        let said = replay.answer();
        let opening = said.lines().next().unwrap();
        assert!(
            opening.contains("its call 1 (Fan) finished before the stop"),
            "{said}"
        );
        assert!(!opening.contains("may have run"), "{said}");
    }

    /// A call on no record gets a number past every one on record, so its
    /// own records never land under an earlier call's id.
    #[test]
    fn a_call_on_no_record_is_numbered_past_the_records() {
        let end = Inner::End {
            n: 4,
            name: "Fan".into(),
            keys: Vec::new(),
            ok: true,
            hash: Some("another input".into()),
        };
        let replay = replay_of(&end);
        let mut call = fan_call();
        let (n, step) = replay.step(&mut call, &Fan);
        assert!(matches!(step, Step::Run));
        assert_eq!((n, call.id.as_str()), (5, "c1.5"));
        assert_eq!(replay.step(&mut fan_call(), &Fan).0, 6);
    }
}
