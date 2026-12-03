//! The model's answer drawn as markdown at a terminal (`markdown = auto`):
//! pulldown-cmark's events drawn as styled lines at a width ([`Line`]: text
//! and style spans), written for the terminal as ANSI ([`ansi`]). The lines
//! are the seam a TUI draws through ratatui, so both show what one renderer
//! drew. [`Feed`] decides, as the answer streams, what can be drawn yet.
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
    ansi::{ansi, openable},
    fence::anvil_fences,
    line::{Color, DIM, Line, Modifier, Span, Style},
    stream::{Feed, settled},
    wrap::wrap,
};
use crate::render::inert;

/// `src`, whole top-level pieces of markdown ([`settled`]), drawn at
/// `width` columns.
pub(crate) fn draw(src: &str, width: usize) -> Vec<Line> {
    walk::draw(src, width, None).lines
}

/// The model's `text` as a span holds it: inert, on one line (a tab or a
/// line break as a space; wrapping decides where lines break).
pub(crate) fn one_line(text: &str) -> String {
    inert(text).replace(['\t', '\n'], " ")
}

/// `src`, markdown, drawn whole at `width` columns: a block's own markdown
/// inside a fenced block (an ANVIL note's body).
pub(crate) fn lines(src: &str, width: usize) -> Vec<Line> {
    walk::draw(src, width, None).lines
}

#[cfg(test)]
pub(crate) mod tests;
