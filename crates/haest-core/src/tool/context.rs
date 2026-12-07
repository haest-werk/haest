//! [`ToolContext`]: what one tool call may use.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::{Attempt, NoServices, ToolServicesRef};
use crate::{
    fs::resolve_path,
    run::{EffectKey, Journal, RecordError, Recorder, RunKey, RunStoreRef, ToolRecord},
    wind_down::WindDownWatch,
    workspace::WorkspaceRef,
};

/// What one tool call may use: where it runs, how it learns it was cancelled,
/// the workspace and the host's services.
///
/// The loop builds one per call from [`AgentDeps`](crate::AgentDeps);
/// [`ToolContext::new`] builds one to run a tool outside the loop, with
/// nothing optional set, and the `with_*` setters set what a test or a host
/// command needs.
///
/// # Examples
///
/// ```
/// use std::path::Path;
///
/// use haest_core::{ShutWorkspace, ToolContext};
///
/// let ctx = ToolContext::new("/project", ShutWorkspace).with_tool_call_id("call-1");
/// assert_eq!(ctx.resolve("src/main.rs"), Path::new("/project/src/main.rs"));
/// assert_eq!(ctx.tool_call_id(), Some("call-1"));
/// assert!(!ctx.cancel().is_cancelled());
/// ```
#[derive(Clone, Debug)]
pub struct ToolContext {
    pub(crate) cwd: PathBuf,
    pub(crate) cancel: CancellationToken,
    pub(crate) workspace: WorkspaceRef,
    pub(crate) services: ToolServicesRef,
    pub(crate) context_room_tokens: Option<u64>,
    pub(crate) tool_call_id: Option<String>,
    pub(crate) subagent: Option<String>,
    pub(crate) spill_dir: Option<PathBuf>,
    pub(crate) run_key: Option<RunKey>,
    /// The durable run's journal, where [`Self::recorder`] writes.
    pub(crate) journal: Option<Journal>,
    pub(crate) attempt: Attempt,
    /// What the call recorded before a stop, on a resumed run of it.
    pub(crate) records: Arc<[ToolRecord]>,
    pub(crate) turn_time_left: Option<Duration>,
    pub(crate) wind_down: WindDownWatch,
    pub(crate) program: bool,
    pub(crate) final_stop: Option<CancellationToken>,
}

impl ToolContext {
    /// A context for running a tool outside the loop (tests, a host command):
    /// a fresh cancel token, [`NoServices`], no context cap, no call id, no
    /// spill directory, no durable run, no turn time cap, never winding down,
    /// the model's own call.
    pub fn new(cwd: impl Into<PathBuf>, workspace: impl Into<WorkspaceRef>) -> Self {
        Self {
            cwd: cwd.into(),
            cancel: CancellationToken::new(),
            workspace: workspace.into(),
            services: NoServices.into(),
            context_room_tokens: None,
            tool_call_id: None,
            subagent: None,
            spill_dir: None,
            run_key: None,
            journal: None,
            attempt: Attempt::First,
            records: Arc::new([]),
            turn_time_left: None,
            wind_down: WindDownWatch::default(),
            program: false,
            final_stop: None,
        }
    }

    /// The working directory; [`ToolContext::resolve`] takes relative paths from it.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The turn's cancel token. It fires on abort; a tool that runs for long
    /// should stop when it does.
    pub fn cancel(&self) -> &CancellationToken {
        &self.cancel
    }

    /// The only way a tool touches files or runs a command.
    pub fn workspace(&self) -> &WorkspaceRef {
        &self.workspace
    }

    /// The host's services: publishing bytes, reporting inner calls, logging.
    pub fn services(&self) -> &ToolServicesRef {
        &self.services
    }

    /// Tokens a result may still add before the next model call hits the
    /// request cap; None when no cap is configured.
    pub fn context_room_tokens(&self) -> Option<u64> {
        self.context_room_tokens
    }

    /// This call's id; None when a tool is run outside the loop.
    pub fn tool_call_id(&self) -> Option<&str> {
        self.tool_call_id.as_deref()
    }

    /// The subagent this call is one of, by its id
    /// ([`AgentDeps::subagent`](crate::AgentDeps::subagent)); None for the
    /// conversation's own agent's calls, and outside the loop. Two
    /// agents' calls may share an id: the two tell a call apart.
    pub fn subagent(&self) -> Option<&str> {
        self.subagent.as_deref()
    }

    /// Where results too big for the context are written.
    pub fn spill_dir(&self) -> Option<&Path> {
        self.spill_dir.as_deref()
    }

    /// The durable run this call belongs to ([`crate::run`]); None outside one.
    pub fn run_key(&self) -> Option<&RunKey> {
        self.run_key.as_ref()
    }

    /// Which run of this call this is: [`Attempt::First`], or
    /// [`Attempt::Resumed`] when a resumed durable run runs it again
    /// ([`OnResume`](super::OnResume)).
    pub fn attempt(&self) -> Attempt {
        self.attempt
    }

    /// This call may have run before: [`attempt`](Self::attempt) is
    /// [`Attempt::Resumed`]. False for every first run.
    pub fn resumed(&self) -> bool {
        self.attempt == Attempt::Resumed
    }

    /// EXPERIMENTAL: what this call recorded ([`Self::record`]) before the
    /// stop, in the order written, when a resumed durable run runs it again
    /// ([`ResumeCall::Lookup`](super::ResumeCall::Lookup) or
    /// [`Rerun`](super::ResumeCall::Rerun)): the same records
    /// [`Tool::on_resume_call`](super::Tool::on_resume_call) was given (its
    /// inner calls' too). Empty on a first run.
    pub fn resumed_records(&self) -> &[ToolRecord] {
        &self.records
    }

    /// What was left of the turn's wall-clock cap
    /// ([`TurnCaps::max_turn_time`](crate::caps::TurnCaps::max_turn_time))
    /// when this step's tools started; None when the turn has no time cap or
    /// the tool runs outside the loop. The Agent tool fits a subagent's time
    /// into it.
    pub fn turn_time_left(&self) -> Option<Duration> {
        self.turn_time_left
    }

    /// Whether the turn is winding down ([`wind_down`](crate::wind_down)): a
    /// tool that would start new work asks it first, and refuses while it
    /// says so. Never, unless the host turned wind-down on.
    pub fn wind_down(&self) -> &WindDownWatch {
        &self.wind_down
    }

    /// A program made this call (a Code program's `tools.X()`), not the
    /// model: its result is data the program filters, never context the
    /// model reads. A tool may lift the caps that exist only to keep the
    /// model's context small (Read's 2,000 lines, Glob's 200 paths) and
    /// says so in its [`program_description`](super::Tool::program_description).
    /// False for the model's own calls.
    pub fn is_program(&self) -> bool {
        self.program
    }

    /// EXPERIMENTAL: cancelled, before [`cancel`](Self::cancel) fires, when
    /// the stop is final: nothing goes on with this call later (the turn's
    /// time cap, a Code program's deadline, StopCode, a resumed program that
    /// went another way). The loop sets it on every call it makes. A tool
    /// that keeps work to go on with after a stop (a subagent's run) ends it
    /// instead. None, or not cancelled: the stop may be a durable run's
    /// suspend, which a resume goes on from.
    ///
    /// # Examples
    ///
    /// ```
    /// use haest_core::{ShutWorkspace, ToolContext};
    /// use tokio_util::sync::CancellationToken;
    ///
    /// let for_good = CancellationToken::new();
    /// let ctx = ToolContext::new("/project", ShutWorkspace).with_final_stop(for_good.clone());
    /// for_good.cancel();
    /// assert!(ctx.final_stop().is_some_and(CancellationToken::is_cancelled));
    /// assert!(ToolContext::new("/project", ShutWorkspace).final_stop().is_none());
    /// ```
    pub fn final_stop(&self) -> Option<&CancellationToken> {
        self.final_stop.as_ref()
    }

    /// This context, its stop final once `for_good` is cancelled
    /// ([`Self::final_stop`]).
    #[must_use]
    pub fn with_final_stop(mut self, for_good: CancellationToken) -> Self {
        self.final_stop = Some(for_good);
        self
    }

    /// This context for a call a program makes ([`Self::is_program`]), or
    /// the model's own.
    #[must_use]
    pub fn with_program(mut self, program: bool) -> Self {
        self.program = program;
        self
    }

    /// This context in `cwd`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = cwd.into();
        self
    }

    /// This context, cancelled by `cancel`.
    #[must_use]
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// This context over `workspace`.
    #[must_use]
    pub fn with_workspace(mut self, workspace: impl Into<WorkspaceRef>) -> Self {
        self.workspace = workspace.into();
        self
    }

    /// This context with the host's `services`.
    #[must_use]
    pub fn with_services(mut self, services: impl Into<ToolServicesRef>) -> Self {
        self.services = services.into();
        self
    }

    /// This context with `tokens` of room before the request cap.
    #[must_use]
    pub fn with_context_room_tokens(mut self, tokens: u64) -> Self {
        self.context_room_tokens = Some(tokens);
        self
    }

    /// This context for the call `id`.
    #[must_use]
    pub fn with_tool_call_id(mut self, id: impl Into<String>) -> Self {
        self.tool_call_id = Some(id.into());
        self
    }

    /// This context for a call of the subagent `id` ([`Self::subagent`]).
    #[must_use]
    pub fn with_subagent(mut self, id: impl Into<String>) -> Self {
        self.subagent = Some(id.into());
        self
    }

    /// This context, spilling big results into `dir`. Without it they are
    /// spilled nowhere.
    #[must_use]
    pub fn with_spill_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.spill_dir = Some(dir.into());
        self
    }

    /// This context inside the durable run `key`. Without it the call
    /// belongs to no durable run.
    #[must_use]
    pub fn with_run_key(mut self, key: RunKey) -> Self {
        self.run_key = Some(key);
        self
    }

    /// This context for the `attempt` run of its call ([`Self::attempt`]).
    #[must_use]
    pub fn with_attempt(mut self, attempt: Attempt) -> Self {
        self.attempt = attempt;
        self
    }

    /// EXPERIMENTAL: this context for a resumed run of a call that recorded
    /// `records` before the stop ([`Self::resumed_records`]); the attempt is
    /// [`Attempt::Resumed`].
    #[must_use]
    pub fn with_resumed_records(mut self, records: impl Into<Arc<[ToolRecord]>>) -> Self {
        self.attempt = Attempt::Resumed;
        self.records = records.into();
        self
    }

    /// EXPERIMENTAL: this context inside the durable run `key` kept in
    /// `store`: [`Self::run_key`] is `key`, and [`Self::recorder`] writes
    /// the call's records there. For a host that runs a tool outside the
    /// loop as part of a durable run of its own, and for tests.
    ///
    /// ```
    /// use haest_core::{
    ///     ShutWorkspace, ToolContext,
    ///     run::{MemoryRunStore, RunKey},
    /// };
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::run::RecordError> {
    /// let store = MemoryRunStore::new();
    /// let key = RunKey::new("job");
    /// let ctx = ToolContext::new("/", ShutWorkspace)
    ///     .with_tool_call_id("c1")
    ///     .with_durable_run(key.clone(), store.clone());
    /// assert!(ctx.recorder().is_on());
    /// ctx.record(&"started").await?;
    /// assert!(store.lines(&key)[0].contains("\"tool_state\""));
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn with_durable_run(mut self, key: RunKey, store: impl Into<RunStoreRef>) -> Self {
        let store = store.into();
        self.journal = Some(Journal::new(key.clone(), store.sink(&key)));
        self.run_key = Some(key);
        self
    }

    /// EXPERIMENTAL: this context inside the durable run `call` is in, if it
    /// is in one: its [`run_key`](Self::run_key), and its records written
    /// where `call`'s are. For a call a tool makes of its own (a Code
    /// program's): give it the id `<call's id>.<n>`
    /// ([`with_tool_call_id`](Self::with_tool_call_id)), and a resumed run
    /// hands the caller the inner calls' records with its own
    /// ([`Tool::on_resume_call`](super::Tool::on_resume_call)). Outside a
    /// durable run it is in none either.
    #[must_use]
    pub fn with_durable_run_of(mut self, call: &ToolContext) -> Self {
        self.journal = call.journal.clone();
        self.run_key = call.run_key.clone();
        self
    }

    /// This context with `left` of the turn's time cap. Without it the turn
    /// has no time cap.
    #[must_use]
    pub fn with_turn_time_left(mut self, left: Duration) -> Self {
        self.turn_time_left = Some(left);
        self
    }

    /// This context, winding down as `watch` says.
    #[must_use]
    pub fn with_wind_down(mut self, watch: WindDownWatch) -> Self {
        self.wind_down = watch;
        self
    }

    /// A path the model gave, made absolute: a relative one is taken from
    /// `cwd`, and `.` / `..` are resolved without touching any file system.
    pub fn resolve(&self, p: &str) -> PathBuf {
        resolve_path(&self.cwd, p)
    }

    /// This call's effect key ([`RunKey::effect_key`]): the same every time
    /// the run runs this call, resumed or not. Hand it to an outside API as
    /// its idempotency key. None outside a durable run, or with no call id.
    pub fn effect_key(&self) -> Option<EffectKey> {
        let id = self.tool_call_id.as_deref()?;
        Some(self.run_key.as_ref()?.effect_key(id))
    }

    /// Where this call writes its own durable state ([`Recorder`]): a
    /// `tool_state` record of the call in its durable run, handed back to the
    /// tool on resume ([`Tool::on_resume_call`](super::Tool::on_resume_call)).
    /// Off (it records nothing) outside a durable run, or with no call id.
    pub fn recorder(&self) -> Recorder {
        match (&self.journal, &self.tool_call_id) {
            (Some(journal), Some(id)) => Recorder::new(journal.clone(), id),
            _ => Recorder::off(),
        }
    }

    /// `state` recorded for this call, through [`Self::recorder`]: in the
    /// run's store when this returns, nothing outside a durable run.
    ///
    /// # Errors
    ///
    /// [`RecordError::Encode`] when `state` is not JSON;
    /// [`RecordError::Write`] when it did not land.
    pub async fn record<T: Serialize + ?Sized>(&self, state: &T) -> Result<(), RecordError> {
        self.recorder().record(state).await
    }
}

#[cfg(test)]
mod tests;
