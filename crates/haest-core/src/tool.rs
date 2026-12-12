//! The tool contract every haest tool implements.
//!
//! Tools are provider-neutral: the parameter schema is plain JSON Schema, and a
//! tool reports both what the MODEL sees (`content`) and an optional canonical
//! result envelope a host renders (`result`). Each tool states its canonical
//! `kind` itself ("file.read", "shell.exec", ...), so no host has to guess.
//!
//! PLUG POINT: implement [`Tool`] to add a tool; implement [`ToolServices`] to receive
//! what tools publish, report and log. A [`ToolSource`] (a [`Tools`] list is
//! one, [`LiveTools`] one the host changes while the conversation runs)
//! hands an agent its tools through
//! [`AgentDeps::tools`](crate::AgentDeps::tools). The loop holds each tool
//! by a [`ToolRef`].
//!
//! The loop gives every call a [`ToolContext`] (working directory, cancel
//! token, workspace, the host's services) and turns whatever comes back, an
//! error or a panic included, into exactly one result in history. The
//! `req_*` / `opt_*` helpers read arguments the way models actually send them,
//! and [`slug`] makes a name (a file's, an id) from free text.

mod args;
mod context;
mod error;
mod list;
mod live;
mod output;
mod resume;
#[cfg(test)]
mod tests;
mod truncate;
mod wrap;

use async_trait::async_trait;
use serde_json::{Map, Value};

pub use args::{input, opt_bool, opt_count, opt_num, opt_str, req_num, req_str, spelled};
pub use context::ToolContext;
pub use error::ToolError;
pub use list::Tools;
pub use live::LiveTools;
pub use output::ToolOutput;
pub use resume::{Attempt, OnResume, ResumeCall};
pub use truncate::{TRUNCATE_CHARS, truncate_middle};
pub use wrap::{ToolOverride, ToolWrapper};

pub use crate::slug::slug;

use crate::{
    messages::ToolCall,
    run::{RecordError, ToolRecord},
};

/// A tool call's arguments: a JSON object.
pub type JsonMap = Map<String, Value>;

/// A tool call made by another tool (call `parent_id`): a transcript row of its own, not a model turn.
///
/// Reported through [`ToolServices::on_inner_call`]: a `Start`, then an `End`
/// with the same call.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum InnerCallEvent {
    /// The inner call is about to run.
    Start {
        /// The id of the tool call that made it.
        parent_id: String,
        /// The inner call.
        call: ToolCall,
    },
    /// The inner call finished.
    End {
        /// The id of the tool call that made it.
        parent_id: String,
        /// The inner call.
        call: ToolCall,
        /// What it produced.
        output: ToolOutput,
        /// How long it ran.
        duration_ms: u64,
    },
}

/// What the host offers every tool. All optional: the defaults do nothing.
///
/// Set it with [`SharedDeps::with_services`](crate::SharedDeps::with_services);
/// a tool reaches it through [`ToolContext::services`]. [`NoServices`]
/// offers nothing.
#[async_trait]
pub trait ToolServices: Send + Sync {
    /// Put bytes where the host's transcript can show them; the URL, or None.
    async fn publish(&self, _data: Vec<u8>, _media_type: &str) -> Option<String> {
        None
    }
    /// A tool that runs OTHER tools (Code) reports each one here, so the human sees it.
    fn on_inner_call(&self, _ev: InnerCallEvent) {}
    /// A line for haest's diagnostic log (what it does under the hood),
    /// which the human need not see. Default: dropped.
    fn debug(&self, _message: &str) {}
}

crate::plug_ref! {
    /// A [`ToolServices`], shared: what [`SharedDeps::services`](crate::SharedDeps::services)
    /// and every [`ToolContext`] hold.
    pub struct ToolServicesRef(dyn ToolServices);
}

/// Services that offer nothing: publish returns no URL, the rest is dropped.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoServices;

impl ToolServices for NoServices {}

/// A tool the model can call.
///
/// Implement it with `#[async_trait]` (from the `async-trait` crate) and hand
/// the tool to an agent through a [`ToolSource`]. The model sees `name`,
/// `description` and `parameters`; the host sees `kind` and
/// `canonical_input`.
///
/// # Examples
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::{JsonMap, ShutWorkspace, Tool, ToolContext, ToolError, ToolOutput, req_num, tool};
/// use serde_json::{Value, json};
///
/// /// Adds two numbers.
/// struct Add;
///
/// #[async_trait]
/// impl Tool for Add {
///     fn name(&self) -> &str {
///         "Add"
///     }
///     fn description(&self) -> String {
///         "Add two numbers.".into()
///     }
///     fn parameters(&self) -> Value {
///         json!({
///             "type": "object",
///             "properties": {"a": {"type": "number"}, "b": {"type": "number"}},
///             "required": ["a", "b"]
///         })
///     }
///     fn kind(&self) -> &str {
///         "math.add"
///     }
///     fn read_only(&self) -> bool {
///         true // it changes nothing, so calls may run in parallel
///     }
///     async fn execute(&self, input: JsonMap, _ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
///         let (a, b) = (req_num(&input, "a")?, req_num(&input, "b")?);
///         Ok(ToolOutput::text((a + b).to_string()))
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// // Outside the loop: a context of its own. The loop builds one per call.
/// let ctx = ToolContext::new("/", ShutWorkspace);
/// let input = tool::input(json!({"a": 2, "b": "3"}))?; // models send numbers as strings too
/// let out = Add.execute(input, &ctx).await?;
/// assert_eq!(out.content, "5");
/// # Ok(())
/// # }
/// ```
#[async_trait]
pub trait Tool: Send + Sync {
    /// The name the model calls it by. A [`Tools`] list holds one tool per
    /// name: a tool added under a name already listed replaces that one.
    fn name(&self) -> &str;
    /// What the tool does and when to use it, for the model.
    fn description(&self) -> String;
    /// One line for the system prompt's tool guide: how to use this tool
    /// well beside the others (`Use Edit for changes to existing files`).
    /// The guide lists the line of every tool a call advertises, in the
    /// list's order ([`tool_guide`](crate::context::tool_guide)). None, the
    /// default, says nothing: the description is enough.
    fn prompt_guide(&self) -> Option<String> {
        None
    }
    /// JSON Schema of the input object.
    fn parameters(&self) -> Value;
    /// JSON Schema of [`ToolOutput::structured`], the result as data, for a
    /// tool that hands one back. None, the default: the result is its text.
    ///
    /// The model never reads it; a caller that reads results as data does
    /// (a Code program's call resolves to the structured value, and its
    /// listing shows this schema as the call's result type).
    fn output_schema(&self) -> Option<Value> {
        None
    }
    /// What a program that calls this tool reads about it (a Code program's
    /// `describe()` and listing); default [`description`](Self::description).
    ///
    /// A tool that lifts a cap for a program's call
    /// ([`ToolContext::is_program`]) says so here, in place of the cap the
    /// model's own calls have.
    fn program_description(&self) -> String {
        self.description()
    }
    /// JSON Schema of the input as a program that calls this tool reads it
    /// (a Code program's listing and `describe()`); default
    /// [`parameters`](Self::parameters).
    ///
    /// A tool leaves out here a field that does nothing for a program's
    /// call. Only what a program reads changes: a call that carries the
    /// field is taken as before. A tool may also add a field only a
    /// program passes (Agent's `schema`): a program's call may carry it,
    /// and the tool reads it only when [`ToolContext::is_program`] says so.
    fn program_parameters(&self) -> Value {
        self.parameters()
    }
    /// Canonical kind, e.g. "file.read" or "mcp.server.tool".
    fn kind(&self) -> &str;
    /// Touches nothing another call could see (no writes, no side effects): may run in parallel.
    ///
    /// Consecutive read-only calls of one model response run at the same
    /// time; any other call runs alone.
    fn read_only(&self) -> bool {
        false
    }
    /// Its call puts a question or a dialog in front of the human, whose
    /// answer arrives later as the person's next input, not as this call's
    /// result (a dialog that opens and returns at once). A reply with no
    /// tool call right after such a call asked and waits: it gets no quiet
    /// nudge (T142, PLAN D101). A tool that asks and waits inside its own
    /// call (an approval) is not interactive: its answer is its result.
    /// Default false.
    fn interactive(&self) -> bool {
        false
    }
    /// A program's calls of this tool may run together with its other
    /// calls (a Code program's `Promise.all`), though it is not
    /// [`read_only`](Self::read_only): each call is work of its own that
    /// another call does not wait on (a subagent's turn). Default
    /// [`read_only`](Self::read_only).
    ///
    /// A read-only tool always runs together with the program's other
    /// calls, whatever this says: the flag is read only for a tool that is
    /// not read-only.
    ///
    /// Only a program's calls read it: the agent loop runs one model
    /// response's calls together by `read_only` alone. A call that is not
    /// read-only stays one with side effects (a durable run records it
    /// before it starts); this changes only whether it waits for the
    /// program's other calls. A tool that says true while it writes files
    /// lets two of its calls write the same file at once.
    ///
    /// EXPERIMENTAL, a durable run: a program whose calls all run together
    /// or only read is run again on resume, each such call handed to
    /// [`on_resume_call`](Self::on_resume_call); a call that failed and
    /// recorded nothing of its own runs again unless that answers it (see
    /// there).
    fn runs_together(&self) -> bool {
        self.read_only()
    }
    /// What a resumed durable run ([`crate::run`]) does with a call of this
    /// tool that may have run before the stop: it started, and its result
    /// never landed.
    ///
    /// The default: a read-only tool runs again ([`OnResume::Rerun`]), any
    /// other is answered as interrupted ([`OnResume::Report`]). Only durable
    /// runs ask; a plain turn never does.
    fn on_resume(&self) -> OnResume {
        if self.read_only() {
            OnResume::Rerun
        } else {
            OnResume::Report
        }
    }
    /// What a resumed durable run does with `call`, a call of this tool
    /// that may have run before the stop, given what the call recorded of
    /// its own state ([`ToolContext::record`]), oldest first (empty when it
    /// recorded nothing). With them, in the order written, come the records
    /// of the calls it made itself, if it did (ids `<call id>.<n>`, in its
    /// run: [`ToolContext::with_durable_run_of`]); [`ToolRecord::call_id`]
    /// tells them apart. A call that makes none gets its own alone.
    ///
    /// The default: [`Self::on_resume`]. A tool that records its progress
    /// decides from it: run again, report, look up, or answer with what its
    /// records say ([`ResumeCall::Answer`]).
    ///
    /// A call a Code program made is asked about twice: once before the
    /// program is run again, to learn whether it can be (with the call's
    /// id and name and an EMPTY input: a program's inputs are not on
    /// record), and again, with its input, when the program makes it.
    /// Decide from the records, not from the input.
    ///
    /// EXPERIMENTAL: for one call a Code program made, "report it"
    /// ([`ResumeCall::Report`], the default) is not what happens. A call
    /// of a tool that [`runs_together`](Self::runs_together) which ended
    /// failed and recorded nothing of its own is taken for one refused
    /// before it started anything, and a replay runs it again as a new
    /// call. A tool of a host's own that keeps no records and failed part
    /// way is so run again. To have such a call reported, record before
    /// the work starts ([`ToolContext::record`]).
    ///
    /// # Errors
    ///
    /// A record the tool cannot read ([`ToolRecord::read`]: an older
    /// format, say): the call is answered as interrupted, with why. A
    /// resume never fails on one.
    fn on_resume_call(
        &self,
        call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let _ = (call, records);
        Ok(self.on_resume().into())
    }
    /// Canonical input shape for a host's transcript. Defaults to the raw input.
    /// The loop tells it with the tool's kind: [`LoopEvent::ToolCallShown`](crate::LoopEvent::ToolCallShown).
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        input.clone()
    }
    /// Run one call with the model's arguments.
    ///
    /// The model reads the returned [`ToolOutput`]. A result longer than
    /// [`MAX_TOOL_OUTPUT`] characters goes
    /// to a file and the model gets a preview, unless [`ToolOutput::sized`] is set.
    ///
    /// # Errors
    ///
    /// [`ToolError::Input`] for a call the model can fix (its message goes
    /// back verbatim), [`ToolError::Failed`] for anything else. Either way the
    /// model gets an error result and the turn goes on; a panic is answered
    /// the same way, as a failure.
    ///
    /// # Cancellation
    ///
    /// The loop does not interrupt a running call: a tool that runs for long
    /// watches [`ToolContext::cancel`] and returns when it fires.
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError>;
}

crate::plug_ref! {
    /// A [`Tool`], shared: how a [`Tools`] list and the loop hold one.
    /// Built from the tool itself, or from an `Arc` of one.
    pub struct ToolRef(dyn Tool);
    debug(tool, f) {
        f.debug_tuple("ToolRef").field(&tool.name()).finish()
    }
}

/// Where the loop gets its tools, asked again before every model call (deferred
/// tools and MCP servers change the list mid-conversation).
///
/// A [`Tools`] list is a fixed one, every tool advertised; [`LiveTools`] is
/// one the host changes while the conversation runs.
pub trait ToolSource: Send + Sync {
    /// The tools the next model call advertises.
    fn tools(&self) -> Tools;
    /// The tools a call may run: the advertised ones, plus any the source keeps
    /// back (a deferred tool the model calls by name runs instead of failing).
    fn callable(&self) -> Tools {
        self.tools()
    }
}

crate::plug_ref! {
    /// A [`ToolSource`], shared: what [`AgentDeps::tools`](crate::AgentDeps::tools) holds.
    pub struct ToolSourceRef(dyn ToolSource);
}

/// The most any one tool result may put into the model's context (~5k
/// tokens), in characters. A longer result goes to a file and the model gets
/// a preview, unless the tool set [`ToolOutput::sized`].
pub const MAX_TOOL_OUTPUT: usize = 20_000;
