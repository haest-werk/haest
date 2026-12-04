//! How a line is colored where color shows: the work's own lines dim, the
//! model's thinking dim and italic, a failure and a warning in their
//! colors ([`crate::palette`]), the answer plain. A line keeps its tone
//! until it is written, where it is painted (stderr, the prompt) or drawn
//! (the TUI's pane), both from the one style here.

use std::io::Write;

use super::Renderer;
use crate::{
    markdown::{self, Line, Modifier, Span, Style},
    palette,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Dim,
    /// The model's thinking: set apart from the work's own dim lines.
    Thought,
    Error,
    Warning,
}

impl Tone {
    /// How it looks, in the line mode and the pane alike.
    pub(crate) fn style(self) -> Style {
        match self {
            Self::Plain => Style::default(),
            Self::Dim => Style::of(Modifier::DIM),
            Self::Thought => Style::of(Modifier::DIM | Modifier::ITALIC),
            Self::Error => Style::fg(palette::current().error),
            Self::Warning => Style::fg(palette::current().warning),
        }
    }

    /// This tone with no color (`NO_COLOR`): its modifiers alone, so a
    /// dim line stays dim and a red one is plain.
    pub(crate) fn uncolored(self) -> Self {
        match self {
            Self::Plain | Self::Error | Self::Warning => Self::Plain,
            Self::Dim | Self::Thought => self,
        }
    }

    /// `text` in this tone for a terminal, as the answer's markdown is
    /// written ([`markdown::ansi`]); with no `color`, as it is.
    pub(crate) fn paint(self, text: &str, color: bool) -> String {
        if !color || self == Self::Plain {
            return text.to_owned();
        }
        markdown::ansi(&Line::from(vec![Span::styled(text, self.style())]), false)
    }
}

/// `line` with no color (`NO_COLOR`): each span in its modifiers alone, and
/// no background past its text.
pub(crate) fn uncolored(mut line: Line) -> Line {
    for span in &mut line.spans {
        span.style = Style::of(span.style.add);
    }
    line.fill = None;
    line
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// `NO_COLOR` is set (`no_color`): every line it writes, the answer's
    /// and its own, carries no color; bold, dim and the rest stay
    /// (no-color.org).
    pub(crate) fn with_no_color(mut self, no_color: bool) -> Self {
        self.no_color = no_color;
        self
    }

    /// `NO_COLOR` is set: what draws for this renderer (the TUI's pane)
    /// draws no color either.
    pub(crate) fn no_color(&self) -> bool {
        self.no_color
    }
}

#[cfg(test)]
mod tests {
    use super::{Tone, uncolored};
    use crate::markdown::{Color, Line, Modifier, Span, Style};

    /// The SGR codes the line mode always wrote for each tone.
    #[test]
    fn each_tone_paints_as_it_always_did() {
        assert_eq!(Tone::Dim.paint("a", true), "\x1b[2ma\x1b[0m");
        assert_eq!(Tone::Error.paint("a", true), "\x1b[31ma\x1b[0m");
        assert_eq!(Tone::Warning.paint("a\nb", true), "\x1b[33ma\nb\x1b[0m");
        assert_eq!(Tone::Plain.paint("a", true), "a");
        assert_eq!(Tone::Error.paint("a", false), "a");
    }

    /// With `NO_COLOR` no tone has a color, and each keeps its modifiers.
    #[test]
    fn no_tone_has_a_color_with_no_color() {
        for tone in [
            Tone::Plain,
            Tone::Dim,
            Tone::Thought,
            Tone::Error,
            Tone::Warning,
        ] {
            let style = tone.uncolored().style();
            assert_eq!(style.fg, None, "{tone:?}");
            assert_eq!(style.add, tone.style().add, "{tone:?}");
        }
    }

    /// A line with no color keeps its text and its modifiers.
    #[test]
    fn a_line_with_no_color_keeps_its_text_and_modifiers() {
        let bold = Modifier::BOLD;
        let line = Line::from(vec![
            Span::styled("def", Style::fg(Color::Magenta)),
            Span::plain(" f"),
            Span::styled("# c", Style::fg(Color::Green).add(bold)),
        ]);
        let plain = uncolored(line.clone());
        assert_eq!(plain.text(), line.text());
        assert!(plain.spans.iter().all(|s| s.style.fg.is_none()));
        assert_eq!(plain.spans[2].style.add, bold);
    }
}
