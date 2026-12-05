//! How a host makes the frames that may grow: each is `#[non_exhaustive]`,
//! so a field added later breaks no caller. The arguments are the frame's
//! fields in wire order, a field the wire may leave out an `Option`.

use serde_json::Value;

use super::{Access, CompactTrigger, Outbound};
use crate::{Token, work::JobEnd};

impl Outbound {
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

    /// Approval ask `ask`: `tool_name` waits to do what `description`
    /// says, its input shown as `preview`; it holds up the call
    /// `tool_call_id`, when it names one, and an `always` answer covers
    /// `key` (None: the description).
    pub fn approval_ask(
        ask: u64,
        tool_name: impl Into<String>,
        tool_call_id: Option<String>,
        description: impl Into<String>,
        preview: impl Into<String>,
        key: Option<String>,
    ) -> Self {
        Outbound::ApprovalAsk {
            ask,
            tool_name: tool_name.into(),
            tool_call_id,
            description: description.into(),
            preview: preview.into(),
            key,
        }
    }

    /// `tool_name`'s call `tool_call_id` (when it names one), which does
    /// what `description` says, goes on without an ask: an earlier `always`
    /// answer covered `key` (None: the description).
    pub fn approval_auto(
        tool_name: impl Into<String>,
        tool_call_id: Option<String>,
        description: impl Into<String>,
        key: Option<String>,
    ) -> Self {
        Outbound::ApprovalAuto {
            tool_name: tool_name.into(),
            tool_call_id,
            description: description.into(),
            key,
        }
    }

    /// The conversation was compacted, as `trigger` asked: `summary` now
    /// stands in for everything before the last `kept` messages. The context
    /// was `context_before` tokens before the cut and is about
    /// `context_after` now, each when known.
    pub fn compacted(
        trigger: CompactTrigger,
        kept: u64,
        summary: impl Into<String>,
        context_before: Option<u64>,
        context_after: Option<u64>,
    ) -> Self {
        Outbound::Compacted {
            trigger,
            kept,
            summary: summary.into(),
            context_before,
            context_after,
        }
    }

    /// Subagent `name`, started by `parent` to do what `description` says
    /// in short, is about to run.
    pub fn subagent_started(
        name: impl Into<String>,
        parent: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Outbound::SubagentStarted {
            name: name.into(),
            parent: parent.into(),
            description: description.into(),
        }
    }

    /// Background job `job` ended as `how` says, with exit code `code` when
    /// known.
    pub fn job_ended(job: impl Into<String>, how: JobEnd, code: Option<i32>) -> Self {
        Outbound::JobEnded {
            job: job.into(),
            how,
            code,
        }
    }

    /// A connection's first frame: conversation `pid`, in `session` on
    /// `model_spec` (`provider:model`), lets this peer do what `access`
    /// says; `token` is the credential a broker checks (None elsewhere).
    pub fn hello(
        session: impl Into<String>,
        model_spec: impl Into<String>,
        pid: u32,
        access: Access,
        token: Option<Token>,
    ) -> Self {
        Outbound::Hello {
            session: session.into(),
            model_spec: model_spec.into(),
            pid,
            access,
            token,
        }
    }
}
