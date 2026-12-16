//! haest's own aliases (`catalog/aliases.json`): each a family and a tier
//! of the catalog's rows. Kept beside models.json, not in it: models.json's
//! rows are rewritten by a daily sweep of what OpenRouter serves.

use std::{collections::BTreeMap, sync::LazyLock};

use haest_core::catalog::ModelInfo;
use serde::Deserialize;

const BUNDLED: &str = include_str!("../../catalog/aliases.json");

/// haest's aliases, by name.
pub(crate) static BUILTIN: LazyLock<BTreeMap<String, Selector>> = LazyLock::new(|| {
    serde_json::from_str(BUNDLED).expect("the bundled catalog/aliases.json is valid")
});

/// The catalog rows an alias of haest's names: one family, and one tier of
/// it (`tier` absent: the family's rows that have no tier, as `grok`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selector {
    pub(crate) family: String,
    #[serde(default)]
    pub(crate) tier: Option<String>,
}

impl Selector {
    pub(crate) fn selects(&self, row: &ModelInfo) -> bool {
        row.family.as_deref() == Some(&self.family) && row.tier == self.tier
    }
}
