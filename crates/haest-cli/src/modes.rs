//! A terminal's modes (termios), changed for a while: put back when the
//! change drops, and when SIGTERM, SIGHUP or SIGQUIT ends haest meanwhile
//! (`signals::on_end`). And a terminal read a byte at a time: waited on
//! ([`readable`]), then read ([`read_byte`]), so nothing past what is
//! wanted is taken. A hidden answer turns the echo off and reads its line
//! so (`ask.rs`); querying the terminal its background takes its keys raw
//! and reads the answer so (`palette/background.rs`). And a terminal's
//! size ([`size`]).

use std::{
    io,
    os::fd::RawFd,
    ptr::null_mut,
    sync::{
        Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Bracketed paste (`ESC [?2004h`) is on between prompts: the line editor
/// has it on only while a prompt reads, so a paste made while a turn runs
/// would arrive as bare lines, each newline an Enter and each line a turn of
/// its own. With it kept on, the terminal brackets that paste and the next
/// prompt takes it as one entry. Whether a [`KeptPastes`] is alive.
static KEPT: AtomicBool = AtomicBool::new(false);

/// Bracketed paste kept on between the line prompt's reads, off as the
/// shell finds it once this drops, and when a signal ends haest
/// (`signals::on_end`) or it exits ([`pastes_off`]). Nothing is written
/// unless stdin and stdout are terminals.
#[must_use = "dropped, bracketed paste goes off at once"]
pub(crate) struct KeptPastes;

impl KeptPastes {
    /// # Panics
    ///
    /// When first called outside the tokio runtime (`signals::on_end`).
    pub(crate) fn new() -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| crate::signals::on_end(pastes_off));
        KEPT.store(true, Ordering::Relaxed);
        Self
    }

    /// The prompt closed, and the line editor turned bracketed paste off:
    /// on again.
    pub(crate) fn restore(&self) {
        bracketed(true);
    }
}

impl Drop for KeptPastes {
    fn drop(&mut self) {
        KEPT.store(false, Ordering::Relaxed);
        bracketed(false);
    }
}

/// Bracketed paste off while this lives, for a question read from the
/// terminal a line at a time (cooked, so a paste's brackets would be in the
/// answer: a pasted `y` is not yes, a pasted secret holds the escapes); on
/// again after it when a [`KeptPastes`] keeps it on.
#[must_use = "dropped, bracketed paste is back at once"]
pub(crate) struct Unbracketed(bool);

impl Unbracketed {
    pub(crate) fn new() -> Self {
        let kept = KEPT.load(Ordering::Relaxed);
        if kept {
            bracketed(false);
        }
        Self(kept)
    }
}

impl Drop for Unbracketed {
    fn drop(&mut self) {
        if self.0 {
            bracketed(true);
        }
    }
}

/// Bracketed paste off now, for a way out that runs no drop (`exit`).
pub(crate) fn pastes_off() {
    if KEPT.load(Ordering::Relaxed) {
        bracketed(false);
    }
}

/// `ESC [?2004h` (or `l`) on stdout, when stdin and stdout are terminals.
fn bracketed(on: bool) {
    use std::io::{IsTerminal, Write};
    let (stdin, mut out) = (io::stdin(), io::stdout());
    if stdin.is_terminal() && out.is_terminal() {
        let set: &[u8] = if on { b"\x1b[?2004h" } else { b"\x1b[?2004l" };
        let _ = out.write_all(set).and_then(|()| out.flush());
    }
}

/// Every terminal whose modes a [`Changed`] holds changed.
static HELD: Held = Held(Mutex::new(Some(Vec::new())));

/// Every terminal's modes a [`Changed`] holds changed put back, and none
/// changed from now on: haest exits now, without dropping them.
pub(crate) fn put_back_all() {
    HELD.put_back_all();
}

/// A terminal's modes changed until this drops, or a signal ends haest:
/// then they are as they were. Nothing changes on a descriptor that is
/// not a terminal, nor once a signal is ending haest. Changes on one
/// terminal nest: each drop puts back the modes the latest change
/// found, so they come off in reverse order of taking, and the last
/// drop restores the terminal as it was.
#[must_use = "dropped, the terminal's modes are put back at once"]
pub(crate) struct Changed(Option<(RawFd, libc::termios)>);

impl Changed {
    /// `fd`'s modes as `change` makes them from what they are now.
    ///
    /// # Panics
    ///
    /// When first called outside the tokio runtime (`signals::on_end`).
    pub(crate) fn on(fd: RawFd, change: impl FnOnce(&mut libc::termios)) -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| crate::signals::on_end(|| HELD.put_back_all()));
        Self(HELD.change(fd, change).map(|before| (fd, before)))
    }

    /// The modes the change found; None when nothing changed.
    pub(crate) fn before(&self) -> Option<libc::termios> {
        self.0.map(|(_, before)| before)
    }
}

impl Drop for Changed {
    fn drop(&mut self) {
        if let Some((fd, _)) = self.0 {
            HELD.put_back(fd);
        }
    }
}

/// The terminals whose modes are changed, each with its modes from before,
/// the latest last; None once a signal is ending haest. Each step runs under
/// the lock, so a signal's end never comes between a change and its being
/// held (it would leave that change), and no change comes after it.
struct Held(Mutex<Option<Vec<(RawFd, libc::termios)>>>);

impl Held {
    /// `fd`'s modes changed as `change` makes them, and held: the modes
    /// found. None when nothing changed: `fd` is no terminal, or a signal
    /// is ending haest.
    fn change(&self, fd: RawFd, change: impl FnOnce(&mut libc::termios)) -> Option<libc::termios> {
        let mut held = self.lock();
        let held = held.as_mut()?;
        let before = current(fd)?;
        let mut changed = before;
        change(&mut changed);
        held.push((fd, before));
        set_modes(fd, &changed);
        Some(before)
    }

    /// The latest change held on `fd` undone; none when a signal's end put
    /// it back already.
    fn put_back(&self, fd: RawFd) {
        let mut held = self.lock();
        let Some(held) = held.as_mut() else {
            return;
        };
        if let Some(at) = held.iter().rposition(|&(f, _)| f == fd) {
            let (_, before) = held.remove(at);
            set_modes(fd, &before);
        }
    }

    /// Every change held undone, the latest first, and none made from now
    /// on. Under the lock: a [`Changed`] dropping meanwhile waits, then
    /// finds nothing to put back, so its descriptor is still open here.
    fn put_back_all(&self) {
        let mut held = self.lock();
        for (fd, before) in held.take().into_iter().flatten().rev() {
            set_modes(fd, &before);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Vec<(RawFd, libc::termios)>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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

/// Whether something waits at `fd` within `wait` (to the microsecond);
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
    let mut timeout = libc::timeval {
        tv_sec: libc::time_t::try_from(wait.as_secs()).unwrap_or(libc::time_t::MAX),
        // Under a million, which `suseconds_t` holds (32 bits on macOS).
        tv_usec: libc::suseconds_t::try_from(wait.subsec_micros()).unwrap_or_default(),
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

/// The size of the terminal `fd`, columns then rows: of that terminal, where
/// crossterm's `terminal::size()` measures the controlling one (`/dev/tty`)
/// whatever haest draws on. A terminal that says it has no size (a bare
/// pseudo-terminal) says 0x0; one that is not a terminal is an error.
pub(crate) fn size(fd: RawFd) -> io::Result<(u16, u16)> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[expect(unsafe_code, reason = "ioctl(2) TIOCGWINSZ reads a terminal's size")]
    // SAFETY: TIOCGWINSZ writes one winsize through the pointer, which
    // points at a live one; on a descriptor that is not a terminal it is an
    // error, and nothing is written.
    let read = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &raw mut size) };
    if read == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok((size.ws_col, size.ws_row))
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

#[cfg(test)]
mod tests;
