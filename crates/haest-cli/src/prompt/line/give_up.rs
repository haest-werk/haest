//! A read asked to give way (`wake_on_arrival`, PLAN D93), from the outside
//! in: shared by the renderer, which asks as a turn starts by itself or an
//! approval wants the terminal (`Renderer::give_way`), the printer's
//! thread, which hands rustyline the lines above the prompt and what makes
//! it draw, and the highlighter on rustyline's thread, which raises SIGINT
//! for it as rustyline draws.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc::Sender,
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
    /// It is asked, and the lines sent before are not all drawn yet.
    pub(super) const WANTED: u8 = 4;
}

/// A read asked to give way, and the line it would give way on.
#[derive(Default)]
pub(crate) struct GiveUp {
    /// Where the read stands ([`state`]).
    state: AtomicU8,
    /// The line as rustyline last saw it, and the cursor's byte in it.
    typed: Mutex<(String, usize)>,
    /// rustyline draws a history search's prompt (Ctrl+R), not the line
    /// prompt's: it prints nothing above it until the search ends.
    searching: AtomicBool,
}

impl GiveUp {
    /// A read starts: nothing asked, nothing typed.
    pub(super) fn arm(&self) {
        self.state.store(state::READING, Ordering::SeqCst);
        self.searching.store(false, Ordering::SeqCst);
        *self.typed.lock().unwrap() = Default::default();
    }

    /// The read is to give way: rustyline is made to draw (`printer`), and
    /// its highlighter raises SIGINT as it does, once the lines sent
    /// before are drawn ([`Self::lines_before_drawn`]). A read not drawn
    /// yet raises it at its first draw.
    pub(crate) fn ask(&self, printer: &Sender<String>) {
        self.state.store(state::WANTED, Ordering::SeqCst);
        let _ = printer.send(DRAW_AGAIN.to_owned());
    }

    /// The printer's thread handed rustyline what [`Self::ask`] sent, so
    /// every line sent before it is drawn: rustyline takes one print at a
    /// time and draws each as it takes it, so the one before was taken. The
    /// read gives way at rustyline's next draw: true when that holds now
    /// (it is still asked, neither kept reading nor started over), and the
    /// printer has rustyline draw once more.
    pub(super) fn lines_before_drawn(&self) -> bool {
        let asked = self.state.compare_exchange(
            state::WANTED,
            state::ASKED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        asked.is_ok()
    }

    /// rustyline draws a history search's prompt (`on`), or the line
    /// prompt's.
    pub(super) fn searching(&self, on: bool) {
        self.searching.store(on, Ordering::SeqCst);
    }

    /// The read asked to give way keeps reading after all, held in a
    /// history search until it ends: true when that holds (nothing is
    /// raised from now on), false when it does not search (the give-way is
    /// only slow to come), SIGINT is raised already, or it was never asked.
    pub(crate) fn keep_reading(&self) -> bool {
        if !self.searching.load(Ordering::SeqCst) {
            return false;
        }
        [state::WANTED, state::ASKED].into_iter().any(|asked| {
            let kept =
                self.state
                    .compare_exchange(asked, state::KEPT, Ordering::SeqCst, Ordering::SeqCst);
            kept.is_ok()
        })
    }

    /// rustyline's line is `line`, its cursor at byte `at`.
    pub(super) fn keep(&self, line: &str, at: usize) {
        let mut typed = self.typed.lock().unwrap();
        line.clone_into(&mut typed.0);
        typed.1 = at;
    }

    /// rustyline draws `line`, its cursor at byte `at`: on its own thread,
    /// in the read. It draws through the highlighter at every draw (its
    /// colors are forced on, `LinePrompt::new`), and a read is asked to
    /// give way only where rustyline has a printer (stdin and stdout are
    /// terminals it supports), which is where its own handler has SIGINT
    /// while it reads. Raised once a read: the read gives way; never during
    /// a history search, which ends first.
    pub(super) fn drawn(&self, line: &str, at: usize) {
        self.keep(line, at);
        if self.searching.load(Ordering::SeqCst) {
            return;
        }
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

    /// The read gives way at rustyline's next draw.
    #[cfg(test)]
    pub(super) fn asked(&self) -> bool {
        self.state.load(Ordering::SeqCst) == state::ASKED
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
