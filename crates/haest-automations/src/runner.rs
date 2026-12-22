//! The engine on tokio: it looks at the clock, runs the commands, and has
//! the program do its own steps.

mod digest;
mod process;
mod program;
mod rehearse;
mod secrets;
mod store;
mod watch;

use std::{
    collections::HashMap,
    convert::Infallible,
    fmt,
    future::Future,
    io,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Duration,
};

pub use process::run_process;
use program::Said;
pub use program::{Lines, Program, StepRun};
pub use rehearse::rehearse;
use secrets::Hidden;
use serde_json::{Map, Value, json};
pub use store::{Kept, Store};
use tokio::{
    runtime::Handle,
    sync::Notify,
    task::{AbortHandle, JoinError},
};
pub use watch::{News, run_watch};

use crate::{
    Answer, Command, Effect, Engine, Host, Logged, Rerun, Rule, RuleError, RunError, Saved,
    SourceId, Status, StepEnd, StepRef, Work,
};

/// The longest sleep without a look at the clock: a machine that slept
/// stopped the timer too.
const MAX_SLEEP: Duration = Duration::from_secs(60);

/// How long a poll's command may take.
const POLL_TIME: Duration = Duration::from_secs(120);

/// Runs rules: a cheap `Clone`, whose clones are the one runner. Everything
/// it started is stopped when the last is dropped.
///
/// # Examples
///
/// ```
/// use haest_automations::{Host, Program, Rule, Runner, StepEnd, StepKind, StepRun};
///
/// struct Printer;
///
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
        self.0.stop_all();
    }
}

/// A [`Runner`] that keeps nothing running: for the program itself, or a
/// task that only looks on.
pub struct WeakRunner<P: Program>(Weak<Owner<P>>);

impl<P: Program> WeakRunner<P> {
    /// The runner, unless it is gone. Let go of it soon: it counts as one.
    pub fn upgrade(&self) -> Option<Runner<P>> {
        self.0.upgrade().map(Runner)
    }
}

impl<P: Program> Clone for WeakRunner<P> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<P: Program> fmt::Debug for WeakRunner<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeakRunner").finish_non_exhaustive()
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
}

/// What a task does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Task {
    Source(SourceId),
    Step(StepRef),
}

/// Nothing that can panic runs under these locks but the engine and the
/// program's clock: a poisoned one is a bug in those.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("the engine or the program's clock panicked")
}

impl<P: Program> Runner<P> {
    /// One with no rules yet, on the tokio runtime it is called in.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime, or in one without its timer.
    pub fn new(program: P) -> Self {
        // Said here, not by a task nobody waits for.
        drop(tokio::time::sleep(Duration::ZERO));
        let changed = Arc::new(Notify::new());
        let inner = Arc::new(Inner {
            program,
            engine: Mutex::new(Engine::new()),
            tasks: Mutex::new(Some(HashMap::new())),
            changed: changed.clone(),
            tokio: Handle::current(),
        });
        inner
            .tokio
            .spawn(keep_time(Arc::downgrade(&inner), changed));
        Self(Arc::new(Owner(inner)))
    }

    fn inner(&self) -> &Arc<Inner<P>> {
        &self.0.0
    }

    /// The program.
    pub fn program(&self) -> &P {
        &self.inner().program
    }

    /// One that does not keep this one going.
    pub fn downgrade(&self) -> WeakRunner<P> {
        WeakRunner(Arc::downgrade(&self.0))
    }

    /// Stop everything, for good: no rule hears anything any more, and what
    /// was saved stays as it is, to go on from. Returns once every command
    /// and step is gone.
    pub async fn stop(&self) {
        for task in self.inner().stop_all() {
            while !task.is_finished() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    }

    /// Data of the host's own ([`Host::data`]).
    pub fn set_data(&self, name: impl Into<String>, value: Value) {
        held(&self.inner().engine).set_data(name, value);
    }

    /// Arm a rule ([`Engine::add`]).
    pub fn add(&self, rule: Rule) {
        self.inner().with(|engine, now| engine.add(now, rule));
    }

    /// Go on with all the saved rules, and with `rules` as they are to be by
    /// now ([`Engine::restore`]). These are the saved ones that do not load
    /// any more, each with why.
    pub fn restore(
        &self,
        saved: impl IntoIterator<Item = Saved>,
        rules: impl IntoIterator<Item = Rule>,
        host: &Host,
    ) -> Vec<(Saved, RuleError)> {
        let mut lost = Vec::new();
        self.inner().with(|engine, now| {
            let effects;
            (effects, lost) = engine.restore(now, saved, rules, host);
            effects
        });
        lost
    }

    /// Take a rule away and stop its runs; whether there was one.
    pub fn remove(&self, name: &str) -> bool {
        let mut there = false;
        self.inner().with(|engine, now| {
            there = engine.status(name).is_some();
            engine.remove(now, name)
        });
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
    /// The rule is not there, is not run by hand or has stopped, the inputs
    /// are not those it takes, or too many wait already.
    pub fn run(&self, name: &str, inputs: &Map<String, Value>) -> Result<(), RunError> {
        self.inner()
            .try_with(|engine, now| engine.run(now, name, inputs))
    }

    /// Do the last run of a rule again, when it did not go well
    /// ([`Engine::rerun`]).
    ///
    /// # Errors
    ///
    /// The rule is not there or has stopped, there is no such run, or too
    /// many wait already.
    pub fn rerun(&self, name: &str, from: Rerun) -> Result<(), RunError> {
        self.inner()
            .try_with(|engine, now| engine.rerun(now, name, from))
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

    /// Tell the rules of an event of the program's own ([`Engine::emit`]).
    pub fn emit(
        &self,
        name: impl Into<String>,
        kind: impl Into<String>,
        data: Map<String, Value>,
        chain: Vec<String>,
    ) {
        self.inner()
            .with(|engine, now| engine.emit(now, name, kind, data, chain));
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
            // A note of the program's that panics does not stop the clock.
            let tick = || runner.with(|engine, now| engine.tick(now));
            let _ = catch_unwind(AssertUnwindSafe(tick));
            let engine = held(&runner.engine);
            engine.next_deadline().map_or(MAX_SLEEP, |due| {
                let wait = due.saturating_sub(runner.program.now());
                Duration::from_millis(wait).min(MAX_SLEEP)
            })
        };
        tokio::select! {
            () = tokio::time::sleep(sleep) => {}
            () = changed.notified() => {}
        }
    }
}

impl<P: Program> Inner<P> {
    fn with(self: &Arc<Self>, call: impl FnOnce(&mut Engine, u64) -> Vec<Effect>) {
        let Ok(()) = self.try_with(|engine, now| Ok::<_, Infallible>(call(engine, now)));
    }

    /// Call the engine and do what it asks, all of it under the lock: what
    /// is saved is saved in the order it happened.
    fn try_with<E>(
        self: &Arc<Self>,
        call: impl FnOnce(&mut Engine, u64) -> Result<Vec<Effect>, E>,
    ) -> Result<(), E> {
        let mut engine = held(&self.engine);
        // Nobody is there to do what it says.
        if held(&self.tasks).is_none() {
            return Ok(());
        }
        let before = engine.next_deadline();
        let mut panicked = None;
        for effect in call(&mut engine, self.program.now())? {
            // The program's notes run here: one that panics takes neither
            // the other effects nor the engine with it.
            let did = catch_unwind(AssertUnwindSafe(|| self.carry_out(effect)));
            panicked = panicked.or(did.err());
        }
        if engine.next_deadline() != before {
            self.changed.notify_one();
        }
        drop(engine);
        panicked.map_or(Ok(()), |panic| resume_unwind(panic))
    }

    fn carry_out(self: &Arc<Self>, effect: Effect) {
        let runner = self.clone();
        match effect {
            Effect::Record(entry) => self.program.record(&entry),
            Effect::Save(saved) => self.program.save(&saved),
            Effect::Tell { rule, notice } => self.program.tell(&rule, &notice),
            Effect::Over { rule, why } => self.program.over(&rule, why),
            Effect::Unlisten { source } => self.stop(&Task::Source(source)),
            Effect::Cancel { step } => self.stop(&Task::Step(step)),
            Effect::Poll { source, command } => {
                let work = async move {
                    let answer = runner.program.run(Command::new(command), None);
                    (tokio::time::timeout(POLL_TIME, answer).await)
                        .unwrap_or_else(|_| {
                            let most = POLL_TIME.as_secs();
                            Err(io::Error::other(format!("it took longer than {most} s")))
                        })
                        .map_err(|e| e.to_string())
                };
                self.start(
                    Task::Source(source.clone()),
                    work,
                    move |engine, now, end| engine.polled(now, &source, end.flatten()),
                );
            }
            Effect::Listen { source, command } => {
                let lines = self.lines(&source);
                let work = async move {
                    let end = runner.program.run(Command::new(command), Some(lines));
                    end.await.map(|answer| answer.exit_code)
                };
                self.listen(source, work);
            }
            Effect::Follow { source, job } => {
                let lines = self.lines(&source);
                self.listen(
                    source,
                    async move { runner.program.follow(job, lines).await },
                );
            }
            Effect::Watch { source, watch } => {
                let (this, to) = (Arc::downgrade(self), source.clone());
                let changed = move |changes| {
                    if let Some(this) = this.upgrade() {
                        this.with(|engine, now| engine.changed(now, &to, changes));
                    }
                };
                let news = News::new(self.lines(&source), changed);
                self.listen(source, async move {
                    runner.program.watch(watch, news).await.map(|()| 0)
                });
            }
            Effect::Start {
                step,
                work,
                input,
                chain,
            } => {
                let (rule, run) = (step.rule().to_string(), step.run());
                let (this, begun) = (Arc::downgrade(self), step.clone());
                let work = async move {
                    runner.program.ready(&work).await;
                    runner.with(|engine, now| {
                        engine.step_began(now, &begun);
                        Vec::new()
                    });
                    match work {
                        Work::Run {
                            script,
                            env,
                            secrets,
                        } => {
                            let secrets = match secrets::find(&runner.program, secrets).await {
                                Ok(secrets) => secrets,
                                Err(why) => return StepEnd::failed(why, Map::new()),
                            };
                            let mut command = Command::new(script);
                            (command.env, command.input) = (env, Some(input));
                            command.env.extend(secrets.iter().cloned());
                            let mut end = end_of(runner.program.run(command, None).await);
                            Hidden::new(&secrets).take_from(&mut end);
                            end
                        }
                        Work::Uses { kind, with } => {
                            let led = chain.clone();
                            let of = rule.clone();
                            let say = move |said| {
                                if let Some(this) = this.upgrade() {
                                    this.with(|engine, now| match said {
                                        Said::Event(kind, payload) => {
                                            engine.dispatch(now, kind, payload, chain.clone())
                                        }
                                        Said::Spent(usd) => engine.spent(now, &of, usd),
                                    });
                                }
                            };
                            let step = StepRun {
                                rule,
                                run,
                                kind,
                                with,
                                input,
                                chain: led,
                                say: Arc::new(say),
                            };
                            runner.program.step(step).await
                        }
                    }
                };
                self.start(Task::Step(step.clone()), work, move |engine, now, end| {
                    let end = end.unwrap_or_else(|why| StepEnd::failed(why, Map::new()));
                    engine.step_ended(now, &step, end)
                });
            }
        }
    }

    fn listen(
        self: &Arc<Self>,
        source: SourceId,
        work: impl Future<Output = io::Result<i32>> + Send + 'static,
    ) {
        let work = async { work.await.map_err(|e| e.to_string()) };
        self.start(
            Task::Source(source.clone()),
            work,
            move |engine, now, end| engine.ended(now, &source, end.flatten()),
        );
    }

    /// Do `work` on a task of its own, known as `task` until it is done, and
    /// `tell` the engine what it came to: an `Err` when it panicked or was
    /// stopped, and then it is gone by the time the engine hears of it.
    fn start<D: Send + 'static>(
        self: &Arc<Self>,
        task: Task,
        work: impl Future<Output = D> + Send + 'static,
        tell: impl FnOnce(&mut Engine, u64, Result<D, String>) -> Vec<Effect> + Send + 'static,
    ) {
        if let Some(tasks) = held(&self.tasks).as_mut() {
            let work = self.tokio.spawn(work);
            tasks.insert(task.clone(), work.abort_handle());
            let this = self.clone();
            self.tokio.spawn(async move {
                let end = work.await.map_err(why_none);
                held(&this.tasks).as_mut().map(|tasks| tasks.remove(&task));
                this.with(|engine, now| tell(engine, now, end));
            });
        }
    }

    /// Stop all that runs, and start nothing after it.
    fn stop_all(&self) -> Vec<AbortHandle> {
        let tasks = held(&self.tasks).take().unwrap_or_default();
        self.changed.notify_one();
        let tasks = tasks.into_values();
        tasks.inspect(AbortHandle::abort).collect()
    }

    fn stop(&self, task: &Task) {
        if let Some(running) = held(&self.tasks).as_ref().and_then(|t| t.get(task)) {
            running.abort();
        }
    }

    fn lines(self: &Arc<Self>, source: &SourceId) -> Lines {
        let (this, source) = (Arc::downgrade(self), source.clone());
        Lines::new(move |line| {
            if let Some(this) = this.upgrade() {
                this.with(|engine, now| engine.heard(now, &source, line));
            }
        })
    }
}

/// Why a task came to nothing.
fn why_none(end: JoinError) -> String {
    let Ok(panic) = end.try_into_panic() else {
        return "it was stopped".into();
    };
    let said = (panic.downcast_ref::<&str>().map(ToString::to_string))
        .or_else(|| panic.downcast_ref::<String>().cloned());
    said.map_or("it panicked".into(), |said| format!("it panicked: {said}"))
}

/// A command's end as a step's.
fn end_of(answer: io::Result<Answer>) -> StepEnd {
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => return StepEnd::failed(error.to_string(), Map::new()),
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
    StepEnd::failed(why(&answer), outputs)
}

/// Why a command failed: its exit code, and the last it said of it.
fn why(answer: &Answer) -> String {
    let mut lines = answer.stderr.lines().rev();
    let last = lines.find(|line| !line.trim().is_empty());
    let last = last.map_or_else(String::new, |line| format!(": {line}"));
    format!("exit code {}{last}", answer.exit_code)
}

#[cfg(all(test, unix))]
mod tests;
