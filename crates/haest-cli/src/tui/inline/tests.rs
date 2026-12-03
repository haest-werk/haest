use ratatui::backend::{Backend, TestBackend};

use super::*;

/// A buffer's rows as text, trailing blanks cut.
pub(in crate::tui) fn rows(buf: &Buffer) -> Vec<String> {
    let width = usize::from(buf.area.width);
    buf.content
        .chunks(width.max(1))
        .map(|row| {
            let text: String = row.iter().map(ratatui::buffer::Cell::symbol).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

fn lines(texts: &[&str]) -> Vec<Line<'static>> {
    texts.iter().map(|t| Line::raw((*t).to_owned())).collect()
}

/// A pane `height` rows tall, each row its name.
fn pane(inline: &mut Inline<TestBackend>, names: &[&str]) {
    let height = u16::try_from(names.len()).unwrap();
    inline
        .draw(height, |buf| {
            let area = buf.area;
            for (y, name) in (area.y..).zip(names) {
                buf.set_string(0, y, name, ratatui::style::Style::default());
            }
            None
        })
        .unwrap();
}

/// Lines go above the pane, which stays the last thing on the screen;
/// once the screen is full they go on into the scrollback, every one, in
/// order.
#[test]
fn lines_go_above_the_pane_and_on_into_the_scrollback() {
    let mut inline = Inline::new(TestBackend::new(12, 6)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline
        .insert(&lines(&["a", "b", "c", "d", "e", "f", "g"]))
        .unwrap();
    pane(&mut inline, &["PANE"]);
    assert_eq!(rows(inline.screen().scrollback()), ["a", "b"]);
    assert_eq!(
        rows(inline.screen().buffer()),
        ["c", "d", "e", "f", "g", "PANE"]
    );
}

/// A line wider than the screen takes as many rows as it needs, nothing
/// of it lost.
#[test]
fn a_long_line_wraps_above_the_pane() {
    let mut inline = Inline::new(TestBackend::new(10, 6)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline.insert(&lines(&["one two three four"])).unwrap();
    pane(&mut inline, &["PANE"]);
    let shown = rows(inline.screen().buffer()).join(" ");
    assert!(shown.starts_with("one two three four"), "{shown}");
}

/// The pane grows into the rows above it (they move up into the
/// scrollback, none lost) and shrinks leaving none of its old rows behind.
#[test]
fn the_pane_grows_and_shrinks_and_leaves_no_rows_behind() {
    let mut inline = Inline::new(TestBackend::new(12, 6)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline.insert(&lines(&["a", "b", "c", "d", "e"])).unwrap();
    pane(&mut inline, &["P1", "P2", "P3"]);
    assert_eq!(rows(inline.screen().scrollback()), ["a", "b"]);
    assert_eq!(
        rows(inline.screen().buffer()),
        ["c", "d", "e", "P1", "P2", "P3"]
    );
    pane(&mut inline, &["P1"]);
    assert_eq!(
        rows(inline.screen().buffer()),
        ["c", "d", "e", "P1", "", ""]
    );
    // The room below it is the next lines'.
    inline.insert(&lines(&["f"])).unwrap();
    pane(&mut inline, &["P1"]);
    assert_eq!(
        rows(inline.screen().buffer()),
        ["c", "d", "e", "f", "P1", ""]
    );
}

/// Leaving, the pane's rows are blanked and the caret is shown where they
/// began: what follows haest starts right under the transcript.
#[test]
fn leaving_blanks_the_pane_and_shows_the_caret_under_the_transcript() {
    let mut inline = Inline::new(TestBackend::new(12, 6)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline.insert(&lines(&["a", "b"])).unwrap();
    pane(&mut inline, &["P1", "P2"]);
    assert!(!inline.screen().cursor_visible(), "no caret asked for");
    inline.leave().unwrap();
    assert_eq!(rows(inline.screen().buffer()), ["a", "b", "", "", "", ""]);
    assert!(inline.screen().cursor_visible());
    assert_eq!(inline.screen().cursor_position(), Position::new(0, 2));
}

/// A smaller screen keeps the whole pane on it, drawn again at its new
/// size by the next draw; a terminal that moved its cursor in the resize
/// moves the pane as far.
#[test]
fn a_resize_keeps_the_pane_on_the_screen() {
    let mut inline = Inline::new(TestBackend::new(12, 8)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline
        .insert(&lines(&["a", "b", "c", "d", "e", "f", "g"]))
        .unwrap();
    pane(&mut inline, &["P1", "P2"]);
    assert_eq!(inline.area().y, 6);
    let screen = inline.screen_mut();
    screen.resize(10, 5);
    // The terminal kept its bottom rows: the cursor went up 3.
    let Ok(()) = screen.set_cursor_position(Position::new(0, 3));
    pane(&mut inline, &["P1", "P2"]);
    let area = inline.area();
    assert!(area.bottom() <= 5, "{area:?}");
    assert_eq!(inline.width(), 10);
    let screen = rows(inline.screen().buffer());
    assert_eq!(
        &screen[usize::from(area.y)..usize::from(area.bottom())],
        ["P1", "P2"]
    );
}

/// Lines that come after the screen shrank, before anything else was
/// drawn, are wrapped at its new width: none is cut at the old one.
#[test]
fn lines_after_a_resize_wrap_at_the_new_width() {
    let mut inline = Inline::new(TestBackend::new(20, 8)).unwrap();
    pane(&mut inline, &["PANE"]);
    let Ok(()) = inline.screen_mut().set_cursor_position(Position::new(0, 0));
    inline.screen_mut().resize(10, 8);
    inline.insert(&lines(&["one two three four"])).unwrap();
    pane(&mut inline, &["PANE"]);
    let shown = rows(inline.screen().buffer()).join(" ");
    assert!(shown.contains("one two three four"), "{shown}");
}
