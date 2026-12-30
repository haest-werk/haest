//! rg's output as lines: which an answer keeps, how they read as text, and
//! the note on what rg could not read.

use haest_core::{__private::counted, tool::truncate_middle};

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

/// rg's lines with `offset` skipped, `head_limit` applied, and ones over
/// `line_chars` cut to it.
pub(super) fn kept_lines(
    stdout: &str,
    head_limit: Option<u64>,
    offset: Option<u64>,
    line_chars: usize,
) -> Kept {
    let all = stdout.split('\n').filter(|l| !l.is_empty());
    // No limit, or 0, is every line; offset skips before the limit.
    let keep = head_limit
        .and_then(|h| usize::try_from(h).ok())
        .filter(|h| *h > 0)
        .unwrap_or(usize::MAX);
    let skip = offset.and_then(|o| usize::try_from(o).ok()).unwrap_or(0);
    let total = all.clone().count();
    let (lines, cut) = all
        .skip(skip)
        .take(keep)
        .map(|l| {
            let (kept, cut) = head(l, line_chars);
            (kept.to_string(), cut)
        })
        .unzip();
    Kept {
        lines,
        cut,
        all: total.saturating_sub(skip),
    }
}

/// The text of an answer, and what of the kept lines it shows whole.
pub(super) struct Answer {
    pub text: String,
    /// How many of the kept lines, from the first on, the text shows whole:
    /// the data holds no more.
    pub shown: usize,
    /// The size cap left some of the kept lines out.
    pub cut: bool,
}

/// Room kept for a program's closing note on how many lines were left out.
const NOTE_ROOM: usize = 40;

fn more_note(left_out: usize) -> String {
    match left_out {
        0 => String::new(),
        n => format!("\n[{}]", counted(n, "more line")),
    }
}

/// The kept lines and a note on how many more there were, held to `size`
/// characters.
///
/// The model's answer over its size keeps both ends (the middle cut), and
/// shows whole the lines of its first half. A program's (`program`) ends at
/// a line: the lines from the first on that fit, so more output never
/// leaves it with fewer.
pub(super) fn answer(kept: &Kept, size: usize, program: bool) -> Answer {
    let beyond = kept.all - kept.lines.len();
    let lines: Vec<String> = kept.shown().collect();
    let whole = lines.join("\n") + &more_note(beyond);
    if whole.chars().count() <= size {
        return Answer {
            text: whole,
            shown: lines.len(),
            cut: false,
        };
    }
    if program {
        let shown = whole_lines_within(kept, size.saturating_sub(NOTE_ROOM));
        let text = lines[..shown].join("\n") + &more_note(kept.all - shown);
        return Answer {
            text,
            shown,
            cut: true,
        };
    }
    Answer {
        text: truncate_middle(&whole, size).0,
        shown: whole_lines_within(kept, size / 2),
        cut: true,
    }
}

/// How many of the kept lines, as the text shows them joined by newlines,
/// end within its first `chars` characters.
fn whole_lines_within(kept: &Kept, chars: usize) -> usize {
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
