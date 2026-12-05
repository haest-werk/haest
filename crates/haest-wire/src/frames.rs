//! [`Outbound`]: the frames the wire adds beside the conversation's events,
//! and the words they use.

mod make;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Answer, Question, Snapshot, Token,
    words::{known, lenient, word_enum},
    work::{JobEnd, JobInfo, TaskInfo},
};

word_enum! {
    /// What a peer may do: watch the stream, or also send turns, control verbs
    /// and approval answers. The host decides it per transport; a frame cannot
    /// raise it. In a [`Outbound::Hello`], a word this haest does not know
    /// reads as `watch`: a peer never takes more than it was granted.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Access ("access", unknown = Watch) {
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
    /// In a request, a word this haest does not know reads as `agent`: the
    /// turn runs, and counts against the gate rather than starting it over.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub enum Origin ("origin", unknown = Agent) {
        /// A person: their turn starts the gate's count over.
        #[default]
        Human = "human",
        /// Another program or agent: its turns count against the gate.
        Agent = "agent",
    }
}

word_enum! {
    /// How much a [`Outbound::Notice`] matters. More levels may come: a
    /// `match` has a `_` arm. In a frame, a level this haest does not know
    /// reads as `warning`: the line is still shown.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Level ("level", unknown = Warning) {
        /// Needs nothing from the human.
        Info = "info",
        /// Something was skipped or held, and the run goes on.
        Warning = "warning",
        /// Something failed.
        Error = "error",
    }
}

word_enum! {
    /// Who answered an approval ask ([`Outbound::ApprovalAnswered`]). More
    /// may come: a `match` has a `_` arm. A word this haest does not know
    /// reads as `peer`, another program: the answer still ends the ask.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Answerer ("answerer", unknown = Peer) {
        /// The human at the conversation's own terminal.
        Terminal = "terminal",
        /// A peer with `command` access (`approval_answer`).
        Peer = "peer",
    }
}

word_enum! {
    /// Who asked for a compaction ([`Outbound::Compacted`]). More may come:
    /// a `match` has a `_` arm. A word this haest does not know reads as
    /// `auto`, haest's own: never claimed to be the human's.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum CompactTrigger ("compact trigger", unknown = Auto) {
        /// The human's /compact.
        Manual = "manual",
        /// haest's own: the loop's check before a model call, idle
        /// compaction, a mod's decision.
        Auto = "auto",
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
        #[serde(deserialize_with = "lenient")]
        level: Level,
        /// The line.
        text: String,
    },
    /// A question a terminal asks the human, answered there: its text, what
    /// it asks, and the approval ask it is the other side of, if any.
    Ask(Question),
    /// The conversation's state changed: a turn started or ended, the model,
    /// effort or session changed, a turn was queued.
    Status(Snapshot),
    /// The conversation was compacted: history now opens with `summary`,
    /// then the last `kept` messages. Sent as it happens, so it sits in the
    /// stream where the compaction ran (before the model call it made room
    /// for). Made with [`Outbound::compacted`].
    #[non_exhaustive]
    Compacted {
        /// Who asked for it.
        #[serde(deserialize_with = "lenient")]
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
    /// `approval_text`). Made with [`Outbound::approval_ask`].
    #[non_exhaustive]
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
        /// The answer that counts: the first one given. None: one this
        /// haest does not know (a newer haest's), which may let the call
        /// run or not, so a reader says the ask was answered and no more.
        /// The ask is answered all the same. None is written as no
        /// `answer` at all.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "known"
        )]
        answer: Option<Answer>,
        /// Who gave it.
        #[serde(deserialize_with = "lenient")]
        by: Answerer,
    },
    /// A call an earlier `always` answer covers goes on without an ask: no
    /// [`ApprovalAsk`](Self::ApprovalAsk) was opened, so there is no ask
    /// number and nothing to answer. A peer that records what was allowed
    /// records this as allowed by that answer. Made with
    /// [`Outbound::approval_auto`].
    #[non_exhaustive]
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
    /// A subagent's turn is about to run; its path holds its id. Made with
    /// [`Outbound::subagent_started`].
    #[non_exhaustive]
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
    /// A background job ended: nothing more comes from it. Made with
    /// [`Outbound::job_ended`].
    #[non_exhaustive]
    JobEnded {
        /// The job's id.
        job: String,
        /// How it ended.
        #[serde(deserialize_with = "lenient")]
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
    /// The first frame on a connection: who this is, and what the peer may
    /// do. Made with [`Outbound::hello`].
    #[non_exhaustive]
    Hello {
        /// The session file's id.
        session: String,
        /// The model, `provider:model` (the key `model`).
        #[serde(rename = "model")]
        model_spec: String,
        /// The process id of the conversation.
        pid: u32,
        /// What this connection may do.
        #[serde(deserialize_with = "lenient")]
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
    /// The answer to a request, with its `id`. Made with
    /// [`Outbound::done`] or [`Outbound::refused`].
    #[non_exhaustive]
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
