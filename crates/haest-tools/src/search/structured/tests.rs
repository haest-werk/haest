//! Grep's data read back from rg's lines: the shapes real rg prints (checked
//! against rg 14), each mode, the paths a naive split gets wrong, and every
//! path made absolute.

use std::path::Path;

use haest_core::tool::TRUNCATE_CHARS;
use serde_json::{Value, json};

use super::{Mode, Search};

/// The data for a model's call: held to the text's size.
fn data(search: Search<'_>, lines: &[String], cut: bool) -> Value {
    super::data(search, lines, cut, TRUNCATE_CHARS)
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(String::from).collect()
}

/// rg asked for `target`, run in `/w`.
fn search(mode: Mode, target: &str, context: bool) -> Search<'_> {
    Search {
        mode,
        target,
        cwd: Path::new("/w"),
        context,
    }
}

fn hit(path: &str, line: u64, text: &str) -> Value {
    json!({"path": path, "line": line, "text": text})
}

#[test]
fn content_lines_of_many_files_keep_a_text_that_holds_colons() {
    let out = lines("./a.md:2:foo 1\n./b.txt:1:foo x:3:y\n");
    let got = data(search(Mode::Content, ".", false), &out, false);
    assert_eq!(
        got,
        json!({"matches": [hit("/w/a.md", 2, "foo 1"), hit("/w/b.txt", 1, "foo x:3:y")], "truncated": false})
    );
}

/// A file named for a date (`-11-`) and a context line whose text holds
/// `:4:`: neither is mistaken for the other.
#[test]
fn context_groups_find_the_path_their_lines_share() {
    let out = lines(
        "d/2024-11-30.md-1-a\nd/2024-11-30.md:2:foo 1\nd/2024-11-30.md-3-b:4:c\n--\nd/2024-11-30.md:7:foo 2\n--\nd/b.txt:1:foo",
    );
    let got = data(search(Mode::Content, "d", true), &out, false);
    assert_eq!(
        got["matches"],
        json!([
            hit("/w/d/2024-11-30.md", 2, "foo 1"),
            hit("/w/d/2024-11-30.md", 7, "foo 2"),
            hit("/w/d/b.txt", 1, "foo")
        ])
    );
}

#[test]
fn a_single_file_target_has_no_path_on_its_lines_so_the_target_is_the_path() {
    let out = lines("1-a\n2:foo 1\n3-b\n--\n7:foo 2");
    let got = data(search(Mode::Content, "notes.md", true), &out, false);
    assert_eq!(
        got["matches"],
        json!([
            hit("/w/notes.md", 2, "foo 1"),
            hit("/w/notes.md", 7, "foo 2")
        ])
    );
    let count = data(search(Mode::Count, "notes.md", false), &lines("2"), false);
    assert_eq!(
        count["counts"],
        json!([{"path": "/w/notes.md", "count": 2}])
    );
}

#[test]
fn files_and_counts_have_their_own_shapes() {
    let files = data(search(Mode::Files, ".", false), &lines("./a\n./b"), false);
    assert_eq!(
        files,
        json!({"files": ["/w/a", "/w/b"], "truncated": false})
    );
    let counts = data(
        search(Mode::Count, ".", false),
        &lines("./a:1:x:3\n./b:12"),
        false,
    );
    assert_eq!(
        counts["counts"],
        json!([{"path": "/w/a:1:x", "count": 3}, {"path": "/w/b", "count": 12}])
    );
    assert_eq!(
        Mode::Content.empty(),
        json!({"matches": [], "truncated": false})
    );
}

/// The form Glob's paths are in: a target above the directory rg ran in,
/// or an absolute one, gives the same plain absolute path.
#[test]
fn every_path_is_absolute_and_plain_whatever_the_target() {
    let up = data(
        search(Mode::Files, "../x", false),
        &lines("../x/a.ts"),
        false,
    );
    assert_eq!(up["files"], json!(["/x/a.ts"]));
    let abs = data(
        search(Mode::Content, "/r/src", false),
        &lines("/r/src/a.ts:3:foo"),
        false,
    );
    assert_eq!(abs["matches"], json!([hit("/r/src/a.ts", 3, "foo")]));
}

#[test]
fn lines_left_out_say_so() {
    let headed = data(search(Mode::Files, ".", false), &lines("./a"), true);
    assert_eq!(headed["truncated"], json!(true));
    let many: Vec<String> = (0..10_000).map(|i| format!("./f{i}.txt")).collect();
    let big = data(search(Mode::Files, ".", false), &many, false);
    assert_eq!(big["truncated"], json!(true));
    let kept = big["files"].as_array().unwrap().len();
    assert!(kept > 0 && kept < many.len(), "{kept}");
}
