//! rg's output as lines: which an answer keeps, how they read as text, and
//! the note on what rg could not read.

use haest_core::tool::truncate_middle;

use crate::read::clip_line;

/// One line on what rg could not read: its first complaint and how many more.
pub(super) fn unreadable_note(stderr: &str) -> String {
    let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines
        .next()
        .map(|l| clip_line(l, super::GREP_MAX_LINE_CHARS));
    let more = match lines.count() {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    format!(
        "\n[some files could not be read: {}{more}]",
        first.unwrap_or_default()
    )
}

/// rg's lines as an answer keeps them.
pub(super) struct Kept {
    /// The lines, ones over the line cap clipped, `head_limit` applied.
    pub lines: Vec<String>,
    /// How many lines there were in all.
    pub all: usize,
    /// One of the kept lines was clipped.
    pub clipped: bool,
}

/// rg's lines with ones over `line_chars` clipped and `head_limit` applied.
pub(super) fn kept_lines(stdout: &str, head: Option<u64>, line_chars: usize) -> Kept {
    let all = stdout.split('\n').filter(|l| !l.is_empty());
    // No limit, or 0, is every line.
    let keep = head
        .and_then(|h| usize::try_from(h).ok())
        .filter(|h| *h > 0)
        .unwrap_or(usize::MAX);
    let mut clipped = false;
    let lines = (all.clone().take(keep))
        .map(|l| {
            let line = clip_line(l, line_chars);
            clipped |= matches!(line, std::borrow::Cow::Owned(_));
            line.into_owned()
        })
        .collect();
    Kept {
        lines,
        all: all.count(),
        clipped,
    }
}

/// The kept lines, a note on how many more there were, the whole held to
/// `size` characters; and whether that cut it.
pub(super) fn format_matches(kept: &[String], all: usize, size: usize) -> (String, bool) {
    let more = if kept.len() < all {
        format!("\n[{} more lines]", all - kept.len())
    } else {
        String::new()
    };
    truncate_middle(&(kept.join("\n") + &more), size)
}

/// How many of `lines`, joined by newlines, end within the first `chars`
/// characters.
pub(super) fn whole_lines_within(lines: &[String], chars: usize) -> usize {
    let mut end = 0;
    lines
        .iter()
        .take_while(|l| {
            end += l.chars().count();
            let whole = end <= chars;
            end += 1;
            whole
        })
        .count()
}
