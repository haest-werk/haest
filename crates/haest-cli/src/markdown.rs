//! The model's answer drawn as markdown at a terminal (`markdown = auto`):
//! pulldown-cmark's events drawn as styled lines at a width ([`Line`]: text
//! and style spans), written for the terminal as ANSI ([`ansi`](fn@ansi)).
//! The lines are the seam a TUI draws through ratatui, so both show what one
//! renderer drew. [`Feed`] decides, as the answer streams, what can be drawn
//! yet, for both: the line mode writes what it lets out, the TUI's pane too,
//! and shows what it still holds live.
//!
//! Everything the model wrote goes through [`inert`] before haest adds an
//! escape of its own, so nothing in a cell, a link or a code block can act
//! on the terminal.

mod ansi;
mod fence;
mod line;
mod stream;
mod table;
mod walk;
mod wrap;

pub(crate) use self::{
    ansi::{ansi, erase, fill, openable},
    fence::anvil_fences,
    line::{Color, DIM, Fill, Line, Modifier, Span, Style},
    stream::Feed,
    wrap::{Break, WORDS, keep, kept_rows, tabs, wrap},
};
use crate::render::inert;

/// The model's `text` as a span holds it: inert, on one line (a tab or a
/// line break as a space; wrapping decides where lines break).
pub(crate) fn one_line(text: &str) -> String {
    inert(text).replace(['\t', '\n'], " ")
}

/// `text` in `width` columns: its start, then `…`. What is kept is
/// measured whole, as a terminal draws it: a character's own width can say
/// less (`❤` with U+FE0F draws two columns, its characters add up to one).
pub(crate) fn cut_end(text: &str, width: usize) -> String {
    use unicode_width::UnicodeWidthStr;

    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept = String::new();
    for c in text.chars() {
        kept.push(c);
        if kept.width() + 1 > width {
            kept.pop();
            break;
        }
    }
    kept + "…"
}

/// `src`, markdown, drawn whole at `width` columns: a block's own markdown
/// inside a fenced block (an ANVIL note's body).
pub(crate) fn lines(src: &str, width: usize) -> Vec<Line> {
    walk::draw(src, width, None, None, walk::Rest::Ended).lines
}

#[cfg(test)]
pub(crate) mod tests;
