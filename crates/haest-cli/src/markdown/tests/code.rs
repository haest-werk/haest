//! What a code block promises: copied out of the terminal it is its code,
//! in its language's colours, and one the answer cut off says so.

use super::{WIDTHS, doc, whole};
use crate::markdown::Line;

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
