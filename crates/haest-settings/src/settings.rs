//! [`Settings`], the values a conversation is built from. A host writes them
//! out (`Settings { tools: BuiltinTools::ALL, ..Settings::bare(cwd, home) }`)
//! or has a loader fill them in (haest-config: files, `HAEST_*` variables,
//! flags).

use std::path::PathBuf;

use haest_core::{
    Effort, ThinkingDisplay, WorkspaceMode,
    caps::SubagentCaps,
    deferred_tools::DeferMode,
    provider::{WebSearchEngine, WebSearchOptions},
    skills::SkillSources,
    wind_down::WindDown,
};

use crate::{
    CacheSettings, CapSettings, CodeCatalog, CompatMode, ContextSources, LimitSettings, ModReload,
    QueuedInput, QuietNudge, TimeoutSettings,
    sets::{AnvilKinds, BuiltinTools},
};

/// The model a run uses when none is configured: [`Settings::bare`]'s `model_spec`.
pub const DEFAULT_MODEL: &str = "openrouter:anthropic/claude-sonnet-5.5";

/// Everything a conversation is built from, as plain values.
///
/// Start from [`Settings::bare`] and change the fields you want; nothing here
/// is read from a file, a variable or a flag, and nothing touches a disk (the
/// paths are only values until a runtime uses them). Each field is the haest
/// setting of the same name, so `skill_catalog` is also the TOML key
/// haest-config reads into it, `HAEST_SKILL_CATALOG` and `--skill-catalog`
/// (`model_spec` is the `model` setting, `subagent_model_spec` the
/// `subagent_model` one); the caps are grouped in
/// [`CapSettings`] and haest-core's [`SubagentCaps`].
///
/// The helper methods turn fields into what the loop and the tools take:
/// [`turn_caps_for`](Self::turn_caps_for), [`conversation_caps`](Self::conversation_caps),
/// [`web_search_options`](Self::web_search_options) and [`spill_dir`](Self::spill_dir).
///
/// # Examples
///
/// ```
/// use haest_settings::{BuiltinTools, ContextSources, Settings};
///
/// // A review run: reads the project's AGENTS.md, may read and search, never writes.
/// let review = Settings {
///     model_spec: "anthropic:claude-opus-5-5".into(),
///     context: ContextSources { agents: true, ..ContextSources::NONE },
///     tools: BuiltinTools { read: true, grep: true, glob: true, ..BuiltinTools::NONE },
///     append_system_prompt: Some("Review only; do not change files.".into()),
///     ..Settings::bare("/work/project", "/home/me")
/// };
/// assert_eq!(review.data_dir, std::path::PathBuf::from("/home/me/.local/share/haest"));
/// ```
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per on/off setting of the settings file, each independent"
)]
pub struct Settings {
    /// The working directory: relative paths resolve against it, and
    /// instruction files and skills are looked for from it upward.
    pub cwd: PathBuf,
    /// The human's home: where `~/.agents` and `~/.claude` are, and where
    /// [`Settings::bare`] puts `data_dir` and `config_dir`.
    pub home: PathBuf,
    /// The `model` setting: the model spec, `provider:model`
    /// (`openrouter:anthropic/claude-sonnet-5.5`).
    /// Bare: [`DEFAULT_MODEL`].
    pub model_spec: String,
    /// The model-facing request shape: haest's own, or the interactive
    /// Claude Code snapshot haest bundles. Bare: [`CompatMode::Off`].
    pub compat: CompatMode,
    /// Reasoning effort; None sends none, and the model uses its own default.
    pub effort: Option<Effort>,
    /// Whether every model call asks the provider for the model's thinking
    /// text ([`ThinkingDisplay`]). Bare: omitted, nothing asked for.
    pub thinking_display: ThinkingDisplay,
    /// The `[cache]` setting: which blocks of each request carry a
    /// prompt-cache breakpoint and for how long, and what an idle
    /// conversation does before its cache expires (keep it warm, compact
    /// it); per model too. It is the conversation's
    /// [`CachePolicy`](haest_core::cache::CachePolicy). Bare: the default,
    /// a breakpoint on the system prompt, the tools and the newest message
    /// for five minutes each.
    pub cache: CacheSettings,
    /// Replaces haest's own identity text at the top of the system prompt; None keeps it.
    pub system_prompt: Option<String>,
    /// Text added at the end of the system prompt.
    pub append_system_prompt: Option<String>,
    /// Which instruction files (AGENTS.md, CLAUDE.md) go in the system prompt.
    pub context: ContextSources,
    /// A model call the provider refuses with a 402 that says the key can
    /// only afford N output tokens (OpenRouter's "can only afford") is sent
    /// once more with its output cap lowered to N, and the human is told.
    /// Off by default: such a 402 ends the call.
    pub clamp_max_tokens: bool,
    /// The user's opt-in (`include`) and opt-out (`exclude`) of the quiet
    /// nudge (`[quiet_nudge]`, PLAN D103), over each model's own
    /// (`nudgeTextEnd`). Bare: neither, so only a model that opts in
    /// itself is nudged.
    pub quiet_nudge: QuietNudge,
    /// Where skills are found (`~/.agents/skills`, `.claude/skills`, plugins).
    pub skills: SkillSources,
    /// List the skills in the system prompt, so the model picks them on its own.
    pub skill_catalog: bool,
    /// The conversation's history is a file the model may edit (Freehand,
    /// arXiv 2612.02442): haest-runtime writes it as `{"messages": [...]}`
    /// before every model call of the conversation's own agent, in the
    /// session file's form of a message, and tells the model where it is.
    /// When the model changed it, the next call sends its version, with the
    /// messages added since the file was written after it; an edit that
    /// does not parse, or that leaves a tool call without its result, is
    /// not taken, and the model is told why; one the API rejects is undone
    /// when the turn it ended ends. Bare: off.
    pub history_file: bool,
    /// After each step of the conversation's own agent that ran tools, a
    /// line for the model: the step, the context size, the tokens and cost
    /// so far, and the time since the session began (Freehand's meter).
    /// Bare: off.
    pub meter: bool,
    /// The built-in tools the model gets.
    pub tools: BuiltinTools,
    /// The Code tool: a JavaScript run that calls the other tools.
    pub code: bool,
    /// Extra tool names Code may call (exact, or `prefix*`); read only when `code` is on.
    pub code_tools: Vec<String>,
    /// Main's Code may run a program in the background (`run_in_background`),
    /// with StopCode to stop one: its result arrives as a message, steered
    /// into a running turn, else a turn of its own. Each runs up to `timeouts.javascript.code_background`. Read only when
    /// `code` is on. Off by default: Code reads as it always did.
    pub code_background: bool,
    /// What Code's description lists of the tools a program may call
    /// ([`CodeCatalog`]). Bare: all of them.
    pub code_catalog: CodeCatalog,
    /// The most of Code's description its tool list takes, in tokens (about
    /// four characters each): where `all` cuts to `+N more` and `auto`
    /// turns to unlisting servers. 0 = no budget, every line listed. Bare:
    /// 3,000, haest-code's `CATALOG_TOKENS`.
    pub code_catalog_tokens: usize,
    /// Agent, SendMessage and TaskStop: the model may start subagents.
    /// Off, TaskStop stays where Bash runs background jobs, to stop them.
    pub agents: bool,
    /// The Agent and Bash descriptions teach delegating and waiting: when to
    /// start a subagent, how to brief one, never another agent program
    /// through Bash, and one call that waits for a condition instead of a
    /// series of sleeps. Bash also asks for its `description` on every
    /// call. Off keeps the 0.8.0 text.
    pub tool_guidance: bool,
    /// Monitor, with background jobs (the real workspace and Bash): a
    /// background command whose every output line reaches the agent that
    /// started it as a message, until it ends or its timeout.
    pub monitor: bool,
    /// Loops (PLAN D106, D107): `/loop` runs a prompt again on an interval
    /// or self-paced, and main gets `ScheduleWakeup`, `CronCreate`,
    /// `CronDelete`, `CronList` and the `loop` skill. Off, `/loop` is
    /// refused and none of them is offered. With `durable` on as well, every
    /// loop is kept in the session file and a resume brings it back: a
    /// loop that missed runs while haest was not running runs once, late,
    /// then keeps its schedule, and a missed one-shot is not run but put to
    /// the human.
    pub loops: bool,
    /// EXPERIMENTAL. Automations (PLAN D109): rules in GitHub Actions'
    /// syntax that wait for something (a command's answer, a line of
    /// output, a time) and then run commands or wake main. Main gets
    /// `AutomationCreate`, `AutomationUpdate`, `AutomationList`,
    /// `AutomationGet` and the `automations` skill, and `/automations` lists
    /// them. With `durable` on as well, each is kept in the session file and
    /// a resume brings it back. Needs haest-runtime's `automations` feature.
    pub automations: bool,
    /// The web search, by engine; None = off. OpenRouter's server tool, which
    /// only OpenRouter runs; haest-runtime runs `exa` itself, as its
    /// WebSearch tool, when the host answers an `EXA_API_KEY`.
    pub web_search: Option<WebSearchEngine>,
    /// GenerateImage, over OpenRouter with the host's `OPENROUTER_API_KEY`.
    pub image: bool,
    /// GenerateImage's default model, an OpenRouter model id; None = the
    /// tool's own (haest-tools' `DEFAULT_IMAGE_MODEL`).
    pub image_model: Option<String>,
    /// The other models a GenerateImage call may pick; None = the tool's
    /// list (haest-tools' `DEFAULT_IMAGE_MODELS`).
    pub image_models: Option<Vec<String>>,
    /// How MCP tools reach the model: behind ToolSearch, or all on every call.
    pub deferred_tools: DeferMode,
    /// Where the tools work: the sandbox (a simulated bash over a copy-on-write
    /// overlay, nothing reaches the disk until applied), the real disk and
    /// bash, or no files and no shell at all.
    pub workspace: WorkspaceMode,
    /// The human's mods in `<config_dir>/mods`.
    pub mods: bool,
    /// The project's mods in `.haest/mods`: the repository's own code runs.
    ///
    /// No trust check happens here: haest-config turns this on only inside
    /// `trusted_dirs`. A host that sets it runs whatever `.haest/mods` holds.
    pub project_mods: bool,
    /// Whether those mod files reload as they change while the conversation
    /// runs ([`ModReload`]). Bare: off.
    pub mod_reload: ModReload,
    /// The built-in approval mod: in the real workspace, asks before a shell
    /// command that cannot be undone. Bare: on.
    pub approvals: bool,
    /// The ANVIL blocks the host draws and answers ([`AnvilKinds`]): the
    /// built-in ANVIL mod teaches the model those kinds and frames an answer
    /// that comes back as untrusted data. Bare: none, and the mod is off.
    pub anvil: AnvilKinds,
    /// The spend, token, step and time caps.
    pub caps: CapSettings,
    /// The `[timeouts]` setting: how long a hook, a human's Allow/Deny and
    /// each kind of JavaScript run (Code, the sandbox `js` command, mod
    /// files) may take. Bare: the defaults [`TimeoutSettings`] lists.
    pub timeouts: TimeoutSettings,
    /// The `[limits]` setting: each JavaScript engine's memory. Bare: the
    /// defaults [`LimitSettings`] lists.
    pub limits: LimitSettings,
    /// The share of a cap (a turn's, a subagent's, the conversation's) at
    /// which a run stops starting subagents and the model is told once to
    /// conclude: haest-core's [`WindDown`]. Bare: off.
    pub wind_down_at: WindDown,
    /// Turns in a row a background job or an agent may start with no human
    /// message; past it haest holds them. 0 = no cap.
    pub max_agent_turns: u32,
    /// What becomes of input sent while a turn runs ([`QueuedInput`]): it
    /// joins the turn at its next step, or waits for a turn of its own
    /// after it. haest-runtime's session answers the driver with it. Bare:
    /// it joins ([`QueuedInput::Steer`]).
    pub queued_input: QueuedInput,
    /// The caps on the subagent tree, for haest-tools' hub: depth, how many
    /// at once, and each one's budget (the `max_agent_depth`,
    /// `max_subagents`, `subagent_usd`, `subagent_steps`, `subagent_minutes`,
    /// `subagent_budgets`, `subagent_resumes`, `subagent_wake_minutes`,
    /// `subagent_omit_context` and `subagent_isolation` settings).
    pub subagents: SubagentCaps,
    /// The `subagent_model` setting: the model spec a subagent runs on when
    /// its Agent call names none (`openrouter:anthropic/claude-haiku-5.5`), so
    /// reading and searching go to a cheaper model while main keeps its own.
    /// A call that names a model still gets it. Read only when `agents` is
    /// on. Bare: None, the conversation's own model.
    pub subagent_model_spec: Option<String>,
    /// Where sessions, the REPL's history and spilled tool output go.
    pub data_dir: PathBuf,
    /// haest's own config dir; the human's mods are in `<config_dir>/mods`.
    pub config_dir: PathBuf,
    /// Log what haest does under the hood.
    pub debug: bool,
    /// EXPERIMENTAL: every turn of the main conversation is a durable run
    /// kept in the session file, so a turn a kill, a crash or a deploy
    /// stopped part way goes on where it stopped when the session is
    /// resumed. haest-runtime keeps it with its `durable` feature
    /// (haest-durable); built without it, the setting is said and ignored.
    /// With it, a build with `workspace = sandbox` on the disk is refused:
    /// the sandbox keeps its edits in memory, so a resumed turn would not
    /// find them (`real` and `shut` are taken, and so is a host's own
    /// files). Bare: off, and no profile turns it on.
    pub durable: bool,
}

impl Settings {
    /// Bare haest for a project at `cwd`: every capability off until asked
    /// for, every brake on.
    ///
    /// No tools, no instruction files, no skills, no Code, no agents, no web
    /// search, no image tool, no mods, no ANVIL, no history file or meter, no
    /// wind-down; approvals on, the sandbox workspace, compat off,
    /// [`DEFAULT_MODEL`], MCP tools behind ToolSearch, and the caps in
    /// [`CapSettings`] at their bare values (2 USD and 100 model calls a turn, 20
    /// USD a conversation, ...). `data_dir` is `<home>/.local/share/haest` and
    /// `config_dir` `<home>/.config/haest`. Neither path is checked or created.
    ///
    /// ```
    /// use haest_settings::Settings;
    /// use haest_core::WorkspaceMode;
    ///
    /// let s = Settings::bare("/work", "/home/me");
    /// assert!(s.tools.is_empty() && s.context.is_empty() && !s.agents);
    /// assert!(s.approvals && s.workspace == WorkspaceMode::Sandbox);
    /// ```
    pub fn bare(cwd: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        Self {
            cwd: cwd.into(),
            model_spec: DEFAULT_MODEL.into(),
            compat: CompatMode::Off,
            effort: None,
            thinking_display: ThinkingDisplay::Omitted,
            cache: CacheSettings::default(),
            system_prompt: None,
            append_system_prompt: None,
            context: ContextSources::NONE,
            skills: SkillSources::default(),
            clamp_max_tokens: false,
            quiet_nudge: QuietNudge::default(),
            skill_catalog: false,
            history_file: false,
            meter: false,
            tools: BuiltinTools::NONE,
            code: false,
            code_tools: Vec::new(),
            code_background: false,
            code_catalog: CodeCatalog::All,
            code_catalog_tokens: 3_000,
            agents: false,
            tool_guidance: false,
            monitor: false,
            loops: false,
            automations: false,
            web_search: None,
            image: false,
            image_model: None,
            image_models: None,
            deferred_tools: DeferMode::Grow,
            workspace: WorkspaceMode::Sandbox,
            mods: false,
            project_mods: false,
            mod_reload: ModReload::Off,
            approvals: true,
            anvil: AnvilKinds::NONE,
            caps: CapSettings::default(),
            timeouts: TimeoutSettings::default(),
            limits: LimitSettings::default(),
            wind_down_at: WindDown::OFF,
            max_agent_turns: 30,
            queued_input: QueuedInput::Steer,
            subagents: SubagentCaps::default(),
            subagent_model_spec: None,
            data_dir: home.join(".local/share/haest"),
            config_dir: home.join(".config/haest"),
            debug: false,
            durable: false,
            home,
        }
    }

    /// The web search `web_search` asks for, or None when it is off. The
    /// result caps are haest's ([`WebSearchOptions::new`]: 5 a search, 15 a
    /// model call, the second the server tool's alone).
    pub fn web_search_options(&self) -> Option<WebSearchOptions> {
        self.web_search.map(WebSearchOptions::new)
    }

    /// Where one session's spilled tool output goes:
    /// `<data_dir>/spill/<session_id>`. A tool result too big for the context
    /// is written there and the model gets its path instead.
    pub fn spill_dir(&self, session_id: &str) -> PathBuf {
        self.data_dir.join("spill").join(session_id)
    }
}
