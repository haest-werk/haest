//! The loop's request, built in one place ([`Basis::request`]): a turn's
//! model calls and a side question send the same prefix (system prompt,
//! tools, effort, history, cache breakpoints), so a side question reads the
//! prompt cache the turns wrote. A provider caches tools, then the system
//! prompt, then the messages: a request that changes the tools or the system
//! prompt reads none of it.

use tokio_util::sync::CancellationToken;

use super::{Agent, durable::cut::past_cut_answers, sendable_for, tool_changes::tool_change};
use crate::{
    cache::{CachePolicyRef, PlanFix, RequestShape},
    deps::AgentDeps,
    messages::{Message, ToolChangeMessage},
    provider::{Effort, ProviderRequest, ResolvedModel, ToolSpec},
    request_prefix::{RequestPrefix, build_request_prefix},
};

/// What a request of the conversation is built from besides its messages:
/// an agent's own state ([`Agent::basis`]), or what it last published for
/// its views (a side question's).
pub(crate) struct Basis<'a> {
    pub(crate) deps: &'a AgentDeps,
    pub(crate) model_spec: &'a str,
    pub(crate) effort: Option<Effort>,
    pub(crate) routing_key: Option<&'a str>,
    pub(crate) agent: Option<&'a str>,
    /// The conversation's history: where a recorded tool baseline is read.
    pub(crate) history: &'a [Message],
    /// The tool baseline the last answered loop call sent, and the model
    /// spec it went to (`CacheState::tool_baseline`).
    pub(crate) sent_baseline: Option<&'a (String, Vec<ToolSpec>)>,
    pub(crate) policy: &'a CachePolicyRef,
}

/// The loop's request ([`Basis::request`]) and the tool change it carries,
/// which a turn records with the answer.
pub(crate) struct LoopRequest {
    pub(crate) req: ProviderRequest,
    pub(crate) change: Option<ToolChangeMessage>,
}

impl Basis<'_> {
    /// Everything a model call of `resolved` sends ahead of the history: the
    /// system prompt and the tools built now, the effort fitted, the routing
    /// key and the agent, and for a model that takes mid-conversation tool changes the
    /// conversation's tool baseline, so every request of the conversation
    /// sends the same `tools`.
    pub(crate) async fn prefix(&self, resolved: &ResolvedModel) -> RequestPrefix {
        let built = build_request_prefix(self.deps, self.model_spec, resolved, self.effort).await;
        RequestPrefix {
            routing_key: self.routing_key.map(str::to_string),
            agent: self.agent.map(str::to_string),
            tool_baseline: self.tool_baseline(&built.tools),
            ..built
        }
    }

    /// `messages` as `model` may receive them: media it cannot take
    /// withheld, told to the deps' hooks.
    pub(crate) fn sendable(&self, messages: &[Message], model: &str) -> Vec<Message> {
        sendable_for(self.deps, self.model_spec, messages, model)
    }

    /// The loop's request of `messages` to `resolved`: the
    /// [`prefix`](Self::prefix), then `messages` as the model may receive
    /// them, without an answer a durable resume went past, then the tool
    /// change they call for, if any. Its cache plan is the default until
    /// [`plan`](Self::plan) plans it.
    pub(crate) async fn request(
        &self,
        resolved: &ResolvedModel,
        messages: &[Message],
        cancel: CancellationToken,
    ) -> LoopRequest {
        let prefix = self.prefix(resolved).await;
        let model = resolved.model();
        let mut messages = self.sendable(&past_cut_answers(messages), model);
        // The one place a tool change is found: on the tools this call
        // would send, after every hook had its say.
        let change = tool_change(prefix.tool_baseline.as_deref(), &prefix.tools, &messages);
        messages.extend(change.clone().map(Message::ToolChange));
        let req = prefix.request(model.to_string(), messages, cancel);
        LoopRequest { req, change }
    }

    /// `req`'s cache plan: the policy's for its shape, checked against what
    /// the model's cache can do; and what the check changed, for the agent
    /// to tell.
    pub(crate) fn plan(&self, req: &mut ProviderRequest) -> Vec<PlanFix> {
        let facts = self.deps.shared().facts().cache_facts(self.model_spec);
        let shape = RequestShape::new(
            self.model_spec,
            req.sent_tools(),
            &req.system,
            &req.messages,
        );
        let shape = match &facts {
            Some(facts) => shape.with_facts(facts),
            None => shape,
        };
        let (plan, fixes) = self.policy.plan(&shape).checked(&shape);
        req.cache = plan;
        fixes
    }
}

impl Agent {
    /// What this agent's next request is built from.
    pub(crate) fn basis(&self) -> Basis<'_> {
        Basis {
            deps: &self.deps,
            model_spec: &self.model_spec,
            effort: self.effort,
            routing_key: self.cache.routing_key.as_deref(),
            agent: self.cache.agent.as_deref(),
            history: &self.history,
            sent_baseline: self.cache.tool_baseline.as_ref(),
            policy: &self.cache.policy,
        }
    }
}
