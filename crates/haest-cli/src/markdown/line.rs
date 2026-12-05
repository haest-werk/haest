//! The styled lines markdown is drawn as: text in spans of one style each,
//! a row of the screen per [`Line`]. Shaped like ratatui's `Line`, `Span`
//! and `Style` (a foreground and added modifiers, the same names), so a
//! TUI maps each onto its own one for one; the terminal writes them as ANSI
//! ([`super::ansi`](fn@super::ansi)).

use std::ops::BitOr;

use unicode_width::UnicodeWidthStr;

/// A color: ratatui's `Color` of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Color {
    /// The terminal's own six: which one says what is
    /// [`crate::palette`]'s to choose.
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    /// One of the 256-color palette's: a tint, or a theme's color, where
    /// the terminal does not say it takes 24-bit color.
    Indexed(u8),
    /// 24-bit: a tint, or a theme's color, where the terminal says it
    /// takes it.
    Rgb(u8, u8, u8),
}

impl Color {
    /// The terminal's color numbered `n` in its 256-color palette, as a
    /// theme of the terminal's colors names it: one of the six haest names
    /// (1 red to 6 cyan), else `Indexed(n)`.
    pub(crate) const fn numbered(n: u8) -> Self {
        match n {
            1 => Self::Red,
            2 => Self::Green,
            3 => Self::Yellow,
            4 => Self::Blue,
            5 => Self::Magenta,
            6 => Self::Cyan,
            _ => Self::Indexed(n),
        }
    }

    /// Its number in the terminal's 256-color palette, as
    /// [`numbered`](Self::numbered) takes it (1 red to 6 cyan); a 24-bit
    /// color has none, and is handed back as its red, green and blue.
    pub(crate) const fn number(self) -> Result<u8, (u8, u8, u8)> {
        match self {
            Self::Red => Ok(1),
            Self::Green => Ok(2),
            Self::Yellow => Ok(3),
            Self::Blue => Ok(4),
            Self::Magenta => Ok(5),
            Self::Cyan => Ok(6),
            Self::Indexed(n) => Ok(n),
            Self::Rgb(r, g, b) => Err((r, g, b)),
        }
    }
}

/// Text modifiers: ratatui's `Modifier` bits of the same names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Modifier(u8);

impl Modifier {
    pub(crate) const BOLD: Self = Self(1);
    pub(crate) const DIM: Self = Self(1 << 1);
    pub(crate) const ITALIC: Self = Self(1 << 2);
    pub(crate) const UNDERLINED: Self = Self(1 << 3);
    pub(crate) const CROSSED_OUT: Self = Self(1 << 4);

    /// Every modifier `other` has, this has too.
    pub(crate) fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Modifier {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// How a span looks: ratatui's `Style`, its foreground, background and
/// added modifiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) fg: Option<Color>,
    pub(crate) bg: Option<Color>,
    pub(crate) add: Modifier,
}

impl Style {
    /// `add` and nothing else.
    pub(crate) const fn of(add: Modifier) -> Self {
        Self {
            fg: None,
            bg: None,
            add,
        }
    }

    /// `fg` and nothing else.
    pub(crate) const fn fg(fg: Color) -> Self {
        Self {
            fg: Some(fg),
            bg: None,
            add: Modifier(0),
        }
    }

    /// This, with `add` too.
    pub(crate) const fn add(self, add: Modifier) -> Self {
        Self {
            add: Modifier(self.add.0 | add.0),
            ..self
        }
    }

    /// This, on `bg`.
    pub(crate) const fn on(self, bg: Color) -> Self {
        Self {
            bg: Some(bg),
            ..self
        }
    }

    /// `other` over this one: its colors where it has them, both one's
    /// modifiers (ratatui's `Style::patch`).
    pub(crate) fn patch(self, other: Self) -> Self {
        Self {
            fg: other.fg.or(self.fg),
            bg: other.bg.or(self.bg),
            add: self.add | other.add,
        }
    }
}

/// Dimmed: what haest draws around the model's text (borders, gutters,
/// bars, URLs).
pub(crate) const DIM: Style = Style::of(Modifier::DIM);

/// Text in one style. `link` is the URL it opens, only ever one a terminal
/// may be handed ([`super::ansi::openable`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) text: String,
    pub(crate) style: Style,
    pub(crate) link: Option<String>,
}

impl Span {
    pub(crate) fn styled(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
            link: None,
        }
    }

    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self::styled(text, Style::default())
    }

    /// Its columns on a terminal (unicode-width's, CJK and emoji wide).
    pub(crate) fn width(&self) -> usize {
        self.text.width()
    }
}

/// One row on the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) spans: Vec<Span>,
    /// The background the row takes past its text, to the block's edge: a
    /// code block's tint. None: the row ends where its text does.
    pub(crate) fill: Option<Fill>,
}

/// A row's background past its text ([`Line::fill`]). It is drawn as an
/// erase in that background, never as spaces, so a copy of the row is
/// its text and nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fill {
    pub(crate) bg: Color,
    /// The column it starts at, at least: past the row's text where that
    /// ends later. A blank row of a block set in has no text to start
    /// after, so this keeps its tint in line with the rows around it.
    pub(crate) from: usize,
}

impl Fill {
    /// `bg` from the row's start (where its text ends).
    pub(crate) const fn on(bg: Color) -> Self {
        Self { bg, from: 0 }
    }

    /// The cells it takes on a row whose text is `text` columns wide, the
    /// block's edge at column `edge`: the column it starts at (past the
    /// text, and at least [`Self::from`]) and how many; None where the
    /// text reaches the edge. Every place that draws a fill draws these.
    pub(crate) fn cells(self, text: usize, edge: usize) -> Option<(usize, usize)> {
        let start = self.from.max(text);
        (start < edge).then(|| (start, edge - start))
    }
}

impl Line {
    /// Its columns on a terminal.
    pub(crate) fn width(&self) -> usize {
        width(&self.spans)
    }

    /// Its text, without styles: what a terminal that shows no color
    /// gets.
    pub(crate) fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// `prefix`, `width` columns, goes before it: its fill starts as far
    /// on.
    pub(crate) fn set_in(&mut self, prefix: Vec<Span>, width: usize) {
        self.spans.splice(0..0, prefix);
        if let Some(fill) = &mut self.fill {
            fill.from += width;
        }
    }
}

impl From<Vec<Span>> for Line {
    fn from(spans: Vec<Span>) -> Self {
        Self { spans, fill: None }
    }
}

/// The columns `spans` take on a terminal.
pub(crate) fn width(spans: &[Span]) -> usize {
    spans.iter().map(Span::width).sum()
}

/// The text of a span that is a hard line break, in text not wrapped yet: a
/// span of its own, where [`super::wrap::wrap`] ends a row. No drawn
/// [`Line`] holds one.
pub(crate) const BREAK: &str = "\n";

/// `span` after `spans`, in the last span when it looks and links the same;
/// a [`BREAK`] stays a span of its own.
pub(crate) fn push(spans: &mut Vec<Span>, span: Span) {
    match spans.last_mut() {
        _ if span.text.is_empty() => {}
        Some(last)
            if last.style == span.style
                && last.link == span.link
                && last.text != BREAK
                && span.text != BREAK =>
        {
            last.text.push_str(&span.text);
        }
        _ => spans.push(span),
    }
}

#[cfg(test)]
mod tests {
    use super::Color;

    /// A color's number is the one it was named by, the six's too; a
    /// 24-bit color has none.
    #[test]
    fn a_color_numbered_n_has_the_number_n() {
        for n in 0..=u8::MAX {
            assert_eq!(Color::numbered(n).number(), Ok(n));
        }
        assert_eq!(Color::Rgb(1, 2, 3).number(), Err((1, 2, 3)));
    }
}
