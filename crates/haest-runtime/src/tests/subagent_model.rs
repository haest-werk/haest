//! The `subagent_model` setting: a subagent whose Agent call names no model
//! runs on it, main keeps its own, a named model still wins, and a setting
//! that cannot run fails the build.

use std::sync::{Arc, Mutex};

use futures::stream;
use haest_core::{
    Message, ModelError, Provider, ProviderEvent, ProviderRequest, ProviderStream, ResolvedModel,
    fs::MemFs,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};

use crate::{
    BuildError, BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// One model call: the provider's model id, whether a subagent made it, and
/// the `model` parameter's description of the Agent tool it was offered.
#[derive(Debug, Clone)]
struct Call {
    model: String,
    subagent: bool,
    agent_model_text: Option<String>,
}

/// Main starts `scout` (no model) and `named` (a model of its own) in one
/// answer, then answers "ok"; each subagent answers "done".
#[derive(Clone, Default)]
struct Model(Arc<Mutex<Vec<Call>>>);

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let subagent = req.system.contains("# You are a subagent");
        let agent_model_text = (req.tools.iter())
            .find(|t| t.name == "Agent")
            .and_then(|t| t.parameters.pointer("/properties/model/description"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = if subagent {
            text_answer("done")
        } else if calls == 0 {
            let scout = json!({"description": "scout", "name": "scout", "prompt": "look"});
            let named = json!({"description": "named", "name": "named", "prompt": "look", "model": "scripted:named"});
            tool_answer(&[("c1", "Agent", scout), ("c2", "Agent", named)])
        } else {
            text_answer("ok")
        };
        let call = Call {
            model: req.model,
            subagent,
            agent_model_text,
        };
        self.0.lock().unwrap().push(call);
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// Main on `scripted:main`, subagents on, nothing else.
fn settings(subagent_model: Option<&str>) -> Settings {
    Settings {
        model_spec: "scripted:main".into(),
        subagent_model_spec: subagent_model.map(Into::into),
        agents: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// Builds over `settings`; every `scripted:<id>` spec resolves to `model`
/// as `<id>`, any other spec is an unknown provider.
async fn built(settings: Settings, model: &Model) -> Result<Runtime<Recorded>, BuildError> {
    let model = model.clone();
    let resolve = move |spec: &str| match spec.strip_prefix("scripted:") {
        Some(id) => Ok(ResolvedModel::new(model.clone(), id)),
        None => Err(ModelError::UnknownProvider {
            provider: spec.split(':').next().unwrap_or(spec).to_string(),
            known: vec!["scripted".into()],
        }),
    };
    let world = World::files(Arc::new(MemFs::new()));
    let inputs = RuntimeInputs::new(settings, world)
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    build(inputs, Recorded::default(), Deny, BuildOptions::default()).await
}

/// Each model call's model id, main's and the subagents' apart.
fn models_of(model: &Model) -> (Vec<String>, Vec<String>) {
    let calls = model.0.lock().unwrap().clone();
    let of = |sub: bool| {
        (calls.iter().filter(|c| c.subagent == sub))
            .map(|c| c.model.clone())
            .collect::<Vec<_>>()
    };
    (of(false), of(true))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_that_names_no_model_runs_on_the_setting_and_main_keeps_its_own() {
    let model = Model::default();
    let mut rt = built(settings(Some("scripted:cheap")), &model)
        .await
        .unwrap();
    // The human switches main's model: the setting's subagents stay put.
    rt.set_model_spec("scripted:other").unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let (main, mut subs) = models_of(&model);
    subs.sort();
    assert!(
        main.iter().all(|m| m == "other") && !main.is_empty(),
        "{main:?}"
    );
    assert_eq!(subs, ["cheap", "named"]);
    // Main's Agent tool says which model a call that names none gets.
    let text = (model.0.lock().unwrap().iter())
        .find(|c| !c.subagent)
        .and_then(|c| c.agent_model_text.clone())
        .unwrap();
    assert!(text.contains("scripted:cheap"), "{text}");
    rt.shut_down().await;
}

/// Unset, a subagent runs on main's model of now, as before the setting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unset_a_subagent_runs_on_mains_current_model() {
    let model = Model::default();
    let mut rt = built(settings(None), &model).await.unwrap();
    rt.set_model_spec("scripted:other").unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let (_, mut subs) = models_of(&model);
    subs.sort();
    assert_eq!(subs, ["named", "other"]);
    rt.shut_down().await;
}

/// A setting haest cannot use fails the build and names its spec, with the
/// model's own error as the cause; with agents off it is never read.
#[tokio::test]
async fn a_subagent_model_that_cannot_be_used_fails_the_build_only_with_agents_on() {
    let model = Model::default();
    let failed = built(settings(Some("nope:x")), &model).await;
    match failed {
        Err(BuildError::SubagentModel { spec, source }) => {
            assert_eq!(spec, "nope:x");
            assert!(
                matches!(source, ModelError::UnknownProvider { .. }),
                "{source:?}"
            );
        }
        Err(e) => panic!("another error: {e:?}"),
        Ok(_) => panic!("built on a subagent model it cannot use"),
    }
    let agents_off = Settings {
        agents: false,
        ..settings(Some("nope:x"))
    };
    let rt = built(agents_off, &model).await;
    rt.unwrap().shut_down().await;
}
