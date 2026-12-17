//! [`ModelSelector`]: an alias that names a family and a tier of the
//! catalog's rows instead of specs.

use haest_core::catalog::ModelInfo;
use serde::{Deserialize, Serialize};

/// The catalog rows an alias names by what the model is, not by spec: one
/// family (`anthropic`) and one tier of it (`opus`; no tier: the family's
/// rows that have none, as `x-ai`'s). The alias runs on the newest
/// generation of those rows, so it follows a new model the day its catalog
/// row lands.
///
/// In config.toml's `[model_aliases]` it is `opus = { family = "anthropic",
/// tier = "opus" }`, each entry of haest's published alias proposal
/// (`catalog/aliases.json`, which `haest models aliases --adopt` writes in).
///
/// # Examples
///
/// ```
/// use haest_core::error::BoxError;
/// use haest_providers::{ModelAliases, ModelSelector};
///
/// # fn main() -> Result<(), BoxError> {
/// let aliases = ModelAliases::new();
/// aliases.set_selector_alias("opus", ModelSelector::new("anthropic").with_tier("opus"))?;
/// let opus = aliases.alias("opus").ok_or("no opus")?;
/// assert!(opus.specs().iter().all(|spec| spec.contains("opus")));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ModelSelector {
    family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tier: Option<String>,
}

impl ModelSelector {
    /// The rows of `family` that have no tier; [`with_tier`](Self::with_tier)
    /// names one.
    pub fn new(family: impl Into<String>) -> Self {
        Self {
            family: family.into(),
            tier: None,
        }
    }

    /// The rows of this tier of the family.
    #[must_use]
    pub fn with_tier(mut self, tier: impl Into<String>) -> Self {
        self.tier = Some(tier.into());
        self
    }

    /// The family, as the catalog's rows name it.
    pub fn family(&self) -> &str {
        &self.family
    }

    /// The tier, None for the family's rows without one.
    pub fn tier(&self) -> Option<&str> {
        self.tier.as_deref()
    }

    /// Whether it names a family, and a tier if any, that are not empty.
    pub(crate) fn is_named(&self) -> bool {
        !self.family.is_empty() && self.tier.as_deref() != Some("")
    }

    pub(crate) fn selects(&self, row: &ModelInfo) -> bool {
        row.family.as_deref() == Some(&self.family) && row.tier == self.tier
    }
}
