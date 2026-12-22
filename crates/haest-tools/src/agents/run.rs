//! Running ONE subagent's turn: what it is told (its note), what it may do (its
//! hooks: the conversation's, with its own caps and nothing persisted,
//! child.rs), and what comes back (its last answer, or why there is none,
//! ending.rs).

use std::{panic::AssertUnwindSafe, path::PathBuf, time::Duration};

use futures::FutureExt;
use haest_core::{
    __private::{counted, panic_message},
    Agent, LoopEvent, StopReason, TurnOutcome,
    cache::CacheTtl,
    caps::WakeAfter,
    run::RunKey,
};
use tokio_util::sync::CancellationToken;

use super::{
    AgentRef, Ending, MemberStart, SpawnInput, Spend, SubagentEvent, SubagentParent,
    members::WAKE_MARGIN,
};

mod child;
mod ending;
#[cfg(test)]
mod tests;

pub(super) use child::{
    ChildCaps, ChildHooks, ChildPrompt, ChildServices, TemporaryUsd, or_conversations,
};
use ending::{aborted, answer, cancelled, ending, stopped_for_good};

/// One agent's run, as its driver needs it.
pub(super) struct Run {
    pub me: AgentRef,
    pub id: String,
    pub parent: String,
    pub description: String,
    pub stop: CancellationToken,
    pub suspend: CancellationToken,
    /// Cancelled when its caller's stop is final
    /// ([`ToolContext::final_stop`](haest_core::tool::ToolContext::final_stop)):
    /// it is stopped then, as `stop` stops it, not suspended.
    pub for_good: Option<CancellationToken>,
    /// Its turn is a durable run under this key: its call's run, with its name.
    pub key: Option<RunKey>,
    /// The JSON Schema its answer is held to ([`SpawnInput::schema`]).
    pub schema: Option<serde_json::Value>,
    /// Its kind ([`SpawnInput::subagent_type`]), for a reopen.
    pub subagent_type: Option<String>,
    /// Its system prompt leaves out the instruction files
    /// ([`SpawnInput::omit_context`], settled), for a reopen.
    pub omit_context: bool,
    /// Where it works, when not in the conversation's directory: for the
    /// agents it starts, and a reopen.
    pub cwd: Option<PathBuf>,
    /// How many times it was reopened (T46); None when it ran before a
    /// restart, which is never kept to be reopened.
    pub reopened: Option<u32>,
}

impl Run {
    /// The run of `m`, just seated, for `parent`: no durable run, no typed
    /// answer, the instruction files in its prompt, stopped only by its own
    /// stop.
    pub(super) fn new(
        m: &super::members::Member,
        parent: String,
        description: String,
        subagent_type: Option<String>,
        reopened: Option<u32>,
    ) -> Self {
        Self {
            me: m.me.clone(),
            id: m.id.clone(),
            parent,
            description,
            stop: m.stop.clone(),
            suspend: m.suspend.clone(),
            for_good: None,
            key: None,
            schema: None,
            subagent_type,
            omit_context: false,
            cwd: None,
            reopened,
        }
    }
}

/// How one subagent's turn ended.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RunOutcome {
    /// The final answer, or the reason there is none.
    pub text: String,
    /// How it ended.
    pub ending: Ending,
    /// What the turn spent, already charged to the ledger.
    pub spend: Spend,
}

impl RunOutcome {
    /// It ended its turn with an answer (no stop, no cap, no error).
    pub(super) fn ok(&self) -> bool {
        self.ending == Ending::Answered
    }
}

/// The text appended to a subagent's system prompt: who it is (its name),
/// who started it and reads its answer (its parent), what for (the Agent
/// call's description), its caps, and how to talk to other agents.
/// [`SubagentParent::subagent_note`]'s default.
pub fn subagent_note(member: &MemberStart) -> String {
    let MemberStart {
        name,
        parent,
        input: SpawnInput { description, .. },
        caps,
        cwd,
        ..
    } = member;
    let said = caps_said(caps.usd, caps.steps, caps.time);
    let caps = if said.is_empty() {
        String::new()
    } else {
        format!("Your caps: {}. ", said.join(", "))
    };
    let place = cwd.as_ref().map_or_else(String::new, |cwd| {
        let cwd = cwd.display();
        format!("\n\nYour working directory is {cwd}, not the one named above: relative paths and commands start there.")
    });
    format!(
        "# You are a subagent

You are agent \"{name}\", started by \"{parent}\" for: {description}{place}

Do the task, then end your turn with your COMPLETE answer: your final message is returned to \"{parent}\" verbatim, and nobody else reads your transcript. Nobody will answer questions -- if something is ambiguous, take the sensible reading and say which one you took.

{caps}Messages from other agents arrive as user messages wrapped in <agent-message from=\"...\">; reach a running agent (or \"main\", the conversation's own agent) with SendMessage."
    )
}

/// Each cap that is on, as the model reads it: dollars, model calls, wall
/// clock. A cap of 0 is no cap ([`MemberCaps::new`](super::MemberCaps::new)),
/// and is left out.
pub(super) fn caps_said(usd: f64, steps: u32, time: Duration) -> Vec<String> {
    let mut said = Vec::new();
    if usd > 0.0 {
        said.push(format!("${usd}"));
    }
    if steps > 0 {
        said.push(counted(steps, "model call"));
    }
    if !time.is_zero() {
        said.push(wall_clock(time));
    }
    said
}

/// How long a subagent that ended idles before its prompt cache counts as
/// cold, as the agent tools teach it (T148, T154): `subagent_wake_minutes`
/// when it is set, else what each subagent's own cache says, its lifetime
/// less [`WAKE_MARGIN`]. None when the check is off.
pub(super) fn idle_said(wake_after: WakeAfter) -> Option<String> {
    if !wake_after.checks() {
        return None;
    }
    let left = |ttl: CacheTtl| wall_clock(ttl.lifetime().saturating_sub(WAKE_MARGIN));
    Some(match wake_after {
        WakeAfter::After(after) => format!("for more than {}", wall_clock(after)),
        // FollowsCache, and any way a later haest-core adds.
        _ => format!(
            "for longer than its prompt cache lives, less {} ({} on a five-minute cache, {} on an hour's)",
            wall_clock(WAKE_MARGIN),
            left(CacheTtl::FiveMinutes),
            left(CacheTtl::OneHour),
        ),
    })
}

/// A wall clock as the model reads it, in whole seconds: minutes, then
/// what is left in seconds ("4 minutes 30 seconds").
pub(crate) fn wall_clock(time: Duration) -> String {
    match (time.as_secs() / 60, time.as_secs() % 60) {
        (0, s) => counted(s, "second"),
        (m, 0) => counted(m, "minute"),
        (m, s) => format!("{} {}", counted(m, "minute"), counted(s, "second")),
    }
}

/// Run the turn to its end, every event to the parent; never fails -- a crash
/// comes back as the agent's answer. `run.stop` (StopAgent) aborts it, and
/// so does `caller` (the spawning turn, for a foreground agent) and
/// `run.suspend` outside a durable run; stopped before it began (while its
/// run started), it never runs.
///
/// With `run.key` the turn is a durable run under it
/// ([`Agent::run_durable`]): one that ran before goes on, one that ended
/// returns how it ended, and a suspend or a caller that stops suspends it
/// instead ([`AgentControl::suspend`](haest_core::AgentControl::suspend)),
/// so its run is kept for a resume; a caller whose stop is final
/// (`run.for_good`) stops it as `run.stop` does. A caller the human interrupted has
/// ended its own run: nothing resumes the member's. Each user message it
/// takes in goes to `taken_in` too.
pub(super) async fn drive(
    agent: &mut Agent,
    prompt: &str,
    run: &Run,
    caller: Option<&CancellationToken>,
    parent: &dyn SubagentParent,
    taken_in: &(dyn Fn(&str) + Sync),
) -> RunOutcome {
    let key = run.key.as_ref();
    let durable = key.is_some();
    if let Some(ending) = aborted(run, caller, durable) {
        let never = TurnOutcome::new(StopReason::Aborted);
        return RunOutcome {
            text: answer("", &never, &ending),
            ending,
            spend: Spend::default(),
        };
    }
    let control = agent.control();
    let pause = || {
        if durable && !stopped_for_good(run) {
            control.suspend();
        } else {
            control.abort();
        }
    };
    let mut text = String::new();
    let mut spend = Spend::default();
    let result = {
        let mut sink = |ev: LoopEvent| {
            match &ev {
                LoopEvent::ModelStart { .. } => spend.model_calls += 1,
                LoopEvent::User { message } => taken_in(&message.content),
                LoopEvent::Assistant { message } => {
                    let said = message.text().trim().to_string();
                    if !said.is_empty() {
                        text = said;
                    }
                }
                LoopEvent::TurnEnd { usage, .. } => spend.usage = usage.clone(),
                _ => {}
            }
            parent.on_subagent(&run.id, SubagentEvent::Loop(ev));
        };
        // How the turn ended, and a durable run's own outcome: a stored
        // result emits nothing, and a resumed run's counts what it spent
        // before the stop.
        let turn = async {
            let Some(key) = key else {
                return (agent.run(prompt, &mut sink).await, None);
            };
            match agent.run_durable(key, prompt, &mut sink).await {
                Ok(out) => (out.to_turn_outcome(), Some(out)),
                Err(e) => (TurnOutcome::error(StopReason::Error, e.to_string()), None),
            }
        };
        let turn = AssertUnwindSafe(turn).catch_unwind();
        tokio::pin!(turn);
        tokio::select! {
            biased;
            r = &mut turn => r,
            _ = run.stop.cancelled() => { control.abort(); turn.await }
            _ = cancelled(run.for_good.as_ref()) => { control.abort(); turn.await }
            _ = run.suspend.cancelled() => { pause(); turn.await }
            _ = cancelled(caller) => { pause(); turn.await }
        }
    };
    // StopAgent aborts the loop directly too, so the run may end before
    // either token is seen above: ask the tokens, not the branch.
    let aborted = aborted(run, caller, durable);
    let (end, durable_out) = match result {
        Ok(ran) => ran,
        Err(p) => {
            let why = panic_message(p.as_ref()).unwrap_or("a panic").to_string();
            return RunOutcome {
                text: format!("[the agent crashed: {why}]"),
                ending: Ending::Crashed(why),
                spend,
            };
        }
    };
    if let Some(out) = durable_out {
        spend.usage = out.usage;
        if text.is_empty() {
            text = out.text.trim().to_string();
        }
    }
    let ending = ending(&end, aborted);
    RunOutcome {
        text: answer(&text, &end, &ending),
        ending,
        spend,
    }
}
