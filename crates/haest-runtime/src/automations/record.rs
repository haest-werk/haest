//! Rules kept in the session file, with durable turns on: each is a
//! `tool_state` record under the run key `automations`, its name the call
//! id, written as it stands before the steps it covers start, and once more
//! when it is over. Loops are kept the same way (loops/record.rs).

#[cfg(feature = "durable")]
use std::collections::HashMap;

use haest_automations::Saved;
#[cfg(feature = "durable")]
use haest_core::run::ToolRecord;
use haest_core::run::{Recorder, RunKey, RunStoreRef};
use serde::{Deserialize, Serialize};

use super::program::Spent;

/// The run key the rules' records are kept under: no turn's.
const KEY: &str = "automations";

/// Where the rules are kept.
#[derive(Clone)]
pub(super) struct Records(pub(super) RunStoreRef);

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Written<'a> {
    Kept {
        #[serde(flatten)]
        rule: &'a Saved,
        spent: Spent,
    },
    Ended,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    not(feature = "durable"),
    expect(dead_code, reason = "only a resume reads")
)]
enum Record {
    Kept {
        #[serde(flatten)]
        rule: Box<Saved>,
        #[serde(default)]
        spent: Spent,
    },
    Ended,
}

impl Records {
    pub(super) fn kept(&self, rule: &Saved, spent: Spent) {
        self.note(rule.name(), &Written::Kept { rule, spent });
    }

    pub(super) fn ended(&self, name: &str) {
        self.note(name, &Written::Ended);
    }

    fn note(&self, name: &str, record: &Written<'_>) {
        Recorder::for_call(&self.0, &RunKey::new(KEY), name)
            .note(record)
            .expect("a rule's record is plain JSON");
    }
}

/// What a resumed session's records hold of its rules.
#[cfg(feature = "durable")]
#[derive(Default)]
pub(super) struct Kept {
    /// Each rule not over, as its last record has it.
    pub(super) rules: Vec<Saved>,
    /// What each of them cost.
    pub(super) spent: HashMap<String, Spent>,
    /// How many rules' last records do not read.
    pub(super) unreadable: usize,
}

/// The rules `records` (every tool record of a resumed session) keep.
#[cfg(feature = "durable")]
pub(super) fn read(records: &[ToolRecord]) -> Kept {
    let key = RunKey::new(KEY);
    let mine = (records.iter()).filter(|r| r.key == key.effect_key(&r.call_id));
    // By name: the last one stands.
    let last: std::collections::BTreeMap<_, _> = mine.map(|r| (&r.call_id, r)).collect();
    let mut kept = Kept::default();
    for record in last.into_values() {
        match record.read::<Record>() {
            Ok(Record::Kept { rule, spent }) => {
                kept.spent.insert(rule.name().to_string(), spent);
                kept.rules.push(*rule);
            }
            Ok(Record::Ended) => {}
            Err(_) => kept.unreadable += 1,
        }
    }
    kept
}
