//! A [`ProviderRegistry`] made: [`new`](ProviderRegistry::new) and a
//! `with_*` setter for each part.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

#[cfg(doc)]
use haest_core::KeySource;
use haest_core::{KeySourceRef, ProviderRef, remedy::Remedies};
use haest_http::HttpClientRef;

use super::{CustomProviderConfig, CustomProviders, ProviderRegistry, Setup, Shared};
use crate::ModelAliases;
#[cfg(doc)]
use crate::{anthropic::AnthropicProvider, responses::ResponsesProvider};
use crate::{retry::RetryPolicy, routing::RoutingScopes};

impl ProviderRegistry {
    /// The built-ins, their keys asked of `keys` (a closure, a `HashMap`, a
    /// host's own [`KeySource`], or an `Arc` of one),
    /// and no providers.json entries. Every provider it builds sends over the
    /// default client ([`HttpClientRef::default`]: the process's shared
    /// `ReqwestClient`, or without the `reqwest` feature none), retries as the
    /// SDKs do, waits ten minutes for each try's status, sends no routing,
    /// and tells OpenRouter the app is `haest` (`X-Title`) with no URL;
    /// change a part with its `with_*` setter.
    ///
    /// Nothing is built, no key asked for and no client built until a spec is
    /// resolved: a host that brings its own client never pays for the shared one.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use haest_providers::{ProviderRegistry, RetryPolicy, http::HttpClientRef};
    ///
    /// let keys = |name: &str| (name == "OPENROUTER_API_KEY").then(|| "sk-or-...".to_string());
    /// let registry = ProviderRegistry::new(keys)
    ///     .with_http(HttpClientRef::default())
    ///     .with_retry(RetryPolicy::none())
    ///     .with_headers_timeout(Duration::from_secs(60))
    ///     .without_app_title();
    /// ```
    pub fn new(keys: impl Into<KeySourceRef>) -> Self {
        Self {
            setup: Arc::new(Setup {
                keys: keys.into(),
                custom: CustomProviders::new(),
                providers: BTreeMap::new(),
                aliases: ModelAliases::new(),
                shared: Shared::default(),
            }),
            cache: Arc::default(),
        }
    }

    /// This registry with providers.json's entries beside the built-ins (an
    /// entry named like a built-in replaces it), in place of the entries it
    /// had.
    #[must_use]
    pub fn with_custom(mut self, custom: CustomProviders) -> Self {
        self.setup_mut().custom = custom;
        self
    }

    /// This registry with `config` as the custom provider `name`, beside the
    /// entries it has (in place of one of that name): a providers.json entry
    /// written in Rust.
    #[must_use]
    pub fn with_custom_provider(
        mut self,
        name: impl Into<String>,
        config: CustomProviderConfig,
    ) -> Self {
        self.setup_mut().custom.insert(name, config);
        self
    }

    /// This registry resolving `name:<model>` to `provider`, the host's own
    /// [`Provider`](haest_core::Provider) (or a handle to one): it wins over
    /// a providers.json entry and a built-in of that name. The registry
    /// builds nothing for it, so its client, retries and keys are its own.
    ///
    /// ```
    /// use haest_core::testing::ScriptedProvider;
    /// use haest_providers::ProviderRegistry;
    ///
    /// let registry = ProviderRegistry::new(|_: &str| None)
    ///     .with_provider("bedrock", ScriptedProvider::new([]));
    /// let resolved = registry.resolve("bedrock:claude-opus-5-5")?;
    /// assert_eq!(resolved.model(), "claude-opus-5-5");
    /// assert!(registry.names().contains(&"bedrock".to_string()));
    /// # Ok::<(), haest_core::ModelError>(())
    /// ```
    #[must_use]
    pub fn with_provider(
        mut self,
        name: impl Into<String>,
        provider: impl Into<ProviderRef>,
    ) -> Self {
        self.setup_mut()
            .providers
            .insert(name.into(), provider.into());
        self
    }

    /// This registry sending every provider's requests through `http` (the
    /// client itself, or an `Arc` of one the host shares) instead of the
    /// default client.
    #[must_use]
    pub fn with_http(mut self, http: impl Into<HttpClientRef>) -> Self {
        self.shared_mut().http = http.into();
        self
    }

    /// This registry's providers retrying a refused or unanswered request by
    /// `retry`.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.shared_mut().retry = retry;
        self
    }

    /// This registry's providers waiting at most `wait` for each try's status
    /// and headers before it counts as unanswered
    /// ([`AnthropicProvider::with_headers_timeout`]).
    #[must_use]
    pub fn with_headers_timeout(mut self, wait: Duration) -> Self {
        self.shared_mut().headers_timeout = wait;
        self
    }

    /// This registry's providers ending an answer whose started stream
    /// sends nothing for `stall` ([`AnthropicProvider::with_stall_timeout`]).
    /// Default [`STALL_TIMEOUT`](crate::STALL_TIMEOUT); None: none.
    #[must_use]
    pub fn with_stall_timeout(mut self, stall: Option<Duration>) -> Self {
        self.shared_mut().stall_timeout = stall;
        self
    }

    /// This registry's providers sending a call once more at a lower output
    /// cap when the server refuses it with a 402 that says the key can only
    /// afford that many output tokens
    /// ([`CompatProvider::with_max_tokens_clamp`](crate::CompatProvider::with_max_tokens_clamp)).
    /// Off by default: such a 402 is final.
    #[must_use]
    pub fn with_max_tokens_clamp(mut self, clamp: bool) -> Self {
        self.shared_mut().clamp_max_tokens = clamp;
        self
    }

    /// This registry's providers adding the host's `remedies` after a refusal
    /// a setting caused ([`ResponsesProvider::with_remedies`]: OpenAI refusing
    /// the reasoning summary `thinking_display` asks for). None by default.
    #[must_use]
    pub fn with_remedies(mut self, remedies: impl Into<Remedies>) -> Self {
        self.shared_mut().remedies = remedies.into();
        self
    }

    /// The model aliases [`model_spec_for`](haest_core::ModelResolver::model_spec_for)
    /// resolves, and the order it prefers providers in (haest's own aliases
    /// and order by default). The registry holds this handle: an alias set
    /// on a clone of `aliases` later resolves here too.
    #[must_use]
    pub fn with_aliases(mut self, aliases: ModelAliases) -> Self {
        self.setup_mut().aliases = aliases;
        self
    }

    /// OpenRouter provider routing to send
    /// ([`parse_routing`](crate::parse_routing) reads the host's JSON: haest's
    /// `provider_routing` setting). None is sent until this is called; a host
    /// whose gateway routes leaves it off.
    #[must_use]
    pub fn with_routing(mut self, routing: RoutingScopes) -> Self {
        self.shared_mut().routing = Some(routing);
        self
    }

    /// OpenRouter's app attribution `X-Title` (`haest` by default).
    #[must_use]
    pub fn with_app_title(mut self, title: impl Into<String>) -> Self {
        self.shared_mut().app_title = Some(title.into());
        self
    }

    /// No `X-Title` sent to OpenRouter.
    #[must_use]
    pub fn without_app_title(mut self) -> Self {
        self.shared_mut().app_title = None;
        self
    }

    /// OpenRouter's app attribution `HTTP-Referer` (none by default).
    #[must_use]
    pub fn with_app_url(mut self, url: impl Into<String>) -> Self {
        self.shared_mut().app_url = Some(url.into());
        self
    }

    /// The setup to change, and an empty cache: what was built from the old
    /// setup is not this registry's.
    fn setup_mut(&mut self) -> &mut Setup {
        self.cache = Arc::default();
        Arc::make_mut(&mut self.setup)
    }

    fn shared_mut(&mut self) -> &mut Shared {
        &mut self.setup_mut().shared
    }
}
