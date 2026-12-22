//! The engine on tokio: it looks at the clock, runs the commands, and has
//! the program do its own steps.

mod process;
mod program;

use std::{
    collections::{HashMap, VecDeque},
    fmt,
    future::Future,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Duration,
};

pub use process::run_process;
pub use program::{Command, Lines, Program, StepRun};
use serde_json::{Map, Value, json};
use tokio::{runtime::Handle, sync::Notify, task::AbortHandle};

use crate::{
    Answer, Effect, Engine, Host, Logged, Rule, RuleError, RunError, Saved, SourceId, Status,
    StepEnd, StepRef, Work,
};

/// The longest sleep without a look at the clock: a machine that slept
/// stopped the timer too.
const MAX_SLEEP: Duration = Duration::from_secs(60);

/// How long a poll's command may take, at most and at least: as long as its
/// answer is no older than the poll after it.
const POLL_TIME: Duration = Duration::from_secs(120);

/// Runs rules: a cheap `Clone`, whose clones are the one runner. Everything
/// it started is stopped when the last is dropped.
///
/// # Examples
///
/// ```
/// use async_trait::async_trait;
/// use haest_automations::{Host, Program, Rule, Runner, StepEnd, StepKind, StepRun};
///
/// struct Printer;
///
/// #[async_trait]
/// impl Program for Printer {
///     async fn step(&self, step: StepRun) -> StepEnd {
///         println!("{}: {}", step.rule, step.with["text"]);
///         StepEnd::ok(Default::default())
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let host = Host::new().step("print", StepKind::new().needs("text"));
/// let runner = Runner::new(Printer);
/// runner.add(Rule::from_yaml(
///     "name: tick\non: { schedule: { every: 1s } }\nsteps:\n  - uses: print\n    with: { text: tock }\n",
///     &host,
/// )?);
/// assert_eq!(runner.status("tick").unwrap().runs, 0);
/// # Ok(())
/// # }
/// ```
pub struct Runner<P: Program>(Arc<Owner<P>>);

/// What the runners share. The tasks hold the rest too, so this is what
/// tells when the last runner is gone.
struct Owner<P: Program>(Arc<Inner<P>>);

impl<P: Program> Drop for Owner<P> {
    fn drop(&mut self) {
        let tasks = held(&self.0.tasks).take();
        tasks
            .into_iter()
            .flatten()
            .for_each(|(_, task)| task.abort());
        self.0.changed.notify_one();
    }
}

impl<P: Program> Clone for Runner<P> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<P: Program> fmt::Debug for Runner<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runner").finish_non_exhaustive()
    }
}

struct Inner<P> {
    program: P,
    engine: Mutex<Engine>,
    /// What runs for the engine; None once the last runner is gone.
    tasks: Mutex<Option<HashMap<Task, AbortHandle>>>,
    /// The next deadline is another one.
    changed: Arc<Notify>,
    tokio: Handle,
    this: Weak<Self>,
}

/// What a task does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Task {
    Source(SourceId),
    Step(StepRef),
}

/// Nothing that can panic runs under these locks but the engine and the
/// program's own notes: a poisoned one is a bug in those.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("a rule or the program's note panicked")
}

impl<P: Program> Runner<P> {
    /// One with no rules yet, on the tokio runtime it is called in.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime.
    pub fn new(program: P) -> Self {
        let changed = Arc::new(Notify::new());
        let inner = Arc::new_cyclic(|this| Inner {
            program,
            engine: Mutex::new(Engine::new()),
            tasks: Mutex::new(Some(HashMap::new())),
            changed: changed.clone(),
            tokio: Handle::current(),
            this: this.clone(),
        });
        inner
            .tokio
            .spawn(keep_time(Arc::downgrade(&inner), changed));
        Self(Arc::new(Owner(inner)))
    }

    fn inner(&self) -> &Inner<P> {
        &self.0.0
    }

    /// The program.
    pub fn program(&self) -> &P {
        &self.inner().program
    }

    /// Data of the host's own ([`Host::data`]).
    pub fn set_data(&self, name: impl Into<String>, value: Value) {
        held(&self.inner().engine).set_data(name, value);
    }

    /// Arm a rule ([`Engine::add`]).
    pub fn add(&self, rule: Rule) {
        self.inner().with(|engine, now| engine.add(now, rule));
    }

    /// Go on with all the saved rules ([`Engine::restore`]). These are the
    /// ones that do not load any more, each with why.
    pub fn restore(
        &self,
        saved: impl IntoIterator<Item = Saved>,
        host: &Host,
    ) -> Vec<(Saved, RuleError)> {
        let mut lost = Vec::new();
        self.inner().with(|engine, now| {
            let effects;
            (effects, lost) = engine.restore(now, saved, host);
            effects
        });
        lost
    }

    /// Take a rule away and stop its runs; whether there was one.
    pub fn remove(&self, name: &str) -> bool {
        let there = self.status(name).is_some();
        self.inner().with(|engine, now| engine.remove(now, name));
        there
    }

    /// Pause a rule ([`Engine::pause`]).
    pub fn pause(&self, name: &str) {
        self.inner().with(|engine, now| engine.pause(now, name));
    }

    /// Go on with a paused rule.
    pub fn resume(&self, name: &str) {
        self.inner().with(|engine, now| engine.resume(now, name));
    }

    /// Run a rule by hand ([`Engine::run`]).
    ///
    /// # Errors
    ///
    /// The rule is not there or is not run by hand, or the inputs are not
    /// those it takes.
    pub fn run(&self, name: &str, inputs: &Map<String, Value>) -> Result<(), RunError> {
        self.inner()
            .try_with(|engine, now| engine.run(now, name, inputs))
    }

    /// Stop the runs of a rule, all or the one with this number.
    pub fn cancel(&self, name: &str, run: Option<u64>) {
        self.inner()
            .with(|engine, now| engine.cancel(now, name, run));
    }

    /// Send the rules an event ([`Engine::dispatch`]).
    pub fn dispatch(&self, kind: impl Into<String>, payload: Value, chain: Vec<String>) {
        self.inner()
            .with(|engine, now| engine.dispatch(now, kind, payload, chain));
    }

    /// The rules, by name.
    pub fn rules(&self) -> Vec<Rule> {
        held(&self.inner().engine).rules().cloned().collect()
    }

    /// Where a rule stands; None when there is no such rule.
    pub fn status(&self, name: &str) -> Option<Status> {
        held(&self.inner().engine).status(name)
    }

    /// The last things that happened to a rule, oldest first.
    pub fn log(&self, name: &str) -> Vec<Logged> {
        held(&self.inner().engine).log(name).cloned().collect()
    }
}

/// Wakes the engine when it is due, for as long as there is a runner.
async fn keep_time<P: Program>(runner: Weak<Inner<P>>, changed: Arc<Notify>) {
    loop {
        let sleep = {
            let Some(runner) = runner.upgrade() else {
                return;
            };
            if held(&runner.tasks).is_none() {
                return;
            }
            runner.with(|engine, now| engine.tick(now));
            let due = held(&runner.engine).next_deadline();
            let now = runner.program.now();
            due.map_or(MAX_SLEEP, |due| {
                Duration::from_millis(due.saturating_sub(now)).min(MAX_SLEEP)
            })
        };
        tokio::select! {
            () = tokio::time::sleep(sleep) => {}
            () = changed.notified() => {}
        }
    }
}

impl<P: Program> Inner<P> {
    fn with(&self, call: impl FnOnce(&mut Engine, u64) -> Vec<Effect>) {
        let done: Result<(), std::convert::Infallible> =
            self.try_with(|engine, now| Ok(call(engine, now)));
        let Ok(()) = done;
    }

    /// Call the engine and do what it asks, all of it under the lock: what
    /// is saved is saved in the order it happened.
    fn try_with<E>(
        &self,
        call: impl FnOnce(&mut Engine, u64) -> Result<Vec<Effect>, E>,
    ) -> Result<(), E> {
        let mut engine = held(&self.engine);
        let now = self.program.now();
        // Nobody is there to do what it says.
        if held(&self.tasks).is_none() {
            return Ok(());
        }
        let before = engine.next_deadline();
        let mut effects = VecDeque::from(call(&mut engine, now)?);
        while let Some(effect) = effects.pop_front() {
            if let Effect::Cancel { step } = &effect {
                // The task may be ending: then this end is the one too many.
                self.stop(&Task::Step(step.clone()));
                let end = StepEnd::failed("it was stopped", Map::new());
                effects.extend(engine.step_ended(now, step, end));
            } else {
                self.carry_out(effect);
            }
        }
        if engine.next_deadline() != before {
            self.changed.notify_one();
        }
        Ok(())
    }

    fn carry_out(&self, effect: Effect) {
        match effect {
            Effect::Record(entry) => self.program.record(&entry),
            Effect::Save(saved) => self.program.save(&saved),
            Effect::Tell { rule, notice } => self.program.tell(&rule, &notice),
            Effect::Over { rule, why } => self.program.over(&rule, why),
            Effect::Unlisten { source } => self.stop(&Task::Source(source)),
            Effect::Poll { source, command } => {
                self.start(Task::Source(source.clone()), move |runner| async move {
                    let command = Command {
                        script: command,
                        ..Command::default()
                    };
                    let answer = tokio::time::timeout(POLL_TIME, runner.program.run(command, None));
                    let answer = answer.await.unwrap_or_else(|_| {
                        Err(format!("it took longer than {} s", POLL_TIME.as_secs()))
                    });
                    runner.finish(&Task::Source(source.clone()), |engine, now| {
                        engine.polled(now, &source, answer)
                    });
                });
            }
            Effect::Listen { source, command } => {
                let lines = self.lines(&source);
                self.start(Task::Source(source.clone()), move |runner| async move {
                    let command = Command {
                        script: command,
                        ..Command::default()
                    };
                    let end = runner.program.run(command, Some(lines)).await;
                    let code = end.ok().map(|answer| answer.exit_code);
                    runner.finish(&Task::Source(source.clone()), |engine, now| {
                        engine.ended(now, &source, code)
                    });
                });
            }
            Effect::Follow { source, job } => {
                let lines = self.lines(&source);
                self.start(Task::Source(source.clone()), move |runner| async move {
                    let code = runner.program.follow(&job, lines).await;
                    runner.finish(&Task::Source(source.clone()), |engine, now| {
                        engine.ended(now, &source, code)
                    });
                });
            }
            Effect::Start {
                step,
                work,
                input,
                chain,
            } => self.start(Task::Step(step.clone()), move |runner| async move {
                let end = match work {
                    Work::Run { script, env } => {
                        let command = Command {
                            script,
                            env,
                            input: Some(input),
                        };
                        end_of(runner.program.run(command, None).await)
                    }
                    Work::Uses { kind, with } => {
                        let run = StepRun {
                            rule: step.rule().to_string(),
                            run: step.run(),
                            kind,
                            with,
                            input,
                            chain,
                        };
                        runner.program.step(run).await
                    }
                };
                runner.finish(&Task::Step(step.clone()), |engine, now| {
                    engine.step_ended(now, &step, end)
                });
            }),
            Effect::Cancel { .. } => {}
        }
    }

    /// Do `work` on a task of its own, known as `task` until it is done.
    fn start<F: Future<Output = ()> + Send + 'static>(
        &self,
        task: Task,
        work: impl FnOnce(Arc<Self>) -> F,
    ) {
        let Some(this) = self.this.upgrade() else {
            return;
        };
        // Held while it is spawned, so a task that is done at once finds
        // itself here to remove.
        if let Some(tasks) = held(&self.tasks).as_mut() {
            let running = self.tokio.spawn(work(this));
            tasks.insert(task, running.abort_handle());
        }
    }

    fn finish(&self, task: &Task, tell: impl FnOnce(&mut Engine, u64) -> Vec<Effect>) {
        held(&self.tasks).as_mut().map(|tasks| tasks.remove(task));
        self.with(tell);
    }

    fn stop(&self, task: &Task) {
        let running = (held(&self.tasks).as_mut()).and_then(|tasks| tasks.remove(task));
        if let Some(running) = running {
            running.abort();
        }
    }

    fn lines(&self, source: &SourceId) -> Lines {
        Lines {
            runner: self.this.clone(),
            source: source.clone(),
        }
    }
}

/// A command's end as a step's.
fn end_of(answer: Result<Answer, String>) -> StepEnd {
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => return StepEnd::failed(error, Map::new()),
    };
    let json: Value = serde_json::from_str(answer.stdout.trim()).unwrap_or_default();
    let outputs = [
        ("stdout", json!(answer.stdout.trim_end())),
        ("stderr", json!(answer.stderr.trim_end())),
        ("exit_code", json!(answer.exit_code)),
        ("json", json),
    ];
    let outputs = (outputs.into_iter())
        .map(|(name, value)| (name.to_string(), value))
        .collect();
    if answer.exit_code == 0 {
        return StepEnd::ok(outputs);
    }
    let last = answer
        .stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty());
    let why = last.map_or_else(String::new, |line| format!(": {line}"));
    StepEnd::failed(format!("exit code {}{why}", answer.exit_code), outputs)
}

#[cfg(all(test, unix))]
mod tests;
