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

/// `TestBackend` with the cursor a terminal has: after the last cell
/// written, home once a scroll region is reset, where a clear starts.
struct Vt(TestBackend);

impl Screen for Vt {
    fn size(&mut self) -> io::Result<Size> {
        Screen::size(&mut self.0)
    }

    fn cursor(&mut self) -> io::Result<Position> {
        Screen::cursor(&mut self.0)
    }

    fn draw<'a>(
        &mut self,
        cells: impl Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    ) -> io::Result<()> {
        let cells: Vec<_> = cells.collect();
        let last = cells.last().map(|&(x, y, _)| Position::new(x + 1, y));
        Screen::draw(&mut self.0, cells.into_iter())?;
        if let Some(at) = last {
            let Ok(()) = self.0.set_cursor_position(at);
        }
        Ok(())
    }

    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()> {
        Screen::scroll_up(&mut self.0, bottom, n)?;
        let Ok(()) = self.0.set_cursor_position(Position::ORIGIN);
        Ok(())
    }

    fn clear_from(&mut self, row: u16) -> io::Result<()> {
        Screen::clear_from(&mut self.0, row)
    }

    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()> {
        Screen::caret(&mut self.0, at, shown)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn sync(&mut self, _on: bool) -> io::Result<()> {
        Ok(())
    }
}

/// The terminal resized right after lines went above the pane, before the
/// pane was drawn again (writing them left the cursor at their end): the
/// pane is drawn right under them, with no blank rows or old pane between.
#[test]
fn a_resize_right_after_lines_keeps_the_pane_under_them() {
    let mut inline = Inline::new(Vt(TestBackend::new(20, 8))).unwrap();
    pane(&mut inline, &["P1", "P2"]);
    inline.insert(&lines(&["a", "b", "c"])).unwrap();
    inline.screen_mut().0.resize(20, 9);
    pane(&mut inline, &["P1", "P2"]);
    let screen = rows(inline.screen().0.buffer());
    assert_eq!(screen[..5], ["a", "b", "c", "P1", "P2"], "{screen:?}");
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
