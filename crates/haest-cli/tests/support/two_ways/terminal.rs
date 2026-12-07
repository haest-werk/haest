//! The terminal a run's haest is on, sized as a window is, and answering
//! what haest asks it at once, from its reader, as a real one does
//! ([`Pty::answering`]): its background (dark), its features (DA1: no
//! Shift+Enter told apart), and where its cursor is (where the emulator
//! has it).

use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::Stdio,
};

use super::{
    Ui,
    screen::{COLS, ROWS, emulated},
};
use crate::support::{
    Home, LOCAL_KEY,
    pty::{Answer, Pty},
    reaped::Reaped,
    session::in_the_foreground,
};

/// What haest asks the terminal, and what this one answers.
const ANSWERS: [(&str, Answer); 3] = [
    // Its background: OSC 11, then DA1. Black.
    (
        "\x1b]11;?\x1b\\\x1b[c",
        Answer::Text("\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;22c"),
    ),
    // DA1 alone, after the pane's keyboard query (`ESC [?u`): no answer to
    // that one, so no Shift+Enter told apart.
    ("\x1b[c", Answer::Text("\x1b[?62c")),
    ("\x1b[6n", Answer::Of(cursor_report)),
];

/// A terminal of [`COLS`] by [`ROWS`], and `haest <args>` of `home` on it
/// (stdin, stdout, stderr), drawn as `ui` says. It runs as a shell runs
/// its job: in the terminal's foreground, the terminal its controlling
/// one, so Ctrl+C is SIGINT where the keys are cooked and a key where they
/// are raw.
pub(super) fn with_haest(home: &Home, args: &[String], ui: Ui) -> (Pty, Reaped) {
    let (pty, end) = Pty::answering(&ANSWERS);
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

/// The cursor report (`ESC [6n`'s answer) of a terminal that showed
/// `shown`: where the emulator has the cursor.
fn cursor_report(shown: &[u8]) -> String {
    let (row, col) = emulated(shown).screen().cursor_position();
    format!("\x1b[{};{}R", row + 1, col + 1)
}
