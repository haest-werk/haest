//! Ctrl+C once the first frame is drawn: it stops the turn that runs, and
//! a second in that turn detaches, whether the prompt reads it as a key or
//! it comes as the signal ([`Pressed`]).

use std::sync::{Arc, Mutex};

use haest::wire::{Control, Level, Request};
use tokio::{signal::unix::Signal, sync::mpsc};
use tokio_util::sync::CancellationToken;

use super::view::{CtrlC, View};
use crate::term::Term;

/// What a first Ctrl+C in a turn says the second does: one process says
/// it quits ([`QUIT`](crate::render::QUIT)).
const DETACH_KEY: &str = "Ctrl+C again to detach";

/// Ctrl+C, as [`View::ctrl_c`] takes it: a stop of the turn that runs is
/// said here, with what a second Ctrl+C in it does.
pub(super) fn pressed_ctrl_c(term: &Mutex<Term>, view: &Mutex<View>) -> CtrlC {
    let pressed = view.lock().unwrap().ctrl_c();
    if pressed == CtrlC::Stop {
        let said = format!("Stopping the turn... ({DETACH_KEY})");
        term.lock().unwrap().notice(Level::Warning, &said);
    }
    pressed
}

/// Ctrl+C as the signal: at an approval's question, read with the terminal
/// not raw, or in the pane while a question waits. It does what Ctrl+C at
/// the prompt does ([`pressed_ctrl_c`]), and never ends haest the default
/// way.
pub(super) struct Pressed {
    pub(super) term: Arc<Mutex<Term>>,
    pub(super) view: Arc<Mutex<View>>,
    /// Where a stop goes, for the session.
    pub(super) requests: mpsc::Sender<(Request, Option<String>)>,
    /// Cancelled for a detach: the questions asked here give up the
    /// terminal, and the prompt gives way and leaves.
    pub(super) detaching: CancellationToken,
}

impl Pressed {
    /// Takes each `ctrl_c` until the requests close, a detach, or the
    /// attach ends (aborted as it does).
    pub(super) async fn on(self, mut ctrl_c: Signal) {
        while ctrl_c.recv().await.is_some() {
            match pressed_ctrl_c(&self.term, &self.view) {
                CtrlC::Stop => {
                    let stop = (Request::Control(Control::Interrupt), None);
                    if self.requests.send(stop).await.is_err() {
                        return;
                    }
                }
                CtrlC::Detach => {
                    self.detaching.cancel();
                    return;
                }
                CtrlC::Nothing => {}
            }
        }
    }
}
