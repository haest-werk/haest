//! The rows of the inputs that wait for a turn, above the activity row.

use super::*;

/// What the conversation queued is listed by its text, one row each,
/// control characters inert, past a few counted in one more row, never
/// wider than the pane; the human's typed lines come after it.
#[test]
fn queued_inputs_are_listed_by_their_text_then_counted() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let mut status = status_of(State::Running, "m");
    status.queued = 7;
    status.waiting = vec![
        "first \u{1b}[31mred".into(),
        "x".repeat(300),
        "third".into(),
        "fourth".into(),
        "fifth".into(),
    ];
    assert!(fed.on(&wire_frame(1, Outbound::Status(status)), now));
    let rows: Vec<String> = fed
        .row
        .queued(["typed"].into_iter(), 30)
        .iter()
        .map(text)
        .collect();
    assert!(rows.len() < 7, "a few listed, the rest counted: {rows:?}");
    assert!(
        rows[0].contains("first") && !rows[0].contains('\u{1b}'),
        "{rows:?}"
    );
    assert!(rows.iter().all(|r| r.width() <= 30), "{rows:?}");
    assert!(counts(rows.last().unwrap()).contains(&5), "{rows:?}");
    assert!(
        !rows.iter().any(|r| r.contains("typed")),
        "listed in order: {rows:?}"
    );

    let mut few = status_of(State::Running, "m");
    few.queued = 1;
    few.waiting = vec!["one".into()];
    fed.on(&wire_frame(2, Outbound::Status(few)), now);
    let rows: Vec<String> = fed
        .row
        .queued(["typed"].into_iter(), 30)
        .iter()
        .map(text)
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows[0].contains("one") && rows[1].contains("typed"),
        "{rows:?}"
    );
    assert!(fed.row.queued(std::iter::empty(), 30).len() == 1);
}

/// A queued text shows its first line, made inert after the cut (T96 F3):
/// a line break written as CRLF leaves nothing of itself on the row, as at
/// the line prompt. A line the human typed is made inert the same way.
#[test]
fn a_queued_text_shows_its_first_line_and_nothing_of_the_break() {
    let mut fed = Fed::default();
    let mut status = status_of(State::Running, "m");
    status.queued = 1;
    status.waiting = vec!["first\r\nsecond".into()];
    fed.on(&wire_frame(1, Outbound::Status(status)), Instant::now());
    let typed = ["typed \u{1b}[31mred\r\nmore"];
    let rows: Vec<String> = fed
        .row
        .queued(typed.into_iter(), 40)
        .iter()
        .map(text)
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    for (row, first) in rows.iter().zip(["first", "typed"]) {
        assert!(row.contains(first), "{rows:?}");
        assert!(
            !row.contains("\\r") && !row.contains('\u{1b}'),
            "the break or an escape on the row: {rows:?}"
        );
        assert!(!row.contains("second") && !row.contains("more"), "{rows:?}");
    }
}
