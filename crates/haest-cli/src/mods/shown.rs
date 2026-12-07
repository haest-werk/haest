//! An ask's text as a terminal shows it: its padding counted and what could
//! hide part of it escaped ([`approval_preview`]), then cut to the rows a
//! screen holds ([`shown`]), so what is asked is always on it.
//!
//! The question takes its rows from the terminal it is asked on
//! ([`Screen::of_stderr`]). When it cuts an ask it draws each part it cuts
//! whole first ([`Parts::above`]), where the terminal's scrollback keeps
//! it, under a heading of haest's own and in numbered rows haest wraps
//! itself ([`numbered()`]), so nothing the ask holds can pass for a heading
//! or a question there. What fits numbers the start and the end it keeps
//! of such a part the same way, and its count says what it leaves out is
//! shown above. A line about an ask (the one that denies it, the one that
//! says it waits, a watcher's, the one for a call an ALWAYS let through),
//! its command under it, fits the smallest common screen, 80 by 24
//! ([`about`]), as it goes to terminals of every size.

mod count;
mod numbered;
mod rows;

use haest::mods::{
    __private::text::{Previewed, allowed_always_shown, command_beside, command_under},
    ApprovalRequest, approval_preview,
};

use self::{
    count::{Above, Left, count, of},
    numbered::numbered,
    rows::{INDENT, drawn_rows, first_row_empty, head_end, tail_start},
};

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

/// What ends a numbered row's gutter, between its line's number and its
/// text: `  12 │ rm -rf ./build`.
pub(crate) const BAR: &str = " │ ";

/// One part of an ask (its tool's name, its description, its command) as
/// drawn: whole, or cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    /// What is drawn of it.
    pub(crate) text: String,
    /// What it leaves out, when it is cut.
    left: Option<Left>,
    /// The rows it takes.
    rows: usize,
    /// The lines of the whole text, as [`approval_preview`] draws it.
    lines: usize,
    /// It is drawn in numbered rows ([`numbered()`]).
    numbered: bool,
}

impl Part {
    /// It leaves something out.
    pub(crate) fn cut(&self) -> bool {
        self.left.is_some()
    }

    /// It is drawn in numbered rows, each line's first row after its
    /// number ([`numbered()`]), so it goes on lines of its own.
    pub(crate) fn is_numbered(&self) -> bool {
        self.numbered
    }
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
    /// `req` drawn whole, in numbered rows, for above what fits `on`:
    /// [`ABOVE`] rows at most, a part longer than that cut too.
    pub(super) fn whole(req: &ApprovalRequest, on: Screen) -> Self {
        layout(req, on.cols, ABOVE, WHOLE, ALLOW, How::Whole)
    }

    /// What the question on `on` shows of `req`: its parts in the rows `on`
    /// has for them ([`Screen::parts`]), a description or a command it cuts
    /// numbered as `whole` numbers it, each count saying how much of what
    /// it leaves out is in `whole`, drawn above.
    pub(super) fn fit(req: &ApprovalRequest, on: Screen, whole: &Self) -> Self {
        layout(req, on.cols, on.parts(), FIT, ALLOW, How::Fit(whole))
    }

    /// A part leaves something out.
    pub(super) fn cut(&self) -> bool {
        let command = self.command.as_ref().is_some_and(Part::cut);
        command || self.name.cut() || self.what.cut()
    }

    /// What is drawn of these parts, `req` drawn whole, above `fit`: each
    /// part `fit` cuts, under a heading of haest's own that names it and
    /// how many lines it has, in its numbered rows.
    pub(super) fn above(&self, fit: &Self) -> String {
        let parts = [
            ("command", self.command.as_ref(), fit.command.as_ref()),
            ("tool name", Some(&self.name), Some(&fit.name)),
            ("description", Some(&self.what), Some(&fit.what)),
        ];
        let cut = parts.into_iter().filter_map(|(called, whole, fit)| {
            let whole = whole.filter(|_| fit.is_some_and(Part::cut))?;
            Some(format!("{}\n{}", heading(called, whole), whole.text))
        });
        cut.collect::<Vec<_>>().join("\n")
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
    layout(
        req,
        Screen::SMALLEST.cols,
        ABOUT,
        FIT,
        ABOUT_NAME,
        How::About,
    )
}

/// The heading of `whole`, the part `called` drawn whole above what fits:
/// `⟨the whole command, 18 lines⟩`, or, cut at [`ABOVE`],
/// `⟨the command, 9000 lines, cut⟩`.
fn heading(called: &str, whole: &Part) -> String {
    let lines = of(whole.lines, "line");
    if whole.cut() {
        format!("⟨the {called}, {lines}, cut⟩")
    } else {
        format!("⟨the whole {called}, {lines}⟩")
    }
}

/// How [`layout`] draws an ask's parts.
#[derive(Clone, Copy)]
enum How<'w> {
    /// As a line about the ask: cut, if need be, where they stand.
    About,
    /// Whole, above what fits: each in numbered rows ([`numbered()`]).
    Whole,
    /// What fits, under `Parts` drawn whole: a description or a command
    /// that does not fit is cut in numbered rows, as it is numbered above,
    /// and a command that wraps is numbered whole.
    Fit(&'w Parts),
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
/// short for them a part may be its count alone. `how`: as a line about
/// the ask, whole, or what fits under the ask drawn whole, which its
/// counts say.
fn layout(
    req: &ApprovalRequest,
    cols: usize,
    rows: usize,
    caps: Caps,
    name_at: usize,
    how: How<'_>,
) -> Parts {
    let command = command_beside(&req.input_preview, &req.description);
    let (name_above, what_above, command_above) = match how {
        How::About => (Above::Nothing, Above::Nothing, Above::Nothing),
        How::Whole => (Above::Nowhere, Above::Nowhere, Above::Nowhere),
        How::Fit(w) => (
            Above::of(&w.name),
            Above::of(&w.what),
            Above::of_any(w.command.as_ref()),
        ),
    };
    // A part as `how` draws it. What fits numbers a part `numbers` says
    // to, drawn plain: a cut description or command (they go on lines of
    // their own), and a command that wraps, so a terminal wraps none of
    // it to start a row. A tool's name stays where it stands, after
    // `Allow`.
    let part = |text: &str, rows, first, above, numbers: fn(&Part) -> bool| match how {
        How::Whole => numbered(text, rows, cols, above),
        How::Fit(_) => {
            let plain = shown(text, rows, cols, first, above);
            if numbers(&plain) {
                numbered(text, rows, cols, above)
            } else {
                plain
            }
        }
        How::About => shown(text, rows, cols, first, above),
    };
    // The rows kept for the parts after the name.
    let later = 1 + usize::from(command.is_some());
    let mut left = rows.max(later + 1);
    let name_rows = caps.name.min(left - later);
    let name = part(&req.tool_name, name_rows, name_at, name_above, |_| false);
    left = left.saturating_sub(name.rows).max(later);
    let what_rows = match command {
        Some(_) => caps.beside.min(left - 1),
        None => left,
    };
    let what = part(&req.description, what_rows, INDENT, what_above, Part::cut);
    left = left.saturating_sub(what.rows).max(1);
    // Every line of the command is drawn after the indent, as measured,
    // so a line that wraps is known.
    let wraps = |command: &Part| command.cut() || command.rows > command.lines;
    let command = command.map(|c| part(c, left, INDENT, command_above, wraps));
    Parts {
        command,
        name,
        what,
    }
}

/// `text`, a tool's name, a description or a command an ask holds, as a
/// terminal shows it: [`approval_preview`], cut to at most `rows` rows
/// `cols` wide, its first line after `first` columns and the rest after
/// the [`INDENT`] ([`rows::row_starts`]). A longer one keeps what fits of
/// its start in the larger half of the rows its count leaves, and of its
/// end in the rest, and says on a line of its own between them what it
/// leaves out ([`count()`]). In fewer rows than its count takes, it is its
/// count alone.
fn shown(text: &str, rows: usize, cols: usize, first: usize, above: Above) -> Part {
    let text = approval_preview(text);
    let lines = text.matches('\n').count() + 1;
    let taken = drawn_rows(&text, cols, first, INDENT);
    let whole = |text: String| Part {
        text,
        left: None,
        rows: taken,
        lines,
        numbered: false,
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
        numbered: false,
    }
}

#[cfg(test)]
mod tests;
