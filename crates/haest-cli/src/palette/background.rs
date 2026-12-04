//! The terminal's background, as the terminal answers: OSC 11 asked
//! (`ESC ] 11 ; ? ESC \`), then DA1 (`ESC [ c`). Nearly every terminal
//! answers DA1, and a terminal answers in order, so its answer is the sign
//! that no answer to OSC 11 is coming: a terminal that does not know OSC 11
//! costs one round trip. One that answers neither (Eterm, shellinabox)
//! holds haest up [`WAIT`].
//!
//! Asked on the controlling terminal (`/dev/tty`), its keys raw for the
//! while ([`modes::Changed`]: put back on every way out, a signal's end
//! too), and read a byte at a time, so a key typed after the answers stays
//! for the prompt. Not asked:
//! - through a pipe or a socket on stdout, or on stdin until haest has read
//!   it to its end: another program in the pipeline may be reading the
//!   terminal (`haest -p | less`, `fzf | haest -p "why"`), and would find
//!   its keys raw and the answer typed into it;
//! - where haest draws on another terminal than its controlling one
//!   (stderr or stdout on another terminal): that one's background is not
//!   asked, and whoever has the controlling one would lose keys to it;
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
//! it.

use std::{
    fs::{File, FileType},
    io::{self, ErrorKind, IsTerminal, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::{FileTypeExt, OpenOptionsExt},
    },
    ptr::null_mut,
    time::{Duration, Instant},
};

use super::rgb::Rgb;
use crate::{modes, render::file_type};

/// How long a terminal that answers neither question holds haest up.
const WAIT: Duration = Duration::from_millis(100);

/// The same over SSH, whose round trip alone may take longer: an answer
/// that comes once haest has stopped reading lands in the prompt as keys.
const WAIT_SSH: Duration = Duration::from_secs(1);

/// OSC 11 asked, then DA1.
const QUESTIONS: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

/// The background of the terminal haest runs in, as it answers; None when
/// it does not, or is not asked (the module's list). `var` reads the
/// environment. Blocks up to [`WAIT`] ([`WAIT_SSH`] over SSH).
pub(super) fn ask(var: impl Fn(&str) -> Option<String>) -> Option<Rgb> {
    let wait = wait(&var)?;
    if shared() || !drawn_on() {
        return None;
    }
    let tty = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open("/dev/tty")
        .ok()?;
    asked(&tty, wait)
}

/// Another program may read the terminal meanwhile: stdout is a pipe or a
/// socket (`haest -p | less`), or stdin is one that what writes it may
/// still write (`fzf | haest -p "why"`, which leaves it unread). A pipe on
/// stdin read to its end (`git diff | haest -p`, which print mode reads
/// before the terminal is asked) is not: what wrote it is done.
fn shared() -> bool {
    let piped = |kind: Option<FileType>| kind.is_some_and(|k| k.is_fifo() || k.is_socket());
    piped(file_type(&io::stdout()))
        || (piped(file_type(&io::stdin())) && !drained(libc::STDIN_FILENO))
}

/// `fd` came to its end: readable at once, with nothing to read.
fn drained(fd: RawFd) -> bool {
    let mut waiting: libc::c_int = 0;
    #[expect(unsafe_code, reason = "ioctl(2) FIONREAD: what waits to be read")]
    // SAFETY: FIONREAD writes one int, through a pointer to one.
    let asked = unsafe { libc::ioctl(fd, libc::FIONREAD, &raw mut waiting) };
    asked == 0 && waiting == 0 && matches!(readable(fd, Duration::ZERO), Ok(true))
}

/// What haest draws on is the terminal asked, `/dev/tty`, and haest is in
/// its foreground: stderr, where its colors go, and stdout where it is a
/// terminal (the pane, the answer drawn). Asking another terminal than
/// the one drawn on gives the wrong one's background, and takes the keys
/// of whoever has it.
fn drawn_on() -> bool {
    in_the_foreground(libc::STDERR_FILENO)
        && (!io::stdout().is_terminal() || in_the_foreground(libc::STDOUT_FILENO))
}

/// How long to wait for the answers where `var` reads the environment;
/// None under GNU screen, where the terminal is not asked: `STY` is its
/// own, and a `TERM` of `screen` outside tmux (`TMUX`) may be it, over
/// SSH too.
fn wait(var: impl Fn(&str) -> Option<String>) -> Option<Duration> {
    let screen_term = var("TERM").is_some_and(|t| t.starts_with("screen"));
    if var("STY").is_some() || (screen_term && var("TMUX").is_none()) {
        return None;
    }
    let ssh = var("SSH_CONNECTION").is_some() || var("SSH_TTY").is_some();
    Some(if ssh { WAIT_SSH } else { WAIT })
}

/// The background `tty` answers, waiting up to `wait` for the answers;
/// None when keys typed ahead wait there (they stay), or no answer to
/// OSC 11 came. The keys that signal, typed meanwhile, signal once the
/// modes are back.
fn asked(tty: &File, wait: Duration) -> Option<Rgb> {
    let fd = tty.as_raw_fd();
    let before = modes::modes(fd)?;
    let read = {
        let _raw = modes::Changed::on(fd, raw);
        // Raw first: a line typed without Enter waits too, readable only
        // once the keys are raw. A terminal that cannot be waited on is
        // not asked either.
        if !matches!(readable(fd, Duration::ZERO), Ok(false)) {
            return None;
        }
        exchange(tty, wait)
    };
    let answer = scan(&read);
    for sig in signals(&answer.keys, &before) {
        #[expect(
            unsafe_code,
            reason = "kill(2): the signal a key typed meanwhile asked for"
        )]
        // SAFETY: no memory is passed; 0 is this process's group, the
        // terminal's foreground group, where the terminal sends it.
        unsafe {
            libc::kill(0, sig);
        }
    }
    answer.background
}

/// Keys raw: each byte read as it comes, nothing echoed, Ctrl+C a byte.
fn raw(m: &mut libc::termios) {
    m.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
}

/// Asks `tty` both questions and reads, a byte at a time, until the
/// answer to DA1 or `wait` is up: what was read.
fn exchange(mut tty: &File, wait: Duration) -> Vec<u8> {
    let mut read = Vec::new();
    if tty.write_all(QUESTIONS).is_err() {
        return read;
    }
    let deadline = Instant::now() + wait;
    // Scanned whole only at a `c`, the last byte of DA1's answer.
    while !(read.last() == Some(&b'c') && scan(&read).answered) {
        let left = deadline.saturating_duration_since(Instant::now());
        match readable(tty.as_raw_fd(), left) {
            Ok(true) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // The wait is up, or the terminal cannot be waited on.
            _ => break,
        }
        let mut byte = [0_u8];
        match tty.read(&mut byte) {
            Ok(1) => read.push(byte[0]),
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            // The terminal hung up, or cannot be read.
            _ => break,
        }
    }
    read
}

/// Whether something waits at `fd` within `wait` (to the millisecond);
/// Ok(false) once the wait is up. select(2), not poll(2): macOS's poll does
/// not take `/dev/tty`, and says POLLNVAL at once.
#[expect(
    unsafe_code,
    reason = "select(2) and its fd_set: std cannot wait on a descriptor"
)]
fn readable(fd: RawFd, wait: Duration) -> io::Result<bool> {
    if usize::try_from(fd).map_or(true, |fd| fd >= libc::FD_SETSIZE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Under a thousand: 16 bits, which `suseconds_t` takes on macOS (32)
    // and Linux (64) alike.
    let millis = u16::try_from(wait.subsec_millis()).unwrap_or(999);
    let mut timeout = libc::timeval {
        tv_sec: libc::time_t::try_from(wait.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_usec: libc::suseconds_t::from(millis) * 1000,
    };
    let mut set = std::mem::MaybeUninit::<libc::fd_set>::uninit();
    // SAFETY: FD_ZERO writes the whole set.
    unsafe { libc::FD_ZERO(set.as_mut_ptr()) };
    // SAFETY: FD_ZERO initialised it.
    let mut set = unsafe { set.assume_init() };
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

/// What the terminal sent back, as far as it was read.
#[derive(Debug, Default, PartialEq, Eq)]
struct Answer {
    /// Its background, from its answer to OSC 11.
    background: Option<Rgb>,
    /// It answered DA1: no answer comes after it.
    answered: bool,
    /// What is in neither answer: keys typed meanwhile, an answer cut off.
    keys: Vec<u8>,
}

/// What `read` holds: the answer to OSC 11 (`ESC ] 11 ; <color>`, ended by
/// BEL, `ESC \`, or the next answer's ESC as rxvt-unicode 9.31 ends it), the
/// answer to DA1 (`ESC [ ? <numbers> c`), and the keys around them.
fn scan(read: &[u8]) -> Answer {
    let mut answer = Answer::default();
    let mut rest = read;
    while let Some((&first, after)) = rest.split_first() {
        if let Some((text, after)) = rest.strip_prefix(b"\x1b]").and_then(osc) {
            if let Some(color) = text.strip_prefix(b"11;").and_then(color) {
                answer.background = Some(color);
            }
            rest = after;
        } else if let Some(after) = rest.strip_prefix(b"\x1b[?").and_then(da1) {
            answer.answered = true;
            rest = after;
        } else {
            answer.keys.push(first);
            rest = after;
        }
    }
    answer
}

/// An OSC string's text and what follows its end; None when it has not
/// ended yet. A lone ESC may be rxvt-unicode's end or the start of ST:
/// the next byte tells.
fn osc(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = body.iter().position(|&b| b == 0x07 || b == 0x1b)?;
    let (text, rest) = body.split_at(end);
    match rest {
        [0x07, after @ ..] | [0x1b, b'\\', after @ ..] => Some((text, after)),
        [0x1b] => None,
        _ => Some((text, rest)),
    }
}

/// What follows the answer to DA1, after its `ESC [ ?`: its numbers and
/// `;`s, then `c`. None when it is not one, or not whole yet.
fn da1(body: &[u8]) -> Option<&[u8]> {
    let numbers = body
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b';')
        .count();
    body[numbers..].strip_prefix(b"c")
}

/// The color in an answer to OSC 11: `rgb:R/G/B` (or rxvt-unicode's
/// `rgba:R/G/B/A`, its alpha not used), each channel 1 to 4 hex digits,
/// scaled to 8 bits as X11 scales them.
fn color(spec: &[u8]) -> Option<Rgb> {
    let spec = std::str::from_utf8(spec).ok()?;
    let (channels, count) = match spec.strip_prefix("rgb:") {
        Some(channels) => (channels, 3),
        None => (spec.strip_prefix("rgba:")?, 4),
    };
    let levels: Vec<u8> = channels.split('/').map(level).collect::<Option<_>>()?;
    match levels[..] {
        [r, g, b, ..] if levels.len() == count => Some((r, g, b)),
        _ => None,
    }
}

/// A channel of 1 to 4 hex digits, scaled to 0 to 255 and rounded.
fn level(hex: &str) -> Option<u8> {
    if !(1..=4).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let max = (1_u32 << (4 * hex.len())) - 1;
    u8::try_from((value * 255 + max / 2) / max).ok()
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
