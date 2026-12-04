//! A GFM table drawn in box-drawing borders, every line as wide as the
//! next: each column as wide as its widest cell, or, when that is wider
//! than the room, the widest columns narrowed until it fits and their cells
//! wrapped at their spaces (never cut off). A column is never narrower than
//! its longest word; when the table does not fit even so, each row is drawn
//! as `header: value` lines.

use pulldown_cmark::Alignment;
use unicode_width::UnicodeWidthChar;

use super::{
    line::{self, DIM, Line, Modifier, Span, Style},
    wrap::{WORDS, wrap},
};

const BOLD: Style = Style::of(Modifier::BOLD);

/// A table, read cell by cell.
pub(super) struct Table {
    aligns: Vec<Alignment>,
    head: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    /// Prose the parser read as a row: a line after the table with no `|`
    /// (GFM takes every line up to a blank one). Drawn after the table.
    after: Vec<Vec<Span>>,
    /// The part the next cell goes in.
    part: Part,
}

#[derive(Clone, Copy)]
enum Part {
    Head,
    Row,
    After,
}

impl Table {
    pub(super) fn new(aligns: Vec<Alignment>) -> Self {
        Self {
            aligns,
            head: Vec::new(),
            rows: Vec::new(),
            after: Vec::new(),
            part: Part::Head,
        }
    }

    /// The next cells are a body row's; `prose`: a row that is prose.
    pub(super) fn row(&mut self, prose: bool) {
        self.part = if prose { Part::After } else { Part::Row };
        if !prose {
            self.rows.push(Vec::new());
        }
    }

    pub(super) fn cell(&mut self, cell: Vec<Span>) {
        match (self.part, self.rows.last_mut()) {
            (Part::Head, _) => self.head.push(cell),
            (Part::Row, Some(row)) => row.push(cell),
            (Part::After, _) if !cell.is_empty() => self.after.push(cell),
            _ => {}
        }
    }

    /// Its lines in `width` columns.
    pub(super) fn draw(&self, width: usize) -> Vec<Line> {
        let mut lines = match self.columns(width) {
            Some(widths) => self.grid(&widths),
            None => self.records(width),
        };
        for (i, prose) in self.after.iter().enumerate() {
            if i == 0 {
                lines.push(Line::default());
            }
            lines.extend(wrap(prose, width, WORDS));
        }
        lines
    }

    /// Each column's width, fitted to `width` with the borders; None when
    /// not even each column's longest word fits.
    fn columns(&self, width: usize) -> Option<Vec<usize>> {
        let n = self.aligns.len();
        let room = width.checked_sub(3 * n + 1)?;
        let widest = |i: usize, measure: fn(&[Span]) -> usize| {
            let cells = std::iter::once(&self.head).chain(&self.rows);
            let widths = cells.filter_map(|row| row.get(i)).map(|c| measure(c));
            widths.max().unwrap_or(0).max(1)
        };
        let natural: Vec<usize> = (0..n).map(|i| widest(i, line::width)).collect();
        let floor: Vec<usize> = (0..n).map(|i| widest(i, longest_word)).collect();
        (n > 0 && floor.iter().sum::<usize>() <= room).then(|| fit(&natural, &floor, room))
    }

    fn grid(&self, widths: &[usize]) -> Vec<Line> {
        let rule = |left: &str, mid: &str, right: &str| {
            let bars: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
            let text = format!("{left}{}{right}", bars.join(mid));
            Line::from(vec![Span::styled(text, DIM)])
        };
        let mut lines = vec![rule("┌", "┬", "┐")];
        lines.extend(self.row_lines(&self.head, widths, BOLD));
        if !self.rows.is_empty() {
            lines.push(rule("├", "┼", "┤"));
        }
        for row in &self.rows {
            lines.extend(self.row_lines(row, widths, Style::default()));
        }
        lines.push(rule("└", "┴", "┘"));
        lines
    }

    /// One row: each cell wrapped to its column, as many lines as its
    /// tallest cell, each cell padded to its column as its column aligns.
    fn row_lines(&self, cells: &[Vec<Span>], widths: &[usize], style: Style) -> Vec<Line> {
        let wrapped: Vec<Vec<Line>> = widths
            .iter()
            .enumerate()
            .map(|(i, &w)| {
                let cell = cells.get(i).map_or(&[][..], Vec::as_slice);
                wrap(&restyled(cell, style), w, WORDS)
            })
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(0).max(1);
        (0..height)
            .map(|r| {
                let mut spans = vec![Span::styled("│", DIM)];
                for (i, &w) in widths.iter().enumerate() {
                    let cell = wrapped[i].get(r).map(|l| l.spans.clone());
                    let align = self.aligns.get(i).copied().unwrap_or(Alignment::None);
                    spans.extend(padded(cell.unwrap_or_default(), w, align));
                    spans.push(Span::styled("│", DIM));
                }
                Line::from(spans)
            })
            .collect()
    }

    /// Each body row as `header: value` lines, a blank line between rows;
    /// a table with no body row, its header cells on one line.
    fn records(&self, width: usize) -> Vec<Line> {
        if self.rows.is_empty() {
            let mut spans = Vec::new();
            for (i, cell) in self.head.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(" │ ", DIM));
                }
                spans.extend(restyled(cell, BOLD));
            }
            return wrap(&spans, width, WORDS);
        }
        let mut lines = Vec::new();
        for (r, row) in self.rows.iter().enumerate() {
            if r > 0 {
                lines.push(Line::default());
            }
            for (i, cell) in row.iter().enumerate() {
                let head = self.head.get(i).map_or(&[][..], Vec::as_slice);
                let mut spans = restyled(head, BOLD);
                spans.push(Span::styled(": ", BOLD));
                spans.extend(cell.iter().cloned());
                lines.extend(wrap(&spans, width, WORDS));
            }
        }
        lines
    }
}

/// `natural` widths fitted into `room` columns: as they are when they fit,
/// else the widest columns narrowed to one cap, the largest that fits,
/// never below their `floor`, and what is left over goes a column each to
/// the ones narrowed. The floors fit in `room`.
fn fit(natural: &[usize], floor: &[usize], room: usize) -> Vec<usize> {
    if natural.iter().sum::<usize>() <= room {
        return natural.to_vec();
    }
    let at = |cap: usize| -> Vec<usize> {
        let each = natural.iter().zip(floor);
        each.map(|(&n, &f)| n.min(cap.max(f))).collect()
    };
    let total = |cap: usize| at(cap).iter().sum::<usize>();
    let mut cap = 0;
    while cap < room && total(cap + 1) <= room {
        cap += 1;
    }
    let mut widths = at(cap);
    let mut spare = room.saturating_sub(total(cap));
    for (w, &n) in widths.iter_mut().zip(natural) {
        if *w < n && spare > 0 {
            *w += 1;
            spare -= 1;
        }
    }
    widths
}

/// The widest piece of `cell` that may not be broken: a run between spaces,
/// where a wide (CJK) character is a piece of its own.
fn longest_word(cell: &[Span]) -> usize {
    let (mut longest, mut run) = (0, 0);
    for c in cell.iter().flat_map(|s| s.text.chars()) {
        let w = c.width().unwrap_or(0);
        if c == ' ' || w > 1 {
            longest = longest.max(run).max(w);
            run = 0;
        } else {
            run += w;
        }
    }
    longest.max(run)
}

/// `cell` padded to `width` as `align` says, a space either side.
fn padded(cell: Vec<Span>, width: usize, align: Alignment) -> Vec<Span> {
    let spare = width.saturating_sub(line::width(&cell));
    let (left, right) = match align {
        Alignment::Right => (spare, 0),
        Alignment::Center => (spare / 2, spare - spare / 2),
        Alignment::Left | Alignment::None => (0, spare),
    };
    let mut spans = vec![Span::plain(" ".repeat(left + 1))];
    spans.extend(cell);
    spans.push(Span::plain(" ".repeat(right + 1)));
    spans
}

/// `cell` with `style` over each span's own.
fn restyled(cell: &[Span], style: Style) -> Vec<Span> {
    let over = |s: &Span| Span {
        style: s.style.patch(style),
        ..s.clone()
    };
    cell.iter().map(over).collect()
}
