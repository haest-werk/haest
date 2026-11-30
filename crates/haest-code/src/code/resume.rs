//! A Code call in a durable run: what its program's inner calls record
//! ([`Inner`]), and how a resumed run answers a program the stop cut off
//! ([`cut_off`]).

use std::collections::BTreeMap;

use haest_core::{run::ToolRecord, tool::JsonMap, truncate_middle};
use serde::{Deserialize, Serialize};

/// The most characters an inner call's input keeps in its record.
const INPUT_CHARS: usize = 120;

/// What a Code call records of one inner call, keyed by the call's number
/// in the run (`n`, its id's last part): a `start` before a call with side
/// effects runs (write-ahead), an `end` when any call returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "inner", rename_all = "snake_case")]
pub(crate) enum Inner {
    /// A call with side effects is about to run.
    Start {
        /// Its number in the run.
        n: usize,
        /// The tool.
        name: String,
        /// Its input, short.
        input: String,
    },
    /// A call returned.
    End {
        /// Its number in the run.
        n: usize,
        /// The tool.
        name: String,
        /// Its input, short.
        input: String,
        /// It did not fail.
        ok: bool,
    },
}

/// `input` as one short line: its JSON, cut in the middle past
/// [`INPUT_CHARS`].
pub(crate) fn short_input(input: &JsonMap) -> String {
    let json = serde_json::to_string(input).unwrap_or_default();
    truncate_middle(&json, INPUT_CHARS).0
}

/// How a call fared, as the records say.
enum Fared {
    Ok,
    Failed,
    /// Started (it has side effects), and its end never landed.
    MayHaveRun,
}

/// The answer to a Code call a stop cut off, from what its program
/// recorded (`records`, oldest first): the program did not finish, the
/// calls that finished (ok or failed), and the ones with side effects that
/// started and may have run. A record that does not read as [`Inner`] is
/// the caller's error.
pub(crate) fn cut_off(records: &[Inner]) -> String {
    let mut calls: BTreeMap<usize, (String, String, Fared)> = BTreeMap::new();
    for record in records {
        match record {
            Inner::Start { n, name, input } => {
                calls
                    .entry(*n)
                    .or_insert_with(|| (name.clone(), input.clone(), Fared::MayHaveRun));
            }
            Inner::End { n, name, input, ok } => {
                let fared = if *ok { Fared::Ok } else { Fared::Failed };
                calls.insert(*n, (name.clone(), input.clone(), fared));
            }
        }
    }
    let mut text = String::from(
        "Interrupted: haest stopped before this Code program finished. It did not finish, and it is not run again.",
    );
    let line = |(name, input, _): &(String, String, Fared)| format!("\n- {name} {input}");
    let finished: Vec<String> = (calls.values())
        .filter_map(|c| match c.2 {
            Fared::Ok => Some(format!("{} (ok)", line(c))),
            Fared::Failed => Some(format!("{} (failed)", line(c))),
            Fared::MayHaveRun => None,
        })
        .collect();
    let started: Vec<String> = (calls.values())
        .filter(|c| matches!(c.2, Fared::MayHaveRun))
        .map(line)
        .collect();
    if finished.is_empty() && started.is_empty() {
        text.push_str(" None of its tool calls with side effects had started.");
        return text;
    }
    if !finished.is_empty() {
        text.push_str("\nTool calls it finished:");
        text.extend(finished);
    }
    if !started.is_empty() {
        text.push_str("\nTool calls it started that may have run:");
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
            input: format!("{{\"n\":{n}}}"),
        }
    }

    fn end(n: usize, name: &str, ok: bool) -> Inner {
        Inner::End {
            n,
            name: name.into(),
            input: format!("{{\"n\":{n}}}"),
            ok,
        }
    }

    #[test]
    fn lists_what_finished_and_what_may_have_run() {
        let records = [
            end(1, "Read", true),
            start(2, "Write"),
            end(2, "Write", true),
            start(3, "Bash"),
            end(3, "Bash", false),
            start(4, "Bash"),
        ];
        assert_eq!(
            cut_off(&records),
            "Interrupted: haest stopped before this Code program finished. It did not finish, and it is not run again.\n\
             Tool calls it finished:\n\
             - Read {\"n\":1} (ok)\n\
             - Write {\"n\":2} (ok)\n\
             - Bash {\"n\":3} (failed)\n\
             Tool calls it started that may have run:\n\
             - Bash {\"n\":4}"
        );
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
            serde_json::json!({"inner": "end", "n": 2, "name": "Write", "input": "{\"n\":2}", "ok": true})
        );
    }

    #[test]
    fn cuts_a_long_input_short() {
        let mut input = JsonMap::new();
        input.insert("content".into(), "x".repeat(1000).into());
        assert!(short_input(&input).chars().count() <= INPUT_CHARS + 40);
    }
}
