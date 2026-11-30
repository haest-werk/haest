//! What a Grep answer leaves out, and that its data says so: `head_limit`,
//! long lines, an answer over its size, files rg could not read.

use haest_core::{tool::Tool, workspace::ExecResult};
use serde_json::json;

use super::{GrepTool, grep_with, rg_answering};
use crate::testkit::{ctx, input};

#[tokio::test]
async fn matches_survive_files_rg_could_not_read_and_the_model_is_told_which() {
    let partial = ExecResult {
        stdout: "src/a.ts\n".into(),
        stderr: "rg: src/locked.ts: Permission denied (os error 13)\n".into(),
        exit_code: 2,
        ..Default::default()
    };
    let r = grep_with(partial).await.unwrap();
    assert!(!r.is_error);
    assert_eq!(r.content.lines().next(), Some("src/a.ts"));
    assert!(r.content.contains("src/locked.ts"));
    // The data is not the whole answer either, and says so.
    let data = r.structured.unwrap();
    assert_eq!(data["files"], json!(["/p/src/a.ts"]));
    assert_eq!(data["truncated"], json!(true));
}

#[tokio::test]
async fn head_limit_keeps_the_first_lines_and_long_lines_are_clipped() {
    let long = "y".repeat(2000);
    let ws = rg_answering(ExecResult::ok(format!("a:1:x\nb:2:x\n\nc:3:{long}\n")));
    let r = GrepTool
        .execute(
            input(json!({"pattern": "x", "head_limit": 2})),
            &ctx(ws.clone()),
        )
        .await
        .unwrap();
    let lines: Vec<_> = r.content.lines().collect();
    assert_eq!(lines[..2], ["a:1:x", "b:2:x"]);
    assert!(!r.content.contains("c:3"));
    // The first two were asked for: no cap cut them.
    let data = r.structured.unwrap();
    assert_eq!(data["files"].as_array().unwrap().len(), 2);
    assert_eq!(data["truncated"], json!(false));
    let all = GrepTool
        .execute(input(json!({"pattern": "x"})), &ctx(ws))
        .await
        .unwrap();
    let c = all.content.lines().find(|l| l.starts_with("c:3:")).unwrap();
    assert!(c.chars().count() < 600);
}

/// A match the model's answer shows only the start of is not the whole
/// match: the data says a cap cut it.
#[tokio::test]
async fn a_clipped_match_line_makes_the_data_truncated() {
    let long = "y".repeat(2000);
    let call = || input(json!({"pattern": "x", "output_mode": "content"}));
    let ws = rg_answering(ExecResult::ok(format!("./a.ts:1:x\n./c.ts:3:x {long}\n")));
    let cut = GrepTool.execute(call(), &ctx(ws)).await.unwrap();
    let data = cut.structured.unwrap();
    let shown = data["matches"][1]["text"].as_str().unwrap();
    assert!(shown.chars().count() < long.len(), "the line was clipped");
    assert_eq!(data["truncated"], json!(true));
    let ws = rg_answering(ExecResult::ok("./a.ts:1:x\n./c.ts:3:x y\n"));
    let whole = GrepTool.execute(call(), &ctx(ws)).await.unwrap();
    assert_eq!(whole.structured.unwrap()["truncated"], json!(false));
}

/// A `tool.after` hook may read only the text, so the data holds nothing
/// the text does not show: of an answer cut to its size, only the matches
/// the text kept.
#[tokio::test]
async fn the_data_holds_nothing_the_text_does_not_show() {
    let many: String = (0..3000)
        .map(|i| format!("./f{i}.ts:1:match {i:0>90}\n"))
        .collect();
    let ws = rg_answering(ExecResult::ok(many));
    let call = input(json!({"pattern": "match", "output_mode": "content"}));
    let r = GrepTool.execute(call, &ctx(ws)).await.unwrap();
    let data = r.structured.unwrap();
    let matches = data["matches"].as_array().unwrap();
    assert!(!matches.is_empty() && matches.len() < 3000);
    assert_eq!(data["truncated"], json!(true));
    for m in matches {
        let text = m["text"].as_str().unwrap();
        assert!(r.content.contains(text), "the text does not show {text}");
    }
}
