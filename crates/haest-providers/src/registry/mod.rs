//! Resolve a `provider:model` spec to a live provider.
//!
//! Built in: `anthropic`, `openai`, `openrouter`, `mistral`, `paperinstruments` (keys
//! under the standard variable names, asked of the host's [`KeySource`]). Any
//! other name comes from `providers.json` in the haest config dir
//! ([`CustomProviderConfig`]), or is a provider the host built itself
//! ([`ProviderRegistry::with_provider`]). `type` is the wire dialect ("openai" = Chat
//! Completions, "anthropic" = Messages, "openai-responses" = the Responses
//! API, which the built-in `openai` provider speaks too).
//!
//! Everything is handed in: keys come from the host's [`KeySource`],
//! providers.json's entries arrive parsed ([`load_custom_providers`] is the
//! loader's helper), routing arrives parsed. The registry reads no environment
//! and no file.
//!
//! [`KeySource`]: haest_core::KeySource

mod build;
mod built;
mod builtin;
mod custom;
mod error;
mod set;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_auth;
#[cfg(test)]
mod tests_base_url;
#[cfg(test)]
mod tests_cache_facts;
#[cfg(test)]
mod tests_custom;
#[cfg(test)]
mod tests_file;
#[cfg(test)]
mod tests_headers;
#[cfg(test)]
mod tests_nudge;
#[cfg(test)]
mod tests_pricing;
#[cfg(test)]
mod tests_renewed;
#[cfg(test)]
mod tests_responses;
#[cfg(test)]
mod tests_shared;
#[cfg(test)]
mod tests_unreadable;

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

#[cfg(doc)]
use haest_core::KeySource;
use haest_core::{
    KeySourceRef,
    provider::{ModelError, ModelResolver, ProviderRef, ResolvedModel, parse_model_spec},
    remedy::Remedies,
};

use built::{Built, Recording};
pub(crate) use builtin::{mistral_options, paper_instruments_options};
pub use custom::{CustomProviderConfig, CustomProviders, Dialect, load_custom_providers};
use error::SetBy;
pub use error::{EntryProblem, ProvidersFileError, UnknownKey};

use haest_http::HttpClientRef;

use crate::{
    Catalog, ModelAliases, aliases,
    retry::RetryPolicy,
    routing::RoutingScopes,
    send::{HEADERS_TIMEOUT, STALL_TIMEOUT},
    spelling,
};

const BUILTIN: [&str; 5] = [
    "anthropic",
    "openai",
    "openrouter",
    "mistral",
    "paperinstruments",
];

/// What every provider a [`ProviderRegistry`] builds shares: the HTTP client,
/// the retry policy, the headers and stall timeouts, the output cap clamp,
/// the host's remedies and
/// OpenRouter's extras. Set and read on the registry.
#[derive(Debug, Clone)]
pub(crate) struct Shared {
    http: HttpClientRef,
    retry: RetryPolicy,
    headers_timeout: Duration,
    stall_timeout: Option<Duration>,
    clamp_max_tokens: bool,
    remedies: Remedies,
    pub(crate) routing: Option<RoutingScopes>,
    pub(crate) app_title: Option<String>,
    pub(crate) app_url: Option<String>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            http: HttpClientRef::default(),
            retry: RetryPolicy::default(),
            headers_timeout: HEADERS_TIMEOUT,
            stall_timeout: Some(STALL_TIMEOUT),
            clamp_max_tokens: false,
            remedies: Remedies::default(),
            routing: None,
            app_title: Some("haest".into()),
            app_url: None,
        }
    }
}

/// Turns a `provider:model` spec into a live provider: the built-ins and the
/// providers.json entries it was handed.
///
/// [`resolve`](Self::resolve) turns a spec into the provider and its model
/// id; it is also haest-core's [`ModelResolver`], what the agent loop asks
/// for a model, so the registry goes into `AgentDeps` as it is. A provider is
/// built on its name's first resolve and kept: later specs with that name
/// share it while the key source answers what it did for every name the
/// build asked (its key, its base URL). When one answers differently (a key
/// the host renewed), the next resolve builds the provider again; the loop
/// resolves before every model call, so the next call sends the new key. A
/// name that fails is tried again on the next resolve. The key source is
/// asked with nothing locked, so a slow one holds up only the name it is
/// asked for.
///
/// Cloning is cheap, and the clones share what was built: one registry
/// serves every agent of a conversation. A `with_*` setter gives the registry
/// it returns a cache of its own.
///
/// Resolving sends nothing. The provider name is everything before the first
/// `:`; the model id is the rest, colons and slashes included.
///
/// # Examples
///
/// ```
/// use std::collections::HashMap;
///
/// use haest_core::{ModelError, error::BoxError};
/// use haest_providers::{CustomProviders, ProviderRegistry};
///
/// # fn main() -> Result<(), BoxError> {
/// let keys = HashMap::from([("ANTHROPIC_API_KEY".to_string(), "sk-ant-...".to_string())]);
/// let custom: CustomProviders = serde_json::from_str(
///     r#"{"local": {"type": "openai", "baseURL": "http://localhost:1234/v1"}}"#,
/// )?;
/// let registry = ProviderRegistry::new(keys).with_custom(custom);
///
/// let opus = registry.resolve("anthropic:claude-opus-5-5")?;
/// assert_eq!((opus.provider().id(), opus.model()), ("anthropic", "claude-opus-5-5"));
/// assert_eq!(registry.resolve("local:qwen3-coder")?.provider().id(), "local");
///
/// // No OPENROUTER_API_KEY: the error names it.
/// assert!(matches!(
///     registry.resolve("openrouter:z-ai/glm-5.3"),
///     Err(ModelError::MissingKey { key, .. }) if key == "OPENROUTER_API_KEY"
/// ));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct ProviderRegistry {
    setup: Arc<Setup>,
    /// What has been built, by provider name; shared by the clones.
    cache: Arc<Mutex<HashMap<String, Arc<Built>>>>,
}

/// What a [`ProviderRegistry`] builds from.
#[derive(Clone)]
struct Setup {
    keys: KeySourceRef,
    custom: CustomProviders,
    /// The host's own providers, built already, by name.
    providers: BTreeMap<String, ProviderRef>,
    aliases: ModelAliases,
    shared: Shared,
}

impl ProviderRegistry {
    /// The provider and model id for `spec` (`openrouter:z-ai/glm-5` -> the
    /// openrouter provider, `z-ai/glm-5`), the provider built on its name's
    /// first resolve and kept.
    ///
    /// It may block while the key source fetches a key
    /// ([`KeySource::key`] may: haest-config's
    /// `Keys` runs a command, within a timeout); asked from async code, it
    /// holds that task's thread meanwhile.
    ///
    /// # Errors
    ///
    /// [`ModelError::BadSpec`] or [`ModelError::UnknownProvider`] for a spec
    /// it cannot place, [`ModelError::MissingKey`] when a built-in's key is
    /// missing from the key source, and [`ModelError::Unavailable`] when:
    ///
    /// - the providers.json entry cannot be used (the [`EntryProblem`] its
    ///   source);
    /// - a value whose source the host set could not be read (its
    ///   [`why_none`](KeySource::why_none), a key command that failed): a
    ///   built-in's key or `*_BASE_URL`, or a custom entry's `apiKeyEnv`.
    ///   The error's source is the host's reason;
    /// - a custom entry, read from providers.json or built by the host in
    ///   Rust, has a header HTTP cannot carry: its `sessionHeader`'s name
    ///   or a name in its `headers` that is empty or holds a character no
    ///   header name has (a space, a `:`, a delimiter such as `(`, `/` or
    ///   `=`, a control character, a letter past ASCII), or a value in its
    ///   `headers` with a control character other than tab (a line
    ///   break). The error's source names where it was set
    ///   (`providers.json headers`, or the `headers` the host gave it) and
    ///   the header, never a value;
    /// - or the provider's base URL (a built-in's `*_BASE_URL`, an entry's
    ///   `baseURL`) has an `@` past its host or no host: a password with an
    ///   unescaped `/`, `?` or `#` reads to a URL parser as another host,
    ///   and so does the first part of the path of a URL with no host. That
    ///   error's source names where the URL was set (`ANTHROPIC_BASE_URL`,
    ///   `providers.json baseURL`, or the `base_url` of an entry the host
    ///   built in Rust), and its source is haest-http's
    ///   [`EndpointUrlError`](haest_http::EndpointUrlError).
    ///
    /// Every provider's base URL, and a custom entry's headers, are checked
    /// before its key is read, so no key is asked of the key source for a
    /// provider that cannot be used.
    pub fn resolve(&self, spec: &str) -> Result<ResolvedModel, ModelError> {
        let (name, model) = parse_model_spec(spec)?;
        if let Some(p) = self.setup.providers.get(name) {
            return Ok(ResolvedModel::new(p.clone(), model));
        }
        // The key source is asked with the lock released: it may take its
        // time (a command renewing a key), and only this name waits for it.
        let keys = self.setup.keys.as_ref();
        let kept = self.built().get(name).cloned();
        if let Some(b) = kept.as_ref().filter(|b| b.current(keys)) {
            return Ok(ResolvedModel::new(b.provider.clone(), model));
        }
        let recording = Recording::new(keys);
        let provider = self.build(name, &recording)?;
        let built = Arc::new(recording.built(provider));
        // Two resolves of one name may both build: the first kept is the one
        // every spec shares, and one kept since this resolve looked is newer.
        let mut map = self.built();
        let provider = match map.get(name) {
            Some(b) if kept.as_ref().is_none_or(|k| !Arc::ptr_eq(k, b)) => b.provider.clone(),
            _ => {
                let provider = built.provider.clone();
                map.insert(name.to_string(), built);
                provider
            }
        };
        Ok(ResolvedModel::new(provider, model))
    }

    /// Every provider name a spec may use, each once: the built-ins, then the
    /// other providers.json entries in name order, then the host's other
    /// providers in name order. A name that replaces another keeps its place.
    pub fn names(&self) -> Vec<String> {
        let Setup {
            custom, providers, ..
        } = &*self.setup;
        let custom = custom.names().filter(|k| !BUILTIN.contains(k));
        let own = providers
            .keys()
            .map(String::as_str)
            .filter(|k| !BUILTIN.contains(k) && !self.setup.custom.contains(k));
        BUILTIN
            .into_iter()
            .chain(custom)
            .chain(own)
            .map(str::to_string)
            .collect()
    }

    /// What has been built. Nothing panics while holding it, so a poisoned
    /// lock still holds a whole map.
    fn built(&self) -> MutexGuard<'_, HashMap<String, Arc<Built>>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The names it resolves, what it builds with and what it has built; never
/// an entry's JSON (an `apiKey` may be in it).
impl fmt::Debug for ProviderRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut built: Vec<String> = self.built().keys().cloned().collect();
        built.sort();
        f.debug_struct("ProviderRegistry")
            .field("names", &self.names())
            .field("shared", &self.setup.shared)
            .field("built", &built)
            .finish_non_exhaustive()
    }
}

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
    /// ([`ModelError::MissingKey`]) or is not here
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
            match self.resolve(&spec) {
                Ok(_) => return Ok(spec),
                Err(ModelError::MissingKey { key, .. }) => {
                    tried.push(format!("{spec}: needs {key}"))
                }
                Err(ModelError::UnknownProvider { provider, .. }) => {
                    tried.push(format!("{spec}: no provider \"{provider}\" is configured"));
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
