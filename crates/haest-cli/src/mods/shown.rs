//! An ask's text as a terminal shows it: its padding counted and what could
//! hide part of it escaped ([`approval_preview`]), then cut to the rows a
//! screen holds ([`shown`]), so what is asked is always on it.
//!
//! The question takes its rows from the terminal it is asked on
//! ([`Screen::of_stderr`]). When it cuts an ask it draws it whole first
//! ([`Parts::whole`]), where the terminal's scrollback keeps it, so every
//! count in what fits says what it leaves out is shown above. A line about
//! an ask (the one that denies it, the one that says it waits, a
//! watcher's, the one for a call an ALWAYS let through), its command under
//! it, fits the smallest common screen, 80 by 24 ([`about`]), as it goes
//! to terminals of every size.

mod rows;

use haest::mods::{
    __private::text::{Previewed, allowed_always_shown, command_beside, command_under},
    ApprovalRequest, approval_preview,
};

use self::rows::{INDENT, drawn_rows, first_row_empty, head_end, tail_start};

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

    /// The rows an ask's parts take at most in the question on it: all but
    /// the TUI's pane (7 rows while it asks), a row to spare, and the row
    /// the `?` after the tool's name may push its last word to; on a screen
    /// too short for that, [`FEWEST`].
    const fn parts(self) -> usize {
        let rows = self.rows.saturating_sub(9);
        if rows < FEWEST { FEWEST } else { rows }
    }
}

/// The fewest rows an ask's parts take: one each for its tool's name, its
/// description and its command, which a cut may fill with its count alone.
const FEWEST: usize = 3;

/// The rows a tool's name, and a description beside a command of its own,
/// take at most; the command takes the rest.
#[derive(Clone, Copy)]
struct Caps {
    name: usize,
    beside: usize,
}

/// What fits a screen: a mod file's path, and a few lines of why it asks.
const FIT: Caps = Caps { name: 4, beside: 4 };

/// The rows an ask drawn whole above what fits takes at most: what a
/// terminal's scrollback keeps (tmux keeps 2000 lines unless told
/// otherwise), so a command megabytes long never floods it.
const ABOVE: usize = 500;

/// An ask drawn whole: up to 100 rows of its tool's name, and of a
/// description beside a command; the rest of [`ABOVE`] for the command.
const WHOLE: Caps = Caps {
    name: 100,
    beside: 100,
};

/// The rows a line about an ask gives its parts: what
/// [`Screen::SMALLEST`] has for the question's, less 3 for the line's own
/// words around them.
const ABOUT: usize = Screen::SMALLEST.parts() - 3;

/// The columns before an ask's tool name in the question: `Allow `.
const ALLOW: usize = 6;

/// The columns before an ask's tool name in a line about it: `Allowed `
/// at most.
const ABOUT_NAME: usize = 8;

/// One part of an ask (its tool's name, its description, its command) as
/// drawn: whole, or cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    /// What is drawn of it.
    pub(crate) text: String,
    /// It leaves something out.
    cut: bool,
    /// The rows it takes.
    rows: usize,
}

/// An ask's parts as drawn: the command it holds beside its description
/// ([`command_beside`]), its tool's name, and its description.
#[derive(Debug)]
pub(crate) struct Parts {
    pub(crate) command: Option<Part>,
    pub(crate) name: Part,
    pub(crate) what: Part,
}

impl Parts {
    /// `req` drawn whole, for above what fits `on`: [`ABOVE`] rows at most,
    /// a part longer than that cut too.
    pub(super) fn whole(req: &ApprovalRequest, on: Screen) -> Self {
        layout(req, on.cols, ABOVE, WHOLE, ALLOW, None)
    }

    /// What the question on `on` shows of `req`: its parts in the rows `on`
    /// has for them ([`Screen::parts`]), each count saying how much of what
    /// it leaves out is in `whole`, drawn above.
    pub(super) fn fit(req: &ApprovalRequest, on: Screen, whole: &Self) -> Self {
        layout(req, on.cols, on.parts(), FIT, ALLOW, Some(whole))
    }

    /// A part leaves something out.
    pub(super) fn cut(&self) -> bool {
        let command = self.command.as_ref().is_some_and(|c| c.cut);
        command || self.name.cut || self.what.cut
    }

    /// What is drawn of the command, when the ask holds one.
    fn command(&self) -> Option<Previewed> {
        self.command.as_ref().map(|c| Previewed::of(&c.text))
    }

    /// `line`, about the ask, with its command under it
    /// ([`command_under`]).
    pub(crate) fn under(&self, line: String) -> String {
        command_under(line, self.command().as_ref())
    }
}

/// `req`'s parts as a line about the ask shows them (the one that denies
/// it, the one that says it waits, a watcher's, the one for a call an
/// ALWAYS let through), its command under it ([`Parts::under`]): in
/// [`ABOUT`] rows of [`Screen::SMALLEST`], none of what they leave out
/// drawn anywhere.
pub(crate) fn about(req: &ApprovalRequest) -> Parts {
    layout(req, Screen::SMALLEST.cols, ABOUT, FIT, ABOUT_NAME, None)
}

/// The line for a call an earlier ALWAYS let through, its tool name,
/// description and command shown as [`about`] shows them.
pub(crate) fn allowed(req: &ApprovalRequest) -> String {
    let parts = about(req);
    let (tool, what) = (
        Previewed::of(&parts.name.text),
        Previewed::of(&parts.what.text),
    );
    allowed_always_shown(&tool, &what, parts.command().as_ref())
}

/// `req`'s parts in `rows` rows `cols` wide: its tool's name first (at most
/// `caps.name` rows, after `name_at` columns), then its description (at
/// most `caps.beside` rows beside a command), then its command in the rows
/// left. Each keeps a row for every part after it, so on a screen too
/// short for them a part may be its count alone. `above`: the ask drawn
/// whole above them, which their counts say.
fn layout(
    req: &ApprovalRequest,
    cols: usize,
    rows: usize,
    caps: Caps,
    name_at: usize,
    above: Option<&Parts>,
) -> Parts {
    let command = command_beside(&req.input_preview, &req.description);
    let (name_above, what_above, command_above) = match above {
        None => (Above::Nothing, Above::Nothing, Above::Nothing),
        Some(w) => (
            Above::of(&w.name),
            Above::of(&w.what),
            Above::of_any(&w.command),
        ),
    };
    // The rows kept for the parts after the name.
    let later = 1 + usize::from(command.is_some());
    let mut left = rows.max(later + 1);
    let name = shown(
        &req.tool_name,
        caps.name.min(left - later),
        cols,
        name_at,
        name_above,
    );
    left = left.saturating_sub(name.rows).max(later);
    let what_rows = match command {
        Some(_) => caps.beside.min(left - 1),
        None => left,
    };
    let what = shown(&req.description, what_rows, cols, INDENT, what_above);
    left = left.saturating_sub(what.rows).max(1);
    let command = command.map(|c| shown(c, left, cols, INDENT, command_above));
    Parts {
        command,
        name,
        what,
    }
}

/// How much of what a count leaves out is drawn above it.
#[derive(Clone, Copy)]
enum Above {
    /// None of it: nothing is drawn above.
    Nothing,
    /// All of it.
    Whole,
    /// Some of it: the part is cut there too.
    Part,
}

impl Above {
    /// How much of a part is drawn above, where it is drawn as `whole`.
    fn of(whole: &Part) -> Self {
        if whole.cut { Self::Part } else { Self::Whole }
    }

    /// As [`Above::of`], for a part an ask may not have.
    fn of_any(whole: &Option<Part>) -> Self {
        whole.as_ref().map_or(Self::Nothing, Self::of)
    }

    /// What a count says of it.
    fn said(self) -> &'static str {
        match self {
            Self::Nothing => "",
            Self::Whole => ", shown above",
            Self::Part => ", shown above in part",
        }
    }
}

/// `text`, a tool's name, a description or a command an ask holds, as a
/// terminal shows it: [`approval_preview`], cut to at most `rows` rows
/// `cols` wide, its first line after `first` columns and the rest after
/// the [`INDENT`] ([`rows::row_starts`]). A longer one keeps what fits of
/// its start in the larger half of the rows its count leaves, and of its
/// end in the rest, and says on a line of its own between them what it
/// leaves out ([`count`]). In fewer rows than its count takes, it is its
/// count alone.
fn shown(text: &str, rows: usize, cols: usize, first: usize, above: Above) -> Part {
    let text = approval_preview(text);
    let taken = drawn_rows(&text, cols, first);
    if taken <= rows {
        return Part {
            text,
            cut: false,
            rows: taken,
        };
    }
    // The count at its longest: what it says only shrinks as the cut does,
    // and a cut of whole lines takes two line ends at least.
    let (ends, chars) = sizes(&text);
    let at = first.max(INDENT);
    let counted = |whole| drawn_rows(&count(chars, ends, whole, above), cols, at);
    let longest = if ends > 1 {
        counted(true).max(counted(false))
    } else {
        counted(false)
    };
    let room = rows.saturating_sub(longest);
    // A first row its first word does not fit holds nothing of the start.
    let lost = usize::from(first_row_empty(&text, cols, first));
    let tail = room.saturating_sub(lost) / 2;
    let start = head_end(&text, room - tail, cols, first);
    let end = tail_start(&text, tail, cols).max(start);
    let hidden = &text[start..end];
    if hidden.is_empty() || hidden == "\n" {
        return Part {
            text,
            cut: false,
            rows: taken,
        };
    }
    let (ends, chars) = sizes(hidden);
    let whole = ends > 1 && hidden.starts_with('\n') && hidden.ends_with('\n');
    let said = count(chars, ends, whole, above);
    let pieces = [&text[..start], said.as_str(), &text[end..]];
    let drawn = pieces
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let rows = drawn_rows(&drawn, cols, first);
    Part {
        text: drawn,
        cut: true,
        rows,
    }
}

/// How many line ends `text` holds, and how many other characters.
fn sizes(text: &str) -> (usize, usize) {
    let ends = text.matches('\n').count();
    (ends, text.chars().count() - ends)
}

/// What a count says of a cut that leaves out `chars` characters and
/// `ends` line ends: `⟨2 more lines, 120061 characters⟩` when it is a cut
/// of whole lines (`whole`: it starts and ends at a line's end, so it
/// leaves out one line fewer than line ends), else
/// `⟨8931 more characters, 1 line end⟩`, the line ends at its edges
/// included, so a start that ends a line never reads as one the cut goes
/// on. Then how much of it is drawn above ([`Above`]).
fn count(chars: usize, ends: usize, whole: bool, above: Above) -> String {
    let said = if whole {
        format!(
            "{}, {}",
            more(ends.saturating_sub(1), "line"),
            of(chars, "character")
        )
    } else {
        format!("{}, {}", more(chars, "character"), of(ends, "line end"))
    };
    format!("⟨{said}{}⟩", above.said())
}

/// `n` more of `what`: `1 more line`, `412 more lines`.
fn more(n: usize, what: &str) -> String {
    format!("{n} more {what}{}", plural(n))
}

/// `n` of `what`: `1 character`, `0 line ends`.
fn of(n: usize, what: &str) -> String {
    format!("{n} {what}{}", plural(n))
}

/// What ends the word for `n` of a thing: nothing for 1, else `s`.
fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests;
