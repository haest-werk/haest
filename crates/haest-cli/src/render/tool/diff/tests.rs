//! Diffs read from hunks and drawn.

use super::*;

fn line(side: Side, number: usize, text: &str) -> Item {
    Item::Line(Numbered {
        side,
        number,
        text: text.into(),
    })
}

/// Each line carries its number in the file: a removed one the old
/// file's, the rest the new one's; two hunks have a gap between them, and
/// a note about the last newline is no line.
#[test]
fn hunks_read_as_lines_numbered_by_the_file() {
    let diff = Diff::read(
        "@@ -2,2 +2,3 @@\n a\n-b\n+B\n+c\n@@ -20 +21 @@\n-z\n\\ No newline at end of file\n+Z\n",
    );
    let want = [
        line(Side::Same, 2, "a"),
        line(Side::Removed, 3, "b"),
        line(Side::Added, 3, "B"),
        line(Side::Added, 4, "c"),
        Item::Gap,
        line(Side::Removed, 20, "z"),
        line(Side::Added, 21, "Z"),
    ];
    assert_eq!(diff.0, want);
    assert_eq!(diff.counts(), (3, 2));
    assert!(!diff.creates());
    assert!(Diff::read("@@ -0,0 +1,2 @@\n+a\n+b\n").creates());
}

/// What any tool sends as a diff draws without a panic, numbers that do
/// not read as numbers as 0.
#[test]
fn a_diff_that_is_not_one_draws_without_a_panic() {
    let odd = format!("@@ -é +{} @@\n+x\n-\n\u{1b}\n", usize::MAX);
    let rows = Diff::read(&odd).rows("f", 40, Palette::default());
    assert_eq!(rows.len(), 2);
}

/// The words that changed are marked, a removed line paired with the
/// added line in its place; two lines with little in common are marked
/// whole by their background alone.
#[test]
fn the_changed_words_of_a_line_and_its_replacement_are_marked() {
    let old = r#"    return f"Helo, {name}!""#;
    let new = r#"    return f"Hello, {name}!""#;
    let (o, n) = changed_words(old, new).unwrap();
    assert_eq!(marked_words(old, &o), ["Helo"]);
    assert_eq!(marked_words(new, &n), ["Hello"]);
    assert!(changed_words("let a = 1;", "fn main() {}").is_none());

    let items = [
        line(Side::Removed, 1, "x = 1"),
        line(Side::Removed, 2, "y = 2"),
        line(Side::Added, 1, "x = 3"),
        line(Side::Same, 2, "z"),
        line(Side::Added, 3, "w = 4"),
    ];
    let marks = marks(&items);
    assert_eq!(marked_words("x = 1", &marks[0]), ["1"]);
    assert!(marks[1].is_empty(), "no line took its place");
    assert_eq!(marked_words("x = 3", &marks[2]), ["3"]);
    assert!(marks[4].is_empty(), "nothing removed before it");
}

/// The pieces of `text` that `marks` mark.
fn marked_words<'a>(text: &'a str, marks: &[Range<usize>]) -> Vec<&'a str> {
    marks.iter().map(|r| &text[r.clone()]).collect()
}
