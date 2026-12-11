//! What the human types at the attached terminal, read line by line until
//! they leave or the session ends ([`Reading`]).

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use haest::wire::{Control, Level, Request};
use rustyline::error::ReadlineError;
use tokio::{
    signal::unix::Signal,
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

use super::{
    follow::Unread,
    pressed::{Pressed, pressed_ctrl_c},
    view::{CtrlC, Line, View},
};
use crate::{
    prompt::Prompt,
    term::{Reader, Term},
};

/// How long /stop waits for the session to end.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// What this prompt takes; the session's own commands follow (`/help`).
const HELP: &str = "Here: Ctrl+D or /detach leaves the session running, /stop ends it, Ctrl+C stops the turn that runs (a second in it detaches), an approval is asked as its own question (y / a / N), /expand (Ctrl+O in the TUI) shows the last tool output cut short, whole. The session's commands:";

/// What is said once the session has ended.
const ENDED: &str = "The background session has ended.";

/// A request for the session, with the line typed for it, if it is input.
type Sent = (Request, Option<String>);

/// The attached terminal's prompt, read until the human leaves or the
/// session ends; what it reads goes to the session as `requests`.
pub(super) struct Reading<'a> {
    pub(super) prompt: &'a Prompt,
    pub(super) term: Arc<Mutex<Term>>,
    pub(super) view: Arc<Mutex<View>>,
    pub(super) reader: Arc<Reader>,
    /// Cancelled by a second Ctrl+C in a turn, as the signal: the prompt
    /// gives way and leaves.
    pub(super) detaching: CancellationToken,
    pub(super) unread: Arc<Unread>,
    /// Set once the human leaves: the session's end is then not news.
    pub(super) left: Arc<AtomicBool>,
    pub(super) requests: mpsc::Sender<Sent>,
    pub(super) ended: watch::Receiver<bool>,
    /// The stream's id, short, and the session file's id, for what is said
    /// on leaving.
    pub(super) sid: String,
    pub(super) session: String,
}

/// What a read asks for next.
enum Next {
    /// This, sent to the session.
    Send(Sent),
    /// Leave, saying this.
    Leave(String),
    /// Read again.
    Again,
}

impl Reading<'_> {
    /// Reads until the human leaves or the session ends: what to say then.
    /// Meanwhile Ctrl+C as the signal (`ctrl_c`) is the session's
    /// ([`Pressed`]). Once read, `follow` gets a second to end: it ends
    /// with the requests, and the connection with it.
    ///
    /// # Errors
    ///
    /// The prompt's, when it cannot read the terminal.
    pub(super) async fn run(
        mut self,
        ctrl_c: Signal,
        follow: JoinHandle<()>,
    ) -> anyhow::Result<String> {
        let pressed = Pressed {
            term: self.term.clone(),
            view: self.view.clone(),
            requests: self.requests.clone(),
            detaching: self.detaching.clone(),
        };
        let interrupts = tokio::spawn(pressed.on(ctrl_c));
        let said = self.until_left().await;
        self.left.store(true, Ordering::Relaxed);
        interrupts.abort();
        drop(self);
        let _ = tokio::time::timeout(Duration::from_secs(1), follow).await;
        said
    }

    /// What [`Self::run`] reads until.
    async fn until_left(&mut self) -> anyhow::Result<String> {
        loop {
            match self.next().await? {
                Next::Again => {}
                Next::Leave(said) => return Ok(said),
                Next::Send(request) => {
                    if self.requests.send(request).await.is_err() {
                        return Ok(ENDED.into());
                    }
                }
            }
        }
    }

    /// One read of the prompt, and what it asks for.
    async fn next(&mut self) -> anyhow::Result<Next> {
        if *self.ended.borrow() {
            return Ok(Next::Leave(ENDED.into()));
        }
        // A line this terminal sent and the session gave back unread (the
        // human stopped first) is where they type again, in front of it.
        for (sent, line) in self.unread.take() {
            self.prompt.give_back(sent, &line);
        }
        // An approval asked meanwhile takes the terminal: the prompt gives
        // way to it, and opens again after it on the line as it stood. So
        // does a detach asked by the signal, and a line given back.
        self.term.lock().unwrap().set_wakes(self.prompt.gives_way());
        let gives_way = async {
            tokio::select! {
                () = self.reader.wanted() => {}
                () = self.detaching.cancelled() => {}
                () = self.unread.came() => {}
            }
        };
        let read = (self.prompt)
            .read_until(&self.term, self.reader.stdin(), gives_way, || {})
            .await?;
        if self.detaching.is_cancelled() {
            return Ok(Next::Leave(self.detached()));
        }
        let Some(line) = read else {
            return Ok(Next::Again);
        };
        if *self.ended.borrow() {
            return Ok(Next::Leave(ENDED.into()));
        }
        Ok(match line {
            Ok(text) => self.typed(text).await,
            Err(ReadlineError::Interrupted) => match pressed_ctrl_c(&self.term, &self.view) {
                CtrlC::Stop => Next::Send((Request::Control(Control::Interrupt), None)),
                CtrlC::Detach => Next::Leave(self.detached()),
                CtrlC::Nothing => Next::Again,
            },
            Err(ReadlineError::Eof) => Next::Leave(self.detached()),
            Err(e) => return Err(e.into()),
        })
    }

    /// A line typed: what it asks for.
    async fn typed(&mut self, text: String) -> Next {
        if text.trim().is_empty() {
            return Next::Again;
        }
        // With the line typed, for input this terminal does not write again.
        self.prompt.remember(&text);
        match View::line(&text) {
            Line::Detach => Next::Leave(self.detached()),
            Line::Stop => Next::Leave(self.stop().await),
            Line::Help => {
                self.term.lock().unwrap().notice(Level::Info, HELP);
                Next::Send((Request::turn("/help"), None))
            }
            Line::Expand => {
                self.term.lock().unwrap().expand();
                Next::Again
            }
            Line::Send(text) => Next::Send((Request::turn(text.clone()), Some(text))),
        }
    }

    /// /stop: the session is asked to end, and given [`STOP_WAIT`] to.
    async fn stop(&mut self) -> String {
        self.left.store(true, Ordering::Relaxed);
        let _ = (self.requests)
            .send((Request::Control(Control::Close), None))
            .await;
        let _ = tokio::time::timeout(STOP_WAIT, self.ended.wait_for(|e| *e)).await;
        let (sid, session) = (&self.sid, &self.session);
        format!("Stopped {sid}: its session is saved (haest --resume {session} goes on with it).")
    }

    /// What is said on leaving the session running.
    fn detached(&self) -> String {
        let sid = &self.sid;
        format!(
            "Detached from {sid}: it goes on. haest attach {sid} comes back to it, haest ctl stop {sid} ends it."
        )
    }
}
