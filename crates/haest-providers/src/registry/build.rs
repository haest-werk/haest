//! A provider built for a name: its options, from its providers.json entry
//! or the built-in, and where its base URL was set.

use std::time::Duration;

use haest_core::{KeySource, ProviderRef, error::BoxError, provider::ModelError};

use super::{
    Dialect, ProviderRegistry, SetBy, Setup,
    builtin::{anthropic_options, openai_options, openrouter_options},
    error::check_base_url,
    mistral_options, paper_instruments_options,
};
use crate::{
    anthropic::{AnthropicOptions, AnthropicProvider},
    compat::{CompatOptions, CompatProvider},
    responses::{ResponsesOptions, ResponsesProvider},
};

impl ProviderRegistry {
    /// `name`'s provider, its key and base URL asked of `keys`.
    pub(super) fn build(
        &self,
        name: &str,
        keys: &dyn KeySource,
    ) -> Result<ProviderRef, ModelError> {
        let o = &self.setup.shared;
        let (http, retry, wait, stall, clamp) = (
            o.http.clone(),
            o.retry,
            o.headers_timeout,
            o.stall_timeout,
            o.clamp_max_tokens,
        );
        let options = self.provider_options(name, keys)?;
        // `with` applied when `stall` is set: each dialect is its own type.
        fn stalled<P>(p: P, stall: Option<Duration>, with: fn(P, Duration) -> P) -> P {
            match stall {
                Some(s) => with(p, s),
                None => p,
            }
        }
        Ok(match options {
            Options::Anthropic(o) => ProviderRef::new(stalled(
                AnthropicProvider::new(o, http)
                    .with_retry(retry)
                    .with_max_tokens_clamp(clamp)
                    .with_headers_timeout(wait),
                stall,
                AnthropicProvider::with_stall_timeout,
            )),
            Options::Compat(o) => ProviderRef::new(stalled(
                CompatProvider::new(*o, http)
                    .with_retry(retry)
                    .with_max_tokens_clamp(clamp)
                    .with_headers_timeout(wait),
                stall,
                CompatProvider::with_stall_timeout,
            )),
            Options::Responses(o) => ProviderRef::new(stalled(
                ResponsesProvider::new(o, http)
                    .with_retry(retry)
                    .with_max_tokens_clamp(clamp)
                    .with_headers_timeout(wait)
                    .with_remedies(self.setup.shared.remedies.clone()),
                stall,
                ResponsesProvider::with_stall_timeout,
            )),
        })
    }

    /// `name`'s options, its providers.json entry else the built-in, what
    /// they need asked of `keys`; refused when its base URL cannot be used
    /// ([`check_base_url`]), the error naming where it was set. An entry's
    /// headers and base URL, and a built-in's base URL, are checked before
    /// the key is read, so no key command runs for a provider that cannot
    /// be used.
    fn provider_options(&self, name: &str, keys: &dyn KeySource) -> Result<Options, ModelError> {
        let Setup { custom, shared, .. } = &*self.setup;
        let unavailable = |source: BoxError| ModelError::Unavailable {
            provider: name.to_string(),
            source,
        };
        if let Some(entry) = custom.get(name) {
            let cfg = entry.map_err(|problem| unavailable(problem.into()))?;
            let json = custom.is_json(name);
            cfg.check_headers(json)
                .map_err(|refused| unavailable(refused.into()))?;
            if let Some(url) = &cfg.base_url {
                check_base_url(name, url, SetBy::entry(json, "baseURL", "base_url"))?;
            }
            if let Some(why) = cfg.unreadable_key(keys) {
                return Err(unavailable(why.into()));
            }
            return Ok(match cfg.dialect {
                Dialect::Anthropic => Options::Anthropic(cfg.anthropic_options(name, keys)),
                Dialect::OpenAi => Options::Compat(Box::new(cfg.compat_options(name, keys))),
            });
        }
        Ok(match name {
            "anthropic" => Options::Anthropic(anthropic_options(keys)?),
            "openai" => Options::Responses(openai_options(keys)?),
            "openrouter" => Options::Compat(Box::new(openrouter_options(keys, shared)?)),
            "mistral" => Options::Compat(Box::new(mistral_options(keys)?)),
            "paperinstruments" => Options::Compat(Box::new(paper_instruments_options(keys)?)),
            _ => {
                return Err(ModelError::UnknownProvider {
                    provider: name.into(),
                    known: self.names(),
                });
            }
        })
    }
}

/// A provider's options, by the wire dialect it speaks, before it is built.
enum Options {
    Anthropic(AnthropicOptions),
    Compat(Box<CompatOptions>),
    Responses(ResponsesOptions),
}
