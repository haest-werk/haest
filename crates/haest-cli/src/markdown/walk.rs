//! One block of markdown, pulldown-cmark's events, drawn as styled lines at
//! a width. Containers (a quote, a list item) put their prefix in front of
//! each line ([`frames`]). Paragraphs and headings wrap in the room left;
//! code keeps its lines. A list draws the same tight or loose (no blank
//! line between items), so an item never changes once the next one has
//! started.

mod frames;
mod inline;

use std::mem::take;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use self::{
    frames::{Frame, Kind},
    inline::Link,
};
use super::{
    fence::{Fence, closed, fence},
    line::{Line, Modifier, Span, Style},
    shown,
    table::Table,
    wrap::wrap,
};

/// What haest reads as markdown: CommonMark, and GitHub's tables,
/// strikethrough, task lists and footnotes.
pub(super) const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_FOOTNOTES);

const DIM: Style = Style::of(Modifier::DIM);

/// A block drawn: its lines, and the line each item starts at when the
/// block is a list (the stream shows every item but the last while the
/// list goes on).
pub(super) struct Drawn {
    pub(super) lines: Vec<Line>,
    pub(super) items: Vec<usize>,
}

/// `src`, one block's markdown, at `width` columns.
pub(super) fn draw(src: &str, width: usize) -> Drawn {
    let mut walk = Walk {
        width,
        ..Walk::default()
    };
    for (event, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        walk.event(event, &src[range]);
    }
    walk.end_run();
    Drawn {
        lines: walk.out,
        items: walk.items,
    }
}

#[derive(Default)]
struct Walk {
    width: usize,
    out: Vec<Line>,
    items: Vec<usize>,
    /// The containers the next line is in, outermost first.
    frames: Vec<Frame>,
    /// Blocks drawn outside every container.
    blocks: usize,
    /// Inline text being gathered, and where it goes.
    run: Option<Run>,
    spans: Vec<Span>,
    /// Inline styles open, outermost first.
    styles: Vec<Style>,
    links: Vec<Link>,
    code: Option<Code>,
    html: Option<String>,
    table: Option<Table>,
}

/// A code block being read: what it is drawn as, whether its closing fence
/// came, and its text.
struct Code {
    fence: Fence,
    closed: bool,
    body: String,
}

enum Run {
    /// A paragraph or a heading: wrapped once it ends.
    Wrapped,
    /// A table cell: the table lays it out.
    Cell,
}

impl Walk {
    fn event(&mut self, event: Event<'_>, src: &str) {
        match event {
            Event::Start(tag) => self.start(tag, src),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some(code) => code.body.push_str(&text),
                None => self.text(&text, Style::default()),
            },
            Event::Html(text) => match &mut self.html {
                Some(html) => html.push_str(&text),
                None => self.text(&text, Style::default()),
            },
            Event::Rule => {
                self.begin(false);
                let rule = "─".repeat(self.room());
                self.line(vec![Span::styled(rule, DIM)]);
            }
            other => self.inline(other),
        }
    }

    fn start(&mut self, tag: Tag<'_>, src: &str) {
        match tag {
            Tag::Paragraph => self.open_run(),
            Tag::Heading { level, .. } => {
                self.open_run();
                self.styles.push(inline::heading(level));
            }
            Tag::BlockQuote(_) => self.open(Kind::Quote),
            Tag::List(start) => {
                self.begin(true);
                self.frames.push(Frame::of(Kind::List(start)));
            }
            Tag::Item => self.item(),
            Tag::FootnoteDefinition(label) => {
                let marker = vec![Span::styled(format!("[^{}]: ", shown(&label)), DIM)];
                self.open(Kind::Item {
                    marker,
                    shown: false,
                });
            }
            Tag::CodeBlock(kind) => {
                self.begin(false);
                let (fence, closed) = match &kind {
                    CodeBlockKind::Fenced(info) => (fence(info), closed(src)),
                    CodeBlockKind::Indented => (fence(""), true),
                };
                self.code = Some(Code {
                    fence,
                    closed,
                    body: String::new(),
                });
            }
            Tag::HtmlBlock => {
                self.begin(false);
                self.html = Some(String::new());
            }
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
            other => self.start_inline(other),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.end_run(),
            TagEnd::Heading(_) => {
                self.end_run();
                self.styles.pop();
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) => {
                self.end_run();
                self.frames.pop();
            }
            TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.end_run();
                // An empty item still shows its marker.
                if let Some(Frame {
                    kind: Kind::Item { shown: false, .. },
                    ..
                }) = self.frames.last()
                {
                    self.line(Vec::new());
                }
                self.frames.pop();
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    let lines = code.fence.draw(&code.body, self.room(), code.closed);
                    lines.into_iter().for_each(|l| self.line(l.spans));
                }
            }
            TagEnd::HtmlBlock => {
                for text in self.html.take().unwrap_or_default().lines() {
                    self.wrapped(&[Span::plain(shown(text))]);
                }
            }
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
            other => self.end_inline(other),
        }
    }

    /// A paragraph starts (or text an item holds with none).
    fn open_run(&mut self) {
        self.begin(false);
        self.run = Some(Run::Wrapped);
    }

    /// The paragraph or heading gathered, wrapped.
    fn end_run(&mut self) {
        if let Some(Run::Wrapped) = self.run {
            self.run = None;
            let spans = take(&mut self.spans);
            self.wrapped(&spans);
        }
    }

    fn wrapped(&mut self, spans: &[Span]) {
        for row in wrap(spans, self.room()) {
            self.line(row.spans);
        }
    }
}
