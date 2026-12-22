//! The text beside the parser's events.

use yaml_rust2::scanner::Marker;

/// The text itself, to see what the parser left out.
pub(super) struct Source<'a> {
    chars: Vec<char>,
    /// Each line, and where in `chars` it starts.
    lines: Vec<(usize, &'a str)>,
}

impl<'a> Source<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        let (mut lines, mut start) = (Vec::new(), 0);
        // A `\r` alone ends a line too: the parser counts it as one.
        for line in text.split_inclusive('\n') {
            let ends = line.strip_suffix("\r\n").unwrap_or(line);
            for part in ends.split_inclusive(['\n', '\r']) {
                lines.push((start, part.trim_end_matches(['\n', '\r'])));
                start += part.chars().count();
            }
            start += line.len() - ends.len();
        }
        Self {
            chars: text.chars().collect(),
            lines,
        }
    }

    /// Where in `chars` the mark is. Its own index is off after a block with
    /// a character of more than one byte in it (yaml-rust2 0.13 adds bytes).
    fn index(&self, mark: Marker) -> usize {
        (self.lines.get(mark.line() - 1)).map_or(self.chars.len(), |(start, _)| start + mark.col())
    }

    /// Whether the parser ended the unquoted value `text` at a ` #`.
    pub(super) fn cut_by_comment(&self, text: &str, mark: Marker) -> bool {
        let rest = self.chars.get(self.index(mark)..).unwrap_or_default();
        // Matched blanks aside: the parser folds a value's line breaks.
        let mut rest = rest.iter().copied().filter(|c| !c.is_whitespace());
        let whole = (text.chars().filter(|c| !c.is_whitespace())).all(|c| rest.next() == Some(c));
        !whole || self.comment_follows(text, mark)
    }

    /// Whether a `#` comes next on the line `text` ends on.
    fn comment_follows(&self, text: &str, mark: Marker) -> bool {
        let mut at = self.index(mark);
        for want in text.chars().filter(|c| !c.is_whitespace()) {
            while self.chars.get(at).is_some_and(|c| *c != want) {
                at += 1;
            }
            at += 1;
        }
        let rest = self.chars.get(at..).unwrap_or_default();
        rest.iter().find(|c| !matches!(c, ' ' | '\t')) == Some(&'#')
    }

    /// Whether a `#` line right after the `|` block `text` is one its writer
    /// meant as part of it: indented past the block's key.
    pub(super) fn loses_a_line(&self, text: &str, mark: Marker) -> bool {
        let header = self.written_line(mark) - 1;
        let key = (self.lines.get(header)).map_or(0, |(_, l)| {
            l.chars().take_while(|c| matches!(c, ' ' | '-')).count()
        });
        let held = text.lines().filter(|l| !l.trim().is_empty()).count();
        (self.lines.iter().skip(header + 1).map(|(_, l)| l))
            .filter(|l| !l.trim().is_empty())
            .nth(held)
            .is_some_and(|next| {
                let body = next.trim_start();
                body.starts_with('#') && next.len() - body.len() > key
            })
    }

    /// The line, counted from 1, that holds what `mark` belongs to. The
    /// parser marks a block at its text, and a tag with no value at the next
    /// token: with nothing before the mark on its own line, it is the last
    /// line before with something on it.
    pub(super) fn written_line(&self, mark: Marker) -> usize {
        let line = mark.line() - 1;
        let blank = |l: &str| l.trim().is_empty();
        let mut on_it = (self.lines.get(line).into_iter()).flat_map(|(_, l)| l.chars());
        if on_it.by_ref().take(mark.col()).any(|c| !c.is_whitespace()) {
            return line + 1;
        }
        let written = (self.lines.iter().take(line)).rposition(|(_, l)| !blank(l));
        written.unwrap_or(line) + 1
    }
}
