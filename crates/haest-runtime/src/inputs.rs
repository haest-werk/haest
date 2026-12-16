//! What a host hands [`build`](fn@crate::build) for one conversation: the
//! inputs ([`RuntimeInputs`]) and what it decides per run ([`BuildOptions`],
//! [`Resume`]).

mod resume;
mod set;

use std::path::PathBuf;

use haest_core::{ChildEnv, KeySourceRef, ModelResolverRef, remedy::Remedies};
use haest_mcp::McpServerConfig;
use haest_mods::{HookSettings, ModRef, PlanMod};
use haest_providers::{CustomProviders, ModelAliases, RoutingScopes, http::HttpClientRef};
use haest_settings::Settings;

use crate::world::World;

pub use resume::{BuildOptions, OnResume, Prefer, Resume};

/// Everything a conversation is built from. haest reads no file, variable or
/// flag of its own: what is not in here does not exist for it.
///
/// Start from [`RuntimeInputs::new`] (the settings and the world, nothing
/// else) and set what the host has with the `with_*` setters; each part is
/// read back with the getter of its name. A host that loads haest's own
/// files with haest-config gets all of them from its `Loaded` with the
/// facade's `haest::runtime_inputs`.
///
/// ```
/// use std::collections::HashMap;
///
/// use haest_core::fs::MemFs;
/// use haest_runtime::{RuntimeInputs, World};
/// use haest_settings::Settings;
///
/// // A fixed map of keys; a closure or a vault is a `KeySource` too.
/// let keys = HashMap::from([("OPENROUTER_API_KEY".to_string(), "sk-or-example".to_string())]);
/// let inputs = RuntimeInputs::new(Settings::bare("/work", "/home/me"), World::files(MemFs::new()))
///     .with_keys(keys);
/// assert_eq!(inputs.keys().key("OPENROUTER_API_KEY").as_deref(), Some("sk-or-example"));
/// assert!(inputs.mcp_servers().is_empty());
/// ```
#[derive(Debug)]
pub struct RuntimeInputs {
    pub(crate) settings: Settings,
    pub(crate) world: World,
    pub(crate) passed_env: ChildEnv,
    pub(crate) keys: KeySourceRef,
    pub(crate) providers: CustomProviders,
    pub(crate) mcp_servers: Vec<McpServerConfig>,
    pub(crate) routing: Option<RoutingScopes>,
    pub(crate) aliases: ModelAliases,
    pub(crate) alias_file: Option<PathBuf>,
    pub(crate) http: HttpClientRef,
    pub(crate) host_mods: Vec<ModRef>,
    pub(crate) hook_settings: HookSettings,
    pub(crate) models: Option<ModelResolverRef>,
    pub(crate) plan: Option<PlanMod>,
    pub(crate) thinking_summary_warning: bool,
    pub(crate) remedies: Remedies,
    #[cfg(feature = "prompt")]
    pub(crate) prompt_template: Option<haest_prompt::PromptTemplate>,
    #[cfg(feature = "durable")]
    pub(crate) waker: Option<haest_core::run::WakerRef>,
}

impl RuntimeInputs {
    /// The system prompt's template ([`with_prompt_template`](Self::with_prompt_template));
    /// None = haest's built-in prompt.
    #[cfg(feature = "prompt")]
    #[cfg_attr(docsrs, doc(cfg(feature = "prompt")))]
    pub fn prompt_template(&self) -> Option<&haest_prompt::PromptTemplate> {
        self.prompt_template.as_ref()
    }

    /// The settings ([`with_settings`](Self::with_settings)).
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The world ([`with_world`](Self::with_world)).
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The variables passed on purpose ([`with_passed_env`](Self::with_passed_env)).
    pub fn passed_env(&self) -> &ChildEnv {
        &self.passed_env
    }

    /// The provider keys ([`with_keys`](Self::with_keys)).
    pub fn keys(&self) -> &KeySourceRef {
        &self.keys
    }

    /// The custom providers ([`with_providers`](Self::with_providers)).
    pub fn providers(&self) -> &CustomProviders {
        &self.providers
    }

    /// The MCP servers to start ([`with_mcp_servers`](Self::with_mcp_servers)).
    pub fn mcp_servers(&self) -> &[McpServerConfig] {
        &self.mcp_servers
    }

    /// OpenRouter's routing ([`with_routing`](Self::with_routing)).
    pub fn routing(&self) -> Option<&RoutingScopes> {
        self.routing.as_ref()
    }

    /// The model aliases ([`with_model_aliases`](Self::with_model_aliases)).
    pub fn model_aliases(&self) -> &ModelAliases {
        &self.aliases
    }

    /// The HTTP client the model calls go through ([`with_http`](Self::with_http)).
    pub fn http(&self) -> &HttpClientRef {
        &self.http
    }

    /// The host's own mods, in order ([`with_mod`](Self::with_mod)).
    pub fn host_mods(&self) -> &[ModRef] {
        &self.host_mods
    }

    /// The hooks from a config ([`with_hook_settings`](Self::with_hook_settings)).
    pub fn hook_settings(&self) -> &HookSettings {
        &self.hook_settings
    }

    /// The host's own model resolver ([`with_models`](Self::with_models));
    /// None = the built-in providers.
    pub fn models(&self) -> Option<&ModelResolverRef> {
        self.models.as_ref()
    }

    /// Plan mode as the host configured it ([`with_plan`](Self::with_plan));
    /// None = haest's default.
    pub fn plan(&self) -> Option<&PlanMod> {
        self.plan.as_ref()
    }

    /// Whether a summary that shows nothing is warned about
    /// ([`with_thinking_summary_warning`](Self::with_thinking_summary_warning)).
    pub fn thinking_summary_warning(&self) -> bool {
        self.thinking_summary_warning
    }

    /// The host's way past each limit ([`with_remedies`](Self::with_remedies)).
    pub fn remedies(&self) -> &Remedies {
        &self.remedies
    }
}
