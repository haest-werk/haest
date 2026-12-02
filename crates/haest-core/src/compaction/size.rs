//! The context a compaction leaves, before any call has measured it: the next
//! request at the request-size cap's estimate (~4 characters a token), scaled
//! by how the conversation's last measured call compared with its own.

use crate::{
    agent::Agent,
    caps::estimate_request_tokens,
    messages::{Message, StopReason},
    provider::ToolSpec,
};

/// A tokenizer reads code denser than 4 characters a token, prose a little
/// sparser; past these bounds one odd measurement would run away with it.
const RATIO: (f64, f64) = (0.5, 3.0);

/// Sizes a request with the system prompt and tools the agent builds now
/// (the current tools: a compaction starts the tools' baseline over).
pub(super) struct Sizer {
    system: String,
    tools: Vec<ToolSpec>,
}

impl Sizer {
    /// None when the model spec resolves to no provider.
    pub(super) async fn of(agent: &Agent) -> Option<Self> {
        let resolved = agent
            .deps()
            .shared()
            .models()
            .resolve(agent.model_spec())
            .ok()?;
        let prefix = agent.request_prefix(resolved.model()).await;
        Some(Self {
            system: prefix.system,
            tools: prefix.tools,
        })
    }

    /// `messages` after this prefix, estimated.
    pub(super) fn tokens(&self, messages: &[Message]) -> u64 {
        estimate_request_tokens(&self.system, messages, &self.tools)
    }

    /// The last measured call's own request, estimated: the history before
    /// its answer. None before any call measured one.
    pub(super) fn last_call(&self, history: &[Message]) -> Option<u64> {
        let answered = history.iter().rposition(
            |m| matches!(m, Message::Assistant(a) if a.stop_reason != StopReason::Error),
        )?;
        Some(self.tokens(&history[..answered]))
    }
}

/// `estimate` scaled by `measured / measured_estimate`, the last call's real
/// size over its estimate (live: 64,584 estimated where the call measured
/// 102,219). Unscaled when either is 0; the ratio is held within [`RATIO`].
pub(crate) fn calibrated(estimate: u64, measured: u64, measured_estimate: u64) -> u64 {
    if measured == 0 || measured_estimate == 0 {
        return estimate;
    }
    let ratio = (measured as f64 / measured_estimate as f64).clamp(RATIO.0, RATIO.1);
    (estimate as f64 * ratio).round() as u64
}

#[cfg(test)]
mod tests {
    use super::calibrated;

    #[test]
    fn the_estimate_takes_the_last_calls_ratio_within_bounds() {
        assert_eq!(calibrated(1_000, 0, 0), 1_000, "nothing measured");
        assert_eq!(calibrated(1_000, 900, 0), 1_000, "nothing to compare with");
        assert_eq!(calibrated(64_584, 102_219, 64_584), 102_219);
        assert_eq!(calibrated(1_000, 10_000, 1_000), 3_000, "capped");
        assert_eq!(calibrated(1_000, 100, 1_000), 500, "floored");
    }
}
