//! EXPERIMENTAL: automations as files, in GitHub Actions syntax: `on` some
//! event, `if` a condition holds, run some `steps`.
//!
//! It depends on no other haest crate. What a program can do is its own: it
//! registers its kinds of step, and hands in the time and the events.

mod condition;
mod yaml;

pub use condition::{Condition, ConditionError, JobStatus};
pub use yaml::YamlError;
