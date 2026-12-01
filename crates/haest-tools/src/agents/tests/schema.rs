//! A typed answer: a program's Agent call with `schema` resolves to the
//! JSON value the subagent's answer is, after telling it what is wrong at
//! most twice; a model's own call reads as it always did.

use std::sync::{Arc, Mutex};

use haest_core::{Message, ShutWorkspace, ToolContext, ToolOutput, ToolRef};
use serde_json::{Value, json};

use super::{
    caps,
    support::{Rig, now, say},
};
use crate::agents::SCHEMA_RETRIES;

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {"files": {"type": "integer"}, "worst": {"type": "string"}},
        "required": ["files", "worst"]
    })
}

/// A conversation whose subagents say `answers` in turn (the last one
/// again after), each request's last user message kept in `heard`.
fn rig(answers: &'static [&'static str], heard: &Arc<Mutex<Vec<String>>>) -> Rig {
    let heard = heard.clone();
    let sub = now(move |req, n| {
        let last = req.messages.iter().rev().find_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        });
        heard.lock().unwrap().push(last.unwrap_or_default());
        say(answers[n.min(answers.len() - 1)])
    });
    Rig::new(now(|_, _| say("ok")), sub, caps())
}

fn agent_tool(r: &Rig) -> ToolRef {
    let tools = r.main.deps().tools().tools();
    tools.iter().find(|t| t.name() == "Agent").cloned().unwrap()
}

/// The Agent call `input` as a Code program makes it.
async fn from_a_program(r: &Rig, input: Value) -> ToolOutput {
    let ctx = ToolContext::new("/p", ShutWorkspace).with_program(true);
    let input = input.as_object().cloned().unwrap();
    agent_tool(r).execute(input, &ctx).await.unwrap()
}

fn asked(schema: Value) -> Value {
    json!({"description": "count", "prompt": "count the files", "schema": schema})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_programs_call_with_a_schema_resolves_to_the_value() {
    let heard = Arc::default();
    let r = rig(
        &["```json\n{\"files\": 3, \"worst\": \"a.rs\"}\n```"],
        &heard,
    );
    let out = from_a_program(&r, asked(schema())).await;
    assert!(!out.is_error, "{}", out.content);
    let value = json!({"files": 3, "worst": "a.rs"});
    assert_eq!(out.structured, Some(value.clone()));
    assert_eq!(serde_json::from_str::<Value>(&out.content).unwrap(), value);
    let brief = heard.lock().unwrap()[0].clone();
    assert!(brief.starts_with("count the files"), "{brief}");
    assert!(
        brief.contains("ONE JSON value that matches this JSON Schema"),
        "{brief}"
    );
    assert!(brief.contains("\"worst\""), "{brief}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_does_not_match_is_told_why_and_asked_again() {
    let heard = Arc::default();
    let r = rig(
        &["three files", "{\"files\": 3, \"worst\": \"a.rs\"}"],
        &heard,
    );
    let out = from_a_program(&r, asked(schema())).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(out.structured, Some(json!({"files": 3, "worst": "a.rs"})));
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 2, "one more model call, in the same turn");
    assert!(
        heard[1].contains("does not match the JSON Schema"),
        "{}",
        heard[1]
    );
    assert!(heard[1].contains("it holds no JSON value"), "{}", heard[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_never_matches_fails_the_call_with_why() {
    let heard = Arc::default();
    let r = rig(&["{\"files\": \"many\", \"worst\": \"a.rs\"}"], &heard);
    let out = from_a_program(&r, asked(schema())).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(out.structured, None);
    assert!(
        out.content.contains("`files` is \"many\", not integer"),
        "{}",
        out.content
    );
    assert_eq!(heard.lock().unwrap().len(), 1 + SCHEMA_RETRIES);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schema_needs_the_foreground_and_an_object() {
    let heard = Arc::default();
    let r = rig(&["{}"], &heard);
    let mut background = asked(schema());
    background["run_in_background"] = json!(true);
    let ctx = ToolContext::new("/p", ShutWorkspace).with_program(true);
    let call = |input: Value| {
        let tool = agent_tool(&r);
        let ctx = ctx.clone();
        async move {
            tool.execute(input.as_object().cloned().unwrap(), &ctx)
                .await
        }
    };
    let err = call(background).await.unwrap_err().to_string();
    assert!(err.contains("run_in_background"), "{err}");
    let err = call(asked(json!("an object")))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("JSON Schema"), "{err}");
    assert!(heard.lock().unwrap().is_empty(), "no subagent ran");
}

/// A `type` JSON Schema does not have, at any depth, would fail every
/// answer after the whole task: it is refused before anything runs, named.
#[tokio::test(flavor = "multi_thread")]
async fn a_schema_type_json_schema_does_not_have_is_refused_before_the_spawn() {
    let heard = Arc::default();
    let r = rig(&["{\"n\": 1}"], &heard);
    let ctx = ToolContext::new("/p", ShutWorkspace).with_program(true);
    for (schema, named) in [
        (
            json!({"type": "object", "properties": {"n": {"type": "int"}}}),
            "int",
        ),
        (json!({"type": "OBJECT"}), "OBJECT"),
        (
            json!({"type": "object", "properties": {"n": {"type": ["integer", "nil"]}}}),
            "nil",
        ),
    ] {
        let input = asked(schema).as_object().cloned().unwrap();
        let err = agent_tool(&r).execute(input, &ctx).await.unwrap_err();
        assert!(err.to_string().contains(named), "{err}");
    }
    assert!(heard.lock().unwrap().is_empty(), "no subagent ran");
}

/// The model reads Agent as it always did; `schema` is a program's.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_program_reads_or_passes_a_schema() {
    let heard = Arc::default();
    let r = rig(&["the answer"], &heard);
    let tool = agent_tool(&r);
    assert!(tool.parameters()["properties"].get("schema").is_none());
    assert!(!tool.description().contains("schema"));
    assert!(
        tool.program_parameters()["properties"]
            .get("schema")
            .is_some()
    );
    assert!(tool.program_description().contains("`schema`"));
    // A call the model makes with one is a call without it.
    let ctx = ToolContext::new("/p", ShutWorkspace);
    let input = asked(schema()).as_object().cloned().unwrap();
    let out = tool.execute(input, &ctx).await.unwrap();
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(out.content, "the answer");
    assert_eq!(out.structured, None);
    assert!(!heard.lock().unwrap()[0].contains("JSON Schema"));
}
