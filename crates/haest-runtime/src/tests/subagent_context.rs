//! T157: a subagent started with `omit_context` has a system prompt without
//! the instruction files `context` names (a real AGENTS.md over the host's
//! file system) and everything else; one started without it reads them as
//! main does; with `subagent_omit_context` off the Agent tool has no such
//! parameter.

use std::sync::{Arc, Mutex};

use futures::stream;
use haest_core::{
    Message, Provider, ProviderEvent, ProviderRequest, ProviderStream, ResolvedModel,
    caps::SubagentCaps,
    fs::MemFs,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, ContextSources, Settings};
use serde_json::{Value, json};

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// What the file says, and the only place it is said.
const RULE: &str = "Answer in haiku.";

/// One model call: whose (`main`, or the subagent `a` or `b`), its system
/// prompt, and the Agent tool's `omit_context` parameter it was offered.
#[derive(Debug, Clone)]
struct Call {
    who: &'static str,
    system: String,
    offered: Option<Value>,
}

/// Main starts `a` and `b` in one answer, `b` with `omit_context` true,
/// then answers "ok"; each subagent answers "done".
#[derive(Clone, Default)]
struct Model(Arc<Mutex<Vec<Call>>>);

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let who = if !req.system.contains("# You are a subagent") {
            "main"
        } else if req.system.contains("agent \"a\"") {
            "a"
        } else {
            "b"
        };
        let offered = (req.tools.iter())
            .find(|t| t.name == "Agent")
            .and_then(|t| t.parameters.pointer("/properties/omit_context"))
            .cloned();
        let turns = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = if who != "main" {
            text_answer("done")
        } else if turns == 0 {
            let a = json!({"description": "a", "name": "a", "prompt": "look"});
            let b =
                json!({"description": "b", "name": "b", "prompt": "look", "omit_context": true});
            tool_answer(&[("c1", "Agent", a), ("c2", "Agent", b)])
        } else {
            text_answer("ok")
        };
        let call = Call {
            who,
            system: req.system,
            offered,
        };
        self.0.lock().unwrap().push(call);
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// Main and its subagents on `scripted`, `/w/AGENTS.md` read as an
/// instruction file, `subagents` the subagent caps.
fn settings(subagents: SubagentCaps) -> Settings {
    Settings {
        model_spec: "scripted:main".into(),
        context: ContextSources {
            agents: true,
            ..ContextSources::NONE
        },
        agents: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        subagents,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// A turn over `settings`, every model call recorded.
async fn run(settings: Settings) -> Vec<Call> {
    let model = Model::default();
    let resolve = {
        let model = model.clone();
        move |spec: &str| {
            let id = spec.strip_prefix("scripted:").unwrap_or(spec).to_string();
            Ok(ResolvedModel::new(model.clone(), id))
        }
    };
    let files = MemFs::from_files([("/w/AGENTS.md", RULE)]);
    let world = World::files(Arc::new(files));
    let inputs = RuntimeInputs::new(settings, world)
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    let mut rt: Runtime<Recorded> =
        build(inputs, Recorded::default(), Deny, BuildOptions::default())
            .await
            .unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    rt.shut_down().await;
    model.0.lock().unwrap().clone()
}

/// The first call of `who`.
fn of<'a>(calls: &'a [Call], who: &str) -> &'a Call {
    calls.iter().find(|c| c.who == who).unwrap()
}

/// By default (the setting is on in every profile) the Agent tool offers
/// the parameter; the subagent that sets it has no AGENTS.md and the one
/// that does not has it, as main does, and the rest of the prompt is the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_that_omits_the_context_has_no_instruction_file_and_the_rest_of_its_prompt() {
    let calls = run(settings(SubagentCaps::default())).await;
    let (main, a, b) = (of(&calls, "main"), of(&calls, "a"), of(&calls, "b"));
    assert!(main.system.contains(RULE), "main reads the file");
    assert!(a.system.contains(RULE), "a subagent that does not omit it");
    assert!(!b.system.contains(RULE), "{}", b.system);
    assert_eq!(main.offered.as_ref().unwrap()["type"], "boolean");
    // Only the instruction section differs: without it, a's prompt is b's.
    let kept = a.system.replace("agent \"a\"", "agent \"b\"");
    let kept = kept.replace("for: a\n", "for: b\n");
    let start = kept
        .find("# Instructions")
        .expect("the instructions are in a's prompt");
    let end = start + kept[start..].find("\n\n# ").expect("a heading follows") + 2;
    assert_eq!(format!("{}{}", &kept[..start], &kept[end..]), b.system);
}

/// With `context` naming no files there is nothing to leave out: the
/// parameter is not offered, though the setting is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_no_instruction_files_named_the_tool_has_no_parameter() {
    let none = Settings {
        context: ContextSources::NONE,
        ..settings(SubagentCaps::default())
    };
    assert!(none.subagents.omit_context, "the setting stays on");
    let calls = run(none).await;
    assert_eq!(of(&calls, "main").offered, None);
}

/// With `subagent_omit_context` off the Agent tool has no such parameter,
/// and every subagent reads the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_setting_off_the_tool_has_no_parameter_and_the_file_stays() {
    let caps = SubagentCaps {
        omit_context: false,
        ..SubagentCaps::default()
    };
    let calls = run(settings(caps)).await;
    assert_eq!(of(&calls, "main").offered, None);
    // The call's `omit_context` is read as if it were not sent.
    assert!(of(&calls, "a").system.contains(RULE));
    assert!(of(&calls, "b").system.contains(RULE));
}
