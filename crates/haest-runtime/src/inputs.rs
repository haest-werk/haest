//! What a host hands [`build`](fn@crate::build) for one conversation: the
//! inputs ([`RuntimeInputs`]) and what it decides per run ([`BuildOptions`],
//! [`Resume`]).

use haest_core::{ChildEnv, KeySourceRef, ModelResolverRef};
use haest_mcp::McpServerConfig;
use haest_mods::{HookSettings, ModRef, PlanMod};
use haest_providers::{CustomProviders, RoutingScopes, http::HttpClientRef};
use haest_settings::Settings;

use crate::world::World;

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
    pub(crate) http: HttpClientRef,
    pub(crate) host_mods: Vec<ModRef>,
    pub(crate) hook_settings: HookSettings,
    pub(crate) models: Option<ModelResolverRef>,
    pub(crate) plan: Option<PlanMod>,
    pub(crate) thinking_summary_warning: bool,
    #[cfg(feature = "prompt")]
    pub(crate) prompt_template: Option<haest_prompt::PromptTemplate>,
    #[cfg(feature = "durable")]
    pub(crate) waker: Option<haest_core::run::WakerRef>,
}

impl RuntimeInputs {
    /// The settings in this world, and nothing else: no variables passed, no
    /// keys, no custom providers, no MCP servers, no routing, the default
    /// client ([`HttpClientRef::default`]: the shared `ReqwestClient`, built
    /// on the first request), no mods of the host's own, no hooks from a
    /// config, the built-in providers for the models, and the start-up
    /// warning that a thinking summary shows nothing without an effort on
    /// ([`with_thinking_summary_warning`](Self::with_thinking_summary_warning)).
    ///
    /// With no keys, [`build`](fn@crate::build) fails unless the model's provider needs none:
    /// hand in the [`keys`](Self::with_keys) the settings' providers use.
    pub fn new(settings: Settings, world: World) -> Self {
        let no_keys = |_: &str| None;
        Self {
            settings,
            world,
            passed_env: ChildEnv::default(),
            keys: KeySourceRef::new(no_keys),
            providers: CustomProviders::new(),
            mcp_servers: Vec::new(),
            routing: None,
            http: HttpClientRef::default(),
            host_mods: Vec::new(),
            hook_settings: HookSettings::default(),
            models: None,
            plan: None,
            thinking_summary_warning: true,
            #[cfg(feature = "prompt")]
            prompt_template: None,
            #[cfg(feature = "durable")]
            waker: None,
        }
    }

    /// Every setting of the run: which capabilities are on, the limits, the
    /// model, where the sessions go.
    #[must_use]
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self
    }

    /// Where the agent's files are, and whether it may start real processes.
    #[must_use]
    pub fn with_world(mut self, world: World) -> Self {
        self.world = world;
        self
    }

    /// Variables the host passes on purpose (haest-config's `env` setting):
    /// every process haest starts gets them over the world's `child_env`, the
    /// sandbox's shell included (it gets nothing else of the host's
    /// environment).
    #[must_use]
    pub fn with_passed_env(mut self, passed_env: ChildEnv) -> Self {
        self.passed_env = passed_env;
        self
    }

    /// What the host answers for a provider variable (`OPENROUTER_API_KEY`,
    /// `ANTHROPIC_BASE_URL`, ...): its environment, a vault, a fixed map. A
    /// closure `Fn(&str) -> Option<String>` and a `HashMap<String, String>`
    /// are both a [`KeySource`](haest_core::KeySource); an `Arc` of one the
    /// host shares goes in as well. GenerateImage asks it for
    /// `OPENROUTER_API_KEY` too.
    #[must_use]
    pub fn with_keys(mut self, keys: impl Into<KeySourceRef>) -> Self {
        self.keys = keys.into();
        self
    }

    /// providers.json's entries, by name: providers beside the built-in ones.
    #[must_use]
    pub fn with_providers(mut self, providers: CustomProviders) -> Self {
        self.providers = providers;
        self
    }

    /// The MCP servers to start. In a [`World::files`] the stdio ones are
    /// skipped with a warning: they are real processes.
    #[must_use]
    pub fn with_mcp_servers(mut self, servers: impl IntoIterator<Item = McpServerConfig>) -> Self {
        self.mcp_servers = servers.into_iter().collect();
        self
    }

    /// OpenRouter's `provider` routing; without it, none goes out.
    #[must_use]
    pub fn with_routing(mut self, routing: RoutingScopes) -> Self {
        self.routing = Some(routing);
        self
    }

    /// How the model calls and GenerateImage's requests are sent: the host's
    /// own client (a gateway, a recorder; or an `Arc` of one it shares)
    /// instead of the default client. WebFetch keeps its own
    /// client, which checks every address it connects to; MCP servers keep
    /// rmcp's.
    #[must_use]
    pub fn with_http(mut self, http: impl Into<HttpClientRef>) -> Self {
        self.http = http.into();
        self
    }

    /// Add a native mod of the host's own (the mod itself, or an `Arc` of it
    /// the host keeps): it runs after the built-ins, the mod files and the
    /// [`hook_settings`](Self::with_hook_settings), the host's mods in the
    /// order they were added, whatever the `mods` settings say (those are
    /// about mod files).
    #[must_use]
    pub fn with_mod(mut self, m: impl Into<ModRef>) -> Self {
        self.host_mods.push(m.into());
        self
    }

    /// Commands and URLs to run at the mods protocol's events
    /// (haest-config's `hooks` setting, its headers filled in): one mod,
    /// `[hooks]` in reports, after the built-ins and the mod files and
    /// before the host's own mods. A command runs on the host in the
    /// settings' `cwd`, with the environment every process haest starts
    /// gets (the world's `child_env` and the
    /// [`passed_env`](Self::with_passed_env)); a [`World::files`] starts
    /// none, so its command hooks are not bound and the [`Ui`](crate::Ui)
    /// is warned. A URL is POSTed through the [`http`](Self::with_http)
    /// client. Each hook is told the session file records go to at that
    /// event (its id and its path, a new one after a /clear): the `claude`
    /// dialect as `session_id` and `transcript_path`, `haest` as `session`.
    ///
    /// A subagent's tool calls pass through them and its system prompt
    /// takes what `system.prompt` adds, as with every mod; `prompt.submit`,
    /// `model.before`, `model.after` and `turn.end` are the main
    /// conversation's (a subagent's turn is not the human's).
    #[must_use]
    pub fn with_hook_settings(mut self, hooks: HookSettings) -> Self {
        self.hook_settings = hooks;
        self
    }

    /// What every model spec resolves to (the main model, a `/model`
    /// switch, a subagent's), in place of the built-in providers over the
    /// [`keys`](Self::with_keys), [`providers`](Self::with_providers),
    /// [`routing`](Self::with_routing) and [`http`](Self::with_http): a
    /// host's own [`ModelResolver`](haest_core::ModelResolver) (a closure
    /// `Fn(&str) -> Result<ResolvedModel, ModelError>` is one), or a test's
    /// scripted model. GenerateImage still uses the keys and the client.
    ///
    /// ```
    /// use haest_core::{fs::MemFs, testing::{ScriptedProvider, text_answer}};
    /// use haest_runtime::{RuntimeInputs, World};
    /// use haest_settings::Settings;
    ///
    /// // A conversation that never leaves the process: every model is this script.
    /// let model = ScriptedProvider::new([text_answer("hello")]);
    /// let inputs = RuntimeInputs::new(Settings::bare("/work", "/home/me"), World::files(MemFs::new()))
    ///     .with_models(model.resolver());
    /// assert!(inputs.models().is_some());
    /// ```
    #[must_use]
    pub fn with_models(mut self, models: impl Into<ModelResolverRef>) -> Self {
        self.models = Some(models.into());
        self
    }

    /// Plan mode as the host configured it, in place of haest's default
    /// ([`PlanMod::new`]): a listener that tells the host's plan toggle
    /// whenever plan mode turns on or off, however it was switched (the
    /// `/plan` command, a mod), or planning tools of the host's own.
    ///
    /// ```
    /// use haest_core::fs::MemFs;
    /// use haest_mods::PlanMod;
    /// use haest_runtime::{RuntimeInputs, World};
    /// use haest_settings::Settings;
    ///
    /// let plan = PlanMod::new().with_listener(|on| eprintln!("plan mode {}", if on { "on" } else { "off" }));
    /// let inputs = RuntimeInputs::new(Settings::bare("/work", "/home/me"), World::files(MemFs::new()))
    ///     .with_plan(plan);
    /// assert!(inputs.plan().is_some());
    /// ```
    #[must_use]
    pub fn with_plan(mut self, plan: PlanMod) -> Self {
        self.plan = Some(plan);
        self
    }

    /// Whether the conversation warns as it starts that the settings'
    /// `thinking_display = summarized` shows nothing on its model for want
    /// of an `effort` (on by default). Off where the human did not ask for
    /// the summary by name: haest's built-in `full` profile asks for it,
    /// and on a model where it needs an effort the warning would come at
    /// every start.
    #[must_use]
    pub fn with_thinking_summary_warning(mut self, on: bool) -> Self {
        self.thinking_summary_warning = on;
        self
    }

    /// The system prompt from `template`, rendered before every model call
    /// (main's and each subagent's) in place of haest's built-in prompt.
    /// The template sees the built-in prompt section by section, the model's
    /// row in the built-in catalog and the call's tools
    /// ([`PromptContext`](haest_prompt::PromptContext)).
    ///
    /// A render that fails gives that call the built-in prompt, and the
    /// [`Ui`](crate::Ui) is warned (once for each new error).
    #[cfg(feature = "prompt")]
    #[cfg_attr(docsrs, doc(cfg(feature = "prompt")))]
    #[must_use]
    pub fn with_prompt_template(mut self, template: haest_prompt::PromptTemplate) -> Self {
        self.prompt_template = Some(template);
        self
    }

    /// EXPERIMENTAL (feature `durable`): what wakes a durable turn that
    /// waits when its time comes, in place of haest-durable's `TimerWaker`
    /// (tokio timers in the process). Only the `durable` setting's turns
    /// wait.
    #[cfg(feature = "durable")]
    #[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
    #[must_use]
    pub fn with_waker(mut self, waker: impl Into<haest_core::run::WakerRef>) -> Self {
        self.waker = Some(waker.into());
        self
    }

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
}

/// Which session a run writes: a new one, or a saved one it goes on with.
///
/// The run holds its session for itself until it is dropped: a resume of a
/// session another run writes fails with
/// [`SessionFileError::InUse`](crate::SessionFileError::InUse), on the real
/// disk and on any host file system with locks
/// ([`Fs::try_lock`](haest_core::fs::Fs::try_lock)). On a file system with
/// no locks the run goes on unlocked, and nothing is said. The real disk
/// counts as that a file system whose `flock(2)` fails with `ENOLCK` or as
/// not supported, and an NFS client that refuses it (`EBADF`) on a lock
/// file it could open only to read. Where taking the lock fails otherwise,
/// the run goes on unlocked and the [`Ui`](crate::Ui) is warned that
/// another run could write the session too. The warning comes for each
/// session the run holds, so again at each
/// [`Runtime::clear`](crate::Runtime::clear). Where a new session's lock
/// file could not be made for a reason its own file then fails on too (no
/// sessions dir, a full disk), it comes just before that error.
///
/// More ways to pick one may come (a fork of one): a `match` has a `_` arm.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Resume {
    /// A new session.
    #[default]
    New,
    /// The session written last of those that started in the settings' `cwd`.
    Latest,
    /// The saved session with this id ([`SessionInfo::id`](crate::SessionInfo::id)).
    Id(String),
}

/// What a host decides per run, beside the settings: which session to write,
/// and which model and effort a resumed one goes on with.
///
/// The default is a new session on the settings' model and effort; a resume
/// goes on with the session's own.
///
/// ```
/// use haest_runtime::{BuildOptions, OnResume, Prefer, Resume};
///
/// // `-r -m a:b`: the latest session, on the model the flag picked.
/// let opts = BuildOptions {
///     resume: Resume::Latest,
///     on_resume: OnResume { model: Prefer::Settings, effort: Prefer::Saved },
/// };
/// assert_ne!(opts.on_resume, OnResume::default());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOptions {
    /// The session to write: a new one, or one to go on with.
    pub resume: Resume,
    /// Which model and effort a resume goes on with. A new session starts
    /// on the settings' either way.
    pub on_resume: OnResume,
}

/// Which model and which effort a resumed session goes on with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnResume {
    /// The model.
    pub model: Prefer,
    /// The effort.
    pub effort: Prefer,
}

/// Which of two a resume goes on with: the one the session saved, or the
/// settings' one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Prefer {
    /// The one the session saved (the settings' when it saved none).
    #[default]
    Saved,
    /// The settings' one, asked for on purpose for this run (a flag). It is
    /// recorded in the session, so the next resume goes on with it too.
    Settings,
}
