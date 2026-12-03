//! A line cut into rows of a width: after the last space that fits, or
//! inside a word longer than a row. The scrollback keeps the rows as they
//! were cut: a resize does not join them again (PLAN D24).

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

/// A tab reaches the next multiple of this many columns, as a terminal's
/// tab stops do; it is drawn as spaces, since a tab in a cell would move
/// the terminal's cursor.
const TAB_STOP: usize = 8;

/// `line` in rows at most `width` columns wide, each span keeping its
/// style. An empty line is one empty row.
pub(super) fn wrap(line: &Line<'_>, width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width.max(1));
    let mut rows: Vec<Vec<(char, Style)>> = Vec::new();
    let mut row: Vec<(char, Style)> = Vec::new();
    let mut used = 0;
    // Where the row may be cut: right after its last space.
    let mut cut: Option<usize> = None;
    // The row goes on a line that was cut (not one a newline started).
    let mut goes_on = false;
    for (c, style) in cells(line) {
        if c == '\n' {
            rows.push(std::mem::take(&mut row));
            (used, cut, goes_on) = (0, None, false);
            continue;
        }
        let w = c.width().unwrap_or(0);
        if used + w > width && !row.is_empty() {
            let rest = match cut {
                Some(at) if at < row.len() => row.split_off(at),
                _ => Vec::new(),
            };
            while row.last().is_some_and(|(c, _)| *c == ' ') {
                row.pop();
            }
            rows.push(std::mem::replace(&mut row, rest));
            used = row.iter().map(|(c, _)| c.width().unwrap_or(0)).sum();
            (cut, goes_on) = (None, true);
        }
        if c == ' ' && row.is_empty() && goes_on {
            // A row it was cut into starts at its first word.
            continue;
        }
        row.push((c, style));
        used += w;
        if c == ' ' {
            cut = Some(row.len());
        }
    }
    rows.push(row);
    rows.into_iter().map(spans).collect()
}

/// `line`'s characters, each in its style, a tab as the spaces to its stop.
fn cells(line: &Line<'_>) -> Vec<(char, Style)> {
    let mut out = Vec::new();
    let mut column = 0;
    for span in &line.spans {
        let style = line.style.patch(span.style);
        for c in span.content.chars() {
            match c {
                '\t' => {
                    let to = (column / TAB_STOP + 1) * TAB_STOP;
                    out.extend(std::iter::repeat_n((' ', style), to - column));
                    column = to;
                }
                '\n' => {
                    out.push((c, style));
                    column = 0;
                }
                c => {
                    out.push((c, style));
                    column += c.width().unwrap_or(0);
                }
            }
        }
    }
    out
}

/// One row's characters as spans, a span per run of one style.
fn spans(row: Vec<(char, Style)>) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (c, style) in row {
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(c),
            _ => spans.push(Span::styled(c.to_string(), style)),
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use ratatui::style::Stylize;

    use super::*;

    fn texts(rows: &[Line<'_>]) -> Vec<String> {
        rows.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_line_breaks_after_the_last_space_that_fits_and_never_loses_a_character() {
        let line = Line::from("the quick brown fox jumps");
        let rows = wrap(&line, 10);
        assert_eq!(texts(&rows), ["the quick", "brown fox", "jumps"]);
        let long = Line::from("abcdefghijklmnop qr");
        assert_eq!(texts(&wrap(&long, 6)), ["abcdef", "ghijkl", "mnop", "qr"]);
        for rows in [wrap(&line, 10), wrap(&long, 6)] {
            assert!(rows.iter().all(|r| r.width() <= 10));
        }
    }

    #[test]
    fn each_piece_keeps_its_style_across_a_break() {
        let line = Line::from(vec!["plain ".into(), "red words here".red()]);
        let rows = wrap(&line, 10);
        let red: Vec<&str> = rows
            .iter()
            .flat_map(|r| r.spans.iter())
            .filter(|s| s.style.fg.is_some())
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(red.concat().replace(' ', ""), "redwordshere");
    }

    #[test]
    fn a_tab_is_spaces_and_an_empty_line_one_row() {
        let rows = wrap(&Line::from("a\tb"), 80);
        assert_eq!(texts(&rows), [format!("a{}b", " ".repeat(7))]);
        assert_eq!(wrap(&Line::from(""), 80).len(), 1);
    }
}
