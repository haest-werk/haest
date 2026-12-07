//! An approval asked on the terminal: the command as it runs, with nothing in
//! it that can hide part of it and cut to fit the screen ([`parts`]), then
//! what is asked, last.

use haest::{mods::ApprovalRequest, wire::AskKind};

use super::shown::{Screen, parts};
use crate::render::Asked;

/// A command longer than this many characters is counted where it is asked.
const LONG: usize = 500;

/// The command, then what is asked, last, right above the answer: the screen
/// `on` always shows what is asked, and how much command is above it.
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
/// `Allow <tool>? <what>`, each cut to its share of the screen
/// ([`parts`]), since a mod writes all three and each may hold the
/// command: what is asked, its start and its end, is on the screen however
/// long they are. Its last line says how much of it is above, when that is
/// more than one short line.
fn asked(req: &ApprovalRequest, on: Screen) -> String {
    let (command, name, what) = parts(req, on);
    let asked = format!("Allow {name}? {what}");
    let whole = match &command {
        Some(command) => format!("{command}\n{asked}"),
        None => asked.clone(),
    };
    let above = whole.rsplit_once('\n').map_or("", |(above, _)| above);
    let (lines, chars) = (above.lines().count(), above.chars().count());
    let said = match (lines, chars > LONG) {
        (..=1, false) => String::new(),
        (..=1, true) => format!(" (1 line, {chars} characters above)"),
        (n, false) => format!(" ({n} lines above)"),
        (n, true) => format!(" ({n} lines, {chars} characters above)"),
    };
    let asked = format!("{}{said}", indented(&asked));
    match command {
        Some(command) => format!("  {}\n{asked}", indented(&command)),
        None => asked,
    }
}

/// `text` with each line after its first indented under it.
fn indented(text: &str) -> String {
    text.replace('\n', "\n  ")
}

#[cfg(test)]
mod tests;
