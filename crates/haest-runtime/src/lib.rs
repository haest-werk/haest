//! haest assembled into one conversation: providers, workspace, tools, MCP
//! servers, mods, subagents, the inbox and the session file, behind a host's
//! [`Ui`].
//!
//! A host hands the runtime everything it may use ([`RuntimeInputs`]): the
//! [`Settings`](haest_settings::Settings), the [`World`] (the real disk with
//! the environment a child process gets, or the host's own
//! [`Fs`](haest_core::fs::Fs)), the variables passed on purpose, the provider
//! keys, the custom providers, the MCP servers, OpenRouter's routing and the
//! HTTP client the model calls go through. The runtime reads no file, variable or
//! flag of its own: what is not handed in does not exist for it. haest-config
//! is the opt-in loader that fills these in from haest's files, `HAEST_*`
//! variables and flags, the way the `haest` command does.
//!
//! `haest::runtime` is this crate, behind the facade's `runtime` feature, and
//! the `haest` command is this crate and haest-config behind a terminal.
//! Depend on haest-runtime directly to take the conversation without the
//! facade.
//!
//! # The way in
//!
//! [`build`](fn@build) is the whole conversation behind one [`Ui`] and the host's
//! approval [`Prompter`](haest_mods::Prompter), returned as a [`Runtime`].
//! How it is assembled is the runtime's own: a host reads the parts on the
//! [`Runtime`] and changes them through its methods, but does not put them
//! together. A host that owns some parts itself (its own models, files or
//! tools) builds its agent from haest's crates instead, an
//! `AgentDeps` over its own parts, and picks the built-in tools the settings
//! name with `haest_tools::builtin_tools_where(|t| settings.tools.has(t.as_str()), ..)`:
//! it needs no runtime at all.
//!
//! Every switch in the settings is honoured here, once: a capability they
//! leave off is never built. Trust is the loader's: it lists a project's MCP
//! servers and turns its mods on only in a trusted dir, and the runtime starts
//! what it is handed.
//!
//! # A conversation's life
//!
//! 1. [`build`](fn@build) it. Whatever can fail does so before anything starts: a build
//!    that fails has started no MCP server or mod and left no session file.
//! 2. Run the human's turn with [`Runtime::human_turn`] (the mods may rewrite
//!    the text, and what the inbox's gate held rides in), then every turn the
//!    inbox holds: [`Runtime::next_agent_turn`] until it is None, each run
//!    with [`Runtime::run`]. While a turn runs, what reaches the inbox is
//!    steered into it; every turn ends with the session file flushed.
//! 3. Between turns, make the changes the human asks for:
//!    [`Runtime::set_model_spec`], [`Runtime::set_effort`], [`Runtime::clear`],
//!    [`Runtime::rescan_skills`].
//! 4. At the end, [`Runtime::shut_down`]: the subagents stopped, the
//!    background jobs killed, the MCP servers closed, the session flushed.
//!
//! With feature `session`, a host hands the runtime to haest-session's
//! `start` instead, and the session's driver runs this same life with these
//! same methods (`Runtime` is its `Driven`): peers watch the stream and send
//! input, and [`HubUi`] puts the runtime's lines in that stream.
//!
//! With the `loops` setting on, a loop (`/loop`, `ScheduleWakeup`, the Cron
//! tools) runs as a turn of its own between turns, from the session's idle
//! tick, so it needs feature `session` to run more than once. With feature
//! `durable` and the `durable` setting on, every loop is kept in the session
//! file and a resumed [`build`](fn@build) brings it back (PLAN D107):
//! - A recurring loop that missed runs while no process ran runs once, late,
//!   at the first idle tick, however many runs it missed. Then it keeps its
//!   schedule.
//! - A missed one-shot job is not run. It ends, and the model is told to ask
//!   the human whether to run it now.
//! - A build with `BuildOptions::settles_when_idle` (print mode) brings
//!   every loop back dormant: listed, never run, never waited for.
//!
//! docs/loop.md has the rest.
//!
//! # Examples
//!
//! A whole conversation over a host's own files, behind a host's UI. It
//! reads its instructions from those files and writes its session there, and
//! has no key it was not handed. Nothing here calls a model.
//!
//! ```
//! use std::path::Path;
//!
//! use async_trait::async_trait;
//! use haest_core::fs::{Fs, MemFs};
//! use haest_mods::{ApprovalAnswer, ApprovalRequest, Prompter};
//! use haest_runtime::{BuildOptions, RuntimeInputs, Ui, World, build};
//! use haest_settings::{BuiltinTools, ContextSources, Settings};
//!
//! /// The host's UI: here, lines on stderr.
//! struct Lines;
//!
//! impl Ui for Lines {
//!     fn info(&self, text: &str) {
//!         eprintln!("{text}");
//!     }
//!     fn warn(&self, text: &str) {
//!         eprintln!("warning: {text}");
//!     }
//!     fn error(&self, text: &str) {
//!         eprintln!("error: {text}");
//!     }
//! }
//!
//! /// The host's approvals: there is no human to ask here, so every ask is denied.
//! struct DenyAll;
//!
//! #[async_trait]
//! impl Prompter for DenyAll {
//!     async fn prompt(&self, _: &ApprovalRequest) -> ApprovalAnswer {
//!         ApprovalAnswer::Deny
//!     }
//! }
//!
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), haest_runtime::BuildError> {
//! let files = MemFs::from_files([("/work/AGENTS.md", "Answer in one line.")]);
//! let settings = Settings {
//!     context: ContextSources { agents: true, ..ContextSources::NONE },
//!     tools: BuiltinTools { read: true, grep: true, ..BuiltinTools::NONE },
//!     data_dir: "/data".into(),
//!     ..Settings::bare("/work", "/home/me")
//! };
//! // The default model is OpenRouter's: hand in its key, and no other.
//! let inputs = RuntimeInputs::new(settings, World::files(files)).with_keys(|name: &str| {
//!     (name == "OPENROUTER_API_KEY").then(|| "sk-or-example".to_string())
//! });
//!
//! let rt = build(inputs, Lines, DenyAll, BuildOptions::default()).await?;
//!
//! let deps = rt.agent().deps();
//! let tools: Vec<String> = deps.tools().tools().iter().map(|t| t.name().to_string()).collect();
//! assert_eq!(tools, ["Read", "Grep"]);
//! assert!(deps.system_prompt().system_prompt().await.contains("Answer in one line."));
//!
//! // The session file is in the host's files.
//! rt.hooks().flush().await;
//! let session = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
//! assert!(rt.fs().exists(&session).await);
//! # Ok(())
//! # }
//! ```
//!
//! Running turns, the way a host with an input line does. A turn calls the
//! model, so this is only compiled here.
//!
//! ```no_run
//! use haest_core::{LoopEvent, StopReason, TurnOutcome};
//! use haest_runtime::{Runtime, Ui};
//!
//! /// A turn the human started, then every turn waiting in the inbox; a turn
//! /// that ended in an error or on a cap says why. A text no turn read comes
//! /// back (`input_unread`): the human's, to put back on the input line; a
//! /// waiting turn's, run once more unless the human stopped it.
//! async fn human<U: Ui>(rt: &mut Runtime<U>, text: &str) -> Option<String> {
//!     let mut show = |event: LoopEvent| println!("{event:?}");
//!     let end = rt.human_turn(text, &mut show).await;
//!     say_why(&end);
//!     if end.input_unread {
//!         return Some(text.to_string());
//!     }
//!     // None: nothing waits, or the gate holds it until the human writes again.
//!     // Each arrival, and each of haest's notes, is a message of its own.
//!     while let Some(input) = rt.next_agent_turn() {
//!         let mut end = rt.run(input.clone(), &mut show).await;
//!         if end.input_unread && !rt.agent().control().interrupted() {
//!             end = rt.run(input.clone(), &mut show).await;
//!         }
//!         say_why(&end);
//!         if end.input_unread {
//!             eprintln!("not run: {input:?}");
//!             break;
//!         }
//!     }
//!     None
//! }
//!
//! /// A failure is what failed; a cap's stop text says itself that the turn
//! /// stopped, so it is shown as it is.
//! fn say_why(end: &TurnOutcome) {
//!     match (&end.error, end.stop_reason) {
//!         (Some(why), StopReason::Error) => eprintln!("the turn failed: {why}"),
//!         (Some(_), StopReason::Aborted) | (None, _) => {}
//!         (Some(why), _) => eprintln!("{why}"),
//!     }
//! }
//!
//! /// The host is done: nothing haest started outlives it, and the session is on disk.
//! async fn quit<U: Ui>(rt: &Runtime<U>) {
//!     let stopped = rt.shut_down().await;
//!     println!("stopped {} subagents and {} jobs", stopped.subagents, stopped.jobs);
//! }
//! ```
//!
// Built without its feature, an item the docs link is not there: the link
// goes to docs.rs, which builds every feature.
#![cfg_attr(
    not(feature = "session"),
    doc = concat!(
        "[`HubUi`]: https://docs.rs/haest-runtime/",
        env!("CARGO_PKG_VERSION"),
        "/haest_runtime/struct.HubUi.html"
    )
)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod alias;
mod alias_file;
#[cfg(feature = "session")]
mod aside;
#[cfg(feature = "automations")]
mod automations;
mod build;
mod caps;
mod code;
#[cfg(feature = "session")]
mod command_list;
mod commands;
mod compat;
#[cfg(feature = "durable")]
mod durable;
mod error;
mod fetch_model;
mod hooks;
mod image;
mod inbox;
mod inputs;
#[cfg(feature = "session")]
mod inventory;
mod job_events;
#[cfg_attr(
    not(any(feature = "durable", test)),
    expect(dead_code, reason = "only a resume brings loops back")
)]
mod loops;
mod main_input;
mod mods;
mod parent;
mod prompt;
mod refused;
mod runtime;
mod sandbox;
#[cfg(feature = "session")]
mod session;
mod sessions;
mod slash;
#[cfg(feature = "session")]
mod slash_backend;
mod spend;
mod store;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
mod tools;
mod ui;
mod web_search;
mod worktrees;
mod world;

#[cfg(feature = "automations")]
#[cfg_attr(docsrs, doc(cfg(feature = "automations")))]
pub use automations::check_automation;
pub use build::build;
#[cfg(feature = "durable")]
pub use error::WakeError;
pub use error::{BuildError, SessionFileError, UnknownTool};
pub use hooks::RuntimeHooks;
pub use inbox::InboxQueue;
pub use inputs::{BuildOptions, OnResume, Prefer, Resume, RuntimeInputs};
pub use runtime::{Runtime, ShutDown};
pub use sandbox::{REAL_FS, Sandbox};
#[cfg(feature = "session")]
#[cfg_attr(docsrs, doc(cfg(feature = "session")))]
pub use session::{HubUi, subagent_frame};
pub use sessions::{SessionInfo, list_sessions};
pub use slash::{BUILTIN_COMMANDS, BuiltinCommand, Slash};
#[cfg(feature = "session")]
#[cfg_attr(docsrs, doc(cfg(feature = "session")))]
pub use slash_backend::SlashBackend;
pub use ui::{AutomationState, Ui};
pub use world::{WorkspaceError, World, kill_jobs, release_jobs};

/// What the haest command shares with this crate, and nothing a host
/// needs: not part of the API, and not covered by semver. It changes in
/// any release.
#[doc(hidden)]
pub mod __private {
    /// The `[model_aliases]` editor `/alias`, `/unalias` and `haest models
    /// aliases --adopt` share.
    pub use crate::alias_file::{AliasFile, AliasFileError};
}
