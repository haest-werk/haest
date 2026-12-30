//! `web_search = "exa"` with an Exa key runs WebSearch on haest's side and
//! sends no server tool; without one it keeps OpenRouter's server tool; with
//! one the host could not read it has no search at all (RS-INT-11). Only the
//! HTTP client is a fake: the provider and the tool are the real ones.

use std::{path::Path, sync::Arc, time::Duration};

use haest_core::{
    KeySource, KeySourceRef, LoopEvent,
    fs::{Fs, MemFs},
    provider::WebSearchEngine,
};
use haest_providers::testing::{FakeHttp, FakeReply, chat_sse, typed_sse};
use haest_settings::{CompatMode, Settings, TimeoutSettings};
use serde_json::{Value, json};

use super::hardcoded;
use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
    web_search::{Search, web_search},
};

const EXA_KEY: &str = "exa-runtime-key-0123456789";

/// One Chat Completions chunk with `delta`, ending the choice with `reason`.
fn chunk(delta: Value, reason: Option<&str>) -> Value {
    json!({
        "id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
        "choices": [{"index": 0, "delta": delta, "finish_reason": reason}],
    })
}

/// OpenRouter's answer "done".
fn answered() -> FakeReply {
    FakeReply::sse(chat_sse(&[chunk(json!({"content": "done"}), Some("stop"))]))
}

/// OpenRouter's answer that calls WebSearch.
fn searches() -> FakeReply {
    let call = json!({"tool_calls": [{"index": 0, "id": "call_1", "type": "function",
        "function": {"name": "WebSearch", "arguments": "{\"query\":\"rust 1.95\"}"}}]});
    FakeReply::sse(chat_sse(&[chunk(call, Some("tool_calls"))]))
}

/// Exa's answer: one page, and a warning for the diagnostic log.
fn exa_answer() -> FakeReply {
    FakeReply::json(&json!({
        "requestId": "r1",
        "results": [{"title": "Rust 1.95", "url": "https://blog.rust-lang.test/1.95", "highlights": ["released today"]}],
        "costDollars": {"total": 0.007},
        "warnings": [{"code": "IGNORED_FIELD", "path": "/x", "message": "LOGGED-WARNING"}],
    }))
}

/// `web_search = "exa"` on the default (OpenRouter) model.
fn exa_on() -> Settings {
    Settings {
        web_search: Some(WebSearchEngine::Exa),
        ..hardcoded()
    }
}

/// A conversation on `settings` over `fs` whose only HTTP is `http`.
async fn conversation(
    settings: Settings,
    keys: impl Into<KeySourceRef>,
    fs: &Arc<MemFs>,
    http: &FakeHttp,
) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_keys(keys)
        .with_http(http.clone());
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

/// The OpenRouter and Anthropic keys and, when `exa` is, the Exa key.
fn keys(exa: bool) -> KeySourceRef {
    KeySourceRef::new(move |name: &str| match name {
        "OPENROUTER_API_KEY" | "ANTHROPIC_API_KEY" => Some("k".to_string()),
        "EXA_API_KEY" if exa => Some(EXA_KEY.to_string()),
        _ => None,
    })
}

/// Each entry of a model request's `tools`: a tool's name (Chat
/// Completions' `function.name`, the Messages API's `name`), else its type.
fn tools_sent(body: &Value) -> Vec<String> {
    (body["tools"].as_array().into_iter().flatten())
        .map(|t| {
            let name = t["function"]["name"].as_str().or(t["name"].as_str());
            name.or(t["type"].as_str()).unwrap_or("").to_string()
        })
        .collect()
}

/// What one turn on `settings` with `keys` sends as its first model
/// request's tools, and what the human was warned of.
async fn first_tools(
    settings: Settings,
    keys: impl Into<KeySourceRef>,
) -> (Vec<String>, Vec<String>) {
    let http = FakeHttp::new([answered()]);
    let mut rt = conversation(settings, keys, &Arc::new(MemFs::new()), &http).await;
    let outcome = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    (
        tools_sent(&http.requests()[0].json_body()),
        rt.ui().warnings(),
    )
}

#[tokio::test]
async fn exa_with_a_key_runs_web_search_on_haests_side_and_sends_no_server_tool() {
    let (tools, warnings) = first_tools(exa_on(), keys(true)).await;
    assert!(tools.contains(&"WebSearch".to_string()), "{tools:?}");
    assert!(
        !tools.contains(&"openrouter:web_search".to_string()),
        "{tools:?}"
    );
    assert_eq!(warnings, Vec::<String>::new());
}

#[tokio::test]
async fn compat_leaves_the_providers_server_side_search_out() {
    let mut settings = exa_on();
    settings.compat = CompatMode::ClaudeCode;
    settings.web_search = Some(WebSearchEngine::Native);
    let (tools, warnings) = first_tools(settings, keys(false)).await;
    assert!(
        !tools.contains(&"openrouter:web_search".to_string()),
        "{tools:?}"
    );
    assert!(!tools.contains(&"WebSearch".to_string()), "{tools:?}");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("server-side web search")),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn exa_without_a_key_keeps_openrouters_server_tool_as_before() {
    let http = FakeHttp::new([answered()]);
    let mut rt = conversation(exa_on(), keys(false), &Arc::new(MemFs::new()), &http).await;
    let outcome = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let body = http.requests()[0].json_body();
    let tools = tools_sent(&body);
    assert!(!tools.contains(&"WebSearch".to_string()), "{tools:?}");
    let server = body["tools"].as_array().unwrap().last().unwrap();
    assert_eq!(
        *server,
        json!({"type": "openrouter:web_search",
            "parameters": {"engine": "exa", "max_results": 5, "max_total_results": 15}})
    );
}

/// Every engine but `exa` (`auto` included, and any engine added later)
/// stays OpenRouter's server tool under its own name, an Exa key or not:
/// none of them bills the Exa account.
#[tokio::test]
async fn every_other_engine_with_an_exa_key_still_sends_the_server_tool() {
    let mut wrong = Vec::new();
    let others = (WebSearchEngine::ALL.iter()).filter(|e| **e != WebSearchEngine::Exa);
    for engine in others {
        let settings = Settings {
            web_search: Some(*engine),
            ..hardcoded()
        };
        let http = FakeHttp::new([answered()]);
        let mut rt = conversation(settings, keys(true), &Arc::new(MemFs::new()), &http).await;
        let outcome = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
        assert_eq!(outcome.error, None, "{engine:?}: {outcome:?}");
        let body = http.requests()[0].json_body();
        let tools = tools_sent(&body);
        let server = (body["tools"].as_array().into_iter().flatten())
            .find(|t| t["type"] == "openrouter:web_search");
        let engine_sent = server.map(|t| t["parameters"]["engine"].clone());
        if tools.contains(&"WebSearch".to_string()) || engine_sent != Some(json!(engine.as_str())) {
            wrong.push(format!(
                "{engine:?}: tools {tools:?}, server engine {engine_sent:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `timeouts.web_search` reaches the WebSearch an Exa key builds.
#[test]
fn web_search_is_held_to_its_timeout_setting() {
    let settings = Settings {
        timeouts: TimeoutSettings {
            web_search: Duration::from_secs(20),
            ..TimeoutSettings::default()
        },
        ..exa_on()
    };
    let search = web_search(&settings, &*keys(true)).unwrap();
    let shown = format!("{search:?}");
    assert!(matches!(search, Search::Exa(_)), "{shown}");
    assert!(shown.contains("timeout: 20s"), "{shown}");
}

/// The Exa key's source is set but failed (its command exited 3).
struct ExaUnreadable;

impl KeySource for ExaUnreadable {
    fn key(&self, name: &str) -> Option<String> {
        (name == "OPENROUTER_API_KEY").then(|| "k".to_string())
    }

    fn why_none(&self, name: &str) -> Option<String> {
        (name == "EXA_API_KEY").then(|| "EXA_API_KEY_COMMAND: exit 3".to_string())
    }
}

/// RS-INT-11: OpenRouter's Exa (billed elsewhere) never stands in for the
/// key the host set and could not read; the human is told why.
#[tokio::test]
async fn an_exa_key_the_host_could_not_read_leaves_no_search_and_says_why() {
    let (tools, warnings) = first_tools(exa_on(), KeySourceRef::new(ExaUnreadable)).await;
    assert!(!tools.contains(&"WebSearch".to_string()), "{tools:?}");
    assert!(
        !tools.contains(&"openrouter:web_search".to_string()),
        "{tools:?}"
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("EXA_API_KEY_COMMAND: exit 3"),
        "{warnings:?}"
    );
}

/// A whole turn: the model calls WebSearch, the search goes to Exa with the
/// key in its header, the model reads the result, and the key is nowhere
/// in the session file, the diagnostic log or anything the human was told.
#[tokio::test]
async fn a_turn_searches_through_exa_and_the_key_stays_out_of_the_transcript_and_the_log() {
    let http = FakeHttp::new([searches(), exa_answer(), answered()]);
    let fs = Arc::new(MemFs::new());
    // `debug` on: the diagnostic log reaches the human as info lines.
    let logged = Settings {
        debug: true,
        ..exa_on()
    };
    let mut rt = conversation(logged, keys(true), &fs, &http).await;
    let outcome = rt
        .human_turn("what is new in rust?", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(outcome.error, None, "{outcome:?}");

    let sent = http.requests();
    assert_eq!(sent.len(), 3, "a model call, the search, a model call");
    assert_eq!(sent[1].url, "https://api.exa.ai/search");
    assert_eq!(sent[1].header("x-api-key"), Some(EXA_KEY));
    assert_eq!(sent[1].json_body()["query"], "rust 1.95");
    let next = sent[2].json_body().to_string();
    assert!(next.contains("https://blog.rust-lang.test/1.95"), "{next}");
    assert!(!next.contains(EXA_KEY));

    rt.hooks().flush().await;
    let session = Path::new("/data/sessions").join(format!("{}.jsonl", rt.session_id()));
    let transcript = String::from_utf8(fs.read(&session).await.unwrap()).unwrap();
    assert!(
        transcript.contains("blog.rust-lang.test"),
        "the result is recorded"
    );
    assert!(!transcript.contains(EXA_KEY), "the key in the session file");
    let told = [rt.ui().warnings(), rt.ui().infos()].concat();
    assert!(
        told.iter().any(|t| t.contains("LOGGED-WARNING")),
        "the log was read: {told:?}"
    );
    assert!(told.iter().all(|t| !t.contains(EXA_KEY)), "{told:?}");
}

/// Anthropic's stream of a WebSearch call, then of the answer "done".
fn anthropic_turn() -> [FakeReply; 2] {
    let start =
        |block: Value| json!({"type": "content_block_start", "index": 0, "content_block": block});
    let delta = |d: Value| json!({"type": "content_block_delta", "index": 0, "delta": d});
    let reply = |block: Value, d: Value, stop: &str| {
        FakeReply::sse(typed_sse(&[
            json!({"type": "message_start", "message": {"model": "claude", "usage": {"input_tokens": 10}}}),
            start(block),
            delta(d),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 1}}),
            json!({"type": "message_stop"}),
        ]))
    };
    let call = json!({"type": "tool_use", "id": "toolu_1", "name": "WebSearch", "input": {}});
    let query = json!({"type": "input_json_delta", "partial_json": "{\"query\":\"rust 1.95\"}"});
    let text = json!({"type": "text_delta", "text": "done"});
    [
        reply(call, query, "tool_use"),
        reply(json!({"type": "text", "text": ""}), text, "end_turn"),
    ]
}

/// WebSearch on a model OpenRouter does not serve: the server tool never
/// reaches one, WebSearch does.
#[tokio::test]
async fn exa_with_a_key_searches_on_an_anthropic_model_too() {
    let [call, answer] = anthropic_turn();
    let http = FakeHttp::new([call, exa_answer(), answer]);
    let settings = Settings {
        model_spec: "anthropic:claude-haiku-5-5".into(),
        ..exa_on()
    };
    let mut rt = conversation(settings, keys(true), &Arc::new(MemFs::new()), &http).await;
    let outcome = rt
        .human_turn("what is new in rust?", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let sent = http.requests();
    assert_eq!(sent.len(), 3, "a model call, the search, a model call");
    assert!(sent[0].url.contains("anthropic"), "{}", sent[0].url);
    let tools = tools_sent(&sent[0].json_body());
    assert!(tools.contains(&"WebSearch".to_string()), "{tools:?}");
    assert_eq!(sent[1].url, "https://api.exa.ai/search");
    let next = sent[2].json_body().to_string();
    assert!(next.contains("https://blog.rust-lang.test/1.95"), "{next}");
}
