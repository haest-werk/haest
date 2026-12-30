//! One conversation built from what the host hands in ([`RuntimeInputs`],
//! [`BuildOptions`], in inputs.rs): providers, workspace, tools (MCP servers
//! included), mods, subagents, the inbox and the session file -- resumed or
//! new -- and the agent over all of it ([`build`]).

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use haest_code::StopCodeTool;
use haest_core::{
    Agent, AgentDeps, AgentOptions, ChildEnv, ModelResolverRef, ResolvedModel, SharedDeps,
    ThinkingDisplay, Tools, WorkspaceRef,
    catalog::ModelFacts,
    deferred_tools::ToolDeferral,
    fs::FsRef,
    ledger::Ledger,
    now_ms,
    session::SessionRecord,
    skills::{InlineSkills, SkillScanRoots, Skills, skills_in},
    task_board::TaskBoard,
    threshold::Thresholds,
    tool::ToolSourceRef,
};
use haest_mods::{ApprovalGate, ModSystemPrompt, ModTools, Prompter};
use haest_providers::{CatalogFacts, ProviderRegistry};
use haest_settings::Settings;
use haest_tools::InstructionFiles;

use crate::{
    BuildError, BuildOptions, Runtime, RuntimeHooks, RuntimeInputs, Ui,
    caps::builtin_options,
    code::{code_background, code_setup},
    compat::Compat,
    hooks::{MainHooks, Wakers},
    image::image_options,
    inbox,
    loops::{CronCreateTool, CronDeleteTool, CronListTool, LoopHub, ScheduleWakeupTool},
    mods,
    parent::RuntimeParent,
    prompt::{AgentPrompt, RuntimePrompt, skill_options},
    refused::RefusedTools,
    store::{create, open_session, record_given, record_start, restore, start_on},
    tools::{MainTools, WrappedTools, own_tools},
    web_search::{Search, web_search},
    worktrees::Worktrees,
    world::{WorkspaceError, World, connect_mcp, jobs_for, starts, workspace_for},
};

/// What the conversation finds in its world: the skill roots and the skills
/// in them, the workspace (its sandbox mounts those same roots), the prompt's
/// fixed parts.
struct Found {
    skill_roots: SkillScanRoots,
    skills: Skills,
    workspace: WorkspaceRef,
    prompt: RuntimePrompt,
}

async fn find(
    hooks: &RuntimeHooks,
    world: &World,
    passed_env: &ChildEnv,
    fs: &FsRef,
    spill: &Path,
) -> Result<Found, WorkspaceError> {
    let s = hooks.settings();
    let skill_roots = SkillScanRoots::find(fs.as_ref(), &skill_options(s)).await;
    // Skill bodies are read from the host's Fs: a user skill lives outside
    // any sandbox mount. With loops on, haest's `loop` skill is beside them,
    // and with automations on the one that says how to write them.
    let builtin = s.loops.then(crate::loops::loop_skill).into_iter();
    #[cfg(feature = "automations")]
    let builtin = builtin.chain(s.automations.then(crate::automations::automations_skill));
    let skills = Skills::new(fs.clone()).with_builtin(builtin.collect::<InlineSkills>());
    skills.replace(skills_in(fs.as_ref(), &skill_roots).await);
    let skill_dirs = skill_roots.dirs();
    let remedies = hooks.remedies();
    let workspace = workspace_for(s, world, passed_env, &skill_dirs, spill, remedies).await?;
    let prompt = RuntimePrompt::new(hooks, fs, &skills, workspace.as_ref()).await;
    Ok(Found {
        skill_roots,
        skills,
        workspace,
        prompt,
    })
}

/// The task list, saved to the session file and shown on every change.
fn task_board(hooks: &RuntimeHooks) -> TaskBoard {
    let hooks = hooks.clone();
    TaskBoard::new(move |tasks| {
        hooks.append(&SessionRecord::Tasks {
            t: now_ms(),
            tasks: tasks.to_vec(),
        });
        hooks.ui().tasks(tasks);
    })
}

/// The spec of `model` (the one the conversation starts on), which may be a
/// name (`haiku`: an alias, a model id without its provider); the settings'
/// `model` and `subagent_model` made specs too, where each is a name: what
/// a /clear, a fetch's model and a subagent fall back on is then a spec,
/// and a session never records a name. `subagent_model` prefers the
/// provider main starts on. Only a name the run starts on fails the build
/// (and `subagent_model`'s with subagents on, as [`start_models`] would): a
/// resume on a saved spec runs whatever the settings' name says.
fn named_models(
    models: &ModelResolverRef,
    model: &str,
    s: &mut Settings,
) -> Result<String, BuildError> {
    let starts_on_settings = model == s.model_spec;
    let model = models.model_spec_for(model, None)?;
    if starts_on_settings {
        s.model_spec.clone_from(&model);
    } else if let Ok(spec) = models.model_spec_for(&s.model_spec, None) {
        s.model_spec = spec;
    }
    if let Some(name) = s.subagent_model_spec.clone() {
        match models.model_spec_for(&name, Some(&model)) {
            Ok(spec) => s.subagent_model_spec = Some(spec),
            Err(source) if s.agents => {
                return Err(BuildError::SubagentModel { spec: name, source });
            }
            Err(_) => {}
        }
    }
    Ok(model)
}

/// `model`, the one the conversation starts on, resolved; with subagents on,
/// the `subagent_model` setting's is resolved too. A provider haest does not
/// know or a key it is not handed fails the build here, before anything
/// starts, never as every Agent call's error. A model id the provider does
/// not have only fails at its first call, as `model`'s does.
fn start_models(
    models: &ModelResolverRef,
    model: &str,
    s: &Settings,
) -> Result<ResolvedModel, BuildError> {
    let resolved = models.resolve(model)?;
    if s.agents
        && let Some(spec) = &s.subagent_model_spec
        && let Err(source) = models.resolve(spec)
    {
        let spec = spec.clone();
        return Err(BuildError::SubagentModel { spec, source });
    }
    Ok(resolved)
}

/// Build the whole conversation from what the host hands in, behind `ui`;
/// `prompter` answers the approval mod's asks.
///
/// Both are taken as they are, and the runtime keeps `ui` as the host's own
/// type ([`Runtime::ui`]). A host that also keeps its UI for itself hands in
/// an `Arc` of it: an `Arc` of a [`Ui`] is one.
///
/// It opens the session `opts` names (a new one, the latest in the cwd, or one
/// by id) and puts a resumed one back in place: its history, task list,
/// spend, model and effort (the settings' model or effort instead, when
/// [`BuildOptions`] says the run asked for it). It finds the skills and opens
/// the workspace the settings pick, creates a new session's file with its
/// header, then starts the MCP servers and the mods together, and assembles
/// the tools, the subagent hub, the inbox and the agent over all of it. The
/// session file then holds the model and effort the conversation starts on.
/// The agent's hooks are the [`RuntimeHooks`] with the mods' loop events
/// after them ([`ModLoopHooks`](haest_mods::ModLoopHooks)), and the history
/// file (`history_file`) written after both; a compaction a mod makes is
/// saved like the runtime's own.
///
/// What goes wrong after that start is told to `ui`, never returned: an MCP
/// server that did not start, a stdio server a [`World::files`] cannot run, a mod
/// that did not load, GenerateImage turned on with no key for it, lines of a
/// resumed session it cannot use.
///
/// Needs a tokio runtime: the session file's writer, the servers and the
/// background jobs run on it.
///
/// It may block the thread it runs on: it resolves the model it starts on,
/// the `subagent_model` setting's, and with `agents` on every model alias
/// (the Agent tool names the ones a subagent can run on), which builds
/// their providers; a key source may run a key command for each, up to
/// its timeout ([`KeySource::key`](haest_core::KeySource::key): haest-config's
/// `Keys` waits 30 seconds by default). A host whose keys come from
/// commands calls it where such a wait is fine.
///
/// # Errors
///
/// Whatever can fail does so before any MCP server or mod starts, and before
/// a new session's file is written: a build that fails has started nothing
/// and left no file for a resume to pick up. A [`BuildError`]:
///
/// - [`SessionFile`](BuildError::SessionFile): the session to resume is not there,
///   cannot be read, or another run is writing it; a new session is in use or
///   its file cannot be created;
/// - [`Model`](BuildError::Model): the model it would start on cannot be
///   used: a malformed spec, an unknown provider, no key for it;
/// - [`SubagentModel`](BuildError::SubagentModel): with `agents` on, the
///   `subagent_model` setting's model cannot be used, for the same reasons;
/// - [`Workspace`](BuildError::Workspace): `workspace = real` in a
///   [`World::files`], a spill dir that cannot be made, a sandbox that fails
///   to open.
///
/// # Examples
///
/// The crate docs build a whole conversation over a host's files.
pub async fn build<U, P>(
    inputs: RuntimeInputs,
    ui: U,
    prompter: P,
    opts: BuildOptions,
) -> Result<Runtime<U>, BuildError>
where
    U: Ui + 'static,
    P: Prompter + 'static,
{
    let ui = Arc::new(ui);
    let RuntimeInputs {
        mut settings,
        world,
        passed_env,
        keys,
        providers,
        mcp_servers,
        routing,
        aliases,
        alias_file,
        http,
        host_mods,
        hook_settings,
        models,
        plan,
        thinking_summary_warning,
        remedies,
        #[cfg(feature = "prompt")]
        prompt_template,
        #[cfg(feature = "durable")]
        waker,
    } = inputs;
    let fs = world.fs().clone();
    let session = open_session(&fs, &settings, &opts.resume, ui.clone()).await?;
    // The model the conversation starts on is one it can use (its provider
    // known, its key there), or the build fails with nothing written: a run
    // that cannot start leaves no session for a resume to pick up.
    let (model, effort) = start_on(&settings, session.saved.as_ref(), &opts);
    let facts = CatalogFacts::new(providers.clone());
    let models = models.unwrap_or_else(|| {
        let registry = ProviderRegistry::new(keys.clone())
            .with_custom(providers)
            .with_aliases(aliases.clone())
            .with_http(http.clone())
            .with_headers_timeout(settings.timeouts.model_headers)
            .with_stall_timeout(settings.timeouts.model_stall)
            .with_max_tokens_clamp(settings.clamp_max_tokens)
            .with_remedies(remedies.clone());
        match routing {
            Some(routing) => registry.with_routing(routing).into(),
            None => registry.into(),
        }
    });
    let model = named_models(&models, &model, &mut settings)?;
    let resolved = start_models(&models, &model, &settings)?;
    // A summary asked for where the model shows none without an effort
    // (D81): said once, as the conversation starts, unless the host says
    // nobody asked for it by name (D89).
    let summary_shows_nothing = thinking_summary_warning
        && settings.thinking_display == ThinkingDisplay::Summarized
        && effort.is_none()
        && resolved.provider().summary_needs_effort(resolved.model());
    let spill = settings.spill_dir(session.store.session_id());
    let hooks = RuntimeHooks::new(
        settings,
        ui.clone(),
        remedies,
        session.store,
        facts,
        fs.clone(),
    );
    // The model it starts on (a resume's saved one) from here on, before
    // anything reads it: the Agent tool tells its aliases on it.
    hooks.set_model_spec(&model);
    let s = hooks.settings();
    let compat = Compat::new(s.compat, hooks.model_info(&model).as_ref());
    if summary_shows_nothing {
        hooks.warn(&format!(
            "`thinking_display = summarized` shows nothing on {model} without an `effort`: set one to see its thinking."
        ));
    }

    // Whatever can fail runs before anything starts, so a failed build has
    // started nothing and left no file: the model is checked (above), the
    // files are found, then a new session is held and its file created. Then the MCP servers and the mods start,
    // together; from there on nothing fails.
    let found = find(&hooks, &world, &passed_env, &fs, &spill).await?;
    let prompt = found.prompt.with_compat(s.compat, compat);
    #[cfg(feature = "prompt")]
    let prompt = prompt.with_template(prompt_template);
    let prompt = Arc::new(prompt);
    if session.saved.is_none() {
        create(&hooks.store(), &s.cwd, &*ui).await?;
    }
    #[cfg(feature = "durable")]
    let durable = if s.durable {
        let waker = waker.unwrap_or_else(|| haest_durable::TimerWaker::new().into());
        crate::durable::Durable::open(&hooks, &fs, waker).await
    } else {
        None
    };
    #[cfg(not(feature = "durable"))]
    if s.durable {
        hooks.warn(
            "This haest was built without durable turns (haest-runtime's `durable` feature): the `durable` setting is ignored.",
        );
    }
    let gate = ApprovalGate::new(prompter).with_timeout(s.timeouts.ask);
    let config_hooks = mods::config_hooks(&hook_settings, &hooks, &world, &passed_env, &http);
    // From the configured servers this world starts, before any connects.
    let code = code_setup(s, mcp_servers.iter().filter(|c| starts(&world, c)));
    let plan = plan.unwrap_or_default();
    let (mcp, mods) = tokio::join!(
        connect_mcp(&hooks, &world, &passed_env, mcp_servers),
        mods::mods_for(
            &hooks,
            fs.clone(),
            &gate,
            config_hooks,
            plan.clone(),
            host_mods
        ),
    );

    let board = task_board(&hooks);
    let (sender, inbox) = inbox::inbox(&hooks, s.max_agent_turns);
    let jobs = jobs_for(s, sender.clone());
    #[cfg(feature = "automations")]
    let followers = crate::automations::Followers::default();
    if let Some(jobs) = &jobs {
        jobs.set_events(crate::job_events::UiJobEvents {
            ui: ui.clone(),
            #[cfg(feature = "automations")]
            followers: followers.clone(),
        });
    }
    // A durable turn's background jobs outlive the process: their files go
    // beside the session file.
    #[cfg(feature = "durable")]
    if let (Some(durable), Some(jobs)) = (&durable, &jobs) {
        jobs.set_durable(Some(durable.jobs()));
    }
    let image = match image_options(s, &*keys) {
        Ok(opts) => opts.map(|o| o.with_http(http.clone())),
        Err(e) => {
            hooks.warn(&format!("{e}."));
            None
        }
    };
    let (server_search, search_tool) = web_search(s, &*keys)
        .unwrap_or_else(|e| {
            hooks.warn(&format!("{e}."));
            Search::Off
        })
        .split(http);
    let asks = crate::fetch_model::fetch_model(models.clone(), hooks.clone());
    let own = own_tools(
        &s.tools,
        builtin_options(s, jobs.clone()).with_web_fetch_model(asks.clone()),
        board.clone(),
        found.skills.clone(),
        image,
        search_tool,
    );
    let background_code = code_background(s, code.is_some(), &sender);
    let refused = RefusedTools::default();
    let wrapped = Arc::new(WrappedTools::new(
        own,
        mcp.clone(),
        mods.clone(),
        code,
        refused.clone(),
    ));
    let ledger = Ledger::new(s.conversation_caps(), hooks.clone());
    ledger.set_remedies(hooks.remedies());
    // A program's own tool spend goes on the conversation's, as a turn's does.
    let background_code = background_code.map(|b| b.with_ledger(ledger.clone()));

    #[cfg(any(feature = "durable", feature = "automations"))]
    let workspace = found.workspace.clone();
    // Where a program in the background a resume takes on spills.
    #[cfg(feature = "durable")]
    let program_spill = spill.clone();
    #[cfg(feature = "automations")]
    let automation_spill = spill.clone();
    // What every agent of the conversation runs on; tools and prompt are each
    // agent's own (the hub gives every subagent its own, main's hold the hub).
    // The mods' loop events run after the runtime's own hooks, for main only:
    // a subagent's hooks never ask the conversation's loop hooks.
    let mut shared = SharedDeps::new(models, s.cwd.clone(), found.workspace)
        .with_spill_dir(spill)
        .with_hooks(MainHooks::new(hooks.clone(), mods.clone()))
        .with_services(hooks.clone())
        .with_facts(hooks.clone())
        .with_turn_caps(hooks.clone())
        .with_ledger(ledger.clone())
        .with_remedies(hooks.remedies())
        .with_thinking_display(s.thinking_display)
        .with_thresholds(Thresholds::default().wind_down(s.wind_down_at))
        // The session id routes the conversation's requests to the upstream
        // holding its prompt cache, main's and (with its name beside it)
        // each subagent's; a /clear keeps it, since the new conversation
        // starts on the same system prompt and tools.
        .with_routing_key(hooks.store().session_id())
        // The `[cache]` setting plans every agent's breakpoints: main's and
        // each subagent's, on its own model's overrides (T152).
        .with_cache_policy(crate::hooks::OverriddenCache {
            settings: s.cache.clone(),
            overrides: hooks.compact_overrides().clone(),
        });
    if let Some(max) = s.caps.max_output_tokens {
        shared = shared.with_max_output_tokens(max);
    }
    // A provider's server-side search is not a tool haest implements; compat's
    // surface is only the tools it can actually run, so it stays out.
    if compat.is_some() && server_search.is_some() {
        hooks.warn(
            "compat = \"claude-code\" leaves the provider's server-side web search out; use an Exa web_search engine to give the model WebSearch.",
        );
    }
    if compat.is_none()
        && let Some(search) = server_search
    {
        shared = shared.with_web_search(search);
    }
    #[cfg(feature = "durable")]
    if let Some(durable) = &durable {
        shared = shared.with_run_store(durable.store());
    }
    #[cfg(not(feature = "session"))]
    if s.loops {
        hooks.warn(
            "This haest was built without sessions (haest-runtime's `session` feature): a loop runs once, never again.",
        );
    }
    // The conversation's loops fire into the inbox, on main's clock; with
    // durable turns on, each is kept in the session file too (D107).
    let loops = s
        .loops
        .then(|| LoopHub::new(shared.clock().clone(), sender.clone()));
    #[cfg(feature = "durable")]
    let loops = match (loops, &durable) {
        (Some(loops), Some(durable)) => Some(loops.with_records(durable.run_store())),
        (loops, _) => loops,
    };
    // The conversation's automations: their commands run in its workspace,
    // their prompts go into the inbox, and with durable turns on each is
    // kept in the session file.
    #[cfg(feature = "automations")]
    let automations = s.automations.then(|| {
        let parts = crate::automations::Parts {
            hooks: hooks.clone(),
            workspace: workspace.clone(),
            clock: shared.clock().clone(),
            inbox: sender.clone(),
            ledger: ledger.clone(),
            asks,
            plan: plan.clone(),
            bash: s.tools.bash,
            refused: refused.clone(),
            jobs: jobs.clone().map(|jobs| (jobs, followers)),
            #[cfg(feature = "durable")]
            records: durable.as_ref().map(crate::durable::Durable::run_store),
            #[cfg(not(feature = "durable"))]
            records: None,
        };
        crate::automations::Automations::new(crate::automations::Glue::new(parts))
    });
    #[cfg(not(feature = "automations"))]
    if s.automations {
        hooks.warn(
            "This haest was built without automations (haest-runtime's `automations` feature): the `automations` setting is ignored.",
        );
    }
    let parent = RuntimeParent {
        hooks: hooks.clone(),
        deps: shared.clone(),
        tools: wrapped.clone(),
        compat,
        prompt: prompt.clone(),
        mods: mods.clone(),
        inbox: sender,
        jobs: jobs.clone(),
        worktrees: Worktrees::new(hooks.clone(), shared.workspace().clone(), jobs.clone()),
        fs: fs.clone(),
        #[cfg(feature = "automations")]
        automations: automations
            .as_ref()
            .map(crate::automations::Automations::agent_ends),
        aliases: aliases.clone(),
        usable: Mutex::default(),
    };
    let subagents = parent.hub();
    // A subagent's background job tells that subagent of its end while it runs.
    if let Some(jobs) = &jobs {
        jobs.set_subagents(&subagents);
    }
    let main_hub = s.agents.then(|| subagents.clone());
    #[cfg(feature = "automations")]
    if let Some(automations) = &automations {
        automations.reaches(crate::automations::Reach {
            hub: main_hub.clone(),
            tools: wrapped.clone(),
            spill: automation_spill,
        });
    }
    // Main's own tools beyond the conversation's: Wait, when its turns are
    // durable (a subagent's run goes on with its turn's, so it never waits).
    let main_only = Tools::new();
    #[cfg(feature = "durable")]
    let main_only = if durable.is_some() {
        Tools::from_iter([haest_durable::WaitTool])
    } else {
        main_only
    };
    // StopCode, beside a Code that runs programs in the background.
    let main_only = match &background_code {
        Some(programs) => main_only.with(StopCodeTool::new(programs.clone())),
        None => main_only,
    };
    // ScheduleWakeup and the Cron tools, with loops on: only main is woken
    // again.
    let main_only = match &loops {
        Some(loops) => main_only
            .with(ScheduleWakeupTool(loops.clone()))
            .with(CronCreateTool(loops.clone()))
            .with(CronDeleteTool(loops.clone()))
            .with(CronListTool(loops.clone())),
        None => main_only,
    };
    #[cfg(feature = "automations")]
    let main_only = match &automations {
        Some(automations) => {
            let guard = crate::automations::Guard {
                mods: mods.clone(),
                settles_when_idle: opts.settles_when_idle,
            };
            crate::automations::automation_tools(automations, loops.as_ref(), guard)
                .iter()
                .fold(main_only, |tools, tool| tools.with(tool.clone()))
        }
        None => main_only,
    };
    let main_only = ModTools::wrap(&mods, main_only);
    let main_tools = MainTools::new(wrapped, main_hub, main_only, background_code.clone());
    // Main's Code, for the programs in the background a resume takes on.
    #[cfg(feature = "durable")]
    let code_behind = main_tools.code_behind();
    // Compat wraps the live source on both sides of deferral: ToolSearch
    // sees Claude's specs, and the final list is Claude's direct tools,
    // ToolSearch, then loaded deferred tools in Claude's order.
    let deferral = match compat {
        Some(compat) => compat.deferral(s.deferred_tools),
        None => ToolDeferral::new(s.deferred_tools),
    };
    let tools = match compat {
        Some(compat) => compat.deferred(&refused, ToolSourceRef::new(main_tools), deferral.clone()),
        None => refused.deferred(ToolSourceRef::new(main_tools), deferral.clone()),
    };
    // What the jobs tell the model names TaskStop only where main has it
    // (T168): read off main's tools as built, not guessed from a setting.
    // A subagent has the hub's TaskStop whenever main does. And a job
    // started with `run_in_background` promises no exit notice where the
    // host's end of the run kills it (T169).
    if let Some(jobs) = &jobs {
        jobs.set_task_stop_offered(tools.callable().iter().any(|t| t.name() == "TaskStop"));
        jobs.set_settles_when_idle(opts.settles_when_idle);
    }
    // Main's hooks also say whether the work it started can still wake the
    // conversation; the subagents' deps (cloned above) keep the hooks
    // without it, so the hub holds no handle on itself.
    let main_hooks = MainHooks::new(hooks.clone(), mods.clone()).with_wakers(Wakers {
        subagents: subagents.clone(),
        jobs: jobs.clone(),
        background_code: background_code.clone(),
        loops: loops.clone(),
        #[cfg(feature = "automations")]
        automations: automations.clone(),
        settles_when_idle: opts.settles_when_idle,
    });
    let main_prompt = AgentPrompt {
        prompt,
        model_spec: None,
        tools: tools.clone(),
        prompt_note: hooks.prompt_note(),
        files: InstructionFiles::Keep,
    };
    let system_prompt = ModSystemPrompt::new(main_prompt, mods.clone());
    let deps = AgentDeps::new(shared, tools, system_prompt).with_hooks(main_hooks);

    let mut agent_opts = AgentOptions::new(model);
    if let Some(effort) = effort {
        agent_opts = agent_opts.with_effort(effort);
    }
    let resumed = session.saved.is_some();
    if let Some(saved) = session.saved {
        hooks.resumed(&saved);
        agent_opts = restore(&hooks, saved, &ledger, &board, &refused, agent_opts);
        let tasks = board.list();
        if !tasks.is_empty() {
            hooks.ui().tasks(&tasks);
        }
        // The deferred tools it was using stay loaded: no new ToolSearch for them.
        deferral.load_called(agent_opts.history());
    }
    #[cfg_attr(
        not(feature = "durable"),
        expect(unused_mut, reason = "held open only with durable turns")
    )]
    let mut agent = Agent::new(deps, agent_opts);
    // A turn that waits holds its open calls: a compaction before it goes on
    // leaves them for it to answer.
    #[cfg(feature = "durable")]
    if let Some(waiting) = durable.as_ref().and_then(crate::durable::Durable::waiting) {
        let history = crate::durable::reopened(agent.history(), &waiting.open_calls);
        agent.replace_history(history);
        agent.hold_open_calls();
    }
    hooks.set_effort(agent.effort());
    if resumed {
        record_given(&hooks, &agent, &opts);
    } else {
        record_start(&hooks, &agent);
    }
    // The subagents the earlier process left ended, with their histories on
    // disk, can be resumed again.
    if resumed {
        subagents.restore_ended().await;
    }
    // What an earlier process of a resumed session left, from its records,
    // read once for all three.
    #[cfg(feature = "durable")]
    if let (true, Some(durable)) = (resumed, &durable) {
        let records = durable.earlier_records().await;
        let records = records.as_deref();
        // Its background jobs: the ones still running are watched again,
        // the model hears of the rest.
        if let (Some(records), Some(jobs)) = (records, &jobs) {
            durable.adopt_jobs(records, jobs, &workspace).await;
        }
        // Its subagents: each background one goes on from its own run. An
        // answer for a foreground one waits for it while the turn that
        // holds its call is still to go on; with none, nothing comes back
        // to wait for.
        if let Some(records) = records {
            durable.adopt_subagents(records, &subagents);
        }
        if !durable.turn_open() {
            subagents.stop_awaiting();
        }
        // Its loops (D107): each goes on as it stood, a run missed
        // meanwhile made at the first idle tick; under `-p`, dormant (no
        // run, no wait), as Claude Code's `-p --resume` runs no job.
        if let Some(records) = records {
            let resumed = if opts.settles_when_idle {
                crate::loops::Resumed::Dormant
            } else {
                crate::loops::Resumed::Running
            };
            crate::loops::restore(&hooks, loops.as_ref(), records, resumed);
            // Its automations, the same way: under `-p` none goes on.
            #[cfg(feature = "automations")]
            crate::automations::restore(
                &hooks,
                automations.as_ref(),
                records,
                opts.settles_when_idle,
            );
        }
        // And main's Code programs in the background: one still running
        // then runs again, its subagents that ended answering from their
        // records. With `code_background` off now, none is taken on, and
        // the human is told which.
        match (records, &code_behind) {
            (Some(records), Some(code)) => {
                let cwd = hooks.settings().cwd.clone();
                let ctx = haest_core::ToolContext::new(cwd, workspace.clone())
                    .with_services(hooks.clone())
                    .with_spill_dir(program_spill);
                durable.adopt_programs(records, code, &ctx);
            }
            (Some(records), None) => {
                crate::durable::programs_left(&hooks, records, "code_background");
            }
            (None, _) => {}
        }
    }
    // Durable turns are off now: a program the session left is not taken
    // on either.
    #[cfg(feature = "durable")]
    if resumed && durable.is_none() {
        crate::durable::programs_left_without_durable(&hooks, &fs).await;
    }
    Ok(Runtime {
        agent,
        hooks,
        ui,
        fs,
        board,
        skills: found.skills,
        skill_roots: found.skill_roots,
        mcp,
        mods,
        plan,
        gate,
        refused,
        aliases,
        alias_file,
        inbox,
        subagents,
        jobs,
        background_code,
        loops,
        #[cfg(feature = "automations")]
        automations,
        #[cfg(feature = "durable")]
        durable,
    })
}
