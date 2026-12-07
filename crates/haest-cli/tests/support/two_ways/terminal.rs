//! The terminal a run's haest is on, sized as a window is, and answering
//! what haest asks it as a real one does: its background (dark) at once,
//! from its reader ([`Pty::answering`]); the pane's DA1 and cursor queries
//! from the poll that watches the screen ([`answer_queries`]), the cursor
//! where the emulator has it.

use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::Stdio,
};

use super::{
    Ui,
    screen::{COLS, ROWS, emulated},
};
use crate::support::{Home, LOCAL_KEY, pty::Pty, reaped::Reaped, session::in_the_foreground};

/// What haest asks the terminal about its background: OSC 11, then DA1.
const BACKGROUND_ASKED: &str = "\x1b]11;?\x1b\\\x1b[c";
/// A black terminal's answer.
const BLACK: &str = "\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;22c";

/// A terminal of [`COLS`] by [`ROWS`], and `haest <args>` of `home` on it
/// (stdin, stdout, stderr), drawn as `ui` says. It runs as a shell runs
/// its job: in the terminal's foreground, the terminal its controlling
/// one, so Ctrl+C is SIGINT where the keys are cooked and a key where they
/// are raw.
pub(super) fn with_haest(home: &Home, args: &[String], ui: Ui) -> (Pty, Reaped) {
    let (pty, end) = Pty::answering(BACKGROUND_ASKED, BLACK);
    set_size(&end);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut cmd = home.command(&args);
    let tty = || Stdio::from(end.try_clone().unwrap());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .env("HAEST_UI", ui.setting())
        .env("TERM", "xterm-256color")
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    in_the_foreground(&mut cmd);
    let child = Reaped(cmd.spawn().unwrap());
    (pty, child)
}

/// The terminal `end` is [`COLS`] by [`ROWS`], as a window's is.
fn set_size(end: &OwnedFd) {
    let size = libc::winsize {
        ws_row: ROWS,
        ws_col: COLS,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[expect(unsafe_code, reason = "ioctl(2) TIOCSWINSZ: the terminal's size")]
    // SAFETY: a valid descriptor, and a winsize that outlives the call.
    let set = unsafe { libc::ioctl(end.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
}

/// The pane's DA1 and cursor queries (`ESC [c`, `ESC [6n`) on `pty` past
/// the first `answered`, answered in order: it tells no Shift+Enter apart,
/// and the cursor is where the emulator has it as the query comes. The
/// background query's DA1 is the terminal's reader's to answer. Returns
/// how many are answered now.
pub(super) fn answer_queries(pty: &mut Pty, answered: usize) -> usize {
    let screen = pty.screen();
    let queries = queries(&screen);
    for &(at, query) in queries.iter().skip(answered) {
        let answer = match query {
            Query::Keyboard => "\x1b[?62c".to_owned(),
            Query::Cursor => {
                let (row, col) = emulated(&screen[..at]).screen().cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1)
            }
        };
        pty.type_keys(&answer);
    }
    queries.len()
}

#[derive(Debug, Clone, Copy)]
enum Query {
    Keyboard,
    Cursor,
}

/// The pane's queries in `screen`, each with where it ends.
fn queries(screen: &str) -> Vec<(usize, Query)> {
    let keyboard = screen.match_indices("\x1b[c").filter_map(|(at, q)| {
        // The background query's DA1 follows its OSC 11.
        let background = screen[..at].ends_with("\x1b]11;?\x1b\\");
        (!background).then_some((at + q.len(), Query::Keyboard))
    });
    let cursor = screen
        .match_indices("\x1b[6n")
        .map(|(at, q)| (at + q.len(), Query::Cursor));
    let mut found: Vec<_> = keyboard.chain(cursor).collect();
    found.sort_by_key(|(at, _)| *at);
    found
}
