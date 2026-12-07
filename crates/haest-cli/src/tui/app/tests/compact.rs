//! The human's /compact on the pane's activity row, drawn.

use std::time::Duration;

use haest::wire::{Outbound, State};

use super::*;
use crate::render::{
    STOP, TurnStatus, phase_line,
    tests::{status_of, wire_frame},
};

/// How long the compaction has run when the pane is drawn.
const RAN: Duration = Duration::from_secs(3);

/// The approval asked meanwhile: its last line is the pane's question.
const ASKED: &str = "Bash: rm -rf build\nAllow? [y]es / [n]o: ";

/// A pane `width` wide whose renderer saw a `compacting` status, drawn
/// [`RAN`] later; with `asking`, the terminal's approval is open too. With
/// what the spinner says of that compaction then.
fn drawn(width: u16, asking: bool) -> (String, String) {
    let mut app = app(width, 12);
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, false);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let at = Instant::now();
    let status = wire_frame(1, Outbound::Status(status_of(State::Compacting, "m")));
    renderer.frame(&status, at);
    while let Ok(handoff) = handoffs.try_recv() {
        app.receive(handoff).unwrap();
    }
    if asking {
        ask(&mut app, ASKED, false);
    }
    app.draw(at + RAN).unwrap();
    let mut turn = TurnStatus::default();
    turn.on_frame(&status, at);
    let said = phase_line(turn.phase().unwrap(), at + RAN);
    (pane(&app), said)
}

/// The pane's row that starts with `said`, if one does.
fn row<'a>(pane: &'a str, said: &str) -> Option<&'a str> {
    pane.lines().map(str::trim).find(|l| l.starts_with(said))
}

/// Wide, the row says a compaction runs and for how long (the spinner's
/// own words for it), and offers no stop key: attached, Ctrl+C stops a
/// turn alone, and the row is the same in one process.
#[test]
fn a_wide_pane_shows_the_compaction_and_its_time_with_no_stop_key() {
    let (pane, said) = drawn(80, false);
    let row = row(&pane, &said).unwrap_or_else(|| panic!("no {said:?} row:\n{pane}"));
    assert!(!row.contains(STOP), "{row}");
}

/// Narrow, the compaction stays, within the pane's width.
#[test]
fn a_narrow_pane_keeps_the_compaction_in_its_width() {
    let (pane, said) = drawn(20, false);
    let row = row(&pane, &said).unwrap_or_else(|| panic!("no {said:?} row:\n{pane}"));
    assert!(row.chars().count() <= 20, "{row}");
}

/// An approval open in the pane hides nothing of it: the row still says a
/// compaction runs (a question asked while it runs is a mod's, and the
/// human sees what waits).
#[test]
fn an_open_approval_leaves_the_compaction_row() {
    let (pane, said) = drawn(80, true);
    assert!(
        pane.contains(ASKED.lines().last().unwrap().trim()),
        "{pane}"
    );
    assert!(row(&pane, &said).is_some(), "no {said:?} row:\n{pane}");
}
