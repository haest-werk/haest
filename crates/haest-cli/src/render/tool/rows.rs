//! Text from a tool as rows a block shows: inert, tabs as spaces, each
//! line one row, cut to the width ([`fit`]); a failed call's message folded
//! into it instead ([`folded`]), so its reason shows.

use unicode_width::UnicodeWidthChar;

use crate::{
    markdown::{Span, Style, WORDS, tabs, wrap},
    render::inert,
};

/// `text`'s lines as rows: inert, each tab as the spaces to its stop. A
/// newline at the end ends the last line; it starts no empty one.
pub(super) fn lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.split('\n').map(line).collect()
}

/// One line of `text` (no line break in it) as a row's text: inert, each
/// tab as the spaces to its stop.
pub(super) fn line(text: &str) -> String {
    tabs(&inert(text), 0)
}

/// `text`'s lines in `style`, each folded at spaces into rows of at most
/// `width` columns, under its own indent: an error says why at its end.
pub(super) fn folded(text: &str, style: Style, width: usize) -> Vec<Vec<Span>> {
    let mut rows = Vec::new();
    for line in lines(text) {
        let words = line.trim_start();
        let indent = (line.len() - words.len()).min(width / 2);
        let room = width - indent;
        if words.is_empty() {
            rows.push(Vec::new());
        }
        for row in wrap(&[Span::styled(words, style)], room, WORDS) {
            let row = format!("{:indent$}{}", "", row.text());
            rows.push(vec![Span::styled(row, style)]);
        }
    }
    rows
}

/// `spans` in at most `width` columns: past it, cut, the last column
/// showing `…`.
pub(super) fn fit(spans: Vec<Span>, width: usize) -> Vec<Span> {
    let total: usize = spans.iter().map(Span::width).sum();
    if total <= width {
        return spans;
    }
    let mut room = width.saturating_sub(1);
    let mut out = Vec::new();
    for span in spans {
        let mut kept = String::new();
        for c in span.text.chars() {
            let wide = c.width().unwrap_or(0);
            if wide > room {
                room = 0;
                break;
            }
            room -= wide;
            kept.push(c);
        }
        let done = room == 0 || kept.len() < span.text.len();
        if !kept.is_empty() {
            out.push(Span::styled(kept, span.style));
        }
        if done {
            break;
        }
    }
    let style = out.last().map_or_else(Style::default, |s| s.style);
    out.push(Span::styled("…", style));
    out
}

/// `spans` with spaces after them in `style` up to `width` columns: a
/// diff row's background reaches across the block.
pub(super) fn pad(mut spans: Vec<Span>, width: usize, style: Style) -> Vec<Span> {
    let used: usize = spans.iter().map(Span::width).sum();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), style));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{Color, Line};

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// A row too wide is cut to the width, its last column `…`, each
    /// span keeping its style; one that fits is as it was.
    #[test]
    fn a_row_too_wide_is_cut_with_an_ellipsis_and_keeps_its_styles() {
        let red = Style::fg(Color::Red);
        let spans = vec![Span::plain("abc "), Span::styled("defghij", red)];
        let cut = fit(spans.clone(), 8);
        assert_eq!(text(&cut), "abc def…");
        assert_eq!(Line::from(cut.clone()).width(), 8);
        assert_eq!(cut[1].style, red);
        assert_eq!(fit(spans.clone(), 11), spans);
        // A wide character that does not fit is not split.
        assert_eq!(text(&fit(vec![Span::plain("ab日本")], 4)), "ab…");
    }

    /// Output that could act on the terminal is shown inert, a tab is
    /// spaces, and the newline that ends the text starts no row.
    #[test]
    fn a_message_folds_at_spaces_under_its_indent() {
        let rows = folded("  File x.py, line 3\nbad", Style::default(), 10);
        let rows: Vec<String> = rows.iter().map(|r| text(r)).collect();
        assert_eq!(rows, ["  File", "  x.py,", "  line 3", "bad"]);
    }

    #[test]
    fn output_lines_are_inert_with_tabs_as_spaces() {
        assert_eq!(lines("a\tb\n\x1b[31mred\n"), ["a   b", "\\u{1b}[31mred"]);
        assert!(lines("").is_empty());
        assert_eq!(lines("\n"), [""]);
    }
}
