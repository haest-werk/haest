//! An inventory, and the Agent tool's list of aliases a subagent can run on
//! (listed in it), never build a provider or ask for a key: a peer asks
//! after every turn, and a key command may wait half a minute for a touch.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use haest_core::fs::MemFs;
use haest_providers::{CustomProviders, ModelAliases, ProviderRegistry};

use super::model_alias::{Model, built_from, serving, settings};
use crate::{BuildOptions, Resume, Runtime, Ui};

/// A key source that counts every ask, holding the keys it is given; one
/// can be taken away.
#[derive(Clone, Default)]
struct Keys {
    asked: Arc<Mutex<Vec<String>>>,
    held: Arc<Mutex<BTreeMap<String, String>>>,
}

impl Keys {
    fn with(names: &[&str]) -> Self {
        let keys = Self::default();
        for name in names {
            keys.held.lock().unwrap().insert((*name).into(), "k".into());
        }
        keys
    }

    fn registry(&self) -> ProviderRegistry {
        let keys = self.clone();
        ProviderRegistry::new(move |name: &str| {
            keys.asked.lock().unwrap().push(name.to_owned());
            keys.held.lock().unwrap().get(name).cloned()
        })
    }

    fn asks(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    /// No key asked since it had been asked `before` times.
    #[track_caller]
    fn none_since(&self, before: usize) {
        let asked = self.asked.lock().unwrap();
        assert_eq!(
            asked.len(),
            before,
            "{:?}",
            &asked[before.min(asked.len())..]
        );
    }
}

/// With subagents on (the Agent tool, listed in an inventory, names the
/// aliases a subagent can run on), an inventory asks for no key, before
/// and after `/alias` and `/unalias` change the aliases; the Agent tool
/// names the alias set, and a haest alias a user alias hid is named again
/// once the user's goes. A provider a `/model` found without its key is
/// passed over as `/model` passes it over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_inventory_builds_no_provider_and_asks_for_no_key() {
    let keys = Keys::with(&["OPENROUTER_API_KEY"]);
    let aliases = ModelAliases::new();
    aliases
        .set_alias("fallback", ["anthropic:m", "openrouter:v/m"])
        .unwrap();
    aliases.set_alias("haiku", ["openrouter:v/m"]).unwrap();
    let registry = serving(keys.registry(), &Model::new("haiku"), &["beta"]);
    let s = settings("beta:main", None);
    assert!(s.agents, "the Agent tool is listed");
    let fs = Arc::new(MemFs::new());
    let mut rt = built_from(fs, s, registry, aliases, BuildOptions::default())
        .await
        .unwrap();
    // Tried by a `/model`, then back: the peeks below run on beta.
    assert_eq!(rt.set_model_spec("fallback").unwrap(), "openrouter:v/m");
    rt.set_model_spec("beta:main").unwrap();

    let before = keys.asks();
    assert_eq!(spec(&rt, "fallback").as_deref(), Some("openrouter:v/m"));
    assert!(agent_names(&rt, "fallback"));
    keys.none_since(before);

    crate::alias::alias(&rt, "x openrouter:v/m").await;
    let before = keys.asks();
    assert_eq!(spec(&rt, "x").as_deref(), Some("openrouter:v/m"));
    assert!(agent_names(&rt, "x"));
    keys.none_since(before);

    crate::alias::unalias(&rt, "x").await;
    crate::alias::unalias(&rt, "haiku").await;
    let before = keys.asks();
    let offered = crate::inventory::of(&rt);
    assert!(offered.aliases.iter().all(|a| a.name != "x"));
    let haiku = offered.aliases.iter().find(|a| a.name == "haiku").unwrap();
    assert!(!haiku.user, "haest's haiku again");
    assert!(!agent_names(&rt, "x"));
    assert!(agent_names(&rt, "haiku"), "haest's haiku named again");
    keys.none_since(before);
    rt.shut_down().await;
}

/// B8: building a conversation with subagents on lists the Agent tool's
/// aliases without building a provider or asking for a key, so a key
/// command (a touch, a password manager's prompt) runs only for a provider
/// the conversation uses. An alias whose provider was never tried is
/// offered: only a try tells, and a subagent sent to it fails with the
/// reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn building_lists_the_aliases_asking_for_no_key() {
    let keys = Keys::with(&["OPENROUTER_API_KEY"]);
    let aliases = ModelAliases::new();
    aliases.set_alias("routed", ["openrouter:v/m"]).unwrap();
    let registry = serving(keys.registry(), &Model::new("haiku"), &["beta"]);
    let fs = Arc::new(MemFs::new());
    let s = settings("beta:main", None);
    let rt = built_from(fs, s, registry, aliases, BuildOptions::default())
        .await
        .unwrap();
    keys.none_since(0);
    assert!(agent_names(&rt, "routed"), "never tried: offered");
    keys.none_since(0);
    rt.shut_down().await;
}

/// An alias the Agent tool named stays named while it is unchanged, when
/// another alias changes: its provider's key gone since (a `/model` found
/// it missing) does not move the tool's text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_named_stays_named_while_it_is_unchanged() {
    let keys = Keys::with(&["OPENROUTER_API_KEY"]);
    let aliases = ModelAliases::new();
    aliases.set_alias("routed", ["openrouter:v/m"]).unwrap();
    let registry = serving(keys.registry(), &Model::new("haiku"), &["beta"]);
    let fs = Arc::new(MemFs::new());
    let s = settings("beta:main", None);
    let mut rt = built_from(fs, s, registry, aliases, BuildOptions::default())
        .await
        .unwrap();
    assert!(agent_names(&rt, "routed"));

    keys.held.lock().unwrap().clear();
    assert!(rt.set_model_spec("routed").is_err(), "the key is gone");
    crate::alias::alias(&rt, "x beta:m").await;
    assert!(agent_names(&rt, "x"));
    assert!(agent_names(&rt, "routed"), "unchanged: named as it was");
    rt.shut_down().await;
}

/// An alias found unusable is told again when the aliases change: once a
/// `/model` has found its key, the Agent tool names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_found_unusable_is_named_once_its_key_is_found() {
    let keys = Keys::with(&[]);
    let registry = serving(keys.registry(), &Model::new("haiku"), &["beta"]);
    let fs = Arc::new(MemFs::new());
    let s = settings("beta:main", None);
    let aliases = ModelAliases::new();
    let mut rt = built_from(fs, s, registry, aliases, BuildOptions::default())
        .await
        .unwrap();
    assert!(rt.set_model_spec("openrouter:v/m").is_err(), "no key");
    crate::alias::alias(&rt, "routed openrouter:v/m").await;
    assert!(!agent_names(&rt, "routed"), "its key found missing");

    keys.held
        .lock()
        .unwrap()
        .insert("OPENROUTER_API_KEY".into(), "k".into());
    rt.set_model_spec("routed").unwrap();
    crate::alias::alias(&rt, "x beta:m").await;
    assert!(agent_names(&rt, "routed"), "its key found since");
    rt.shut_down().await;
}

/// An alias set straight on the aliases after build, on a provider never
/// tried, is listed with no spec (unknown until tried) and named to the
/// Agent tool, asking no key. Set again under the same name with other
/// specs, it is told afresh: a provider nothing here serves is not named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_on_a_provider_never_tried_is_named_and_told_afresh_when_changed() {
    let keys = Keys::with(&["OPENROUTER_API_KEY"]);
    let registry = serving(keys.registry(), &Model::new("haiku"), &["beta"]);
    let fs = Arc::new(MemFs::new());
    let s = settings("beta:main", None);
    let rt = built_from(
        fs,
        s,
        registry,
        ModelAliases::new(),
        BuildOptions::default(),
    )
    .await
    .unwrap();

    let before = keys.asks();
    rt.model_aliases().set_alias("m", ["mistral:x"]).unwrap();
    assert_eq!(spec(&rt, "m"), None, "mistral never tried");
    assert!(agent_names(&rt, "m"), "unknown is named");
    keys.none_since(before);

    rt.model_aliases().set_alias("m", ["nowhere:x"]).unwrap();
    assert_eq!(spec(&rt, "m"), None);
    assert!(!agent_names(&rt, "m"), "the changed alias told afresh");
    keys.none_since(before);
    rt.shut_down().await;
}

/// Two providers.json entries, each with the key it names.
fn alpha_and_beta() -> CustomProviders {
    let entry = |key: &str| serde_json::json!({"type": "openai", "baseURL": "http://127.0.0.1:9/v1", "apiKeyEnv": key});
    let entries = serde_json::json!({"alpha": entry("ALPHA_KEY"), "beta": entry("BETA_KEY")});
    serde_json::from_value(entries).unwrap()
}

/// A resume goes on with the model the session saved, not the settings':
/// the aliases the Agent tool names are found on it. Saved on alpha with
/// the settings on beta, an alias both serve is found on alpha, and beta's
/// key is never asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_finds_the_aliases_on_the_model_it_goes_on_with() {
    let fs = Arc::new(MemFs::new());
    let aliases = || {
        let aliases = ModelAliases::new();
        aliases.set_alias("both", ["alpha:m", "beta:m"]).unwrap();
        aliases
    };
    let keys = Keys::with(&["ALPHA_KEY", "BETA_KEY"]);
    let registry = keys.registry().with_custom(alpha_and_beta());
    let s = settings("alpha:main", None);
    let first = built_from(fs.clone(), s, registry, aliases(), BuildOptions::default())
        .await
        .unwrap();
    let id = first.session_id();
    first.hooks().flush().await;
    first.shut_down().await;

    let keys = Keys::with(&["ALPHA_KEY", "BETA_KEY"]);
    let registry = keys.registry().with_custom(alpha_and_beta());
    let resume = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let s = settings("beta:main", None);
    let rt = built_from(fs, s, registry, aliases(), resume)
        .await
        .unwrap();

    assert_eq!(rt.agent().model_spec(), "alpha:main", "the saved model");
    let asked = keys.asked.lock().unwrap().clone();
    assert!(!asked.iter().any(|k| k == "BETA_KEY"), "{asked:?}");
    assert!(agent_names(&rt, "both"));
    assert_eq!(spec(&rt, "both").as_deref(), Some("alpha:m"));
    rt.shut_down().await;
}

/// Whether the Agent tool's `model` names the alias `name`, as a word of
/// its description.
fn agent_names<U: Ui>(rt: &Runtime<U>, name: &str) -> bool {
    let tools = rt.agent().deps().tools().tools();
    let agent = tools.iter().find(|t| t.name() == "Agent").unwrap();
    let described = agent.parameters()["properties"]["model"]["description"].clone();
    let text = described.as_str().unwrap_or_default().to_owned();
    let word = |c: char| c.is_alphanumeric() || "-._".contains(c);
    text.split(|c: char| !word(c)).any(|w| w == name)
}

/// The spec the inventory lists for the alias `name`.
fn spec<U: Ui>(rt: &Runtime<U>, name: &str) -> Option<String> {
    let offered = crate::inventory::of(rt);
    let entry = offered.aliases.into_iter().find(|a| a.name == name);
    entry.unwrap().spec
}
