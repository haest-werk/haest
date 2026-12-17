//! A name (`haiku`, `glm-5.4`) turned into the spec of a provider this
//! registry can use
//! ([`ModelResolver::model_spec_for`]).

use haest_core::provider::{ModelError, ModelResolver, ResolvedModel, parse_model_spec};

use super::{ProviderRegistry, built::Kept};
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
        let found = self.first_usable(name, current, |spec| self.usable(spec).into());
        found.expect("a resolve tells of every spec, so this walk never ends untold")
    }

    /// The spec [`model_spec_for`](Self::model_spec_for) gives, by the same
    /// walk over the same specs, each told from what the registry kept of
    /// its provider's last try: built (or the host's own), or found without
    /// its key (passed over, as a resolve passes it over). A key that
    /// changed since a try is seen only by the next resolve.
    ///
    /// None where that walk fails, and where it reaches a spec whose
    /// provider no resolve has tried yet, or whose last try failed for a
    /// reason other than a missing key (a key command that failed): only a
    /// resolve, which asks for the key, tells. A spec is itself, as
    /// `model_spec_for` gives it.
    fn peek_model_spec(&self, name: &str, current: Option<&str>) -> Option<String> {
        self.first_usable(name, current, |spec| self.usable_kept(spec))?
            .ok()
    }
}

/// What a check says of one spec, as
/// [`first_usable`](ProviderRegistry::first_usable) walks them.
enum Check {
    /// It can be used: the walk ends on it.
    Usable,
    /// Passed over for the next: its provider has no key or is not here.
    Skip(ModelError),
    /// The walk ends failed with this (a key command that failed is never
    /// passed over for the next provider).
    Stop(ModelError),
    /// Only trying its provider tells, and the check does not try it: the
    /// provider was never tried, or its last try failed for a reason other
    /// than a missing key. The walk ends with nothing.
    Untold,
}

impl From<Result<(), ModelError>> for Check {
    fn from(usable: Result<(), ModelError>) -> Self {
        match usable {
            Ok(()) => Self::Usable,
            Err(e @ (ModelError::MissingKey { .. } | ModelError::UnknownProvider { .. })) => {
                Self::Skip(e)
            }
            Err(e) => Self::Stop(e),
        }
    }
}

impl ProviderRegistry {
    /// The first of the specs `name` stands for, best first (the provider
    /// of `current` first where it serves the same model), that `check`
    /// finds [`Usable`](Check::Usable); a spec is itself. None when `check`
    /// says [`Untold`](Check::Untold) first. The one walk `/model` and a
    /// peek both take.
    fn first_usable(
        &self,
        name: &str,
        current: Option<&str>,
        check: impl Fn(&str) -> Check,
    ) -> Option<Result<String, ModelError>> {
        if name.contains(':') {
            return Some(parse_model_spec(name).map(|_| name.to_owned()));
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
            return Some(Err(ModelError::UnknownModel {
                name: name.to_owned(),
                suggestions,
            }));
        };
        let mut tried = Vec::new();
        for spec in specs {
            match check(&spec) {
                Check::Usable => return Some(Ok(spec)),
                Check::Skip(e) => tried.push((spec, e)),
                Check::Stop(e) => return Some(Err(e)),
                Check::Untold => return None,
            }
        }
        Some(Err(ModelError::NoProvider {
            name: name.to_owned(),
            tried,
        }))
    }

    /// Whether `spec` can be used here: it resolves, and its provider has
    /// the key it names ([`keyed`](Self::keyed)).
    fn usable(&self, spec: &str) -> Result<(), ModelError> {
        self.resolve(spec)?;
        let (provider, _) = parse_model_spec(spec)?;
        self.keyed(provider, |env| self.setup.keys.as_ref().key(env).is_some())
    }

    /// [`usable`](Self::usable) told from what the cache keeps of the last
    /// try of `spec`'s provider: no provider built, no key asked. The host's
    /// own providers are never in the cache (a resolve takes them as they
    /// are).
    fn usable_kept(&self, spec: &str) -> Check {
        let provider = match parse_model_spec(spec) {
            Ok((provider, _)) => provider,
            Err(e) => return Check::Stop(e),
        };
        let kept = self.built().get(provider).cloned();
        match kept {
            Some(Kept::Built(b)) => self.keyed(provider, |env| b.had(env)).into(),
            Some(Kept::NoKey(key)) => Check::Skip(ModelError::MissingKey {
                provider: provider.to_owned(),
                key,
            }),
            None if self.setup.providers.contains_key(provider) => Check::Usable,
            None if self.names().iter().any(|n| n == provider) => Check::Untold,
            None => Check::Skip(self.unknown(provider)),
        }
    }

    /// Whether `provider`, which resolves, has the key it names: when it is
    /// a providers.json entry that names one (`apiKeyEnv`), `has` that key.
    /// Such an entry resolves without its key (a local server takes any),
    /// so an entry synced from another machine would otherwise win over a
    /// provider the host does have a key for.
    fn keyed(&self, provider: &str, has: impl FnOnce(&str) -> bool) -> Result<(), ModelError> {
        if self.setup.providers.contains_key(provider) {
            return Ok(());
        }
        let Some(Ok(entry)) = self.setup.custom.get(provider) else {
            return Ok(());
        };
        match (&entry.api_key, &entry.api_key_env) {
            (None, Some(env)) if !has(env) => Err(ModelError::MissingKey {
                provider: provider.to_owned(),
                key: env.clone(),
            }),
            _ => Ok(()),
        }
    }
}
