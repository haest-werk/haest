//! EXPERIMENTAL: automations as files, in GitHub Actions syntax: `on` some
//! event, `if` a condition holds, run some `steps`.
//!
//! It depends on no other haest crate. What a program can do is its own: it
//! registers its kinds of step, and hands in the time and the events.

#[cfg(feature = "rules")]
mod condition;
mod cron;
#[cfg(feature = "rules")]
mod yaml;
mod zone;

#[cfg(feature = "rules")]
pub use condition::{Condition, ConditionError, JobStatus};
pub use cron::{Cron, CronError};
#[cfg(feature = "rules")]
pub use yaml::YamlError;
pub use zone::Zone;
