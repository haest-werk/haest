//! What a custom entry resolves to: its key and headers checked, then the
//! options of the provider it names.

use haest_core::KeySource;
use haest_http::__private::{is_header_name, shown_header_name};

use super::CustomProviderConfig;
use crate::{
    anthropic::AnthropicOptions, catalog::Catalog, compat::CompatOptions,
    registry::error::HeaderNameRefused, send::host_is,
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
                name: shown_header_name(name).to_owned(),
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
