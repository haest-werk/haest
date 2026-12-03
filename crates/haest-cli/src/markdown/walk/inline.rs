//! Inline markdown: text in its styles (emphasis, strong, strikethrough,
//! code), links and images with their URL after them, line breaks, task
//! boxes. Raw HTML, a footnote's reference and maths show as their text.

use pulldown_cmark::{Event, HeadingLevel, Tag, TagEnd};

use super::{Walk, frames::Kind};
use crate::markdown::{
    ansi::openable,
    line::{self, BREAK, Color, DIM, Modifier, Span, Style},
    one_line,
};

const CODE: Style = Style::fg(Color::Cyan);

/// A link or an image open: its URL as shown, the URL its text opens (only
/// one a terminal may be handed), and where its text starts in the run.
pub(super) struct Link {
    url: String,
    opens: Option<String>,
    from: usize,
    image: bool,
}

/// How a heading of `level` looks.
pub(super) fn heading(level: HeadingLevel) -> Style {
    let bold = Modifier::BOLD;
    match level {
        HeadingLevel::H1 => Style::fg(Color::Magenta).add(bold),
        HeadingLevel::H2 => Style::fg(Color::Blue).add(bold),
        _ => Style::of(bold),
    }
}

impl Walk {
    pub(super) fn inline(&mut self, event: Event<'_>) {
        match event {
            Event::Code(text) => self.text(&text, CODE),
            Event::InlineHtml(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.text(&text, Style::default());
            }
            // As it is written, whether its definition is known yet or not.
            Event::FootnoteReference(label) => self.text(&format!("[^{label}]"), Style::default()),
            Event::SoftBreak => self.text(" ", Style::default()),
            Event::HardBreak => {
                self.ensure_run();
                line::push(&mut self.spans, Span::plain(BREAK));
            }
            Event::TaskListMarker(done) => self.task(done),
            // Handled by the walker.
            _ => {}
        }
    }

    pub(super) fn start_inline(&mut self, tag: Tag<'_>) {
        let add = match tag {
            Tag::Emphasis => Modifier::ITALIC,
            Tag::Strong => Modifier::BOLD,
            Tag::Strikethrough => Modifier::CROSSED_OUT,
            Tag::Link { dest_url, .. } => return self.link(&dest_url, false),
            Tag::Image { dest_url, .. } => return self.link(&dest_url, true),
            // Not turned on (super- and subscript, definition lists,
            // metadata): their text shows as text.
            _ => return,
        };
        self.styles.push(Style::of(add));
    }

    pub(super) fn end_inline(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link | TagEnd::Image => self.end_link(),
            _ => {}
        }
    }

    /// The model's `text` in the run, inert, in the styles open and `style`.
    pub(super) fn text(&mut self, text: &str, style: Style) {
        self.ensure_run();
        let open = self
            .styles
            .iter()
            .fold(Style::default(), |a, s| a.patch(*s));
        let span = Span {
            text: one_line(text),
            style: open.patch(style),
            link: self.links.last().and_then(|l| l.opens.clone()),
        };
        line::push(&mut self.spans, span);
    }

    /// Text outside a paragraph (a tight list item's) starts one.
    fn ensure_run(&mut self) {
        if self.run.is_none() {
            self.open_run();
        }
    }

    fn link(&mut self, url: &str, image: bool) {
        self.ensure_run();
        self.links.push(Link {
            url: one_line(url),
            opens: openable(url).then(|| url.to_owned()),
            from: self.spans.iter().map(|s| s.text.len()).sum(),
            image,
        });
        if image {
            self.styles.push(Style::of(Modifier::ITALIC));
            self.text("[image: ", Style::default());
        } else {
            self.styles.push(Style::of(Modifier::UNDERLINED));
        }
    }

    /// A link's or an image's URL after its text, dimmed, unless the text
    /// is the URL already (`<https://...>`).
    fn end_link(&mut self) {
        let Some(link) = self.links.last() else {
            return;
        };
        if link.image {
            self.text("]", Style::default());
        }
        self.styles.pop();
        let Some(link) = self.links.pop() else {
            return;
        };
        let run: String = self.spans.iter().map(|s| s.text.as_str()).collect();
        if link.image || run.get(link.from..) != Some(link.url.as_str()) {
            let span = Span {
                text: format!(" ({})", link.url),
                style: DIM,
                link: link.opens,
            };
            line::push(&mut self.spans, span);
        }
    }

    /// The item it is in is a task: a box in place of its bullet.
    fn task(&mut self, done: bool) {
        let item = self
            .frames
            .iter_mut()
            .rev()
            .find_map(|f| match &mut f.kind {
                Kind::Item { marker, marked } if !*marked => Some(marker),
                _ => None,
            });
        if let Some(marker) = item {
            let check = if done {
                Span::styled("[x]", Style::fg(Color::Green))
            } else {
                Span::plain("[ ]")
            };
            *marker = vec![check, Span::plain(" ")];
        }
    }
}
