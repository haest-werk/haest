//! [`ToolOutput`]: what a tool's run produced.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::messages::{MediaPart, is_false};

#[cfg(doc)]
use super::{MAX_TOOL_OUTPUT, Tool, ToolError};

/// What a tool's run produced.
///
/// The model reads `content` (and sees `media`); everything else is for the
/// host and the loop's accounting. [`ToolOutput::text`] and
/// [`ToolOutput::error`] cover most tools.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per thing a tool says of its result, each independent, each on the wire"
)]
pub struct ToolOutput {
    /// What the model receives.
    pub content: String,
    /// The call failed; `content` says why to the model.
    #[serde(default)]
    pub is_error: bool,
    /// Canonical envelope for a host's transcript (`{"kind": "text" | "shell" | "file" | "diff" | ...}`;
    /// haest's Write and Edit say what they changed as `{"kind": "diff", "path", "diff"}`,
    /// unified diff hunks numbered by the file's lines); None = a text envelope of `content`.
    /// The model never reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The result as a value of the tool's [`Tool::output_schema`], for a
    /// caller that reads results as data (a Code program gets this in place
    /// of `content`); None = the tool has no such value for this call. The
    /// model never reads it: a direct call's answer is `content`.
    ///
    /// It says what `content` says, and holds nothing `content` does not
    /// show: a hook that reads a result may read only its text (a
    /// `tool.after` hook that redacts), and what it has not seen must not
    /// reach a caller. A tool that cuts its text cuts its value the same
    /// way; haest's own tools do, and haest-mcp holds a server's result to
    /// it. A tool that sets it on an error result
    /// (Bash's non-zero exit) means the call ran and here is what it did; a
    /// wrapper that rewrites `content` rewrites or clears it too. An output
    /// the loop spills to a file loses it: the model reads a preview, and
    /// the data would say more than that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    /// Images / PDFs the model should SEE, not read about.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::messages::known_media"
    )]
    pub media: Vec<MediaPart>,
    /// What the tool itself spent (an image model's bill): added to the turn's cost AND charged to the ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// Spend an agent the tool ran already charged itself (a subagent's model
    /// calls): added to the turn's cost so the turn cap sees it, never charged twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_cost_usd: Option<f64>,
    /// The tool already fit `content` to its own budget: the generic spill must not touch it.
    /// Otherwise `content` over [`MAX_TOOL_OUTPUT`]
    /// characters goes to a file and the model gets a preview.
    #[serde(default)]
    pub sized: bool,
    /// The finished call's title for a host's display, when only the outcome can
    /// tell ("Notified you: X", "Took you to X"); None = the host's own title for
    /// the call. The model never sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// In a durable run ([`crate::run`]): the call waits, and the turn with
    /// it ([`ToolOutput::waiting`]). Its result does not land: the turn ends
    /// [`Waiting`](crate::StopReason::Waiting) with the call still open, and
    /// a resumed run answers it from what the tool recorded
    /// ([`Tool::on_resume_call`]). `content` says what it waits for; the
    /// model does not read it. Outside a durable run the call is answered
    /// with an error: the turn cannot wait.
    #[serde(default, skip_serializing_if = "is_false")]
    pub waits: bool,
    /// EXPERIMENTAL. In a durable run a host suspended while the call ran
    /// ([`AgentControl::suspend`](crate::AgentControl::suspend)): its result
    /// does not land, as after a kill, so the resumed run asks its tool
    /// again ([`Tool::on_resume_call`]). For a call whose tool keeps what
    /// it did and can go on with it (a subagent cut off with its caller, its
    /// own run kept). Anywhere else, the human's interrupt included, the
    /// result lands as any result does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_if_suspended: bool,
}

impl ToolOutput {
    /// A successful result: `content` for the model, nothing else.
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Default::default()
        }
    }
    /// A failed result: `content` tells the model what went wrong.
    ///
    /// The model reads `content` as is, as it would a [`ToolError::Input`].
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            ..Default::default()
        }
    }

    /// The call waits, and its turn with it ([`ToolOutput::waits`]):
    /// `content` says what for.
    ///
    /// ```
    /// use haest_core::ToolOutput;
    ///
    /// let out = ToolOutput::waiting("until the deploy is done");
    /// assert!(out.waits && !out.is_error);
    /// ```
    pub fn waiting(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            waits: true,
            ..Default::default()
        }
    }

    /// The same output with `result` as the host's envelope.
    #[must_use]
    pub fn with_result(mut self, result: Value) -> Self {
        self.result = Some(result);
        self
    }
    /// The same output with `structured` as its value of the tool's
    /// [`Tool::output_schema`].
    ///
    /// ```
    /// use haest_core::ToolOutput;
    /// use serde_json::json;
    ///
    /// let out = ToolOutput::text("3 files").with_structured(json!({"count": 3}));
    /// assert_eq!(out.structured, Some(json!({"count": 3})));
    /// assert_eq!(out.content, "3 files", "the model still reads the text");
    /// ```
    #[must_use]
    pub fn with_structured(mut self, structured: Value) -> Self {
        self.structured = Some(structured);
        self
    }
    /// The same output with `title` as the host's title for the finished call.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
    /// EXPERIMENTAL: the same output, left with no result when its durable
    /// run was suspended while the call ran (`open`:
    /// [`ToolOutput::open_if_suspended`]).
    ///
    /// ```
    /// use haest_core::ToolOutput;
    ///
    /// let out = ToolOutput::text("(cut short)").with_open_if_suspended(true);
    /// assert!(out.open_if_suspended);
    /// ```
    #[must_use]
    pub fn with_open_if_suspended(mut self, open: bool) -> Self {
        self.open_if_suspended = open;
        self
    }
}
