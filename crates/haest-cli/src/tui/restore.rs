//! The terminal as haest found it, on every way out while the pane is up:
//! the pane's quit, a panic, the second Ctrl+C's `exit(130)`, and SIGTERM,
//! SIGHUP or SIGQUIT. Its rows are blanked, the caret shown, the keys
//! cooked again. Global, since a panic hook, a signal and
//! `std::process::exit` know nothing of the pane.

use std::{
    io::{self, Write},
    sync::{
        Mutex, MutexGuard, Once, PoisonError,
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

/// The terminal set up for the pane: keys raw, paste bracketed, and
/// Shift+Enter told apart from Enter where the terminal can. A panic from
/// now on restores it first.
pub(super) fn arm() -> io::Result<()> {
    panic_hook();
    terminal::enable_raw_mode()?;
    ARMED.store(true, Ordering::SeqCst);
    let mut out = io::stdout();
    if let Err(e) = execute!(out, EnableBracketedPaste) {
        now();
        return Err(e);
    }
    let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
    if matches!(terminal::supports_keyboard_enhancement(), Ok(true))
        && execute!(out, PushKeyboardEnhancementFlags(flags)).is_ok()
    {
        KEYBOARD.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// The pane's first row is `row` now.
pub(super) fn set_top(row: u16) {
    TOP.store(row, Ordering::SeqCst);
}

/// Held while the pane writes to the terminal: Err once the terminal is
/// restored, when the pane must write nothing more.
pub(super) fn writing() -> io::Result<MutexGuard<'static, ()>> {
    let held = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    if ARMED.load(Ordering::SeqCst) {
        Ok(held)
    } else {
        Err(io::Error::other("the terminal is restored"))
    }
}

/// The terminal as haest found it: the pane's rows blanked, the caret
/// shown, keys cooked. A second call does nothing; with no pane up, nor
/// does the first.
pub(crate) fn now() {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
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
    let _ = out.write_all(b"\x1b[?2026l");
    let _ = out.flush();
    let _ = terminal::disable_raw_mode();
}

#[cfg(test)]
mod tests;

/// SIGTERM, SIGHUP and SIGQUIT restore the terminal before they end haest
/// (`signals.rs`); registered once, before the pane's first write.
pub(super) fn on_signals() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| crate::signals::on_end(now));
}

/// A panic restores the terminal, then says what it says.
fn panic_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // The pane may have panicked mid-write, holding the lock.
            let _writing = WRITING.try_lock();
            undo();
            before(info);
        }));
    });
}
