mod resize;

use ratatui_core::backend::{Backend, TestBackend};

use super::*;

/// A buffer's rows as text, trailing blanks cut.
pub(in crate::tui) fn rows(buf: &Buffer) -> Vec<String> {
    let width = usize::from(buf.area.width);
    buf.content
        .chunks(width.max(1))
        .map(|row| {
            let text: String = row.iter().map(ratatui_core::buffer::Cell::symbol).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

fn lines(texts: &[&str]) -> Vec<Line> {
    texts
        .iter()
        .map(|t| Line::from(vec![crate::markdown::Span::plain(*t)]))
        .collect()
}

/// A pane `height` rows tall, each row its name.
fn pane(inline: &mut Inline<impl Screen>, names: &[&str]) {
    let height = u16::try_from(names.len()).unwrap();
    inline
        .draw(height, |buf| {
            let area = buf.area;
            for (y, name) in (area.y..).zip(names) {
                buf.set_string(0, y, name, ratatui_core::style::Style::default());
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

/// The pane as tall as it may be: lines still go above it, each one once,
/// in order, none written over another (a terminal ignores a scroll region
/// of one row, so the pane always leaves two above it).
#[test]
fn lines_above_a_pane_at_its_tallest_are_all_kept_in_order() {
    let mut inline = Inline::new(TestBackend::new(12, 8)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline
        .insert(&lines(&["0", "1", "2", "3", "4", "5", "6"]))
        .unwrap();
    let tallest = usize::from(inline.max_height());
    let names: Vec<String> = (0..tallest).map(|i| format!("P{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    pane(&mut inline, &names);
    inline.insert(&lines(&["a", "b", "c"])).unwrap();
    pane(&mut inline, &names);
    let top = usize::from(inline.area().y);
    let screen = rows(inline.screen().buffer());
    let mut transcript = rows(inline.screen().scrollback());
    transcript.extend_from_slice(&screen[..top]);
    assert_eq!(
        transcript,
        ["0", "1", "2", "3", "4", "5", "6", "a", "b", "c"],
        "{screen:?}"
    );
    assert_eq!(&screen[top..], names.as_slice());
}

/// A screen too short to leave the pane two rows above it (resized to two
/// rows): every line still reaches the scrollback, in order.
#[test]
fn lines_above_the_pane_on_a_two_row_screen_are_all_kept() {
    let mut inline = Inline::new(TestBackend::new(12, 2)).unwrap();
    pane(&mut inline, &["PANE"]);
    inline.insert(&lines(&["a", "b", "c"])).unwrap();
    pane(&mut inline, &["PANE"]);
    let mut transcript = rows(inline.screen().scrollback());
    let screen = rows(inline.screen().buffer());
    transcript.push(screen[0].clone());
    assert_eq!(transcript, ["a", "b", "c"], "{screen:?}");
    assert_eq!(screen[1], "PANE");
}

/// A code row's tint runs past its text to a column short of the screen's
/// edge, a blank row's from where its block's rows start: the text's
/// cells keep their own look, the last column has none.
#[test]
fn a_code_rows_tint_runs_to_a_column_short_of_the_edge() {
    let bg = crate::markdown::Color::Rgb(1, 2, 3);
    let mut inline = Inline::new(TestBackend::new(12, 6)).unwrap();
    pane(&mut inline, &["PANE"]);
    let mut code = lines(&["ab", ""]);
    code[1].spans.clear();
    code[0].fill = Some(crate::markdown::Fill { bg, from: 0 });
    code[1].fill = Some(crate::markdown::Fill { bg, from: 2 });
    inline.insert(&code).unwrap();
    pane(&mut inline, &["PANE"]);
    let buf = inline.screen().buffer();
    let tinted = |y| {
        (0..12)
            .filter(|&x| buf[(x, y)].bg == ratatui_core::style::Color::Rgb(1, 2, 3))
            .collect::<Vec<u16>>()
    };
    assert_eq!(tinted(0), (2..11).collect::<Vec<_>>());
    assert_eq!(tinted(1), (2..11).collect::<Vec<_>>());
    assert_eq!(rows(inline.screen().buffer())[..3], ["ab", "", "PANE"]);
}

/// An emoji made wide by its variation selector (`⚠️`, two columns on the
/// terminal, one by its characters' widths) counts as the terminal counts
/// it: a row of them breaks where the terminal's row ends, nothing cut off.
#[test]
fn a_row_of_wide_emoji_breaks_where_the_terminal_does() {
    let mut inline = Inline::new(TestBackend::new(80, 10)).unwrap();
    pane(&mut inline, &["PANE"]);
    let warnings = format!("{}END", "\u{26a0}\u{fe0f}".repeat(43));
    inline.insert(&lines(&[warnings.as_str()])).unwrap();
    pane(&mut inline, &["PANE"]);
    let shown = rows(inline.screen().buffer()).join("");
    assert_eq!(shown.matches('\u{26a0}').count(), 43, "{shown}");
    assert!(shown.contains("END"), "{shown}");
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
