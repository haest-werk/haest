//! What other programs, other rules and a hand tell the engine.

use serde_json::{Map, Value, json};

use super::{Effect, Engine, Inner, RunError, hear::MAX_WAITING};
use crate::rule::Trigger;

impl Engine {
    /// Something another program sent. `chain` names the rules whose runs
    /// led to it, as the [`Start`](Effect::Start) that caused it had them.
    pub fn dispatch(
        &mut self,
        now: u64,
        kind: impl Into<String>,
        payload: Value,
        chain: Vec<String>,
    ) -> Vec<Effect> {
        self.out.inner.push_back(Inner::Dispatch {
            kind: kind.into(),
            payload,
            chain,
        });
        self.finish(now)
    }

    /// Run a rule by hand, a paused one too: its conditions and limits are
    /// not asked. A text is read as the type its input has.
    ///
    /// # Errors
    ///
    /// The rule is not there, is not run by hand or has stopped, or the
    /// inputs are not those it takes.
    pub fn run(
        &mut self,
        now: u64,
        name: &str,
        inputs: &Map<String, Value>,
    ) -> Result<Vec<Effect>, RunError> {
        let armed = (self.rules.get_mut(name)).ok_or_else(|| RunError::NoRule {
            rule: name.to_string(),
        })?;
        let rule = armed.rule.clone();
        let by_hand = rule.on.triggers.iter().enumerate();
        let (at, known) = by_hand
            .filter_map(|(at, trigger)| match trigger {
                Trigger::WorkflowDispatch { inputs } => Some((at, inputs)),
                _ => None,
            })
            .next()
            .ok_or_else(|| RunError::NotByHand {
                rule: name.to_string(),
            })?;
        if armed.state.stopped {
            return Err(RunError::Stopped { rule: name.into() });
        }
        if armed.state.waiting.len() >= MAX_WAITING {
            return Err(RunError::Full { rule: name.into() });
        }
        let mut event = armed.event(now, at, Vec::new());
        event.by_hand = true;
        for (input, value) in inputs {
            let wrong = || RunError::WrongInput {
                input: input.clone(),
            };
            let kind = (known.iter().find(|i| i.name == *input))
                .map(|i| &i.kind)
                .ok_or_else(|| RunError::UnknownInput {
                    input: input.clone(),
                })?;
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Bool(_) | Value::Number(_) => value.to_string(),
                _ => return Err(wrong()),
            };
            let value = kind.read(&text).ok_or_else(wrong)?;
            event.inputs.insert(input.clone(), value);
        }
        let missing = known
            .iter()
            .find(|i| i.required && event.inputs[&i.name].is_null());
        if let Some(input) = missing {
            return Err(RunError::MissingInput {
                input: input.name.clone(),
            });
        }
        (event.data).insert("inputs".into(), event.inputs.clone().into());
        if let Some(what) = armed.queue(now, event) {
            armed.note(now, &mut self.out, what);
        }
        Ok(self.finish(now))
    }

    /// Hand what a rule caused to the rules that listen for it.
    pub(super) fn tell_rules(&mut self, now: u64, inner: &Inner) {
        for armed in self.rules.values_mut() {
            let rule = armed.rule.clone();
            for (at, _) in (rule.on.triggers.iter().enumerate()).filter(|(_, t)| inner.wakes(t)) {
                let mut event = armed.event(now, at, inner.chain().to_vec());
                let fields = inner.fields().into_iter();
                (event.data).extend(fields.map(|(name, value)| (name.to_string(), value)));
                armed.hear(now, &self.data, event, &mut self.out);
            }
        }
    }
}

impl Inner {
    fn chain(&self) -> &[String] {
        match self {
            Self::Dispatch { chain, .. } | Self::Run { chain, .. } => chain,
        }
    }

    fn wakes(&self, trigger: &Trigger) -> bool {
        match (self, trigger) {
            (Self::Dispatch { kind, .. }, Trigger::RepositoryDispatch { types }) => {
                types.is_empty() || types.contains(kind)
            }
            (
                Self::Run {
                    rule, conclusion, ..
                },
                Trigger::WorkflowRun { rules, types },
            ) => {
                let moment = match conclusion {
                    None => types.requested,
                    Some(_) => types.completed,
                };
                moment && rules.contains(rule)
            }
            _ => false,
        }
    }

    fn fields(&self) -> Vec<(&'static str, Value)> {
        match self {
            Self::Dispatch { kind, payload, .. } => {
                vec![("type", json!(kind)), ("client_payload", payload.clone())]
            }
            Self::Run {
                rule, conclusion, ..
            } => vec![
                (
                    "type",
                    json!(conclusion.map_or("requested", |_| "completed")),
                ),
                ("workflow", json!(rule)),
                ("conclusion", json!(conclusion.map(|c| c.as_str()))),
            ],
        }
    }
}
