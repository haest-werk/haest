//! The blocks drawn whole once read: code (as its fence says, [`fence`]),
//! raw HTML (as text) and tables ([`Table`]).

use std::{mem::take, ops::Range};

use pulldown_cmark::{CodeBlockKind, Tag, TagEnd};

use super::{Rest, Run, Walk};
use crate::{
    highlight::Highlighter,
    markdown::{
        fence::{End, Fence, closed, fence},
        line::Span,
        one_line,
        table::Table,
    },
};

/// A code block being read: what it is drawn as, whether it is fenced (an
/// indented one has no fence to close), its text and where that ends, and
/// where its colouring starts.
pub(super) struct Code {
    fence: Fence,
    fenced: bool,
    body: String,
    body_end: Option<usize>,
    highlighter: Highlighter,
}

impl Code {
    /// `text` of its body, which ends at `end` of the markdown.
    pub(super) fn text(&mut self, text: &str, end: usize) {
        self.body.push_str(text);
        self.body_end = Some(end);
    }
}

impl Walk {
    /// A code block starts: the first one drawn goes on with the colouring
    /// handed in ([`Walk::resume`]), any other starts its own. What was
    /// being gathered ends here; the blank row before it waits until it
    /// draws a row ([`Walk::end_code`]).
    pub(super) fn start_code(&mut self, kind: &CodeBlockKind<'_>) {
        self.end_run();
        let (fence, fenced) = match kind {
            CodeBlockKind::Fenced(info) => (fence(info), true),
            CodeBlockKind::Indented => (fence(""), false),
        };
        let highlighter = self.resume.take().unwrap_or_else(|| fence.highlighter());
        self.code = Some(Code {
            fence,
            fenced,
            body: String::new(),
            body_end: None,
            highlighter,
        });
    }

    /// The code block, which ran over `range` of `src`, drawn: closed once
    /// its closing fence has come, cut off when it never came and nothing
    /// more of `src` will. A block that draws no row (code with no lines)
    /// is not set off from the one before: it is not there.
    pub(super) fn end_code(&mut self, src: &str, range: &Range<usize>) {
        if let Some(mut code) = self.code.take() {
            let end = match self.rest {
                _ if !code.fenced || closed(src, range, code.body_end) => End::Closed,
                Rest::Coming => End::Open,
                Rest::Ended => End::Cut,
            };
            let room = self.room();
            let lines = code
                .fence
                .draw(&code.body, room, end, &mut code.highlighter);
            if !lines.is_empty() {
                self.begin(false);
            }
            lines.into_iter().for_each(|l| self.line(l.spans));
            self.highlighted = Some(code.highlighter);
        }
    }

    /// Raw HTML, each line as text.
    pub(super) fn end_html(&mut self) {
        for text in self.html.take().unwrap_or_default().lines() {
            self.wrapped(&[Span::plain(one_line(text))]);
        }
    }

    /// A table, a row or a cell starts; `src`, its markdown.
    pub(super) fn start_table(&mut self, tag: Tag<'_>, src: &str) {
        match tag {
            Tag::Table(aligns) => {
                self.begin(false);
                self.table = Some(Table::new(aligns));
            }
            // GFM reads every line up to a blank one as a row: one with
            // no `|` is the prose after the table.
            Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.row(!src.contains('|'));
                }
            }
            Tag::TableCell => self.run = Some(Run::Cell),
            _ => {}
        }
    }

    /// A cell ends (it goes in the table) or the table does (it is drawn).
    pub(super) fn end_table(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::TableCell => {
                self.run = None;
                let cell = take(&mut self.spans);
                if let Some(table) = &mut self.table {
                    table.cell(cell);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    let lines = table.draw(self.room());
                    lines.into_iter().for_each(|l| self.line(l.spans));
                }
            }
            _ => {}
        }
    }
}
