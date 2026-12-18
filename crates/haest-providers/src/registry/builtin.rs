//! The built-in providers' options: each asks the host's [`KeySource`] for its
//! base URL, then for its key, under the standard variable names. A base URL
//! that cannot be used fails before the key is asked for, so no key command
//! runs for a provider that cannot be used.

use haest_core::{
    __private::{openrouter_base_url, read_key},
    KeySource, ModelError,
    catalog::{OpenRouterEffort, Reasoning},
};

use super::{SetBy, Shared, error::check_base_url};
use crate::{
    anthropic::AnthropicOptions,
    catalog::Catalog,
    compat::{CompatFlavor, CompatOptions},
    responses::ResponsesOptions,
    send::AuthScheme,
};

/// `provider` cannot be used: the host could not read a value it set, for
/// `why`. Fixing that source is the move, not setting another value.
fn unavailable(provider: &str, why: String) -> ModelError {
    ModelError::Unavailable {
        provider: provider.into(),
        source: why.into(),
    }
}

/// The base URL `var`: None when the host has none. One whose source is set
/// but failed makes `provider` unavailable, so the vendor's own URL never
/// stands in for it: a key meant for a gateway never goes to the vendor.
/// So does one [`check_base_url`] refuses, the error naming `var`.
fn base_url(
    keys: &dyn KeySource,
    var: &'static str,
    provider: &str,
) -> Result<Option<String>, ModelError> {
    let url = read_key(keys, var).map_err(|why| unavailable(provider, why))?;
    if let Some(url) = &url {
        check_base_url(provider, url, SetBy::Var(var))?;
    }
    Ok(url)
}

/// The key `key`, or the error that names it.
fn need(keys: &dyn KeySource, key: &str, provider: &str) -> Result<String, ModelError> {
    read_key(keys, key)
        .map_err(|why| unavailable(provider, why))?
        .ok_or_else(|| ModelError::MissingKey {
            provider: provider.into(),
            key: key.into(),
        })
}

/// `anthropic`: the Messages API at `ANTHROPIC_BASE_URL` (else Anthropic's),
/// with the catalog's prices (the API reports no cost). The credential is the
/// first set of `ANTHROPIC_AUTH_TOKEN` (a gateway's bearer token),
/// `CLAUDE_CODE_OAUTH_TOKEN` (a Claude.ai subscription's token) and
/// `ANTHROPIC_API_KEY`: an explicit token wins over an ambient API key.
pub(super) fn anthropic_options(keys: &dyn KeySource) -> Result<AnthropicOptions, ModelError> {
    let base_url = base_url(keys, "ANTHROPIC_BASE_URL", "anthropic")?;
    let (credential, auth_scheme) = anthropic_credential(keys)?;
    let mut opts = AnthropicOptions::new("anthropic", credential);
    opts.auth_scheme = auth_scheme;
    if auth_scheme == AuthScheme::OAuthBearer {
        // Claude Code's own session header, which its OAuth requests carry.
        opts.session_header = Some("x-claude-code-session-id".into());
    }
    opts.base_url = base_url;
    opts.pricing = Catalog::builtin().provider_pricing("anthropic");
    Ok(opts)
}

/// Anthropic's credential and how it authenticates, in Claude Code's order:
/// a gateway's bearer token, a Claude.ai subscription's OAuth token, then
/// an API key. A source that is set but unreadable fails closed, so an API
/// key never stands in for a token the host meant to use.
fn anthropic_credential(keys: &dyn KeySource) -> Result<(String, AuthScheme), ModelError> {
    let bearer =
        read_key(keys, "ANTHROPIC_AUTH_TOKEN").map_err(|why| unavailable("anthropic", why))?;
    if let Some(bearer) = bearer {
        return Ok((bearer, AuthScheme::Bearer));
    }
    let oauth =
        read_key(keys, "CLAUDE_CODE_OAUTH_TOKEN").map_err(|why| unavailable("anthropic", why))?;
    if let Some(oauth) = oauth {
        return Ok((oauth, AuthScheme::OAuthBearer));
    }
    Ok((
        need(keys, "ANTHROPIC_API_KEY", "anthropic")?,
        AuthScheme::ApiKey,
    ))
}

/// `openai`: the Responses API at `OPENAI_BASE_URL` (else OpenAI's), with the
/// key `OPENAI_API_KEY` and the catalog's prices (the API reports no cost).
/// Responses, not Chat Completions: OpenAI refuses function tools +
/// reasoning effort there.
pub(super) fn openai_options(keys: &dyn KeySource) -> Result<ResponsesOptions, ModelError> {
    let base_url = base_url(keys, "OPENAI_BASE_URL", "openai")?;
    let mut opts = ResponsesOptions::new("openai", need(keys, "OPENAI_API_KEY", "openai")?);
    opts.base_url = base_url;
    opts.pricing = Catalog::builtin().provider_pricing("openai");
    Ok(opts)
}

/// `openrouter`: OpenRouter's Chat Completions with the key
/// `OPENROUTER_API_KEY`, and the registry's routing and app attribution.
pub(super) fn openrouter_options(
    keys: &dyn KeySource,
    registry: &Shared,
) -> Result<CompatOptions, ModelError> {
    let base_url = openrouter_base_url(keys).map_err(|why| unavailable("openrouter", why))?;
    check_base_url("openrouter", &base_url, SetBy::Var("OPENROUTER_BASE_URL"))?;
    let key = need(keys, "OPENROUTER_API_KEY", "openrouter")?;
    let mut opts = CompatOptions::new("openrouter", key);
    opts.flavor = CompatFlavor::OpenRouter;
    opts.base_url = Some(base_url);
    if let Some(url) = &registry.app_url {
        opts.headers.push(("HTTP-Referer".into(), url.clone()));
    }
    if let Some(title) = &registry.app_title {
        opts.headers.push(("X-Title".into(), title.clone()));
    }
    opts.routing = registry.routing.clone();
    Ok(opts)
}

/// `paperinstruments`: Chat Completions at `PAPERINSTRUMENTS_BASE_URL` (else
/// `https://api.paperinstruments.com/v1`), with the key
/// `PAPERINSTRUMENTS_API_KEY`, its effort levels and the catalog's prices.
///
/// docs.paperinstruments.com/docs/ultramarine/chat-completions (2026-10-17): top-level
/// `reasoning_effort` low/high/max only, reasoning cannot be disabled, no cost in the reply.
pub(crate) fn paper_instruments_options(keys: &dyn KeySource) -> Result<CompatOptions, ModelError> {
    let base_url = base_url(keys, "PAPERINSTRUMENTS_BASE_URL", "paperinstruments")?
        .unwrap_or_else(|| "https://api.paperinstruments.com/v1".into());
    let key = need(keys, "PAPERINSTRUMENTS_API_KEY", "paperinstruments")?;
    let mut opts = CompatOptions::new("paperinstruments", key);
    opts.base_url = Some(base_url);
    opts.reasoning_effort = Some(
        Reasoning::new([
            OpenRouterEffort::Low,
            OpenRouterEffort::High,
            OpenRouterEffort::Max,
        ])
        .with_mandatory(true),
    );
    opts.pricing = Catalog::builtin().provider_pricing("paperinstruments");
    Ok(opts)
}

/// `mistral`: Chat Completions at `MISTRAL_BASE_URL` (else
/// `https://api.mistral.ai/v1`), with the key `MISTRAL_API_KEY`.
///
/// docs.mistral.ai/openapi.yaml (2026-12-06): the chat request allows no
/// field it does not list and `stream_options` is not listed, hence
/// [`CompatFlavor::Mistral`]. No effort levels are set: the API takes a
/// top-level `reasoning_effort`, but which models accept one is not
/// something the spec says. The reply carries no cost, so the catalog's
/// `mistral:` rows are the prices; a model with no row books no cost. Those
/// rows are unmeasured: see the CHANGELOG entry that added them.
pub(crate) fn mistral_options(keys: &dyn KeySource) -> Result<CompatOptions, ModelError> {
    let base_url = base_url(keys, "MISTRAL_BASE_URL", "mistral")?
        .unwrap_or_else(|| "https://api.mistral.ai/v1".into());
    let key = need(keys, "MISTRAL_API_KEY", "mistral")?;
    let mut opts = CompatOptions::new("mistral", key);
    opts.flavor = CompatFlavor::Mistral;
    opts.base_url = Some(base_url);
    opts.pricing = Catalog::builtin().provider_pricing("mistral");
    Ok(opts)
}
