//! A Code call in a durable run: what its program's inner calls record
//! ([`Inner`]), and how a resumed run answers a program the stop cut off
//! ([`cut_off`]).

use std::collections::BTreeMap;

use haest_core::{run::ToolRecord, tool::JsonMap};
use serde::{Deserialize, Serialize};

/// The most input names an inner call's record keeps, and the most
/// characters of each.
const KEYS: usize = 16;
const KEY_CHARS: usize = 40;

/// What a Code call records of one inner call, keyed by the call's number
/// in the run (`n`, its id's last part): a `start` before a call with side
/// effects runs (write-ahead), an `end` when any call returns. The tool and
/// its inputs' names, never a value: what a program hands a call may be a
/// secret it worked out, and the record lands in the session file.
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
    },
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

/// One inner call as its records tell it: the tool, its inputs' names, and
/// how it fared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) name: String,
    pub(crate) keys: Vec<String>,
    pub(crate) fared: Fared,
}

/// Each inner call `records` (oldest first) tell of, in call order: an end
/// says how it fared, a start alone that it may have run.
pub(crate) fn tally(records: &[Inner]) -> Vec<Told> {
    let mut calls: BTreeMap<usize, Told> = BTreeMap::new();
    for record in records {
        match record {
            Inner::Start { n, name, keys } => {
                calls.entry(*n).or_insert_with(|| Told {
                    name: name.clone(),
                    keys: keys.clone(),
                    fared: Fared::MayHaveRun,
                });
            }
            Inner::End { n, name, keys, ok } => {
                let fared = if *ok { Fared::Ok } else { Fared::Failed };
                let (name, keys) = (name.clone(), keys.clone());
                calls.insert(*n, Told { name, keys, fared });
            }
        }
    }
    calls.into_values().collect()
}

/// The answer to a Code call a stop cut off, from what its program
/// recorded (`records`, oldest first, [`tally`]): the program did not
/// finish, the calls that finished (ok or failed), and the ones with side
/// effects that started and may have run, each as its tool and its inputs'
/// names. A record that does not read as [`Inner`] is the caller's error.
pub(crate) fn cut_off(records: &[Inner]) -> String {
    let calls = tally(records);
    let mut text = String::from(
        "Interrupted: haest stopped before this Code program finished. It did not finish, and it is not run again.",
    );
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
    if finished.is_empty() && started.is_empty() {
        text.push_str(" None of its tool calls with side effects had started.");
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
    text
}

/// `records` as the program's [`Inner`] records.
///
/// # Errors
///
/// The first record that is not one, as [`ToolRecord::read`] says.
pub(crate) fn read(records: &[ToolRecord]) -> Result<Vec<Inner>, haest_core::run::RecordError> {
    records.iter().map(ToolRecord::read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(n: usize, name: &str) -> Inner {
        Inner::Start {
            n,
            name: name.into(),
            keys: vec!["n".into()],
        }
    }

    fn end(n: usize, name: &str, ok: bool) -> Inner {
        Inner::End {
            n,
            name: name.into(),
            keys: vec!["n".into()],
            ok,
        }
    }

    fn told(name: &str, fared: Fared) -> Told {
        let (name, keys) = (name.into(), vec!["n".into()]);
        Told { name, keys, fared }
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
