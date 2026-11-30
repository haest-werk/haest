//! A program's Grep ([`ToolContext::is_program`](haest_core::tool::ToolContext::is_program)):
//! whole lines, held to its own size cap.

use haest_core::{tool::Tool, workspace::ExecResult};
use serde_json::json;

use super::{GrepTool, rg_answering};
use crate::{
    program::PROGRAM_CHARS,
    testkit::{ctx, input},
};

/// The line cut and the answer's size keep the model's context small; a
/// program's call gets whole lines, past the model's answer size.
#[tokio::test]
async fn a_programs_grep_keeps_whole_lines_and_every_match() {
    let long = "y".repeat(2000);
    // rg names each file from the target it was given: `.`.
    let many: String = (0..2000)
        .map(|i| format!("./f{i}.ts:1:x {long}\n"))
        .collect();
    let ws = rg_answering(ExecResult::ok(many));
    let call = || input(json!({"pattern": "x", "output_mode": "content"}));
    let program = GrepTool
        .execute(call(), &ctx(ws.clone()).with_program(true))
        .await
        .unwrap();
    let data = program.structured.unwrap();
    let matches = data["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2000);
    assert_eq!(matches[0]["text"], format!("x {long}"));
    assert_eq!(data["truncated"], json!(false));
    let model = GrepTool.execute(call(), &ctx(ws)).await.unwrap();
    assert_eq!(model.structured.unwrap()["truncated"], json!(true));
}

/// The cap bounds the program's memory: past it matches are left out, and
/// the data says so.
#[tokio::test]
async fn a_programs_grep_stops_at_its_size_cap_and_says_so() {
    let long = "y".repeat(2000);
    let lines = PROGRAM_CHARS / long.len() + 400;
    let many: String = (0..lines)
        .map(|i| format!("./f{i}.ts:1:x {long}\n"))
        .collect();
    let ws = rg_answering(ExecResult::ok(many));
    let call = input(json!({"pattern": "x", "output_mode": "content"}));
    let out = GrepTool
        .execute(call, &ctx(ws).with_program(true))
        .await
        .unwrap();
    let data = out.structured.unwrap();
    let matches = data["matches"].as_array().unwrap();
    assert!(!matches.is_empty() && matches.len() < lines);
    assert_eq!(data["truncated"], json!(true));
    let held: usize = matches
        .iter()
        .map(|m| m["text"].as_str().unwrap().chars().count())
        .sum();
    assert!(held <= PROGRAM_CHARS, "{held} characters");
}

/// Past its cap a program's answer ends at a line: the lines from the
/// first on, whole, and then what was left out. More output never gives a
/// program fewer matches, as it did while the text was cut in the middle
/// and the data held its first half.
#[tokio::test]
async fn past_its_cap_a_programs_grep_keeps_the_lines_from_the_first_on() {
    let line = |i: usize| format!("./f{i:0>6}.ts:1:x {i:0>83}");
    let grep = |lines: usize| async move {
        let all: String = (0..lines).map(|i| line(i) + "\n").collect();
        let call = input(json!({"pattern": "x", "output_mode": "content"}));
        let c = ctx(rg_answering(ExecResult::ok(all))).with_program(true);
        GrepTool.execute(call, &c).await.unwrap()
    };
    let per_line = line(0).len() + 1;
    let (under, over) = (
        PROGRAM_CHARS / per_line - 500,
        PROGRAM_CHARS / per_line + 500,
    );
    let matches = |out: &haest_core::tool::ToolOutput| {
        let data = out.structured.as_ref().unwrap();
        data["matches"].as_array().unwrap().len()
    };
    let (fits, cut) = (grep(under).await, grep(over).await);
    assert!(
        matches(&cut) >= matches(&fits),
        "{} < {}",
        matches(&cut),
        matches(&fits)
    );
    assert_eq!(cut.structured.as_ref().unwrap()["truncated"], json!(true));
    assert!(cut.content.chars().count() <= PROGRAM_CHARS);
    let lines: Vec<&str> = cut.content.lines().collect();
    let (note, kept) = lines.split_last().unwrap();
    assert!(kept.len() > under, "{} lines kept", kept.len());
    assert!(
        kept.iter().enumerate().all(|(i, l)| *l == line(i)),
        "a line is not rg's"
    );
    assert!(note.contains(&(over - kept.len()).to_string()), "{note}");
}
