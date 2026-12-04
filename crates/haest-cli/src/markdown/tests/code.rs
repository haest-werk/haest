//! What a code block promises: copied out of the terminal it is its code,
//! in its language's colours on a tint of its own, and one the answer cut
//! off says so.

use super::{WIDTHS, doc, whole};
use crate::markdown::{Color, Fill, Line, Span, erase, fill};

/// A code block's rows, its blank ones too, are on the palette's code tint
/// to the block's edge, in a list item from where its text starts; the
/// rows around it are on none. (The palette tests draw in: `ansi` on a dark
/// terminal, which has one.)
#[test]
fn a_code_blocks_rows_are_on_the_code_tint() {
    let tint = crate::palette::current().code.expect("a code tint");
    for (md, set_in) in [
        (
            "Intro.\n\n```python\ndef f():\n\n    pass\n```\n\nAfter.\n",
            0,
        ),
        ("- one\n\n  ```\n  a\n\n  b\n  ```\n", 2),
    ] {
        let rows = whole(md, 80);
        let code: Vec<&Line> = rows.iter().filter(|l| l.fill.is_some()).collect();
        assert_eq!(code.len(), 3, "{md:?}: {rows:#?}");
        for row in code {
            assert_eq!(
                row.fill,
                Some(Fill {
                    bg: tint,
                    from: set_in
                }),
                "{row:?}"
            );
            let text = &row.spans[row.spans.len().min(usize::from(set_in > 0))..];
            assert!(text.iter().all(|s| s.style.bg == Some(tint)), "{row:?}");
        }
    }
}

/// With no code tint (the terminal's own colors on a terminal that said
/// neither light nor dark) a code block's row sets no background and no
/// fill: its syntax colors only, as the line mode writes it with nothing
/// after its text.
#[test]
fn with_no_tint_a_code_row_has_no_background_and_no_fill() {
    let spans = vec![
        Span::styled("let", crate::markdown::Style::fg(Color::Magenta)),
        Span::plain(""),
        Span::plain(" x = 1;"),
    ];
    let row = crate::markdown::fence::on_tint(spans.clone(), None);
    assert_eq!(row.fill, None, "{row:?}");
    assert!(row.spans.iter().all(|s| s.style.bg.is_none()), "{row:?}");
    assert_eq!(row.text(), "let x = 1;");
    assert_eq!(fill(&row, 80), "");
    let bg = Color::Rgb(1, 2, 3);
    let tinted = crate::markdown::fence::on_tint(spans, Some(bg));
    assert_eq!(tinted.fill, Some(Fill { bg, from: 0 }));
    assert!(tinted.spans.iter().all(|s| s.style.bg == Some(bg)));
}

/// The tint past a row's text is erased in its background (`ECH`) to the
/// block's edge, never written as spaces: a copy of the row is its text.
/// A blank row moves on first to where its block's rows start; a row
/// whose text reaches the edge, or a row of no block, adds nothing.
#[test]
fn a_rows_tint_is_erased_never_written() {
    let bg = Color::Rgb(1, 2, 3);
    let row = |text: &str, from| Line {
        spans: [Span::plain(text)]
            .into_iter()
            .filter(|s| !s.text.is_empty())
            .collect(),
        fill: Some(Fill { bg, from }),
    };
    assert_eq!(fill(&row("ab", 0), 10), "\x1b[48;2;1;2;3m\x1b[8X\x1b[0m");
    assert_eq!(
        fill(&row("", 2), 10),
        "\x1b[2C\x1b[48;2;1;2;3m\x1b[8X\x1b[0m"
    );
    assert_eq!(fill(&row("abcdefghij", 0), 10), "");
    assert_eq!(fill(&Line::from(vec![Span::plain("ab")]), 10), "");
    // `ECH 0` erases a cell: no cells is no escape at all.
    assert_eq!(erase(bg, 0), "");
}

/// A fence the answer cut off says so, in a quote and in a list item as at
/// the top: it draws the lines it draws closed, then one row more.
#[test]
fn a_fence_the_answer_cut_off_says_so_wherever_it_is() {
    for (open, close) in [
        ("```\ncode\n", "```\n"),
        ("> ```\n> code\n", "> ```\n"),
        ("- ```\n  code\n", "  ```\n"),
    ] {
        let opened = whole(open, 80);
        let closed = whole(&format!("{open}{close}"), 80);
        assert!(
            opened.len() == closed.len() + 1 && opened.starts_with(&closed),
            "{open:?}: {opened:#?} then {closed:#?}"
        );
    }
}

/// Copying a code block out of the terminal gives its code: each of its
/// rows is a line of it, with nothing before it (no gutter, no label, no
/// corner), and one blank row sets it off on either side, as every other
/// block is.
#[test]
fn a_code_block_copies_out_as_its_code() {
    let code = ["def greet(name):", "    return f\"Hello, {name}!\""];
    for language in ["python", "", "no-such-language"] {
        let md = format!(
            "Intro.\n\n```{language}\n{}\n```\n\nAfter.\n",
            code.join("\n")
        );
        for width in WIDTHS {
            let rows: Vec<String> = whole(&md, width).iter().map(Line::text).collect();
            let expected = [&["Intro.", ""][..], &code, &["", "After."]].concat();
            assert_eq!(rows, expected, "{language:?} at {width}");
        }
    }
}

/// Every block is set off from the next by one blank row, never two: a code
/// block with no lines draws nothing, in a list item too.
#[test]
fn no_two_blank_rows_follow_each_other() {
    for md in [
        doc(),
        "Intro.\n\n```\n```\n\nAfter.\n".into(),
        "- one\n\n  ```\n  ```\n\n  two\n".into(),
        "> one\n>\n> ```\n> ```\n>\n> two\n".into(),
    ] {
        for width in WIDTHS {
            let rows: Vec<String> = whole(&md, width).iter().map(Line::text).collect();
            let blank = |row: &String| row.trim_start_matches(['│', ' ']).is_empty();
            assert!(
                !rows.windows(2).any(|two| two.iter().all(blank)),
                "at {width}: {rows:#?}"
            );
        }
    }
}

/// A fence in a language haest knows is drawn in colour, each line's text
/// as a fence with no language draws it; one it does not know, in none.
#[test]
fn a_fence_is_coloured_by_its_language_and_keeps_its_text() {
    let code = "def greet(name):\n\treturn f\"Hello, {name}!\"  # \x1b[2J\n";
    let body = |lines: &[Line]| lines.iter().map(Line::text).collect::<Vec<_>>();
    let coloured = |lines: &[Line]| {
        lines
            .iter()
            .flat_map(|l| &l.spans)
            .any(|s| s.style.fg.is_some())
    };
    let bare = whole(&format!("```\n{code}```\n"), 80);
    let python = whole(&format!("```python\n{code}```\n"), 80);
    let unknown = whole(&format!("```no-such-language\n{code}```\n"), 80);
    assert_eq!(body(&python), body(&bare));
    assert_eq!(body(&unknown), body(&bare));
    assert!(coloured(&python), "{python:#?}");
    assert!(!coloured(&unknown), "{unknown:#?}");
}
