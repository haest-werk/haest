//! One block of markdown, pulldown-cmark's events, drawn as styled lines at
//! a width. Containers (a quote, a list item) put their prefix in front of
//! each line ([`frames`]). Paragraphs and headings wrap in the room left;
//! code keeps its lines. A list draws the same tight or loose (no blank
//! line between items), so an item never changes once the next one has
//! started.

mod frames;
mod inline;

use std::{mem::take, ops::Range};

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

/// `src`, markdown, at `width` columns. Text the parser reads as no block
/// (a link's definition) shows as it is, dimmed: its URL is not lost.
pub(super) fn draw(src: &str, width: usize) -> Drawn {
    let mut walk = Walk {
        width,
        ..Walk::default()
    };
    let (mut depth, mut covered) = (0usize, 0);
    for (event, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        if depth == 0 {
            walk.loose(src.get(covered..range.start).unwrap_or_default());
            covered = range.end;
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        walk.event(event, src, range);
    }
    walk.loose(src.get(covered..).unwrap_or_default());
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

/// A code block being read: what it is drawn as, whether it is fenced (an
/// indented one has no fence to close), its text and where that ends.
struct Code {
    fence: Fence,
    fenced: bool,
    body: String,
    body_end: Option<usize>,
}

enum Run {
    /// A paragraph or a heading: wrapped once it ends.
    Wrapped,
    /// A table cell: the table lays it out.
    Cell,
}

impl Walk {
    /// `event`, read from `range` of `src`.
    fn event(&mut self, event: Event<'_>, src: &str, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, &src[range]),
            Event::End(tag) => self.end(tag, src, &range),
            Event::Text(text) => match &mut self.code {
                Some(code) => {
                    code.body.push_str(&text);
                    code.body_end = Some(range.end);
                }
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
                let (fence, fenced) = match &kind {
                    CodeBlockKind::Fenced(info) => (fence(info), true),
                    CodeBlockKind::Indented => (fence(""), false),
                };
                self.code = Some(Code {
                    fence,
                    fenced,
                    body: String::new(),
                    body_end: None,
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

    /// The end of `tag`, which ran over `range` of `src`.
    fn end(&mut self, tag: TagEnd, src: &str, range: &Range<usize>) {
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
                    let closed = !code.fenced || closed(src, range, code.body_end);
                    let lines = code.fence.draw(&code.body, self.room(), closed);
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

    /// `text` between blocks, which the parser reads as none (a link's
    /// definition): each line as it is, dimmed, a block of its own.
    fn loose(&mut self, text: &str) {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let Some(first) = lines.next() else {
            return;
        };
        self.begin(false);
        for line in std::iter::once(first).chain(lines) {
            self.wrapped(&[Span::styled(shown(line), DIM)]);
        }
    }
}
