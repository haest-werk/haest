//! The one place a block's code is coloured by its language: the diff's
//! old and new lines, and a new file's lines, each a [`Code`] of the file's
//! own kind (the old side and the new side apart, so a line carries what
//! the one before it left open).
//!
//! G1'S SEAM: until the syntax highlighter is on main, a line is one plain
//! span. Then `new` holds `crate::highlight::Highlighter::new(language)` and
//! `line` returns its `line(text)`, whose spans set only a foreground, so
//! the diff's backgrounds go on top.

use crate::markdown::Span;

/// Lines of one file's code, coloured as its language.
pub(super) struct Code;

impl Code {
    /// The code of the file at `path`, its language named by its extension
    /// (or its whole name: `Makefile`).
    pub(super) fn new(path: &str) -> Self {
        let _language = language(path);
        Self
    }

    /// One line of it, with no line break, as spans; `text` is inert, its
    /// tabs spaces already.
    #[expect(
        clippy::unused_self,
        reason = "G1's seam: the highlighter it holds carries state from line to line"
    )]
    pub(super) fn line(&mut self, text: &str) -> Vec<Span> {
        vec![Span::plain(text)]
    }
}

/// What names `path`'s language: its extension, or its whole name.
fn language(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::language;

    #[test]
    fn a_files_language_is_its_extension_or_its_name() {
        assert_eq!(language("/p/greet.py"), "py");
        assert_eq!(language("src/a.tar.gz"), "gz");
        assert_eq!(language("/p/Makefile"), "Makefile");
        assert_eq!(language(".bashrc"), ".bashrc");
    }
}
