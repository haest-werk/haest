//! Tool calls' blocks.

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

use haest::ToolOutput;
use serde_json::json;

use super::*;
use crate::{markdown::Color, place::Place, render::tests::call};

/// What a command printed, as Bash answers it: `exit` its exit code.
pub(in crate::render) fn shell(stdout: &str, exit: i64) -> ToolOutput {
    let mut out = ToolOutput::text(stdout);
    out.is_error = exit != 0;
    out.with_result(json!({"kind": "shell", "stdout": stdout, "stderr": "", "exitCode": exit}))
}

/// `ansi` on a dark terminal that takes 24-bit color.
static DARK: LazyLock<Palette> = LazyLock::new(crate::palette::dark);

fn look() -> Look<'static> {
    Look {
        width: 60,
        palette: &DARK,
        expand: "/expand",
        place: None,
    }
}

fn texts(rows: &[Line]) -> Vec<String> {
    rows.iter().map(Line::text).collect()
}

/// The spans of `rows` that hold `text`.
fn spans_with<'a>(rows: &'a [Line], text: &str) -> Vec<&'a Span> {
    rows.iter()
        .flat_map(|r| &r.spans)
        .filter(|s| s.text.contains(text))
        .collect()
}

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

/// A long output shows its first rows and how many more there are; the
/// block keeps every row for /expand. One that fits shows whole.
#[test]
fn a_long_output_shows_its_first_rows_and_keeps_the_whole() {
    let seq: String = (1..=40).map(|n| format!("{n}\n")).collect();
    let b = block(
        &call("Bash", json!({"command": "seq 1 40"})),
        &shell(&seq, 0),
        3,
        look(),
    );
    let shown = texts(&b.rows);
    assert!(shown.len() <= 2 + body::OUTPUT_ROWS, "{shown:?}");
    assert!(shown.iter().any(|r| r.contains('1')));
    assert!(!shown.iter().any(|r| r.trim() == "40"), "{shown:?}");
    assert!(
        shown.last().unwrap().contains("36"),
        "how many more: {shown:?}"
    );
    let whole = texts(&b.whole.unwrap());
    let number = |r: &String| r.trim_start_matches([' ', '⎿']).parse::<u32>().ok();
    assert_eq!(
        whole.iter().filter_map(number).collect::<Vec<_>>(),
        (1..=40).collect::<Vec<_>>()
    );

    let short = block(
        &call("Bash", json!({"command": "echo"})),
        &shell("a\nb\n", 0),
        3,
        look(),
    );
    assert!(short.whole.is_none());
    assert_eq!(short.rows.len(), 4);
}

/// A row never runs past the width: a long line is cut, never wrapped.
#[test]
fn every_row_fits_the_width() {
    let long = format!("{}\n", "x".repeat(500));
    let cmd = "y".repeat(200);
    let b = block(
        &call("Bash", json!({"command": cmd})),
        &shell(&long, 0),
        3,
        look(),
    );
    assert_eq!(b.rows.len(), 3, "one row each: {:?}", texts(&b.rows));
    assert!(
        b.rows.iter().all(|r| r.width() < look().width),
        "{:?}",
        texts(&b.rows)
    );
}

/// What a command printed reaches the screen inert: an escape it wrote
/// shows as text and acts on nothing.
#[test]
fn a_tools_output_cannot_act_on_the_terminal() {
    let b = block(
        &call("Bash", json!({"command": "x"})),
        &shell("\x1b[2Jgone\n", 0),
        3,
        look(),
    );
    let all: String = b.rows.iter().map(Line::text).collect();
    assert!(!all.contains('\x1b') && all.contains("gone"), "{all:?}");
}

/// A failed command says its exit code and shows what it printed, in red.
#[test]
fn a_failed_command_says_its_exit_code_in_red() {
    let out = shell("Traceback\nNameError\n", 2);
    let b = block(
        &call("Bash", json!({"command": "python3 x.py"})),
        &out,
        3,
        look(),
    );
    let code = spans_with(&b.rows, "2");
    assert!(!code.is_empty(), "{:?}", texts(&b.rows));
    let error = spans_with(&b.rows, "NameError");
    assert_eq!(error[0].style.fg, Some(Color::Red));
}

/// Any failed call shows what it said in red; a slow one says how long
/// it took.
#[test]
fn a_failed_call_shows_its_error_and_a_slow_one_its_time() {
    let edit = call("Edit", json!({"file_path": "g.py"}));
    let b = block(
        &edit,
        &ToolOutput::error("old_string not found"),
        2500,
        look(),
    );
    let said = spans_with(&b.rows, "not found");
    assert_eq!(said[0].style.fg, Some(Color::Red));
    assert!(b.rows[1].text().contains("2.5"), "{:?}", b.rows[1].text());
}

fn edit_output() -> ToolOutput {
    let diff = "@@ -1,5 +1,5 @@\n def greet(name):\n-    return f\"Helo, {name}!\"\n+    return f\"Hello, {name}!\"\n \n \n if x:\n";
    ToolOutput::text("Edited /p/g.py (1 replacement)")
        .with_result(json!({"kind": "diff", "path": "/p/g.py", "diff": diff}))
}

/// An edit shows what it added and removed, then its lines numbered by
/// the file: the removed one on red, the added one on green, the word
/// that changed on a stronger one of each, the lines around it as they
/// are.
#[test]
fn an_edit_shows_a_numbered_diff_with_its_changed_words_marked() {
    let edit = call("Edit", json!({"file_path": "/p/g.py"}));
    let b = block(&edit, &edit_output(), 3, look());
    let rows = texts(&b.rows);
    let at = |text: &str| rows.iter().position(|r| r.contains(text)).unwrap();
    assert!(rows[2].contains('1'), "the counts: {rows:?}");
    let (old, new) = (at("Helo,"), at("Hello,"));
    assert!(
        rows[old].contains("2 -") && rows[new].contains("2 +"),
        "{rows:?}"
    );
    assert!(rows[at("def greet")].contains(" 1 "), "{rows:?}");
    assert!(rows[at("if x:")].contains(" 5 "), "{rows:?}");
    let p = look().palette;
    let word = |row: usize, text: &str| {
        b.rows[row]
            .spans
            .iter()
            .find(|s| s.text == text)
            .map(|s| s.style.bg)
    };
    assert_eq!(word(old, "Helo"), Some(Some(p.removed.word)));
    assert_eq!(word(new, "Hello"), Some(Some(p.added.word)));
    // Past the indent, all of it on a background.
    assert!(b.rows[old].spans[1..].iter().all(|s| s.style.bg.is_some()));
    assert!(
        b.rows[new]
            .spans
            .iter()
            .any(|s| s.style.bg == Some(p.added.row))
    );
    // The background reaches across the block.
    assert_eq!(b.rows[old].width(), b.rows[new].width());
    assert!(b.whole.is_none());
}

/// A new file is its lines numbered, on no background, and how many it
/// wrote.
#[test]
fn a_new_file_shows_its_numbered_lines() {
    let out = ToolOutput::text("Created /p/n.py (8 bytes)").with_result(
        json!({"kind": "diff", "path": "/p/n.py", "diff": "@@ -0,0 +1,2 @@\n+a = 1\n+b = 2\n"}),
    );
    let b = block(
        &call("Write", json!({"file_path": "/p/n.py"})),
        &out,
        3,
        look(),
    );
    let rows = texts(&b.rows);
    assert!(rows[2].contains('2'), "{rows:?}");
    assert!(
        rows[3].contains("1 ") && rows[3].contains("a = 1"),
        "{rows:?}"
    );
    assert!(
        b.rows
            .iter()
            .flat_map(|r| &r.spans)
            .all(|s| s.style.bg.is_none())
    );
}

/// A read says how many lines it read, not what they say.
#[test]
fn a_read_says_how_much_it_read() {
    let out = ToolOutput::text("     1\tdef greet(name):\n").with_structured(
        json!({"text": "", "startLine": 1, "endLine": 8, "totalLines": 8, "truncated": false}),
    );
    let b = block(&call("Read", json!({"file_path": "g.py"})), &out, 3, look());
    let rows = texts(&b.rows);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(
        rows[2].contains('8') && !rows[2].contains("def"),
        "{rows:?}"
    );
}

/// A search says how many it found, then the first of them.
#[test]
fn a_search_says_how_many_it_found_then_lists_them() {
    let out = ToolOutput::text("src/a.rs\nsrc/b.rs\nsrc/c.rs").with_structured(
        json!({"files": ["/p/src/a.rs", "/p/src/b.rs", "/p/src/c.rs"], "truncated": false}),
    );
    let b = block(
        &call("Glob", json!({"pattern": "**/*.rs"})),
        &out,
        3,
        look(),
    );
    let rows = texts(&b.rows);
    assert!(rows[2].contains('3'), "{rows:?}");
    assert!(
        rows[3].contains("src/a.rs") && rows[5].contains("src/c.rs"),
        "{rows:?}"
    );
}

/// Any other tool (an MCP server's) shows the first rows of what it said;
/// one that said nothing says so.
#[test]
fn any_other_tool_shows_the_first_rows_of_its_text() {
    let mcp = call("mcp__docs__search", json!({"query": "tokio"}));
    let b = block(&mcp, &ToolOutput::text("first\nsecond"), 3, look());
    assert_eq!(texts(&b.rows)[2..].len(), 2);
    assert!(b.rows[2].text().contains("first"));
    let empty = block(&mcp, &ToolOutput::text(""), 3, look());
    assert_eq!(empty.rows.len(), 3, "{:?}", texts(&empty.rows));
}

/// A path in a header says where it is from where haest works, as pi
/// says it: inside the working directory relative to it, elsewhere under
/// home after `~`, anywhere else whole. A command that names one is as it
/// was given; so is a path the model gave relative.
#[test]
fn a_headers_path_is_named_from_where_haest_works() {
    let place = Place::of(PathBuf::from("/home/j/work"), Path::new("/home/j"));
    let look = Look {
        place: Some(&place),
        ..look()
    };
    let header = |tool: &str, input| {
        let b = block(&call(tool, input), &ToolOutput::text(""), 3, look);
        b.rows[1].text()
    };
    let read = |path: &str| header("Read", json!({ "file_path": path }));
    assert!(read("/home/j/work/src/g.py").contains("Read(src/g.py)"));
    assert!(read("/home/j/workshop/g.py").contains("Read(~/workshop/g.py)"));
    assert!(read("/home/j/other/g.py").contains("Read(~/other/g.py)"));
    assert!(read("/etc/hosts").contains("Read(/etc/hosts)"));
    assert!(read("src/g.py").contains("Read(src/g.py)"));
    let grep = header("Grep", json!({"pattern": "x", "path": "/home/j/work/src"}));
    assert!(grep.contains("Grep(src)"), "{grep}");
    let bash = block(
        &call("Bash", json!({"command": "cat /home/j/work/g.py"})),
        &shell("", 0),
        3,
        look,
    );
    assert!(bash.rows[1].text().contains("cat /home/j/work/g.py"));
}

/// A failed command's message wraps within the block, so its end (the
/// reason) shows, up to the rows a block shows; it is never cut at the
/// width.
#[test]
fn a_failed_commands_message_wraps_and_is_not_cut() {
    let why = "/opt/homebrew/Cellar/python@3.15/3.15.2/Frameworks/Python.framework/Versions/3.15/Resources/Python: can't open file '/p/missing.py': [Errno 2] No such file or directory\n";
    let mut out = shell("", 2);
    out.result = Some(json!({"kind": "shell", "stdout": "", "stderr": why, "exitCode": 2}));
    let b = block(
        &call("Bash", json!({"command": "python3 missing.py"})),
        &out,
        3,
        look(),
    );
    let rows = texts(&b.rows);
    let shown: String = rows.iter().map(|r| r.trim()).collect::<Vec<_>>().join(" ");
    assert!(shown.contains("No such file or directory"), "{shown}");
    assert!(!shown.contains('…'), "{shown}");
    assert!(b.rows.iter().all(|r| r.width() < look().width), "{shown}");
}

/// A diff's changed lines are on their background up to a right margin as
/// wide as the left one, inside the block's width (the screen's last
/// column stays free, as on every row), not to the screen's edge.
#[test]
fn a_diffs_background_stops_at_the_right_margin() {
    let edit = call("Edit", json!({"file_path": "/p/g.py"}));
    let b = block(&edit, &edit_output(), 3, look());
    let changed = b.rows.iter().find(|r| r.text().contains("Helo,")).unwrap();
    let block_width = look().width - 1;
    assert_eq!(
        changed.width(),
        block_width - INDENT.len(),
        "{:?}",
        changed.text()
    );
}
