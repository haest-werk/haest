//! How much of the context the system prompt and the tool definitions
//! take: estimated on each request as it goes out, scaled by how that same
//! request measured once its answer landed.

use crate::{caps::RequestParts, compaction::calibrated, messages::Usage};

/// The last answered request's system prompt and tools, at the
/// request-size estimate (~4 characters a token), beside the whole
/// request's estimate and what the call measured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PrefixSize {
    system: u64,
    tools: u64,
    request: u64,
    /// What the call measured as input (0: unmeasured).
    input: u64,
}

impl PrefixSize {
    /// A request estimated as `parts`, answered with `usage`: its input is
    /// the measure (the output is not the prefix's).
    pub(crate) fn answered(parts: RequestParts, usage: &Usage) -> Self {
        Self {
            system: parts.system,
            tools: parts.tools,
            request: parts.total,
            input: usage
                .input
                .saturating_add(usage.cache_read)
                .saturating_add(usage.cache_write),
        }
    }

    /// Scaled by how the call measured against its own estimate.
    pub(crate) fn measured(&self) -> PrefixTokens {
        let scale = |n: u64| calibrated(n, self.input, self.request);
        PrefixTokens::new(scale(self.system), scale(self.tools))
    }
}

/// Of the context the last model call filled, about how many tokens the
/// system prompt and the tool definitions took ([`Agent::prefix_tokens`](crate::Agent::prefix_tokens)):
/// the rest is the conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PrefixTokens {
    /// The system prompt (instructions, memory, skills listed in it).
    pub system: u64,
    /// The tool definitions sent with it.
    pub tools: u64,
}

impl PrefixTokens {
    /// `system` tokens of system prompt and `tools` of tool definitions: a
    /// host's own conversation (a `Driven` outside haest-core) says its
    /// prefix with this.
    pub fn new(system: u64, tools: u64) -> Self {
        Self { system, tools }
    }
}
