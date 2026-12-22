//! Files that changed, and whose doing it was.

use std::collections::VecDeque;

use super::{Effect, Engine, SourceId, StepRef, What, ms, state::Event};
use crate::{
    Change,
    rule::{FileTrigger, MAX_PATHS, Trigger},
};

/// How long a step that ended is remembered: longer than any change of its
/// takes to be told, where the system tells. Where a rule looks now and then
/// (`every`), it is this much longer than that.
const KEPT: u64 = 60 * 1000;

/// A file's time may be this much behind the clock (Linux takes that of its
/// last timer tick).
const COARSE: u64 = 10;

/// When which steps were at work: a file that changed meanwhile may be their
/// doing.
#[derive(Debug, Default)]
pub(super) struct Spans(VecDeque<Span>);

#[derive(Debug)]
struct Span {
    /// The step's start, which no other has.
    token: u64,
    /// The rules whose runs led to it, its own last.
    chain: Vec<String>,
    from: u64,
    to: Option<u64>,
}

impl Spans {
    fn began(&mut self, now: u64, token: u64, chain: Vec<String>, kept: u64) {
        (self.0).retain(|span| span.to.is_none_or(|to| to.saturating_add(kept) >= now));
        self.0.push_back(Span {
            token,
            chain,
            from: now.saturating_sub(COARSE),
            to: None,
        });
    }

    pub(super) fn ended(&mut self, now: u64, token: u64) {
        if let Some(span) = self.0.iter_mut().find(|span| span.token == token) {
            span.to = Some(now);
        }
    }

    /// The clock was set back.
    pub(super) fn set_back(&mut self, by: u64) {
        for span in &mut self.0 {
            span.from = span.from.saturating_sub(by);
            span.to = span.to.map(|to| to.saturating_sub(by));
        }
    }

    /// The rules whose steps were at work at `at`, and those that led to them.
    fn chain(&self, at: u64) -> Vec<String> {
        let mut chain = Vec::new();
        for span in &self.0 {
            if span.from <= at && span.to.is_none_or(|to| at <= to) {
                join(&mut chain, &span.chain);
            }
        }
        chain
    }
}

/// Add `more` to `chain`: each rule as often as in the longer of the two,
/// for `max-chain` counts them.
pub(super) fn join(chain: &mut Vec<String>, more: &[String]) {
    for (at, rule) in more.iter().enumerate() {
        let count = |chain: &[String]| chain.iter().filter(|r| *r == rule).count();
        if count(chain) < count(&more[..=at]) {
            chain.push(rule.clone());
        }
    }
}

impl Engine {
    /// The work of a step that was [started](Effect::Start) begins: what
    /// files change from here to its [end](Self::step_ended) is taken for
    /// its doing. Say so before it can change any.
    pub fn step_began(&mut self, now: u64, step: &StepRef) {
        let run = (self.rules.get(&step.rule))
            .and_then(|armed| armed.state.running.iter().find(|run| run.id == step.run));
        if let Some(run) = run {
            let chain = run.chain(&step.rule);
            let triggers = (self.rules.values()).flat_map(|armed| &armed.rule.on.triggers);
            let looks = triggers.filter_map(|trigger| match trigger {
                Trigger::File(file) => file.files.every.map(ms),
                _ => None,
            });
            let kept = KEPT.saturating_add(looks.max().unwrap_or(0));
            self.spans.began(now, step.token, chain, kept);
        }
    }

    /// Files a rule [watches](Effect::Watch) changed: all that did in a
    /// short while are one event. What changed while a step was at work
    /// counts as caused by it, so a rule does not hear what its own steps
    /// wrote (nor what somebody else wrote meanwhile: who did cannot be
    /// known).
    pub fn changed(&mut self, now: u64, source: &SourceId, changes: Vec<Change>) -> Vec<Effect> {
        if let Some(armed) = source.owner(&mut self.rules) {
            let at = source.trigger;
            armed.live[at].failures = 0;
            armed.stirred(now);
            let rule = armed.rule.clone();
            if let Trigger::File(trigger) = &rule.on.triggers[at] {
                let FileTrigger { types, own, .. } = &**trigger;
                let (mut chain, mut heard, mut mine) = (Vec::new(), Vec::new(), false);
                for change in changes {
                    if !types.is_empty() && !types.contains(&change.kind) {
                        continue;
                    }
                    let mut led = self.spans.chain(change.at);
                    if *own {
                        led.retain(|name| *name != rule.name);
                    }
                    let before = led.iter().filter(|name| **name == rule.name).count();
                    if before >= rule.max_chain as usize {
                        mine = true;
                    } else {
                        join(&mut chain, &led);
                        heard.push(change);
                    }
                }
                if mine {
                    armed.note(now, &mut self.out, What::Cycle);
                }
                if !heard.is_empty() {
                    let mut event = armed.event(now, at, chain);
                    event.tell_of(&heard);
                    armed.hear(now, &self.data, event, &mut self.out);
                }
            }
        }
        self.finish(now)
    }
}

impl Event {
    fn tell_of(&mut self, changes: &[Change]) {
        let paths: Vec<_> = (changes.iter().take(MAX_PATHS))
            .map(|change| change.path.as_str())
            .collect();
        let first = &changes[0];
        for (name, value) in [
            ("type", first.kind.as_str().into()),
            ("path", first.path.as_str().into()),
            ("paths", paths.into()),
            ("files", changes.len().into()),
        ] {
            self.data.insert(name.into(), value);
        }
    }
}
