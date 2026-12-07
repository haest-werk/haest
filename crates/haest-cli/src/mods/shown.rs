//! An ask's text as a terminal shows it ([`shown`]): its padding counted
//! and what could hide part of it escaped ([`approval_preview`]), then cut
//! to the rows a screen holds, so what is asked is always on it.
//!
//! The question takes its rows from the terminal it is asked on
//! ([`Screen::of_stderr`]); a line about an ask (the one that denies it,
//! the one that says it waits, a watcher's, the one for a call an ALWAYS
//! let through) fits the smallest common screen, 80 by 24, as it goes to
//! terminals of every size.

use haest::mods::{__private::text::allowed_always_shown, ApprovalRequest, approval_preview};
use unicode_width::UnicodeWidthChar;

/// The screen an ask is drawn on, in columns and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Screen {
    cols: usize,
    rows: usize,
}

impl Screen {
    /// The smallest common screen, 80 by 24.
    pub(crate) const SMALLEST: Self = Self::new(80, 24);

    /// A screen `cols` wide and `rows` tall; [`Self::SMALLEST`]'s size for
    /// what it does not say (0).
    pub(crate) const fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols: if cols == 0 { 80 } else { cols },
            rows: if rows == 0 { 24 } else { rows },
        }
    }

    /// The terminal on stderr, where the question is asked;
    /// [`Self::SMALLEST`] when it says no size.
    pub(crate) fn of_stderr() -> Self {
        let (cols, rows) = crate::modes::size(libc::STDERR_FILENO).unwrap_or_default();
        Self::new(cols.into(), rows.into())
    }

    /// The rows the command an ask holds takes at most: its preview, or its
    /// description when nothing beside it holds the command (a mod's
    /// `haest.ask` may put it there). All but the TUI's pane (7 rows while it
    /// asks) and a row to spare, [`NAME`], and a row each that `Allow `, the
    /// `?` after the tool's name and the count of lines above that ends the
    /// question may start: 9 on the smallest screen.
    fn command(self) -> usize {
        self.rows.saturating_sub(8 + NAME + 3).max(FEWEST)
    }
}

/// The fewest rows [`shown`] cuts to: a row for the start, one it may lose
/// to the indent, one for the count of what it leaves out, one for the end.
const FEWEST: usize = 4;

/// The rows an ask's tool name takes at most: a mod file's path fits.
const NAME: usize = FEWEST;

/// The rows the description takes at most beside a preview of its own,
/// which takes the rest of [`Screen::command`].
const BESIDE: usize = FEWEST;

/// The columns before each line of an ask where it is drawn: the question
/// indents every line but the first by 2, and the first follows `Allow `
/// or the command's own indent. A row may break after them, so a word too
/// long for the rest of the row starts the next.
const INDENT: usize = 2;

/// An ask's tool name and description as a line about the ask shows them
/// (the one that denies it, the one that says it waits, a watcher's), each
/// [`shown`] to fit [`Screen::SMALLEST`]: the description may hold the
/// command.
pub(crate) fn about(tool_name: &str, description: &str) -> (String, String) {
    let on = Screen::SMALLEST;
    (
        shown(tool_name, NAME, on),
        shown(description, on.command(), on),
    )
}

/// The line for a call an earlier ALWAYS let through, its tool name and
/// description shown as [`about`] shows them.
pub(crate) fn allowed(tool_name: &str, description: &str) -> String {
    let (tool, what) = about(tool_name, description);
    allowed_always_shown(&tool, &what)
}

/// What the question on `on` shows of `req`, each [`shown`] in its share
/// of the rows: its command when it has one beside its description (its
/// preview, unless that is the description), its tool's name, and its
/// description.
pub(super) fn parts(req: &ApprovalRequest, on: Screen) -> (Option<String>, String, String) {
    let preview = req.input_preview.trim();
    let beside = !preview.is_empty() && preview != req.description.trim();
    let rows = on.command();
    let command = beside.then(|| shown(preview, rows.saturating_sub(BESIDE).max(FEWEST), on));
    let what = if beside { BESIDE } else { rows };
    let name = shown(&req.tool_name, NAME, on);
    (command, name, shown(&req.description, what, on))
}

/// `text`, a tool's name, a description or a command an ask holds, as a
/// terminal shows it: [`approval_preview`], cut to at most `rows` rows of
/// `on` ([`row_starts`]), `rows` at least [`FEWEST`]. A longer one keeps
/// what fits of its start in the larger half of the rows but one, and of
/// its end in the rest, and says on a line of its own between them how
/// much of what it draws is left out: `⟨412 more lines⟩` where that is
/// whole lines, else `⟨8931 more characters⟩`, and how many line ends
/// they hold when they hold any.
pub(super) fn shown(text: &str, rows: usize, on: Screen) -> String {
    let text = approval_preview(text);
    let cols = on.cols;
    if text
        .split('\n')
        .map(|l| row_starts(l, cols).len())
        .sum::<usize>()
        <= rows
    {
        return text;
    }
    let tail = rows.saturating_sub(1) / 2;
    let head = rows.saturating_sub(1) - tail;
    let (start, end) = (head_end(&text, head, cols), tail_start(&text, tail, cols));
    let cut = &text[start..end.max(start)];
    if cut.is_empty() || cut == "\n" {
        return text;
    }
    let (from_a_line, cut) = cut.strip_prefix('\n').map_or((false, cut), |c| (true, c));
    let (to_a_line, cut) = cut.strip_suffix('\n').map_or((false, cut), |c| (true, c));
    let ends = cut.matches('\n').count();
    let left_out = if from_a_line && to_a_line {
        more(ends + 1, "line")
    } else {
        let chars = more(cut.chars().count() - ends, "character");
        match ends {
            0 => chars,
            1 => format!("{chars}, 1 line end"),
            n => format!("{chars}, {n} line ends"),
        }
    };
    format!("{}\n⟨{left_out}⟩\n{}", &text[..start], &text[end..])
}

/// `n` more of `what`: `1 more line`, `412 more lines`.
fn more(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 more {what}"),
        n => format!("{n} more {what}s"),
    }
}

/// The columns `c` takes: what `unicode-width` gives it where an ambiguous
/// one is wide (a CJK terminal draws it in 2), and at least 1 (a mark it
/// measures as none draws in one where it has nothing to draw on).
fn cells(c: char) -> usize {
    c.width_cjk().map_or(1, |w| w.clamp(1, 2))
}

/// Where each row of `line` starts, as byte offsets, the first at 0: rows
/// of `cols` columns ([`cells`]), the first after the [`INDENT`], that
/// break after the last space that fits, or inside a word wider than a
/// row, as the TUI's pane breaks text (`markdown::keep`, which measures no
/// character wider). A space takes its column wherever it falls, a row's
/// first one too, as on a terminal that breaks a row anywhere, so neither
/// takes more rows: the pane lets go of a space that would start a row,
/// and a break after a row's first space would leave a row of nothing.
/// A first word too long for the first row leaves it empty: its start is
/// 0 twice. A prefix of the rows is how the text up to their end is
/// drawn: [`shown`] cuts only where a row starts.
fn row_starts(line: &str, cols: usize) -> Vec<usize> {
    let mut starts = vec![0];
    // Columns used, and where the row may break: right after its last
    // space (the indent's, to start with), with the columns up to there.
    let (mut col, mut space) = (INDENT, Some((0, INDENT)));
    for (i, c) in line.char_indices() {
        let w = cells(c);
        if col > 0 && col + w > cols {
            match space.take() {
                // The word after the row's last space starts the next.
                Some((at, upto)) if at < i => {
                    starts.push(at);
                    col -= upto;
                }
                _ => {
                    starts.push(i);
                    col = 0;
                }
            }
            // A word wider than a row breaks inside it too.
            if col + w > cols {
                starts.push(i);
                col = 0;
            }
        }
        col += w;
        if c == ' ' && col > w {
            space = Some((i + 1, col));
        }
    }
    starts
}

/// Where the first `rows` rows of `text` end, as a byte offset: at the end
/// of a line, or where a row of a longer one starts.
fn head_end(text: &str, rows: usize, cols: usize) -> usize {
    let (mut left, mut at) = (rows, 0_usize);
    for line in text.split('\n') {
        if left == 0 {
            return at.saturating_sub(1);
        }
        let starts = row_starts(line, cols);
        if let Some(&row) = starts.get(left) {
            // A space that did not fit the last row would start one more.
            let end = at + line[..row].trim_end_matches(' ').len();
            // Nothing of the line fits: the head ends with the line before.
            return if end == at { at.saturating_sub(1) } else { end };
        }
        left -= starts.len();
        at += line.len() + 1;
    }
    text.len()
}

/// Where the last `rows` rows of `text` start, as a byte offset: at the
/// start of a line, or within a longer one, where the most of its end
/// that fits the rows left starts. That end is drawn on a line of its own,
/// after the count, indented as every line is, so it is measured so.
fn tail_start(text: &str, rows: usize, cols: usize) -> usize {
    let (mut left, mut end) = (rows, text.len());
    for line in text.rsplit('\n') {
        let start = end - line.len();
        if left == 0 {
            return (end + 1).min(text.len());
        }
        let starts = row_starts(line, cols);
        if starts.len() > left {
            let mut from = starts[starts.len() - left];
            while row_starts(&line[from..], cols).len() > left {
                from += line[from..].chars().next().map_or(1, char::len_utf8);
            }
            return start + from;
        }
        left -= starts.len();
        end = start.saturating_sub(1);
    }
    0
}

#[cfg(test)]
mod tests;
