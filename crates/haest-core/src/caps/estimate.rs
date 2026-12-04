//! Token counts haest estimates where nobody counted them: a request's size
//! before it is sent (the request cap, the prefix meter), a tool result's,
//! and the usage of a stream cut short before its provider said it.

use crate::{media::messages_for_estimate, messages::Message, provider::ToolSpec};

/// About how many tokens `chars` characters of text are: ~4 a token, the one
/// rate every estimate of a token count in haest uses.
pub fn text_tokens(chars: usize) -> u64 {
    (chars as u64).div_ceil(4)
}

/// Rough input size of one request: ~4 characters per token over the text sent,
/// plus each media part's own cost -- base64 counted as text would read a 1 MB
/// screenshot as ~350K tokens and refuse the call.
pub fn estimate_request_tokens(system: &str, messages: &[Message], tools: &[ToolSpec]) -> u64 {
    estimate_request_parts(system, messages, tools).total
}

/// [`estimate_request_tokens`], and how much of it the system prompt and
/// the tool definitions are, each at the same ~4 characters a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RequestParts {
    pub(crate) system: u64,
    pub(crate) tools: u64,
    pub(crate) total: u64,
}

/// One request's estimate, whole and in parts ([`RequestParts`]): the
/// tools are serialized once for both.
pub(crate) fn estimate_request_parts(
    system: &str,
    messages: &[Message],
    tools: &[ToolSpec],
) -> RequestParts {
    let (json, media_tokens) = messages_for_estimate(messages);
    let tools = serde_json::to_string(tools).unwrap_or_default();
    let (system, tools, json) = (
        system.chars().count(),
        tools.chars().count(),
        json.chars().count(),
    );
    RequestParts {
        system: text_tokens(system),
        tools: text_tokens(tools),
        total: text_tokens(system + json + tools) + media_tokens,
    }
}
