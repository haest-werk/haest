//! An edit's block, from the diff Edit and Write carry: its lines numbered
//! by the file, the changed ones on their background up to the right
//! margin, a new file's lines on none.

use super::*;

fn edit_output() -> ToolOutput {
    let diff = "@@ -1,5 +1,5 @@\n def greet(name):\n-    return f\"Helo, {name}!\"\n+    return f\"Hello, {name}!\"\n \n \n if x:\n";
    ToolOutput::text("Edited /p/g.py (1 replacement)")
        .with_result(json!({"kind": "diff", "path": "/p/g.py", "diff": diff}))
}

/// An edit shows what it added and removed, then its lines numbered by
/// the file: the removed one on red, the added one on green, the word
/// that changed on a stronger one of each, the lines around it as they
/// are.
#[test]
fn an_edit_shows_a_numbered_diff_with_its_changed_words_marked() {
    let edit = call("Edit", json!({"file_path": "/p/g.py"}));
    let b = block(&edit, &edit_output(), 3, look());
    let rows = texts(&b.rows);
    let at = |text: &str| rows.iter().position(|r| r.contains(text)).unwrap();
    assert!(rows[2].contains('1'), "the counts: {rows:?}");
    let (old, new) = (at("Helo,"), at("Hello,"));
    assert!(
        rows[old].contains("2 -") && rows[new].contains("2 +"),
        "{rows:?}"
    );
    assert!(rows[at("def greet")].contains(" 1 "), "{rows:?}");
    assert!(rows[at("if x:")].contains(" 5 "), "{rows:?}");
    let p = look().palette;
    let word = |row: usize, text: &str| {
        b.rows[row]
            .spans
            .iter()
            .find(|s| s.text == text)
            .map(|s| s.style.bg)
    };
    assert_eq!(word(old, "Helo"), Some(Some(p.removed.word)));
    assert_eq!(word(new, "Hello"), Some(Some(p.added.word)));
    // Past the indent, all of it on a background.
    assert!(b.rows[old].spans[1..].iter().all(|s| s.style.bg.is_some()));
    assert!(
        b.rows[new]
            .spans
            .iter()
            .any(|s| s.style.bg == Some(p.added.row))
    );
    // The background reaches across the block.
    assert_eq!(b.rows[old].width(), b.rows[new].width());
    assert!(b.whole.is_none());
}

/// A new file is its lines numbered, on no background, and how many it
/// wrote.
#[test]
fn a_new_file_shows_its_numbered_lines() {
    let out = ToolOutput::text("Created /p/n.py (8 bytes)").with_result(
        json!({"kind": "diff", "path": "/p/n.py", "diff": "@@ -0,0 +1,2 @@\n+a = 1\n+b = 2\n"}),
    );
    let b = block(
        &call("Write", json!({"file_path": "/p/n.py"})),
        &out,
        3,
        look(),
    );
    let rows = texts(&b.rows);
    assert!(rows[2].contains('2'), "{rows:?}");
    assert!(
        rows[3].contains("1 ") && rows[3].contains("a = 1"),
        "{rows:?}"
    );
    assert!(
        b.rows
            .iter()
            .flat_map(|r| &r.spans)
            .all(|s| s.style.bg.is_none())
    );
}

/// A diff's changed lines are on their background up to a right margin as
/// wide as the left one, inside the block's width (the screen's last
/// column stays free, as on every row), not to the screen's edge.
#[test]
fn a_diffs_background_stops_at_the_right_margin() {
    let edit = call("Edit", json!({"file_path": "/p/g.py"}));
    let b = block(&edit, &edit_output(), 3, look());
    let changed = b.rows.iter().find(|r| r.text().contains("Helo,")).unwrap();
    let block_width = look().width - 1;
    assert_eq!(
        changed.width(),
        block_width - INDENT.len(),
        "{:?}",
        changed.text()
    );
}
