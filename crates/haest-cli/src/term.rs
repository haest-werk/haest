//! The terminal as haest's [`Ui`]: every line it is told goes into the
//! session's stream (a `notice`, an `ask`, a subagent's frames), and the
//! terminal shows that stream ([`show()`]): lines on stderr, or every frame as
//! a JSON line with --json. It is also the one reader of stdin at a time (the
//! REPL prompt, or one approval ask).

mod question;
mod show;

use std::{
    io::{Stderr, Stdout},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use haest::{
    core::{compaction::CompactionResult, task_board::Task},
    runtime::{HubUi, Ui},
    session::{Frame, Hub},
    tools::{Job, SubagentEvent},
    wire::Level,
};
use tokio::sync::watch;

pub(crate) use self::show::show;
use crate::{
    agents::AgentLog,
    render::{AT_ENTER, Exit, Renderer},
};

#[cfg(test)]
mod tests;

pub(crate) type Term = Renderer<Stdout, Stderr>;

/// A conversation as the CLI runs it: the CLI shares its UI with the
/// approval prompter, the control socket and the broker link.
pub(crate) type Runtime = haest::runtime::Runtime<Arc<TermUi>>;

pub(crate) struct TermUi {
    pub term: Arc<Mutex<Term>>,
    /// Who reads the terminal: the REPL prompt, or one approval ask at a time.
    pub stdin: tokio::sync::Mutex<()>,
    /// The runtime's lines into the stream the terminal shows: notices and
    /// subagent frames, as any session's.
    lines: HubUi,
    log: Mutex<AgentLog>,
    /// How far the terminal has shown the stream ([`show()`]).
    shown: watch::Sender<ShownUpTo>,
    /// How many approval asks wait for the terminal ([`Self::terminal_for`]):
    /// an open prompt that wakes gives way to them ([`Self::wanted`]).
    wanted: watch::Sender<usize>,
}

/// How long an open prompt that wakes has to give way to an approval ask
/// before the ask is said to wait for Enter there ([`TermUi::terminal_for`]).
/// A give-way takes one draw; a Ctrl+R search holds it until the search ends.
const GIVES_WAY_WITHIN: Duration = Duration::from_millis(500);

/// An approval ask that waits for the terminal, until it has it or gives up.
struct Wanting<'a>(&'a watch::Sender<usize>);

impl<'a> Wanting<'a> {
    fn new(wanted: &'a watch::Sender<usize>) -> Self {
        wanted.send_modify(|n| *n += 1);
        Self(wanted)
    }
}

impl Drop for Wanting<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

/// How far the terminal has shown the stream ([`show()`]). Declared in this
/// order: the end comes after every frame.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ShownUpTo {
    /// Every frame through this seq is on the screen, or held behind the
    /// terminal's own question (`render/held.rs`).
    Through(u64),
    /// The stream has ended, and every frame it gave is on the screen; one
    /// published after that reaches no terminal.
    ToTheEnd,
}

impl TermUi {
    /// A terminal over a stream of its own (a new id, the default ring), no
    /// spinner.
    #[cfg(test)]
    pub(crate) fn new(json: bool) -> Self {
        let sid = uuid::Uuid::new_v4().to_string();
        let opts = crate::render::TerminalOptions {
            json,
            ..Default::default()
        };
        let term = Renderer::terminal(opts);
        Self::with_hub(term, Hub::new(sid))
    }

    /// `term` showing `hub`: the stream the session publishes into too.
    pub(crate) fn with_hub(term: Term, hub: Hub) -> Self {
        Self {
            term: Arc::new(Mutex::new(term)),
            stdin: tokio::sync::Mutex::new(()),
            lines: HubUi::new(hub),
            log: Mutex::default(),
            shown: watch::Sender::new(ShownUpTo::Through(0)),
            wanted: watch::Sender::new(0),
        }
    }

    /// The terminal, for the approval ask `what` (its text, as said): at
    /// once when nobody reads it, else once its reader lets go, the ask
    /// said to wait where this terminal knows why ([`Renderer::ask_waits`]).
    /// Meanwhile it is wanted: an open prompt that wakes gives way to it
    /// ([`Self::wanted`]), so it is asked with no key pressed. One that has
    /// not within [`GIVES_WAY_WITHIN`] (a Ctrl+R search holds it) keeps
    /// reading, and the ask is said to wait for Enter there.
    pub(crate) async fn terminal_for(&self, what: &str) -> tokio::sync::MutexGuard<'_, ()> {
        if let Ok(free) = self.stdin.try_lock() {
            return free;
        }
        // Wanted before the reader is looked at: a prompt that opens after
        // the look sees it wanted.
        let _wanting = Wanting::new(&self.wanted);
        let waits = self.term.lock().unwrap().ask_waits();
        if let Some(when) = waits {
            self.info(&format!("{what} -- {when}."));
            return self.stdin.lock().await;
        }
        tokio::select! {
            free = self.stdin.lock() => return free,
            () = tokio::time::sleep(GIVES_WAY_WITHIN) => {}
        }
        if self.term.lock().unwrap().keep_reading() {
            self.info(&format!("{what} -- {AT_ENTER}."));
        }
        self.stdin.lock().await
    }

    /// Resolves once an approval ask waits for the terminal
    /// ([`Self::terminal_for`]): an open prompt that wakes gives way.
    pub(crate) async fn wanted(&self) {
        let _ = self.wanted.subscribe().wait_for(|n| *n > 0).await;
    }

    /// An approval refused, since nobody could answer it here: a warning in
    /// the stream, as every line, and with --json on stderr too, where the
    /// human reads it ([`Renderer::refused`]).
    pub(crate) fn refused(&self, why: &str) {
        self.warn(why);
        self.term.lock().unwrap().refused(why);
    }

    /// `text` as a notice once the stream has ended: numbered and kept as its
    /// next frame, which no subscriber gets any more, so it is returned for
    /// the caller to hand on, as the stream keeps it. None if the ring lost
    /// it to a frame published at the same time.
    pub(crate) async fn last_notice(&self, level: Level, text: &str) -> Option<Arc<Frame>> {
        let hub = self.lines.hub();
        let seq = hub.notice(level, text);
        let mut kept = hub.subscribe(seq.saturating_sub(1));
        while let Some(frame) = kept.recv().await {
            if frame.seq >= seq {
                return (frame.seq == seq).then_some(frame);
            }
        }
        None
    }

    /// haest exits as `exit` says: the last thing the terminal's status is
    /// told. Any way out may call it, a panic's unwinding too: a lock a
    /// panic poisoned is taken as it is. SIGTERM, SIGHUP and SIGQUIT call
    /// it as `Exit::Quit` (registered with `signals::on_end` in
    /// `conversation.rs`).
    pub(crate) fn exit_status(&self, exit: Exit) {
        let mut term = self.term.lock().unwrap_or_else(PoisonError::into_inner);
        term.exit_status(exit);
    }

    /// Resolves once the terminal has shown the stream to its end: the
    /// conversation has ended, and every frame it made is on the screen.
    pub(crate) async fn shown(&self) {
        self.shown_up_to(ShownUpTo::ToTheEnd).await;
    }

    /// Resolves once the terminal has shown every frame the stream holds so
    /// far ([`ShownUpTo::Through`]), or shown it to its end: the REPL opens
    /// its prompt then. A session's frames are in the stream before it says
    /// it is idle, but the terminal draws them on a task of its own
    /// ([`show()`]), and a prompt that opened before it drew the turn's last
    /// ones (its end comes with the idle status) had them drawn as though
    /// it were open.
    pub(crate) async fn shown_so_far(&self) {
        let seq = self.lines.hub().last_seq();
        self.shown_up_to(ShownUpTo::Through(seq)).await;
    }

    /// Resolves once the terminal has shown the stream as far as `at`.
    async fn shown_up_to(&self, at: ShownUpTo) {
        let mut shown = self.shown.subscribe();
        let _ = shown.wait_for(|shown| *shown >= at).await;
    }

    /// `text` on the terminal once the conversation has ended (the stream
    /// no longer reaches it), after everything the stream showed: a line on
    /// stderr, or above the prompt while it is open; with --json, the
    /// stream's next frame on stdout.
    pub(crate) async fn tell_after_the_end(&self, level: Level, text: &str) {
        self.shown().await;
        let frame = self.last_notice(level, text).await;
        let mut term = self.term.lock().unwrap();
        match frame {
            Some(frame) => term.frame(&frame, Instant::now()),
            None => term.notice(level, text),
        }
    }
}

/// The runtime's lines as any session's ([`HubUi`]); the terminal adds
/// where an arrival waits, and what the subagents are doing.
/// Every method is written out: a new one left to its default would drop
/// that frame on `--stdio` and the daemon, which run on this UI.
#[warn(clippy::missing_trait_methods)]
impl Ui for TermUi {
    fn info(&self, text: &str) {
        self.lines.info(text);
    }

    fn warn(&self, text: &str) {
        self.lines.warn(text);
    }

    fn error(&self, text: &str) {
        self.lines.error(text);
    }

    fn debug(&self, text: &str) {
        self.lines.debug(text);
    }

    fn arrival(&self, headline: &str) {
        let waits = self.term.lock().unwrap().arrival_waits();
        if waits {
            self.info(&format!("{headline}\nhaest takes it when you press Enter."));
        } else {
            self.info(headline);
        }
    }

    fn compacted(&self, result: &CompactionResult, manual: bool) {
        self.lines.compacted(result, manual);
    }

    fn compacting(&self, on: bool) {
        self.lines.compacting(on);
    }

    fn subagent(&self, id: &str, event: &SubagentEvent) {
        self.lines.subagent(id, event);
    }

    fn subagents_running(&self, ids: &[String]) {
        if let Some(text) = self.log.lock().unwrap().activity(ids.len()) {
            self.lines.info(&text);
        }
    }

    fn jobs_running(&self, jobs: &[Job]) {
        self.lines.jobs_running(jobs);
    }

    fn job_output(&self, job: &Job, text: &str) {
        self.lines.job_output(job, text);
    }

    fn job_ended(&self, job: &Job) {
        self.lines.job_ended(job);
    }

    fn tasks(&self, tasks: &[Task]) {
        self.lines.tasks(tasks);
    }
}
