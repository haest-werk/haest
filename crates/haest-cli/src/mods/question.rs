//! An approval asked on the terminal: the command as it runs, with nothing in
//! it that can hide part of it and cut to fit the screen ([`Parts`]), then
//! what is asked, last.

use haest::{mods::ApprovalRequest, wire::AskKind};

use super::shown::{Parts, Screen};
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
/// the command. The human approves what runs, all of it, so each part of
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

/// `parts` as the question draws them: the command indented, then
/// `Allow <tool>? <what>`, each line after the first indented under it. A
/// numbered part goes on lines of its own, as numbered: the command above
/// `Allow`, the description under `Allow <tool>?`.
fn drawn(parts: &Parts) -> String {
    let (name, what) = (&parts.name.text, &parts.what);
    let asked = if what.is_numbered() {
        format!("{}\n{}", indented(&format!("Allow {name}?")), what.text)
    } else {
        indented(&format!("Allow {name}? {}", what.text))
    };
    match &parts.command {
        Some(command) if command.is_numbered() => format!("{}\n{asked}", command.text),
        Some(command) => format!("  {}\n{asked}", indented(&command.text)),
        None => asked,
    }
}

/// `text` with each line after its first indented under it.
fn indented(text: &str) -> String {
    text.replace('\n', "\n  ")
}

#[cfg(test)]
mod tests;
