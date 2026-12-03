//! Each way out, in a child process on a terminal of its own: the terminal
//! is set up as the pane sets it up, then the child leaves that way, and
//! the terminal must be as it was (keys cooked, paste plain, caret shown).

use std::{
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::process::ExitStatusExt,
    },
    process::{Command, ExitStatus, Stdio},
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

/// Names the way out to the child: `panic`, `caught`, `exit`, `term` or
/// `hup`.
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
    match way.to_str() {
        Some("term") => ended_by(libc::SIGTERM),
        Some("hup") => ended_by(libc::SIGHUP),
        _ => {}
    }
    let _armed = arm().unwrap();
    set_top(0);
    if way == "panic" {
        panic!("on purpose, with the pane's terminal set up");
    }
    if way == "caught" {
        let caught = std::thread::spawn(|| panic!("caught on purpose")).join();
        assert!(caught.is_err());
        assert!(writing().is_ok(), "a caught panic took the pane down");
    }
    if way == "exit" {
        crate::tui::restore_terminal();
        std::process::exit(130);
    }
}

/// The pane set up as `Tui::start` sets it up, then `sig` comes: it must
/// end the child, by `sig`.
fn ended_by(sig: libc::c_int) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        on_signals();
        let _armed = arm().unwrap();
        set_top(0);
        #[expect(unsafe_code, reason = "raise(3): the signal a kill would send")]
        // SAFETY: no memory is passed.
        unsafe {
            libc::raise(sig);
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    });
    panic!("signal {sig} did not end it");
}

/// How the child that went out a way left the terminal.
struct Left {
    /// What the terminal showed.
    screen: String,
    /// It reads keys a line at a time and echoes them.
    cooked: bool,
    status: ExitStatus,
}

/// How the child left the terminal, going out `way`.
fn went_out(way: &str) -> Left {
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
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "{way}: still running\n{}",
            pty.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    #[expect(unsafe_code, reason = "tcgetattr(3): how the terminal reads keys now")]
    // SAFETY: a valid descriptor and room for one termios.
    let read = unsafe { libc::tcgetattr(end.as_raw_fd(), termios.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    #[expect(unsafe_code, reason = "tcgetattr filled it")]
    // SAFETY: tcgetattr succeeded, so every field is set.
    let termios = unsafe { termios.assume_init() };
    let cooked = termios.c_lflag & (libc::ICANON | libc::ECHO) == (libc::ICANON | libc::ECHO);
    Left {
        screen: pty.screen(),
        cooked,
        status,
    }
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

/// `text` is said after the terminal was restored, under the transcript:
/// said while the pane was up, it would be blanked with the pane's rows.
fn said_after_restoring(screen: &str, text: &str) -> bool {
    screen
        .rfind("\x1b[?2004l")
        .is_some_and(|restored| screen[restored..].contains(text))
}

/// A panic that ends haest: unwinding takes the pane down (`Tui`'s drop),
/// and the panic is said under the transcript after.
#[test]
fn a_panic_leaves_the_terminal_as_it_was() {
    let Left { screen, cooked, .. } = went_out("panic");
    assert!(cooked, "keys still raw after the panic:\n{screen:?}");
    assert!(told_back(&screen), "{screen:?}");
    assert!(
        said_after_restoring(&screen, "on purpose"),
        "the panic is said after:\n{screen:?}"
    );
}

/// A panic that is caught (a thread's, joined; a tokio task's) ends no
/// haest: the pane stays up and draws on, and the panic is said once it
/// leaves.
#[test]
fn a_caught_panic_leaves_the_pane_up() {
    let Left {
        screen,
        cooked,
        status,
    } = went_out("caught");
    assert!(status.success(), "{status}:\n{screen:?}");
    assert!(cooked, "{screen:?}");
    assert!(
        said_after_restoring(&screen, "caught on purpose"),
        "the panic is said once the pane left:\n{screen:?}"
    );
}

#[test]
fn the_second_ctrl_cs_exit_leaves_the_terminal_as_it_was() {
    let Left { screen, cooked, .. } = went_out("exit");
    assert!(cooked, "keys still raw after exit(130):\n{screen:?}");
    assert!(told_back(&screen), "{screen:?}");
}

/// SIGTERM and SIGHUP restore the terminal (`signals.rs`), then end haest
/// by that signal, as they always did.
#[test]
fn sigterm_and_sighup_leave_the_terminal_as_it_was() {
    for (way, sig) in [("term", libc::SIGTERM), ("hup", libc::SIGHUP)] {
        let Left {
            screen,
            cooked,
            status,
        } = went_out(way);
        assert_eq!(status.signal(), Some(sig), "{way}: {status}\n{screen:?}");
        assert!(cooked, "{way}: keys still raw:\n{screen:?}");
        assert!(told_back(&screen), "{way}: {screen:?}");
    }
}
