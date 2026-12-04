//! What a fenced block becomes, decided by its info string in one place:
//! [`fence`]. A block of a kind of its own is claimed there, with how it
//! streams and how it draws, and neither the walker nor the stream changes
//! for it: code, and ANVIL's ```` ```anvil ```` ([`crate::anvil`]).

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};

use super::{
    line::{Color, DIM, Fill, Line, Span},
    one_line,
    walk::{Step, steps},
};
use crate::{highlight::Highlighter, palette};

/// The info string's first word that makes a fence an ANVIL block.
const ANVIL: &str = "anvil";

/// What a fenced block is drawn as.
pub(super) enum Fence {
    /// Code, in its language (the info string's first word; may be empty).
    Code(String),
    /// ANVIL blocks: questions the human answers, and what they show.
    Anvil,
}

/// How far a fenced block's text has come.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// Its closing fence came (an indented block needs none).
    Closed,
    /// Not yet, and more of the answer may still bring it.
    Open,
    /// Never: the answer ended first.
    Cut,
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

    /// Where colouring its first line starts: its language's ([`Highlighter`];
    /// plain for one haest does not know, and for ANVIL, which draws its
    /// own).
    pub(super) fn highlighter(&self) -> Highlighter {
        match self {
            Self::Code(language) => Highlighter::new(language),
            Self::Anvil => Highlighter::new(""),
        }
    }

    /// Its lines for `body`, the text after the opening fence, at `width`
    /// columns, as far as it has come (`end`). Code is coloured from where
    /// `highlighter` stands, and left where its last line leaves it: a
    /// fence that streams goes on from there with its next lines. Drawn
    /// [`End::Open`], a block that streams draws the first lines of it
    /// drawn closed, and nothing that a later line could make untrue.
    /// A line of code wider than `width` stays one line: code is never
    /// wrapped.
    pub(super) fn draw(
        &self,
        body: &str,
        width: usize,
        end: End,
        highlighter: &mut Highlighter,
    ) -> Vec<Line> {
        match self {
            Self::Code(_) => code(body, end, highlighter),
            Self::Anvil => crate::anvil::draw(body, width, end == End::Closed),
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

/// Each line as it is (tabs to 4-column stops, nothing reflowed) in its
/// language's colours, on the palette's code tint to the block's edge
/// ([`on_tint`]). A block the answer cut off ends in a dim `…` row.
fn code(body: &str, end: End, highlighter: &mut Highlighter) -> Vec<Line> {
    let tint = palette::current().code;
    let mut lines: Vec<Line> = body
        .lines()
        .map(|text| on_tint(highlighter.line(text), tint))
        .collect();
    if end == End::Cut {
        lines.push(on_tint(vec![Span::styled("…", DIM)], tint));
    }
    lines
}

/// A code block's row of `spans` on `tint` to the block's edge, so a
/// command reads as code and not as a sentence of the prose around it.
/// Copied out of the terminal, its row is the code: the tint past the text
/// is a background ([`Fill`]), never spaces. No tint (a terminal that said
/// neither light nor dark): no background and no fill.
pub(super) fn on_tint(spans: Vec<Span>, tint: Option<Color>) -> Line {
    let spans = spans.into_iter().filter(|s| !s.text.is_empty());
    let spans = spans.map(|mut span| {
        if tint.is_some() {
            span.style.bg = tint;
        }
        span
    });
    Line {
        spans: spans.collect(),
        fill: tint.map(Fill::on),
    }
}
