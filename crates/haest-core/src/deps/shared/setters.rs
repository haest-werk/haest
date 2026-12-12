//! Each [`SharedDeps`] slot's `with_*` setter, and the same on [`AgentDeps`]
//! for its shared part: one list, so the two cannot drift apart. A child of
//! `shared`, so the slots stay private to it.

use std::path::PathBuf;

use super::SharedDeps;
use crate::{
    cache::CachePolicyRef,
    caps::TurnCapsSourceRef,
    catalog::ModelFactsRef,
    deps::{AgentDeps, AgentHooksRef, ClockRef},
    ledger::Ledger,
    provider::{ModelResolverRef, ThinkingDisplay, WebSearchOptions},
    remedy::Remedies,
    run::RunStoreRef,
    threshold::{Thresholds, TurnSite},
    tool::ToolServicesRef,
    workspace::WorkspaceRef,
};

/// Each slot's setter: on [`SharedDeps`], and the same on [`AgentDeps`] for
/// its shared part.
macro_rules! setters {
    ($(
        $(#[$meta:meta])*
        $name:ident($($arg:ident: $ty:ty)?) { $slot:ident = $value:expr }
    )*) => {
        impl SharedDeps {
            $(
                $(#[$meta])*
                #[must_use]
                pub fn $name(mut self, $($arg: $ty)?) -> Self {
                    self.$slot = $value;
                    self
                }
            )*
        }

        impl AgentDeps {
            $(
                #[doc = concat!("[`SharedDeps::", stringify!($name), "`], on these deps' shared part.")]
                #[must_use]
                pub fn $name(mut self, $($arg: $ty)?) -> Self {
                    self.shared = self.shared.$name($($arg)?);
                    self
                }
            )*
        }
    };
}

setters! {
    /// These deps resolving models with `models`.
    with_models(models: impl Into<ModelResolverRef>) { models = models.into() }

    /// These deps working in `cwd`.
    with_cwd(cwd: impl Into<PathBuf>) { cwd = cwd.into() }

    /// These deps on `workspace`.
    with_workspace(workspace: impl Into<WorkspaceRef>) { workspace = workspace.into() }

    /// These deps spilling big tool results into `dir`. Without it there is
    /// no spill directory.
    with_spill_dir(dir: impl Into<PathBuf>) { spill_dir = Some(dir.into()) }

    /// These deps with `hooks` as the host's say in the loop.
    with_hooks(hooks: impl Into<AgentHooksRef>) { hooks = hooks.into() }

    /// These deps with `services` offered to every tool.
    with_services(services: impl Into<ToolServicesRef>) { services = services.into() }

    /// These deps with `facts` about each model.
    with_facts(facts: impl Into<ModelFactsRef>) { facts = facts.into() }

    /// These deps capping each turn by `caps` (a [`TurnCaps`](crate::caps::TurnCaps)
    /// caps every model alike).
    with_turn_caps(caps: impl Into<TurnCapsSourceRef>) { turn_caps = caps.into() }

    /// These deps reading time from `clock`.
    with_clock(clock: impl Into<ClockRef>) { clock = clock.into() }

    /// These deps charging `ledger` for every model call and tool spend:
    /// a clone of the host's, which it keeps to read and raise. Without it
    /// there is no conversation budget.
    with_ledger(ledger: Ledger) { ledger = Some(ledger) }

    /// These deps asking for the model's thinking text on every model call
    /// as `display` says. Without it none is asked for.
    with_thinking_display(display: ThinkingDisplay) { thinking_display = display }

    /// These deps capping each model response to at most `max_tokens` output
    /// tokens ([`ProviderRequest::max_tokens`](crate::ProviderRequest::max_tokens)).
    /// `0` clears the cap: the model's catalog row's, else the adapter's
    /// default.
    with_max_output_tokens(max_tokens: u32) { max_output_tokens = (max_tokens > 0).then_some(max_tokens) }

    /// These deps asking for provider-side web search on every model call.
    /// Without it none is asked for.
    with_web_search(web_search: WebSearchOptions) { web_search = Some(web_search) }

    /// These deps adding `remedies` to the error of a turn a cap stopped:
    /// [`Remedies`], or the closure that writes them.
    with_remedies(remedies: impl Into<Remedies>) { remedies = remedies.into() }

    /// These deps keeping durable runs in `store`.
    with_run_store(store: impl Into<RunStoreRef>) { run_store = Some(store.into()) }

    /// These deps with no run store: no run is durable. (A store is a
    /// handle, so its setter takes the store itself, not an `Option`.)
    without_run_store() { run_store = None }

    /// These deps checking `thresholds` as every turn runs.
    with_thresholds(thresholds: Thresholds<TurnSite>) { thresholds = thresholds }

    /// These deps routing every model call of the conversation by `key`
    /// ([`routing_key`](SharedDeps::routing_key)): something stable for it,
    /// such as its session id. A gateway that routes by a session header
    /// refuses a request without one.
    with_routing_key(key: impl Into<String>) { routing_key = Some(key.into()) }

    /// These deps planning every agent's cache breakpoints with `policy`
    /// ([`cache_policy`](SharedDeps::cache_policy)): the conversation's, so
    /// a subagent caches as main does.
    with_cache_policy(policy: impl Into<CachePolicyRef>) { cache_policy = Some(policy.into()) }
}
