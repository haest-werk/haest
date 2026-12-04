//! Where a banner row breaks ([`BREAKS`]): between parts, then words, then
//! after a path's `/`, and only then inside a name; nothing past the room,
//! nothing lost.

use super::*;

/// `text` folded at `room` at the banner's breaks, as texts; no row wider
/// than `room`.
fn folded(text: &str, room: usize) -> Vec<String> {
    let rows = wrap(&[Span::plain(text)], room, BREAKS);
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
    assert_eq!(folded(model, 60), [model]);
    assert_eq!(
        folded(model, 40),
        ["anthropic:claude-haiku-5-5 · low", "real workspace"]
    );
    assert_eq!(folded(HINT, 24), ["/help for commands", "Ctrl+D to quit"]);
}

/// A path that does not fit breaks after a `/`, and the branch after it
/// stays whole where it fits on a row.
#[test]
fn a_path_breaks_after_a_slash_and_keeps_its_branch_whole() {
    let path = "~/projects/haest/.claude/worktrees/g6-mascot (wt/g6-mascot)";
    assert_eq!(
        folded(path, 50),
        [
            "~/projects/haest/.claude/worktrees/g6-mascot",
            "(wt/g6-mascot)"
        ]
    );
    assert_eq!(
        folded(path, 30),
        [
            "~/projects/haest/.claude/",
            "worktrees/g6-mascot",
            "(wt/g6-mascot)"
        ]
    );
    assert_eq!(
        folded(path, 24),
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
        let rows = folded(long, room);
        assert!(kept(long, &rows), "{room}: {rows:?}");
    }
    let model = "openrouter:vendor/a-model-name-that-is-very-long · high";
    for room in [12, 24, 40] {
        let rows = folded(model, room);
        assert!(kept(model, &rows), "{room}: {rows:?}");
    }
}
