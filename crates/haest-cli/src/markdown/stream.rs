//! The answer as it streams, drawn a top-level piece at a time. Text counts
//! a whole line at a time (Codex's newline gate: half a line can still turn
//! into something else), and a piece is drawn once nothing that may follow
//! can change it:
//! - a heading or a rule: once its line is whole
//! - a paragraph, a table or a quote: at a blank line, or the next block
//! - a list: at the next block; each item but the last as the next starts
//! - a fenced block that streams ([`Fence::streams`], code): line by line,
//!   all of it once its closing fence comes; a row that says it was cut off
//!   only once the answer ends without it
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

mod pieces;

use pieces::{Hold, Piece, pieces};

use super::{
    line::Line,
    walk::{Drawn, Rest, draw},
};
use crate::highlight::Highlighter;

/// The answer, fed a piece at a time and drawn as it can be.
#[derive(Default)]
pub(crate) struct Feed {
    /// The answer from the first piece not drawn whole yet.
    pending: String,
    screen: OnScreen,
    /// Bytes fed so far: what is held changes only with them.
    fed: usize,
    /// What [`Feed::held`] drew last, kept while nothing was fed and the
    /// width stays.
    open: Option<Open>,
}

/// The rows [`Feed::held`] drew, after `fed` bytes, at `width` columns.
struct Open {
    fed: usize,
    width: usize,
    rows: Vec<Line>,
}

/// What the screen has of the answer.
#[derive(Default)]
struct OnScreen {
    /// Lines of the piece at the head of `pending` already on the screen.
    given: usize,
    /// The width they were drawn at: the piece keeps it until it is whole.
    width: Option<usize>,
    /// Rows of the piece at the head are on the screen (a list's first
    /// items, a fence's first lines, which may have left the text): the
    /// rest of it follows them with no blank line.
    started: bool,
    /// A piece of this answer is on the screen: the next one is set off
    /// from it by a blank line.
    drawn: bool,
    /// The piece at the head goes on with a list whose first items are on
    /// the screen: no blank line before it.
    list: Option<ListRest>,
    /// The piece at the head is a fence whose first lines are on the
    /// screen: where their colouring left off, for the lines after them.
    code: Option<Highlighter>,
}

/// The rest of a list whose first items are on the screen.
#[derive(Clone, Copy)]
struct ListRest {
    /// Its first item's number; None when bulleted.
    number: Option<u64>,
}

impl Feed {
    /// `text`, the answer's next piece: the lines it lets out, at `width`
    /// columns.
    pub(crate) fn push(&mut self, text: &str, width: usize) -> Vec<Line> {
        self.pending.push_str(text);
        self.fed += text.len();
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
        self.screen
            .give_whole(src, done, width, Rest::Coming, &mut out);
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
        self.screen
            .give_whole(&src, &pieces(&src), width, Rest::Ended, &mut out);
        self.screen = OnScreen::default();
        self.open = None;
        out
    }

    /// What it holds and has not let out, drawn as it stands at `width`
    /// columns (the line still being written too): the rows a live view
    /// shows under what was let out, until they are let out themselves.
    /// Drawn again only once more was fed or the width changed.
    pub(crate) fn held(&mut self, width: usize) -> Vec<Line> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        if let Some(open) = &self.open
            && (open.fed, open.width) == (self.fed, width)
        {
            return open.rows.clone();
        }
        let drawn = self.screen.draw(&self.pending, width, Rest::Coming);
        let rows = drawn.lines.get(self.screen.given..).unwrap_or_default();
        let blank = (self.screen.sets_off() && !rows.is_empty()).then(Line::default);
        let rows: Vec<Line> = blank.into_iter().chain(rows.iter().cloned()).collect();
        let fed = self.fed;
        let open = Open { fed, width, rows };
        self.open.insert(open).rows.clone()
    }
}

impl OnScreen {
    /// `piece` drawn as the screen has it: at the width its first lines
    /// were drawn at, going on with a list or a fence's colouring; `rest`:
    /// whether more of the answer may come.
    fn draw(&self, piece: &str, width: usize, rest: Rest) -> Drawn {
        let number = self.list.and_then(|list| list.number);
        draw(
            piece,
            self.width.unwrap_or(width),
            number,
            self.code.clone(),
            rest,
        )
    }

    /// The next row of the piece at the head is set off by a blank line:
    /// none of it is on the screen yet, and a piece before it is.
    fn sets_off(&self) -> bool {
        !self.started && self.drawn
    }

    /// `drawn`'s lines not on the screen yet, up to `upto`, into `out`,
    /// set off from the piece before by a blank line.
    fn show(&mut self, drawn: &Drawn, upto: usize, width: usize, out: &mut Vec<Line>) {
        let new = drawn.lines.get(self.given..upto).unwrap_or_default();
        if new.is_empty() {
            return;
        }
        if self.sets_off() {
            out.push(Line::default());
        }
        out.extend_from_slice(new);
        self.given = upto;
        self.width.get_or_insert(width);
        self.started = true;
        self.drawn = true;
    }

    /// A list still going on, `list`: its items but the last onto the
    /// screen. Where the last starts in `list`: the items before it leave
    /// the text, and the list goes on from it.
    fn items(&mut self, list: &str, width: usize, out: &mut Vec<Line>) -> usize {
        let drawn = self.draw(list, width, Rest::Coming);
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
    /// text, its opening fence stays, and its colouring goes on from where
    /// the body left it.
    fn lines(&mut self, fence: &str, width: usize, out: &mut Vec<Line>) -> usize {
        let drawn = self.draw(fence, width, Rest::Coming);
        self.show(&drawn, drawn.lines.len(), width, out);
        self.code = drawn.code;
        let body = fence.find('\n').map_or(fence.len(), |at| at + 1);
        self.given = self.draw(&fence[..body], width, Rest::Coming).lines.len();
        body
    }

    /// Each of `pieces` of `src`, whole: what of it is not on the screen
    /// yet; `rest`: whether more of the answer may come after `src`.
    fn give_whole(
        &mut self,
        src: &str,
        pieces: &[Piece],
        width: usize,
        rest: Rest,
        out: &mut Vec<Line>,
    ) {
        for piece in pieces {
            let drawn = self.draw(&src[piece.start..piece.end], width, rest);
            self.show(&drawn, drawn.lines.len(), width, out);
            self.given = 0;
            self.started = false;
            self.width = None;
            self.list = None;
            self.code = None;
        }
    }
}
