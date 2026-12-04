//! The model's answer in the transcript. Its text streams in pieces: what
//! will not change goes into the scrollback, and the rest shows in the
//! pane meanwhile, drawn again at each frame. As markdown (`markdown =
//! auto`, PLAN D78) the line mode's own [`markdown::Feed`] decides both,
//! so the pane lets out what the line mode writes, when it writes it (a
//! code line, a list item, a whole paragraph), set in the transcript's
//! grid as the line mode sets it ([`Lead`]); as plain text, a line at a
//! time. Nothing in either can act on the terminal ([`inert`]).

use crate::{
    markdown::{self, Line, Span},
    render::{Lead, inert},
};

/// The answer being written: what it holds back of it.
pub(super) enum Answer {
    Markdown(markdown::Feed, Lead),
    /// Plain text: the line still being written.
    Plain(String),
}

impl Answer {
    /// An answer drawn as markdown (`markdown`) or as plain text.
    pub(super) fn new(markdown: bool) -> Self {
        if markdown {
            Self::Markdown(markdown::Feed::default(), Lead::default())
        } else {
            Self::Plain(String::new())
        }
    }

    /// A piece of the answer: the lines it lets out, at `width` columns.
    pub(super) fn push(&mut self, text: &str, width: u16) -> Vec<Line> {
        match self {
            Self::Markdown(feed, lead) => lead.set(feed.push(text, room(width))),
            Self::Plain(pending) => {
                pending.push_str(text);
                let whole = pending.rfind('\n').map_or(0, |at| at + 1);
                plain(&pending.drain(..whole).collect::<String>())
            }
        }
    }

    /// The answer has ended (or a thought, a tool call or the turn's end
    /// comes after it): every line it holds, at `width` columns.
    pub(super) fn finish(&mut self, width: u16) -> Vec<Line> {
        match self {
            Self::Markdown(feed, lead) => {
                let rows = lead.set(feed.finish(room(width)));
                lead.end();
                rows
            }
            Self::Plain(pending) => plain(&std::mem::take(pending)),
        }
    }

    /// What it holds, drawn as it stands at `width` columns; None when it
    /// holds nothing.
    pub(super) fn open(&mut self, width: u16) -> Option<Vec<Line>> {
        let lines = match self {
            Self::Markdown(feed, lead) => lead.peek(feed.held(room(width))),
            Self::Plain(pending) => plain(pending),
        };
        (!lines.is_empty()).then_some(lines)
    }
}

/// The columns the markdown is drawn in on a screen `width` wide.
fn room(width: u16) -> usize {
    Lead::room(usize::from(width))
}

/// Plain answer text, a line per line (its last line break ends a line;
/// no text, no line).
fn plain(text: &str) -> Vec<Line> {
    if text.is_empty() {
        return Vec::new();
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    inert(text)
        .split('\n')
        .map(|line| Line::from(vec![Span::plain(line)]))
        .collect()
}

#[cfg(test)]
mod tests;
