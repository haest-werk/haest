//! A [`RuntimeInputs`] made: [`new`](RuntimeInputs::new) and a `with_*`
//! setter for each part.

use std::path::PathBuf;

use haest_core::{ChildEnv, KeySourceRef, ModelResolverRef, remedy::Remedies};
use haest_mcp::McpServerConfig;
use haest_mods::{HookSettings, ModRef, PlanMod};
use haest_providers::{CustomProviders, ModelAliases, RoutingScopes, http::HttpClientRef};
use haest_settings::Settings;

use super::RuntimeInputs;
use crate::world::World;

impl RuntimeInputs {
    /// The settings in this world, and nothing else: no variables passed, no
    /// keys, no custom providers, no MCP servers, no routing, haest's own
    /// model aliases ([`ModelAliases::new`]), the default
    /// client ([`HttpClientRef::default`]: the shared `ReqwestClient`, built
    /// on the first request), no mods of the host's own, no hooks from a
    /// config, the built-in providers for the models, the start-up warning
    /// that a thinking summary shows nothing without an effort on
    /// ([`with_thinking_summary_warning`](Self::with_thinking_summary_warning)),
    /// and no way past a limit beyond haest's own words.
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
            aliases: ModelAliases::new(),
            alias_file: None,
            http: HttpClientRef::default(),
            host_mods: Vec::new(),
            hook_settings: HookSettings::default(),
            models: None,
            plan: None,
            thinking_summary_warning: true,
            remedies: Remedies::default(),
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

    /// The model aliases a model name resolves by (`-m haiku`, `/model
    /// glm`, a subagent's `model`), and the providers they prefer:
    /// haest-config's `model_aliases` and `provider_order`. The runtime
    /// keeps this handle, so `/alias` changes the aliases every agent of
    /// the conversation resolves by. The built-in providers resolve by
    /// them; a host's own [`models`](Self::with_models) resolve short names
    /// by its own [`model_spec_for`](haest_core::ModelResolver::model_spec_for).
    #[must_use]
    pub fn with_model_aliases(mut self, aliases: ModelAliases) -> Self {
        self.aliases = aliases;
        self
    }

    /// The config.toml `/alias` and `/unalias` save the user's aliases in
    /// (its `[model_aliases]`, every other line kept): the user's own file
    /// the host loaded (haest-config's `Resolved::user_file`). Without one
    /// they change the aliases for the conversation only, and say so.
    #[must_use]
    pub fn with_alias_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.alias_file = Some(path.into());
        self
    }

    /// How the model calls, GenerateImage's requests and WebSearch's
    /// searches are sent: the host's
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

    /// How the human gets past each limit in this host (its commands, its
    /// settings), added after haest's message about it, which names neither:
    /// a turn cap, the request cap, the conversation's budget, the turns the
    /// inbox holds, the sandbox's edits, a setting a provider refused
    /// ([`Remedies`]; a closure `Fn(Limit) -> Option<String>` is one). The
    /// host knows its front end: a remedy names a slash command only where
    /// the human types haest's.
    ///
    /// ```
    /// use haest_core::{fs::MemFs, remedy::Limit};
    /// use haest_runtime::{RuntimeInputs, World};
    /// use haest_settings::Settings;
    ///
    /// let inputs = RuntimeInputs::new(Settings::bare("/work", "/home/me"), World::files(MemFs::new()))
    ///     .with_remedies(|limit: Limit| Some(format!("Raise {} in the config.", limit.setting())));
    /// let way = inputs.remedies().get(Limit::TurnSteps(40));
    /// assert_eq!(way.as_deref(), Some("Raise max_turn_steps in the config."));
    /// ```
    #[must_use]
    pub fn with_remedies(mut self, remedies: impl Into<Remedies>) -> Self {
        self.remedies = remedies.into();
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
}
