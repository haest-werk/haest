//! The terminal as haest found it, on every way out while the pane is up:
//! the pane's quit, a panic that ends haest (the unwinding drops the pane,
//! `Tui`'s drop), the second Ctrl+C's `exit(130)`, and SIGTERM, SIGHUP or
//! SIGQUIT; and while Ctrl+Z has haest stopped ([`stop`]). Its rows are
//! blanked, the caret shown, the keys cooked again. Global, since a signal
//! and `std::process::exit` know nothing of the pane. A panic while the
//! pane is up is said once it is restored.

use std::{
    backtrace::{Backtrace, BacktraceStatus},
    fmt::Write as _,
    io::{self, Write},
    sync::{
        Mutex, MutexGuard, Once, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU16, Ordering},
    },
};

use crossterm::{
    cursor::{MoveTo, Show},
    event::{
        DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute, queue,
    terminal::{self, Clear, ClearType},
};

/// The terminal is set up for the pane.
static ARMED: AtomicBool = AtomicBool::new(false);
/// The terminal tells Shift+Enter apart for the pane (it said it can).
static KEYBOARD: AtomicBool = AtomicBool::new(false);
/// The pane's first row, as last drawn.
static TOP: AtomicU16 = AtomicU16::new(0);
/// Held while the pane writes: a restore from another thread never cuts
/// into a write.
static WRITING: Mutex<()> = Mutex::new(());
/// The panics while the pane was up, each as the panic hook would say it,
/// to say once the terminal is restored.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether the terminal tells Shift+Enter apart when asked to: asked once
/// ([`ask_terminal`]).
static TELLS_KEYS: OnceLock<bool> = OnceLock::new();

/// Whether the terminal tells Shift+Enter apart when asked to. Asked the
/// first time only, as its answer may take up to 2 s: before the pane takes
/// any lock, with the runtime's other tasks moved off this thread
/// (RS-INT-5).
pub(super) fn ask_terminal() -> bool {
    *TELLS_KEYS.get_or_init(|| {
        super::blocking(|| matches!(terminal::supports_keyboard_enhancement(), Ok(true)))
    })
}

/// The terminal set up for the pane ([`set_up`]). A panic from now on
/// waits to be said ([`panic_hook`]). It stays so until the [`Armed`]
/// given back is dropped, by a panic's unwinding too, or another way out
/// restores it first.
pub(super) fn arm() -> io::Result<Armed> {
    panic_hook();
    // Dropped on an error too: what was set up by then is put back.
    let armed = Armed(());
    set_up()?;
    Ok(armed)
}

/// Keys raw, paste bracketed, and Shift+Enter told apart from Enter where
/// the terminal can.
fn set_up() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    ARMED.store(true, Ordering::SeqCst);
    let mut out = io::stdout();
    execute!(out, EnableBracketedPaste)?;
    let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
    if ask_terminal() && execute!(out, PushKeyboardEnhancementFlags(flags)).is_ok() {
        KEYBOARD.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// The terminal set up for the pane ([`arm`]): dropped, it is as haest
/// found it ([`now`]).
#[must_use = "dropped, the terminal is restored at once"]
pub(super) struct Armed(());

impl Drop for Armed {
    fn drop(&mut self) {
        now();
    }
}

/// Ctrl+Z: the terminal as haest found it ([`now`]), haest stopped as
/// Ctrl+Z stops it in line mode (`signals::to_group`), and once it goes on,
/// set up for the pane again (the keyboard question is not asked again).
pub(super) fn stop() -> io::Result<()> {
    now();
    crate::signals::to_group(libc::SIGTSTP);
    set_up()
}

/// The pane's first row is `row` now.
pub(super) fn set_top(row: u16) {
    TOP.store(row, Ordering::SeqCst);
}

/// Held while the pane writes to the terminal: Err once the terminal is
/// restored, when the pane must write nothing more.
pub(super) fn writing() -> io::Result<MutexGuard<'static, ()>> {
    let held = between_frames();
    if ARMED.load(Ordering::SeqCst) {
        Ok(held)
    } else {
        Err(io::Error::other("the terminal is restored"))
    }
}

/// Held while something else writes to the terminal the pane draws on (a
/// status report), whether the pane is up or not: what it writes lands
/// between two of the pane's frames, never inside one, where it would cut
/// an escape sequence in two.
pub(crate) fn between_frames() -> MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the pane's frames are held off now ([`between_frames`]).
#[cfg(test)]
pub(crate) fn frames_held_off() -> bool {
    WRITING.try_lock().is_err()
}

/// The terminal as haest found it: the pane's rows blanked, the caret
/// shown, keys cooked. A second call does nothing; with no pane up, nor
/// does the first.
pub(crate) fn now() {
    let _writing = between_frames();
    undo();
}

fn undo() {
    if !ARMED.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = io::stdout();
    if KEYBOARD.swap(false, Ordering::SeqCst) {
        let _ = queue!(out, PopKeyboardEnhancementFlags);
    }
    let top = TOP.load(Ordering::SeqCst);
    let _ = queue!(
        out,
        DisableBracketedPaste,
        MoveTo(0, top),
        Clear(ClearType::FromCursorDown),
        Show
    );
    // A draw cut short leaves no update held back.
    let _ = out.write_all(super::screen::SYNC_OFF);
    let _ = out.flush();
    let _ = terminal::disable_raw_mode();
    let panics = std::mem::take(&mut *PANICS.lock().unwrap_or_else(PoisonError::into_inner));
    let mut err = io::stderr().lock();
    for said in panics {
        let _ = writeln!(err, "\n{said}");
    }
}

#[cfg(test)]
mod tests;

/// SIGTERM, SIGHUP and SIGQUIT restore the terminal before they end haest
/// (`signals.rs`); registered once, before the pane's first write.
pub(super) fn on_signals() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| crate::signals::on_end(now));
}

/// A panic while the pane is up leaves the terminal be: one that is caught
/// (a thread's that is joined, a tokio task's) ends no haest, and the pane
/// draws on; one that ends haest unwinds, and that drops the pane, which
/// restores it. Said now, a panic would land in the pane's rows, which
/// leaving blanks: it is said once the terminal is restored ([`undo`]).
/// Built to abort on a panic, nothing unwinds: the terminal is restored
/// here.
fn panic_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if cfg!(panic = "abort") {
                // The pane may have panicked mid-write, holding the lock.
                let _writing = WRITING.try_lock();
                undo();
            }
            // Under the lock [`undo`] takes them with: one said after it
            // took them is said now.
            let mut panics = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
            if !ARMED.load(Ordering::SeqCst) {
                drop(panics);
                before(info);
                return;
            }
            let thread = std::thread::current();
            let mut said = format!("thread '{}' {info}", thread.name().unwrap_or("<unnamed>"));
            let trace = Backtrace::capture();
            if trace.status() == BacktraceStatus::Captured {
                let _ = write!(said, "\nstack backtrace:\n{trace}");
            }
            panics.push(said);
        }));
    });
}
