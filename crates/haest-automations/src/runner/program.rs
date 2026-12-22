//! What a program gives the runner: its steps, and where things are kept.

use std::{
    fmt,
    future::Future,
    io,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};

use super::{News, run_watch};
use crate::{Answer, Command, Entry, Notice, Over, Rule, Saved, StepEnd, Watch, Work};

/// The program around the rules. Only [`step`](Self::step) is its own to
/// write; the rest has a default that runs commands as processes and keeps
/// nothing.
///
/// Write those that return a future as `async fn`. Such a future is dropped when its
/// work is no longer wanted (a step cancelled, a rule removed), so what it
/// holds must stop with it; one that panics has failed. The other methods
/// are called one at a time and in order, with the rules locked: they must
/// be quick, and must not call the [`Runner`](super::Runner).
///
/// A program that holds its own `Runner` keeps it from ever stopping: a step
/// has [`StepRun::dispatch`].
pub trait Program: Send + Sync + 'static {
    /// Do a step of one of the program's own kinds.
    fn step(&self, step: StepRun) -> impl Future<Output = StepEnd> + Send;

    /// Run a command to its end. With `lines`, what it prints is an event a
    /// line and need not be kept. A poll's is dropped after 2 minutes, a
    /// step's after its `timeout-minutes`.
    fn run(
        &self,
        command: Command,
        lines: Option<Lines>,
    ) -> impl Future<Output = io::Result<Answer>> + Send {
        super::run_process(command, lines)
    }

    /// Follow a job the program runs already, by the `id` a rule names,
    /// until it ends: its exit code. An error when there is no such job, or
    /// it was killed.
    fn follow(&self, job: String, lines: Lines) -> impl Future<Output = io::Result<i32>> + Send {
        let _ = lines;
        async move { Err(io::Error::other(format!("there is no job `{job}`"))) }
    }

    /// Listen to `watch` until it is over: a program changes what is
    /// watched here ([`Watch::within`]), or who may.
    fn watch(&self, watch: Watch, news: News) -> impl Future<Output = io::Result<()>> + Send {
        run_watch(watch, news)
    }

    /// Wait until a step may begin, when the program holds steps back for
    /// something. A file that changes meanwhile is nobody's doing yet, so
    /// rules hear of it; one that changes later, while the step is at work,
    /// is taken for its doing.
    fn ready(&self, work: &Work) -> impl Future<Output = ()> + Send {
        let _ = work;
        std::future::ready(())
    }

    /// The time, in ms since the epoch.
    fn now(&self) -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
    }

    /// Keep this in the place of what was kept of the rule before. The steps
    /// it covers start once this returns.
    fn save(&self, saved: &Saved) {
        let _ = saved;
    }

    /// A rule is over: what was kept of it can go.
    fn over(&self, rule: &Rule, why: Over) {
        let _ = (rule, why);
    }

    /// Something happened to a rule. The same thing again right after is not
    /// said again: [`Runner::log`](crate::Runner::log) counts it.
    fn record(&self, entry: &Entry) {
        let _ = entry;
    }

    /// Something the human should know.
    fn tell(&self, rule: &str, notice: &Notice) {
        let _ = (rule, notice);
    }
}

/// A step of a program's own kind, to do.
#[derive(Clone)]
#[non_exhaustive]
pub struct StepRun {
    /// The rule.
    pub rule: String,
    /// Its run, counted from 1.
    pub run: u64,
    /// The step's kind: what stands after `uses`.
    pub kind: String,
    /// Its `with`.
    pub with: Map<String, Value>,
    /// What it may read: `event`, `steps`, `inputs`, `item`.
    pub input: Value,
    /// The rules whose runs led to this one, and last its own: what
    /// [`Runner::emit`](crate::Runner::emit) wants of an event the step
    /// causes.
    pub chain: Vec<String>,
    pub(super) say: Arc<dyn Fn(Said) + Send + Sync>,
}

/// What a step tells the rules while it runs.
pub(super) enum Said {
    Event(String, Value),
    Spent(f64),
}

impl StepRun {
    /// One no runner asked for, to try a [`Program::step`] with. What it
    /// [dispatches](Self::dispatch) or [spends](Self::spent) goes nowhere.
    pub fn new(kind: impl Into<String>, with: Map<String, Value>) -> Self {
        Self {
            rule: String::new(),
            run: 1,
            kind: kind.into(),
            with,
            input: Value::Null,
            chain: Vec::new(),
            say: Arc::new(|_| {}),
        }
    }

    /// Send the rules an event that this step caused. The rules whose runs
    /// led to it are known, so `max-chain` holds.
    pub fn dispatch(&self, kind: impl Into<String>, payload: Value) {
        (self.say)(Said::Event(kind.into(), payload));
    }

    /// It cost `usd`, for a step that [spends](crate::StepKind::spends). It
    /// counts after the step was cut off too: a clone of this may say so.
    pub fn spent(&self, usd: f64) {
        (self.say)(Said::Spent(usd));
    }
}

impl fmt::Debug for StepRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StepRun")
            .field("rule", &self.rule)
            .field("run", &self.run)
            .field("kind", &self.kind)
            .field("with", &self.with)
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

/// Where the lines of a command that is listened to go.
#[derive(Clone)]
pub struct Lines(Arc<dyn Fn(&str) + Send + Sync>);

impl Lines {
    /// Lines that go to `hear`.
    pub fn new(hear: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self(Arc::new(hear))
    }

    /// It printed `line`.
    pub fn line(&self, line: &str) {
        (self.0)(line);
    }
}

impl fmt::Debug for Lines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lines").finish_non_exhaustive()
    }
}
