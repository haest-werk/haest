//! A run: its steps in their order, some of them side by side.

use serde_json::{Map, Value, json};

use super::{
    Effect, Engine, Inner, Notice, Out, Outcome, StepEnd, StepRef, What, Work,
    exit::EXIT,
    ms,
    state::{Run, StepState},
};
use crate::{
    ConditionError, Rule,
    condition::{Clock, Condition, Data, JobStatus},
    rule::{Action, Step, Then, Var},
};

/// The most background steps of a run at a time: GitHub's number.
const MAX_BACKGROUND: usize = 10;

/// How many failed runs in a row the human hears of.
const TELL_AT: u32 = 3;

/// What is to be done with a step whose turn it is.
enum Turn {
    /// Its turn is not over.
    Stay,
    /// Go on with the next one.
    On,
    Start(Work, Value),
    End(Outcome, Option<String>),
}

impl Engine {
    /// A step that was [started](Effect::Start) has ended. Say so of one
    /// that was told to stop too, and of one whose rule is gone.
    pub fn step_ended(&mut self, now: u64, step: &StepRef, mut end: StepEnd) -> Vec<Effect> {
        self.spans.ended(now, step.token);
        let state = (self.rules.get(&step.rule))
            .and_then(|armed| armed.state.running.iter().find(|run| run.id == step.run))
            .and_then(|run| run.steps.get(step.step));
        if let Some(StepState::Running { token, told, .. }) = state
            && *token == step.token
        {
            let outcome = match (end.ok, *told) {
                (true, _) => Outcome::Success,
                (false, true) => Outcome::Cancelled,
                (false, false) => Outcome::Failure,
            };
            let outputs = end.capped_outputs();
            self.end_step(
                now, &step.rule, step.run, step.step, outcome, outputs, end.error,
            );
            self.advance(now, &step.rule, step.run);
        }
        self.finish(now)
    }

    /// Start the runs of events whose turn it is: one for each group that
    /// has none going, the oldest event first.
    pub(super) fn start_waiting(&mut self, now: u64) {
        loop {
            if let Some((name, at)) = self.next_in_line() {
                self.begin(now, &name, at);
            } else if !self.make_way(now) {
                return;
            }
        }
    }

    /// The rule that comes next, and which of its events.
    fn next_in_line(&self) -> Option<(String, usize)> {
        (self.rules.iter())
            .filter(|(_, armed)| !self.busy(&armed.rule.concurrency.group))
            .filter_map(|(name, armed)| {
                let at = armed.first_waiting()?;
                Some((armed.state.waiting[at].at, name, at))
            })
            .min()
            .map(|(_, name, at)| (name.clone(), at))
    }

    fn busy(&self, group: &str) -> bool {
        (self.rules.values())
            .any(|a| (a.state.running.iter()).any(|run| run.group(&a.rule) == group))
    }

    fn begin(&mut self, now: u64, name: &str, at: usize) {
        let armed = self.rules.get_mut(name).expect("it was just found");
        let mut event = armed.state.waiting.remove(at).expect("it was just found");
        let mut steps = std::mem::take(&mut event.steps);
        steps.resize_with(armed.rule.steps.len(), StepState::default);
        let left = (armed.rule.steps.iter().zip(&steps)).any(|(step, state)| step.left(state));
        armed.state.runs += 1;
        let run = armed.state.runs;
        let chain = with(event.chain.clone(), name);
        armed.state.running.push(Run {
            id: run,
            event,
            steps,
            left,
            ..Run::default()
        });
        armed.dirty = true;
        armed.note(now, &mut self.out, What::Fired { run });
        self.out.inner.push_back(Inner::Run {
            chain,
            rule: name.to_string(),
            conclusion: None,
        });
        self.advance(now, name, run);
    }

    /// Stop the runs that a waiting one is to take the place of; whether
    /// there were any.
    fn make_way(&mut self, now: u64) -> bool {
        let groups: Vec<_> = (self.rules.values())
            .filter(|armed| armed.first_waiting().is_some())
            .filter(|armed| armed.rule.concurrency.then == Then::Cancel)
            .map(|armed| armed.rule.concurrency.group.clone())
            .collect();
        let mut stopped = Vec::new();
        for (name, armed) in &mut self.rules {
            for run in armed.state.running.iter_mut().filter(|run| !run.cancelled) {
                if groups.iter().any(|group| group == run.group(&armed.rule)) {
                    run.stop(name, &mut self.out);
                    armed.dirty = true;
                    stopped.push((name.clone(), run.id));
                }
            }
        }
        // One with nothing left to stop is over already.
        for (name, run) in &stopped {
            self.advance(now, name, *run);
        }
        !stopped.is_empty()
    }

    /// Say of each event that still waits that it does, once.
    pub(super) fn note_queued(&mut self, now: u64) {
        for armed in self.rules.values_mut() {
            let fresh = (armed.state.waiting.iter_mut())
                .filter_map(|event| std::mem::take(&mut event.fresh).then_some(()))
                .count();
            for _ in 0..fresh {
                armed.note(now, &mut self.out, What::Queued);
            }
        }
    }

    /// End the steps that took longer than they may.
    pub(super) fn time_out(&mut self, now: u64, name: &str) {
        let Some(armed) = self.rules.get(name) else {
            return;
        };
        let mut late = Vec::new();
        for run in &armed.state.running {
            let rule = run.rule.as_ref().unwrap_or(&armed.rule);
            for (at, since) in run.running() {
                if since.saturating_add(ms(rule.steps[at].timeout)) <= now {
                    late.push((run.id, at));
                }
            }
        }
        for (run, at) in late {
            let armed = self.rules.get_mut(name).expect("it was there");
            if let Some(run) = armed.run_mut(run) {
                run.tell_to_stop(name, at, &mut self.out);
            }
            let error = Some("it took longer than its `timeout-minutes`".to_string());
            self.end_step(now, name, run, at, Outcome::Failure, Map::new(), error);
            self.advance(now, name, run);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "one step's end, whole")]
    pub(super) fn end_step(
        &mut self,
        now: u64,
        name: &str,
        run: u64,
        at: usize,
        outcome: Outcome,
        outputs: Map<String, Value>,
        error: Option<String>,
    ) {
        let Some((armed, run)) = self.rules.get_mut(name).and_then(|armed| {
            let place = armed.state.running.iter().position(|r| r.id == run)?;
            Some((armed, place))
        }) else {
            return;
        };
        let rule = armed.rule.clone();
        let going = &mut armed.state.running[run];
        let rule = going.rule.clone().unwrap_or(rule);
        going.end(at, outcome, outputs);
        // A background step's failure is its `wait`'s to find.
        going.failed |= !rule.steps[at].background && going.spoiled_by(&rule, at);
        let what = What::Step {
            run: going.id,
            step: rule.steps[at].label.clone(),
            outcome,
            error,
        };
        armed.dirty = true;
        armed.note(now, &mut self.out, what);
    }

    /// Go on with a run as far as it goes without waiting.
    pub(super) fn advance(&mut self, now: u64, name: &str, id: u64) {
        loop {
            let Some(armed) = self.rules.get(name) else {
                return;
            };
            let Some(run) = armed.state.running.iter().find(|run| run.id == id) else {
                return;
            };
            let rule = run.rule.clone().unwrap_or_else(|| armed.rule.clone());
            let at = run.at;
            let turn = match rule.steps.get(at) {
                None if run.running().next().is_some() => return,
                None => return self.end_run(now, name, id, &rule),
                Some(step) => {
                    let mut data = armed.data(now, &self.data, &run.event);
                    data.insert("steps".into(), run.steps_data(&rule));
                    run.turn(&rule, step, &data, armed.state.spent.today(now))
                }
            };
            match turn {
                Turn::Stay => return,
                Turn::On => {}
                Turn::Start(work, input) => self.start(now, name, id, at, work, input),
                Turn::End(outcome, error) => {
                    self.end_step(now, name, id, at, outcome, Map::new(), error);
                }
            }
            let armed = self.rules.get_mut(name).expect("its run goes on");
            let run = armed.run_mut(id).expect("it goes on");
            match &rule.steps[at].action {
                Action::Wait(on) if !run.steps[at].is_running() => {
                    run.failed |= on.iter().any(|at| run.spoiled_by(&rule, *at));
                    run.end(at, Outcome::Success, Map::new());
                }
                Action::Cancel(which) => {
                    run.tell_to_stop(name, *which, &mut self.out);
                    run.end(at, Outcome::Success, Map::new());
                }
                _ => {}
            }
            if !run.steps[at].is_running() || rule.steps[at].background {
                run.at += 1;
            } else {
                return;
            }
        }
    }

    fn start(&mut self, now: u64, name: &str, id: u64, at: usize, work: Work, input: Value) {
        let token = self.token();
        let armed = self.rules.get_mut(name).expect("its run goes on");
        let run = armed.run_mut(id).expect("it goes on");
        let chain = run.chain(name);
        // The engine's own kinds: done as soon as they are said.
        if let Work::Uses { kind, with } = &work
            && kind == EXIT
        {
            return self.exit(now, name, id, at, with);
        }
        if let Work::Uses { kind, with } = &work
            && kind == "dispatch"
        {
            let kind = match &with["event-type"] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            self.out.inner.push_back(Inner::Dispatch {
                kind,
                payload: with.get("client-payload").cloned().unwrap_or_default(),
                chain,
            });
            return self.end_step(now, name, id, at, Outcome::Success, Map::new(), None);
        }
        run.steps[at] = StepState::Running {
            since: now,
            told: false,
            token,
        };
        let step = StepRef {
            rule: name.to_string(),
            run: id,
            step: at,
            token,
        };
        self.out.then.push(Effect::Start {
            step,
            work,
            input,
            chain,
        });
    }

    fn end_run(&mut self, now: u64, name: &str, id: u64, rule: &Rule) {
        let armed = self.rules.get_mut(name).expect("its run goes on");
        let place = armed.state.running.iter().position(|run| run.id == id);
        let mut run = armed.state.running.remove(place.expect("it goes on"));
        // Those no `wait` came for.
        run.failed |= (0..rule.steps.len()).any(|at| run.spoiled_by(rule, at));
        let conclusion = run.conclusion();
        match conclusion {
            Outcome::Failure => {
                armed.state.failures += 1;
                if armed.state.failures == TELL_AT {
                    self.out.tell(name, Notice::RunsFail);
                }
            }
            Outcome::Success => armed.state.failures = 0,
            _ => {}
        }
        armed.dirty = true;
        let what = What::Ran {
            run: id,
            conclusion,
        };
        armed.note(now, &mut self.out, what);
        self.out.inner.push_back(Inner::Run {
            rule: name.to_string(),
            conclusion: Some(conclusion),
            chain: run.chain(name),
        });
        // One of another version of the rule has other steps.
        let armed = self.rules.get_mut(name).expect("it was there");
        armed.state.unwell =
            (conclusion != Outcome::Success && run.rule.is_none()).then(|| Box::new(run));
    }
}

impl Run {
    /// The rules whose runs led to what it does, its own, `name`, last.
    pub(super) fn chain(&self, name: &str) -> Vec<String> {
        with(self.event.chain.clone(), name)
    }

    /// The steps that run, and since when.
    fn running(&self) -> impl Iterator<Item = (usize, u64)> {
        (self.steps.iter().enumerate()).filter_map(|(at, state)| match state {
            StepState::Running { since, .. } => Some((at, *since)),
            _ => None,
        })
    }

    pub(super) fn timeouts<'a>(&'a self, rule: &'a Rule) -> impl Iterator<Item = u64> + 'a {
        let rule = self.rule.as_deref().unwrap_or(rule);
        self.running()
            .map(|(at, since)| since.saturating_add(ms(rule.steps[at].timeout)))
    }

    /// Stop the whole run: what runs is told to, and the steps after it run
    /// only when they say `cancelled()` or `always()`.
    pub(super) fn stop(&mut self, rule: &str, out: &mut Out) {
        if !std::mem::replace(&mut self.cancelled, true) {
            self.stopped_at = self.at;
        }
        self.stop_steps(rule, out);
    }

    /// Tell every step that runs to stop.
    pub(super) fn stop_steps(&mut self, rule: &str, out: &mut Out) {
        for at in 0..self.steps.len() {
            self.tell_to_stop(rule, at, out);
        }
    }

    fn tell_to_stop(&mut self, rule: &str, at: usize, out: &mut Out) {
        if let StepState::Running { told, token, .. } = &mut self.steps[at]
            && !std::mem::replace(told, true)
        {
            let step = StepRef {
                rule: rule.to_string(),
                run: self.id,
                step: at,
                token: *token,
            };
            out.then.push(Effect::Cancel { step });
        }
    }

    /// What to do now that `step`, the one at `at`, has its turn.
    /// Its rule has cost `usd` today.
    fn turn(&self, rule: &Rule, step: &Step, data: &Map<String, Value>, usd: f64) -> Turn {
        match &self.steps[self.at] {
            StepState::Ended { .. } => return Turn::On,
            StepState::Running { .. } if step.background => return Turn::On,
            StepState::Running { .. } => return Turn::Stay,
            StepState::Waiting => {}
        }
        match &step.action {
            Action::Wait(on) if on.iter().any(|at| self.steps[*at].is_running()) => {
                return Turn::Stay;
            }
            Action::Wait(_) | Action::Cancel(_) => return Turn::On,
            Action::Run { .. } | Action::Uses { .. } => {}
        }
        let (clock, status) = (Clock::new(), self.status());
        let asked = Data::new(&clock, data, status);
        match applies(step.condition.as_ref(), &asked, status) {
            Err(error) => {
                let error = format!("its `if` could not be read: {error}");
                return Turn::End(Outcome::Failure, Some(error));
            }
            Ok(false) => return Turn::End(Outcome::Skipped, None),
            Ok(true) => {}
        }
        let beside = self.running().filter(|(at, _)| rule.steps[*at].background);
        if step.background && beside.count() >= MAX_BACKGROUND {
            return Turn::Stay;
        }
        if let Action::Uses {
            most_usd: Some(most),
            ..
        } = &step.action
            && usd >= *most
        {
            let error = format!(
                "its rule cost ${usd:.2} today, and `max-daily-usd` lets this step begin below ${most}"
            );
            return Turn::End(Outcome::Failure, Some(error));
        }
        match work(&step.action, &asked) {
            Ok(work) => Turn::Start(
                work,
                json!({
                    "event": data["event"],
                    "steps": data["steps"],
                    "inputs": data["inputs"],
                    "item": data.get("item"),
                }),
            ),
            Err(error) => Turn::End(Outcome::Failure, Some(error.to_string())),
        }
    }
}

/// Whether a step runs: a condition that does not ask how the job stands
/// also needs it to stand well.
fn applies(
    condition: Option<&Condition>,
    data: &Data<'_>,
    status: JobStatus,
) -> Result<bool, ConditionError> {
    let well = status == JobStatus::Success;
    match condition {
        None => Ok(well),
        Some(condition) if condition.asks_status() => condition.holds(data),
        Some(condition) => Ok(well && condition.holds(data)?),
    }
}

fn work(action: &Action, data: &Data<'_>) -> Result<Work, ConditionError> {
    Ok(match action {
        Action::Run { script, env: vars } => {
            let (mut env, mut secrets) = (Vec::new(), Vec::new());
            for (name, var) in vars {
                let name = name.clone();
                match var {
                    Var::Secret(secret) => secrets.push((name, secret.command.clone())),
                    Var::Data(value) => env.push(match value.fill(data)? {
                        Value::String(text) => (name, text),
                        other => (name, other.to_string()),
                    }),
                }
            }
            Work::Run {
                script: script.clone(),
                env,
                secrets,
            }
        }
        Action::Uses { kind, with, .. } => Work::Uses {
            kind: kind.clone(),
            with: (with.iter())
                .map(|(name, value)| Ok((name.clone(), value.fill(data)?)))
                .collect::<Result<_, ConditionError>>()?,
        },
        Action::Wait(_) | Action::Cancel(_) => unreachable!("they start nothing"),
    })
}

fn with(mut chain: Vec<String>, rule: &str) -> Vec<String> {
    chain.push(rule.to_string());
    chain
}
