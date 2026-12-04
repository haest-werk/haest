//! The terminal as haest's [`Ui`]: every line it is told goes into the
//! session's stream (a `notice`, an `ask`, a subagent's frames), and the
//! terminal shows that stream ([`show`]): lines on stderr, or every frame as
//! a JSON line with --json. It is also the one reader of stdin at a time (the
//! REPL prompt, or one approval ask).

mod show;

use std::{
    io::{Stderr, Stdout},
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use haest::{
    core::{compaction::CompactionResult, remedy::Limit, task_board::Task},
    runtime::{HubUi, Ui},
    session::{Body, Frame, Hub},
    tools::{Job, SubagentEvent},
    wire::{Envelope, Level, Outbound, Path, WIRE_V, now_ms},
};
use tokio::sync::{oneshot, watch};

pub(crate) use self::show::show;
use crate::{
    agents::AgentLog,
    ask,
    render::{Asked, Exit, Kind, Renderer},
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
    /// The human types slash commands here (not when a parent drives haest
    /// over stdio): a remedy may name one.
    slash: bool,
    /// The terminal has shown the stream to its end ([`show`]).
    shown: watch::Sender<bool>,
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
            slash: true,
            shown: watch::Sender::new(false),
        }
    }

    /// No terminal: a parent process drives haest over stdio, and reads
    /// every line as a frame.
    pub(crate) fn over_stdio(mut self) -> Self {
        self.slash = false;
        self
    }

    /// The REPL prompt is open (a line printed now lands above it): an
    /// arrival waits for Enter, an approval asks above the prompt.
    pub(crate) fn prompting(&self) -> bool {
        self.term.lock().unwrap().prompting()
    }

    /// An approval refused, since nobody could answer it here: a warning in
    /// the stream, as every line, and with --json on stderr too, where the
    /// human reads it ([`Renderer::refused`]).
    pub(crate) fn refused(&self, why: &str) {
        self.warn(why);
        self.term.lock().unwrap().refused(why);
    }

    /// Asks this terminal's own question, answered on the next line (see
    /// `ask.rs`): it goes into the stream, and once the terminal draws it,
    /// everything else the stream carries waits until the guard says it was
    /// answered (or drops, an ask given up), so the question stays the last
    /// thing on the screen while the human reads it. `approval`: the
    /// approval ask peers were given for the same question. While it is on
    /// the screen, the terminal's status says `asked`. `hidden`: what is
    /// typed to it never shows (an ANVIL `secret`), from its first draw on.
    pub(crate) fn ask(
        &self,
        question: &str,
        approval: Option<u64>,
        asked: Asked,
        hidden: bool,
    ) -> Answering<'_> {
        let (tell, drawn) = oneshot::channel();
        let ask = Outbound::Ask {
            text: question.to_string(),
            approval,
        };
        // Under the terminal's lock: the renderer knows which frame is the
        // question before it can draw that frame.
        let mut term = self.term.lock().unwrap();
        let hub = self.lines.hub();
        let seq = hub.publish(Path::main(), ask.clone());
        // The frame as the stream has it (its time is now, not the hub's
        // stamp: the same moment, to the millisecond or so).
        let frame = Envelope {
            v: WIRE_V,
            sid: hub.sid().to_string(),
            seq,
            ts: now_ms(),
            path: Path::main(),
            msg: None,
            body: Body::Wire(ask),
        };
        term.answering(frame, tell, asked, hidden);
        drop(term);
        Answering {
            ui: self,
            drawn,
            hidden,
            enter: false,
        }
    }

    /// The line the human types at `question`, drawn as the terminal's own
    /// question ([`Self::ask`]), ended with Enter; `hidden`: not shown as it
    /// is typed. None on Ctrl+D (keys typed before it included) or Ctrl+C,
    /// or when the question can no longer be drawn (the conversation
    /// ended).
    pub(crate) async fn line(&self, question: &str, hidden: bool) -> Option<String> {
        let _terminal = self.stdin.lock().await;
        // The terminal's status says a question waits, never which.
        let asking = Asked {
            kind: Kind::Question,
            tool: None,
        };
        let mut answering = self.ask(question, None, asking, hidden);
        if !answering.drawn().await {
            return None;
        }
        // In the TUI's pane while it is up, as an approval is answered there.
        let line = tokio::select! {
            line = answering.read() => line,
            _ = tokio::signal::ctrl_c() => None,
        };
        answering.answered(line.as_deref());
        line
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
        let mut shown = self.shown.subscribe();
        let _ = shown.wait_for(|shown| *shown).await;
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

/// Brackets the read of a question's answer ([`TermUi::ask`]).
pub(crate) struct Answering<'a> {
    ui: &'a TermUi,
    /// Told once the terminal has drawn the question.
    drawn: oneshot::Receiver<()>,
    /// What is typed to it never shows.
    hidden: bool,
    /// The human ended the question's line.
    enter: bool,
}

impl Answering<'_> {
    /// Waits until the terminal has drawn the question: only what is typed
    /// from then on answers it. False when it never will be (the stream the
    /// terminal shows has ended).
    pub(crate) async fn drawn(&mut self) -> bool {
        (&mut self.drawn).await.is_ok()
    }

    /// The line the human types to the question once it is drawn: in the
    /// TUI's pane while it is up, which reads the keys, else at the
    /// terminal (`ask.rs`); never shown as it is typed when the question
    /// is hidden. None as [`Self::answered`] takes it.
    pub(crate) async fn read(&self) -> Option<String> {
        let pane = self.ui.term.lock().unwrap().pane_reply();
        match pane {
            Some(reply) => reply.await.ok().flatten(),
            None if self.hidden => ask::read_hidden().await,
            None => ask::read_answer().await,
        }
    }

    /// The read is over: `line` is what the human typed (None: stdin
    /// closed, or Ctrl+D after keys). Only Enter ended the question's line
    /// on the screen.
    pub(crate) fn answered(mut self, line: Option<&str>) {
        self.enter = line.is_some_and(|l| l.ends_with('\n'));
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        if let Ok(mut term) = self.ui.term.lock() {
            term.answered(self.enter);
        }
    }
}

/// The runtime's lines as any session's ([`HubUi`]); the terminal adds the
/// remedies, where an arrival waits, and what the subagents are doing.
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

    fn remedy(&self, limit: Limit) -> Option<String> {
        crate::remedy::remedy(limit, self.slash)
    }

    fn arrival(&self, headline: &str) {
        if self.prompting() {
            self.info(&format!("{headline}\nhaest takes it when you press Enter."));
        } else {
            self.info(headline);
        }
    }

    fn compacted(&self, result: &CompactionResult, manual: bool) {
        self.lines.compacted(result, manual);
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
