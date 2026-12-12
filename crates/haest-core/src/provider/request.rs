//! [`ProviderRequest`]: one model call, provider-neutral.

use tokio_util::sync::CancellationToken;

use super::{Effort, ThinkingDisplay, ToolSpec, WebSearchOptions};
use crate::{
    cache::{CachePlan, CacheTtl},
    messages::Message,
};

/// One model call, provider-neutral: everything an adapter turns into its wire
/// request.
///
/// Built with [`ProviderRequest::new`] and a `with_*` per optional part, so a
/// part added later breaks no caller; an adapter reads the fields.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ProviderRequest {
    /// The provider's own model id (the spec without `provider:`).
    pub model: String,
    /// The system prompt.
    pub system: String,
    /// The history. The loop sends it fitted to what the model accepts
    /// (media it cannot take is withheld, with a note).
    pub messages: Vec<Message>,
    /// The tools the model may call; empty = none.
    pub tools: Vec<ToolSpec>,
    /// The `tools` array the conversation's requests keep sending to a model
    /// that takes mid-conversation tool changes
    /// ([`CacheFacts::tool_changes`](crate::catalog::CacheFacts::tool_changes)),
    /// with the [`Message::ToolChange`]s in
    /// `messages` saying what changed since. The loop sets it for such a
    /// model only. A provider that renders tool changes (Anthropic's) sends
    /// this as its tools and each change where history holds it, so the
    /// cached prefix stays as it was; every other provider sends
    /// [`tools`](Self::tools) and leaves the changes out. None: `tools`, and
    /// no change is rendered.
    pub tool_baseline: Option<Vec<ToolSpec>>,
    /// The turn's interrupt. When it fires, end the stream soon, with a
    /// [`ProviderEvent::Done`](super::ProviderEvent::Done) whose stop reason
    /// is [`StopReason::Aborted`](crate::StopReason::Aborted).
    pub cancel: CancellationToken,
    /// None = send nothing and let the model use its own default.
    pub effort: Option<Effort>,
    /// Whether to ask for the model's thinking text along with the
    /// [`effort`](Self::effort); [`ThinkingDisplay::Omitted`], the default,
    /// asks for none.
    pub thinking_display: ThinkingDisplay,
    /// The output cap; None = the adapter's or the model's default.
    pub max_tokens: Option<u32>,
    /// Only providers that run one (OpenRouter) send it.
    pub web_search: Option<WebSearchOptions>,
    /// Where the prompt-cache breakpoints go, how long each lives, and the
    /// partition key: the agent's [`CachePolicy`](crate::cache::CachePolicy)
    /// plans it, checked. Each provider sends what it takes of it.
    pub cache: CachePlan,
    /// What routes this request to the same upstream as the others of its
    /// conversation (the conversation's id, say), so it lands where its
    /// prompt cache is; None = nothing. It is not a cache key: OpenRouter
    /// takes it as `session_id`, its sticky routing, and a provider whose
    /// options name a session header (OpenCode's gateway takes
    /// `x-opencode-session`) sends it as that header, each with the
    /// [`agent`](Self::agent) after it ([`agent_routing_key`](Self::agent_routing_key));
    /// Claude Code's own session header on a Claude.ai subscription takes it
    /// as it is. Otherwise it is not sent. The key OpenAI's own API
    /// partitions its cache by is the plan's [`CachePlan::partition_key`].
    pub routing_key: Option<String>,
    /// Which agent of the conversation sends it: a subagent's name, stable
    /// for the conversation; None = the conversation's own agent. A
    /// provider that routes each agent apart sends it after the
    /// [`routing_key`](Self::routing_key); Claude Code's headers on a
    /// Claude.ai subscription name it as `x-claude-code-agent-id`.
    pub agent: Option<String>,
    /// A cache pre-warm: the provider reads the request into its prompt
    /// cache and generates as little as it can (nothing on Anthropic's own
    /// API, one token on OpenRouter). A provider sends one only when
    /// [`Provider::check_prewarm`](super::Provider::check_prewarm) says it
    /// can; otherwise the call ends with that refusal as its error, and
    /// nothing is sent.
    pub prewarm: bool,
}

impl ProviderRequest {
    /// A call to `model` with `messages`: no system prompt, no tools, no
    /// tool baseline, a fresh cancel token, the model's own effort, no
    /// thinking text asked for, the model's own output cap and search, the
    /// default cache plan ([`CachePlan::default`]: five minutes), no routing
    /// or partition key, the conversation's own agent, and not a pre-warm.
    pub fn new(model: impl Into<String>, messages: Vec<Message>) -> Self {
        Self {
            model: model.into(),
            system: String::new(),
            messages,
            tools: Vec::new(),
            tool_baseline: None,
            cancel: CancellationToken::new(),
            effort: None,
            thinking_display: ThinkingDisplay::Omitted,
            max_tokens: None,
            web_search: None,
            cache: CachePlan::default(),
            routing_key: None,
            agent: None,
            prewarm: false,
        }
    }

    /// With `system` as the system prompt.
    #[must_use]
    pub fn with_system(mut self, system: impl Into<String>) -> Self {
        self.system = system.into();
        self
    }

    /// With `tools` offered to the model.
    #[must_use]
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    /// With `baseline` as the `tools` array a provider that renders tool
    /// changes keeps sending ([`tool_baseline`](Self::tool_baseline)).
    ///
    /// ```
    /// use haest_core::{Message, ProviderRequest, provider::ToolSpec};
    /// use serde_json::json;
    ///
    /// let clock = ToolSpec { name: "Clock".into(), description: "Tell the time.".into(), parameters: json!({"type": "object"}) };
    /// let req = ProviderRequest::new("claude-opus-5-5", vec![Message::user("hi")])
    ///     .with_tool_baseline(vec![clock.clone()]);
    /// assert_eq!(req.tool_baseline, Some(vec![clock]));
    /// ```
    #[must_use]
    pub fn with_tool_baseline(mut self, baseline: Vec<ToolSpec>) -> Self {
        self.tool_baseline = Some(baseline);
        self
    }

    /// The `tools` array a provider that renders tool changes sends: the
    /// [`tool_baseline`](Self::tool_baseline) when set, else the
    /// [`tools`](Self::tools).
    pub fn sent_tools(&self) -> &[ToolSpec] {
        self.tool_baseline.as_deref().unwrap_or(&self.tools)
    }

    /// Interrupted by `cancel`.
    #[must_use]
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// At reasoning `effort`. Without it nothing is sent: the model's default.
    #[must_use]
    pub fn with_effort(mut self, effort: Effort) -> Self {
        self.effort = Some(effort);
        self
    }

    /// Asking for the model's thinking text as `display` says
    /// ([`thinking_display`](Self::thinking_display)). Without it none is
    /// asked for.
    #[must_use]
    pub fn with_thinking_display(mut self, display: ThinkingDisplay) -> Self {
        self.thinking_display = display;
        self
    }

    /// With at most `max_tokens` of output. Without it, the adapter's or the
    /// model's default cap.
    #[must_use]
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }

    /// With a provider-side web search. Without it, none is sent.
    #[must_use]
    pub fn with_web_search(mut self, web_search: WebSearchOptions) -> Self {
        self.web_search = Some(web_search);
        self
    }

    /// Cached as `plan` says ([`cache`](Self::cache)).
    ///
    /// ```
    /// use haest_core::{ProviderRequest, cache::{CachePlan, CacheTtl}};
    ///
    /// let plan = CachePlan::none().with_system(CacheTtl::OneHour);
    /// let req = ProviderRequest::new("claude-opus-5-5", vec![]).with_cache(plan.clone());
    /// assert_eq!(req.cache, plan);
    /// ```
    #[must_use]
    pub fn with_cache(mut self, plan: CachePlan) -> Self {
        self.cache = plan;
        self
    }

    /// The standard breakpoints, each cached for `ttl` instead of five
    /// minutes ([`CachePlan::standard`]); the partition key stays.
    ///
    /// ```
    /// use haest_core::{ProviderRequest, cache::{CachePlan, CacheTtl}};
    ///
    /// let req = ProviderRequest::new("claude-opus-5-5", vec![]).with_cache_ttl(CacheTtl::OneHour);
    /// assert_eq!(req.cache, CachePlan::standard(CacheTtl::OneHour));
    /// ```
    #[must_use]
    pub fn with_cache_ttl(mut self, ttl: CacheTtl) -> Self {
        let key = self.cache.partition_key.take();
        self.cache = CachePlan {
            partition_key: key,
            ..CachePlan::standard(ttl)
        };
        self
    }

    /// Routed with the other requests under `key`
    /// ([`routing_key`](Self::routing_key)).
    ///
    /// ```
    /// use haest_core::ProviderRequest;
    ///
    /// let req = ProviderRequest::new("anthropic/claude-sonnet-5.5", vec![]).with_routing_key("session-42");
    /// assert_eq!(req.routing_key.as_deref(), Some("session-42"));
    /// ```
    #[must_use]
    pub fn with_routing_key(mut self, key: impl Into<String>) -> Self {
        self.routing_key = Some(key.into());
        self
    }

    /// Sent by the subagent `name` ([`agent`](Self::agent)).
    #[must_use]
    pub fn with_agent(mut self, name: impl Into<String>) -> Self {
        self.agent = Some(name.into());
        self
    }

    /// The key that routes this agent's requests apart from its
    /// conversation's other agents, each to the upstream holding its own
    /// prompt cache: the [`routing_key`](Self::routing_key), with `/` and
    /// the [`agent`](Self::agent) after it for a subagent. None without a
    /// routing key.
    ///
    /// ```
    /// use haest_core::ProviderRequest;
    ///
    /// let main = ProviderRequest::new("m", vec![]).with_routing_key("session-42");
    /// assert_eq!(main.agent_routing_key().as_deref(), Some("session-42"));
    /// let sub = main.with_agent("helper-1");
    /// assert_eq!(sub.agent_routing_key().as_deref(), Some("session-42/helper-1"));
    /// assert_eq!(sub.routing_key.as_deref(), Some("session-42"), "the conversation's, as it is");
    /// ```
    pub fn agent_routing_key(&self) -> Option<String> {
        let key = self.routing_key.as_deref()?;
        Some(match &self.agent {
            Some(agent) => format!("{key}/{agent}"),
            None => key.to_string(),
        })
    }

    /// Its prompt cache kept apart from requests under any other `key`
    /// ([`CachePlan::partition_key`]).
    ///
    /// ```
    /// use haest_core::ProviderRequest;
    ///
    /// let req = ProviderRequest::new("gpt-6.1-sol", vec![]).with_partition_key("customer-7");
    /// assert_eq!(req.cache.partition_key.as_deref(), Some("customer-7"));
    /// ```
    #[must_use]
    pub fn with_partition_key(mut self, key: impl Into<String>) -> Self {
        self.cache.partition_key = Some(key.into());
        self
    }

    /// Sent as a cache pre-warm, or not ([`prewarm`](Self::prewarm)).
    ///
    /// ```
    /// use haest_core::ProviderRequest;
    ///
    /// let req = ProviderRequest::new("claude-opus-5-5", vec![]).with_prewarm(true);
    /// assert!(req.prewarm);
    /// ```
    #[must_use]
    pub fn with_prewarm(mut self, prewarm: bool) -> Self {
        self.prewarm = prewarm;
        self
    }
}
