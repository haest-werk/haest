//! A program's calls are not held to the model's caps (Glob's 200 paths,
//! Read's 2,000 lines), and a call whose data is still partial is named
//! after the output, where the model reads it.

use haest_core::tool::Tool;
use haest_tools::{GlobTool, ReadTool};
use serde_json::json;

use super::{builtins, code_over, returned, run_in};
use crate::{
    code::{OUTPUT_END, signature::Shapes},
    testkit::{MemWorkspace, ctx, input},
};

/// The harness's lines after the fence.
fn after_fence(content: &str) -> Vec<&str> {
    let mut lines = content.split('\n');
    lines.find(|l| *l == OUTPUT_END);
    lines.collect()
}

/// `n` numbered lines.
fn log(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

#[tokio::test]
async fn a_programs_glob_gets_every_file_past_the_models_cap() {
    let ws = MemWorkspace::from_files((0..250).map(|i| (format!("/p/o/f{i}.json"), "{}")));
    let code =
        "const r = await tools.Glob({ pattern: 'o/*.json' }); return [r.files.length, r.truncated]";
    let out = run_in(
        &code_over(builtins(), &[]),
        code,
        json!({}),
        &ctx(ws.clone()),
    )
    .await;
    assert_eq!(returned(&out), Some(json!([250, false])), "{}", out.content);
    assert!(
        after_fence(&out.content)
            .iter()
            .all(|l| !l.contains("partial"))
    );
    // The model's own call keeps its cap.
    let direct = GlobTool::new()
        .execute(input(json!({"pattern": "o/*.json"})), &ctx(ws))
        .await
        .unwrap();
    assert_eq!(
        direct.structured.unwrap()["files"]
            .as_array()
            .unwrap()
            .len(),
        200
    );
}

#[tokio::test]
async fn a_programs_read_gets_every_line_of_a_long_file() {
    let ws = MemWorkspace::from_files([("/p/app.log", log(20_000))]);
    let code = "const r = await tools.Read({ file_path: 'app.log' })
       return [r.text.split('\\n').length, r.endLine, r.totalLines, r.truncated]";
    let out = run_in(
        &code_over(builtins(), &[]),
        code,
        json!({}),
        &ctx(ws.clone()),
    )
    .await;
    assert_eq!(
        returned(&out),
        Some(json!([20_000, 20_000, 20_000, false])),
        "{}",
        out.content
    );
    let direct = ReadTool::new()
        .execute(input(json!({"file_path": "app.log"})), &ctx(ws))
        .await
        .unwrap();
    assert!(direct.structured.unwrap()["endLine"].as_u64().unwrap() < 20_000);
}

/// A read a cap cut short is a field the program may never read: the
/// result names the call, and which part it got, outside the fence. A part
/// the program asked for is no such thing.
#[tokio::test]
async fn a_result_a_cap_cut_is_named_after_the_output_and_an_asked_part_is_not() {
    let lines = 250_000;
    let ws = MemWorkspace::from_files([("/p/app.log", "x\n".repeat(lines))]);
    let code = "const part = await tools.Read({ file_path: 'app.log', limit: 10 })
       const tail = await tools.Read({ file_path: 'app.log', offset: 249000 })
       const all = await tools.Read({ file_path: 'app.log' })
       return [part.truncated, tail.truncated, all.truncated, all.endLine < all.totalLines]";
    let out = run_in(&code_over(builtins(), &[]), code, json!({}), &ctx(ws)).await;
    assert_eq!(
        returned(&out),
        Some(json!([false, false, true, true])),
        "{}",
        out.content
    );
    let partial: Vec<&str> = after_fence(&out.content)
        .into_iter()
        .filter(|l| l.contains("partial"))
        .collect();
    assert_eq!(partial.len(), 1, "{}", out.content);
    let line = partial[0];
    // The cut call only: one Read of three, and how much of the file it got.
    assert!(line.contains("Read x1"), "{line}");
    assert!(line.contains(&lines.to_string()), "{line}");
}

/// The program's memory holds a read at its cap, even of text that takes
/// two bytes a character in the engine.
#[tokio::test]
async fn a_read_at_the_program_cap_fits_the_engine() {
    let wide: String = (0..100_000).map(|_| "ä".repeat(30) + "\n").collect();
    let ws = MemWorkspace::from_files([("/p/wide.txt", wide)]);
    let code = "const r = await tools.Read({ file_path: 'wide.txt' }); return [r.text.length, r.truncated]";
    let out = run_in(&code_over(builtins(), &[]), code, json!({}), &ctx(ws)).await;
    assert_eq!(
        returned(&out),
        Some(json!([100_000 * 31 - 1, false])),
        "{}",
        out.content
    );
}

/// A program reads a tool's input as the tool gives it to programs: Read's
/// `allow_large`, which does nothing for a program's call, is in neither
/// the signature line nor `describe()`. A program that passes it out of
/// habit is not refused for it.
#[tokio::test]
async fn a_field_a_tool_keeps_from_programs_is_not_listed_and_still_taken() {
    let shapes = Shapes::of(&builtins(), Vec::new());
    let read = shapes.get("Read").unwrap();
    for text in [read.line(), read.declaration()] {
        assert!(
            text.contains("file_path") && text.contains("limit"),
            "{text}"
        );
        assert!(!text.contains("allow_large"), "{text}");
    }
    let ws = MemWorkspace::from_files([("/p/a.txt", "one\ntwo\n")]);
    let code = "return (await tools.Read({ file_path: 'a.txt', allow_large: true })).text";
    let out = run_in(&code_over(builtins(), &[]), code, json!({}), &ctx(ws)).await;
    assert_eq!(returned(&out), Some(json!("one\ntwo")), "{}", out.content);
}
