//! A built conversation ([`Runtime`]): its turns, what a host changes on it
//! while it runs (the model, the effort, a fresh session, the skill list) and
//! its end. Each change goes to the agent, the
//! [`RuntimeHooks`] and the session file together; the
//! hooks' own setters are crate-private, so these are the only way to make
//! one all three see.

use std::{fmt, path::PathBuf, sync::Arc, time::Duration};

use haest_code::BackgroundCode;
use haest_core::{
    Agent, Effort, EventSink, ModelError, TurnInput, TurnOutcome,
    compaction::CompactionError,
    fs::FsRef,
    now_ms,
    session::{EffortChange, SessionRecord},
    skills::{Skill, SkillScanRoots, Skills, skills_in},
    task_board::TaskBoard,
};
use haest_mcp::McpHub;
use haest_mods::{ApprovalGate, Mods, PlanMod};
use haest_providers::ModelAliases;
use haest_tools::{JobHub, SubagentHub};
use tokio_util::sync::CancellationToken;

use crate::{
    RuntimeHooks, SessionFileError,
    hooks::Compact,
    inbox::InboxQueue,
    main_input::MainInput,
    mods,
    store::{new_session, record_start},
    world::{kill_jobs, release_jobs},
};

mod durable;
mod main_turn;
mod rewind;
mod taken_in;

use self::{main_turn::main_turn, taken_in::TakenIn};

/// How long a shutdown waits for the subagents it suspended to stop: each
/// one's run records what it did up to there.
const SUSPEND_GRACE: Duration = Duration::from_secs(3);

/// A built conversation: the agent, and everything it runs on.
///
/// [`build`](fn@crate::build) returns one. The host runs the human's turns with
/// [`human_turn`](Self::human_turn), then every turn the inbox holds
/// ([`next_agent_turn`](Self::next_agent_turn), run with [`run`](Self::run));
/// changes the model, the effort, the session or the skills through the
/// methods here, which keep the agent, the hooks and the session file in step;
/// and ends with [`shut_down`](Self::shut_down). The crate docs show a host's
/// turn loop.
///
/// `U` is the host's own [`Ui`](crate::Ui) type, so [`ui`](Self::ui) gives it
/// back as the host made it.
///
/// Every part it runs on is read with the getter of its name. The services
/// among them ([`hooks`](Self::hooks), [`mcp`](Self::mcp),
/// [`subagents`](Self::subagents), [`jobs`](Self::jobs), ...) are cheap
/// handles: a host that hands the runtime on (to a session) clones the ones
/// it still needs first.
pub struct Runtime<U> {
    /// The main agent. Only the methods here change it, so the hooks and the
    /// session file always know its model and effort.
    pub(crate) agent: Agent,
    pub(crate) hooks: RuntimeHooks,
    pub(crate) ui: Arc<U>,
    pub(crate) fs: FsRef,
    pub(crate) board: TaskBoard,
    pub(crate) skills: Skills,
    /// Where the skills were found at the start; the sandbox mounts these.
    pub(crate) skill_roots: SkillScanRoots,
    pub(crate) mcp: McpHub,
    pub(crate) mods: Mods,
    /// Plan mode (one of `mods`): a clone shares its switch.
    pub(crate) plan: PlanMod,
    pub(crate) gate: ApprovalGate,
    /// The tools the human refused for the session (`/disable-tool`).
    pub(crate) refused: crate::refused::RefusedTools,
    /// The model aliases names resolve by (`/alias` changes them); the
    /// registry holds a clone of the same set.
    pub(crate) aliases: ModelAliases,
    /// Where `/alias` saves the user's aliases; None: nowhere.
    pub(crate) alias_file: Option<PathBuf>,
    pub(crate) inbox: InboxQueue,
    pub(crate) subagents: SubagentHub,
    pub(crate) jobs: Option<JobHub>,
    /// Main's Code programs in the background; None unless the
    /// `code_background` setting (and `code`) is on.
    pub(crate) background_code: Option<BackgroundCode>,
    /// The loops (`/loop`, `ScheduleWakeup`, the Cron tools); None unless
    /// the `loops` setting is on.
    pub(crate) loops: Option<crate::loops::LoopHub>,
    /// The automations; None unless the `automations` setting is on
    /// (feature `automations`).
    #[cfg(feature = "automations")]
    pub(crate) automations: Option<crate::automations::Automations>,
    /// Durable turns, when the `durable` setting is on (feature `durable`).
    #[cfg(feature = "durable")]
    pub(crate) durable: Option<crate::durable::Durable>,
}

/// The parts it runs on; the host's UI is left out.
impl<U> fmt::Debug for Runtime<U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime")
            .field("agent", &self.agent)
            .field("hooks", &self.hooks)
            .field("board", &self.board)
            .field("skills", &self.skills)
            .field("mcp", &self.mcp)
            .field("mods", &self.mods)
            .field("gate", &self.gate)
            .field("inbox", &self.inbox)
            .field("subagents", &self.subagents)
            .field("jobs", &self.jobs)
            .field("background_code", &self.background_code)
            .finish_non_exhaustive()
    }
}

impl<U> Runtime<U> {
    /// The main agent, to read: its history, model, effort and deps, and
    /// [`Agent::control`] to steer or stop the turn running.
    pub fn agent(&self) -> &Agent {
        &self.agent
    }

    /// What the agent reports to: the session file, the [`Ui`](crate::Ui),
    /// the current model and effort, compaction.
    pub fn hooks(&self) -> &RuntimeHooks {
        &self.hooks
    }

    /// The host's own UI, as it handed it to [`build`](fn@crate::build).
    pub fn ui(&self) -> &U {
        &self.ui
    }

    /// Where the conversation reads and writes: the world's
    /// [`fs`](crate::World::fs).
    pub fn fs(&self) -> &FsRef {
        &self.fs
    }

    /// The task list, saved to the session file on every change.
    pub fn board(&self) -> &TaskBoard {
        &self.board
    }

    /// The skills offered now: the Skill tool and the system prompt read
    /// this list. [`rescan_skills`](Self::rescan_skills) reads the skill
    /// dirs again; [`Skills::replace`] puts a list of the host's own.
    pub fn skills(&self) -> &Skills {
        &self.skills
    }

    /// The connected MCP servers. [`shut_down`](Self::shut_down) closes them.
    pub fn mcp(&self) -> &McpHub {
        &self.mcp
    }

    /// Plan mode, one of [`mods`](Self::mods): whether it is on now.
    pub fn plan(&self) -> &PlanMod {
        &self.plan
    }

    /// The mods turned on: the approval mod, plan mode, the human's and the
    /// project's. [`human_turn`](Self::human_turn) passes the human's text
    /// through their `rewrite_prompt`; a host runs their commands.
    pub fn mods(&self) -> &Mods {
        &self.mods
    }

    /// The human's Allow / Deny every mod's ask goes through, with the
    /// ALWAYS answers given so far; [`revoke`](ApprovalGate::revoke) takes
    /// a tool's back.
    pub fn gate(&self) -> &ApprovalGate {
        &self.gate
    }

    /// Turns the human did not start, waiting for main.
    pub fn inbox(&self) -> &InboxQueue {
        &self.inbox
    }

    /// The same, for a host that runs its own turn loop over it.
    pub fn inbox_mut(&mut self) -> &mut InboxQueue {
        &mut self.inbox
    }

    /// Main's subagents (none run when the `agents` setting is off).
    /// [`shut_down`](Self::shut_down) stops them.
    pub fn subagents(&self) -> &SubagentHub {
        &self.subagents
    }

    /// Background shell jobs; None unless Bash runs in the real workspace.
    /// [`shut_down`](Self::shut_down) kills them, and so does
    /// [`kill_jobs`].
    pub fn jobs(&self) -> Option<&JobHub> {
        self.jobs.as_ref()
    }

    /// Main's Code programs running in the background (`run_in_background`);
    /// None unless the `code_background` setting is on. What each printed
    /// arrives in the [`inbox`](Self::inbox) when it ends;
    /// [`shut_down`](Self::shut_down) stops them unheard.
    pub fn background_code(&self) -> Option<&BackgroundCode> {
        self.background_code.as_ref()
    }

    /// A turn the human started: `text` through the mods' prompt rewrite
    /// (`prompt.submit`), with what the inbox's gate held riding in ahead of
    /// it, each its own message ([`InboxQueue::human`]), then
    /// [`run`](Self::run). The rewrite is
    /// in the busy period too: a stop while a hook has the text keeps it
    /// from running. With durable turns on, such a stop also ends for good
    /// the turn it would have gone on with first (one a resumed session
    /// stopped part way in, or one that waits): that turn begins stopped,
    /// and a stored run that begins stopped records its end
    /// ([`AgentControl::busy`](haest_core::AgentControl::busy)).
    pub async fn human_turn(&mut self, text: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        let _busy = self.agent.control().busy();
        let text = self.mods.rewrite_prompt(text).await;
        let input = self.inbox.human_input(&text);
        self.run_input(input, sink).await
    }

    /// The input of the next turn the human did not start (a background job
    /// that exited, a subagent's message for main, each its own message;
    /// and first of all, with feature `durable`, a durable turn a resumed
    /// session stopped part way in: an input with no part, past the gate),
    /// through the gate. None
    /// when nothing waits, or when the gate holds what does: it then rides in
    /// with the human's next turn. Run each with [`run`](Self::run) until
    /// this is None.
    ///
    /// EXPERIMENTAL (feature `durable`): None too after a durable turn this
    /// process suspended ([`AgentControl::suspend`](haest_core::AgentControl::suspend)):
    /// it stays the conversation's last turn, so a resume goes on with it,
    /// and what waits rides in with the human's next turn.
    pub fn next_agent_turn(&mut self) -> Option<TurnInput> {
        if self.turn_suspended() {
            return None;
        }
        // A resumed session's durable turn that never ended goes on first,
        // past the gate: the human started it.
        #[cfg(feature = "durable")]
        if self
            .durable
            .as_ref()
            .is_some_and(crate::durable::Durable::has_unfinished)
        {
            return Some(TurnInput::new());
        }
        let control = self.agent.control();
        loop {
            let waiting = self.inbox.take(&control)?;
            if let Some(input) = self.inbox.agent_turn(waiting) {
                return Some(input);
            }
        }
    }

    /// One turn of main on `input` as it is, every event to `sink`: what
    /// reaches the [`inbox`](Self::inbox) while it runs is steered into it,
    /// and the session file is flushed when it ends.
    ///
    /// With the `durable` setting on (feature `durable`), the turn is a
    /// durable run kept in the session file. A turn a resumed session
    /// stopped part way in ([`unfinished_turn`][unfinished]), or
    /// one whose wait is over, goes on first, then `input` runs as a turn of
    /// its own; when that turn waits again, `input` ends that wait and is
    /// steered into it, as into a turn whose wait is not over. `input` does
    /// not run when it is empty, when that turn ended aborted, or when the
    /// human stopped it
    /// ([`AgentControl::interrupted`](haest_core::AgentControl::interrupted)),
    /// whatever it ended on; nor when, steered into a turn that waited, that
    /// turn ended before it read it with no stop (its resume failed, a hook
    /// ended it, the time cap, the wait's end could not be written). The
    /// ending returned is then that turn's, and says `input` was never read
    /// ([`TurnOutcome::input_unread`]): it is the caller's again, nothing
    /// keeps it.
    ///
    /// The whole call is one busy period ([`AgentControl::busy`](haest_core::AgentControl::busy)):
    /// a stop anywhere in it, between the turn that goes on and `input`'s
    /// included, keeps `input` from running.
    ///
    #[cfg_attr(feature = "durable", doc = "[unfinished]: Self::unfinished_turn")]
    #[cfg_attr(
        not(feature = "durable"),
        doc = concat!(
            "[unfinished]: https://docs.rs/haest-runtime/",
            env!("CARGO_PKG_VERSION"),
            "/haest_runtime/struct.Runtime.html#method.unfinished_turn"
        )
    )]
    pub async fn run(
        &mut self,
        input: impl Into<TurnInput>,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        self.run_input(MainInput::own(input.into()), sink).await
    }

    /// [`run`](Self::run) on `input`: what the gate held for it is the
    /// gate's again when the turn never read it ([`InboxQueue::give_back`]).
    pub(crate) async fn run_input(
        &mut self,
        input: MainInput,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        let control = self.agent.control();
        let _busy = control.busy();
        let Self {
            agent,
            hooks,
            inbox,
            subagents,
            jobs,
            background_code,
            loops,
            #[cfg(feature = "automations")]
            automations,
            #[cfg(feature = "durable")]
            durable,
            ..
        } = self;
        #[cfg(feature = "automations")]
        if let Some(automations) = automations {
            automations.turn_began();
        }
        let end = {
            // What main takes in may hold a durable background subagent's
            // answer, a durable program's result, or the notice of a
            // durable run's job's end: noted handed (told) then, not before.
            let jobs = jobs.as_ref();
            let mut sink = TakenIn {
                hooks,
                subagents,
                jobs,
                programs: background_code.as_ref(),
                letters: inbox.letters(),
                #[cfg(feature = "automations")]
                automations: automations.as_ref(),
                sink,
            };
            let sink = &mut sink;
            let run = main_turn(
                agent,
                #[cfg(feature = "durable")]
                durable.as_mut(),
                &input,
                jobs,
                sink,
            );
            tokio::pin!(run);
            loop {
                tokio::select! {
                    end = &mut run => break end,
                    Some(text) = inbox.arrival() => {
                        inbox.steer(&control, text);
                    }
                }
            }
        };
        #[cfg(feature = "automations")]
        if let Some(automations) = automations {
            automations.turn_over(&crate::automations::TurnSaid {
                error: end.error.as_deref(),
                tokens: agent.context_tokens(),
                window: agent.context_window(),
            });
        }
        if end.input_unread {
            inbox.letters().unread(input.input());
            inbox.give_back(input);
        } else if let Some(loops) = loops {
            // Every main turn passes here, an answer or not: a loop's run
            // it took in is read (D106), so the loop's next slot runs.
            loops.turn_over();
        }
        // The turn that held the calls of the subagents a resume brought
        // back is over: an answer still waiting for one goes to main.
        #[cfg(feature = "durable")]
        if !durable
            .as_ref()
            .is_some_and(crate::durable::Durable::turn_open)
        {
            subagents.stop_awaiting();
        }
        // A call the API refused for main's edit of its history file ended
        // the turn: the history from before the edit comes back now, so the
        // flush writes it before a `-p` run exits.
        hooks.restore_rejected(agent);
        hooks.flush().await;
        end
    }

    /// The end of the conversation: the automations' commands stopped, main's
    /// Code programs in the background stopped (unheard), the subagents stopped, the background
    /// jobs killed (and waited for, at most 3 seconds, so none outlives the
    /// host), the MCP servers closed, the session file flushed and (feature
    /// `durable`) the alarm of a turn that waits disarmed. Returns
    /// what was still running, for the host to tell the human.
    ///
    /// EXPERIMENTAL (feature `durable`): when the conversation's last durable
    /// turn is not over (it was suspended, failed, or waits: a resume goes
    /// on with it), its background jobs are let go instead
    /// ([`release_jobs`]): they run on, and the resumed
    /// session takes them on again. Its subagents are suspended
    /// ([`SubagentHub::suspend_all`]): each goes on from its own run when
    /// the session is resumed (one outside a durable run is stopped, and
    /// counted so), and so are its Code programs in the background
    /// ([`BackgroundCode::suspend_all`]: each runs again at the resume). A
    /// turn that ended (an answer, a cap, the human's interrupt) takes its
    /// jobs, subagents and programs with it: they are stopped for good
    /// ([`SubagentHub::end_all`]), so no resume takes one on again. Either way every subagent whose turn has not ended is waited
    /// for, at most 3 seconds, so each one's run records where it stopped:
    /// one stopped before this ([`SubagentHub::stop_all`]) too, and counted
    /// in [`ShutDown::subagents`]. With the `durable` setting off the
    /// subagents are stopped and not waited for.
    pub async fn shut_down(&self) -> ShutDown {
        // First: nothing may start a turn or a command any more.
        #[cfg(feature = "automations")]
        if let Some(automations) = &self.automations {
            automations.stop().await;
        }
        #[cfg(feature = "durable")]
        let (durable, keep) = match &self.durable {
            Some(durable) => (true, durable.turn_open()),
            None => (false, false),
        };
        #[cfg(not(feature = "durable"))]
        let (durable, keep) = (false, false);
        // The programs first: a subagent one still runs is stopped with them
        // (suspended, in a durable run: it goes on when its program does).
        let stopped = self.stop_programs(keep).await;
        let (programs, suspended_programs) = if keep { (0, stopped) } else { (stopped, 0) };
        let (subagents, suspended) = if durable {
            let halted = if keep {
                self.subagents.suspend_all()
            } else {
                // Done with for good: none is taken on again by a resume.
                self.subagents.end_all()
            };
            if halted.total() > 0 || stopped > 0 {
                // Each one's run keeps what it did up to here, or ends.
                self.subagents.settled(SUSPEND_GRACE).await;
            }
            (halted.stopped, halted.suspended)
        } else {
            let running = self.subagents.running().len();
            self.subagents.stop_all();
            (running, 0)
        };
        let (jobs, released) = match &self.jobs {
            Some(jobs) if keep => {
                let running = jobs.running().len();
                let released = release_jobs(jobs).await;
                // A job a member started meanwhile may be let go too.
                (running.saturating_sub(released), released)
            }
            Some(jobs) => (kill_jobs(jobs).await, 0),
            None => (0, 0),
        };
        self.mcp.close().await;
        self.hooks.flush().await;
        #[cfg(feature = "durable")]
        if let Some(durable) = &self.durable {
            durable.flush_runs().await;
            durable.disarm();
        }
        ShutDown {
            subagents,
            jobs,
            released,
            suspended,
            programs,
            suspended_programs,
        }
    }

    /// Stop main's Code programs in the background, for good, or (`keep`:
    /// a durable turn not over) suspended for a resume to run again, and
    /// wait for them (at most 3 seconds) to let their engines and calls go:
    /// how many ran.
    async fn stop_programs(&self, keep: bool) -> usize {
        let Some(programs) = &self.background_code else {
            return 0;
        };
        let running = if keep {
            programs.suspend_all()
        } else {
            programs.stop_all()
        };
        if running > 0 {
            let _ = tokio::time::timeout(SUSPEND_GRACE, programs.stopped()).await;
        }
        running
    }

    /// Compact main's conversation now (the human's /compact): the older
    /// messages become one summary, the latest are kept, and the session file
    /// records it. Each summary call's cost goes on the conversation's spend
    /// as it comes back, summary or not. A conversation too short to cut says
    /// so to the [`Ui`](crate::Ui). `cancel` stops the summary call.
    ///
    /// Dropped before it returns (a host that gives up on it), it has booked
    /// every summary call that came back; the call still running is lost with
    /// its bill, which never came, and the history is as it was. To book that
    /// call too, fire `cancel` and await it.
    ///
    /// # Errors
    ///
    /// When no summary came out: the history is as it was. The error is said
    /// to the [`Ui`](crate::Ui) already, unless `cancel` fired.
    pub async fn compact(&mut self, cancel: &CancellationToken) -> Result<(), CompactionError> {
        let by = Compact::Manual;
        self.hooks.compact_now(&mut self.agent, cancel, by).await
    }

    /// The id of the session file records go to now; [`clear`](Self::clear)
    /// changes it. A host shows it so the human can resume the session.
    pub fn session_id(&self) -> String {
        self.hooks.store().session_id().to_string()
    }

    /// Main's model from the next model call on, and, unless the
    /// `subagent_model` setting names one, what a subagent starts on from
    /// now. The session file records it, so a resume keeps it.
    ///
    /// `name` is a spec, or a name the models resolve
    /// ([`ModelResolver::model_spec_for`](haest_core::ModelResolver::model_spec_for):
    /// an alias such as `haiku`, a model id without its provider), on the
    /// provider main is on where that one serves it. It returns the spec
    /// main runs on now, which is what the session records.
    ///
    /// # Errors
    ///
    /// When `name` does not resolve (an unknown provider or name, no key
    /// for it): then nothing changes.
    pub fn set_model_spec(&mut self, name: &str) -> Result<String, ModelError> {
        let models = self.agent.deps().shared().models();
        let spec = ModelAliases::runs_on(models.as_ref(), name, Some(self.agent.model_spec()))?;
        self.agent.set_model_spec(&spec);
        self.hooks.set_model_spec(&spec);
        self.hooks.append(&SessionRecord::Config {
            t: now_ms(),
            model_spec: Some(spec.clone()),
            effort: EffortChange::Unchanged,
        });
        Ok(spec)
    }

    /// The model aliases names resolve by: haest's own and the user's
    /// ([`RuntimeInputs::with_model_aliases`](crate::RuntimeInputs::with_model_aliases)).
    /// An alias set or removed on it is set or removed for every agent of
    /// the conversation.
    pub fn model_aliases(&self) -> &ModelAliases {
        &self.aliases
    }

    /// Main's effort from the next call on (None = the model's default), and
    /// what a subagent starts on from now; recorded like the model. A model
    /// the catalog says does not take this effort is sent the lowest one it
    /// takes, and the [`Ui`](crate::Ui) is told once.
    pub fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
        self.hooks.set_effort(effort);
        self.hooks.append(&SessionRecord::Config {
            t: now_ms(),
            model_spec: None,
            effort: effort.into(),
        });
    }

    /// A fresh session (the human's /clear): new id, new file, empty history
    /// and task list, on the same model, effort and refused tools
    /// ([`set_tool_refused`](Self::set_tool_refused)); the ledger (the spend so
    /// far) and the human's caps carry over, one for a while until its moment. The old session stays on disk and still resumes:
    /// this run holds the new one from now on, and lets the old one go.
    ///
    /// # Errors
    ///
    /// When the new session is in use or its file cannot be created. It is
    /// held, then created, header first, before anything switches to it, so
    /// then nothing changes.
    pub async fn clear(&mut self) -> Result<(), SessionFileError> {
        let ui = self.hooks.ui().clone();
        let store = new_session(&self.fs, self.hooks.settings(), ui).await?;
        // A loop runs a prompt of the old conversation: none goes on. Each
        // is ended before the switch, so with durable turns its end is in
        // the old session's file and a resume of it brings none back.
        let stopped = self
            .loops
            .as_ref()
            .map_or(0, crate::loops::LoopHub::stop_all);
        // Nor does an automation, for the same reason.
        #[cfg(feature = "automations")]
        let ended =
            (self.automations.as_ref()).map_or(0, crate::automations::Automations::remove_all);
        #[cfg(not(feature = "automations"))]
        let ended = 0;
        // Landed before the old file is let go: a quit right after the
        // /clear must not bring them back in a resume of it.
        if stopped + ended > 0 {
            self.hooks.flush().await;
        }
        self.hooks.swap_store(store);
        #[cfg(feature = "durable")]
        if let Some(durable) = self.durable.as_mut() {
            durable.switch(&self.hooks);
            // The new session's jobs go beside its file; the old one's run
            // on, watched, and stay in its file.
            if let Some(jobs) = &self.jobs {
                jobs.set_durable(Some(durable.jobs()));
            }
        }
        mods::name_session(&self.mods, &self.hooks);
        self.agent.replace_history(Vec::new());
        self.hooks.history_replaced();
        // Main no longer knows the subagents kept after a cap to be resumed.
        self.subagents.clear_kept();
        self.board.restore(Vec::new());
        self.hooks.ui().tasks(&[]);
        if stopped > 0 {
            self.hooks
                .info(&format!("Stopped {stopped} loop(s) with the old session."));
        }
        if ended > 0 {
            self.hooks.info(&format!(
                "Stopped {ended} automation(s) with the old session."
            ));
        }
        record_start(&self.hooks, &self.agent);
        // The refused tools are the conversation's: the new session keeps them.
        if !self.refused.names().is_empty() {
            self.refused.record(&self.hooks);
        }
        Ok(())
    }

    /// The loops' runs that are due, into the inbox, a turn each
    /// ([`LoopHub::fire_due`](crate::loops::LoopHub::fire_due)): between
    /// turns only.
    #[cfg(feature = "session")]
    pub(crate) fn fire_loops(&self) {
        if let Some(loops) = &self.loops {
            loops.fire_due();
        }
    }

    /// The skill dirs found at the start, read again: a skill added to one
    /// is offered from now on. A plugin installed since the start is not (its
    /// dir is not in the sandbox); a new conversation picks it up.
    ///
    /// Returns the skills found, which [`skills`](Self::skills) now holds.
    pub async fn rescan_skills(&self) -> Vec<Skill> {
        let found = skills_in(self.fs.as_ref(), &self.skill_roots).await;
        self.skills.replace(found.clone());
        found
    }
}

/// What [`Runtime::shut_down`] stopped. haest may count more in a minor
/// release, so a host reads its fields and never builds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShutDown {
    /// Subagents stopped: still running, or (durable turns on) stopped
    /// before and not ended yet.
    pub subagents: usize,
    /// Background jobs that were still running, now killed.
    pub jobs: usize,
    /// EXPERIMENTAL (feature `durable`): a durable turn's background jobs
    /// let go, running on for the session's resume.
    pub released: usize,
    /// EXPERIMENTAL (feature `durable`): subagents of a durable turn that
    /// was not over, suspended: each goes on from its own run when the
    /// session is resumed. Not counted in `subagents`.
    pub suspended: usize,
    /// Code programs that were still running in the background, now
    /// stopped: what they would have printed never arrives.
    pub programs: usize,
    /// EXPERIMENTAL (feature `durable`): Code programs in the background of
    /// a session whose durable turn was not over, suspended: each runs
    /// again when the session is resumed. Not counted in `programs`.
    pub suspended_programs: usize,
}
