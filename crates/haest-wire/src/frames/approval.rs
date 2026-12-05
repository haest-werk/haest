//! What the approval frames that may grow carry: [`ApprovalAsk`] and
//! [`ApprovalAuto`].

use serde::{Deserialize, Serialize};

/// A tool call waits for approval: what an
/// [`Outbound::ApprovalAsk`](crate::Outbound::ApprovalAsk) frame carries.
/// Made with [`ApprovalAsk::new`]; it may gain fields, so a pattern ends in
/// `..`.
///
/// ```
/// use haest_wire::{ApprovalAsk, Outbound};
///
/// let ask = ApprovalAsk::new(3, "Bash", "delete the build dir", "rm -rf build")
///     .with_tool_call_id("call-1");
/// let line = serde_json::to_string(&Outbound::ApprovalAsk(ask))?;
/// assert_eq!(
///     line,
///     r#"{"type":"approval_ask","ask":3,"toolName":"Bash","toolCallId":"call-1","description":"delete the build dir","preview":"rm -rf build"}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ApprovalAsk {
    /// The ask's number, for the answer.
    pub ask: u64,
    /// The tool that asks.
    pub tool_name: String,
    /// The tool call the ask holds up (its `tool_call_start` id), when the
    /// ask names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// What the call would do.
    pub description: String,
    /// Its input for display: a shell command whole (it is what runs).
    pub preview: String,
    /// What an `always` answer covers: the same tool with this key (a
    /// shell command's exact text). None: the description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl ApprovalAsk {
    /// Approval ask `ask`: `tool_name` waits to do what `description` says,
    /// its input shown as `preview`. It names no call, and an `always`
    /// answer covers the description, until
    /// [`with_tool_call_id`](Self::with_tool_call_id) and
    /// [`with_key`](Self::with_key) say otherwise.
    pub fn new(
        ask: u64,
        tool_name: impl Into<String>,
        description: impl Into<String>,
        preview: impl Into<String>,
    ) -> Self {
        Self {
            ask,
            tool_name: tool_name.into(),
            tool_call_id: None,
            description: description.into(),
            preview: preview.into(),
            key: None,
        }
    }

    /// The same ask, holding up the tool call `id`.
    #[must_use]
    pub fn with_tool_call_id(mut self, id: impl Into<String>) -> Self {
        self.tool_call_id = Some(id.into());
        self
    }

    /// The same ask, an `always` answer to it covering `key`.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// A call an earlier `always` answer covers goes on without an ask: what an
/// [`Outbound::ApprovalAuto`](crate::Outbound::ApprovalAuto) frame carries.
/// Made with [`ApprovalAuto::new`]; it may gain fields, so a pattern ends
/// in `..`.
///
/// ```
/// use haest_wire::{ApprovalAuto, Outbound};
///
/// let auto = ApprovalAuto::new("Bash", "list the files").with_key("ls");
/// let line = serde_json::to_string(&Outbound::ApprovalAuto(auto))?;
/// assert_eq!(
///     line,
///     r#"{"type":"approval_auto","toolName":"Bash","description":"list the files","key":"ls"}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ApprovalAuto {
    /// The tool that would have asked.
    pub tool_name: String,
    /// The tool call it lets through (its `tool_call_start` id), when the
    /// ask names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// What the call does.
    pub description: String,
    /// What the `always` answer covered: the same tool with this key.
    /// None: the description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl ApprovalAuto {
    /// `tool_name`'s call, which does what `description` says, goes on
    /// without an ask. It names no call, and the `always` answer covered the
    /// description, until [`with_tool_call_id`](Self::with_tool_call_id)
    /// and [`with_key`](Self::with_key) say otherwise.
    pub fn new(tool_name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            tool_name: tool_name.into(),
            tool_call_id: None,
            description: description.into(),
            key: None,
        }
    }

    /// The same, letting through the tool call `id`.
    #[must_use]
    pub fn with_tool_call_id(mut self, id: impl Into<String>) -> Self {
        self.tool_call_id = Some(id.into());
        self
    }

    /// The same, the `always` answer having covered `key`.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}
