//! An approval asked on the terminal: the command as it runs, with nothing in
//! it that can hide part of it ([`approval_text`]), then what is asked, last.

use std::sync::LazyLock;

use haest::mods::{ApprovalRequest, approval_text};

use crate::render::{Asked, Kind};

/// A command longer than this many characters is counted where it is asked.
const LONG: usize = 500;

/// The command, then what is asked, last, right above the answer: the screen
/// always shows what is asked, and how much command is above it.
pub(super) fn question(req: &ApprovalRequest) -> String {
    format!("{}\n[y]es / [a]lways / [N]o: ", asked(req))
}

/// What the terminal's status says while [`question`] waits: an approval,
/// naming the tool whose call it holds up. Never its description or
/// preview, which may hold the command (a mod writes them); nor its tool
/// name when it holds up no call, which may be a file's path.
pub(super) fn waits(req: &ApprovalRequest) -> Asked {
    Asked {
        kind: Kind::Permission,
        tool: req.tool_use_id.is_some().then(|| req.tool_name.clone()),
    }
}

/// What [`question`] asks, without the answers it takes: the command (when
/// the call has one beside its description), then `Allow <tool>? <what>`.
/// `haest attach` asks it too, answered on the prompt's next line.
pub(crate) fn asked(req: &ApprovalRequest) -> String {
    let asked = format!(
        "Allow {}? {}",
        shown(&req.tool_name),
        shown(&req.description)
    );
    let preview = req.input_preview.trim();
    if preview.is_empty() || preview == req.description.trim() {
        return asked;
    }
    let counted = squeezed(preview);
    let command = approval_text(&counted);
    let (lines, chars) = (command.lines().count(), command.chars().count());
    let above = match (lines, chars > LONG) {
        (1, false) => String::new(),
        (1, true) => format!(" (1 line, {chars} characters above)"),
        (n, false) => format!(" ({n} lines above)"),
        (n, true) => format!(" ({n} lines, {chars} characters above)"),
    };
    let command = command.replace('\n', "\n  ");
    format!("  {command}\n{asked}{above}")
}

/// `text` as the terminal shows it, each further line indented under the
/// first.
fn shown(text: &str) -> String {
    approval_text(text).replace('\n', "\n  ")
}

/// Spaces and tabs: what pads a command.
fn pads(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// `text` with its padding counted instead of drawn, so no padding can push
/// the rest of a command off the screen: more than 2 blank lines in a row as
/// one `⟨n blank lines⟩` line, and more than 8 spaces or tabs in a row as
/// `⟨n spaces⟩`. Bash does not care how much space separates its words, and
/// inside quotes the count says exactly what is there.
fn squeezed(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut blank: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if line.chars().all(pads) {
            blank.push(line);
            continue;
        }
        blank_lines(&mut out, &mut blank);
        out.push(counted_padding(line));
    }
    blank_lines(&mut out, &mut blank);
    out.join("\n")
}

/// A run of blank lines into `out`, as it is or counted.
fn blank_lines(out: &mut Vec<String>, run: &mut Vec<&str>) {
    if run.len() > 2 {
        out.push(format!("⟨{} blank lines⟩", run.len()));
    } else {
        out.extend(run.iter().map(|l| counted_padding(l)));
    }
    run.clear();
}

/// A line's indentation up to this many columns is drawn as it is: a
/// script's nesting reads as written, and no more than a row of it can stand
/// before a line.
const INDENT: usize = 40;

/// A tab's width as the question draws it ([`approval_text`]'s `⟨tab⟩`).
static TAB: LazyLock<usize> = LazyLock::new(|| approval_text("\t").chars().count());

/// `line` with its indentation past [`INDENT`] columns, and each run of more
/// than 8 spaces or tabs inside it, counted.
fn counted_padding(line: &str) -> String {
    let body = line.trim_start_matches(pads);
    let indent = &line[..line.len() - body.len()];
    let width: usize = indent
        .chars()
        .map(|c| if c == '\t' { *TAB } else { 1 })
        .sum();
    let mut out = if width <= INDENT {
        indent.to_owned()
    } else {
        counted(indent)
    };
    let mut run = String::new();
    for c in body.chars() {
        if pads(c) {
            run.push(c);
        } else {
            out.push_str(&counted(&run));
            run.clear();
            out.push(c);
        }
    }
    out + &counted(&run)
}

/// A run of spaces and tabs: as it is up to 8, counted past that.
fn counted(run: &str) -> String {
    let n = run.chars().count();
    if n <= 8 {
        run.to_owned()
    } else if !run.contains('\t') {
        format!("⟨{n} spaces⟩")
    } else if !run.contains(' ') {
        format!("⟨{n} tabs⟩")
    } else {
        format!("⟨{n} spaces and tabs⟩")
    }
}

#[cfg(test)]
mod tests;
