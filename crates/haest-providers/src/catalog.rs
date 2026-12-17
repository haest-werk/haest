//! THE HAEST MODEL CATALOG: the models a picker offers, and what each one
//! accepts. Several readers need the same answer: a picker marks each model's
//! modalities, haest strips an attachment the current model cannot take (an image
//! sent to a text-only model is a 404 on OpenRouter, not a degraded answer),
//! compaction and a context meter size against the context window, and haest
//! must not ask a mandatory-reasoning model to stop thinking (a 400 every turn).
//!
//! The bundled rows (`catalog/models.json`) are haest's own, edited by hand
//! and loaded at compile time: a new model is a row there, prices from the
//! provider's pricing page, `family`, `tier` and `generation` from what the
//! vendor calls it (never read out of its id). Every change to the file bumps
//! its `revision`. The tests hold every row to what haest reads: a key it
//! does not read, an empty name, a spec listed twice or a default it does not
//! list fails them. A spec NOT in the catalog has unknown modalities and
//! haest passes attachments through untouched; the provider's own error is
//! the answer then. A host may bring its own rows with [`Catalog::new`].
//!
//! A newer revision of the file, downloaded by `haest models update`, takes
//! the bundled one's place for a process once its host installs it
//! ([`Catalog::install`], installed.rs).

mod changes;
mod installed;
#[cfg(test)]
mod installed_tests;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use haest_core::catalog::{InputModality, ModelGroup, ModelInfo, ModelPricing, Reasoning};
use serde::Deserialize;

pub use changes::CatalogChanges;
pub use installed::{CatalogInstallError, CatalogSource, PublishedCatalogError};

/// The models haest knows, grouped for a picker, and what each accepts: input
/// modalities, context window, reasoning levels and price.
///
/// [`Catalog::builtin`] is the one haest runs on; a host with its own models
/// builds one with [`Catalog::new`] or [`Catalog::from_json`]. Every lookup
/// is by spec (`openrouter:anthropic/claude-sonnet-5.5`) and answers None for
/// a model the catalog does not know: unknown, never assumed text-only.
///
/// # Examples
///
/// ```
/// use haest_core::{catalog::InputModality, error::BoxError};
/// use haest_providers::Catalog;
///
/// # fn main() -> Result<(), BoxError> {
/// let catalog = Catalog::from_json(r#"{"defaultModel": "local:m", "groups": [{"label": "Local",
///     "models": [{"spec": "local:m", "label": "M", "input": ["text", "image"], "contextWindow": 128000}]}]}"#)?;
/// let row = catalog.model(catalog.default_model()).ok_or("no row for the default")?;
/// assert_eq!(row.context_window, 128_000);
/// let takes_images = catalog.input_modalities("local:m").map(|m| m.contains(&InputModality::Image));
/// assert_eq!(takes_images, Some(true));
/// assert_eq!(catalog.model("local:other"), None);
/// assert_eq!(catalog.revision(), None);
///
/// // haest's own catalog always knows its default model, and has a revision.
/// let builtin = Catalog::builtin();
/// assert!(builtin.model(builtin.default_model()).is_some());
/// assert!(builtin.revision().is_some());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Catalog {
    revision: Option<u64>,
    default_model: String,
    groups: Vec<ModelGroup>,
    /// spec -> (group, row).
    by_spec: HashMap<String, (usize, usize)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogFile {
    #[serde(default)]
    revision: Option<u64>,
    default_model: String,
    groups: Vec<ModelGroup>,
}

impl Catalog {
    /// A catalog of the host's own rows, without a revision. `default_model`
    /// is not checked against them; a spec listed twice answers with its
    /// last row.
    pub fn new(default_model: impl Into<String>, groups: Vec<ModelGroup>) -> Self {
        let by_spec = groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| {
                group
                    .models
                    .iter()
                    .enumerate()
                    .map(move |(m, row)| (row.spec.clone(), (g, m)))
            })
            .collect();
        Self {
            revision: None,
            default_model: default_model.into(),
            groups,
            by_spec,
        }
    }

    /// `{"revision": 1, "defaultModel": "...", "groups": [...]}`, the shape
    /// `catalog/models.json` has; `revision` may be left out.
    ///
    /// # Errors
    ///
    /// The parse error when `json` is not that shape (rows as haest-core's
    /// [`ModelInfo`], camelCase keys).
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let file: CatalogFile = serde_json::from_str(json)?;
        Ok(Self {
            revision: file.revision,
            ..Self::new(file.default_model, file.groups)
        })
    }

    /// models.json's `revision`: it grows with every change to the file.
    /// None for a catalog without one (a host's own, [`new`](Self::new)).
    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    /// The spec haest runs when nothing else is configured.
    pub fn default_model(&self) -> &str {
        &self.default_model
    }

    /// The groups, in the order a picker shows them.
    pub fn groups(&self) -> &[ModelGroup] {
        &self.groups
    }

    /// Every row, group by group.
    pub fn models(&self) -> impl Iterator<Item = &ModelInfo> {
        self.groups.iter().flat_map(|g| g.models.iter())
    }

    /// The row for `spec`, or None when the catalog does not know the model.
    pub fn model(&self, spec: &str) -> Option<&ModelInfo> {
        let (g, m) = *self.by_spec.get(spec)?;
        Some(&self.groups[g].models[m])
    }

    /// What `spec` accepts, or None when the catalog does not know the model.
    pub fn input_modalities(&self, spec: &str) -> Option<HashSet<InputModality>> {
        self.model(spec).map(|m| m.input.iter().copied().collect())
    }

    /// `spec`'s reasoning row, or None when unknown (not in the catalog, or a row without one).
    pub fn reasoning(&self, spec: &str) -> Option<&Reasoning> {
        self.model(spec)?.reasoning.as_ref()
    }

    /// `spec`'s price, or None when unpriced (haest then books the provider's own cost, or none).
    pub fn pricing(&self, spec: &str) -> Option<&ModelPricing> {
        self.model(spec)?.pricing.as_ref()
    }

    /// The prices of `provider`'s models, by model id (the spec without `provider:`).
    pub fn provider_pricing(&self, provider: &str) -> HashMap<String, ModelPricing> {
        let prefix = format!("{provider}:");
        self.models()
            .filter_map(|m| {
                let id = m.spec.strip_prefix(&prefix)?;
                Some((id.to_string(), m.pricing.clone()?))
            })
            .collect()
    }
}
