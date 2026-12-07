//! Tool calls' blocks.

mod edit;
mod header;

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

/// A read drawn from a history, which keeps no data of it, says how many
/// lines it read too, never what they say; one that read no line (a note
/// alone) shows the note.
#[test]
fn a_read_without_its_data_counts_the_lines_it_read() {
    let read = call("Read", json!({"file_path": "g.py"}));
    let text =
        "     9\tdef greet(name):\n    10\t    pass\n\n[3 more lines; continue with offset=11]";
    let b = block(&read, &ToolOutput::text(text), 3, look());
    let rows = texts(&b.rows);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(
        rows[2].contains('2') && !rows[2].contains("def"),
        "{rows:?}"
    );
    let note = "(empty: file has 3 lines, offset 10)";
    let b = block(&read, &ToolOutput::text(note), 3, look());
    assert!(b.rows[2].text().contains("empty"), "{:?}", texts(&b.rows));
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
