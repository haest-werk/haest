//! Hard caps on one turn ([`TurnCaps`]), on subagents ([`SubagentCaps`]) and
//! on a whole conversation ([`ConversationCaps`], which the
//! [`Ledger`](crate::ledger::Ledger) enforces).
//! A turn cap is checked by the loop BEFORE every model call -- the only
//! point where stopping keeps history valid (every tool call already has its
//! result). One tool-result flood once cost ~$50 in a single turn; nothing in the
//! harness assumed a turn could get that expensive, so now nothing may.
//!
//! Every cap here is per TURN (one human message): the human continues past a cap
//! by posting again, which is a decision, not an accident. 0 disables a cap. The
//! cap that SPANS turns is the conversation ledger ([`ledger`](crate::ledger));
//! the loop checks all of them before every model call, and nudges the model
//! at half a cap.
//!
//! A host serves [`TurnCaps`] per model spec through a [`TurnCapsSource`]
//! ([`SharedDeps::turn_caps`](crate::SharedDeps::turn_caps)).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::remedy::Limit;

pub(crate) mod estimate;
pub(crate) use estimate::{
    RequestParts, estimate_request_parts, estimate_request_tokens, text_tokens,
};

/// The hard caps on one turn. 0 (or a zero duration) turns a cap off;
/// `Default` is every cap off.
///
/// A turn that reaches a cap stops before its next model call with
/// [`StopReason::MaxTokens`](crate::StopReason::MaxTokens) and says which cap
/// in its error; at half a cap the model is nudged first. `max_turn_time`
/// does not wait for the next call: the model call or the tools running
/// when it is reached are cancelled there (a tool has five seconds to give
/// its own result, else it is answered as cut off), and a turn with it needs
/// tokio's timer.
/// `max_request_tokens` works per call instead: a call over it is never sent,
/// and the turn ends with [`StopReason::Error`](crate::StopReason::Error).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnCaps {
    /// Stop the turn once it has spent this much (only providers that report cost).
    pub max_turn_usd: f64,
    /// Stop the turn once it has billed this many tokens: the cap that works for EVERY provider.
    pub max_turn_tokens: u64,
    /// Refuse a single model call whose estimated input is bigger than this.
    pub max_request_tokens: u64,
    /// Stop the turn after this many model calls.
    pub max_turn_steps: u32,
    /// Stop the turn once it has run this long (wall clock, on the host's
    /// [`SharedDeps::clock`](crate::SharedDeps::clock)), mid-step too.
    pub max_turn_time: Duration,
    /// Stop the turn once one tool call (same input, same result) has repeated
    /// this often, anywhere in the turn: other calls between do not reset it.
    pub max_repeats: u32,
    /// The model's context window, in tokens: what a threshold on
    /// [`Meter::ContextTokens`](crate::threshold::Meter::ContextTokens) takes
    /// its share of. 0 = unknown. No turn stops at it: the provider holds the
    /// model to it.
    pub context_window: u64,
    /// These are a subagent's caps: its one turn's USD, model calls and wall
    /// time come from its [`SubagentCaps`], so a message about one of those
    /// names the subagent's setting, and a host's remedy gets
    /// [`Limit::SubagentUsd`], [`Limit::SubagentSteps`] or
    /// [`Limit::SubagentTime`]. haest-tools' hub sets it; false otherwise.
    pub subagent: bool,
}

impl TurnCaps {
    /// The [`Limit`] for `max_turn_usd`: the turn's, or the subagent's.
    pub(crate) fn usd_limit(&self) -> Limit {
        if self.subagent {
            Limit::SubagentUsd(self.max_turn_usd)
        } else {
            Limit::TurnUsd(self.max_turn_usd)
        }
    }

    /// The [`Limit`] for `max_turn_steps`: the turn's, or the subagent's.
    pub(crate) fn steps_limit(&self) -> Limit {
        if self.subagent {
            Limit::SubagentSteps(self.max_turn_steps)
        } else {
            Limit::TurnSteps(self.max_turn_steps)
        }
    }

    /// The [`Limit`] for `max_turn_time`: the turn's, or the subagent's.
    pub(crate) fn time_limit(&self) -> Limit {
        if self.subagent {
            Limit::SubagentTime(self.max_turn_time)
        } else {
            Limit::TurnTime(self.max_turn_time)
        }
    }
}

/// PLUG POINT: the [`TurnCaps`] for a model spec, asked before every model
/// call ([`SharedDeps::turn_caps`](crate::SharedDeps::turn_caps)). The host's
/// policy, apart from what it knows about a model
/// ([`ModelFacts`](crate::ModelFacts)): token caps may follow a model's
/// window. A [`TurnCaps`] is one (the same caps for every model), and so is a
/// closure `Fn(&str) -> Option<TurnCaps>`.
pub trait TurnCapsSource: Send + Sync {
    /// The caps for `spec`; None = uncapped. Default: None, so a host object
    /// that fills every slot ([`SharedDeps::with_host`](crate::SharedDeps::with_host))
    /// and caps nothing leaves it an empty `impl`.
    fn turn_caps(&self, _spec: &str) -> Option<TurnCaps> {
        None
    }
}

impl TurnCapsSource for TurnCaps {
    fn turn_caps(&self, _spec: &str) -> Option<TurnCaps> {
        Some(self.clone())
    }
}

impl<F: Fn(&str) -> Option<TurnCaps> + Send + Sync> TurnCapsSource for F {
    fn turn_caps(&self, spec: &str) -> Option<TurnCaps> {
        self(spec)
    }
}

crate::plug_ref! {
    /// A [`TurnCapsSource`], shared: what
    /// [`SharedDeps::turn_caps`](crate::SharedDeps::turn_caps) holds.
    pub struct TurnCapsSourceRef(dyn TurnCapsSource);
}

/// The caps on the subagent tree. `max_depth` and `max_concurrent` are NOT
/// "0 = off": 0 means no subagents at all (no Agent tool). The three per-agent
/// caps replace the conversation's turn caps for each subagent's one turn.
///
/// The loop never reads them; `haest-tools`' Agent tool enforces them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubagentCaps {
    /// How deep agents may nest (main = 0).
    pub max_depth: u32,
    /// Subagents running at once, across the tree: one that was stopped
    /// counts until its turn has ended.
    pub max_concurrent: usize,
    /// One subagent's spend.
    pub usd: f64,
    /// One subagent's model calls.
    pub steps: u32,
    /// One subagent's wall clock.
    pub time: Duration,
    /// Whether the model may give a subagent a budget of its own (the Agent
    /// tool's `budget`, and SendMessage's when it resumes one), and how far:
    /// the `subagent_budgets` setting; off by default.
    pub budgets: SubagentBudgets,
    /// How many times one subagent that ended may be resumed: a
    /// message to it starts a new turn on its history, under a fresh round
    /// of `usd`, `steps` and `time`. The `subagent_resumes` setting; 8 by
    /// default, as Claude Code continues a subagent that ended. 0 = never,
    /// and such a subagent leaves when its turn ends.
    pub resumes: u32,
    /// How long a subagent that ended may idle before a message to it must
    /// say it wakes it up (SendMessage's `wake_up`): past it the model
    /// provider's prompt cache has expired, and a resume re-reads the whole
    /// history at full price (T148). The `subagent_wake_minutes` setting;
    /// by default each subagent's own cache decides (T154).
    pub wake_after: WakeAfter,
    /// Whether the Agent tool offers `omit_context`: a subagent started
    /// with it true gets a system prompt without the instruction files
    /// (`AGENTS.md`, `CLAUDE.md`) the `context` setting names (T157). The
    /// `subagent_omit_context` setting; on by default in every profile,
    /// bare included (PLAN D22, T157); off, the Agent tool's parameters are
    /// as they were. haest-runtime also leaves it off for a conversation
    /// whose `context` names no files: there is nothing to leave out.
    pub omit_context: bool,
    /// Whether the Agent tool offers `isolation`: a subagent started with
    /// `"worktree"` works in a git worktree of its own (T198). The
    /// `subagent_isolation` setting; off by default, and on in the `claude`
    /// and `full` profiles. The host makes the worktree.
    pub isolation: bool,
}

/// When a message to a subagent that ended must say it wakes it up
/// ([`SubagentCaps::wake_after`], the `subagent_wake_minutes` setting): once
/// its prompt cache has gone cold. A subagent whose history no cache holds
/// (its model's price gives a cache read no discount, or its requests cache
/// no history) is never asked, whatever this says.
///
/// ```
/// use std::time::Duration;
/// use haest_core::caps::WakeAfter;
///
/// assert_eq!(WakeAfter::default(), WakeAfter::FollowsCache);
/// assert!(WakeAfter::After(Duration::from_secs(600)).checks());
/// assert!(!WakeAfter::Never.checks());
/// // Zero is the check turned off, as `subagent_wake_minutes = 0` reads.
/// assert!(!WakeAfter::After(Duration::ZERO).checks());
/// assert_eq!(WakeAfter::After(Duration::ZERO), WakeAfter::Never);
/// ```
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub enum WakeAfter {
    /// Once it idled longer than its own cache lives, less 30 seconds: the
    /// lifetime its last model call cached its history for, so 4m30s on a
    /// five-minute cache and 59m30s on an hour's (T154). The default.
    #[default]
    FollowsCache,
    /// Once it idled longer than this, whatever its cache. Zero is
    /// [`Never`](Self::Never), as the setting spells both `0`.
    After(Duration),
    /// Never: the check is off (`subagent_wake_minutes = 0`).
    Never,
}

impl WakeAfter {
    /// Whether a message is ever refused for not waking a subagent up: all
    /// but [`Never`](Self::Never) and [`After`](Self::After) zero.
    pub fn checks(self) -> bool {
        !matches!(self.normal(), Self::Never)
    }

    /// The one way to say each setting: [`After`](Self::After) zero is
    /// [`Never`](Self::Never).
    fn normal(self) -> Self {
        match self {
            Self::After(Duration::ZERO) => Self::Never,
            other => other,
        }
    }
}

/// Equal when they ask the same: [`After`](WakeAfter::After) zero is
/// [`Never`](WakeAfter::Never) (RS-PUB-9).
impl PartialEq for WakeAfter {
    fn eq(&self, other: &Self) -> bool {
        match (self.normal(), other.normal()) {
            (Self::FollowsCache, Self::FollowsCache) | (Self::Never, Self::Never) => true,
            (Self::After(a), Self::After(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for WakeAfter {}

impl Default for SubagentCaps {
    fn default() -> Self {
        Self {
            max_depth: 2,
            max_concurrent: 4,
            usd: 1.0,
            steps: 50,
            time: Duration::from_secs(15 * 60),
            budgets: SubagentBudgets::Off,
            resumes: 8,
            wake_after: WakeAfter::FollowsCache,
            omit_context: true,
            isolation: false,
        }
    }
}

crate::word_enum! {
    /// Whether the model may give a subagent a budget `{usd, minutes}` of its
    /// own, and how far ([`SubagentCaps::budgets`], the `subagent_budgets`
    /// setting). Whatever it asks, the spend is held on the conversation's
    /// ledger while the subagent runs and must fit what is left of
    /// `max_conversation_usd`, and the time must fit what is left of the
    /// caller's turn; a budget that does not fit is refused with what is
    /// left. The model never changes [`SubagentCaps::steps`].
    ///
    /// ```
    /// use haest_core::caps::SubagentBudgets;
    ///
    /// assert_eq!(SubagentBudgets::default(), SubagentBudgets::Off);
    /// assert_eq!("main".parse(), Ok(SubagentBudgets::Main));
    /// assert_eq!(SubagentBudgets::WORDS, ["off", "capped", "main"]);
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[non_exhaustive]
    pub enum SubagentBudgets ("subagent budgets") {
        /// No `budget` parameter: the Agent tool's parameters are Claude
        /// Code's.
        #[default]
        Off = "off",
        /// Each value only tightens [`SubagentCaps::usd`] and
        /// [`SubagentCaps::time`]; an absent one is the cap.
        Capped = "capped",
        /// The conversation's own agent may ask for more than those caps,
        /// for a subagent it starts or resumes; an absent value is the cap.
        /// A subagent's own calls stay [`Capped`](Self::Capped).
        Main = "main",
    }
}

/// Why this request must not be sent, or None: `estimate` is over
/// [`TurnCaps::max_request_tokens`] and that cap is on. Its refused call
/// ends the turn [`StopReason::Error`](crate::StopReason::Error), so this
/// is what failed, which a front end says failed (`model call failed: `),
/// and it gives no way past the cap: that is the host's remedy, added
/// after it.
pub(crate) fn request_too_big(estimate: u64, caps: &TurnCaps) -> Option<String> {
    if caps.max_request_tokens == 0 || estimate <= caps.max_request_tokens {
        return None;
    }
    Some(format!(
        "the request is ~{estimate} tokens and the cap is {}, so it was not sent.",
        caps.max_request_tokens
    ))
}

/// A conversation's two caps: the defaults a host configures, or the caps in
/// force ([`Ledger::caps`](crate::ledger::Ledger::caps)).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationCaps {
    /// USD across the conversation; 0 = no cap.
    pub max_usd: f64,
    /// Tokens billed by calls that reported no price; 0 = no cap.
    pub max_unpriced_tokens: u64,
}

/// The conversation caps the human set; a None field = the configured default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationCapOverrides {
    /// The USD cap the human set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_usd: Option<f64>,
    /// The unpriced-token cap the human set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_unpriced_tokens: Option<u64>,
}

impl ConversationCapOverrides {
    pub(crate) fn is_empty(&self) -> bool {
        self.max_usd.is_none() && self.max_unpriced_tokens.is_none()
    }
}

/// One conversation cap the human sets ([`Ledger::set_cap`](crate::ledger::Ledger::set_cap)).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ConversationCap {
    /// USD across the conversation; 0 = no cap.
    Usd(f64),
    /// Tokens billed by calls that reported no price; 0 = no cap.
    UnpricedTokens(u64),
}

#[cfg(test)]
mod tests;
