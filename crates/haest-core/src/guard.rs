//! THE TURN GUARD: everything that can tell a turn it is going nowhere, read in
//! one place. Each cap has two levels:
//!
//! - NUDGE at half the cap -- one message to the model, once per cap per turn,
//!   injected after the tool results: what it is burning and the way out.
//! - STOP at the cap -- the turn ends before the next model call. The time
//!   cap does not wait for one: it cuts the model call or tools running
//!   across it (`guard/deadline.rs`).
//!
//! The nudge lets a stuck model find the exit on its own; the stop is what makes
//! a stuck model cost a KNOWN amount. Caps: model calls, wall time (the
//! host's clock, [`Clock`](crate::Clock)), turn spend (USD and tokens), REPEATS --
//! the same tool, same input, same result, a model learning nothing (an A,B,A,B
//! cycle counts too) -- and the conversation ledger, which stops but never
//! nudges (it is the human's number, see [`ledger`](crate::ledger)).
//!
//! The guard is the turn's threshold site ([`TurnSite`](crate::threshold::TurnSite),
//! `guard/turn_site.rs`): the nudges on the step, time, USD and token caps
//! are its default thresholds, and a host's own (remind, warn, wind down,
//! stop) run beside them. The repeat check nudges the same way but is no
//! threshold: it keeps one count per distinct call.
//!
//! The caps are passed to every check, read fresh by the caller: the request
//! cap follows the model's window, and the model may change mid-turn.
//!
//! The loop makes a fresh [`TurnGuard`] for every turn; a host sets the caps
//! through a [`TurnCapsSource`](crate::caps::TurnCapsSource) and never drives the guard itself.

mod deadline;
mod repeats;
mod signature;
mod state;
#[cfg(test)]
mod tests;
mod turn_site;

use std::collections::HashSet;

pub(crate) use deadline::Deadline;
use repeats::Repeat;
pub(crate) use signature::canonical_object;
pub(crate) use turn_site::SharedWatch;

use crate::{
    caps::{TurnCaps, request_too_big, text_tokens},
    deps::ClockRef,
    events::TurnOutcome,
    ledger::Ledger,
    messages::{StopReason, ToolCall, Usage, dollars},
    remedy::{Limit, Remedies},
    threshold::WAY_OUT,
    tool::ToolOutput,
};

/// One cap, as the stop reads it.
struct Gauge {
    used: f64,
    cap: f64,
    /// For the human, at the stop.
    stop: String,
    /// Which cap, for the host's remedy at the stop.
    limit: Limit,
}

/// Why a turn may not go on: the cause in words, the host's remedy after it
/// (what the human and the model read), and the cap behind it when one is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stop {
    pub text: String,
    pub limit: Option<Limit>,
}

/// How a turn a stop ended. With a cap behind it: [`StopReason::MaxTokens`]
/// and that cap, the error saying the turn stopped (`Turn stopped: ...`).
/// With none (a host's threshold on the context's tokens, or on any meter of
/// a turn with no [`TurnCaps`]), it is the host's stop, and ends as the
/// host's other stops do: [`StopReason::Error`] with the cause alone, as an
/// `Err` from [`before_model_call`](crate::AgentHooks::before_model_call) and
/// a mod's stop end it. `MaxTokens` without a limit is the model's own
/// output limit ([`TurnOutcome::stop_reason`]).
impl From<Stop> for TurnOutcome {
    fn from(over: Stop) -> Self {
        match over.limit {
            Some(limit) => {
                let text = format!("Turn stopped: {}", over.text);
                TurnOutcome::error(StopReason::MaxTokens, text).with_limit(limit)
            }
            None => TurnOutcome::error(StopReason::Error, over.text),
        }
    }
}

/// One turn's guard: counts its model calls, its time and its repeated tool
/// calls, charges the conversation ledger, and says when to nudge and when to
/// stop.
pub(crate) struct TurnGuard {
    clock: ClockRef,
    ledger: Option<Ledger>,
    remedies: Remedies,
    started: u64,
    steps: u64,
    /// In first-seen order: the order the nudges list them in.
    repeats: Vec<Repeat>,
    /// The repeats nudged this turn.
    nudged: HashSet<u64>,
    /// Floor of the NEXT request: the last one sent, plus what came back since.
    next_request_tokens: u64,
    /// The turn's thresholds: the guard's own nudges unless
    /// [`with_thresholds`](Self::with_thresholds) hands it the agent's.
    turn: turn_site::TurnThresholds,
}

impl TurnGuard {
    /// A fresh guard for one turn; its time cap counts from now on `clock`.
    /// A stop's text ends with the host's remedy for its cap.
    pub(crate) fn new(
        clock: impl Into<ClockRef>,
        ledger: Option<Ledger>,
        remedies: Remedies,
    ) -> Self {
        let clock = clock.into();
        let started = clock.now_ms();
        Self {
            clock,
            ledger,
            remedies,
            started,
            steps: 0,
            repeats: Vec::new(),
            nudged: HashSet::new(),
            next_request_tokens: 0,
            turn: Default::default(),
        }
    }

    fn charge(&self, u: &Usage) {
        if let Some(l) = &self.ledger {
            l.charge(u);
        }
    }

    /// A model call came back; its bill counts toward the conversation too.
    pub(crate) fn called(&mut self, u: &Usage) {
        self.steps = self.steps.saturating_add(1);
        self.charge(u);
        self.next_request_tokens = self.next_request_tokens.saturating_add(u.output);
        self.turn.context = u.context_tokens();
    }

    /// A tool answered: its own spend is charged, and an identical call+result is counted.
    pub(crate) fn answered(&mut self, call: &ToolCall, out: &ToolOutput) {
        if let Some(c) = out.cost_usd.filter(|c| *c != 0.0) {
            self.charge(&Usage::default().with_cost_usd(c));
        }
        self.turn.answered(out);
        self.count_repeat(call, out);
        let result_tokens = text_tokens(out.content.chars().count());
        self.next_request_tokens = self.next_request_tokens.saturating_add(result_tokens);
    }

    /// Why the turn must stop before the next model call, or None: the
    /// ledger, a cap, then a threshold that stops it.
    pub(crate) fn stop(&self, usage: &Usage, caps: Option<&TurnCaps>) -> Option<Stop> {
        let ledger = self.ledger.as_ref();
        if let Some((text, limit)) = ledger.and_then(Ledger::exhausted_at) {
            return Some(Stop { text, limit });
        }
        let at_cap = (self.gauges(usage, caps).iter())
            .find(|g| g.cap > 0.0 && g.used >= g.cap)
            .map(|g| self.stop_at(g));
        at_cap.or_else(|| self.threshold_stop(usage, caps))
    }

    /// The stop for the cap `g` reached, the host's remedy for it added.
    /// Nothing in it speaks to a person: an agent reads it too (a
    /// subagent's stop is its parent's result), so how a person goes on is
    /// the person's UI's to say (the `haest` command's renderer says a
    /// message goes on under fresh turn caps).
    fn stop_at(&self, g: &Gauge) -> Stop {
        Stop {
            text: self.remedies.add_to(&g.stop, g.limit),
            limit: Some(g.limit),
        }
    }

    /// The nudge due now, or None: every repeat at half its cap and every
    /// reminder due (each once per turn), in one message.
    pub(crate) fn nudge(&mut self, usage: &Usage, caps: Option<&TurnCaps>) -> Option<String> {
        let repeats = self.repeat_nudges(caps);
        let (reminders, mut closings) = self.reminders(usage, caps);
        if repeats.is_empty() && reminders.is_empty() {
            return None;
        }
        if !repeats.is_empty() && !closings.iter().any(|c| c == WAY_OUT) {
            closings.insert(0, WAY_OUT.to_string());
        }
        let text = [repeats, reminders, closings].concat();
        Some(format!("[haest guard] {}", text.join(" ")))
    }

    /// Records the request about to go out (its estimated input tokens); why
    /// it must not, or None.
    pub(crate) fn too_big(&mut self, estimate: u64, caps: Option<&TurnCaps>) -> Option<Stop> {
        self.next_request_tokens = estimate;
        let caps = caps?;
        let text = request_too_big(estimate, caps)?;
        let limit = Limit::RequestTokens(caps.max_request_tokens);
        Some(Stop {
            text: self.remedies.add_to(text, limit),
            limit: Some(limit),
        })
    }

    /// Tokens one more tool result may add before the next request is refused by
    /// `too_big`; None when uncapped.
    pub(crate) fn room(&self, caps: Option<&TurnCaps>) -> Option<u64> {
        let cap = caps?.max_request_tokens;
        (cap > 0).then(|| cap.saturating_sub(self.next_request_tokens))
    }

    fn gauges(&self, usage: &Usage, caps: Option<&TurnCaps>) -> Vec<Gauge> {
        let Some(l) = caps else { return Vec::new() };
        let usd = usage.cost_usd.unwrap_or(0.0);
        let tokens = usage.context_tokens();
        let steps = self.steps;
        let mut out = self.repeat_gauges(l.max_repeats);
        out.extend([
            Gauge {
                used: steps as f64,
                cap: f64::from(l.max_turn_steps),
                stop: format!(
                    "it made {}, the cap is {}.",
                    counted(steps, "model call"),
                    l.max_turn_steps
                ),
                limit: l.steps_limit(),
            },
            self.time_gauge(l),
            Gauge {
                used: usd,
                cap: l.max_turn_usd,
                stop: format!(
                    "it spent {}, the cap is ${}.",
                    dollars(usd, usage.estimated),
                    l.max_turn_usd
                ),
                limit: l.usd_limit(),
            },
            Gauge {
                used: tokens as f64,
                cap: l.max_turn_tokens as f64,
                stop: format!(
                    "it billed {}, the cap is {}.",
                    counted(tokens, "token"),
                    l.max_turn_tokens
                ),
                limit: Limit::TurnTokens(l.max_turn_tokens),
            },
        ]);
        out
    }
}

/// `1 model call`, `2 model calls`: `n`, then `noun`, with an `s` for any
/// number but one, as a cap's stop text counts.
fn counted(n: u64, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}
