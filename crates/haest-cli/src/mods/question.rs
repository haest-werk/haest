//! An approval asked on the terminal: the command as it runs, with nothing in
//! it that can hide part of it and cut to fit the screen ([`Parts`]), then
//! what is asked, last.

use std::borrow::Cow;

use haest::{
    mods::{
        __private::shown::{INDENT, Part, heading},
        ApprovalRequest,
    },
    wire::AskKind,
};

use super::shown::{ALLOW_IT, Parts, Screen};
use crate::render::Asked;

/// The command, then what is asked, last, right above the answer: the screen
/// `on` always shows what is asked, the command's start and its end.
pub(super) fn question(req: &ApprovalRequest, on: Screen) -> String {
    format!("{}\n[y]es / [a]lways / [N]o: ", asked(req, on))
}

/// What the terminal's status says while [`question`] waits: an approval,
/// naming the tool whose call it holds up. Never its description or
/// preview, which may hold the command (a mod writes them); nor its tool
/// name when it holds up no call, which may be a file's path.
pub(super) fn waits(req: &ApprovalRequest) -> Asked {
    Asked {
        kind: AskKind::Permission,
        tool: req.tool_use_id.is_some().then(|| req.tool_name.clone()),
    }
}

/// What [`question`] asks on `on`, without the answers it takes: the
/// command (when the call has one beside its description), then
/// `Allow <tool>? <what>`, since a mod writes all three and each may hold
/// the command (and the model may pick the tool's name: a mod file's
/// path names haest's ask to load it). The human approves what runs, all of it, so each part of
/// an ask too long for `on` is drawn whole first ([`Parts::above`]), where
/// the scrollback keeps it, in numbered rows under a heading of haest's
/// own, then cut to fit ([`Parts::fit`]), each count saying what it leaves
/// out is shown above: what is asked, its start and its end are on the
/// screen however long they are.
fn asked(req: &ApprovalRequest, on: Screen) -> String {
    let whole = Parts::whole(req, on);
    let fit = Parts::fit(req, on, &whole);
    if fit.cut() {
        format!("{}\n{}", whole.above(&fit), drawn(&fit))
    } else {
        drawn(&fit)
    }
}

/// `parts` as the question draws them: the command on lines of its own
/// (indented, or in its own rows), then `Allow <tool>? <what>`, each line
/// after the first indented under it. A tool's name in rows of its own
/// goes above, under its heading, and [`ALLOW_IT`] asks; a description in
/// rows of its own (numbered, or after the indent) goes under what asks.
fn drawn(parts: &Parts) -> String {
    let (name, what) = (&parts.name, &parts.what);
    let mut drawn: Vec<Cow<'_, str>> = parts.command.iter().map(Part::own_lines).collect();
    let allow = if name.own_rows() {
        drawn.extend([heading("tool name", name).into(), name.own_lines()]);
        ALLOW_IT.to_owned()
    } else {
        format!("Allow {}?", name.text())
    };
    drawn.push(if what.own_rows() {
        format!("{allow}\n{}", what.text()).into()
    } else if what.text().is_empty() {
        // No space after the `?`: past the row's last column it would
        // start the next row, and the pane takes the name's last word
        // with it.
        allow.into()
    } else {
        indented(&format!("{allow} {}", what.text())).into()
    });
    drawn.join("\n")
}

/// `text` with each line after its first indented under it, by the
/// [`INDENT`] an ask's rows are measured after.
fn indented(text: &str) -> String {
    text.replace('\n', &format!("\n{}", " ".repeat(INDENT)))
}

#[cfg(test)]
mod tests;
