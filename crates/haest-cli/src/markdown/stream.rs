//! The answer as it streams, drawn a top-level block at a time. Text counts
//! a whole line at a time (Codex's newline gate: half a line can still turn
//! into something else), and a block is drawn once nothing that may follow
//! can change it:
//! - a heading or a rule: once its line is whole
//! - a paragraph, a table or a quote: at a blank line, or the next block
//! - a list: at the next block; each item but the last as the next starts
//! - a fenced block that streams ([`Fence::streams`], code): line by line,
//!   all of it once its closing fence comes
//! - anything else (indented code, raw HTML, a footnote): at the next block
//!
//! At the end of the answer whatever is held is drawn. Each block is drawn
//! from its own text alone, however that text arrived, so an answer
//! streamed a byte at a time draws what the whole answer at once draws.
//!
//! [`Fence::streams`]: super::fence::Fence::streams

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};

use super::{
    fence::{closed, fence},
    line::Line,
    walk::{OPTIONS, draw},
};

/// An answer being drawn as it streams.
#[derive(Default)]
pub(crate) struct Stream {
    /// The answer from the first block not drawn whole yet.
    pending: String,
    shown: Shown,
}

/// What the screen has of the answer.
#[derive(Default)]
struct Shown {
    /// The lines of the block in `pending` already shown.
    given: usize,
    /// The width its lines were drawn at, kept until the block is whole.
    width: Option<usize>,
    /// A block of this answer is on the screen: the next one is set off
    /// from it by a blank line.
    drawn: bool,
}

/// What may hold the last block back.
#[derive(Clone, Copy)]
enum Hold {
    /// Nothing: a heading, a rule, a fence that has closed.
    None,
    /// A blank line after it: a paragraph, a table, a quote.
    Blank,
    /// Nothing holds its lines as they come: a fence that streams.
    Lines,
    /// Its last item: a list.
    Items,
    /// The next block.
    Next,
}

/// A top-level block: the start of its first line, and what holds it.
struct Block {
    start: usize,
    hold: Hold,
}

impl Stream {
    /// `text`, the answer's next piece: the lines it lets out, at `width`
    /// columns.
    pub(crate) fn push(&mut self, text: &str, width: usize) -> Vec<Line> {
        self.pending.push_str(text);
        let mut out = Vec::new();
        let Some(end) = text
            .contains('\n')
            .then(|| self.pending.rfind('\n'))
            .flatten()
        else {
            return out;
        };
        let src = &self.pending[..=end];
        let blocks = blocks(src);
        let cut = match blocks.split_last() {
            None => src.len(),
            Some((last, before)) => {
                for (i, block) in before.iter().enumerate() {
                    let next = before.get(i + 1).unwrap_or(last).start;
                    self.shown
                        .give(&src[block.start..next], None, width, &mut out);
                }
                let rest = &src[last.start..];
                let whole = match last.hold {
                    Hold::None => true,
                    Hold::Blank => ends_in_a_blank_line(rest),
                    Hold::Lines | Hold::Items | Hold::Next => false,
                };
                if whole {
                    self.shown.give(rest, None, width, &mut out);
                    src.len()
                } else {
                    self.shown.give(rest, Some(last.hold), width, &mut out);
                    last.start
                }
            }
        };
        self.pending.drain(..cut);
        out
    }

    /// The answer has ended (or failed, or was interrupted): every line
    /// still held, at `width` columns.
    pub(crate) fn finish(&mut self, width: usize) -> Vec<Line> {
        let mut src = std::mem::take(&mut self.pending);
        if !src.ends_with('\n') {
            src.push('\n');
        }
        let blocks = blocks(&src);
        let mut out = Vec::new();
        for (i, block) in blocks.iter().enumerate() {
            let next = blocks.get(i + 1).map_or(src.len(), |b| b.start);
            self.shown
                .give(&src[block.start..next], None, width, &mut out);
        }
        self.shown = Shown::default();
        out
    }
}

impl Shown {
    /// `block` drawn, and its lines not shown yet that `hold` lets out
    /// (None: every one, the block is whole) into `out`, set off from the
    /// block before by a blank line.
    fn give(&mut self, block: &str, hold: Option<Hold>, width: usize, out: &mut Vec<Line>) {
        let width = self.width.unwrap_or(width);
        let drawn = draw(block, width);
        let upto = match hold {
            None | Some(Hold::Lines) => drawn.lines.len(),
            Some(Hold::Items) => drawn.items.last().copied().unwrap_or(0),
            Some(Hold::None | Hold::Blank | Hold::Next) => 0,
        };
        let new = drawn.lines.get(self.given..upto).unwrap_or_default();
        if !new.is_empty() {
            if self.given == 0 && self.drawn {
                out.push(Line::default());
            }
            out.extend_from_slice(new);
            self.given = upto;
            self.width = Some(width);
            self.drawn = true;
        }
        if hold.is_none() {
            self.given = 0;
            self.width = None;
        }
    }
}

/// The top-level blocks of `src`, in order.
fn blocks(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    for (event, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        let hold = match (&event, depth) {
            (Event::Start(tag), 0) => Some(hold(tag, &src[range.clone()])),
            (Event::Rule, 0) => Some(Hold::None),
            _ => None,
        };
        if let Some(hold) = hold {
            let start = src[..range.start].rfind('\n').map_or(0, |i| i + 1);
            out.push(Block { start, hold });
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    out
}

/// What holds a top-level block that starts with `tag`, its text `block`.
fn hold(tag: &Tag<'_>, block: &str) -> Hold {
    match tag {
        Tag::Heading { .. } => Hold::None,
        Tag::Paragraph | Tag::Table(_) | Tag::BlockQuote(_) => Hold::Blank,
        Tag::List(_) => Hold::Items,
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) => match (closed(block), fence(info).streams())
        {
            (true, _) => Hold::None,
            (false, true) => Hold::Lines,
            (false, false) => Hold::Next,
        },
        _ => Hold::Next,
    }
}

/// The last line of `text` (which ends in a line break) is blank.
fn ends_in_a_blank_line(text: &str) -> bool {
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.rsplit('\n')
        .next()
        .is_some_and(|l| l.trim().is_empty())
}
