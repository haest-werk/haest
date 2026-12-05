//! `providers.json`: the custom providers a haest config dir declares.

mod providers;
mod read;

use std::{collections::HashMap, fmt};

use haest_core::{
    KeySource,
    catalog::{CacheFacts, ModelPricing, Reasoning},
};
use haest_http::__private::is_header_name;
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;

pub use providers::{CustomProviders, load_custom_providers};
pub(crate) use read::ENTRY_KEYS;

use super::error::HeaderNameRefused;
use crate::{
    anthropic::AnthropicOptions,
    catalog::Catalog,
    compat::CompatOptions,
    send::{HeaderNames, REDACTED, UrlDebug, host_is},
};

haest_core::word_enum! {
/// The wire dialect of a custom provider: its providers.json `type`. More
/// may come in a minor release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Dialect ("provider type") {
    /// Chat Completions (`"type": "openai"`, or no `type`).
    #[default]
    OpenAi = "openai",
    /// The Messages API (`"type": "anthropic"`).
    Anthropic = "anthropic",
}
}

/// One entry of providers.json:
///
/// ```json
/// { "local": { "type": "openai", "baseURL": "http://localhost:1234/v1", "apiKeyEnv": "LOCAL_KEY",
///     "reasoningEffort": { "efforts": ["low", "high", "max"], "mandatory": true },
///     "pricing": { "my-model": { "input": 0.15, "cachedInput": 0.03, "output": 0.5 } } } }
/// ```
///
/// | Key | Field | Means |
/// |---|---|---|
/// | `type` | [`dialect`](Self::dialect) | `"openai"` (or none) for Chat Completions, `"anthropic"` for the Messages API |
/// | `baseURL` | [`base_url`](Self::base_url) | where the API is |
/// | `apiKey` | [`api_key`](Self::api_key) | the key itself |
/// | `apiKeyEnv` | [`api_key_env`](Self::api_key_env) | the name to ask the host for the key |
/// | `headers` | [`headers`](Self::headers) | an object of headers sent on every request |
/// | `sessionHeader` | [`session_header`](Self::session_header) | the header the conversation's session id goes in, for a gateway that routes by it |
/// | `reasoningEffort` | [`reasoning_effort`](Self::reasoning_effort) | `{ "efforts": [...], "mandatory": bool }` |
/// | `pricing` | [`pricing`](Self::pricing) | `{ "<model id>": { "input", "cachedInput", "output", "cacheWrite"?, "cacheWrite1h"? } }` |
/// | `cache` | [`cache`](Self::cache) | `{ "<model id>": { "minCacheableTokens"?, "ttl1h"?, "prewarmMaxTokens"?, "toolChanges"? } }` |
///
/// A key this table does not list is refused
/// ([`EntryProblem::UnknownKeys`](super::EntryProblem::UnknownKeys), naming each, and the key meant when one
/// is close):
/// read past, a misspelt `baseURL` (`baseUrl`) would send the entry's key
/// and the conversation to the dialect's own API. So is a `baseURL`,
/// `apiKey` or `apiKeyEnv` that is not a string
/// ([`EntryProblem::NotAString`](super::EntryProblem::NotAString)), `null` included: an entry leaves one
/// unset by not having the key. A `sessionHeader`, or a name in `headers`,
/// that HTTP cannot carry (empty, or with a space, a `:` or another
/// character no header name has) fails the provider's resolve, the error
/// naming the key, so no request goes out with it.
///
/// `reasoningEffort` applies to `type: "openai"` only: send a top-level
/// `reasoning_effort`, fitted to the listed levels
/// ([`CompatOptions::with_reasoning_effort`]). Absent = no effort is sent.
/// `sessionHeader` names the header the conversation's session id goes in
/// (the `session_header` field); a server under `opencode.ai` gets
/// `x-opencode-session` without it.
/// `pricing` applies to both types: USD per 1M tokens per model id, for an
/// API that returns no cost (the Messages API never does); a catalog row's
/// `pricing` fills in for a model not listed here. `cacheWrite1h` prices a
/// cache write that lives an hour ([`ModelPricing`]). `cache` says what a
/// model's prompt cache can do ([`CacheFacts`]), in place of the catalog
/// row's for that model: haest checks a request's cache breakpoints
/// against it and keeps a conversation warm only where it says a pre-warm
/// goes out ([`CatalogFacts`](crate::CatalogFacts) answers with both).
///
/// A host builds one in Rust as well, from [`openai`](Self::openai) or
/// [`anthropic`](Self::anthropic) (a server's URL), or `Default` (an entry
/// with no keys: Chat Completions at OpenAI's own API), then a `with_*`
/// setter for each other key it sets, and hands it to
/// [`ProviderRegistry::with_custom_provider`](super::ProviderRegistry::with_custom_provider).
/// It is `#[non_exhaustive]`, so a key it gains later breaks no host: outside
/// this crate it is never a struct literal. Its fields read as they are, and
/// may be set in place (`dialect` on `Default` makes an entry for
/// Anthropic's own API). It deserializes from an entry's JSON as
/// [`from_json`](Self::from_json) reads it.
///
/// Its Debug output shows neither `apiKey` nor a header's value.
///
/// ```
/// use haest_providers::{CustomProviderConfig, Dialect, ProviderRegistry};
///
/// let gateway = CustomProviderConfig::anthropic("https://llm-gateway.example.com")
///     .with_api_key_env("GATEWAY_API_KEY")
///     .with_header("X-Team", "platform");
/// let keys = |name: &str| (name == "GATEWAY_API_KEY").then(|| "gw-key".to_string());
/// assert_eq!(gateway.key(&keys).as_deref(), Some("gw-key"));
///
/// // Anthropic's own API, under a key of its own.
/// let mut direct = CustomProviderConfig::default().with_api_key_env("GATEWAY_API_KEY");
/// direct.dialect = Dialect::Anthropic;
///
/// let registry = ProviderRegistry::new(keys)
///     .with_custom_provider("gateway", gateway)
///     .with_custom_provider("direct", direct);
/// assert!(registry.resolve("gateway:claude-opus-5-5").is_ok());
/// assert!(registry.resolve("direct:claude-opus-5-5").is_ok());
/// ```
#[derive(Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct CustomProviderConfig {
    /// `type`: the wire dialect.
    pub dialect: Dialect,
    /// `baseURL`; None = the dialect's own API (OpenAI's or Anthropic's).
    /// Its path shows in Debug output and errors: a key goes in `apiKey`,
    /// `apiKeyEnv` or `headers`, never in the path.
    ///
    /// One with an `@` past its host fails the provider's resolve
    /// ([`ProviderRegistry::resolve`](super::ProviderRegistry::resolve)): a
    /// password holding an unescaped `/`, `?` or `#` ends the host a URL
    /// parser reads there, so it goes in percent-encoded (`/` as `%2F`). So
    /// does one with no host (`https:///v1`, what an empty `${HOST}` makes).
    pub base_url: Option<String>,
    /// `apiKey`: the key itself, in the file.
    pub api_key: Option<String>,
    /// `apiKeyEnv`: the name the host's [`KeySource`] is asked for when
    /// `api_key` is absent (the haest CLI answers from its environment).
    pub api_key_env: Option<String>,
    /// `headers`; a value that is not a string is skipped. One named like a
    /// default header, in any case, replaces it. A name HTTP cannot carry
    /// fails the provider's resolve.
    pub headers: Vec<(String, String)>,
    /// `sessionHeader`: the header the conversation's session id goes in, for
    /// a gateway that routes by it. None = no such header, except that a
    /// [`base_url`](Self::base_url) under `opencode.ai` gets
    /// `x-opencode-session`, which OpenCode's gateway requires. A name HTTP
    /// cannot carry (empty, or with a space or a `:`) fails the provider's
    /// resolve.
    pub session_header: Option<String>,
    /// `reasoningEffort`: the effort levels the server takes; None sends no effort.
    pub reasoning_effort: Option<Reasoning>,
    /// `pricing`: USD per 1M tokens, by model id (the spec without `name:`).
    pub pricing: HashMap<String, ModelPricing>,
    /// `cache`: what each model's prompt cache can do, by model id.
    pub cache: HashMap<String, CacheFacts>,
}

impl fmt::Debug for CustomProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomProviderConfig")
            .field("dialect", &self.dialect)
            .field("base_url", &self.base_url.as_deref().map(UrlDebug))
            .field("api_key", &self.api_key.as_ref().map(|_| REDACTED))
            .field("api_key_env", &self.api_key_env)
            .field("headers", &HeaderNames(&self.headers))
            .field("session_header", &self.session_header)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("pricing", &self.pricing)
            .field("cache", &self.cache)
            .finish()
    }
}

/// An entry's JSON, read and checked as [`CustomProviderConfig::from_json`]
/// does.
impl<'de> Deserialize<'de> for CustomProviderConfig {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        Self::from_json(&Value::deserialize(de)?).map_err(D::Error::custom)
    }
}

/// What a custom provider sends when it has no key: a local server takes any.
const NO_KEY: &str = "none";

/// The header OpenCode's gateway routes a conversation by (it requires one on
/// every request it serves).
const OPENCODE_SESSION_HEADER: &str = "x-opencode-session";

impl CustomProviderConfig {
    /// A Chat Completions server at `base_url` (`"type": "openai"`).
    pub fn openai(base_url: impl Into<String>) -> Self {
        Self {
            base_url: Some(base_url.into()),
            ..Self::default()
        }
    }

    /// A Messages API server at `base_url` (`"type": "anthropic"`).
    pub fn anthropic(base_url: impl Into<String>) -> Self {
        Self {
            dialect: Dialect::Anthropic,
            ..Self::openai(base_url)
        }
    }

    /// This entry with `apiKey`: the key itself.
    #[must_use]
    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        self.api_key = Some(key.into());
        self
    }

    /// This entry with `apiKeyEnv`: the name the host's [`KeySource`] is
    /// asked for when it has no `apiKey`.
    #[must_use]
    pub fn with_api_key_env(mut self, name: impl Into<String>) -> Self {
        self.api_key_env = Some(name.into());
        self
    }

    /// This entry sending `name: value` on every request (`headers`), after
    /// the headers before it.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// This entry sending the conversation's session id in the header `name`
    /// (`sessionHeader`, [`session_header`](Self::session_header)).
    #[must_use]
    pub fn with_session_header(mut self, name: impl Into<String>) -> Self {
        self.session_header = Some(name.into());
        self
    }

    /// This entry with `reasoningEffort`: the effort levels the server takes.
    #[must_use]
    pub fn with_reasoning_effort(mut self, reasoning: Reasoning) -> Self {
        self.reasoning_effort = Some(reasoning);
        self
    }

    /// This entry with `pricing` added, by model id, over the prices already
    /// set.
    #[must_use]
    pub fn with_pricing(
        mut self,
        pricing: impl IntoIterator<Item = (impl Into<String>, ModelPricing)>,
    ) -> Self {
        let rows = pricing.into_iter().map(|(model, row)| (model.into(), row));
        self.pricing.extend(rows);
        self
    }

    /// This entry with `cache` facts added, by model id, over the ones
    /// already set.
    #[must_use]
    pub fn with_cache(
        mut self,
        cache: impl IntoIterator<Item = (impl Into<String>, CacheFacts)>,
    ) -> Self {
        let rows = cache
            .into_iter()
            .map(|(model, facts)| (model.into(), facts));
        self.cache.extend(rows);
        self
    }

    /// The key this entry sends: `apiKey` itself, else the one the host's
    /// `keys` has under `apiKeyEnv`; None when neither is there (the provider
    /// then sends a placeholder, as a local server takes any key: a custom
    /// provider never fails for want of one).
    ///
    /// `keys` is any key source; one held in a [`KeySourceRef`](haest_core::KeySourceRef) is borrowed
    /// from the handle with `as_ref` (`entry.key(keys.as_ref())`: a
    /// `&KeySourceRef` itself is refused, as the compiler tries the
    /// closure impl of [`KeySource`] on it first).
    pub fn key(&self, keys: &dyn KeySource) -> Option<String> {
        self.api_key
            .clone()
            .or_else(|| self.api_key_env.as_ref().and_then(|k| keys.key(k)))
    }

    /// Why the key `apiKeyEnv` names could not be read although its source
    /// is set (the host's [`why_none`](KeySource::why_none): a command that
    /// failed); None when it was read, or there is nothing to read (`apiKey`
    /// itself, no `apiKeyEnv`, or a variable that is simply unset).
    pub(crate) fn unreadable_key(&self, keys: &dyn KeySource) -> Option<String> {
        if self.api_key.is_some() {
            return None;
        }
        haest_core::__private::read_key(keys, self.api_key_env.as_deref()?).err()
    }

    /// Refuses a header name HTTP cannot carry, `sessionHeader`'s or one in
    /// `headers`, naming where it was set: the providers.json key when the
    /// entry was read from `json`, else the field the host set in Rust.
    pub(crate) fn check_header_names(&self, json: bool) -> Result<(), HeaderNameRefused> {
        let (session, fixed) = if json {
            ("providers.json sessionHeader", "providers.json headers")
        } else {
            (
                "the session_header the host gave it",
                "the headers the host gave it",
            )
        };
        let mut names = (self.session_header.iter().map(|name| (session, name)))
            .chain(self.headers.iter().map(|(name, _)| (fixed, name)));
        match names.find(|(_, name)| !is_header_name(name)) {
            Some((from, name)) => Err(HeaderNameRefused {
                from,
                name: name.clone(),
            }),
            None => Ok(()),
        }
    }

    /// [`key`](Self::key), or the placeholder.
    fn sent_key(&self, keys: &dyn KeySource) -> String {
        self.key(keys).unwrap_or_else(|| NO_KEY.into())
    }

    /// The header a request's session id goes in: `sessionHeader` when the
    /// entry names one, else `x-opencode-session` for a server under
    /// `opencode.ai`, whose gateway requires it. None = no such header.
    fn resolved_session_header(&self) -> Option<String> {
        self.session_header.clone().or_else(|| {
            let base = self.base_url.as_deref()?;
            host_is(base, "opencode.ai").then(|| OPENCODE_SESSION_HEADER.to_owned())
        })
    }

    /// A `type: "anthropic"` entry as the options of the provider `name`: the
    /// entry's URL, key ([`key`](Self::key)), headers and session header. Its
    /// prices are the built-in catalog's for `name:` models, then the entry's
    /// own over them.
    pub(crate) fn anthropic_options(&self, name: &str, keys: &dyn KeySource) -> AnthropicOptions {
        let opts = AnthropicOptions {
            base_url: self.base_url.clone(),
            headers: self.headers.clone(),
            session_header: self.resolved_session_header(),
            pricing: Catalog::builtin().provider_pricing(name),
            ..AnthropicOptions::new(name, self.sent_key(keys))
        };
        opts.with_pricing(self.pricing.clone())
    }

    /// A `type: "openai"` entry as the options of the provider `name`, the
    /// plain body: the entry's URL, key ([`key`](Self::key)), headers, session
    /// header and effort levels. Its prices are the built-in catalog's for
    /// `name:` models, then the entry's own over them.
    pub(crate) fn compat_options(&self, name: &str, keys: &dyn KeySource) -> CompatOptions {
        let opts = CompatOptions {
            base_url: self.base_url.clone(),
            headers: self.headers.clone(),
            session_header: self.resolved_session_header(),
            reasoning_effort: self.reasoning_effort.clone(),
            pricing: Catalog::builtin().provider_pricing(name),
            ..CompatOptions::new(name, self.sent_key(keys))
        };
        opts.with_pricing(self.pricing.clone())
    }
}
