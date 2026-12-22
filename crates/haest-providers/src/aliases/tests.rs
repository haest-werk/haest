use std::collections::{BTreeMap, HashSet};

use super::{AliasError, ModelAliases, ModelSelector, pick};
use crate::Catalog;

/// The aliases haest proposes (`haest models aliases --adopt` writes them
/// into config.toml); haest itself compiles none in.
const PROPOSAL: &str = include_str!("../../catalog/aliases.json");

fn proposal() -> BTreeMap<String, ModelSelector> {
    super::proposed_aliases(PROPOSAL)
        .unwrap()
        .into_iter()
        .collect()
}

/// The proposal adopted, as a user who ran `--adopt` has it.
fn adopted() -> ModelAliases {
    let aliases = ModelAliases::new();
    for (name, selector) in proposal() {
        aliases.set_selector_alias(name, selector).unwrap();
    }
    aliases
}

/// A model id, which stays on one generation when a newer Haiku is listed:
/// what the provider-order tests ask for.
const HAIKU_ID: &str = "claude-haiku-5-5";
const HAIKU_DIRECT: &str = "anthropic:claude-haiku-5-5";
const HAIKU_ROUTED: &str = "openrouter:anthropic/claude-haiku-5.5";
const HAIKU_GO: &str = "opencode-go:claude-haiku-5-5";

fn specs(aliases: &ModelAliases, name: &str, current: Option<&str>) -> Vec<String> {
    pick::candidates(Catalog::builtin(), &aliases.snapshot(), name, current).unwrap()
}

/// Every alias haest proposes names a model the catalog has, and on one
/// provider one row of each generation: an alias never stands for two
/// models of one generation.
#[test]
fn every_proposed_alias_names_catalog_rows_one_per_provider_and_generation() {
    let c = Catalog::builtin();
    for (name, selector) in &proposal() {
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

/// Every alias that names a family and tier runs on its newest generation
/// first, a row without a generation last, whatever rows the catalog holds
/// today.
#[test]
fn every_selector_alias_puts_its_newest_generation_first() {
    let (c, a) = (Catalog::builtin(), adopted());
    for name in proposal().keys() {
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
    let aliases = adopted();
    assert_eq!(
        specs(&aliases, HAIKU_ID, None),
        [HAIKU_DIRECT, HAIKU_ROUTED, HAIKU_GO]
    );
}

#[test]
fn the_provider_the_conversation_is_on_goes_first() {
    let aliases = adopted();
    let on_routed = specs(&aliases, HAIKU_ID, Some("openrouter"));
    assert_eq!(on_routed, [HAIKU_ROUTED, HAIKU_DIRECT, HAIKU_GO]);
    // One that does not serve the model changes nothing.
    assert_eq!(specs(&aliases, HAIKU_ID, Some("mistral"))[0], HAIKU_DIRECT);
}

#[test]
fn the_users_provider_order_goes_before_haests() {
    let aliases = adopted();
    aliases.set_provider_order(["opencode-go", "openrouter"]);
    assert_eq!(
        specs(&aliases, HAIKU_ID, None),
        [HAIKU_GO, HAIKU_ROUTED, HAIKU_DIRECT]
    );
    assert_eq!(aliases.provider_order(), ["opencode-go", "openrouter"]);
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
fn an_alias_of_specs_keeps_its_own_order_and_replaces_a_selector_one() {
    let aliases = adopted();
    aliases
        .set_alias("haiku", [HAIKU_GO, HAIKU_DIRECT])
        .unwrap();
    assert_eq!(specs(&aliases, "haiku", None), [HAIKU_GO, HAIKU_DIRECT]);
    // After the provider the conversation is on.
    assert_eq!(
        specs(&aliases, "haiku", Some("anthropic")),
        [HAIKU_DIRECT, HAIKU_GO]
    );
    assert!(aliases.remove_alias("haiku"));
    assert!(aliases.alias("haiku").is_none(), "nothing shows again");
    assert!(!aliases.remove_alias("haiku"));
}

/// An alias that names a family and a tier runs on the newest generation
/// of it in the catalog it is resolved over.
#[test]
fn a_selector_alias_follows_the_newest_generation() {
    use haest_core::catalog::{ModelGroup, ModelInfo};
    let row = |spec: &str, generation: f64| {
        let mut row = ModelInfo::new(spec, 1);
        (row.family, row.tier) = (Some("v".into()), Some("big".into()));
        row.generation = Some(generation);
        row
    };
    let catalog = |rows| Catalog::new("a:v-1", vec![ModelGroup::new("V", rows)]);
    let aliases = ModelAliases::new();
    let big = ModelSelector::new("v").with_tier("big");
    aliases.set_selector_alias("big", big).unwrap();
    let known = aliases.snapshot();
    let first = |c: &Catalog| pick::candidates(c, &known, "big", None).unwrap()[0].clone();
    assert_eq!(first(&catalog(vec![row("a:v-1", 1.0)])), "a:v-1");
    let newer = catalog(vec![row("a:v-1", 1.0), row("a:v-2", 2.0)]);
    assert_eq!(first(&newer), "a:v-2");
    let empty = ModelSelector::new("");
    assert!(matches!(
        aliases.set_selector_alias("x", empty),
        Err(AliasError::EmptySelector { .. })
    ));
}

#[test]
fn an_alias_set_on_a_clone_is_set_on_every_clone() {
    let aliases = ModelAliases::new();
    let held = aliases.clone();
    aliases.set_alias("fast", [HAIKU_DIRECT]).unwrap();
    assert_eq!(held.alias("fast").unwrap().specs(), [HAIKU_DIRECT]);
    assert!(held.aliases().iter().any(|a| a.name() == "fast"));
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
mod registry;
