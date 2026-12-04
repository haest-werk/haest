//! A terminal's modes (termios), changed for a while: put back when the
//! change drops, and when SIGTERM, SIGHUP or SIGQUIT ends haest meanwhile
//! (`signals::on_end`). And a terminal read a byte at a time: waited on
//! ([`readable`]), then read ([`read_byte`]), so nothing past what is
//! wanted is taken. A hidden answer turns the echo off and reads its line
//! so (`ask.rs`); querying the terminal its background takes its keys raw
//! and reads the answer so (`palette/background.rs`).

use std::{
    io,
    os::fd::RawFd,
    ptr::null_mut,
    sync::{Mutex, Once, PoisonError},
    time::Duration,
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
        let Some(saved) = current(fd) else {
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

/// The terminal `fd`'s modes now; None when it is not one.
#[expect(unsafe_code, reason = "tcgetattr(3) reads a terminal's modes")]
pub(crate) fn current(fd: RawFd) -> Option<libc::termios> {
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

/// Whether something waits at `fd` within `wait` (to the millisecond);
/// Ok(false) once the wait is up. select(2), not poll(2): macOS's poll does
/// not take a terminal device such as `/dev/tty`, and says POLLNVAL at
/// once.
#[expect(
    unsafe_code,
    reason = "select(2) and its fd_set: std cannot wait on a descriptor"
)]
pub(crate) fn readable(fd: RawFd, wait: Duration) -> io::Result<bool> {
    if !usize::try_from(fd).is_ok_and(|fd| fd < libc::FD_SETSIZE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Under a thousand: 16 bits, which `suseconds_t` takes on macOS (32)
    // and Linux (64) alike.
    let millis = u16::try_from(wait.subsec_millis()).unwrap_or(999);
    let mut timeout = libc::timeval {
        tv_sec: libc::time_t::try_from(wait.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_usec: libc::suseconds_t::from(millis) * 1000,
    };
    // SAFETY: an fd_set is plain bits, and all zero is the empty set.
    let mut set = unsafe { std::mem::zeroed::<libc::fd_set>() };
    // SAFETY: `fd` is under FD_SETSIZE (above), so its bit is in the set.
    unsafe { libc::FD_SET(fd, &raw mut set) };
    // SAFETY: a valid set and timeval; `fd + 1` (no overflow under
    // FD_SETSIZE) is one past the only descriptor in the set.
    let ready = unsafe {
        libc::select(
            fd + 1,
            &raw mut set,
            null_mut(),
            null_mut(),
            &raw mut timeout,
        )
    };
    match ready {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(false),
        _ => Ok(true),
    }
}

/// One byte read from `fd`, and nothing after it (std's readers would
/// buffer what follows); None at its end (a terminal's Ctrl+D, a hang-up).
pub(crate) fn read_byte(fd: RawFd) -> io::Result<Option<u8>> {
    let mut byte = 0_u8;
    #[expect(unsafe_code, reason = "read(2) of one byte")]
    // SAFETY: a valid one-byte buffer, and the count says one.
    let read = unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
    match read {
        1 => Ok(Some(byte)),
        0 => Ok(None),
        _ => Err(io::Error::last_os_error()),
    }
}
