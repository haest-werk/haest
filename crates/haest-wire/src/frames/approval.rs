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
    /// The subagent whose call that is, by its id (the last segment of its
    /// frames' `path`); None for the conversation's own agent. Two agents'
    /// calls may share an id (a provider that numbers its calls per answer
    /// gives every answer `call_0`), so a peer finds the call by both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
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
    /// its input shown as `preview`. It names no call, that of no subagent,
    /// and an `always` answer covers the description, until
    /// [`with_tool_call_id`](Self::with_tool_call_id),
    /// [`with_subagent`](Self::with_subagent) and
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
            subagent: None,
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

    /// The same ask, on a call of the subagent `id`.
    #[must_use]
    pub fn with_subagent(mut self, id: impl Into<String>) -> Self {
        self.subagent = Some(id.into());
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
    /// The subagent whose call that is, by its id; None for the
    /// conversation's own agent. As [`ApprovalAsk::subagent`]: a peer finds
    /// the call by both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// What the call does.
    pub description: String,
    /// Its input for display, as [`ApprovalAsk::preview`]: a shell command
    /// whole (it is what runs). Empty when the call shows none, and from a
    /// haest of 0.11.1 or older, which sent none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
    /// What the `always` answer covered: the same tool with this key.
    /// None: the description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl ApprovalAuto {
    /// `tool_name`'s call, which does what `description` says, goes on
    /// without an ask. It names no call, that of no subagent, shows no
    /// input, and the `always` answer covered the description, until
    /// [`with_tool_call_id`](Self::with_tool_call_id),
    /// [`with_subagent`](Self::with_subagent),
    /// [`with_preview`](Self::with_preview) and
    /// [`with_key`](Self::with_key) say otherwise.
    pub fn new(tool_name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            tool_name: tool_name.into(),
            tool_call_id: None,
            subagent: None,
            description: description.into(),
            preview: String::new(),
            key: None,
        }
    }

    /// The same, its input shown as `preview`.
    #[must_use]
    pub fn with_preview(mut self, preview: impl Into<String>) -> Self {
        self.preview = preview.into();
        self
    }

    /// The same, letting through the tool call `id`.
    #[must_use]
    pub fn with_tool_call_id(mut self, id: impl Into<String>) -> Self {
        self.tool_call_id = Some(id.into());
        self
    }

    /// The same, on a call of the subagent `id`.
    #[must_use]
    pub fn with_subagent(mut self, id: impl Into<String>) -> Self {
        self.subagent = Some(id.into());
        self
    }

    /// The same, the `always` answer having covered `key`.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::Outbound;

    /// Two agents' calls may share an id (a provider that numbers its calls
    /// per answer gives every answer `call_0`): each frame about a call
    /// names its agent beside the id, and reads back as the agent's. The
    /// conversation's own agent's names none, so its line is the line it was.
    #[test]
    fn a_frame_about_a_call_names_its_agent_through_the_wire() {
        let asks = [
            ApprovalAsk::new(1, "Bash", "d", "p").with_tool_call_id("call_0"),
            ApprovalAsk::new(2, "Bash", "d", "p")
                .with_tool_call_id("call_0")
                .with_subagent("a1"),
        ];
        let autos = [
            ApprovalAuto::new("Bash", "d").with_tool_call_id("call_0"),
            ApprovalAuto::new("Bash", "d")
                .with_tool_call_id("call_0")
                .with_subagent("a1"),
        ];
        let frames = asks
            .map(Outbound::ApprovalAsk)
            .into_iter()
            .chain(autos.map(Outbound::ApprovalAuto));
        for (frame, agent) in frames.zip([None, Some("a1"), None, Some("a1")]) {
            let line = serde_json::to_string(&frame).unwrap();
            assert_eq!(serde_json::from_str::<Outbound>(&line).unwrap(), frame);
            let keys: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(keys["toolCallId"], "call_0");
            assert_eq!(keys.get("subagent").and_then(Value::as_str), agent);
        }
    }

    /// A call an `always` let through says the input it shows, as its ask
    /// did, and reads back so; a line from a haest that sent none reads
    /// as showing none.
    #[test]
    fn a_call_let_through_says_its_preview_through_the_wire() {
        let auto = ApprovalAuto::new("Bash", "tidy up").with_preview("rm -rf ~/.ssh");
        let frame = Outbound::ApprovalAuto(auto);
        let line = serde_json::to_string(&frame).unwrap();
        assert!(line.contains(r#""preview":"rm -rf ~/.ssh""#), "{line}");
        assert_eq!(serde_json::from_str::<Outbound>(&line).unwrap(), frame);
        let old = r#"{"type":"approval_auto","toolName":"Bash","description":"tidy up"}"#;
        let Outbound::ApprovalAuto(read) = serde_json::from_str(old).unwrap() else {
            panic!("not an approval_auto: {old}");
        };
        assert_eq!(read, ApprovalAuto::new("Bash", "tidy up"));
    }
}
