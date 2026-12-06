//! The human's /compact on the spinner's line: one more phase of it.

use std::time::Duration;

use haest::wire::{Outbound, State};

use super::*;
use crate::render::{
    STOP,
    spinner::clock,
    status::Doing,
    tests::{status_of, wire_frame},
};

/// `state`'s status frame comes `ms` after `s`'s start.
fn status(s: &mut Shown, seq: u64, ms: u64, state: State) -> bool {
    let frame = wire_frame(seq, Outbound::Status(status_of(state, "m")));
    s.r.show_frame(&frame, s.at(ms))
}

/// While a compaction runs the spinner says so, how long it has run (from
/// the status that said it started), and how to stop it; the status after
/// it takes the line away and nothing of it stays.
#[test]
fn a_compaction_spins_from_its_status_until_the_next() {
    let mut s = Shown::new(false, true, true);
    assert!(status(&mut s, 1, 1000, State::Compacting), "it spins");
    s.tick(4000);
    let rows = s.tty.rows();
    let words = Doing::Compacting.words();
    let took = clock(Duration::from_secs(3));
    assert!(rows.len() == 1, "{rows:?}");
    assert!(
        rows[0].contains(words) && rows[0].contains(&took),
        "{rows:?}"
    );
    assert!(rows[0].ends_with(STOP), "{rows:?}");
    assert!(!status(&mut s, 2, 5000, State::Idle), "it stops");
    assert_eq!(s.tty.rows(), Vec::<String>::new());
}

/// Through a pipe, with --json, or with the spinner off, a compaction
/// draws nothing on stderr: those print exactly what they printed before.
#[test]
fn off_a_terminal_a_compaction_draws_no_spinner() {
    for (json, color, on) in [
        (false, false, true),
        (true, true, true),
        (false, true, false),
    ] {
        let mut s = Shown::new(json, color, on);
        status(&mut s, 1, 0, State::Compacting);
        s.tick(3000);
        let words = Doing::Compacting.words();
        assert!(!s.tty.err().contains(words), "{json} {color} {on}");
    }
}
