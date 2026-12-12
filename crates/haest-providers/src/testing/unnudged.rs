//! providers.json entries that turn the quiet nudge off ([`unnudged`]).

use std::collections::BTreeMap;

use crate::{CustomProviderConfig, CustomProviders};

/// providers.json entries that turn the quiet nudge off
/// (`nudgeTextEnd: false`) for each of `specs` (`provider:model`), the
/// way a user's file turns a model off: one entry per provider, at a URL
/// nothing serves.
///
/// For a test that is not about how a turn ends and runs on a host's own
/// models (`haest_runtime::RuntimeInputs::with_models`), so its script
/// needs no reply to the nudge. There the entries say facts only: no
/// provider is built from them. Handed to a registry, an entry named like
/// a built-in provider (`openrouter`) takes its place.
///
/// ```
/// use haest_core::catalog::ModelFacts;
/// use haest_providers::{CatalogFacts, testing::unnudged};
///
/// let facts = CatalogFacts::new(unnudged(["openrouter:anthropic/claude-sonnet-5.5", "s:m"]));
/// assert!(!facts.nudge_text_end("openrouter:anthropic/claude-sonnet-5.5"));
/// assert!(!facts.nudge_text_end("s:m"));
/// assert!(facts.nudge_text_end("s:other"));
/// ```
pub fn unnudged<'a>(specs: impl IntoIterator<Item = &'a str>) -> CustomProviders {
    let mut by_provider: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (provider, model) in specs.into_iter().filter_map(|s| s.split_once(':')) {
        by_provider.entry(provider).or_default().push(model);
    }
    let entry = |models: Vec<&str>| {
        CustomProviderConfig::openai("http://127.0.0.1:9/v1")
            .with_nudge_text_end(models.into_iter().map(|m| (m, false)))
    };
    (by_provider.into_iter()).fold(CustomProviders::new(), |all, (name, models)| {
        all.with_entry(name, entry(models))
    })
}
