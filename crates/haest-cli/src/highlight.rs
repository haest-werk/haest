//! Code coloured by its language, a line at a time: a fenced block of the
//! answer ([`crate::markdown`]) and any other code haest shows. One
//! [`Highlighter`] per block of code, fed its lines in order, so a string or
//! a comment over several lines keeps its colour, however the lines came
//! (PLAN D83).
//!
//! The grammars are bat's (Sublime Text syntaxes, from `two-face`), run by
//! syntect in pure Rust. The colours are bat's `ansi` theme: the terminal's
//! own palette, so they follow its theme, light or dark. Both load at the
//! first block in a named language: a run with none pays nothing.

use std::sync::LazyLock;

use syntect::{
    highlighting::{self, FontStyle, HighlightIterator, HighlightState, Theme},
    parsing::{ParseState, ScopeStack, SyntaxSet},
};
use two_face::theme::EmbeddedThemeName;
use unicode_width::UnicodeWidthStr;

use crate::{
    markdown::{Color, Modifier, Span, Style, tabs},
    render::inert,
};

/// The syntaxes, each read in full only once a block in it comes.
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// bat's `ansi` theme: each colour one of the terminal's own.
static THEME: LazyLock<Theme> = LazyLock::new(|| {
    two_face::theme::extra()
        .get(EmbeddedThemeName::Ansi)
        .clone()
});

/// The theme's scopes, ready to match.
static STYLES: LazyLock<highlighting::Highlighter<'static>> =
    LazyLock::new(|| highlighting::Highlighter::new(&THEME));

/// The longest line, in bytes, that is coloured. Colouring takes about 2 ms
/// a kilobyte on a long line, and a minified file is one line: a longer one
/// is drawn plain, and the rest of its block too, since what it leaves open
/// is not known.
const LONGEST: usize = 16 * 1024;

/// Code in one language, coloured a line at a time: where each line leaves
/// the parse is where the next one starts.
#[derive(Clone)]
pub(crate) struct Highlighter {
    /// None: plain, for a language haest does not know, or from a line it
    /// could not colour on.
    state: Option<State>,
}

#[derive(Clone)]
struct State {
    parse: ParseState,
    styles: HighlightState,
}

impl Highlighter {
    /// For code in `language`: a fence's info word or a file's extension,
    /// in any case (`python`, `py`, `TSX`), or a file's whole name when it
    /// has none (`Makefile`). An empty or unknown one draws plain, and an
    /// empty one loads nothing.
    pub(crate) fn new(language: &str) -> Self {
        let syntax = match language {
            "" => None,
            _ => SYNTAXES.find_syntax_by_token(known(language)),
        };
        let state = syntax.map(|syntax| State {
            parse: ParseState::new(syntax),
            styles: HighlightState::new(&STYLES, ScopeStack::new()),
        });
        Self { state }
    }

    /// The block's next line, `text` (no line break), as spans: its text as
    /// it came but [`inert`], each tab as the spaces to its stop from the
    /// line's start ([`tabs`]), coloured. Only a foreground and, in markdown,
    /// bold and italic: a caller may add its own background.
    pub(crate) fn line(&mut self, text: &str) -> Vec<Span> {
        let Some(regions) = self.regions(text) else {
            return vec![Span::plain(tabs(&inert(text), 0))];
        };
        let mut spans: Vec<Span> = Vec::new();
        let mut column = 0;
        for (style, piece) in regions {
            let piece = tabs(&inert(&piece), column);
            column += piece.width();
            match spans.last_mut() {
                _ if piece.is_empty() => {}
                Some(last) if last.style == style => last.text.push_str(&piece),
                _ => spans.push(Span::styled(piece, style)),
            }
        }
        spans
    }

    /// `text`'s pieces in their styles; None when it is drawn plain.
    fn regions(&mut self, text: &str) -> Option<Vec<(Style, String)>> {
        if text.len() > LONGEST {
            self.state = None;
        }
        let state = self.state.as_mut()?;
        // The syntaxes are the ones that read each line with its break.
        let line = format!("{text}\n");
        let Ok(ops) = state.parse.parse_line(&line, &SYNTAXES) else {
            // A pattern that ran out of steps: what is open is not known.
            self.state = None;
            return None;
        };
        let pieces = HighlightIterator::new(&mut state.styles, &ops, &line, &STYLES)
            .map(|(style, piece)| (ours(style), piece.trim_end_matches('\n').to_owned()))
            .collect();
        Some(pieces)
    }
}

/// `language` as the syntaxes name it: the words fences use (GitHub's
/// aliases) that are neither a syntax's name nor one of its extensions.
fn known(language: &str) -> &str {
    match language.to_ascii_lowercase().as_str() {
        "shell" | "console" | "shellsession" => "bash",
        "jsonc" | "json5" => "json",
        "jsx" | "mjs" | "cjs" => "js",
        "golang" => "go",
        "csharp" => "cs",
        _ => language,
    }
}

/// A theme's style as haest's. bat's convention: a colour whose alpha is 0
/// names a terminal colour by its number in red; any other (alpha 1: the
/// terminal's default) is left to the terminal. The theme uses 1 to 6 only.
fn ours(style: highlighting::Style) -> Style {
    let color = style.foreground;
    let fg = match (color.a, color.r) {
        (0, 1) => Some(Color::Red),
        (0, 2) => Some(Color::Green),
        (0, 3) => Some(Color::Yellow),
        (0, 4) => Some(Color::Blue),
        (0, 5) => Some(Color::Magenta),
        (0, 6) => Some(Color::Cyan),
        _ => None,
    };
    let font = [
        (FontStyle::BOLD, Modifier::BOLD),
        (FontStyle::ITALIC, Modifier::ITALIC),
        (FontStyle::UNDERLINE, Modifier::UNDERLINED),
    ];
    let add = font
        .into_iter()
        .filter(|(theirs, _)| style.font_style.contains(*theirs))
        .fold(Modifier::default(), |add, (_, ours)| add | ours);
    fg.map_or_else(Style::default, Style::fg).add(add)
}

#[cfg(test)]
mod tests;
