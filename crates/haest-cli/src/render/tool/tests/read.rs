//! Read's block: a count of what it read, never the file (D84), from its
//! data as it ran and from the text alone as a history keeps it.

use haest::{
    core::{tool::ToolContext, workspace::ShutWorkspace},
    tools::read_text_output,
};
use serde_json::Value;

use super::*;

/// What Read gives for a file holding `text`, called with `input`.
fn read_of(text: &str, input: &Value) -> ToolOutput {
    let input = input.as_object().cloned().unwrap();
    let ctx = ToolContext::new("/", ShutWorkspace);
    read_text_output(text, text.len(), &input, &ctx, "").unwrap()
}

/// The rows of the block of Read called with `input` on a file of `text`:
/// as it ran, and as a history keeps it (the text the model read alone).
fn live_and_kept(text: &str, input: &Value) -> (Vec<String>, Vec<String>) {
    let call = call("Read", input.clone());
    let out = read_of(text, input);
    let kept = ToolOutput::text(out.content.clone());
    let rows = |out: &ToolOutput| texts(&block(&call, out, 3, look()).rows);
    (rows(&out), rows(&kept))
}

/// A read drawn from a history, which keeps no data of it, says what its
/// block said as it ran, never what the lines say: the whole file's count,
/// or the part it read and of how many lines (from the numbers Read put
/// before each line and its note on what is left).
#[test]
fn a_read_from_a_history_says_what_it_said_as_it_ran() {
    let text: String = (1..=12).map(|n| format!("row {n}\n")).collect();
    for input in [
        json!({"file_path": "/g.py"}),
        json!({"file_path": "/g.py", "offset": 9, "limit": 2}),
        json!({"file_path": "/g.py", "offset": 9}),
        json!({"file_path": "/g.py", "limit": 3}),
    ] {
        let (live, kept) = live_and_kept(&text, &input);
        assert_eq!(live.len(), 3, "a count alone: {live:?}");
        assert_eq!(kept, live, "{input}");
    }
    let whole = live_and_kept(&text, &json!({"file_path": "/g.py"})).0;
    let part = live_and_kept(&text, &json!({"file_path": "/g.py", "offset": 9})).0;
    assert_ne!(whole[2], part[2], "a part says it is one");
}

/// A read whose offset is past the end of the file read nothing, and says
/// so: never a range that runs backwards. Drawn from a history it says the
/// same.
#[test]
fn a_read_past_the_end_says_it_read_nothing() {
    let input = json!({"file_path": "/g.py", "offset": 10});
    let (live, kept) = live_and_kept("a\nb\nc\n", &input);
    assert_eq!(live.len(), 3, "{live:?}");
    assert!(!live[2].contains("4-3"), "{live:?}");
    assert!(live[2].contains('0') && live[2].contains('3'), "{live:?}");
    assert_eq!(kept, live);
}

/// Read's notes count one line in the singular (`[1 more line; ...]`,
/// `(empty: file has 1 line, ...)`): drawn from a history, a part that
/// leaves one line and a read past the end of a one-line file say what
/// they said as they ran.
#[test]
fn a_note_that_counts_one_line_is_read_from_a_history_too() {
    let text: String = (1..=12).map(|n| format!("row {n}\n")).collect();
    let (live, kept) = live_and_kept(&text, &json!({"file_path": "/g.py", "limit": 11}));
    assert_eq!(kept, live, "one line left");
    let (live, kept) = live_and_kept("a\n", &json!({"file_path": "/g.py", "offset": 5}));
    assert_eq!(kept, live, "past the end of one line");
}
