//! Where two screens differ, said so a human reads it: the first row that
//! differs with a marker under its differing cells, what about their look
//! differs, where each cursor is, and both screens.

use vt100::Color;

use super::{Look, Row, Screen};

/// The two ways' screens are the same, cell by cell and cursor; else a
/// panic that says where they differ ([`difference`]).
pub(crate) fn assert_same(one_process: &Screen, attached: &Screen) {
    assert!(
        one_process == attached,
        "{}",
        difference(one_process, attached)
    );
}

/// Where `one` (one process's screen) and `two` (the attached one) differ.
pub(crate) fn difference(one: &Screen, two: &Screen) -> String {
    let differs = |i: usize| one.rows.get(i) != two.rows.get(i);
    let mut out = Vec::new();
    let rows = one.rows.len().max(two.rows.len());
    if let Some(i) = (0..rows).find(|&i| differs(i)) {
        let none = Row::default();
        let a = one.rows.get(i).unwrap_or(&none);
        let b = two.rows.get(i).unwrap_or(&none);
        out.push(format!("the screens differ from row {}:", i + 1));
        out.push(format!("  one process │{}", a.text()));
        out.push(format!("              │{}", marker(a, b)));
        out.push(format!("  attached    │{}", b.text()));
        // Only where the two say the same: on rows that say otherwise, a
        // cell that happens to match says nothing.
        if a.text() == b.text() {
            out.extend(looks(a, b).into_iter().take(5).map(|l| format!("  {l}")));
        }
    }
    if one.cursor != two.cursor {
        let at = |cursor: Option<(usize, u16)>| match cursor {
            Some((row, col)) => format!("at row {}, column {}", row + 1, col + 1),
            None => "hidden (or above what is compared)".to_owned(),
        };
        out.push(format!(
            "the cursor: one process {}; attached {}",
            at(one.cursor),
            at(two.cursor)
        ));
    }
    for (name, screen) in [("one process", one), ("attached", two)] {
        out.push(format!("===== {name} ====="));
        for (i, row) in screen.rows.iter().enumerate() {
            let mark = if differs(i) { '>' } else { ' ' };
            out.push(format!("{mark}{:>3} │{}", i + 1, row.text()));
        }
    }
    out.push("=====".to_owned());
    out.join("\n")
}

/// `^` under each of `a`'s cells that is not `b`'s (or the other way
/// round past `a`'s end), as wide as the cell.
fn marker(a: &Row, b: &Row) -> String {
    let mut marks = String::new();
    for i in 0..a.0.len().max(b.0.len()) {
        let (x, y) = (a.0.get(i), b.0.get(i));
        let wide = x.or(y).is_some_and(|cell| cell.wide);
        let mark = if x == y { ' ' } else { '^' };
        marks.extend(std::iter::repeat_n(mark, if wide { 2 } else { 1 }));
    }
    marks.trim_end().to_owned()
}

/// Each run of cells that say the same in `a` and `b` but look otherwise:
/// its columns, its text, and each one's look.
fn looks(a: &Row, b: &Row) -> Vec<String> {
    let mut runs: Vec<(usize, usize, String, Look, Look)> = Vec::new();
    let mut col = 1;
    for (x, y) in a.0.iter().zip(&b.0) {
        let width = if x.wide { 2 } else { 1 };
        if x.text == y.text && x.look != y.look {
            match runs.last_mut() {
                Some((_, end, text, one, two))
                    if *end + 1 == col && (*one, *two) == (x.look, y.look) =>
                {
                    *end = col + width - 1;
                    text.push_str(&x.text);
                }
                _ => runs.push((col, col + width - 1, x.text.clone(), x.look, y.look)),
            }
        }
        col += width;
    }
    runs.into_iter()
        .map(|(from, to, text, one, two)| {
            format!(
                "columns {from}-{to} ({text:?}): one process {}; attached {}",
                described(one),
                described(two)
            )
        })
        .collect()
}

/// `look` in words: its colors and modes, or `plain`.
fn described(look: Look) -> String {
    let color = |c: Color| match c {
        Color::Default => None,
        Color::Idx(n) => Some(n.to_string()),
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
    };
    let mut parts = Vec::new();
    parts.extend(color(look.fg).map(|c| format!("fg {c}")));
    parts.extend(color(look.bg).map(|c| format!("bg {c}")));
    let modes = [
        (look.bold, "bold"),
        (look.dim, "dim"),
        (look.italic, "italic"),
        (look.underline, "underline"),
        (look.inverse, "inverse"),
    ];
    parts.extend(
        modes
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, m)| (*m).to_owned()),
    );
    if parts.is_empty() {
        "plain".to_owned()
    } else {
        parts.join(", ")
    }
}
