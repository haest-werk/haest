//! A tool call drawn as a block, the way Claude Code and pi draw one: a
//! blank row, then the header (a green `●` when the call worked and a red
//! `✗` when it failed, the tool's name in bold, the input that says what it
//! does: a command's description, the command dimmed on the row under it),
//! then what it did under a gutter (`⎿`): a summary (`Read 8
//! lines`), the first rows of its output, or a numbered diff of an edit.
//! A long output shows its first rows and says how many more there are;
//! the block keeps every row ([`Block::whole`]) for `/expand` and Ctrl+O.
//! Every row fits the width: a long line is cut, never wrapped into a wall.
//!
//! What each tool shows comes from its result: Read's data, Bash's and
//! Edit's envelopes (`body.rs`); one that says nothing of its own shows the
//! first rows of the text the model read.

mod body;
mod diff;
mod rows;

use haest::{ToolCall, ToolOutput};

use self::rows::fit;
use super::call::{arg, described};
use crate::{
    markdown::{DIM, Line, Modifier, Span, Style, one_line},
    palette::Palette,
    place::Place,
};

/// Where the gutter's first row starts its text, and every row after it.
const GUTTER: &str = "  ⎿  ";
const INDENT: &str = "     ";

/// How a block is drawn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look<'a> {
    /// The columns a row may take.
    pub(crate) width: usize,
    /// The colors it is drawn in.
    pub(crate) palette: &'a Palette,
    /// What shows the whole of a cut output, for its hint: `/expand`, or
    /// Ctrl+O in the TUI's pane.
    pub(crate) expand: &'static str,
    /// Where haest works: a path is named from it ([`Place::name`]).
    pub(crate) place: Option<&'a Place>,
}

/// A tool call's block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    /// The rows shown.
    pub(crate) rows: Vec<Line>,
    /// Every row, when `rows` left some out.
    pub(crate) whole: Option<Vec<Line>>,
}

/// What a tool did, under the gutter.
struct Body {
    /// A line that says it in short (`Read 8 lines`), above the rows.
    summary: Option<Vec<Span>>,
    rows: Vec<Vec<Span>>,
    /// How many rows show; past it, one fewer and how many more there are.
    shown: usize,
}

/// `call`'s block once `output` answered it, `duration_ms` after it
/// started.
pub(crate) fn block(
    call: &ToolCall,
    output: &ToolOutput,
    duration_ms: u64,
    look: Look<'_>,
) -> Block {
    let width = look.width.saturating_sub(1).max(20);
    let header = header(call, output, duration_ms, look);
    let header = Line::from(fit(header, width));
    let body = body::of(call, output, width - INDENT.len(), look.palette);
    let (command, whole_command) = command_rows(call, width, look.expand);
    let lead = |command: &[Line]| [&[Line::default(), header.clone()], command].concat();
    let hidden = body.rows.len().saturating_sub(body.shown);
    let shown = if hidden > 0 {
        body.shown.saturating_sub(1)
    } else {
        body.rows.len()
    };
    let mut rows = lead(&command);
    rows.extend(under_gutter(&body, &body.rows[..shown], width));
    if hidden == 0 && command.len() == whole_command.len() {
        return Block { rows, whole: None };
    }
    if hidden > 0 {
        let hint = more_lines(body.rows.len() - shown, look.expand);
        rows.push(Line::from(fit(
            vec![Span::plain(INDENT), Span::styled(hint, DIM)],
            width,
        )));
    }
    let mut whole = lead(&whole_command);
    whole.extend(under_gutter(&body, &body.rows, width));
    Block {
        rows,
        whole: Some(whole),
    }
}

/// `… +3 lines (/expand)`: how many rows a block left out, and what shows
/// them.
fn more_lines(more: usize, expand: &str) -> String {
    let s = if more == 1 { "" } else { "s" };
    format!("… +{more} line{s} ({expand})")
}

/// The rows of a described command ([`described`]) under its header, dimmed
/// where the output's start: its first line and how many more there are,
/// then every line, for what shows a block whole. Both are empty for any
/// other call, and for a command of one line its description repeats. Each
/// line is inert with its tabs as spaces; blank lines at either end are
/// left out.
fn command_rows(call: &ToolCall, width: usize, expand: &str) -> (Vec<Line>, Vec<Line>) {
    let Some((description, command)) = described(call) else {
        return (Vec::new(), Vec::new());
    };
    let lines: Vec<String> = (command.trim_end().lines())
        .skip_while(|l| l.trim().is_empty())
        .map(|l| rows::line(l.trim_end()))
        .collect();
    if let [only] = lines.as_slice()
        && only.trim() == description.trim()
    {
        return (Vec::new(), Vec::new());
    }
    // The hint has its own span after the cut line, so a long first line
    // never cuts it away.
    let row = |text: &str, hint: Option<&str>| {
        let hint = hint.map(|h| Span::styled(format!(" {h}"), DIM));
        let room = width.saturating_sub(INDENT.len() + hint.as_ref().map_or(0, Span::width));
        let line = fit(vec![Span::styled(text, DIM)], room);
        Line::from(fit(
            [vec![Span::plain(INDENT)], line, hint.into_iter().collect()].concat(),
            width,
        ))
    };
    let all: Vec<Line> = lines.iter().map(|l| row(l, None)).collect();
    let first = match lines.as_slice() {
        [first, rest @ ..] if !rest.is_empty() => {
            vec![row(first, Some(&more_lines(rest.len(), expand)))]
        }
        _ => all.clone(),
    };
    (first, all)
}

/// What a finished call's row starts with: `●` when it worked, `✗` when it
/// failed, so the two differ where no color shows. A block's header and a
/// subagent's result line ([`super::call::result_line`]) both start so.
pub(super) fn mark(is_error: bool) -> &'static str {
    if is_error { "✗" } else { "●" }
}

/// `● Bash(cargo test)` in green when the call worked, `✗ Bash(cargo
/// test)` in red when it failed: the shape says it where no color shows
/// (`NO_COLOR`, a log). A call that took a second or more says how long.
/// A tool that titled its finished call (`Notified you: X`) is named so.
/// A path is named from where haest works.
fn header(call: &ToolCall, output: &ToolOutput, duration_ms: u64, look: Look<'_>) -> Vec<Span> {
    let color = if output.is_error {
        look.palette.error
    } else {
        look.palette.success
    };
    let bullet = Span::styled(format!("{} ", mark(output.is_error)), Style::fg(color));
    let mut spans = vec![bullet];
    let bold = Style::of(Modifier::BOLD);
    match &output.title {
        Some(title) => spans.push(Span::styled(one_line(title), bold)),
        None => {
            spans.push(Span::styled(one_line(&call.name), bold));
            let arg = arg(call, look.place);
            if !arg.is_empty() {
                spans.push(Span::plain(format!("({})", one_line(&arg))));
            }
        }
    }
    if duration_ms >= 1000 {
        let secs = format!(" · {:.1}s", duration_ms as f64 / 1000.0);
        spans.push(Span::styled(secs, DIM));
    }
    spans
}

/// The summary and `rows` under the gutter: the first behind it, the rest
/// under that.
fn under_gutter(body: &Body, rows: &[Vec<Span>], width: usize) -> Vec<Line> {
    let lines = body.summary.iter().chain(rows).cloned();
    lines
        .enumerate()
        .map(|(i, spans)| {
            let lead = if i == 0 {
                Span::styled(GUTTER, DIM)
            } else {
                Span::plain(INDENT)
            };
            Line::from(fit([vec![lead], spans].concat(), width))
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
