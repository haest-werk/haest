//! A typed answer: a program's Agent call with `schema` resolves to the
//! JSON value the subagent's answer is, after telling it what is wrong at
//! most twice; a model's own call reads as it always did.

use std::sync::{Arc, Mutex};

use haest_core::{Message, ShutWorkspace, ToolContext, ToolOutput, ToolRef, threshold::Thresholds};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    caps,
    support::{ContextFull, Host, Rig, Script, call, now, say},
};
use crate::{
    agents::{AgentDirectory, AgentError, AgentRef, SCHEMA_RETRIES, SpawnInput},
    jobs::tests::until,
};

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
    rig_of(answers, heard, Host::default())
}

/// [`rig`], its host doing what `host` says.
fn rig_of(answers: &'static [&'static str], heard: &Arc<Mutex<Vec<String>>>, host: Host) -> Rig {
    let heard = heard.clone();
    let sub = now(move |req, n| {
        let last = req.messages.iter().rev().find_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        });
        heard.lock().unwrap().push(last.unwrap_or_default());
        say(answers[n.min(answers.len() - 1)])
    });
    Rig::with_host(now(|_, _| say("ok")), sub, caps(), host)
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

/// Regression: `before_turn_end` was handed an outcome whose `wound_down`
/// was still None (the turn's end set it later), so a typed member that wound
/// down was asked again, at a model call each, for an answer its parent
/// throws away as stopped early.
#[tokio::test(flavor = "multi_thread")]
async fn a_typed_member_that_wound_down_is_not_asked_again() {
    let requests = Arc::new(Mutex::new(0));
    let counted = requests.clone();
    let sub = now(move |_, n| {
        *counted.lock().unwrap() += 1;
        match n {
            0 => vec![call("g", "Glob", json!({"pattern": "*"}))],
            _ => say("three files"),
        }
    });
    let mut r = Rig::new(now(|_, _| say("ok")), sub, caps());
    r.adjust(|d| d.with_thresholds(Thresholds::default().try_with(ContextFull).unwrap()));
    let out = from_a_program(&r, asked(schema())).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(out.structured, None);
    // The call that asked for the tool, and the answer after the notice.
    assert_eq!(*requests.lock().unwrap(), 2, "no try-again call: {out:?}");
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

/// The host sets how many times an answer is asked again: with none, one
/// that does not match fails the call after its one model call.
#[tokio::test(flavor = "multi_thread")]
async fn the_host_sets_how_many_times_an_answer_is_asked_again() {
    let heard = Arc::default();
    let host = Host {
        schema_retries: Some(0),
        ..Host::default()
    };
    let r = rig_of(
        &["{\"files\": \"many\", \"worst\": \"a.rs\"}"],
        &heard,
        host,
    );
    let out = from_a_program(&r, asked(schema())).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(heard.lock().unwrap().len(), 1, "no try after the first");
}

/// What a program reads about `schema` says how many times an answer is
/// asked again as a sentence reads: none, once, or at most that many.
#[tokio::test(flavor = "multi_thread")]
async fn the_schema_field_says_how_many_tries_in_words() {
    let said = |retries: usize| {
        let host = Host {
            schema_retries: Some(retries),
            ..Host::default()
        };
        let r = rig_of(&["{}"], &Arc::default(), host);
        let params = agent_tool(&r).program_parameters();
        params["properties"]["schema"]["description"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let none = said(0);
    assert!(!none.contains("asked again"), "{none}");
    assert!(none.contains("one that does not match throws"), "{none}");
    assert!(said(1).contains("asked again once"), "{}", said(1));
    assert!(
        said(3).contains("asked again, at most 3 times"),
        "{}",
        said(3)
    );
}

/// A typed call whose subagent never answered (stopped, failed) says what
/// happened to it, not that an answer missed the schema.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_never_answered_is_not_said_to_miss_the_schema() {
    let hangs: Script = Box::new(|_, _| Box::pin(std::future::pending()));
    let r = Rig::new(now(|_, _| say("ok")), hangs, caps());
    let (hub, tool) = (r.hub.clone(), agent_tool(&r));
    let call = tokio::spawn(async move {
        let ctx = ToolContext::new("/p", ShutWorkspace).with_program(true);
        let input = asked(schema()).as_object().cloned().unwrap();
        tool.execute(input, &ctx).await
    });
    until(5_000, || !hub.running().is_empty()).await;
    assert!(hub.stop(&hub.running()[0]));
    let out = call.await.unwrap().unwrap();
    assert!(out.is_error, "{}", out.content);
    assert!(
        !out.content.contains("matches the schema"),
        "{}",
        out.content
    );
}

/// The hub, not only the Agent tool, refuses a typed answer in the
/// background: its value would have nowhere to go.
#[tokio::test(flavor = "multi_thread")]
async fn the_hub_refuses_a_schema_in_the_background() {
    let heard = Arc::default();
    let r = rig(&["{}"], &heard);
    let input = SpawnInput::new("count the files")
        .with_schema(schema())
        .with_background(true);
    let spawned = r
        .hub
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await;
    assert!(
        matches!(spawned, Err(AgentError::Refused(_))),
        "{spawned:?}"
    );
    assert!(r.hub.running().is_empty());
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
        // Behind a `$ref` to a place outside `$defs`.
        (
            json!({"$ref": "#/components/Node", "components": {"Node": {"type": "float"}}}),
            "float at /components/Node",
        ),
    ] {
        let input = asked(schema).as_object().cloned().unwrap();
        let err = agent_tool(&r).execute(input, &ctx).await.unwrap_err();
        assert!(err.to_string().contains(named), "{err}");
    }
    assert!(heard.lock().unwrap().is_empty(), "no subagent ran");
}

/// The hub refuses such a schema whoever spawns: the Agent tool's refusal
/// is the hub's.
#[tokio::test(flavor = "multi_thread")]
async fn the_hub_refuses_a_schema_type_json_schema_does_not_have() {
    let heard = Arc::default();
    let r = rig(&["{\"n\": 1}"], &heard);
    let schema = json!({"type": "object", "properties": {"n": {"type": "int"}}});
    let input = SpawnInput::new("count the files").with_schema(schema);
    let spawned = r
        .hub
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await;
    let Err(AgentError::Refused(why)) = spawned else {
        panic!("{spawned:?}");
    };
    assert!(why.contains("`type` int at /properties/n"), "{why}");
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
