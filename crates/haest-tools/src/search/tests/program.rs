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
