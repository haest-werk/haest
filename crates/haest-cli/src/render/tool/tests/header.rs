//! A block's header: how the call ended, which tool, what it did.

use unicode_width::UnicodeWidthStr;

use super::*;
use crate::render::tone::uncolored;

/// A block starts on a row of its own after a blank one, with a bullet
/// in the color of how the call ended, the tool's name in bold and the
/// input that says what it did.
#[test]
fn a_block_opens_with_a_header_colored_by_how_the_call_ended() {
    let bash = call("Bash", json!({"command": "python3 greet.py"}));
    let ok = block(&bash, &shell("hi\n", 0), 3, look());
    assert_eq!(ok.rows[0].text(), "");
    let header = &ok.rows[1];
    assert!(header.text().contains("Bash") && header.text().contains("python3 greet.py"));
    assert_eq!(header.spans[0].style.fg, Some(Color::Green));
    assert!(
        spans_with(&ok.rows, "Bash")[0]
            .style
            .add
            .contains(Modifier::BOLD)
    );
    let failed = block(&bash, &shell("boom\n", 1), 3, look());
    assert_eq!(failed.rows[1].spans[0].style.fg, Some(Color::Red));
}

/// Where no color shows (`NO_COLOR`), a failed call's header still differs
/// from a good one's: the bullet's shape says how the call ended, not its
/// color alone. Both take the same columns, so the grid holds.
#[test]
fn without_color_a_failed_header_differs_from_a_good_one() {
    let bash = call("Bash", json!({"command": "cargo test"}));
    let header = |exit| {
        let b = block(&bash, &shell("out\n", exit), 3, look());
        uncolored(b.rows[1].clone())
    };
    let (ok, failed) = (header(0), header(1));
    assert!(ok.spans.iter().all(|s| s.style.fg.is_none()), "{ok:?}");
    assert!(
        failed.spans.iter().all(|s| s.style.fg.is_none()),
        "{failed:?}"
    );
    assert_ne!(ok.text(), failed.text());
    let bullet = |line: &Line| line.spans[0].text.clone();
    assert_eq!(bullet(&ok).width(), bullet(&failed).width());
    assert_eq!(ok.width(), failed.width());
}

/// A subagent's tool call's result line starts as a block's header does:
/// the same mark for a call that worked, and for one that failed.
#[test]
fn a_subagents_result_line_is_marked_as_a_header_is() {
    let bash = call("Bash", json!({"command": "cargo test"}));
    for (exit, is_error) in [(0, false), (1, true)] {
        let header = block(&bash, &shell("out\n", exit), 3, look()).rows[1].text();
        let line = crate::render::result_line(&bash, is_error, 3);
        let mark = |row: &str| row.split_once(' ').map(|(m, _)| m.to_owned());
        assert_eq!(mark(&line), mark(&header), "{line:?} and {header:?}");
    }
}
