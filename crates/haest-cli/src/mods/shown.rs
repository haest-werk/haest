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
//! its command under it, is laid out for the terminal it is drawn on, as
//! wide as stderr's ([`Screen::of_stderr`]) and 80 columns at most, in the
//! rows the smallest common screen, 80 by 24, gives it ([`about`]).
//!
//! Only haest's own words start a row. A command, which the model writes,
//! is numbered wherever a line of it would wrap ([`drawn::command`]). A
//! tool's name, which the model may pick (a mod file's path names haest's
//! ask to load it), stays after `Allow ` only where it takes that one row
//! ([`named`]), and a description after `Allow <tool>? ` only where it
//! fits there ([`described`]); in a line about an ask each stands among
//! its words only where it fits its first row ([`About::name`],
//! [`About::what`]). Else each goes on lines of its own, as written, in
//! rows haest wraps after the indent ([`block`]).

#[cfg(doc)]
use haest::mods::approval_preview;
use haest::mods::{
    __private::{
        shown::{
            self as drawn, ABOUT_COLS, ALLOWED, About, Above, Part, block, columns, heading,
            heading_rows, numbered, shown, spare,
        },
        text::command_beside,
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

    /// Its width in columns.
    pub(crate) const fn cols(self) -> usize {
        self.cols
    }

    /// The rows an ask's parts take at most in the question on it, with
    /// what goes around a tool's name on lines of its own (its heading,
    /// and `Allow it?`): all but the TUI's pane (7 rows while it asks) and
    /// a row to spare; on a screen too short for that, [`FEWEST`].
    const fn parts(self) -> usize {
        let rows = self.rows.saturating_sub(8);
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

/// The rows a line about an ask gives its parts, and their headings: what
/// [`Screen::SMALLEST`] has for the question's, less 3 for the line's own
/// words around them.
const ABOUT: usize = Screen::SMALLEST.parts() - 3;

/// The columns before an ask's tool name in the question: `Allow `.
const ALLOW: usize = 6;

/// What the question asks when the tool's name goes on lines of its own
/// above it ([`named`]).
pub(super) const ALLOW_IT: &str = "Allow it?";

/// An ask's parts as drawn: the command it holds beside its description
/// ([`command_beside`]), its tool's name, and its description.
#[derive(Debug)]
pub(super) struct Parts {
    pub(super) command: Option<Part>,
    pub(super) name: Part,
    pub(super) what: Part,
}

impl Parts {
    /// `req` drawn whole, in numbered rows, for above what fits `on`:
    /// [`ABOVE`] rows at most, a part longer than that cut too.
    pub(super) fn whole(req: &ApprovalRequest, on: Screen) -> Self {
        layout(req, on.cols, ABOVE, WHOLE, How::Whole)
    }

    /// What the question on `on` shows of `req`: its parts in the rows `on`
    /// has for them ([`Screen::parts`]), a description or a command it cuts
    /// numbered as `whole` numbers it, each count saying how much of what
    /// it leaves out is in `whole`, drawn above.
    pub(super) fn fit(req: &ApprovalRequest, on: Screen, whole: &Self) -> Self {
        layout(req, on.cols, on.parts(), FIT, How::Fit(whole))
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
}

/// `line`, about `req` (the one that denies it, the one that says it
/// waits, a watcher's, the one for a call an ALWAYS let through), its
/// command under it, for a terminal `cols` wide: in [`ABOUT`] rows of
/// `cols` columns, [`ABOUT_COLS`] at most, none of what its parts leave
/// out drawn anywhere. Its tool's name and its description each stand
/// among its words where it fits its first row ([`About::name`],
/// [`About::what`]); else under it, on lines of its own, under a heading
/// ([`About::drawn`]). Laid out for a wider terminal than it is drawn on,
/// it would wrap there, and text the ask holds would start a row.
pub(crate) fn about(req: &ApprovalRequest, line: &About<'_>, cols: usize) -> String {
    let cols = cols.min(ABOUT_COLS);
    let parts = layout(req, cols, ABOUT, FIT, How::About(line));
    line.drawn(&parts.name, &parts.what, parts.command.as_ref())
}

/// The line for a call an earlier ALWAYS let through ([`ALLOWED`]), as
/// [`about`] draws it for a terminal `cols` wide.
pub(crate) fn allowed(req: &ApprovalRequest, cols: usize) -> String {
    about(req, &ALLOWED, cols)
}

/// How [`layout`] draws an ask's parts.
#[derive(Clone, Copy)]
enum How<'w> {
    /// As this line about the ask draws them: its tool's name and
    /// description among the line's words where each fits its first row,
    /// else under it in rows haest wraps after the indent ([`block`]), its
    /// command numbered where a line of it would wrap, each cut if need
    /// be.
    About(&'w About<'w>),
    /// Whole, above what fits: each in numbered rows ([`numbered`]).
    Whole,
    /// What fits, under `Parts` drawn whole: a description or a command
    /// that does not fit is cut in numbered rows, as it is numbered above,
    /// a command that wraps is numbered whole, and a tool's name that would
    /// wrap after `Allow ` ([`named`]), or a description after
    /// `Allow <tool>? ` ([`described`]), goes on lines of its own.
    Fit(&'w Parts),
}

/// `req`'s parts in `rows` rows `cols` wide: its tool's name first (at most
/// `caps.name` rows), then its description (at most `caps.beside` rows
/// beside a command), then its command in the rows left. A heading over a
/// part on lines of its own takes its rows ([`heading_rows`]) from them
/// too, and so does `Allow it?` in the question. Each keeps a row for
/// every part after it, so on a screen too short for them a part may be
/// its count alone. `how`: under a line about the ask, whole, or what fits
/// under the ask drawn whole, which its counts say.
fn layout(req: &ApprovalRequest, cols: usize, rows: usize, caps: Caps, how: How<'_>) -> Parts {
    let command = command_beside(&req.input_preview, &req.description);
    let (name_above, what_above, command_above) = match how {
        How::About(_) => (Above::Nothing, Above::Nothing, Above::Nothing),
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
    let tool = &req.tool_name;
    let name = match how {
        How::Whole => numbered(tool, name_rows, cols, name_above),
        How::Fit(_) => named(tool, name_rows, cols, name_above),
        How::About(line) => line
            .name(tool, cols)
            .unwrap_or_else(|| block(tool, name_rows, cols, name_above)),
    };
    // A name on lines of its own takes its heading's rows more, and in
    // the question the row `Allow it?` asks on.
    let more = match how {
        _ if !name.own_rows() => 0,
        How::Whole => 0,
        How::Fit(_) => heading_rows("tool name", &name, cols) + 1,
        How::About(_) => heading_rows("tool name", &name, cols),
    };
    left = left.saturating_sub(name.rows() + more).max(later);
    let what_rows = match command {
        Some(_) => caps.beside.min(left - 1),
        None => left,
    };
    let description = &req.description;
    // A description under a line about the ask takes its heading's rows
    // of its own.
    let (what, more) = match how {
        How::Whole => (numbered(description, what_rows, cols, what_above), 0),
        How::Fit(_) => (
            described(description, what_rows, cols, &name, what_above),
            0,
        ),
        How::About(line) => match line.what(&name, description, cols) {
            Some(what) => (what, 0),
            None => headed("description", what_rows, cols, |rows| {
                block(description, rows, cols, what_above)
            }),
        },
    };
    left = left.saturating_sub(what.rows() + more).max(1);
    // Under a line about the ask with a part on lines of its own, the
    // command goes under a heading too ([`About::drawn`]).
    let under = name.own_rows() || what.own_rows();
    let command = command.map(|c| match how {
        How::Whole => numbered(c, left, cols, command_above),
        How::About(_) if under => {
            let draw = |rows| drawn::command(c, rows, cols, command_above);
            headed("command", left, cols, draw).0
        }
        _ => drawn::command(c, left, cols, command_above),
    });
    Parts {
        command,
        name,
        what,
    }
}

/// A part on lines of its own under its heading, `called`, in at most
/// `rows` rows `cols` wide, heading and all: the part `draw` draws in the
/// rows its heading leaves, and the rows its heading takes. A heading
/// takes one row, or more on a screen narrower than it ([`heading_rows`]);
/// cut, it is shorter than whole, so the part drawn again in the rows a
/// longer one leaves never has a heading that takes more.
fn headed(called: &str, rows: usize, cols: usize, draw: impl Fn(usize) -> Part) -> (Part, usize) {
    let part = draw(rows.saturating_sub(1).max(1));
    let taken = heading_rows(called, &part, cols);
    if taken <= 1 {
        return (part, taken);
    }
    let part = draw(rows.saturating_sub(taken).max(1));
    let taken = heading_rows(called, &part, cols);
    (part, taken)
}

/// `text`, an ask's tool name, as the question draws it, in at most `rows`
/// rows `cols` wide: after `Allow `, as written, where it takes that one
/// row, of one line, whole ([`Part::one_row`]), and leaves its last column
/// to the `?` ([`spare`]); else on lines of its own above [`ALLOW_IT`],
/// under a heading of haest's, in rows haest wraps after the indent
/// ([`block`]), numbered when it is cut. The model may pick a tool's name
/// (a mod file's path names haest's ask to load it), so none of it starts
/// a row.
fn named(text: &str, rows: usize, cols: usize, above: Above) -> Part {
    let inline = shown(text, rows, spare(cols), ALLOW, above);
    if inline.one_row() {
        inline
    } else {
        block(text, rows, cols, above)
    }
}

/// `text`, an ask's description, as the question draws it after `name`,
/// its tool's name as drawn there ([`named`]), in at most `rows` rows
/// `cols` wide: as written on the row that asks, measured from where it
/// starts there (after `Allow <tool>? `, or [`ALLOW_IT`]), when its first
/// line fits the rest of that row and no line of it wraps; else on lines
/// of its own under it, in rows haest wraps after the indent ([`block`]),
/// numbered when it is cut. Either way none of it starts a row.
fn described(text: &str, rows: usize, cols: usize, name: &Part, above: Above) -> Part {
    let at = if name.own_rows() {
        columns(ALLOW_IT) + 1
    } else {
        ALLOW + columns(name.text()) + 2
    };
    let inline = shown(text, rows, cols, at, above);
    if !inline.cut() && inline.rows() == inline.lines() {
        inline
    } else {
        block(text, rows, cols, above)
    }
}

#[cfg(test)]
mod tests;
