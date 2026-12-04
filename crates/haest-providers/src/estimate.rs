//! The usage of a call whose stream ended before its provider said it.
//!
//! Anthropic counts a call's output, and the OpenAI dialects every token,
//! only in the stream's last frames (Anthropic's `message_delta`, Chat
//! Completions' usage chunk, the Responses API's `response.completed`). A
//! stream cut short (an interrupt, a broken connection, a stall) never gets
//! them, while the provider still bills what it took and generated, so the
//! fold books an estimate from what did stream, marked
//! [`Usage::estimated`].

use haest_core::{
    __private::{estimate_request_tokens, text_tokens},
    messages::Usage,
    provider::ProviderRequest,
};

/// What a fold has seen of its stream's usage, to estimate it when the
/// stream ends early.
#[derive(Debug, Default)]
pub(crate) struct UsageEstimate {
    /// The request's input at ~4 characters a token, for a dialect that
    /// counts input only at the end; 0 for one that counts it as the answer
    /// starts (Anthropic's `message_start`).
    request: u64,
    /// The provider answered (a frame of its answer arrived), so it bills
    /// the request.
    answered: bool,
    /// The provider's own count of the call arrived.
    counted: bool,
}

impl UsageEstimate {
    /// For a dialect that counts input only at the end: `req`'s input.
    pub(crate) fn of_request(req: &ProviderRequest) -> Self {
        Self {
            request: estimate_request_tokens(&req.system, &req.messages, req.sent_tools()),
            ..Self::default()
        }
    }

    /// A frame of the answer arrived.
    pub(crate) fn answered(&mut self) {
        self.answered = true;
    }

    /// The provider's own count of the call arrived: nothing to estimate.
    pub(crate) fn counted(&mut self) {
        self.counted = true;
    }

    /// Books on `usage`, the usage of a stream that ended early, what the
    /// provider did not count: the output from `streamed_chars` (the text,
    /// thinking and tool-call input that streamed, a call cut while it was
    /// written included), never below what the provider had counted, and
    /// the input of an answered request when the provider counted none.
    /// Marks `usage` estimated when it fills a count in.
    pub(crate) fn book(&self, usage: &mut Usage, streamed_chars: usize) {
        if self.counted {
            return;
        }
        let output = text_tokens(streamed_chars);
        if output > usage.output {
            usage.output = output;
            usage.estimated = true;
        }
        let no_input = [usage.input, usage.cache_read, usage.cache_write] == [0; 3];
        if self.answered && no_input && self.request > 0 {
            usage.input = self.request;
            usage.estimated = true;
        }
    }
}
