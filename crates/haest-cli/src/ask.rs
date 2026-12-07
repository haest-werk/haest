//! One line from the human while a turn runs: the answer to an approval
//! ask, or (between turns) to an ANVIL question (`anvil.rs`).
//!
//! Only what is typed once the question could be read answers it: from
//! [`GRACE`] after it is on the screen ([`heard`], the one rule for the
//! line mode, the TUI's pane and `haest attach`). The prompter reads only
//! after the terminal has drawn the question, and [`read_answer`] waits
//! the grace out, then drops what was typed and not read yet: a line typed
//! at a question the model's own text drew, a key left at an ask given up,
//! or keys that were on their way as the question came up under them.
//! The line is then read from the terminal a byte at a time, so nothing past
//! the line is taken, and no buffer between the terminal and haest (std's
//! `Stdin` keeps one) can hold a byte typed before. Nothing but a terminal is
//! read: an approval is denied, and an ANVIL block not asked, without one.
//!
//! The read is WITHDRAWABLE. An ask the gate gives up on (an interrupt, the
//! timeout) must not leave a reader blocked on stdin, or it would swallow the
//! next line typed at the REPL prompt.

use std::{
    io::{ErrorKind, IsTerminal},
    os::fd::RawFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::modes;

/// How long a question is on the screen before a key answers it: too short
/// for a human to read it and decide, long enough to let a key typed for
/// what was there before land first (the prompt that just gave way, a
/// line half typed when it came up).
pub(crate) const GRACE: Duration = Duration::from_millis(400);

/// A key typed `at` answers the question drawn at `shown`: it came at
/// least [`GRACE`] after.
pub(crate) fn heard(shown: Instant, at: Instant) -> bool {
    at >= shown + GRACE
}

/// Why a human cannot answer an approval here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoTerminal {
    /// stdin is not a terminal: nobody types an answer.
    Stdin,
    /// stderr, where the question shows, is not a terminal (`2>log`): it
    /// would be asked where nobody sees it.
    Stderr,
    /// With --json the question is a line on stdout, and stdout is a
    /// regular file (`> out.jsonl`): no screen shows it. (A pipe may: `| jq`.)
    Stdout,
}

impl std::fmt::Display for NoTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Stdin => "there is no terminal to ask on",
            Self::Stderr => "stderr, where haest asks, is not a terminal",
            Self::Stdout => "stdout, where haest asks with --json, is a file",
        })
    }
}

/// Can a human answer here: stdin is a terminal, and the question shows
/// where someone can read it: on stderr, a terminal; with `json` a line on
/// stdout, which must not be a regular file.
pub(crate) fn interactive(json: bool) -> Result<(), NoTerminal> {
    if !std::io::stdin().is_terminal() {
        Err(NoTerminal::Stdin)
    } else if json && crate::render::is_a_file(&std::io::stdout()) {
        Err(NoTerminal::Stdout)
    } else if !json && !std::io::stderr().is_terminal() {
        Err(NoTerminal::Stderr)
    } else {
        Ok(())
    }
}

/// Raised when the read's future is dropped: the blocked reader then stops.
struct Withdraw(Arc<AtomicBool>);

impl Drop for Withdraw {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// The answer to the question just drawn: a line typed from [`GRACE`] on
/// ([`heard`]). None when stdin closed (at a terminal, Ctrl+D, after keys or
/// not) or the read was withdrawn.
pub(crate) async fn read_answer() -> Option<String> {
    let _plain = modes::Unbracketed::new();
    tokio::time::sleep(GRACE).await;
    drop_typed_ahead();
    let stop = Arc::new(AtomicBool::new(false));
    let _withdraw = Withdraw(stop.clone());
    tokio::task::spawn_blocking(move || read_line_until(&stop))
        .await
        .ok()
        .flatten()
}

/// [`read_answer`], with what is typed not shown (an ANVIL `secret` field):
/// the terminal's echo is off for the read, but for the line's end (as
/// `getpass` does), and on again after it, however the read ends: SIGTERM,
/// SIGHUP or SIGQUIT ending haest meanwhile too ([`modes::Changed`]).
pub(crate) async fn read_hidden() -> Option<String> {
    let _quiet = modes::Changed::on(libc::STDIN_FILENO, |m| {
        m.c_lflag &= !libc::ECHO;
        m.c_lflag |= libc::ECHONL;
    });
    read_answer().await
}

/// A line from stdin, a terminal: whoever asks makes sure it is one first
/// ([`interactive`]; an approval is denied, an ANVIL block not asked,
/// without one), so no other stdin is read here.
fn read_line_until(stop: &AtomicBool) -> Option<String> {
    terminal_line(libc::STDIN_FILENO, stop)
}

/// How long each wait for a key lasts before the read looks whether it
/// was withdrawn.
const SLICE: Duration = Duration::from_millis(100);

/// Waits in [`SLICE`]s until `fd` has something to read, so a withdrawn
/// read lets go of stdin before the REPL reads it again. False once `stop`
/// is raised, a key that came in the slice it was raised in included (it
/// stays in the terminal for the next reader), or when the wait fails.
fn readable(fd: RawFd, stop: &AtomicBool) -> bool {
    while !stop.load(Ordering::Relaxed) {
        match modes::readable(fd, SLICE) {
            Ok(true) => return !stop.load(Ordering::Relaxed),
            Ok(false) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    false
}

/// A line from the terminal `fd`, a byte at a time: what follows the line
/// stays in the terminal, where [`drop_typed_ahead`] reaches it, and a
/// withdrawn read lets go between any two bytes. Only Enter ends a line.
/// None on Ctrl+D (it means leave: keys typed before it answer nothing),
/// when the read failed or it was withdrawn.
fn terminal_line(fd: RawFd, stop: &AtomicBool) -> Option<String> {
    let mut line = Vec::new();
    while line.last() != Some(&b'\n') {
        if !readable(fd, stop) {
            return None;
        }
        match modes::read_byte(fd) {
            Ok(Some(byte)) => line.push(byte),
            // Ctrl+D: on an empty line the terminal closed; after a key or
            // two it hands them over with no Enter. Neither is an answer.
            Ok(None) => return None,
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(_) => return None,
        }
    }
    Some(String::from_utf8_lossy(&line).into_owned())
}

/// Drops what was typed at the terminal and not read yet, a whole line or
/// keys with no Enter: only what is typed from now on answers.
pub(crate) fn drop_typed_ahead() {
    drop_typed_ahead_on(libc::STDIN_FILENO);
}

fn drop_typed_ahead_on(fd: RawFd) {
    #[expect(unsafe_code, reason = "tcflush(3) drops a terminal's unread input")]
    // SAFETY: no memory is passed; a descriptor that is not a terminal is an
    // error, and nothing is dropped then.
    unsafe {
        libc::tcflush(fd, libc::TCIFLUSH);
    }
}

#[cfg(test)]
pub(crate) mod tests;
