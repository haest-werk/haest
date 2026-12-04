//! The key that stops a turn, at the end of the activity row.

use super::*;

/// While a turn runs the activity row ends with the key that stops it,
/// the first part to go on a narrow row; with no turn (a job running
/// between turns) it says nothing of stopping.
#[test]
fn while_a_turn_runs_the_row_says_how_to_stop_it() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let running = Outbound::Jobs {
        running: vec![JobInfo::new("b1", "sleep 60", "wait")],
    };
    fed.on(&wire_frame(1, running), now);
    let idle = text(&fed.row.activity(now, 0, 200));
    assert!(idle.contains("1 job") && !idle.contains(STOP), "{idle}");

    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    let wide = text(&fed.row.activity(now, 0, 200));
    assert!(wide.ends_with(STOP) && wide.contains("1 job"), "{wide}");
    let narrow = text(&fed.row.activity(now, 0, 24));
    assert!(!narrow.contains(STOP) && !narrow.is_empty(), "{narrow}");
}
