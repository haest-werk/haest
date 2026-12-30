//! WebSearch against a mock Exa on 127.0.0.1, through haest's real HTTP
//! client: what it sends, what the model reads, what it costs, and that the
//! key never shows.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::tool::{Tool, ToolError, ToolOutput, ToolServices};
use haest_http::{
    __private::REDACTED,
    testing::{Respond, Server},
};
use serde_json::{Value, json};

use super::WebSearchTool;
use crate::testkit::{input, shut_ctx};

const KEY: &str = "exa-test-key-0123456789";

/// One result of Exa's answer, numbered.
fn hit(n: usize) -> Value {
    json!({
        "title": format!("Page {n}"),
        "url": format!("https://site.test/{n}"),
        "publishedDate": "2026-11-20T00:00:00.000Z",
        "author": null,
        "highlights": [format!("passage {n}")],
    })
}

/// Exa's answer with `n` results.
fn answer(n: usize) -> String {
    json!({
        "requestId": "r1",
        "results": (1..=n).map(hit).collect::<Vec<_>>(),
        "costDollars": {"total": 0.007, "search": {"neural": 0.007}},
        "searchTime": 812.5,
    })
    .to_string()
}

/// WebSearch on [`KEY`] against `server`.
fn tool(server: &Server) -> WebSearchTool {
    WebSearchTool::new(KEY).with_base_url(server.url("/"))
}

async fn search(tool: &WebSearchTool, query: &str) -> Result<ToolOutput, ToolError> {
    tool.execute(input(json!({"query": query})), &shut_ctx())
        .await
}

#[tokio::test]
async fn a_search_posts_the_query_with_the_key_in_a_header_and_maps_every_result() {
    let server = Server::start([Respond::With(200, answer(2))]);
    let out = search(&tool(&server), "rust release notes").await.unwrap();

    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].line, "POST /search HTTP/1.1");
    assert_eq!(seen[0].header("x-api-key"), Some(KEY));
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body["query"], "rust release notes");
    assert_eq!(body["numResults"], 5, "haest's cap a search");
    assert_eq!(body["contents"]["highlights"], true);

    assert!(!out.is_error);
    for n in 1..=2 {
        for shown in [
            format!("Page {n}"),
            format!("https://site.test/{n}"),
            format!("passage {n}"),
        ] {
            assert!(out.content.contains(&shown), "{shown} in {}", out.content);
        }
    }
    assert!(
        out.content.contains("2026-11-20"),
        "the date: {}",
        out.content
    );
    assert_eq!(out.cost_usd, Some(0.007), "Exa's cost goes on the ledger");
    assert!(!out.content.contains(KEY));
}

#[tokio::test]
async fn domain_filters_go_to_exa() {
    let server = Server::start([Respond::With(200, answer(1))]);
    let tool = tool(&server);
    tool.execute(
        input(json!({
            "query": "q",
            "allowed_domains": ["docs.test", "example.test"],
            "blocked_domains": ["spam.test"],
        })),
        &shut_ctx(),
    )
    .await
    .unwrap();
    let body: Value = serde_json::from_slice(&server.seen()[0].body).unwrap();
    assert_eq!(body["includeDomains"], json!(["docs.test", "example.test"]));
    assert_eq!(body["excludeDomains"], json!(["spam.test"]));
    let err = tool
        .execute(
            input(json!({"query": "q", "allowed_domains": [1]})),
            &shut_ctx(),
        )
        .await
        .unwrap_err();
    assert!(err.message().contains("allowed_domains"), "{err:?}");
}

#[tokio::test]
async fn the_cap_holds_however_many_results_exa_sends() {
    for (tool, cap) in [
        (WebSearchTool::new(KEY), 5),
        (WebSearchTool::new(KEY).with_max_results(2), 2),
    ] {
        let server = Server::start([Respond::With(200, answer(8))]);
        let out = search(&tool.with_base_url(server.url("/")), "q")
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&server.seen()[0].body).unwrap();
        assert_eq!(body["numResults"], cap);
        let shown: Vec<usize> = (1..=8)
            .filter(|n| out.content.contains(&format!("https://site.test/{n}")))
            .collect();
        assert_eq!(shown, (1..=cap).collect::<Vec<_>>(), "{}", out.content);
    }
}

/// Exa takes 1 to 100 results: a cap outside that is sent as its nearest end.
#[tokio::test]
async fn a_cap_outside_what_exa_takes_is_sent_as_its_nearest_end() {
    for (asked, sent) in [(0, 1), (500, 100)] {
        let server = Server::start([Respond::With(200, answer(1))]);
        let tool = WebSearchTool::new(KEY)
            .with_max_results(asked)
            .with_base_url(server.url("/"));
        search(&tool, "q").await.unwrap();
        let body: Value = serde_json::from_slice(&server.seen()[0].body).unwrap();
        assert_eq!(body["numResults"], sent, "asked {asked}");
    }
}

#[tokio::test]
async fn an_http_error_is_a_tool_error_with_exas_words_and_never_the_key() {
    // A server that echoes the key it was sent: the tool still never shows it.
    let refusal = json!({
        "requestId": "r2",
        "error": format!("Invalid API key {KEY}"),
        "tag": "INVALID_API_KEY",
    });
    for respond in [
        Respond::With(401, refusal.to_string()),
        Respond::With(
            429,
            json!({"requestId": "r3", "error": "Too many requests", "tag": "RATE_LIMIT_EXCEEDED"})
                .to_string(),
        ),
        Respond::WithHeaders(502, vec![], format!("bad gateway for {KEY}")),
    ] {
        let server = Server::start([respond]);
        let err = search(&tool(&server), "q").await.unwrap_err();
        let ToolError::Failed(text) = &err else {
            panic!("an HTTP error is a failed call: {err:?}");
        };
        assert!(!text.contains(KEY), "the key in {text}");
        assert!(
            ["401", "429", "502"].iter().any(|s| text.contains(s)),
            "the status in {text}"
        );
    }
}

/// A body that is not Exa's envelope is cut to its first 300 characters: the
/// key comes out before the cut, so no piece of it is left at the edge.
#[tokio::test]
async fn a_key_across_the_cut_of_a_body_that_is_not_exas_never_shows() {
    let page = format!("{}{KEY} and more of the gateway's page", "a".repeat(290));
    let server = Server::start([Respond::WithHeaders(502, vec![], page)]);
    let err = search(&tool(&server), "q").await.unwrap_err();
    let ToolError::Failed(text) = &err else {
        panic!("an HTTP error is a failed call: {err:?}");
    };
    assert!(!text.contains(&KEY[..10]), "a piece of the key in {text}");
    assert!(
        text.contains(&format!("aaaa{REDACTED}")),
        "the key's place in {text}"
    );
}

#[tokio::test]
async fn no_answer_is_a_tool_error_without_the_key() {
    let server = Server::start([Respond::Close]);
    let err = search(&tool(&server), "q").await.unwrap_err();
    assert!(matches!(err, ToolError::Failed(_)), "{err:?}");
    assert!(!err.message().contains(KEY), "{}", err.message());
}

/// What a call told the diagnostic log.
#[derive(Default)]
struct Lines(Mutex<Vec<String>>);

#[async_trait]
impl ToolServices for Lines {
    fn debug(&self, message: &str) {
        self.0.lock().unwrap().push(message.into());
    }
}

/// Exa asks for its notices to reach the model and its warnings the log.
#[tokio::test]
async fn a_notice_reaches_the_model_and_a_warning_only_the_log() {
    let mut reply: Value = serde_json::from_str(&answer(1)).unwrap();
    reply["notices"] =
        json!([{"code": "RESTRICTIONS_RELAXED", "path": "/query", "message": "NOTICE-TEXT"}]);
    reply["warnings"] = json!([{"code": "IGNORED_FIELD", "path": "/x", "message": "WARNING-TEXT"}]);
    let server = Server::start([Respond::With(200, reply.to_string())]);
    let lines = Arc::new(Lines::default());
    let ctx = shut_ctx().with_services(lines.clone());
    let out = tool(&server)
        .execute(input(json!({"query": "q"})), &ctx)
        .await
        .unwrap();
    assert!(out.content.contains("NOTICE-TEXT"), "{}", out.content);
    assert!(!out.content.contains("WARNING-TEXT"), "{}", out.content);
    let logged = lines.0.lock().unwrap().clone();
    assert!(
        logged.iter().any(|l| l.contains("WARNING-TEXT")),
        "{logged:?}"
    );
}

/// A notice, a warning or a result that says the key again: neither the
/// model nor the log reads it.
#[tokio::test]
async fn the_key_in_an_answer_reaches_neither_the_model_nor_the_log() {
    let mut reply: Value = serde_json::from_str(&answer(1)).unwrap();
    reply["results"][0]["highlights"] = json!([format!("a page that quotes {KEY}")]);
    reply["notices"] = json!([{"message": format!("NOTICE-TEXT for {KEY}")}]);
    reply["warnings"] = json!([{"message": format!("WARNING-TEXT for {KEY}")}]);
    let server = Server::start([Respond::With(200, reply.to_string())]);
    let lines = Arc::new(Lines::default());
    let ctx = shut_ctx().with_services(lines.clone());
    let out = tool(&server)
        .execute(input(json!({"query": "q"})), &ctx)
        .await
        .unwrap();
    assert!(out.content.contains("NOTICE-TEXT"), "{}", out.content);
    assert!(!out.content.contains(KEY), "{}", out.content);
    let logged = lines.0.lock().unwrap().clone();
    assert!(
        logged.iter().any(|l| l.contains("WARNING-TEXT")),
        "{logged:?}"
    );
    assert!(!logged.iter().any(|l| l.contains(KEY)), "{logged:?}");
}

#[tokio::test]
async fn an_empty_query_is_refused_before_anything_is_sent() {
    let server = Server::start([Respond::With(200, answer(1))]);
    let err = search(&tool(&server), "  ").await.unwrap_err();
    assert!(matches!(err, ToolError::Input(_)), "{err:?}");
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn an_interrupt_ends_a_search_that_hangs() {
    let server = Server::start([Respond::Never]);
    let ctx = shut_ctx();
    ctx.cancel().cancel();
    let err = tool(&server)
        .execute(input(json!({"query": "q"})), &ctx)
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Input(_)), "{err:?}");
}

/// A search gives up at its timeout: the one it was given, else
/// WEB_SEARCH_TIMEOUT.
#[tokio::test]
async fn a_search_that_never_answers_times_out_at_its_timeout() {
    let shown = format!("{:?}", WebSearchTool::new(KEY));
    assert!(shown.contains("timeout: 30s"), "{shown}");
    let server = Server::start([Respond::Never]);
    let short = std::time::Duration::from_millis(50);
    let started = std::time::Instant::now();
    let err = search(&tool(&server).with_timeout(short), "q")
        .await
        .unwrap_err();
    assert!(started.elapsed() >= short);
    match err {
        // The limit it names tells a timeout from an interrupt.
        ToolError::Input(why) => assert!(why.contains("50ms"), "{why}"),
        other => panic!("not a timeout: {other:?}"),
    }
}

#[test]
fn the_key_never_shows_in_debug_output() {
    let shown = format!(
        "{:?}",
        WebSearchTool::new(KEY).with_base_url("https://user:pw@gw.test/exa")
    );
    assert!(!shown.contains(KEY), "{shown}");
    assert!(!shown.contains("pw"), "{shown}");
}
