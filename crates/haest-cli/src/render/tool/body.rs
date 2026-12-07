//! What a tool did, as its block shows it under the gutter, from what its
//! result carries: Read's data (`Read 8 lines`, never the file: without
//! data, as from a history, the range its numbered lines span and the
//! lines its note says are left, or its past-the-end note), Bash's `shell`
//! envelope (its output, and its exit code when it failed), Write's and
//! Edit's `diff` envelope (`Added 1 line, removed 1 line` and the diff),
//! Glob's and Grep's data (`Found 3 files` and the list). Any other call,
//! and one of these whose result lacks what it needs, shows the first rows
//! of the text the model read; a failed one in red.

use haest::{ToolCall, ToolOutput};
use serde_json::Value;

use super::{Body, diff::Diff, rows};
use crate::{
    markdown::{DIM, Modifier, Span, Style},
    palette::Palette,
    render::counted,
};

/// The rows of output a block shows; past it, one fewer and how many
/// more there are (Claude Code shows about as many).
pub(super) const OUTPUT_ROWS: usize = 5;

/// The rows of an edit's diff a block shows: a change and its context
/// whole, most of the time.
const DIFF_ROWS: usize = 20;

/// What `call` did, as `output` says, its rows in `width` columns.
pub(super) fn of(call: &ToolCall, output: &ToolOutput, width: usize, palette: &Palette) -> Body {
    let result = output.result.as_ref();
    let field = |key: &str| result.and_then(|r| r.get(key));
    match field("kind").and_then(Value::as_str) {
        Some("shell") if let Some(result) = result => {
            return shell(result, output, width, palette);
        }
        Some("diff") if !output.is_error => {
            let diff = field("diff").and_then(Value::as_str);
            let path = field("path").and_then(Value::as_str).unwrap_or_default();
            if let Some(diff) = diff {
                return edit(&Diff::read(diff), path, width, palette);
            }
        }
        _ => {}
    }
    if output.is_error {
        return failed(&output.content, width, palette);
    }
    let data = output.structured.as_ref();
    let plain = || text(&output.content, Style::default());
    match call.name.as_str() {
        // What it read is the model's: the block says how much, from its
        // data or, with none (one drawn from a history), its lines.
        "Read" => (data.and_then(read))
            .or_else(|| read_lines(&output.content))
            .map_or_else(plain, said),
        // A skill's instructions: how long they are, not what they say.
        "Skill" => said(said_counted(
            "Loaded ",
            output.content.lines().count() as u64,
            "line",
        )),
        "Glob" | "Grep" => match data.and_then(found) {
            Some(summary) => Body {
                summary: Some(summary),
                ..plain()
            },
            None => plain(),
        },
        _ => plain(),
    }
}

/// `summary` alone.
fn said(summary: Vec<Span>) -> Body {
    Body {
        summary: Some(summary),
        rows: Vec::new(),
        shown: 0,
    }
}

/// The first rows of `content`, in `style`; `(no output)` for none.
fn text(content: &str, style: Style) -> Body {
    let rows: Vec<Vec<Span>> = rows::lines(content)
        .into_iter()
        .map(|l| vec![Span::styled(l, style)])
        .collect();
    let summary = rows
        .is_empty()
        .then(|| vec![Span::styled("(no output)", DIM)]);
    Body {
        summary,
        rows,
        shown: OUTPUT_ROWS,
    }
}

/// A call that failed: what it said, in red, its first line after
/// `Error: ` (the bullet's color is gone where color does not show),
/// folded into `width` columns.
fn failed(content: &str, width: usize, palette: &Palette) -> Body {
    let red = Style::fg(palette.error);
    Body {
        summary: None,
        rows: rows::folded(&format!("Error: {content}"), red, width),
        shown: OUTPUT_ROWS,
    }
}

/// A command's output, stdout then stderr; one that failed says its exit
/// code above it, all of it in red and folded into `width` columns.
fn shell(result: &Value, output: &ToolOutput, width: usize, palette: &Palette) -> Body {
    let out = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    let printed = match (out("stdout"), out("stderr")) {
        (stdout, "") => stdout.to_owned(),
        ("", stderr) => stderr.to_owned(),
        (stdout, stderr) => format!("{}\n{stderr}", stdout.trim_end_matches('\n')),
    };
    if !output.is_error {
        return text(&printed, Style::default());
    }
    let red = Style::fg(palette.error);
    let timed_out = output
        .structured
        .as_ref()
        .and_then(|s| s.get("timedOut"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let why = match result.get("exitCode").and_then(Value::as_i64) {
        _ if timed_out => "Timed out".to_owned(),
        Some(code) => format!("Exit code {code}"),
        None => "Failed".to_owned(),
    };
    Body {
        summary: Some(vec![Span::styled(why, red)]),
        rows: rows::folded(&printed, red, width),
        shown: OUTPUT_ROWS,
    }
}

/// An edit or a write: what it added and removed, then its diff; a new
/// file's lines, numbered.
fn edit(diff: &Diff, path: &str, width: usize, palette: &Palette) -> Body {
    let (added, removed) = diff.counts();
    let summary = if diff.creates() {
        said_counted("Wrote ", added, "line")
    } else {
        match (added, removed) {
            (0, 0) => vec![Span::plain("No change")],
            (n, 0) => said_counted("Added ", n, "line"),
            (0, n) => said_counted("Removed ", n, "line"),
            (a, r) => [
                said_counted("Added ", a, "line"),
                said_counted(", removed ", r, "line"),
            ]
            .concat(),
        }
    };
    let shown = if diff.creates() {
        OUTPUT_ROWS
    } else {
        DIFF_ROWS
    };
    Body {
        summary: Some(summary),
        // A right margin as wide as the left one.
        rows: diff.rows(path, width.saturating_sub(super::INDENT.len()), palette),
        shown,
    }
}

/// What Read read, from its data: lines `startLine` to `endLine` of the
/// file's `totalLines` ([`read_summary`]).
fn read(data: &Value) -> Option<Vec<Span>> {
    let n = |key: &str| data.get(key).and_then(Value::as_u64);
    let (start, end, total) = (n("startLine")?, n("endLine")?, n("totalLines")?);
    Some(read_summary(start, end, total))
}

/// `Read 8 lines`, `Read lines 10-20 of 300` for a part, or `Read 0 lines,
/// past the end of 3` for a read that began past the file's end (Read's
/// data then has its last line before its first): lines `start` to `end`
/// of the file's `total`.
fn read_summary(start: u64, end: u64, total: u64) -> Vec<Span> {
    if end < start {
        let mut spans = said_counted("Read ", 0, "line");
        spans.push(Span::plain(format!(", past the end of {total}")));
        return spans;
    }
    if start <= 1 && end >= total {
        return said_counted("Read ", total, "line");
    }
    let lines = format!("{start}-{end}");
    vec![
        Span::plain("Read lines "),
        Span::styled(lines, Style::of(Modifier::BOLD)),
        Span::plain(format!(" of {total}")),
    ]
}

/// What Read read, from the text the model read ([`read_summary`]): Read
/// gives each line it read as its number, a tab and the line, with at most
/// a header above and, when lines are left, a note that says how many; a
/// read that began past the end, a note alone. None for a text that is
/// neither.
fn read_lines(content: &str) -> Option<Vec<Span>> {
    if let Some(total) = past_the_end(content) {
        return Some(read_summary(total + 1, total, total));
    }
    let mut numbers = content.lines().filter_map(line_number);
    let start = numbers.next()?;
    let end = numbers.next_back().unwrap_or(start);
    let left = content.lines().last().and_then(lines_left).unwrap_or(0);
    Some(read_summary(start, end, end + left))
}

/// The number Read put before a line it read: `     9\tdef greet():`.
fn line_number(line: &str) -> Option<u64> {
    let (n, _) = line.trim_start().split_once('\t')?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| n.parse().ok()).flatten()
}

/// How many lines a part left, from the note Read ends it with: `[3 more
/// lines; continue with offset=11]`, `[1 more line; ...]`.
fn lines_left(note: &str) -> Option<u64> {
    note.strip_prefix('[')?
        .split_once(" more line")?
        .0
        .parse()
        .ok()
}

/// The file's lines, from the note Read gives for an offset past its end:
/// `(empty: file has 3 lines, offset 10)`, `(empty: file has 1 line, ...)`.
fn past_the_end(content: &str) -> Option<u64> {
    let note = content.lines().last()?.strip_prefix("(empty: file has ")?;
    note.split_once(" line")?.0.parse().ok()
}

/// `Found 3 files`, from Glob's or Grep's data: the files, the matching
/// lines, or the files with a count; `+` when some were left out.
fn found(data: &Value) -> Option<Vec<Span>> {
    let list = |key| {
        data.get(key)
            .and_then(Value::as_array)
            .map(|l| l.len() as u64)
    };
    let (n, what) = match (list("files"), list("matches"), list("counts")) {
        (Some(n), ..) | (_, _, Some(n)) => (n, "file"),
        (_, Some(n), _) => (n, "line"),
        _ => return None,
    };
    let mut spans = said_counted("Found ", n, what);
    if data.get("truncated").and_then(Value::as_bool) == Some(true) {
        spans.push(Span::plain(" (more not shown)"));
    }
    Some(spans)
}

/// `Read 8 lines`: `lead`, then `n` of `what` as [`counted`] says it, the
/// number in bold.
fn said_counted(lead: &str, n: u64, what: &str) -> Vec<Span> {
    let words = counted(n, what);
    let (n, what) = words
        .split_once(' ')
        .expect("a count is its number, a space, then its noun");
    vec![
        Span::plain(lead),
        Span::styled(n.to_owned(), Style::of(Modifier::BOLD)),
        Span::plain(format!(" {what}")),
    ]
}
