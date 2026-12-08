//! How a turn ended, as the stream's turn end says it.

use haest::core::{
    messages::{StopReason, Usage},
    remedy::Limit,
};

/// How a turn ended. haest-gui makes it from a `turn_end` frame.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TurnSummary {
    /// Why it stopped, haest's word for it (`end_turn`, `aborted`).
    pub stop_reason: String,
    /// The cap that stopped it, when one did: a turn cap or the budget
    /// ends it `max_tokens`, a request too big ends it `error`; the stop
    /// reason alone cannot name the cap.
    pub limit: Option<Limit>,
    /// How long it took.
    pub duration_ms: u64,
    /// Its tokens and cost, summed over its model calls.
    pub usage: Usage,
    /// Why it stopped, when its end says more than its stop reason: what
    /// failed, unless the notice of the failed model call that ended it
    /// said so above, or a cap's stop text.
    pub error: Option<String>,
    /// The sort of failure (`rate_limited`), when a failed model call named it.
    pub error_kind: Option<String>,
    /// The meter it was told to wind down on (`the turn's USD`), when it
    /// was: it concluded with what it had, its work maybe unfinished.
    pub wound_down: Option<String>,
    /// What the person is told when the turn needs them: blocked, needs
    /// input, or an implicit end after the EndTurn policy's retries.
    pub end_note: Option<&'static str>,
    /// How the person goes on, when a turn cap stopped main's turn: the
    /// next message starts a new turn under fresh caps (haest-core's
    /// `Limit::next_turn_hint`, as haest-cli says it). Never on a
    /// subagent's: the person's message goes to main.
    pub hint: Option<&'static str>,
}

impl TurnSummary {
    /// How it ended, as its line says it: the cap that stopped it (as
    /// haest-core's `Limit::stop_label` names it) or the stop reason, with
    /// the sort of a failure, or that it stopped early for a turn that
    /// answered after it was told to wind down.
    pub fn how(&self) -> String {
        let reason = stop_words(&self.stop_reason, self.limit);
        match (&self.wound_down, &self.error_kind) {
            (Some(meter), _) if self.stop_reason == StopReason::EndTurn.as_str() => {
                format!("stopped early, wound down ({meter})")
            }
            (_, Some(kind)) => format!("{reason} ({})", kind.replace('_', " ")),
            _ => reason,
        }
    }
}

/// Why a turn stopped, in words: the cap that stopped it, as haest-core
/// names it ([`Limit::stop_label`]), else haest's word for the stop reason
/// (`max_tokens` reads "max tokens"). The stream's turn end and the
/// timeline's track say it alike.
pub(crate) fn stop_words(stop_reason: &str, limit: Option<Limit>) -> String {
    limit
        .and_then(|l| l.stop_label())
        .unwrap_or_else(|| stop_reason.replace('_', " "))
}
