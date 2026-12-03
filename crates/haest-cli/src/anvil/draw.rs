//! An ANVIL fence drawn as styled lines, one frame per block like a code
//! block's (`┌` with what the block is, a gutter, `└`): its prompt, its rows
//! marked as the spec marks them (the number to type, `recommended`,
//! `destructive`), and its parse warnings last, never dropped (§11). A
//! fence that names a kind the parser does not know is shown as its text,
//! with the warnings. A fence the answer cut off is drawn as far as it
//! got and says so: it is never asked (§5).
//!
//! Everything the agent wrote goes through [`inert`](crate::render::inert)
//! (as `one_line` does) before a style of haest's own is put on it.

mod asks;
mod shows;

use anvil_md::{Block, Fence, Kind, parse};

use crate::markdown::{Color, DIM, Line, Modifier, Span, Style, one_line, wrap};

/// What the gutter in front of each line of a frame takes.
const GUTTER: &str = "│ ";

/// The prompt: what a block asks, or a record's title.
const PROMPT: Style = Style::of(Modifier::BOLD);

/// A warning, a cut-off fence, a warning note.
const WARN: Style = Style::fg(Color::Yellow);

/// `body`, an ANVIL fence's text, at `width` columns; `closed`: its closing
/// fence came. Unclosed, it is parsed as the stream it is (every block
/// inert) and each frame says it was cut off.
pub(crate) fn draw(body: &str, width: usize, closed: bool) -> Vec<Line> {
    let fence = if closed {
        Fence::Complete
    } else {
        Fence::Partial
    };
    let doc = parse(body, fence);
    if !frames(body) {
        let warnings = doc.walk().flat_map(|b| b.warnings.iter());
        return as_written(body, warnings, width, closed);
    }
    let mut out = Vec::new();
    for block in &doc.blocks {
        if !out.is_empty() {
            out.push(Line::default());
        }
        out.extend(framed(block, width, closed));
    }
    out
}

/// The spaces between two cells of a row.
const SEP: usize = 2;

/// A row of a list drawn as columns: what leads it (the number to type, a
/// task's box), its label, and the cells after it (none empty).
struct Row {
    lead: Span,
    label: Span,
    rest: Vec<Span>,
}

impl Row {
    fn new(lead: Span, label: Span, rest: impl IntoIterator<Item = Span>) -> Self {
        let rest = rest.into_iter().filter(|c| !c.text.is_empty()).collect();
        Self { lead, label, rest }
    }

    /// The columns its cells after the label take, each set off by [`SEP`].
    fn rest_width(&self) -> usize {
        self.rest.iter().map(|c| SEP + c.width()).sum()
    }
}

/// A block's lines inside its frame.
struct Frame {
    /// The columns right of the gutter.
    room: usize,
    lines: Vec<Line>,
}

impl Frame {
    fn new(width: usize) -> Self {
        Self {
            room: width.saturating_sub(GUTTER.chars().count()).max(1),
            lines: Vec::new(),
        }
    }

    /// One line as it is, behind the gutter.
    fn line(&mut self, spans: Vec<Span>) {
        let mut row = vec![Span::styled(GUTTER, DIM)];
        row.extend(spans);
        self.lines.push(Line::from(row));
    }

    /// `spans`, wrapped to the room.
    fn wrapped(&mut self, spans: &[Span]) {
        for row in wrap(spans, self.room) {
            self.line(row.spans);
        }
    }

    /// The agent's `text` in `style`, wrapped; nothing when it is empty.
    fn text(&mut self, text: &str, style: Style) {
        if !text.trim().is_empty() {
            self.wrapped(&[Span::styled(one_line(text), style)]);
        }
    }

    /// `spans` after `lead` (a row's number or box), each further row
    /// indented to where the spans start.
    fn hanging(&mut self, lead: Span, spans: &[Span]) {
        let indent = lead.width();
        let rows = wrap(spans, self.room.saturating_sub(indent).max(1));
        for (i, row) in rows.into_iter().enumerate() {
            let first = if i == 0 {
                lead.clone()
            } else {
                Span::plain(" ".repeat(indent))
            };
            let mut spans = vec![first];
            spans.extend(row.spans);
            self.line(spans);
        }
    }

    /// `rows`, their labels in one column when every row fits on a line,
    /// else each wrapped under its own lead.
    fn rows(&mut self, rows: Vec<Row>) {
        let column = rows.iter().map(|r| r.label.width()).max().unwrap_or(0);
        let fits = |r: &Row| r.lead.width() + column + r.rest_width() <= self.room;
        if rows.iter().all(fits) {
            for row in rows {
                let mut spans = vec![row.lead];
                let pad = column - row.label.width();
                spans.push(row.label);
                for (i, cell) in row.rest.into_iter().enumerate() {
                    let gap = if i == 0 { pad + SEP } else { SEP };
                    spans.push(Span::plain(" ".repeat(gap)));
                    spans.push(cell);
                }
                self.line(spans);
            }
            return;
        }
        for row in rows {
            let mut spans = vec![row.label];
            for cell in row.rest {
                spans.extend([Span::plain(" "), cell]);
            }
            self.hanging(row.lead, &spans);
        }
    }

    /// The lines of a frame drawn inside this one (a container's blocks).
    fn nest(&mut self, lines: Vec<Line>) {
        for line in lines {
            self.line(line.spans);
        }
    }

    /// The parser's warnings, last: an agent sees what it wrote wrong.
    fn warnings<'a>(&mut self, warnings: impl Iterator<Item = &'a String>) {
        for warning in warnings {
            self.hanging(
                Span::styled("! ", WARN),
                &[Span::styled(one_line(warning), WARN)],
            );
        }
    }

    /// The frame, between its head and its foot. Each is wrapped to the
    /// room (the agent fills a head: a message's `channel=`), its further
    /// rows behind the gutter.
    fn close(self, head: &[Span], closed: bool) -> Vec<Line> {
        let room = self.room;
        let edge = |corner: &str, spans: &[Span]| {
            let mut rows = wrap(spans, room);
            if rows.is_empty() {
                rows.push(Line::default());
            }
            let rows = rows.into_iter().enumerate().map(|(i, row)| {
                let lead = if i == 0 { corner } else { GUTTER };
                let mut line = vec![Span::styled(lead, DIM)];
                line.extend(row.spans);
                Line::from(line)
            });
            rows.collect::<Vec<_>>()
        };
        let mut lines = edge("┌ ", head);
        lines.extend(self.lines);
        if closed {
            lines.push(Line::from(vec![Span::styled("└", DIM)]));
        } else {
            let cut = Span::styled("cut off: the answer ended before this block closed", WARN);
            lines.extend(edge("└ ", &[cut]));
        }
        lines
    }
}

/// One block in its frame, at `width` columns.
fn framed(block: &Block, width: usize, closed: bool) -> Vec<Line> {
    let mut frame = Frame::new(width);
    let head = match block.kind {
        Kind::Choice | Kind::Gallery | Kind::Input | Kind::Scale => {
            frame.text(&block.prompt, PROMPT);
            frame.text(&block.subtext, DIM);
            asks::body(&mut frame, block)
        }
        Kind::Grid | Kind::Stack => {
            frame.text(&block.prompt, PROMPT);
            for child in &block.children {
                frame.nest(framed(child, frame.room, closed));
            }
            vec![Span::styled(block.kind.as_str(), DIM)]
        }
        _ => shows::body(&mut frame, block),
    };
    frame.warnings(block.warnings.iter());
    frame.close(&head, closed)
}

/// The fence as it was written, with every warning its parse gave: a
/// kind nothing here knows is shown, never guessed at (§11).
fn as_written<'a>(
    body: &str,
    warnings: impl Iterator<Item = &'a String>,
    width: usize,
    closed: bool,
) -> Vec<Line> {
    let mut frame = Frame::new(width);
    for text in body.lines() {
        frame.line(vec![Span::plain(one_line(text))]);
    }
    frame.warnings(warnings);
    frame.close(&[Span::styled("anvil", DIM)], closed)
}

/// Whether [`draw`] draws `body`'s blocks in frames, their rows numbered;
/// else it shows the fence as written.
pub(super) fn frames(body: &str) -> bool {
    !names_an_unknown_kind(body)
}

/// `body` has a header naming a kind the parser does not know: each
/// header line parsed on its own, as the parser reads it, so the one list
/// of kinds is the parser's. An unknown one parses as a note holding the
/// line itself; a real `@note` header alone holds nothing. `@end` closes a
/// container.
fn names_an_unknown_kind(body: &str) -> bool {
    let closes = |rest: &str| {
        let word = rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        word.take(1).any(|w| w.eq_ignore_ascii_case("end"))
    };
    body.lines()
        .map(str::trim)
        .filter(|line| line.strip_prefix('@').is_some_and(|rest| !closes(rest)))
        .any(|header| {
            parse(header, Fence::Complete)
                .blocks
                .first()
                .is_some_and(|b| b.kind == Kind::Note && !b.prose.is_empty())
        })
}

#[cfg(test)]
mod tests;
