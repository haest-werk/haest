//! How a line is coloured where colour shows: the work's own lines dim, a
//! failure red, a warning yellow, the answer plain. A line keeps its tone
//! until it is written, where it is painted (stderr, the prompt) or drawn
//! (the TUI's pane), both from the one style here.

use crate::markdown::{self, Color, Line, Modifier, Span, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Dim,
    Red,
    Yellow,
}

impl Tone {
    /// How it looks, in the line mode and the pane alike.
    pub(crate) fn style(self) -> Style {
        match self {
            Self::Plain => Style::default(),
            Self::Dim => Style::of(Modifier::DIM),
            Self::Red => Style::fg(Color::Red),
            Self::Yellow => Style::fg(Color::Yellow),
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

#[cfg(test)]
mod tests {
    use super::Tone;

    /// The SGR codes the line mode always wrote for each tone.
    #[test]
    fn each_tone_paints_as_it_always_did() {
        assert_eq!(Tone::Dim.paint("a", true), "\x1b[2ma\x1b[0m");
        assert_eq!(Tone::Red.paint("a", true), "\x1b[31ma\x1b[0m");
        assert_eq!(Tone::Yellow.paint("a\nb", true), "\x1b[33ma\nb\x1b[0m");
        assert_eq!(Tone::Plain.paint("a", true), "a");
        assert_eq!(Tone::Red.paint("a", false), "a");
    }
}
