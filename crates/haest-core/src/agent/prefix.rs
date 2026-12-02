//! How much of the context the system prompt and the tool definitions
//! take: estimated on each request as it goes out, scaled by how that
//! request measured.

use crate::{
    compaction::calibrated,
    messages::{Message, StopReason},
    provider::ToolSpec,
};

/// The last request's system prompt and tools, at the request-size cap's
/// estimate (~4 characters a token), beside the whole request's estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PrefixSize {
    system: u64,
    tools: u64,
    request: u64,
}

impl PrefixSize {
    /// The prefix of a request estimated at `request` tokens in all.
    pub(crate) fn of(system: &str, tools: &[ToolSpec], request: u64) -> Self {
        let tools = serde_json::to_string(tools).unwrap_or_default();
        let tokens = |chars: usize| (chars as u64).div_ceil(4);
        Self {
            system: tokens(system.chars().count()),
            tools: tokens(tools.chars().count()),
            request,
        }
    }

    /// Scaled by how the newest answered call in `history` measured against
    /// this request's estimate (its input; the output is not the prefix's).
    pub(crate) fn measured(&self, history: &[Message]) -> PrefixTokens {
        let input = history.iter().rev().find_map(|m| match m {
            Message::Assistant(a) if a.stop_reason != StopReason::Error => {
                let u = &a.usage;
                Some(
                    u.input
                        .saturating_add(u.cache_read)
                        .saturating_add(u.cache_write),
                )
            }
            _ => None,
        });
        let scale = |n: u64| calibrated(n, input.unwrap_or(0), self.request);
        PrefixTokens {
            system: scale(self.system),
            tools: scale(self.tools),
        }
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
