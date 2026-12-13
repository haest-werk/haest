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

/// T165: a command that says what it does is headed by that, and shows
/// under it, dimmed, where the output's rows start.
#[test]
fn a_described_command_heads_its_block_and_shows_dimmed_under_it() {
    let bash = call(
        "Bash",
        json!({"command": "cargo test --workspace", "description": "Run the workspace tests"}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    let rows = texts(&b.rows);
    assert!(rows[1].contains("Run the workspace tests"), "{rows:?}");
    assert!(!rows[1].contains("cargo test"), "{rows:?}");
    assert_eq!(rows[2].trim(), "cargo test --workspace");
    assert_eq!(
        rows[2].chars().position(|c| c == 'c'),
        rows[3].chars().position(|c| c == 'o'),
        "aligned with the output: {rows:?}"
    );
    let command = spans_with(&b.rows, "cargo test");
    assert!(command.iter().all(|s| s.style == DIM), "{command:?}");
    assert!(b.whole.is_none());
}

/// T165: a command of many lines shows its first, how many more, and the
/// whole of it in what /expand shows.
#[test]
fn a_described_command_of_many_lines_shows_its_first_and_keeps_the_whole() {
    let bash = call(
        "Bash",
        json!({"command": "cd x\ncargo build\ncargo test", "description": "Build and test"}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    let rows = texts(&b.rows);
    assert!(
        rows[2].contains("cd x") && rows[2].contains('2'),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|r| r.contains("cargo build")), "{rows:?}");
    let whole = texts(&b.whole.unwrap());
    let command: Vec<&str> = whole[2..5].iter().map(|r| r.trim()).collect();
    assert_eq!(command, ["cd x", "cargo build", "cargo test"]);
    assert!(whole[5].contains("ok"), "{whole:?}");
}

/// A command with no description, or a blank one, is headed by the
/// command as before, with no row of its own.
#[test]
fn an_undescribed_command_heads_its_block_alone() {
    for input in [
        json!({"command": "cargo test"}),
        json!({"command": "cargo test", "description": "  "}),
    ] {
        let b = block(&call("Bash", input), &shell("ok\n", 0), 3, look());
        let rows = texts(&b.rows);
        assert!(rows[1].contains("cargo test"), "{rows:?}");
        assert!(rows[2].contains('⎿'), "{rows:?}");
    }
}

/// A first line too wide is cut, and how many more lines there are and
/// what shows them still show after it.
#[test]
fn a_long_first_line_is_cut_and_still_says_how_many_more() {
    let long = "x".repeat(200);
    let bash = call(
        "Bash",
        json!({"command": format!("{long}\nmore"), "description": "Go"}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    let row = b.rows[2].text();
    assert!(row.contains("/expand"), "{row:?}");
    assert!(row.contains('1'), "{row:?}");
    assert!(
        UnicodeWidthStr::width(row.as_str()) < look().width,
        "{row:?}"
    );
}

/// What the model wrote cannot act on the terminal from the header or
/// from the command's row.
#[test]
fn a_described_commands_text_cannot_act_on_the_terminal() {
    let bash = call(
        "Bash",
        json!({"command": "echo \x1b[31mred\nls", "description": "Say \x1b[2Jit"}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    for rows in [&b.rows, b.whole.as_ref().unwrap()] {
        for row in rows {
            assert!(!row.text().contains('\x1b'), "{row:?}");
        }
    }
}

/// When the output and the command are both cut, the whole holds each of
/// them once, the command first.
#[test]
fn a_cut_output_under_a_cut_command_shows_both_whole() {
    let seq: String = (1..=40).map(|n| format!("{n}\n")).collect();
    let bash = call(
        "Bash",
        json!({"command": "seq 1 40\necho end", "description": "Count"}),
    );
    let b = block(&bash, &shell(&seq, 0), 3, look());
    let whole = texts(&b.whole.unwrap());
    let at = |t: &str| {
        whole
            .iter()
            .filter(|r| r.trim().trim_start_matches('⎿').trim() == t)
            .count()
    };
    assert_eq!(
        (at("seq 1 40"), at("echo end"), at("40")),
        (1, 1, 1),
        "{whole:?}"
    );
    let first_output = whole.iter().position(|r| r.contains('⎿')).unwrap();
    assert_eq!(first_output, 4, "{whole:?}");
}

/// Blank lines at either end of a command are left out: they say nothing
/// and would count as more lines.
#[test]
fn blank_lines_around_a_command_are_left_out() {
    let bash = call(
        "Bash",
        json!({"command": "\n  \ncargo test\n\n", "description": "Test"}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    let rows = texts(&b.rows);
    assert_eq!(rows[2].trim(), "cargo test", "{rows:?}");
    assert!(b.whole.is_none(), "{rows:?}");
}

/// A command of one line that its description repeats shows once, in the
/// header.
#[test]
fn a_command_its_description_repeats_shows_once() {
    let bash = call(
        "Bash",
        json!({"command": "cargo test", "description": "cargo test "}),
    );
    let b = block(&bash, &shell("ok\n", 0), 3, look());
    let rows = texts(&b.rows);
    assert_eq!(
        rows.iter().filter(|r| r.contains("cargo test")).count(),
        1,
        "{rows:?}"
    );
    assert!(rows[2].contains('⎿'), "{rows:?}");
}
