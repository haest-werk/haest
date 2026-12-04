//! The key that stops a turn, at the end of the spinner's line.

use super::*;
use crate::render::{STOP, spinner::with_stop};

/// While a turn runs the spinner's line ends with the key that stops it;
/// once the turn ends nothing of the line stays (as every spinner line).
#[test]
fn while_a_turn_runs_the_spinner_says_how_to_stop_it() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    s.tick(3000);
    let rows = s.tty.rows();
    assert!(rows.len() == 1 && rows[0].ends_with(STOP), "{rows:?}");
    s.show(4000, turn_end(StopReason::EndTurn, None));
    let rows = s.tty.rows();
    assert!(rows.iter().all(|r| !r.contains(STOP)), "{rows:?}");
}

/// On a row too narrow for both, what the turn does stays and the key
/// goes.
#[test]
fn a_narrow_row_keeps_what_the_turn_does() {
    let line = "⠹ Bash cargo test 12s".to_owned();
    assert!(with_stop(line.clone(), 80).ends_with(STOP));
    assert_eq!(with_stop(line.clone(), 30), line);
}
