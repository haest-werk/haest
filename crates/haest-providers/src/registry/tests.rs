use std::{collections::HashMap, sync::Arc};

use haest_core::{KeySource, provider::ModelError, testing::ScriptedProvider};
use serde_json::json;

use super::*;
use crate::testing::FakeHttp;

/// What the host answers for these names (nothing else).
pub(super) fn keys(pairs: &[(&str, &str)]) -> KeySourceRef {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    map.into()
}

/// providers.json's entries, as read from its JSON.
pub(super) fn entries(file: serde_json::Value) -> CustomProviders {
    serde_json::from_value(file).expect("an object of entries")
}

/// `reg` sending through `t`, never retrying.
pub(super) fn over(reg: ProviderRegistry, t: &FakeHttp) -> ProviderRegistry {
    reg.with_http(t.clone()).with_retry(RetryPolicy::none())
}

pub(super) fn registry(keys: impl Into<KeySourceRef>, custom: CustomProviders) -> ProviderRegistry {
    over(
        ProviderRegistry::new(keys).with_custom(custom),
        &FakeHttp::new([]),
    )
}

/// A key source that answers every name with a key and records each name
/// it is asked for, by `key` or `why_none`: what a key command would run
/// for.
#[derive(Clone, Default)]
pub(super) struct AskedKeys(Arc<Mutex<Vec<String>>>);

impl AskedKeys {
    fn asked(&self, name: &str) {
        self.0.lock().expect("not poisoned").push(name.to_owned());
    }

    /// The names asked for since the last take.
    pub(super) fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().expect("not poisoned"))
    }
}

impl KeySource for AskedKeys {
    fn key(&self, name: &str) -> Option<String> {
        self.asked(name);
        Some("gw-key".into())
    }

    fn why_none(&self, name: &str) -> Option<String> {
        self.asked(name);
        None
    }
}

fn missing_key(reg: &ProviderRegistry, spec: &str) -> Option<String> {
    match reg.resolve(spec) {
        Err(ModelError::MissingKey { key, .. }) => Some(key),
        _ => None,
    }
}

/// The entry `spec`'s provider failed with, and the provider it names; None
/// when it did not fail as a bad providers.json entry.
pub(super) fn bad_entry(reg: &ProviderRegistry, spec: &str) -> Option<(String, EntryProblem)> {
    match reg.resolve(spec) {
        Err(ModelError::Unavailable { provider, source }) => {
            let problem = source.downcast::<EntryProblem>().ok()?;
            Some((provider, *problem))
        }
        _ => None,
    }
}

#[test]
fn built_ins_need_their_key_and_the_error_names_it() {
    let reg = registry(keys(&[]), CustomProviders::new());
    assert_eq!(
        missing_key(&reg, "openrouter:x/y").as_deref(),
        Some("OPENROUTER_API_KEY")
    );
    assert!(matches!(
        reg.resolve("nope:m"),
        Err(ModelError::UnknownProvider { provider, known }) if provider == "nope" && known.contains(&"openrouter".to_string())
    ));
    assert!(matches!(
        reg.resolve("no-colon"),
        Err(ModelError::BadSpec { .. })
    ));
}

/// A key the host knows where to get but could not (its command failed)
/// is a provider that cannot be used, with the host's reason: "set its key"
/// would send the human to fix a key that is set.
#[test]
fn a_key_the_host_could_not_read_makes_its_provider_unavailable_with_the_reason() {
    struct Failed;
    impl KeySource for Failed {
        fn key(&self, _: &str) -> Option<String> {
            None
        }
        fn why_none(&self, name: &str) -> Option<String> {
            (name == "ANTHROPIC_API_KEY").then(|| "ANTHROPIC_API_KEY_COMMAND: exit 3".to_string())
        }
    }
    let reg = registry(Failed, CustomProviders::new());
    match reg.resolve("anthropic:claude-opus-5-5") {
        Err(ModelError::Unavailable { provider, source }) => {
            assert_eq!(provider, "anthropic");
            assert!(source.to_string().contains("exit 3"), "{source}");
        }
        other => panic!("{other:?}"),
    }
    // A key with no reason is still a missing one.
    assert_eq!(
        missing_key(&reg, "openrouter:x/y").as_deref(),
        Some("OPENROUTER_API_KEY")
    );
}

#[test]
fn a_key_comes_from_whatever_the_host_answers_with() {
    let vault = |name: &str| (name == "OPENROUTER_API_KEY").then(|| "from-vault".to_string());
    let reg = registry(vault, CustomProviders::new());
    assert!(reg.resolve("openrouter:x/y").is_ok());
    assert_eq!(
        missing_key(&reg, "anthropic:claude").as_deref(),
        Some("ANTHROPIC_API_KEY")
    );
}

#[test]
fn a_spec_resolves_keeping_slashes_and_colons_in_the_model_id_and_the_provider_is_reused() {
    let reg = registry(keys(&[("OPENROUTER_API_KEY", "k")]), CustomProviders::new());
    let r = reg
        .resolve("openrouter:anthropic/claude-sonnet-5:beta")
        .unwrap();
    assert_eq!(r.provider().id(), "openrouter");
    assert_eq!(r.model(), "anthropic/claude-sonnet-5:beta");
    assert!(ProviderRef::ptr_eq(
        reg.resolve("openrouter:other").unwrap().provider(),
        r.provider()
    ));
}

#[test]
fn an_entry_that_replaces_a_built_in_is_listed_once() {
    let custom = entries(json!({
        "openrouter": {"type": "openai", "baseURL": "http://gateway/v1"},
        "local": {"type": "openai"},
    }));
    let names = registry(keys(&[]), custom).names();
    let listed = |name: &str| names.iter().filter(|n| *n == name).count();
    assert_eq!(listed("openrouter"), 1, "{names:?}");
    assert_eq!(listed("local"), 1, "{names:?}");
    assert_eq!(listed("anthropic"), 1, "{names:?}");
}

#[test]
fn a_clone_shares_what_was_built_and_a_with_setter_starts_its_own() {
    let reg = registry(keys(&[("OPENROUTER_API_KEY", "k")]), CustomProviders::new());
    let first = reg.resolve("openrouter:a").unwrap();
    let clone = reg.clone();
    assert!(ProviderRef::ptr_eq(
        clone.resolve("openrouter:b").unwrap().provider(),
        first.provider()
    ));
    // Other options are another registry: nothing built with the old ones is reused.
    let other = over(clone, &FakeHttp::new([]));
    assert!(!ProviderRef::ptr_eq(
        other.resolve("openrouter:c").unwrap().provider(),
        first.provider()
    ));
    assert!(ProviderRef::ptr_eq(
        reg.resolve("openrouter:d").unwrap().provider(),
        first.provider()
    ));
}

/// A key source that takes its time (a vault over the network) holds up only
/// the provider it is asked for: a spec whose provider is built resolves
/// meanwhile, and so does the registry's Debug.
#[test]
fn a_slow_key_lookup_holds_up_no_other_resolve() {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    let (asked, was_asked) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let vault = move |name: &str| {
        if name == "ANTHROPIC_API_KEY" {
            asked.send(()).ok();
            released
                .lock()
                .expect("lock poisoned")
                .recv_timeout(Duration::from_secs(10))
                .ok();
            return Some("k".to_string());
        }
        (name == "OPENROUTER_API_KEY").then(|| "k".to_string())
    };
    let reg = registry(vault, CustomProviders::new());
    reg.resolve("openrouter:a").unwrap();

    let slow = {
        let reg = reg.clone();
        thread::spawn(move || reg.resolve("anthropic:claude").map(|_| ()))
    };
    was_asked
        .recv_timeout(Duration::from_secs(10))
        .expect("the anthropic key is asked for");
    let (done, finished) = mpsc::channel();
    let fast = {
        let reg = reg.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let resolved = reg.resolve("openrouter:b").is_ok();
            let shown = format!("{reg:?}");
            done.send((resolved, start.elapsed(), shown)).ok();
        })
    };
    let waited = finished.recv_timeout(Duration::from_secs(2));
    release.send(()).ok();
    let (resolved, took, shown) =
        waited.expect("a built provider resolves while a key is looked up");
    assert!(resolved && took < Duration::from_secs(2), "{took:?}");
    assert!(shown.contains("openrouter"), "{shown}");
    fast.join().unwrap();
    slow.join().unwrap().unwrap();
    assert!(
        format!("{reg:?}").contains("anthropic"),
        "the slow one is kept too"
    );
}

#[test]
fn debug_names_the_providers_but_never_an_entry_key() {
    let custom = entries(json!({
        "local": {"type": "openai", "apiKey": "sk-SECRET", "baseURL": "http://u:URL-SECRET@h/v1"},
    }))
    .with_entry(
        "typed",
        CustomProviderConfig::openai("http://u:TYPED-SECRET@h/v1").with_api_key("sk-TYPED-SECRET"),
    );
    let reg = registry(keys(&[("OPENROUTER_API_KEY", "KEY-SECRET")]), custom)
        .with_provider("own", ScriptedProvider::new([]));
    reg.resolve("typed:m").unwrap();
    reg.resolve("local:m").unwrap();
    reg.resolve("openrouter:m").unwrap();
    let shown = format!("{reg:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
    for name in ["local", "typed", "own", "built"] {
        assert!(shown.contains(name), "{name}: {shown}");
    }
}

/// A host's own provider wins over a providers.json entry and a built-in of
/// its name, needs no key, and is listed once; a typed entry resolves like
/// one read from the file.
#[test]
fn a_host_hands_in_its_own_provider_and_typed_entries() {
    let own = ProviderRef::new(ScriptedProvider::new([]));
    let reg = registry(
        keys(&[]),
        entries(json!({"gateway": {"type": "anthropic"}})),
    )
    .with_custom_provider(
        "local",
        CustomProviderConfig::openai("http://localhost:1/v1"),
    )
    .with_provider("openrouter", own.clone())
    .with_provider("gateway", own.clone())
    .with_provider("bedrock", own.clone());
    for spec in ["openrouter:x/y", "gateway:claude", "bedrock:claude"] {
        let resolved = reg.resolve(spec).unwrap();
        assert!(ProviderRef::ptr_eq(resolved.provider(), &own), "{spec}");
    }
    assert_eq!(reg.resolve("local:m").unwrap().provider().id(), "local");
    assert_eq!(
        reg.names(),
        [
            "anthropic",
            "openai",
            "openrouter",
            "mistral",
            "paperinstruments",
            "gateway",
            "local",
            "bedrock"
        ]
    );
}
