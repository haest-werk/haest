//! A name (`haiku`, `glm-5.4`) turned into the spec of a provider this
//! registry can use
//! ([`ModelResolver::model_spec_for`](haest_core::ModelResolver::model_spec_for)).

use haest_core::provider::{ModelError, parse_model_spec};

use super::ProviderRegistry;
use crate::{Catalog, aliases, spelling};

impl ProviderRegistry {
    /// `ModelResolver::model_spec_for` for this registry: see the trait
    /// impl's docs.
    pub(super) fn spec_for(&self, name: &str, current: Option<&str>) -> Result<String, ModelError> {
        if name.contains(':') {
            parse_model_spec(name)?;
            return Ok(name.to_owned());
        }
        let known = self.setup.aliases.snapshot();
        let catalog = Catalog::builtin();
        let current = current
            .and_then(|spec| parse_model_spec(spec).ok())
            .map(|(p, _)| p);
        let Some(specs) = aliases::candidates(catalog, &known, name, current) else {
            let words = aliases::words(catalog, &known);
            let close = spelling::nearest(name, words.iter().map(String::as_str), 2);
            let suggestions = close.into_iter().take(3).map(str::to_owned).collect();
            return Err(ModelError::UnknownModel {
                name: name.to_owned(),
                suggestions,
            });
        };
        let mut tried = Vec::new();
        for spec in specs {
            match self.usable(&spec) {
                Ok(()) => return Ok(spec),
                Err(e @ (ModelError::MissingKey { .. } | ModelError::UnknownProvider { .. })) => {
                    tried.push((spec, e));
                }
                Err(e) => return Err(e),
            }
        }
        Err(ModelError::NoProvider {
            name: name.to_owned(),
            tried,
        })
    }

    /// Whether `spec` can be used here: it resolves, and when its provider
    /// is a providers.json entry that names a key (`apiKeyEnv`), the host
    /// has that key. Such an entry resolves without its key (a local
    /// server takes any), so an entry synced from another machine would
    /// otherwise win over a provider the host does have a key for.
    fn usable(&self, spec: &str) -> Result<(), ModelError> {
        self.resolve(spec)?;
        let (provider, _) = parse_model_spec(spec)?;
        if self.setup.providers.contains_key(provider) {
            return Ok(());
        }
        let Some(Ok(entry)) = self.setup.custom.get(provider) else {
            return Ok(());
        };
        match (&entry.api_key, &entry.api_key_env) {
            (None, Some(env)) if self.setup.keys.as_ref().key(env).is_none() => {
                Err(ModelError::MissingKey {
                    provider: provider.to_owned(),
                    key: env.clone(),
                })
            }
            _ => Ok(()),
        }
    }
}
