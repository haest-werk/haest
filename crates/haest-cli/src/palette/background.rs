//! The terminal's background, as it answers when queried: OSC 11 (`ESC ]
//! 11 ; ? ESC \`), then DA1 (`ESC [ c`). Nearly every terminal answers
//! DA1, and a terminal answers in order, so its answer is the sign that no
//! answer to OSC 11 is coming: a terminal that does not know OSC 11 costs
//! one round trip. One that answers neither (Eterm, shellinabox) holds
//! haest up [`WAIT`].
//!
//! Queried on the controlling terminal (`/dev/tty`), its keys raw for the
//! while ([`modes::Changed`]: put back on every way out, a signal's end
//! too), and read a byte at a time ([`answer`]), so a key typed after the
//! answers stays for the prompt. Not queried:
//! - through a pipe or a socket on stdout, or on stdin until haest has read
//!   it to its end: another program in the pipeline may be reading the
//!   terminal (`haest -p | less`, `fzf | haest -p "why"`), and would find
//!   its keys raw and the answer typed into it;
//! - where haest draws on another terminal than its controlling one
//!   (stderr or stdout on another terminal): that one's background is not
//!   the one queried, and whoever has the controlling one would lose keys
//!   to it;
//! - from a background job: setting the terminal's modes would stop it
//!   (SIGTTOU);
//! - with keys typed ahead waiting: they would be read with the answers;
//! - under GNU screen: one built to know OSC 11 passes it on to the
//!   terminal outside and answers DA1 itself, so the answer to OSC 11
//!   comes after the sign, once haest has stopped reading, and lands in
//!   the prompt.
//!
//! A key typed in the round trip itself is read with the answers and lost,
//! but for the keys that signal (Ctrl+C, Ctrl+\, Ctrl+Z): their signal goes
//! out once the terminal's modes are back, as the terminal would have sent
//! it. Past [`MOST`] bytes (a paste), the rest stays for the prompt.

use std::{
    fs::{File, FileType},
    io::{self, ErrorKind, IsTerminal, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::{FileTypeExt, OpenOptionsExt},
    },
    time::{Duration, Instant},
};

use self::answer::{Answer, Scan};
use super::rgb::Rgb;
use crate::{modes, render::file_type};

mod answer;

/// How long the answers are waited for: what a terminal that answers
/// neither question holds haest up, as every other answers DA1 at once.
/// Long, as an answer that comes once haest stopped reading lands in the
/// prompt as keys, and a round trip over SSH alone can take hundreds of
/// milliseconds. Once an answer has begun, one more wait for its end: then
/// the read stops, whatever comes.
const WAIT: Duration = Duration::from_secs(1);

/// The most bytes read: both answers take under 100. Past it, what comes
/// is keys (a paste), and stays for the prompt.
const MOST: usize = 256;

/// The query: OSC 11, then DA1.
const QUERY: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

/// The background of the terminal haest runs in, as it answers; None when
/// it does not, or is not queried (the module's list). `var` reads the
/// environment. Blocks up to [`WAIT`], twice that for an answer begun late.
pub(super) fn query(var: impl Fn(&str) -> Option<String>) -> Option<Rgb> {
    if under_screen(var) || shared() || !drawn_on() {
        return None;
    }
    let tty = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/tty")
        .ok()?;
    background_of(&tty, WAIT)
}

/// Another program may read the terminal meanwhile: stdout is a pipe or a
/// socket (`haest -p | less`), or stdin is one that what writes it may
/// still write (`fzf | haest -p "why"`, which leaves it unread). A pipe on
/// stdin read to its end (`git diff | haest -p`, which print mode reads
/// before the terminal is queried) is not: what wrote it is done.
fn shared() -> bool {
    let piped = |kind: Option<FileType>| kind.is_some_and(|k| k.is_fifo() || k.is_socket());
    piped(file_type(&io::stdout()))
        || (piped(file_type(&io::stdin())) && !drained(libc::STDIN_FILENO))
}

/// `fd` came to its end: readable at once, and then nothing to read. In
/// that order: counted first, a write landing before the wait would look
/// like the end.
fn drained(fd: RawFd) -> bool {
    if !matches!(modes::readable(fd, Duration::ZERO), Ok(true)) {
        return false;
    }
    let mut waiting: libc::c_int = 0;
    #[expect(unsafe_code, reason = "ioctl(2) FIONREAD: what waits to be read")]
    // SAFETY: FIONREAD writes one int, through a pointer to one.
    let counted = unsafe { libc::ioctl(fd, libc::FIONREAD, &raw mut waiting) };
    counted == 0 && waiting == 0
}

/// What haest draws on is the terminal queried, `/dev/tty`, and haest is in
/// its foreground: stderr, where its colors go, and stdout where it is a
/// terminal (the pane, the answer drawn). Querying another terminal than
/// the one drawn on gives the wrong one's background, and takes the keys
/// of whoever has it.
fn drawn_on() -> bool {
    in_the_foreground(libc::STDERR_FILENO)
        && (!io::stdout().is_terminal() || in_the_foreground(libc::STDOUT_FILENO))
}

/// haest runs under GNU screen, where `var` reads the environment: `STY`
/// is its own, and a `TERM` of `screen` outside tmux (`TMUX`) may be it,
/// over SSH too.
fn under_screen(var: impl Fn(&str) -> Option<String>) -> bool {
    let screen_term = var("TERM").is_some_and(|t| t.starts_with("screen"));
    var("STY").is_some() || (screen_term && var("TMUX").is_none())
}

/// The background `tty` answers, waiting up to `wait` for the answers;
/// None when keys typed ahead wait there (they stay), or no answer to
/// OSC 11 came. The keys that signal, typed meanwhile, signal once the
/// modes are back.
fn background_of(tty: &File, wait: Duration) -> Option<Rgb> {
    let fd = tty.as_raw_fd();
    let (answer, before) = {
        let raw = modes::Changed::on(fd, raw);
        // None: not a terminal, or a signal is ending haest.
        let before = raw.before()?;
        // Raw first: a line typed without Enter waits too, readable only
        // once the keys are raw. A terminal that cannot be waited on is
        // not queried either.
        if !matches!(modes::readable(fd, Duration::ZERO), Ok(false)) {
            return None;
        }
        (exchange(tty, wait), before)
    };
    // To haest's group: the terminal's foreground group, where the
    // terminal sends it.
    signals(&answer.keys, &before)
        .into_iter()
        .for_each(crate::signals::to_group);
    answer.background
}

/// Keys raw: each byte read as it comes (a read returns at the first,
/// `VMIN` 1, with no timer, `VTIME` 0), nothing echoed, Ctrl+C a byte.
fn raw(m: &mut libc::termios) {
    m.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
    m.c_cc[libc::VMIN] = 1;
    m.c_cc[libc::VTIME] = 0;
}

/// Writes `tty` the query and reads, a byte at a time, until the answer to
/// DA1, [`MOST`] bytes, or the [`Deadline`].
fn exchange(mut tty: &File, wait: Duration) -> Answer {
    let mut scan = Scan::default();
    if tty.write_all(QUERY).is_err() {
        return scan.end();
    }
    let fd = tty.as_raw_fd();
    let mut deadline = Deadline::after(Instant::now(), wait);
    while !scan.answered() && scan.pushed() < MOST {
        match modes::readable(fd, deadline.left(Instant::now())) {
            Ok(true) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // The wait is up, or the terminal cannot be waited on.
            _ => break,
        }
        match modes::read_byte(fd) {
            Ok(Some(byte)) => {
                deadline.came(byte, Instant::now());
                scan.push(byte);
            }
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            // The terminal hung up, or cannot be read.
            _ => break,
        }
    }
    scan.end()
}

/// When the read of the answers stops: `wait` after the query, or `wait`
/// after an answer's first byte (its ESC), moved that once only. A hard
/// stop: keys that keep coming never move it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Deadline {
    at: Instant,
    wait: Duration,
    moved: bool,
}

impl Deadline {
    /// `wait` after the query, written at `asked`.
    fn after(asked: Instant, wait: Duration) -> Self {
        Self {
            at: asked + wait,
            wait,
            moved: false,
        }
    }

    /// `byte` came at `now`: the first ESC moves the deadline to `wait`
    /// from then.
    fn came(&mut self, byte: u8, now: Instant) {
        if byte == 0x1b && !self.moved {
            self.at = now + self.wait;
            self.moved = true;
        }
    }

    /// What is left of the wait at `now`.
    fn left(&self, now: Instant) -> Duration {
        self.at.saturating_duration_since(now)
    }
}

/// `fd` is this process's controlling terminal, and the process is in its
/// foreground.
#[expect(unsafe_code, reason = "tcgetpgrp(3) and getpgrp(2)")]
fn in_the_foreground(fd: RawFd) -> bool {
    // SAFETY: no memory is passed; a descriptor that is not the
    // controlling terminal (another terminal, or none) is an error (-1,
    // ENOTTY), never a process group.
    let foreground = unsafe { libc::tcgetpgrp(fd) };
    // SAFETY: no memory is passed; it cannot fail.
    foreground != -1 && foreground == unsafe { libc::getpgrp() }
}

/// The signals `keys` ask for, in order, on a terminal whose modes were
/// `modes`: its interrupt (SIGINT), quit (SIGQUIT) and suspend (SIGTSTP)
/// keys, where it has them, and its keys made signals then (`ISIG`).
fn signals(keys: &[u8], modes: &libc::termios) -> Vec<libc::c_int> {
    if modes.c_lflag & libc::ISIG == 0 {
        return Vec::new();
    }
    let by_key = [
        (libc::VINTR, libc::SIGINT),
        (libc::VQUIT, libc::SIGQUIT),
        (libc::VSUSP, libc::SIGTSTP),
    ]
    .map(|(at, sig)| (modes.c_cc[at], sig));
    keys.iter()
        .filter_map(|&key| {
            by_key
                .iter()
                .find(|&&(k, _)| k == key && k != libc::_POSIX_VDISABLE)
                .map(|&(_, sig)| sig)
        })
        .collect()
}

#[cfg(test)]
mod tests;
