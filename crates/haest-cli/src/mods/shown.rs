//! An ask's text as a terminal shows it: its padding counted and what could
//! hide part of it escaped ([`approval_preview`]), then cut to the rows a
//! screen holds ([`shown`]), so what is asked is always on it.
//!
//! The question takes its rows from the terminal it is asked on
//! ([`Screen::of_stderr`]). When it cuts an ask it draws each part it cuts
//! whole first ([`Parts::above`]), where the terminal's scrollback keeps
//! it, under a heading of haest's own and in numbered rows haest wraps
//! itself ([`numbered`]), so nothing the ask holds can pass for a heading
//! or a question there. What fits numbers the start and the end it keeps
//! of such a part the same way, and its count says what it leaves out is
//! shown above. A line about an ask (the one that denies it, the one that
//! says it waits, a watcher's, the one for a call an ALWAYS let through),
//! its command under it, fits the smallest common screen, 80 by 24
//! ([`about`]), as it goes to terminals of every size. A command, which
//! the model writes, is numbered wherever a line of it would wrap
//! ([`drawn::command`]); a description, which haest or a mod writes, is
//! drawn as written, on lines of its own where it would wrap after
//! `Allow <tool>? ` ([`block`]). Either way no text an ask holds starts a
//! row.

#[cfg(doc)]
use haest::mods::approval_preview;
use haest::mods::{
    __private::{
        shown::{
            self as drawn, ABOUT_COLS, Above, INDENT, Part, block, cells, numbered, of, shown,
        },
        text::{Previewed, allowed_always_shown, command_beside, command_under},
    },
    ApprovalRequest,
};

/// The screen an ask is drawn on, in columns and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Screen {
    cols: usize,
    rows: usize,
}

impl Screen {
    /// The smallest common screen, 80 by 24.
    pub(crate) const SMALLEST: Self = Self::new(ABOUT_COLS, 24);

    /// A screen `cols` wide and `rows` tall; [`Self::SMALLEST`]'s size for
    /// what it does not say (0).
    pub(crate) const fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols: if cols == 0 { ABOUT_COLS } else { cols },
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
            Some(format!("{}\n{}", heading(called, whole), whole.text()))
        });
        cut.collect::<Vec<_>>().join("\n")
    }

    /// `line`, about the ask, with its command under it
    /// ([`command_under`]).
    pub(crate) fn under(&self, line: String) -> String {
        command_under(line, self.command.as_ref())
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
    let lines = of(whole.lines(), "line");
    if whole.cut() {
        format!("⟨the {called}, {lines}, cut⟩")
    } else {
        format!("⟨the whole {called}, {lines}⟩")
    }
}

/// How [`layout`] draws an ask's parts.
#[derive(Clone, Copy)]
enum How<'w> {
    /// As a line about the ask: cut, if need be, where they stand, and a
    /// command numbered where a line of it would wrap.
    About,
    /// Whole, above what fits: each in numbered rows ([`numbered`]).
    Whole,
    /// What fits, under `Parts` drawn whole: a description or a command
    /// that does not fit is cut in numbered rows, as it is numbered above,
    /// a command that wraps is numbered whole, and a description that
    /// would wrap after `Allow <tool>? ` goes on lines of its own
    /// ([`described`]).
    Fit(&'w Parts),
}

/// The line for a call an earlier ALWAYS let through, its tool name,
/// description and command shown as [`about`] shows them.
pub(crate) fn allowed(req: &ApprovalRequest) -> String {
    let parts = about(req);
    let (tool, what) = (
        Previewed::of(parts.name.text()),
        Previewed::of(parts.what.text()),
    );
    allowed_always_shown(&tool, &what, parts.command.as_ref())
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
    // The rows kept for the parts after the name.
    let later = 1 + usize::from(command.is_some());
    let mut left = rows.max(later + 1);
    let name_rows = caps.name.min(left - later);
    let name = match how {
        How::Whole => numbered(&req.tool_name, name_rows, cols, name_above),
        // A tool's name stays where it stands, after `Allow` or the line's
        // own words.
        _ => shown(&req.tool_name, name_rows, cols, name_at, name_above),
    };
    left = left.saturating_sub(name.rows()).max(later);
    let what_rows = match command {
        Some(_) => caps.beside.min(left - 1),
        None => left,
    };
    let description = &req.description;
    let what = match how {
        How::Whole => numbered(description, what_rows, cols, what_above),
        How::Fit(_) => described(description, what_rows, cols, &name, what_above),
        How::About => shown(description, what_rows, cols, INDENT, what_above),
    };
    left = left.saturating_sub(what.rows()).max(1);
    let command = command.map(|c| match how {
        How::Whole => numbered(c, left, cols, command_above),
        _ => drawn::command(c, left, cols, command_above),
    });
    Parts {
        command,
        name,
        what,
    }
}

/// `text`, an ask's description, as the question draws it after `name`,
/// its tool's name as drawn there, in at most `rows` rows `cols` wide:
/// as written on the row of `Allow <tool>? `, measured from where it
/// starts there, when its first line fits the rest of that row and no
/// line of it wraps; else on lines of its own under it, in rows haest
/// wraps after the indent ([`block`]), numbered when it is cut. haest or a
/// mod writes a description, so it keeps to its words; none of them starts
/// a row.
fn described(text: &str, rows: usize, cols: usize, name: &Part, above: Above) -> Part {
    // Where the description starts, when `Allow <tool>? ` takes one row.
    let one_row = name.rows() == 1 && name.lines() == 1 && !name.cut();
    let at = one_row.then(|| ALLOW + name.text().chars().map(cells).sum::<usize>() + 2);
    let inline = at.map(|at| shown(text, rows, cols, at, above));
    match inline {
        Some(inline) if !inline.cut() && inline.rows() == inline.lines() => inline,
        _ => block(text, rows, cols, above),
    }
}

#[cfg(test)]
mod tests;
