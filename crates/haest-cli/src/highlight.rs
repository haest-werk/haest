//! Code colored by its language, a line at a time: a fenced block of the
//! answer ([`crate::markdown`]) and any other code haest shows. One
//! [`Highlighter`] per block of code, fed its lines in order, so a string or
//! a comment over several lines keeps its color, however the lines came
//! (PLAN D83).
//!
//! The grammars are bat's (Sublime Text syntaxes, from `two-face`), run by
//! syntect in pure Rust. The colors are the palette's syntax theme
//! ([`palette::Syntax`]): bat's `ansi` by default, the terminal's own
//! palette, so they follow its theme, light or dark; or the `theme`
//! setting's. The syntaxes load at the first block in a named language: a
//! run with none pays nothing.

use std::sync::LazyLock;

use syntect::{
    highlighting::{self, FontStyle, HighlightIterator, HighlightState},
    parsing::{ParseState, ScopeStack, SyntaxSet},
};
use unicode_width::UnicodeWidthStr;

use crate::{
    markdown::{Modifier, Span, Style, tabs},
    palette::{self, Syntax},
    render::inert,
};

/// The syntaxes, each read in full only once a block in it comes.
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The longest line, in bytes, that is colored. Coloring takes about 2 ms
/// a kilobyte on a long line, and a minified file is one line: a longer one
/// is drawn plain, and the rest of its block too, since what it leaves open
/// is not known.
const LONGEST: usize = 16 * 1024;

/// Code in one language, colored a line at a time: where each line leaves
/// the parse is where the next one starts.
#[derive(Clone)]
pub(crate) struct Highlighter {
    /// None: plain, for a language haest does not know, or from a line it
    /// could not color on.
    state: Option<State>,
}

#[derive(Clone)]
struct State {
    parse: ParseState,
    styles: HighlightState,
    /// The colors: the palette's when the block began, kept to its end.
    colors: Syntax,
}

impl Highlighter {
    /// For code in `language`, in the colors haest draws in now
    /// ([`palette::current`]): see [`Self::new_with_colors`].
    pub(crate) fn new(language: &str) -> Self {
        Self::new_with_colors(language, &palette::current().syntax)
    }

    /// For code in `language`, in `colors`: a fence's info word or a
    /// file's extension, in any case (`python`, `py`, `TSX`), or a file's
    /// whole name when it has none (`Makefile`). An empty or unknown one
    /// draws plain, and an empty one loads nothing.
    pub(crate) fn new_with_colors(language: &str, colors: &Syntax) -> Self {
        let syntax = match language {
            "" => None,
            _ => SYNTAXES.find_syntax_by_token(known(language)),
        };
        let state = syntax.map(|syntax| {
            let styles = highlighting::Highlighter::new(colors.theme());
            State {
                parse: ParseState::new(syntax),
                styles: HighlightState::new(&styles, ScopeStack::new()),
                colors: *colors,
            }
        });
        Self { state }
    }

    /// The block's next line, `text` (no line break), as spans: its text as
    /// it came but [`inert`], each tab as the spaces to its stop from the
    /// line's start ([`tabs`]), colored. Only a foreground and, in markdown,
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
        // The theme's rules, ready to match: 1 to 2 microseconds to make
        // against a line's 200 or so (a 64 KB diff's, measured), so made a
        // line at a time rather than kept.
        let styles = highlighting::Highlighter::new(state.colors.theme());
        let colors = &state.colors;
        let pieces = HighlightIterator::new(&mut state.styles, &ops, &line, &styles)
            .map(|(style, piece)| {
                let piece = piece.trim_end_matches('\n').to_owned();
                (ours(style, colors), piece)
            })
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

/// A theme's style as haest's: its foreground as `colors` draws it
/// ([`Syntax::color`]), its bold, italic and underline. Its background is
/// left to the terminal, or to the caller.
fn ours(style: highlighting::Style, colors: &Syntax) -> Style {
    let fg = colors.color(style.foreground);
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
