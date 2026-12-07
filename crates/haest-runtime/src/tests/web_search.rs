//! `web_search = "exa"` with an Exa key runs WebSearch on haest's side and
//! sends no server tool; without one it keeps OpenRouter's server tool; with
//! one the host could not read it has no search at all (RS-INT-11). Only the
//! HTTP client is a fake: the provider and the tool are the real ones.

use std::{path::Path, sync::Arc};

use haest_core::{
    KeySource, KeySourceRef, LoopEvent,
    fs::{Fs, MemFs},
    provider::WebSearchEngine,
};
use haest_providers::testing::{FakeHttp, FakeReply, chat_sse};
use haest_settings::Settings;
use serde_json::{Value, json};

use super::hardcoded;
use crate::{BuildOptions, Runtime, RuntimeInputs, World, build, testkit::Deny, testkit::Recorded};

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

/// The OpenRouter key and, when `exa` is, the Exa key.
fn keys(exa: bool) -> KeySourceRef {
    KeySourceRef::new(move |name: &str| match name {
        "OPENROUTER_API_KEY" => Some("k".to_string()),
        "EXA_API_KEY" if exa => Some(EXA_KEY.to_string()),
        _ => None,
    })
}

/// Each entry of a model request's `tools`: a function's name, else its type.
fn tools_sent(body: &Value) -> Vec<String> {
    (body["tools"].as_array().into_iter().flatten())
        .map(|t| match t["type"].as_str() {
            Some("function") => t["function"]["name"].as_str().unwrap_or("").to_string(),
            other => other.unwrap_or("").to_string(),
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

/// Another engine never runs on haest's side, an Exa key or not.
#[tokio::test]
async fn another_engine_with_an_exa_key_still_sends_the_server_tool() {
    let native = Settings {
        web_search: Some(WebSearchEngine::Native),
        ..hardcoded()
    };
    let (tools, _) = first_tools(native, keys(true)).await;
    assert!(!tools.contains(&"WebSearch".to_string()), "{tools:?}");
    assert!(
        tools.contains(&"openrouter:web_search".to_string()),
        "{tools:?}"
    );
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
