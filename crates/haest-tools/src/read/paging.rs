//! A text read, numbered and paged by `offset` / `limit` / `allow_large`, sized
//! to its own budget so the generic spill never touches it.

use std::borrow::Cow;

use haest_core::{
    __private::counted,
    tool::{JsonMap, ToolContext, ToolError, ToolOutput, opt_bool, opt_count},
};
use serde_json::json;

use crate::program::{PROGRAM_CHARS, PROGRAM_READ_LINES};

const DEFAULT_LINE_LIMIT: usize = 2000;
/// A line Read shows longer than this is cut, with a note.
const READ_MAX_LINE_CHARS: usize = 2000;
/// The most one Read returns without `allow_large`, in tokens (about four
/// characters each): Claude Code's own Read limit.
pub const READ_TOKEN_BUDGET: u64 = 25_000;
/// `allow_large` with no known context room (no request cap configured).
const LARGE_FALLBACK_TOKENS: u64 = 100_000;
const CHARS_PER_TOKEN: u64 = 4;

/// What one read is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Budget {
    /// The model's call: 2,000 lines and 25,000 tokens.
    Model,
    /// The model's call with `allow_large`: the room the context has left.
    Large,
    /// A program's call ([`ToolContext::is_program`]): its own caps, no
    /// context to keep small.
    Program,
}

impl Budget {
    fn of(allow_large: bool, ctx: &ToolContext) -> Self {
        match (ctx.is_program(), allow_large) {
            (true, _) => Self::Program,
            (false, true) => Self::Large,
            (false, false) => Self::Model,
        }
    }

    /// The lines a read with no `limit` returns, of `lines` in the file.
    fn default_limit(self, lines: usize) -> usize {
        match self {
            Self::Model => DEFAULT_LINE_LIMIT,
            Self::Large => lines,
            Self::Program => PROGRAM_READ_LINES,
        }
    }

    /// How many characters this read may return.
    fn chars(self, room: Option<u64>) -> u64 {
        let tokens = match self {
            Self::Program => return PROGRAM_CHARS as u64,
            Self::Large => room.unwrap_or(LARGE_FALLBACK_TOKENS),
            Self::Model => READ_TOKEN_BUDGET.min(room.unwrap_or(READ_TOKEN_BUDGET)),
        };
        tokens.saturating_mul(CHARS_PER_TOKEN)
    }

    /// The most characters of one line a read holds: what keeps a minified
    /// file out of the model's context, and for a program the size cap itself.
    fn line_chars(self) -> usize {
        match self {
            Self::Model | Self::Large => READ_MAX_LINE_CHARS,
            Self::Program => PROGRAM_CHARS,
        }
    }

    /// The note's name for the limit a read hit.
    fn name(self) -> String {
        match self {
            Self::Model => "25,000-token".into(),
            Self::Large => "context-room".into(),
            Self::Program => format!("{} MiB", PROGRAM_CHARS >> 20),
        }
    }
}

/// The first `max` characters of `line`, and whether that is less than all of it.
pub(crate) fn head(line: &str, max: usize) -> (&str, bool) {
    match line.char_indices().nth(max) {
        Some((at, _)) => (&line[..at], true),
        None => (line, false),
    }
}

/// What follows a line that was cut, in the text only: data holds the head.
pub(crate) const LINE_CUT: &str = "... [line truncated]";

/// `line` as shown to the model: at most `max` characters, then a note that it was cut.
pub(crate) fn clip_line(line: &str, max: usize) -> Cow<'_, str> {
    match head(line, max) {
        (_, false) => Cow::Borrowed(line),
        (kept, true) => Cow::Owned(format!("{kept}{LINE_CUT}")),
    }
}

/// The lines one read returns.
#[derive(Default)]
struct Page<'a> {
    /// As the text shows them: `<number>\t<line>`, a long line cut with a note.
    shown: Vec<String>,
    /// As data: each as in the file, as much of it as the text shows.
    data: Vec<&'a str>,
    /// A line was cut.
    clipped: bool,
}

/// The lines from `start` (1-based), as many as fit `chars` characters
/// (always at least one). The model's read counts the lines it shows; a
/// program's counts the lines it gets, whole up to the cap itself.
///
/// The data holds of each line what the text shows of it and no more: a
/// `tool.after` hook that reads the text has read all a caller gets.
fn page<'a>(lines: &[&'a str], start: usize, limit: usize, budget: Budget, chars: u64) -> Page<'a> {
    let end = lines.len().min((start - 1).saturating_add(limit));
    let width = end.to_string().len();
    let mut page = Page::default();
    let mut used: u64 = 0;
    for (i, l) in lines.iter().enumerate().take(end).skip(start - 1) {
        let (kept, cut) = head(l, budget.line_chars());
        let note = if cut { LINE_CUT } else { "" };
        let line = format!("{:>width$}\t{kept}{note}", i + 1);
        let len = match budget {
            Budget::Program => kept.chars().count(),
            Budget::Model | Budget::Large => line.chars().count(),
        } as u64;
        if !page.shown.is_empty() && used + len + 1 > chars {
            break;
        }
        page.shown.push(line);
        page.data.push(kept);
        page.clipped |= cut;
        used += len + 1;
    }
    page
}

fn continuation(remaining: i128, next: usize, cut_by_budget: bool, budget: Budget) -> String {
    if remaining <= 0 {
        return String::new();
    }
    let why = if cut_by_budget {
        format!(" (this read hit its {} limit)", budget.name())
    } else {
        String::new()
    };
    let large = if cut_by_budget && budget == Budget::Model {
        ", or pass allow_large: true to read them in one call"
    } else {
        ""
    };
    let more = counted(remaining, "more line");
    format!("\n\n[{more}{why}; continue with offset={next}{large}]")
}

/// A whole-number input of at least 1 (`offset`, `limit`), when the call has it.
fn at_least_one(input: &JsonMap, key: &str) -> Result<Option<usize>, ToolError> {
    // A huge offset is past the end.
    let n = opt_count(input, key)?.map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    Ok(n.map(|n| n.max(1)))
}

/// `text` as Read returns a text file: numbered lines, paged by the call's
/// `offset` / `limit` / `allow_large` in `input`, and sized to the read budget.
///
/// Public for a host's [`ReadIntercept`](super::ReadIntercept): a converted
/// document pages like a file. `header` goes in front of the numbered lines;
/// `bytes` is the source's size, for the transcript's envelope.
///
/// Each line is `<number>\t<line>`, the numbers right-aligned, a line over
/// 2,000 characters cut (a program's call shows it whole, as it gets it). When lines are left, a closing note says how many
/// and which `offset` continues. An `offset` past the end returns a one-line
/// note instead of lines. The output is marked
/// [`sized`](haest_core::tool::ToolOutput::sized): the generic spill leaves it
/// alone.
///
/// A caller that reads results as data (a Code program) gets the same lines
/// as [`ToolOutput::structured`](haest_core::tool::ToolOutput::structured):
/// `{ text, startLine, endLine, totalLines, truncated }`, the text as in the
/// file (no numbers, no header), `truncated` when a cap cut them short of
/// what the call asked for (its `limit`, or with none the rest of the
/// file): where the lines sit already tells a part that was asked for. The
/// data holds nothing the text does not show, so a `tool.after` hook that
/// reads the text has read it all: a line the text cuts is cut there too,
/// with `truncated` set. A program's call
/// ([`ToolContext::is_program`]) with no `limit` reads the whole file, up to
/// 200,000 lines or 4 MiB of them as the program gets them (one line over
/// that is cut to it, and `truncated` says so); `allow_large` changes
/// nothing there.
///
/// # Errors
///
/// [`ToolError::Input`] when `offset` or `limit` is not a number, or
/// `allow_large` is not a boolean.
pub fn read_text_output(
    text: &str,
    bytes: usize,
    input: &JsonMap,
    ctx: &ToolContext,
    header: &str,
) -> Result<ToolOutput, ToolError> {
    // A closing newline ends the last line; it does not start one (`wc -l`'s count).
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = body.split('\n').collect();
    let budget = Budget::of(opt_bool(input, "allow_large")?, ctx);
    let start = at_least_one(input, "offset")?.unwrap_or(1);
    let asked_limit = at_least_one(input, "limit")?;
    let mut limit = asked_limit.unwrap_or_else(|| budget.default_limit(lines.len()));
    if budget == Budget::Program {
        limit = limit.min(PROGRAM_READ_LINES);
    }
    let chars = budget.chars(ctx.context_room_tokens());
    let Page {
        shown,
        data,
        clipped,
    } = page(&lines, start, limit, budget, chars);
    // i128: an offset past the end (even usize::MAX) stays exact.
    let available = lines.len() as i128 - (start as i128 - 1);
    let cut_by_budget = (shown.len() as i128) < (limit as i128).min(available);
    let next = start.saturating_add(shown.len());
    let remaining = lines.len() as i128 - (next as i128 - 1);
    let tail = continuation(remaining, next, cut_by_budget, budget);
    let body = if shown.is_empty() {
        let has = counted(lines.len(), "line");
        format!("(empty: file has {has}, offset {start})")
    } else {
        shown.join("\n") + &tail
    };
    let content = format!("{header}{body}");
    // The same lines as data: their text as it is (no numbers), and where
    // they sit, so a part of a long file says it is a part.
    // Truncated is a cap's doing: fewer lines than the caller asked for (its
    // `limit`, or the rest of the file), or a line cut.
    let asked = asked_limit.map_or(available, |n| available.min(n as i128));
    let first = start.min(lines.len() + 1);
    let structured = json!({
        "text": data.join("\n"),
        "startLine": first,
        "endLine": first - 1 + data.len(),
        "totalLines": lines.len(),
        "truncated": (data.len() as i128) < asked || clipped,
    });
    Ok(ToolOutput {
        result: Some(
            json!({"kind": "file", "mediaType": "text/plain", "text": content, "bytes": bytes}),
        ),
        content,
        structured: Some(structured),
        sized: true,
        ..Default::default()
    })
}

/// [`read_text_output`]'s data: the lines read and where they sit.
pub(super) fn text_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "text": {"type": "string", "description": "The lines read, as in the file"},
            "startLine": {"type": "number", "description": "1-based"},
            "endLine": {"type": "number", "description": "Last line read"},
            "totalLines": {"type": "number", "description": "Lines in the file"},
            "truncated": {"type": "boolean", "description": "A cap cut the read short of what was asked for"}
        },
        "required": ["text", "startLine", "endLine", "totalLines", "truncated"]
    })
}
