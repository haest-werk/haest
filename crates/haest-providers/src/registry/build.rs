//! A provider built for a name: its options, from its providers.json entry
//! or the built-in, and where its base URL was set.

use std::time::Duration;

use haest_core::{KeySource, ProviderRef, error::BoxError, provider::ModelError};
use haest_http::check_endpoint_url;

use super::{
    Dialect, ProviderRegistry, Refused, SetBy, Setup,
    builtin::{anthropic_options, openai_options, openrouter_options},
    paper_instruments_options,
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
        let (http, retry, wait, stall) =
            (o.http.clone(), o.retry, o.headers_timeout, o.stall_timeout);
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
                    .with_headers_timeout(wait),
                stall,
                AnthropicProvider::with_stall_timeout,
            )),
            Options::Compat(o) => ProviderRef::new(stalled(
                CompatProvider::new(*o, http)
                    .with_retry(retry)
                    .with_headers_timeout(wait),
                stall,
                CompatProvider::with_stall_timeout,
            )),
            Options::Responses(o) => ProviderRef::new(stalled(
                ResponsesProvider::new(o, http)
                    .with_retry(retry)
                    .with_headers_timeout(wait)
                    .with_remedies(self.setup.shared.remedies.clone()),
                stall,
                ResponsesProvider::with_stall_timeout,
            )),
        })
    }

    /// `name`'s options, its providers.json entry else the built-in, what
    /// they need asked of `keys`; refused when its base URL cannot be used
    /// ([`check_endpoint_url`]), the error naming where it was set. An
    /// entry's headers and base URL are checked before its key is read, so
    /// no key command runs for an entry that cannot be used; a built-in's
    /// base URL is one of the names asked.
    fn provider_options(&self, name: &str, keys: &dyn KeySource) -> Result<Options, ModelError> {
        let Setup { custom, shared, .. } = &*self.setup;
        let unavailable = |source: BoxError| ModelError::Unavailable {
            provider: name.to_string(),
            source,
        };
        let check_url = |url: Option<&str>, from: SetBy| {
            url.map_or(Ok(()), check_endpoint_url)
                .map_err(|source| unavailable(Refused { from, source }.into()))
        };
        if let Some(entry) = custom.get(name) {
            let cfg = entry.map_err(|problem| unavailable(problem.into()))?;
            let json = custom.is_json(name);
            cfg.check_headers(json)
                .map_err(|refused| unavailable(refused.into()))?;
            check_url(
                cfg.base_url.as_deref(),
                SetBy::entry(json, "baseURL", "base_url"),
            )?;
            if let Some(why) = cfg.unreadable_key(keys) {
                return Err(unavailable(why.into()));
            }
            return Ok(match cfg.dialect {
                Dialect::Anthropic => Options::Anthropic(cfg.anthropic_options(name, keys)),
                Dialect::OpenAi => Options::Compat(Box::new(cfg.compat_options(name, keys))),
            });
        }
        let (options, from) = match name {
            "anthropic" => (
                Options::Anthropic(anthropic_options(keys)?),
                SetBy::Var("ANTHROPIC_BASE_URL"),
            ),
            "openai" => (
                Options::Responses(openai_options(keys)?),
                SetBy::Var("OPENAI_BASE_URL"),
            ),
            "openrouter" => (
                Options::Compat(Box::new(openrouter_options(keys, shared)?)),
                SetBy::Var("OPENROUTER_BASE_URL"),
            ),
            "paperinstruments" => (
                Options::Compat(Box::new(paper_instruments_options(keys)?)),
                SetBy::Var("PAPERINSTRUMENTS_BASE_URL"),
            ),
            _ => {
                return Err(ModelError::UnknownProvider {
                    provider: name.into(),
                    known: self.names(),
                });
            }
        };
        check_url(options.base_url(), from)?;
        Ok(options)
    }
}

/// A provider's options, by the wire dialect it speaks, before it is built.
enum Options {
    Anthropic(AnthropicOptions),
    Compat(Box<CompatOptions>),
    Responses(ResponsesOptions),
}

impl Options {
    /// Where its requests go, when not the dialect's own API.
    fn base_url(&self) -> Option<&str> {
        match self {
            Self::Anthropic(o) => o.base_url(),
            Self::Compat(o) => o.base_url(),
            Self::Responses(o) => o.base_url(),
        }
    }
}
