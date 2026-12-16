//! Neutral messages -> OpenAI Chat Completions params. Pure.
//!
//! Chat Completions is the lingua franca: OpenRouter and every
//! "OpenAI-compatible" server (vLLM, LM Studio, Ollama, z.ai, ...) speak it.
//! Flavor-specific extras (OpenRouter prompt caching + reasoning replay) are
//! applied here and nowhere else.

use haest_core::{
    cache::{CachePlan, CacheTtl},
    catalog::Reasoning,
    messages::{AssistantMessage, Message},
    provider::{Effort, ToolSpec, nearest_accepted_effort},
};
use serde_json::{Map, Value, json};

use super::{
    CompatFlavor,
    cache::{cache_marker, mark_cacheable, openrouter_anthropic},
};
use crate::{
    cache::cache_control,
    openai_media::{CHAT, MISTRAL, Parts, with_tool_media},
    result_text,
    routing::RoutingScopes,
};

/// The media parts of `flavor`'s Chat Completions.
fn media_parts(flavor: CompatFlavor) -> &'static Parts {
    if flavor == CompatFlavor::Mistral {
        &MISTRAL
    } else {
        &CHAT
    }
}

fn assistant_msg(msg: &AssistantMessage, provider_id: &str) -> Value {
    let text = msg.text();
    let calls: Vec<Value> = msg
        .tool_calls()
        .map(|c| {
            json!({
                "id": c.id,
                "type": "function",
                "function": {"name": c.name, "arguments": Value::Object(c.input.clone()).to_string()},
            })
        })
        .collect();
    let mut out = Map::new();
    out.insert("role".into(), json!("assistant"));
    out.insert(
        "content".into(),
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text)
        },
    );
    if !calls.is_empty() {
        out.insert("tool_calls".into(), Value::Array(calls));
    }
    if msg.provider == provider_id {
        out.extend(replayed_reasoning(msg.provider_data.as_ref()));
    }
    Value::Object(out)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Reasoning state the SAME provider wants back: OpenRouter's `reasoning_details`,
/// a DeepSeek-style server's `reasoning_content` (Paper Instruments documents it).
fn replayed_reasoning(data: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(data) = data else { return out };
    if let Some(details) = data.get("reasoning_details").filter(|v| truthy(v)) {
        out.insert("reasoning_details".into(), details.clone());
    }
    if let Some(content) = data
        .get("reasoning_content")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out.insert("reasoning_content".into(), json!(content));
    }
    out
}

/// `system` and `messages` as the Chat Completions `messages` array, the
/// system prompt first.
///
/// An assistant message from the provider named `provider_id` carries its
/// reasoning back (`reasoning_details`, `reasoning_content`); one from any
/// other provider goes as text and tool calls only. A tool result's media,
/// which a `tool` message cannot hold, follows the run of tool results as a
/// user message. A [`Message::ToolChange`] is left out: Chat Completions has
/// no such message (OpenRouter drops one for its Anthropic models, measured),
/// so the request carries the current tools instead.
///
/// On OpenRouter the breakpoints of `cache` go in (a [`CacheTtl`] is the
/// standard plan at that TTL): an `anthropic/` model's on the system prompt,
/// the newest user or tool message and the messages the plan chose, each
/// with its TTL; a `google/` model's on the system prompt and the newest
/// user or tool message only, at five minutes ([`cache_marker`]). A
/// breakpoint goes on a message's last text part, so a chosen assistant
/// message, or one with no text, gets none.
pub(crate) fn to_chat_messages(
    system: &str,
    messages: &[Message],
    flavor: CompatFlavor,
    model: &str,
    cache: impl Into<CachePlan>,
    provider_id: &str,
) -> Vec<Value> {
    let cache = cache.into();
    let marker = |ttl: Option<CacheTtl>| ttl.and_then(|ttl| cache_marker(flavor, model, ttl));
    let mut out = Vec::new();
    let system_content = match marker(cache.system) {
        Some(marker) => json!([{"type": "text", "text": system, "cache_control": marker}]),
        None => json!(system),
    };
    out.push(json!({"role": "system", "content": system_content}));
    // Where each message landed in `out`, for the plan's chosen ones.
    let mut landed = Vec::with_capacity(messages.len());
    let parts = media_parts(flavor);
    // A cached block's text must not move between requests: OpenRouter
    // joins user messages in a row as a list of parts.
    let as_parts = flavor == CompatFlavor::OpenRouter;
    with_tool_media(messages, parts, &mut out, |m, out| {
        let before = out.len();
        match m {
            Message::User(u) => {
                parts.push_user(out, parts.user_content(&u.content, &u.media), as_parts)
            }
            Message::Tool(t) => out.push(
                json!({"role": "tool", "tool_call_id": t.tool_call_id, "content": result_text(t)}),
            ),
            Message::Assistant(a) if a.tool_calls().next().is_some() || !a.text().is_empty() => {
                out.push(assistant_msg(a, provider_id))
            }
            // A tool change is left out: these get the current tools. So is a
            // message of thinking alone (a turn cut off mid-thought): servers
            // refuse an assistant message with neither content nor tool calls.
            Message::Assistant(_) | Message::ToolChange(_) => {}
        }
        // A user message joined to the one before it landed there.
        let sent = out.len() > before || matches!(m, Message::User(_));
        landed.push(sent.then(|| out.len() - 1));
    });
    if openrouter_anthropic(flavor, model) {
        for (index, ttl) in &cache.messages {
            if let Some(Some(at)) = landed.get(*index) {
                mark_cacheable(&mut out[*at], &cache_control(*ttl));
            }
        }
    }
    if let Some(marker) = marker(cache.history) {
        for m in out.iter_mut().skip(1).rev() {
            if mark_cacheable(m, &marker) {
                break;
            }
        }
    }
    out
}

/// `tools` as Chat Completions `function` tools.
pub(crate) fn to_chat_tools(tools: &[ToolSpec]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {"name": t.name, "description": t.description, "parameters": t.parameters},
            })
        })
        .collect()
}

/// Extra body fields per flavor; empty for every flavor but OpenRouter.
///
/// For OpenRouter: `usage: {include: true}` (the cost comes back), `reasoning`
/// for `effort` (`{enabled: false}` for off, `{effort}` otherwise, nothing for
/// None so the model uses its default) and `provider`, what `routing` resolves
/// to for `model` ([`crate::routing`]).
///
/// Every haest level is an OpenRouter level by the same name, so it goes through
/// as is; one a model does not list is accepted, not refused. `off` for a catalog
/// model whose reasoning is mandatory is fitted before it gets here (haest-core `effort`).
pub(crate) fn flavor_extras(
    flavor: CompatFlavor,
    effort: Option<Effort>,
    model: &str,
    routing: Option<&RoutingScopes>,
) -> Map<String, Value> {
    let mut extras = Map::new();
    if flavor != CompatFlavor::OpenRouter {
        return extras;
    }
    extras.insert("usage".into(), json!({"include": true}));
    match effort {
        Some(Effort::Off) => {
            extras.insert("reasoning".into(), json!({"enabled": false}));
        }
        Some(e) => {
            extras.insert("reasoning".into(), json!({"effort": e}));
        }
        None => {}
    }
    // Banned -> `ignore`, favorites -> `order` (crate::routing).
    if let Some(provider) = routing.and_then(|r| r.provider_prefs(model)) {
        extras.insert("provider".into(), json!(provider));
    }
    extras
}

/// The effort dialect of a direct OpenAI-compatible provider: a top-level
/// `reasoning_effort` that takes only the levels the provider lists and 400s on
/// anything else (Paper Instruments: low / high / max, no `medium`, no off).
/// Empty when either is absent or nothing fits.
pub(super) fn reasoning_effort_extras(
    dialect: Option<&Reasoning>,
    effort: Option<Effort>,
) -> Map<String, Value> {
    let level = dialect
        .zip(effort)
        .and_then(|(dialect, effort)| nearest_accepted_effort(effort, dialect));
    level
        .map(|level| ("reasoning_effort".to_string(), json!(level)))
        .into_iter()
        .collect()
}
