//! Which specs a name may stand for, best first. Pure: the catalog's rows,
//! the aliases and the provider the conversation is on go in, nothing is
//! asked of a key source.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use haest_core::catalog::ModelInfo;

use super::ModelSelector;
use crate::Catalog;

/// haest's own order of providers, best first: the direct APIs, then
/// OpenRouter. Every other provider follows them, by name.
const HAEST_ORDER: [&str; 5] = [
    "anthropic",
    "openai",
    "mistral",
    "paperinstruments",
    "openrouter",
];

/// What [`ModelAliases`](super::ModelAliases) holds: the user's aliases (haest
/// has none of its own) and the providers the user prefers, best first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Aliases {
    pub(crate) user: BTreeMap<String, Target>,
    pub(crate) order: Vec<String>,
}

/// What one alias names.
#[derive(Debug, Clone)]
pub(crate) enum Target {
    /// Specs, best first, in the user's own order.
    Specs(Vec<String>),
    /// A family and tier of the catalog's rows: the newest generation first.
    Selector(ModelSelector),
}

/// The specs `name` may stand for, best first: an alias, else a model id the
/// catalog has. None when it is neither.
pub(crate) fn candidates(
    catalog: &Catalog,
    aliases: &Aliases,
    name: &str,
    current: Option<&str>,
) -> Option<Vec<String>> {
    alias_specs(catalog, aliases, name, current)
        .or_else(|| model_specs(catalog, aliases, name, current))
}

/// The specs the alias `name` stands for, best first; None when there is
/// no alias by that name. A selector that names no row of this catalog
/// stands for none: the alias is there, and no provider serves it.
pub(crate) fn alias_specs(
    catalog: &Catalog,
    aliases: &Aliases,
    name: &str,
    current: Option<&str>,
) -> Option<Vec<String>> {
    Some(match user_name(aliases, name).map(|n| &aliases.user[n])? {
        Target::Specs(specs) => {
            // The user's own order, after the provider the conversation is on.
            let mut specs = specs.clone();
            specs.sort_by_key(|s| Some(provider(s)) != current);
            specs
        }
        Target::Selector(selector) => {
            let rows = catalog.models().filter(|r| selector.selects(r)).collect();
            ordered(aliases, current, rows)
        }
    })
}

/// The specs of the model whose id (the spec without its provider, or the
/// last part of it after a `/`) is `name`, on every provider the catalog
/// has it on, best first. None when no row has that id.
fn model_specs(
    catalog: &Catalog,
    aliases: &Aliases,
    name: &str,
    current: Option<&str>,
) -> Option<Vec<String>> {
    let named: Vec<&ModelInfo> = catalog.models().filter(|r| has_id(&r.spec, name)).collect();
    if named.is_empty() {
        return None;
    }
    let rows = catalog
        .models()
        .filter(|r| named.iter().any(|n| same_model(n, r)))
        .collect();
    Some(ordered(aliases, current, rows))
}

/// The user's alias `name` is kept under, matched without regard to case
/// (`Opus`), as a model id is: the exact one first.
pub(crate) fn user_name<'a>(aliases: &'a Aliases, name: &str) -> Option<&'a String> {
    let (exact, _) = aliases.user.get_key_value(name).unzip();
    exact.or_else(|| aliases.user.keys().find(|n| n.eq_ignore_ascii_case(name)))
}

/// Every alias name, sorted.
pub(crate) fn names(aliases: &Aliases) -> Vec<String> {
    aliases.user.keys().cloned().collect()
}

/// Every name a misspelling may have meant: the aliases, then the model ids
/// (without their provider or vendor). An id with a `:` in it (an
/// OpenRouter variant such as `x:free`, which the daily sweep may bring
/// back) is left out: typed, it reads as a spec of the provider `x`.
pub(crate) fn words(catalog: &Catalog, aliases: &Aliases) -> Vec<String> {
    let ids = catalog.models().map(|r| short_id(&r.spec).to_owned());
    let ids = ids.filter(|id| !id.contains(':'));
    let ids: BTreeSet<String> = ids.collect();
    names(aliases).into_iter().chain(ids).collect()
}

/// The provider of `spec` (before its first `:`).
pub(crate) fn provider(spec: &str) -> &str {
    spec.split_once(':').map_or(spec, |(p, _)| p)
}

/// The model id of `spec` without its provider or vendor (`glm-5.4` for
/// `openrouter:z-ai/glm-5.4`).
fn short_id(spec: &str) -> &str {
    let id = spec.split_once(':').map_or(spec, |(_, id)| id);
    id.rsplit_once('/').map_or(id, |(_, last)| last)
}

fn has_id(spec: &str, name: &str) -> bool {
    let id = spec.split_once(':').map_or(spec, |(_, id)| id);
    id.eq_ignore_ascii_case(name) || short_id(spec).eq_ignore_ascii_case(name)
}

/// Whether two rows are one model: one family, tier and generation (the
/// catalog's tests hold each provider to one row of each).
fn same_model(a: &ModelInfo, b: &ModelInfo) -> bool {
    let bits = |r: &ModelInfo| r.generation.map(f64::to_bits);
    a.family == b.family && a.tier == b.tier && bits(a) == bits(b)
}

/// `rows`' specs, best first: the newest generation (a row without one
/// last), then the provider the conversation is on, then the user's
/// provider order, then haest's, then by name.
fn ordered(aliases: &Aliases, current: Option<&str>, mut rows: Vec<&ModelInfo>) -> Vec<String> {
    rows.sort_by(|a, b| {
        let (pa, pb) = (provider(&a.spec), provider(&b.spec));
        newest(a, b).then_with(|| rank(aliases, current, pa).cmp(&rank(aliases, current, pb)))
    });
    rows.into_iter().map(|r| r.spec.clone()).collect()
}

/// Where `provider` sorts: the one the conversation is on first, then the
/// user's order, then haest's, then by name.
fn rank<'a>(
    aliases: &Aliases,
    current: Option<&str>,
    provider: &'a str,
) -> (bool, usize, usize, &'a str) {
    let user = aliases.order.iter().position(|o| o == provider);
    let haest = HAEST_ORDER.iter().position(|o| *o == provider);
    (
        Some(provider) != current,
        user.unwrap_or(usize::MAX),
        haest.unwrap_or(usize::MAX),
        provider,
    )
}

fn newest(a: &ModelInfo, b: &ModelInfo) -> Ordering {
    match (a.generation, b.generation) {
        (Some(x), Some(y)) => y.total_cmp(&x),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The rules on hand-made rows, so a sweep that rewrites models.json never
/// turns them red.
#[cfg(test)]
mod tests {
    use haest_core::catalog::{ModelGroup, ModelInfo};

    use super::{Aliases, ordered, words};
    use crate::Catalog;

    fn row(spec: &str, generation: Option<f64>) -> ModelInfo {
        let mut row = ModelInfo::new(spec, 1);
        row.generation = generation;
        row
    }

    /// The newest generation first, before the provider order (anthropic
    /// is haest's first); a row without a generation after every numbered
    /// one; within a generation, the provider order.
    #[test]
    fn generation_outranks_the_provider_and_a_row_without_one_goes_last() {
        let rows = [
            row("anthropic:m", None),
            row("zeta:m-1", Some(1.0)),
            row("anthropic:m-1", Some(1.0)),
            row("zeta:m-1.1", Some(1.1)),
        ];
        let specs = ordered(&Aliases::default(), None, rows.iter().collect());
        assert_eq!(
            specs,
            ["zeta:m-1.1", "anthropic:m-1", "zeta:m-1", "anthropic:m"]
        );
    }

    /// A near miss is a name the user can type back: an OpenRouter variant
    /// id (`x:free`) would read as a spec of the provider `x`.
    #[test]
    fn a_variant_id_with_a_colon_is_never_a_near_miss() {
        let rows = [
            row("openrouter:vendor/x", None),
            row("openrouter:vendor/x:free", None),
        ];
        let catalog = Catalog::new("openrouter:vendor/x", vec![ModelGroup::new("Vendor", rows)]);
        let near = words(&catalog, &Aliases::default());
        assert!(near.iter().any(|w| w == "x"), "{near:?}");
        assert!(near.iter().all(|w| !w.contains(':')), "{near:?}");
    }
}
