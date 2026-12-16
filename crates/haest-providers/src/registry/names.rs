//! A name (`haiku`, `glm-5.4`) turned into the spec of a provider this
//! registry can use
//! ([`ModelResolver::model_spec_for`](haest_core::ModelResolver::model_spec_for)).

use haest_core::provider::{ModelError, ModelResolver, ResolvedModel, parse_model_spec};

use super::ProviderRegistry;
#[cfg(doc)]
use crate::ModelAliases;
use crate::{Catalog, aliases, spelling};

/// [`ProviderRegistry::resolve`], for the agent loop; and the names it
/// resolves.
impl ModelResolver for ProviderRegistry {
    fn resolve(&self, spec: &str) -> Result<ResolvedModel, ModelError> {
        ProviderRegistry::resolve(self, spec)
    }

    /// The `provider:model` spec `name` stands for
    /// ([`ModelResolver::model_spec_for`]): a spec is itself; an alias
    /// ([`with_aliases`](Self::with_aliases)) or a model id of the
    /// [`Catalog`] (`glm-5.4`) is the first of its specs, best first
    /// ([`ModelAliases`] says the order; the provider of `current`, the
    /// spec the conversation is on, goes first where it serves the same
    /// model), that this registry can use: one
    /// [`resolve`](Self::resolve) answers. A spec whose provider has no key
    /// ([`ModelError::MissingKey`]: a built-in's, or the `apiKeyEnv` a
    /// providers.json entry names) or is not here
    /// ([`ModelError::UnknownProvider`]: a providers.json entry this host
    /// lacks) is passed over. It may block as `resolve` does.
    ///
    /// ```
    /// use std::collections::HashMap;
    ///
    /// use haest_core::ModelError;
    /// use haest_core::ModelResolver;
    /// use haest_providers::ProviderRegistry;
    ///
    /// // Only an OpenRouter key: haiku is Haiku over OpenRouter.
    /// let keys = HashMap::from([("OPENROUTER_API_KEY".to_string(), "sk-or-...".to_string())]);
    /// let registry = ProviderRegistry::new(keys);
    /// assert_eq!(registry.model_spec_for("haiku", None)?, "openrouter:anthropic/claude-haiku-5.5");
    /// assert_eq!(registry.model_spec_for("anthropic:claude-haiku-5-5", None)?, "anthropic:claude-haiku-5-5");
    /// assert!(matches!(registry.model_spec_for("hiaku", None), Err(ModelError::UnknownModel { .. })));
    /// # Ok::<(), ModelError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ModelError::BadSpec`] for a spec with nothing before its `:`,
    /// [`ModelError::UnknownModel`] for a name that is no alias and no
    /// model id the catalog has (with the ones close to it),
    /// [`ModelError::NoProvider`] when every spec it stands for is passed
    /// over, and any other error a spec's resolve fails with: a provider
    /// whose key the host failed to read is never passed over for the next.
    fn model_spec_for(&self, name: &str, current: Option<&str>) -> Result<String, ModelError> {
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
}

impl ProviderRegistry {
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
