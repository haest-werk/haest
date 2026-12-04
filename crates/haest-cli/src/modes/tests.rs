//! Changes held and put back, on a pseudo-terminal, through a [`Held`] of
//! the test's own: the one haest holds lives as long as the process.

use std::os::fd::AsRawFd;

use super::*;

fn echo_off(m: &mut libc::termios) {
    m.c_lflag &= !libc::ECHO;
}

fn echoes(fd: RawFd) -> bool {
    current(fd).unwrap().c_lflag & libc::ECHO != 0
}

/// Changes nest, each undone to what it found, the latest first.
#[test]
fn each_change_is_put_back_to_what_it_found() {
    let (_keyboard, end) = crate::ask::tests::terminal();
    let fd = end.as_raw_fd();
    let held = Held(Mutex::new(Some(Vec::new())));
    assert!(echoes(fd));
    assert!(
        held.change(fd, echo_off)
            .is_some_and(|m| m.c_lflag & libc::ECHO != 0)
    );
    assert!(held.change(fd, |m| m.c_lflag &= !libc::ICANON).is_some());
    assert!(!echoes(fd));
    held.put_back(fd);
    assert!(!echoes(fd), "the first change is still held");
    held.put_back(fd);
    assert!(echoes(fd));
}

/// Once a signal is ending haest every change is put back, and none is
/// made after it: a change that comes then would leave the terminal as it
/// made it. A drop afterwards puts nothing back.
#[test]
fn once_haest_is_ending_no_change_is_made() {
    let (_keyboard, end) = crate::ask::tests::terminal();
    let fd = end.as_raw_fd();
    let held = Held(Mutex::new(Some(Vec::new())));
    assert!(held.change(fd, echo_off).is_some());
    held.put_back_all();
    assert!(echoes(fd), "not put back");
    assert_eq!(held.change(fd, echo_off).map(|m| m.c_lflag), None);
    assert!(echoes(fd), "changed after the end");
    held.put_back(fd);
    assert!(echoes(fd));
}
