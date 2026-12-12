//! A side question over the wire: in every dialect its body is the body of
//! the conversation's next turn, byte for byte, but for its last message,
//! and its cache breakpoints sit in the same places. So it reads the prompt
//! cache the turns wrote: an Anthropic model's explicit one (direct and on
//! OpenRouter), and the automatic prefix cache of OpenAI and of any other
//! server.

use std::collections::HashMap;

use haest_core::{
    Agent, AgentDeps, AgentOptions, JsonMap, LiveTools, LoopEvent, SharedDeps, ShutWorkspace, Tool,
    ToolContext, ToolError, ToolOutput, Tools,
    provider::{Effort, WebSearchEngine, WebSearchOptions},
};
use haest_http::async_trait;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    CatalogFacts, CustomProviders, ProviderRegistry, RetryPolicy,
    testing::{FakeHttp, ok_reply as ok},
    tool_changes_tests::Unnudged,
};

/// A tool that only has a name.
struct Named(&'static str);

#[async_trait]
impl Tool for Named {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> String {
        format!("The {} tool.", self.0)
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.named"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("ok"))
    }
}

/// An agent on `spec` whose tools are `live`, sending through `http`, every
/// key set, the catalog's facts (no nudge), web search on, `effort` and a routing key.
pub(crate) fn agent_at(http: &FakeHttp, spec: &str, live: &LiveTools, effort: Effort) -> Agent {
    let keys: HashMap<String, String> = [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "PAPERINSTRUMENTS_API_KEY",
    ]
    .into_iter()
    .map(|k| (k.to_string(), "k".to_string()))
    .collect();
    let models = ProviderRegistry::new(keys)
        .with_http(http.clone())
        .with_retry(RetryPolicy::none());
    let shared = SharedDeps::new(models, "/", ShutWorkspace)
        .with_facts(Unnudged(CatalogFacts::new(CustomProviders::new())))
        .with_web_search(WebSearchOptions::new(WebSearchEngine::Native));
    let opts = AgentOptions::new(spec)
        .with_effort(effort)
        .with_routing_key("conversation-1");
    Agent::new(AgentDeps::new(shared, live.clone(), "sys"), opts)
}

/// [`agent_at`] at `high`.
fn agent(http: &FakeHttp, spec: &str, live: &LiveTools) -> Agent {
    agent_at(http, spec, live, Effort::High)
}

pub(crate) async fn turn(agent: &mut Agent, input: &str) {
    let end = agent.run(input, &mut Vec::<LoopEvent>::new()).await;
    assert_eq!(end.error, None);
}

/// A turn, a side question, the next turn, with `between` run before the
/// side question: the side question's body and the next turn's, and their
/// beta headers.
async fn side_and_next(
    spec: &str,
    between: impl FnOnce(&LiveTools),
) -> [(Value, Option<String>); 2] {
    let http = FakeHttp::new([ok(spec), ok(spec), ok(spec)]);
    let live = LiveTools::from(Tools::new().with(Named("Clock")).with(Named("Lookup")));
    let mut agent = agent(&http, spec, &live);
    turn(&mut agent, "Remember the word PELICAN. Reply only: ok").await;
    between(&live);
    let (question, cancel) = (
        "Which word did I ask you to remember?",
        CancellationToken::new(),
    );
    let answered = agent.view().side_question(question, &[], &cancel).await;
    let answered = answered.unwrap_or_else(|e| panic!("{spec}: {e:?}"));
    assert_eq!(answered.response, "ok", "{spec}");
    turn(&mut agent, "Now forget it.").await;
    let sent = http.requests();
    let body = |i: usize| -> (Value, Option<String>) {
        let beta = sent[i].header("anthropic-beta").map(str::to_string);
        (sent[i].json_body(), beta)
    };
    [body(1), body(2)]
}

/// Where a body's messages are: `input` in OpenAI's Responses API.
fn messages_key(body: &Value) -> &'static str {
    if body.get("input").is_some() {
        "input"
    } else {
        "messages"
    }
}

/// `body` without its messages: the model, system prompt, tools, tool
/// choice, thinking and keys, whatever the dialect names them.
fn without_messages(body: &Value) -> Map<String, Value> {
    let mut map = body.as_object().unwrap().clone();
    map.remove(messages_key(body));
    map
}

/// The JSON pointer of every cache breakpoint in `v`, in serialized order.
fn breakpoints(v: &Value, at: &str) -> Vec<String> {
    match v {
        Value::Object(map) => (map.iter())
            .flat_map(|(k, v)| match k.as_str() {
                "cache_control" => vec![format!("{at}/{k}")],
                _ => breakpoints(v, &format!("{at}/{k}")),
            })
            .collect(),
        Value::Array(items) => (items.iter().enumerate())
            .flat_map(|(i, v)| breakpoints(v, &format!("{at}/{i}")))
            .collect(),
        _ => Vec::new(),
    }
}

#[tokio::test]
async fn the_side_body_is_the_next_turns_but_for_its_last_message_in_every_dialect() {
    let specs = [
        "anthropic:claude-haiku-5-5",
        "openrouter:anthropic/claude-sonnet-5.5",
        "openrouter:google/gemini-4-carbon",
        "openai:gpt-6.2-sol",
        "paperinstruments:ultramarine-1-flash",
    ];
    for spec in specs {
        let [(side, side_beta), (next, next_beta)] = side_and_next(spec, |_| {}).await;
        assert_eq!(without_messages(&side), without_messages(&next), "{spec}");
        assert!(side.get("tools").is_some(), "{spec}: the turn's tools");
        let key = messages_key(&side);
        let (s, n) = (side[key].as_array().unwrap(), next[key].as_array().unwrap());
        assert_eq!(s.len(), n.len(), "{spec}");
        let history = n.len() - 1;
        assert_eq!(
            s[..history],
            n[..history],
            "{spec}: the history, byte for byte"
        );
        assert_eq!(
            breakpoints(&side, ""),
            breakpoints(&next, ""),
            "{spec}: the breakpoints in the same places"
        );
        assert_eq!(side_beta, next_beta, "{spec}");
    }
}

/// The tools changed since the last turn: Anthropic's own API gets the
/// tools as first sent (a thinking block it signed is bound to them) and
/// the change after the question, as the next turn gets it after its input.
#[tokio::test]
async fn a_tool_change_since_the_last_turn_goes_as_the_next_turn_sends_it() {
    let spec = "anthropic:claude-haiku-5-5";
    let [(side, side_beta), (next, next_beta)] = side_and_next(spec, |live| {
        live.set_tool(Named("Search"));
    })
    .await;
    assert_eq!(side["tools"], next["tools"]);
    let names: Vec<&str> = (side["tools"].as_array().unwrap().iter())
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Clock", "Lookup"], "the tools as first sent");
    let roles = |body: &Value| -> Vec<String> {
        (body["messages"].as_array().unwrap().iter())
            .map(|m| m["role"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(roles(&side), ["user", "assistant", "user", "system"]);
    assert_eq!(roles(&side), roles(&next));
    assert_eq!(side["messages"][3], next["messages"][3], "the same change");
    assert_eq!(side_beta, next_beta);
    assert!(side_beta.is_some());
}
