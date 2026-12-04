//! The pane's size: the terminal it draws on, never another.

use super::*;
use crate::support::session::controlled_by;

/// haest's stdio on one terminal, 80x24, and its controlling terminal
/// another, 10x3 (`haest --ui tui > /dev/ttys005`, a harness that embeds
/// it): the pane measures the terminal it draws on, so it comes up there,
/// and Ctrl+D quits it.
#[test]
fn the_pane_measures_the_terminal_it_draws_on() {
    let home = Home::new("tui-size");
    let model = FakeModel::new([]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let (_controlling, other) = sized(10, 3);
    let mut command = pane_command(&home, &[], &end);
    controlled_by(&mut command, other.as_raw_fd());
    let mut child = Reaped(command.spawn().unwrap());
    let decided = |s: &str| s.contains("\x1b[c") || s.contains("too small");
    let shown = pty.wait_for(Duration::from_secs(30), decided);
    assert!(shown, "neither a pane nor why not:\n{:?}", pty.screen());
    let measured = pty.screen();
    assert!(!measured.contains("too small"), "{measured:?}");
    answer_the_panes_questions(&mut pty);
    let up = pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP));
    assert!(up, "no pane:\n{:?}", pty.screen());
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    drop(other);
}
