//! With no new setting on, the model reads every tool as haest 0.8.0 sent
//! it: `golden/tools-0.8.0.json` holds the name, description and schema of
//! each tool of a conversation with every built-in, Code and subagents on,
//! as 0.8.0's build wrote them. A change that moves a byte of them is a
//! change of what every model reads, and belongs behind a setting, unless
//! Jonas rules it on by default and the CHANGELOG's Breaking changes names
//! it (T146: SendMessage says an ended subagent is resumed). The order of
//! an object's keys is not compared: it follows the build.
//!
//! `HAEST_BLESS=1 cargo test -p haest-runtime descriptions` rewrites it.

use std::sync::Arc;

use haest_core::fs::MemFs;
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};

use super::openrouter_key;
use crate::{BuildOptions, RuntimeInputs, World, build, testkit::Recorded};

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/tests/golden/tools-0.8.0.json"
);

/// `value` with every object's keys in order, so its text is the same
/// whether or not this build's serde_json keeps the order keys were put in
/// (`preserve_order`: on in the workspace's build, off in this crate's
/// own). The golden file was written with the keys in order.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut fields: Vec<(String, Value)> =
                map.into_iter().map(|(k, v)| (k, sorted(v))).collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(fields.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// Every tool of a conversation with every built-in, Code and subagents on,
/// and `tool_guidance` as given: name, description and schema, keys sorted.
async fn specs(tool_guidance: bool) -> Value {
    let settings = Settings {
        code: true,
        agents: true,
        tools: BuiltinTools::ALL,
        tool_guidance,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(openrouter_key());
    let rt = build(
        inputs,
        Recorded::default(),
        crate::testkit::Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap();
    let tools = rt.agent().deps().tools().tools();
    let specs: Vec<Value> = (tools.iter())
        .map(|t| {
            json!({
                "name": t.name(),
                "description": t.description(),
                "parameters": t.parameters(),
            })
        })
        .collect();
    sorted(Value::Array(specs))
}

#[tokio::test]
async fn with_no_new_setting_on_every_tool_reads_as_in_0_8_0() {
    let now = serde_json::to_string_pretty(&specs(false).await).unwrap() + "\n";
    if std::env::var_os("HAEST_BLESS").is_some() {
        std::fs::write(GOLDEN, &now).unwrap();
    }
    let then = std::fs::read_to_string(GOLDEN).unwrap();
    assert!(
        now == then,
        "a tool reads otherwise than in 0.8.0 (HAEST_BLESS=1 rewrites {GOLDEN})"
    );
}

/// T81: `tool_guidance` changes what Agent says, and Bash (T164: it asks
/// for a `description` on every call), and nothing else: no other tool's
/// text, and no tool's schema. Bash's background-job text changes too
/// where it runs them, which this sandboxed build has none of
/// (`tools_tests::tool_guidance_reaches_bash_with_background_jobs`).
#[tokio::test]
async fn tool_guidance_changes_only_the_agent_and_bash_descriptions() {
    let (off, on) = (specs(false).await, specs(true).await);
    let (Value::Array(off), Value::Array(on)) = (off, on) else {
        panic!("a list of tools")
    };
    assert_eq!(off.len(), on.len());
    let mut changed = Vec::new();
    for (was, is) in off.iter().zip(&on) {
        assert_eq!(
            (&was["name"], &was["parameters"]),
            (&is["name"], &is["parameters"])
        );
        if was["description"] != is["description"] {
            changed.push(is["name"].as_str().unwrap().to_owned());
        }
    }
    changed.sort();
    assert_eq!(changed, ["Agent", "Bash"]);
}
