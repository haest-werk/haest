//! The prompt cache over Chat Completions: which models take an explicit
//! breakpoint and where it goes, which cache by themselves, and the keys a
//! server routes or partitions its cache by. Pure.

use haest_core::{
    cache::CacheTtl,
    provider::{Effort, ProviderRequest},
};
use serde_json::{Map, Value, json};

use super::{CompatFlavor, CompatOptions};
use crate::{anthropic::uses_budget_thinking, cache::cache_control, send::is_openai_api};

/// An Anthropic model on OpenRouter: it takes `cache_control` with a TTL,
/// and on a function tool too, and a cache pre-warm.
pub(super) fn openrouter_anthropic(flavor: CompatFlavor, model: &str) -> bool {
    flavor == CompatFlavor::OpenRouter && model.starts_with("anthropic/")
}

/// Whether OpenRouter's Anthropic `model` (`anthropic/claude-sonnet-4.5`,
/// a `:batch` variant too) thinks on a token budget at an `effort` above
/// off: the Claude models before adaptive thinking, the same ones
/// Anthropic's own API sends a budget for ([`uses_budget_thinking`] on the
/// id with its dots as dashes). OpenRouter derives that budget from
/// `max_tokens` and leaves the thinking out when the cap is too small for
/// it, so a pre-warm capped at one token renders another prompt than the
/// real requests do.
pub(super) fn openrouter_budget_thinking(model: &str, effort: Option<Effort>) -> bool {
    let thinks = effort.is_some_and(|e| e != Effort::Off);
    let id = model.strip_prefix("anthropic/").unwrap_or(model);
    let id = id.split_once(':').map_or(id, |(id, _)| id);
    thinks && uses_budget_thinking(&id.replace('.', "-"))
}

/// The `cache_control` a breakpoint for `model` carries, or None where the
/// model caches by itself. OpenRouter passes it through to the providers
/// that need explicit breakpoints: Anthropic's, with `ttl` (OpenRouter
/// documents `5m` and `1h` for them), and Google's, at the default.
pub(super) fn cache_marker(flavor: CompatFlavor, model: &str, ttl: CacheTtl) -> Option<Value> {
    if openrouter_anthropic(flavor, model) {
        Some(cache_control(ttl))
    } else if flavor == CompatFlavor::OpenRouter && model.starts_with("google/") {
        Some(cache_control(CacheTtl::FiveMinutes))
    } else {
        None
    }
}

/// Whether `model` is taken to cache by itself where `opts` send, for at
/// least five minutes: every model on OpenAI's own API ([`openai_own`]),
/// and on OpenRouter one that takes no breakpoint ([`cache_marker`]), but
/// not a Qwen one, which caches only what a breakpoint marks. Taken, not
/// known: OpenRouter does not say which of its providers cache by
/// themselves, nor for how long. Erring towards true asks a resume to wake a
/// member whose cache may be cold; erring the other way would let it read a
/// cold history at full price unasked. Another server's caching is not
/// known.
pub(super) fn caches_by_itself(opts: &CompatOptions, model: &str) -> bool {
    let flavor = opts.flavor;
    openai_own(opts)
        || (flavor == CompatFlavor::OpenRouter
            && cache_marker(flavor, model, CacheTtl::FiveMinutes).is_none()
            && !model.starts_with("qwen/"))
}

/// Whether `opts` send to OpenAI's own API ([`is_openai_api`]): the one
/// check for what only it takes and does.
pub(super) fn openai_own(opts: &CompatOptions) -> bool {
    opts.flavor != CompatFlavor::OpenRouter && is_openai_api(opts.base_url())
}

/// The last of `tools` (the function tools, before any server tool) with a
/// breakpoint that lives `ttl`, for an Anthropic model on OpenRouter: the
/// tool list then reads from the cache when the system prompt changes but
/// the tools do not, as on Anthropic's own API. None: no breakpoint.
pub(super) fn mark_last_tool(
    tools: &mut [Value],
    flavor: CompatFlavor,
    model: &str,
    ttl: Option<CacheTtl>,
) {
    if let (Some(last), Some(ttl)) = (tools.last_mut(), ttl)
        && openrouter_anthropic(flavor, model)
    {
        last["cache_control"] = cache_control(ttl);
    }
}

/// `m` with `marker` on its last text part, when it is a user or tool
/// message that has one (a string content becomes one text part); whether
/// it took it.
pub(super) fn mark_cacheable(m: &mut Value, marker: &Value) -> bool {
    let role = m.get("role").and_then(Value::as_str);
    if role != Some("user") && role != Some("tool") {
        return false;
    }
    match m.get_mut("content") {
        Some(Value::String(text)) => {
            let text = std::mem::take(text);
            m["content"] = json!([{"type": "text", "text": text, "cache_control": marker}]);
            true
        }
        Some(Value::Array(parts)) => {
            let last_text = parts
                .iter_mut()
                .rev()
                .find(|p| p.get("type").and_then(Value::as_str) == Some("text"));
            match last_text {
                Some(part) => {
                    part["cache_control"] = marker.clone();
                    true
                }
                None => false,
            }
        }
        _ => false,
    }
}

/// OpenRouter's documented limit on a `session_id`.
const SESSION_ID_MAX: usize = 256;

/// The request's two keys as the server named by `opts` takes them: on
/// OpenRouter the agent's routing key
/// ([`ProviderRequest::agent_routing_key`]) as `session_id` (its sticky
/// routing, at most 256 characters; a longer key is not sent), on OpenAI's
/// own API the plan's `partition_key` as `prompt_cache_key`. Nothing for any
/// other server, which may refuse a field it does not know.
pub(super) fn key_extras(opts: &CompatOptions, req: &ProviderRequest) -> Map<String, Value> {
    let mut extras = Map::new();
    match (
        opts.flavor,
        &req.agent_routing_key(),
        &req.cache.partition_key,
    ) {
        (CompatFlavor::OpenRouter, Some(key), _) if key.chars().count() <= SESSION_ID_MAX => {
            extras.insert("session_id".into(), json!(key));
        }
        (CompatFlavor::OpenRouter, _, _) => {}
        (_, _, Some(key)) if openai_own(opts) => {
            extras.insert("prompt_cache_key".into(), json!(key));
        }
        _ => {}
    }
    extras
}
