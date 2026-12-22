//! Model aliases (T70): `-m haiku`, `/model opus`, `subagent_model` and an
//! Agent call's `model` resolve through the registry's aliases to the spec
//! of a provider the conversation can use, and the session keeps the spec.

use std::sync::{Arc, Mutex};

use futures::stream;
use haest_core::{
    Message, ModelError, Provider, ProviderEvent, ProviderRef, ProviderRequest, ProviderStream,
    fs::{Fs, MemFs},
    testing::{text_answer, tool_answer},
};
use haest_providers::{Catalog, ModelAliases, ModelSelector, ProviderRegistry};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    BuildError, BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// Every call's model id and whether a subagent made it; main's first
/// answer starts a subagent on `asked`, then it answers "ok".
#[derive(Clone)]
pub(super) struct Model {
    calls: Arc<Mutex<Vec<(String, bool)>>>,
    agent_model_text: Arc<Mutex<Option<String>>>,
    asked: &'static str,
}

impl Model {
    pub(super) fn new(asked: &'static str) -> Self {
        Self {
            calls: Arc::default(),
            agent_model_text: Arc::default(),
            asked,
        }
    }
}

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let subagent = req.system.contains("# You are a subagent");
        if !subagent {
            let text = (req.tools.iter())
                .find(|t| t.name == "Agent")
                .and_then(|t| t.parameters.pointer("/properties/model/description"))
                .and_then(Value::as_str)
                .map(str::to_string);
            *self.agent_model_text.lock().unwrap() = text;
        }
        let answered = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = if subagent || answered > 0 {
            text_answer("ok")
        } else {
            let call = json!({"description": "scout", "name": "scout", "prompt": "look", "model": self.asked});
            tool_answer(&[("c1", "Agent", call)])
        };
        self.calls.lock().unwrap().push((req.model, subagent));
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// The spec of Claude's newest `tier` on `provider`, as the catalog has it
/// today: what an alias of that tier runs on.
fn newest(provider: &str, tier: &str) -> String {
    (Catalog::builtin().models())
        .filter(|m| m.spec.split_once(':').is_some_and(|(p, _)| p == provider))
        .filter(|m| m.family.as_deref() == Some("anthropic") && m.tier.as_deref() == Some(tier))
        .max_by(|a, b| a.generation.partial_cmp(&b.generation).unwrap())
        .map(|m| m.spec.clone())
        .unwrap()
}

/// [`newest`]'s model id, as the provider is asked for it.
fn newest_id(provider: &str, tier: &str) -> String {
    let spec = newest(provider, tier);
    spec.split_once(':').unwrap().1.to_string()
}

/// Claude's tiers and Grok as aliases of a family and tier, as a user who
/// adopted haest's proposal has them: haest has none of its own.
pub(super) fn claude_aliases() -> ModelAliases {
    let aliases = ModelAliases::new();
    for tier in ["haiku", "sonnet", "opus", "fable"] {
        let claude = ModelSelector::new("anthropic").with_tier(tier);
        aliases.set_selector_alias(tier, claude).unwrap();
    }
    aliases
        .set_selector_alias("grok", ModelSelector::new("x-ai"))
        .unwrap();
    aliases
}

pub(super) fn settings(model: &str, subagent_model: Option<&str>) -> Settings {
    Settings {
        model_spec: model.into(),
        subagent_model_spec: subagent_model.map(Into::into),
        agents: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// A registry with no keys, where only `providers` serve: each is `model`;
/// `/alias` saves in the user's config.toml.
pub(super) async fn built(
    settings: Settings,
    model: &Model,
    providers: &[&str],
    aliases: ModelAliases,
) -> Result<Runtime<Recorded>, BuildError> {
    built_on(Arc::new(MemFs::new()), settings, model, providers, aliases).await
}

async fn built_on(
    fs: Arc<MemFs>,
    settings: Settings,
    model: &Model,
    providers: &[&str],
    aliases: ModelAliases,
) -> Result<Runtime<Recorded>, BuildError> {
    let registry = serving(ProviderRegistry::new(|_: &str| None), model, providers);
    built_from(fs, settings, registry, aliases, BuildOptions::default()).await
}

/// `registry`, where `providers` serve too: each is `model`.
pub(super) fn serving(
    registry: ProviderRegistry,
    model: &Model,
    providers: &[&str],
) -> ProviderRegistry {
    (providers.iter()).fold(registry, |r, name| r.with_provider(*name, model.clone()))
}

/// A conversation over `registry` with `aliases`, opened as `opts` says;
/// `/alias` saves in the user's config.toml.
pub(super) async fn built_from(
    fs: Arc<MemFs>,
    settings: Settings,
    registry: ProviderRegistry,
    aliases: ModelAliases,
    opts: BuildOptions,
) -> Result<Runtime<Recorded>, BuildError> {
    let world = World::files(fs);
    let file = settings.config_dir.join("config.toml");
    let inputs = RuntimeInputs::new(settings, world)
        .with_models(registry.with_aliases(aliases.clone()))
        .with_model_aliases(aliases)
        .with_alias_file(file);
    build(inputs, Recorded::default(), Deny, opts).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_is_the_spec_of_a_provider_the_conversation_can_use_everywhere() {
    let model = Model::new("haiku");
    let mut rt = built(
        settings("sonnet", None),
        &model,
        &["openrouter"],
        claude_aliases(),
    )
    .await
    .unwrap();
    // -m sonnet: only OpenRouter serves here.
    assert_eq!(rt.agent().model_spec(), newest("openrouter", "sonnet"));
    assert_eq!(rt.hooks().model_spec(), rt.agent().model_spec());
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let calls = model.calls.lock().unwrap().clone();
    assert!(
        calls.contains(&(newest_id("openrouter", "sonnet"), false)),
        "{calls:?}"
    );
    // The Agent call's "haiku", on the provider main is on.
    assert!(
        calls.contains(&(newest_id("openrouter", "haiku"), true)),
        "{calls:?}"
    );
    // /model opus: the spec it stands for is what main runs on and records.
    let set = rt.set_model_spec("opus").unwrap();
    assert_eq!(set, newest("openrouter", "opus"));
    assert_eq!(rt.agent().model_spec(), set);
    assert!(matches!(
        rt.set_model_spec("hiaku"),
        Err(ModelError::UnknownModel { .. })
    ));
    assert_eq!(
        rt.agent().model_spec(),
        set,
        "a refused name changes nothing"
    );
    rt.shut_down().await;
}

/// With Anthropic's API and OpenRouter both here, main on OpenRouter: a
/// name goes to OpenRouter's spec of it, at `/model` and in an Agent call,
/// though haest's own order puts the direct API first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_goes_to_the_provider_main_is_on_first() {
    let model = Model::new("haiku");
    let on_openrouter = "openrouter:anthropic/claude-sonnet-5.5";
    let mut rt = built(
        settings(on_openrouter, None),
        &model,
        &["anthropic", "openrouter"],
        claude_aliases(),
    )
    .await
    .unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let calls = model.calls.lock().unwrap().clone();
    assert!(
        calls.contains(&(newest_id("openrouter", "haiku"), true)),
        "{calls:?}"
    );
    assert_eq!(
        rt.set_model_spec("haiku").unwrap(),
        newest("openrouter", "haiku")
    );
    // From the direct API, the direct API's.
    rt.set_model_spec("anthropic:claude-opus-5-5").unwrap();
    assert_eq!(
        rt.set_model_spec("haiku").unwrap(),
        newest("anthropic", "haiku")
    );
    rt.shut_down().await;
}

/// The Agent tool's `model` names the aliases a subagent can run on: with
/// Anthropic's API here, Claude's, and a subagent on one runs on
/// Anthropic's. (An alias of a provider never tried is named too, told
/// without asking for its key: `inventory_keys`.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_agent_tool_names_the_aliases_a_subagent_can_run_on() {
    let model = Model::new("haiku");
    let mut rt = built(
        settings("anthropic:claude-opus-5-5", None),
        &model,
        &["anthropic"],
        claude_aliases(),
    )
    .await
    .unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let text = model.agent_model_text.lock().unwrap().clone().unwrap();
    for alias in ["haiku", "sonnet", "opus", "fable"] {
        assert!(text.contains(alias), "{text}");
    }
    let calls = model.calls.lock().unwrap().clone();
    assert!(
        calls.contains(&(newest_id("anthropic", "haiku"), true)),
        "{calls:?}"
    );
    rt.shut_down().await;
}

/// A host's own resolver that knows no names (one provider for every spec):
/// the Agent tool offers no alias, as none would run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_resolver_without_names_offers_no_alias() {
    let model = Model::new("scripted:helper");
    let s = settings("scripted:main", None);
    let inputs = RuntimeInputs::new(s, World::files(Arc::new(MemFs::new())))
        .with_models(ProviderRef::new(model.clone()));
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let text = model.agent_model_text.lock().unwrap().clone().unwrap();
    assert!(!text.contains("alias"), "{text}");
    rt.shut_down().await;
}

/// A name no provider here can serve: an Agent call's comes back to the
/// model as a refusal naming what was tried; the conversation goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_calls_name_no_provider_serves_is_refused_to_the_model() {
    let model = Model::new("grok");
    let mut rt = built(
        settings("anthropic:claude-opus-5-5", None),
        &model,
        &["anthropic"],
        claude_aliases(),
    )
    .await
    .unwrap();
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let calls = model.calls.lock().unwrap().clone();
    assert!(
        calls.iter().all(|(_, sub)| !sub),
        "no subagent ran: {calls:?}"
    );
    rt.shut_down().await;
}

/// `subagent_model = "haiku"` and a user alias for main: both specs at the
/// build; the settings hold the specs, so nothing later sees a name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subagent_model_and_a_user_alias_resolve_at_the_build() {
    let aliases = claude_aliases();
    aliases
        .set_alias("main", ["anthropic:claude-fable-5-2"])
        .unwrap();
    let model = Model::new("haiku");
    let rt = built(
        settings("main", Some("haiku")),
        &model,
        &["anthropic", "openrouter"],
        aliases,
    )
    .await
    .unwrap();
    assert_eq!(rt.agent().model_spec(), "anthropic:claude-fable-5-2");
    let s = rt.hooks().settings();
    assert_eq!(s.model_spec, "anthropic:claude-fable-5-2");
    assert_eq!(s.subagent_model_spec, Some(newest("anthropic", "haiku")));
    rt.shut_down().await;
}

/// A name that is no alias fails the build as an unknown model, `haiku`
/// too while the user has not adopted it (haest has no aliases of its
/// own). What the refusal says is haest-providers' registry test's.
#[tokio::test]
async fn a_start_on_a_name_nothing_serves_fails_the_build() {
    let model = Model::new("haiku");
    for (name, aliases) in [("hiaku", claude_aliases()), ("haiku", ModelAliases::new())] {
        let failed = built(settings(name, None), &model, &["anthropic"], aliases).await;
        let Err(BuildError::Model(ModelError::UnknownModel { .. })) = failed else {
            panic!("{name}: {:?}", failed.err());
        };
    }
    let failed = built(
        settings("grok", None),
        &model,
        &["anthropic"],
        claude_aliases(),
    )
    .await;
    assert!(matches!(
        failed,
        Err(BuildError::Model(ModelError::NoProvider { .. }))
    ));
}

/// `/alias fast <spec>`: every agent resolves it at once, and the user's
/// config.toml has it, beside what it had; `/unalias fast` takes it away
/// from both.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slash_alias_sets_it_live_and_in_the_users_config() {
    let fs = Arc::new(MemFs::new());
    let model = Model::new("haiku");
    let s = settings("anthropic:claude-opus-5-5", None);
    let mut rt = built_on(fs.clone(), s, &model, &["anthropic"], ModelAliases::new())
        .await
        .unwrap();
    let config = rt.hooks().settings().config_dir.join("config.toml");
    haest_core::fs::ensure_dir(&*fs, config.parent().unwrap())
        .await
        .unwrap();
    fs.write(&config, b"# mine\nmodel = \"opus\"\n")
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    rt.slash("/alias fast anthropic:claude-haiku-5-5", &cancel)
        .await;
    assert_eq!(
        rt.set_model_spec("fast").unwrap(),
        "anthropic:claude-haiku-5-5"
    );
    let text = fs.read_to_string(&config).await.unwrap();
    assert!(text.starts_with("# mine\nmodel = \"opus\"\n"), "{text}");
    assert!(
        text.contains("fast = \"anthropic:claude-haiku-5-5\""),
        "{text}"
    );
    // A bad one is refused and changes nothing.
    rt.slash("/alias fast haiku", &cancel).await;
    assert_eq!(
        rt.model_aliases().alias("fast").unwrap().specs(),
        ["anthropic:claude-haiku-5-5"]
    );
    rt.slash("/unalias fast", &cancel).await;
    assert!(matches!(
        rt.set_model_spec("fast"),
        Err(ModelError::UnknownModel { .. })
    ));
    let text = fs.read_to_string(&config).await.unwrap();
    assert!(!text.contains("fast"), "{text}");
    rt.shut_down().await;
}

/// A host that names no file for them: `/alias` sets the alias for the
/// conversation and writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_an_alias_file_slash_alias_saves_nothing() {
    let fs = Arc::new(MemFs::new());
    let key = |name: &str| (name == "ANTHROPIC_API_KEY").then(|| "k".to_string());
    let s = settings("anthropic:claude-opus-5-5", None);
    let config = s.config_dir.join("config.toml");
    let inputs = RuntimeInputs::new(s, World::files(fs.clone())).with_keys(key);
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    rt.slash(
        "/alias fast anthropic:claude-haiku-5-5",
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(
        rt.set_model_spec("fast").unwrap(),
        "anthropic:claude-haiku-5-5"
    );
    assert!(fs.read_to_string(&config).await.is_err(), "nothing written");
    rt.shut_down().await;
}
