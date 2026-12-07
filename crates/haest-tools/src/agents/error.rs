//! An agent tool's refusal ([`AgentError`]): what the model reads and
//! corrects.

use std::time::Duration;

use haest_core::{__private::counted, wind_down::WindingDown};

use super::{budget, run::wall_clock};

/// An agent tool's refusal, for the model to correct: it goes back as an
/// input error.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum AgentError {
    /// The caller already runs as deep as agents may nest.
    #[error("agents may nest {max_depth} deep")]
    TooDeep {
        /// How deep agents may nest
        /// ([`SubagentCaps::max_depth`](haest_core::caps::SubagentCaps::max_depth)).
        max_depth: u32,
    },
    /// As many subagents run as may at once. One TaskStop stopped counts
    /// until its turn ends, so the text names both.
    #[error(
        "{} running or stopping, at most {max} at once; wait for one to end, or TaskStop one still running",
        counted(*.running, "subagent")
    )]
    TooMany {
        /// How many run now, those stopping included.
        running: usize,
        /// How many may
        /// ([`SubagentCaps::max_concurrent`](haest_core::caps::SubagentCaps::max_concurrent)).
        max: usize,
    },
    /// No agent of this conversation goes by the name.
    #[error("no agent \"{name}\"; running: {}", running.join(", "))]
    UnknownAgent {
        /// The name, as given.
        name: String,
        /// Who a message can reach now: main, then the running subagents.
        running: Vec<String>,
    },
    /// The agent has finished: nothing reaches it any more.
    #[error("agent \"{name}\" has finished; running: {}", running.join(", "))]
    Finished {
        /// Its name.
        name: String,
        /// Who a message can reach now: main, then the running subagents.
        running: Vec<String>,
    },
    /// The agent ended, and was resumed as many times as one may
    /// be ([`SubagentCaps::resumes`](haest_core::caps::SubagentCaps::resumes)):
    /// nothing reaches it any more.
    #[error(
        "agent \"{name}\" ended again and was resumed as many times as one may be ({resumes}, subagent_resumes); start a new agent for what is left"
    )]
    ResumesUsedUp {
        /// Its name.
        name: String,
        /// How many times one agent may be resumed.
        resumes: u32,
    },
    /// The agent ended and has idled past
    /// [`SubagentCaps::wake_after`](haest_core::caps::SubagentCaps::wake_after):
    /// its model's prompt cache has expired, so a resume reads its whole
    /// history again at full price, and SendMessage must say it means to
    /// (`wake_up`).
    #[error("{}", needs_wake_up(name, *idle, *tokens))]
    NeedsWakeUp {
        /// Its name.
        name: String,
        /// How long it has idled; None when nobody knows (it was kept on
        /// disk by an earlier process).
        idle: Option<Duration>,
        /// About how many tokens a resume reads again; None when not known.
        tokens: Option<u64>,
    },
    /// The agent ended and was kept to be resumed, then let go for newer
    /// ones: only so many ended subagents are kept at once.
    #[error(
        "agent \"{name}\" was let go: at most {max} ended subagents are kept at once, and newer ones pushed it out; start a new agent for what is left"
    )]
    LetGo {
        /// Its name.
        name: String,
        /// How many ended subagents are kept at once at most.
        max: usize,
    },
    /// A host's own refusal, its text for the model.
    #[error("{0}")]
    Refused(String),
    /// The subagent's spend does not fit what is left of the conversation's
    /// budget, counting what running subagents hold
    /// ([`SubagentBudget`](super::SubagentBudget)).
    #[error("{}", budget::over_budget(*asked, *available))]
    OverBudget {
        /// The USD it would hold; 0 = it has no spend cap.
        asked: f64,
        /// What is left: the cap, less what was spent and what is held.
        available: f64,
    },
    /// The subagent's wall clock does not fit what is left of its caller's turn.
    #[error("{}", budget::over_time(*asked, *left, setting))]
    OverTime {
        /// Its wall clock; zero = it has no time cap.
        asked: Duration,
        /// What is left of the caller's turn.
        left: Duration,
        /// The setting that caps the caller's turn.
        setting: &'static str,
    },
    /// The caller's turn is winding down: spend crossed its share of a cap
    /// ([`haest_core::wind_down`]), so no new subagent starts. The text states
    /// what was spent of which cap, then the host's remedy.
    #[error("{}", .0.refusal("no new subagents"))]
    WindingDown(WindingDown),
}

/// [`AgentError::NeedsWakeUp`]'s text: why (the cache is cold), what it
/// costs (the history read again), and the flag.
fn needs_wake_up(name: &str, idle: Option<Duration>, tokens: Option<u64>) -> String {
    let idle = idle.map_or_else(
        || "has been idle since an earlier session".to_string(),
        |idle| format!("has been idle for {}", wall_clock(idle)),
    );
    let reads = tokens.map_or_else(
        || "its whole history".to_string(),
        |tokens| format!("its whole history (about {tokens} tokens)"),
    );
    format!(
        "agent \"{name}\" {idle}, so its prompt cache is cold: resuming it reads {reads} again at full price. If you want to wake this agent up, send the message again with \"wake_up\": true"
    )
}
