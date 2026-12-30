//! Everything a model call sends ahead of the history: system prompt, tool specs,
//! fitted effort, thinking display, output cap, provider-side web search. Built in one place because two
//! callers must send the SAME prefix -- the loop, and compaction's warm summary
//! request, which only hits the prompt cache when its prefix matches byte for byte.

use tokio_util::sync::CancellationToken;

use crate::{
    cache::CachePlan,
    deps::AgentDeps,
    effort::fit_effort,
    messages::Message,
    provider::{
        Effort, ProviderRequest, ProviderRequestShape, ResolvedModel, ThinkingDisplay, ToolSpec,
        WebSearchOptions,
    },
};

/// The part of a [`ProviderRequest`] that comes before the history.
/// [`Agent::request_prefix`](crate::Agent::request_prefix) builds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RequestPrefix {
    /// The system prompt.
    pub(crate) system: String,
    /// The advertised tools, as the model sees them.
    pub(crate) tools: Vec<ToolSpec>,
    /// The conversation's tool baseline, for a model that takes
    /// mid-conversation tool changes; None for any other
    /// ([`ProviderRequest::tool_baseline`]).
    pub(crate) tool_baseline: Option<Vec<ToolSpec>>,
    /// The effort fitted to the model; None sends none.
    pub(crate) effort: Option<Effort>,
    /// Whether the call asks for the model's thinking text.
    pub(crate) thinking_display: ThinkingDisplay,
    /// Per-response output cap: the host's, else the model's catalog row's;
    /// None = the adapter's default.
    pub(crate) max_tokens: Option<u32>,
    /// Provider-side web search; None = off.
    pub(crate) web_search: Option<WebSearchOptions>,
    /// The conversation's routing key; None sends none
    /// ([`ProviderRequest::routing_key`]).
    pub(crate) routing_key: Option<String>,
    /// Which agent sends it; None = the conversation's own
    /// ([`ProviderRequest::agent`]).
    pub(crate) agent: Option<String>,
    /// Provider-specific wire shaping for this call.
    pub(crate) shape: ProviderRequestShape,
}

impl RequestPrefix {
    /// The model call: this prefix, then `messages`, with the default cache
    /// plan, which the agent then plans (`Agent::plan_cache`).
    pub(crate) fn request(
        self,
        model: String,
        messages: Vec<Message>,
        cancel: CancellationToken,
    ) -> ProviderRequest {
        ProviderRequest {
            model,
            system: self.system,
            messages,
            tools: self.tools,
            tool_baseline: self.tool_baseline,
            cancel,
            effort: self.effort,
            thinking_display: self.thinking_display,
            max_tokens: self.max_tokens,
            web_search: self.web_search,
            cache: CachePlan::default(),
            routing_key: self.routing_key,
            agent: self.agent,
            prewarm: false,
            shape: self.shape,
        }
    }
}

/// The prefix for one call of `resolved` (what `spec` resolved to): the
/// system prompt built now, the tools [`ToolSource::tools`](crate::ToolSource::tools)
/// advertises now, `effort` fitted to what the model takes, and the deps'
/// thinking display, output cap and web search; no routing key, agent or
/// tool baseline, which the agent sets.
pub(crate) async fn build_request_prefix(
    deps: &AgentDeps,
    spec: &str,
    resolved: &ResolvedModel,
    effort: Option<Effort>,
) -> RequestPrefix {
    let tools = deps
        .tools()
        .tools()
        .iter()
        .map(|t| ToolSpec {
            name: t.name().to_string(),
            description: t.description(),
            parameters: t.parameters(),
        })
        .collect();
    let effort = fit_effort(
        effort,
        spec,
        resolved,
        deps.shared().facts().as_ref(),
        deps.shared().hooks().as_ref(),
    );
    let mut shape = deps.system_prompt().request_shape(effort).await;
    let system = deps.system_prompt().system_prompt().await;
    shape.reconcile_system(&system);
    RequestPrefix {
        system,
        tools,
        tool_baseline: None,
        effort,
        thinking_display: deps.shared().thinking_display(),
        max_tokens: deps.shared().output_cap(spec),
        web_search: deps.shared().web_search().cloned(),
        routing_key: None,
        agent: None,
        shape,
    }
}
