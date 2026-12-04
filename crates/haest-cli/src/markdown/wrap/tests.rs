//! The one fold: rows no wider than the width, broken where the break list
//! says, styles kept, a hard break a row's end.

use super::*;
use crate::markdown::{DIM, Modifier, Style};

fn texts(spans: &[Span], width: usize, breaks: &[Break]) -> Vec<String> {
    wrap(spans, width, breaks).iter().map(Line::text).collect()
}

/// A separator a row breaks at goes; one a row breaks after stays. A unit
/// too wide for a row is folded at the next break of the list, on a row
/// of its own.
#[test]
fn a_row_breaks_where_its_list_says_widest_unit_first() {
    let list = [Break::Between(","), Break::After("/")];
    let rows = texts(&[Span::plain("a/b/c,d/e")], 4, &list);
    assert_eq!(rows, ["a/b/", "c", "d/e"]);
}

/// Prose breaks at its spaces; a word too long for a row starts a row of
/// its own and is cut at the width there.
#[test]
fn a_word_too_long_for_a_row_starts_its_own_and_is_cut() {
    let rows = texts(&[Span::plain("see abcdefghijkl")], 8, WORDS);
    assert_eq!(rows, ["see", "abcdefgh", "ijkl"]);
}

/// No row starts or ends with a separator it breaks at, folded or not; a
/// run of spaces inside a row is kept as written.
#[test]
fn no_row_starts_or_ends_with_a_break_and_a_run_inside_one_is_kept() {
    let plain = |text: &str, width: usize| texts(&[Span::plain(text)], width, WORDS);
    assert_eq!(plain("  a  b  ", 10), ["a  b"]);
    assert_eq!(plain("  a  b  ccc ", 5), ["a  b", "ccc"]);
    assert!(plain("   ", 10).is_empty());
    let parts = [Break::Between(" · "), Break::Between(" ")];
    assert_eq!(texts(&[Span::plain(" · a · ")], 10, &parts), ["a"]);
}

/// A folded row keeps its styles, span by span.
#[test]
fn a_folded_row_keeps_its_styles() {
    let bold = Style::of(Modifier::BOLD);
    let spans = [Span::styled("haest", bold), Span::styled(" 0.10.2 x", DIM)];
    let rows = wrap(&spans, 12, WORDS);
    assert_eq!(
        rows[0].spans,
        [Span::styled("haest", bold), Span::styled(" 0.10.2", DIM)]
    );
    assert_eq!(rows[1].spans, [Span::styled("x", DIM)]);
}

/// A hard break ends its row, an empty one too; the text's end starts
/// none.
#[test]
fn a_hard_break_ends_its_row() {
    let (a, b, cut) = (Span::plain("a"), Span::plain("b"), Span::plain(BREAK));
    let rows = texts(&[a.clone(), cut.clone(), cut.clone(), b], 10, WORDS);
    assert_eq!(rows, ["a", "", "b"]);
    assert_eq!(texts(&[a, cut.clone()], 10, WORDS), ["a"]);
    assert_eq!(texts(&[cut], 10, WORDS), [""]);
}

/// A character wider than the width goes on a row of its own.
#[test]
fn a_character_wider_than_the_width_goes_alone() {
    let wide = [Span::plain("日本")];
    assert_eq!(texts(&wide, 2, WORDS), ["日", "本"]);
    assert_eq!(texts(&wide, 1, WORDS), ["日", "本"]);
}
