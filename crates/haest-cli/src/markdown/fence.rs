//! What a fenced block becomes, decided by its info string in one place:
//! [`fence`]. A block of a kind of its own (ANVIL's ```` ```anvil ````) is
//! claimed there, with how it streams and how it draws, and neither the
//! walker nor the stream changes for it. Every fence is code today.

use unicode_width::UnicodeWidthChar;

use super::{
    line::{Line, Modifier, Span, Style},
    shown,
    wrap::wrap,
};
use crate::render::inert;

/// What a fenced block is drawn as.
pub(super) enum Fence {
    /// Code, in its language (the info string's first word; may be empty).
    Code(String),
}

/// What a fenced block whose info string is `info` becomes. An indented
/// code block has none: `""`.
pub(super) fn fence(info: &str) -> Fence {
    Fence::Code(shown(info.split_whitespace().next().unwrap_or("")))
}

impl Fence {
    /// Whether its lines may be shown while the block is still open, as
    /// they come: a line of code never changes once it is whole. One that
    /// does not stream is held until its closing fence.
    pub(super) fn streams(&self) -> bool {
        match self {
            Self::Code(_) => true,
        }
    }

    /// Its lines for `body`, the text after the opening fence, at `width`
    /// columns; `closed`: its closing fence has come. Drawn open, its lines
    /// are the first lines of it drawn closed. A line of code wider than
    /// `width` stays one line: code is never wrapped.
    pub(super) fn draw(&self, body: &str, width: usize, closed: bool) -> Vec<Line> {
        match self {
            Self::Code(language) => code(language, body, width, closed),
        }
    }
}

/// A fenced block's text, `block`, ends in its closing fence: the opening
/// fence's character, at least as many times, alone on its last line.
pub(super) fn closed(block: &str) -> bool {
    let mut lines = block.trim_end_matches('\n').lines();
    let Some(open) = lines.next().map(str::trim_start) else {
        return false;
    };
    let Some(c) = open.chars().next() else {
        return false;
    };
    let n = open.chars().take_while(|&x| x == c).count();
    lines.next_back().is_some_and(|last| {
        let last = last.trim();
        last.len() >= n && last.chars().all(|x| x == c)
    })
}

const DIM: Style = Style::of(Modifier::DIM);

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
