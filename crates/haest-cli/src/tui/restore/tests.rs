//! Each way out, in a child process on a terminal of its own: the terminal
//! is set up as the pane sets it up, then the child leaves that way, and
//! the terminal must be as it was (keys cooked, paste plain, caret shown).

use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::*;

#[path = "../../../tests/support/pty.rs"]
#[expect(dead_code, reason = "the tests here never hang the terminal up")]
mod pty;
#[path = "../../../tests/support/reaped.rs"]
#[expect(dead_code, reason = "the children here are waited for, not read")]
mod reaped;

use pty::Pty;
use reaped::Reaped;

/// Names the way out to the child: `panic` or `exit`.
const WAY_OUT: &str = "HAEST_TEST_WAY_OUT";

/// The child the tests below run: the terminal set up for the pane, then
/// out the way [`WAY_OUT`] names. Run alone, it does nothing.
#[test]
#[ignore = "the tests below run it, each on a terminal of its own"]
#[expect(
    clippy::exit,
    reason = "the second Ctrl+C's way out, as run.rs takes it"
)]
fn child() {
    let Some(way) = std::env::var_os(WAY_OUT) else {
        return;
    };
    arm().unwrap();
    set_top(0);
    if way == "panic" {
        panic!("on purpose, with the pane's terminal set up");
    }
    if way == "exit" {
        crate::tui::restore_terminal();
        std::process::exit(130);
    }
}

/// What the terminal showed while the child went out `way`, and whether
/// it reads keys a line at a time and echoes them afterwards.
fn went_out(way: &str) -> (String, bool) {
    let (mut pty, end) = Pty::open();
    let on = |end: &OwnedFd| Stdio::from(end.try_clone().unwrap());
    // Killed and reaped however this test ends.
    let mut child = Reaped(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tui::restore::tests::child", "--ignored"])
            .args(["--nocapture", "--test-threads=1"])
            .env(WAY_OUT, way)
            .stdin(on(&end))
            .stdout(on(&end))
            .stderr(on(&end))
            .spawn()
            .unwrap(),
    );
    // The terminal answers whether it tells Shift+Enter apart: it does not.
    if pty.wait_for(Duration::from_secs(10), |s| s.contains("\x1b[c")) {
        pty.type_keys("\x1b[?62c");
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "{way}: still running\n{}",
            pty.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    #[expect(unsafe_code, reason = "tcgetattr(3): how the terminal reads keys now")]
    // SAFETY: a valid descriptor and room for one termios.
    let read = unsafe { libc::tcgetattr(end.as_raw_fd(), termios.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    #[expect(unsafe_code, reason = "tcgetattr filled it")]
    // SAFETY: tcgetattr succeeded, so every field is set.
    let termios = unsafe { termios.assume_init() };
    let cooked = termios.c_lflag & (libc::ICANON | libc::ECHO) == (libc::ICANON | libc::ECHO);
    (pty.screen(), cooked)
}

/// After the pane's terminal was set up, what the terminal was told: paste
/// plain again and the caret shown.
fn told_back(screen: &str) -> bool {
    let Some(set_up) = screen.rfind("\x1b[?2004h") else {
        return false;
    };
    let after = &screen[set_up..];
    after.contains("\x1b[?2004l") && after.contains("\x1b[?25h")
}

#[test]
fn a_panic_leaves_the_terminal_as_it_was() {
    let (screen, cooked) = went_out("panic");
    assert!(
        screen.contains("on purpose"),
        "the panic is still said:\n{screen:?}"
    );
    assert!(cooked, "keys still raw after the panic:\n{screen:?}");
    assert!(told_back(&screen), "{screen:?}");
}

#[test]
fn the_second_ctrl_cs_exit_leaves_the_terminal_as_it_was() {
    let (screen, cooked) = went_out("exit");
    assert!(cooked, "keys still raw after exit(130):\n{screen:?}");
    assert!(told_back(&screen), "{screen:?}");
}
