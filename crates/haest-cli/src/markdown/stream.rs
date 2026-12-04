//! The answer as it streams, drawn a top-level piece at a time. Text counts
//! a whole line at a time (Codex's newline gate: half a line can still turn
//! into something else), and a piece is drawn once nothing that may follow
//! can change it:
//! - a heading or a rule: once its line is whole
//! - a paragraph, a table or a quote: at a blank line, or the next block
//! - a list: at the next block; each item but the last as the next starts
//! - a fenced block that streams ([`Fence::streams`], code): line by line,
//!   all of it once its closing fence comes
//! - anything else (indented code, raw HTML, a footnote, a link's
//!   definition): at the next block
//!
//! At the end of the answer whatever is held is drawn. Each piece is drawn
//! from its own text alone, however that text arrived, so an answer
//! streamed a byte at a time draws what the whole answer at once draws.
//!
//! What is on the screen leaves the text: the items of a list shown and the
//! lines of a fence shown, so neither is read again as the rest comes. A
//! paragraph, a table or a quote is read again at each line until it ends.
//!
//! [`Fence::streams`]: super::fence::Fence::streams

use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};

use super::{
    fence::{closed, fence},
    line::Line,
    walk::{Drawn, Step, draw, steps},
};

/// The answer, fed a piece at a time and drawn as it can be.
#[derive(Default)]
pub(crate) struct Feed {
    /// The answer from the first piece not drawn whole yet.
    pending: String,
    screen: OnScreen,
}

/// What the screen has of the answer.
#[derive(Default)]
struct OnScreen {
    /// Lines of the piece at the head of `pending` already on the screen.
    given: usize,
    /// The width they were drawn at: the piece keeps it until it is whole.
    width: Option<usize>,
    /// A piece of this answer is on the screen: the next one is set off
    /// from it by a blank line.
    drawn: bool,
    /// The piece at the head goes on with a list whose first items are on
    /// the screen: no blank line before it.
    list: Option<ListRest>,
}

/// The rest of a list whose first items are on the screen.
#[derive(Clone, Copy)]
struct ListRest {
    /// Its first item's number; None when bulleted.
    number: Option<u64>,
}

/// What may hold the last piece back.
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

/// A top-level piece of the answer: a block, or text between blocks that
/// the parser reads as none (a link's definition). Where its first line
/// starts, where it ends, and what holds it.
struct Piece {
    start: usize,
    end: usize,
    hold: Hold,
}

impl Feed {
    /// `text`, the answer's next piece: the lines it lets out, at `width`
    /// columns.
    pub(crate) fn push(&mut self, text: &str, width: usize) -> Vec<Line> {
        self.pending.push_str(text);
        let mut out = Vec::new();
        let Some(end) = text
            .contains('\n')
            .then(|| self.pending.rfind('\n'))
            .flatten()
            .map(|at| at + 1)
        else {
            return out;
        };
        let src = &self.pending[..end];
        let pieces = pieces(src);
        let Some(last) = pieces.last() else {
            self.pending.drain(..end);
            return out;
        };
        let whole = last.whole(src);
        let done = if whole {
            &pieces[..]
        } else {
            &pieces[..pieces.len() - 1]
        };
        self.screen.give_whole(src, done, width, &mut out);
        let held = || &src[last.start..last.end];
        // Where `pending` goes on from.
        let cut = match last.hold {
            _ if whole => end,
            Hold::Items => last.start + self.screen.items(held(), width, &mut out),
            Hold::Lines => {
                let body = last.start + self.screen.lines(held(), width, &mut out);
                self.pending.replace_range(body..end, "");
                last.start
            }
            Hold::None | Hold::Blank | Hold::Next => last.start,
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
        let mut out = Vec::new();
        self.screen.give_whole(&src, &pieces(&src), width, &mut out);
        self.screen = OnScreen::default();
        out
    }
}

impl Feed {
    /// What it holds and has not let out, drawn as it stands at `width`
    /// columns (the line still being written too): the rows a live view
    /// shows under what was let out, until they are let out themselves.
    pub(crate) fn held(&self, width: usize) -> Vec<Line> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let drawn = self.screen.draw(&self.pending, width);
        let rows = drawn.lines.get(self.screen.given..).unwrap_or_default();
        let set_off = self.screen.given == 0 && self.screen.drawn && self.screen.list.is_none();
        let blank = (set_off && !rows.is_empty()).then(Line::default);
        blank.into_iter().chain(rows.iter().cloned()).collect()
    }
}

impl Piece {
    /// Nothing that may follow `src` (the text this piece ends) can change
    /// it.
    fn whole(&self, src: &str) -> bool {
        match self.hold {
            Hold::None => true,
            Hold::Blank => ends_in_a_blank_line(&src[self.start..]),
            Hold::Lines | Hold::Items | Hold::Next => false,
        }
    }
}

impl OnScreen {
    /// `piece` drawn as the screen has it: at the width its first lines
    /// were drawn at, going on with a list.
    fn draw(&self, piece: &str, width: usize) -> Drawn {
        let number = self.list.and_then(|rest| rest.number);
        draw(piece, self.width.unwrap_or(width), number)
    }

    /// `drawn`'s lines not on the screen yet, up to `upto`, into `out`,
    /// set off from the piece before by a blank line.
    fn show(&mut self, drawn: &Drawn, upto: usize, width: usize, out: &mut Vec<Line>) {
        let new = drawn.lines.get(self.given..upto).unwrap_or_default();
        if new.is_empty() {
            return;
        }
        if self.given == 0 && self.drawn && self.list.is_none() {
            out.push(Line::default());
        }
        out.extend_from_slice(new);
        self.given = upto;
        self.width.get_or_insert(width);
        self.drawn = true;
    }

    /// A list still going on, `list`: its items but the last onto the
    /// screen. Where the last starts in `list`: the items before it leave
    /// the text, and the list goes on from it.
    fn items(&mut self, list: &str, width: usize, out: &mut Vec<Line>) -> usize {
        let drawn = self.draw(list, width);
        match drawn.items.last() {
            Some(item) if item.line > 0 => {
                self.show(&drawn, item.line, width, out);
                self.given = 0;
                self.list = Some(ListRest {
                    number: item.number,
                });
                item.at
            }
            _ => 0,
        }
    }

    /// A fence still open, `fence`: its lines onto the screen. Where its
    /// body starts in `fence`: the body has been shown and leaves the
    /// text, its opening fence stays.
    fn lines(&mut self, fence: &str, width: usize, out: &mut Vec<Line>) -> usize {
        let drawn = self.draw(fence, width);
        self.show(&drawn, drawn.lines.len(), width, out);
        let body = fence.find('\n').map_or(fence.len(), |at| at + 1);
        self.given = self.draw(&fence[..body], width).lines.len();
        body
    }

    /// Each of `pieces` of `src`, whole: what of it is not on the screen
    /// yet.
    fn give_whole(&mut self, src: &str, pieces: &[Piece], width: usize, out: &mut Vec<Line>) {
        for piece in pieces {
            let drawn = self.draw(&src[piece.start..piece.end], width);
            self.show(&drawn, drawn.lines.len(), width, out);
            self.given = 0;
            self.width = None;
            self.list = None;
        }
    }
}

/// The top-level pieces of `src`, in order: its blocks, each from the start
/// of its first line to the end of its own text, and each gap between them
/// that is more than blank lines, held until the next block.
fn pieces(src: &str) -> Vec<Piece> {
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
