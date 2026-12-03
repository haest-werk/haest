use unicode_width::UnicodeWidthStr;

use super::*;

fn rows(lines: &[Line<'_>]) -> Vec<String> {
    lines.iter().map(ToString::to_string).collect()
}

fn text(lines: &[Line<'_>]) -> String {
    rows(lines).join("\n")
}

/// Plain text: pieces become rows only once their line is whole, every
/// character kept; the line still being written is there to show.
#[test]
fn plain_text_goes_a_line_at_a_time() {
    let mut answer = Answer::new(false);
    assert!(answer.push("Hel", 80).is_empty());
    assert_eq!(rows(&answer.open(80).unwrap()), ["Hel"]);
    assert_eq!(rows(&answer.push("lo\nwor", 80)), ["Hello"]);
    assert_eq!(
        rows(&answer.push("ld\n\nnext\n", 80)),
        ["world", "", "next"]
    );
    assert!(answer.open(80).is_none());
    assert!(answer.finish(80).is_empty());
}

/// Markdown: a paragraph stays in the pane until the blank line after it
/// (a table could still start under it), then goes whole; what is held when
/// the answer ends goes then.
#[test]
fn markdown_goes_a_block_at_a_time() {
    let mut answer = Answer::new(true);
    assert!(answer.push("Some **bold** text\n", 80).is_empty());
    assert!(text(&answer.open(80).unwrap()).contains("Some bold text"));
    let first = answer.push("\n# Title\n", 80);
    assert!(text(&first).contains("Some bold text"), "{first:?}");
    assert!(!text(&first).contains("**"), "drawn, not as written");
    let rest = answer.push("last words", 80);
    assert!(!text(&rest).contains("last words"), "{rest:?}");
    let end = answer.finish(80);
    assert!(text(&end).contains("last words"), "{end:?}");
    assert!(answer.open(80).is_none());
}

/// A code block's lines and a list's items go into the scrollback as they
/// come, as the line mode writes them (PLAN D78): the pane holds the line
/// or the item still being written, never the block, however long it is.
#[test]
fn code_lines_and_list_items_go_out_as_they_come() {
    let mut answer = Answer::new(true);
    let first = text(&answer.push("```\n1\n2\n", 80));
    assert!(first.contains('1') && first.contains('2'), "{first:?}");
    let next = text(&answer.push("3\n", 80));
    assert!(next.contains('3') && !next.contains('1'), "{next:?}");
    answer.push("4", 80);
    let open = answer.open(80).unwrap_or_default();
    assert!(text(&open).contains('4'), "{open:?}");
    assert!(
        !text(&open).contains('3'),
        "the pane holds the line only: {open:?}"
    );

    let mut answer = Answer::new(true);
    let out = text(&answer.push("- one\n- two\n", 80));
    assert!(out.contains("one") && !out.contains("two"), "{out:?}");
    assert!(text(&answer.open(80).unwrap_or_default()).contains("two"));
}

/// A block goes at the width the terminal has when it is whole, whatever
/// width it showed at in the pane before.
#[test]
fn a_block_is_drawn_at_the_width_it_ends_at() {
    let mut answer = Answer::new(true);
    let words = "word ".repeat(30);
    answer.push(&format!("{words}\n"), 120);
    assert!(answer.open(120).is_some());
    let drawn = answer.push("\n", 30);
    assert!(drawn.len() > 1, "{drawn:?}");
    for row in rows(&drawn) {
        assert!(row.width() <= 30, "{row:?}");
    }
}

/// Nothing the model writes can act on the terminal, drawn either way.
#[test]
fn answer_text_is_inert() {
    for markdown in [false, true] {
        let mut answer = Answer::new(markdown);
        let drawn = answer.push("a\x1b[2Jb\n\n", 80);
        let shown = text(&drawn) + &text(&answer.finish(80));
        assert!(shown.contains('a') && shown.contains('b'), "{shown:?}");
        assert!(!shown.contains('\x1b'), "{markdown}: {shown:?}");
    }
}
