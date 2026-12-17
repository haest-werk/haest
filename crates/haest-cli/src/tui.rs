//! The pane (`ui = "tui"`): an interactive haest draws itself in the bottom
//! rows of the terminal, and every finished line goes above them, into the
//! terminal's own scrollback, where its scroll, search and copy work and
//! the transcript stays after haest exits (PLAN D79: ratatui and crossterm,
//! an inline pane, not a full screen).
//!
//! The pane is one more way to show the session's stream: the renderer
//! makes the same lines it writes in line mode and hands them over
//! ([`PaneHandle`]); the pane draws them, the answer as line mode's own
//! markdown stream lets it out (`answer.rs`), and holds the composer, the
//! status row and an approval asked. The REPL and `haest attach` read
//! their lines from it as from the line prompt (`prompt.rs`), so a turn, a
//! slash command and Ctrl+C go as they go there.
//!
//! The terminal is restored on every way out: the prompt's end
//! ([`Tui::finish`]), a panic that ends haest (its unwinding drops the
//! [`Tui`]; one that is caught leaves the pane up, and is said once the
//! pane leaves), the second Ctrl+C's `exit(130)` ([`leave_now`]: the
//! answer cut off goes into the transcript first),
//! and SIGTERM, SIGHUP or SIGQUIT, which then end haest as they always did
//! (`signals.rs`). A resize draws the pane again where the terminal moved
//! it; what is already in the scrollback stays as it was drawn (PLAN D24).

mod answer;
mod app;
mod composer;
mod drive;
mod handle;
mod inline;
mod keys;
mod pane;
mod restore;
mod screen;
mod status;
mod transcript;

use std::{
    io::{self, IsTerminal},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use haest::config::UiMode;
use tokio::{
    sync::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    task::JoinHandle,
};

pub(crate) use self::{
    app::Typed,
    handle::{Handoff, PaneHandle},
    restore::between_frames,
    status::StatusRow,
};
use self::{
    app::{App, AtOnce, Request},
    composer::Composer,
    inline::Inline,
    screen::Live,
};
use crate::term::Term;

/// What a run draws ([`choose`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Drawing {
    /// The pane.
    Pane,
    /// Lines; with a note, why not the pane the human asked for.
    Lines(Option<String>),
}

/// What this run draws. `flag`: `--ui` was on the command line. `lines`:
/// the run always draws lines (`-p`, `--json`, `--stdio`, `haest ctl`),
/// named so. `terminal`: why this terminal cannot show the pane, if it
/// cannot ([`terminal`]).
pub(crate) fn choose(
    ui: UiMode,
    flag: bool,
    lines: Option<&str>,
    terminal: Result<(), &str>,
) -> Drawing {
    if !matches!(ui, UiMode::Tui) {
        return Drawing::Lines(None);
    }
    // A setting in a file applies to every run; only the flag asked this
    // one for the pane.
    if let Some(run) = lines {
        let note = format!("--ui tui draws an interactive haest only: {run} draws lines");
        return Drawing::Lines(flag.then_some(note));
    }
    match terminal {
        Ok(()) => Drawing::Pane,
        Err(why) => Drawing::Lines(Some(format!("ui = tui: {why}, so haest draws lines"))),
    }
}

/// Can this terminal show the pane: stdin, stdout and stderr are a
/// terminal (stderr sent elsewhere, `2>log`, keeps what haest says there
/// out of the pane's rows and in the log), and not one that cannot move
/// its cursor.
pub(crate) fn terminal() -> Result<(), &'static str> {
    if !io::stdin().is_terminal() {
        Err("stdin is not a terminal")
    } else if !io::stdout().is_terminal() {
        Err("stdout is not a terminal")
    } else if !io::stderr().is_terminal() {
        Err("stderr is not a terminal")
    } else if std::env::var_os("TERM").is_some_and(|t| t == "dumb") {
        Err("TERM=dumb cannot draw it")
    } else {
        Ok(())
    }
}

/// How long haest's exit waits for the pane to leave; it takes a few
/// milliseconds.
const LEAVING: Duration = Duration::from_millis(500);

/// haest exits now (the second Ctrl+C): the pane, if it is up (`left`,
/// from [`Renderer::pane_leave`](crate::render::Renderer::pane_leave)),
/// puts what it holds of the answer into the transcript and leaves the
/// screen; then, or after [`LEAVING`] at most, the terminal is as haest
/// found it.
pub(crate) fn leave_now(left: Option<std::sync::mpsc::Receiver<()>>) {
    if let Some(left) = left {
        // The pane's task runs meanwhile.
        let _ = blocking(|| left.recv_timeout(LEAVING));
    }
    restore::now();
}

/// `wait`, which blocks (on the terminal's answer, or on the pane): on
/// tokio's multi-thread runtime, the worker's other tasks go to another
/// thread first, so none waits with it (RS-INT-5). Off the runtime, or on
/// one of a single thread (a test's), it just runs.
pub(crate) fn blocking<T>(wait: impl FnOnce() -> T) -> T {
    let flavor = tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor());
    match flavor {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(wait),
        _ => wait(),
    }
}

/// The smallest terminal the pane starts on, columns and rows: a status
/// row, a composer row and room above them. A terminal that says it has no
/// size (a bare pseudo-terminal says 0x0) gets lines.
const MIN_SIZE: (u16, u16) = (20, 5);

/// The pane on this terminal, while the prompt reads from it.
pub(crate) struct Tui {
    term: Arc<Mutex<Term>>,
    requests: Option<UnboundedSender<Request>>,
    /// The pane's task; it hands back what the renderer sent too late.
    task: Option<JoinHandle<UnboundedReceiver<Handoff>>>,
    /// The terminal set up for the pane, until the pane is gone: dropped
    /// last, by a panic's unwinding too.
    _armed: restore::Armed,
}

impl Tui {
    /// The pane, from the cursor's row down, with the lines in `history`
    /// (if any) under Up; the renderer behind `term` hands it its lines
    /// from now on.
    pub(crate) fn start(term: &Arc<Mutex<Term>>, history: Option<&Path>) -> io::Result<Self> {
        let (width, height) = screen::live_size()?;
        if width < MIN_SIZE.0 || height < MIN_SIZE.1 {
            let why = format!("the terminal is {width}x{height}, too small for it");
            return Err(io::Error::other(why));
        }
        // Asked before the renderer's lock: the answer may take a while.
        restore::ask_terminal();
        // Under the renderer's lock: no line is written while the pane
        // takes its place (its cursor read is a wait too, but must see the
        // renderer's last line).
        let mut renderer = term.lock().unwrap_or_else(PoisonError::into_inner);
        renderer.fresh_row();
        // Ctrl+C raised in the pane must never end haest the default way;
        // tokio's handler stays once installed.
        let _ = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt());
        restore::on_signals();
        let armed = restore::arm()?;
        let inline = Inline::new(Live::new(renderer.no_color()))?;
        let (handoffs_tx, handoffs) = mpsc::unbounded_channel();
        let (requests_tx, requests) = mpsc::unbounded_channel();
        let (events_tx, events) = mpsc::unbounded_channel();
        drive::read_terminal(events_tx);
        // The answer as the line mode would show it at this terminal:
        // markdown unless `markdown = off`.
        let app = App::new(inline, Composer::new(history), renderer.draws_markdown());
        let task = tokio::spawn(drive::run(app, handoffs, requests, events));
        renderer.set_pane(Some(PaneHandle::new(handoffs_tx)));
        drop(renderer);
        Ok(Self {
            term: term.clone(),
            requests: Some(requests_tx),
            task: Some(task),
            _armed: armed,
        })
    }

    fn send(&self, request: Request) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(request);
        }
    }

    /// The next line typed (one typed while a turn ran first), or None once
    /// `stop` ends first: the read is withdrawn, and what is typed from
    /// then on (a line given as it was withdrawn included) waits for the
    /// next read, as during a turn.
    pub(crate) async fn read_until(&self, stop: impl Future<Output = ()>) -> Option<Typed> {
        let (tx, mut rx) = oneshot::channel();
        self.send(Request::Read(tx));
        tokio::select! {
            // A turn that started takes the line's place: it waits.
            biased;
            () = stop => {}
            // The pane is gone: as if the terminal closed.
            typed = &mut rx => return Some(typed.unwrap_or(Typed::Eof)),
        }
        self.send(Request::WithdrawRead(rx));
        None
    }

    /// From now on, the lines typed while no read waits (a turn runs),
    /// handed over at once instead of kept for the next read; a slash
    /// command is still kept (`App::typed`).
    pub(crate) fn steered(&self) -> Steered {
        let (to, lines) = mpsc::unbounded_channel();
        self.send(Request::SendAtOnce(to));
        let back = GiveBack(self.requests.clone());
        Steered { lines, back }
    }

    /// The slash commands Tab completes, without their `/`.
    pub(crate) fn commands(&self, commands: Vec<String>) {
        self.send(Request::Commands(commands));
    }

    /// `line` in the history, for Up.
    pub(crate) fn remember(&self, line: &str) {
        self.send(Request::Remember(line.to_owned()));
    }

    /// `text`, sent as the `sent`th turn and given back unread by the
    /// conversation, into the composer.
    pub(crate) fn give_back(&self, sent: u64, text: &str) {
        GiveBack(self.requests.clone()).give_back(sent, text);
    }

    /// The history into `file`, as the line prompt saves it.
    pub(crate) fn save(&self, file: &Path) {
        self.send(Request::Save(file.to_owned()));
    }

    /// The pane leaves the screen, its last lines in the transcript; the
    /// renderer writes lines again, and the terminal is as haest found it.
    pub(crate) async fn finish(mut self) {
        self.requests = None;
        if let Some(task) = self.task.take() {
            let rest = task.await.ok();
            self.lines(rest);
        }
    }

    /// The renderer writes lines again, first what it sent the pane that
    /// the pane never took.
    fn lines(&self, rest: Option<UnboundedReceiver<Handoff>>) {
        let mut term = self.term.lock().unwrap_or_else(PoisonError::into_inner);
        term.set_pane(None);
        restore::now();
        if let Some(mut rest) = rest {
            while let Ok(handoff) = rest.try_recv() {
                term.replay(handoff);
            }
        }
    }
}

/// The lines typed in the pane while no read waits, as they are typed
/// ([`Tui::steered`]), and the way back into the composer for one the
/// conversation gives back unread.
pub(crate) struct Steered {
    lines: UnboundedReceiver<AtOnce>,
    back: GiveBack,
}

impl Steered {
    /// The next line typed; None once the pane is gone. A stop typed after
    /// lines (Ctrl+C, Esc) is raised here, as the terminal's SIGINT, when
    /// the line after them is asked for: the caller sends each line before
    /// it asks for the next, so the conversation holds every line typed
    /// before the stop when the stop reaches it. Cancel-safe.
    pub(crate) async fn recv(&mut self) -> Option<String> {
        loop {
            match self.lines.recv().await? {
                AtOnce::Line(line) => return Some(line),
                AtOnce::Stop => drive::interrupt(),
            }
        }
    }

    /// Where a line given back goes.
    pub(crate) fn back(&self) -> GiveBack {
        self.back.clone()
    }
}

/// Text given back unread into the composer ([`Tui::give_back`]), from
/// any task; nothing once the pane is gone.
#[derive(Clone)]
pub(crate) struct GiveBack(Option<UnboundedSender<Request>>);

impl GiveBack {
    /// `text`, sent as the `sent`th turn, into the composer, among the
    /// texts given back before it in the order sent.
    pub(crate) fn give_back(&self, sent: u64, text: &str) {
        if let Some(requests) = &self.0 {
            let text = text.to_owned();
            let _ = requests.send(Request::GiveBack { sent, text });
        }
    }
}

impl Drop for Tui {
    /// Not finished (the prompt's run failed): the terminal is restored
    /// all the same.
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            self.lines(None);
        }
    }
}

#[cfg(test)]
mod tests;
