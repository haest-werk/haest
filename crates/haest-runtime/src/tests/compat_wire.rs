//! The `claude-code` compat request on the wire, with no network: a real
//! runtime over a fake HTTP client. This is the offline counterpart of the
//! local Claude Code parity gate. It catches haest regressions; a Claude Code
//! release still needs the live capture to show that the target moved.

use haest_core::{KeySourceRef, LoopEvent, fs::MemFs, provider::WebSearchEngine};
use haest_providers::{
    http::Request,
    testing::{FakeHttp, FakeReply, typed_sse},
};
use haest_settings::{BuiltinTools, CompatMode, Settings};
use serde_json::{Value, json};

use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

const BETAS: &str = "claude-code-20250219,oauth-2025-04-20,interleaved-thinking-2025-05-14,context-management-2025-06-27,per-turn-control-2026-07-01,mid-conversation-tool-changes-2026-07-01,thinking-token-count-2026-05-13,advanced-tool-use-2025-11-20,effort-2025-11-24,dangerous-tool-use-2026-09-03,thinking-display-updates-2026-08-18,afk-mode-2026-01-31,extended-cache-ttl-2025-04-11";

const HEADERS: &[(&str, &str)] = &[
    ("accept", "application/json"),
    ("anthropic-beta", BETAS),
    ("anthropic-dangerous-direct-browser-access", "true"),
    ("anthropic-version", "2023-06-01"),
    ("authorization", "Bearer k"),
    ("content-type", "application/json"),
    ("user-agent", "claude-cli/2.1.354 (external, cli)"),
    ("x-app", "cli"),
    ("x-stainless-arch", "arm64"),
    ("x-stainless-lang", "js"),
    ("x-stainless-os", "MacOS"),
    ("x-stainless-package-version", "0.128.0"),
    ("x-stainless-retry-count", "0"),
    ("x-stainless-runtime", "node"),
    ("x-stainless-runtime-version", "v26.12.1"),
    ("x-stainless-timeout", "600"),
];

const DIRECT_TOOLS: [&str; 10] = [
    "Agent",
    "Bash",
    "Edit",
    "Glob",
    "Grep",
    "Read",
    "ScheduleWakeup",
    "Skill",
    "ToolSearch",
    "Write",
];

const EXACT_SCHEMA_TOOLS: [&str; 6] = ["Edit", "Glob", "Read", "ScheduleWakeup", "Skill", "Write"];

/// Properties a compat schema adds to Claude's: haest's own background switch
/// on Agent, which Claude has no equivalent of.
const EXTRA_PROPERTIES: &[(&str, &str)] = &[("Agent", "run_in_background")];

fn settings() -> Settings {
    Settings {
        model_spec: "anthropic:claude-sonnet-5-5".into(),
        compat: CompatMode::ClaudeCode,
        approvals: false,
        tools: BuiltinTools {
            read: true,
            write: true,
            edit: true,
            bash: true,
            grep: true,
            glob: true,
            web_fetch: true,
            skill: true,
            ..BuiltinTools::NONE
        },
        agents: true,
        monitor: true,
        loops: true,
        web_search: Some(WebSearchEngine::Exa),
        deferred_tools: haest_core::deferred_tools::DeferMode::Grow,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

fn keys() -> KeySourceRef {
    KeySourceRef::new(|name: &str| {
        matches!(name, "CLAUDE_CODE_OAUTH_TOKEN" | "EXA_API_KEY").then(|| "k".to_owned())
    })
}

fn answered() -> FakeReply {
    FakeReply::sse(typed_sse(&[
        json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
            "usage": {"input_tokens": 10}}}),
        json!({"type": "content_block_start", "index": 0,
            "content_block": {"type": "text", "text": "ok"}}),
        json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "ok"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
            "usage": {"output_tokens": 1}}),
        json!({"type": "message_stop"}),
    ]))
}

fn cache_controls(value: &Value, found: &mut Vec<Value>) {
    match value {
        Value::Object(map) => {
            if let Some(control) = map.get("cache_control") {
                found.push(control.clone());
            }
            for child in map.values() {
                cache_controls(child, found);
            }
        }
        Value::Array(items) => {
            for child in items {
                cache_controls(child, found);
            }
        }
        _ => {}
    }
}

fn tool_schema<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    &tools.iter().find(|tool| tool["name"] == name).unwrap()["input_schema"]
}

fn assert_headers(req: &Request) {
    for (name, value) in HEADERS {
        assert_eq!(req.header(name), Some(*value), "{name}");
    }
    assert!(req.header("x-api-key").is_none());
    assert!(req.header("x-claude-code-session-id").is_some());
}

fn assert_envelope(body: &Value) {
    assert_eq!(body["model"], "claude-sonnet-5-5");
    assert_eq!(body["stream"], true);
    assert_eq!(body["max_tokens"], 128_000);
    assert!(body.get("metadata").is_none());
    assert!(body.get("safeguards").is_none());
    assert_eq!(
        body["context_management"],
        json!({"edits": [{"type": "clear_thinking_20251015", "keep": "all"}]})
    );
    assert_eq!(
        body["thinking"],
        json!({"type": "adaptive", "display": "updates"})
    );
    assert_eq!(body["output_config"], json!({"effort": "medium"}));

    let system = body["system"].as_array().unwrap();
    assert_eq!(system.len(), 2);
    assert_eq!(system[0]["text"], crate::compat::CLAUDE_CODE_IDENTITY);
    assert_eq!(
        system[0]["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
    assert!(
        system[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("You are an agent working with the user")
    );
    assert_eq!(
        system[1]["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
}

fn assert_messages(body: &Value) {
    let messages = body["messages"].as_array().unwrap();
    let roles: Vec<&str> = messages
        .iter()
        .map(|message| message["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "system"]);
    assert_eq!(messages[0]["content"][0]["text"], "hi");
    let environment = &messages[1];
    assert_eq!(
        environment["content"][0]["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
    assert_eq!(environment["output_config"], json!({"effort": "medium"}));
    let text = environment["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("# Environment\n- Working directory:"));
    assert!(text.contains("CronCreate"), "{text}");
    assert!(text.contains("WebFetch"), "{text}");
}

fn assert_tool_definitions(tools: &[Value]) {
    let snapshot = crate::compat::snapshot();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let spec = snapshot
            .tools
            .iter()
            .find(|spec| spec.name == name)
            .unwrap();
        assert_eq!(
            tool["description"].as_str(),
            Some(spec.description.as_str()),
            "{name} description is Claude's"
        );
        if EXACT_SCHEMA_TOOLS.contains(&name) {
            assert_eq!(
                &tool["input_schema"], &spec.input_schema,
                "{name} schema is Claude's"
            );
        }
        let properties = tool["input_schema"]["properties"].as_object().unwrap();
        let claude_properties = spec.input_schema["properties"].as_object().unwrap();
        for (property_name, property) in properties {
            match claude_properties.get(property_name) {
                Some(claude_property) => assert_eq!(
                    property.get("description"),
                    claude_property.get("description"),
                    "{name}.{property_name} description is Claude's"
                ),
                None => assert!(
                    EXTRA_PROPERTIES.contains(&(name, property_name.as_str())),
                    "{name}.{property_name} is not Claude's"
                ),
            }
        }
    }
}

fn assert_tool_schema_exceptions(tools: &[Value]) {
    for (tool, property, present) in [
        ("Agent", "effort", false),
        ("Agent", "run_in_background", true),
        ("Bash", "dangerouslyDisableSandbox", false),
        ("Bash", "command", true),
        ("Grep", "-n", false),
        ("Grep", "offset", true),
    ] {
        let found = tool_schema(tools, tool)["properties"]
            .get(property)
            .is_some();
        assert_eq!(found, present, "{tool}.{property}");
    }
    assert_eq!(
        tool_schema(tools, "ToolSearch")["required"],
        json!(["query", "max_results"])
    );
}

fn assert_tools(body: &Value) {
    let tools = body["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, DIRECT_TOOLS);
    assert_tool_definitions(tools);
    assert_tool_schema_exceptions(tools);
}

fn assert_cache_controls(body: &Value) {
    let mut controls = Vec::new();
    cache_controls(body, &mut controls);
    assert_eq!(
        controls,
        vec![json!({"type": "ephemeral", "ttl": "1h"}); 3],
        "only the two system blocks and the environment message are cached"
    );
}

#[tokio::test]
async fn the_first_compat_request_matches_the_offline_wire_contract() {
    let http = FakeHttp::new([answered()]);
    let inputs = RuntimeInputs::new(settings(), World::files(MemFs::new()))
        .with_keys(keys())
        .with_http(http.clone());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let outcome = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");

    let requests = http.requests();
    assert_eq!(requests.len(), 1, "one answer needs one request");
    let req = &requests[0];
    assert_eq!(req.url, "https://api.anthropic.com/v1/messages?beta=true");
    assert_headers(req);

    let body = req.json_body();
    assert_envelope(&body);
    assert_messages(&body);
    assert_tools(&body);
    assert_cache_controls(&body);
}
