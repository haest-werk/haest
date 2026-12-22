//! [`Driven`]: what the session driver needs from the conversation it runs,
//! and the plain implementation for a bare [`Agent`].

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    Agent, AgentControl, AgentView, Effort, EventSink, InputPart, Message, TurnInput, TurnOutcome,
    error::BoxError, ledger::Ledger, session::RewindError,
};
use tokio_util::sync::CancellationToken;

/// What the conversation says about itself between turns.
///
/// A [`Driven::status`] starts from `DrivenStatus::default()` and sets the
/// fields it knows, each from what its conversation holds. Not built as a
/// struct literal outside haest-session, so a field it gains later breaks
/// no host.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct DrivenStatus {
    /// Its session file's id; empty when it keeps none.
    pub session: String,
    /// The model, `provider:model`.
    pub model_spec: String,
    /// The effort; None = the model's own default.
    pub effort: Option<Effort>,
    /// What it has cost so far, when it keeps a ledger.
    pub usd: Option<f64>,
    /// Some of `usd` is haest's estimate of a call cut before its provider
    /// counted it ([`LedgerSnapshot::usd_estimated`](haest_core::ledger::LedgerSnapshot::usd_estimated)).
    pub usd_estimated: bool,
    /// Its ledger's USD cap in force ([`Ledger::caps`]); None with no
    /// ledger or no USD cap (0).
    pub max_usd: Option<f64>,
    /// Messages in its history.
    pub messages: usize,
    /// What the last model call put in the context window, in tokens; None before any.
    pub context: Option<u64>,
    /// The context window `context` is measured against; None when unknown.
    pub window: Option<u64>,
    /// Where it compacts itself, in tokens; None when it does not on its own.
    pub compact_at: Option<u64>,
    /// How many times it compacted since its process started.
    pub compactions: u32,
    /// Of `context`, about how much the system prompt and the tool
    /// definitions took ([`Agent::prefix_tokens`]); None before a call.
    pub prefix: Option<haest_core::PrefixTokens>,
    /// Plan mode is on: tools that change things are refused.
    pub plan_mode: bool,
}

/// PLUG POINT: what a person's text becomes before the model reads it (a
/// host's mods' `prompt.submit`). [`Driven::rewriter`] hands one to the
/// driver, which runs every person's input through it exactly once: the
/// input that starts a turn, and input steered into a running turn alike.
///
/// It runs beside the turn, on its own clone, so a rewrite never waits for
/// the turn to end. It does run on the driver's task, and holds up what
/// comes after it: the turn whose input it rewrites, and the next turn when
/// it rewrites input steered into one that ended meanwhile. Answer
/// promptly. The driver reads requests while it waits, and drops a rewrite
/// where it waits when an interrupt or a close comes first (or every handle
/// is gone): that input never goes in. So a rewrite is cancel-safe: dropped
/// at an await, it leaves nothing half done.
#[async_trait]
pub trait RewritePrompt: Send + Sync {
    /// `text` as the model should read it.
    async fn rewrite_prompt(&self, text: &str) -> String;
}

haest_core::plug_ref! {
    /// A [`RewritePrompt`], shared: what [`Driven::rewriter`] returns.
    pub struct RewritePromptRef(dyn RewritePrompt);
}

/// PLUG POINT: what the session driver drives. The driver owns it on its own
/// task, runs one turn at a time, steers input that arrives mid-turn through
/// [`control`](Self::control), and makes changes only between turns.
///
/// Every method but [`control`](Self::control), [`run`](Self::run),
/// [`history`](Self::history), [`status`](Self::status) and the three changes
/// has a default: no rewrite, no gate, another program's input steered in
/// unmarked ([`mark_agent_steer`](Self::mark_agent_steer)), no inbox, no idle
/// tick, nothing to close. haest-runtime's `Runtime` implements all of it with its
/// own methods (its `next_agent_turn`, `run` and `shut_down`; its mods as the
/// [`rewriter`](Self::rewriter)), so the turn loop it documents is the one
/// the driver runs.
///
/// # Examples
///
/// A host's own conversation: an agent whose people's input carries a note,
/// whether it starts a turn or is steered into one. Only the required
/// methods and the one it changes are written out.
///
/// ```
/// use haest_core::{
///     Agent, AgentControl, AgentDeps, AgentOptions, BoxError, Effort, EventSink, Message,
///     SharedDeps, ShutWorkspace, Tools, TurnInput, TurnOutcome,
///     testing::{ScriptedProvider, text_answer},
/// };
/// use haest_session::{Driven, DrivenStatus, Hub, Input, RewritePrompt, RewritePromptRef, start};
///
/// struct FromTheDesk;
///
/// #[async_trait::async_trait]
/// impl RewritePrompt for FromTheDesk {
///     async fn rewrite_prompt(&self, text: &str) -> String {
///         format!("(from the desk) {text}")
///     }
/// }
///
/// struct Noted(Agent);
///
/// #[async_trait::async_trait]
/// impl Driven for Noted {
///     fn control(&self) -> AgentControl {
///         self.0.control()
///     }
///     async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
///         self.0.run(input, sink).await
///     }
///     fn rewriter(&self) -> Option<RewritePromptRef> {
///         Some(FromTheDesk.into())
///     }
///     fn history(&self) -> Vec<Message> {
///         self.0.history().to_vec()
///     }
///     fn status(&self) -> DrivenStatus {
///         Driven::status(&self.0)
///     }
///     fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
///         Driven::set_model_spec(&mut self.0, spec)
///     }
///     fn set_effort(&mut self, effort: Option<Effort>) {
///         self.0.set_effort(effort);
///     }
///     async fn clear(&mut self) -> Result<(), BoxError> {
///         self.0.replace_history(Vec::new());
///         Ok(())
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_session::SessionError> {
/// let model = ScriptedProvider::new([text_answer("noted")]);
/// let deps = AgentDeps::new(SharedDeps::new(model.resolver(), "/", ShutWorkspace), Tools::new(), "");
/// let agent = Agent::new(deps, AgentOptions::new("scripted:m"));
/// let session = start(Noted(agent), Hub::new("s1"));
///
/// session.turn(Input::human("the lamp is broken")).await?;
/// let history = session.history().await?.messages;
/// assert!(matches!(&history[0], Message::User(u) if u.content == "(from the desk) the lamp is broken"));
/// session.close().await;
/// # Ok(())
/// # }
/// ```
#[async_trait]
pub trait Driven: Send + 'static {
    /// The handle the driver steers and stops the running turn through.
    fn control(&self) -> AgentControl;

    /// One turn on `input` as it is (each part its own user message,
    /// [`Agent::run`]), every event to `sink` in order; what it holds is
    /// saved when the turn ends.
    ///
    /// An ending that says [`input_unread`](TurnOutcome::input_unread)
    /// hands `input` back: the turn never read it, and nothing of the
    /// conversation keeps it. After the person's stop
    /// ([`Control::Interrupt`](crate::Control::Interrupt)) a person's input
    /// goes back to its sender ([`SessionError::Unread`](crate::SessionError::Unread));
    /// otherwise the driver runs it next, a person's as theirs, rewritten
    /// once, another program's as it is (it passed the gate once), and its
    /// callers hear the turn that read it. It runs again once only: left
    /// unread a second time, a person's goes back to its sender
    /// ([`SessionError::Unreadable`](crate::SessionError::Unreadable)), and
    /// another program's callers hear that turn's end.
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome;

    /// What every person's input goes through before the model reads it,
    /// or None to take it as it is. The driver asks before each turn, and
    /// runs a person's text through it before [`human_turn`](Self::human_turn)
    /// and before steering it into the running turn. Default: None.
    fn rewriter(&self) -> Option<RewritePromptRef> {
        None
    }

    /// A turn a person started, on `text` the [`rewriter`](Self::rewriter)
    /// already ran on: made ready (held turns ride in ahead of it, each its
    /// own message, the person's message holding `text` alone), then
    /// [`run`](Self::run). An ending that says `text` went unread hands it
    /// back as [`run`](Self::run)'s does. Default: run as it is.
    async fn human_turn(&mut self, text: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        self.run(text.into(), sink).await
    }

    /// The input of the next turn nobody asked for, through the gate, each
    /// arrival its own part: None when nothing waits, or when the gate
    /// holds what does. Default: the control's unread steering, never held.
    fn next_agent_turn(&mut self) -> Option<TurnInput> {
        self.control().take_queued()
    }

    /// What the last turn left unread, and what arrived since, as one
    /// turn's input, each its own part, not yet through the gate. None when
    /// nothing waits. Default: the control's unread steering.
    fn take_unread(&mut self) -> Option<TurnInput> {
        self.control().take_queued()
    }

    /// How many arrivals wait for a turn nobody asked for, not yet taken:
    /// what [`next_agent_turn`](Self::next_agent_turn) would take, as one
    /// turn, and what a gate holds for a person's next turn (closing drops
    /// both). Every snapshot counts them in its `queued`, beside the inputs
    /// the driver queues itself (asked between turns; while a turn, a
    /// host's job or an idle tick runs, as they were when it began).
    /// Default: the control's unread steering ([`AgentControl::queued`]).
    fn waiting(&self) -> usize {
        self.control().queued()
    }

    /// Of [`waiting`](Self::waiting), what a gate holds for a person's next
    /// turn: it runs only with that turn, never on its own. Asked with
    /// `waiting`; every snapshot carries it as its `held`. Default: 0,
    /// nothing held.
    fn held(&self) -> usize {
        0
    }

    /// Whether input sent while a turn runs joins it at its next step
    /// (true), or waits for the turn to end and runs as a turn of its own
    /// after it, in the order sent (false). A person's goes through the
    /// [`rewriter`](Self::rewriter) either way. The driver asks as each
    /// turn begins. Default: true, it joins.
    fn steers_input(&self) -> bool {
        true
    }

    /// The gate another program's input passes: the input to run it with
    /// (a gate's own words ahead of it as haest's notes,
    /// [`InputPart::Note`], never inside its
    /// messages), or None when it is held until a person writes. A gate
    /// that holds input reports it in [`waiting`](Self::waiting) and in
    /// [`held`](Self::held), so every snapshot counts it. Default: never
    /// held.
    fn gate_agent(&mut self, input: TurnInput) -> Option<TurnInput> {
        Some(input)
    }

    /// Another program's `text` as it is steered into a running turn: the
    /// input the turn reads at its next step. Such input passes no gate, so
    /// this is where a host marks it as it would between turns
    /// ([`gate_agent`](Self::gate_agent)). Default: `text` as it is.
    fn mark_agent_steer(text: String) -> InputPart
    where
        Self: Sized,
    {
        text.into()
    }

    /// Resolves when something arrives for a turn (a job ended, an agent
    /// wrote). Cancel-safe: the driver waits on it beside its requests, and
    /// drops the future when a request comes first. It is called only when
    /// the driver waits on it: between turns, with no `Hold` held.
    /// Default: never.
    async fn arrival(&mut self) {
        std::future::pending::<()>().await;
    }

    /// Whether work is still out that will arrive later (a background
    /// subagent's answer). Default: none.
    fn expecting(&self) -> bool {
        false
    }

    /// How long from now until the next [`idle_tick`](Self::idle_tick) is
    /// due, or None when none is. The driver asks each time it waits between
    /// turns, a `Hold` held or not (a tick is not a turn), and sleeps that
    /// long beside its requests. It asks again at least once a minute, and
    /// ticks once the answer is a minute or less and has passed. So keep the
    /// tick's deadline and answer the time left to it by the wall clock: a
    /// tick due while the machine slept then comes within a minute of its
    /// waking. An answer over a minute that never counts down never ticks.
    /// Default: never. An [`Agent`]:
    /// [`Agent::next_cache_tick`], when its prompt cache is about to expire.
    fn next_idle_tick(&self) -> Option<Duration> {
        None
    }

    /// The idle tick that is due, between turns. `cancel` fires when a
    /// request that needs the conversation comes (input, a change, a host's
    /// job, a close) or every handle is gone: stop then, and tell nobody.
    /// Meanwhile a snapshot is answered at once and other requests wait for
    /// the tick's end; then what it changed is published. Default: nothing.
    /// An [`Agent`]: [`Agent::cache_tick`], which pings the cache or
    /// compacts as its cache policy says.
    async fn idle_tick(&mut self, cancel: &CancellationToken) {
        let _ = cancel;
    }

    /// Its background work, for a peer to stop or write to while a turn
    /// runs ([`Aside`](crate::Aside)). Asked once, when the session starts.
    /// Default: None, and the session refuses those controls.
    fn aside(&self) -> Option<crate::AsideRef> {
        None
    }

    /// The conversation as it stands, for a side question asked while a
    /// turn runs ([`Agent::view`]). Asked once, when the session starts.
    /// Default: None, and the session refuses side questions.
    fn view(&self) -> Option<AgentView> {
        None
    }

    /// What it has to offer a peer that shows it
    /// ([`Inventory`](haest_wire::Inventory) lists the parts). Asked
    /// between turns, on the session's driver: it must not block. Default:
    /// an empty one.
    fn inventory(&self) -> haest_wire::Inventory {
        haest_wire::Inventory::default()
    }

    /// The slash commands and skills it answers, with what each says of
    /// itself ([`Commands`](haest_wire::Commands) lists the parts). Asked
    /// between turns, on the session's driver: it must not block. Default:
    /// an empty one.
    fn commands(&self) -> haest_wire::Commands {
        haest_wire::Commands::default()
    }

    /// The messages, oldest first.
    fn history(&self) -> Vec<Message>;

    /// The number each message of `history` (as [`history`](Self::history)
    /// gave it) has in the session, in order, for a peer's `rewind`: None
    /// for one it holds no number of. Default: None for each.
    fn numbers_of(&self, history: &[Message]) -> Vec<Option<u64>> {
        vec![None; history.len()]
    }

    /// What it says about itself now.
    fn status(&self) -> DrivenStatus;

    /// The model from the next turn on: `spec` is a `provider:model` spec
    /// or a name the conversation's models resolve
    /// ([`ModelResolver::model_spec_for`](haest_core::ModelResolver::model_spec_for):
    /// an alias such as `haiku`).
    ///
    /// # Errors
    ///
    /// When it cannot use `spec`; nothing changes then.
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError>;

    /// The effort from the next turn on; None = the model's own default.
    fn set_effort(&mut self, effort: Option<Effort>);

    /// A fresh session: empty history.
    ///
    /// # Errors
    ///
    /// When the new session cannot be made; nothing changes then.
    async fn clear(&mut self) -> Result<(), BoxError>;

    /// Cut the conversation back to message `number` of `session` (a
    /// frame's `msg`, under the `session` its status named): every message
    /// after it is dropped from what the model reads next, and from every
    /// resume of the session. The number of the last message kept comes
    /// back: past `number` when results of its calls had to stay. Default:
    /// refused, no session file to cut ([`RewindError::NoSession`]).
    ///
    /// # Errors
    ///
    /// [`RewindError::OtherSession`] when the conversation is on another
    /// session now (a /clear numbers its new one from 1 again);
    /// [`RewindError::UnknownMessage`] when the session holds no message of
    /// that number to stop at; the others when the cut could not be made.
    /// Nothing changes then.
    async fn rewind(&mut self, session: &str, number: u64) -> Result<u64, RewindError> {
        let _ = (session, number);
        Err(RewindError::NoSession)
    }

    /// Compact at `percent` of the window from the next check on; 0 = its
    /// own settings' mark again. Default: refused, nothing to set.
    ///
    /// # Errors
    ///
    /// When it cannot: nothing changes then.
    fn set_compact_percent(&mut self, percent: u8) -> Result<(), BoxError> {
        let _ = percent;
        Err("this conversation has no compaction mark to set".into())
    }

    /// Whether it compacts while idle, before its prompt cache expires
    /// (None: as its own settings say again). Default: refused, nothing to
    /// set.
    ///
    /// # Errors
    ///
    /// When it cannot: nothing changes then.
    fn set_idle_compact(&mut self, on: Option<bool>) -> Result<(), BoxError> {
        let _ = on;
        Err("this conversation does not compact while idle".into())
    }

    /// EXPERIMENTAL: `event` was sent with `payload` ([`Control::Wake`](crate::Control::Wake)):
    /// the turn that waits for it goes on, handed out by
    /// [`next_agent_turn`](Self::next_agent_turn) after this returns.
    /// Default: refused, nothing here waits.
    ///
    /// # Errors
    ///
    /// When nothing waits for `event`; nothing changes then.
    async fn wake(&mut self, event: &str, payload: serde_json::Value) -> Result<(), BoxError> {
        let _ = payload;
        Err(format!("nothing in this conversation waits for the event \"{event}\"").into())
    }

    /// The conversation ends: stop what it started, save what it holds.
    /// Default: nothing.
    ///
    /// Also called after code on the driver's task panicked (a host's job,
    /// one of these methods): the conversation may then be cut off mid-change,
    /// a turn included, so it stops what it started and saves what it can
    /// without assuming the last turn ended.
    async fn close(&mut self) {}
}

/// A bare agent: no session file, no gate, nothing to close. Its spend is
/// its ledger's, when it has one. Its idle ticks are its prompt cache's.
#[async_trait]
impl Driven for Agent {
    fn control(&self) -> AgentControl {
        Agent::control(self)
    }

    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        Agent::run(self, input, sink).await
    }

    /// [`Agent::next_cache_tick`], from its clock's now.
    fn next_idle_tick(&self) -> Option<Duration> {
        let at = self.next_cache_tick()?;
        let now = self.deps().shared().clock().now_ms();
        Some(Duration::from_millis(at.saturating_sub(now)))
    }

    /// [`Agent::cache_tick`]: what it did, the human was told through the
    /// agent's hooks.
    async fn idle_tick(&mut self, cancel: &CancellationToken) {
        self.cache_tick(cancel).await;
    }

    fn view(&self) -> Option<AgentView> {
        Some(Agent::view(self))
    }

    fn history(&self) -> Vec<Message> {
        Agent::history(self).to_vec()
    }

    fn status(&self) -> DrivenStatus {
        let ledger = self.deps().shared().ledger();
        let spent = ledger.map(Ledger::snapshot);
        DrivenStatus {
            session: String::new(),
            model_spec: self.model_spec().to_string(),
            effort: self.effort(),
            usd: spent.as_ref().map(|s| s.usd),
            usd_estimated: spent.is_some_and(|s| s.usd_estimated),
            max_usd: ledger.map(|l| l.caps().max_usd).filter(|cap| *cap > 0.0),
            messages: Agent::history(self).len(),
            context: Some(self.context_tokens()).filter(|n| *n > 0),
            window: self.context_window(),
            // A bare agent compacts only when its host asks.
            compact_at: None,
            compactions: self.compactions(),
            prefix: self.prefix_tokens(),
            // A bare agent runs no mods, so no plan mode.
            plan_mode: false,
        }
    }

    /// A name (`haiku`) is the spec the models make of it, on the provider
    /// the agent is on where that one serves it.
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        let models = self.deps().shared().models();
        let spec = models.model_spec_for(spec, Some(self.model_spec()))?;
        models.resolve(&spec)?;
        self.set_model_spec(spec);
        Ok(())
    }

    fn set_effort(&mut self, effort: Option<Effort>) {
        Agent::set_effort(self, effort);
    }

    async fn clear(&mut self) -> Result<(), BoxError> {
        self.replace_history(Vec::new());
        Ok(())
    }
}
