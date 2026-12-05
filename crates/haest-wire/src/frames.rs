//! [`Outbound`]: the frames the wire adds beside the conversation's events,
//! and the words they use.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Answer, Snapshot,
    words::word_enum,
    work::{JobEnd, JobInfo, TaskInfo},
};

word_enum! {
    /// What a peer may do: watch the stream, or also send turns, control verbs
    /// and approval answers. The host decides it per transport; a frame cannot
    /// raise it.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Access ("access") {
        /// Read only: `snapshot`, `history`, `events`.
        #[default]
        Watch = "watch",
        /// Everything `watch` may, and `turn`, `control`, `approval_answer`.
        Command = "command",
    }
}

word_enum! {
    /// Who a peer's turns count as, for the gate that holds turns nobody asked
    /// for (the `max_agent_turns` setting). The host decides it per transport.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Origin ("origin") {
        /// A person: their turn starts the gate's count over.
        #[default]
        Human = "human",
        /// Another program or agent: its turns count against the gate.
        Agent = "agent",
    }
}

word_enum! {
    /// How much a [`Outbound::Notice`] or an [`Outbound::Ask`] matters. More
    /// levels may come: a `match` has a `_` arm.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Level ("level") {
        /// Nothing to beware of: a line to read, a question that risks
        /// nothing (an ANVIL block's).
        Info = "info",
        /// Something to beware of: a step skipped or held while the run goes
        /// on, or a tool call that waits for the human's approval.
        Warning = "warning",
        /// Something failed.
        Error = "error",
    }
}

/// The level of an [`Outbound::Ask`] whose frame names none: one from a
/// haest that wrote none (0.11.1 and older), which cannot say whether it
/// asks an approval, so it is taken as one.
fn warning() -> Level {
    Level::Warning
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_warning(level: &Level) -> bool {
    *level == Level::Warning
}

word_enum! {
    /// Who answered an approval ask ([`Outbound::ApprovalAnswered`]). More
    /// may come: a `match` has a `_` arm.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Answerer ("answerer") {
        /// The human at the conversation's own terminal.
        Terminal = "terminal",
        /// A peer with `command` access (`approval_answer`).
        Peer = "peer",
    }
}

word_enum! {
    /// Who asked for a compaction ([`Outbound::Compacted`]). More may come:
    /// a `match` has a `_` arm.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum CompactTrigger ("compact trigger") {
        /// The human's /compact.
        Manual = "manual",
        /// haest's own: the loop's check before a model call, idle
        /// compaction, a mod's decision.
        Auto = "auto",
    }
}

/// A credential a frame carries (a broker's token, in `hello`). On the wire
/// it is the plain string; `Debug` never shows it.
///
/// ```
/// use haest_wire::Token;
///
/// let token = Token::new("sekrit");
/// assert_eq!(format!("{token:?}"), "Token(<redacted>)");
/// assert_eq!(serde_json::to_string(&token)?, r#""sekrit""#);
/// assert_eq!(token.expose(), "sekrit");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(String);

impl Token {
    /// `token`, kept out of `Debug` output.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// The token itself: to check it, or send it on.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Token {
    fn from(token: String) -> Self {
        Self(token)
    }
}

impl From<&str> for Token {
    fn from(token: &str) -> Self {
        Self(token.into())
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// The frames the wire adds beside the conversation's events. Tagged by
/// `type` (`snake_case`), fields `camelCase`, as the events are.
///
/// All but three are stream frames; [`Hello`](Self::Hello),
/// [`Gap`](Self::Gap) and [`Reply`](Self::Reply) belong to one connection
/// (the [crate docs](crate) say what that means for their `seq`). A new frame
/// type is additive on the wire, so a `match` has a `_` arm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum Outbound {
    /// A line for the human: haest's notices, warnings and errors.
    Notice {
        /// How much it matters.
        level: Level,
        /// The line.
        text: String,
    },
    /// A question a terminal asks the human, answered there. Made with
    /// [`Outbound::ask`]; it may gain fields, so a pattern ends in `..`.
    #[non_exhaustive]
    Ask {
        /// The question.
        text: String,
        /// The approval ask this question is the terminal's side of (a
        /// conversation at a terminal also puts its approval asks to its
        /// peers): that ask's `approval_answered` or `approval_withdrawn`
        /// ends this question too. None: a question only the terminal asks,
        /// an approval nobody else may answer among them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<u64>,
        /// How much it matters, so a peer draws it as the terminal does:
        /// [`Level::Warning`] for an approval, [`Level::Info`] for a
        /// question that warns of nothing (an ANVIL block's, a picker's).
        /// Absent on the wire: `warning`, which a haest that wrote none
        /// (0.11.1 and older) means too, since its frame cannot say which
        /// it asks.
        #[serde(default = "warning", skip_serializing_if = "is_warning")]
        level: Level,
    },
    /// The conversation's state changed: a turn started or ended, the model,
    /// effort or session changed, a turn was queued.
    Status(Snapshot),
    /// The conversation was compacted: history now opens with `summary`,
    /// then the last `kept` messages. Sent as it happens, so it sits in the
    /// stream where the compaction ran (before the model call it made room
    /// for).
    Compacted {
        /// Who asked for it.
        trigger: CompactTrigger,
        /// Messages kept verbatim after the summary.
        kept: u64,
        /// The summary that now stands in for everything before them.
        summary: String,
        /// The last model call's context tokens before the cut; None when
        /// no call had measured it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_before: Option<u64>,
        /// About how many tokens the next model call sends (system prompt,
        /// tools, summary, kept messages), estimated and scaled by how the
        /// last measured call compared with its own estimate: no call has
        /// measured the new context yet. A context meter reads it until the
        /// next `status` measures one. None when haest could not estimate it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_after: Option<u64>,
    },
    /// The conversation was cut back (a `rewind`): every message of
    /// `session` numbered past `to` is gone from what the model reads next
    /// and from every resume. A peer that shows the conversation drops the
    /// frames whose `msg` is past `to` (those of a running turn's tools and
    /// deltas went with their message). The ring keeps it, so a peer that
    /// catches up reads the cut where it happened.
    Rewound {
        /// The session the numbers are of.
        session: String,
        /// The number of the last message kept.
        to: u64,
    },
    /// A tool call waits for approval; a peer with `command` access answers
    /// it with `approval_answer`. A conversation at a terminal asks there
    /// too ([`Ask`](Self::Ask) with this `approval`): the first answer wins,
    /// and [`ApprovalAnswered`](Self::ApprovalAnswered) says whose it was.
    /// Its `tool_name`, `description` and `preview` come from a mod and the
    /// model's call: a peer draws them with every control character and
    /// every whitespace character but a space and a newline, every bidi
    /// control and every character that draws as nothing or as blank cells
    /// as its escape, a tab as `⟨tab⟩` (in Rust, haest-mods'
    /// `approval_text`).
    ApprovalAsk {
        /// The ask's number, for the answer.
        ask: u64,
        /// The tool that asks.
        tool_name: String,
        /// The tool call the ask holds up (its `tool_call_start` id), when
        /// the ask names one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        /// What the call would do.
        description: String,
        /// Its input for display: a shell command whole (it is what runs).
        preview: String,
        /// What an `always` answer covers: the same tool with this key (a
        /// shell command's exact text). None: the description.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// The ask is withdrawn (the turn was interrupted, or it timed out): an
    /// answer now goes nowhere.
    ApprovalWithdrawn {
        /// The ask's number.
        ask: u64,
    },
    /// The ask is answered: the call goes on (or is refused) as `answer`
    /// says. A later answer is refused.
    ApprovalAnswered {
        /// The ask's number.
        ask: u64,
        /// The answer that counts: the first one given.
        answer: Answer,
        /// Who gave it.
        by: Answerer,
    },
    /// A call an earlier `always` answer covers goes on without an ask: no
    /// [`ApprovalAsk`](Self::ApprovalAsk) was opened, so there is no ask
    /// number and nothing to answer. A peer that records what was allowed
    /// records this as allowed by that answer.
    ApprovalAuto {
        /// The tool that would have asked.
        tool_name: String,
        /// The tool call it lets through (its `tool_call_start` id), when
        /// the ask names one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        /// What the call does.
        description: String,
        /// What the `always` answer covered: the same tool with this key.
        /// None: the description.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// A subagent's turn is about to run; its path holds its id.
    SubagentStarted {
        /// Its address, as the agent tools name it (unique while it runs).
        name: String,
        /// The agent that started it.
        parent: String,
        /// What it was asked to do, in short.
        description: String,
    },
    /// A subagent's turn ended; its path holds its id.
    SubagentStopped {
        /// It ended with an answer: not stopped, not out of budget, no error.
        ok: bool,
    },
    /// The background jobs running now (shell commands left running), each
    /// time that set changes: the whole set, never a delta, so the last one
    /// a peer read is the conversation's. `stop_job` stops one.
    Jobs {
        /// Each running job.
        running: Vec<JobInfo>,
    },
    /// What a background job printed, as it arrived. Live only: the
    /// stream never keeps it, so a peer that catches up skips its seq
    /// without a gap; the job keeps its output (the model reads it with
    /// BashOutput).
    JobOutput {
        /// The job's id.
        job: String,
        /// The output, as it came (lines may be split across frames).
        text: String,
    },
    /// A background job ended: nothing more comes from it.
    JobEnded {
        /// The job's id.
        job: String,
        /// How it ended.
        how: JobEnd,
        /// Its exit code, when known (a killed job's: the code its kill
        /// left, e.g. 137).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
    },
    /// The conversation's task list (TaskCreate / TaskUpdate), each time it
    /// changes, and once at the start when a resumed session had one: the
    /// whole list, in order, never a delta. An empty list: it was cleared.
    Tasks {
        /// Each task, in list order.
        tasks: Vec<TaskInfo>,
    },
    /// The first frame on a connection: who this is, and what the peer may do.
    Hello {
        /// The session file's id.
        session: String,
        /// The model, `provider:model` (the key `model`).
        #[serde(rename = "model")]
        model_spec: String,
        /// The process id of the conversation.
        pid: u32,
        /// What this connection may do.
        access: Access,
        /// A credential the other end checks (a broker); None elsewhere.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<Token>,
    },
    /// Frames this connection should have had are lost: it was too slow, or
    /// the ring no longer holds them. Ask `history` to catch up.
    Gap {
        /// The last seq known good before the hole.
        after: u64,
        /// How many frames were lost, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        missed: Option<u64>,
    },
    /// The answer to a request, with its `id`.
    Reply {
        /// The request's id.
        id: String,
        /// Whether it was done.
        ok: bool,
        /// What it gave back, if anything.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        /// Why it was refused or failed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        /// What kind of refusal, for a program: [`RETRY_LATER`](crate::RETRY_LATER)
        /// (the same request may be taken later),
        /// [`INVALID_REQUEST`](crate::INVALID_REQUEST), [`CLOSED`](crate::CLOSED),
        /// a side question's [`MODEL_ERROR`](crate::MODEL_ERROR),
        /// [`NO_ANSWER`](crate::NO_ANSWER), [`NO_MODEL`](crate::NO_MODEL) or
        /// [`OVER_BUDGET`](crate::OVER_BUDGET), or a rewind's
        /// [`UNKNOWN_MESSAGE`](crate::UNKNOWN_MESSAGE),
        /// [`OTHER_SESSION`](crate::OTHER_SESSION) or
        /// [`TURN_OPEN`](crate::TURN_OPEN). None for any other refusal, and
        /// for a reply that did it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
}

impl Outbound {
    /// A terminal's question `text`, at `level` ([`Level::Warning`] for an
    /// approval), naming no approval ask: [`with_approval`](Self::with_approval)
    /// names the one it is the other side of.
    ///
    /// ```
    /// use haest_wire::{Level, Outbound};
    ///
    /// let pick = Outbound::ask("Which color? 1-3: ", Level::Info);
    /// let line = serde_json::to_string(&pick)?;
    /// assert_eq!(line, r#"{"type":"ask","text":"Which color? 1-3: ","level":"info"}"#);
    ///
    /// // An approval's level is the one a frame without a level reads as.
    /// let allow = Outbound::ask("Allow Bash? ", Level::Warning).with_approval(3);
    /// let line = serde_json::to_string(&allow)?;
    /// assert_eq!(line, r#"{"type":"ask","text":"Allow Bash? ","approval":3}"#);
    /// assert!(matches!(
    ///     serde_json::from_str::<Outbound>(&line)?,
    ///     Outbound::Ask { level: Level::Warning, approval: Some(3), .. }
    /// ));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn ask(text: impl Into<String>, level: Level) -> Self {
        Outbound::Ask {
            text: text.into(),
            approval: None,
            level,
        }
    }

    /// The same question, the terminal's side of approval ask `ask`; any
    /// other frame stays as it is.
    #[must_use]
    pub fn with_approval(mut self, ask: u64) -> Self {
        if let Outbound::Ask { approval, .. } = &mut self {
            *approval = Some(ask);
        }
        self
    }

    /// A reply that did it, giving back `result` (if any).
    pub fn done(id: impl Into<String>, result: Option<Value>) -> Self {
        Outbound::Reply {
            id: id.into(),
            ok: true,
            result,
            error: None,
            code: None,
        }
    }

    /// A reply that refuses, saying why.
    pub fn refused(id: impl Into<String>, error: impl std::fmt::Display) -> Self {
        Outbound::Reply {
            id: id.into(),
            ok: false,
            result: None,
            error: Some(error.to_string()),
            code: None,
        }
    }

    /// The same reply, refused with `code` ([`RETRY_LATER`](crate::RETRY_LATER)); a reply that
    /// did it stays as it is.
    #[must_use]
    pub fn with_code(mut self, with: &str) -> Self {
        if let Outbound::Reply {
            ok: false, code, ..
        } = &mut self
        {
            *code = Some(with.to_string());
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hello's token is a credential: Debug output never shows it, the
    /// line still carries it.
    #[test]
    fn a_hello_never_prints_its_token() {
        let hello = Outbound::Hello {
            session: "x".into(),
            model_spec: "m".into(),
            pid: 1,
            access: Access::Watch,
            token: Some("sekrit-token".into()),
        };
        let shown = format!("{hello:?}");
        assert!(!shown.contains("sekrit-token"), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
        let line = serde_json::to_string(&hello).unwrap();
        assert!(line.contains(r#""token":"sekrit-token""#), "{line}");
    }
}
