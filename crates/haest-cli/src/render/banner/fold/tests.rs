//! Where a banner row breaks: between parts, then words, then path pieces,
//! and only then inside a name; nothing past the room, nothing lost.

use super::*;
use crate::markdown::{DIM, Modifier, Style};

/// `text` folded at `room`, as texts; no row wider than `room`.
fn texts(text: &str, room: usize) -> Vec<String> {
    let rows = fold(&Line::from(vec![Span::plain(text)]), room);
    for row in &rows {
        assert!(row.width() <= room, "{:?} past {room}", row.text());
    }
    rows.iter().map(Line::text).collect()
}

/// Every character of `text` but the spaces and `·` a break took is on
/// `rows`, in order.
fn kept(text: &str, rows: &[String]) -> bool {
    let strip = |s: &str| s.replace([' ', '·'], "");
    strip(text) == strip(&rows.concat())
}

/// A row of parts breaks between them, keeping each part whole where it
/// fits on a row.
#[test]
fn a_row_of_parts_breaks_between_them() {
    let model = "anthropic:claude-haiku-5-5 · low · real workspace";
    assert_eq!(texts(model, 60), [model]);
    assert_eq!(
        texts(model, 40),
        ["anthropic:claude-haiku-5-5 · low", "real workspace"]
    );
    let hint = "/help for commands · Ctrl+D to quit";
    assert_eq!(texts(hint, 24), ["/help for commands", "Ctrl+D to quit"]);
}

/// A path that does not fit breaks after a `/`, and the branch after it
/// stays whole where it fits on a row.
#[test]
fn a_path_breaks_after_a_slash_and_keeps_its_branch_whole() {
    let path = "~/projects/haest/.claude/worktrees/g6-mascot (wt/g6-mascot)";
    assert_eq!(
        texts(path, 50),
        [
            "~/projects/haest/.claude/worktrees/g6-mascot",
            "(wt/g6-mascot)"
        ]
    );
    assert_eq!(
        texts(path, 30),
        [
            "~/projects/haest/.claude/",
            "worktrees/g6-mascot",
            "(wt/g6-mascot)"
        ]
    );
    assert_eq!(
        texts(path, 24),
        [
            "~/projects/haest/",
            ".claude/worktrees/",
            "g6-mascot (wt/g6-mascot)"
        ]
    );
}

/// A name longer than any row is cut at the room's edge and goes on on
/// the next: folded, never cut short.
#[test]
fn a_name_longer_than_a_row_is_cut_and_goes_on() {
    let long = "~/a-directory-name-longer-than-the-room/x (main)";
    for room in [10, 20, 30] {
        let rows = texts(long, room);
        assert!(kept(long, &rows), "{room}: {rows:?}");
    }
    let model = "openrouter:vendor/a-model-name-that-is-very-long · high";
    for room in [12, 24, 40] {
        let rows = texts(model, room);
        assert!(kept(model, &rows), "{room}: {rows:?}");
    }
}

/// A folded row keeps its styles, span by span.
#[test]
fn a_folded_row_keeps_its_styles() {
    let bold = Style::of(Modifier::BOLD);
    let line = Line::from(vec![
        Span::styled("haest", bold),
        Span::styled(" 0.10.2 · x", DIM),
    ]);
    let rows = fold(&line, 12);
    assert_eq!(
        rows[0].spans,
        [Span::styled("haest", bold), Span::styled(" 0.10.2", DIM)]
    );
    assert_eq!(rows[1].spans, [Span::styled("x", DIM)]);
}

/// A character wider than the room goes on a row of its own.
#[test]
fn a_character_wider_than_the_room_goes_alone() {
    assert_eq!(texts("日本", 2), ["日", "本"]);
    let rows = fold(&Line::from(vec![Span::plain("日本")]), 1);
    let rows: Vec<String> = rows.iter().map(Line::text).collect();
    assert_eq!(rows, ["日", "本"]);
}
