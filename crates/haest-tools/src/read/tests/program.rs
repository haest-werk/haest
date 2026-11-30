//! A program's Read ([`ToolContext::is_program`](haest_core::tool::ToolContext::is_program)):
//! held to its own caps, which bound the program's memory.

use std::sync::Arc;

use haest_core::tool::Tool;
use serde_json::{Value, json};

use super::{ReadTool, big_file, shown_lines};
use crate::{
    program::{PROGRAM_CHARS, PROGRAM_READ_LINES},
    testkit::{TestWorkspace, ctx, input},
};

/// The data a program's Read of `/p/f.txt` holding `text` gets.
async fn program_read(text: &str, call: Value) -> Value {
    let ws = TestWorkspace::from_files([("/p/f.txt", text)]);
    let out = ReadTool::default()
        .execute(input(call), &ctx(ws).with_program(true))
        .await
        .unwrap();
    out.structured.unwrap()
}

fn chars(data: &Value) -> usize {
    data["text"].as_str().unwrap().chars().count()
}

/// A program's call goes into no context: with no limit it gets every
/// line, where the model's own call stops at its budget.
#[tokio::test]
async fn a_programs_read_gets_the_whole_file_and_the_models_keeps_its_budget() {
    let ws: Arc<TestWorkspace> = big_file();
    let call = || input(json!({"file_path": "big.txt"}));
    let program = ReadTool::default()
        .execute(call(), &ctx(ws.clone()).with_program(true))
        .await
        .unwrap();
    let data = program.structured.unwrap();
    assert_eq!(data["endLine"], 3000);
    assert_eq!(data["truncated"], false);
    assert_eq!(data["text"].as_str().unwrap().lines().count(), 3000);
    let model = ReadTool::default().execute(call(), &ctx(ws)).await.unwrap();
    assert!(shown_lines(&model.content) < 3000);
    assert_eq!(model.structured.unwrap()["truncated"], true);
}

#[tokio::test]
async fn a_programs_read_stops_at_its_line_cap_and_says_so() {
    let text = "x\n".repeat(PROGRAM_READ_LINES + 5);
    for call in [
        json!({"file_path": "f.txt"}),
        json!({"file_path": "f.txt", "limit": PROGRAM_READ_LINES + 5}),
    ] {
        let data = program_read(&text, call).await;
        assert_eq!(data["endLine"], PROGRAM_READ_LINES);
        assert_eq!(data["totalLines"], PROGRAM_READ_LINES + 5);
        assert_eq!(data["truncated"], true);
    }
}

/// The size cap counts what the program gets: whole lines, however long,
/// not the 2,000 characters of each the model's read shows.
#[tokio::test]
async fn a_programs_read_of_long_lines_stops_at_its_size_cap_and_says_so() {
    let line = "y".repeat(15_000);
    let lines = PROGRAM_CHARS / line.len() + 50;
    let text = vec![line.as_str(); lines].join("\n");
    let data = program_read(&text, json!({"file_path": "f.txt"})).await;
    assert!(chars(&data) <= PROGRAM_CHARS, "{} characters", chars(&data));
    assert_eq!(data["truncated"], true);
    assert_eq!(data["totalLines"], lines);
    let end = data["endLine"].as_u64().unwrap() as usize;
    assert!(end > 1 && end < lines);
    let got: Vec<&str> = data["text"].as_str().unwrap().lines().collect();
    assert_eq!(got.len(), end);
    assert!(got.iter().all(|l| *l == line), "a line was cut");
}

/// One line the cap cannot hold is cut to it: a 30 MB line must not reach
/// the program whole.
#[tokio::test]
async fn one_line_over_a_programs_size_cap_is_cut_and_says_so() {
    let text = "z".repeat(PROGRAM_CHARS + 10);
    let data = program_read(&text, json!({"file_path": "f.txt"})).await;
    assert!(chars(&data) <= PROGRAM_CHARS, "{} characters", chars(&data));
    assert!(chars(&data) > PROGRAM_CHARS / 2, "the cap's worth is kept");
    assert_eq!(data["truncated"], true);
    assert_eq!(
        (data["startLine"].clone(), data["endLine"].clone()),
        (json!(1), json!(1))
    );
}

/// `allow_large` lifts the model's budget; a program's read has none, so
/// the input a program reads leaves the field out. A call that carries it
/// is read as any other.
#[tokio::test]
async fn a_program_is_not_offered_allow_large_and_a_call_with_it_still_reads() {
    let read = ReadTool::default();
    let fields = |schema: Value| -> Vec<String> {
        let props = schema["properties"].as_object().unwrap();
        let mut names: Vec<String> = props.keys().cloned().collect();
        names.sort();
        names
    };
    let (model, program) = (fields(read.parameters()), fields(read.program_parameters()));
    assert!(model.iter().any(|f| f == "allow_large"));
    let rest: Vec<String> = model.into_iter().filter(|f| f != "allow_large").collect();
    assert_eq!(program, rest);
    let call = json!({"file_path": "f.txt", "allow_large": true});
    assert_eq!(program_read("a\nb\n", call).await["text"], "a\nb");
}
