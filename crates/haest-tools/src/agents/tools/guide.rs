//! What the model is taught about the Agent tool: its description and its
//! line in the system prompt's tool guide. Without them a model asked for
//! subagents started another agent program through Bash, outside the
//! conversation's caps and approvals (T81). The wording draws on what other
//! agent harnesses teach about their own subagent tools: when to delegate,
//! how to brief, and never to poll or redo delegated work.

use super::super::{budget::Reach, run::caps_said};
use crate::AgentToolOptions;

/// The Agent tool's description with guidance off: haest 0.8.0's, byte for
/// byte. A program's Agent line carries it with guidance on too: the
/// guidance speaks of replies and turns, which a program has none of.
pub(super) const PLAIN: &str = "Start a subagent: a separate agent with its own context that does one self-contained task and returns its final answer to you. Use it to keep a big search or a side task out of your own context, or (run_in_background) to work in parallel -- its answer then arrives as a message. Give it a complete brief: it sees nothing of this conversation.";

/// The Agent tool's line in the system prompt's tool guide.
pub(super) const GUIDE: &str = "Use Agent to run a subagent: independent work in parallel, a wide search or side task you want out of your context, or any subagent the user asks for, on your model or another one. Never start another agent program through Bash instead.";

/// What the description says with guidance on, before how to wait: what a
/// subagent is, when to start one, and how to brief it.
const ABOUT: &str = "Start a subagent: a separate agent with its own context that does one self-contained task and returns its final answer to you. This is how you run a subagent, on your model or another one (see `model`). Never start another agent program through Bash instead: it would run outside this conversation's caps and approvals, and SendMessage and TaskStop could not reach it.

Use it for independent work that can run in parallel, for a side task or a wide search whose output you do not need in your own context, for a review that should not lean on your own reading, and whenever the user asks for subagents. Do the work yourself when it is a handful of tool calls.

It sees nothing of this conversation, so brief it as a peer: the goal, what you already know or ruled out, the files worth reading, what it may change, and what to return. Subagents share one workspace: when several edit files, give each its own set, never a file another one edits.

Foreground calls in one reply run one after another, each returning its subagent's answer: make one only for a single subagent whose answer your very next step needs. To run several side by side (in parallel), start each with run_in_background: the call returns at once and each answer arrives as a message when its subagent ends.";

/// How main waits for a background subagent: its answer starts a turn.
const MAIN_WAITS: &str = " Meanwhile do other work, or end your turn if nothing else is left.";

/// How a subagent waits for its own background subagent: the answer comes
/// back to it only while it runs ([`SubagentHub`](crate::SubagentHub)), and
/// it has no way to wait but a foreground call (T81 review V4).
const SUBAGENT_WAITS: &str = " A background subagent's answer reaches you only while your turn runs: your final message is your answer, and an answer that arrives after it goes to main instead. So start one in the background only to run beside work of your own, and if you finish first, say in your answer which are still running; when you would only wait for an answer, call that subagent in the foreground.";

/// What every agent is told after how it waits.
const REACH: &str = " Do not poll it, sleep, redo its work, or guess its answer before it arrives.";

/// How an agent reaches a subagent that runs.
const REACH_RUNNING: &str = " SendMessage reaches a running one by name; TaskStop stops it.";

/// How an agent that may resume reaches one (T144; Jonas, 2026-12-12): a
/// subagent that ended is continued, its context intact, and an answer
/// that says its work goes on is not a finished one.
const REACH_ENDED: &str = " SendMessage reaches a running one by name, or continues one that has ended with its context intact; TaskStop stops it. A subagent whose final answer says it is still working on something, or what it will do next, stopped before it finished: continue it with SendMessage rather than reporting its work as done or redoing it yourself.";

/// The Agent tool's description under `opts`, for main (`main`) or a
/// subagent: [`PLAIN`] with guidance off; else [`ABOUT`], how this agent
/// waits, how it reaches a subagent, and what stops each subagent when the
/// hub says.
pub(super) fn description(opts: &AgentToolOptions, main: bool) -> String {
    if !opts.guidance {
        return PLAIN.into();
    }
    let waits = if main { MAIN_WAITS } else { SUBAGENT_WAITS };
    let reach = if opts.reopen {
        REACH_ENDED
    } else {
        REACH_RUNNING
    };
    format!("{ABOUT}{waits}{REACH}{reach}{}", stops(opts))
}

/// What stops each subagent, from the hub's caps: each cap that is on, the
/// budget that can raise them, and how often one that ended can be
/// resumed. Nothing with no caps (a host's own directory, or every cap 0).
fn stops(opts: &AgentToolOptions) -> String {
    let Some(caps) = &opts.caps else {
        return String::new();
    };
    let said = caps_said(caps.usd, caps.steps, caps.time);
    let Some((last, rest)) = said.split_last() else {
        return String::new();
    };
    let at = if rest.is_empty() {
        last.clone()
    } else {
        format!("{} or {last}, whichever comes first", rest.join(", "))
    };
    let raise = opts.budget_caps.is_some() && opts.budget_reach == Reach::Above;
    let budget = if raise {
        ", or give it a bigger budget"
    } else {
        ""
    };
    let resume = match caps.resumes {
        _ if !opts.reopen => String::new(),
        1 => " One that has ended can be resumed once.".into(),
        n => format!(" One that has ended can be resumed {n} times."),
    };
    format!(
        "\n\nEach subagent stops at {at}: split a task bigger than that into several, each with its own brief{budget}.{resume}"
    )
}
