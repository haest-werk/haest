//! Neutral messages -> OpenAI Responses API params. Pure.
//!
//! OpenAI refuses function tools + reasoning effort together on Chat Completions
//! for its newer models, so the `openai` provider speaks Responses. We run it
//! stateless (`store: false`): every request carries the full history, and the
//! model's reasoning survives between turns only as `encrypted_content`, which we
//! keep in the thinking part's `signature` and replay to the SAME provider.

use haest_core::{
    messages::{AssistantMessage, AssistantPart, Message, TextPhase},
    provider::{Effort, ProviderRequest, ThinkingDisplay, ToolSpec},
};
use serde_json::{Map, Value, json};

use super::ResponsesOptions;
use crate::{
    openai_media::{RESPONSES, with_tool_media},
    result_text,
    send::is_openai_api,
};

/// gpt-5.5 accepts none|low|medium|high|xhigh ('max' and 'minimal' are 400s), so ours clamp onto those.
fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Off => "none",
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Xhigh | Effort::Max => "xhigh",
        // A level added later: high until it is named here.
        _ => "high",
    }
}

/// Whether a request at `effort` asks for a reasoning summary: only when
/// `display` asks for the thinking text and there is reasoning to summarize
/// (an effort above `off`). OpenAI refuses a summary to an organization it
/// has not verified (bug B3).
pub(crate) fn asks_for_summary(effort: Option<Effort>, display: ThinkingDisplay) -> bool {
    display == ThinkingDisplay::Summarized && effort.is_some_and(|e| e != Effort::Off)
}

/// The `reasoning` field for `effort`: OpenAI's level (`off` is `none`,
/// `xhigh` and `max` are both `xhigh`), and `summary: "auto"` when
/// [`asks_for_summary`]. None effort sends no `reasoning` at all:
/// non-reasoning models reject the key.
pub(crate) fn reasoning_params(effort: Option<Effort>, display: ThinkingDisplay) -> Option<Value> {
    let mut reasoning = json!({"effort": effort_name(effort?)});
    if asks_for_summary(effort, display) {
        reasoning["summary"] = json!("auto");
    }
    Some(reasoning)
}

fn to_responses_tools(tools: &[ToolSpec]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "name": t.name,
                "description": t.description,
                "parameters": t.parameters,
                "strict": false,
            })
        })
        .collect()
}

/// Whether `model`, served by the provider `provider_id`, refuses a
/// commentary item replayed while a call of the same answer waits for its
/// output, as Meta's Muse models do, directly or through a gateway. The test
/// is OpenCode's (`rejectsPendingCommentary`): the provider `meta`, or a
/// model id with a `/`-separated segment that starts `muse-`, in any case.
fn refuses_pending_commentary(provider_id: &str, model: &str) -> bool {
    provider_id == "meta"
        || model.split('/').any(|segment| {
            segment
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("muse-"))
        })
}

/// The `phase` a text goes back with: the one it was stored with, else one
/// from its place in the answer (`calls`: the answer has a call; `called`:
/// one came before this text). Before the answer's first call a text is
/// commentary, in an answer that calls nothing it is the final answer,
/// after a call it says none. A commentary after a call goes without its
/// phase when `pending_commentary_refused`.
///
/// Why derive one: every text from before haest kept phases, or from
/// another provider (Anthropic, Chat Completions), has none. Measured with
/// evals/replay on muse-ember-1.1-free over the Responses API, such
/// unlabelled history made it stop on a progress note at 30% of the push
/// points tried, history labelled this way at 3% (T135). Not to avoid a
/// refusal: Meta's documentation says Muse refuses an assistant text with
/// no phase, but OpenCode's Go gateway answered 200 to one, in the short
/// and the long item form, before a call and its output.
fn sent_phase(
    stored: Option<TextPhase>,
    calls: bool,
    called: bool,
    pending_commentary_refused: bool,
) -> Option<TextPhase> {
    let placed = match (calls, called) {
        (false, _) => Some(TextPhase::FinalAnswer),
        (true, false) => Some(TextPhase::Commentary),
        (true, true) => None,
    };
    let pending = called && pending_commentary_refused;
    stored
        .or(placed)
        .filter(|p| !(pending && *p == TextPhase::Commentary))
}

/// Parts keep their stream order: a reasoning item must precede the item it
/// produced. A text goes with its [`sent_phase`].
fn assistant_items(
    msg: &AssistantMessage,
    provider_id: &str,
    pending_commentary_refused: bool,
    out: &mut Vec<Value>,
) {
    let replay = msg.provider == provider_id;
    let calls = msg.tool_calls().next().is_some();
    let mut called = false;
    for part in &msg.content {
        match part {
            AssistantPart::Thinking {
                thinking,
                signature,
                ..
            } => {
                let Some(sig) = signature.as_deref().filter(|s| replay && !s.is_empty()) else {
                    continue;
                };
                let summary = if thinking.is_empty() {
                    json!([])
                } else {
                    json!([{"type": "summary_text", "text": thinking}])
                };
                out.push(
                    json!({"type": "reasoning", "summary": summary, "encrypted_content": sig}),
                );
            }
            AssistantPart::Text { text, phase, .. } if !text.is_empty() => {
                let mut item = json!({"role": "assistant", "content": text});
                if let Some(phase) = sent_phase(*phase, calls, called, pending_commentary_refused) {
                    item["phase"] = json!(phase.as_str());
                }
                out.push(item);
            }
            AssistantPart::ToolCall(c) => {
                called = true;
                out.push(json!({
                    "type": "function_call",
                    "call_id": c.id,
                    "name": c.name,
                    "arguments": Value::Object(c.input.clone()).to_string(),
                }));
            }
            // A kind of part the Responses API has no item for is not replayed.
            _ => {}
        }
    }
}

/// `messages` as the Responses API's `input` items, in order.
///
/// Reasoning replays, as its encrypted content, only from a message whose
/// provider is `provider_id`. Each text goes with a phase ([`sent_phase`]:
/// its own, else one from its place) on the easy input item, which takes
/// one, except a commentary after a call of the same answer to a model that
/// refuses one ([`refuses_pending_commentary`]).
/// A tool's media rides a user item after the run of
/// function_call_outputs (same rule as Chat Completions). A
/// [`Message::ToolChange`] is left out: the request carries the current tools.
pub(crate) fn to_responses_input(
    messages: &[Message],
    provider_id: &str,
    model: &str,
) -> Vec<Value> {
    let refused = refuses_pending_commentary(provider_id, model);
    let mut out = Vec::new();
    with_tool_media(messages, &RESPONSES, &mut out, |m, out| {
        match m {
        Message::User(u) => out.push(
            json!({"role": "user", "content": RESPONSES.user_content(&u.content, &u.media)}),
        ),
        Message::Tool(t) => out.push(
            json!({"type": "function_call_output", "call_id": t.tool_call_id, "output": result_text(t)}),
        ),
        Message::Assistant(a) => assistant_items(a, provider_id, refused, out),
        // The request carries the current tools instead.
        Message::ToolChange(_) => {}
    }
    });
    out
}

/// The streaming request body for `req`, as a [`ResponsesProvider`](super::ResponsesProvider)
/// with `opts` sends it.
///
/// `model`, the system prompt as `instructions`, the messages as `input`
/// ([`to_responses_input`]), the tools when there are any,
/// `max_output_tokens` when `req.max_tokens` is above 0, `reasoning` for the
/// effort and the thinking display ([`reasoning_params`]), `store: false` with the encrypted
/// reasoning included, so the next request can replay it, and the partition
/// key as `prompt_cache_key` when `opts` reach OpenAI's own API
/// ([`is_openai_api`]). The request's `routing_key` is dropped from the body:
/// the API's one key partitions the cache, and a key per conversation would
/// keep one conversation from reading what another cached.
pub(crate) fn build_responses_body(opts: &ResponsesOptions, req: &ProviderRequest) -> Value {
    let provider_id = opts.id();
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("instructions".into(), json!(req.system));
    body.insert(
        "input".into(),
        Value::Array(to_responses_input(&req.messages, provider_id, &req.model)),
    );
    if !req.tools.is_empty() {
        body.insert("tools".into(), Value::Array(to_responses_tools(&req.tools)));
    }
    if let Some(max) = req.max_tokens.filter(|m| *m > 0) {
        body.insert("max_output_tokens".into(), json!(max));
    }
    if let Some(reasoning) = reasoning_params(req.effort, req.thinking_display) {
        body.insert("reasoning".into(), reasoning);
    }
    body.insert("store".into(), json!(false));
    body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    body.insert("stream".into(), json!(true));
    if let Some(key) = req
        .cache
        .partition_key
        .as_deref()
        .filter(|_| is_openai_api(opts.base_url()))
    {
        body.insert("prompt_cache_key".into(), json!(key));
    }
    Value::Object(body)
}
