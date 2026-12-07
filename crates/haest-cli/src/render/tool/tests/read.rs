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
