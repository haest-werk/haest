//! What a program gives the runner: its steps, and where things are kept.

use std::{
    fmt,
    sync::Weak,
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use serde_json::{Map, Value};

use super::Inner;
use crate::{Answer, Entry, Notice, Over, Saved, Script, SourceId, StepEnd};

/// The program around the rules. Only [`step`](Self::step) is its own to
/// write; the rest has a default that runs commands as processes and keeps
/// nothing.
///
/// A future is dropped when its work is no longer wanted (a step cancelled,
/// a rule removed), so what it holds must stop with it. The methods that are
/// not `async` are called one at a time and in order, with the rules locked:
/// they must be quick, and must not call the [`Runner`](super::Runner).
#[async_trait]
pub trait Program: Send + Sync + 'static {
    /// Do a step of one of the program's own kinds.
    async fn step(&self, step: StepRun) -> StepEnd;

    /// Run a command to its end. With `lines`, what it prints is an event a
    /// line and need not be kept. An `Err` says why it could not run.
    async fn run(&self, command: Command, lines: Option<Lines>) -> Result<Answer, String> {
        super::run_process(command, lines).await
    }

    /// Follow a job the program runs already, by the `id` a rule names,
    /// until it ends: its exit code. `None`: there is no such job, or it was
    /// killed.
    async fn follow(&self, job: &str, lines: Lines) -> Option<i32> {
        let _ = (job, lines);
        None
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
    fn over(&self, rule: &str, why: Over) {
        let _ = (rule, why);
    }

    /// Something happened to a rule.
    fn record(&self, entry: &Entry) {
        let _ = entry;
    }

    /// Something the human should know.
    fn tell(&self, rule: &str, notice: &Notice) {
        let _ = (rule, notice);
    }
}

/// A command to run.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Command {
    /// The command, its shell and its directory.
    pub script: Script,
    /// What to add to its environment.
    pub env: Vec<(String, String)>,
    /// What to write to its standard input, as JSON; nothing when `None`.
    pub input: Option<Value>,
}

/// A step of a program's own kind, to do.
#[derive(Debug, Clone, PartialEq)]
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
    /// The rules whose runs led here, this one last. What the step causes
    /// carries it on ([`Runner::dispatch`](super::Runner::dispatch)).
    pub chain: Vec<String>,
}

/// Where the lines of a command that is listened to go.
#[derive(Clone)]
pub struct Lines {
    pub(super) runner: Weak<dyn Hears>,
    pub(super) source: SourceId,
}

impl Lines {
    /// It printed `line`.
    pub fn line(&self, line: &str) {
        if let Some(runner) = self.runner.upgrade() {
            runner.heard(&self.source, line);
        }
    }
}

impl fmt::Debug for Lines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Lines").field(&self.source).finish()
    }
}

/// A runner of any program, as [`Lines`] knows it.
pub(super) trait Hears: Send + Sync {
    fn heard(&self, source: &SourceId, line: &str);
}

impl<P: Program> Hears for Inner<P> {
    fn heard(&self, source: &SourceId, line: &str) {
        self.with(|engine, now| engine.heard(now, source, line));
    }
}
