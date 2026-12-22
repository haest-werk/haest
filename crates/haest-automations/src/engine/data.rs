//! What expressions read: `event`, `prev`, `rule`, `inputs`, `now`, `item`,
//! `steps` and the host's own data.

use serde_json::{Map, Value, json};

use super::{Armed, state::Event};
use crate::{
    Rule,
    rule::{EVERY_EVENT, Trigger},
};

/// A point in time as CEL's `timestamp()` reads it.
pub(super) fn time(ms: u64) -> Value {
    (i64::try_from(ms).ok())
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or(Value::Null, |at| {
            at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                .into()
        })
}

/// An event with every field any trigger of the rule sends, so that a
/// condition finds a `null` and not a missing name in another's event.
pub(super) fn empty_event(rule: &Rule, source: usize, now: u64) -> Map<String, Value> {
    let kinds = rule.on.triggers.iter().map(Trigger::kind);
    let mut data: Map<_, _> = (kinds.flat_map(|kind| kind.fields()))
        .chain(&EVERY_EVENT)
        .map(|field| (field.to_string(), Value::Null))
        .collect();
    let trigger = rule.on.triggers[source].kind().name();
    data.insert("trigger".into(), trigger.into());
    data.insert("at".into(), time(now));
    data.insert("count".into(), 1.into());
    data.insert("earlier".into(), json!([]));
    data
}

/// Each input a run by hand takes, with its default or `null`.
pub(super) fn default_inputs(rule: &Rule) -> Map<String, Value> {
    (rule.on.triggers.iter())
        .filter_map(|trigger| match trigger {
            Trigger::WorkflowDispatch { inputs } => Some(inputs),
            _ => None,
        })
        .flatten()
        .map(|input| {
            let default = input.default.clone().unwrap_or(Value::Null);
            (input.name.clone(), default)
        })
        .collect()
}

impl Armed {
    /// Everything an expression of this rule reads about `event`.
    pub(super) fn data(
        &self,
        now: u64,
        host: &Map<String, Value>,
        event: &Event,
    ) -> Map<String, Value> {
        let state = &self.state;
        let mut data = host.clone();
        let previous = state.sources.get(event.source).and_then(|s| s.last.clone());
        let previous = previous.unwrap_or_else(|| {
            let mut none = empty_event(&self.rule, event.source, now);
            none.insert("at".into(), Value::Null);
            none.into()
        });
        data.insert("prev".into(), previous);
        data.insert("event".into(), event.data.clone().into());
        data.insert("inputs".into(), event.inputs.clone().into());
        data.insert("now".into(), time(now));
        data.insert(
            "rule".into(),
            json!({
                "name": self.rule.name,
                "runs": state.runs,
                "last_fired": state.last_fired.map_or(Value::Null, time),
                "failures": state.failures,
            }),
        );
        data.extend((event.item.clone()).map(|item| ("item".to_string(), item)));
        data
    }
}
