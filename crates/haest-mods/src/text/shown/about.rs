//! A line about an ask (the one that denies it, the one that says it
//! waits, a watcher's, the one for a call an ALWAYS let through): haest's
//! words, the ask's tool name and description among them where they fit
//! its first row, else under it on lines of their own ([`About`]).

use std::fmt::Write as _;

use super::{Above, Part, heading, rows::columns, shown};
use crate::text::command_under;

/// The words of a line about an ask, around its tool's name and its
/// description: `Denied `, `: ` and ` -- approval needed …` in
/// `Denied Bash: tidy up -- approval needed …`. haest's words start the
/// line, so no text an ask holds stands at its start. `tail`, and `mid`
/// but its last `: `, start with a space or are empty: the part before
/// them, which leaves them a column ([`spare`]), keeps its last word on
/// its row.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    /// Before the tool's name.
    pub lead: &'a str,
    /// Between the tool's name and the description.
    pub mid: &'a str,
    /// After the description.
    pub tail: &'a str,
}

/// The line for a call an earlier ALWAYS let through:
/// `Allowed Bash (always): tidy up`.
pub const ALLOWED: About<'static> = About {
    lead: "Allowed ",
    mid: " (always): ",
    tail: "",
};

impl About<'_> {
    /// `name`, an ask's tool name, where it stands on this line's first
    /// row on a screen `cols` wide, measured from there ([`shown`]), when
    /// it takes that one row, of one line, whole ([`Part::one_row`]), and
    /// leaves the row's last column to the character of haest's after it.
    /// One that would wrap there, or holds a line end, or would be cut,
    /// would start a row with text the ask holds (the model picks a mod
    /// file's path, which names haest's ask to load it): it goes under the
    /// line, on lines of its own ([`Self::drawn`]). So would one that ended
    /// on the last column: the TUI's pane breaks a row too wide for the
    /// `:` or the space after it after its last space, and its last word
    /// would start the next row.
    #[must_use]
    pub fn name(&self, name: &str, cols: usize) -> Option<Part> {
        let name = shown(name, 1, spare(cols), columns(self.lead), Above::Nothing);
        name.one_row().then_some(name)
    }

    /// `what`, an ask's description, after `name` on this line's first
    /// row, as [`Self::name`] measures a name: none when `name` is on
    /// lines of its own, or when `what` would wrap there, hold a line end,
    /// be cut, or end on the row's last column.
    #[must_use]
    pub fn what(&self, name: &Part, what: &str, cols: usize) -> Option<Part> {
        if name.own_rows() {
            return None;
        }
        let at = columns(self.lead) + columns(name.text()) + columns(self.mid);
        let what = shown(what, 1, spare(cols), at, Above::Nothing);
        what.one_row().then_some(what)
    }

    /// This line about an ask whose tool name, description and command
    /// are drawn as `name`, `what` and `command`: the name and the
    /// description each where it stands among the line's words, on its
    /// first row ([`Self::name`], [`Self::what`]), or on lines of its own
    /// under the line, the name first, each under a heading of haest's
    /// ([`heading`]). `Denied Bash: tidy up -- …`; with the description
    /// under it, or none, `Denied Bash -- …`; with both under it,
    /// `Denied what is below -- …`. The command goes on lines of its own
    /// right under the line when nothing else does ([`command_under`]),
    /// else last, under a heading of its own too, so no part under the
    /// line reads as another's. Only haest's words start a row.
    #[must_use]
    pub fn drawn(&self, name: &Part, what: &Part, command: Option<&Part>) -> String {
        let Self { lead, mid, tail } = self;
        // `mid`'s words but the colon that leads to the description:
        // ` (always)` of ` (always): `.
        let said = mid.trim_end().trim_end_matches(':');
        let (mut line, mut under) = match (name.own_rows(), what.own_rows()) {
            // No description: `Denied Bash -- …`, as with one under it.
            // `Denied Bash:  -- …` would put `:` after the name before a
            // space, and the one column the name leaves holds `:` alone.
            (false, false) if what.text().is_empty() => {
                (format!("{lead}{}{said}{tail}", name.text()), vec![])
            }
            (false, false) => {
                let line = format!("{lead}{}{mid}{}{tail}", name.text(), what.text());
                (line, vec![])
            }
            (false, true) => {
                let line = format!("{lead}{}{said}{tail}", name.text());
                (line, vec![("description", what)])
            }
            (true, _) => {
                let line = format!("{lead}what is below{said}{tail}");
                (line, vec![("tool name", name), ("description", what)])
            }
        };
        if under.is_empty() {
            return command_under(line, command);
        }
        under.extend(command.map(|command| ("command", command)));
        for (called, part) in under {
            let _ = write!(line, "\n{}\n{}", heading(called, part), part.own_lines());
        }
        line
    }
}

/// The columns of a row `cols` wide that text an ask holds may fill where
/// a character of haest's follows it on that row: all but the last, which
/// that character takes. A part that filled the row would leave the
/// character to start the next, and the TUI's pane, which breaks a row too
/// wide after its last space, would take the part's last word with it.
#[must_use]
pub fn spare(cols: usize) -> usize {
    cols.saturating_sub(1)
}
