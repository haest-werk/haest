//! Running turns: the session runs them (haest-session's driver over the
//! runtime). What reaches main's inbox while a turn runs is steered into it;
//! what is left runs as the next turn, through the gate
//! (`inbox.rs`); the session file is flushed after every turn. Here: Ctrl+C,
//! print mode's wait for background work, and the exit code.

use std::{
    io::IsTerminal,
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use haest::{
    AgentControl, StopReason, TurnOutcome,
    code::BackgroundCode,
    runtime::{RuntimeHooks, kill_jobs, release_jobs},
    session::{Body, Frame, Input, SessionHandle, Subscription},
    tools::{JobHub, SubagentHub},
    wire::{Outbound, State},
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::{
    render::{Exit, QUIT},
    term::{Runtime, Term},
};

/// The conversation, running: a session over the runtime.
pub(crate) type Session = SessionHandle<Runtime>;

/// How long the second Ctrl+C gives the cancelled turn to end on its own, and
/// then the session writer to land what it holds, before haest exits anyway.
const QUIT_GRACE: Duration = Duration::from_secs(1);

/// How often the second Ctrl+C looks whether the turn has ended.
const QUIT_POLL: Duration = Duration::from_millis(20);

/// The second Ctrl+C, before haest exits: the turn, cancelled at the first, gets
/// `grace` to end (`ended` resolves when it has), so a tool that heeds the stop
/// is answered and the answer queued; then the subagents are stopped, the
/// background jobs are killed and the session writer's queue lands, within
/// `grace` too. What does not make it in time is left (replay repairs a call
/// left unanswered): haest exits promptly.
///
/// `release`: the turn was suspended, not ended (a supervisor's SIGINT), so a
/// durable turn's jobs are let go instead, to run on for its resume
/// ([`release_jobs`]); the rest are killed all the same.
///
/// `subagents`, with durable turns on (none else: they go with the process,
/// as they always did): a suspended turn's are suspended
/// ([`SubagentHub::suspend_all`]), an ended turn's durable background ones
/// are done with ([`SubagentHub::end_all`]: noted so, landing with the
/// session writer's queue), so no resume takes one on again. None is waited
/// for.
async fn wind_down(
    ended: impl Future<Output = ()>,
    hooks: &RuntimeHooks,
    (jobs, subagents): (Option<&JobHub>, Option<&SubagentHub>),
    release: bool,
    grace: Duration,
) {
    let _ = tokio::time::timeout(grace, ended).await;
    match subagents {
        Some(subagents) if release => {
            subagents.suspend_all();
        }
        Some(subagents) => {
            subagents.end_all();
        }
        None => {}
    }
    match jobs {
        Some(jobs) if release => {
            release_jobs(jobs).await;
        }
        Some(jobs) => {
            kill_jobs(jobs).await;
        }
        None => {}
    }
    let _ = tokio::time::timeout(grace, hooks.flush()).await;
}

/// Resolves once the turn `control` steers has ended.
async fn turn_ended(control: &AgentControl) {
    while control.running() {
        tokio::time::sleep(QUIT_POLL).await;
    }
}

/// What Ctrl+C reaches while the session owns the runtime: taken from it
/// before it starts.
pub(crate) struct Brakes {
    control: AgentControl,
    hooks: RuntimeHooks,
    jobs: Option<JobHub>,
    subagents: SubagentHub,
    /// Main's Code programs in the background (`code_background`).
    programs: Option<BackgroundCode>,
    /// No terminal on stdin: a SIGINT comes from a supervisor (a CI cancel,
    /// `timeout -s INT`, a parent over `--stdio`), not a person, and
    /// suspends a durable turn so a resume goes on with it
    /// ([`AgentControl::suspend`]). With a terminal it is the human's
    /// interrupt, which ends it.
    supervised: bool,
    /// Durable turns are on (the `durable` setting): the second Ctrl+C
    /// settles the subagents' runs too ([`wind_down`]).
    durable: bool,
}

impl Brakes {
    pub(crate) fn of(rt: &Runtime, durable: bool) -> Self {
        Self {
            control: rt.agent().control(),
            hooks: rt.hooks().clone(),
            jobs: rt.jobs().cloned(),
            subagents: rt.subagents().clone(),
            programs: rt.background_code().cloned(),
            supervised: !std::io::stdin().is_terminal(),
            durable,
        }
    }

    /// Stop the running turn as a SIGINT does ([`Self::supervised`]).
    fn stop_turn(&self) {
        if self.supervised {
            self.control.suspend();
        } else {
            self.control.abort();
        }
    }

    /// `text` on the terminal, as a warning.
    pub(crate) fn warn(&self, text: &str) {
        self.hooks.warn(text);
    }

    /// Ctrl+C between turns in print mode: what the wait waits for stops,
    /// the Code programs in the background (unheard) and the subagents.
    fn stop_background(&self) {
        let programs = self.programs.as_ref().map_or(0, BackgroundCode::stop_all);
        if programs > 0 {
            self.hooks
                .warn("Stopping the subagents and the Code programs in the background.");
        } else {
            self.hooks.warn("Stopping the subagents.");
        }
        self.subagents.stop_all();
    }

    /// The second Ctrl+C, with durable turns on: a suspended turn's Code
    /// programs in the background are suspended, to run again at its
    /// resume; an ended turn's are done with (noted so, landing with the
    /// session writer's queue in [`wind_down`]), so no resume runs one
    /// again. Without durable turns they go with the process.
    fn halt_programs(&self) {
        match &self.programs {
            Some(programs) if self.durable && self.supervised => {
                programs.suspend_all();
            }
            Some(programs) if self.durable => {
                programs.stop_all();
            }
            _ => {}
        }
    }
}

/// Whether `frame` says a turn of the conversation's own has started.
fn turn_started(frame: &Frame) -> bool {
    frame.path.is_main()
        && matches!(&frame.body, Body::Wire(Outbound::Status(s)) if s.state == State::Running)
}

/// Ctrl+C stops the running turn; a second Ctrl+C in the same turn quits
/// (a tool that ignores the stop must not hold the terminal hostage), after
/// [`wind_down`]. Between turns it does nothing here: the prompt reads its
/// own Ctrl+C, a slash command has its own ([`unless_interrupted`]), and
/// print mode's wait has its own ([`settle`]). `stream` says when a new
/// turn starts; the watch ends with it. While a stop is asked, `term` says
/// a second Ctrl+C quits where it said what stops the turn
/// ([`stopping`](crate::render::Renderer::stopping)). Quitting leaves
/// `term` clean: no spinner on its last line.
#[expect(
    clippy::exit,
    reason = "a second Ctrl+C quits the CLI with the shell's 130"
)]
pub(crate) fn watch_interrupts(
    brakes: Arc<Brakes>,
    mut stream: Subscription,
    term: Arc<Mutex<Term>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut asked = false;
        let stopping = |asked| {
            let mut term = term.lock().unwrap_or_else(PoisonError::into_inner);
            term.stopping(asked);
        };
        loop {
            tokio::select! {
                frame = stream.recv() => match frame {
                    Some(frame) if asked && turn_started(&frame) => {
                        asked = false;
                        stopping(false);
                    }
                    Some(_) => {}
                    None => return,
                },
                signal = tokio::signal::ctrl_c() => {
                    if signal.is_err() {
                        return;
                    }
                    if !brakes.control.running() {
                        continue;
                    }
                    brakes.stop_turn();
                    if asked {
                        brakes.halt_programs();
                        let ended = turn_ended(&brakes.control);
                        let agents = brakes.durable.then_some(&brakes.subagents);
                        let work = (brakes.jobs.as_ref(), agents);
                        wind_down(ended, &brakes.hooks, work, brakes.supervised, QUIT_GRACE).await;
                        // `exit` drops no call: a tool still running (a
                        // subagent's, a program's) and the MCP servers are
                        // ended here.
                        let _ = tokio::task::spawn_blocking(crate::signals::end_children).await;
                        // Held to the exit: nothing draws the spinner again,
                        // or tells the terminal anything after its last word.
                        let mut term = term.lock().unwrap_or_else(PoisonError::into_inner);
                        term.ended();
                        term.exit_status(Exit::Quit);
                        // The TUI's pane, if it is up, puts the answer cut
                        // off into the transcript and leaves the terminal
                        // as haest found it.
                        crate::tui::leave_now(term.pane_leave());
                        std::process::exit(130);
                    }
                    asked = true;
                    stopping(true);
                    brakes.hooks.warn(&format!("Stopping the turn... ({QUIT})"));
                }
            }
        }
    })
}

/// How long a slash command stopped by Ctrl+C has to wind down (a compaction
/// books the summary call it stopped) before it is dropped.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// A slash command, unless Ctrl+C comes first: then None. `cancel` fires,
/// the command gets [`STOP_GRACE`] to end (what heeds it books what it spent:
/// `/compact`'s summary call), and is dropped after that wherever it waits
/// (a session job it waits for is withdrawn, so the session goes on: a mod's
/// command that never answers). Between turns nothing else acts on Ctrl+C
/// ([`watch_interrupts`] leaves it to the prompt).
pub(crate) async fn unless_interrupted<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = T>,
) -> Option<T> {
    stop_on(tokio::signal::ctrl_c(), cancel, STOP_GRACE, work).await
}

/// [`unless_interrupted`] with its interrupt and grace given.
async fn stop_on<T>(
    interrupt: impl Future<Output = std::io::Result<()>>,
    cancel: &CancellationToken,
    grace: Duration,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(work);
    tokio::select! {
        biased;
        out = &mut work => return Some(out),
        signal = interrupt => if signal.is_err() {
            // No Ctrl+C to be had: the work's end is the only way on.
            return Some(work.await);
        },
    }
    cancel.cancel();
    // What heeds the stop ends now and books what it spent; what does not
    // is dropped after the grace.
    let _ = tokio::time::timeout(grace, work).await;
    None
}

/// A turn the human started: the mods' `prompt.submit` may rewrite the text
/// first, then anything the gate held rides in ahead of it (the session's
/// way with a person's input). Its end, or None when the session is gone.
pub(crate) async fn human(session: &Session, text: String) -> Option<TurnOutcome> {
    session.turn(Input::human(text)).await.ok()
}

/// Print mode, after the human's turn: what waits runs, and while a
/// background subagent still works, its answer is waited for and run too
/// (the session does both). Ctrl+C between turns stops the subagents and
/// the wait.
pub(crate) async fn settle(session: &Session, brakes: &Brakes) {
    let settled = session.settled();
    tokio::pin!(settled);
    loop {
        tokio::select! {
            _ = &mut settled => return,
            signal = tokio::signal::ctrl_c() => {
                if signal.is_err() {
                    return settled.await;
                }
                if brakes.control.running() {
                    // The interrupt watch stops the turn; the wait goes on.
                    continue;
                }
                brakes.stop_background();
                return;
            }
        }
    }
}

/// How a turn of the conversation's own ended, for the human: what print
/// mode's exit code says, and the status the terminal is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The model answered.
    Answered,
    /// The human stopped it.
    Interrupted,
    /// A durable turn waits for a time or an event.
    Waits,
    /// Anything else: it failed, a cap stopped it, the model refused.
    Failed,
}

impl Ended {
    /// A turn that stopped for `stop_reason`, with an error or not.
    pub(crate) fn of(stop_reason: StopReason, error: bool) -> Self {
        match stop_reason {
            StopReason::Aborted => Self::Interrupted,
            StopReason::Waiting => Self::Waits,
            StopReason::EndTurn if !error => Self::Answered,
            _ => Self::Failed,
        }
    }
}

/// How a print-mode run exits: 0 answered, 130 interrupted, 75 (EX_TEMPFAIL:
/// run it again later) a durable turn that waits, 1 anything else.
pub(crate) fn exit_code(end: &TurnOutcome) -> ExitCode {
    match Ended::of(end.stop_reason, end.error.is_some()) {
        Ended::Interrupted => ExitCode::from(130),
        Ended::Waits => ExitCode::from(crate::waits::WAITING),
        Ended::Answered => ExitCode::SUCCESS,
        Ended::Failed => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::Instant,
    };

    use haest::{
        Message, ToolResultMessage,
        core::fs::{Fs, MemFs},
        core::session::SessionRecord,
        runtime::{BuildOptions, RuntimeInputs, World, build},
        session::{Hub, SessionPrompter},
        settings::Settings,
    };

    use super::*;
    use crate::term::TermUi;

    /// A conversation whose session file is in `fs`, under `/data/sessions`:
    /// its hooks, and that file.
    async fn hooks_over(fs: &Arc<MemFs>) -> (RuntimeHooks, PathBuf) {
        let settings = Settings {
            data_dir: "/data".into(),
            ..Settings::bare("/w", "/h")
        };
        let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
            .with_keys(|k: &str| (k == "OPENROUTER_API_KEY").then(|| "k".to_string()));
        let ui = TermUi::new(false);
        let asks = SessionPrompter::new(Hub::new("t"));
        let rt = build(inputs, ui, asks, BuildOptions::default())
            .await
            .unwrap();
        let file = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
        (rt.hooks().clone(), file)
    }

    /// A tool call's answer, as the session file records it.
    fn answer(text: &str) -> SessionRecord {
        let result = ToolResultMessage {
            tool_call_id: "c".into(),
            tool_name: "Bash".into(),
            content: text.into(),
            is_error: true,
            media: vec![],
        };
        SessionRecord::Message {
            t: 1,
            n: None,
            message: Message::Tool(result),
        }
    }

    /// The second Ctrl+C exits promptly, but first the cancelled turn gets a
    /// moment to answer its tool calls, and what the session writer holds lands.
    #[tokio::test]
    async fn the_second_ctrl_c_lands_the_turns_answers_before_haest_exits() {
        // Two answers the test writes: one held before the second Ctrl+C, one
        // the cancelled turn writes after it.
        const QUEUED: &str = "answer 1";
        const LATE: &str = "answer 2";
        let fs = Arc::new(MemFs::new());
        let (hooks, file) = hooks_over(&fs).await;
        hooks.append(&answer(QUEUED));
        let turn = hooks.clone();
        let ends = async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            turn.append(&answer(LATE));
        };
        wind_down(ends, &hooks, (None, None), false, Duration::from_secs(5)).await;
        let file = fs.read_to_string(&file).await.unwrap();
        assert!(file.contains(QUEUED) && file.contains(LATE), "{file}");

        let started = Instant::now();
        wind_down(
            std::future::pending(),
            &hooks,
            (None, None),
            false,
            Duration::from_millis(50),
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "a turn that never ends holds the exit only for the grace"
        );
    }

    /// A durable turn's job, started through Bash in `dir`: the hub, the
    /// job's process and its files, as its call recorded them.
    async fn durable_job(
        dir: &Path,
        call_id: &str,
        command: &str,
    ) -> (
        JobHub,
        haest::core::workspace::DetachRef,
        haest::core::workspace::DetachedProcess,
        haest::core::workspace::JobFiles,
    ) {
        use haest::{
            core::{
                ChildEnv, ToolContext,
                run::{MemoryRunStore, RunKey},
                tool::{JsonMap, Tool},
                workspace::Workspace,
            },
            tools::{BashOptions, BashTool, DurableJobs, NoInbox},
            workspace::RealWorkspace,
        };
        let jobs = JobHub::new(NoInbox);
        let lease = Duration::from_secs(5);
        jobs.set_durable(Some(DurableJobs::new(dir.join("jobs")).with_lease(lease)));
        let path = std::env::var("PATH").unwrap_or_default();
        let ws = RealWorkspace::new(ChildEnv::new([("PATH", path)]));
        let detach = ws.detach().unwrap();
        let (store, run) = (MemoryRunStore::new(), RunKey::new("s/1"));
        let ctx = ToolContext::new(dir, ws)
            .with_durable_run(run.clone(), store.clone())
            .with_tool_call_id(call_id);
        let bash = BashTool::new(BashOptions::default().with_jobs(jobs.clone()));
        let input = serde_json::json!({"command": command, "run_in_background": true});
        let input: JsonMap = serde_json::from_value(input).unwrap();
        bash.execute(input, &ctx).await.unwrap();
        let states: Vec<serde_json::Value> = (store.lines(&run).iter())
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .map(|r| r["state"].clone())
            .collect();
        let of = |job: &str, field: &str| {
            let state = states.iter().find(|s| s["job"] == job).unwrap();
            state[field].clone()
        };
        let process = serde_json::from_value(of("started", "process")).unwrap();
        let files = serde_json::from_value(of("starting", "files")).unwrap();
        (jobs, detach, process, files)
    }

    /// The second Ctrl+C under a supervisor suspended the turn: a durable
    /// turn's job runs on for the resume. At a terminal it ended the turn:
    /// the job is killed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_ctrl_c_lets_a_suspended_durable_turns_job_run_on() {
        use haest::core::workspace::DetachedState;

        let fs = Arc::new(MemFs::new());
        let (hooks, _) = hooks_over(&fs).await;
        let dir = std::env::temp_dir().join(format!("haest-wind-down-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let (jobs, detach, process, files) = durable_job(&dir, "c1", "sleep 20").await;
        wind_down(async {}, &hooks, (Some(&jobs), None), true, QUIT_GRACE).await;
        assert!(jobs.running().is_empty(), "let go");
        let state = detach.state(&process, &files).await;
        // This test's own job: killed while it is still the same process.
        detach.kill(&process, &files).await;
        assert_eq!(state, DetachedState::Running, "it runs on");

        let (jobs, detach, process, files) = durable_job(&dir, "c2", "sleep 20").await;
        wind_down(async {}, &hooks, (Some(&jobs), None), false, QUIT_GRACE).await;
        let killed = detach.kill(&process, &files).await;
        assert!(!killed, "killed by the second Ctrl+C already");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Main's first model call starts a background subagent, its next one
    /// answers; the subagent's model call waits until it is stopped.
    #[derive(Clone, Default)]
    struct Spawner(Arc<std::sync::atomic::AtomicUsize>);

    impl haest::core::Provider for Spawner {
        fn id(&self) -> &str {
            "scripted"
        }

        fn stream(&self, req: haest::core::ProviderRequest) -> haest::core::ProviderStream {
            use haest::core::{AssistantMessage, AssistantPart, ToolCall};
            use std::sync::atomic::Ordering;
            let sub = req.system.contains("# You are a subagent");
            let first = !sub && self.0.fetch_add(1, Ordering::SeqCst) == 0;
            let cancel = req.cancel.clone();
            haest::core::answer_stream(move |_| async move {
                let mut m = AssistantMessage::start("scripted", "m");
                if sub {
                    cancel.cancelled().await;
                    m.stop_reason = StopReason::Aborted;
                } else if first {
                    let input = serde_json::json!({"description": "scout", "prompt": "find it", "run_in_background": true});
                    m.content.push(AssistantPart::ToolCall(ToolCall {
                        id: "call-1".into(),
                        name: "Agent".into(),
                        input: input.as_object().cloned().unwrap_or_default(),
                    }));
                    m.stop_reason = StopReason::ToolUse;
                } else {
                    let text = "carry on".into();
                    m.content.push(AssistantPart::Text { text });
                }
                m
            })
        }
    }

    /// The second Ctrl+C at a terminal ended the turn: its durable
    /// background subagent is done with (noted handed in the session file
    /// before haest exits), so no resume takes it on again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_ctrl_c_after_an_ended_turn_is_done_with_its_subagents() {
        use haest::{core::LoopEvent, core::ResolvedModel, settings::BuiltinTools};

        let fs = Arc::new(MemFs::new());
        let settings = Settings {
            durable: true,
            agents: true,
            approvals: false,
            tools: BuiltinTools::NONE,
            data_dir: "/data".into(),
            ..Settings::bare("/w", "/h")
        };
        let model = Spawner::default();
        let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
            .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
        let asks = SessionPrompter::new(Hub::new("t"));
        let mut rt = build(inputs, TermUi::new(false), asks, BuildOptions::default())
            .await
            .unwrap();
        let file = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
        let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
        let agents = rt.subagents().clone();
        let at = Instant::now();
        while agents.running().is_empty() && at.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(agents.running(), ["scout-1"]);

        wind_down(
            async {},
            rt.hooks(),
            (None, Some(&agents)),
            false,
            QUIT_GRACE,
        )
        .await;
        let text = fs.read_to_string(&file).await.unwrap();
        assert!(text.contains(r#""agent":"handed""#), "{text}");
    }

    /// Main's first model call starts a Code program in the background that
    /// never ends; its next one answers.
    #[derive(Clone, Default)]
    struct Behind(Arc<std::sync::atomic::AtomicUsize>);

    impl haest::core::Provider for Behind {
        fn id(&self) -> &str {
            "scripted"
        }

        fn stream(&self, _: haest::core::ProviderRequest) -> haest::core::ProviderStream {
            use haest::core::{AssistantMessage, AssistantPart, ToolCall};
            use std::sync::atomic::Ordering;
            let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
            haest::core::answer_stream(move |_| async move {
                let mut m = AssistantMessage::start("scripted", "m");
                if first {
                    let input =
                        serde_json::json!({"code": "while (true) {}", "run_in_background": true});
                    m.content.push(AssistantPart::ToolCall(ToolCall {
                        id: "call-1".into(),
                        name: "Code".into(),
                        input: input.as_object().cloned().unwrap_or_default(),
                    }));
                    m.stop_reason = StopReason::ToolUse;
                } else {
                    let text = "carry on".into();
                    m.content.push(AssistantPart::Text { text });
                }
                m
            })
        }
    }

    /// Ctrl+C between turns in print mode stops what the wait waits for:
    /// a Code program in the background too.
    #[tokio::test(flavor = "multi_thread")]
    async fn ctrl_c_between_turns_stops_the_code_programs_in_the_background() {
        use haest::{core::LoopEvent, core::ResolvedModel, settings::BuiltinTools};

        let settings = Settings {
            code: true,
            code_background: true,
            approvals: false,
            tools: BuiltinTools::NONE,
            data_dir: "/data".into(),
            ..Settings::bare("/w", "/h")
        };
        let model = Behind::default();
        let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
            .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
        let asks = SessionPrompter::new(Hub::new("t"));
        let ui = Arc::new(TermUi::new(false));
        let mut rt = build(inputs, ui, asks, BuildOptions::default())
            .await
            .unwrap();
        let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
        let programs = rt.background_code().unwrap().clone();
        assert_eq!(programs.running(), ["c1"]);

        Brakes::of(&rt, false).stop_background();
        let stopped = tokio::time::timeout(Duration::from_secs(5), programs.stopped()).await;
        assert!(stopped.is_ok(), "the program stopped");
        rt.shut_down().await;
    }

    /// Ctrl+C on a command that heeds its token (`/compact`): the token fires
    /// and the command ends within the grace, so what it books on the way
    /// out (the summary call it stopped) is booked. Stopped, so None.
    #[tokio::test]
    async fn a_stopped_command_winds_down_before_it_is_dropped() {
        let cancel = CancellationToken::new();
        let booked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (heeds, book) = (cancel.clone(), booked.clone());
        let command = async move {
            heeds.cancelled().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            book.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let out = stop_on(async { Ok(()) }, &cancel, Duration::from_secs(5), command).await;
        assert!(out.is_none(), "stopped");
        assert!(cancel.is_cancelled(), "the command was told to stop");
        assert!(
            booked.load(std::sync::atomic::Ordering::SeqCst),
            "it booked what it spent before it was dropped"
        );
    }

    /// A command that ignores its token (a mod's that never answers) is
    /// dropped once the grace is up: Ctrl+C still gets the human out.
    #[tokio::test]
    async fn a_stopped_command_that_ignores_the_stop_is_dropped_after_the_grace() {
        let started = Instant::now();
        let out = stop_on(
            async { Ok(()) },
            &CancellationToken::new(),
            Duration::from_millis(50),
            std::future::pending::<()>(),
        )
        .await;
        assert!(out.is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    /// A command that ends before any Ctrl+C is its own answer.
    #[tokio::test]
    async fn a_command_that_ends_first_answers() {
        let out = stop_on(
            std::future::pending(),
            &CancellationToken::new(),
            Duration::ZERO,
            async { 7 },
        )
        .await;
        assert_eq!(out, Some(7));
    }

    #[test]
    fn only_a_clean_answer_exits_zero() {
        let code = |r, e: Option<&str>| {
            let mut end = TurnOutcome::new(r);
            end.error = e.map(String::from);
            exit_code(&end)
        };
        assert_eq!(code(StopReason::EndTurn, None), ExitCode::SUCCESS);
        assert_eq!(code(StopReason::EndTurn, Some("cap")), ExitCode::FAILURE);
        assert_eq!(code(StopReason::Error, None), ExitCode::FAILURE);
        assert_eq!(code(StopReason::Aborted, None), ExitCode::from(130));
        assert_eq!(code(StopReason::Waiting, None), ExitCode::from(75));
    }
}
