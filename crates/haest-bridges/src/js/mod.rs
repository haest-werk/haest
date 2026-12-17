//! FILE MODS: a `.js` or `.ts` file whose default export receives the `haest`
//! API, run in embedded QuickJS on haest-code's engine (the Code tool's) --
//! one engine and one thread per file:
//!
//! ```js
//! export default function (haest) {
//!   haest.on('tool.before', call =>
//!     call.name === 'Bash' && /rm -rf \//.test(String(call.input.command))
//!       ? { deny: 'not on my watch' } : undefined)
//! }
//! ```
//!
//! `haest.cwd`, `haest.workspace`, `haest.on(event, fn)`, `haest.tool(t)`,
//! `haest.removeTool(name)`, `haest.disableTool(name)`,
//! `haest.enableTool(name)`, `haest.command(name, run)`,
//! `haest.ask(req, ctx.signal)` (a promise of 'allow' | 'deny') and
//! `haest.notice(text)`. The events are haest-mods' list (`ModEvent`),
//! handed to the JavaScript half (bootstrap.js) at load. Handlers of
//! `tool.before`, `tool.after` and a tool's `execute` get
//! `ctx = { cwd, toolCallId, subagent?, signal }`, and every event's handler gets the
//! session the conversation is on, as a `HookSet` binding does. `.ts` is
//! type-stripped first. There
//! is no `node:` API, no `import`, no timer, no network and no file access:
//! a mod reaches the world through the `haest` API alone.
//!
//! A conversation's mod files, found in its mod directories and reloaded
//! as they change, are one mod: [`ModFiles`] (files.rs).

mod channel;
#[cfg(test)]
mod deadline_tests;
#[cfg(test)]
mod engine_tests;
mod files;
mod handlers;
mod load;
#[cfg(test)]
mod loop_tests;
#[cfg(test)]
mod order_tests;
mod outbox;
#[cfg(test)]
mod protocol_tests;
mod returns;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod tests;
mod thread;
mod tool;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{
    Agent, AssistantMessage, LiveTools, ToolRef, Tools, TurnOutcome,
    error::BoxError,
    tool::{ToolContext, ToolOutput, ToolSource},
};
use haest_mods::{
    __private::fold, Before, CommandHelp, Event, Mod, ModEnv, ModToolCall, Step, TurnEnd,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use channel::{JsMeta, JsThread, ToolChange};
pub use files::{ModFileOptions, ModFiles};
use handlers::JsHandlers;
pub use load::ModLoadError;
use returns::text_of;
use tool::JsTool;

/// One loaded mod file: a `.js` or `.ts` ES module run in embedded QuickJS,
/// whose default export receives the `haest` API.
///
/// ```js
/// export default function (haest) {
///   haest.on('tool.before', call =>
///     call.name === 'Bash' && /rm -rf \//.test(String(call.input.command))
///       ? { deny: 'not on my watch' } : undefined)
/// }
/// ```
///
/// # The `haest` API
///
/// | Member | What |
/// |---|---|
/// | `haest.cwd` | the conversation's working directory |
/// | `haest.workspace` | `'sandbox'`, `'real'` or `'shut'` |
/// | `haest.on(event, fn)` | hook one of the events below; any other name throws |
/// | `haest.tool(t)` | add a tool: `{ name, execute(input, ctx) }`, and optionally `description`, `parameters` (a JSON Schema), `kind`, `readOnly`; a second tool of the same name replaces the first where it stands |
/// | `haest.removeTool(name)` | drop a tool this mod added; true when it had one of that name. Another's tool is not this mod's to remove: hide it |
/// | `haest.disableTool(name)` | hide any tool, the host's, an MCP server's or a mod's: neither offered to the model nor run ([`Mod::disabled_tools`]) |
/// | `haest.enableTool(name)` | show a hidden tool again, as it was, where it was |
/// | `haest.command(name, run)` | add a slash command (a leading `/` is dropped): `run(args)` returns text for the model, or nothing |
/// | `haest.ask(req, ctx.signal)` | a promise of `'allow'` or `'deny'` from the human; `req` is an [`ApprovalRequest`](haest_mods::ApprovalRequest) in camelCase, and with `ctx.signal` the ask ends as a deny when that call is interrupted |
/// | `haest.notice(text)` | a line the human sees |
///
/// What each event's handler gets and may return:
///
/// | Event | Called with | Returns |
/// |---|---|---|
/// | `tool.before` | `call`, `ctx`, `session` | `{ deny: reason }` refuses, `{ input: {...} }` replaces the input for the handlers after it; an answer with neither passes, and a `deny` that is not text or an `input` that is not an object fails |
/// | `tool.after` | `call`, `output`, `ctx`, `session` | a new output (`{ content, isError }`), or nothing to keep it |
/// | `prompt.submit` | `text`, `session` | the new text, or nothing |
/// | `system.prompt` | `session` | text to append, or nothing (`undefined`, `null` or `false`, so `cond && 'text'` works) |
/// | `model.before` | the agent, `lastMessage`, `session` | `{ stop: reason }` ends the turn, `{ steer: text }` steers it, `{ compact: true }` or `{ compact: { instructions } }` compacts it first; an answer with none of these passes, and one whose `stop` or `steer` is not text, or whose `compact` is neither, fails |
/// | `model.after` | the agent, `answer`, `session` | `{ stop: reason }` ends the turn and its calls do not run, `{ steer: text }` steers it; an answer with neither passes, and one whose `stop` or `steer` is not text fails |
/// | `turn.end` | the agent, `stopReason`, `error`, `answer`, `continued`, `session` | `{ continue: text }` keeps the turn going with `text`, `{ compact: ... }` compacts it as it ends; an answer with neither passes, and one whose `continue` is not text, or whose `compact` is neither `true` nor `{ instructions }`, fails |
///
/// "The agent" is one object's fields, the same in every loop event
/// ([`AgentView`](haest_mods::AgentView)): `modelSpec`, `effort`,
/// `historyLength`, `contextTokens` (what the last answer's request held)
/// and `contextWindow` (`null` when the host does not know it). A loop
/// event's handler gets that one object, its own fields and `session`
/// among them (`turn.session`); the other events' handlers get their
/// payload's fields as arguments, in the order above, `session` last.
///
/// `session` is the session the conversation is on as the event began,
/// `{ id, transcriptPath }` ([`SessionView`](haest_mods::SessionView)), as
/// its host names it on the [`ModEnv`] (`with_session`, and `set_session`
/// when the human's /clear starts a new one). It is `undefined` when the
/// host names none, and `transcriptPath` is when the host keeps no
/// transcript.
///
/// What a handler gets is its event's payload and what it returns is read
/// as its event's decision, the types [`Event`] ties together
/// ([haest-mods' docs](haest_mods) list them): a [`Hook`](haest_mods::Hook)
/// in Rust or in another process gets and answers the same, `session`
/// included.
/// `call` is a [`ModToolCall`] and `output` a tool output, both in camelCase.
/// `ctx` is `{ cwd, toolCallId, subagent?, signal }` (`subagent`: a
/// subagent's call's, which `haest.ask(req, ctx.signal)` names when `req`
/// names none); a tool's `execute` gets it too,
/// and returns a string or `{ content, isError }`. `lastMessage` and
/// `answer` are messages as a session file writes them, less media bytes,
/// thinking signatures and provider state; the loop events never see the
/// whole history. `continued` is true once a `turn.end` answer has kept
/// this turn going: a handler that keeps a turn going once checks it.
///
/// Each handler is asked on its own, and what it returns is read by
/// haest-mods' one decoder, the one a shell or HTTP hook's answer goes
/// through: a key whose value is `null` counts as absent (`{ deny: null }`
/// passes), and a value of the wrong type (`{ stop: false }`,
/// `{ steer: 42 }`, `{ compact: 'yes' }`, a number from `prompt.submit`) is
/// that handler's failure, never turned into text. `system.prompt`'s
/// `false` is nothing, as `compact: false` is. Several handlers of one
/// event run in the order they were added, by the rules a
/// [`HookSet`](haest_mods::HookSet)'s bindings run by: the next one sees the
/// input, output or text the one before it left, and none is asked after
/// the first deny, stop or continue. A loop event's steers are all kept and
/// its first compact counts. `tool.before`, `tool.after`, the loop events,
/// `execute` and commands may be async (an interrupt stops the wait);
/// `prompt.submit` and `system.prompt` must answer at once (a returned
/// promise is an error). A handler that throws, or answers what its event
/// does not take, is a failed event ([`Mods`](haest_mods::Mods) says what
/// that means): what the mod's handlers before it decided is dropped, and
/// the ones after it are not asked.
///
/// # What a mod file cannot do
///
/// There is no `node:` API, no `import`, no timer, no network and no file
/// access: a mod reaches the world through the `haest` API alone. Each file
/// has its own QuickJS engine on its own thread, so mods share nothing; it
/// is the engine the Code tool runs on, held to the same caps type,
/// [`VmCaps`](crate::VmCaps). By default
/// ([`VmCaps::mod_file`](crate::VmCaps::mod_file)) the engine has 128 MiB of
/// memory, code that runs 10 s without a pause (awaiting does not count) is
/// stopped (every call into the mod in flight then fails, and the next call
/// runs as usual), and the default export must return within 30 s. A host
/// sets other caps with [`JsMod::load_with`] or
/// [`ModFileOptions::with_caps`].
///
/// The thread stops when the `JsMod` and every tool it added are dropped.
pub struct JsMod {
    name: String,
    thread: Arc<JsThread>,
    meta: Arc<Mutex<JsMeta>>,
    /// The tools it added, in the order it added them.
    tools: LiveTools,
}

impl std::fmt::Debug for JsMod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsMod")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl JsMod {
    /// The mod's handlers on `E`, as it has them now, asked under `cancel`.
    fn handlers<'a, E: Event>(
        &'a self,
        cancel: Option<&'a CancellationToken>,
    ) -> JsHandlers<'a, E> {
        JsHandlers::new(&self.thread, &self.meta, cancel)
    }
}

/// Every method is named, so an event `Mod` gains fails the gates here
/// until it has its twin in a mod file (haest-mods' events, bootstrap.js).
#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl Mod for JsMod {
    fn name(&self) -> &str {
        &self.name
    }

    /// A mod file never judges a call after the others.
    fn is_gate(&self) -> bool {
        false
    }

    async fn tool_before(
        &self,
        call: &ModToolCall,
        ctx: &ToolContext,
        haest: &ModEnv,
    ) -> Result<Before, BoxError> {
        fold::tool_before(&self.handlers(Some(ctx.cancel())), call, ctx, haest).await
    }

    async fn tool_after(
        &self,
        call: &ModToolCall,
        output: &ToolOutput,
        ctx: &ToolContext,
        haest: &ModEnv,
    ) -> Result<Option<ToolOutput>, BoxError> {
        let handlers = self.handlers(Some(ctx.cancel()));
        fold::tool_after(&handlers, call, output, ctx, haest).await
    }

    async fn prompt_submit(&self, text: &str, haest: &ModEnv) -> Result<Option<String>, BoxError> {
        fold::prompt_submit(&self.handlers(None), text, haest).await
    }

    async fn system_prompt(&self, haest: &ModEnv) -> Result<Option<String>, BoxError> {
        fold::system_prompt(&self.handlers(None), haest).await
    }

    async fn model_before(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
        haest: &ModEnv,
    ) -> Result<Step, BoxError> {
        fold::model_before(&self.handlers(Some(cancel)), agent, cancel, haest).await?
    }

    async fn model_after(
        &self,
        agent: &mut Agent,
        answer: &AssistantMessage,
        cancel: &CancellationToken,
        haest: &ModEnv,
    ) -> Result<Step, BoxError> {
        fold::model_after(&self.handlers(Some(cancel)), agent, answer, haest).await
    }

    async fn turn_end(
        &self,
        agent: &mut Agent,
        outcome: &TurnOutcome,
        cancel: &CancellationToken,
        haest: &ModEnv,
    ) -> Result<TurnEnd, BoxError> {
        let handlers = self.handlers(Some(cancel));
        fold::turn_end(&handlers, agent, outcome, cancel, haest).await?
    }

    /// A JS mod adds its tools for every agent ([`tools`](Mod::tools)):
    /// none for main alone.
    fn main_tools(&self) -> Tools {
        Tools::new()
    }

    /// The tools as the mod left them: what it added or replaced since the
    /// last look goes into its [`LiveTools`] first, in the order it did it.
    fn tools(&self) -> Tools {
        let mut meta = JsMeta::lock(&self.meta);
        for change in meta.tool_changes.drain(..) {
            match change {
                ToolChange::Set(m) => {
                    let tool = JsTool::new(m, self.thread.clone());
                    self.tools.set_tool(ToolRef::new(tool));
                }
                ToolChange::Remove(name) => {
                    self.tools.remove_tool(&name);
                }
            }
        }
        drop(meta);
        self.tools.tools()
    }

    fn disabled_tools(&self) -> Vec<String> {
        JsMeta::lock(&self.meta).disabled.clone()
    }

    fn commands(&self) -> Vec<String> {
        JsMeta::lock(&self.meta).commands.clone()
    }

    /// A mod file registers a command by name alone: it says nothing of it.
    fn command_help(&self, _name: &str) -> Option<CommandHelp> {
        None
    }

    async fn command(
        &self,
        name: &str,
        args: &str,
        _haest: &ModEnv,
    ) -> Result<Option<String>, BoxError> {
        let payload = json!({ "name": name, "args": args });
        let v = self.thread.call("command", payload, None).await?;
        text_of(v, "command")
    }
}
