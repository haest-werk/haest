//! [`Snapshot`]: the conversation now, as a `status` frame and a `snapshot`
//! reply carry it, and the [`State`] word it uses.

use serde::{Deserialize, Serialize};

use crate::words::{lenient, word_enum};

word_enum! {
    /// Whether a turn is running, or the conversation is busy otherwise.
    /// More states may come (paused): a `match` has a `_` arm. In a frame, a
    /// state this haest does not know reads as `running`: not idle, so
    /// nothing takes the conversation as free.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum State ("state", unknown = Running) {
        /// No turn runs: a turn sent now starts at once (unless the host holds it).
        #[default]
        Idle = "idle",
        /// A turn runs: a turn sent now joins it at its next step.
        Running = "running",
        /// The human's /compact runs: the older messages become a summary,
        /// a model call that can take a minute. A turn sent now waits for it.
        Compacting = "compacting",
    }
}

/// The conversation now: what a [`Outbound::Status`](crate::Outbound::Status)
/// frame and a `snapshot` reply carry.
///
/// A peer reads one off the wire. The session that sends it starts from
/// `Snapshot::default()` and sets each field from its conversation. Not
/// built as a struct literal outside haest-wire, so a field it gains later
/// breaks no host.
///
/// ```
/// use haest_wire::{Snapshot, State};
///
/// let mut s = Snapshot::default();
/// s.model_spec = "anthropic:claude-opus-5-5".into();
/// let json = serde_json::to_value(&s)?;
/// assert_eq!((json["state"].as_str(), json["lastSeq"].as_u64()), (Some("idle"), Some(0)));
/// assert_eq!(json["model"], "anthropic:claude-opus-5-5");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Snapshot {
    /// Whether a turn is running.
    #[serde(deserialize_with = "lenient")]
    pub state: State,
    /// The session file's id now (a cleared conversation has a new one).
    pub session: String,
    /// The model, `provider:model` (the key `model`).
    #[serde(rename = "model")]
    pub model_spec: String,
    /// The reasoning effort's word; None = the model's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// What the conversation has cost so far, when its models are priced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// Some of `usd` is haest's estimate: a priced call in the conversation
    /// was cut before its provider counted it (the `estimated` of a
    /// message's usage). A host showing `usd` marks it as approximate.
    /// Absent while false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub usd_estimated: bool,
    /// The conversation's spend cap in USD, what `usd` is held to: the
    /// `max_conversation_usd` setting, or what `/budget <usd>` set since.
    /// None (absent) when it has none: no ledger, or a cap of 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_usd: Option<f64>,
    /// Inputs waiting for a turn: what was sent and has not run, and what
    /// arrived for a turn nobody asked for (a background job's or
    /// subagent's end, steering a turn left unread, what a gate holds for
    /// a person's next message). What a host that closed the conversation
    /// now would drop.
    pub queued: usize,
    /// Of `queued`, the inputs sent for a turn of their own that has not
    /// started (a person's, or another program's). The rest is what
    /// arrived for a turn nobody asked for, and input that is no longer
    /// queued for a turn of its own: steered into a turn that ended before
    /// reading it (it runs next, at once unless the conversation is held),
    /// or held by a gate for a person's next message. A prompt that holds
    /// the conversation tells input sent to it from an arrival by this.
    /// Absent while 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub inputs: usize,
    /// Of `queued`, what a gate holds for a person's next message (the
    /// `max_agent_turns` cap on turns nobody asked for): it runs only with
    /// that message, never on its own, so a prompt that offers to run what
    /// waits leaves it out. One held turn's text can carry several
    /// arrivals: a count of texts, not of arrivals. Absent while 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub held: usize,
    /// The first of the `queued` texts, each cut short (a cut one ends in
    /// `…`): what was steered into the running turn and has not landed
    /// yet first (as rewritten, as the model will read it), then the
    /// inputs sent for a turn of their own, oldest first within each
    /// kind. What a host lists as not read by the model yet. At most a
    /// few; `queued` counts them all, arrivals with no text here
    /// included. Absent while none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    /// Messages in the history.
    pub messages: usize,
    /// What the last model call put in the context window, in tokens; None
    /// before any (a host's context meter reads it against `window`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// The context window `context` is measured against, in tokens (the one
    /// compaction measures against); None when the conversation knows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    /// Where the conversation compacts itself, in tokens: a share of the
    /// window, or the `compact_at` setting when that is lower. None when it
    /// does not compact on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_at: Option<u64>,
    /// How many times the conversation compacted itself since its process
    /// started (a resumed one counts from 0). A rise is the one sign on the
    /// wire that a compaction ran; absent while 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub compactions: u32,
    /// Of `context`, about how many tokens the system prompt took
    /// (instructions, memory, the skills it lists): estimated on the last
    /// call's request and scaled by how that call measured. With
    /// `toolTokens`, what a context meter shows apart from the
    /// conversation itself. None before a call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_tokens: Option<u64>,
    /// Of `context`, about how many tokens the tool definitions took,
    /// estimated as `systemTokens` is. None before a call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_tokens: Option<u64>,
    /// Plan mode is on: tools that change things are refused until the
    /// human approves a plan (`ExitPlanMode`) or turns it off (`/plan off`).
    /// Absent while off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub plan_mode: bool,
    /// The seq of the last stream frame.
    pub last_seq: u64,
}

/// A count of nothing: skipped on the wire, read back as 0.
fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}
