//! The banner the conversation opens with, as Claude Code's: haest's name
//! in bold and its version, then on short rows of their own the model with
//! its effort and the workspace, where haest works and on which branch, and
//! how to get help or leave (PLAN D85). The session's id is not in it: the
//! quit says how to resume (`repl.rs`).
//!
//! Left of the text stands haest's mascot ([`mascot`], PLAN D87), and the
//! banner is two columns: the mascot, a gap, then the text, each of its
//! rows folded inside that column ([`BREAKS`]), so a long path or model
//! never runs back under the mascot. Text taller than the mascot goes on
//! below it, a mascot taller than the text has the text centered beside
//! it. Where the text's column would be narrower than [`TEXT_MIN`], or
//! styles do not show (a pipe), there is no mascot and the text takes the
//! width.

mod mascot;

use std::io::Write;

use haest::{Effort, core::WorkspaceMode};

pub(crate) use self::mascot::Mascot;
use super::{Renderer, tool::Block};
use crate::{
    markdown::{Break, DIM, Line, Modifier, Span, Style, one_line, wrap},
    palette,
};

/// Where a banner row breaks, before it cuts a name: between its parts
/// (the model, its effort, the workspace), then after a part's `word: `
/// (`sandbox:`, what it means on the next row), then at a space, then
/// after a path's `/`, so a path keeps its `(branch)` whole where it fits
/// a row.
const BREAKS: &[Break] = &[
    Break::Between(" · "),
    Break::After(": "),
    Break::Between(" "),
    Break::After("/"),
];

/// What the banner says of the conversation.
#[derive(Debug, Clone)]
pub(crate) struct Welcome {
    /// `provider:model`.
    pub(crate) model: String,
    /// The reasoning effort's word; None: the model's own default.
    pub(crate) effort: Option<String>,
    /// Where its edits go: kept in the sandbox, or on the disk.
    pub(crate) workspace: WorkspaceMode,
    /// Messages a resumed conversation brought back.
    pub(crate) restored: usize,
    /// The mascot beside it.
    pub(crate) mascot: Mascot,
}

/// What the banner's last row says.
const HINT: &str = "/help for commands · Ctrl+D to quit";

/// The columns between the mascot and the text.
const GAP: usize = 2;

/// The text's column is never narrower than this beside the mascot: a
/// terminal too narrow for both drops the mascot.
const TEXT_MIN: usize = 24;

impl<O: Write, E: Write> Renderer<O, E> {
    /// The banner, a block of its own. The TUI's rows learn from it whether
    /// the edits stay in a sandbox: the banner scrolls away, they stay.
    pub(crate) fn banner(&mut self, welcome: &Welcome) {
        if self.json {
            return;
        }
        let sandbox = welcome.workspace == WorkspaceMode::Sandbox;
        if self.pane_rows.set_sandbox(sandbox)
            && let Some(pane) = &self.pane
        {
            pane.status(&self.pane_rows);
        }
        let text = text_rows(welcome, self.place.as_ref().map(crate::place::Place::line));
        // Under `NO_COLOR` its silhouette: drawn in its colors, a cell
        // holding two of them would lose one half once colors are stripped.
        let palette = palette::current();
        let look = (!self.no_color).then_some(&*palette);
        let art = self.color.then(|| welcome.mascot.rows(look));
        let mascot = art.as_deref().map(|rows| (rows, welcome.mascot.width()));
        // Where styles do not show (a log), no width is known to fold at.
        let width = if self.color {
            (self.columns)().saturating_sub(1)
        } else {
            usize::MAX
        };
        let mut rows = vec![Line::default()];
        rows.extend(beside(mascot, &text, width));
        self.put_block(Block { rows, whole: None });
    }
}

/// The banner's text, a [`Line`] for each of its rows: at `place` when it
/// is known.
fn text_rows(welcome: &Welcome, place: Option<String>) -> Vec<Line> {
    let dim = |text: String| Line::from(vec![Span::styled(text, DIM)]);
    let name = Line::from(vec![
        Span::styled("haest", Style::of(Modifier::BOLD)),
        Span::styled(format!(" {}", env!("CARGO_PKG_VERSION")), DIM),
    ]);
    // From `--model`, a variable or a file: shown, never acted on.
    let mut model = vec![one_line(&welcome.model)];
    model.extend(welcome.effort.as_deref().map(|e| effort(&one_line(e))));
    model.push(workspace(welcome.workspace));
    if welcome.restored > 0 {
        let s = if welcome.restored == 1 { "" } else { "s" };
        model.push(format!("{} message{s} restored", welcome.restored));
    }
    let mut rows = vec![name, dim(model.join(" · "))];
    rows.extend(place.map(dim));
    rows.push(dim(HINT.to_owned()));
    rows
}

/// The reasoning effort's `word` as a row says it: `low effort`, and
/// `effort off` for none. The banner and the TUI's first row say it so.
pub(crate) fn effort(word: &str) -> String {
    if word == Effort::Off.as_str() {
        "effort off".to_owned()
    } else {
        format!("{word} effort")
    }
}

/// What `mode` does with the edits, after its setting's word (`-w`), so
/// the banner says both what to set and what it means.
fn workspace(mode: WorkspaceMode) -> String {
    match mode {
        WorkspaceMode::Sandbox => "sandbox: edits held until /apply".to_owned(),
        WorkspaceMode::Real => "real: edits go straight to disk".to_owned(),
        WorkspaceMode::Shut => "shut: no files and no shell".to_owned(),
        other => format!("{other} workspace"),
    }
}

/// `text` folded into the column right of `mascot` (its rows and its
/// columns), the whole at most `width` columns; with no mascot, or no room
/// for [`TEXT_MIN`] columns of text beside it, `text` folded at `width`.
fn beside(mascot: Option<(&[Line], usize)>, text: &[Line], width: usize) -> Vec<Line> {
    let folded = |room: usize| -> Vec<Line> {
        let rows = text.iter().map(|row| wrap(&row.spans, room, BREAKS));
        rows.flatten().collect()
    };
    let Some((art, columns)) = mascot.filter(|(_, columns)| width >= columns + GAP + TEXT_MIN)
    else {
        return folded(width);
    };
    let text = folded(width - columns - GAP);
    let top = art.len().saturating_sub(text.len()) / 2;
    let blank = Line::from(vec![Span::plain(" ".repeat(columns))]);
    (0..art.len().max(text.len()))
        .map(|i| {
            let mut row = art.get(i).unwrap_or(&blank).clone();
            if let Some(words) = i.checked_sub(top).and_then(|i| text.get(i)) {
                row.spans.push(Span::plain(" ".repeat(GAP)));
                row.spans.extend(words.spans.iter().cloned());
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests;
