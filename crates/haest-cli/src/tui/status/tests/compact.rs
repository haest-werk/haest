//! The human's /compact on the activity row.

use std::time::Duration;

use super::*;
use crate::render::STOP;

/// A `compacting` status puts the compaction on the activity row, timed
/// from that status, with no stop key: the row is one for the TUI in one
/// process and attached, and attached, Ctrl+C stops a turn alone. The
/// status after it leaves the row blank again, and a turn then still ends
/// with the key.
#[test]
fn the_activity_row_shows_a_compaction_with_no_stop_key() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let compacting = wire_frame(1, Outbound::Status(status_of(State::Compacting, MODEL)));
    assert!(fed.on(&compacting, now), "the row changed");
    assert!(fed.row.ticking());
    let row = text(&fed.row.activity(now + Duration::from_secs(2), 0, 80));
    assert_eq!(counts(&row), [2], "it shows it runs: {row}");
    assert!(!row.contains(STOP), "{row}");

    let idle = wire_frame(2, Outbound::Status(status_of(State::Idle, MODEL)));
    assert!(fed.on(&idle, now), "the row changed");
    assert!(!fed.row.ticking());
    assert_eq!(text(&fed.row.activity(now, 0, 80)), "");
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(3, start), now);
    let turn = text(&fed.row.activity(now, 0, 80));
    assert!(turn.ends_with(STOP), "{turn}");
}
