//! Polls: when an answer is an event, and what became of the last one.

use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::{Map, Value, json};

use super::{
    Answer, Armed, Effect, Engine, Out, SourceId, What, ms,
    sources::{MINUTE, backoff, parsed},
    state::{Event, capped},
};
use crate::{
    ConditionError, JobStatus,
    rule::{Each, Fire, Poll, Trigger},
};

/// The longest answer to a poll, in bytes.
const MAX_ANSWER: usize = 1024 * 1024;

/// How many seen items are kept, at least.
const MIN_SEEN: usize = 2000;

impl Engine {
    /// The answer to a [`Poll`](Effect::Poll). An `Err` says why there is
    /// none.
    pub fn polled(
        &mut self,
        now: u64,
        source: &SourceId,
        answer: Result<Answer, String>,
    ) -> Vec<Effect> {
        if let Some(armed) = source.owner(&mut self.rules) {
            let at = source.trigger;
            let rule = armed.rule.clone();
            armed.live[at].free();
            if let Trigger::Poll(poll) = &rule.on.triggers[at] {
                let readable = answer.and_then(readable);
                let failed = match readable {
                    Ok(answer) => armed.answered(now, &self.data, at, poll, &answer, &mut self.out),
                    Err(error) => Some(error),
                };
                let every = ms(poll.every);
                let pause = match failed {
                    None => {
                        armed.live[at].failures = 0;
                        every
                    }
                    Some(error) => {
                        armed.source_failed(now, at, error, &mut self.out);
                        backoff(every, armed.live[at].failures, every.max(15 * MINUTE))
                    }
                };
                armed.live[at].next = Some(now.saturating_add(pause));
            }
        }
        self.finish(now)
    }
}

impl Armed {
    /// Hear a poll's answer. An error is one that says nothing: it leaves
    /// the rule as it was.
    fn answered(
        &mut self,
        now: u64,
        host: &Map<String, Value>,
        at: usize,
        poll: &Poll,
        answer: &Answer,
        out: &mut Out,
    ) -> Option<String> {
        let digest = {
            let mut hasher = DefaultHasher::new();
            (answer.exit_code, &answer.stdout).hash(&mut hasher);
            hasher.finish()
        };
        let before = self.state.sources[at].digest.replace(digest);
        let changed = before.is_some_and(|before| before != digest);
        let mut event = self.event(now, at, Vec::new());
        for (field, value) in [
            ("exit_code", json!(answer.exit_code)),
            ("text", json!(capped(answer.stdout.trim_end()))),
            ("json", parsed(&answer.stdout)),
            ("changed", json!(changed)),
        ] {
            event.data.insert(field.into(), value);
        }
        let last = Value::from(event.data.clone());
        let said = match &poll.each {
            Some(each) => self.items(now, host, event, each, out),
            None => {
                if answer.exit_code != 0 && answer.stdout.trim().is_empty() {
                    // `test -f x` says something by its exit code alone, a
                    // failed `curl -s` does not: the condition tells.
                    if let Err(error) = self.unmet(now, host, &event) {
                        self.state.sources[at].digest = before;
                        return Some(format!("exit code {}, and {error}", answer.exit_code));
                    }
                }
                self.level(now, host, event, poll, changed, out)
            }
        };
        if let Some(what) = said {
            self.note(now, out, what);
        }
        self.state.sources[at].last = Some(last);
        None
    }

    /// Fire when the conditions start to hold, or when the answer is another
    /// one, once they have for as long as `for` says. A rule that may not
    /// fire yet (its cooldown, its cap) fires at a later poll.
    fn level(
        &mut self,
        now: u64,
        host: &Map<String, Value>,
        event: Event,
        poll: &Poll,
        changed: bool,
        out: &mut Out,
    ) -> Option<What> {
        let at = event.source;
        let was = (self.state.sources[at].level, self.state.sources[at].since);
        let judged = self.judge(now, host, &event, out);
        let source = &mut self.state.sources[at];
        let said = match judged {
            Err(what) => {
                if matches!(what, What::NoMatch { .. }) {
                    (source.level, source.since) = (false, None);
                }
                Some(what)
            }
            Ok(()) => {
                if poll.fire == Fire::Change && changed {
                    (source.level, source.since) = (true, None);
                }
                match (poll.fire, source.level) {
                    (Fire::Rise, true) => Some(What::StillTrue),
                    (Fire::Change, false) => Some(What::Unchanged),
                    _ if now < *source.since.get_or_insert(now) + ms(poll.hold) => {
                        Some(What::Holding)
                    }
                    _ => {
                        let held = self.admit(now, event);
                        let later =
                            matches!(held, Some(What::Cooldown | What::Capped | What::Full));
                        if !later {
                            let source = &mut self.state.sources[at];
                            (source.level, source.since) = (poll.fire == Fire::Rise, None);
                        }
                        held
                    }
                }
            }
        };
        let source = &self.state.sources[at];
        self.dirty |= was != (source.level, source.since);
        said
    }

    /// One event for each item of the answer that is new, and for which the
    /// conditions hold.
    fn items(
        &mut self,
        now: u64,
        host: &Map<String, Value>,
        event: Event,
        each: &Each,
        out: &mut Out,
    ) -> Option<What> {
        let at = event.source;
        let named = match self.named_items(now, host, &event, each) {
            Ok(named) => named,
            Err(error) => {
                let error = error.to_string();
                return Some(What::ConditionFailed { error });
            }
        };
        let keep = MIN_SEEN.max(named.len() * 2);
        let first = self.state.sources[at].seen.is_none();
        let mut seen = self.state.sources[at].seen.take().unwrap_or_default();
        let (mut learned, mut said, mut fired) = (0, None, false);
        for (name, item) in named {
            if seen.contains(&name) {
                continue;
            }
            let mut event = event.clone();
            event.item = Some(item);
            said = match self.judge(now, host, &event, out) {
                Err(What::NoMatch { .. }) => continue,
                Err(what) => Some(what),
                Ok(()) if first && !each.initial => {
                    learned += 1;
                    None
                }
                Ok(()) => {
                    fired = true;
                    self.admit(now, event)
                }
            };
            // Not seen: the next poll brings it again.
            if !matches!(said, None | Some(What::Settling | What::Merged)) {
                break;
            }
            seen.push_back(name);
            self.dirty = true;
        }
        let too_many = seen.len().saturating_sub(keep);
        seen.drain(..too_many);
        self.state.sources[at].seen = Some(seen);
        self.dirty |= first;
        match said {
            None if first && !each.initial => Some(What::Learned { items: learned }),
            None if !fired => Some(What::NothingNew),
            said => said,
        }
    }

    /// The items of an answer, each with its name.
    fn named_items(
        &self,
        now: u64,
        host: &Map<String, Value>,
        event: &Event,
        each: &Each,
    ) -> Result<VecDeque<(String, Value)>, ConditionError> {
        let mut data = self.data(now, host, event);
        let list = each.list.value(&data, JobStatus::Success)?;
        let Value::Array(items) = list else {
            return Err(ConditionError::Failed {
                what: "`each` is no list".into(),
            });
        };
        (items.into_iter())
            .map(|item| {
                data.insert("item".into(), item.clone());
                let name = match each.name.value(&data, JobStatus::Success)? {
                    Value::String(name) => name,
                    other => other.to_string(),
                };
                Ok((name, item))
            })
            .collect()
    }
}

/// An answer that says something. `Err` is why it does not.
fn readable(answer: Answer) -> Result<Answer, String> {
    if answer.stdout.len() > MAX_ANSWER {
        return Err(format!("it printed more than {} KB", MAX_ANSWER / 1024));
    }
    let error = answer.stderr.trim();
    if answer.exit_code != 0 && answer.stdout.trim().is_empty() && !error.is_empty() {
        return Err(format!("exit code {}: {}", answer.exit_code, capped(error)));
    }
    Ok(answer)
}
