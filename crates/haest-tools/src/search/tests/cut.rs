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

#[tokio::test]
async fn offset_skips_before_head_limit() {
    let ws = rg_answering(ExecResult::ok("a.ts\nb.ts\nc.ts\nd.ts\n"));
    let r = GrepTool
        .execute(
            input(json!({"pattern": "x", "offset": 1, "head_limit": 2})),
            &ctx(ws),
        )
        .await
        .unwrap();
    assert_eq!(r.content, "b.ts\nc.ts\n[1 more line]");
    let data = r.structured.unwrap();
    assert_eq!(data["files"], json!(["/p/b.ts", "/p/c.ts"]));
    assert_eq!(data["truncated"], json!(false));
}

/// A match the model's answer shows only the start of is not the whole
/// match: the data says a cap cut it, and holds the start as rg printed it.
/// The note that the line was cut is the text's: in the data it would be
/// part of the match, or of a path.
#[tokio::test]
async fn a_clipped_line_is_its_start_in_the_data_and_makes_it_truncated() {
    let long = "y".repeat(2000);
    let call = |mode: &str| input(json!({"pattern": "x", "output_mode": mode}));
    let ws = rg_answering(ExecResult::ok(format!("./a.ts:1:x\n./c.ts:3:x {long}\n")));
    let cut = GrepTool.execute(call("content"), &ctx(ws)).await.unwrap();
    let data = cut.structured.unwrap();
    let shown = data["matches"][1]["text"].as_str().unwrap();
    assert!(shown.chars().count() < long.len(), "the line was clipped");
    assert!(
        format!("x {long}").starts_with(shown),
        "not the line's start: {shown}"
    );
    assert!(cut.content.contains(shown));
    assert_eq!(data["truncated"], json!(true));
    // A path over the line cap: the data's is the start of the real one.
    let path = format!("./{}.ts", "d/".repeat(400));
    let ws = rg_answering(ExecResult::ok(format!("{path}\n")));
    let files = GrepTool
        .execute(call("files_with_matches"), &ctx(ws))
        .await
        .unwrap();
    let data = files.structured.unwrap();
    let listed = data["files"][0].as_str().unwrap();
    assert!(format!("/p/{}", &path[2..]).starts_with(listed), "{listed}");
    assert_eq!(data["truncated"], json!(true));
    let ws = rg_answering(ExecResult::ok("./a.ts:1:x\n./c.ts:3:x y\n"));
    let whole = GrepTool.execute(call("content"), &ctx(ws)).await.unwrap();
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
