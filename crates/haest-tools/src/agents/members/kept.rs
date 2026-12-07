//! T46: a member that stopped at a cap, kept with its history while resumes
//! are on (`subagent_resumes`), so a message to it starts a new turn where
//! it stopped. In this process only: a restart keeps none.

use haest_core::Message;

use super::{AgentError, AgentRef, Member, Members, SubagentCaps};

/// A member that stopped at a cap: what its next turn goes on from.
pub(in crate::agents) struct Kept {
    pub me: AgentRef,
    /// The Agent call's description.
    pub description: String,
    pub subagent_type: Option<String>,
    /// The model it ran on.
    pub model_spec: String,
    /// Its history as its last turn ended.
    pub history: Vec<Message>,
    /// The cap that stopped it, as its ending said it.
    pub why: String,
    /// How many times it was resumed before it stopped.
    pub resumed: u32,
}

impl Members {
    /// `kept` stopped at a cap: kept while it has resumes left of `max`, else
    /// its name is used up (a message to it says why). How many it has left.
    pub(in crate::agents) fn keep(&mut self, kept: Kept, max: u32) -> u32 {
        if kept.resumed >= max {
            self.used_up.insert(kept.me.name);
            return 0;
        }
        let left = max - kept.resumed;
        self.kept.push(kept);
        left
    }

    /// Whether a message to `name` is for a member that stopped at a cap
    /// (kept, or resumed as often as one may be).
    pub(in crate::agents) fn resumable(&self, name: &str) -> bool {
        self.used_up.contains(name) || self.kept.iter().any(|k| k.me.name == name)
    }

    /// The kept member `name` takes its seat again under its own name, at
    /// its depth, for a new turn: refused when it was resumed as often as
    /// one may be, when it is not kept (a resume took it first), or when
    /// `max_concurrent` run.
    pub(in crate::agents) fn resume(
        &mut self,
        name: &str,
        caps: &SubagentCaps,
        run_id: &str,
    ) -> Result<(&Member, Kept), AgentError> {
        if self.used_up.contains(name) {
            let resumes = caps.resumes;
            let name = name.to_string();
            return Err(AgentError::ResumesUsedUp { name, resumes });
        }
        let Some(at) = self.kept.iter().position(|k| k.me.name == name) else {
            let (name, running) = (name.to_string(), self.reachable());
            return Err(AgentError::Finished { name, running });
        };
        let running = self.live.len();
        if running >= caps.max_concurrent {
            let max = caps.max_concurrent;
            return Err(AgentError::TooMany { running, max });
        }
        let kept = self.kept.remove(at);
        let seat = self.live.len();
        self.seat(name.to_string(), kept.me.depth, run_id);
        self.live[seat].ran_before = true;
        Ok((&self.live[seat], kept))
    }
}
