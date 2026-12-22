//! EXPERIMENTAL: automations as files, in GitHub Actions syntax: `on` some
//! event, `if` a condition holds, run some `steps`.
//!
//! It depends on no other haest crate. What a program can do is its own: it
//! registers its kinds of step, and hands in the time and the events.
#![cfg_attr(all(doctest, feature = "runner"), doc = include_str!("../README.md"))]

#[cfg(feature = "rules")]
mod condition;
mod cron;
#[cfg(feature = "rules")]
mod engine;
#[cfg(feature = "rules")]
mod host;
#[cfg(feature = "rules")]
mod problem;
#[cfg(feature = "rules")]
mod rule;
#[cfg(feature = "runner")]
mod runner;
#[cfg(feature = "rules")]
mod yaml;
mod zone;

#[cfg(feature = "rules")]
pub use condition::ConditionError;
pub use cron::{Cron, CronError};
#[cfg(feature = "rules")]
pub use engine::{
    Answer, Effect, Engine, Entry, ExitStatus, Logged, Notice, Outcome, Over, Rerun, RunError,
    Saved, SourceId, Status, StepEnd, StepRef, What, Work,
};
#[cfg(feature = "rules")]
pub use host::{EventKind, Host, StepKind};
#[cfg(feature = "rules")]
pub use problem::{Problem, ProblemKind, RuleError};
#[cfg(feature = "rules")]
pub use rule::{Change, ChangeKind, Command, Files, Rule, Script, TriggerKind, Watch};
#[cfg(feature = "runner")]
pub use runner::{
    Kept, Lines, News, Program, Runner, StepRun, Store, WeakRunner, rehearse, run_process,
    run_watch,
};
#[cfg(feature = "rules")]
pub use yaml::YamlError;
pub use zone::Zone;
