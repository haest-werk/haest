//! An ask's text as a terminal draws it, in rows: [`approval_preview`],
//! then cut to the rows a screen holds ([`shown`]), or drawn in rows haest
//! wraps itself, after a gutter that numbers each line ([`numbered()`]) or
//! after the indent ([`block`]), so no text an ask holds starts a row.
//! haest-cli draws its question and its lines about an ask so; a command
//! under a line about an ask goes so in every host ([`command`],
//! [`command_under`](super::command_under)), and so do the tool's name and
//! the description in a line about an ask where they would wrap
//! ([`About`]).

mod about;
mod count;
mod numbered;
mod rows;

use std::borrow::Cow;

pub use about::{ALLOWED, About, spare};
pub use count::{Above, Left};
pub use numbered::{block, numbered};
pub use rows::{INDENT, columns};

use self::{
    count::{count, counted},
    rows::{drawn_rows, first_row_empty, head_end, tail_start},
};
use super::approval_preview;

/// The columns of the smallest common screen, 80: the most a line about an
/// ask takes. haest-cli lays one out for its terminal, this wide at most;
/// a host that draws in a window lays it out this wide, and numbers a
/// command under it for this ([`whole_command`]).
pub const ABOUT_COLS: usize = 80;

/// One part of an ask (its tool's name, its description, its command) as
/// drawn: whole, or cut. Only the functions here make one, each from
/// [`approval_preview`], so what draws an ask's text never takes it as it
/// was written by mistake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// What is drawn of it.
    text: String,
    /// What it leaves out, when it is cut.
    left: Option<Left>,
    /// The rows it takes.
    rows: usize,
    /// The lines of the whole text, as [`approval_preview`] draws it.
    lines: usize,
    /// haest drew its rows itself, each after a gutter or the indent
    /// ([`numbered()`], [`block`]).
    own_rows: bool,
}

impl Part {
    /// What is drawn of it.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The rows it takes.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The lines of the whole text, as [`approval_preview`] draws it.
    #[must_use]
    pub fn lines(&self) -> usize {
        self.lines
    }

    /// It leaves something out.
    #[must_use]
    pub fn cut(&self) -> bool {
        self.left.is_some()
    }

    /// It takes one row, of one line, whole: where it stands after words
    /// of haest's, none of it starts a row.
    #[must_use]
    pub fn one_row(&self) -> bool {
        self.rows == 1 && self.lines == 1 && !self.cut()
    }

    /// haest drew its rows itself, each after a gutter or the indent, so
    /// it goes on lines of its own as it is: none of it starts a row.
    #[must_use]
    pub fn own_rows(&self) -> bool {
        self.own_rows
    }

    /// It as it goes on lines of its own, under a line or above one: its
    /// own rows as they are ([`Self::own_rows`]), or each of its lines
    /// after the indent, as it was measured.
    #[must_use]
    pub fn own_lines(&self) -> Cow<'_, str> {
        if self.own_rows {
            Cow::Borrowed(&self.text)
        } else {
            let indent = " ".repeat(INDENT);
            Cow::Owned(format!(
                "{indent}{}",
                self.text.replace('\n', &format!("\n{indent}"))
            ))
        }
    }
}

/// `text`, a tool's name, a description or a command an ask holds, as a
/// terminal shows it: [`approval_preview`], cut to at most `rows` rows
/// `cols` wide, its first line after `first` columns and the rest after
/// the [`INDENT`], each row breaking after the last space that fits, as
/// the TUI's pane breaks text. A longer one keeps what fits of its
/// start in the larger half of the rows its count leaves, and of its end
/// in the rest, and says on a line of its own between them what it leaves
/// out (`⟨412 more lines, 9120 characters⟩`), `above` saying where else
/// that is drawn ([`Above`]). In fewer rows than its count takes, it is
/// its count alone.
#[must_use]
pub fn shown(text: &str, rows: usize, cols: usize, first: usize, above: Above) -> Part {
    let text = approval_preview(text);
    let lines = text.matches('\n').count() + 1;
    let taken = drawn_rows(&text, cols, first, INDENT);
    let whole = |text: String| Part {
        text,
        left: None,
        rows: taken,
        lines,
        own_rows: false,
    };
    if taken <= rows {
        return whole(text);
    }
    let at = first.max(INDENT);
    let counted = |left: Left| drawn_rows(&count(left, above), cols, at, INDENT);
    let longest = Left::longest(&text).into_iter().map(counted).max();
    let room = rows.saturating_sub(longest.unwrap_or(1));
    // A first row its first word does not fit holds nothing of the start.
    let lost = usize::from(first_row_empty(&text, cols, first));
    let tail = room.saturating_sub(lost) / 2;
    let start = head_end(&text, room - tail, cols, first, INDENT);
    let end = tail_start(&text, tail, cols, INDENT).max(start);
    let hidden = &text[start..end];
    if hidden.is_empty() || hidden == "\n" {
        return whole(text);
    }
    let left = Left::of(hidden);
    let said = count(left, above);
    let pieces = [&text[..start], said.as_str(), &text[end..]];
    let pieces: Vec<&str> = pieces.into_iter().filter(|p| !p.is_empty()).collect();
    let drawn = pieces.join("\n");
    Part {
        rows: drawn_rows(&drawn, cols, first, INDENT),
        text: drawn,
        left: Some(left),
        lines,
        own_rows: false,
    }
}

/// The heading of `part`, the part of an ask `called` on lines of its own,
/// in haest's words: `⟨the whole command, 18 lines⟩`, or, cut,
/// `⟨the command, 9000 lines, cut⟩`.
#[must_use]
pub fn heading(called: &str, part: &Part) -> String {
    let lines = counted(part.lines(), "line");
    if part.cut() {
        format!("⟨the {called}, {lines}, cut⟩")
    } else {
        format!("⟨the whole {called}, {lines}⟩")
    }
}

/// The rows [`heading`] of `part`, the part of an ask `called`, takes on a
/// screen `cols` wide: one, or more on a screen narrower than it
/// (`⟨the whole tool name, 2 lines⟩` takes 2 below 30 columns), its rows
/// breaking after the last space that fits, as the TUI's pane breaks
/// them.
#[must_use]
pub fn heading_rows(called: &str, part: &Part, cols: usize) -> usize {
    drawn_rows(&heading(called, part), cols, 0, 0)
}

/// `text`, a command an ask holds, as it goes on lines of its own (above
/// what the question asks, or under a line about the ask), in at most
/// `rows` rows `cols` wide: as written ([`shown`]), each line after the
/// indent, when it fits whole and no line of it wraps; else numbered
/// ([`numbered()`]), cut if need be, so a terminal wraps none of it to
/// start a row. A command is the model's: it may hold a line that would
/// wrap to read as a question of haest's, or its answer.
#[must_use]
pub fn command(text: &str, rows: usize, cols: usize, above: Above) -> Part {
    let plain = shown(text, rows, cols, INDENT, above);
    // Every line is after the indent, as measured: a line that wraps is
    // known.
    if plain.cut() || plain.rows > plain.lines {
        numbered(text, rows, cols, above)
    } else {
        plain
    }
}

/// `text`, a command an ask holds, as a host that cuts nothing draws it
/// under a line about the ask (haest-acp's, haest-gui's): [`command`],
/// whole, numbered where a line would wrap on [`ABOUT_COLS`], as haest-cli
/// draws it.
#[must_use]
pub fn whole_command(text: &str) -> Part {
    command(text, usize::MAX, ABOUT_COLS, Above::Nothing)
}

#[cfg(test)]
mod tests;
