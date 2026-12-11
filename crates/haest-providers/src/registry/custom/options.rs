//! What a custom entry resolves to: its key and headers checked, then the
//! options of the provider it names.

use haest_core::KeySource;
use haest_http::__private::{HeaderRefused, check_header_name, check_headers};

use super::CustomProviderConfig;
use crate::{
    anthropic::AnthropicOptions,
    catalog::Catalog,
    compat::{CompatFlavor, CompatOptions},
    registry::error::{Refused, SetBy},
    responses::ResponsesOptions,
    send::{Endpoint, host_is},
};

/// What a custom provider sends when it has no key: a local server takes any.
const NO_KEY: &str = "none";

/// The header OpenCode's gateway routes a conversation by (it requires one on
/// every request it serves).
const OPENCODE_SESSION_HEADER: &str = "x-opencode-session";

impl CustomProviderConfig {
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

    /// Refuses a header HTTP cannot carry: `sessionHeader`'s name (its
    /// value is each request's routing key), or a name or a value in
    /// `headers`. The error names where it was set (the providers.json key
    /// when the entry was read from `json`, else the field the host set in
    /// Rust) and the header, never a value.
    pub(in crate::registry) fn check_headers(
        &self,
        json: bool,
    ) -> Result<(), Refused<HeaderRefused>> {
        let refused = |key, field| {
            let from = SetBy::entry(json, key, field);
            move |source| Refused { from, source }
        };
        if let Some(name) = &self.session_header {
            check_header_name(name).map_err(refused("sessionHeader", "session_header"))?;
        }
        check_headers(&self.headers).map_err(refused("headers", "headers"))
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

    /// What every dialect's options take from this entry, as the provider
    /// `name`: its URL, headers and session header, and its prices: the
    /// built-in catalog's for `name:` models, then the entry's own over them.
    fn endpoint(&self, name: &str) -> Endpoint {
        let mut pricing = Catalog::builtin().provider_pricing(name);
        pricing.extend(self.pricing.clone());
        Endpoint {
            base_url: self.base_url.clone(),
            headers: self.headers.clone(),
            session_header: self.resolved_session_header(),
            pricing,
        }
    }

    /// A `type: "anthropic"` entry as the options of the provider `name`: its
    /// key ([`key`](Self::key)) and [`endpoint`](Self::endpoint).
    pub(crate) fn anthropic_options(&self, name: &str, keys: &dyn KeySource) -> AnthropicOptions {
        AnthropicOptions::new(name, self.sent_key(keys)).with_endpoint(self.endpoint(name))
    }

    /// A `type: "openai"` entry as the options of the provider `name`: its
    /// key, [`endpoint`](Self::endpoint) and effort levels, the plain body
    /// (Mistral's under `mistral.ai`).
    pub(crate) fn compat_options(&self, name: &str, keys: &dyn KeySource) -> CompatOptions {
        let mistral = (self.base_url.as_deref()).is_some_and(|base| host_is(base, "mistral.ai"));
        let flavor = if mistral {
            CompatFlavor::Mistral
        } else {
            CompatFlavor::Generic
        };
        let opts = CompatOptions {
            flavor,
            reasoning_effort: self.reasoning_effort.clone(),
            ..CompatOptions::new(name, self.sent_key(keys))
        };
        opts.with_endpoint(self.endpoint(name))
    }

    /// A `type: "openai-responses"` entry as the options of the provider
    /// `name`: its key and [`endpoint`](Self::endpoint).
    pub(crate) fn responses_options(&self, name: &str, keys: &dyn KeySource) -> ResponsesOptions {
        ResponsesOptions::new(name, self.sent_key(keys)).with_endpoint(self.endpoint(name))
    }
}
