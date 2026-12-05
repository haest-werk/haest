//! A mod's ask for the human's Allow / Deny ([`ApprovalRequest`]) and the
//! answer ([`ApprovalDecision`]). Its text as a front end draws it is
//! [`approval_text`](crate::approval_text)'s.

use serde::{Deserialize, Serialize};

/// An Allow / Deny prompt for the human, raised by a mod through
/// [`ModUi::ask`](crate::ModUi::ask).
///
/// A mod file builds one as the `req` of `haest.ask(req, signal)`, in
/// camelCase: `{ toolName, description, inputPreview, toolUseId?, subagent?, key? }`.
/// More may come: a native mod builds one with [`new`](Self::new) and a
/// `with_*` setter per further part, the preview included, so the command
/// and the question can never be swapped.
///
/// Its tool name, description and preview come from a mod and the model's
/// tool call: a front end draws each through
/// [`approval_text`](crate::approval_text).
///
/// ```
/// use haest_mods::ApprovalRequest;
///
/// let req = ApprovalRequest::new("Bash", "haest wants to delete files")
///     .with_input_preview("rm -rf build")
///     .with_key("rm -rf build");
/// assert_eq!(req.input_preview, "rm -rf build");
/// assert_eq!(req.key.as_deref(), Some("rm -rf build"));
/// assert_eq!(req.tool_use_id, None);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ApprovalRequest {
    /// The tool the ask is about (`Bash`); [`ApprovalGate`](crate::ApprovalGate) scopes ALWAYS to it.
    pub tool_name: String,
    /// The question, in one sentence: "haest wants to run a command that deletes files recursively".
    pub description: String,
    /// What the human reads to decide: a shell command whole (it is what
    /// runs; a cut could hide its tail), else the start of the input. A
    /// prompter shows it through [`approval_text`](crate::approval_text),
    /// never drawn raw.
    /// Empty when there is nothing to show but the question.
    pub input_preview: String,
    /// The tool call this ask holds up, when the mod knows it. A front end
    /// shows the ask on that call only when `tool_name` is the call's own
    /// tool; an ask about another tool (a mod's own question asked during
    /// the call) gets a place of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// The subagent whose call this ask holds up, by its id
    /// ([`ToolContext::subagent`](haest_core::ToolContext::subagent)); None
    /// for the conversation's own agent. Two agents' calls may share an id
    /// (a provider that numbers its calls per answer), so a front end
    /// that shows the ask on its call finds that call by both. A mod
    /// file's ask under a call's `ctx.signal` names the call's subagent
    /// when it names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// What the human's ALWAYS on this ask covers (asks with the same tool and key
    /// answer themselves); None = the description. A Bash ask uses the exact command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl ApprovalRequest {
    /// An ask about `tool_name`, saying `description`: no preview, tied to
    /// no tool call, and its ALWAYS keyed on the description.
    #[must_use]
    pub fn new(tool_name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            tool_name: tool_name.into(),
            description: description.into(),
            input_preview: String::new(),
            tool_use_id: None,
            subagent: None,
            key: None,
        }
    }

    /// What the human reads to decide: the command whole, else the start
    /// of the input.
    #[must_use]
    pub fn with_input_preview(mut self, preview: impl Into<String>) -> Self {
        self.input_preview = preview.into();
        self
    }

    /// The tool call this ask holds up, by its id alone: for a host that
    /// has only the id. A mod inside the call uses
    /// [`with_call`](Self::with_call), which names its subagent too.
    #[must_use]
    pub fn with_tool_use_id(mut self, id: impl Into<String>) -> Self {
        self.tool_use_id = Some(id.into());
        self
    }

    /// The tool call this ask holds up, the one `ctx` runs: its
    /// [`tool_use_id`](Self::tool_use_id) and its
    /// [`subagent`](Self::subagent), both set from `ctx` (None for a
    /// context outside the loop, and for the conversation's own agent).
    #[must_use]
    pub fn with_call(mut self, ctx: &haest_core::ToolContext) -> Self {
        self.tool_use_id = ctx.tool_call_id().map(str::to_string);
        self.subagent = ctx.subagent().map(str::to_string);
        self
    }

    /// What the human's ALWAYS covers, in place of the description (a Bash
    /// ask uses the exact command).
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

haest_core::word_enum! {
    /// The human's answer to one ask: what [`ModUi::ask`](crate::ModUi::ask) returns. Its word
    /// (`"allow"`, `"deny"`) is what a mod file's `haest.ask` promise
    /// resolves to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ApprovalDecision ("decision") {
        /// The human allowed it.
        Allow = "allow",
        /// The human refused it, did not answer in time, or the call was interrupted.
        Deny = "deny",
    }
}
