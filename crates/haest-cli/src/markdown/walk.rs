//! Markdown, pulldown-cmark's events, drawn as styled lines at a width.
//! Containers (a quote, a list item) put their prefix in front of each line
//! ([`frames`]); code, raw HTML and tables are drawn whole ([`leaves`]).
//! Paragraphs and headings wrap in the room left. A list draws the same
//! tight or loose (no blank line between items), so an item never changes
//! once the next one has started.

mod frames;
mod inline;
mod leaves;

use std::{mem::take, ops::Range};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use self::{
    frames::{Frame, Kind},
    inline::Link,
    leaves::Code,
};
use super::{
    line::{DIM, Line, Span, Style},
    one_line,
    table::Table,
    wrap::{WORDS, wrap},
};
use crate::highlight::Highlighter;

/// What haest reads as markdown: CommonMark, and GitHub's tables,
/// strikethrough, task lists and footnotes.
const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_FOOTNOTES);

/// Markdown drawn: its lines, the items of the list it starts with, if it
/// is one (the stream shows every item but the last while the list goes
/// on), and where the colouring of its last code block stands at its end (a
/// fence the stream shows line by line goes on from there).
pub(super) struct Drawn {
    pub(super) lines: Vec<Line>,
    pub(super) items: Vec<Item>,
    pub(super) code: Option<Highlighter>,
}

/// An item of a top-level list: the line it is drawn from, where its text
/// starts (its line's start in the markdown drawn), and its number (None
/// in a bulleted list).
pub(super) struct Item {
    pub(super) line: usize,
    pub(super) at: usize,
    pub(super) number: Option<u64>,
}

/// Whether more of the markdown drawn may still come, which decides what a
/// fence it leaves open is.
#[derive(Clone, Copy, Default)]
pub(super) enum Rest {
    /// More may come: a fence left open is drawn as far as it got.
    #[default]
    Coming,
    /// All of it has come: a fence left open was cut off, and says so.
    Ended,
}

/// `src`, markdown, at `width` columns; `number`: a top-level list it
/// starts with goes on with this number (its first items were drawn
/// before); `code`: a fence it starts with goes on with this colouring (its
/// first lines were drawn before); `rest`: whether more of it may come.
/// Text the parser reads as no block (a link's definition) shows as it is,
/// dimmed: its URL is not lost.
pub(super) fn draw(
    src: &str,
    width: usize,
    number: Option<u64>,
    code: Option<Highlighter>,
    rest: Rest,
) -> Drawn {
    let mut walk = Walk {
        width,
        number,
        resume: code,
        rest,
        ..Walk::default()
    };
    steps(src, |step| match step {
        Step::Gap(gap) => walk.loose(src.get(gap).unwrap_or_default()),
        Step::Event { event, range, .. } => walk.event(event, src, range),
    });
    walk.end_run();
    Drawn {
        lines: walk.out,
        items: walk.items,
        code: walk.highlighted,
    }
}

/// One step through markdown ([`steps`]).
pub(super) enum Step<'a> {
    /// The text before a top-level block, from the end of the one before it
    /// to the start of the line it starts on, or after the last block: what
    /// the parser reads as no block (blank lines, a link's definition).
    Gap(Range<usize>),
    /// An event read from `range`, `depth` blocks in: a top-level block
    /// starts (or a rule is) at 0, its own end and what is directly in it
    /// are at 1.
    Event {
        event: Event<'a>,
        range: Range<usize>,
        depth: usize,
    },
}

/// `src`'s events in order, with the gap before each top-level block and
/// the one after the last: the one walk the drawing and the stream both
/// read the text outside every block from.
pub(super) fn steps<'a>(src: &'a str, mut each: impl FnMut(Step<'a>)) {
    let (mut depth, mut covered) = (0usize, 0);
    for (event, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        if depth == 0 {
            each(Step::Gap(covered..line_start(src, range.start)));
            covered = range.end;
        }
        let at = depth;
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        each(Step::Event {
            event,
            range,
            depth: at,
        });
    }
    each(Step::Gap(covered..src.len()));
}

/// Where the line holding byte `at` of `src` starts.
fn line_start(src: &str, at: usize) -> usize {
    src[..at].rfind('\n').map_or(0, |i| i + 1)
}

#[derive(Default)]
struct Walk {
    width: usize,
    /// The number a top-level ordered list starts at instead of its own.
    number: Option<u64>,
    out: Vec<Line>,
    items: Vec<Item>,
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
    /// The colouring the first code block goes on with, until it starts.
    resume: Option<Highlighter>,
    /// Where the last code block drawn left its colouring.
    highlighted: Option<Highlighter>,
    rest: Rest,
    html: Option<String>,
    table: Option<Table>,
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
            Event::Start(tag) => self.start(tag, src, range),
            Event::End(tag) => self.end(tag, src, &range),
            Event::Text(text) => match &mut self.code {
                Some(code) => code.text(&text, range.end),
                None => self.text(&text, Style::default()),
            },
            Event::Html(text) => match &mut self.html {
                Some(html) => html.push_str(&text),
                None => self.text(&text, Style::default()),
            },
            Event::Rule => {
                self.begin(false);
                let rule = "─".repeat(self.room());
                self.line(Line::from(vec![Span::styled(rule, DIM)]));
            }
            other => self.inline(other),
        }
    }

    /// The start of `tag`, which runs over `range` of `src`.
    fn start(&mut self, tag: Tag<'_>, src: &str, range: Range<usize>) {
        match tag {
            Tag::Paragraph => self.open_run(),
            Tag::Heading { .. } => {
                self.open_run();
                self.styles.push(inline::HEADING);
            }
            Tag::BlockQuote(_) => self.open(Kind::Quote),
            Tag::List(first) => self.list(first),
            Tag::Item => self.item(line_start(src, range.start)),
            Tag::FootnoteDefinition(label) => {
                let marker = vec![Span::styled(format!("[^{}]: ", one_line(&label)), DIM)];
                self.open(Kind::Item {
                    marker,
                    marked: false,
                });
            }
            Tag::CodeBlock(kind) => self.start_code(&kind),
            Tag::HtmlBlock => {
                self.begin(false);
                self.html = Some(String::new());
            }
            tag @ (Tag::Table(_) | Tag::TableRow | Tag::TableCell) => {
                self.start_table(tag, &src[range]);
            }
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
            TagEnd::Item | TagEnd::FootnoteDefinition => self.end_item(),
            TagEnd::CodeBlock => self.end_code(src, range),
            TagEnd::HtmlBlock => self.end_html(),
            tag @ (TagEnd::Table | TagEnd::TableCell) => self.end_table(tag),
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
        for row in wrap(spans, self.room(), WORDS) {
            self.line(row);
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
            self.wrapped(&[Span::styled(one_line(line), DIM)]);
        }
    }
}
