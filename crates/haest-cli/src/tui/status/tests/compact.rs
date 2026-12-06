//! The human's /compact on the activity row.

use std::time::Duration;

use super::*;
use crate::render::STOP;

/// A `compacting` status puts the compaction on the activity row, timed
/// from that status, with the key that stops it; the status after it
/// leaves the row blank again.
#[test]
fn the_activity_row_shows_a_compaction_while_it_runs() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let compacting = wire_frame(1, Outbound::Status(status_of(State::Compacting, MODEL)));
    assert!(fed.on(&compacting, now), "the row changed");
    assert!(fed.row.ticking());
    let row = text(&fed.row.activity(now + Duration::from_secs(2), 0, 80));
    assert_eq!(counts(&row), [2], "{row}");
    assert!(row.ends_with(STOP), "{row}");

    let idle = wire_frame(2, Outbound::Status(status_of(State::Idle, MODEL)));
    assert!(fed.on(&idle, now), "the row changed");
    assert!(!fed.row.ticking());
    assert_eq!(text(&fed.row.activity(now, 0, 80)), "");
}
