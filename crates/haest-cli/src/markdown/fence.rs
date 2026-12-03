//! What a fenced block becomes, decided by its info string in one place:
//! [`fence`]. A block of a kind of its own is claimed there, with how it
//! streams and how it draws, and neither the walker nor the stream changes
//! for it: code, and ANVIL's ```` ```anvil ```` ([`crate::anvil`]).

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
use unicode_width::UnicodeWidthChar;

use super::{
    line::{DIM, Line, Span},
    one_line,
    walk::{Step, steps},
    wrap::wrap,
};
use crate::render::inert;

/// The info string's first word that makes a fence an ANVIL block.
const ANVIL: &str = "anvil";

/// What a fenced block is drawn as.
pub(super) enum Fence {
    /// Code, in its language (the info string's first word; may be empty).
    Code(String),
    /// ANVIL blocks: questions the human answers, and what they show.
    Anvil,
}

/// What a fenced block whose info string is `info` becomes. An indented
/// code block has none: `""`.
pub(super) fn fence(info: &str) -> Fence {
    match info.split_whitespace().next().unwrap_or("") {
        ANVIL => Fence::Anvil,
        language => Fence::Code(one_line(language)),
    }
}

impl Fence {
    /// Whether its lines may be shown while the block is still open, as
    /// they come. One that streams draws each line of its body on its own
    /// (a line of code never changes once it is whole), so the stream drops
    /// the lines it has shown from the text and keeps only the opening
    /// fence. One that does not stream is held until its closing fence: an
    /// ANVIL block is read whole (a later line can change its prompt, and
    /// a line on the screen cannot be taken back), and drawn once closed.
    pub(super) fn streams(&self) -> bool {
        match self {
            Self::Code(_) => true,
            Self::Anvil => false,
        }
    }

    /// Its lines for `body`, the text after the opening fence, at `width`
    /// columns; `closed`: its closing fence has come. Drawn open, a block
    /// that streams draws the first lines of it drawn closed. A line of code
    /// wider than `width` stays one line: code is never wrapped.
    pub(super) fn draw(&self, body: &str, width: usize, closed: bool) -> Vec<Line> {
        match self {
            Self::Code(language) => code(language, body, width, closed),
            Self::Anvil => crate::anvil::draw(body, width, closed),
        }
    }
}

/// An ANVIL fence in an answer: its body, and whether its closing fence
/// came (a fence the answer cut off is never answered).
pub(crate) struct AnvilFence {
    pub(crate) body: String,
    pub(crate) closed: bool,
}

/// Every ANVIL fence in `src`, markdown, in order, wherever it is (in a
/// list item or a quote too): the fences [`fence`] claims, as the drawing
/// reads them.
pub(crate) fn anvil_fences(src: &str) -> Vec<AnvilFence> {
    let mut out = Vec::new();
    // The fence being read: its body, and where its text ends.
    let mut open: Option<(String, Option<usize>)> = None;
    steps(src, |step| {
        let Step::Event { event, range, .. } = step else {
            return;
        };
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                open = matches!(fence(&info), Fence::Anvil).then(|| (String::new(), None));
            }
            Event::Text(text) => {
                if let Some((body, end)) = &mut open {
                    body.push_str(&text);
                    *end = Some(range.end);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((body, end)) = open.take() {
                    let closed = closed(src, &range, end);
                    out.push(AnvilFence { body, closed });
                }
            }
            _ => {}
        }
    });
    out
}

/// A fenced block, `block` in `src`, has had its closing fence: the parser
/// ended it past its text (`body_end`, where its last text ends; None when
/// it has none, then past its opening line). Which line closes a fence is
/// pulldown-cmark's call (indentation, a quote's or an item's prefix), never
/// a rule of haest's own.
pub(super) fn closed(src: &str, block: &Range<usize>, body_end: Option<usize>) -> bool {
    let opened = src[block.clone()]
        .find('\n')
        .map_or(block.end, |at| block.start + at + 1);
    block.end > body_end.unwrap_or(opened)
}

/// A corner with its language, each line behind a gutter as it is (tabs to
/// 4-column stops, nothing reflowed), and a corner once it has closed: a
/// block the answer cut off stays open.
fn code(language: &str, body: &str, width: usize, closed: bool) -> Vec<Line> {
    let mut lines = wrap(&[Span::styled(format!("┌ {language}"), DIM)], width);
    lines.extend(body.lines().map(|text| {
        let gutter = Span::styled("│ ", DIM);
        Line::from(vec![gutter, Span::plain(tabs_to_spaces(&inert(text)))])
    }));
    if closed {
        lines.push(Line::from(vec![Span::styled("└", DIM)]));
    }
    lines
}

/// `text` with each tab as the spaces to the next 4-column stop.
fn tabs_to_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for c in text.chars() {
        if c == '\t' {
            let n = 4 - column % 4;
            out.extend(std::iter::repeat_n(' ', n));
            column += n;
        } else {
            out.push(c);
            column += c.width().unwrap_or(0);
        }
    }
    out
}
