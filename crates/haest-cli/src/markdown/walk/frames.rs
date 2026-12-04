//! The containers a line is drawn in (a quote, a list, an item) and what
//! they put in front of it: a quote's bar, an item's marker on its first
//! line and as many spaces after. A blank line sets a block off from the
//! one before it in the same container.

use super::{Item, Walk};
use crate::markdown::line::{self, DIM, Line, Span};

/// A list's bullet by how deep it is nested.
const BULLETS: [&str; 3] = ["•", "◦", "▪"];

pub(super) struct Frame {
    pub(super) kind: Kind,
    /// Blocks drawn in it so far: a blank line goes before the next.
    pub(super) blocks: usize,
}

pub(super) enum Kind {
    Quote,
    /// The number of its next item; None for bullets.
    List(Option<u64>),
    /// A list item or a footnote: its marker, and whether a line carries it.
    Item {
        marker: Vec<Span>,
        marked: bool,
    },
}

impl Frame {
    pub(super) fn of(kind: Kind) -> Self {
        Self { kind, blocks: 0 }
    }
}

impl Walk {
    /// A block starts: what was being gathered ends, and a blank line sets
    /// it off from the block before it in the same container. A `list`
    /// inside an item follows its item's text with none.
    pub(super) fn begin(&mut self, list: bool) {
        self.end_run();
        let in_item = matches!(self.frames.last(), Some(f) if matches!(f.kind, Kind::Item { .. }));
        let blocks = match self.frames.last_mut() {
            Some(frame) => &mut frame.blocks,
            None => &mut self.blocks,
        };
        let gap = *blocks > 0 && !(list && in_item);
        *blocks += 1;
        if gap {
            self.blank();
        }
    }

    /// A container block starts.
    pub(super) fn open(&mut self, kind: Kind) {
        self.begin(false);
        self.frames.push(Frame::of(kind));
    }

    /// A list starts, numbered from `first` (None: bulleted). A top-level
    /// one goes on with the number the walk was handed, if any.
    pub(super) fn list(&mut self, first: Option<u64>) {
        let first = match (first, self.frames.is_empty()) {
            (Some(own), true) => Some(self.number.take().unwrap_or(own)),
            (first, _) => first,
        };
        self.begin(true);
        self.frames.push(Frame::of(Kind::List(first)));
    }

    /// An item of the list it is in, its marker by its number or depth;
    /// `at`, where its line starts in the markdown.
    pub(super) fn item(&mut self, at: usize) {
        let top = matches!(
            self.frames.as_slice(),
            [Frame {
                kind: Kind::List(_),
                ..
            }]
        );
        let depth = self
            .frames
            .iter()
            .filter(|f| matches!(f.kind, Kind::List(_)));
        let bullet = BULLETS[depth.count().saturating_sub(1) % BULLETS.len()];
        let number = match self.frames.last_mut() {
            Some(Frame {
                kind: Kind::List(Some(n)),
                ..
            }) => {
                let number = *n;
                *n = n.saturating_add(1);
                Some(number)
            }
            _ => None,
        };
        if top {
            let line = self.out.len();
            self.items.push(Item { line, at, number });
        }
        let marker = number.map_or_else(|| format!("{bullet} "), |n| format!("{n}. "));
        self.frames.push(Frame::of(Kind::Item {
            marker: vec![Span::plain(marker)],
            marked: false,
        }));
    }

    /// An item or a footnote ends; an empty one still shows its marker.
    pub(super) fn end_item(&mut self) {
        self.end_run();
        if let Some(Frame {
            kind: Kind::Item { marked: false, .. },
            ..
        }) = self.frames.last()
        {
            self.line(Line::default());
        }
        self.frames.pop();
    }

    /// `body` as the next line, behind its containers' prefix.
    pub(super) fn line(&mut self, mut body: Line) {
        let mut spans = Vec::new();
        for frame in &mut self.frames {
            match &mut frame.kind {
                Kind::Quote => spans.push(Span::styled("│ ", DIM)),
                Kind::List(_) => {}
                Kind::Item { marker, marked } if !*marked => {
                    spans.extend(marker.iter().cloned());
                    *marked = true;
                }
                Kind::Item { marker, .. } => {
                    spans.push(Span::plain(" ".repeat(line::width(marker))));
                }
            }
        }
        let width = line::width(&spans);
        body.set_in(spans, width);
        self.out.push(body);
    }

    /// An empty line between two blocks: the quotes' bars, no trailing
    /// spaces.
    pub(super) fn blank(&mut self) {
        let mut spans: Vec<Span> = self
            .frames
            .iter()
            .filter_map(|frame| match &frame.kind {
                Kind::Quote => Some(Span::styled("│ ", DIM)),
                Kind::List(_) => None,
                Kind::Item { marker, .. } => Some(Span::plain(" ".repeat(line::width(marker)))),
            })
            .collect();
        while spans.last().is_some_and(|s| s.text.trim().is_empty()) {
            spans.pop();
        }
        if let Some(last) = spans.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        self.out.push(Line::from(spans));
    }

    /// The columns a line has after its containers' prefix (1 at least).
    pub(super) fn room(&self) -> usize {
        let prefix: usize = self
            .frames
            .iter()
            .map(|frame| match &frame.kind {
                Kind::Quote => 2,
                Kind::List(_) => 0,
                Kind::Item { marker, .. } => line::width(marker),
            })
            .sum();
        self.width.saturating_sub(prefix).max(1)
    }
}
