//! Running ONE subagent's turn: what it is told (its note), what it may do (its
//! hooks: the conversation's, with its own caps and nothing persisted), and
//! what comes back (its last answer, or why there is none).

use std::{panic::AssertUnwindSafe, time::Duration};

use async_trait::async_trait;
use futures::FutureExt;
use haest_core::{
    __private::panic_message,
    Agent, AgentHooks, AgentHooksRef, AssistantMessage, BoxError, LoopEvent, StopReason,
    SystemPrompt, TurnOutcome,
    caps::{TurnCaps, TurnCapsSource, TurnCapsSourceRef},
    compaction::CompactionResult,
    messages::{MediaPart, Message},
    provider::Effort,
    run::RunKey,
    tool::{InnerCallEvent, ToolServices, ToolServicesRef, ToolSourceRef},
};
use tokio_util::sync::CancellationToken;

use super::{
    AgentRef, Ending, MemberCaps, MemberStart, SpawnInput, Spend, SubagentEvent, SubagentParent,
    SubagentParentRef,
};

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
        ..
    } = member;
    format!(
        "# You are a subagent

You are agent \"{name}\", started by \"{parent}\" for: {description}

Do the task, then end your turn with your COMPLETE answer: your final message is returned to \"{parent}\" verbatim, and nobody else reads your transcript. Nobody will answer questions -- if something is ambiguous, take the sensible reading and say which one you took.

Your caps: ${}, {} model calls, {}. Messages from other agents arrive as user messages starting with [Message from agent ...]; reach a running agent (or \"main\", the conversation's own agent) with SendMessage.",
        caps.usd,
        caps.steps,
        wall_clock(caps.time)
    )
}

/// A wall clock as the model reads it: whole minutes, else seconds.
pub(super) fn wall_clock(time: Duration) -> String {
    match time.as_secs() {
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// The parent's system prompt for this agent's model and tools, then its note.
pub(super) struct ChildPrompt {
    pub parent: SubagentParentRef,
    pub model_spec: String,
    pub tools: ToolSourceRef,
    pub note: String,
}

#[async_trait]
impl SystemPrompt for ChildPrompt {
    async fn system_prompt(&self) -> String {
        let base = self
            .parent
            .system_prompt(&self.model_spec, &self.tools.tools())
            .await;
        format!("{base}\n\n{}", self.note)
    }
}

/// The conversation's hooks for a subagent: what the human must hear still
/// reaches them, but its messages are not the conversation's (nothing
/// persisted, no compaction).
pub(super) struct ChildHooks {
    pub hooks: AgentHooksRef,
}

/// The conversation's services for a subagent's tools: the calls they make
/// go to its own card.
pub(super) struct ChildServices {
    pub services: ToolServicesRef,
    pub parent: SubagentParentRef,
    pub id: String,
}

/// The conversation's turn caps, with a subagent's own spend, steps and time.
pub(super) struct ChildCaps {
    pub caps: TurnCapsSourceRef,
    pub subagent: MemberCaps,
}

#[warn(clippy::missing_trait_methods)]
impl TurnCapsSource for ChildCaps {
    fn turn_caps(&self, spec: &str) -> Option<TurnCaps> {
        let base = self.caps.turn_caps(spec).unwrap_or_default();
        Some(TurnCaps {
            max_turn_usd: self.subagent.usd,
            max_turn_steps: self.subagent.steps,
            max_turn_time: self.subagent.time,
            subagent: true,
            ..base
        })
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl ToolServices for ChildServices {
    async fn publish(&self, data: Vec<u8>, media_type: &str) -> Option<String> {
        self.services.publish(data, media_type).await
    }
    fn on_inner_call(&self, ev: InnerCallEvent) {
        self.parent
            .on_subagent(&self.id, SubagentEvent::InnerCall(ev));
    }
    fn debug(&self, message: &str) {
        self.services.debug(message);
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl AgentHooks for ChildHooks {
    /// Not the conversation's message: nothing is persisted.
    fn on_message(&self, _msg: &Message) {}
    /// Not the conversation's history: nothing is persisted.
    fn on_compaction(&self, _result: &CompactionResult) {}
    /// Not the conversation's history: the conversation's hook (compaction)
    /// is not run on it.
    async fn before_model_call(
        &self,
        _agent: &mut Agent,
        _cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        Ok(())
    }
    /// Not the conversation's answer: what the conversation's hook does with
    /// one (refuse it, steer, switch models) was meant for its own agent.
    async fn after_model_call(
        &self,
        _agent: &mut Agent,
        _answer: &AssistantMessage,
        _cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        Ok(())
    }
    /// Not the conversation's turn: a check that keeps the conversation's
    /// turn going would hold every subagent's to it too.
    async fn before_turn_end(
        &self,
        _agent: &mut Agent,
        _outcome: &TurnOutcome,
        _cancel: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        Ok(None)
    }
    /// Nothing persisted, so nothing to flush before its tools' effects.
    async fn before_effects(&self) {}
    async fn attach_media(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        self.hooks.attach_media(text, cancel).await
    }
    fn on_media_withheld(&self, parts: &[MediaPart], model: &str) {
        self.hooks.on_media_withheld(parts, model);
    }
    fn on_effort_fitted(&self, model: &str, used: Effort) {
        self.hooks.on_effort_fitted(model, used);
    }
    fn on_warning(&self, text: &str) {
        self.hooks.on_warning(text);
    }
}

/// How the turn ended, from its `TurnEnd` (None: it sent none) and what
/// aborted it from outside (`aborted`). A turn that answered after its
/// wind-down notice (`EndTurn` naming a cap) concluded because it was told
/// to: it is capped, its work maybe unfinished.
pub(super) fn ending(end: Option<&TurnOutcome>, aborted: Option<Ending>) -> Ending {
    let Some(end) = end else {
        return aborted.unwrap_or_else(|| Ending::failed(StopReason::Error.as_str(), None));
    };
    let answered = end.stop_reason == StopReason::EndTurn && end.error.is_none();
    match (answered, end.limit) {
        (true, None) => return Ending::Answered,
        (true, Some(limit)) => {
            let why = format!("it wound down near its cap (`{}`)", limit.setting());
            return Ending::capped(why, Some(limit));
        }
        (false, _) => {}
    }
    if let Some(aborted) = aborted {
        return aborted;
    }
    let why = (end.error.clone()).unwrap_or_else(|| end.stop_reason.as_str().into());
    match end.stop_reason {
        StopReason::MaxTokens => Ending::capped(why, end.limit),
        _ => Ending::failed(why, end.error_kind),
    }
}

/// The answer as the caller reads it: the last text, and why the turn
/// stopped early when it did (with the failure's sort, when one is named).
pub(super) fn answer(text: &str, end: Option<&TurnOutcome>, ending: &Ending) -> String {
    let text = if text.is_empty() { "(no answer)" } else { text };
    let why = match (ending, end) {
        (Ending::Answered, _) => return text.to_string(),
        (Ending::Capped { why, .. }, _) => why.clone(),
        (
            Ending::Failed {
                why,
                kind: Some(kind),
            },
            _,
        ) => format!("{why} ({kind})"),
        (_, Some(end)) => (end.error.clone()).unwrap_or_else(|| end.stop_reason.as_str().into()),
        (_, None) => StopReason::Error.as_str().into(),
    };
    format!("{text}\n\n[the agent stopped early: {why}]")
}

async fn cancelled(t: Option<&CancellationToken>) {
    match t {
        Some(t) => t.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Its caller's stop is final: nothing goes on with its call.
fn stopped_for_good(run: &Run) -> bool {
    (run.for_good.as_ref()).is_some_and(CancellationToken::is_cancelled)
}

/// What stopped a member from outside, if anything did. A suspend outside
/// a durable run (`durable`) is a stop: there is no run to go on with, and
/// so is a caller's stop that is final (`run.for_good`).
fn aborted(run: &Run, caller: Option<&CancellationToken>, durable: bool) -> Option<Ending> {
    if run.stop.is_cancelled() || stopped_for_good(run) {
        Some(Ending::Stopped)
    } else if run.suspend.is_cancelled() {
        Some(if durable {
            Ending::Suspended
        } else {
            Ending::Stopped
        })
    } else if caller.is_some_and(CancellationToken::is_cancelled) {
        Some(Ending::CallerCancelled)
    } else {
        None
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
            text: answer("", Some(&never), &ending),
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
    let mut end = None;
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
                LoopEvent::TurnEnd { usage, .. } => {
                    end = ev.turn_outcome();
                    spend.usage = usage.clone();
                }
                _ => {}
            }
            parent.on_subagent(&run.id, SubagentEvent::Loop(ev));
        };
        let turn = async {
            match key {
                Some(key) => Some(agent.run_durable(key, prompt, &mut sink).await),
                None => {
                    // Its end came as the TurnEnd event.
                    let _ = agent.run(prompt, &mut sink).await;
                    None
                }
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
    let ran = match result {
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
    match ran {
        // A stored result emits nothing, and a resumed run's end counts what
        // it spent before the stop: the run's own outcome says how it went.
        Some(Ok(out)) => {
            end = Some(out.turn_outcome());
            spend.usage = out.usage.clone();
            if text.is_empty() {
                text = out.text.trim().to_string();
            }
        }
        Some(Err(e)) => end = Some(TurnOutcome::error(StopReason::Error, e.to_string())),
        None => {}
    }
    let ending = ending(end.as_ref(), aborted);
    RunOutcome {
        text: answer(&text, end.as_ref(), &ending),
        ending,
        spend,
    }
}
