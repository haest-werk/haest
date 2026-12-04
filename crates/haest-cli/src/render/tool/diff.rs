//! An edit's diff as Claude Code draws it, from the unified hunks Write and
//! Edit carry: every line numbered by the file, a removed line on a red
//! background and an added one on green, the words that changed on a
//! stronger one, the lines around it as they are, and `⋮` between hunks.
//! A new file is its lines, numbered. The code is coloured as the file's
//! language (PLAN D83), the old side and the new side each by a
//! [`Highlighter`] of its own fed its lines in order, so a line carries
//! what the one before it left open; the diff's backgrounds go on top.

use std::ops::Range;

use similar::{Algorithm, DiffTag, capture_diff_slices, diff_ratio};

use super::rows;
use crate::{
    highlight::Highlighter,
    markdown::{Color, DIM, Span, Style},
    palette::{self, Palette},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Same,
    Removed,
    Added,
}

/// A line of the diff: which side, its number in the file (the new one's,
/// for a line both have), its text inert.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Numbered {
    side: Side,
    number: usize,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    Line(Numbered),
    /// Lines left out between two hunks.
    Gap,
}

/// A diff, read from its hunks.
pub(super) struct Diff(Vec<Item>);

impl Diff {
    /// The unified hunks `text` (`@@ -1,5 +1,5 @@` and the lines under it).
    pub(super) fn read(text: &str) -> Self {
        let mut items = Vec::new();
        let (mut old, mut new) = (0, 0);
        for raw in text.lines() {
            if let Some(head) = raw.strip_prefix("@@ ") {
                if !items.is_empty() {
                    items.push(Item::Gap);
                }
                (old, new) = starts(head);
                continue;
            }
            let (side, text) = match raw.split_at_checked(1) {
                Some(("-", text)) => (Side::Removed, text),
                Some(("+", text)) => (Side::Added, text),
                Some((" ", text)) => (Side::Same, text),
                // `\ No newline at end of file`.
                _ => continue,
            };
            let number = if side == Side::Removed { old } else { new };
            old = old.saturating_add(usize::from(side != Side::Added));
            new = new.saturating_add(usize::from(side != Side::Removed));
            let text = rows::line(text);
            items.push(Item::Line(Numbered { side, number, text }));
        }
        Self(items)
    }

    /// How many lines it adds and removes.
    pub(super) fn counts(&self) -> (u64, u64) {
        let count = |side| self.lines().filter(|l| l.side == side).count() as u64;
        (count(Side::Added), count(Side::Removed))
    }

    /// It makes a file: every line added, nothing there before.
    pub(super) fn creates(&self) -> bool {
        self.lines().all(|l| l.side == Side::Added) && self.0.iter().all(|i| *i != Item::Gap)
    }

    fn lines(&self) -> impl Iterator<Item = &Numbered> {
        self.0.iter().filter_map(|item| match item {
            Item::Line(line) => Some(line),
            Item::Gap => None,
        })
    }

    /// Its rows at `width` columns, the code coloured as the file at
    /// `path`'s; a new file's lines with their numbers only.
    pub(super) fn rows(&self, path: &str, width: usize, palette: Palette) -> Vec<Vec<Span>> {
        let creates = self.creates();
        let digits = self
            .lines()
            .map(|l| l.number)
            .max()
            .unwrap_or(0)
            .to_string()
            .len();
        let marks = marks(&self.0);
        let language = language(path);
        let (mut old, mut new) = (Highlighter::new(language), Highlighter::new(language));
        let mut rows = Vec::new();
        for (item, marks) in self.0.iter().zip(&marks) {
            let Item::Line(line) = item else {
                rows.push(vec![Span::styled(format!(" {:>digits$}", "⋮"), DIM)]);
                continue;
            };
            let number = format!(" {:>digits$} ", line.number);
            let side = if creates { Side::Same } else { line.side };
            let (bg, word, sign, fg, code) = match side {
                Side::Same => {
                    if !creates {
                        old.line(&line.text);
                    }
                    let mut row = vec![Span::styled(number, DIM), Span::plain(" ")];
                    row.extend(new.line(&line.text));
                    rows.push(row);
                    continue;
                }
                Side::Removed => (
                    palette.removed,
                    palette.removed_word,
                    '-',
                    palette::REMOVED,
                    &mut old,
                ),
                Side::Added => (
                    palette.added,
                    palette.added_word,
                    '+',
                    palette::ADDED,
                    &mut new,
                ),
            };
            let on = Style::default().on(bg);
            let mut row = vec![Span::styled(
                format!("{number}{sign}"),
                Style::fg(palette.on_change(fg)).on(bg),
            )];
            let mut spans = code.line(&line.text);
            for span in &mut spans {
                span.style.fg = span.style.fg.map(|c| palette.on_change(c));
            }
            row.extend(marked(spans, marks, bg, word));
            rows.push(rows::pad(rows::fit(row, width), width, on));
        }
        rows
    }
}

/// Where a hunk's old and new lines start: `-1,5 +1,5 @@` is (1, 1).
/// Any tool may send a diff: what does not read as a number is 0.
fn starts(head: &str) -> (usize, usize) {
    let mut at = head.split_whitespace().map(|range| {
        let range = range.trim_start_matches(['-', '+']);
        let first = range.split(',').next().unwrap_or_default();
        first.parse().unwrap_or(0)
    });
    (at.next().unwrap_or(0), at.next().unwrap_or(0))
}

/// For every item, the bytes of its text that changed: a removed line
/// paired with the added line in its place (the first of a run with the
/// first of the run after it), when the two are alike enough that the
/// change is in some words, not the whole line.
fn marks(items: &[Item]) -> Vec<Marks> {
    let side = |i: usize| match items.get(i) {
        Some(Item::Line(l)) => Some(l.side),
        _ => None,
    };
    let text = |i: usize| match &items[i] {
        Item::Line(l) => l.text.as_str(),
        Item::Gap => "",
    };
    let mut marks = vec![Vec::new(); items.len()];
    let mut i = 0;
    while i < items.len() {
        let removed = (i..)
            .take_while(|&j| side(j) == Some(Side::Removed))
            .count();
        let added = (i + removed..)
            .take_while(|&j| side(j) == Some(Side::Added))
            .count();
        for k in 0..removed.min(added) {
            let (r, a) = (i + k, i + removed + k);
            if let Some((old, new)) = changed_words(text(r), text(a)) {
                (marks[r], marks[a]) = (old, new);
            }
        }
        i += (removed + added).max(1);
    }
    marks
}

/// The bytes of a line's text that changed.
type Marks = Vec<Range<usize>>;

/// The bytes of `old` and of `new` that differ, word by word; None when
/// they share less than half their words.
fn changed_words(old: &str, new: &str) -> Option<(Marks, Marks)> {
    let (a, b) = (words(old), words(new));
    let (sa, sb): (Vec<&str>, Vec<&str>) = (
        a.iter().map(|r| &old[r.clone()]).collect(),
        b.iter().map(|r| &new[r.clone()]).collect(),
    );
    let ops = capture_diff_slices(Algorithm::Myers, &sa, &sb);
    if diff_ratio(&ops, sa.len(), sb.len()) < 0.5 {
        return None;
    }
    let bytes = |words: &[Range<usize>], range: Range<usize>| {
        (!range.is_empty()).then(|| words[range.start].start..words[range.end - 1].end)
    };
    let (mut in_old, mut in_new) = (Vec::new(), Vec::new());
    for op in &ops {
        let (tag, o, n) = op.as_tag_tuple();
        if tag != DiffTag::Equal {
            in_old.extend(bytes(&a, o));
            in_new.extend(bytes(&b, n));
        }
    }
    Some((in_old, in_new))
}

/// What names the language of the file at `path`, for its [`Highlighter`]:
/// its extension, or its whole name when it has none (`Makefile`).
fn language(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => name,
    }
}

/// `text` as words: runs of letters, digits and `_`, runs of white space,
/// and each other character alone.
fn words(text: &str) -> Vec<Range<usize>> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            3
        }
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut last = 0;
    for (at, c) in text.char_indices() {
        let k = class(c);
        match out.last_mut() {
            Some(word) if k == last && k != 3 => word.end = at + c.len_utf8(),
            _ => out.push(at..at + c.len_utf8()),
        }
        last = k;
    }
    out
}

/// `spans` on `bg`, the bytes in `marks` on `word`.
fn marked(spans: Vec<Span>, marks: &[Range<usize>], bg: Color, word: Color) -> Vec<Span> {
    let mut out = Vec::new();
    let mut at = 0;
    for span in spans {
        let mut piece = String::new();
        let mut was = None;
        for c in span.text.chars() {
            let on = marks.iter().any(|m| m.contains(&at));
            if was.is_some_and(|w| w != on) {
                out.push(piece_on(
                    &mut piece,
                    span.style,
                    was == Some(true),
                    bg,
                    word,
                ));
            }
            piece.push(c);
            was = Some(on);
            at += c.len_utf8();
        }
        if !piece.is_empty() {
            out.push(piece_on(
                &mut piece,
                span.style,
                was == Some(true),
                bg,
                word,
            ));
        }
    }
    out
}

fn piece_on(piece: &mut String, style: Style, marked: bool, bg: Color, word: Color) -> Span {
    let on = if marked { word } else { bg };
    Span::styled(std::mem::take(piece), style.on(on))
}

#[cfg(test)]
mod tests;
