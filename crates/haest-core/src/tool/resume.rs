//! [`OnResume`]: what a resumed durable run does with a call of a tool;
//! [`ResumeCall`]: what it does with one call, from that call's records;
//! [`Attempt`]: which run of a call a tool is in.

use super::ToolOutput;
#[cfg(doc)]
use super::{Tool, ToolContext};

/// What a resumed durable run ([`crate::run`]) does with a call that may have
/// run before the stop ([`Tool::on_resume`]).
///
/// # Examples
///
/// A tool that sends a payment hands the API its effect key, so running it
/// again is safe; on resume it asks instead:
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, tool::OnResume};
/// use serde_json::{Value, json};
///
/// struct Pay;
///
/// #[async_trait]
/// impl Tool for Pay {
///     fn name(&self) -> &str { "Pay" }
///     fn description(&self) -> String { "Send a payment.".into() }
///     fn parameters(&self) -> Value { json!({"type": "object"}) }
///     fn kind(&self) -> &str { "payment.send" }
///     fn on_resume(&self) -> OnResume {
///         OnResume::Lookup
///     }
///     async fn execute(&self, _input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
///         let key = ctx.effect_key().map(|k| k.to_string()).unwrap_or_default();
///         if ctx.resumed() {
///             // Ask the payment API what happened under `key`.
///             return Ok(ToolOutput::text(format!("looked up {key}")));
///         }
///         // Send it with `key` as the API's idempotency key.
///         Ok(ToolOutput::text(format!("sent {key}")))
///     }
/// }
///
/// assert_eq!(Pay.on_resume(), OnResume::Lookup);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnResume {
    /// Running it again is safe (a read, a Write of the same bytes): it runs
    /// again, with [`ToolContext::resumed`] set.
    Rerun,
    /// It is answered as interrupted: it may or may not have run. What every
    /// call without a result got before durable runs.
    Report,
    /// The tool can find out what happened: it runs again with
    /// [`ToolContext::resumed`] set and the same
    /// [`effect key`](ToolContext::effect_key), and asks its backend.
    Lookup,
}

/// What a resumed durable run does with one call that may have run before
/// the stop, decided from the records the call wrote
/// ([`Tool::on_resume_call`]): [`OnResume`]'s three, or an answer of the
/// tool's own.
///
/// # Examples
///
/// ```
/// use haest_core::{ToolOutput, tool::{OnResume, ResumeCall}};
///
/// assert!(matches!(ResumeCall::from(OnResume::Report), ResumeCall::Report));
/// let told = ResumeCall::Answer(ToolOutput::text("sent before the stop"));
/// assert!(matches!(told, ResumeCall::Answer(_)));
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum ResumeCall {
    /// It runs again, with [`ToolContext::resumed`] set ([`OnResume::Rerun`]).
    Rerun,
    /// It is answered as interrupted ([`OnResume::Report`]).
    Report,
    /// It runs again to find out what happened ([`OnResume::Lookup`]).
    Lookup,
    /// It is answered with this, and does not run: what the tool's records
    /// say happened.
    Answer(ToolOutput),
}

impl From<OnResume> for ResumeCall {
    fn from(how: OnResume) -> Self {
        match how {
            OnResume::Rerun => Self::Rerun,
            OnResume::Report => Self::Report,
            OnResume::Lookup => Self::Lookup,
        }
    }
}

/// Which run of a tool call this is ([`ToolContext::attempt`]): its first,
/// or a run again after a durable run ([`crate::run`]) resumed.
///
/// # Examples
///
/// ```
/// use haest_core::{ShutWorkspace, ToolContext, tool::Attempt};
///
/// let first = ToolContext::new("/", ShutWorkspace);
/// assert_eq!(first.attempt(), Attempt::First);
/// let again = first.with_attempt(Attempt::Resumed);
/// assert!(again.resumed());
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Attempt {
    /// The call's first run: none of it can have happened yet.
    #[default]
    First,
    /// A resumed durable run runs the call again: it may have run, in whole
    /// or in part, before the run stopped ([`OnResume`]).
    Resumed,
}
