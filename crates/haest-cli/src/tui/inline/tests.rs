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
        cells: impl Iterator<Item = (u16, u16, &'a ratatui_core::buffer::Cell)>,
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

    fn clear_row(&mut self, at: Position) -> io::Result<()> {
        Screen::clear_row(&mut self.0, at)
    }

    fn fill(&mut self, at: Position, cells: u16, bg: crate::markdown::Color) -> io::Result<()> {
        Screen::fill(&mut self.0, at, cells, bg)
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

/// A terminal that rewraps its rows on a resize, as tmux does: a row is as
/// wide as the cells written on it since it was last cleared (spaces
/// written over text count), a narrower screen splits a wider row into
/// several, the bottom rows stay on the screen (the top ones go into the
/// scrollback, which this one drops), and the cursor stays on its cell.
struct Reflow {
    screen: TestBackend,
    /// Each row's written width.
    used: Vec<u16>,
}

impl Reflow {
    fn new(width: u16, height: u16) -> Self {
        Self {
            screen: TestBackend::new(width, height),
            used: vec![0; usize::from(height)],
        }
    }

    /// The screen `width` columns wide, its rows rewrapped.
    fn narrow(&mut self, width: u16) {
        let old = self.screen.buffer().clone();
        let height = old.area.height;
        let Ok(cursor) = self.screen.get_cursor_position();
        let mut rows: Vec<Vec<ratatui_core::buffer::Cell>> = Vec::new();
        let mut at = (0, 0);
        for y in 0..height {
            let cells: Vec<_> = (0..self.used[usize::from(y)])
                .map(|x| old[(x, y)].clone())
                .collect();
            let first = rows.len();
            if cells.is_empty() {
                rows.push(Vec::new());
            }
            rows.extend(cells.chunks(usize::from(width)).map(<[_]>::to_vec));
            if y == cursor.y {
                let k = usize::from(cursor.x / width).min(rows.len() - first - 1);
                let x = cursor.x - u16::try_from(k).unwrap() * width;
                at = (x, first + k);
            }
        }
        let gone = rows.len().saturating_sub(usize::from(height));
        let mut screen = TestBackend::new(width, height);
        for (y, row) in (0..).zip(&rows[gone..]) {
            let cells = (0..).zip(row).map(|(x, cell)| (x, y, cell));
            let Ok(()) = Backend::draw(&mut screen, cells);
        }
        let row = u16::try_from(at.1 - gone).unwrap();
        let Ok(()) = screen.set_cursor_position(Position::new(at.0, row));
        self.screen = screen;
        self.used = rows[gone..]
            .iter()
            .map(|r| u16::try_from(r.len()).unwrap())
            .chain(std::iter::repeat(0))
            .take(usize::from(height))
            .collect();
    }
}

impl Screen for Reflow {
    fn size(&mut self) -> io::Result<Size> {
        Screen::size(&mut self.screen)
    }

    fn cursor(&mut self) -> io::Result<Position> {
        Screen::cursor(&mut self.screen)
    }

    fn draw<'a>(
        &mut self,
        cells: impl Iterator<Item = (u16, u16, &'a ratatui_core::buffer::Cell)>,
    ) -> io::Result<()> {
        let cells: Vec<_> = cells.collect();
        for &(x, y, cell) in &cells {
            let wide = u16::try_from(cell.symbol().width()).unwrap().max(1);
            let used = &mut self.used[usize::from(y)];
            *used = (*used).max(x + wide);
        }
        Screen::draw(&mut self.screen, cells.into_iter())
    }

    fn scroll_up(&mut self, bottom: u16, n: u16) -> io::Result<()> {
        if bottom >= 2 {
            let (bottom, n) = (usize::from(bottom), usize::from(n).min(usize::from(bottom)));
            self.used.copy_within(n..bottom, 0);
            self.used[bottom - n..bottom].fill(0);
        }
        Screen::scroll_up(&mut self.screen, bottom, n)
    }

    fn clear_from(&mut self, row: u16) -> io::Result<()> {
        self.used[usize::from(row)..].fill(0);
        Screen::clear_from(&mut self.screen, row)
    }

    fn clear_row(&mut self, at: Position) -> io::Result<()> {
        let used = &mut self.used[usize::from(at.y)];
        *used = (*used).min(at.x);
        Screen::clear_row(&mut self.screen, at)
    }

    /// Erased cells are no text: the row's written width stays.
    fn fill(&mut self, at: Position, cells: u16, bg: crate::markdown::Color) -> io::Result<()> {
        Screen::fill(&mut self.screen, at, cells, bg)
    }

    fn caret(&mut self, at: Position, shown: bool) -> io::Result<()> {
        Screen::caret(&mut self.screen, at, shown)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn sync(&mut self, _on: bool) -> io::Result<()> {
        Ok(())
    }
}

/// A pane of `names`, the caret after the last one, as the composer's.
fn typing(inline: &mut Inline<impl Screen>, names: &[&str]) {
    let height = u16::try_from(names.len()).unwrap();
    inline
        .draw(height, |buf| {
            let area = buf.area;
            for (y, name) in (area.y..).zip(names) {
                buf.set_string(0, y, name, ratatui_core::style::Style::default());
            }
            let last = names.last().map_or(0, |n| n.width());
            Some(Position::new(
                u16::try_from(last).unwrap(),
                area.bottom() - 1,
            ))
        })
        .unwrap();
}

/// A screen narrowed under a pane row wider than it: a terminal that
/// rewraps its rows (tmux) gives that row two, and the pane is drawn again
/// from the first of them, no half of it left above the pane.
#[test]
fn a_narrower_screen_leaves_no_half_of_a_wide_pane_row_behind() {
    let mut inline = Inline::new(Reflow::new(20, 8)).unwrap();
    typing(&mut inline, &["0123456789abcdefgh", "> x"]);
    inline.insert(&lines(&["a", "b", "c"])).unwrap();
    typing(&mut inline, &["0123456789abcdefgh", "> x"]);
    inline.screen_mut().narrow(10);
    typing(&mut inline, &["0123456789abcdefgh", "> x"]);
    let screen = rows(inline.screen().screen.buffer());
    assert_eq!(
        screen[..5],
        ["b", "c", "0123456789", "> x", ""],
        "{screen:?}"
    );
}

/// A pane row that grew shorter is as short at the terminal: the rest of
/// it is erased, not written over with spaces a terminal that rewraps its
/// rows would count, so a narrower screen leaves no blank half behind.
#[test]
fn a_shorter_pane_row_leaves_no_blank_half_behind_on_a_narrower_screen() {
    let mut inline = Inline::new(Reflow::new(20, 8)).unwrap();
    typing(&mut inline, &["0123456789abcdefgh", "> x"]);
    inline.insert(&lines(&["a", "b", "c"])).unwrap();
    typing(&mut inline, &["0123456789abcdefgh", "> x"]);
    typing(&mut inline, &["st", "> x"]);
    inline.screen_mut().narrow(10);
    typing(&mut inline, &["st", "> x"]);
    let screen = rows(inline.screen().screen.buffer());
    assert_eq!(screen[..6], ["a", "b", "c", "st", "> x", ""], "{screen:?}");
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
    assert_eq!(inline.width().unwrap(), 10);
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
