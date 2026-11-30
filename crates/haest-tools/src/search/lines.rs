//! rg's output as lines: which an answer keeps, how they read as text, and
//! the note on what rg could not read.

use haest_core::tool::truncate_middle;

use crate::read::{LINE_CUT, clip_line, head};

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
    /// The lines, `head_limit` applied; of one over the line cap its start,
    /// which is all the data holds of it.
    pub lines: Vec<String>,
    /// Which of them the line cap cut: the text says so after each.
    cut: Vec<bool>,
    /// How many lines there were in all.
    pub all: usize,
}

impl Kept {
    /// One of the kept lines was cut.
    pub(super) fn clipped(&self) -> bool {
        self.cut.contains(&true)
    }

    /// The lines as the text shows them: a cut one with its note.
    fn shown(&self) -> impl Iterator<Item = String> + '_ {
        (self.lines.iter().zip(&self.cut)).map(|(line, cut)| match cut {
            true => format!("{line}{LINE_CUT}"),
            false => line.clone(),
        })
    }
}

/// rg's lines with ones over `line_chars` cut to it and `head_limit` applied.
pub(super) fn kept_lines(stdout: &str, head_limit: Option<u64>, line_chars: usize) -> Kept {
    let all = stdout.split('\n').filter(|l| !l.is_empty());
    // No limit, or 0, is every line.
    let keep = head_limit
        .and_then(|h| usize::try_from(h).ok())
        .filter(|h| *h > 0)
        .unwrap_or(usize::MAX);
    let (lines, cut) = (all.clone().take(keep))
        .map(|l| {
            let (kept, cut) = head(l, line_chars);
            (kept.to_string(), cut)
        })
        .unzip();
    Kept {
        lines,
        cut,
        all: all.count(),
    }
}

/// The kept lines, a note on how many more there were, the whole held to
/// `size` characters; and whether that cut it.
pub(super) fn format_matches(kept: &Kept, size: usize) -> (String, bool) {
    let more = if kept.lines.len() < kept.all {
        format!("\n[{} more lines]", kept.all - kept.lines.len())
    } else {
        String::new()
    };
    let text: Vec<String> = kept.shown().collect();
    truncate_middle(&(text.join("\n") + &more), size)
}

/// How many of the kept lines, as the text shows them joined by newlines,
/// end within its first `chars` characters.
pub(super) fn whole_lines_within(kept: &Kept, chars: usize) -> usize {
    let mut end = 0;
    kept.shown()
        .take_while(|l| {
            end += l.chars().count();
            let whole = end <= chars;
            end += 1;
            whole
        })
        .count()
}
