//! A Code call in a durable run: what its program's inner calls record
//! ([`Inner`]), and how a resumed run answers a program the stop cut off
//! ([`cut_off`]).

use std::collections::BTreeMap;

use haest_core::{
    run::{RunKey, ToolRecord},
    tool::JsonMap,
};
use serde::{Deserialize, Serialize};

/// The most input names an inner call's record keeps, and the most
/// characters of each.
const KEYS: usize = 16;
const KEY_CHARS: usize = 40;

/// What a Code call records of one inner call, keyed by the call's number
/// in the run (`n`, its id's last part): a `start` before a call with side
/// effects runs (write-ahead), an `end` when any call returns. The tool and
/// its inputs' names, never a value: what a program hands a call may be a
/// secret it worked out, and the record lands in the session file. The
/// input's hash ([`call_hash`]) tells a resumed run that runs the program
/// again whether it makes the same call. The hash is not keyed (no salt):
/// whoever reads the session file can check a guess of a short input (a
/// PIN, a branch name) against it.
///
/// A program in the background records itself too: `background` before it
/// starts, what a resume needs to take it on; `background_done` when it
/// ends on its own, with the result, before the host is handed it; and
/// `background_end` once it is done with (its result taken in, or stopped
/// for good).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "inner", rename_all = "snake_case")]
pub(crate) enum Inner {
    /// A call with side effects is about to run.
    Start {
        /// Its number in the run.
        n: usize,
        /// The tool.
        name: String,
        /// Its inputs' names ([`input_keys`]).
        keys: Vec<String>,
        /// Its input's hash; None in a record from before there was one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hash: Option<String>,
    },
    /// A call returned.
    End {
        /// Its number in the run.
        n: usize,
        /// The tool.
        name: String,
        /// Its inputs' names ([`input_keys`]).
        keys: Vec<String>,
        /// It did not fail.
        ok: bool,
        /// Its input's hash; None in a record from before there was one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hash: Option<String>,
    },
    /// The call started its program in the background, as `program` (`c1`).
    Background {
        program: String,
        /// The durable run the call is in, where the program records.
        run: RunKey,
        /// The program.
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        /// Its deadline.
        timeout_ms: u64,
    },
    /// The program in the background ended on its own, and `text` is what
    /// was handed to the host as its result: written before it is. A
    /// resume hands the same text on again, and runs nothing.
    BackgroundDone { program: String, text: String },
    /// The program in the background is done with: no resume takes it on.
    BackgroundEnd { program: String },
    /// A kind of record a newer haest added, never written here (RS-INT-11):
    /// the rest of the call's records still read. What it says is not known
    /// here, and it may stand for a step with side effects, so a program
    /// with one is never run again ([`has_newer`]), and its answer says that
    /// more of its calls may have run.
    #[serde(other)]
    Newer,
}

/// Whether `records` hold one a newer haest wrote ([`Inner::Newer`]).
pub(crate) fn has_newer(records: &[Inner]) -> bool {
    records.iter().any(|r| matches!(r, Inner::Newer))
}

/// The hash a record keeps of an inner call's input: the same input, the
/// same hash, in every process and every build, whatever order its keys
/// came in ([`haest_core::run::json_input_hash`]).
pub(crate) fn call_hash(input: &JsonMap) -> String {
    haest_core::run::json_input_hash(input)
}

/// The names of `input`'s fields, in order, never their values: at most
/// [`KEYS`], each cut past [`KEY_CHARS`] (`...` marks the cut).
pub(crate) fn input_keys(input: &JsonMap) -> Vec<String> {
    let short = |k: &String| match k.char_indices().nth(KEY_CHARS) {
        Some((at, _)) => format!("{}...", &k[..at]),
        None => k.clone(),
    };
    input.keys().take(KEYS).map(short).collect()
}

/// How a call fared, as the records say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fared {
    Ok,
    Failed,
    /// Started (it has side effects), and its end never landed.
    MayHaveRun,
}

/// One inner call as its records tell it: the tool, its inputs' names, how
/// it fared, its input's hash, and whether it has side effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) name: String,
    pub(crate) keys: Vec<String>,
    pub(crate) fared: Fared,
    pub(crate) hash: Option<String>,
    /// It has side effects: a `start` was written for it (a read has only
    /// an `end`).
    pub(crate) effects: bool,
}

/// Each inner call `records` (oldest first) tell of, by its number: an end
/// says how it fared, a start with no end after it that it may have run (a
/// replay that ran the call again wrote a start after the first run's end).
pub(crate) fn calls(records: &[Inner]) -> BTreeMap<usize, Told> {
    let mut calls: BTreeMap<usize, Told> = BTreeMap::new();
    for record in records {
        match record {
            Inner::Start {
                n,
                name,
                keys,
                hash,
            } => {
                let told = calls.entry(*n).or_insert_with(|| Told {
                    name: name.clone(),
                    keys: keys.clone(),
                    fared: Fared::MayHaveRun,
                    hash: hash.clone(),
                    effects: true,
                });
                told.effects = true;
                // After an end, it is a later run of the call: that end
                // says nothing of this run.
                told.fared = Fared::MayHaveRun;
            }
            Inner::End {
                n,
                name,
                keys,
                ok,
                hash,
            } => {
                let fared = if *ok { Fared::Ok } else { Fared::Failed };
                let (name, keys, hash) = (name.clone(), keys.clone(), hash.clone());
                let effects = calls.get(n).is_some_and(|c| c.effects);
                calls.insert(
                    *n,
                    Told {
                        name,
                        keys,
                        fared,
                        hash,
                        effects,
                    },
                );
            }
            Inner::Background { .. }
            | Inner::BackgroundDone { .. }
            | Inner::BackgroundEnd { .. }
            | Inner::Newer => {}
        }
    }
    calls
}

/// Each inner call `records` (oldest first) tell of, in call order.
pub(crate) fn tally(records: &[Inner]) -> Vec<Told> {
    calls(records).into_values().collect()
}

/// What the answer to a cut-off program opens with when it is not run again.
pub(crate) const NOT_RUN_AGAIN: &str = "Interrupted: haest stopped before this Code program finished. It did not finish, and it is not run again.";

/// What the answer adds when the program's records hold one a newer haest
/// wrote ([`Inner::Newer`]).
pub(crate) const NEWER: &str = "\nIt also recorded steps that a newer haest wrote and this one cannot read: more of its calls may have run.";

/// What the answer adds when the program's records say no call with side
/// effects had started.
pub(crate) const NONE_STARTED: &str = " None of its tool calls with side effects had started.";

/// The answer to a Code call a stop cut off, from what its program
/// recorded (`records`, oldest first, [`tally`]): the program did not
/// finish, the calls that finished (ok or failed), and the ones with side
/// effects that started and may have run, each as its tool and its inputs'
/// names; and, when a newer haest's record is among them, that more may
/// have run. A record that does not read as [`Inner`] is the caller's error.
pub(crate) fn cut_off(records: &[Inner]) -> String {
    told_after(NOT_RUN_AGAIN, records)
}

/// `opening`, then what `records` say of the program's calls ([`cut_off`]).
pub(crate) fn told_after(opening: &str, records: &[Inner]) -> String {
    let calls = tally(records);
    let mut text = String::from(opening);
    let line = |c: &Told| format!("\n- {} {{{}}}", c.name, c.keys.join(", "));
    let finished: Vec<String> = (calls.iter())
        .filter_map(|c| match c.fared {
            Fared::Ok => Some(format!("{} (ok)", line(c))),
            Fared::Failed => Some(format!("{} (failed)", line(c))),
            Fared::MayHaveRun => None,
        })
        .collect();
    let started: Vec<String> = (calls.iter())
        .filter(|c| c.fared == Fared::MayHaveRun)
        .map(line)
        .collect();
    let newer = has_newer(records);
    if finished.is_empty() && started.is_empty() && !newer {
        text.push_str(NONE_STARTED);
        return text;
    }
    if !finished.is_empty() {
        text.push_str("\nTool calls it finished (each with its inputs' names):");
        text.extend(finished);
    }
    if !started.is_empty() {
        text.push_str("\nTool calls it started that may have run (each with its inputs' names):");
        text.extend(started);
    }
    if newer {
        text.push_str(NEWER);
    }
    text
}

/// `records` as the program's [`Inner`] records, one of a kind a newer
/// haest added as [`Inner::Newer`].
///
/// # Errors
///
/// The first record that is not one (no `inner`, or a known kind that
/// does not read), as [`ToolRecord::read`] says.
pub(crate) fn read(records: &[ToolRecord]) -> Result<Vec<Inner>, haest_core::run::RecordError> {
    records.iter().map(ToolRecord::read).collect()
}

/// A program a Code call started in the background, as its records tell it.
#[derive(Debug, Clone)]
pub(crate) struct Behind {
    /// The Code call.
    pub(crate) call_id: String,
    /// Its id (`c1`).
    pub(crate) program: String,
    /// The run the call is in.
    pub(crate) run: RunKey,
    pub(crate) code: String,
    pub(crate) description: Option<String>,
    pub(crate) timeout_ms: u64,
    /// It ended on its own: the result that was handed on.
    pub(crate) done: Option<String>,
    /// Done with: no resume takes it on.
    pub(crate) ended: bool,
}

/// Every program `records` (any run's, any tool's, oldest first) say a
/// Code call started in the background.
pub(crate) fn behind(records: &[ToolRecord]) -> Vec<Behind> {
    let mut found: Vec<Behind> = Vec::new();
    for record in records {
        // Another tool's record is none of these.
        match record.read::<Inner>() {
            Ok(Inner::Background {
                program,
                run,
                code,
                description,
                timeout_ms,
            }) => found.push(Behind {
                call_id: record.call_id.clone(),
                program,
                run,
                code,
                description,
                timeout_ms,
                done: None,
                ended: false,
            }),
            Ok(Inner::BackgroundDone { program, text }) => {
                let of = |b: &&mut Behind| b.call_id == record.call_id && b.program == program;
                if let Some(b) = found.iter_mut().rev().find(of) {
                    b.done = Some(text);
                }
            }
            Ok(Inner::BackgroundEnd { program }) => {
                let of = |b: &&mut Behind| b.call_id == record.call_id && b.program == program;
                if let Some(b) = found.iter_mut().rev().find(of) {
                    b.ended = true;
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn start(n: usize, name: &str) -> Inner {
        Inner::Start {
            n,
            name: name.into(),
            keys: vec!["n".into()],
            hash: None,
        }
    }

    fn end(n: usize, name: &str, ok: bool) -> Inner {
        Inner::End {
            n,
            name: name.into(),
            keys: vec!["n".into()],
            ok,
            hash: None,
        }
    }

    fn told(name: &str, fared: Fared) -> Told {
        // The tests' tools with side effects each have a `start` on record.
        let effects = name != "Read";
        let (name, keys) = (name.into(), vec!["n".into()]);
        Told {
            name,
            keys,
            fared,
            hash: None,
            effects,
        }
    }

    /// A record from before the hash reads, as one with it; the same input
    /// hashes the same.
    #[test]
    fn a_record_without_a_hash_reads_and_a_hash_is_stable() {
        let old = json!({"inner": "start", "n": 1, "name": "Agent", "keys": ["prompt"]});
        let read: Inner = serde_json::from_value(old).unwrap();
        assert!(matches!(read, Inner::Start { hash: None, .. }));
        let input = |p: &str| json!({"prompt": p}).as_object().cloned().unwrap();
        assert_eq!(call_hash(&input("a")), call_hash(&input("a")));
        assert_ne!(call_hash(&input("a")), call_hash(&input("b")));
    }

    /// The order an input's keys came in is not the input: the hash is the
    /// same in a build that keeps that order (serde_json's
    /// `preserve_order`) and in one that sorts them.
    #[test]
    fn a_hash_does_not_follow_the_order_of_the_inputs_keys() {
        let (mut a, mut b) = (JsonMap::new(), JsonMap::new());
        let (mut x, mut y) = (JsonMap::new(), JsonMap::new());
        x.insert("y".into(), 1.into());
        x.insert("x".into(), 2.into());
        y.insert("x".into(), 2.into());
        y.insert("y".into(), 1.into());
        a.insert("prompt".into(), "p".into());
        a.insert("deep".into(), x.into());
        b.insert("deep".into(), y.into());
        b.insert("prompt".into(), "p".into());
        assert_eq!(call_hash(&a), call_hash(&b));
        let sorted = r#"{"deep":{"x":2,"y":1},"prompt":"p"}"#;
        assert_eq!(call_hash(&a), haest_core::run::input_hash(sorted));
    }

    /// An end says how a call fared; a start alone, that it may have run.
    #[test]
    fn tallies_what_finished_and_what_may_have_run() {
        let records = [
            end(1, "Read", true),
            start(2, "Write"),
            end(2, "Write", true),
            start(3, "Bash"),
            end(3, "Bash", false),
            start(4, "Bash"),
        ];
        assert_eq!(
            tally(&records),
            [
                told("Read", Fared::Ok),
                told("Write", Fared::Ok),
                told("Bash", Fared::Failed),
                told("Bash", Fared::MayHaveRun),
            ]
        );
    }

    /// A start after an end is a later run of the same call (a replay ran
    /// it again): until that run's end lands it may have run, whatever the
    /// earlier end said.
    #[test]
    fn a_start_after_an_end_replaces_the_end() {
        let again = [start(1, "Fan"), end(1, "Fan", false), start(1, "Fan")];
        assert_eq!(tally(&again), [told("Fan", Fared::MayHaveRun)]);
        let ended = [again.as_slice(), &[end(1, "Fan", true)]].concat();
        assert_eq!(tally(&ended), [told("Fan", Fared::Ok)]);
    }

    /// The answer lists each call once, under what it fared, as its tool
    /// and its inputs' names.
    #[test]
    fn the_answer_lists_each_call_under_how_it_fared() {
        let text = cut_off(&[
            end(1, "Read", true),
            start(2, "Write"),
            end(3, "Bash", false),
        ]);
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {text}"))
        };
        let (finished, started) = (at("finished"), at("may have run"));
        assert!(finished < at("- Read {n} (ok)") && at("- Bash {n} (failed)") < started);
        assert!(started < at("- Write {n}") && !text.contains("Write {n} ("));
    }

    #[test]
    fn says_when_nothing_with_side_effects_had_started() {
        let text = cut_off(&[]);
        assert!(text.ends_with("None of its tool calls with side effects had started."));
    }

    #[test]
    fn keeps_the_record_shape() {
        let v = serde_json::to_value(end(2, "Write", true)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"inner": "end", "n": 2, "name": "Write", "keys": ["n"], "ok": true})
        );
    }

    /// The names, never the values; at most [`KEYS`], each cut short.
    #[test]
    fn keeps_the_inputs_names_only() {
        let mut input = JsonMap::new();
        input.insert("token".into(), "sk-live-secret".into());
        input.insert("x".repeat(100), 1.into());
        for i in 0..20 {
            input.insert(format!("k{i:02}"), i.into());
        }
        let keys = input_keys(&input);
        assert_eq!(keys.len(), KEYS);
        let one_short_line = |k: &String| k.chars().count() <= KEY_CHARS + 3 && !k.contains('\n');
        assert!(keys.iter().all(one_short_line), "{keys:?}");
        assert!(!format!("{keys:?}").contains("sk-live"), "{keys:?}");
    }
}
