//! The answer's top-level pieces, and what holds each back until nothing
//! that may follow can change it.

use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};

use crate::markdown::{
    fence::{closed, fence},
    walk::{Step, steps},
};

/// What may hold the last piece back.
#[derive(Clone, Copy)]
pub(super) enum Hold {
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

/// A top-level piece of the answer: a block, or text between blocks that
/// the parser reads as none (a link's definition). Where its first line
/// starts, where it ends, and what holds it.
pub(super) struct Piece {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) hold: Hold,
}

impl Piece {
    /// Nothing that may follow `src` (the text this piece ends) can change
    /// it.
    pub(super) fn whole(&self, src: &str) -> bool {
        match self.hold {
            Hold::None => true,
            Hold::Blank => ends_in_a_blank_line(&src[self.start..]),
            Hold::Lines | Hold::Items | Hold::Next => false,
        }
    }
}

/// The top-level pieces of `src`, in order: its blocks, each from the start
/// of its first line to the end of its own text, and each gap between them
/// that is more than blank lines, held until the next block.
pub(super) fn pieces(src: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    // Where the next block's first line starts; whether the last block is a
    // fence, and where its text ends.
    let (mut start, mut fenced, mut body_end) = (0, false, None);
    steps(src, |step| match step {
        Step::Gap(gap) => {
            start = gap.end;
            if src.get(gap.clone()).is_some_and(|t| !t.trim().is_empty()) {
                out.push(Piece {
                    start: gap.start,
                    end: gap.end,
                    hold: Hold::Next,
                });
            }
        }
        Step::Event {
            event,
            range,
            depth,
        } => match (depth, &event) {
            (0, _) => {
                fenced = matches!(
                    event,
                    Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
                );
                body_end = None;
                let hold = match &event {
                    Event::Start(tag) => hold(tag),
                    // A rule.
                    _ => Hold::None,
                };
                out.push(Piece {
                    start,
                    end: range.end,
                    hold,
                });
            }
            (1, Event::Text(_)) => body_end = Some(range.end),
            (1, Event::End(TagEnd::CodeBlock)) if fenced && closed(src, &range, body_end) => {
                if let Some(fence) = out.last_mut() {
                    fence.hold = Hold::None;
                }
            }
            _ => {}
        },
    });
    out
}

/// What holds a top-level block that starts with `tag`. A fence's closing
/// fence makes it [`Hold::None`] once the parser has read it.
fn hold(tag: &Tag<'_>) -> Hold {
    match tag {
        Tag::Heading { .. } => Hold::None,
        Tag::Paragraph | Tag::Table(_) | Tag::BlockQuote(_) => Hold::Blank,
        Tag::List(_) => Hold::Items,
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) if fence(info).streams() => Hold::Lines,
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
