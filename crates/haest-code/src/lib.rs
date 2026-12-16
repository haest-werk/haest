//! haest's JavaScript: an embedded QuickJS engine and the two things built on it.
//!
//! - The **Code tool** ([`CodeTool`]): the model writes a short JavaScript
//!   program that calls haest's own tools (`await tools.Grep({...})`), loops,
//!   filters and joins their results, and returns only what matters -- one
//!   model step instead of twenty, and the intermediate results never enter
//!   the context.
//! - The sandbox shell's **`js` command** ([`js_command`]): `js script.ts`
//!   runs a JavaScript or TypeScript file as an ES module, with Node-shaped
//!   `fs`, `path` and `process` over the sandbox's own files.
//!
//! Both run on the same engine ([`run_in_vm`]): QuickJS (native, through
//! `rquickjs`) on a thread of its own per run, with a memory limit, a
//! wall-clock deadline that stops even a CPU loop, and no reach of its own --
//! no file system, network, process or timer except what haest hands the run.
//! haest-bridges' mod files run on this engine too, each on its own, held to
//! the same caps type, [`VmCaps`] ([`VmCaps::mod_file`]).
//!
//! Each kind of run starts from its own caps: [`VmCaps::default`] for the
//! Code tool (ten minutes, 64 MiB), [`VmCaps::sandbox`] for `js` (five
//! minutes, 64 MiB), [`VmCaps::mod_file`] for a mod file. This crate reads
//! no settings: [`CodeTool::with_caps`], [`sandbox_commands_with`] and
//! [`JsEnv::with_caps`] take others, and haest-runtime fills them from
//! haest's `[timeouts]` and `[limits]` settings.
//!
//! | Piece | What |
//! |---|---|
//! | [`run_in_vm`] | one engine run on a thread of its own: caps, stop, heartbeat |
//! | the Code tool's call gate | writes alone, reads together, calls of a tool that [`runs_together`](haest_core::Tool::runs_together) beside them, for one run's tool calls |
//! | [`CodeTool`] | the Code tool: a short program that calls haest's tools |
//! | [`BackgroundCode`], [`StopCodeTool`] | Code programs that run in the background, and the tool that stops one |
//! | [`js_command`], [`sandbox_commands`] | the sandbox shell's `js <file>` command over a haest [`Fs`](haest_core::Fs) |
//!
//! Feature `typescript` (default): `js file.ts` strips the types first
//! (`haest-ts`). Without it, a TypeScript file is refused with a message
//! saying so.
//!
//! # When to use this crate directly
//!
//! The `haest` facade re-exports it as `haest::code` (feature `code`, on by
//! default), and `haest-runtime` adds the Code tool when its `code_tools`
//! setting is on and gives every sandbox the `js` command. Take this crate
//! yourself when you build the agent's tool list or its sandbox by hand, or
//! to run JavaScript of your own on the engine ([`run_in_vm`]).
//!
//! # The Code tool
//!
//! Build it over the names [`code_tool_names`] allows (the host says which:
//! haest-tools' file tools, say) and the same tool list the model gets. If the host wraps its tools (mods, approvals), hand Code the
//! wrapped list: every call a program makes then passes the same checks as a
//! direct call.
//!
//! ```
//! use haest_code::{CodeTool, code_tool_names};
//! use haest_core::{MemFs, Tool, ToolContext, Tools, tool::input};
//! use haest_tools::{FILE_TOOLS, GlobTool, ReadTool};
//! use haest_workspace::SandboxWorkspace;
//! use serde_json::json;
//!
//! # #[tokio::main]
//! # async fn main() -> Result<(), haest_core::error::BoxError> {
//! let files = MemFs::from_files([
//!     ("/project/notes/a.md", "TODO: write the intro\n"),
//!     ("/project/notes/b.md", "done\n"),
//!     ("/project/notes/c.md", "TODO: check the numbers\nTODO: ask a colleague\n"),
//! ]);
//! let workspace = SandboxWorkspace::over(files);
//!
//! // The model's tools. Code may call the file tools among them.
//! let tools = Tools::new().with(ReadTool::new()).with(GlobTool::new());
//! let code = CodeTool::new(code_tool_names(&tools, &FILE_TOOLS), tools.clone());
//!
//! // Glob and Read hand a program their results as data: `{ files }`, `{ text }`.
//! let program = r#"
//!   const { files } = await tools.Glob({ pattern: 'notes/*.md' })
//!   let todos = 0
//!   for (const f of files) todos += (await tools.Read({ file_path: f })).text.split('TODO').length - 1
//!   return { files: files.length, todos }
//! "#;
//! let call = input(json!({ "code": program }))?;
//! let out = code.execute(call, &ToolContext::new("/project", workspace)).await?;
//! assert!(!out.is_error, "{}", out.content);
//! // The model reads the returned value (and a count of the calls it took),
//! // not the four tool results.
//! assert!(out.content.contains("\"todos\": 3"));
//! # Ok(())
//! # }
//! ```
//!
//! ## Subagents from a program
//!
//! A program may orchestrate subagents when the host hands Code the agent
//! tools too (haest-runtime: the `code_tools` setting names `Agent`; Code
//! then reaches the agent tools of the agent that holds it, main's or a
//! subagent's). A tool that changes things runs alone in a program, but one
//! whose calls are each work of their own says
//! [`runs_together`](haest_core::Tool::runs_together), as Agent does (and
//! SendMessage and StopAgent, so a program steers or stops a subagent while
//! it runs): its calls run side by side, so
//!
//! ```js
//! const answers = await Promise.allSettled(dirs.map(d =>
//!   tools.Agent({ description: `audit ${d}`, prompt: `Audit ${d} for ...` })))
//! ```
//!
//! runs one subagent per directory at once. The gate does not cap them: the
//! subagent hub's caps do (`max_concurrent`, budgets), and a call over one is
//! refused at once with the reason, never held back until another ends, so
//! Code's description teaches batches no larger than the cap (Agent's line
//! gives it). Each is still a call with side effects: in a durable run it
//! is on record before it starts. Code's description says how they run only
//! when such a tool is callable.
//!
//! Subagents share the workspace: two that write the same file race, and
//! nothing locks a file between them. Give each its own files, or have them
//! report and write the result in the program.
//!
//! A program's Agent call may pass `schema`, a JSON Schema for the answer
//! (the model's own Agent has no such field; haest-tools reads it only from
//! a program). The subagent is told to end with one JSON value that matches
//! it; when its answer does not, it is told what is wrong and answers again
//! in the same turn, at most twice (haest-tools' `SCHEMA_RETRIES`). The
//! call resolves to the value, so the program reads fields, here in
//! batches as large as the cap Agent's line gives (4):
//!
//! ```js
//! const schema = { type: 'object', properties: { bugs: { type: 'integer' } }, required: ['bugs'] }
//! let bugs = 0
//! for (let i = 0; i < dirs.length; i += 4) {
//!   const batch = await Promise.allSettled(dirs.slice(i, i + 4).map(d =>
//!     tools.Agent({ description: `count ${d}`, prompt: `Count the bugs in ${d}`, schema })))
//!   for (const r of batch) if (r.status === 'fulfilled') bugs += r.value.bugs
//! }
//! return bugs
//! ```
//!
//! An answer that never matches throws, saying why. A tool may add a field
//! only a program passes this way ([`program_parameters`](haest_core::Tool::program_parameters)):
//! a program's call is held to the model's schema and those fields.
//!
//! ## Programs in the background
//!
//! A host that gives Code a [`BackgroundCode`] ([`CodeTool::with_background`])
//! lets the model pass `run_in_background: true`: the call returns the
//! program's id (`c1`) at once, the program runs on its own task, and what
//! it printed (the same result a foreground run returns) goes to the
//! host's `deliver` when it ends, in Claude Code's `<task-notification>`
//! block: `<task-id>c1</task-id>`, a `<status>` of `completed`, `failed`
//! (it threw) or `killed` (stopped at its deadline), a `<summary>` such as
//! `Code program c1 finished: <description>`, and the printout as its
//! `<result>`. The host's `deliver` is haest-runtime's inbox, which steers it
//! into a running turn, else gives it a turn of its own. The program is
//! not under the turn that started it: its own deadline
//! ([`BackgroundCode::timeout`]), its own stop ([`StopCodeTool`],
//! [`BackgroundCode::stop_all`]), no wind-down and no turn time for its
//! subagents. At most [`MAX_BACKGROUND_PROGRAMS`] run at once, each holding
//! one of the [`MAX_ENGINES`] engines; one more is refused at once. A
//! program stopped is never delivered. Its inner calls report no rows (the
//! call is answered long before), pictures from `see()` do not reach the
//! model (the result is text), and its own tools' spend is charged to the
//! ledger given with [`BackgroundCode::with_ledger`] when it ends. Without
//! a [`BackgroundCode`], Code's description and parameters are as they
//! always were.
//!
//! ## In a durable run (EXPERIMENTAL)
//!
//! In a durable run (haest-core's `run`) a program records its inner calls
//! under its call: a call with side effects before it starts, every call
//! when it returns, each as its number in the program, its tool, its
//! inputs' names and its input's hash, never a value. A call that runs
//! beside the others (a subagent's) runs in the durable run too, under the
//! id `<Code call id>.<n>`, so its tool records its own state there: Agent
//! keeps its subagent's own run.
//!
//! When the process dies while a program runs, or its turn is suspended,
//! the resumed run decides from those records
//! ([`Tool::on_resume_call`](haest_core::Tool::on_resume_call)). At a
//! suspend the Code call asks the same of the same records itself: it asks
//! to stay open
//! ([`ToolOutput::open_if_suspended`](haest_core::ToolOutput::open_if_suspended))
//! only when a resume would run its program again, and is answered there,
//! with what the program printed, when not. What a resume decides:
//!
//! - A program each of whose recorded calls was a read, or ran beside the
//!   others and is one its tool can answer, go on with or run again from
//!   the call's own records, runs again from the start. A read just runs
//!   again. A call that runs beside the others is matched by its tool and
//!   its input's hash among the calls on record not yet matched, whatever
//!   order the program makes its calls in now (two with the same tool and
//!   input are interchangeable): a subagent that finished answers from its
//!   record, with no model call; one cut off goes on from its own run; a
//!   call on no record is a new call. The program then returns as if
//!   nothing had stopped it. A call on record it never made again is named
//!   after the fence, on a line of haest's own (`[resumed: ...]`): its
//!   tool, its inputs' names, and how it fared (ok, failed, may have run).
//!   A replay that is itself stopped has no such line.
//! - A call with side effects that does NOT run beside the others (a
//!   write, a shell command) may only come after the program has made
//!   again every call with side effects on record. One that comes earlier
//!   means the program went another way: it stops there, and its call
//!   answers that it did not finish, with the calls that finished and the
//!   ones that may have run.
//! - Any other program is not run again: one that wrote a file or ran a
//!   shell command before the stop, or one with a call on record that its
//!   tool can only report (a message sent). Its call answers with what its
//!   records say, and nothing goes on.
//!
//! The hash is of the input's canonical JSON (keys sorted), so it is the
//! same in every build. It is not salted: do not treat it as a secret.
//!
//! A program in the background records itself before it starts, and its
//! end before its result is delivered. When the process dies, or quits
//! while a durable turn is not over ([`BackgroundCode::suspend_all`]),
//! [`CodeTool::adopt`] takes it on at the resume, under its id: one still
//! running then runs again in the same way, and its result arrives as
//! usual; one that had ended has the result on record handed on again and
//! is not run. One stopped for good ([`BackgroundCode::stop`],
//! [`BackgroundCode::stop_all`]) or whose result main took in
//! ([`BackgroundCode::taken_in`]) is done with.
//!
//! A stop that is final (the program's deadline, StopCode, a replay that
//! went another way, a quit after an ended turn) stops the subagents the
//! program has running: their runs end, and no resume waits for them
//! ([`ToolContext::final_stop`](haest_core::ToolContext::final_stop)). A
//! suspend keeps them to go on with.
//!
//! # The sandbox `js` command
//!
//! [`sandbox_commands`] is `js`, plus a pointer to it under the names a model
//! reaches for out of habit (`node`, `bun`, ...). Give each to a sandbox; the
//! script then runs inside the shell call, pipes and all.
//!
//! ```
//! use std::time::Duration;
//!
//! use haest_code::sandbox_commands;
//! use haest_core::{ExecOptions, MemFs, Workspace};
//! use haest_workspace::SandboxWorkspace;
//!
//! # #[tokio::main]
//! # async fn main() {
//! let files = MemFs::from_files([(
//!     "/project/hi.ts",
//!     "const who: string = process.argv[2]\nconsole.log(`hi ${who}`)",
//! )]);
//! let sandbox = SandboxWorkspace::over(files).with_commands(sandbox_commands());
//!
//! let opts = ExecOptions::new("/project", Duration::from_secs(20));
//! let run = sandbox.shell("js hi.ts haest | tr a-z A-Z", opts.clone()).await;
//! assert_eq!((run.stdout.as_str(), run.exit_code), ("HI HAEST\n", 0));
//!
//! let habit = sandbox.shell("node hi.ts", opts).await;
//! assert_eq!(habit.exit_code, 127);
//! assert!(habit.stderr.contains("js <file>"));
//! # }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod call_gate;
mod code;
mod engine;
mod sandbox_js;
#[cfg(test)]
mod testkit;
mod vm;

/// What the other haest crates share, and nothing a host needs: not part of
/// the API, and not covered by semver. It changes in any release.
#[doc(hidden)]
pub mod __private {
    /// The one QuickJS engine: haest-bridges' mod files run on it, as the
    /// Code tool's runs do.
    pub mod engine {
        pub use crate::engine::{JsEngine, spawn_thread};
    }

    /// What a crate needs from QuickJS to run its own code in a
    /// [`JsEngine`](engine::JsEngine)'s context, and no more. No `Runtime` and
    /// no `Context`: an engine is made only by `JsEngine::new`, held to its
    /// caps and its watch.
    pub mod quickjs {
        pub use rquickjs::{Ctx, Error, Function, Module, Object, Result, Value, convert::Coerced};
    }
}

pub use code::{
    AdoptedPrograms, BackgroundCode, CATALOG_TOKENS, CODE_TOOL_NAME, CodeOutput, CodeTool,
    MAX_BACKGROUND_PROGRAMS, MAX_CALLS, MAX_SEEN, StopCodeTool, UnlistedTools, code_callable,
    code_tool_names,
};
pub use sandbox_js::{
    JS_MAX_OUTPUT, JS_TIMEOUT, JsEnv, NOT_HERE, js_command, run_js, sandbox_commands,
    sandbox_commands_with,
};
pub use vm::{
    MAX_ENGINES, STOP_GRACE, VM_MEMORY_BYTES, VmBeat, VmCaps, VmRun, VmSpec, VmStop, run_in_vm,
};
