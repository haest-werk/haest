//! The engine with a program around it that does what a test says.

mod limits;
mod polls;
mod properties;
mod restarts;
mod runs;
mod sources;
mod told;

use serde_json::{Value, json};

use super::*;
use crate::{Change, ChangeKind, EventKind, StepKind};

/// 2027-01-15 08:00 UTC.
const T0: u64 = 1_800_000_000_000;
const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;

fn host() -> Host {
    Host::new()
        .step("note", StepKind::new().takes("text"))
        .step("again", StepKind::new().repeatable())
        .step("dear", StepKind::new().spends())
        .step("prompt", StepKind::new().needs("prompt").ends_job().costs())
        .hears(crate::TriggerKind::Job)
        .event(
            "order",
            EventKind::new().types(["paid", "sent"]).fields(["total"]),
        )
        .data("session")
}

fn rule(yaml: &str) -> Rule {
    Rule::from_yaml(yaml, &host()).unwrap_or_else(|e| panic!("{e}\n{yaml}"))
}

/// An engine, the time, and what it asked for that is not done yet.
struct World {
    engine: Engine,
    now: u64,
    polls: Vec<SourceId>,
    listening: Vec<SourceId>,
    steps: Vec<(StepRef, (Work, Value))>,
    cancelled: Vec<StepRef>,
    notices: Vec<Notice>,
    over: Vec<(String, Over)>,
    saved: BTreeMap<String, Saved>,
}

impl World {
    fn new(rules: &[&str]) -> Self {
        let mut world = Self {
            engine: Engine::new(),
            now: T0,
            polls: Vec::new(),
            listening: Vec::new(),
            steps: Vec::new(),
            cancelled: Vec::new(),
            notices: Vec::new(),
            over: Vec::new(),
            saved: BTreeMap::new(),
        };
        for yaml in rules {
            let effects = world.engine.add(T0, rule(yaml));
            world.take(effects);
        }
        world
    }

    fn take(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Record(_) => {}
                Effect::Save(saved) => {
                    self.saved.insert(saved.name().to_string(), saved);
                }
                Effect::Poll { source, .. } => self.polls.push(source),
                Effect::Listen { source, .. }
                | Effect::Follow { source, .. }
                | Effect::Watch { source, .. } => {
                    self.listening.push(source);
                }
                Effect::Unlisten { source } => self.listening.retain(|s| *s != source),
                Effect::Start {
                    step, work, input, ..
                } => {
                    let kept = &self.saved[step.rule()];
                    let run = kept.state.running.iter().find(|r| r.id == step.run());
                    let state = &run.expect("a run is saved before it starts").steps[step.step()];
                    assert!(state.is_running(), "{state:?}");
                    self.engine.step_began(self.now, &step);
                    self.steps.push((step, (work, input)));
                }
                Effect::Cancel { step } => self.cancelled.push(step),
                Effect::Tell { notice, .. } => self.notices.push(notice),
                Effect::Over { rule, why } => {
                    self.saved.remove(rule.name());
                    self.over.push((rule.name().to_string(), why));
                }
            }
        }
    }

    /// Let time pass, waking the engine whenever it asks to be.
    fn pass(&mut self, length: u64) {
        let end = self.now + length;
        while let Some(due) = self.engine.next_deadline().filter(|due| *due <= end) {
            self.now = self.now.max(due);
            let effects = self.engine.tick(self.now);
            self.take(effects);
            let next = self.engine.next_deadline();
            assert!(
                next.is_none_or(|next| next > self.now),
                "{next:?} is not ahead"
            );
        }
        self.now = end;
    }

    /// Answer the one poll that is out.
    fn answer(&mut self, answer: Result<Answer, String>) {
        let source = self.polls.pop().expect("a poll is out");
        assert!(self.polls.is_empty(), "one at a time");
        let effects = self.engine.polled(self.now, &source, answer);
        self.take(effects);
    }

    /// The same, and on to the next poll, a minute later.
    fn poll(&mut self, stdout: &str) -> usize {
        if self.polls.is_empty() {
            self.pass(MINUTE);
        }
        let before = self.steps.len();
        self.answer(Ok(Answer::new(0, stdout, "")));
        self.steps.len() - before
    }

    fn line(&mut self, line: &str) {
        let source = self.listening[0].clone();
        let effects = self.engine.heard(self.now, &source, line);
        self.take(effects);
    }

    fn changed(&mut self, rule: &str, changes: Vec<Change>) {
        let mut sources = self.listening.iter();
        let source = sources.find(|s| s.rule() == rule).expect("it watches");
        let effects = self.engine.changed(self.now, &source.clone(), changes);
        self.take(effects);
    }

    /// The steps that were told to stop did.
    fn stopped(&mut self) {
        for step in std::mem::take(&mut self.cancelled) {
            self.end_step(&step, false);
        }
    }

    fn send(&mut self, kind: &str) {
        let effects = self.engine.dispatch(self.now, kind, json!({}), Vec::new());
        self.take(effects);
    }

    /// End the step that has gone on longest.
    fn end(&mut self, ok: bool) {
        assert!(!self.steps.is_empty(), "a step runs");
        let (step, _) = self.steps.remove(0);
        self.end_step(&step, ok);
    }

    fn end_with(&mut self, end: StepEnd) {
        let (step, _) = self.steps.remove(0);
        let effects = self.engine.step_ended(self.now, &step, end);
        self.take(effects);
    }

    fn rerun(&mut self, from: Rerun) -> Result<(), RunError> {
        let effects = self.engine.rerun(self.now, "x", from)?;
        self.take(effects);
        Ok(())
    }

    fn end_step(&mut self, step: &StepRef, ok: bool) {
        self.steps.retain(|(s, _)| s != step);
        let end = if ok {
            StepEnd::ok(Map::new())
        } else {
            StepEnd::failed("it broke", Map::new())
        };
        let effects = self.engine.step_ended(self.now, step, end);
        self.take(effects);
    }

    /// The commands that run.
    fn going(&self) -> Vec<String> {
        (self.steps.iter())
            .map(|(_, (work, _))| match work {
                Work::Run { script, .. } => script.run.clone(),
                Work::Uses { kind, .. } => kind.clone(),
            })
            .collect()
    }

    fn log(&self, rule: &str) -> Vec<(What, u32)> {
        (self.engine.log(rule))
            .map(|l| (l.entry.what.clone(), l.times))
            .collect()
    }

    fn last(&self, rule: &str) -> What {
        self.log(rule).pop().expect("something happened").0
    }

    /// How its runs ended.
    fn conclusions(&self, rule: &str) -> Vec<Outcome> {
        (self.log(rule).into_iter())
            .filter_map(|(what, _)| match what {
                What::Ran { conclusion, .. } => Some(conclusion),
                _ => None,
            })
            .collect()
    }
}

/// What a step may read.
fn input(step: &(Work, Value)) -> &Value {
    &step.1
}
