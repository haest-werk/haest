//! A read asked to give way (`wake_on_arrival`, PLAN D93), from the outside
//! in: shared by the renderer, which asks as a turn starts by itself or an
//! approval wants the terminal (`Renderer::give_way`), and the highlighter
//! on rustyline's thread, which raises SIGINT for it as rustyline draws.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc::Sender,
    },
    time::Instant,
};

/// What makes rustyline draw the prompt again without moving it: up a row
/// from the prompt's first, and the row's end rustyline adds to every
/// print brings it back (on any row but the screen's first).
pub(super) const DRAW_AGAIN: &str = "\x1b[A";

/// Where a read stands ([`GiveUp`]).
mod state {
    /// It reads, nothing asked.
    pub(super) const READING: u8 = 0;
    /// It is to give way at rustyline's next draw.
    pub(super) const ASKED: u8 = 1;
    /// SIGINT was raised for it: an `Interrupted` read gave way.
    pub(super) const RAISED: u8 = 2;
    /// It was asked, and keeps reading: nothing is raised now.
    pub(super) const KEPT: u8 = 3;
}

/// A read asked to give way, the line it would give way on, and when that
/// line was begun.
#[derive(Default)]
pub(crate) struct GiveUp {
    /// Where the read stands ([`state`]).
    state: AtomicU8,
    /// The line as rustyline last saw it, and the cursor's byte in it.
    typed: Mutex<(String, usize)>,
    /// When the line last went from empty to typed (a key, a paste, a line
    /// from the history); None while it is empty.
    begun: Mutex<Option<Instant>>,
}

impl GiveUp {
    /// A read starts: nothing asked, nothing typed yet; the line it opens
    /// on (one a read gave way on) was `begun` then.
    pub(super) fn arm(&self, begun: Option<Instant>) {
        self.state.store(state::READING, Ordering::SeqCst);
        *self.typed.lock().unwrap() = Default::default();
        *self.begun.lock().unwrap() = begun;
    }

    /// The read is to give way: rustyline is made to draw (`printer`), and
    /// its highlighter raises SIGINT as it does. A read not drawn yet
    /// raises it at its first draw.
    pub(crate) fn ask(&self, printer: &Sender<String>) {
        self.state.store(state::ASKED, Ordering::SeqCst);
        let _ = printer.send(DRAW_AGAIN.to_owned());
    }

    /// The read asked to give way keeps reading after all: true when that
    /// holds (nothing is raised from now on), false when SIGINT is raised
    /// already, or it was never asked.
    pub(crate) fn keep_reading(&self) -> bool {
        let kept = self.state.compare_exchange(
            state::ASKED,
            state::KEPT,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        kept.is_ok()
    }

    /// rustyline's line is `line`, its cursor at byte `at`.
    pub(super) fn keep(&self, line: &str, at: usize) {
        let mut typed = self.typed.lock().unwrap();
        line.clone_into(&mut typed.0);
        typed.1 = at;
        let mut begun = self.begun.lock().unwrap();
        if line.is_empty() {
            *begun = None;
        } else if begun.is_none() {
            *begun = Some(Instant::now());
        }
    }

    /// When the line as it stands was begun: the one the last read ended
    /// on, until the next read starts.
    pub(super) fn begun(&self) -> Option<Instant> {
        *self.begun.lock().unwrap()
    }

    /// rustyline draws `line`, its cursor at byte `at`: on its own thread,
    /// in the read. It draws through the highlighter at every draw (its
    /// colors are forced on, `LinePrompt::new`), and a read is asked to
    /// give way only where rustyline has a printer (stdin and stdout are
    /// terminals it supports), which is where its own handler has SIGINT
    /// while it reads. Raised once a read: the read gives way.
    pub(super) fn drawn(&self, line: &str, at: usize) {
        self.keep(line, at);
        let raise = self.state.compare_exchange(
            state::ASKED,
            state::RAISED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if raise.is_ok() {
            raise_sigint();
        }
    }

    /// SIGINT was raised for the read: an `Interrupted` one gave way.
    pub(super) fn gave_way(&self) -> bool {
        self.state.load(Ordering::SeqCst) == state::RAISED
    }

    /// The line as rustyline last saw it, and the cursor's byte in it.
    pub(super) fn typed(&self) -> (String, usize) {
        std::mem::take(&mut *self.typed.lock().unwrap())
    }
}

/// SIGINT to this thread ([`GiveUp::drawn`]).
fn raise_sigint() {
    #[expect(unsafe_code, reason = "raise(3): rustyline ends a read only on SIGINT")]
    // SAFETY: no memory is passed. Called only while rustyline draws its
    // read, when SIGINT's handler is rustyline's, which writes a byte to
    // its own pipe and returns.
    unsafe {
        libc::raise(libc::SIGINT);
    }
}
