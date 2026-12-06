//! One model call whose answer must be whole text: the compaction summary's
//! and a side question's ([`ask_text`]).

use std::fmt;

use tokio_util::sync::CancellationToken;

use crate::{
    deps::AgentHooks,
    messages::{AssistantMessage, StopReason, Usage},
    provider::{ProviderEvent, ProviderRequest, ResolvedModel, clamped_warning},
};

/// Why a reply is not a whole text answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoText {
    /// The call was cancelled, or the run was meanwhile.
    Cancelled,
    /// The reply called a tool.
    CalledATool,
    /// The reply was cut off at its token limit.
    CutOff,
    /// The model refused.
    Refused,
    /// The reply waited.
    Waited,
    /// The call failed: the provider's words.
    Failed(String),
    /// The reply said nothing.
    Empty,
}

impl fmt::Display for NoText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "cancelled",
            Self::CalledATool => "the reply called a tool",
            Self::CutOff => "the reply was cut off at its token limit",
            Self::Refused => "the model refused",
            Self::Waited => "the reply waited",
            Self::Failed(message) => message,
            Self::Empty => "empty response",
        })
    }
}

/// One call: what it cost, and its text if the reply is whole, else why not.
pub(crate) struct TextReply {
    pub(crate) text: Result<String, NoText>,
    pub(crate) usage: Usage,
}

/// What a reply that called a tool is. No call is run either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolCalls {
    /// A fragment, its text included: "let me check X first" is no summary.
    Fragment,
    /// Its text is the answer, when it has some: a side question's model
    /// sees the conversation's tools and may call one anyway.
    KeepText,
}

/// The reply's text, if it is whole: the call ended on its own, said
/// something, and the run was not cancelled meanwhile. Anything else (a
/// stream that died, a reply cut off or cancelled part way) is a fragment;
/// so is a reply that called a tool, unless `calls` keeps its text.
fn whole_text(
    msg: &AssistantMessage,
    calls: ToolCalls,
    cancel: &CancellationToken,
) -> Result<String, NoText> {
    let called_a_tool = msg.tool_calls().next().is_some();
    let kept = calls == ToolCalls::KeepText && !msg.text().trim().is_empty();
    let why = match msg.stop_reason {
        _ if cancel.is_cancelled() => Some(NoText::Cancelled),
        StopReason::EndTurn if !called_a_tool => None,
        StopReason::EndTurn | StopReason::ToolUse if kept => None,
        StopReason::EndTurn | StopReason::ToolUse => Some(NoText::CalledATool),
        StopReason::MaxTokens => Some(NoText::CutOff),
        StopReason::Refusal => Some(NoText::Refused),
        StopReason::Aborted => Some(NoText::Cancelled),
        StopReason::Waiting => Some(NoText::Waited),
        StopReason::Error => Some(NoText::Failed(
            (msg.error_message.as_deref())
                .unwrap_or("the provider failed")
                .to_string(),
        )),
    };
    if let Some(why) = why {
        return Err(why);
    }
    let text = msg.text().trim().to_string();
    if text.is_empty() {
        return Err(NoText::Empty);
    }
    Ok(text)
}

/// `req` to `model`, and its reply as whole text or why not, a tool it
/// called being what `calls` says. A call the provider sent again at a
/// lower output cap is a warning to the human, through `hooks`.
pub(crate) async fn ask_text(
    model: &ResolvedModel,
    req: ProviderRequest,
    calls: ToolCalls,
    hooks: &dyn AgentHooks,
) -> TextReply {
    let cancel = req.cancel.clone();
    let msg = model
        .complete_streaming(req, |ev| {
            if let ProviderEvent::MaxTokensClamped { from, to } = ev {
                hooks.on_warning(&clamped_warning(from, to));
            }
        })
        .await;
    TextReply {
        text: whole_text(&msg, calls, &cancel),
        usage: msg.usage,
    }
}
