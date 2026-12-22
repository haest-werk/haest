//! The registry: the first spec an alias names that it can use.

use std::collections::HashMap;

use haest_core::{KeySource, ModelError, ModelResolver, error::report};

use super::{HAIKU_DIRECT, HAIKU_GO, HAIKU_ID, HAIKU_ROUTED, adopted};
use crate::{CustomProviders, ModelAliases, ProviderRegistry};

fn keys(names: &[&str]) -> HashMap<String, String> {
    names
        .iter()
        .map(|n| ((*n).to_string(), "k".to_string()))
        .collect()
}

/// The proposal adopted, preferring `providers` in this order.
fn first<const N: usize>(providers: [&str; N]) -> ModelAliases {
    let aliases = adopted();
    aliases.set_provider_order(providers);
    aliases
}

fn opencode_go() -> CustomProviders {
    serde_json::from_str(r#"{"opencode-go": {"type": "openai", "baseURL": "https://opencode.ai/zen/go/v1", "apiKey": "k"}}"#)
        .unwrap()
}

#[test]
fn an_alias_is_the_first_spec_whose_provider_has_a_key() {
    let direct = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY", "OPENROUTER_API_KEY"]))
        .with_aliases(adopted());
    assert_eq!(direct.model_spec_for(HAIKU_ID, None).unwrap(), HAIKU_DIRECT);
    let routed = ProviderRegistry::new(keys(&["OPENROUTER_API_KEY"])).with_aliases(adopted());
    assert_eq!(routed.model_spec_for(HAIKU_ID, None).unwrap(), HAIKU_ROUTED);
    // The alias resolves the same way, to whichever Haiku is newest.
    let alias = direct.model_spec_for("haiku", None).unwrap();
    assert!(alias.starts_with("anthropic:claude-haiku-"), "{alias}");
    // On OpenRouter already: Haiku there, though the direct key is here.
    let on = direct
        .model_spec_for(HAIKU_ID, Some("openrouter:z-ai/glm-5.4"))
        .unwrap();
    assert_eq!(on, HAIKU_ROUTED);
    // Through the resolver trait too, as the runtime asks it.
    let resolver: &dyn ModelResolver = &routed;
    assert_eq!(
        resolver.model_spec_for(HAIKU_ID, None).unwrap(),
        HAIKU_ROUTED
    );
}

#[test]
fn a_providers_json_entry_serves_an_alias_when_no_built_in_can() {
    let go = ProviderRegistry::new(keys(&[]))
        .with_custom(opencode_go())
        .with_aliases(adopted());
    assert_eq!(go.model_spec_for(HAIKU_ID, None).unwrap(), HAIKU_GO);
    assert_eq!(
        go.model_spec_for("glm-5.4", None).unwrap(),
        "opencode-go:glm-5.4"
    );
    let preferred = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY"]))
        .with_custom(opencode_go())
        .with_aliases(first(["opencode-go"]));
    assert_eq!(preferred.model_spec_for(HAIKU_ID, None).unwrap(), HAIKU_GO);
}

/// An entry that names its key (`apiKeyEnv`) is passed over while the host
/// lacks that key, though it resolves without one: a providers.json synced
/// from another machine never wins over a provider the host has a key for.
#[test]
fn a_providers_json_entry_without_its_named_key_is_passed_over() {
    let named_key = || -> CustomProviders {
        serde_json::from_str(r#"{"opencode-go": {"type": "openai", "baseURL": "https://opencode.ai/zen/go/v1", "apiKeyEnv": "OPENCODE_API_KEY"}}"#)
            .unwrap()
    };
    let without = ProviderRegistry::new(keys(&["OPENROUTER_API_KEY"]))
        .with_custom(named_key())
        .with_aliases(first(["opencode-go"]));
    assert_eq!(
        without.model_spec_for(HAIKU_ID, None).unwrap(),
        HAIKU_ROUTED
    );
    let alone = ProviderRegistry::new(keys(&[]))
        .with_custom(named_key())
        .with_aliases(adopted());
    match alone.model_spec_for(HAIKU_ID, None) {
        Err(ModelError::NoProvider { tried, .. }) => assert!(
            tried.iter().any(|(spec, why)| spec == HAIKU_GO
                && matches!(why, ModelError::MissingKey { key, .. } if key == "OPENCODE_API_KEY")),
            "{tried:?}"
        ),
        other => panic!("{other:?}"),
    }
    let with = ProviderRegistry::new(keys(&["OPENROUTER_API_KEY", "OPENCODE_API_KEY"]))
        .with_custom(named_key())
        .with_aliases(first(["opencode-go"]));
    assert_eq!(with.model_spec_for(HAIKU_ID, None).unwrap(), HAIKU_GO);
}

/// A name is matched without regard to case, an alias as a model id is.
#[test]
fn a_name_in_another_case_is_the_same_alias() {
    let aliases = adopted();
    let reg = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY"])).with_aliases(aliases.clone());
    let lower = reg.model_spec_for("haiku", None).unwrap();
    assert_eq!(reg.model_spec_for("Haiku", None).unwrap(), lower);
    aliases.set_alias("fast", [HAIKU_DIRECT]).unwrap();
    assert_eq!(reg.model_spec_for("FAST", None).unwrap(), HAIKU_DIRECT);
    // Shown and taken away by it too, and one alias a name whatever its case.
    assert_eq!(aliases.alias("FAST").unwrap().name(), "fast");
    aliases.set_alias("Fast", [HAIKU_ROUTED]).unwrap();
    let fast = aliases
        .aliases()
        .into_iter()
        .filter(|a| a.name().eq_ignore_ascii_case("fast"));
    assert_eq!(fast.count(), 1);
    assert!(aliases.remove_alias("FAST"));
    assert!(aliases.alias("fast").is_none());
}

#[test]
fn an_alias_no_provider_can_serve_names_each_one_tried() {
    let none = ProviderRegistry::new(keys(&[])).with_aliases(adopted());
    match none.model_spec_for("haiku", None) {
        Err(ModelError::NoProvider { name, tried }) => {
            assert_eq!(name, "haiku");
            let why = |spec: &str| &tried.iter().find(|(s, _)| s == spec).unwrap().1;
            assert!(
                matches!(why(HAIKU_DIRECT), ModelError::MissingKey { key, .. } if key == "ANTHROPIC_API_KEY")
            );
            assert!(
                matches!(why(HAIKU_GO), ModelError::UnknownProvider { provider, .. } if provider == "opencode-go")
            );
            let shown = ModelError::NoProvider { name, tried }.to_string();
            assert!(shown.contains("needs ANTHROPIC_API_KEY"), "{shown}");
        }
        other => panic!("{other:?}"),
    }
}

/// A spec is never an alias; a name it does not know is refused with the
/// names close to it.
#[test]
fn a_spec_is_itself_and_an_unknown_name_gets_its_near_misses() {
    let reg = ProviderRegistry::new(keys(&[])).with_aliases(adopted());
    let spec = "nobody:some/model";
    assert_eq!(reg.model_spec_for(spec, None).unwrap(), spec);
    assert!(matches!(
        reg.model_spec_for(":m", None),
        Err(ModelError::BadSpec { .. })
    ));
    match reg.model_spec_for("hiaku", None) {
        Err(ModelError::UnknownModel { name, suggestions }) => {
            assert_eq!(name, "hiaku");
            assert_eq!(suggestions.first().map(String::as_str), Some("haiku"));
        }
        other => panic!("{other:?}"),
    }
}

/// The user's alias set on a clone after the registry was built resolves
/// there: `/alias` reaches every agent's registry.
#[test]
fn an_alias_set_later_resolves_in_a_registry_holding_a_clone() {
    let aliases = ModelAliases::new();
    let reg = ProviderRegistry::new(keys(&["OPENROUTER_API_KEY"])).with_aliases(aliases.clone());
    aliases
        .set_alias("fast", [HAIKU_DIRECT, HAIKU_ROUTED])
        .unwrap();
    assert_eq!(reg.model_spec_for("fast", None).unwrap(), HAIKU_ROUTED);
}

/// Every key is there, but the Anthropic key's command failed: that is no
/// missing key, so haiku fails with it rather than going to OpenRouter
/// (RS-INT-11: a configured source that fails never lets the next answer).
struct AnthropicKeyFailed;

impl KeySource for AnthropicKeyFailed {
    fn key(&self, name: &str) -> Option<String> {
        (name == "OPENROUTER_API_KEY").then(|| "k".to_string())
    }

    fn why_none(&self, name: &str) -> Option<String> {
        (name == "ANTHROPIC_API_KEY").then(|| "ANTHROPIC_API_KEY_COMMAND: exit 3".to_string())
    }
}

#[test]
fn a_key_the_host_failed_to_read_is_never_passed_over() {
    let reg = ProviderRegistry::new(AnthropicKeyFailed).with_aliases(adopted());
    assert!(matches!(
        reg.model_spec_for("haiku", None),
        Err(ModelError::Unavailable { provider, .. }) if provider == "anthropic"
    ));
}

/// haest compiles in no alias: without the user's, a name is a model id or
/// nothing, and the refusal says how to get the proposed ones.
#[test]
fn without_the_users_aliases_there_are_none() {
    let aliases = ModelAliases::new();
    assert!(aliases.aliases().is_empty());
    assert!(aliases.alias("haiku").is_none());
    let reg = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY"]));
    let e = reg.model_spec_for("haiku", None).unwrap_err();
    assert!(matches!(&e, ModelError::UnknownModel { .. }), "{e:?}");
    // The one test of the words: requirement D fixes the literal command.
    assert!(report(&e).contains("haest models aliases --adopt"), "{e}");
    // A model id is no alias, and needs none.
    assert_eq!(
        reg.model_spec_for("claude-haiku-5-5", None).unwrap(),
        HAIKU_DIRECT
    );
}
