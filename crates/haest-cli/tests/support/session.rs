//! Which session, process group and controlling terminal a `haest` under
//! test starts in. Never the terminal the tests run in: haest sets the
//! modes of its controlling terminal and queries it (OSC 11), so a run that
//! reached the developer's terminal would leave it raw.

use std::{os::unix::process::CommandExt, process::Command};

/// `cmd` starts in a session of its own, with no controlling terminal
/// (`Home::command` starts every haest so). A test's own terminal is its
/// controlling one only through [`in_the_foreground`].
#[expect(unsafe_code, reason = "setsid(2) between fork and exec")]
pub(crate) fn own_session(cmd: &mut Command) {
    let leave = || {
        // SAFETY: setsid(2) takes nothing and is async-signal-safe.
        if unsafe { libc::setsid() } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `leave` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { cmd.pre_exec(leave) };
}

/// `cmd`, in a session of its own ([`own_session`]), takes its stdin (a
/// `Pty`'s end) as its controlling terminal: it leads the terminal's
/// foreground process group, as a shell's job in the foreground does, so
/// the keys the terminal turns into signals (Ctrl+C's SIGINT) reach that
/// whole group.
#[expect(unsafe_code, reason = "TIOCSCTTY between fork and exec")]
pub(crate) fn in_the_foreground(cmd: &mut Command) {
    let lead = || {
        // SAFETY: ioctl(2) on stdin with an integer argument;
        // async-signal-safe.
        if unsafe { libc::ioctl(0, libc::TIOCSCTTY.into(), 0) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `lead` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { cmd.pre_exec(lead) };
}

/// `cmd`, in a session of its own ([`own_session`]), takes `tty` (a
/// `Pty`'s end that is not its stdio) as its controlling terminal: its
/// `/dev/tty` is a terminal other than the one it draws on, as for
/// `haest --ui tui > /dev/ttys005` or a harness that embeds it.
#[expect(unsafe_code, reason = "TIOCSCTTY between fork and exec")]
pub(crate) fn controlled_by(cmd: &mut Command, tty: std::os::fd::RawFd) {
    let take = move || {
        // SAFETY: ioctl(2) on a descriptor the child inherited across the
        // fork (it closes only at exec), with an integer argument;
        // async-signal-safe.
        if unsafe { libc::ioctl(tty, libc::TIOCSCTTY.into(), 0) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `take` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { cmd.pre_exec(take) };
}

/// `cmd` starts in a process group of its own in the tests' session, as a
/// shell starts a job: SIGTSTP stops only a group with a parent in its
/// session (the group of a session of its own is orphaned, and ignores
/// it), so a test of Ctrl+Z needs this. It lets go of the tests'
/// controlling terminal all the same (TIOCNOTTY, which keeps it in the
/// session), so `/dev/tty` is never that terminal.
#[expect(
    unsafe_code,
    reason = "open(2), TIOCNOTTY and close(2) between fork and exec"
)]
pub(crate) fn a_job(cmd: &mut Command) {
    cmd.process_group(0);
    let let_go = || {
        // SAFETY: a NUL-terminated path; open(2) is async-signal-safe.
        let tty = unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) };
        if tty == -1 {
            return Ok(()); // The tests have no controlling terminal.
        }
        // SAFETY: ioctl(2) with no argument on a descriptor just opened,
        // then close(2) of it; both async-signal-safe.
        let let_go = unsafe { libc::ioctl(tty, libc::TIOCNOTTY) };
        let error = std::io::Error::last_os_error();
        // SAFETY: as above.
        unsafe { libc::close(tty) };
        if let_go == -1 { Err(error) } else { Ok(()) }
    };
    // SAFETY: `let_go` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { cmd.pre_exec(let_go) };
}
