//! T157: the Agent tool's `omit_context`. A subagent started with it true
//! has a system prompt without the instruction files; a host's kind may
//! omit them by default and an explicit false on the call wins; with the
//! setting off the parameter does not exist. A resumed or restored member
//! keeps its choice (`ends/reopen/omitted.rs`, `durable/omitted.rs`).

use std::sync::Arc;

use haest_core::ToolRef;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    fake::OMITTED,
    options::Recording,
    support::{Host, Rig, explore_or_general, now, say, spawns},
};
use crate::{
    agents::{
        AgentDirectory, AgentRef, AgentToolOptions, SpawnInput, SubagentCaps, SubagentTypes,
        agent_tools,
    },
    testkit::{input, shut_ctx},
};

/// The Agent tool over a directory that records its spawns, built with
/// `opts`.
fn tool(dir: &Arc<Recording>, opts: AgentToolOptions) -> ToolRef {
    agent_tools(dir.clone(), AgentRef::main(), opts)
        .into_iter()
        .find(|t| t.name() == "Agent")
        .unwrap()
}

/// What the Agent call `fields` (beyond a brief) asked of the directory.
async fn asked(opts: AgentToolOptions, fields: Value) -> SpawnInput {
    let dir = Arc::new(Recording::default());
    let mut call = json!({"description": "look", "prompt": "find x"});
    call.as_object_mut()
        .unwrap()
        .extend(fields.as_object().cloned().unwrap_or_default());
    tool(&dir, opts)
        .execute(input(call), &shut_ctx())
        .await
        .unwrap();
    dir.spawns().remove(0)
}

fn offered() -> AgentToolOptions {
    AgentToolOptions::default().with_omit_context(true)
}

/// With the option off the schema is the one every Agent tool has had, and
/// a call that sends the field anyway is read as if it did not.
#[tokio::test]
async fn with_the_setting_off_there_is_no_omit_context_parameter_and_a_call_that_sends_one_is_ignored()
 {
    let dir = Arc::new(Recording::default());
    let off = tool(&dir, AgentToolOptions::default());
    assert!(off.parameters()["properties"].get("omit_context").is_none());
    assert!(!off.prompt_guide().unwrap().contains("omit_context"));
    let guided = tool(&dir, AgentToolOptions::default().with_guidance(true));
    assert!(!guided.description().contains("omit_context"));
    let spawn = asked(AgentToolOptions::default(), json!({"omit_context": true})).await;
    assert_eq!(spawn.omit_context, None);
}

/// Offered, it is a boolean the model reads the rule for (read-only, never
/// when the subagent edits), a call says it or says nothing, and the guide
/// line teaches it.
#[tokio::test]
async fn offered_the_parameter_is_a_boolean_that_warns_and_a_call_sets_it_or_leaves_it() {
    let dir = Arc::new(Recording::default());
    let on = tool(&dir, offered());
    let p = &on.parameters()["properties"]["omit_context"];
    assert_eq!(p["type"], "boolean");
    let said = p["description"].as_str().unwrap();
    assert!(said.contains("read-only"), "{said}");
    assert!(
        said.contains("edits files, builds, runs tests or commits"),
        "{said}"
    );
    assert!(on.prompt_guide().unwrap().contains("omit_context"));
    // The description does not repeat it: the parameter and the guide line do.
    let guided = |opts: AgentToolOptions| tool(&dir, opts.with_guidance(true)).description();
    assert_eq!(guided(offered()), guided(AgentToolOptions::default()));
    // It stays optional, as Claude Code's schema has it.
    let required = on.parameters()["required"].clone();
    assert_eq!(required, json!(["description", "prompt"]));

    assert_eq!(asked(offered(), json!({})).await.omit_context, None);
    let null = json!({"omit_context": null});
    assert_eq!(asked(offered(), null).await.omit_context, None);
    let yes = json!({"omit_context": true});
    assert_eq!(asked(offered(), yes).await.omit_context, Some(true));
    let no = json!({"omit_context": false});
    assert_eq!(asked(offered(), no).await.omit_context, Some(false));
    let bad = input(json!({"description": "x", "prompt": "y", "omit_context": "maybe"}));
    assert!(on.execute(bad, &shut_ctx()).await.is_err());
}

/// The hub offers it from `SubagentCaps::omit_context`, and the Agent tool a
/// program calls takes it too.
#[test]
fn the_hubs_agent_tool_offers_it_by_the_caps() {
    let offers = |omit_context: bool| {
        let caps = SubagentCaps {
            omit_context,
            ..SubagentCaps::default()
        };
        let r = Rig::new(now(|_, _| say("-")), now(|_, _| say("-")), caps);
        let agent = r.hub.tools_for(&AgentRef::main())[0].clone();
        let in_program = agent.program_parameters()["properties"]["omit_context"].is_object();
        let in_call = agent.parameters()["properties"]["omit_context"].is_object();
        assert_eq!(in_program, in_call);
        in_call
    };
    assert!(offers(true));
    assert!(!offers(false));
}

/// The system prompt the one subagent of the Agent call `call` ran with.
async fn system_of(host: Host, caps: SubagentCaps, call: Value) -> String {
    let mut r = Rig::with_host(spawns(call, "ok"), now(|_, _| say("done")), caps, host);
    r.turn("go").await;
    let systems = r.parent.provider.sub_systems.lock().unwrap().clone();
    assert_eq!(systems.len(), 1, "{systems:?}");
    systems[0].clone()
}

fn brief(extra: Value) -> Value {
    let mut call = json!({"description": "look", "prompt": "find x"});
    call.as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap());
    call
}

/// A call that sets it has a subagent whose prompt leaves the instruction
/// files out; any other call's has them (the prompt keeps everything else).
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_started_with_omit_context_has_no_instruction_files_and_a_default_one_has_them()
{
    let caps = SubagentCaps::default();
    let call = |extra| brief(extra);
    let omitted = system_of(Host::default(), caps, call(json!({"omit_context": true}))).await;
    assert!(omitted.contains(OMITTED), "{omitted}");
    // Everything else stays: the tools, the model and the subagent's note.
    assert!(omitted.contains("- Tools: Glob"), "{omitted}");
    assert!(omitted.contains("# You are a subagent"), "{omitted}");

    for extra in [json!({}), json!({"omit_context": false})] {
        let kept = system_of(Host::default(), caps, call(extra)).await;
        assert!(!kept.contains(OMITTED), "{kept}");
    }
}

/// A host's kind may omit them by default (Claude Code's Explore does): its
/// subagents do unless the call says false, and another kind's do not unless
/// the call says true.
#[tokio::test(flavor = "multi_thread")]
async fn a_kind_that_omits_the_files_does_and_an_explicit_false_overrides_it() {
    let host = || Host {
        kinds: Some(explore_omitting()),
        ..Host::default()
    };
    let caps = SubagentCaps::default();
    let kind = |kind: &str, extra: Value| {
        let mut v = brief(extra);
        v["subagent_type"] = json!(kind);
        v
    };
    let cases = [
        ("explore", json!({}), true),
        ("explore", json!({"omit_context": false}), false),
        ("explore", json!({"omit_context": true}), true),
        ("general", json!({}), false),
        ("general", json!({"omit_context": true}), true),
    ];
    for (name, extra, omits) in cases {
        let call = kind(name, extra.clone());
        let system = system_of(host(), caps, call).await;
        assert_eq!(system.contains(OMITTED), omits, "{name} {extra}: {system}");
    }
    // The call that names no kind gets the default, explore.
    let system = system_of(host(), caps, brief(json!({}))).await;
    assert!(system.contains(OMITTED), "{system}");
}

/// A kind a host marked omits the files whether or not the setting offers
/// the parameter: the host chose it, the model never sees the field.
#[tokio::test(flavor = "multi_thread")]
async fn a_marked_kind_omits_the_files_with_the_parameter_not_offered() {
    let host = Host {
        kinds: Some(explore_omitting()),
        ..Host::default()
    };
    let caps = SubagentCaps {
        omit_context: false,
        ..SubagentCaps::default()
    };
    let system = system_of(host, caps, brief(json!({}))).await;
    assert!(system.contains(OMITTED), "{system}");
}

/// A host's Rust call (no Agent tool) names it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_spawns_one_itself_sets_it_with_the_input() {
    let r = Rig::new(
        now(|_, _| say("-")),
        now(|_, _| say("done")),
        SubagentCaps::default(),
    );
    let a = SpawnInput::new("a").with_description("a");
    spawn_one(&r, a.with_omit_context(true)).await;
    spawn_one(&r, SpawnInput::new("b").with_description("b")).await;
    let systems = r.parent.provider.sub_systems.lock().unwrap().clone();
    let omitted: Vec<bool> = systems.iter().map(|s| s.contains(OMITTED)).collect();
    assert_eq!(omitted, [true, false]);
}

async fn spawn_one(r: &Rig, input: SpawnInput) {
    let out = (r.hub)
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await;
    assert!(out.is_ok(), "{out:?}");
}

/// A Rust call that names no kind gets the default kind's omission, as the
/// Agent tool's call does (C2).
#[tokio::test(flavor = "multi_thread")]
async fn a_rust_call_naming_no_kind_gets_the_default_kinds_omission() {
    let host = Host {
        kinds: Some(explore_omitting()),
        ..Host::default()
    };
    let r = Rig::with_host(
        now(|_, _| say("-")),
        now(|_, _| say("done")),
        SubagentCaps::default(),
        host,
    );
    let ask = |name: &str| SpawnInput::new(name).with_description(name);
    spawn_one(&r, ask("a")).await;
    spawn_one(&r, ask("b").with_subagent_type("general")).await;
    let systems = r.parent.provider.sub_systems.lock().unwrap().clone();
    let omitted: Vec<bool> = systems.iter().map(|s| s.contains(OMITTED)).collect();
    assert_eq!(omitted, [true, false]);
}

/// `explore` (the default kind) omits the files; `general` does not.
fn explore_omitting() -> SubagentTypes {
    explore_or_general().with_kinds_omitting_context(["explore"])
}

#[test]
fn the_default_is_to_keep_the_files_and_only_a_marked_kind_omits_them() {
    let kinds = explore_or_general();
    assert!(!kinds.omits_context("explore") && !kinds.omits_context("general"));
    let marked = kinds.with_kinds_omitting_context(["explore", "nobody"]);
    assert!(marked.omits_context("explore"));
    assert!(!marked.omits_context("general"));
}
