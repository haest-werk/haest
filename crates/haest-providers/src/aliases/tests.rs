use std::collections::{HashMap, HashSet};

use haest_core::{KeySource, ModelError, ModelResolver};

use super::{AliasError, ModelAliases, builtin::BUILTIN, pick};
use crate::{Catalog, CustomProviders, ProviderRegistry};

const HAIKU_DIRECT: &str = "anthropic:claude-haiku-5-5";
const HAIKU_ROUTED: &str = "openrouter:anthropic/claude-haiku-5.5";
const HAIKU_GO: &str = "opencode-go:claude-haiku-5-5";

fn specs(aliases: &ModelAliases, name: &str, current: Option<&str>) -> Vec<String> {
    pick::candidates(Catalog::builtin(), &aliases.snapshot(), name, current).unwrap()
}

/// Every alias of haest's names a model the catalog has, and on one
/// provider one row of each generation: an alias never stands for two
/// models of one generation.
#[test]
fn every_builtin_alias_names_catalog_rows_one_per_provider_and_generation() {
    let c = Catalog::builtin();
    for (name, selector) in BUILTIN.iter() {
        assert!(!name.contains(':') && !name.is_empty(), "{name}");
        let rows: Vec<_> = c.models().filter(|r| selector.selects(r)).collect();
        assert!(!rows.is_empty(), "{name} selects no row");
        let keys: HashSet<_> = rows
            .iter()
            .map(|r| (pick::provider(&r.spec), r.generation.map(f64::to_bits)))
            .collect();
        assert_eq!(
            keys.len(),
            rows.len(),
            "{name} selects two rows of one generation on a provider"
        );
        // No free endpoint (rate-limited) behind an alias: a free row
        // tagged with a paid tier would win on a newer generation.
        let free: Vec<_> = rows.iter().filter(|r| r.spec.contains("free")).collect();
        assert!(free.is_empty(), "{name} selects free rows: {free:?}");
    }
}

/// Every alias of haest's runs on its newest generation first, a row
/// without a generation last, whatever rows the catalog holds today.
#[test]
fn every_builtin_alias_puts_its_newest_generation_first() {
    let (c, a) = (Catalog::builtin(), ModelAliases::new());
    for name in BUILTIN.keys() {
        let generations: Vec<_> = specs(&a, name, None)
            .iter()
            .map(|s| c.model(s).expect("an alias names catalog rows").generation)
            .collect();
        // None sorts below every Some: newest first is a falling list.
        assert!(
            generations.is_sorted_by(|x, y| x >= y),
            "{name}: {generations:?}"
        );
    }
}

/// A model id names one model on each provider: one provider's rows are
/// each a family, tier and generation of their own.
#[test]
fn on_one_provider_each_catalog_row_is_a_model_of_its_own() {
    let mut seen = HashSet::new();
    for r in Catalog::builtin().models() {
        let key = (
            pick::provider(&r.spec),
            &r.family,
            &r.tier,
            r.generation.map(f64::to_bits),
        );
        assert!(
            seen.insert(key),
            "{} repeats a model on its provider",
            r.spec
        );
    }
}

#[test]
fn haiku_prefers_the_direct_api_then_openrouter_then_the_rest() {
    let aliases = ModelAliases::new();
    assert_eq!(
        specs(&aliases, "haiku", None),
        [HAIKU_DIRECT, HAIKU_ROUTED, HAIKU_GO]
    );
}

#[test]
fn the_provider_the_conversation_is_on_goes_first() {
    let aliases = ModelAliases::new();
    let on_routed = specs(&aliases, "haiku", Some("openrouter"));
    assert_eq!(on_routed, [HAIKU_ROUTED, HAIKU_DIRECT, HAIKU_GO]);
    // One that does not serve the model changes nothing.
    assert_eq!(specs(&aliases, "haiku", Some("mistral"))[0], HAIKU_DIRECT);
}

#[test]
fn the_users_provider_order_goes_before_haests() {
    let aliases = ModelAliases::new();
    aliases.set_provider_order(["opencode-go", "openrouter"]);
    assert_eq!(
        specs(&aliases, "haiku", None),
        [HAIKU_GO, HAIKU_ROUTED, HAIKU_DIRECT]
    );
    assert_eq!(aliases.provider_order(), ["opencode-go", "openrouter"]);
}

/// The newest generation first, on whichever provider: OpenAI's own API
/// has Sol 6.2 and 6.1; 6.1 comes last.
#[test]
fn the_newest_generation_goes_first() {
    let sol = specs(&ModelAliases::new(), "sol", None);
    assert_eq!(
        sol,
        [
            "openai:gpt-6.2-sol",
            "openrouter:openai/gpt-6.2-sol",
            "openai:gpt-6.1-sol"
        ]
    );
}

#[test]
fn a_model_id_without_its_provider_is_that_model_on_every_provider() {
    let a = ModelAliases::new();
    assert_eq!(
        specs(&a, "glm-5.4", None),
        ["openrouter:z-ai/glm-5.4", "opencode-go:glm-5.4"]
    );
    let haiku = [HAIKU_DIRECT, HAIKU_ROUTED, HAIKU_GO];
    for id in [
        "claude-haiku-5-5",
        "claude-haiku-5.5",
        "anthropic/claude-haiku-5.5",
        "CLAUDE-HAIKU-5-5",
    ] {
        assert_eq!(specs(&a, id, None), haiku, "{id}");
    }
    assert_eq!(
        pick::candidates(Catalog::builtin(), &a.snapshot(), "nothing-9", None),
        None
    );
}

#[test]
fn a_user_alias_keeps_its_own_order_and_hides_haests() {
    let aliases = ModelAliases::new();
    aliases
        .set_alias("haiku", [HAIKU_GO, HAIKU_DIRECT])
        .unwrap();
    assert_eq!(specs(&aliases, "haiku", None), [HAIKU_GO, HAIKU_DIRECT]);
    // After the provider the conversation is on.
    assert_eq!(
        specs(&aliases, "haiku", Some("anthropic")),
        [HAIKU_DIRECT, HAIKU_GO]
    );
    let shown = aliases.alias("haiku").unwrap();
    assert!(shown.is_user());
    assert!(aliases.remove_alias("haiku"));
    assert!(!aliases.alias("haiku").unwrap().is_user());
    assert!(!aliases.remove_alias("haiku"));
}

#[test]
fn an_alias_set_on_a_clone_is_set_on_every_clone() {
    let aliases = ModelAliases::new();
    let held = aliases.clone();
    aliases.set_alias("fast", [HAIKU_DIRECT]).unwrap();
    assert_eq!(held.alias("fast").unwrap().specs(), [HAIKU_DIRECT]);
    assert!(
        held.aliases()
            .iter()
            .any(|a| a.name() == "fast" && a.is_user())
    );
    assert!(
        held.aliases()
            .iter()
            .any(|a| a.name() == "haiku" && !a.is_user())
    );
}

#[test]
fn a_bad_alias_is_refused_and_changes_nothing() {
    let a = ModelAliases::new();
    let bad = |name: &str, specs: &[&str]| a.set_alias(name, specs.iter().copied()).unwrap_err();
    assert!(matches!(
        bad("a:b", &[HAIKU_DIRECT]),
        AliasError::BadName { .. }
    ));
    assert!(matches!(
        bad("two words", &[HAIKU_DIRECT]),
        AliasError::BadName { .. }
    ));
    assert!(matches!(
        bad("", &[HAIKU_DIRECT]),
        AliasError::BadName { .. }
    ));
    assert!(matches!(bad("fast", &["haiku"]), AliasError::BadSpec { spec, .. } if spec == "haiku"));
    assert!(matches!(bad("fast", &[]), AliasError::NoSpecs { .. }));
    assert!(a.alias("fast").is_none());
}

// The registry: the first spec it can use.

fn keys(names: &[&str]) -> HashMap<String, String> {
    names
        .iter()
        .map(|n| ((*n).to_string(), "k".to_string()))
        .collect()
}

/// Aliases that prefer `providers`, in this order.
fn first<const N: usize>(providers: [&str; N]) -> ModelAliases {
    let aliases = ModelAliases::new();
    aliases.set_provider_order(providers);
    aliases
}

fn opencode_go() -> CustomProviders {
    serde_json::from_str(r#"{"opencode-go": {"type": "openai", "baseURL": "https://opencode.ai/zen/go/v1", "apiKey": "k"}}"#)
        .unwrap()
}

#[test]
fn an_alias_is_the_first_spec_whose_provider_has_a_key() {
    let direct = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY", "OPENROUTER_API_KEY"]));
    assert_eq!(direct.model_spec_for("haiku", None).unwrap(), HAIKU_DIRECT);
    let routed = ProviderRegistry::new(keys(&["OPENROUTER_API_KEY"]));
    assert_eq!(routed.model_spec_for("haiku", None).unwrap(), HAIKU_ROUTED);
    // On OpenRouter already: Haiku there, though the direct key is here.
    let on = direct
        .model_spec_for("haiku", Some("openrouter:z-ai/glm-5.4"))
        .unwrap();
    assert_eq!(on, HAIKU_ROUTED);
    // Through the resolver trait too, as the runtime asks it.
    let resolver: &dyn ModelResolver = &routed;
    assert_eq!(
        resolver.model_spec_for("haiku", None).unwrap(),
        HAIKU_ROUTED
    );
}

#[test]
fn a_providers_json_entry_serves_an_alias_when_no_built_in_can() {
    let go = ProviderRegistry::new(keys(&[])).with_custom(opencode_go());
    assert_eq!(go.model_spec_for("haiku", None).unwrap(), HAIKU_GO);
    assert_eq!(
        go.model_spec_for("glm-5.4", None).unwrap(),
        "opencode-go:glm-5.4"
    );
    let preferred = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY"]))
        .with_custom(opencode_go())
        .with_aliases(first(["opencode-go"]));
    assert_eq!(preferred.model_spec_for("haiku", None).unwrap(), HAIKU_GO);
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
    assert_eq!(without.model_spec_for("haiku", None).unwrap(), HAIKU_ROUTED);
    let alone = ProviderRegistry::new(keys(&[])).with_custom(named_key());
    match alone.model_spec_for("haiku", None) {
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
    assert_eq!(with.model_spec_for("haiku", None).unwrap(), HAIKU_GO);
}

/// A name is matched without regard to case, an alias as a model id is.
#[test]
fn a_name_in_another_case_is_the_same_alias() {
    let reg = ProviderRegistry::new(keys(&["ANTHROPIC_API_KEY"]));
    assert_eq!(reg.model_spec_for("Haiku", None).unwrap(), HAIKU_DIRECT);
    let aliases = ModelAliases::new();
    aliases.set_alias("fast", [HAIKU_DIRECT]).unwrap();
    let reg = reg.with_aliases(aliases.clone());
    assert_eq!(reg.model_spec_for("FAST", None).unwrap(), HAIKU_DIRECT);
    // Shown and taken away by it too, and one alias a name whatever its case.
    let shown = aliases.alias("FAST").unwrap();
    assert_eq!((shown.name(), shown.is_user()), ("fast", true));
    aliases.set_alias("Fast", [HAIKU_ROUTED]).unwrap();
    assert_eq!(aliases.aliases().iter().filter(|a| a.is_user()).count(), 1);
    assert!(aliases.remove_alias("FAST"));
    assert!(aliases.alias("fast").is_none());
}

#[test]
fn an_alias_no_provider_can_serve_names_each_one_tried() {
    let none = ProviderRegistry::new(keys(&[]));
    match none.model_spec_for("haiku", None) {
        Err(ModelError::NoProvider { name, tried }) => {
            assert_eq!(name, "haiku");
            assert_eq!(tried.len(), 3, "{tried:?}");
            let (spec, why) = &tried[0];
            assert_eq!(spec, HAIKU_DIRECT);
            assert!(
                matches!(why, ModelError::MissingKey { key, .. } if key == "ANTHROPIC_API_KEY")
            );
            let (spec, why) = &tried[2];
            assert_eq!(spec, HAIKU_GO);
            assert!(
                matches!(why, ModelError::UnknownProvider { provider, .. } if provider == "opencode-go")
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
    let reg = ProviderRegistry::new(keys(&[]));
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
    let reg = ProviderRegistry::new(AnthropicKeyFailed);
    assert!(matches!(
        reg.model_spec_for("haiku", None),
        Err(ModelError::Unavailable { provider, .. }) if provider == "anthropic"
    ));
}
