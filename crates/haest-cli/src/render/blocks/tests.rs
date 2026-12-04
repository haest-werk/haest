//! Tool blocks on the terminal, and `/expand`.

use std::time::Instant;

use haest::{LoopEvent, ToolCall, ToolOutput, ToolResultMessage};
use serde_json::{Value, json};

use crate::render::{Renderer, tests::call, tool::tests::shell};

fn result(call: ToolCall, output: ToolOutput) -> LoopEvent {
    LoopEvent::ToolResult {
        message: ToolResultMessage {
            tool_call_id: "c".into(),
            tool_name: call.name.clone(),
            content: output.content.clone(),
            is_error: output.is_error,
            media: vec![],
        },
        call,
        output,
        duration_ms: 3,
    }
}

/// `seq 1 40`, answered.
fn forty() -> LoopEvent {
    let seq: String = (1..=40).map(|n| format!("{n}\n")).collect();
    result(call("Bash", json!({"command": "seq 1 40"})), shell(&seq, 0))
}

/// The lines of `err` that are a number alone, as numbers.
fn numbers(err: &str) -> Vec<u32> {
    err.lines()
        .filter_map(|l| l.trim_start_matches([' ', '⎿']).parse().ok())
        .collect()
}

/// A tool call is a block on stderr; stdout keeps the answer alone, and
/// `--json` writes the call's frame as it always did, every field of the
/// output in it.
#[test]
fn a_tool_call_is_a_block_on_stderr_and_its_json_frame_is_as_it_was() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, false).event(&forty(), Instant::now());
    let err = String::from_utf8(err).unwrap();
    assert!(out.is_empty());
    assert!(
        err.contains("seq 1 40") && numbers(&err).starts_with(&[1, 2]),
        "{err}"
    );

    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, true, false).event(&forty(), Instant::now());
    let line: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(line["type"], "tool_result");
    assert_eq!(line["output"]["result"]["kind"], "shell");
    assert_eq!(line["call"]["input"]["command"], "seq 1 40");
    assert!(err.is_empty());
}

/// `/expand` writes the whole of the last output a block cut; before any
/// was cut it says so, and a block that showed whole changes nothing.
#[test]
fn expand_shows_the_last_cut_output_whole() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (before, cut);
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.expand();
        before = r.err.len();
        r.event(&forty(), Instant::now());
        let short = result(call("Bash", json!({"command": "echo"})), shell("hi\n", 0));
        r.event(&short, Instant::now());
        cut = r.err.len();
        r.expand();
    }
    let err = String::from_utf8(err).unwrap();
    assert!(before > 0 && numbers(&err[..before]).is_empty(), "{err}");
    assert!(!numbers(&err[before..cut]).contains(&40), "cut at first");
    assert_eq!(numbers(&err[cut..]), (1..=40).collect::<Vec<_>>());
}

/// One blank row sets a block off from what came before it (a thought
/// that ends on one already) and from what comes after it (the answer,
/// on stdout), never two.
#[test]
fn a_block_has_one_blank_row_on_either_side() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).inert_answer();
        let echo = || result(call("Bash", json!({"command": "echo"})), shell("hi\n", 0));
        let think = LoopEvent::ThinkingDelta {
            text: "let me look".into(),
        };
        r.event(&think, Instant::now());
        r.event(&echo(), Instant::now());
        r.event(&echo(), Instant::now());
        let answer = LoopEvent::TextDelta {
            text: "done".into(),
        };
        r.event(&answer, Instant::now());
    }
    let err = String::from_utf8(err).unwrap();
    assert!(!err.contains("\n\n\n"), "two blank rows: {err:?}");
    assert_eq!(err.matches("\n\n").count(), 3, "{err:?}");
    assert!(
        err.ends_with("hi\n\n"),
        "a blank row before the answer: {err:?}"
    );
    assert_eq!(out, b"done");
}

/// An edit of `a = 1` to `a = 2` in a Python file.
fn an_edit() -> LoopEvent {
    let diff = "@@ -1 +1 @@\n-a = 1\n+a = 2\n";
    let edit = ToolOutput::text("Edited /p/a.py (1 replacement)")
        .with_result(json!({"kind": "diff", "path": "/p/a.py", "diff": diff}));
    result(call("Edit", json!({"file_path": "/p/a.py"})), edit)
}

/// The SGR parameters `text` sets, each escape's in order.
fn sgr_params(text: &str) -> Vec<u8> {
    text.split("\x1b[")
        .skip(1)
        .filter_map(|s| s.split_once('m'))
        .flat_map(|(params, _)| params.split(';').filter_map(|p| p.parse().ok()))
        .collect()
}

/// With `NO_COLOR` a block keeps its bold and dim and carries no colour, a
/// diff's backgrounds and their padding gone with the rest.
#[test]
fn with_no_color_a_block_keeps_its_modifiers_and_no_colour() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, true)
        .with_no_color(true)
        .event(&an_edit(), Instant::now());
    let err = String::from_utf8(err).unwrap();
    let params = sgr_params(&err);
    assert!(params.contains(&1), "bold: {err:?}");
    let colour = |p: &u8| matches!(p, 30..=49 | 90..=107);
    assert!(!params.iter().any(colour), "{err:?}");
    assert!(err.lines().all(|l| !l.ends_with(' ')), "{err:?}");
}

/// Where colour does not show, a block is its text alone: no escape, no
/// background's padding.
#[test]
fn without_colour_a_block_is_text_alone() {
    let ev = an_edit();
    for color in [false, true] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        Renderer::new(&mut out, &mut err, false, color).event(&ev, Instant::now());
        let err = String::from_utf8(err).unwrap();
        assert_eq!(err.contains('\x1b'), color, "{err:?}");
        if !color {
            assert!(err.lines().all(|l| l == l.trim_end()), "{err:?}");
        }
    }
}
