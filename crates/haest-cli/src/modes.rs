//! A terminal's modes (termios), changed for a while: put back when the
//! change drops, and when SIGTERM, SIGHUP or SIGQUIT ends haest meanwhile
//! (`signals::on_end`). A hidden answer turns the echo off (`ask.rs`);
//! asking the terminal its background takes its keys raw
//! (`palette/background.rs`).

use std::{
    os::fd::RawFd,
    sync::{Mutex, Once, PoisonError},
};

/// The terminals a [`Changed`] holds, each with its modes from before, the
/// latest last.
static HELD: Mutex<Vec<(RawFd, libc::termios)>> = Mutex::new(Vec::new());

/// A terminal's modes changed until this drops, or a signal ends haest:
/// then they are as they were. Nothing changes on a descriptor that is
/// not a terminal. Changes on one terminal nest: each drop puts back the
/// modes its own change found.
#[must_use = "dropped, the terminal's modes are put back at once"]
pub(crate) struct Changed(Option<RawFd>);

impl Changed {
    /// `fd`'s modes as `change` makes them from what they are now.
    ///
    /// # Panics
    ///
    /// The first call, outside the tokio runtime (`signals::on_end`).
    pub(crate) fn on(fd: RawFd, change: impl FnOnce(&mut libc::termios)) -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| crate::signals::on_end(put_back_all));
        let Some(saved) = modes(fd) else {
            return Self(None);
        };
        let mut changed = saved;
        change(&mut changed);
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((fd, saved));
        set_modes(fd, &changed);
        Self(Some(fd))
    }
}

impl Drop for Changed {
    fn drop(&mut self) {
        let Some(fd) = self.0 else {
            return;
        };
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        // None: a signal's end put it back already.
        if let Some(at) = held.iter().rposition(|&(f, _)| f == fd) {
            let (_, saved) = held.remove(at);
            set_modes(fd, &saved);
        }
    }
}

/// Every terminal a [`Changed`] holds as it was, the latest change undone
/// first. Under the lock: a [`Changed`] dropping meanwhile waits, then
/// finds nothing to put back, so its descriptor is still open here.
fn put_back_all() {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    for (fd, saved) in held.drain(..).rev() {
        set_modes(fd, &saved);
    }
}

/// The terminal `fd`'s modes; None when it is not one.
#[expect(unsafe_code, reason = "tcgetattr(3) reads a terminal's modes")]
pub(crate) fn modes(fd: RawFd) -> Option<libc::termios> {
    let mut modes = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: a buffer the size of one termios, which tcgetattr fills
    // whole when it returns 0.
    let read = unsafe { libc::tcgetattr(fd, modes.as_mut_ptr()) };
    // SAFETY: tcgetattr returned 0, so the buffer is filled.
    (read == 0).then(|| unsafe { modes.assume_init() })
}

#[expect(unsafe_code, reason = "tcsetattr(3) sets a terminal's modes")]
fn set_modes(fd: RawFd, modes: &libc::termios) {
    // SAFETY: a valid termios, as tcgetattr read it; on a descriptor that
    // is not a terminal it is an error, and nothing changes.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, modes) };
}
