//! What the model is taught about the Agent tool: its description and its
//! line in the system prompt's tool guide. Without them a model asked for
//! subagents started another agent program through Bash, outside the
//! conversation's caps and approvals (T81). The wording draws on what other
//! agent harnesses teach about their own subagent tools: when to delegate,
//! how to brief, and never to poll or redo delegated work.

use super::super::run::wall_clock;
use crate::AgentToolOptions;

/// The Agent tool's description with guidance off: haest 0.8.0's, byte for byte.
const PLAIN: &str = "Start a subagent: a separate agent with its own context that does one self-contained task and returns its final answer to you. Use it to keep a big search or a side task out of your own context, or (run_in_background) to work in parallel -- its answer then arrives as a message. Give it a complete brief: it sees nothing of this conversation.";

/// The Agent tool's line in the system prompt's tool guide.
pub(super) const GUIDE: &str = "Use Agent to run a subagent: independent work in parallel, a wide search or side task you want out of your context, or any subagent the user asks for, on your model or another provider:model. Never start another agent program through Bash instead.";

const ABOUT: &str = "Start a subagent: a separate agent with its own context that does one self-contained task and returns its final answer to you. This is how you run a subagent, on your model or another one (`model` takes any provider:model). Never start another agent program through Bash instead: it would run outside this conversation's caps and approvals, and SendMessage and StopAgent could not reach it.

Use it for independent work that can run in parallel, for a side task or a wide search whose output you do not need in your own context, for a review that should not lean on your own reading, and whenever the user asks for subagents. Do the work yourself when it is a handful of tool calls, or when your very next step needs the result.

It sees nothing of this conversation, so brief it as a peer: the goal, what you already know or ruled out, the files worth reading, what it may change, and what to return. Subagents share one workspace: when several edit files, give each its own set, never a file another one edits.

Several Agent calls in one reply run side by side. With run_in_background the call returns at once and the answer arrives as a message when the subagent ends: meanwhile do other work, or end your turn if nothing else is left. Do not poll it, sleep, redo its work, or guess its answer before it arrives. SendMessage reaches a running one by name; StopAgent stops it.";

/// The Agent tool's description under `opts`: [`PLAIN`] with guidance off;
/// else [`ABOUT`], with what each subagent may spend when the hub says, and
/// whether one stopped at a cap can be resumed.
pub(super) fn description(opts: &AgentToolOptions) -> String {
    if !opts.guidance {
        return PLAIN.into();
    }
    let Some(caps) = &opts.caps else {
        return ABOUT.into();
    };
    let resume = match caps.resumes {
        n if n == 0 || !opts.reopen => String::new(),
        1 => " One that stops at a cap can be resumed once, with SendMessage.".into(),
        n => format!(" One that stops at a cap can be resumed {n} times, with SendMessage."),
    };
    format!(
        "{ABOUT}\n\nEach subagent stops at ${}, {} model calls or {}, whichever comes first: split a task bigger than that into several, each with its own brief.{resume}",
        caps.usd,
        caps.steps,
        wall_clock(caps.time)
    )
}
