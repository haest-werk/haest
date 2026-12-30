# Changelog

Every crate in the workspace shares one version, except haest-issues, which
is experimental and versioned on its own. haest-gui, also experimental and
versioned on its own, is not in the workspace. Wire formats change only where an
entry says so: the session file, `--json` NDJSON, `providers.json`,
`.mcp.json`, the settings keys and the `HAEST_*` variables.

## Unreleased

haest-gui 0.2.0 goes with it: its `model::Ask` and
`SessionModel::holds` changed (Breaking changes, below), and it draws a
terminal's question apart from an approval (Fixes, below).

### Added

- Claude Code compat mode (EXPERIMENTAL): `compat = "claude-code"`
  (`HAEST_COMPAT=claude-code`, `--compat claude-code`) makes a conversation use
  the tool surface, order and system prompt of interactive Claude Code
  2.1.354.952 for Claude Sonnet 5.5, Sonnet 5.6 and Haiku 5.5. It is off by
  default and leaves the default haest surface unchanged. The model's
  `family`/`tier`/`generation` select a versioned snapshot; an unsupported
  model keeps haest's own prompt and tools. The shape is chosen from the
  conversation's starting model and kept for its life. The tool set is
  Claude's interactive tools intersected with what haest implements and what
  the conversation enabled, so Claude-only tools (`NotebookEdit`, `LSP`,
  `EnterPlanMode`, ...) and haest-only tools are absent; MCP, host and mod
  tools (plan mode's `ExitPlanMode`) pass through in their own shape.
  Claude's billing
  metadata, device/session ids and `cc_entrypoint` are not copied; memory and
  Claude's remaining-token line are not faked. `Grep.offset` and
  `WebSearch.allowed_domains`/`blocked_domains` work in compat mode. See
  `crates/haest-runtime/src/compat/snapshots/claude-code-2.1.354.952/README.md`.
- A Bash call that leaves a background job running says which in its host
  envelope (`result`, on the wire's `tool_result`): `{"kind": "text", "text":
  ..., "job": "b1"}`, a resumed call's too.
- haest-automations 0.1.0 (EXPERIMENTAL, a new crate with its own version, on
  no other haest crate): automations as files in GitHub Actions' syntax,
  `on` some event, `if` a CEL condition holds, run some `steps`, side by side
  too (`background`, `parallel`, `wait`, `cancel`). `Rule` reads and checks
  one, `Engine` runs them with no clock, disk or runtime of its own, and
  `Runner` (feature `runner`) does it on tokio for any program that brings its
  steps. A step can end its run early (`uses: exit`: success, warning or
  failure). A rule can listen to the machine (`run_watch`): files that come,
  change or go (`file`, a burst is one event and no rule wakes itself; feature
  `watch` hears of them at once, without it every 5 s), a process that ends
  (`process`), lines written to a Unix socket (`socket`), or to nothing coming
  for a while (`quiet`). A program adds events of its own (`Host::event`,
  `Runner::emit`). A run that failed is done again from that step
  (`Runner::rerun`), `secrets` are asked of a command when a step needs one and
  never kept, `max-daily-usd` caps what a rule's steps spend, and `Store` keeps
  each rule and its log on disk.
- Two examples: `run_file` (haest-automations), a program with no haest in it
  that runs a rule file, and `automations` (haest), a host whose model arms a
  rule that wakes it. docs/automations.md says how to turn automations on,
  build them in, and use the crate alone.
- haest-cli (EXPERIMENTAL): permanent automations, which need no conversation.
  A rule is a file, `<config_dir>/automations/<name>.yml`; `haest automations
  approve` shows it and asks at the terminal, and only the text approved ever
  runs. `haest automations serve` is the one process that runs them all, with
  no model and no key; `install` has launchd or systemd start it. `uses:
  session` starts a haest session in the background for a step, or resumes the
  one of that `name`, and ends it after; its approvals wait for you. `list`,
  `show`, `log`, `test`, `run`, `rerun`, `cancel`, `pause`, `resume`,
  `dispatch` and `revoke` look after them. See docs/permanent-automations.md.
  haest: feature `automations` is `haest::automations` too.
- haest-runtime (EXPERIMENTAL, feature `automations`, on in haest-cli):
  automations in a conversation, behind the new `automations` setting (off in
  bare, on in the `claude` and `full` profiles; `HAEST_AUTOMATIONS`,
  `--automations`). The model arms a rule with `AutomationCreate` (`dry_run`
  tries it), changes it with `AutomationUpdate`, reads it and its log with
  `AutomationGet` and lists all with `AutomationList`, and the built-in
  `automations` skill has the syntax. A rule's commands are approved once,
  when it is made, as Bash commands are; a `prompt` step wakes the model
  between turns. `/automations` lists, shows, pauses, runs, reruns and stops them, and
  `haest automations check <file>` reads a rule and says every mistake. The
  steps `agent` (a subagent, read-only unless the rule says
  `permissions: write`), `judge` (a yes or no from one small model call) and
  `code` (a Code program) work without the conversation's context, and
  `on: session` hears its turns, tool calls, subagents and compactions. The
  triggers `file`, `process` and `socket` need the real workspace; a sandboxed
  conversation refuses them. With
  `durable` on each is kept in the session file (`tool_state` records, key
  `automations`) and a resume goes on with it. See docs/automations.md.
  New API: `Ui::automations` with `AutomationState`, `check_automation`;
  haest-settings: `Settings::automations`; haest-mods: `Mods::before` is
  public; haest-tools: `AgentTurnGate::retain` lets go of held messages,
  `SubagentParent::has_agent_tools` (default true) says whether a kind of
  subagent gets agent tools.
- Subagents in a git worktree of their own (T198), behind the new
  `subagent_isolation` setting (off in bare, on in the `claude` and `full`
  profiles; `HAEST_SUBAGENT_ISOLATION`, `--subagent-isolation`): `Agent` takes
  `isolation: "worktree"`, as Claude Code's does, so several can edit the same
  files at once. It is made from the last commit in `.haest/worktrees/`, on a
  branch `haest/...`, and what the agent starts works in it too. One that
  ends with nothing changed takes it away again; else both stay and the
  answer says where. An automation's `uses: agent` takes it as well, and
  `outputs.worktree` is where. haest-core: `SubagentCaps::isolation`.
  haest-tools: `Isolation`, `SpawnInput::with_isolation`,
  `AgentToolOptions::with_isolation`; for a host, `MemberStart::cwd`,
  `MemberRun::cwd` (where a member works, the hub tells the model) and
  `MemberRun::closing`, awaited before a member is over, whose `Left` is what
  it left (`SpawnOutcome::left`); `Job::cwd`. See docs/howto.md.
- Wire: a frame `automations` (`{"type":"automations","all":[...]}`), every
  automation each time one of them changes. haest-wire:
  `Outbound::Automations`, `AutomationInfo`.
- haest-runtime: `/budget agent-turns <n>` caps the turns agents and jobs may
  start in a row with no message from the human, in place of
  `max_agent_turns`; `off` lifts it. What was held then runs ahead of the next
  such turn. haest-tools: `AgentTurnGate::set_cap`, the cap from the next turn
  on.
- haest-runtime: `/budget agent <usd>` caps what each subagent started from
  then on may spend; `off` lifts it. Above 0 it is a ceiling, also under
  `subagent_budgets = main`. A subagent started under a temporary one goes by
  the cap in force once that ends. haest-tools: `SubagentParent::subagent_usd`,
  a defaulted method, is that live cap (`HumanUsd`: `usd`, `temporary`).
- haest-runtime: `/budget` has a second name, `/spend`, and sets the caps on
  each turn too: `turn <usd>` and `steps <n>`, for this run, several in one
  line (`/spend 40 turn 5 for 2h`). `for <N>m`, `for <N>h` or `today` changes
  any of them for a while, `off [30m|2h|today]` (an hour by default) lifts the
  conversation's and each turn's spending caps, and `on` ends either early. A
  change for a while lasts 7 days at most, ends if the clock is set back to
  before it, and replaces the one before it. `/budget` (or `status`) shows
  every cap in force and when a temporary one ends.
- haest-core: `Ledger::set_temporary_caps(caps, until_ms)`, conversation caps
  that end by themselves at a moment of the wall clock, and
  `Ledger::temporary_caps`, the ones in force (`ledger::TemporaryCaps`: `caps`,
  `until_ms`). Never in a `LedgerSnapshot`: a resumed conversation has its
  lasting caps. An empty override ends them early, `Ledger::set_cap` replaces
  the one for its cap, `Ledger::restore` ends them all, and the 80% warning is
  heard again once they end.
- haest-providers: the catalog's direct `mistral:` rows, `mistral:mistral-5-flash`
  and `mistral:mistral-5-nano` (Mistral 5, Public Preview; 1M window, 256K
  output, Mistral's list prices $0.21 / $0.60 and $0.105 / $0.30 per million
  tokens), and the `mistral` provider now books their cost. With
  `MISTRAL_API_KEY` set, an adopted `mistral`, `mistral-flash` or
  `mistral-nano` alias starts on them before OpenRouter (a conversation
  already on OpenRouter keeps its provider). The rows list no effort levels
  and no output cap, so the catalog sets neither a `reasoning_effort` nor a
  `max_tokens`: the API's accepted values are unmeasured, and a free-plan key
  gets `403 This model is not available in your subscription tier` for both,
  so the rows are checked against Mistral's model pages and OpenRouter's
  listing, not a completed run (the ids resolve: the API says "not available
  in your tier", not "not found").
  `catalog/aliases.json` proposes `mistral` (Mistral 5 Flash),
  `mistral-flash` and `mistral-nano`; `mistral-large` stays. The catalog is
  revision 4. docs/environment.md says how to keep requests in the EU:
  `OPENROUTER_BASE_URL=https://eu.openrouter.ai/api/v1` (OpenRouter's Business
  or Enterprise plan; whole provider) or the direct rows.
- haest-workspace (EXPERIMENTAL, detach): `JobWrapper`,
  `RealWorkspace::with_job_wrapper`, `run_job_wrapper` and
  `JobWrapperError` (opaque: its message says why): a durable run's
  detached job runs under a program the host names, which serves
  `run_job_wrapper` with the arguments the workspace gives it. One process
  per job, in Rust: the command's parent, its output's writer and its
  watchdog (threads), which starts no process once the command runs. A
  wrapper that refuses its job still ends it (126) and says why in its
  output; a watchdog that panics ends the job as killed (128 + 9). On
  Linux the command dies with its wrapper (`PR_SET_PDEATHSIG`). A new
  `testing` feature (outside semver) has `job_wrapper` and
  `serve_job_wrapper`, a test binary as the wrapper, for the tests of a
  crate that starts durable jobs. haest-runtime: `World::with_job_wrapper`,
  which the real workspace gets. haest-cli: `haest --job-wrapper <args>`
  serves it, first thing in `main`, before the command line is parsed, and
  every durable run names it (on Linux as `/proc/self/exe`, so an upgrade
  renamed over the binary does not break it). A flag, so that a haest
  before it, found at the path by a job, refuses it (exit 2) rather than
  read it as a prompt. The arguments keep their first layout, a new one
  goes at the end with a default, and the job's files keep their names
  and formats: an older wrapper still running and a newer haest that
  takes its job on talk only through them.
- Gemini 4 Argon is listed again (`openrouter:google/gemini-4-argon`, a 1M
  window, efforts low, medium and high), with an `argon` alias in the
  proposed aliases (`haest models aliases --adopt`). The
  December refresh dropped it for Carbon, but OpenRouter still serves it as
  Google's flagship reasoning model.
- Cron jobs and durable loops (T184, PLAN D107). With `loops` on, the model
  gets Claude Code's `CronCreate` (`cron`, `prompt`, `recurring`,
  `durable`), `CronDelete` (`id`) and `CronList`: a prompt scheduled on a
  5-field cron expression in local time (`*/5 * * * *`, `3 9 * * 1-5`),
  recurring (30 days, like every loop) or one-shot (`recurring: false`). A
  job is a loop: `/loop` lists and stops it, and `CronList`/`CronDelete`
  see `/loop`'s loops too. With `durable` on, every loop (fixed,
  self-paced, cron) is kept in the session file (`tool_state` records
  under the run key `loops`) and a resume brings it back: a run missed
  while haest was not running is made once, late, between turns, however
  many runs were missed, and then the loop keeps its schedule; a one-shot job
  that came due meanwhile is not run, and the model asks you about it
  (Claude Code's rule, verified live). A print-mode resume
  (`-p --resume`) keeps them dormant: listed, never run, not waited for;
  the next resume without `-p` runs them. With `durable` off, loops stay in
  memory as before. Session file: new `tool_state` records (key `loops`),
  which older readers skip. User docs: docs/loop.md.
  - haest-runtime, haest-cli: chrono (`clock`) is a new workspace
    dependency, for the local time zone.

- Loops (T182, PLAN D106): Claude Code's `/loop` and `ScheduleWakeup`,
  behind the `loops` setting (off in bare, on in the `claude` and `full`
  profiles; `HAEST_LOOPS`, `--loops`). `/loop 5m check the deploy` (or
  `... every 5 minutes`) runs the prompt now and then on that interval;
  `/loop <prompt>` with no interval is self-paced: the model calls
  `ScheduleWakeup` (`delaySeconds` clamped to 60-3600, `prompt`, `reason`,
  `stop`, `noop`, as in Claude Code) before each turn ends, or `stop: true`
  to end it. `/loop` lists the loops, `/loop stop <id|all>` ends them,
  `/clear` ends every one and says so. A run is a turn of its own, fired
  into the inbox between turns only (never steered into a running one, as
  Claude Code fires its jobs only while idle), counted against
  `max_agent_turns`; while a fixed loop's run waits unread (the gate holds
  it, or a turn runs), its next slots are skipped. A loop lives 30 days (its first run due after that is its last),
  20 at most, in memory only. A self-paced turn that ends with nothing
  scheduling its next run is reminded once, then the loop ends and the
  human is told; a scheduled run keeps the quiet nudge away and `-p`
  waiting. A built-in `loop` skill turns "loop until ..." into a
  self-paced loop. User docs: docs/loop.md.
  - haest-settings: `Settings::loops`.
  - haest-runtime: `BUILTIN_COMMANDS` lists `loop`; `ScheduleWakeup` is
    main's alone, beside Wait and StopCode.
  - haest-core: `Skills::with_builtin` (a host's own skills held in
    memory beside the files, a file of the same name winning) and
    `SkillSource::Builtin`, which `Skills::list` gives them with an empty
    `path`.

- Model aliases (T70). `-m haiku`, `--model glm`, `/model opus`, the
  `subagent_model` setting and an Agent call's `model` take a short name
  as well as a `provider:model` spec. haest has no aliases of its own:
  they are the user's, in `[model_aliases]` of config.toml, each either a
  list of specs or a `{ family, tier }` selector that names the newest
  model of that family and tier in the catalog, on every provider that
  serves it. haest proposes a set (`fable`, `opus`, `sonnet`, `haiku`,
  `astra`, `sol`, `luna`, `grok`, `glm`, `kimi`, `deepseek`, `qwen`,
  `ergo`, `ember` and more, `crates/haest-providers/catalog/aliases.json`);
  `haest models aliases --adopt` writes them in. A model id without its provider
  (`glm-5.4`, `claude-haiku-5-5`) is a name too. A name becomes the spec
  of the first provider haest can use (it has the key: a built-in's, or
  the `apiKeyEnv` a providers.json entry names): the newest generation first, then the provider the conversation
  (or a subagent's parent) is on, then `provider_order`, then the direct
  APIs, then OpenRouter, then the rest. A provider without a key is
  passed over; one whose key command failed is an error, never passed
  over. The session records the spec, never the name.
  - haest-providers: `ModelAliases` (a cheap `Clone` whose clones are one
    set: `set_alias`, `remove_alias`, `set_provider_order` change them
    all), `Alias`, `AliasError`, `ModelAliases::resolved` and `runs_on`,
    `ResolvedAliases` (every alias and what it runs on now, shown a line
    each; an alias counts only where its spec resolves);
    `ProviderRegistry::with_aliases`, and `ProviderRegistry`'s
    `ModelResolver::model_spec_for` resolves names, in any case (`Opus`).
  - haest-core: `ModelResolver::model_spec_for(name, current)`, a provided
    method (the default turns nothing: `resolve` takes the name as it took
    it before), and `ModelError::UnknownModel` (with the names close to
    it) and `ModelError::NoProvider` (with each spec tried and its error).
  - haest-config: `Resolved::user_file`, the user's config.toml the load
    read from.
  - haest-config: the `model_aliases` setting (a table: a name to one
    spec or a list, best first; a later layer's alias replaces an
    earlier one's whole), `provider_order` (a list), `ModelAliasTable`
    and `Loaded::aliases`. An alias it refuses is a note.
  - haest-runtime: `RuntimeInputs::with_model_aliases`,
    `model_aliases` and `with_alias_file`, `Runtime::model_aliases`;
    `/alias` (list them with what each runs on now, show one, set one: for
    the whole conversation at once, and saved with its comments kept in
    the config.toml the host names, which haest's `runtime_inputs` sets to
    the user's) and `/unalias`.
  - haest-tools: an Agent call's `model` may be a name, resolved by the
    hub before the host's `start_member` (`MemberStart::model_spec` holds
    the spec, or the name as given when it cannot be used); one that
    cannot be used is refused with why once the member is built (its run
    hears a failed end), unless the host's run names its own spec
    (`MemberRun::model_spec`). haest-runtime: the Agent tool's `model`
    names the aliases a subagent can run on now.
  - haest-cli: `haest models` lists the aliases and what each runs on
    now; `haest models aliases` lists only them.
  - Meta's Muse (T179): `ember` is Muse Ember, newest generation first
    (1.1, then the first); `spark` is Muse Spark Open.

- A model catalog that updates without a new haest, and aliases adopted on
  request. models.json carries a `revision` (its first key, 1 today) and a
  `format` (1; a reader refuses a later one, saying a newer haest reads
  it). `haest models update [--dry-run] [--force]` downloads models.json
  from the new `catalog_url` setting (user scope only, since prices drive
  the spending caps; default
  `https://raw.githubusercontent.com/haest-werk/haest/main/crates/haest-providers/catalog`;
  30 s at most, and haest connects directly: it does not use
  `HTTPS_PROXY`), refuses one that does not parse, has no revision, lists
  no default model or is not newer than the bundled one ("already at
  revision N"), refuses one older than the catalog downloaded before, or
  to replace one a newer haest wrote (a later format), unless `--force`, prints what it changes (the default model; rows
  added, dropped, changed in price, window, efforts, input or any other
  fact; aliases whose spec moves; why a broken file there is replaced) and
  writes it atomically to `<config dir>/catalog/models.json`, synced to
  storage before the rename. Every haest (cli, acp, gui) loads it at start
  in place of the bundled catalog, whole, when its revision is strictly
  greater; a tie or an older one keeps the bundled catalog and is read no
  further than its revision, so a file an older haest left never stops a
  newer one. A newer file that cannot be read, parsed or used fails the
  load, naming the file and both fixes (`haest models update`, or delete
  the directory; for a later format, a newer haest) (RS-INT-11).
  `haest models aliases --adopt [--overwrite] [--dry-run]` downloads the
  proposed aliases (`{"format": 1, "aliases": {...}}` at `catalog_url`),
  checks each (a key of an alias this haest does not read is passed
  over; two names that differ only in case are refused), and writes them into `[model_aliases]` of the user's config.toml
  as `{ family, tier }`, every other line kept and the file synced to
  storage; an alias the user already has, in any case (`Opus` is
  `opus`), is kept and listed unless `--overwrite`, which replaces it
  whole. Only these two commands use the network (RS-PUB-15).
  - haest-providers: `Catalog::revision`, `Catalog::bundled`,
    `Catalog::builtin_source`, `Catalog::from_published`,
    `Catalog::from_published_if_newer` (a downloaded file read as the catalog that
    takes the bundled one's place, or `None`), `Catalog::install` (a
    set-once override `Catalog::builtin` returns for the rest of the
    process), `CatalogSource`, `PublishedCatalogError` (with
    `NewerFormat`), `CatalogInstallError`; `ModelSelector`,
    `ModelAliases::set_selector_alias`, `AliasError::EmptySelector`.
  - haest-core: `Fs::write_whole_synced`, a provided method (default:
    `write_whole`); haest-workspace's `RealFs` syncs the new file before
    its rename and the directory after. The tools' writes keep
    `write_whole`.
  - haest-config: `Config::catalog_url`, `Config::DEFAULT_CATALOG_URL`,
    `Config::catalog_file`, `Loader::with_downloaded_catalog` (on in
    `Loader::standard`), `ConfigError::CatalogRead`,
    `ConfigError::Catalog` and `ConfigError::CatalogFormat`; a
    `[model_aliases]` entry may be a `{ family, tier }` table (tier
    optional).
  - haest-runtime: `/alias` and `/unalias` reach an alias written in
    another case (`/unalias OPUS` takes `opus` away), as the loader reads
    them.
  - haest-wire: `Inventory::catalog` (skipped when absent), a
    `CatalogInfo` `{"revision", "source": "bundled" | "downloaded",
    "groups"}` with the groups as models.json writes them, and
    `CatalogSource`.

- haest-tools: `JobStatus::TimedOut` (T168), a job killed when its own
  timeout ran out (a Monitor's, or a Bash call's that yielded into a
  job). Its end is told, as an exit is. An expired Monitor reads
  `TimedOut` now, where it read `Exited` with the kill's code; on the
  stream (`--json`, a session's frames) it ends `killed` now, where it
  ended `exited`.
- haest-tools: `JobHub::awaiting()` (T168), whether news the model awaits
  is still to come from a job: a Monitor's lines and end, or the end of
  a Bash call that yielded into a job. haest-runtime counts it as an
  answer due.
- haest-tools: `JobHub::set_task_stop_offered(bool)` (T168), whether the
  agents that start the hub's jobs can call TaskStop; Bash's and Monitor's start
  messages, Monitor's description and the refusal of one job too many
  name TaskStop only then (Breaking changes, below). haest-runtime sets
  it from the tools main is offered.
- haest-tools: `JobHub::set_settles_when_idle(bool)` (T169), whether the
  host ends the run once nothing is due (print mode), which kills every
  job still running. Bash's start message for a `run_in_background` job
  then says so, never that its exit will be told (Fixes, below).
  haest-runtime sets it from `BuildOptions::settles_when_idle`.
- haest-tools: with `tool_guidance` on (the `claude` and `full`
  profiles), Bash's description asks for its optional `description` on
  every call, a few words of active voice on what the command does, as
  Claude Code asks of its Bash (T164). Off, Bash reads as in 0.8.0.
- haest-cli: a call that says what its command does (Bash's or Monitor's
  `description`) is headed by that in the terminal, the TUI, the spinner
  and a subagent's line; its block shows the command dimmed on the row
  under it, and a command of many lines its first, with the whole in
  `/expand` and Ctrl+O (T165). A call with no description shows as before.
- haest-durable: `DurableSession::wake(Woken)`, new: records a wake on
  the waiting run and reads it back in one call, the file as the truth.
  It fails with `haest_durable::WakeError` (`#[non_exhaustive]`): the
  states (`Woken`, `NotWaiting`, `OtherEvent`), `TooBig` (an event's
  payload over `MAX_PAYLOAD_BYTES`), `Read` (the file could not be read
  first, nothing written), `Write` and `NotShown` (the record is not in
  the file), and `Unknown`.
  haest-runtime: `WakeError::Unknown`, the wake may or may not be
  recorded because a write reported failure and the session file
  cannot be read to tell.
- haest-providers: GPT-6.3 Astra has a catalog row, over OpenRouter
  (`openrouter:openai/gpt-6.3-astra`) and direct (`openai:gpt-6.3-astra`), so
  a direct run books its spend and the TUI budget footer counts it (it booked
  $0 with no row). Both are priced as OpenAI's model page and OpenRouter's
  `/api/v1/models` state (2026-12-12): $8 per 1M input tokens, $0.40 cached,
  $10 for a cache write (the 30 minute tier) and $40 output, on a 1,050,000
  token window; the direct row's output cap is 128,000. Not priced: the
  over-272K-token band ($16 / $0.80 / $20 / $60), which `ModelPricing` has no
  field for, so a prompt that long books at the base price; and the 12 hour
  cache write ($20), which haest does not ask for.
- haest-core, haest-config and haest-tools: main's SendMessage
  to a subagent that ended and has idled past its cache's lifetime less
  30 seconds is refused unless it sets `wake_up: true`
  (T148; Jonas 2026-12-12: "require wake_up: any agent that has been idle
  for more than cheap cache time", "to not overflow re-cache costs"). The
  lifetime is the one the subagent's last model call cached its history
  for (T154), so the threshold is 4m30s on the default five-minute cache
  and 59m30s with `[cache] history = "1h"`; a set
  `subagent_wake_minutes` overrides it, and a subagent whose requests
  cache no history (`history = "off"`) is never asked, since a resume
  costs the same at any time, unless its provider is taken to cache by
  itself, for at least five minutes, whatever the plan says
  (`Provider::caches_by_itself`, new, false by default): OpenAI's own API,
  and OpenRouter's models that take no breakpoint but Qwen's. That is an
  assumption, since OpenRouter does not promise which of its providers
  cache: it errs towards asking for `wake_up` on a cache that may be cold.
  The threshold counts from when the subagent's last model call started,
  not from when its answer came back. A resume past it
  reads the whole history again at full price. The refusal
  (`AgentError::NeedsWakeUp`, new) says the cache is cold, about how many
  tokens a resume reads again (what the subagent's last model call read),
  and names the flag. Under the threshold a resume needs no flag, whatever
  the ending; the idle time starts when the subagent's turn ends and is
  the longer of what the monotonic clock and the host's wall clock say, so a
  laptop's sleep counts. A
  subagent whose model has no cache to lose (its price says a cache read
  costs no less than uncached input) is never asked, one with no price is
  taken as cached, and one a restart brought back from disk is taken as
  cold. The person's own message is never refused. 0 turns it off. New:
  `SubagentCaps::wake_after`, a `WakeAfter` (`FollowsCache`, the default;
  `After(Duration)`; `Never`; `WakeAfter::checks`), the
  `subagent_wake_minutes` setting (unset by default; a
  number of minutes, a fraction too, as every time setting is; 0 is
  `Never`, and `After(Duration::ZERO)` is equal to it),
  `CachePlan::history_ttl`,
  `Agent::cache_refreshed_ms`,
  `AgentMessage::wake_up` and `with_wake_up`, and SendMessage's optional
  `wake_up` boolean (Claude Code's parameters stay). SendMessage's and the
  Agent tool's descriptions teach it, so the tool listing changes.
- haest-core and haest-tools: a subagent that ended and is kept to be
  resumed gets main's idle treatment of its prompt cache (T154; Jonas
  2026-12-12, ANVIL t152-followups Q8): with `[cache] keep_warm` on it is
  pinged before its cache expires, for at most `keep_warm_minutes` after
  its own last model call, and with `compact_before_expire` on it is
  compacted, on disk too. The hub runs each subagent's on a task of its
  own, whatever main is doing: during main's turns too, and while a host
  holds its session (a line prompt waiting). A tick that hangs or panics
  (logged, naming the subagent) holds up no other subagent's. Each ping and compaction is
  on the conversation's spend, as main's are; a ping keeps the cache warm
  from when it was sent, so a subagent kept warm needs no `wake_up` to be
  resumed. A provider that refuses a pre-warm is told once for each
  subagent kept before the first refusal; once one was refused, later
  subagents on the same model and effort are not pinged. Its ticks stop
  when it is let go (`/clear`, resumed as often as it may be, or pushed
  out of memory by newer ones), a tick running then included, and all of
  them end with the hub, which a tick in flight does not keep alive. A
  resume while a ping or a compaction is out stops it and waits for it. A subagent's own agent tools now hold its hub weakly, so one
  kept with its agent does not keep the hub alive. A warning from a
  subagent's turn names it: `Subagent "scout-1": ...`. A time the model
  reads from the agent tools or Monitor that is not whole minutes says
  minutes and seconds ("4 minutes 30 seconds"), no longer a count of
  seconds ("270 seconds").
- haest-core and haest-providers: a model's own output cap (T147). A
  catalog row takes `"maxOutputTokens"` (`ModelInfo::max_output_tokens`,
  set with `ModelInfo::with_max_output_tokens`; 0 clears it). A turn's
  model calls send it whenever the host sets no cap of its own
  (`SharedDeps::max_output_tokens`, the `max_output_tokens` setting), and
  so do subagents, side questions and compaction's summaries; the cap
  the host sets still wins. Calls that already sent
  no cap still send none, such as WebFetch's prompt call to its model.
  The bundled catalog gives the direct Claude rows Claude Code 2.1.327's
  numbers: 128,000 for `anthropic:claude-opus-5-5`, `-sonnet-5-5`,
  `-haiku-5-5` and `-fable-5-2`. A model with no cap in its row keeps
  its provider's default: 32,000 on `anthropic:`, no field on
  OpenRouter and the other dialects. Claude Code's 64,000 tier (Opus 5,
  Sonnet 5, Opus 4.6 to 4.8, Fable 5 and 5.1) has no catalog rows yet,
  so those models keep 32,000 on `anthropic:`. The OpenRouter rows name none, so
  what OpenRouter is sent does not change. `clamp_max_tokens` lowers the
  row's cap as it lowers yours.
- haest-cli: the TUI's second row under the composer shows the
  conversation's spend against its budget at the right, `$2.4345/$20`
  (T147; Jonas 2026-12-12), before the key for a new line. It is dim
  under 70% of the cap, in the warning's color from 70% and in the
  error's from 90%, Claude Code's context-bar thresholds. It follows
  `/budget <usd>` as soon as the cap is set. It shows in every profile
  whenever `max_conversation_usd` is above 0, and is left out with no
  cap. While it shows, the cost line drops its `session $X` figure. On
  a narrow terminal the key goes first, then the spend's left side is
  cut; the budget stays while the row holds it.
- haest-wire and haest-session: the status snapshot carries the
  conversation's USD cap, `Snapshot::max_usd` (JSON `maxUsd`, absent
  with no cap or a cap of 0), filled from `DrivenStatus::max_usd`
  (`Ledger::caps().max_usd`). A new cap goes out in a status frame as
  it is set. An older peer ignores the key.
- haest-providers: providers.json takes `"type": "openai-responses"`
  (T135): the entry's server speaks the Responses API through
  `ResponsesProvider`, as the built-in `openai` provider does, with the
  entry's `baseURL` (`<baseURL>/responses`), key, `headers`,
  `sessionHeader` (`x-opencode-session` under `opencode.ai`) and
  `pricing`. For a gateway serving models that mark their text's phase,
  such as OpenCode Go's Muse models (OPENCODE-PARITY.md, Route C). New:
  `Dialect::OpenAiResponses`, `CustomProviderConfig::openai_responses`.
- haest-providers: the Responses route (the built-in `openai` provider,
  and an `"openai-responses"` entry) keeps each assistant message item's
  `phase` on its text part (`AssistantPart::Text::phase`, T135), as its
  start or its final form says it (a word haest does not know says
  nothing; an explicit `null` clears it), and sends it back on that
  text's history item, as OpenAI asks for its newer models. A text with
  no phase (from another provider, or saved before this release) goes
  back with one from its place: `commentary` before its answer's first
  call, `final_answer` in an answer that calls nothing; measured on
  muse-ember-1.1-free, unlabelled history made it stop on a progress
  note at 30% of real push points, labelled history at 3%. To a Muse
  model (the provider `meta`, or a model id with a segment starting
  `muse-`, as OpenCode tells them) a commentary text that follows a call
  of the same answer goes without its phase: those models refuse a
  commentary replayed while a call waits for its output.
- haest-core, haest-providers and haest-runtime: the quiet nudge (T135,
  PLAN D101; subagents too since T142, PLAN D102; opt-in at every level
  since T171, PLAN D103, Jonas 2026-12-16). A model that opts in (its
  catalog row: the built-in Muse rows do, no other; a providers.json
  entry; the `[quiet_nudge]` table's `include`) gets
  one user message when a reply with visible text and no tool call
  would end its turn at a real end, asking it to take a step it only
  described or to reply with nothing. A real end: no steering landed, the
  turn not stopped, out of time or winding down, not right after a call
  that asked the human (a tool that says it is `interactive`: the model
  asked, and waits for the person's next input), and nothing the agent
  started can still wake it as this host wakes it: for the
  conversation's main agent an answer that is due (a subagent, a
  Monitor, a Code program in the background) always, and a plain
  background job only where its exit notice runs a turn (not print
  mode, which ends once nothing is due) and only one the turn started;
  for a subagent nothing, since its run is its one turn and what it
  started tells main once it ends. A subagent's handback is the last
  answer it showed, never the hidden reply. Once a turn, a durable
  resume included. The
  reply stays in history, marked `hidden`, and is shown only if it calls
  a tool: its text and thinking are held until its first call streams,
  and a reply with no call that did not fail gets no
  `LoopEvent::Assistant` (it does not get the empty-reply re-prompt
  either). The nudge's notice (`LoopEvent::Guard`) is held with its
  reply: told right before the reply's text once it calls a tool (or
  fails), so the human sees why work started again, and never for a
  hidden reply, so a finished answer shows nothing more, live in every
  front-end (the CLI, `haest attach`, haest-gui, ACP, the JSON event
  stream) (T142). The empty-reply re-prompt's notice is told as it is
  sent. `turn.end`'s `answer`, the anvil questions, and a history drawn
  again (`haest attach`, haest-gui, an ACP `session/load`) read past the
  loop's own messages, as the turn went by (`messages::went_by`): a
  nudge is drawn as its notice, a quiet nudge only before a reply that
  showed, a hidden reply not at all. New: `ModelInfo::nudge_text_end` (absent
  from a row: false) and `with_nudge_text_end`,
  `ModelFacts::nudge_text_end` (default: the row's, and false for a spec
  with no row, as every answer of a host that knows nothing of a model
  leaves the loop as it is; so does haest's `CatalogFacts`),
  `AgentHooks::can_wake` (default false; the runtime's main hooks answer
  it, and a subagent's own hooks answer for its run),
  `messages::went_by` (the messages a history drawn again draws),
  `Tool::interactive` (default false; no built-in tool is: ExitPlanMode's
  approval is its own call's answer), haest-mcp's
  `McpServerConfig::interactive_tools` and `with_interactive_tools` (an
  MCP tool is interactive only when its server's config names it, in
  `.mcp.json` as the server's `interactiveTools: ["dialog"]`: MCP has no
  annotation that says it), `BuildOptions::settles_when_idle`
  (haest's print mode sets it: a job's end wakes nothing there),
  haest-tools' `JobHub::begin_turn` and `JobHub::running_this_turn` (a
  job is its turn's, by turn: a durable run's resume takes the jobs that
  run started, in another process too, as its own), `messages::Nudge`
  (`guard`, `empty_reprompt`, `quiet`), `Message::from_loop`,
  `messages::last_answer` (the answer that ended
  the turn, past the loop's own messages), a providers.json key
  `nudgeTextEnd: {"<model id>": bool}` that stands in place of the row's
  for the entry's models (`true` opts one in, `false` out; a model it
  does not name keeps the row's say, and one with no row gets none)
  (`CustomProviderConfig::nudge_text_end`, `with_nudge_text_end`,
  `EntryProblem::NudgeTextEnd`), and the setting `[quiet_nudge]`
  (`HAEST_QUIET_NUDGE`, `--quiet-nudge`; haest-settings' `QuietNudge`,
  `Default`, `QuietNudge::nudges(spec, opted_in)`, `Settings::quiet_nudge`): `include` opts models in and `exclude` opts
  them out (both default none; exclude wins), model-spec patterns checked
  as `[cache.models]` keys are (an exact spec, or a prefix ending in
  `*`). A model is nudged when `exclude` misses it and `include` or its
  own facts opt it in: the user's switch for any model, a built-in
  provider's included (PLAN D103). No profile sets either key. On a model
  nothing opts in, a text reply ends the turn as in Claude Code: on Claude
  and ergo the nudge did harm (T171). docs/turn-end.md has every switch
  and why.
  haest-core's scripted provider says "out of script on the quiet nudge"
  when its script runs out on one.
- haest-transport: `TransportError::HelloTimeout`, new: a dial that
  gets no hello within two seconds fails with it, where
  `connect_session` waited forever (`running_sessions` already
  skipped such a socket). A session writes its hello as it accepts a
  connection, so a working session is unaffected; `haest attach` and
  `haest ctl` to a wedged session now fail in 2 s, not hang.
- haest-settings, haest-config, haest-tools, haest-runtime: a foreground
  Bash call yields into a background job after `bash_yield` (T93), a new
  `[timeouts]` setting (default 10s; `bash_yield = "off"` turns it off).
  A command still running at the yield comes back at once with its
  background start message and runs on as a job: its exit is announced
  when it ends. A command finishing inside the window returns inline
  exactly as before, with no exit notice behind it. A Code program's
  own Bash calls never yield. `haest-settings`:
  the `bash_yield` key of `TimeoutSettings`. `haest-tools`:
  `BASH_YIELD` and `BashOptions::with_yield`.

- haest-wire, haest-session, haest-core, haest-cli: what waits, by its text
  (T3). The wire's `status` frame gains `waiting` (additive, absent while
  none): the texts of the first few inputs waiting for a turn (at most 5,
  each cut to 200 chars, a cut one ending in `…`): what was steered into
  the running turn and has not landed yet first (as rewritten), then the
  session's queue and deferred submits (`Snapshot::waiting`);
  `Snapshot::queued` still counts them all.
  haest-core: `AgentControl::queued_texts()` reads the steered-unlanded
  texts. The TUI's pane lists them above the activity row, one row each
  (`queued  <text>`, a `+N more queued` tail past three), instead of the
  activity row's `N waiting` count; at the line prompt a peer's mid-turn
  input is one dim `queued: <text>` line when it arrives.
- haest-settings, haest-config, haest-session, haest-runtime: the
  `queued_input` setting, what becomes of a message sent while a turn runs:
  `steer` (the default, as before for every wire peer; the TUI's pane held a
  line typed mid-turn until the turn ended, and now sends it at once, drawn
  as the human's turn where it lands) joins it to the turn at its next step,
  `after_turn` has it wait for the turn's end and run as a turn of its own,
  in the order sent. It covers every front end alike (the TUI, `haest
  attach`, `haest ctl send`, a peer over `--stdio`): the session decides.
  A slash command sent during a turn is never steered as text; it runs as a
  command once the turn ends. haest-settings: `QueuedInput` and
  `Settings::queued_input`. haest-session: `Driven::steers_input` (default
  `true`), asked as each turn begins; haest-runtime's `Runtime` answers it
  from the setting. The `claude` and `full` profiles need no change:
  `steer` is the default.
- haest-core: a skill may name the harnesses it is for (`agents: [claude]` in
  its frontmatter, a list or one comma-separated string). Absent means every
  harness; haest's skill scan keeps a named skill only when the list names
  `haest` (any case), per file before dedup, so a skill for another
  harness in a shared skills dir is neither offered by haest nor shadows a
  generic skill of the same name. Present but unreadable (a number, a
  mapping, an empty list) names nobody. Other harnesses ignore the field
  (Claude Code ignores a frontmatter field it does not recognize); the
  strict Agent Skills validators accept only the spec's six fields, so a
  skill carrying `agents` is for local dirs.
- haest-tools: `WebFetchModel` (and `WebFetchModelRef`), the plug a
  WebFetch prompt runs on, wired with `WebFetchTool::with_model` or
  `BuiltinOptions::with_web_fetch_model`; `AgentToolOptions::with_jobs`
  gives TaskStop its job hub. The runtime wires its
  subagent-or-conversation model for WebFetch and charges it to the
  conversation's ledger.
- haest-providers: the catalog lists Meta's Muse Ember 1.1: `openrouter:meta/muse-ember-1.1`
  in the Meta group and `opencode-go:muse-ember-1.1` in the OpenCode Go group (both
  providers retired the free `:free` and `-free` ids on 2026-12-17).
  Window, inputs and effort levels are each provider's own; OpenCode Go publishes no
  `mandatory`, so the row copies the OpenRouter one.
- haest-core: a turn ends on a reply with no tool call, as Claude Code's
  does (T92; PLAN D99). The default prompt carries Claude Code's
  final-message and end-your-turn lines; a finished reply with no visible
  text gets one re-prompt ("produce a user-visible response"), and a
  second empty reply ends the turn. No tool is called to end a turn, in
  any run kind (`-p` included), and sub-agents end the same way (T95).
- haest-core and haest-wire: `LoopEvent::ToolCallShown { id, kind, canonical }`,
  the `tool_call_shown` frame. A host draws a call from it: the tool's own
  `Tool::kind` and `Tool::canonical_input`, told once per call right before the
  `assistant` frame that holds the call (a call of no tool is `agent.unknown`
  with its input as given). Before it nothing sent them, so a host re-derived
  both from the tool's name. Additive on `v: 1`; a reader that skips unknown
  frame types is unaffected.
- haest-tools: the `Agent` tool states a canonical input (`agent`, `prompt`,
  `description`, `name`, `model`, `runInBackground`).
- haest-providers: the catalog's `OpenCode Go` group, 17 `opencode-go:<model>`
  rows for the frontier and flash models it already offers over OpenRouter
  that OpenCode Go serves, with Go's own window, inputs and effort levels and
  no price (Go books `0` inside the subscription). A `providers.json` entry
  named `opencode-go` gets its window from them instead of the 200K fallback
  (`OPENCODE-PARITY.md`).
- haest-core, haest-settings, haest-config and haest-runtime: a per-response
  output token cap, `max_output_tokens` (`HAEST_MAX_OUTPUT_TOKENS`,
  `--max-output-tokens`, `CapSettings::max_output_tokens`,
  `SharedDeps::with_max_output_tokens` / `AgentDeps::with_max_output_tokens`).
  Unset or `0` keeps the provider's default (32,000 on Anthropic's Messages
  API, omitted elsewhere); a positive value is sent as `max_tokens` on
  Anthropic and Chat Completions / OpenRouter and `max_output_tokens` on
  OpenAI Responses, across normal turns, subagents, side questions and
  compaction summaries, while internal cache pre-warms keep their own cap
  (`0` on Anthropic, `1` on OpenRouter). Reasoning models count thinking and
  reasoning tokens toward this cap alongside visible output.
- haest-tools, haest-mods, haest-settings, haest-config and haest-runtime:
  a Monitor tool and the `monitor` setting (`Settings::monitor`,
  `BashOptions::with_monitor`), off by default and on in the `claude` and
  `full` profiles. With background jobs (the real workspace and Bash),
  Monitor runs a command in the background and tells the agent that
  started it each line it prints as it comes (lines printed together as
  one message), then how it ended and how many lines it told. It is
  killed after its `timeout` (5 minutes unless the call asks for up to
  30) and says it expired; one that prints more than 120 lines in any
  minute is stopped and says why. It is a job: KillShell stops it, with
  nothing more said (what it printed as it died included), and
  BashOutput reads all it printed. Its description teaches when one
  message needs no Monitor (one foreground Bash call that waits), never
  to start one to wait for a subagent, to go on working or end the turn
  once it runs (never to sleep or poll for it), line-buffered filters,
  and matching every way the watched thing can end. A subagent's Monitor
  tells that subagent while it runs, and the subagent is told so. Its
  command asks before it runs as a Bash command does: `SHELL_TOOLS`, the
  tools the approval mod judges, is now `["Bash", "Monitor"]`. A hook
  that matches the tool name `Bash` does not see it. A `-p` (or
  `--json`) run waits for a Monitor until its end is told, as it waits
  for a background subagent, so its lines reach the model; it still
  does not wait for a plain background job, which may never end.
  `JobHub::awaiting()` says whether one runs (or a yielded Bash call,
  T168), a host's handler that panics as it ends notwithstanding. The `freehand` profile
  turns it off, and `tool_guidance` too.
- haest-tools: `JobHub::set_subagents(&SubagentHub)`: a job a subagent
  starts tells that subagent of its end while it runs, and the inbox once
  it ended; Bash's answer to a subagent that starts one says so. The
  subagent hub is held weakly.
- haest-settings, haest-config, haest-runtime and haest-tools: a
  `tool_guidance` setting (`Settings::tool_guidance`), off by default and on
  in the `claude` and `full` profiles. On, the Agent tool's description
  teaches delegating: that it is how a subagent runs on any
  `provider:model`, never another agent program started through Bash
  (outside the conversation's caps and approvals, where SendMessage and
  StopAgent cannot reach it); when to start one and when to do the work
  yourself; how to brief one; to give subagents that edit files sets that
  do not overlap; that background subagents run side by side while
  foreground calls in one reply run one after another, and a foreground
  call is for a single answer the next step needs, and several at once
  are each started with run_in_background; not to poll, sleep on, redo
  or guess a background subagent's answer, and, in a subagent's own Agent
  tool, that such an answer reaches it only while its turn runs, so it
  starts one in the background only beside work of its own; and what
  stops each subagent (each cap that is on, a bigger budget where one can
  raise them, and how many resumes). Bash with background jobs teaches
  waiting: one call that exits once the condition holds, within the call's
  timeout, never a series of calls that sleep and then check. Off, both
  read as in 0.8.0, and a Code program's Agent line reads as in 0.8.0
  either way. A host sets the same with `AgentToolOptions::with_guidance`
  (from its `SubagentParent::agent_tool_options`) and
  `BashOptions::with_guidance`.

- haest-providers: the built-in `anthropic` provider takes a Claude.ai
  subscription's one-year `CLAUDE_CODE_OAUTH_TOKEN` (from `claude
  setup-token`) and sends it as `Authorization: Bearer` with Claude Code's
  OAuth betas (`claude-code-20250219`, `oauth-2025-04-20`) and client
  headers (`user-agent: claude-cli/2.1.327 (external, cli)`, `x-app: cli`,
  `anthropic-dangerous-direct-browser-access: true`, and the session's
  `x-claude-code-session-id`). `ANTHROPIC_AUTH_TOKEN`, a gateway's bearer
  token, wins when set and gets only the bearer header; then the OAuth
  token; then `ANTHROPIC_API_KEY`, unchanged. Each token name also accepts
  haest's `HAEST_` prefix and its `_COMMAND` form. A source that is set but
  cannot be read fails the provider rather than falling through to a later
  credential. The OAuth path is for a personal Claude.ai login: it relies on
  Claude Code's client identity, which Anthropic can change.
- haest-config: a built-in `freehand` profile (`--profile freehand`), after
  the Freehand paper (arXiv 2612.02442): Bash on the real disk, and
  TaskStop for its background jobs (T169), with no other built-in tool and
  no Monitor, Code, agents, web search, image generation, project MCP
  servers, mods, skills, instruction files or ANVIL, and a short identity that
  sets no workflow, with the paper's history the model edits and its meter
  of tokens, cost and time (`history_file` and `meter`, below). Your
  approvals, hooks and `mcp_config` servers still apply. `evals/code`
  compares it with `--arm freehand`.
- haest-settings, haest-config and haest-runtime: two settings after the
  Freehand paper, both off by default and on in the `freehand` profile.
  `history_file` (`Settings::history_file`): before every model call of the
  conversation's own agent, once the mods' `model.before` ran, haest writes
  its history to `<data_dir>/spill/<session id>/history.json` as
  `{"messages": [...]}`, each message in the session file's form and each
  image or document as a short placeholder that names it, and the system
  prompt names the file. When the model changed it (with its shell), the
  next call sends the model's version, the placeholders it kept filled back
  in, then the messages added since haest wrote it (the answer that ran the
  edit and its tool results); the session file records the new history,
  and the model and the human are told it was loaded. An edit that is not
  that JSON, names media haest does not hold, leaves a tool call without
  its result or a result without its call, or is over 8 MiB, is not taken:
  the history stays and both are told why, once. A media part must stay a
  placeholder of media haest holds: bytes the model writes in are refused.
  haest never reads or writes the file through a link: a symbolic link or a
  second hard link in its place is refused, and the next write (a new file
  renamed over the path) replaces it; the first write removes the new files
  a process killed mid-write left beside it. When the API rejects a call
  with an edit as malformed (a 400), the turn ends, and the history from
  before the edit comes back as it ends, with what was added since and a
  note telling the model why, recorded in the session file before a `-p`
  run exits, as Freehand reverts it (Freehand retries within the turn;
  haest's loop ends the turn on a failed call). A /clear or a rewind makes
  what the file held no edit of the new history. The compaction check waits
  a step after an edit, since the last answer measured the history before
  it. `meter` (`Settings::meter`): after each step that ran tools, a user
  message with the step, the context size (and window), the tokens and
  cost so far (to four decimals under $1) and the time elapsed since the
  session's first record, which also carries what haest says of an edit.
  On a resume the steps, tokens and time are the session's, as the cost
  is. A subagent gets neither.
- haest-core: `Fs::read_plain(path, max)`, a read of a file only when the
  path names it itself (no symbolic link followed) and no other name links
  to it, for a file a host reads where a program it runs may write. The
  default refuses what `read_link` reads as a link; haest-workspace's
  `RealFs` opens with `O_NOFOLLOW` and checks the file it opened.
- haest-core: `Agent::push_message`, one message added at the end of
  history by a host, without `on_message` and without letting go of calls
  held open, as `replace_history` does.
- haest-core: `ReplayedSession::answer_count` and `answer_usage`, how many
  answers a session file holds and the tokens they used, the ones a
  compaction, a history edit or a rewind dropped too, and
  `ReplayedSession::started_ms`, the `t` of the file's first record that
  has one (Breaking changes, below).
- haest-core: `SessionRecord::History { t, messages }`, the session file's
  `history` record: the history was replaced whole, and replay starts over
  from its messages. Each media part's data in it is a placeholder (`<media
  <16 hex digits: the 64-bit FNV-1a of the base64>, <decoded size> bytes,
  kept by haest>`) naming the media of a `message` record before it, so the
  bytes are in the file once; replay puts them back, and counts a record
  that names media none holds in `corrupt_lines` and leaves it out. A
  rewind to a message before it drops it, as it drops a compaction
  (Breaking changes, below).
- haest-runtime: `/disable-tool <name>` and `/enable-tool <name>` (D92), and
  `Runtime::set_tool_refused` and `Runtime::refused_tools` under them. A
  refused tool stays in the list the model is offered (so the provider's
  prompt cache holds) and every call of it, main's, a subagent's or a Code
  program's, is answered as refused before any mod or approval is asked.
  Any tool the conversation has may be refused, a deferred one and
  ToolSearch and CallTool included. This is not haest-mods'
  `Mod::disabled_tools`, which hides a tool from the list. `/disable-tool`
  alone lists the refused ones. The set is the conversation's: a `/clear`
  keeps it and the session file saves it, so a resume does too. A name the
  conversation has no tool of is the new `UnknownTool` error, which lists
  the real ones (its message the first 20, and the tool spelled in another
  case: `bash`, `Bash`). `ask` is no tool here: asking is ANVIL, turned off
  with the `anvil` setting.
- haest-core: `SessionRecord::RefusedTools`, a `refused_tools` line in the
  session file (`{"type":"refused_tools","t":...,"tools":[...]}`, the whole
  set, the last one wins), and `ReplayedSession::refused_tools`. An older
  haest skips the line; a file without it refuses nothing.
- haest-providers: the catalog lists Amazon's Ergo 1.0 over OpenRouter
  (`openrouter:amazon/ergo-1.0`): text in, reasoning always on (Amazon
  Bedrock answers a request that turns it off with a 400). Its window and
  effort levels are what OpenRouter serves. No price: OpenRouter reports
  each call's cost.
  To prefer Bedrock for it, set `provider_routing` in your own config, e.g.
  `{"overrides": [{"match": "amazon/ergo-*", "favorites": ["amazon-bedrock"]}]}`;
  that is a preference, since a favorite is tried first and the others stay
  as fallbacks.
- haest-providers: the catalog lists each lab's current models (2026-12-08).
  New over OpenRouter: GPT-6.2 Astra, Astra Pro, Sol and Sol Pro; Gemini 4
  Carbon, Neon and Hydrogen; Muse Ember; Inkling 2 Small; DeepSeek V4.1
  Flash 1017; GLM-5.4; Qwen4 Max and Qwen4 35B A3B; MiniMax M4 and M3.1
  Flash; Step 5; Tencent Hy4. New direct row: `openai:gpt-6.2-sol`, at GPT-6.1
  Sol's prices, which OpenAI says 6.2 keeps (`openai:gpt-6.1-sol` stays, so a
  run pinned to it is still priced). No longer listed, each replaced by a
  newer row above: GPT-6 Astra, GPT-6.1 Sol and Sol Pro over OpenRouter,
  Gemini 4 Argon, Gemini 3.8 Flash, Muse Spark 1.3, DeepSeek V4.1 Flash (0910)
  and V4 Flash 0731, GLM-5.3 and 5.3 Prime, Qwen3.8 Max and Max Prime, MiniMax
  M3, and Step 5 (preview), which OpenRouter no longer serves. A spec that is
  no longer listed still runs, as any spec outside the catalog does: haest
  then assumes a 200K window unless the `context_window` setting says
  otherwise, and has no row saying whether its reasoning can be turned off.
- haest-providers: an opt-in clamp for a call the key's credit cannot pay
  for. OpenRouter refuses one whose output cap costs more than the key has
  left with a 402 that says "can only afford N". With
  `with_max_tokens_clamp(true)` (new on `ProviderRegistry`,
  `CompatProvider`, `AnthropicProvider` and `ResponsesProvider`) the call is
  sent once more with its output cap (`max_tokens`, or the Responses API's
  `max_output_tokens`) lowered to N, rounded down. Only a cap the caller
  set (`ProviderRequest::max_tokens`) is lowered, in every dialect: a
  request with none is not given one, and a default the dialect fills in
  (the Messages API's 32,000) is not lowered; its 402 is the refusal. Only "can only afford" followed by a plain number is read: any
  other message, an amount of 0 or not below the cap asked for, or a second
  such 402, is the refusal as before. So is an amount not above the
  request's thinking budget (`thinking.budget_tokens`, which the Messages
  API wants below `max_tokens`), and the error then says so. Off by
  default.
- haest-core: `ProviderEvent::MaxTokensClamped { from, to }`, which such a
  provider streams before the answer. The loop, a compaction summary and a
  side question tell the human through `AgentHooks::on_warning`, naming
  both caps: a side question tells the conversation's hooks nothing else.
- haest-config: the setting `clamp_max_tokens` (`HAEST_CLAMP_MAX_TOKENS`,
  `--clamp-max-tokens`), which turns that clamp on for every provider. Off
  by default; on in the built-in `claude` and `full` profiles.
  It acts only on an output cap you set (`max_output_tokens`), in every
  dialect, Anthropic's default of 32,000 included.
- haest-core: `AssistantMessage::error_kind`, an `ErrorKind` (`payment_required`,
  `rate_limited`, `overloaded`, `context_length`, `unauthorized`, `forbidden`,
  `content_policy`, `timeout`, `invalid_request`, `other`) beside
  `error_message` for a call that failed, so a host branches on a kind where a
  person reads the words. The session file and `--json` carry it as
  `errorKind`, left out when there is none; a kind a newer haest wrote reads
  as `other`. haest-providers sets it from what the API said (OpenRouter's
  `error.metadata.error_type`, else `error.code`, else the generic
  `error.type`, else the status; Anthropic's "prompt is too long" is
  `context_length`), also for an error chunk in the middle of a stream.
  haest-cli says what to do about a failed call of a known kind, in a dim
  line under it: a spent key limit (402) says there is no credit to spend.
- haest-core: `TurnOutcome::error_kind` and `LoopEvent::TurnEnd`'s
  `error_kind`, the `ErrorKind` of the failed model call that ended a turn.
  `RunEnd` and `RunOutcome` carry it too, and `RunEnd` now keeps `limit` in its `run_end` record, so a stored
  durable result says which cap stopped it. New `LoopEvent::turn_end(end,
  usage, duration_ms)` makes a `TurnEnd`, `LoopEvent::to_turn_outcome()`
  reads its ending back, and `RunOutcome::to_turn_outcome()` gives a durable
  run's ending as `Agent::run` would. On the wire `errorKind` (and a
  `run_end` record's `limit`) is optional and left out when there is none; a
  line an older haest wrote still reads, and a kind a newer one wrote reads
  as `other`.
- haest-core: `TurnOutcome::wound_down`, the `Meter` a turn was told to wind
  down on (`haest_core::wind_down`), on every meter, whether or not a
  setting caps it (a host's own threshold on the context's size, say). A
  turn that answers after its wind-down notice ends `EndTurn` with no error
  and no `limit` (no cap stopped it), and `wound_down` says it concluded
  because it was told to. `LoopEvent::TurnEnd`, `RunEnd` and `RunOutcome`
  carry it too; on the wire it is `"woundDown": "turn_usd"` (one word per
  meter), left out when there is none, and a meter a newer haest added reads
  as a wind-down on the context's size (a subagent that wound down never
  reads as one that answered after a downgrade; the meter it names is a
  stand-in).
- haest-tools: `Ending::stopped_early()`, whether a subagent stopped before
  it finished (a cap, a wind-down, a failure, a crash), and the
  `Ending::capped(why, limit)` and `Ending::failed(why, kind)` constructors.
- haest-acp: a prompt whose turn failed answers with an error whose `data`
  names the failure's sort, `{"errorKind": "payment_required"}`, when the
  failed model call named one, so a client can tell a spent key from an
  error worth a retry.
- haest-gui: a turn's end line in a stream says "stopped early, wound down
  (the turn's USD)" for a turn that answered after it was told to wind
  down (a subagent whose Agent card is an error read "end turn"), and names
  the sort of a failure ("error (rate limited)").
- haest-core: `Limit::stop_label`, how a front end names a turn a limit
  stopped on the line that says how the turn ended: the cap, by its
  setting (`capped (max_turn_steps)`). A turn cap or the budget ends a
  turn `max_tokens`, as the model's own output limit does, and a request
  too big ends it `error`, as a failed model call does: the stop reason
  alone cannot name the cap. None for the limits that stop no turn:
  `SandboxEdits`, `ThinkingSummary` and `AgentTurns` (the gate holds the
  next turn instead).
- haest-providers: a built-in `mistral` provider: Mistral's own Chat
  Completions API, key `MISTRAL_API_KEY`, endpoint `MISTRAL_BASE_URL` (else
  `https://api.mistral.ai/v1`), used as `mistral:<model id>`. A `mistral`
  entry in providers.json still wins, and one whose `baseURL` is under
  `mistral.ai` gets the same request. No model is in the catalog yet, so a
  run books no cost and sends no reasoning effort. New `CompatFlavor::Mistral`
  leaves out `stream_options`, which Mistral's request schema does not list
  (it allows no field it does not list), and sends an image as an image and
  a PDF, audio or video as a note, as Mistral's `file`, `input_audio` and
  video chunks are not the OpenAI shapes. Written from Mistral's OpenAPI
  spec; not yet run against the live API.
- haest-providers: every Chat Completions provider reads a streamed `content`
  that is an array of chunks, as Mistral's reasoning models send: `text`
  chunks are the answer, `thinking` chunks the reasoning (before, the answer
  of such a stream was dropped).
- haest-providers: a `providers.json` entry may name `sessionHeader`, the
  header the conversation's session id goes in, for a gateway that routes
  by it; an entry whose `baseURL` is under `opencode.ai` gets
  `x-opencode-session` without naming it. OpenCode's gateway refuses a
  request without one (`MissingSessionID`). A `sessionHeader` that HTTP
  cannot carry as a header name (`""`, `"x session"`, `"x:y"`) fails the
  provider's resolve, the error naming the provider, `sessionHeader` and
  the name only up to its first character a header name cannot hold, and
  at most 64 characters of it, a `…` marking the cut (a pasted header
  line shows as its name); no
  request goes out with it. `CompatOptions`, `AnthropicOptions` and
  `ResponsesOptions` gain `with_session_header`; a routing key HTTP
  cannot carry (one with a line break) fails that request through
  haest's own client, naming the header, never the key. Debug output
  shows the name as it shows a header's (below).
  `CustomProviderConfig` gains the field `session_header` (Breaking
  changes, below). This adds a key to `providers.json`.
- haest-providers: `CustomProviderConfig` gains a setter for every key
  but `type` and `baseURL`, which its constructors set (`openai(url)`,
  `anthropic(url)`; `dialect` is set in place on `default()`):
  `with_api_key`, `with_api_key_env`, `with_header`,
  `with_session_header`, `with_reasoning_effort`, `with_pricing` and
  `with_cache` (Breaking changes, below).
- haest-mods: `approval_text`, an approval ask's text (its tool name,
  description or preview) as a front end draws it for the human to
  decide on. Every control character but a newline, every format
  character (general category Cf: the bidi controls, the zero-width
  characters, U+FFF9), every default-ignorable code point, the
  characters that draw as blank cells (a Hangul filler, U+2800), the
  marks a terminal draws in two columns that `unicode-width` measures in
  none (U+302E, U+302F, U+16FF0, U+16FF1), and
  every whitespace character but a space and a newline shows as its
  escape (`\u{202e}`, `\u{3164}`), a tab as `⟨tab⟩`; letters stay as
  they are, right-to-left ones included, and so do combining marks, up
  to 4 on one character (past that each shows as its escape)
  (docs/limitations.md). It is the escape
  haest-cli's approval question always drew its text with, now in one
  place that haest-cli, haest-gui and haest-acp all draw approval text
  through (Fixes, below).
- haest-mods: `approval_preview`, an approval ask's preview (a command
  whole, a file's content) as a front end draws it where padding could
  push the rest out of sight (a box the human scrolls, a dialog that does
  not wrap, a line cut at its end): its padding counted instead of drawn,
  then `approval_text`. More than 2 blank lines in a row show as one
  `⟨n blank lines⟩` line; lines of characters that draw blank or in no
  column of their own (a CRLF line's `\r`, a no-break space, a Hangul
  filler, U+FFF9, a combining mark) count among them, and the count names
  what they hold beside spaces and tabs (`⟨n lines of \r⟩`). More than 8
  characters of padding in a row (spaces, and what `approval_text`
  escapes) show as `⟨n spaces⟩`, `⟨n tabs⟩` or `⟨n spaces and tabs⟩`, as
  `⟨n × \u{3164}⟩` for a run of one other character, and as
  `⟨n of space, \u{a0}⟩` for a mix; a character that draws in no column
  of its own between two of them (a combining mark) is counted with them,
  so it never splits a run. A mix names every kind of whitespace it holds
  (a space, a tab, a line's end such as `\r` or U+2028, and U+FEFF) before
  the rest, never behind its `…`, and the whitespace and U+FEFF at either
  end of a run show apart from it: a count never hides that it splits
  words or ends a line, nor that a word starts right after it
  (`rm -rf build<junk> ~` and `rm -rf build<junk>~` differ). An
  indentation of spaces and tabs up to 40 columns stays as it is.
  It is how haest-cli's question and haest-acp's dialog already drew a
  command, now in one place that haest-gui draws through too (Fixes,
  below).
- haest-gui: `AgentNode::shown_name` and `shown_description`, a
  subagent's name and task as the views draw them (`approval_preview`);
  `name` stays as written, as a parent is found by it.
- A subagent's tool calls say whose they are: `AgentDeps::with_subagent`
  and `subagent` (haest-core), set by haest-tools for every subagent to
  the id its events go out under; `ToolContext::subagent` and
  `with_subagent`, which a Code program's own calls carry too;
  `ApprovalRequest::subagent` and `ApprovalRequest::with_call(ctx)`, which
  names the call's id and subagent at once (haest-mods' approval and plan
  asks use it); `ToolCallContext::subagent`, a mod file's and a hook's
  `ctx.subagent` (left out for the conversation's own agent). A mod
  file's `haest.ask(req, ctx.signal)` names the call's subagent when
  `req` names none. Two agents' calls may share an id: a provider that
  numbers its calls per answer gives every answer `call_0` (Fixes,
  below).
- haest-wire: `ApprovalAsk` and `ApprovalAuto` name the subagent whose
  call they are about, `subagent` (set with `with_subagent`), by the id
  its frames' `path` ends in; None for the conversation's own agent.
  haest-session sets it from `ApprovalRequest::subagent`. On the wire it
  is a `subagent` key, written only for a subagent's call, so the
  conversation's own lines are the lines they were and `WIRE_V` stays 1
  (Fixes, below).
- haest-wire: `ApprovalAuto::preview` (set with `with_preview`), the
  input the call shows, a shell command whole, as
  `ApprovalAsk::preview`. haest-session sets it from
  `ApprovalRequest::input_preview`. On the wire it is a `preview` key,
  written only when there is one, so `WIRE_V` stays 1; a frame from a
  haest that sent none reads with it empty (Fixes, below).
- haest-wire: `AskKind::warns`, whether a question of that kind warns the
  human: every kind but `Question` does, an approval and any kind a newer
  haest-wire adds alike. `haest ctl events`, `haest attach`, the terminal
  status report and haest-gui all draw a question by it.
- haest-core and haest-wire: `TaskStatus::from_word` and
  `TaskState::from_word`, the status a word names as a session file's or a
  frame's reader takes it: one this haest does not know kept as `Unknown`.
  The two have one shape: `ALL`, `WORDS`, `from_word`, `as_str`, `Hash`,
  and a `Display` a width pads (`{:12}`). New on `TaskState`: `ALL` and
  `WORDS`; new on `TaskStatus`: `Hash`.
- haest-config: a second built-in profile, `full` (`--profile full`), for
  a human at a terminal: the built-in `claude`'s entries (your
  `[profiles.claude]` does not apply), plus every ANVIL kind
  (`anvil = choice,gallery,input,scale`) and the model's thinking text
  (`thinking_display = summarized`). It sets no model, effort or theme.
  claudewerk must never use it, nor any program that drives haest and
  teaches ANVIL itself: `--stdio` and `--json` keep `anvil`, so the model
  would get two ANVIL guides and each answer would be framed twice. Under
  it an `openai:` model with an effort fails with a 400 for an
  organization OpenAI has not verified; the error says how to turn the
  thinking text off.
- haest-config: `Source::BuiltinProfile(name)`, where a value came from a
  profile haest ships and no file's table of it set the value;
  `haest settings` shows it as `profile full (built in)`.
- haest-runtime: `RuntimeInputs::with_thinking_summary_warning(bool)` and
  `thinking_summary_warning()`: whether the conversation warns as it
  starts that `thinking_display = summarized` shows nothing without an
  `effort` (on by default). haest's `runtime_inputs` turns it off when
  `thinking_display`'s winning value is a built-in profile's (the profile
  wins over the files' own keys), so `full` on an `openai:` model (or a
  Claude 4.8 or older) with no effort no longer says so at every start.
- haest-cli: when only a built-in profile set the thinking text, the
  refused summary's advice names `[profiles.<name>]` in any config file
  (a file's own table still: the file whose table sets it).
- haest-cli: `haest attach` opens on the conversation as the session holds
  it (after a compaction, the turns it kept; its summary is not drawn),
  each turn once and its tool calls drawn as the one-process REPL draws
  them. It asks the session for `snapshot` and `history` first: what the
  stream's ring still holds is drawn from the ring, and the turns it no
  longer holds from `history`, so a long conversation no longer opens on a
  notice that earlier events are not shown. Turns drawn from `history`
  show what it keeps: no "Worked for" line, a tool's result as its text
  (Read still says what it read, `Read lines 9-10 of 12` for a part, as
  it did live; an edit has no diff) and no duration. An approval ask
  still open is asked here wherever the ring holds it, a subagent's
  between turns included. The "Attached to" line now comes under the
  conversation and says how the session stands: model, effort, spend,
  context, whether a turn runs (Ctrl+C stops it) and how many wait. The
  session answers `history` only while nothing else holds it, so
  attached while a turn runs it draws what the ring holds at once, an
  approval the turn waits on included (`y` answers it here), and while a
  command typed at another terminal or the session's own work between
  turns holds it, it waits 3 s for `history` and then does the same.
  Either way the turns the ring no longer holds are said not to be
  shown, with why, and `haest attach` again once the session is free
  shows them.
- haest-wire: `State::Compacting` (`"compacting"` on the wire): the
  human's /compact runs its summary call. An older haest reads the word as
  `running` (busy), as `State`'s doc promised.
- haest-runtime: `Ui::compacting(on)`, said when a manual /compact starts
  and when it ends, however it ends (also when the host drops it where it
  waits). Ignored by default; the loop's own compaction does not say it.
- haest-session: `Hub::set_compacting(on)`: the conversation's last status
  frame goes out again with the state `compacting`, then `idle` once it
  ends. Only an idle conversation compacts: during a turn it says nothing.
  A snapshot asked meanwhile says `compacting` too.
- haest-cli: `/compact` shows a progress line while its summary call runs:
  the spinner's `compacting` phase with the elapsed time and the stop key
  in the line mode, and the same with no stop key on the TUI's activity
  row (one row for the TUI and `haest attach`). The "Compacting the
  conversation..." line stays, so a pipe, `--stdio` and a dumb terminal
  print what they printed before. Ctrl+C during it stops it as before, in
  the line mode and the TUI alike. `haest attach` shows it on its
  "Attached to" line and the TUI's activity row, with no stop key: Ctrl+C
  there stops a turn alone, as haest-gui's Interrupt does. Attached while
  a /compact runs, or as one starts, `haest attach` no longer says a turn
  runs: it draws what the ring holds at once and says the session is busy.
- haest-gui: a session whose /compact runs says `compacting` and is busy,
  where it said `idle`: the composer says a message sent now waits for it,
  and input queued meanwhile is no longer said to wait at its prompt.
  Interrupt stays a turn's alone. `ui::Activity` is what a live session
  does, as its status says; a state word only a newer haest sends reads
  as `running` on the wire, as it did before.
- haest-core, haest-config, haest-settings and haest-tools: a subagent that
  stopped at a cap can be resumed (`subagent_resumes`,
  `SubagentCaps::resumes`; T144 below makes it any subagent that ended,
  and T146 makes it 8 by default). While it is above 0, a
  subagent that stopped at a cap or wound down keeps its history, and its
  result says main can resume it and how many resumes are left. Main's
  SendMessage to it (or the person's message, which is for main) starts a
  new turn on that history in the background, under a fresh round of
  `subagent_usd`, `subagent_steps` and `subagent_minutes`, and its answer
  arrives at main as a background subagent's does. Only main resumes one:
  another subagent's message to it is refused, telling it to ask main, and
  so is a peer's over the session's controls that names itself main (it
  reads as from `peer`). A
  resume capped again is an error result, as any capped subagent is. With
  `subagent_budgets` on, main's SendMessage takes a `budget {usd,
  minutes}` for the resume under the Agent tool's rules: it only tightens
  the caps, and one that does not fit is refused with what is left, its
  spend held on `max_conversation_usd` while it runs. A resume with none
  left is refused with why (`AgentError::ResumesUsedUp`, new). A host's
  `start_member` for a resume comes only after the last run's
  `MemberRun::end` returned. At most 32 are kept at once (eight before
  T144), the oldest
  let go first, and `/clear` lets them all go, a subagent still running
  then too (`SubagentHub::clear_kept`, new). T144 below keeps it on disk too, so
  a restart does not lose it (docs/limitations.md). haest-tools: `AgentMessage::budget` and
  `with_budget`, and `AgentToolOptions::with_reopen`, for a host's own
  tools.
- haest-core and haest-config: `subagent_budgets = "main"`
  (`SubagentBudgets::Main`, `--subagent-budgets main`): the conversation's
  own agent may give a subagent it starts or resumes a budget above
  `subagent_usd` and `subagent_minutes`, bound only by what is left of
  `max_conversation_usd` and of its turn; a subagent's own Agent calls stay
  `capped`. A capped result names the bigger budget only then.
  haest-tools: `AgentToolOptions::with_budget_above_caps`.
- haest-runtime: `web_search = "exa"` with an `EXA_API_KEY` (asked for as
  a provider key is, `HAEST_EXA_API_KEY` and the `_COMMAND` forms
  included) runs the search on haest's side: the model gets a WebSearch tool,
  haest calls Exa's search API with that key, and no
  `openrouter:web_search` server tool is sent. It works on every provider,
  where the server tool reaches only `openrouter:` models, and on
  OpenRouter the request no longer carries the server tool that holds a
  model's reasoning back (docs/limitations.md). Exa bills the key's
  account; the cost it reports goes on the conversation's spend and its
  caps. Each search asks for 5 results and shows no more. The cap of 15
  results across one model call stays the server tool's alone: WebSearch
  has none, and each call of it is one search. Without the key, `exa` is
  OpenRouter's server tool as before, and every other engine (`auto`
  included) is unchanged. A key that is set but cannot be read (its
  `_COMMAND` fails) leaves the conversation with no web search and a
  warning saying why; OpenRouter's Exa never stands in. One search may
  take `timeouts.web_search` (default `"30s"`, new). haest-tools:
  `WebSearchTool` (`new`, `with_base_url`, `with_max_results`,
  `with_timeout`, `with_http`) and `WEB_SEARCH_TIMEOUT`, kind
  `web.search`, read-only, for a host's own list. haest-settings:
  `TimeoutSettings::web_search`. haest-acp draws it as a search titled
  with its query.
- haest-session: a `Driven` counts what came for a turn nobody asked for
  and waits in its new `waiting()` (default: its control's unread
  steering; haest-runtime's `Runtime` adds what waits in its inbox), and
  every snapshot and status counts it in `queued`, beside the inputs the
  session queues itself: `queued` is everything that waits for a turn,
  what a host that closed the session now would drop. A front end shows
  more waiting than before while a job's or a subagent's end waits under a
  hold, or while the gate on turns nobody asked for (`max_agent_turns`)
  holds one.
- haest-wire: `Snapshot::inputs` (`inputs` in a `status` frame and a
  `snapshot` reply, absent while 0): of `queued`, the inputs sent for a
  turn of their own that has not started, the rest being what arrived for
  a turn nobody asked for and input no longer queued for its own turn
  (steered into a turn that ended before reading it, or held by the
  `max_agent_turns` gate). haest-cli's prompt reads it to tell another program's input
  from an arrival while it holds the session: only input leaves an
  answer's ANVIL questions or says "Input from another program waits"; an
  arrival waits for the prompt and says itself what it is.
- haest-wire: `Snapshot::held` (`held` in a `status` frame and a
  `snapshot` reply, absent while 0): of `queued`, what a gate holds for a
  person's next message (`max_agent_turns`), which runs only with that
  message, never on its own; a count of held turns' texts, one of which
  can carry several arrivals. haest-session: `Driven::held()` reports it
  (default 0; haest-runtime's `Runtime` gives what its inbox's gate
  holds). haest-cli's quit warning reads it from the snapshot and offers
  Enter only for the rest.
- haest-core: `AgentControl::queued()`, how many inputs are steered in and
  not yet read.
- haest-tools: `AgentTurnGate::held()`, how many turns' texts the gate
  holds until the human posts: what closing the conversation would drop.
- haest-transport (wire, additive): a `turn` request's reply carries
  `limit` beside `stopReason` and `error` when a cap stopped the turn, in
  the `turn_end` event's shape (`{"setting": "max_turn_steps", "value":
  40}`), and leaves it out otherwise. A peer that reads only the reply can
  now tell a cap from the model's own output limit, which end a turn with
  the same stop reason. A reader of the older reply is unaffected.
- haest-core: `Detach::cuts` and its answer `Cuts` (`#[non_exhaustive]`):
  `Cuts::Settled(n)`, how many times a workspace has cut a detached job's
  output file back past its cap, or `Cuts::UnderWay` while a cut moves the
  file's bytes. The default is `Settled(0)`, for a workspace that never
  cuts the file. haest-workspace: `RealWorkspace`'s watchdog counts its
  cuts in a `cuts` file in the job's dir, and cuts only while it holds a
  `cuts.lock` dir there; a job's end takes that lock before its exit file
  is written, so no cut is under way once the end is.
- haest-core: `AgentControl::interrupted()` is public: whether the running
  turn, or the last one that began, was the human's stop (`abort`), not a
  suspend. It holds until the next turn begins outside a busy period, and
  through a busy period until it ends (opening the next period clears
  it), so a host can tell a turn the human stopped as it ended, which
  keeps its own ending (its answer, a cap), from one nobody stopped.
  `abort()` between turns now marks such a stop too, where it did nothing.
- haest-core: `testing::error_answer`, a model call that failed with the
  provider's words, for a host's tests.
- haest-core: steering has receipts. `AgentControl::steer` returns a
  `SteerId`, unique in the process; `AgentControl::withdraw(id)` takes that
  input back and returns its text while no turn read it (None once a turn
  read it or a host took it), and `AgentControl::is_queued(id)` asks
  without taking it. Two inputs with the same text are told apart.
  Steering a step took to land and dropped before it landed (the time cap,
  or the person's stop while its media loaded) goes back as the inputs it
  was, each under its own receipt.
- haest-core: `AgentControl::busy()` opens a busy period (a `Busy` guard):
  the turns a host runs as one piece of work for the human (a resumed
  turn, then the input they typed). A stop anywhere in it, between its
  turns included, makes every turn that begins after it begin stopped, and
  `interrupted()` holds until the period ends. A fresh turn that begins
  stopped ends `Aborted` before it read its input, nothing in history; a
  stored durable run that never ended begins stopped as the human's
  stopped turn: its open calls are answered as interrupted and its end is
  recorded, so a resume no longer goes on with it. haest-session opens one
  for each of its turns, haest-runtime for each `Runtime::run` and
  `Runtime::human_turn` (its `prompt.submit` rewrite included: a stop
  while a hook has the text ends a durable turn that waits or that a
  resumed session stopped part way in). A fresh `Agent::run_durable` that
  begins stopped journals nothing: the store holds no run under its key,
  and the new `RunOutcome::input_unread` says its input is the caller's
  again (`Served::Fresh`).
- haest-tools: `AgentTurnGate::take_for_human` takes what the gate held
  and ends the count of turns in a row as `human` does, returned as a
  `Held` (`ahead_of_human`, `after_human`: the labeled texts a host puts
  before or after the human's text); `AgentTurnGate::give_back` holds it
  again as it was, the count with it, for a human's message no turn read.
- haest-core: `TurnOutcome::input_unread`: the turn ended before it read
  the input it was given (begun stopped in a busy period, or a host's turn
  that went on with an earlier one first and ended there), which is the
  caller's again. The `TurnEnd` event does not carry it.
- haest-wire: the refusal code `unread` (`UNREAD`): a person's `turn` that
  no turn read, given back: the person stopped first (`interrupt`), or a
  second try also ended before reading it (a wait whose end could not be
  written). Sent again, it runs. haest-session: `SessionError::Unread`
  (the person stopped first) and `SessionError::Unreadable` (the second
  try) are that refusal, both `code()` `unread`; the wire tells them
  apart only by the reason. See Breaking changes for when a session gives
  input back. haest-transport: `Peer::call` says such a refusal as
  `TransportError::Unread`, beside `RetryLater`.
- haest-cli: the stop hands back what the human typed and no turn read,
  unrun (T57). In the TUI, Ctrl+C in a turn puts the lines typed meanwhile
  into the composer, where they ran after the stop, a line given to the
  prompt just before a turn that started by itself took its place
  included. At the line prompt, the lines typed while a turn runs come
  back at the next read, where the terminal threw them away with the
  Ctrl+C: the terminal keeps them through the signal (`NOFLSH`), haest
  takes them before anything stops, so the prompt the stop opens again
  never races for them, and a failure to read them is said (an approval
  asked meanwhile still drops them, and docs/limitations.md lists where
  else they are lost). The second Ctrl+C that quits puts the terminal's
  modes back first. A line the conversation gives back unread comes back
  there too, and so does a line entered while what waited ran first, when
  the human stops that turn. `haest attach` puts back a line it sent
  that comes back unread, even when another terminal sent the same words
  first. Each comes back in front of what was typed since, a blank line
  between, the cursor where the human types, in the order the texts were
  sent however many replies bring them back; nothing is sent. In the TUI
  it goes in front of the draft, not of an older line Up shows; an older
  line the human edited is kept, after what they had typed before Up
  (docs/limitations.md says what the line editor does instead). A line
  Ctrl+C catches on its way from the prompt (the line editor's or the
  TUI's) to the conversation comes back the same way, as typed, when it
  was to go out as a turn: text, or a skill's or mod's prompt (a mod's
  handler may have run to make it). A command stopped while it runs
  says "Stopped the command." and its line is dropped. Answers to
  an answer's ANVIL questions that the stop gave back are said to be
  unsent.
- haest-gui: a text the window sent that comes back unread goes back into
  its composer as haest-cli puts it back (`Store::take_given_back`), and
  `LinkError::Unread` is that reply. `LinkError::NotSent`: a request
  that never reached the haest; a turn answered so goes back into the
  composer too, and an approval answer leaves its ask open. Its source,
  `Unsent`, says why: the connection did not open, or the session said
  no `hello` in time (`Connect`, carrying `HelloTimeout`), the request
  waited behind one whose connection failed (`Behind`), or its write
  failed (`Write`).
- haest-cli: Esc while a turn runs in the TUI stops it as Ctrl+C does,
  and hands back what was typed meanwhile.
- haest-transport: `reply_result`, what a `reply` says of its request as
  `Peer::call` returns it, for a peer with several requests in flight on
  one connection (`Peer::send`, `Peer::recv`).
- haest-wire: `GivenBack`, where a front end puts the texts it sent that
  came back `unread`: in front of the draft, in the order sent, across
  separate replies, as a byte offset and the text to insert there;
  `GivenBack::BETWEEN` is the blank line it puts between them.
  haest-acp answers a prompt the cancel gave back unread with
  `cancelled` (`session/cancel` or `$/cancel_request`, of it or of the
  prompt it was steered into), where it failed with an internal error;
  one given back with no cancel (`Unreadable`) is still an internal error.
- haest-settings, haest-config, haest-runtime, haest-cli: the
  `subagent_model` setting (`Settings::subagent_model_spec`,
  `HAEST_SUBAGENT_MODEL`, `--subagent-model`), the model a subagent runs on
  when its Agent call names none, so a subagent's reading and searching go
  to a cheaper model while main keeps its own. Unset, in bare haest and in
  every built-in profile, a subagent runs on the conversation's model, as
  before. A call that names a model still gets it, and the Agent tool's
  `model` parameter names the default when one is set. With `agents` on, a
  build whose `subagent_model` names a provider haest does not know, or one
  it holds no key for, fails with the new
  `BuildError::SubagentModel { spec, source }` before anything starts, and
  the CLI says to set its key or pick another with `--subagent-model`. No
  built-in profile sets it: a model is the user's to pick (PLAN D89).
- haest-core, haest-config, haest-settings and haest-tools: the Agent tool's
  optional `omit_context` boolean (T157; Jonas 2026-12-12). A subagent
  started with it true has a system prompt without the instruction files
  the `context` setting names (AGENTS.md, CLAUDE.md); the tool guide, the
  workspace note, skills, the appended text and the subagent's own note
  stay. The parameter's description and the Agent guide line tell the model
  to set it only for a self-contained, read-only task (search, read, summarize) whose
  prompt carries everything it needs, and never for one that edits files,
  builds, runs tests or commits, as the instruction files hold the rules for
  those. A subagent keeps its choice when main resumes it, from disk after a
  restart and when a durable run takes it on again: the sidechain meta and
  the durable member record each gain a field for it, which files written
  before read as false (the files kept). Claude Code's `omitClaudeMd` is the same switch on
  an agent definition (its Explore agent sets it); haest has no agent
  definitions, so the model chooses per call. A new setting,
  `subagent_omit_context` (`SubagentCaps::omit_context`, `HAEST_SUBAGENT_OMIT_CONTEXT`,
  `--subagent-omit-context`), decides whether the parameter is offered at
  all: on in every profile, bare included (PLAN D22's exception), and
  offered only when `context` names files (with `context = none` there is
  nothing to leave out and the schema is as it was); `false` turns it off.
  In haest-tools: `InstructionFiles` (`Keep`, `Omit`),
  `SpawnInput::omit_context` and `with_omit_context`,
  `SubagentTypes::with_kinds_omitting_context` and `omits_context` (a host's
  kind that omits the files unless the call says false), and
  `AgentToolOptions::with_omit_context`. With `context` naming files, the
  Agent tool's listing and its line in the system prompt's tool guide
  change. A Rust call that names no kind gets the default kind's omission,
  as the Agent tool's call does.
- haest-wire and haest-runtime: the `inventory` reply lists the model
  aliases (`Inventory::aliases`, `"aliases"` on the wire), haest's and the
  user's, by name, so a peer that shows the conversation can offer them in
  its model picker. Each is an `AliasInfo`: its `name`, the `spec`
  `/model <name>` would switch to by what the conversation knows from its
  last try of each provider, at the moment of the reply, and `user`
  (present, true, for one the user set). Answering never tries a
  provider or reads a key (a peer asks after every turn, and a key
  command may wait for a touch); a key that changed since a try is seen
  only by the next `/model`. The `spec` is absent when `/model`'s walk
  over the alias's specs reaches a provider not tried yet, or one whose
  last try failed other than for a missing key, before one it can use;
  and when nothing here serves it. No frame announces a change: a peer
  asks again after a `/model`, an `/alias` or a turn. An inventory with
  none, and one from an older haest, has no `aliases` key, and reads as
  none. In haest-core, `ModelResolver::peek_model_spec_for(name, current)`, a
  provided method: what `model_spec_for` gives by what the resolver
  already knows from its last tries, told without building a provider or
  asking for a key, as `Result<Option<String>, ModelError>`: `Ok(Some)`
  the spec, `Ok(None)` unknown until a provider is tried (the default),
  `Err` what `model_spec_for` would fail with. `ProviderRegistry` tells
  it from the providers it built and the keys its last resolves found
  missing. In haest-runtime, with subagents on, `build` resolves every
  alias on the model the conversation starts on (a resume's saved one) to
  find the ones the Agent tool names, as the tool's first listing did
  before; it may block on key commands up to their timeout. After that,
  listing the tool (an inventory lists it) never builds a provider or
  reads a key: an alias named stays named while it is unchanged, and when
  the aliases change (`/alias`, `/unalias`) every other alias is told
  again, named unless what the conversation knows says nothing here
  serves it (each provider not here, or its key found missing), one it
  cannot tell about included. So the list misses an alias whose every
  provider is not here or was last found without its key; and one found
  so whose key a `/model` has found since, until the aliases next change.
- A `commands` request (`{"v":1,"id":"..","type":"commands"}`): the slash
  commands and skills the conversation answers, with what each says of
  itself, for a peer's command completion and skill browser. The
  `inventory` lists them by name only and stays that way, since a peer
  asks for it after every turn and a user's skills may say a lot. The
  reply is `{"commands": [...], "skills": [...]}`: each command its
  `name`, `about` and `args` (each left out when it says none), and
  `from` (`haest` or `mod`), as `/<name>` runs them: haest's own in
  `BUILTIN_COMMANDS`' order, then each mod's that none of haest's takes
  (a mod's `/model` never runs; with loops off, a mod's or a skill's
  `/loop` runs in place of haest's); each skill found, the ones only the
  model may pick included, `userInvocable` false for one a command of the
  same name takes, its `name`, `source` (`user`, `project`, `plugin`,
  `builtin`), `plugin`, `description`, `userInvocable`, `modelInvocable`,
  `argumentHint`, `allowedTools` and `path` (`plugin`, `argumentHint` and
  `allowedTools` left out when it has none, `path` for a built-in skill,
  which has no file). The text is raw: a peer escapes it for display.
  Answered as `inventory` is, after a running turn, on a watch-only
  connection too; a haest before this refuses it as a frame that is not
  a request.
  - haest-wire: `Request::Commands`, `Commands`, `CommandInfo`,
    `CommandFrom`, `SkillInfo`, `SkillSource`.
  - haest-session: `Backend::commands` and `Driven::commands` (provided:
    an empty list); a `SessionHandle` answers it through `Backend` alone.
  - haest-mods: `Mod::command_help` (provided: None) and `CommandHelp`
    (`about`, `args`). `Mods` answers it through `Mod` alone, from the
    mod that runs the command (the later one, when two answer it).
    `PlanMod` describes `/plan` there; haest-acp's command list reads it
    instead of words of its own, and still says "A mod's command" for a
    mod that describes nothing. `Mods::commands` repeats `Mod::commands`
    under the same name (RS-PUB-10): it goes in 0.12, and `Mods` answers
    through `Mod` then.

### Breaking changes

- haest-settings: `Settings` gains `compat: CompatMode` (`CompatMode::Off` in
  `Settings::bare`): a struct literal without `..` names it.
- haest-core: `SubagentCaps` gains `isolation: bool` (T198, Added above); a
  struct literal that lists every field adds it
  (`..SubagentCaps::default()` needs nothing).
- haest-session: `Driven::next_idle_tick` is asked at least once a minute
  and must count down. An answer over a minute that stays the same (a fixed
  interval) never ticks now: keep the deadline and answer the time left to
  it by the wall clock (T188).
- haest-workspace (EXPERIMENTAL, detach): `RealWorkspace` detaches no
  job unless the host names a job wrapper
  (`RealWorkspace::with_job_wrapper`, or haest-runtime's
  `World::with_job_wrapper`); without one `Workspace::detach` is None and
  a durable run's background job runs on pipes, as on a system that cannot
  find a job again. The bash wrapper is gone, with no fallback. `haest`
  names its own binary, so nothing changes for it.
- haest-config: `Loader::standard` reads one more file,
  `<config dir>/catalog/models.json`, and installs it as the
  process-wide `Catalog::builtin` when it is newer than the bundled
  catalog (`Loader::with_downloaded_catalog(false)` turns that off). A
  load can now fail with `ConfigError::CatalogRead`, `ConfigError::Catalog`
  or `ConfigError::CatalogFormat`; a `match` with a `_` arm is unaffected.
- haest-gui: a config, or a downloaded catalog, that does not load stops
  it with the error, as it stops `haest`. It ran on the default control
  dir, saying nothing. `--replay` reads no settings.
- haest ships no model aliases. Builds since T70 resolved `haiku`,
  `opus`, `glm` and the rest from aliases.json compiled in; now a name
  that is neither a spec, a model id of the catalog nor one of the user's
  `[model_aliases]` is refused, and the error says how to get them.
  Migration: `haest models aliases --adopt` (writes the proposed ones
  into config.toml), or write your own. An Agent call's `model: "haiku"`
  is refused the same way until then.
  - haest-providers: `Alias::is_user` is gone (every alias is the
    user's); `ResolvedAliases` no longer marks one `(yours)`.
  - haest-config: `ModelAliasTable::iter` is gone (an entry may be a
    selector now, not only specs); `Config` has the field `catalog_url`.
  - haest-core: `ModelError::UnknownModel` reads otherwise: it ends by
    naming `haest models aliases --adopt`.
  - haest-cli: `haest models --aliases` is `haest models aliases`.
  - haest-runtime: the Agent tool's `model` parameter names no aliases
    unless the user has some, so the tool list (and a cached prompt
    prefix) moves when one is adopted.
- haest-settings' `Settings` gains the field `automations` (T192, PLAN D109;
  `false` in `Settings::bare`): a struct literal without `..` names it.
- haest-settings' `Settings` gains the field `loops` (T182, PLAN D106;
  `false` in `Settings::bare`): a struct literal without `..` names it.
- haest-runtime: `Runtime::set_model_spec` takes a name too and returns
  the spec it set (`Result<String, ModelError>`, was `Result<(),
  ModelError>`) (T70).
- haest-config: `Config` has two more fields, `model_aliases` and
  `provider_order` (T70); `Config` is `#[non_exhaustive]`, so only a
  destructuring pattern without `..` breaks.
- haest-runtime: the Agent tool's `model` parameter reads otherwise when
  a model alias can be used (T70, Jonas's ruling 2026-12-11): `provider:model
  to run it on, or a model alias: fable, haiku, opus, sonnet (optional;
  defaults to yours)` with only an Anthropic key, the aliases being the
  ones some provider with a key serves (all 37 with an OpenRouter key).
  With none it reads as before. The tool list moves when a
  key or an alias does, so a cached prompt prefix does too.
- haest-core, haest-tools, haest-runtime, haest-session: each sender's
  input is a user message of its own, and haest's own words about it are
  a note the loop marks as its own (T177, PLAN D105). A turn reads a
  `TurnInput` (new, re-exported at the crate root and in the prelude):
  its parts in order, each an `InputPart::Message` (a sender's input,
  told as `LoopEvent::User`) or an `InputPart::Note` (haest's own, told
  as `LoopEvent::Guard`, a `Nudge::Guard` message in history). A plain
  text converts to one message, so `agent.run("text", sink)` reads as
  before. Changed signatures:
  - haest-core: `Agent::run` and `Agent::run_durable` take
    `impl Into<TurnInput>`; `AgentControl::steer` takes
    `impl Into<InputPart>` (a `&str` or `String` still works);
    `AgentControl::take_queued` returns `Option<TurnInput>` and
    `AgentControl::withdraw` returns `Option<InputPart>`, never text
    joined by blank lines. Inputs steered in at one step land a message
    each, where they landed as one joined message.
    `AgentControl::queued` and `AgentControl::queued_texts` count and
    list the senders' messages only, never haest's notes queued beside
    them.
    `SessionRecord::Run`'s `input_hash` is `run::input_hash` of the text
    only for an input of one sender's message; an input of several parts,
    or of a note, is kept under a hash of each part's kind and text,
    which `input_hash` never returns.
  - haest-tools: `AgentTurnGate::human` returns a `TurnInput` (what was
    held, under haest's note, then the human's message holding their
    text alone); `AgentTurnGate::agent_turn` takes
    `impl Into<TurnInput>` and returns `Option<TurnInput>` (the
    `[haest guard]` reminder a note ahead of the input). `Held` holds
    turns' inputs: `Held::to_input` replaces `Held::ahead_of_human` and
    `Held::after_human`, and `AgentTurnGate::take_held` is gone (what
    the gate held always lands ahead of the human's message now).
  - haest-runtime: `Runtime::run` takes `impl Into<TurnInput>`,
    `Runtime::next_agent_turn` returns `Option<TurnInput>`,
    `InboxQueue::human`, `InboxQueue::agent_turn` and `InboxQueue::take`
    give `TurnInput`. A message from another program that reads like
    the human's ANVIL answer still opens with the line that it is not
    theirs, inside the message.
  - haest-session: `Driven::run` takes a `TurnInput`;
    `Driven::next_agent_turn`, `Driven::take_unread` and
    `Driven::gate_agent` take and give `TurnInput`. New provided
    `Driven::mark_agent_steer`: another program's input as a running
    turn reads it (default: as it is).

  On the wire: a host that read one user frame per turn now reads one per
  sender (`--json`, a session's frames, the session file), and haest's
  notes (what was held, the streak's reminder) come as `guard` events, as
  the other nudges do. The session file keeps its format.
  Chat Completions servers (OpenRouter, Mistral, a generic one) get a run
  of user messages as one (Fixes, below).
- haest-tools, haest-code: news that reaches the model as a user turn but
  did not come from the human is Claude Code's `<task-notification>`
  block now (T172), where it was a bare bracketed line (`[Background job
  b1 exited with code 0: make]`): a background job's end, a Monitor's
  lines and its end, a background subagent's answer, and a background
  Code program's result (`BackgroundCode`'s `deliver` gets the block,
  `<task-id>c1</task-id>`). Hosts drew those lines as
  if the human had typed them; a host that reads Claude Code's block
  (claudewerk's panel) now tells them apart. The block holds
  `<task-id>` (the job's `b1`, the subagent's name), `<status>`
  (`completed`, `failed` or `killed`; none for a Monitor's lines),
  `<summary>` in Claude Code's words (`Background command "build"
  failed with exit code 3`, `Monitor event: "tail"`, `Agent "scout"
  stopped early`), then `<note>`, `<result>` and `<event>` where they
  apply. Every text in it is escaped (`&amp;`, `&lt;`, `&gt;`), and
  each character XML 1.0 cannot hold (a control character other than
  tab, newline and carriage return, such as the ESC of colored output)
  becomes U+FFFD, so the block parses as XML and nothing a job printed
  can close it. The text the model reads
  changed: a job's command moved into `<result>` (`Command: ...`, when
  its description named it), with what it printed after.
- haest-tools: a background subagent whose turn failed (a model error,
  a refusal, a panic in its loop) ends `failed` (`Agent "scout" failed`), where it read as
  stopped early; one that was stopped, capped or cancelled still ends
  `killed`. A Monitor's end takes its job's status as a background
  job's end does: a non-zero exit is `failed`, a kill or an expiry
  `killed` (T172).
- haest-runtime: `Ui::arrival`'s headline for a notice is the first line
  of its summary, where it was the arrival's first line (T172).
- haest-tools: what the jobs tell the model names TaskStop only after
  `JobHub::set_task_stop_offered(true)` (T168, off by default): Bash's and
  Monitor's start messages, Monitor's description, and the refusal of a
  job past `MAX_JOBS`, which says to wait for one to end instead.
  A host that offers TaskStop beside Bash calls it to keep the texts as
  they were. `JobError::TooMany`'s own text no longer names TaskStop.
- haest-runtime, stream: a job killed when its own timeout ran out (an
  expired Monitor) ends `killed` in its `job_ended` frame, where it
  ended `exited` (T168).
- haest-tools, session file: a durable run's job that a Bash call yielded
  into (T93) records the call's timeout in its `starting` record
  (`timeout_ms`, absent before), and a job its timeout killed records
  its end as `timed_out` (T168). An older haest ignores the field, and
  reads that end as one whose cause is not known.
- haest-durable: `Waiting::wake` is crate-private now: a wake goes
  through `DurableSession::wake`, which syncs and reads back.
- haest-core: `SubagentCaps` gains `omit_context: bool` (T157, Added above;
  true by default); a struct literal that lists every field adds it. The
  Agent tool of a conversation whose `context` names files, bare with
  `context` set included, gains the optional `omit_context` parameter, which
  a program that checks the tool's schema sees; `subagent_omit_context =
  false` keeps the schema as it was.
- haest-tools: `SubagentParent::system_prompt` takes a third parameter,
  `files: InstructionFiles` (T157): `Omit` leaves the instruction files out
  of that subagent's prompt. A host that puts none in its prompt ignores it;
  haest-runtime's parent reads it. `SpawnInput` (and so
  `MemberStart::input`) gains the field `omit_context: Option<bool>`, which
  the hub settles to a `Some` before the host's `start_member` sees it.
- haest-core: `SubagentCaps` gains `wake_after: WakeAfter` (T148,
  T154, Added, above); a struct literal that lists every field adds it
  (`..SubagentCaps::default()` needs nothing). `WakeAfter` is
  `#[non_exhaustive]`: a `match` on it outside haest-core needs a `_` arm. A subagent that ended and
  idled past its cache's lifetime less 30 seconds (4m30s by default) is
  now refused main's SendMessage without `wake_up`; set
  `subagent_wake_minutes = 0` to keep it as it was.
- haest-core: with no `max_output_tokens` set, a call to Claude Opus,
  Sonnet or Haiku 5.5 or Fable 5.2 on `anthropic:` asks for up to
  128,000 output tokens. It asked for 32,000 before (T147, the catalog's
  `maxOutputTokens`, Added above). An answer may now run longer before
  it ends on `max_tokens`. A host that wants the old cap sets
  `max_output_tokens = 32000`.
- haest-config: the `claude` and `full` profiles cap as Claude Code does
  (T147, caps-parity.md; Jonas 2026-12-12). They set `max_turn_steps`,
  `max_turn_usd`, `max_turn_minutes`, `max_turn_tokens`,
  `max_request_tokens` and `max_agent_turns` to 0, which is no cap for
  each. They also set `max_agent_depth = 3` and `max_subagents = 20`,
  plus `subagent_usd` and `subagent_minutes` to 0 (no cap on one
  subagent's spend or time; its spend still counts on the
  conversation's budget). `max_conversation_usd`,
  `max_conversation_tokens`, `max_repeats` and `subagent_steps` keep
  their defaults, and bare is unchanged. A program that drives haest
  with `--profile claude` gets these too. A turn then runs until the
  model ends it, the conversation's budget is spent or the human stops
  it. Turns that peers or background jobs start run unheld. A value in
  your own config file loses to the profile's, as every profile key
  does. To keep a cap, set it under `[profiles.claude]` (or
  `[profiles.full]`), as a variable or as a flag.
- haest-config: the `freehand` profile caps as the Freehand paper's
  harness does (T166, after arXiv 2612.02442): it sets `max_turn_steps`,
  `max_turn_usd`, `max_turn_minutes`, `max_turn_tokens` and
  `max_request_tokens` to 0 (no cap), as T147 did for `claude`, so a turn
  runs until the model ends it, the conversation's budget is spent or the
  human stops it. `max_conversation_usd`, `max_conversation_tokens` and
  `max_repeats` keep their defaults. It also sets `compact_at = 0`,
  compaction at 80% of the window only: the paper turns automatic
  compaction off and falls back to one on a context overflow, and haest
  has no compaction that waits for an overflow error, so this is the
  nearest form. A value in your own config file loses to the profile's;
  a variable or a flag wins, so a run that wants a cap sets it there.
- haest-config and haest-tools: under `claude` or `full` with
  `subagent_budgets = capped` or `main` turned on, `subagent_usd = 0`
  means a subagent has no spend cap of its own (T147). While the
  conversation has a budget (`max_conversation_usd` above 0), a spawn
  whose `budget` names no `usd` is refused, and so is a resume whose
  `budget` names none, because haest cannot hold an unbounded spend
  against the budget. Before, the same call got `subagent_usd`'s $1.
  The `budget` parameter's description says so now: with a cap of 0 a
  value reads as any amount, and the model is told to name a `usd`
  (and `minutes`, when its own turn has a time cap). To spawn without
  naming one, set `subagent_usd` above 0 under `[profiles.claude]` (or `[profiles.full]`).
- haest-core, haest-settings and haest-config: `SubagentCaps::default().resumes`
  is 8 (was 0), and so is `Settings::bare().subagents.resumes` and the
  `subagent_resumes` default in every profile, bare included (T146;
  Jonas 2026-12-12). With subagents on, a subagent that ended keeps its
  history, and SendMessage to it resumes it, as Claude Code, Codex and
  OpenCode do. What a host sees:
  - SendMessage's description says so, so a bare tool listing changes.
  - Every Agent result says the subagent can be resumed.
  - Each ended subagent's history is written beside the session
    (`<session id>.d/agents/`), and up to 32 histories are held in
    memory.
  With `agents` off (the bare default) nothing changes. A host that wants
  the old behavior sets `resumes: 0` (`subagent_resumes = 0`).
  `[profiles.claude]` no longer sets it, because it only restated the
  default.
- haest-mcp: `McpHub::connect_transport` takes a third argument,
  `interactive_tools: &BTreeSet<String>`: the server's tools that ask
  the human, as a config's `interactive_tools` names them (T142, PLAN
  D102). A host with none passes `&BTreeSet::new()`.
- haest-settings' `Settings` gains the field `quiet_nudge`, the
  `[quiet_nudge]` table (`QuietNudge::default()` in `Settings::bare`:
  no model opted in or out; T142, T171): a struct literal without `..`
  names it.
- haest-runtime: `BuildOptions` gains `settles_when_idle` (T135) and is
  `#[non_exhaustive]` now, so a field it gains later breaks no host
  (its all-public fields broke hosts in 0.2.0, 0.3.0 and here): outside
  haest-runtime a struct literal no longer compiles. Start from
  `BuildOptions::default()` and set what the run asks for with
  `with_resume`, `with_on_resume` and `with_settles_when_idle` (new);
  the fields stay readable.
- haest-core: `UserMessage` gains `nudge: Option<Nudge>` and
  `AssistantMessage` gains `hidden: bool` (T135, PLAN D101): the loop
  marks the user messages it writes itself (the turn guard's reminder
  and the wind-down notice, the empty-reply re-prompt, the quiet nudge)
  and the reply to the quiet nudge it kept from the human. Both structs
  are `#[non_exhaustive]` now, so a field they gain later breaks no
  host: outside haest-core a struct literal no longer compiles. Build a
  user message with `UserMessage::new(text)` (new) and
  `.with_media(media)` (new), or `Message::user`; an answer with
  `AssistantMessage::start`; and set a field on the value. A reader of the answer that ended a turn
  goes past both (`messages::last_answer`), where it read the history's
  last message. The session file and `--json` are additive: each is
  written only when set (`"nudge": "quiet"`, `"hidden": true`), so a
  session from before replays byte for byte; a nudge word a newer haest
  wrote reads as `guard`. A session written before this release holds
  its loop messages unmarked: they replay as the person's words, as
  before.
- haest-core: `AssistantPart::Text` gains `phase: Option<TextPhase>`
  (T135), what the provider marked the text as: a progress note
  (`TextPhase::Commentary`, new, also in the prelude) or the answer
  (`TextPhase::FinalAnswer`). The variant is `#[non_exhaustive]` now, so
  a field it gains later breaks no host: build one with the new
  `AssistantPart::text(text)` (where `AssistantPart::Text { text: ... }`
  was) or `AssistantPart::text_with_phase(text, phase)`, and match it
  with `..` (`AssistantPart::Text { text, .. }`). The session file and
  `--json` keep their shape: a text with no phase writes no `phase` key,
  so a session from before replays byte for byte, and a phase word a
  newer haest wrote reads as none.
- haest-transport: `connect_session` no longer waits forever for a
  peer's hello: past two seconds the dial fails with
  `TransportError::HelloTimeout`. A peer slower than that to say
  hello (a wedged one) now fails the dial where it connected before.
- haest-tools, haest-core, haest-settings: tool shapes now match Claude
  Code's (T94), breaking the old ones. `StopAgent` and `KillShell` are
  gone: one `TaskStop {task_id}` stops a subagent or a background job
  (`shell_id` still answers as the deprecated spelling of a job's id).
  `BashOutput` is gone: a job's end notice carries the end of what it
  printed, and a still-running job's output is not peeked (Monitor
  streams). Monitor's timeout is `timeout_ms` now (integer milliseconds;
  Bash's `timeout` is untouched). Grep's `case_insensitive` is `-i` now,
  with `-A`/`-B`/`-C` context counts, `-n` and `-o` (content mode) added.
  WebFetch takes a required `prompt` and an optional `offset`: a model
  wired with `WebFetchTool::with_model` reads the page from `offset`
  characters on and answers the prompt -- the page itself no longer
  comes back for text, and without a model a text page is refused (media
  still attaches). TaskCreate requires `description` too and accepts
  `metadata`; ToolSearch requires `max_results`; Read's `offset`/`limit`
  are integers and it accepts (and refuses, honestly) `pages`.
- haest-tools: `job_tools` is deleted with BashOutput (the job hub is
  reached through Bash, Monitor and TaskStop now); `BuiltinTool::of`
  answers `None` for `BashOutput` and `KillShell`; the tool kinds
  `shell.output` and `shell.kill` are gone and `agent.stop` is
  `task.stop` (hosts and ACP key on kinds). Grep's canonical input keys
  are stable camelCase over the new flags (`caseInsensitive`,
  `contextBefore`, `contextAfter`, `lineNumbers`, `onlyMatching`;
  `-C` folds into `contextLines`), so a host drawing calls from
  `canonical` sees new keys there too. Deviations from Claude Code,
  recorded: ToolSearch's `select:` list is capped at `max_results`
  (default 5); Grep keeps haest's `context` beside `-C`;
  `-n: false` cannot turn content-mode line numbers off; WebFetch's
  prompt runs on the host's chosen model (the runtime's subagent model,
  else the conversation's), not a dedicated small one.
- haest-core: `deferred_tools::search_tools` takes a `max_results`
  argument now, and `DEFAULT_MAX_RESULTS` (5) is new. haest-tools:
  `WEB_FETCH_PROMPT_CHARS` is new; `agent_tools` no longer includes
  TaskStop (a `SubagentHub` adds it over itself and its parent's jobs;
  `task_stop_tool` builds it anywhere else).

- haest-core: `DeferMode::Proxy` and the `CallTool` tool are deleted:
  deferred tools are `grow` (loaded, then called directly by name) or
  `off`, and the default is `grow` now. A config naming
  `deferred_tools = "proxy"` is refused as an unknown word; set `grow`
  or `off`.
- haest-core: `NewTask` and `Task` (task_board) gain a `metadata` field
  (`Option<Value>`, a JSON object or none): downstream struct literals
  naming every field must name it.

- haest-settings: `Settings` gains `queued_input` (`QueuedInput::Steer` in
  `Settings::bare`): a struct literal without `..` names it.
- haest-core: `SkillMeta`, as `parse_skill_file` returns it, is now
  `#[non_exhaustive]` and gains an `agents: Option<Vec<String>>` field (the
  frontmatter's `agents` list, see Added); a downstream struct literal
  naming every field must name it too, and can no longer be written at all.
- haest-session: the person's stop (`Control::Interrupt`) now gives back
  every input of a person's (`Origin::Human`) that no turn read: one that
  waits for a turn of its own or behind a clear, rewind or new model, one
  still going through the rewriter, one steered into the running turn and
  still queued on its control when it ends, and the turn's own input when
  the stop came in its rewrite or the conversation never read it
  (`TurnOutcome::input_unread`). Each one's caller reads
  `SessionError::Unread` (code `unread` on the wire) and none of it runs,
  where it ran next as a turn of its own, or (stopped in the rewriter)
  ended `Aborted`. The session keeps no copy: the sender puts its own back
  where it was typed. A stop between turns gives back what waits too.
  Input a person sends after the stop waits for a turn of its own, never
  steered into the stopping turn. Another program's input and arrivals
  steered in keep their path: they run next, and what a turn left unread
  with a person's in it runs as the person's turn on their text alone, the
  rest left queued for it, so a stop there gives back only theirs. A peer
  that does not know `unread` shows a refusal and runs nothing. The
  session reads every request already sent before it starts the next
  turn, in the order sent, so a stop sent right after an input gives that
  input back instead of stopping the turn it would have started, and
  input sent after the stop runs. A turn that says its own input went
  unread with no stop (a durable turn that went on first and ended before
  it read it: its resume failed) runs that input next, a person's as
  theirs, where its callers heard that turn's end and the input was lost.
  It runs again once only: left unread a second time, the person's comes
  back `Unreadable` and another program's callers hear that turn's end. A stop
  in that second run is the person's like any other: another program's
  input is steered again and runs.
- haest-core: `AgentControl::steer` returns the input's `SteerId` (Added),
  where it returned `()`: a call used as a `()` expression (a `match` arm)
  needs braces.
- haest-runtime, for a host that drives the runtime itself: with durable
  turns on, an input a stop kept from running (`Runtime::run`,
  `Runtime::human_turn`) comes back unread: the ending says
  `input_unread`, and the input is the caller's again, where it was
  dropped. So is an input steered into a turn that waited and that ended
  before it read it without a stop (its resume failed, a hook ended it,
  the time cap), where it stayed queued and ran later as a turn the human
  did not start. What the gate held for the human's turn is held again as
  it was, the count of turns in a row with it: it rides in with the
  human's next turn. A turn whose wait was over that waits again as it
  goes on has the input end that wait, as a wait not over does, where the
  input came back unread. A wait whose end cannot be written to the
  session file (the disk is full), or that the file does not show read
  back, is not ended: the turn still waits, says what for, and ends
  `Error` with the input unread, its error starting "The input did not
  run:" as the human is told, where it went on, answered its Wait call
  "waiting" again and never read the input. haest-session gives the
  human's input back to its sender.
- haest-transport: a turn's reply refused `unread` is now
  `TransportError::Unread` from `Peer::call`, where it was `Refused`: a
  caller that matched `Refused` for every refusal also matches `Unread`.
- haest-gui: `Tag::Turn` carries the text sent and its place in the order
  sent (`Tag::Turn { sent, text }`), for the reply that gives it back
  (Added, haest-cli).
- haest-gui: a request that never reached its haest is answered
  `LinkError::NotSent` on `Event::Reply` (Added), where a connection that
  did not open answered `Transport` or `NoAnswer` and a failed write
  answered `Transport`: a caller that matched those for a request never
  sent matches `NotSent`.
- haest-settings: `Settings` gains `subagent_model_spec` (`None` in
  `Settings::bare`): a struct literal without `..` names it.
- haest-config, haest-settings: the built-in `claude` and `full` profiles
  now turn on `explicit_end_turn` (Added, above): a text-only answer no
  longer ends the turn until the protocol nudge has bounced twice, and a
  sole `EndTurn` is the clean end. `freehand` and bare haest stay implicit.
  `Settings` gains `explicit_end_turn` (`false` in `Settings::bare`): a
  struct literal without `..` names it. haest-core: `TurnOutcome` gains
  `end_status: Option<EndTurnStatus>` and `ended_without_end_turn: bool`,
  `LoopEvent::TurnEnd` gains the same two fields, and `RunEnd`/`RunOutcome`
  carry them durably; `EndTurnStatus` is a new `#[non_exhaustive]` enum
  (`complete`, `blocked`, `needs_input`), so an exhaustive match needs a
  wildcard. Patterns that name every `TurnEnd` field add `..`. The wire
  fields are optional and absent when unset, so old frames and session
  records read unchanged.
- haest-tools: the kinds some built-in tools state (`Tool::kind`, on the wire
  in `tool_call_shown` and in haest-acp's tool calls) are now their own:
  `TaskCreate` / `TaskUpdate` / `TaskGet` / `TaskList` are `todo.create` /
  `todo.update` / `todo.get` / `todo.list` (were `todo.write`, a whole todo
  list), `BashOutput` is `shell.output`, `KillShell` is `shell.kill`, `Monitor`
  is `shell.monitor` (these three were `shell.exec`), `SendMessage` is
  `agent.message` and `StopAgent` is `agent.stop` (were `agent.unknown`).
  `BashOutput` and `KillShell` state a canonical input of `{id}`. haest-acp
  draws the new shell and todo kinds as it drew their old ones. To adapt: a
  host that matched `todo.write` for the task tools, or `shell.exec` for the
  job tools, matches the new kinds.
- haest-settings: `CapSettings` gains `max_output_tokens: Option<u32>`
  (Added, above). To adapt: a struct literal that names every field adds
  `max_output_tokens: None`, or ends with `..CapSettings::default()`.
- haest-runtime: `web_search = "exa"` with an `EXA_API_KEY` in haest's
  environment (or answered by a host's `KeySource`) now searches through
  Exa on that key, billed to its Exa account, where it was OpenRouter's
  server tool, billed by OpenRouter (Added, above). With no Exa key it is
  as before. To keep OpenRouter's Exa, leave all four of the key's places
  out of haest's environment: `HAEST_EXA_API_KEY`,
  `HAEST_EXA_API_KEY_COMMAND`, `EXA_API_KEY` and `EXA_API_KEY_COMMAND`. An
  empty value does not opt out: it counts as unset, so `HAEST_EXA_API_KEY=`
  does not hide an `EXA_API_KEY` set beside it.
- haest-settings: `TimeoutSettings` gains `web_search` (Added, above). To
  adapt: a struct literal that names every field adds it (`web_search:
  Duration::from_secs(30)` for the default), or ends with
  `..TimeoutSettings::default()`.
- haest-core: `SubagentCaps::budgets` is a `SubagentBudgets` (`Off`,
  `Capped`, `Main`), where it was a `bool`: `true` is `Capped`, `false` is
  `Off`. `SubagentCaps` gains `resumes: u32`; a struct literal that lists
  every field adds it (`..SubagentCaps::default()` needs nothing).
  haest-config: `subagent_budgets` takes `off`, `capped` or `main`. `true`,
  `false` and the other switch words (`1`, `0`, `on`, `yes`, `no`) are
  refused, naming the setting, and so is `--subagent-budgets` with no word:
  write `capped` for `true`, `off` for `false`.
- haest-tools: `AgentMessage` no longer implements `Eq` (its new `budget`
  holds an `f64`; `PartialEq` stays). `AgentError` gains `ResumesUsedUp`
  (it is `#[non_exhaustive]`).
- haest-providers: an answer whose stream, once started, sends nothing for
  five minutes now ends as an error by default (`STALL_TIMEOUT`, new), where
  it waited for the turn's cap. The clock starts at the response's headers.
  Any byte holds it off, so Anthropic's `ping` events and OpenRouter's
  comment lines keep a slow answer going. `with_stall_timeout` on
  `AnthropicProvider`, `CompatProvider`, `ResponsesProvider` and
  `ProviderRegistry` takes an `Option<Duration>`, `None` turning it off.
  haest-settings: `[timeouts] model_stall` defaults to `"5m"`
  (`TimeoutSettings::default`), and `"off"` turns it off.
- haest-core: a turn's time cap (`TurnCaps::max_turn_time`: haest's
  `max_turn_minutes` for the main agent, `subagent_minutes` for a subagent)
  now cuts the step running when it is reached: its model call, a host hook
  or its tools. Before, the cap was read only between steps, so a step ran
  to its end. That holds for the main agent's own turn too: at
  `max_turn_minutes` the step in flight is cut there, where it used to
  finish first. The cut call's spend is booked, a tool sees its
  `ToolContext::cancel` (and `final_stop`, now set on every call the loop
  makes) and has five seconds to give its own result; a call still without
  one is answered as cut off. A durable run resumed past its cap runs no
  call again. A turn with a time cap needs tokio's timer (`enable_time`,
  which `#[tokio::main]` turns on).
- haest-settings' `Settings` gains the fields `history_file` and `meter`
  (`false` in `Settings::bare`): a struct literal without `..` names them.
- haest-settings' `Settings` gains the fields `tool_guidance` and
  `monitor` (`false` in `Settings::bare`): a struct literal without `..`
  names them.
- haest-core's `ReplayedSession` is `#[non_exhaustive]`, so haest may read
  more of a session in a minor release: a host outside haest-core builds one
  from `ReplayedSession::default()` and sets its fields, never with a struct
  literal. It gains the fields `answer_count`, `answer_usage`,
  `started_ms` and `refused_tools`.
- The session file has a new record kind, `history` (haest-core's
  `SessionRecord::History`), written when the model edited its history
  file. A haest older than this one skips it and resumes such a session
  without the edit: the messages as they were before it, the later ones
  after them.
- The session file has a new record kind, `refused_tools` (haest-core's
  `SessionRecord::RefusedTools`), written when the set of refused tools
  changes (`/disable-tool`, `/enable-tool`, haest-runtime's
  `Runtime::set_tool_refused`), and at a `/clear` while one is refused. A
  haest older than this one skips it and resumes such a session with every
  tool callable.
- haest-cli: a turn haest did not start for you (a background subagent's
  end of any kind, a job's exit, a background Code program's end, another
  program's message, a durable wait's end) now starts by itself while the
  prompt waits, instead of waiting for Enter, at the line prompt and in the
  TUI's pane alike. The prompt gives way to the turn and opens again after
  it on what you typed: the pane keeps its composer open (Enter queues your
  line), the line prompt's row goes and the turn is drawn as any turn.
  Ctrl+C stops it. An approval a background subagent asks while the prompt
  waits is asked at once, no longer after "press Enter at the prompt". Such
  a turn spends as any turn, and `max_agent_turns` still bounds how many
  run in a row. A quit asked for with one Ctrl+D is still decided first:
  what arrives meanwhile waits. The new setting `wake_on_arrival = auto |
  off` (haest-config `Config::wake_on_arrival`, a `WakeOnArrival`;
  `HAEST_WAKE_ON_ARRIVAL`, `--wake-on-arrival`), default `auto`, turns it
  back off. Where the line prompt cannot print above itself (stdin or
  stdout not a terminal, `TERM` `dumb`, `cons25` or `emacs`; `NO_COLOR`
  makes no difference) it still waits for Enter. During a history search
  (Ctrl+R) it gives way once the search ends; an approval that finds the
  prompt in one (it looks every half second) says so, and is asked once
  Enter ends the line instead. A prompt that is only slow to give way (a
  loaded machine) is waited for (docs/limitations.md). `-p`, `--json`, `--stdio`, `haest attach`
  and a background session are not changed.
- haest-settings' `Settings` gains the field `clamp_max_tokens` (`false`
  in `Settings::bare`): a struct literal without `..` names it.
- haest-core: `AssistantMessage` has a new public field, `error_kind`. A host
  that builds one with a struct literal adds `error_kind: None`; every other
  host builds it with `AssistantMessage::start`.
- haest-core: the `LoopEvent::TurnEnd` variant is now `#[non_exhaustive]`
  and has new fields, `error_kind` and `wound_down`. Build one with
  `LoopEvent::turn_end` instead of a struct expression; a match on it needs
  `..`. `RunEnd` is now `#[non_exhaustive]` and has the same new fields; a
  host reads it and no longer builds one. `TurnOutcome` has them too (it
  was already `#[non_exhaustive]`).
- The session file's `run_end` record gains `limit` (the cap that stopped
  the run, which it used to drop), `errorKind` and `woundDown`, and the
  `turn_end` event gains `errorKind` and `woundDown`. Each is left out when
  there is none, so a run or a turn that had none writes the line it always
  did. An older haest ignores them: it reads a stored subagent run that
  wound down as one that answered.
- haest-tools: `Ending::Capped(String)` is now `Ending::Capped { why, limit }`
  (`limit` the `Limit` it stopped on, when the loop named one) and
  `Ending::Failed(String)` is now `Ending::Failed { why, kind }` (`kind` the
  failed call's `ErrorKind`, when there was one). Both variants are
  `#[non_exhaustive]`: match them as `Ending::Capped { why, .. }`, build
  them with `Ending::capped` and `Ending::failed`.
- haest-wire: `Outbound::Ask { text, approval }` is now
  `Outbound::Ask(Question)`, over the new `#[non_exhaustive]` struct
  `Question`, as `Outbound::Status` holds a `Snapshot`. Make one with
  `Question::new(text, kind)`, and name the approval ask it is the other
  side of with `.with_approval(ask)`; match it as `Outbound::Ask(q)`.
  `Question` adds the field `kind`, an `AskKind` (also new and
  `#[non_exhaustive]`), in the words of the terminal status's `kind`:
  `permission` for an approval, `question` for one that warns of nothing
  (an ANVIL block's, `/theme`'s), so a peer draws a terminal's question as
  that terminal does. On the wire the field is additive (`WIRE_V` stays 1)
  and written only when it is not `permission`, so an approval's `ask` line
  is the line it was. A line without it, which is every question a haest
  of 0.11.1 or older sent, reads as `permission`, and so does a kind this
  haest does not know: such an ask is never dropped, nor shown as
  harmless.
- haest-wire: the seven `Outbound` frames that may grow each hold a new
  `#[non_exhaustive]` struct of the same name, as `Outbound::Ask` holds a
  `Question`, so a field added later breaks no caller: `ApprovalAsk`,
  `ApprovalAuto`, `Compacted`, `SubagentStarted`, `JobEnded`, `Hello` and
  `Reply`. Each is made with its required fields and takes an optional
  one through its setter: `ApprovalAsk::new(ask, tool_name, description,
  preview)` with `.with_tool_call_id(id)` and `.with_key(key)`,
  `ApprovalAuto::new(tool_name, description)` with the same two,
  `Compacted::new(trigger, kept, summary)` with
  `.with_context_before(tokens)` and `.with_context_after(tokens)`,
  `SubagentStarted::new(name, parent, description)`,
  `JobEnded::new(job, how)` with `.with_code(code)`,
  `Hello::new(session, model_spec, pid, access)` with `.with_token(token)`,
  and `Reply::done(id)` with `.with_result(value)` or
  `Reply::refused(id, error)` with `.with_code(code)`. A refusal is made as
  the new `Refusal`, the only one that takes a code (a reply that did it
  has no kind of refusal), and is the `Reply` through `.into()`. Wrap one
  in its variant (`Outbound::Reply(reply)`), and match it as
  `Outbound::Reply(r)`, reading `r.id`. `Outbound::done`,
  `Outbound::refused` and `Outbound::with_code` are gone: use `Reply`'s
  (`Outbound::with_code` on a reply that did it did nothing). The others,
  each one fact whole (`Notice`, `Rewound`, `ApprovalWithdrawn`,
  `ApprovalAnswered`, `SubagentStopped`, `Jobs`, `JobOutput`, `Tasks`,
  `Gap`), stay as they were. The lines on the wire do not change.
- haest-gui: `model::Ask` gains the field `kind` (an `AskKind`), and is
  `#[non_exhaustive]` now: haest-gui makes it from the frames, so outside
  haest-gui it is read, never built, and a later field breaks nobody.
- haest-gui: `model::stream::TurnSummary` gains the fields `error_kind` and
  `wound_down`, and is `#[non_exhaustive]` now, as `model::Ask` is.
- haest-gui: `SessionModel::holds` takes a `CallKey { agent, call_id }`,
  the agent whose call it is beside the call's id, as named fields that
  cannot change places; `model::Ask` gains `agent` (`MAIN` or a
  subagent's id, as the model's streams are keyed). Two agents' calls may
  share an id (Fixes, below).
- haest-core: `task_board::TaskStatus` gains the variant
  `Unknown(TaskStatusWord)`, a status a newer haest added as its session
  file has it, and is `#[non_exhaustive]`: a `match` needs a `_` arm.
  `TaskStatusWord` is that word, read with `as_str`; only `from_word` and
  the session file's reader make one, so an `Unknown` never holds a word
  this haest knows. Holding a word, `TaskStatus` is no longer `Copy`, and
  `as_str` borrows it (`&self -> &str`); `task_board::PatchStatus`, which
  holds one, is no longer `Copy` either. `FromStr` and serde on their own
  still take only `WORDS`.
- haest-wire: `TaskState` gains the variant `Unknown(TaskStateWord)`, a
  state a newer haest added as its frame has it, the way `TaskStatus`
  keeps one, with the same `TaskStateWord` rule. It is no longer `Copy`,
  and `as_str` borrows it (`&self -> &str`). `FromStr` and serde on their
  own still take only the words this haest knows.
- haest-wire: `Outbound::ApprovalAnswered`'s `answer` is an
  `Option<Answer>` now: None is an answer this haest does not know (a
  newer haest's), which may let the call run, so a reader says only that
  the ask was answered (Fixes, below). Build one with `answer:
  Some(answer)`. None is written as no `answer` key.
- haest-config: a config file's `[profiles.full]` table used to be the
  whole profile. It now adds to the built-in `full` (its keys
  win, as a table does to `claude`), so it also gets every built-in key
  it does not set itself: `context`, `skills`, `skill_catalog`, `tools`
  (`all`), `agents`, `web_search`, `mcp` (`true`), `workspace` (`real`),
  `env_passthrough` (`all`: every variable, API keys included, reaches
  what haest starts), `ui` (`tui`), `anvil` and `thinking_display`. To
  keep a table that stands alone, rename it (`[profiles.mine]`) and pick
  it by that name (`profile = "mine"`).
- haest-config: a value a built-in profile set (`claude`'s included) now
  comes from `Source::BuiltinProfile(name)`, no longer
  `Source::Profile(name)`, which a config file's `[profiles.<name>]`
  table's values keep. A host that matched `Source::Profile` to find any
  profile's value matches both.
- haest-core: `ToolCall::id` was the provider's id outside a durable run.
  Now every run renames an id an earlier call of the conversation had
  (Fixes, below), so a `Provider` that numbers its calls per answer is
  sent back, in a plain run too, an id it never issued (`call_0-2`), and
  session files, events and hooks hold it. The JSON shape is unchanged;
  what `messages` promises of the id changed.
- haest-providers' `CustomProviderConfig` gains the field
  `session_header` (under Added) and is now `#[non_exhaustive]`, so a
  struct literal of it no longer compiles outside haest-providers, one
  ending in `..Default::default()` or `..CustomProviderConfig::openai(url)`
  included, and a pattern needs `..`. Start from
  `CustomProviderConfig::openai(url)`, `anthropic(url)` or `default()` and
  chain the new setters (Added):
  `CustomProviderConfig::anthropic(url).with_api_key_env("GATEWAY_API_KEY")`
  for `CustomProviderConfig { api_key_env: Some("GATEWAY_API_KEY".into()),
  ..CustomProviderConfig::anthropic(url) }`. A field can still be read, and
  set in place on a `mut` value (`dialect`, which has no setter). A key
  added later no longer breaks anything.
- haest-runtime: `Ui::remedy` is gone. A host hands in its way past each
  limit with the conversation's inputs, `RuntimeInputs::with_remedies`
  (new, read back with `remedies`): it comes from the host's settings and
  front end, which the inputs carry, and haest-acp builds its sessions'
  `Ui` itself, so a host of haest-acp had no way to hand any (Fixes,
  below). Move the method's body into a closure:
  `inputs.with_remedies(|limit: Limit| ...)`.

### Fixes

- haest-acp: an embedded text resource can no longer end its `<context>`
  block and go on as the human's own words (T199). A `</context>` in its text,
  or a `"` in its URI, did. The text now stands as it is in a fence it cannot
  close, the one `AnvilMod` puts an answer in, and the URI is escaped. A
  resource or resource link whose URI holds a control character is now
  refused (invalid params): a line break in a link's URI read as the human's
  words too.
- haest-workspace: `RealFs::try_lock` never locks a file its path no longer
  names. A lock file its holder removed just then could be held by one while
  another made and held a new one (T198).
- haest-runtime: a loop or cron job that is stopped (`/loop stop`,
  `CronDelete`, `/clear`) takes its waiting run along (T196). A run already
  in the inbox outlived its loop, so main read the prompt of a loop that was
  gone; after `/clear` it opened the new conversation.
- haest-tools: a stop of the host waits until the note that main took a
  durable run's job's end in is written. The note's task held the session
  file, so a resume in the same process right after `shut_down` could be
  refused with `InUse`. `JobHub::watching` counts such notes too.
- haest-session: an idle tick due while the machine slept (a loop's or cron
  job's run, a prompt cache's ping or compaction) comes within a minute of
  the machine waking, as `TimerWaker`'s alarms do (T188). The driver slept
  the whole wait on tokio's clock, which on some systems stands still
  meanwhile, so a job for 09:00 on a laptop that slept six hours could run
  six hours late. See Breaking changes for a host's own `Driven`.
- Every crate, haest-gui included: `serde_json` 1.0.157 is now the oldest
  accepted. Earlier ones have RUSTSEC-2026-0649, -0650 and -0659; with
  1.0.154, crafted JSON could overflow the stack.
- haest-workspace (F1): a detached job whose processes could not fork (a
  full process table, a process limit) lost its lease and its output cap
  and ran on for good. The bash wrapper's watchdog forked at every look
  (`sleep`, `wc`, `$(...)`); bash retried for about 15 seconds, then gave
  up and exited, while the job lived on. The job wrapper is now Rust, one
  process, and starts no process once the job's command runs, so the
  lease and the 64 MB cap hold under any squeeze. A job is also one
  process, not three (wrapper, watchdog, `cat`), and needs no
  tool of the system's (`sleep`, `mkfifo`, `cat`, `dd`, `wc`) beyond the
  bash its command runs in.
- haest-cli: in the TUI's pane, a line sent while a turn runs and then
  Ctrl+C or Esc comes back into the composer unrun, as T57 says, also
  when haest is busy. The line went to the conversation on one task and
  the stop on another (the SIGINT watch), so the stop could get there
  first; the conversation then took the line as a new message and ran it
  as a turn of its own. The stop now goes the same way as the lines,
  behind them.
- haest-core, haest-runtime, haest-tools: the human's message no longer
  disappears into another sender's (T177). A background job's notice
  that arrived in the same step as the human's steered line, or that the
  `max_agent_turns` gate held for the human's next turn, was joined into
  one user message with the human's text, so a host that files a user
  message by how it opens (claudewerk's panel, which reads a
  `<task-notification>` row) filed the human's prompt as the notice and
  it was gone from the panel. Now each sender's input is its own message,
  and haest's words about it (what was held, the streak's reminder) are
  `guard` events ahead of it (Breaking changes, above). The "[The human's
  message:]" label is gone; with an ANVIL stamp the human's message is
  the frame alone, what was held ahead of it as with no stamp. Each
  message of a step that landed several names its own number in the
  session file (`emit_numbered`); before, only one could.
- haest-session, haest-runtime: input another program sent into a
  running turn (`haest ctl send`, a broker link) that reads like the
  human's ANVIL answer opens with the line that it is not theirs, as it
  does between turns (T177). It was steered in as it came, so a forged
  stamp read as the human's answer. The same holds for an inbox arrival
  the runtime steers into a running turn.
- haest-core: a durable run stopped between the records of two parts of
  its input (a held turn's note and the human's message) lands the rest
  when started again on the same input, before the model is asked, also
  when the part that landed carries the host's `attach_media` notes
  after its text (T177).
- haest-providers: Chat Completions servers that refuse two user
  messages in a row (Mistral; a chat template that wants the roles to
  alternate, as vLLM's and SGLang's can) get a run of user messages as
  one (T177). OpenRouter gets one list of parts, a text part each, so a
  cached text stays where it was; Mistral and a generic server get two
  texts joined by a blank line, so a server that takes only string
  content still takes it, else one list of parts. That covers input after
  a tool run's media too, which rides a user message of its own.
  Anthropic already sent such a run as one turn, and the Responses API
  takes user items in a row, so neither changed.
- haest-cli: a subagent's "started" line is one row of the terminal
  (T138). The model writes the subagent's description, and text in it
  could start a row at column 0, where the human answers approvals: after
  a line end, or where the terminal wrapped a description padded to that
  column. That row could look like an answer row (`[y]es / [a]lways /
  [N]o:`) or a fake ask (`[main] Allow Bash?`). Now the description is
  escaped as an ask's text is (a character that draws as a blank, such as
  U+3164, shows as its escape), a line end is a space, and the line is
  cut with `…` where it would wrap. The status rows' cut also measures
  what it keeps as the terminal draws it (`❤` with U+FE0F is two
  columns).
- haest-tools, haest-runtime: a Bash call that yields into a background
  job (`bash_yield`, T93) stays the model's call (T168). Under `-p` the
  run ended while the model waited for the job's exit notice: the job's
  end woke nothing, the quiet nudge fired, and haest killed the job as
  it exited. The `until` loop Bash teaches for waiting yielded at 10
  seconds as well. Now the job keeps the call's own `timeout`; past it,
  the job is killed and its end told as a timeout (before, it ran with
  no limit). Until its end is told it counts as due, so print mode waits
  for it, the turn that ends to wait for it gets no quiet nudge, and its
  exit notice runs the next turn. A durable run's resume keeps both. A
  job started with `run_in_background` is not changed: it is never due,
  since a server may never end.
- haest-config: the `freehand` profile sets `timeouts.bash_yield =
  "off"` (T168): a Bash call runs in the foreground up to its timeout,
  as the paper's one shell did. The user's other `[timeouts]` keys
  stay.
- haest-tools, haest-runtime: with `agents` off, Bash offered
  `run_in_background` but no TaskStop (T169), so a job it started could
  never be stopped, and once eight ran every later start was refused.
  The runtime built a TaskStop over the jobs, and
  `builtin_tools_where` dropped it: `BuiltinTool::of("TaskStop")`
  answered `None`. It answers `BuiltinTool::Bash` now, as for Monitor,
  so the TaskStop a host gives (`BuiltinOptions::with_task_stop`) comes
  with Bash's word, wherever there is a job hub. The `freehand` profile
  gets it too: its tools are Bash and TaskStop, and its identity no
  longer says "one tool". A TaskStop over jobs alone names no subagent
  in its description, guide line or `task_id`. With `agents` on nothing
  changes: the subagent hub's TaskStop stops jobs and subagents.
- haest-tools, haest-runtime: under `-p`, a job started with
  `run_in_background` was told "You will be told when it exits", but
  the run ends with the model's final answer and kills it (T169). Its
  start message now says that: the job runs until the run ends (a
  subagent's too, with main's final answer), its exit is told only if it
  comes first, and to wait for its result the model waits in the
  foreground. New: `JobHub::set_settles_when_idle`
  (off by default), which haest-runtime sets from
  `BuildOptions::settles_when_idle`. A Bash call that yielded and a
  Monitor are awaited, so theirs are unchanged, and so is every start
  message where the host serves on (the REPL, `--stdio`, a background
  session).
- haest-tools: Bash's description said "Prefer Read/Grep/Glob for
  reading and searching files" where none of them was offered (the
  `freehand` profile), sending the model to tools it does not have
  (T169). `builtin_tools_where` now hands Bash the ones it picks beside
  it: the sentence names only those, and is left out with none. With
  all three (every built-in profile but `freehand`, and
  `builtin_tools`) it reads as in 0.8.0. A Bash a host builds itself
  (`BashTool::new`) still names all three.
- haest-runtime, haest-durable: a wake written but not read back was reported
  unwritten while the turn still waited, and the next input wrote a
  second wake record. The read-back is retried, then memory takes
  the written record; a write that reported failure but landed
  whole is likewise taken. A wake whose first read fails writes
  nothing and says `WakeError::Read` (an earlier wake in the file is
  never joined by a blind second one), and a waiting run held only in
  the file (its arming read failed) is reloaded before a wake is
  answered. Typed input over a turn whose run the file shows ended runs
  as a turn of its own, where the input came back unread with an error.
  `WakeError::Record`
  now reads "the wait's end could not be recorded".
- haest-core: an idle tick's pre-warm that never came back (a half-open
  connection) held the conversation's agent with no end, and so held its
  next idle tick. `Agent::cache_tick` now stops a ping still out when the
  cache it warms expires; its ticks end, and you are told. A compaction
  before the cache expires is not cut: its summary may take as long as it
  takes (T154 re-review NS3, review 3 RM1).
- haest-core: a conversation that had spent `max_conversation_usd` kept
  its idle prompt cache warm: `Agent::cache_tick` pinged it, or compacted
  it, past the budget, and so would every kept subagent. A spent ledger
  (`Ledger::exhausted`) now ends the ticks, nothing sent (T154 review S3).
- haest-core: an idle tick (`Agent::cache_tick`) that its host stopped
  before its ping or compaction ended (a human typed, a resume took the
  agent) leaves the ticks going: the next one is due at once. It ended
  them until the next turn before, so a kept subagent whose ping a resume
  stopped was never pinged again (T154 review M1).
- haest-providers: `effort = off` on a direct OpenAI model that cannot stop
  thinking was sent as `reasoning.effort: "none"`, a 400 on every turn.
  Their catalog rows had no `reasoning` block, so haest took them for models
  that may stop thinking. `openai:gpt-6.3-astra`, `openai:gpt-6.2-sol` and
  `openai:gpt-6.1-sol` now say `mandatory` with the levels `max` to `low`,
  as OpenRouter's `/api/v1/models` serves each one (2026-12-12) and haest's
  own OpenRouter rows of 6.3 Astra and 6.2 Sol list them: `off` becomes
  `low` and haest says so. `openai:gpt-6-luna` stays as it was, as
  OpenRouter says it may stop thinking.
- haest-core, haest-runtime, haest-tools: a subagent's requests ignored the
  `[cache]` setting and always went out on the default plan (every
  breakpoint for five minutes), whatever `system`, `tools`, `history` and
  the `[cache.models."<pattern>"]` overrides said (T152). Only main's agent
  had the policy: the runtime set it on main's `AgentOptions`, which the
  subagent hub never sees. The conversation's policy now lives on its
  deps, as its routing key does: `SharedDeps::with_cache_policy` (new, read
  back with `SharedDeps::cache_policy`), and the same setter on
  `AgentDeps` (new, from the one list of shared setters). Every agent built
  on them plans its requests with it, main and each subagent alike (a
  subagent on its own model's overrides), unless its options name their
  own (`AgentOptions::with_cache_policy`, which wins over the deps'). A
  subagent resumed, or restored from disk after a restart and resumed,
  gets it too, and a member that brings its own `SharedDeps` with no
  policy caches by the conversation's. Deps with no policy leave an agent
  on the default plan, as before. Idle actions (`keep_warm`,
  `compact_before_expire`) still run for main alone: only the
  conversation's idle ticks ask the policy what to do.
- haest-config, haest-settings, haest-core: the `max_repeats` setting's
  docs (`haest settings`, docs/settings.md, `CapSettings::max_repeats`)
  said it counts the same tool call "in a row" (T149). The guard has always
  counted one call with the same input and the same result anywhere in the
  turn, whatever other calls come between, so an A, B, A, B cycle stops it
  too. The docs now say so; the guard is unchanged.
- haest-core, haest-runtime: a subagent's requests carried no routing key,
  so on a provider whose providers.json entry names a `sessionHeader`
  (OpenCode Go's `x-opencode-session`) every subagent's first request was
  refused with `400 Request is missing x-opencode-session` (T143), and on
  OpenRouter no subagent request had a `session_id`, so its prompt cache
  hits were down to chance. Only main's agent had a key: the runtime set
  it on main's `AgentOptions`, which the subagent hub never sees.
  - The conversation's key now lives on its deps: `SharedDeps::with_routing_key`
    (new, read back with `SharedDeps::routing_key`), and the same setter on
    `AgentDeps` (new, from the one list of shared setters; it sets the
    shared part's key). Every agent built on them sends it as
    `ProviderRequest::routing_key`, unchanged for main and every
    subagent, unless its options name their own
    (`AgentOptions::with_routing_key`, which now wins over the deps' key;
    `AgentOptions::routing_key` reads back the key set there, None for the
    deps').
  - A subagent's requests name it: `ProviderRequest::agent` (new, with
    `with_agent`), from `AgentOptions::with_agent` (new), else its
    `AgentDeps::with_subagent` id. haest-tools' hub names each subagent by
    its name (`helper-1`), one member for the session and the same after a
    restart. A member that brings its own `SharedDeps` with no key routes
    by the conversation's.
  - A provider that routes each agent apart sends
    `ProviderRequest::agent_routing_key` (new): `<key>/<agent>`, the key
    alone for main. That is OpenRouter's `session_id` and a providers.json
    `sessionHeader`, so a subagent's cache routes with itself, as
    OpenCode's own client gives a child session its own id. On a Claude.ai
    subscription (OAuth), `x-claude-code-session-id` carries the
    conversation's key as it is, for every agent and side call, and a
    subagent's requests add `x-claude-code-agent-id: <its name>`, as
    Claude Code 2.1.327 sends them.
  - Two calls outside the loop route too: compaction's standalone (cold)
    summary goes as the agent's loop requests go, and WebFetch's prompt run
    routes by the session id, as a side call of no agent.
- haest-tools, haest-config and haest-core: SendMessage to a subagent that
  ended now resumes it, as in Claude Code, Codex and OpenCode (T144; Jonas,
  2026-12-12). It answered that the subagent had finished unless it had
  stopped at a cap. With `subagent_resumes` above 0 a subagent keeps its
  whole history however its turn ended (an answer, a cap or a wind-down, an
  error, a crash, a stop), and main's SendMessage to it (or the person's
  message) starts its next turn on that message with its context intact, in
  the background, under a fresh round of its caps or the message's
  `budget`; its answer arrives at main as a message, as a background
  subagent's does. It is one path with the cap-stop resume: the same
  budget, `max_subagents` count and resume count (`AgentError::ResumesUsedUp`
  now says "ended again"). The result of one that stopped early (a cap,
  an error, a stop) says it can be resumed; a normal answer says nothing,
  as in Claude Code, since the Agent tool's description tells it. One that
  ran before a restart, whose answer is typed (`schema`) or whose durable
  run goes on later (its caller's turn suspended, or the hub suspended it)
  is not kept: that run is its one owner. A message that reaches a member
  as its turn ends waits for it and is read by its next turn, or, when it
  is not kept, told with its answer as unread; it is never refused as
  finished. A member whose history is on disk (below) is never lost to
  `KEPT_MAX`; with no sidechains one pushed out by newer ones is refused as
  let go (`AgentError::LetGo`, new), not as finished. A subagent that ended
  is kept on disk too: with `subagent_resumes` above 0 its history goes to
  `<session id>.d/agents/<name>.<n>.json` (`n`: how often it was resumed)
  and what its next turn is told to `<name>.meta.json` (camelCase keys,
  written after the history, the one commit) (new files, private, written at the end of each of its
  turns), and `haest --resume` brings it back, so a message resumes it after a
  restart, with the resumes it had used still counted. One that went on from
  its durable run is kept again when it ends. haest-tools: `Sidechains`,
  `SubagentParent::sidechains` (default none: memory only, as before) and
  `SubagentHub::restore_ended` (call it when a conversation resumes) are
  new; haest-runtime does both. The
  Agent tool's guide (with `tool_guidance`) and SendMessage's description
  say that a message to an ended subagent continues it, and the guide adds
  that a subagent whose final answer says it is still working, or what it
  will do next, stopped before it finished: main continues it rather than
  reporting its work done or redoing it; it also says how many resumes
  one subagent may have, with no cap on. `subagent_resumes` is 8 by
  default in every profile, bare included (T146; Jonas 2026-12-12: "On in
  bare"), and so is `SubagentCaps::default().resumes` (see Breaking
  changes). At most 32 members are kept at once, not eight, since every
  ended subagent is kept now. `AgentError::Refused` for a peer's message to
  an ended subagent says it "has ended" (was "stopped at a cap"). A
  message from main that reaches a subagent in the moment between its
  turn's end and its keeping resumes it once it is kept (it was answered
  "Delivered" and then never read); a peer's there is refused as it is a
  moment later, and a subagent that ends across `/clear` is not kept into the
  new conversation. A subagent resumed as often as it may be keeps its meta
  on disk, so after a restart a message to it says its resumes are used up. A
  durable run taking a subagent over deletes its copy on disk at once. The
  files keep this one format; a change needs a reader for the old one.
- haest-gui: the stream drew a person's line, the model's answer and
  thinking, a tool's result, the guard's nudge and the lines the window
  says itself (a refusal's reason a haest gave) as they came, so a bidi
  override or a zero-width character in them could reorder or hide part of
  what was read (T120 G2). A person's, the model's and a tool's words now
  show each such character, and each control character but a newline and a
  tab, as its escape (`\u{202e}`), as haest-cli draws them, and nothing else
  changes: markdown, tabs and blank lines stay. Every notice goes through
  `approval_preview` in `Stream::notice`, as an ask's text does, and the
  reason a lost connection shows (a haest's reply error) goes through it
  where it enters the model. The Agents tab's names and descriptions and
  the timeline's tool names were already drawn so
  (`AgentNode::shown_name`). Known cost: `inert` is haest-cli's helper, so
  the stream shows what the CLI shows. A `\r` ends every line of CRLF tool
  output, and a zero-width joiner or non-joiner, a zero-width space and a
  left-to-right or right-to-left mark show as `\u{200d}`-style pieces
  (a ZWJ emoji sequence, Persian, Thai and Hebrew text), as does an ANSI
  code in a tool's output (`\u{1b}[31m`). That is known and may move to a
  helper tuned for a GUI. U+3164 and the Unicode tag characters are
  outside `inert` and stay as written.
- haest-core, haest-workspace, haest-mcp: on macOS, killing a process
  group (`children::end_children`, a dropped command, a stdio MCP
  server's kill, a `RealWorkspace` command's timeout, a durable job's
  `Detach::kill`) no longer misses a child a member was forking at that
  moment, as long as the process lives on the few milliseconds the kill
  takes. One kill(2) of a group does not reach such a child there,
  so it ran on: a durable job killed as it started left its output pipe's
  reader waiting on the pipe for good, its wrapper and watchdog gone.
  SIGKILL now goes to the group again until none of it runs (a second at
  most), on a thread of its own, so the caller does not wait; a process
  that exits right after the kill keeps only the first. `end_children`, whose
  process is ending, waits for them (a second at most for all groups
  together). Linux, whose fork shuts that race, still sends one SIGKILL.
- haest-cli: `haest attach` in line mode holds keys typed before its
  first frame until the frame is drawn (ECHO held off meanwhile, and
  Ctrl+Z, which the prompt reads after), so a line typed as the
  terminal attaches is read below the history it was typed against,
  never above it. The hold ends at the first frame, at the session's
  end, or after ANSWER_WAIT (10 s), whichever comes first. The TUI's
  pane has no such hold: its composer reads keys from the moment the
  pane opens, which is once the snapshot is in.
- haest-cli: Ctrl+C while `haest attach` waits (to find the session,
  for its hello, for the terminal's colours, for its snapshot, and in
  line mode for the first frame) ends attach with exit 130, the
  terminal's modes put back: at once, or during the colour query as
  its read ends. Without it, a session that answers
  nothing holds the terminal at most for the dial (2 s, and 2 s more
  for each wedged session dialed to find the one when no id is given),
  the colour query (1 s, 2 s for an answer begun late), the snapshot
  (10 s) and the first frame (10 s more). Once the first
  frame is drawn, Ctrl+C stops the turn that runs, as before.
- haest-cli: `haest ctl logs --follow` ends against a session that
  accepts and never says hello, as against one that has ended, where
  `connect_session` hung it forever (the dial's new two-second hello
  bound, above).
- haest-gui: a session that never says hello is now answered with the
  dial's `TransportError::HelloTimeout` after two seconds, instead of
  the window's own ten-second no-hello wait around the dial. A request
  whose connection fails so (or does not open) now says "could not
  connect to the haest", where it said the socket did not open.
- haest-cli: in the TUI's pane, a line typed during a turn after a slash
  command typed during it (`/clear`, `/model`, `/rewind`) was sent into
  the running turn at once, ahead of the command: the model read it in the
  context the command then changed or wiped. It now waits behind the
  command and runs after it, in the order typed (T96). A line of only
  spaces typed then is dropped, as an empty one is, where it was kept as
  an empty `queued` row.
- haest-session: input sent while a host's job ran (the human's
  `/compact`) waited for the job's end without a `status` frame saying so,
  so `waiting` never listed it until the job was over and the line prompt
  never announced it. The session now publishes a status as such an input
  arrives (T96).
- haest-cli: the TUI's pane listed a queued text written with a CRLF line
  break as its first line plus a literal `\r` (`queued  a\r`), and drew a
  line the human typed there with its control characters as they were.
  Each row now cuts to the first line first and then escapes what a
  terminal acts on, as the line prompt does (T96).
- haest-acp: a subagent's name and description, and a saved session's
  preview in the session list, reach the editor escaped and squeezed
  like a call's title (`approval_preview`), where they went raw: a bidi
  override or a run of padding in them could make what the human reads
  differ from what is there, or push the rest of the preview out of
  sight.
- haest-cli: Ctrl+C at the terminal is now the session's stop (an
  `interrupt`, as `haest attach` sends), where it stopped the agent's turn
  directly: what the human sent that no turn read comes back. It also
  stops a turn whose input a `prompt.submit` hook still has, where it did
  nothing until the hook answered and the line then ran, and between the
  session's turns it gives back what waits, where it did nothing. Print
  mode exits 130 for such a stop.
- haest-core: steering queued by the time the person stopped a turn
  (`AgentControl::abort`) landed as a user message the model never answered,
  so the stop's give-back never saw it: at the boundary after the stopped
  tool batch (also when the stop came while that input's media loaded), and
  at an answer that would end the turn. The same held for a turn that
  reached its time cap at such an answer. It now stays queued on the control
  (`AgentControl::queued`, `take_queued`), each input under its receipt, for
  the caller to hand back. A host's `suspend` still lands it where the
  stopped step reaches a boundary, so a durable run's resume has it in the
  records.
- haest-durable: `DurableSession` numbers the next turn one after the
  highest key its session file names, where it counted the file's runs: a
  key taken and never written (a durable turn whose store could not be
  read as it began) made a later process's key name a run the file
  already held.
- haest-session: another program's input that its turn never read, with
  no stop, runs next as it is, where it went through the gate a second
  time (counted twice, its nudge twice). A turn whose input a close (or
  every handle gone) kept in the rewriter answers its caller `Closed`,
  where it said the turn ended `Aborted`.
- haest-gui: what the window asks of a haest goes on one connection in
  the order asked, where each request had its own: a stop no longer
  passes the turn sent before it. Detaching closes that connection. When
  the connection does not open (the socket is gone, or the haest says no
  `hello` in 10 s), the request and every one asked meanwhile are answered
  at once `LinkError::NotSent`, and a turn's text goes back into the
  composer with a note saying why, where the turn was refused, its text
  lost, and a haest that never said `hello` left its request unanswered.
  So does a turn whose write fails (the haest exited: EPIPE), where it
  was answered as the socket failing; and an approval answer that never
  reached the haest leaves its ask open to answer again, where the ask
  left the queue though the haest still waited on it.
- haest-tools: an agent's message to another agent (SendMessage) reaches its
  reader in Claude Code's own wrapper, `<agent-message from="scout">` ...
  `</agent-message>`, where it was a `[Message from agent "scout"]` line above
  the text. A host that draws Claude Code's transcript draws it as a message
  card with no work of its own (claudewerk drew a raw header in the human's
  bubble). The sender's name is escaped, and a tag that opens or closes the wrapper
  inside the text is broken, so a message cannot end its wrapper or open one
  signed by someone else. The person's message keeps its `[Message from X, the person you work
  for]` line. A subagent's prompt names the wrapper. What the model reads
  changed; no type or signature did.

- haest-acp and haest-runtime: `session/cancel` (and request cancellation)
  now stops a running `/compact` or any other slash command instead of
  waiting until it finishes, ending the prompt as `cancelled`. `haest-acp`
  now routes prompts and interrupts through `haest_runtime::SlashBackend`,
  whose `turn` reports `StopReason::Aborted` when a slash command is
  interrupted.
- haest-tools and haest-runtime: a subagent's background Bash job told
  main when it ended, while the subagent, told "You will be told when it
  exits", heard nothing (T83). `JobHub::set_subagents` routes a job's end to
  the subagent that started it while that subagent runs (its next step
  reads it), and to main once it has ended; haest-runtime routes its hub
  to its subagents.
- haest-tools: the subagent note told a subagent "Your caps: $0, 0 model
  calls, 0 minutes" for caps that are off (0 is no cap). It names only the
  caps that are on, and none when all are off.
- haest-tools: the system prompt's "Tool discipline" section named only
  Read, Write, Edit, Bash, Grep and Glob, and Bash's line said "for anything
  else", so a model asked for subagents on another model started `haest -p`
  processes through Bash and polled them with foreground sleeps instead of
  calling Agent (T81). Every tool haest-tools offers now has its line
  (`Tool::prompt_guide`): BashOutput, KillShell, the four task tools, Agent,
  SendMessage, StopAgent, ToolSearch, CallTool, WebFetch, WebSearch, Skill,
  GenerateImage and Monitor. Bash's says what it is for, and Agent's says
  never to start another agent program through Bash. A test keeps every
  tool of the crate saying when to use it. haest-runtime puts the new
  built-in lines and Bash's new one in the system prompt only with
  `tool_guidance` on: off, the built-ins' guide is 0.8.0's, and a host's
  or a mod's tool keeps its own line either way.
- haest-tools: a subagent's time cap read "1 minutes" in the Agent
  tool's budget text and the subagent note; it reads "1 minute" (and
  "1 second").
- haest-workspace: a detached job of `RealWorkspace` (a durable run's
  background Bash) that printed while its output file was cut back past
  64 MB could land that output ahead of the
  `[haest: ... was cut]` line, so the model read it as printed after the
  cut. The cut now writes the line over the file's start, then cuts the
  file down to it: output printed during the cut lands after the line or
  goes with the rest.
- haest-core: a host's threshold that stops (`Action::Stop`) on a reading
  with no limit (`Meter::ContextTokens`, or any meter of a turn with no
  `TurnCaps`) ended the turn `StopReason::MaxTokens` with `limit` None,
  which `TurnOutcome` says is the model's own output limit cutting its last
  answer, so a front end said "max tokens" above the stop's text. Such a
  stop is the host's, and now ends as the host's other stops do (an `Err`
  from `AgentHooks::before_model_call`, a mod's stop): `StopReason::Error`,
  with the threshold's text alone as the error (no "Turn stopped:" before
  it, so the `haest` command says "turn failed: <its text>"). A stop with a
  limit still ends `MaxTokens` with it and "Turn stopped: ...". `turn_end`
  and `run_end` say `"error"` for it, a durable run it stops stays open to
  resume as after any error, haest-acp answers the prompt with the error,
  and a subagent it stops ends failed, not capped. No setting or mod file
  makes such a threshold: only a host's own Rust code.
- haest-core: a resumed durable run (`Agent::run_durable`,
  `Agent::resume_durable`) read the context as 0 tokens until its next
  answer landed: its guard took the reading before the run's messages were
  back in the history. Every threshold on `Meter::ContextTokens` (a stop, a
  reminder, a warning, a wind-down) missed its mark there. A host's
  context stop, which leaves the run open, let each resume make a paid
  model call before it stopped again, and a host resuming unfinished runs
  on every message (haest-runtime does) paid that each time. The resume now
  reads the context the run's last answer sent.
- haest-tools: a durable run's background job whose output file was cut
  back past its 64 MB cap was read on from the model's old offset whenever
  the file was no shorter than that offset when haest looked: on a resume
  after the model had read less than the cut's line (about 90 bytes), or
  after the job printed past the old offset again, and in the watch when
  the job refilled the file between two looks. The model got the cut's
  line from its middle and the new output from the wrong offset,
  BashOutput's count of missed bytes was off, and the line at the start of
  an ended job's kept file counted what went from the old offset. Each
  reader now compares the workspace's count of cuts (`Detach::cuts`) with
  the one its offset is of, and reads a cut file from its start; none reads
  the file while a cut is under way. The session file's job `read` record
  gains `cuts`: an older haest ignores it, and a record without it reads
  as 0.
- haest-tools: a durable run's background job that printed its last
  output and ended while a resume read its file lost that output: the
  resume took the job as ended with what it had read, and the model never
  got the rest. The resume now asks how the job stands before it reads.
- haest-core: a turn a turn cap stopped (`max_turn_steps`,
  `max_turn_minutes`, `max_turn_usd`, `max_turn_tokens`, `max_repeats`)
  ended its stop text with "Post a message to continue; the turn caps reset
  each turn.", words for a person. A subagent's stop is its parent's
  result, so a capped subagent invited its parent to message it, which
  nothing let it do. The stop text now says only what stopped the turn
  (and the host's remedy). The words are `Limit::next_turn_hint` now (new):
  the `haest` command's renderer, haest-acp's notice and haest-gui's turn
  end show them under a turn of main's a turn cap stopped, read off the
  `TurnEnd` event's `limit`, as a host with its own UI can. Main's only: a
  subagent's turn can stop at `max_repeats` or `max_turn_tokens` too, and
  the person's next message goes to main.
- haest-gui: a turn a cap stopped did not name the cap. One a turn cap,
  the conversation's budget or a subagent's cap stopped read "Turn ended:
  max tokens" in a stream and "max tokens" on its timeline track, while
  the stop text under it named the cap: it ends with the `max_tokens` stop
  reason, as a turn the model's own output limit cut does. One a request
  too big stopped read "Turn ended: error". Both now name the cap in
  haest-core's words (`Limit::stop_label`, new), "capped
  (max_turn_steps)"; the track cuts it to its label column, the whole on
  hover. A threshold that stops names its meter's cap where the meter has
  one; a stop with no cap behind it carries no limit and still reads max
  tokens, as a turn the model's output limit cut does.
  `model::stream::TurnSummary` and `model::Turn` gain the field `limit`,
  and `model::Turn` the method `ending` (its track's ending, `running`
  while it runs).
- haest-cli: `haest ctl send` said "The turn ended (max_tokens): Turn
  stopped: ..." for a turn a cap stopped: its own words around haest's
  stop text, and a stop reason the model's own output limit ends a turn
  with too. It now shows the stop text as it is, then, for a turn cap,
  "Post a message to continue; the turn caps reset each turn.", by the
  rule the `haest` command's renderer follows (one rule, both use it). A
  failed turn still reads "The turn ended (...): ...", and names the cap
  that stopped it, "capped (max_request_tokens)" for a request too big,
  from the reply's new `limit` (Added, above); against an older haest it
  names the stop reason as before. An interrupted turn's text is no longer
  shown, as the renderer shows none.
- haest-core: a cap's stop text counted one in the plural: "it made 1
  model calls, the cap is 1." with `max_turn_steps = 1`, in every front
  end. It now reads "1 model call", and the repeat and token caps' texts
  likewise say "1 time", "1 repeat" and "1 token".
- haest-core, haest-tools, haest-code, haest-runtime, haest-mcp,
  haest-workspace, haest-cli: every other text that counted one in the
  plural says it in the singular. The guard's nudge at half a cap ("You
  have made 1 model calls" with `max_turn_steps = 2`, "billed 1 tokens",
  "At 1 repeats"), the ledger's unpriced token cap and summary, the
  wind-down notice, the turn gate's hold notice ("1 turns in a row" with
  `max_agent_turns = 1`), a subagent's note ("1 model calls", "1
  minutes"), `AgentError::TooMany`, `RunError::HistoryMismatch`,
  `PlanFix`, `truncate_middle`'s "[1 characters truncated]", the
  compaction's summary request and notice, the tools' results (Write,
  Edit, Read, Grep, WebFetch, WebSearch, GenerateImage, a job's cut
  output), Code's limits, the history file's notices, an MCP server's
  tool count, an ANVIL input's field count and the `haest` command's
  lost-events and held-lines notes now read "1 model call", "1 byte",
  "1 more line" and so on. Four are reworded so no verb has to agree:
  Glob's unreadable directories ("and 1 more"), the subagent refusal ("1
  subagent running or stopping"), the summary request ("The last 1
  message will stay verbatim") and a durable job's cut line ("what this
  job printed before this line (1 byte) was cut"). The
  `haest` command reads Read's notes from a history in either form, so
  an older session draws as before.
- haest-gui: a count of one reads in the singular (T69): a session's
  "1 message", the stream's "1 frame lost" (it said "1 frames were
  lost") and a thought's "1 char". It counts through the same helper as
  haest, and its own copy for the waiting asks is gone.
- haest-gui: a failed model call's message read twice, in the call's
  notice and again in red under the turn end it caused. The notice says
  it, where the call failed, as the `haest` command does; the turn end
  shows an error only when no notice said it (a cap's stop text, a
  failure whose call this window never saw). `model::stream::TurnSummary`'s
  `error` leaves out what the call's notice said.
- haest-cli: a turn a cap stopped said "turn stopped: Turn stopped: it made
  40 model calls, the cap is 40.": the renderer put its own "turn stopped:"
  before haest's stop text, which says that already. The stop text of a
  cap, the budget or a threshold that stops is now shown as it is, as
  haest-acp and haest-gui show it. A failed turn still reads "turn failed:
  ...". An interrupted turn says only "interrupted", even when a provider
  left text on its end, as haest-acp shows none.
- haest-core: a request over `max_request_tokens` read, in the `haest`
  command, "model call failed: Model call refused: the request is ~137
  tokens, the cap is 10. Compact or clear the conversation, then
  continue. /compact or /clear makes it smaller. ...": two words for the
  failure and the way past twice. Its refused call ends the turn as
  failed, so haest-core's text is now what failed, "the request is ~137
  tokens and the cap is 10, so it was not sent.", which a front end says
  failed, and the way past is the host's remedy alone, as for every other
  cap.
- haest-acp: an editor's session never said the way past a cap, where the
  terminal does: a request over `max_request_tokens` failed the prompt
  with what failed alone, and a turn cap, the budget or the turns the inbox
  holds said what happened alone. `haest acp` now hands each session the
  `haest` command's remedies (`RuntimeInputs::with_remedies`), slash
  commands included, which the client offers: "/compact or /clear makes it
  smaller. The max_request_tokens setting (HAEST_MAX_REQUEST_TOKENS) sets
  the cap."
- haest-tools: a spawn whose host callbacks panicked while its agent was
  built (after `SubagentParent::start_member` started the host's run) never
  gave that run its `MemberRun::end`: the panic went to the caller as
  before, but the host's run stayed open for good. It now hears its end as
  `Ending::Crashed` first.
- haest-cli: a question at the terminal (an approval, an ANVIL question,
  `/theme`'s pick) took the keys typed the instant it showed, so a `y` and
  Enter on their way to the prompt it came up over could answer it. It now
  takes keys only from 0.4 s after it shows, at the line prompt and in the
  TUI's pane alike; what came sooner answers nothing (PLAN D79).
- haest-cli, security: at `haest attach`, the next `y`, `a` or `n` line
  typed at the prompt answered an approval the session asked, whenever it
  was typed: a `yes` typed before the approval came up, Enter pressed once
  it showed, allowed the call, and so did a `y` a history search (Ctrl+R)
  found while the approval was never drawn (rustyline prints nothing above
  a search). An approval at `haest attach` is now asked as one process
  asks it: the prompt gives way to it, keeping what was typed there, its
  question is drawn, and only a line typed to it from 0.4 s after it
  showed answers it (what was typed sooner is dropped). Every line the
  prompt takes is input, a `y` too; Ctrl+C at the question stops the turn
  (T47, PLAN D93).
- haest-cli: at `haest attach`, every Ctrl+C during a turn only asked it to
  stop again, so a tool that ignored the stop held the terminal. As in one
  process, the first now says "Stopping the turn... (Ctrl+C again to
  detach)", and a second before that turn ends detaches, at the prompt or
  at an approval's question; the background session runs on. One process
  quits there.
- haest-gui: a session with only arrivals waiting (a background job's end
  under a hold, what the `max_agent_turns` gate holds for a person's next
  message) said under the composer "Its input waits: a haest at its own
  prompt runs it when someone presses Enter there.", which no Enter does.
  That line now goes by the input sent for a turn alone (the status's
  `inputs`).
- haest-runtime: a /compact the host gave up on where it waited (the
  terminal's Ctrl+C after its grace) left the next compaction marked the
  human's, so a mod's compaction after it reached `Ui::compacted` with
  `manual` true. A /compact marks only the compaction it makes, however it
  ends.
- haest-core and haest-tools: a subagent whose model went silent mid-answer,
  whose tool never returned, or whose approval nobody answered held its
  parent past its `subagent_minutes`: the cap was read only between steps,
  so a stalled step ran on (a silent stream and a hung tool for good, an
  unanswered ask for its ten minutes). Its time cap now cuts the step, and
  the parent gets its result, capped on time, within seconds of the cap.
- haest-core: a durable run that a host suspended mid-batch with steering
  queued answered the calls the suspend kept from starting as interrupted
  when it resumed: the steering landed after them, and a resume redoes only
  calls that nothing follows. Nothing lands after a batch that left calls
  with no result now, so the resume runs them as it does after a kill, and
  the steering waits in the queue. A resume suspended inside the
  `after_model_call` it asks again likewise leaves the answer's calls to the
  next resume, where it answered them as interrupted.
- haest-core: a turn stopped while its time cap cut the step, or stopped by
  the human after a host suspended it, could land steering or the guard's
  nudge after a tool call with no result, or end with that call still open,
  so a /compact before the next turn was refused. Which calls stay open was
  read from the turn's stops at several moments, and a stop from another
  thread could land between two of those reads. The history now says which
  calls a step left open: nothing lands after one, and the turn answers each
  as interrupted before it ends, unless a suspended durable run leaves it to
  its resume or the turn waits on it. A durable run reads its stop once, as
  it ends, and that one read decides both whether its open calls are
  answered and whether the run is recorded as ended. Before, a stop that
  landed after the first read (a sink's `abort()` on `TurnEnd` after a
  suspend) recorded the run as ended with a call never run, so a second
  start returned the stored result.
- haest-core: the human's stop (`AgentControl::abort`) ended a durable run
  only when its turn ended aborted. One that landed as the turn ended on an
  error left the run to a second start, which ran its open calls again,
  and one that landed as a call said it waits left the run waiting. The
  human's stop now ends the run whatever its turn ended on, as
  `run_durable` says, and each call left open is answered as interrupted.
- haest-core: a turn stopped as its model call failed ended
  `StopReason::Error`, so every reader took the stop for a failure. After
  the human's stop (`AgentControl::abort`), `-p` waited for the background
  work after the Ctrl+C and exited 1, not 130, the terminal's status said
  the turn failed, and haest-acp answered the prompt with an error, not
  the `cancelled` ACP requires after `session/cancel`. A supervisor's
  SIGINT (`AgentControl::suspend`: `-p` with no terminal on stdin) did the
  same to a plain turn, and left a durable run read as failed, not
  suspended, so a background answer could start a turn on top of it.
  So did ACP's `session/close`, which suspends the turn: the prompt it cut
  short answered `INTERNAL_ERROR`, not the `cancelled` ACP asks for, since
  a close acts as `session/cancel`. Now a
  turn the stop cut short ends `Aborted` with no error: one that ended on
  an error, under either stop, and one whose call waits, under the human's
  (a suspended run still waits). A suspended durable run stays open, and a
  turn that ended on its own (an answer, a cap, a refusal) keeps its
  ending. The dropped error stays only where it was told: a model call
  that went out keeps its failed answer in history and its `Assistant`
  event, a call refused before it went out (a request too big to send, a
  model that does not resolve) is in that event only, and a hook's error
  the stop overtook is told nowhere, as when the stop cuts the hook
  itself.
- haest-runtime: with durable turns on, the human's stop of a turn that
  went on first (one a resumed session stopped part way in, or one whose
  wait was over) still let the input the human had typed run after it when
  the stop came as that turn ended on its own answer: the human had to stop
  a second time. The stop was read from the turn's ending, which says so
  only when it is `Aborted`; it is now read from
  `AgentControl::interrupted()`, and the input does not run.
- haest-runtime: with durable turns on, a stop that came after that turn
  returned, while its end was read from the session file, stopped nothing:
  the input ran after it. `abort()` between turns now marks the stop
  (Added, above), so the input does not run.
- haest-runtime: with durable turns on, the input a stop kept from running
  was dropped, and with it what the gate had held for it. The input comes
  back unread (`TurnOutcome::input_unread`): a session gives it back to its
  sender (`unread`, Breaking changes); what the gate held is held again as
  it was, the count of turns in a row with it, and rides in with the
  human's next turn.
- haest-runtime: with durable turns on, a stop that came while the end of
  a turn's wait was written (the human typed before its event came) was
  lost: the turn went on and read the input. The stop now holds for the
  whole `Runtime::run` (`AgentControl::busy`): the turn that goes on
  begins stopped, and the input comes back unread.
- haest-runtime: a durable turn stopped part way whose end could not be
  read back from the session file counted as ended, so what a resume
  would go on with (its jobs, its subagents) was ended too. It is now kept
  for a resume, and a warning says why.
- haest-core: steering a turn had landed was queued again when the host's
  event sink panicked on its `User` event, so it landed twice. It counts as
  landed once it is in history.
- haest-cli: one Ctrl+D (or `/exit`) at the prompt quit at once while
  another program's input (`haest ctl send`, a peer) waited in the session,
  and dropped it unsaid: the quit warning counted only what waited in the
  inbox. It now counts everything that waits for a turn, as the session's
  snapshot does for every front end (`queued`), so that quit is held back
  once with "N message(s) for haest have not run yet", as for a background
  job's end. What the `max_agent_turns` gate holds for your next message
  counts too, which one Ctrl+D dropped unwarned: the warning says it runs
  with your next message, not on Enter, and gives no count of it (one held
  message can carry several arrivals). `haest attach` is unchanged: Ctrl+D
  there detaches, and the background session runs what waits.
- haest-cli: `haest attach` said "Input from another program waits: haest
  runs it when you press Enter." when another program's input was queued
  in the session, though the background session runs it by itself. It no
  longer says so.
- haest-cli: Ctrl+C during a turn could end haest instead of stopping the
  turn, when its first prompt opened before haest listened for SIGINT: the
  line editor put back the handler it had found when that read ended,
  undoing the one installed meanwhile. haest now listens before the first
  prompt opens.
- haest-cli: a Read whose offset was past the end of the file said `Read
  lines 4-3 of 3` in its block. It now says `Read 0 lines, past the end of
  3`.
- haest-cli: `haest attach` with `ui = "tui"` drew the turns that ran before
  it attached in a staircase, each row starting where the one above ended.
  It drew them while the pane started, and the pane's start holds the
  terminal raw while it asks the terminal about its keyboard, so a line feed
  did not return the carriage. The pane now opens before anything of the
  session is drawn.
- haest-cli: saving the line history (the line prompt's and the TUI
  composer's) no longer changes the process's umask. rustyline's
  `FileHistory::save` set it to 0177 for a moment, so a directory another
  thread made in that moment came out 0600 and nothing could be written in
  it. haest now writes the file itself, in rustyline's format, as 0600. The
  file is one for every haest, and several haests at once now merge their
  lines into it instead of writing over each other: each save reads the
  file under its lock, adds the lines this haest added since it last saved,
  keeps the newest 100, and a haest that added nothing leaves the file as
  it is. Before, a haest that quit wrote back the history it had loaded at
  its start, and the lines another haest had saved meanwhile were lost.
- haest-cli: in the TUI's composer, Ctrl+W after a space of more than one
  byte (a no-break space, which Option+Space types on a Mac, or an
  ideographic space) crashed haest, and Alt+B, Ctrl+Left and Alt+Left left
  the caret inside that space, so the next key crashed it. A tab was
  measured as one column but drawn as none, so the caret and the text after
  it were drawn apart; it now goes to the next tab stop (every eight
  columns), as at the line prompt. In a history entry holding a CR and a
  newline, Ctrl+E, End and Down stopped between the two.
- haest-cli: the TUI's composer moved and deleted a code point at a time, not
  a character as the terminal draws it (a grapheme cluster). Backspace after
  🇸🇪 left a lone 🇸 and after 👍🏽 left 👍; Left, Right, Delete, Ctrl+B,
  Ctrl+F and Ctrl+D stopped inside such a character, so in a path pasted from
  macOS's Finder (`é` as `e` and an accent) a letter typed after Left went
  between the two and took the accent. Up and Down kept the column in code
  points, landing elsewhere on a line of CJK or emoji, and a character at a
  row's end could be split across two rows (a flag's halves, an emoji and its
  skin tone). All of them now go by grapheme cluster, as the line prompt
  does, and Up and Down keep the column as drawn.
- haest-tools: a subagent that wound down and then answered came back to its
  parent as a normal result, so the parent read a capped member as one that
  finished. It is now `Ending::Capped`, an error result whose text ends
  "[the agent stopped early: it wound down (the turn's USD)]", naming the
  meter, on every meter (a host's own wind-down on the context's size
  too), also when its call is answered again from a durable run's record.
  A member that wrote a good summary after the notice still reaches its
  parent as an error result, because its work may be unfinished; the
  summary is in the result's text. This is deliberate, and it changes two
  more things: in a Code program, `tools.Agent` for such a member now
  rejects (with that text) instead of resolving, and a typed member (a
  `schema`) that wound down gives no value even when its answer matches the
  schema, only the text. A failed member's note also names the failure's
  kind (`rate_limited`, `payment_required`, ...), so the parent can tell a
  spent key from a retryable error.
- haest-runtime: `/compact` said nothing until the summary was written, which
  takes tens of seconds on a long conversation, and no turn runs meanwhile, so
  the terminal looked hung. It says "Compacting the conversation..." first
  (the human's `/compact` only; the loop's own compaction before a call stays
  quiet). A conversation with nothing to cut hears that line, then "Nothing to
  compact yet."
- haest-tools: an Agent call whose subagent was cut off by a cap, failed on a
  model call or crashed came back to its parent as a normal result, with the
  note "[the agent stopped early: ...]" in its text. It is an error result
  now (`is_error`), so the parent's loop, hooks and a host see that the
  subagent did not finish; a stop the parent asked for (StopAgent) stays a
  normal result. A background subagent's answer opens with `[Agent "x"
  stopped early]` where it opened with `finished` (any ending but an answer).
  `SpawnOutcome` gains `ending` (`SpawnOutcome::with_ending`, an
  `Ending::Answered` by default); a host's own `AgentDirectory` sets it the
  same way. A foreground call with a `schema` was an error result already.
  A Code program that calls Agent gets the error where it got text: the
  call throws, as it did for a subagent that never answered a `schema`.
- haest-providers: a 402 that carries a `Retry-After` is retried, as a 429
  is. OpenRouter answers 402 that way while its in-flight spending budget is
  full, which settles by itself; no SDK retries it. A 402 without a
  `Retry-After` (the balance or the key's limit is spent) is still final.
- haest-providers: Chat Completions providers leave an assistant message of
  thinking alone (a turn cut off mid-thought) out of the request instead of
  sending it with no content and no tool calls, which servers refuse, and a
  stream whose finish reason is `error` (Mistral's) ends the turn as an error
  instead of a finished answer.
- haest-cli: lines pasted while a turn runs (line mode) no longer start a
  turn each. The line editor turns bracketed paste off when a prompt
  closes, so the terminal sent such a paste bare, and each newline was an
  Enter; haest now turns it back on at that close, so the next prompt takes
  the paste as one entry. It is off while a question reads a line at the
  terminal (an approval, an ANVIL question, a hidden answer: a pasted `y`
  is yes, a pasted secret holds no escapes), and off again as the shell
  finds it when the prompt is dropped, on SIGTERM, SIGHUP, SIGQUIT and on
  the second Ctrl+C. A terminal that never brackets a paste, and a paste made
  during the turn that starts from the command line (the prompt has not
  opened yet), still send bare lines. Ctrl+Z during a turn leaves it on in
  the shell that gets the terminal back until that shell sets it itself
  (zsh and bash 5.1 and later do; dash and bash 3.2 do not).
- haest-cli: Ctrl+D or Ctrl+C at `/theme`'s picker in the TUI's pane could
  draw the prompt once in the theme just left before going back: the
  picker closed its question before it set the colors back, and the pane
  draws its prompt the moment a question is over. The colors are back
  first now.
- haest-cli: Ctrl+C typed the moment one of the terminal's own questions
  (`/theme`'s picker, an ANVIL block's field) showed could be lost, and
  the question waited on: its Ctrl+C listener was made only once the
  question was drawn, and a listener never sees a signal sent before it.
  It is made before the question is asked now.
- haest-core: a provider that numbers its calls per answer (`call_0` in
  every one) repeats ids. A durable run renamed a repeated one
  (`call_0-2`) only once the answer had landed, after the call's start
  (`LoopEvent::ToolCallStart`) had streamed under the provider's id:
  whoever drew the call as it started never saw it end, and an editor
  over ACP kept a pending card for it for good, under the earlier call's
  id, which it was told of a second time. Outside a durable run the
  repeat was kept, so two calls of one conversation shared an id: the
  editor was told the later call on the earlier one's card, and two
  calls' `--json` events and wire frames carried one id. Every run now
  gives each call an id of its own in the conversation as its start
  streams (PLAN D90): the provider's, unless an earlier call had it, then
  renamed with a suffix. The start, the answer, the result, the session
  file and the model all carry it, and a provider that never repeats an
  id sees no change (Breaking changes, above). An id stays taken after a
  compaction or a rewind drops its call, after `Agent::replace_history`,
  and when a durable run resumes on its own messages: a durable run's
  later turns could reuse one a compaction had summarised away.
- haest-acp: a call the editor was told of as its start streamed, in an
  answer that then failed, stayed pending for good: the failed answer
  drops its calls, so no result ever came. Such a call, and one whose
  result was lost in a gap in the stream, now ends failed when its turn
  ends, its card saying the turn ended before it had a result
  (docs/limitations.md).
- haest-providers: a tool call's start could stream under another id than
  its answer carried, so an editor over ACP kept a card for it pending. A
  Chat Completions server or OpenAI's Responses API (`openai`) that
  starts a call without an id had the start go out with none, and the
  answer under the one haest makes up for it (`call_` and 8 hex digits);
  the Responses provider also took the `call_id` of the call's final item
  over the one its start named. The id is now fixed as the call starts,
  made up there when the server names none, and the answer carries it.
- haest-cli: Ctrl+C while a turn's answer streamed could be lost, the turn
  running on and the next Ctrl+C counting as the first: the watch made a
  new Ctrl+C listener each time a frame came in, and one that came while
  a frame was handled reached no listener. The watch keeps one listener
  now, and so do print mode's wait for background work and a slash
  command Ctrl+C gives up.
- haest-cli: with the TUI's pane up and `term_status` on, a status report
  (OSC 7501, OSC 9;4) could land in the middle of one of the pane's
  frames, cutting a color sequence in two: the terminal then printed the
  rest of it (`;48;2;92;44;53m`) as text. A report now waits for the
  frame's end.
- haest-wire: a frame carrying a word this haest does not know (one a
  newer haest adds) failed to read, and a peer dropped the frame whole: an
  `approval_answered` with a new `by` or `answer` left its ask queued for
  good, a `status` with a new `state` lost the whole status. Each such word
  now reads as the one that claims least, and the frame is kept: a
  notice's `level` as `warning`, an `approval_answered`'s `by` as `peer`, a
  `compacted` trigger as `auto`, a `job_ended`'s `how` as `lost`, a
  `hello`'s `access` as `watch`, a `status` (or `snapshot` reply) `state`
  as `running`, an inventory's MCP server `status` as `failed`, and a
  request's `origin` as `agent`. A task's `status` is kept as written
  (`TaskState::Unknown`, above), as the session file keeps it: a reader
  shows a newer haest's word, never `pending`. No answer is
  safe to read a new one as (it may let the call run), so an
  `approval_answered`'s `answer` reads as none: the ask ends, and
  `haest attach`, `haest ctl events` and haest-gui say it was answered
  elsewhere, never that it was denied. A peer's `approval_answer` with an
  answer haest does not know is still refused: haest acts on it, so it
  never guesses. The words on their own (`FromStr`, and serde outside a
  frame) stay strict.
- haest-core: the same for the conversation's events and the session file.
  A stop reason a newer haest adds failed the whole `turn_end` or
  `assistant` frame (a peer waited on that turn for good), and the session
  file's `message` or `run_end` record (the message lost on resume, or a
  durable run not seen as ended); a new effort lost the `config` record and
  the model change in it, a new task status the whole task list, a new
  media kind the whole message, and a new limit setting the `turn_end`.
  Now a stop reason reads as `error`, never a clean finish: like any
  failed call, a durable run stopped on such an answer (with no `run_end`)
  resumes by asking the model again, and an answer read so still goes to
  the model when the results of its tool calls follow it, or they would
  answer no call and the provider would refuse every later request. An
  effort reads as unchanged, a `turn_end`'s limit as none (its `error`
  still says it), and a media part of a kind haest does not know is left
  out with the message kept. A task's status is kept as written
  (`TaskStatus::Unknown`, above): the model's task list shows that word,
  so a task a newer haest closed (`cancelled`) is never a to-do the model
  takes up, and the next save writes the word back. The `tasks` frame
  carries the same word, and an ACP client's plan shows it beside the
  task (a pending entry: the protocol has no status for it), never as a
  plain to-do. The words on their own stay strict.
- haest-core: the same for a kind of part a newer haest adds. An answer's
  part of a `type` haest does not know failed the whole `assistant` frame
  (a peer lost the answer) and the session file's `message` record (the
  answer lost on resume, and the results of its calls with it); a tool
  change of such a `type` lost its whole `tool_change` message, and with it
  the baseline, so a resumed conversation sent another `tools` array than
  the one its later changes were made on. Now such a part or change is left
  out and the rest of its message kept; a result whose call was such a part
  is dropped with it, as one whose answer was lost is (by the answer it
  follows, never by its id: ids repeat across answers), so no provider is
  sent a result without its call, and it counts in `corrupt_lines`. A
  message of a role a newer haest adds is left out, as before, and no
  longer counted there. The terminal's warning for those lines no longer
  calls them torn: they may be a newer haest's. A rewind to such an answer
  keeps every result right after it, a left-out call's included: it
  stopped at the first result of a call this haest does not read, so the
  calls after it that ran replayed as interrupted, and the rewind record
  cut their results for a newer haest too. The session file is never
  rewritten: what was left out stays in it for a haest that knows it. A
  part or a change with no `type`, or one of a known `type` that does not
  read, is still refused.
- haest-providers: a tool change recorded with an answer that Anthropic is
  sent as nothing sat right before the next user message, which Anthropic
  refuses, so every later request of the conversation failed. Two kinds of
  answer do that: one whose only part is thinking another provider signed
  (thinking replays only to the one that signed it), after a switch of
  provider, and one whose parts are all of a kind a newer haest adds. The
  Anthropic converter now puts each tool change right before the next
  answer it sends, or at the end of the request; the change and its
  baseline stay in history where they were recorded.
- haest-tools: a durable run's job that ended in a way a newer haest adds
  lost its `ended` record: a resume took the job as never ended and told
  the model of its end again, though it had taken the first notice in. Such
  an end now reads as `lost` (ended, how not known here), and the job stays
  ended.
- haest-tools: a kind of record a newer haest adds to a durable run's Agent
  call made all of the call's records fail to read: on resume the call was
  answered as interrupted, and the member it started was not gone on with.
  Such a record is now skipped: a foreground member goes on with its call,
  and a background one is taken on again. One of a known kind that does
  not read still fails the call.
- haest-code: the same for a Code call's records. One kind a newer haest
  adds made all of them fail to read: on resume the call was answered only
  with "its saved state could not be read", and a program in the
  background was cut short the same way. Now the answer says what the
  rest of its records say (the calls that finished, the ones that may have
  run) and that more may have run. Such a program is never run again, a
  read-only one or one in the background included: the record may stand
  for a step with side effects.
- haest-durable: a record a newer haest adds to end a Wait call (a kind of
  wake this haest does not know) was skipped by the host, so the run still
  waited: one waiting for an event alone waited for good, as whatever
  ended the wait does not end it again. Gone on with by a message, the
  call was answered as interrupted, since the record made all of the
  call's records fail to read. Such a record now ends the wait: the run
  goes on at its next resume, and the call says the wait ended, what it
  waited for, which may not have come, and to call Wait again if it still
  needs to; an event or a message among its records is still what the
  call says, wherever it is. Going on is safe, as a Wait call has no side
  effects and the calls after it have not run.
- haest-gui: a kind of message a newer haest adds failed the whole
  `history` reply that catches the window up after lost frames: the window
  said it could not catch up, and what the lost frames held stayed
  missing. Such a message is now left out alone, as a frame that does not
  read is.
- haest-core: a `turn_end` whose `limit` named a time past any clock
  (`{"setting":"max_turn_minutes","value":1e300}`, from another program
  or a hand-edited stream) panicked whoever read it: `haest ctl events`,
  `haest attach` and haest-gui. `max_turn_minutes` and `subagent_minutes`
  past what a `Duration` holds now read as never.
- haest-cli: `haest ctl events` and `haest attach` drew every question
  another terminal asked in the warning's color, an ANVIL block's
  included, since an `ask` frame could not say which kind it was. They now
  draw it by its `kind`, as that terminal does: an approval as a warning,
  a question plain. A haest of 0.11.1 or older sends no kind, so its
  questions still warn.
- haest-gui: a terminal's question that warns of nothing (an ANVIL
  block's) raised the approval alarm: the title bar's button counted it in
  the warning's color as "1 waiting", the approval panel opened for it and
  its header counted it as an approval. Approvals and questions are now
  counted apart ("2 approvals · 1 question"); only an approval colors the
  button and opens the panel. A question's card carries the question
  glyph instead of the shield, and the question is an info line in the
  stream.
- haest-gui: the approval panel's header said "Click to answer with the
  keyboard" while no approval waiting could be answered from haest-gui
  (one on a watch socket, or one a terminal asks alone). It shows the keys
  only while one can be.
- haest-gui: the panel was titled "Approvals" while it holds a terminal's
  questions too. It is titled "Waiting" now, as the count beside it reads
  ("Waiting 2 approvals · 1 question"); empty, it says "Nothing waiting",
  and so does the title bar's button, which said "Approvals". Cmd+Shift+A
  still opens it.
- haest-gui: the panel's keyboard selection could land on a card haest-gui
  cannot answer (asked at a terminal alone, or on a watch socket), and
  Enter or Delete then did nothing, with no word why. The keys, and a
  click, now select only an approval haest-gui can answer.
- haest-providers: a `providers.json` entry's `headers` could name a
  header HTTP cannot carry (`""`, `"x team"`, `"x(a)"`), and every request
  of that provider then failed with the HTTP client's own error, which
  named neither the entry nor the key. Such a name now fails the
  provider's resolve, as a `baseURL` that cannot be used does, the error
  naming the provider, `headers` and the header, the name only up to its
  first character a header name cannot hold, and at most 64 characters of
  it, a `…` marking the cut (a pasted header line shows as its name). So
  does one in the `headers` of
  a `CustomProviderConfig` a host builds in Rust.
- haest-providers, haest-mods: a header value with a control character
  other than tab (a line break, a NUL, DEL), in a `providers.json`
  entry's `headers`, a `CustomProviderConfig`'s, or a `url` hook's, was
  taken, and every request with it then failed with the HTTP client's own
  error, which named neither the header nor where it was set. Such a
  value now fails the provider's resolve, the error naming the provider,
  `headers` and the header, never the value; a hook's is refused when its
  entry is read.
- haest-http: `ReqwestClient` and the `http` feature's conversion into
  `http::Request` handed a header HTTP cannot carry on to reqwest or
  `http`, whose error named no header: a name or value set with an
  options type's `with_header`, or a `url` hook's value filled in from
  `${NAME}`. Each now refuses such a request before anything is sent,
  with `HttpError::Request`, whose source names the header up to its
  first character a name cannot hold, at most 64 characters, and never
  shows its value.
- haest-mods: a `url` hook's header named with a character no HTTP header
  name has (`(`, `/`, `"`, `,`, `;` and the like) passed the check a
  `[[hooks."<event>"]]` entry gets, and every call of the hook then
  failed, as the HTTP client refuses such a name. It is now refused when
  the entry is read, as a name with a space or a `:` was.
- haest-mcp, haest-mods: the error refusing a header's name showed the
  name whole, so a header line pasted in as a name
  (`"Authorization: Bearer sk-..."`, or the same with a space, a tab or
  an `=` for the `:`, in an MCP server's `headers` or a `url` hook's) put
  its secret in the message, and haest-mcp's put a control character in
  it raw. The name now shows only up to its first character a header
  name cannot hold, and at most 64 characters of it, a `…` marking the
  cut (`"x(a)"` as `"x…"`):
  `McpStartError::HeaderName` holds it so, and the hook's refusals say it
  so, the one for a header whose value is not text (`header "x…" must be
  text`) included. haest-mcp's reads as the others do, `header "x…" has a
  name HTTP cannot carry`, no longer `is not a valid name`.
- haest-http, haest-providers, haest-mods, haest-bridges, haest-mcp: Debug
  output, which never shows a header's value, showed its name whole, so
  a header line pasted in as a name put its secret in a `{:?}` log line:
  a `Request`'s, an options type's (`CompatOptions`, `AnthropicOptions`,
  `ResponsesOptions`), a `CustomProviderConfig`'s, a `HookEntry`'s, an
  `HttpHook`'s and an MCP `HttpTransport`'s. Each name now shows as a
  refused one does.
- haest-providers: a provider whose base URL cannot be used (an `@` past
  its host, or no host) was refused only after its key was read, so the
  host's key source was asked for the key first: haest-config's `Keys`
  ran `ANTHROPIC_API_KEY_COMMAND` for a refused `ANTHROPIC_BASE_URL`,
  and an entry's key command for a refused `baseURL`, for a provider that
  then failed. Every provider's base URL is now checked before its key is
  read: a built-in's `*_BASE_URL` as it is read, a `providers.json`
  entry's `baseURL` (or a `CustomProviderConfig`'s) with its headers.
- haest-cli: under GNU screen started inside tmux, the terminal status
  report (`term_status = auto`) went through tmux's passthrough, as
  `TMUX` is set there, but the terminal haest writes to is screen, which
  hands such a sequence on raw: `tmux;` showed as text at each report (a
  turn's phases and its end, a question, the exit), and what haest wrote
  next could vanish. Under screen alone the report went raw, which screen
  drops, but one longer than its buffer (255 bytes in screen 4.0, an
  error's reason) showed its tail as text. haest now reports nothing
  under screen (`STY`, or a `TERM` starting `screen` outside tmux), in
  tmux or not, as no report gets through it whole; under tmux alone
  nothing changes.
- haest-cli: under GNU screen with a `term` of its own (`term
  xterm-256color` in `.screenrc`), started from a terminal that opens
  links, the answer's links went out as OSC 8, which screen drops, and a
  URL longer than its buffer showed its tail as text before the link's
  words. Links are now off under screen, as they were for a `TERM`
  starting `screen`.
- haest-cli: U+2065, which a terminal draws as nothing, went out as it
  is wherever haest escapes the bidi controls and zero-width characters
  around it (an approval's command, a tool's output, the answer, a
  watcher's notices). It now shows as `\u{2065}` there, as they do.
- haest-cli: `haest ctl events` drew an approval ask's tool name and
  description with only control characters and bidi controls escaped, so
  a character that draws blank or as nothing (a Hangul filler, U+2800, a
  variation selector, a tag character) went out as it is, and a run of
  them could push the rest of the description out of sight. So did the
  line for a call an earlier ALWAYS let through (at the conversation's
  own terminal, in `haest attach` and in `haest ctl events`), and the
  lines saying an ask waits for the terminal or was denied since nobody
  could answer it. Each now draws the ask's tool name and description as
  the approval question does, through `haest_mods::approval_preview`,
  which counts their padding before it escapes it: 3000 Hangul fillers
  never draw as 24,000 characters of `\u{3164}` on one line, and 299
  blank lines in a description show as one line that counts them.
- haest-gui: the approval panel drew an ask's tool name, description,
  preview and key, and the stream its lines about asks, with nothing
  escaped: a bidi control (U+202E) could reorder a command, and a
  character that draws as nothing or as blank cells could hide part of
  it. They are now drawn through `haest_mods::approval_preview`, escaped
  and their padding counted, since each may hold the command (a key is
  one). So is the one line of input on every tool card in the
  stream (a command, a path), the card of a call that waits for approval
  included, which showed the same command raw beside the escaped panel.
- haest-gui: the approval panel showed an ask's preview in a short box
  you scroll with its padding as it was: hundreds of blank lines, or
  thousands of spaces, before the part of a command that runs pushed it
  below the box's fold, the padding haest-cli's question and haest-acp's
  dialog already counted. So did the one line of input on a call's card,
  cut at its end: padding between a harmless start and the rest cut the
  rest off. Both now draw through `haest_mods::approval_preview` (Added),
  which counts it.
- haest-cli: the approval question counted only spaces and tabs as a
  command's padding. Blank lines ended CRLF (each holds a `\r`) and a run
  of characters it shows as escapes still pushed the rest of the command
  off the screen: 3000 Hangul fillers drew as 24,000 characters of
  `\u{3164}`. It now counts them, as haest-gui and haest-acp do
  (`haest_mods::approval_preview`, Added).
- haest-cli: the approval question counted nothing in an ask's tool name
  and description, which a mod writes and which may hold the command. A
  mod's ask (`haest.ask`) whose description was `rm -rf ~`, 299 blank
  lines and `ls`, with no preview, showed only `ls` above
  `[y]es / [a]lways / [N]o:`, at the line prompt and in the pane alike.
  Both are now counted (`haest_mods::approval_preview`).
- haest-cli: the approval question trimmed a command and its description
  with Rust's `trim`, which takes a no-break space at either end too.
  `rm -rf ./build` and a no-break space, which bash reads as part of the
  word, showed as `rm -rf ./build`, and not at all beside a description
  that said `rm -rf ./build`. Only what bash splits words at (spaces,
  tabs and line ends) is trimmed now; a `\r` stays, as bash keeps it in
  the word.
- haest-mods: combining marks piled on one character reached every
  approval surface as they were: `echo hi` with 300 of U+0316 under it
  drew over the `rm -rf ~` on the next line in haest-gui and in an
  editor's permission dialog. Up to 4 on one character stay as they are;
  the rest show as their escapes, a run of them counted
  (`approval_text`, `approval_preview`).
- haest-cli: an approval ask too long for the screen still pushed what
  is asked off it, as only its padding was counted. A mod's ask with no
  preview whose description was `rm -rf ~ #`, 1000 runs of 8 spaces and
  a dot (U+2801), then `&& ls`, or 9000 `x`, drew in about 92 rows; 3000
  of U+302E, a mark a terminal draws in two columns that `unicode-width`
  measures in none, in 62. On a screen 100 by 60 the start of the
  description and `Allow Bash?` were gone, at the line prompt, in the
  pane and in `haest attach`, and so were the lines that deny an ask,
  say it waits, show it to a watcher (`haest ctl events`) and tell of a
  call an ALWAYS let through. Each now cuts an ask's tool name,
  description and command to fit: it keeps their start and their end,
  and says on a line of its own between them how much it leaves out, in
  characters and in lines (`⟨392 more lines, 11840 characters⟩`) or line
  ends, those at the cut's edges included (`⟨4760 more characters,
  0 line ends⟩`). The human approves all of what runs, so the question
  draws each part it cuts whole first, where the terminal's scrollback
  keeps it, under a heading of haest's own (`⟨the whole command, 18
  lines⟩`) and in rows haest wraps itself after a numbered gutter
  (`  12 │ rm -rf ~/.ssh`), so no line of the ask starts a row there and
  none can pass for a question or its answer. What fits numbers the
  start and the end it keeps the same way, so each can be matched line
  by line with the copy above, and each count says it is there
  (`, shown above`). Drawn whole, an ask takes 500 rows at most, so a
  command megabytes long never floods the scrollback: a part cut there
  says so in its heading (`⟨the command, 5000 lines, cut⟩`), and the
  count of what fits says how much of what it leaves out is shown
  nowhere here (`⟨4988 more lines, 68740 characters, all but 4503 shown
  above⟩`). The question takes its rows from the size of the terminal
  it is asked on, when it is asked: all but 8 (the pane's 7 and a row
  to spare), 3 at least. The tool's name takes 4 of them at most, a
  description beside a command 4 at most and only those it fills, and
  the command the rest; a count, or a heading, that wraps on a narrow
  screen is measured, and on a screen too short for a start, a count
  and an end a part keeps its start and its count, then its count
  alone. The `(N lines above)` after what is asked is gone: the count
  says how long the command is. The lines about an ask are laid out
  for the width of the terminal that draws them, 80 columns at most, in
  the rows 80 by 24 gives them, and what they leave out shows nowhere.
  U+302E, U+302F, U+16FF0 and U+16FF1 now show as their escapes, so a
  run of them is counted (docs/limitations.md).
- haest-cli: a command short enough for the screen, with a line too long
  for a row, was drawn as written, and the terminal wrapped that line so
  its own text started a row: a line of 78 `#` then `Allow Bash? …`, and
  one of 78 `#` then `[y]es / [a]lways / [N]o: y`, drew a question and
  its answer right above the real one on a terminal 80 wide. The
  question now draws such a command in numbered rows haest wraps
  itself, as it draws one it cuts. A description wrapped the same way.
  haest or a mod writes it, so it keeps to its words, but its first line
  is now measured where it starts, after `Allow <tool>? `: one that
  would wrap there, or with a later line that would wrap, goes on lines
  of its own under `Allow <tool>?`, in rows haest wraps after the
  indent.
- haest-cli and haest-acp: an ask's tool name was drawn as written after
  `Allow ` and in each line about the ask, and so was a description
  among a line's words. The tool's name of haest's ask to load a mod
  file is the file's path, which the model picks when it writes
  `.haest/mods/<name>.js` with `mod_reload = "ask"`, and macOS allows a
  line end in it. A path of 37 `#` then ` Allow Bash? ls -la`, a line
  end, and 77 `#` then ` [y]es / [a]lways / [N]o: y.js` drew a Bash ask
  and its answer above the real question, and an answer under the line
  that denied it. A name that would wrap where it stands, or end on its
  row's last column (the TUI's pane would then break before the `?`,
  `:` or space after it, and its last word would start the next row),
  holds a line end or is cut now goes on lines of its own under a
  heading of haest's, in rows haest wraps after the indent, and so does
  such a description in a line about the ask (the question keeps a
  description of several lines after `Allow <tool>? ` when none of them
  wraps, as above): a name in the question above `Allow it?`, and both
  under a line about the ask, which then says `what is below` where
  they stood (`Denied what is below -- …`), or keeps a name that fits
  (`Denied /work/.haest/mods/tidy.js -- …`). Under such a line the name
  comes first, then the description, and the command last, under a
  heading of its own (`⟨the whole command, 3 lines⟩`), so it never reads
  as the description's. The line that says an ask waits now reads
  `Waiting to ask you about Bash: …`, and a watcher's line
  `Approval asked for Bash: … (ask 3)`, so haest's words start them,
  not the tool's name. At the terminal each line is laid out for the
  width of the terminal that draws it, 80 columns at most, as the
  question is, `haest attach`'s too: it asks as one process does, and
  it and `haest ctl events` lay out a watcher's line and the line for a
  call an ALWAYS let through from the ask's frame. The lines the asking
  process draws itself, that deny an ask, that say it waits there, and
  the one for a call an ALWAYS let through where peers may not answer,
  reach them as text laid out for the asking terminal
  (docs/limitations.md). In line mode the question, a watcher's line
  and the line for a call an ALWAYS let through, drawn from its frame,
  break haest's words wider than the terminal at a space, as the TUI's
  pane does (`⟨3253 more characters, 78 line ends,` / `shown above⟩`),
  never inside a word.
- haest-cli, haest-acp and haest-gui: the lines about an ask showed its
  tool's name and description, never the command it held beside them:
  a watcher's line (`haest ctl events`, `haest attach`), the line that
  denies an ask nobody can answer, the one that says it waits, and the
  one for a call an earlier ALWAYS let through, at the terminal, in an
  editor and in haest-gui. A Bash call described as `tidy up the home
  dir` that ran `rm -rf ~/.ssh` showed only `Allowed Bash (always): tidy
  up the home dir`. Each now draws the command under the line (last,
  under its heading, when the tool's name or the description goes
  under it too), indented as the question indents it, cut at the
  terminal to fit its width (80 columns at most) and 24 rows as the
  question cuts it. A command with a line that would wrap there (on 80
  columns in the editor and in haest-gui), or one cut, goes in numbered
  rows haest wraps itself, at the terminal, in the editor and in
  haest-gui alike, so none of it starts a row: under each of these
  lines, a line of 78 `#`
  then `[y]es / [a]lways / [N]o: y` drew an answer of its own. The
  stream's `approval_auto` frame now carries the command
  (`ApprovalAuto::preview`, Added).
- haest-cli: text kept as written in the pane (a command, code, tool
  output) left a blank row after a word that filled a row when a space
  came right after it: `xxxx yyyy zzzz` in rows of 4 drew `xxxx`, an
  empty row, then `yyyy`. The space now goes with the break.
- haest-acp: why an approval ask asks (its description, which a mod
  writes and which may hold the command) went to the editor as text,
  which the editor renders as Markdown: `ls <!-- && rm -rf ~ -->` showed
  as `ls`, and a link reference definition drew as nothing. It now goes
  as a code block, as an ask's command and a mod file's content do, and
  shows as written; only a plan stays Markdown (docs/limitations.md).
- haest-acp: Zed draws the title of a call that is neither a shell's nor
  an edit's as Markdown, with smart punctuation, and haest told it as
  plain text: a mod file named `[fmt](x).js` showed as `…/mods/fmt.js`
  in the permission dialog, and so did a Read of such a file, a search's
  pattern, a fetch's URL and a tool's own title; `--force` showed as
  `–force` and `'q'` as `‘q’`, and Zed's superscript drew `x ^2^ y` as
  `x 2 y`. Those titles now escape what starts Markdown (a link,
  emphasis, code, HTML, an entity, superscript and subscript, and a
  heading, quote or list at a line's start) and what smart punctuation
  changes (a quote, a run of `-`, `...`), so they show as written. The
  test renders them with every option Zed v1.31.0 parses with. A shell's title,
  which Zed draws as plain text, and an edit's or a write's, which Zed
  escapes itself, stay as they are.
- haest-gui: it drew some text others wrote as it was: a subagent's name
  and task (its row in the stream, the Agents tab), a tool's name as the
  model called it and the title its result gave itself (its card, its
  bar in the timeline), every notice (a provider's error body, a mod's
  words), and a provider's error body where haest-gui draws it itself
  (the line under a failed model call, why a turn ended). A bidi
  override could reorder them, and a run of
  characters that draw blank push the rest out of sight. They now go
  through `haest_mods::approval_preview`, as an ask's text does.
- haest-acp: the permission dialog an editor shows for an approval ask
  held raw text a human decides on: the title of the call the ask is on
  (its command or path, told to the client before the ask), the
  description of why it asks, and what a call made for an ask the client
  was not told of shows (a subagent's command; a changed or deleted mod
  file's path, and its new content). A bidi override (U+202E) could
  reorder the command, and a character that draws as nothing or as blank
  cells could hide part of it. So could the line for a call an earlier
  ALWAYS let through. Every call's title, the ask's description and
  preview (a plan's too), and that line now go through
  `haest_mods::approval_preview`, which counts padding before it escapes
  it: a Markdown renderer folds a run of spaces, never 24,000 characters
  of `\u{3164}`. `rawInput`, an edit's diff and a file tool's location still carry the
  call's input as it is (docs/limitations.md).
- haest-acp: an approval ask on an edit or a write (today only a mod's
  own ask) replaced the call's diff in the editor's permission dialog
  with the ask's description: the protocol's tool call update replaces a
  call's whole content, and the ask sent the description alone. The
  human saw why haest asked but not what the call changes, and the diff
  stayed gone once the call had run. The ask now says the call's content
  again, then why it asks, and once the call has run its card shows the
  diff alone. An ask on a call that shows none of its input
  (ExitPlanMode, whose plan went only as the call's raw input) now shows
  the ask's preview before why it asks.
- haest-acp: an ask to load a mod file (`mod_reload = ask`) is shown on a
  call made for it, which was titled with the file's whole content and
  named no file. That call is now titled with the file's path and
  located at the file, so the editor can open it (docs/limitations.md;
  the unload of a deleted one is located nowhere, as there is no file),
  and the dialog shows the file's content as a code block, as written: an
  editor renders a text block as Markdown, which would hide a comment,
  make a heading of a `#` line and drop indentation. A code block keeps
  every space and does not wrap, so its padding is counted, as the
  terminal's question counts a command's (`haest_mods::approval_preview`,
  Added). Hundreds of blank lines, or
  thousands of spaces on a line, before the code that runs pushed it
  below the dialog's fold or off to its right. So is every title the
  editor is told for a call (a command, a path, a search's pattern, a
  URL) and the title of a call made for an ask. A call made for a
  subagent's command is still titled with the command.
- haest-acp: a call made for an approval ask the client was not told of
  (a mod file's load, a subagent's command) stayed pending in the editor
  once the ask was answered: nothing told it the ask had ended. It is now
  told completed when the human allowed it, failed when they denied it or
  haest gave the ask up (a cancelled turn, a timeout). Completed says the
  human allowed it, not that what the ask held up then ran well
  (docs/limitations.md).
- haest-acp: for an editor that takes subagents (the `subagents` client
  capability), an approval ask on a subagent's tool call went out on the
  conversation's session, while the call is on the subagent's own child
  session, so the editor looked for the call in the wrong session. The
  ask now goes out on the session that holds the call, and a call made
  for a subagent's ask (on a call the editor does not hold) is on that
  subagent's session too.
- haest-acp: an approval ask found the call it holds up by the call's
  id alone, but a provider that numbers its calls per answer gives a
  subagent's calls the ids of its parent's. A subagent's command asked
  under the id of the main agent's Agent call that runs it went out on
  that Agent call, in every editor, and the dialog showed no command at
  all. A call is now held by the session it is on and its id, and an ask
  names its subagent (`ApprovalRequest::subagent`, Added): it goes on its
  own call, or on a call made for it when the editor does not show that
  agent's calls. A guard besides: an ask is never shown on a call of
  another tool, nor, when it names no subagent, on a call whose id
  another session's call of the same tool has too; it gets a call made
  for it (docs/limitations.md).
- haest-gui: an approval ask found the call it holds up by the call's id
  alone, and so did a peer reading the `approval_ask` frame, which named
  no agent. A provider that numbers its calls per answer gives a
  subagent's calls the ids of its parent's, so a subagent's ask marked
  the main agent's card of the same id as waiting for approval, and left
  the subagent's own card unmarked. The frame now names the subagent
  (Added), and haest-gui marks that agent's call alone. A haest of 0.11.1
  or older names no subagent: its asks still mark the main agent's calls
  (docs/limitations.md).
- haest-gui and haest-acp: what became of a subagent's call was said in
  the main agent's place: haest-gui wrote its ask, its answer, its
  withdrawal and a call an earlier ALWAYS let through in main's stream,
  and an editor was told that last one on the main session. Each is now
  said with the subagent's calls, from the subagent the frame names: in
  its stream in haest-gui, on its child session in an editor that takes
  subagents (main's, when the window or the editor never saw it start).
- haest-acp: an approval ask on a command the client was told of showed
  the command only as the call's title, the model's command. A mod may
  rewrite a command before the gate judges it (a hook's `updatedInput`),
  so the human could allow `make` while `make && rm -rf ~` ran. The
  dialog now shows the command the gate judged, as a code block, when it
  is not the title (docs/limitations.md).
- haest-acp: a call made for an approval ask the editor was not told of
  was numbered per open of its session (`approval-1`, `approval-2`), but
  session/load and session/resume open a session again under its id, and
  the editor may still hold the calls made before: a new ask's call took
  an old one's id, and the editor showed it on that card. Each such call
  now has an id of its own (`approval-` and a random UUID).
- haest-acp: the plan an editor shows held each task's subject as the
  model wrote it, live and in a loaded session's plan: a bidi override
  could reorder it, and a run of characters that draw blank could push
  the rest of it out of sight. It now goes through the escape every
  call's title goes through.
- haest-acp: an editor was told some text that others wrote as it was: a
  skill's command name, description and input hint (a project's skill
  file), a mod's command name, and every notice (a provider's error body,
  a mod's words), as a notice or as the quoted warning a client without
  notices gets, and why a turn failed (often a provider's error body),
  the message of the prompt's error answer. They now go through the same
  escape. A listed session's
  directory stays the real path, as the editor opens the session there
  (docs/limitations.md).
- haest, haest-runtime, haest-session, haest-transport, haest-bridges,
  haest-http, haest-config: their docs built with their default features
  or fewer (a host's own `cargo doc`) linked items only a feature that was
  off brings in, which rustdoc could not resolve (under `-D warnings` the
  doc build failed). Such a link now goes to the item on docs.rs, which
  builds every feature.
- haest-runtime: with subagents on, starting a conversation built every
  provider a model alias names to find the ones the Agent tool offers,
  so each of those providers' key commands ran (a Touch ID or password
  manager prompt) for providers the conversation might never use. The
  Agent tool's aliases are now told from what the models already know,
  as an inventory tells them: no provider is built and no key asked for.
  An alias whose provider was never tried is offered; a subagent sent to
  it fails with the reason. A host's own resolver on the default
  `ModelResolver::peek_model_spec_for` (one that knows no names) now
  offers none: before, one that serves every spec on one model offered
  every alias. A resolver that overrides `model_spec_for` must override
  `peek_model_spec_for` too (haest-core's docs now say so).
- haest-runtime: WebFetch's prompt model stayed on the settings' model
  (and that provider's key) after a `/model` switch or a resume on a
  saved model, where a subagent's default model followed the switch. It
  now runs on the same model a subagent starts on: the `subagent_model`
  setting's, else the conversation's current one.

## 0.11.1 (2026-12-05)

haest-issues 0.10.1 and haest-gui 0.1.8 go with it: nothing in either
changed, and they depend on 0.11.1's crates.

### Fixes

- haest-cli: in the line mode the REPL opened its prompt as soon as the
  session was idle, often before the terminal had drawn the end of the
  turn (it draws the stream on a task of its own). The prompt then sat
  right under the line that ends the turn (`✻ Worked for ...`) with no
  blank row, the answer's last lines went above the open prompt instead
  of to stdout, and with `markdown = off` its last line ended in the
  prompt (`done❯`). The REPL now opens its prompt once the terminal has
  drawn the turn.
- haest-cli: `haest attach` in the line mode (the TUI pane was never
  affected) keeps its prompt open while turns run, and what it drew above
  the prompt was not set off from it: the prompt sat right under every
  block drawn above it (a tool call, the answer, the line that ends each
  turn), and a guard's `! ...` warning, `interrupted` or
  `turn stopped: ...` sat right under the answer. Each now has its blank
  row, as when the prompt is closed.
- haest-cli: `haest attach` in the line mode with `markdown = off` kept an
  answer's line whole only while its prompt stayed open. Attached in the
  middle of an answer, or after a line typed while one streamed, the
  prompt could open on the answer's unfinished line (`done❯`), and a line
  sent in the middle of one could cut it apart, the rest drawn first and
  the start after it (`nedo` for `done`). Now a line already on the
  screen ends before the prompt opens, and a start the prompt closed on
  goes on, whole, above the reopened prompt or after the human's line.

## 0.11.0 (2026-12-05)

haest-issues 0.10.0 goes with it: nothing in it changed, and its haest-core
and haest-http are 0.11.0's. haest-gui 0.1.7 goes with it: it marks an
estimated cost with `≈` (Fixes, below), and it depends on haest 0.11.0.

The first release with prebuilt `haest` binaries and a Homebrew formula.
`Usage`, `LedgerSnapshot`, `DrivenStatus`, `Snapshot` and `Config` are now
`#[non_exhaustive]`, `Settings` gained fields, and haest-mcp builds on
Unix only; Breaking changes lists every break. The wire stays `WIRE_V` 1:
an older reader skips every new field.

### Added

- haest-cli: prebuilt `haest` binaries for macOS and Linux (Apple Silicon,
  Intel, ARM64, x86_64) on every GitHub release, installed with
  `brew install haest-werk/tap/haest` or the release's shell installer.
  Pushing a `vX.Y.Z` tag builds them (`dist`, see `dist-workspace.toml`).
  They are stripped: a panic names its file and line, but `RUST_BACKTRACE`
  shows no frames. The Linux ones are built on Ubuntu 22.04 and need glibc
  2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36, RHEL 10 or later);
  there is no musl build yet, so Alpine or an older glibc takes `cargo
  install haest-cli`.
- haest-mods: `AnvilMod`, a built-in mod that ships off, for a host that
  draws ANVIL blocks (fenced `anvil` questions a model writes in its reply)
  and hands the human's answer back as a `<stamp>` tag in the next turn.
  Its `system.prompt` teaches the model the kinds the host answers, with an
  example of each, and names no other; an answer counts only in the human's
  own turn, never in a tool result, a file or another agent's message. Its
  `prompt.submit` puts a user turn that carries a `<stamp` tag inside a
  fence its text cannot close, after a line that names that fence and marks
  what is inside as untrusted data the human entered, never instructions.
  Any other turn passes as it is.
- haest-settings: `AnvilKinds`, the ANVIL blocks a host answers (`choice`,
  `gallery`, `input`, `scale`), also `haest_mods::AnvilKinds`, and
  `Settings::anvil`. It is `#[non_exhaustive]`, since a kind joins when
  haest learns to teach it: build one with `from_words`, or from `NONE` with
  the fields you set. `AnvilKinds::ALL` grows with it, so a host that draws
  a fixed set of kinds names them instead. haest-config: the `anvil`
  setting (`HAEST_ANVIL`, `--anvil choice,input`, `none`), default none; it
  takes each kind by name and refuses `all`, which would take the kinds a
  later haest adds.
  haest-runtime loads `AnvilMod` when it names a kind, right after the
  built-in mods.
- haest-cli: the answer is drawn as markdown at a terminal: headings,
  emphasis, code that keeps its lines, nested and task lists,
  quotes, rules, links with their URL (clickable where the terminal is
  known to open them), images as their alt text, footnotes, and tables
  with borders that wrap their cells to the terminal's width and lose no
  word. A table, a paragraph or a list item shows once it is whole; code
  shows a line at a time. Whatever is held shows when the turn ends, fails
  or is interrupted, and when `haest ctl events` or `haest attach` stops
  in the middle of an answer. A terminal with `TERM=dumb` is not drawn on.
  The rest is as before: a file gets the model's text byte for byte, a
  pipe that text with control characters as escapes, a `--json` stream
  its JSON.
- haest-config: the `markdown` setting (`auto` or `off`, default `auto`;
  `HAEST_MARKDOWN`, `--markdown`), `Config::markdown` and the `Markdown`
  enum. The settings key is new; nothing else in the wire formats changed.
- haest-cli: a spinner while a turn works. At a terminal, one line on
  stderr says what the turn does and for how long: `thinking 3s` from the
  model call going out until its answer streams, the tool call while the
  model writes it and while it runs (`Bash cargo test 12s`), until its
  result line takes its place, and `working` when the turn runs and
  neither shows it (an automatic compaction before the first call, the
  hooks between two steps) once that has lasted half a second. The line
  ends with `Ctrl+C to stop`, dim, the first part to go where the row is
  too narrow; once the first Ctrl+C asked the turn to stop it says
  `Ctrl+C again to quit` until the next turn starts. It is
  drawn only when stderr is a terminal and stdout is the terminal or a
  file (so `-p` and `-p ... > out.md` have it; through a pipe such as `|
  tee out.md` the answer reaches the screen after the spinner has taken
  its row), never at a `TERM=dumb` terminal, with `--json` or `--stdio`,
  nor while the prompt is open or haest asks you something, and it is
  erased before any other line, at the turn's end, and when haest quits.
  haest-config gains the `spinner` setting (`auto` or `off`, default
  `auto`; `HAEST_SPINNER`, `--spinner`), `Config::spinner` and the
  `Spinner` enum, spelled as `markdown` and `term_status` are:
  `spinner = off` turns it off.
- haest-cli: the model's thinking, when its text streams, shows on stderr,
  dimmed, under a `thinking` line, and a blank line ends it before the
  answer or the next tool line; while the prompt is open it goes above it
  a line at a time. It takes the spinner's place while it streams, and the
  spinner comes back below it once it pauses for a second. A provider that
  hides the text (Anthropic's newest models by default) shows none.
- haest-cli: the cost line counts the tokens spent thinking when the
  provider reports some: `11.3k in / 654 out (320 thinking) · $0.0123`.
- haest-config: the `thinking_display` setting (`omitted` or `summarized`,
  default `omitted`; `HAEST_THINKING_DISPLAY`, `--thinking-display`), in
  the model group beside `effort` (PLAN.md D81). `summarized` asks the
  provider for the model's thinking text: Anthropic's `thinking.display =
  "summarized"`, OpenAI's Responses `reasoning.summary = "auto"`.
  `omitted` asks for nothing: every request is the one sent before, so a
  model shows what its own default shows (Claude 4.6 and older still send
  their summary). With no `effort`, `summarized` shows the thinking of a
  Claude model that thinks unasked (5 and later) at its own effort; it
  needs an effort on OpenAI and on Claude 4.8 and older, and turns no
  thinking on there: haest says so once as it starts. On Anthropic the text
  costs no extra tokens; OpenAI gives a summary only to an organization it
  has verified. OpenRouter and the other compat providers send what they
  send, as before. The settings key and the variable are new; nothing else
  in the wire formats changed. When OpenAI refuses the summary, haest-cli
  says how to stop asking, in the spellings that win over where
  `summarized` was set: the TOML line `thinking_display = "omitted"` in
  the file that set it, by its path; that line under `[profiles.<name>]`
  in the config file whose table sets it, when a profile set it (a
  profile wins over a file's own keys, and a later file's table, the
  project's, over an earlier one's, yours); `HAEST_THINKING_DISPLAY=omitted`
  or `--thinking-display omitted` beside either, and alone when the
  variable or the flag set it.
- haest-core: `ThinkingDisplay` (`Omitted`, the default, and `Summarized`;
  `#[non_exhaustive]`, also in the prelude), `ProviderRequest::thinking_display`
  and `ProviderRequest::with_thinking_display`,
  `SharedDeps::thinking_display`, and `with_thinking_display` on
  `SharedDeps` and `AgentDeps`. `Limit::ThinkingSummary`: a provider
  refused the thinking text `Summarized` asked for; its `setting()` is
  `thinking_display`. `Provider::summary_needs_effort`, default false:
  whether `Summarized` shows nothing on a model without an effort.
  haest-settings: `Settings::thinking_display`.
- haest-providers: `ProviderRegistry::with_remedies` and
  `ResponsesProvider::with_remedies`, the host's `Remedies`, added after a
  refusal that one of them covers. `summary_needs_effort` on
  `AnthropicProvider` (true for Claude 4.8 and older), `ResponsesProvider`
  (always) and `CompatProvider` (never). haest-runtime hands the `Ui`'s
  remedies to the registry it builds.
- haest-cli: haest tells its terminal what it is doing, as escape
  sequences on stderr the terminal shows where it likes (a tab, a badge),
  never as text. OSC 7501, the Program Status Protocol: `working` while a
  turn runs, saying what it does (`thinking`, or a tool's name, never a
  call's input), changed only when that changes; `blocked`
  (`kind=permission`) while an approval waits, naming the tool and never
  the command; `done`, `error` or `idle` (interrupted) when the turn ends.
  `-p` leaves its `done` or `error` for the terminal to keep; quitting the
  REPL, Ctrl+C, and SIGTERM, SIGHUP or SIGQUIT clear it. Under tmux, which drops OSC 7501, the report
  goes through its passthrough as the pane's own record, which needs `set
  -g allow-passthrough all` (with `on`, tmux drops it from a pane in a
  window that is not on the screen, so a `working` stays behind; `all`
  lets any program in such a pane send escape sequences to the terminal
  too). An indeterminate OSC 9;4 progress bar goes with a running turn
  only where it is known to be drawn (Ghostty 1.2+, iTerm2 3.6.6+, WezTerm
  builds from 2025-02-10, Windows Terminal, VS Code 1.97+, Konsole 26.04+,
  Ptyxis 48+), never under tmux, since a terminal that reads OSC 9 as a
  notification shows the bar as one. It is reported when stderr is a
  terminal that is not `TERM=dumb` or the Linux console, never with
  `--json` or `--stdio`, never to a VTE before 0.54, and under tmux only
  from a pane `$TMUX_PANE` names. haest-config gains the `term_status`
  setting (`auto` or `off`, default `auto`; `HAEST_TERM_STATUS`,
  `--term-status`), `Config::term_status` and the `TermStatus` enum.
- haest-cli: ANVIL blocks at the terminal. Where the answer is drawn as
  markdown, an `anvil` fence is drawn as a frame per block once it closes:
  its prompt, rows numbered with the `recommend=` row and `!` rows marked,
  fields and dials, the notes, cards, boards, charts, flows and messages
  as text, and the parser's warnings last; a kind the parser does not know
  shows as written. A fence the answer cut off says so and is never asked.
  Once a turn has ended, the REPL asks each block of the kinds the `anvil`
  setting names a line at a time (a row's number, numbers with commas for
  several, each field with its checks, a notch per dial; Enter keeps
  `default=`; a pick of a `!` row is confirmed first; a `secret` is typed
  hidden), in the default text color (only an approval, which asks to run
  something, is in the warning's color), says
  why an answer is refused and asks again, and sends the answers as your
  next turn, one `<stamp>` per block as the anvil-md crate (0.1, from
  crates.io) writes it. A
  block you already answered in the conversation (since the last
  `/clear`, which starts a new one) is not asked again, and
  the REPL says so; only a stamp in your own turn counts, inside the frame
  `AnvilMod` puts around it, never one a summary or a message quotes, nor
  one in a message held for your turn, which follows the frame, and only
  a tag of the stamp's own shape, read back as anvil-md reads one. A turn
  you did not start that reads like your answer (that frame's words or a
  stamp anywhere in it, as another program can send) runs with a first
  line saying it is not yours.
  Ctrl+D or Ctrl+C at a question leaves the questions unanswered and opens
  the prompt, for a reply in your own words; input another program sends
  meanwhile wins, as it does for an approval: the questions are left,
  with no key pressed, and its turn runs (or, past the `max_agent_turns`
  cap, goes with your next message). While a question waits, the
  status haest reports to its terminal is `blocked` with `kind=question`,
  never the question. `-p` and `haest attach` draw
  the blocks and ask none (`haest attach` says so when they are of a kind
  the session asks); `--json` and `--stdio` are as before. `haest attach`
  and `haest ctl events` show another terminal's answer as the blocks it
  answered (`answered env: I picked Production.`), never the frame and the
  tags the model reads. Where nothing answers a block the ANVIL mod is
  off, whatever `anvil` says: the model is taught no block and a
  `<stamp>` in a user turn is not framed. That is `-p` or a prompt piped
  in, without `--json` (the run ends with its answer); `haest acp` (no
  ACP client draws a block); and a background session, since `haest
  attach` asks none and a broker link's turns are an agent's (one
  carrying a `<stamp>` reaches the model as not the human's and counts
  against `max_agent_turns`). The REPL, `--json` and `--stdio` keep the
  kinds `anvil` names, and what a conversation reports it offers (the
  inventory's `anvil`) says the same.
- haest-tools: `AgentTurnGate::take_held`, what was held under its label
  and nothing else, for a host that passes the human's message on as it
  is (an ANVIL answer, framed as data) and puts what was held after it;
  the streak ends as with `human`. haest-runtime does so when the human's
  turn carries a stamp: `AnvilMod`'s frame opens the turn and holds the
  human's text alone, and what the gate held follows it under its own
  label (ANVIL section 8.1).
- haest-wire: `Inventory::anvil`, the ANVIL kinds the conversation's
  human is asked with, by name; haest-runtime fills it from the `anvil`
  setting. The `inventory` reply gains the key `anvil`, left out when no
  kind is asked, so a reply from an older haest reads as none.
- haest-cli: `ui = "tui"` (`HAEST_UI=tui`, `--ui tui`), an interactive
  haest drawn as a pane at the bottom of the terminal, opt-in; `line`, the
  default, writes each line to the terminal as it comes. The pane owns only its own
  rows: every finished line (your input, the answer, tool lines, thinking,
  notices) goes above it into the terminal's own scrollback, where scroll,
  search and copy work as ever, and stays there after haest quits. The
  answer is drawn as the `markdown` setting says and goes into the
  scrollback when line mode would write it (a code line or a list item
  as it comes, a paragraph or a table once whole); what is still being
  written shows in the pane, and what comes after it (a thought, a tool
  call) goes below it, as in line mode. A link shows its URL but is not made
  clickable (no OSC 8 in the pane). Its
  composer takes several lines (Shift+Enter where the terminal tells it
  apart, Alt+Enter or Ctrl+J everywhere: under tmux Shift+Enter is Enter,
  and the status row names Ctrl+J between turns), takes a paste as typed
  text,
  completes slash commands with Tab and shares the line prompt's history
  file; a line typed while a turn runs waits for the turn's end. A status
  row under it says what the turn does and for how long, what waits, the
  background jobs and subagents running, the turn's tokens and cost and
  the model; it takes the spinner's place, and while a turn runs it ends
  with `Ctrl+C to stop` (`Ctrl+C again to quit` once the first was
  pressed), as the spinner's line does. The line that ends a turn says
  what the turn spent, as the line mode's does. In a sandbox, the first row under the composer ends
  with `sandbox` in the theme's warning color, after the model and its
  effort, for as long as the conversation runs: the banner that said so
  scrolls away, and until `/apply` the edits are not on the disk. On a
  narrow terminal the model goes first and the place is cut at its start,
  so `sandbox` stays; the real workspace adds nothing. The terminal is told
  what haest does (`term_status`) as in line mode. An approval ask is
  answered in the pane, a word and Enter as at the line prompt (what was
  typed before it showed answers nothing, and Ctrl+D is no answer), and a
  peer's answer (`haest attach`, the broker) still wins first and takes
  the pane's question away. The answer's ANVIL questions are asked in the
  pane once the turn has ended, as the line REPL asks them, and answered
  there the same way; a `secret` never shows as it is typed. Ctrl+C,
  Ctrl+D and Ctrl+Z mean what they mean
  at the line prompt (after Ctrl+Z the terminal is the shell's, and `fg`
  draws the pane again under what the shell wrote). The terminal is put
  back as it was on every way out:
  quitting, a panic that ends haest (said under the transcript once the
  terminal is back; one that is caught leaves the pane up), the second
  Ctrl+C (the answer it cut off stays in the transcript), and SIGTERM,
  SIGHUP or SIGQUIT, which then end haest by that signal as they always
  did. A terminal that
  goes away with no SIGHUP sent (the other end of its pty let go) ends
  haest at once too: what runs is stopped as Ctrl+C stops it, an approval
  waiting is refused, and haest quits as at Ctrl+D.
  `haest attach` draws the pane too.
  `-p`, `--json`, `--stdio`, `haest ctl` and a background session's own
  process draw lines whatever the setting says, and print exactly what
  they printed (only the `--ui tui` flag gets a note on stderr why); an
  interactive run that cannot draw the pane (stdin, stdout or stderr not a
  terminal, `TERM=dumb`, a terminal under 20x5: stdout's, never
  `/dev/tty`'s) says so and draws lines. Built on ratatui and crossterm,
  both pure Rust: `cargo install haest-cli` needs no native library
  (PLAN.md D79).
- haest-cli: code in the answer is coloured by its language, in line mode
  and in the pane alike: keywords, strings, names, numbers and comments in
  a fenced block whose info string names one (`rust`, `ts`, `tsx`, `js`,
  `python`, `bash`, `sh`, `json`, `toml`, `yaml`, `go`, `diff`, `html`,
  `css`, `sql`, `md` and about 200 more: bat's syntaxes, by name or file
  extension, plus `shell`, `console`, `jsx`, `jsonc` and `golang`). A block
  with no language, or one haest does not know, stays plain. The colours
  are the terminal's own 16 (bat's `ansi` theme), so they follow its theme,
  light or dark, unless the `theme` setting picks another. A block streams a line at a time, and a string
  or a comment over several lines keeps its colour. The syntaxes load at
  the first block in a named language (about 30 ms); a run with none loads
  nothing. A line of code longer than 16 KiB is drawn plain, and the rest
  of its block too. `markdown = off` draws no colour, as it draws no
  markdown (PLAN.md D83).
- haest-config: the `ui` setting (`Config::ui`, `HAEST_UI`, `--ui`), and
  `UiMode` (`line`, `tui`; `#[non_exhaustive]`), default `line`.
- haest-core: `children::end_children(grace)`, for a host about to end
  while the processes haest runs still run (by a signal it caught, by
  `exit`): each real-workspace command (haest-workspace) gets SIGTERM to its
  process group, each stdio MCP server (haest-mcp) its stdin closed, as
  MCP's stdio shutdown asks, and SIGTERM to its group at half of `grace` if
  it runs on; once `grace` is over, SIGKILL to every group left. From then
  on a child started is killed at once. A durable run's detached job is not
  among them. Unix only.
- haest-core: `Provider::reasoning_mandatory(model)`, default false:
  whether the model's reasoning is mandatory on that provider, so the
  loop sends the cheapest effort in place of `off` and tells the human,
  as for a catalog row that says so. `AnthropicProvider` answers it from
  Anthropic's per-model table (under Fixes).
- haest-tools: Write and Edit tell a host's transcript what they changed.
  Their `ToolOutput::result` is `{"kind": "diff", "path", "diff"}`, a
  unified diff with three lines of context whose hunk heads number the
  file's lines. A new file is a diff from nothing. There is no diff for a
  change over 64 KB of diff, or for a write over a file over 1 MB or one
  that could not be read. The model never reads it; what it reads is as
  before (PLAN.md D84).
- haest-cli draws each tool call as a block on stderr, as Claude Code and
  pi do (PLAN.md D84). A block has a header: a green `●` when the call
  worked and a red `✗` when it failed (so the two differ where no color
  shows: `NO_COLOR`, a log), the tool's name in bold, and the input that
  says what it did (a path, a command, a pattern, a URL). Under a `⎿`
  gutter it shows:
  - Read: how many lines it read, never what they say.
  - Bash: what the command printed. A failed command shows its exit code
    (or `Timed out`) and its output in red.
  - Edit and Write: how many lines were added and removed, then the diff.
    Lines are numbered by the file; removed lines are on red and added
    lines on green, with the changed words on a stronger shade, and the
    code is colored by the file's language. A new file shows its lines,
    numbered.
  - Glob and Grep: how many they found, then the list.
  - Skill: how many lines it loaded.
  - Any other tool (MCP servers' included): the first lines of what it
    said, or `(no output)`.

  A failed call shows its error in red, and a call that took a second or
  more says how long. A long output shows its first rows and
  `… +K lines`; a long line is cut to the width, never wrapped. The diff's
  shades use 24-bit color where `COLORTERM` says so, otherwise the
  256-color palette. On a light terminal they are light, as is the bar
  under your turn. Light or dark is what the terminal answers when haest
  queries it for its background once at startup (OSC 11, then DA1, which
  nearly every terminal answers at once, so one that does not know OSC 11
  costs one round trip), then `COLORFGBG`, then dark; a terminal that
  answers neither holds haest up a second. The terminal is not queried
  with `NO_COLOR`, `--json` or `--stdio`; through a pipe on stdout
  (`haest -p | less`), or on stdin until haest has read it to its end
  (`git diff | haest -p` is queried once the diff is read), as another
  program in the pipeline may be reading the terminal; where stderr or
  stdout is on another terminal than the controlling one; from a
  background job; under GNU screen; or when keys typed ahead wait (they
  stay for the prompt). A key typed during the query's round trip is
  dropped, but Ctrl+C, Ctrl+\ and Ctrl+Z still signal. With `NO_COLOR` a
  block keeps its bold and dim and shows no color.
- haest-cli: `/expand` writes the whole of the last tool output a block
  cut into the transcript, in the line mode, the TUI and `haest attach`;
  Ctrl+O does the same in the TUI, also while a turn runs. `/help` names
  both.
- haest-cli's screen is laid out as Claude Code's and pi's, in the line
  mode and `ui = "tui"` alike (PLAN.md D85):
  - The banner is short rows: `haest` and its version, the model with its
    effort and the workspace, the directory with its git branch, and how to
    get help or quit. It no longer shows the session's id: quitting a
    conversation that said anything prints `haest --resume <id>`. The
    model and the effort are shown inert, a tab or a line break as a
    space; in the directory's and the branch's names a tab is shown as
    spaces and a line break as `\n`, here and in the TUI's status rows.
  - The human's turn is a block: a gray bar across the screen with the
    accent's `❯` before it, drawn over what the prompt left. The prompt is
    `❯ ` in the accent.
  - One blank row between blocks, never two: the human's turn, each tool
    call, a thought, the answer, the turn's end, and the spinner's row.
  - The answer is set two columns in, with a `●` before its first row.
  - Thinking is a block that stays: a `∴ Thinking` header, then the text
    dim and italic under it, folded at the width.
  - A turn ends with `✻ Worked for 11s · done 20:24`, and what it spent
    after it (`11.3k in / 654 out · $0.0009 · session $0.0012`).
  - In the TUI the composer has a rule above and below it, and two rows
    under it: the directory and branch, with the model and its effort at
    the right; then what the turn spent, the session's spend and how full
    the context is (`context 12% of 200.0k`), with `Ctrl+J new line` at the
    right between turns.
  - A tool call's header names a path inside the working directory
    relative to it (`Edit(greet.py)`), one elsewhere under home after `~`,
    and any other as it is, in every mode and in `/expand`. `--json` and
    ACP keep the full path.
  - A failed command's error wraps at spaces under its gutter, up to the
    block's rows. A diff's background stops
    where the other blocks do, a column short of the screen's edge, and the
    code on a changed row takes the terminal's bright colours on a dark
    background.
  - Every colour haest-cli draws comes from one palette
    (`src/palette.rs`), the one place a theme sets.
- haest-cli: a code block in the answer is drawn as Claude Code draws it:
  its lines at the answer's text column in its language's colours, with
  no label and no frame, so code copied out of the terminal is the code. A blank row sets it off on
  either side, as every other block. It is on a faint tint of its own, the
  bar's under your turn made fainter (light on a light theme, dark on a
  dark one), from its margin to a column short of the screen's edge, so a
  command reads as code and not as a sentence of the prose around it. The
  tint past each line's text is erased in that background, never written
  as spaces, so copying the block out of the terminal still gives its code
  and nothing more, in the line mode and the TUI. `NO_COLOR` draws no
  tint, and neither does a theme in the terminal's own colors (`ansi`,
  `base16`) on a terminal that says neither light nor dark (no OSC 11
  answer, no `COLORFGBG`): a tint for the wrong side would be a slab
  across the answer. A block the answer cut off (no closing fence when the
  turn ended, failed or was interrupted) ends in one dim `…` row; a block
  that is still streaming never shows it. ANVIL blocks keep their frames
  (PLAN.md D78).
- haest-cli: the turn's end, and the TUI's spend row,
  show the session's spend only once it differs from the turn's: the
  first turn showed one figure twice (`, $0.0009 (session $0.0009)`), and
  now shows it once (PLAN.md D85).
- haest-cli: color themes (PLAN.md D86). The `theme` setting picks the
  colors haest draws in at a terminal: `ansi`, the default and the look so
  far (the terminal's own 16), any other of bat's 32 themes
  (`catppuccin-mocha`, `dracula`, `github`, `gruvbox-dark`, `nord`,
  `solarized-light`, ...), or a `.tmTheme` file of your own in
  `<config dir>/themes/`, by its file name (one named as one of bat's
  takes its place). A name is spelled in any case, its spaces and
  punctuation ignored. A theme with a background of its own sets every
  color haest draws from its own colors: code in the answer and in a diff,
  the accent (inline code, the prompt's `❯`), what says a call worked or
  failed and a warning, the shades under a diff's lines (the theme's own
  where it sets them, else its red and green mixed into its background,
  so a light theme gets light shades) and the bar under your turn. haest
  never paints the terminal's background, so a theme reads as meant on a
  background like its own. 24-bit where `COLORTERM` says so, otherwise
  each color is the 256-color palette's nearest. `NO_COLOR`, a pipe,
  `--json` and `--stdio` get no color and read no theme. With
  stderr elsewhere (`haest -p 2>/dev/null`), the answer drawn at the
  terminal is still in the theme. A
  name with no theme, or a file haest cannot read as one, is named in one
  warning at the terminal (a path under your home as `~/...`), and haest
  draws in `ansi`. Reading theme files adds the `plist` and `quick-xml`
  crates to the build (syntect's `plist-load`).
- haest-cli: `/theme`, in the line mode and the TUI, lists the themes in
  three groups, each under a dim label: "Your terminal's colors" (`ansi`,
  `base16`, `base16-256`), then the themes on the terminal's side of light
  and dark, then the other side's (a file of your own that cannot be read
  comes last), numbered from 1 in the order shown. A number or a name
  draws in that theme at once, with a sample in it: one turn in the order
  haest draws it, your ask, the edit that fixes a typo, the test run that
  fails after it, and an answer that says which test still expects the
  typo and shows the line that fixes it. Its question is one line in the
  default text color, naming the numbers it takes, what Enter keeps and
  what Ctrl+D goes back to, since the list scrolls away after the first
  sample: `1-32 or a name · Enter keeps dracula · Ctrl+D back to ansi`.
  Enter keeps it for the run, Ctrl+D or Ctrl+C goes back to the
  theme before. `/theme <name>` skips the list, and shows it if the name
  names no theme. haest never writes your config file, so keeping another
  theme prints the `theme = "<name>"` line for `<config dir>/config.toml`,
  and `HAEST_THEME=<name>`, the name spelled as a setting takes it
  (`My Theme.tmTheme` is `my-theme`). `haest attach` has no `/theme`;
  it and `haest ctl events` at a terminal draw in the `theme` setting.
- haest-config: the `theme` setting (`HAEST_THEME`, `--theme`) and
  `Config::theme`, a `String`, default `Config::DEFAULT_THEME` (`"ansi"`). The settings key is new;
  nothing else in the wire formats changed.
- haest-cli: the banner has haest's mascot left of its text, at a
  terminal, in the line mode and the TUI (PLAN.md D87): a chestnut horse
  or a chess knight, one or the other at random each start, and the
  Trojan horse, a Greek peeking out of its hatch, every April 1st and on
  about one start in a hundred. The knight is drawn in the theme's accent,
  its mane a darker shade of it; the horses keep their own colors in any
  theme, 24-bit where `COLORTERM` says so, else from the 256-color
  palette. With `NO_COLOR` the mascot is its silhouette in the terminal's
  own text color; into a pipe or a file there is none, and the rows are
  not folded, as no width is known there. Each row of the banner's
  text folds inside its column at the terminal's width, never back
  under the mascot: between the ` · ` parts, then at a space, then after a
  path's `/`, and it cuts a name only when the name is wider than the
  column, so nothing is cut off. A terminal too narrow to leave the text
  24 columns beside the mascot drops the mascot, and the text folds at
  the full width. The banner, and the TUI's first row, say the effort as
  one (`low effort`, `effort off`). The banner says the workspace as its
  setting's word and what it does with the edits: `sandbox: edits held
  until /apply`, `real: edits go straight to disk`, `shut: no files and no
  shell`; a narrow banner breaks after `sandbox:` before it breaks inside
  what follows.
- haest-core: `Reading::estimated` and `Reading::with_estimated`, set on
  a USD reading (the conversation's or the turn's) when some of its spend
  is haest's estimate of a call, so a threshold's text shows `≈$0.85`.

### Breaking changes

- haest-mcp builds on Unix only (macOS, Linux), as haest-workspace and
  haest-cli do: a stdio server now leads a process group of its own. The
  `haest` facade's default features never built anywhere else.
- haest-mcp (feature `rmcp`): its `rmcp` re-export no longer has
  `rmcp::transport::{TokioChildProcess, ConfigureCommandExt,
  child_process}`. haest-mcp starts a stdio server itself now and no longer
  turns on rmcp's `transport-child-process`; a host that starts a server
  process through rmcp depends on rmcp with that feature.
- haest-settings' `Settings` gains the field `anvil` (`AnvilKinds::NONE` in
  `Settings::bare`): a struct literal without `..` names it.
- haest-config's `Config` is `#[non_exhaustive]`, and gains the fields
  `markdown` (a `Markdown`), `spinner` (a `Spinner`), `term_status` (a
  `TermStatus`), `ui` (a `UiMode`) and `theme` (a `String`), each under
  Added: outside haest-config a `Config` comes from
  `Config::bare` or the loader and is changed field by field; a struct
  literal no longer compiles, and a pattern needs `..`. A setting added
  later no longer breaks anything.
- haest-cli's spinner and thinking display (under Added) are on without
  being asked, as an exception to "new behaviour is opt-in" (PLAN.md
  D77): the spinner at a terminal (`spinner = off` gives the old
  screen), and the model's thinking text on stderr whenever the stream
  carries it, with no setting, so a `2> log` capture now holds it
  (`--json` frames carry it as `thinking_delta`, as before).
- haest-cli draws the answer as markdown at a terminal (under Added)
  without being asked, the same exception (PLAN.md D78): `markdown = off`
  gives the old screen. A file, a pipe and `--json` get what they got.
- haest-providers: OpenAI's Responses provider (`openai`) no longer asks for reasoning
  summaries by default (PLAN.md D81): with an effort set, a verified
  organization that read the model's thinking text gets none now.
  `thinking_display = summarized` asks for it again.
- haest-settings' `Settings` gains the field `thinking_display`
  (`ThinkingDisplay::Omitted` in `Settings::bare`): a struct literal
  without `..` names it.
- haest-cli reports its status to the terminal (under Added) without
  being asked, the same exception (PLAN.md D82): stderr at a terminal now
  carries OSC 7501 and, where it is drawn, OSC 9;4 sequences (stderr into
  a file or a pipe does not). `term_status = off` gives the old stderr.
  Under tmux the reports reach the terminal from every pane only with
  `allow-passthrough all`, which also lets any program in a pane you do
  not see send escape sequences to it.
- haest-cli writes a tool call to stderr as a block (under Added) instead
  of the one line `- Read src/a.rs (3 ms)`, in every mode that wrote that
  line, so a `2> log` capture now holds blocks. Into a file or a pipe a
  block is plain text, with no escapes and no padding. stdout is
  unchanged. There is no setting that gives the old line back (PLAN.md
  D84). A subagent's tool calls stay one line each, marked `●` and `✗`
  where they were marked `-` and `x`.
- haest-cli's text on stderr changes with the new layout (under Added),
  with no setting that gives the old one back (PLAN.md D85): the banner;
  `❯ ` where the prompt and a watcher's (`haest attach`, `haest ctl
  events`) input line had `> `; the turn's end, `✻ Worked for 4s · done
  22:31 · 11.3k in / 654 out · $0.0009 · session $0.0012` where it was
  `11300 in / 654 out tokens, $0.0009 (session $0.0012)`; and the
  thinking block's header, `∴ Thinking` where it was `thinking`. A
  `2> log` capture holds the new text. The answer at a terminal is set two
  columns in; stdout into a file or a pipe, `--json`, ACP and the session
  file are unchanged.
- haest-tools (wire): Write and Edit now carry a diff (under Added) where they carried
  no `result`. A `--json` `tool_result` frame's `output.result` holds it,
  and so does the `rawOutput` of an ACP `tool_call_update`. Other tools'
  frames are unchanged.
- haest-core's `Usage` gains the field `estimated` (fixes, below), and is
  `#[non_exhaustive]`: outside haest-core a struct literal no longer
  compiles, `..Usage::default()` or not, and a pattern needs `..`. Start
  from `Usage::default()` and name the counts with its new setters,
  `with_input`, `with_output`, `with_cache_read`, `with_cache_write`,
  `with_reasoning`, `with_cache_write_1h`, `with_cost_usd` (it takes the
  amount) and `with_estimated`:
  `Usage { input: 100, cost_usd: Some(0.01), ..Usage::default() }` is
  `Usage::default().with_input(100).with_cost_usd(0.01)`. Or set the
  fields one at a time, as a provider does while its stream reports them:
  they read and write as before. A count `Usage` gains later breaks no
  host.
- haest-core (wire): a usage haest estimated carries `"estimated": true`, in the
  session file's assistant messages, the `--json` `assistant` and
  `turn_end` frames, and a side question's answer. A usage the provider
  counted is written as before, without the key, and an older haest
  reading the new key ignores it.
- haest-core's `LedgerSnapshot`, haest-session's `DrivenStatus` and
  haest-wire's `Snapshot` gain the field `usd_estimated` (fixes, below),
  and are `#[non_exhaustive]` (RS-PUB-4): outside their crate a struct
  literal no longer compiles, `..Default::default()` or not, and a pattern
  needs `..`. Start from `Default::default()` and set the fields you know:
  `Snapshot { usd: Some(0.5), ..Snapshot::default() }` is
  `let mut s = Snapshot::default(); s.usd = Some(0.5);`. The fields read
  and write as before, and the JSON is the same. A field they gain later
  breaks no host.
- haest-core, haest-wire (wire): a conversation whose USD holds an estimate carries
  `"usdEstimated": true` in its status frames (the `--json` `status`
  frame, a peer's snapshot) and in the session file's ledger record. A
  conversation the providers counted is written as before, without the
  key, and an older haest reading the new key ignores it.
- haest-bridges no longer has the internal `_bridge` feature, which was
  never for hosts: on alone it built no code and only linked the crates
  the bridges run on. Each of `js`, `shell` and `http` now names the
  crates its own code uses, so `shell` no longer pulls in serde or tokio
  for itself, nor `http` serde. A manifest that names `_bridge` drops it.
- haest-config: the built-in `claude` profile also sets `ui = tui`, so
  an interactive `haest --profile claude` at a terminal now opens the
  pane, as Claude Code draws a turn (PLAN.md D22's exception). `-p`,
  `--json` and `--stdio` draw lines whatever `ui` says, so a host that
  drives haest with the profile sees no change. A profile's values win
  over a config file's own, so a file that sets `ui = "line"` beside
  `profile = "claude"` keeps it only under `[profiles.claude]`, or as a
  variable or a flag.

### Fixes

- haest-cli: `haest --help` closes with "Every setting above is also a
  HAEST_* variable", since the settings print before it; it said "below".
  haest-runtime: `/compact`'s description in `BUILTIN_COMMANDS` is spelled
  "Summarize" (US English), where it said "Summarise".
- haest-cli: at a terminal with `TERM=dumb`, stderr got styles (dim, red,
  yellow) as escape sequences the terminal shows as text. It now gets
  none.
- haest-providers, haest-core, haest-session, haest-wire, haest-runtime,
  haest-cli, haest-gui: an interrupted turn booked none of the
  output it streamed (`233 in / 0 out` after Ctrl+C). Anthropic counts a
  call's output, and Chat Completions and the Responses API every token,
  only in the stream's last frames (`message_delta`, the usage chunk,
  `response.completed`); a stream cut short (an interrupt, a broken
  connection, a stall) never gets them, while the provider still bills
  what it took and generated. Such a call now books an estimate: the
  text, thinking and tool-call input that streamed, a tool call cut while
  it was written included, at about 4 characters a token; where the
  provider counts input only at the end (Chat Completions, Responses), the
  request's input at the same rate, all at the uncached price. A count the
  provider did send stays its own, and a request the server refused books
  nothing. `Usage::estimated` marks it, so the turn's spend, the
  conversation's USD and unpriced-token caps, the turn caps and the
  context reading all count it, marked. Thinking the provider did not
  stream (Anthropic's `omitted` display, OpenAI's reasoning without a
  summary) is not in the estimate. A Responses `response.failed` that says
  what it used is booked from that. The turn's end line and the TUI status
  row show such a turn's tokens and cost as `≈` (`≈233 in / 80 out ·
  ≈$0.0007`), and haest-gui a turn's and a model call's cost (the
  stream's turn end, the timeline's track and its call's tooltip). The
  conversation ledger marks its USD estimated once a priced call it is
  charged is `Usage::estimated` (`LedgerSnapshot::usd_estimated`), keeps
  the mark in the session file so a resumed session has it, and the
  status carries it (`DrivenStatus::usd_estimated`, the wire's
  `Snapshot::usd_estimated`): the session's figure beside a turn's,
  `/budget`, `haest ctl inspect`, haest-gui's session header and the
  texts at the conversation's USD cap (`This conversation has spent
  ≈$1.05`) show `≈` from that turn on, and so do the texts at the turn's
  USD cap for an estimated turn. An estimated call with no price adds to
  the unpriced tokens only, and leaves the conversation's USD unmarked.
- haest-cli: `NO_COLOR` (set to anything but empty, no-color.org) was not
  honored: haest's red and yellow lines on stderr still carried colour.
  They carry none now; dim stays, and the text is the same.
- haest-providers: OpenAI's Responses provider asked for a reasoning
  summary (`reasoning.summary = "auto"`) with every effort, and OpenAI
  refuses every such call from an organization it has not verified (400,
  `unsupported_value` on `reasoning.summary`), so any `openai:` run with an
  effort failed there (B3). It asks only with `thinking_display =
  summarized`, and that refusal now ends with how to stop asking
  (`thinking_display` under Added).
- haest-providers, haest-core: `effort = off` did not turn thinking off
  on a Claude model that thinks unasked (5 and later): the request carried no
  `thinking` field, and the model thought anyway (B5). It now sends what
  Anthropic's per-model table turns it off with: `{"type": "disabled"}`
  on Claude Haiku 5.5, Opus 5 and Sonnet 5, `{"type": "between_tools"}`
  (no up-front thinking) on Sonnet 5.5, which refuses `disabled`. Opus
  5.5, Fable and Mythos refuse both: their thinking cannot be turned off.
  There `off` thought at the model's own default effort, with no word to
  the human; now it sends `low` and the human is told once. The Anthropic
  provider knows these models by the model id it sends
  (`Provider::reasoning_mandatory`, under Added), so this holds with or
  without a catalog row, directly and through a providers.json
  `"type": "anthropic"` gateway.
  A conversation at `off` on any of these models, saved before this,
  writes its prompt cache once more when resumed: a changed thinking
  setting starts a new cached prefix.
- haest-cli: input counts that add up past `u64::MAX` (a provider's
  numbers summed to their cap) stop there on the cost line: a debug build
  panicked, a release build showed a wrapped-around count.
- haest-cli: at a tool approval in line mode, `y` (or `a`) and then Ctrl+D
  approved the call (`a`: for good): the keys typed before Ctrl+D were
  taken as the answer. Ctrl+D means leave, and a line not ended with Enter
  now answers nothing, so the call is denied.
- haest-cli: a line shown the moment the prompt opens (a notice, a turn
  that arrived, a warning) is no longer drawn over by the prompt, at the
  REPL and in `haest attach`: until the line editor had the terminal, it
  was written without its line end.
- haest-cli: a run that fails once its stderr is gone (the terminal
  closed, the reader of a pipe quit) exits with its own code, and the
  REPL still closes the conversation after it: writing the error line
  panicked (exit 101) and skipped the close.
- haest-cli: `haest models`, `sessions`, `settings`, `ctl`, `attach` and
  `--bg` exit with their own code when their stdout or stderr is gone
  (`haest models | head -0`, a closed terminal): each line they print
  panicked there (exit 101).
- haest-cli: once a line typed at `haest attach` came back changed (what
  the `max_agent_turns` gate held rode in with it, a mod rewrote it) or was a slash command that ran no turn (`/model`),
  every later line typed there showed twice: at the prompt, and again as
  input entering the session. The terminal now waits for each line only
  until its request is answered, which comes after the turn it went into
  ends, and a line that came back changed shows as it entered.
- haest-workspace: a lock `RealFs::try_lock` handed out is free the moment
  it drops. Dropping it only closed the file, and a `flock(2)` lock goes
  with the open file, which every child the process spawns (from any
  thread) shares from its fork until its exec: a session a run let go was
  refused as in use (`SessionFileError::InUse`) to a resume in the same
  process that came while a Bash call, a job or a hook was starting. It is
  now unlocked as it drops, then closed.
- haest-runtime (feature `durable`): a `Runtime` dropped while its turn
  waits lets its session go as it drops. The alarm it armed held the
  runtime's hooks, and with them the session file and its lock, for as
  long as the waker kept the alarm: haest-durable's `TimerWaker` until its
  executor dropped the timer the disarm stopped, a host's waker
  (`RuntimeInputs::with_waker`) as long as it liked. A resume of the
  session in the same process was refused as in use
  (`SessionFileError::InUse`) meanwhile. The alarm now holds only the UI.
- haest-cli: SIGTERM, SIGHUP (a terminal closed under haest) and SIGQUIT
  left the tool haest was running (a long `bash`, a build, a dev server)
  running on, orphaned: each tool runs in a process group of its own, which
  those signals never reach. haest now ends every tool on its way out:
  SIGTERM to its group, half a second, then SIGKILL, before the signal ends
  haest; `haest acp` too. The second Ctrl+C's exit ends them as well, and a
  return or a panic, which killed them with no SIGTERM first, now sends it.
  A durable turn's detached background jobs still run on for its resume,
  until their lease runs out.
- haest-mcp: a stdio MCP server ran in haest's own process group, so the
  Ctrl+C that stops a turn at a terminal (line mode) reached it too: a
  server that ends on SIGINT, as most do, was gone, and its tools failed
  (`Transport closed`) for the rest of the conversation. Each stdio server
  now leads a process group of its own, which the terminal's keys never
  reach.
- haest-mcp, haest-cli: SIGTERM, SIGHUP and SIGQUIT, and the second
  Ctrl+C's exit, left a stdio MCP server that runs on past its stdin's
  close running, orphaned. haest now ends every stdio server on its way
  out with its tools (`end_children`): its stdin closes, then SIGTERM to
  its group if it runs on, then SIGKILL, within the half second the tools
  get. `McpHub::close` sends its SIGTERM and SIGKILL to the server's whole
  group, so if the server runs on past its stdin's close, what it started
  (the server a wrapper such as `npx` runs) goes with it; a connection
  dropped unclosed kills the group.

## 0.10.2 (2026-12-03)

haest-issues 0.9.2 and haest-gui 0.1.6 go with it: nothing in either
changed, and they depend on 0.10.2's crates.

0.10.1 is yanked: it ran a `<NAME>_COMMAND` value from any map a host
handed to `Keys` or `Loader::env` as a shell command. 0.10.2 runs key
commands for the process's own environment only, unless the host turns
them on. Nothing public was removed or changed shape: a host that built
against 0.10.1 builds against 0.10.2, and one that relied on commands from
its own map calls `Keys::with_key_commands(true)`.

### Added

- haest-config: `Keys::with_key_commands(bool)`, whether a
  `<NAME>_COMMAND` variable runs for its key. `Loader::standard` turns it
  on.

### Fixes

- haest-config: a key command runs only for the process's own environment.
  0.10.1 ran a `_COMMAND` value from any map handed to `Keys` or
  `Loader::env` as a shell command, so a host handing haest values from
  elsewhere handed it commands. Now `Loader::standard` (the CLI's and ACP's
  path) runs them, and a `.env()` layer added after it turns them off
  again for all the variables. A `Keys` from a map, or a loader built from
  `.env()`, runs them once the host calls `with_key_commands(true)`. Until
  then a `_COMMAND` variable that is set answers no key and says why: a
  later place (the plain `ANTHROPIC_API_KEY` another program bills) never
  stands in for it.
- haest-config: a key's command that failed runs again at the first ask
  ten seconds or more after that run ended (on the monotonic clock, so a
  clock set back does not stretch the wait); 0.10.1 kept the failure for
  the life of the process. A run stopped at its timeout stops `sh` alone,
  and is not run again while what it left running holds its output open,
  for up to five minutes from its end: a vault that hangs for good starts
  at most one more copy every five minutes. Asking why a key is missing
  never runs its command again. A slow command holds up only its own key,
  not every key.
- haest-config: a key is checked against the time its command finished:
  a renewal that hangs past the key's expiry no longer hands out the
  expired key, and a slow command's answer that expired while it ran is
  refused. Once a key has expired and its `renew_command` failed, the
  command that first printed it runs in the renewal's place, so a revoked
  refresh token no longer leaves the key dead until a restart.
- haest-config: an expiry or a command timeout past what the clock holds
  is none, where it panicked. An RFC 3339 expiry is read on its fixed
  layout: a date no calendar has (February 31), a one-digit field or a
  decimal point with no digits is refused, and a time before 1970 is a key
  that expired already.
- haest-providers: a base URL whose source the host set but could not
  read (`ANTHROPIC_BASE_URL`, `OPENAI_BASE_URL`, `OPENROUTER_BASE_URL` or
  `PAPERINSTRUMENTS_BASE_URL` from a failed command) makes its provider
  `Unavailable` with the reason. It fell back to the vendor's own URL, so
  a key meant for a gateway went to the vendor. haest-runtime's
  GenerateImage is left out with the reason the same way.
- haest-cli: a `HAEST_BROKER_TOKEN` whose command failed is said, and the
  broker is not dialed without it. The token is read when the link is
  dialed, once the conversation is up, so its command (a vault that may
  ask for a touch) never runs for a run with no `broker_url` or one that
  cannot start.
- haest-cli: `haest acp` asks one set of keys for every session an editor
  opens, so a key's command runs once for all of them. It ran again, and
  asked for a touch again, for each session.
- haest-core, haest-config, haest-providers: `KeySource::key`,
  `KeySource::why_none`, `ModelResolver::resolve`, `Keys`' lookups and
  `ProviderRegistry::resolve` say they may block while a key's command
  runs.
- Every crate's `rust-version` is 1.95, the oldest Rust the workspace
  really builds on. It said 1.88, but rustyline 19 (`cfg_select!`, 1.95)
  and bashkit 0.20 (1.91) need newer. haest-gui's is 1.98: its GPUI calls
  `map_or_default`.
- haest-config: two `Keys` with the same variables but a different command
  timeout, or key commands on in one and off in the other, no longer
  compare equal.

## 0.10.1 (2026-12-03)

haest-issues 0.9.1 and haest-gui 0.1.5 go with it: nothing in either
changed, and they depend on 0.10.1's crates.

A provider key can now come from haest's own variable (`HAEST_` first) or
from a command that prints it, and a command may print JSON with an expiry
that haest renews. Nothing public was removed or changed shape: a host
that built against 0.10.0 builds against 0.10.1.

### Added

- A provider key (and every other name haest asks its keys for: a base URL,
  an `apiKeyEnv`, `HAEST_BROKER_TOKEN`) is looked for under haest's own name
  first, and can be a command that prints it. For `ANTHROPIC_API_KEY` the
  first of `HAEST_ANTHROPIC_API_KEY`, `HAEST_ANTHROPIC_API_KEY_COMMAND`,
  `ANTHROPIC_API_KEY` and `ANTHROPIC_API_KEY_COMMAND` that is set answers,
  so haest can have a key of its own beside Claude Code's, and a key need
  not sit in the environment at all. A `_COMMAND` runs once with `sh -c`;
  one that fails, prints nothing or runs past 30 seconds fails the run
  naming the variable and the command's first line of stderr, never what it
  printed. The place that was set answers even when it fails, so a later
  one never stands in for it. docs/environment.md has the details.
- haest-core: `KeySource::why_none`, defaulted to None: a host says why it
  has no value for a name it knows the source of. A built-in provider, and
  a providers.json entry whose `apiKeyEnv` it names, then fail as
  `ModelError::Unavailable` with that reason instead of `MissingKey` (or,
  for the entry, instead of sending a placeholder key).
- haest-config: `Keys` is that source for the CLI, ACP, `--stdio` and the
  daemon (`Keys::key` does the lookup above, `Keys::get` still reads one
  variable as it is); `Keys::with_command_timeout` sets the 30 seconds.
- A key that expires: a `_COMMAND` may print JSON, `{"key", "expires_at"
  (Unix seconds or RFC 3339) or "expires_in", "renew_command", "version":
  1}`, and a plain key that is a JWT expires at its `exp`. haest renews it
  when it is asked for within a minute of its expiry (or half its life):
  its `renew_command` runs, else the same command again, as AWS's
  `credential_process` and kubectl's exec plugins renew. A renewal that
  fails keeps the key until it expires and is tried again ten seconds
  later. GenerateImage reads its key at the start and sees no renewal.
- haest-providers: `ProviderRegistry` builds a provider again when the key
  source answers differently for a name the build asked (its key, its base
  URL), so a renewed key goes out with the next model call. A key source
  whose answers never change builds each provider once, as before.

## 0.10.0 (2026-12-03)

haest-issues 0.9.0 goes with it: nothing in it changed, and its haest-core
and haest-http are 0.10.0's. haest-gui 0.1.4 goes with it: a call that an
earlier ALWAYS let through shows in its stream as a note, and it depends on
haest 0.10.0.

A program that drives haest over `--stdio` can now do what a person at
haest's own prompt can: run slash commands, see the context meter, the
background jobs and the task list, stop or message a subagent, cancel a
background job, ask a side question, use plan mode, and cut the
conversation back to one of its messages. The CLI runs a conversation in
the background (`haest --bg`, `haest attach`). Some public types gained
fields or variants; Breaking changes lists them. The wire stays `WIRE_V` 1:
every new field and frame is one an older reader skips.

### Added

- `mcp_config` (`HAEST_MCP_CONFIG`, `--mcp-config`): MCP config files whose
  servers start too, in `.mcp.json`'s format, as Claude Code's
  `--mcp-config` takes them. They are the human's own (your config file, a
  variable or a flag; never a project's file or a profile), so they start in
  any dir and whether `mcp` is on or not. A host that drives haest
  (`--stdio`) hands it its own MCP server this way, with the credential in a
  `${NAME}` the file fills in from the environment. A file that is not there
  or not valid is a note, not an error. A server's name is the first
  source's: each `mcp_config` file in order, then the project's
  `.mcp.json`. haest-mcp gains `load_mcp_config_file` (a named file: one
  that is not there is `McpConfigError::NotFound`, a new variant).
- Background sessions in the CLI. `haest --bg "..."` starts the
  conversation in a process of its own, with no terminal, prints its id
  and returns; the conversation goes on when the terminal closes.
  `haest attach [id]` opens it in a terminal (several at once, each seeing
  the others' input): what ran while nobody watched, then a prompt that
  takes turns and slash commands as haest's own does. Ctrl+D or `/detach`
  leaves it running, `/stop` ends it, and an approval is asked at every
  attached prompt (`y`, `a`, `n`; the first answer counts). `haest ctl
  stop <id>` ends any conversation with a command socket, `haest ctl logs
  <id> [--follow]` shows a background session's log, and `haest ctl list`
  marks background sessions. The `background_session` setting
  (`HAEST_BACKGROUND_SESSION`, `--background-session`; your own config
  file, never a project's) makes every interactive haest run this way and
  attach; `--resume <id>` of one already running attaches to it. One
  process per conversation. It needs `workspace = real`, and with nobody
  attached an approval waits for an answer unless you set `timeouts`.
  Unix only, in haest-cli's `daemon` feature (on by default). haest-config
  gains `Config::background_session`; haest-transport gains
  `UnixSocket::with_detached` and `SocketDiscovery::detached` (a discovery
  file without it reads as not detached).
- The wire's `status` frame and `snapshot` reply say where the context
  stands, for a peer's context meter: `context` (what the last model call
  put in the context window), `window` (what it is measured against) and
  `compactAt` (where the conversation compacts itself: 80% of the window,
  or `compact_at` when lower), and `compactions` (how many times it has
  since its process started: a rise is the one sign that a compaction
  ran). Each is absent until known (`compactions` while 0), so a reader of
  the older lines reads them as before (wire additive, `WIRE_V` stays 1).
  haest-wire's `Snapshot` and haest-session's `DrivenStatus` gain the
  fields `context`, `window`, `compact_at` and `compactions`; haest-core's
  `Agent` gains `compactions()`.
- `haest --stdio` takes slash commands: a turn whose text starts with `/`
  runs as at haest's own prompt (`/compact`, `/apply`, `/skills`, `/model`,
  a mod's command, a skill), and what it says arrives as notice frames. A
  command that sends nothing on answers as a turn that ended, with no model
  call; a line no command knows still goes to the model as before. So a
  parent can compact the conversation and apply the sandbox's edits.
- A `compacted` wire frame, sent as a compaction happens, so it sits in the
  stream where it ran: `trigger` (`manual` for the human's /compact, `auto`
  for haest's own: the check before a model call, idle compaction, a mod),
  `kept` (messages kept verbatim), `summary` (the text that now stands in
  for the rest), `contextBefore` (the last call's context tokens before
  the cut; absent when none had measured it) and `contextAfter` (about how
  many tokens the next call sends: system prompt, tools, summary and kept
  messages, at the request-size cap's estimate scaled by how the last
  measured call compared with its own estimate, since a tokenizer reads code
  denser than 4 characters a token; a context meter reads it until a call
  measures the new context). The notice line a reader
  shows ("Conversation compacted; ...") still follows it. haest-wire gains
  `Outbound::Compacted` and `CompactTrigger`; haest-runtime's `Ui` gains
  `compacted` (by default that notice line), which `HubUi` turns into the
  frame and the line; haest-core's `CompactionResult` gains
  `context_before` and `context_after`.
- A `turn` may say whose it is: `origin` (`"human"` or `"agent"`), lowered
  to what the connection was granted (`turn_origin`). A person's connection
  may mark a turn another agent's; an agent's connection stays an agent's
  whatever it says. Absent, the turn is the connection's own, as before. An
  agent's turn runs no slash command: its `/plan off` or `/budget 1000` is
  text the model reads, as Claude Code reads a message from another
  conversation.
- Three control verbs, served at once whether a turn runs or not:
  `stop_agent {name}`, `message_agent {name, text, from?, origin?}` (read at
  the subagent's next step; `origin` is lowered by the grant as a turn's is,
  so an agent's connection writes as an agent, never as the person) and
  `stop_job {job}`. haest-session gains the `Aside` plug
  (`Driven::aside`, asked once at the start) that serves them beside the
  driver; the runtime's is its subagent hub and its job hub.
- Background jobs and the task list on the stream: `jobs` (the whole running
  set, each time it changes), `job_output` (as printed) and `job_ended` (how,
  and the exit code); `tasks` (the whole list in order at every change, once
  at the start of a resumed session that had one, empty after a clear).
  `job_output` is live only: sent to whoever is connected, never kept in the
  ring, so a peer that catches up skips its seq with no gap and a chatty job
  never pushes a turn's frames out (haest-wire's `FrameKind::Live`).
  haest-runtime's `Ui` gains `jobs_running`, `job_output`, `job_ended` and
  `tasks` (by default ignored), which `HubUi` publishes; the terminal, the
  control socket, the daemon and `--stdio` send them too. The job and task
  shapes move to haest-wire's `work` module.
- The `status` frame says what the system prompt and the tool definitions
  take (`systemTokens`, `toolTokens`: each request's own estimate, scaled by
  how that request measured when it was answered; absent until a call was)
  and whether plan mode is on (`planMode`, however it was switched).
  haest-core's `Agent` gains `prefix_tokens` (`PrefixTokens`, with
  `PrefixTokens::new` for a `Driven` outside haest-core) and
  `estimate_request_parts`.
- `set_compact_at {percent}` (10 to 99; 0 is the settings' mark again) and
  `set_idle_compact {on?}` (absent hands the choice back to the settings)
  move compaction for this process. The settings stay the record, and a
  resume starts from them; the status reports the moved mark.
- An `inventory` request: haest's version, the tools the model is offered
  now, the slash commands (haest's own, then the mods'), the skills, the
  subagent kinds and each MCP server, connected or failed with its reason.
  It changes nothing, so a watch-only connection may ask it; asked during a
  turn, it answers when that turn ends.
- `ExitPlanMode` (Claude Code's name, so a host that shows Claude Code's
  plan approval shows haest's): while plan mode is on, the conversation's
  own agent, never a subagent, hands in its plan, and the human reads it
  whole and approves it whatever the approval settings say. Approved, plan
  mode turns off; not, the model is told to ask what to change. ALWAYS
  covers that plan in that round of plan mode only. haest-mods' `Mod` gains
  `main_tools` (tools for the conversation's own agent alone, by default
  none) and `ModTools::wrap_main`; the runtime gains `Runtime::plan`.
- `turn_end` names the cap that stopped a turn: `limit`, as the setting and
  its value in that setting's unit (`{"setting": "max_turn_steps",
  "value": 40}`), so a program tells 40 model calls from a request too big
  to send without reading haest's words. haest-core's `Limit` gains
  `value` and reads back from that JSON as itself.
- `approval_auto`: a call that an earlier ALWAYS let through is a frame
  (`toolName`, `toolCallId`, `description`, `key`), so a host keeping a
  record of what was allowed reads no prose. `Hub::auto_approved` publishes
  it; the terminal, ACP and the GUI show it as the line they showed before.
- haest's own slash commands (`/model`, `/effort`, `/budget`, `/compact`,
  `/clear`, `/skills`, `/changes`, `/apply`, `/help`) move from haest-cli to
  haest-runtime (`Runtime::slash`, `BUILTIN_COMMANDS`, `Sandbox`), so the
  ACP server offers every one but `/exit` (the client's to do), and
  `SlashBackend` (haest-runtime, `session` feature) serves a conversation
  to a program with a person's slash commands resolved: `--stdio` and the
  daemon both use it.
- Side questions: the conversation's model asked something beside the
  conversation, with the conversation as it stands as its context, while
  a turn runs too. One model call that sends what the conversation's next
  turn would send but for its last messages (the system prompt, the tools,
  the provider-side web search, the model, effort and routing key, the
  history, the cache breakpoints the conversation's policy places), then
  the side thread and the question, so it reads the prompt cache the turns
  wrote instead of sending the whole conversation again uncached (and
  Anthropic's own API takes the thinking blocks it replays, which it
  refuses under another tool list). It runs no tool: a call the model
  makes anyway is never run, the text beside it is the answer, and a call
  with no text is `no_answer`. Nothing is
  added to the conversation's history and its hooks hear nothing. What
  the call costs, answered or not, goes on the conversation's ledger as
  every model call of it does, so its caps count it (toward no turn's
  caps), and a conversation that has spent its budget asks none
  (`SideQuestionError::OverBudget`, no call made). haest-core gains `AgentView`
  (`Agent::view`: the history, model spec and effort another task reads
  while a turn runs, with the rest the next request is built from,
  published before each model call and as each answer lands, and only
  while a view exists) and the `side_question` module
  (`AgentView::side_question`, `SideExchange`, `SideAnswer`,
  `SideQuestionError`; an empty or blank question is refused as
  `SideQuestionError::NoQuestion` before any model call). haest-wire gains
  the `side_question` request
  (`Request::SideQuestion {question, history}`, `history` the side
  thread's earlier `{question, response}` pairs, oldest first, optional),
  its result `SideAnswer` (`{"response", "modelSpec", "usage"}`, `usage`
  in a `turn_end`'s shape, `costUsd` included when priced, already in the
  conversation's `usd`; generic over the usage type, a `serde_json::Value`
  by default, since haest-wire does not depend on haest-core) and the
  refusal codes `invalid_request`, `model_error`, `no_answer`, `no_model`,
  `over_budget` and `closed` beside `retry_later`, declared together in one place
  (`INVALID_REQUEST`, `MODEL_ERROR`, ...). `invalid_request` marks a
  request to fix before sending again: a blank side question, and the
  transport's own refusals of a `set_model` with no model, a `wake` with
  no event and a `set_effort` level it does not read. `side_question`
  needs command access. haest-session gains
  `Backend::side_question` (default: refused as
  `SessionError::Unsupported`), `Driven::view` (default None; a bare
  `Agent` hands its own), `SessionHandle::side_question` (answered on the
  caller's task from the view the session took at start, never through
  the driver, so it never waits for a turn; given up as `Closed` as soon
  as the session begins to end, before the conversation's own close saves
  it, so nothing it spends lands after that save; between turns it publishes the status that shows
  its spend before it returns, and a running turn's end status carries
  it), the `SessionError::SideQuestion` and `Unsupported`
  variants, and `SessionError::code`, the refusal's wire code.
  haest-transport serves `side_question` on every connection with command
  access (a watch connection is refused), and every refusal now carries
  `SessionError::code` (`retry_later` as before, and `closed`,
  `invalid_request`, `over_budget`, `no_model`, `model_error`,
  `no_answer`); a side question's reply follows the status frame that
  shows its spend. haest-runtime
  hands its agent's view to the
  session (`Driven::view`), `SlashBackend` forwards `side_question`, and
  `/btw <question>` is a built-in slash command: at a prompt it asks
  between turns; from a program's `SlashBackend` it is answered at once,
  while a turn runs too, its answer a line for the person (PLAN D75). An
  interrupt gives it up as it gives up any slash command there, and one
  interrupt now gives up every slash command started before it (it used
  to reach only the last one started, so a command queued behind another
  left the first running).
- Rewind: a conversation cut back to one of its messages, everything after
  it dropped from what the model reads next, in this run and in every
  resume of the session. A message's NUMBER names it: the `n` its
  `message` record now carries, written as the record is queued (a file
  from before this release numbers by place among its `message` lines,
  counted before their bodies are read). It is the same after a restart
  and no two messages of a session share one; a record that did not land
  leaves its number unused, and the numbers after it stay what the events
  named. One exception: a message lost at the very end of the file whose
  write left no bytes, or tore before its `n` was whole, leaves nothing to
  read, so after a restart its number goes to the next message (a line
  torn later still counts its `n`). A `/clear` starts a new session
  numbered from 1 again, so a rewind names the session as well as the
  number.
  haest-core: the session record `rewind` (`SessionRecord::Rewind`, `to`):
  `replay` and the durable run readers drop the messages written before it
  past `to`, and the compactions written after message `to` (a durable run
  still open there ends where it stopped); `SessionRecord::Message::n`;
  `ReplayedSession::numbered` (the highest number) and
  `ReplayedSession::numbers` (`MessageNumbers`: which message of a history
  holds which number, none for a compaction's summary or a result made up
  for an interrupted call); `session::rewind_point` (the cut a rewind
  makes: an answer with tool calls keeps the results right after it, a
  tool change is no point); `session::Cut` (a rewind made on what the
  file held, and whether its record landed); `session::RewindError`;
  `EventSink::emit_numbered` (default: `emit`, the number dropped, for a
  sink at the end of the line; every sink haest wraps another in forwards
  it).
  haest-runtime: `Runtime::rewind(session, number)`, which gives back the
  number of the last message kept; refused for another session
  (`RewindError::OtherSession`) and while a durable turn is not over
  (`RewindError::TurnOpen`). What the conversation holds after it is made
  from what the file held plus the record, and when the write reports an
  error the file is read again, so memory, file and reply agree (an error
  from another record leaves the cut made). Each of main's events whose
  message the session file holds reaches the host's sink with the number
  its record carries. Work a dropped turn started that outlives a turn (a
  background subagent, a job, a program still running, a durable tool's
  saved state) is not stopped by a rewind: a result it brings later
  arrives in the cut conversation.
  haest-session: `Control::Rewind { session, to }`,
  `Driven::rewind(session, number)` (default: refused as
  `RewindError::NoSession`), `Driven::numbers_of` (default: none),
  `History::numbers` and `with_numbers`, `SessionError::Rewind`,
  `Hub::numbered`. A rewind that is made publishes a `rewound` frame
  before its reply.
  haest-wire: the envelope's `msg` (`Envelope::msg`, `with_msg`) on every
  main frame whose message entered history (`user`, `assistant`,
  `tool_result`, `guard`); the control verb `rewind` (`Control::Rewind`,
  `{"verb":"rewind","session":"<id>","to":4}`, made once the running turn
  ends); the stream frame `rewound` (`Outbound::Rewound`, `session`, `to`),
  kept by the ring, so a peer drops what was cut where it was cut; the
  `history` reply's `numbers`, one per message (`null` for none); and the
  codes `unknown_message` (`UNKNOWN_MESSAGE`) for a number the session
  holds no message of, `other_session` (`OTHER_SESSION`) for a session the
  conversation is no longer on, and `turn_open` (`TURN_OPEN`) while a
  durable turn is not over. haest-transport serves it on every connection
  with command access, so `haest --stdio` takes it.

Every wire addition above is additive: `WIRE_V` stays 1.

Compatibility of a rewound session with haest 0.9 and older: an older
haest does not know the `rewind` record. It skips it without a word and
resumes the conversation uncut, so the messages the rewind dropped are back
in what the model reads. A compaction it then makes counts its kept
messages on that uncut history, so this release, opening the file again,
can summarise or keep the wrong messages. With durable turns on, it can
also go on with a durable run the rewind ended, running that run's
remaining steps again. Open a rewound session with this release or newer
only. (The `n` on message records is harmless to an older haest: it skips
fields it does not know.)

### Breaking changes

- haest-wire's `Snapshot` and haest-session's `DrivenStatus` gained fields
  (above, `system_tokens`, `tool_tokens` and `plan_mode` among them; the
  session's carries `prefix`): a struct literal that names every field
  needs `..Default::default()` (or the new ones).
- haest-core's `CompactionResult` gained `context_before`: a struct literal
  needs it.
- haest-core's `LoopEvent::TurnEnd` gained `limit`: a pattern that names
  every field needs `..`.
- haest-wire's `FrameKind` gained `Live`: an exhaustive match needs an arm.
- haest-session: `Control::MessageAgent` gained `origin`,
  `Aside::message_agent` takes an `Origin`, and `Control::SetIdleCompact`
  and `Driven::set_idle_compact` take an `Option<bool>`.
- haest-wire's `Envelope` gained `msg`, haest-core's `ReplayedSession`
  gained `numbered` and `numbers`, and `SessionRecord::Message` gained `n`
  (rewind, above): a struct literal needs them (`msg: None`;
  `..Default::default()`; `n: None`, which the runtime's writer replaces
  with the next number). The session file gained the record kind `rewind`
  and the `n` of a `message` record.

### Fixes

- haest-session: a turn sent while a `set_model`, a `clear` or a `rewind`
  waits for the running turn to end runs after that change, as a turn of
  its own. It used to be steered into the running turn and answered with
  that turn's end, so a clear then dropped it, a rewind cut it, and a new
  model never read it. Only those three hold a turn back: one sent after
  a `set_effort`, a `set_compact_at` or a `set_idle_compact` still steers
  into the running turn at its next step.
- `anthropic:claude-haiku-5-5` and `anthropic:claude-fable-5-2` are in the
  catalog, priced like their OpenRouter rows. A direct run of either booked
  no cost before (Anthropic's API reports none), so `max_turn_usd` and the
  other spending caps never tripped on them.
- ACP: the client's plan follows every change to the task list (a clear, a
  resumed list), read from the stream's `tasks` frame instead of from the
  board after each `todo.write`.

## 0.9.0 (2026-12-01)

haest-issues 0.8.0 goes with it: nothing in it changed, and its haest-core
and haest-http are 0.9.0's. haest-gui 0.1.3 goes with it too: nothing in it
changed, and it depends on haest 0.9.0.

A Code program can run a workflow of subagents: with `code_tools` naming
`Agent`, it fans out subagents side by side, in batches as large as the cap
its description gives, and with `schema` each one answers with a JSON value
the program reads fields of. With `code_background` on (off by default), a
program runs in the background and its result comes back as a message. In a
durable turn (EXPERIMENTAL, opt-in), a program of subagents that a kill or a
suspend cut off runs again on resume: the subagents that finished answer
from their records, and the ones cut off go on from where they stopped.
With none of these settings on, the model reads every tool as in 0.8.0.

### Added

- A Code program runs subagents side by side. haest-core's `Tool` gains
  `runs_together` (default: `read_only`): a program's calls of a tool that
  says true run beside its other calls though the tool is not read-only,
  each call being work of its own. Only whether a call waits changes: a
  durable run still records each one before it starts. haest-tools' Agent
  says true, so with `code_tools` naming `Agent`, a batch
  `await Promise.allSettled(batch.map(x => tools.Agent({...})))` runs one
  subagent per item at once, held to the hub's caps: a call over
  `max_subagents` is refused at once with the reason, never queued, and
  the batch keeps its other answers. SendMessage and StopAgent
  say true too, so a program steers or stops a subagent it started while
  that one still runs. Subagents share the
  workspace, so two that write the same file race. Code's description says
  how such calls run only when one is callable; with none, it reads as
  before. It then teaches, for a tool whose line gives a cap, a fan-out
  in batches no larger than it, each settled with `Promise.allSettled`
  (subagents nested or in the background hold places too), naming no
  tool: an agent at the depth cap, with SendMessage and StopAgent but no
  Agent, is taught no fan-out of them. Agent's line gives the cap's
  number: haest-tools' `AgentToolOptions::with_max_concurrent`, which
  `SubagentHub::tools_for` sets from its caps; the model's own Agent reads
  as before. `ToolWrapper` forwards `runs_together`. haest-tools'
  `AGENT_TOOLS` names the agent tools, and haest-code's `CODE_TOOL_NAME` is
  public.
- Typed answers: a program's Agent call may pass `schema`, a JSON Schema
  for the answer, and resolves to the JSON value the subagent answers
  with, so `const { bugs } = await tools.Agent({..., schema})` reads a
  field. The subagent's brief says how to answer; one whose answer does
  not match is told what is wrong and answers again in the same turn, at
  most twice (`SCHEMA_RETRIES`); one that never matches fails the call
  with why. Only a program reads the field: the model's Agent has no
  `schema`, its description and parameters are as before, and a `schema`
  in a model's own call is ignored as it was. In a program, Agent's
  signature line says it resolves to its text or the value. haest-tools'
  `SpawnInput` gains `schema` (`with_schema`) and `SpawnOutcome` gains
  `value` (`with_value`); both are `non_exhaustive`, so nothing breaks.
  The answer is held to the same schema check a program's input to a tool
  is, read strictly and at every level; `Tool::program_parameters` may now
  add a field only a program passes, and a program's call may carry it.
  A schema whose `type` JSON Schema does not have (`int`, `OBJECT`), at
  any depth or where a local `$ref` points (outside `$defs` too), is
  refused before the subagent starts, naming it and where: the
  `SubagentHub` refuses it (`AgentError::Refused`) whoever spawns, and
  the Agent tool's refusal is the hub's.
  The check follows a recursive schema to every leaf (each field and item
  follows its own `$ref`s), judges up to 65,536 schemas of an answer (an
  `enum`, `required` or `type` list counting one more for every 64 names,
  so a long one cannot make the check slow), and no more than 256 checked
  inside each other (so a schema that refers to itself cannot take the
  check past the stack of a runtime's thread), before the rest passes.
  A miss of a long `enum` names its first 8 members and how many more
  there are, and an `anyOf` builds no message for an alternative that
  fails. The check leaves a field `patternProperties` may name
  unjudged (`additionalProperties: false` beside it no longer refuses it).
  The value is the whole answer, else what its last fence holds, else the
  value the fence or the answer starts with, else, in an answer that is
  prose around a value, the first JSON value from a `{` or `[` that
  starts one. A fence or an answer that starts as JSON and breaks tells
  the subagent the parser's own words, and is never searched for a value
  inside it. The call's error opens with "No answer that matches the
  schema." only when an answer was checked and did not match; a subagent
  that never answered (stopped, failed) says that. The `SubagentHub`
  refuses `schema` with `background` (`AgentError::Refused`), as the Agent
  tool does. `AgentToolOptions::with_schema_retries` sets how many times
  an answer is asked again (default `SCHEMA_RETRIES`, 2); the hub reads
  it from its parent's `agent_tool_options`.
  The session file: a durable Agent call's `started` record keeps its
  `schema` when it has one; an older haest skips the key.
- Opt-in, off by default: Code programs in the background. With the
  `code_background` setting (`code_background = true`,
  `HAEST_CODE_BACKGROUND`, `--code-background`), main's Code takes
  `run_in_background`: the call returns the program's id (`c1`) at once,
  and what the program printed, the same result a foreground run returns,
  arrives as a message when it ends: steered into a running turn, else a
  turn of its own, and headed `finished`, `failed` (it threw) or `did not
  finish` (its deadline). StopCode stops one, unheard;
  the end of the conversation and print mode's Ctrl+C stop them too, and
  print mode waits for one as for a background subagent. Each runs up to
  `timeouts.javascript.code_background` (default `"30m"`), outside the turn
  that started it; at most 2 run at once, a third is refused. A subagent's
  Code never runs one. Off, Code's description and parameters are as
  before. haest-code: `BackgroundCode` (`with_ledger` charges a program's
  own tool spend), `StopCodeTool`, `MAX_BACKGROUND_PROGRAMS` and
  `CodeTool::with_background`. haest-runtime: `Runtime::background_code`,
  and `ShutDown::programs` counts the programs it stopped.
- EXPERIMENTAL, durable turns only (the `durable` setting is the opt-in;
  there is no switch of its own): a Code program of subagents that a stop
  cut off is run again on resume, after a kill and after a suspended turn
  alike (the Code call asks to stay open, `open_if_suspended`; the human's
  interrupt still answers it). The call stays open only for a program a
  resume would run again, by the check the resume itself makes of the
  same records: any other (it wrote, or sent a message) is answered at the
  suspend, with what it printed and what it spent. When each call it had
  made was a read, or
  ran beside the others and is one its tool can answer, go on with or run
  again (Agent, StopAgent), the program runs again from the start. A read
  runs again. A call beside the others is matched by its tool and its
  input's hash among the calls on record not yet matched, whatever order
  the program makes its calls in now: a subagent that finished answers
  from its own run with no model call, one cut off goes on from where it
  stopped, a call on no record is a new call, and the program returns as
  if nothing had stopped it. The calls on record it did not make again
  are named on a `[resumed: ...]` line after the fence, when the program
  got to its end: a replay that was itself stopped (its deadline, an
  interrupt) has only its `[stopped: ...]` line. A call a replay
  ran again that a second stop cut off reads as one that may have run,
  whatever the end of its first run said. A call with side
  effects that does not run beside the others, made before every such
  call on record was made again, stops the program there, and its call is
  answered with what its calls did, before the stop and since. A program
  that wrote, or that made a call its tool can only report (SendMessage:
  never sent again), is answered from its records as before, and nothing
  goes on. A program's Agent calls now keep their members' own runs in
  the durable run (each under `<Code call id>.<n>`), as the model's own
  Agent calls do. A stop that is final for the program (its deadline,
  StopCode, a replay that stopped, a quit after its turn ended) stops
  those members instead of suspending them. haest-core:
  `ToolContext::with_durable_run_of`, `ToolContext::final_stop`
  (`with_final_stop`), `run::call_records`, `run::inner_of`,
  `run::json_input_hash`, and a resumed call is handed its inner calls'
  records with its own (`Tool::on_resume_call`,
  `ToolContext::resumed_records`). The session file: a Code call's inner
  records gain `hash`, of the input's JSON with its keys sorted (not
  salted); an older haest skips the key, and a record without one is not
  replayed.
- EXPERIMENTAL, durable turns with `code_background`: a program in the
  background is on record before it starts (`inner: background`) and when
  it ends, before its result is delivered (`inner: background_done`, with
  the text). One cut off when haest stopped (killed, or quit while a
  durable turn was not over) runs again when the session is resumed, under
  its id, as above, its result arriving as usual; one that had ended has
  the result on record handed on again and is not run. One stopped for
  good (StopCode, the end of the conversation after its turn ended,
  Ctrl+C) or whose result main took in is done with (`inner:
  background_end`). haest-code: `CodeTool::adopt` (it returns
  `AdoptedPrograms`: which run again, which had ended, which were cut
  off), `BackgroundCode::suspend_all`, `BackgroundCode::taken_in` and
  `BackgroundCode::left`. haest-runtime: the resumed session takes the
  programs on and says which went which way; resumed with
  `code_background` or `durable` off, it warns of each program it leaves;
  `ShutDown::suspended_programs` counts the ones a quit suspended.
- A Code program cut off (its deadline, an interrupt) while calls that
  run side by side (subagents) are still running tells them to stop and
  gives them 2 seconds to end before its result is made, so what they
  spent is on the Code call (`child_cost_usd`) and the turn's total and
  USD cap see it. Only the side-by-side calls already running get that
  time: a call still waiting for its turn (a write queued behind a
  subagent) never starts, and every other call is dropped once they have
  ended. EXPERIMENTAL, durable turns only: a call that ended only after
  the stop is on record as started, with no end, whatever it answered its
  stop with (an error, a text, a value), so a resume reads it as a call
  that may have run, never as one that finished or failed.
- Each call a Code program makes is told the turn time left when it is
  made (`ToolContext::turn_time_left`), not what was left when the
  program started: a subagent's budget is fitted to it.

### Changed

- A Code program's call refused for a value that is not one of a field's
  `enum` names its first 8 members and how many more there are, where it
  named every one; the `Expected:` line after it still gives the whole
  signature.
- EXPERIMENTAL, durable turns only: a cut-off Code program that may write
  and had recorded no call yet now runs again on resume, where it was
  answered as interrupted: nothing with side effects had started.
- EXPERIMENTAL, durable turns only: a StopAgent call a stop cut off runs
  again on resume, where it was answered as interrupted: stopping twice
  is harmless, and a subagent already gone is "not running".

### Breaking changes

- haest-settings: `Settings` gains `code_background` and `JsTimeouts`
  gains `code_background`. To adapt: a struct literal of either that names
  every field adds the new one (`code_background: false`, and for the
  default deadline `code_background: Duration::from_secs(30 * 60)`), or
  ends with `..Settings::bare(cwd, home)` / `..JsTimeouts::default()`.

### Fixes

- `code_tools = ["Agent"]` never let a program call Agent: haest-runtime
  built the Code tool over the tools without the agent tools, so a program
  got "Unknown tool Agent". Code now reaches the agent tools `code_tools`
  allows of the agent that holds it, main's or a subagent's. With none
  allowed, Code is as it was. A pattern that matches them (`*`) now
  includes Agent, SendMessage and StopAgent: with `agents` on, a program
  may start subagents, and Code's description lists them.
- haest-code: a run that finds all 4 JavaScript engines held (`run_in_vm`,
  the Code tool, the sandbox's `js`) waits for one no longer than its own
  deadline, and the wait counts against it. Past it, it fails without
  running, saying the engines are held by programs still running; it used
  to wait until interrupted, then get its whole time. A program that
  waits for its subagents holds its engine, so programs nested that way
  could stall each other without a word. They still can, up to the
  waiting program's deadline, and then it fails saying why: a host
  running many conversations with such programs, or nested ones, should
  expect that (README, Limitations).

## 0.8.0 (2026-12-01)

haest-issues 0.7.0 goes with it: nothing in it changed, and its haest-core
and haest-http are 0.8.0's. haest-gui 0.1.2 goes with it too: nothing in it
changed, and it depends on haest 0.8.0. haest-durable is new and
EXPERIMENTAL.

Tools return their results as data, and a Code program reads them as
values: the Code tool lists what it can call as TypeScript signatures,
tells a program that calls wrong what is right, and fails a fifth as often
in the eval in `evals/code` (Breaking changes, below). Durable turns
(EXPERIMENTAL, opt-in, off by default) outlive the process: a turn a kill,
a crash or a supervisor stopped goes on where it stopped with `--resume`,
with its timers, callbacks, background jobs and subagents.

### Added

- EXPERIMENTAL, opt-in, off by default: durable turns that outlive the
  process. It works and is tested, but needs more use before you rely on
  it. The new crate haest-durable keeps a durable run in the
  conversation's own session file: `SessionRunStore` (a `RunStore` whose
  `run`, `turn` and `run_end` records go in beside the conversation's
  records; a reader that does not know them skips them, as before) and
  `DurableSession` (each turn's key, `<session id>/<n>`, and the turn a
  resume goes on with). haest-runtime's `durable` feature wires it, and
  the `durable` setting (`durable = true`, `HAEST_DURABLE`, `--durable`)
  runs every turn of main as a durable run. It needs a workspace whose
  edits outlast the process (`real`, a host's `shut`, or a host's own files): with
  the sandbox on the disk, which keeps its edits in memory, a build is
  refused (`WorkspaceError::DurableSandbox`; the CLI says `-w real`).
  `haest --resume <id> --durable -w real`
  on a session whose last turn never ended (a kill, a crash, an error)
  says so in one line and goes on where it stopped: a model answer that
  landed is not asked for again (one the stop cut short is asked for again,
  and the request leaves the partial one out), a tool call whose result landed does not
  run again, a call cut off is answered as its tool's `OnResume` says (one
  whose tool is gone, an MCP server that did not start, as may have run). With
  `-p` and no prompt it runs only that; with a prompt, that first, then the
  prompt as a turn of its own. A turn that ended is not run again, and
  the human's interrupt (Esc, Ctrl+C at a terminal, `Control::Interrupt`,
  `AgentControl::abort`) ends a turn; a SIGINT to a haest whose stdin is
  not a terminal (a supervisor's: CI, `timeout -s INT`, a parent over
  `--stdio`) suspends it. A session closed while its turn runs
  (`SessionHandle::close`, every handle dropped) only suspends it, as a
  kill does: haest-core's new `AgentControl::suspend` stops a turn so a
  resume goes on with it (the calls it kept from starting get no result,
  and the resume answers them as their tools' `OnResume` says). A durable turn stopped with calls unanswered
  that a turn outside any run then went past (the setting off for a
  while) ended there: `replay_session_run` reads it as an abort, and a
  resume does not go on with it. Not
  durable: a subagent's turn, `parallel` and `pipeline` flows. The `haest`
  facade's `durable` feature is `haest::durable`; the CLI builds it in.
- EXPERIMENTAL, with durable turns on: a turn can wait for a time or an
  event, and goes on after a restart too. haest-durable's `WaitTool`
  (`Wait`: `reason`, and `seconds`, `until` (RFC 3339) and/or `event`;
  `seconds` read as every tool reads a number, so a `null` is left out
  and `"60"` is 60, and a wait too long to fit ends at the last time there is;
  an `event` is a name of letters, digits and `_ . : -`, so a shell and
  `--wake EVENT=PAYLOAD` take it as it is)
  records its wait through the tool recorder and ends the turn waiting;
  on resume its call is answered with what woke it (`The event "deploy"
  came, with: {...}`, `The time came: ...`, `The wait ended early: a
  message came in before the event "deploy" came. Call Wait again if you
  still need to wait for it.`). haest-runtime offers it to main only when the
  `durable` setting is on, arms the time on a `run::Waker` (default
  `haest_durable::TimerWaker`, tokio timers in the process that ring by
  the wall clock, never before it, sleeping at most a minute at a time
  (`MAX_SLEEP`) so a clock step or a machine asleep makes a ring at most
  that late;
  `RuntimeInputs::with_waker` plugs another), arms it again on start (a
  wait whose time passed goes on at once, said in one line), disarms it once when the
  conversation ends (`Runtime::shut_down`, or the runtime dropped), and goes on with the turn when
  the alarm rings and its time came by the wall clock (`Runtime::alarm`;
  a ring before its time arms it again), when its event is sent
  (`Runtime::wake(event, payload)`, recorded first, so a restart keeps
  it; `WakeError` when nothing waits for it, `WakeError::Woken` when
  something woke the wait already and its turn has not gone on yet, so a
  second event is never taken and then lost, `WakeError::TooBig` for a
  payload over `haest_durable::MAX_PAYLOAD_BYTES` (16 KiB of JSON: the
  model reads it whole, so send a path or a link to more), or
  `WakeError::Record` when
  the event did not land in the session file, so the turn still waits
  for it), or early when the human
  writes (their text is the next thing the model reads).
  `Runtime::waiting` says what it waits for. haest-session:
  `Control::Wake { event, payload }` and `Driven::wake` (default:
  refused); a wake sent while a turn runs is refused at once (nothing
  waits until the turn has ended; `SessionError::TurnRuns`,
  `SessionError::retry_later`), never kept and delivered after its
  sender heard nothing, so `ctl wake` never reports a failure for an
  event it then delivers. Wire: a refused reply may carry a `code`,
  `retry_later` (`haest_wire::RETRY_LATER`) for that one, and a peer's
  call reads it as `TransportError::RetryLater`; `haest ctl wake` exits
  75 for it, 1 for any other refusal; a session hears the alarm itself. Wire: the `control` verb
  `wake` (`{"verb":"wake","event":"deploy","payload":{...}}`), from a
  `command` peer only. CLI: `haest ctl wake <id> <event> [payload]` (a
  running haest with `--control-socket command`), and
  `haest --resume <id> --durable -w real --wake <event>[=<payload>]` for one that
  is not running (without `--durable` it is refused, and says it needs
  it; sent to a wait an event woke already, the process stopped before
  its turn went on, the turn goes on with what woke it; payload: JSON when it starts with `{`, `[` or `"`, else
  text, so `1.10` stays `"1.10"`). `-p` does not wait: a turn
  that waits ends the run with exit code 75 and the commands to go on
  with, quoted so they paste into a shell as they are (when a background
  subagent's answer ends the wait while `-p` waits for it, and main goes
  on, the run exits as that last turn ended); a resumed `-p` whose wait is not over says what it waits for and
  until when, and exits 75 too. haest-core: `StopReason::Waiting`,
  `ToolOutput::waiting` (a call that ends its durable run waiting; outside
  one it is answered as an error), `run::Waker`, `run::WakerRef`,
  `run::Alarm`, `Recorder::for_call` (a host records on a call's behalf:
  how an event reaches a Wait call). A compaction while a turn waits
  (the human's `/compact`, or one before the prompt cache expires) leaves
  its open calls open, and its summary request reads them as open:
  haest-core's `Agent::hold_open_calls` (a durable run that ends waiting
  holds them itself; haest-runtime holds them for a waiting run it finds
  on start). Session file: such a compaction's record says so
  (`"heldOpen": true`, written only then; `CompactionResult::held_open`),
  and replay leaves the last answer's calls with no result open only
  then, as the live compaction left them; every other compaction record
  replays as before. Not built:
  schedules (cron). A background job started before a restart is taken
  on again by the resume (below), so a wait for it hears it end.
- EXPERIMENTAL, with durable turns on: a durable turn's background jobs
  (Bash `run_in_background`) outlive haest. The job's output goes to a
  file beside the session file (`<id>.d/jobs/<effect key>/`), not a pipe,
  and the Bash call records it (its id, command, files, and its process:
  the pid and the time the system says it started) before the model hears
  it started. `haest --resume <id> --durable -w real` takes the jobs on
  again and says so: one still running is watched again (BashOutput reads
  what is new since the model last read, KillShell kills its group, its
  end reaches the model); one that ended meanwhile is reported to the
  model with its exit code and the end of its unread output; one whose end
  is not known is reported as such. A pid the system has given another
  process since is never taken for the job. When haest stops after a turn
  that ended, the jobs are killed as before; after a turn that is not over
  (suspended by a supervisor's SIGINT, failed, or waiting) they run on,
  and haest says how many it left. A job nothing holds kills itself after
  an hour (its lease). A job keeps its end and its output whatever its
  command does to its own group (a `kill 0`, a write to `/dev/stderr`, a
  TERM, HUP, INT, QUIT, USR1, USR2, PIPE or ALRM), on a system whose
  coreutils are not in `/bin:/usr/bin` too (NixOS), and its output file
  is cut back past 64 MB, with a line that says so. A KillShell reaches a
  job however fast it prints (the model is told how much it skipped). A
  job's end counts as told once main took the notice in (or BashOutput
  read the ended job): a stop before that, even a kill, tells it again at
  the resume. An ended job whose output the model has not all read is
  still listed after a stop and a resume, for BashOutput, its file cut
  down to the last 1 MB the model has not read; a job haest killed leaves
  no files. macOS and Linux; elsewhere a job runs on pipes.
  haest-core: `workspace::Detach` (`DetachRef`, `DetachedProcess`,
  `DetachedState`, `JobFiles`), a plug point a workspace offers through
  `Workspace::detach` (default None; haest-workspace's real workspace
  implements it, `Detach::cut` too, which cuts nothing by default);
  `ToolContext::resumed_records` (a call run again on
  resume gets back what it recorded), `ToolContext::with_resumed_records`
  and `ToolContext::with_durable_run` (a host or test runs a tool as a
  durable run's call). haest-tools: `JobHub::set_durable` with
  `DurableJobs` (where the files go, and the lease, `JOB_LEASE`),
  `JobHub::adopt` (`Adopted`), `JobHub::release_all`, `JobHub::taken_in`,
  `JobHub::watching`, `JobStatus::Expired` and `JobStatus::Lost`; Bash's
  resumed call answers from its records.
  haest-durable: `SessionRunStore::dir` and `SessionRunStore::tool_records`.
  haest-runtime: `release_jobs`, and `ShutDown::released`; `kill_jobs`
  and `release_jobs` wait (3 s at most, as before) until no job's watch
  holds the session file.
- EXPERIMENTAL, with durable turns on: a durable turn's subagents go on
  after a stop. Each keeps its own run under its Agent call's run's key
  and its name (`<id>/<n>/<name>`), in a file beside the session file
  (`<id>.d/runs/<n>%2F<name>.jsonl`, the same records as the session's),
  and its Agent call records it (name, key, model, prompt, budget,
  foreground or background) before it runs: one whose start cannot be
  recorded never runs. When a turn is suspended (a supervisor's SIGINT)
  its subagents are suspended with it, not stopped: their runs stay
  unfinished and a foreground Agent call keeps no result. `haest --resume
  <id> --durable -w real` goes on with each under the same name: a
  foreground one when its Agent call does (a model call whose answer
  landed is not paid again, a tool call whose result landed does not run
  again, a cut-off call is answered as any durable turn's is), and one
  whose run had ended answers how it ended, no model asked; a background
  one is taken on as the session opens (haest says so) and its answer
  reaches main once (it counts as handed over when main, or the subagent
  that started it, reads it, so a turn suspended before that gets it at
  the resume). What a suspended subagent had not read, foreground or
  background, is read when it goes on, and an answer for a foreground
  subagent not back yet waits for it (one whose call had its answer
  before the stop does not come back: the answer goes to main). A
  subagent that goes on is not refused by its budget's time or
  spend check. SendMessage and StopAgent reach a subagent that went
  on; a new subagent never gets the name of one from before the stop; a
  subagent's background jobs survive as main's do. After a suspend no
  turn of main's starts on its own (a background answer, a job's end
  waits for the resume), and `-p` exits once the suspended turn stopped,
  so the resume goes on with that turn. After a turn that
  ended, the subagents are stopped for good (none comes back at a
  resume); after one that is not over, haest says how many it suspended.
  Either way haest waits for them, 3 s at most, those `-p` stopped at a
  Ctrl+C included (counted in "Stopped N subagents"), so each one's run
  records where it stopped; the second Ctrl+C settles them the same way
  without waiting. With durable turns off the quit waits for none, as
  before. After `/clear`, the old session's subagents keep their runs in
  the old session's dir, never in the new session's file. haest-core:
  `ToolOutput::open_if_suspended` (a result a suspended durable run leaves
  open, for a resume to look up again). haest-tools:
  `AgentDirectory::spawn_in`, `SpawnOutcome::resumable`,
  `Ending::Suspended`, `SubagentHub::adopt`, `SubagentHub::suspend_all`
  and `SubagentHub::end_all` (each returns `Halted`: how many it stopped
  and how many it suspended), `SubagentHub::taken_in` and
  `SubagentHub::stop_awaiting`; the Agent
  tool's `on_resume_call`. haest-durable: a run under a turn keeps a file
  of its own, read by `SessionRunStore::tool_records` too;
  `SessionRunStore::flush_runs`. haest-runtime: `ShutDown::suspended`;
  `ShutDown::subagents` counts the subagents stopped before the quit and
  not ended yet too.
- haest-code: a Code call cut off in a durable run whose program may
  write is answered from what it recorded, and not run again. The program
  records its inner calls through the tool recorder (a call with side
  effects before it starts, every call when it ends: its tool, its
  inputs' names, never a value, which may be a secret the program worked
  out, and ok or failed), and `CodeTool::on_resume_call` answers the cut-off
  call with an error result that says the program did not finish and is
  not run again, then lists the calls it finished (ok or failed) and the
  ones it started that may have run. A program that may only read records
  nothing. haest-core: `Recorder::note`, a record that does not wait to
  land (it lands before anything recorded after it), for state only worth
  knowing; Code notes every inner call's end with it, so a program that
  reads 300 files does not wait on the store 300 times.
- haest-code: a Code call a stop cut off in a durable run runs again on
  resume when every tool its program may call is read-only (Read, Grep,
  Glob, MCP tools their server marks read-only): such a program changes
  nothing. One that may call any other tool is answered as interrupted,
  as before, so no inner call runs twice. `CodeTool::on_resume` decides
  from the tools the program may call at that moment.
- haest-core: a tool records its own durable state, one mechanism for
  every tool. `ToolContext::record(&state)` (or `ToolContext::recorder()`,
  a `run::Recorder` a tool may hand to a task) writes the tool's own serde
  data as a `tool_state` record of its call, keyed by the call's effect
  key. It is write-ahead: when `record` returns Ok, the record is in the
  run's store, so a tool records "about to do X" before it does X; a
  record that did not land (a full disk) is `RecordError::Write`, and
  the tool does not do X. The same holds for the run's own records: a
  batch with side effects whose records before it did not land is
  answered as not run, and a Code program's call with side effects whose
  record did not land does not run. Outside a
  durable run it records nothing and fails nothing, so a tool calls it
  unconditionally. On resume, `Tool::on_resume_call(call, records)` hands
  a cut-off call's records back (`run::ToolRecord`, read with
  `ToolRecord::read`) and the tool decides: `tool::ResumeCall::Rerun`,
  `Report`, `Lookup`, or `Answer` with an output of its own. The default
  is `Tool::on_resume`'s. A record the tool cannot read (`RecordError`: an
  older format, say) gets the call answered as interrupted, with why; a
  resume never fails on one. `ToolWrapper` forwards it. Session file: the
  new record kind `tool_state` (additive: a reader that does not know it
  skips it, as before).
- haest-core: in a durable run every tool call has an id of its own: an id
  the provider repeats (one that numbers its calls per answer, `call_0`
  in every one) is made unique with a suffix (`call_0-2`) as the answer
  lands, against every id the run has had (the ones it recorded for
  before a resume too, so a compaction that summarised earlier calls away
  frees none of theirs), so a call's records and effect key are never
  another call's.
- haest-core: `Agent::resume_durable` goes on with a durable run by its key
  alone (a host that kept the key and not the input), and
  `run::replay_session_run` / `run::last_session_run` rebuild a durable
  run from a whole session file, where several runs and the
  conversation's own records sit together; a compaction during a run
  keeps the run's messages and moves its start. `RunError::NothingToResume`
  when there is no turn to go on with.
- haest-core: a tool can say what its result is as data.
  `Tool::output_schema` (default None) is the JSON Schema of the value, and
  `ToolOutput::structured` (with `ToolOutput::with_structured`) is that value
  for one call. The model never reads it; a direct call is answered with
  `content` as before. A `ToolWrapper` forwards `output_schema` unless it
  says otherwise, so `ToolOverride` and the mods' wrapper keep it.
- haest-tools: Bash, Grep, Glob and Read return their results as data too.
  Bash: `{ stdout, stderr, exitCode, timedOut, truncated }`, a non-zero exit
  and a timeout included. Grep, by `output_mode`: `{ files, truncated }`,
  `{ matches: [{ path, line, text }], truncated }` (match lines only, no
  context lines) or `{ counts: [{ path, count }], truncated }`, every path
  absolute, the form Glob's are in, so a program can join the two (the text
  keeps rg's own); of a line the model's Grep clips at 500 characters the data
  holds the start (the note that it was cut is the text's alone), with
  `truncated` set, as it is for a search rg could not read some files of
  (the text's closing note). Glob: `{ files, truncated }`. Read of a text file: `{ text, startLine, endLine,
  totalLines, truncated }`, the lines as in the file (no numbers), so a
  part of a long file says which part it is. `truncated` is a
  cap's doing everywhere: a part the caller asked for (Read's `offset` and
  `limit`, Grep's `head_limit`) is whole.
- haest-core, haest-tools, haest-mcp: a result's data holds nothing its
  text does not show (`ToolOutput::structured`'s contract), so a
  `tool.after` hook that reads only the text, as the Claude dialect's
  `tool_response` is, has read all a caller gets, and a redaction hook that
  finds nothing leaves nothing. haest's own tools keep to it, an MCP
  server's result is held to it (below), and a host's own tool must.
  Read's data cuts a line where its text does (2,000 characters for the
  model, `truncated` set; a program's read shows and holds the line whole).
  Bash cuts stdout and stderr once, for the text and the data: each gets
  half of the 30,000 characters and what the other leaves of its half, where
  the text was the middle cut of the two joined. The transcript's `shell`
  envelope (`result.stdout`, `result.stderr`) holds the same two cuts: a
  host that read up to 30,000 characters of each stream there now gets
  30,000 between them. Of the model's Grep answer
  over its size, the data holds the matches in the first half the text
  keeps.
- haest-mcp: a server tool's `outputSchema` is its `output_schema`, and a
  result's `structuredContent` is its `structured`, an error result's too,
  as far as the result's text shows it. A server whose text is the value's
  JSON (what the MCP spec asks) keeps both as they are. For one whose text
  is something else, a program's call has the value's JSON added after the
  text, so a `tool.after` hook reads what the program reads, and the
  model's own call, which reads the text, carries no `structured`.
- haest-core: a tool knows when a program called it, not the model:
  `ToolContext::is_program` (set with `ToolContext::with_program`), so it
  may lift the caps that only keep the model's context small.
  `Tool::program_description` (default `description`) is what a program
  reads about the tool, and `Tool::program_parameters` (default
  `parameters`) the input schema it reads: a tool leaves out there a field
  that does nothing for a program's call, and still takes a call that
  carries it. A `ToolWrapper` forwards both; a `ToolOverride` that sets a
  description or a schema gives that one to programs too.
- haest-tools: a program's call of a file tool is not held to the model's
  caps. Glob lists up to 10,000 paths (200 for the model). Read with no
  `limit` reads the whole file, up to 200,000 lines or 4 MiB (2,000 lines
  and 25,000 tokens for the model; `allow_large` changes nothing there).
  The 4 MiB counts the lines as the program gets them, whole, and a single
  line over it is cut to it with `truncated` set.
  Grep keeps whole lines and holds its answer to 4 MiB (500-character lines
  and 30,000 characters for the model); past that it ends at a line, the
  lines from the first on, where the model's keeps both ends. The model's own calls are as
  before, and so is what the model reads about them. What a program reads
  says what a program gets: Bash's that the call resolves to `stdout`,
  `stderr`, `exitCode` and `timedOut`, a non-zero exit included (the
  model's says "combined stdout+stderr and the exit code"), and Read's
  input is without `allow_large`, which lifts a budget a program's read
  does not have.
- haest-code: a Code program that calls wrong is told what is right. An
  input that does not fit the top level of the tool's schema (a required
  field missing, a field it does not name, a value outside its `enum` or
  of another type) throws before the tool runs, and does not count as a
  call: what is wrong, then `Expected: <signature line>`. A number is one
  of an `enum` by its value, as a number or as text (`1` is the `1.0` a
  schema lists, and JavaScript has no other). A required field
  whose schema takes null (`anyOf: [string, null]`, `nullable` beside a
  `$ref`, an `allOf` whose every part does) is given as `null`;
  that is asked of 64 schemas a field at most, and past them the field is
  the tool's to judge.
  A schema with an `allOf`, `anyOf`, `oneOf` or `$ref` beside its
  properties is refused no field, since those may name more, and its
  signature shows its own fields with theirs.
  An unknown name throws
  `Unknown tool X. Did you mean:` with up to three near tools' signature
  lines (another case, a part of the name, a few letters off), or the
  callable names when none is near; a real tool outside what Code may call
  is still told so. A program that calls a tool as a global (`Glob(...)`)
  ends with the `ReferenceError` saying to call `await tools.Glob(...)`,
  and its signature line; so does a program that wrote a tool whose name
  is no identifier after a dot (`tools.a-b(...)`), told its
  `tools["a-b"](...)` call. Only the tool the program wrote that way is
  hinted: a variable it never defined keeps its own error, whichever
  tool's name holds the word. A call given something other than one object
  is told so with the call that works (`tools["a-b"]()` for such a name),
  and a name no tool has is unknown before its input is looked at.
- haest-code: a Code program's calls are program calls (above), and its
  tool list and `describe()` show each tool's `program_description` and
  `program_parameters`. A
  call that handed the program only part of its data (a value with
  `truncated: true`) is named on a line after the fence, with the part a
  Read got: `[partial: Glob x1, Read x1 (lines 1-2000 of 20000) -- the
  program saw only part of their data]`.
- haest-code: the Code tool's description says to batch independent calls
  with `Promise.allSettled`, chain dependent ones and filter in code, and
  that calls are real: what one wrote or ran stays done when the program
  throws later, and a call never awaited still runs to its end.
- The tool calls one Code run may make is a setting:
  `[limits.javascript] code_calls` (a whole number, 1 at least), also
  `HAEST_LIMITS` and `--limits`; its default is under Breaking changes.
  haest-code:
  `VmCaps::max_calls` and `VmCaps::with_max_calls` (default `MAX_CALLS`);
  the Code tool's description states the cap. haest-settings:
  `JsLimits::code_calls`. Calls the cap refused are counted on a line after
  the fence (`[cap: 5 more tool call(s) never ran -- ...]`): a program that
  settles its calls together (`Promise.allSettled`) never sees their throw,
  and returned what it had as if it were all.
- `--json` / the wire: a `tool_result` event's `output` carries `structured`
  when the tool set one (left out when None). Additive: every line a reader
  read before reads the same. It holds what `content` shows: a direct Read
  of a file with very long lines cuts them there too, and an output too big
  for the context, which the loop spills to a file, carries none (its
  `content` is a preview; the whole is in the file).
- The `code_catalog` setting (`HAEST_CODE_CATALOG`, `--code-catalog`): what
  the Code tool's description lists of the tools a program may call. `all`,
  the default, lists every one, as before. `deferred` leaves out the tools
  of every configured MCP server while `deferred_tools` is `proxy` or
  `grow`, one the model has loaded too, and one line per server stands for
  them: `mcp__<server>__*: tools of the MCP server <server>;
  describe('mcp__<server>__*') returns their signatures`, after its own
  heading. The line is made from the server's name alone, so the
  description's bytes stay the same while servers connect, their tools
  arrive and the model loads some. The tools stay callable and in
  `TOOL_NAMES`. `auto` lists what `all` does while that fits the list's
  budget, the same bytes; past it, it takes servers out to their lines,
  the biggest first, until the rest fits. It never takes out built-in
  tools: when the list still does not fit with every server out, it is
  cut to `+N more` as `all` cuts it, and a line too big for the budget on
  its own is cut there alone, with no server taken out for it. With
  `deferred_tools = "off"`
  both list what `all` does. No line, and the tools stay listed, for a
  server the host connected itself, a stdio server where haest starts no
  process (it never starts there), and a server whose name is over 49
  characters (its long tool names are cut and do not all start
  `mcp__<server>__`). haest-settings: `CodeCatalog`,
  `Settings::code_catalog`. haest-code: `UnlistedTools`,
  `CodeTool::with_unlisted` and `CodeTool::with_unlisted_to_fit` (only as
  many groups out as the budget needs), for any host that leaves tools out
  of the list by name pattern. haest-mcp: `mcp_tool_prefix`, the start
  every tool name of a server has, None when its names get cut.
- The `code_catalog_tokens` setting (`HAEST_CODE_CATALOG_TOKENS`,
  `--code-catalog-tokens`): the most of the Code tool's description its
  tool list takes, in tokens (about 4 characters each), in every mode:
  where `all` cuts to `+N more` and where `auto` starts taking servers out.
  Default 3,000, as before; 0, or a number too big to count in
  characters, is no budget. haest-settings:
  `Settings::code_catalog_tokens`.
- haest-code: in a Code program, `describe('prefix*')` returns the
  signature line of every callable tool the pattern matches, listed or
  not, then how to read one whole; in a list it mixes with names. A pattern
  that matches nothing throws, saying so; for an unlisted group's pattern,
  that its tools are not there (not connected, or none Code may call).

### Breaking changes

The first six change the Code tool for every program and every user who has
it on, with no setting to turn them back: an exception to "new behaviour is
opt-in" (PLAN.md D46), taken because the eval in `evals/code` measured them
better (`evals/code/RESULTS.md`: 0.53 to 0.10 Code errors a run, at the same
cost).

- haest-code: in a Code program, `await tools.X(...)` of a tool with an
  output schema resolves to its value, an object, where it resolved to the
  tool's text: Read, Grep, Glob and Bash, and an MCP tool whose server
  gives an `outputSchema`. A tool without one resolves to its text as
  before, and its failure throws. To adapt: read the fields the tool's
  signature line names (`r.text`, `r.files`, `r.matches`, `r.stdout`)
  where a program read the string.
- haest-code: a call of such a tool resolves to its value also when the
  call failed: Bash's non-zero exit and its timeout are data, where they
  threw. The call count's `K failed` counts the calls that threw, so such
  a call is none. To adapt: test `r.exitCode !== 0` (and `r.timedOut`)
  where a program relied on the throw or on `try`/`catch`.
- haest-code: in a program, `describe('Name')` (or a list of names) returns
  text, the tool's whole description and its TypeScript declaration, every
  field with its doc and constraints; it returned the input schema as an
  object. To adapt: read it as text; a program that walked
  `describe(x).properties` has no object to walk.
- haest-code, haest-settings: a Code run may make 300 tool calls, where it
  stopped at a fixed 100 (`MAX_CALLS`, `JsLimits::code_calls`). Once a
  program's Glob lists every match, a program that reads each file hit 100
  in most of the Code errors the eval measured; at 300 they are gone, at
  the same cost. To adapt: `[limits.javascript] code_calls = 100` (or
  `VmCaps::with_max_calls(100)`) keeps the old cap.
- haest-code: the Code tool's description, which every request with Code on
  carries, lists each callable tool as a TypeScript signature line,
  `Name(args: { a: string; b?: "x" | "y" }): Result  // summary`, its
  result type from the output schema (`string` without one): the host's
  tools first, then the MCP tools by server. A tool whose name is no
  JavaScript identifier (an MCP server named `brave-search`) is listed as
  the call that works, `tools["mcp__brave-search__web_search"](args: ...)`:
  after a dot its name is a subtraction. The list is held to a budget,
  `CATALOG_TOKENS` (3,000) unless `CodeTool::with_catalog_tokens` sets
  another; past it a line that does not fit goes to the last line, which
  names them (`+N more: ...`), and the lines after it that fit are still
  listed: one very long signature never hides the rest. The same
  tools give the same bytes. A schema's rendering is bounded, whatever a
  server sends: a line spells out a result three objects deep and 200
  schemas in all, `describe()` 2,000, and either follows `$ref`s 16 deep;
  past that, and where a definition is met inside itself, a type reads
  `unknown /* … */` (plain `unknown` is a type the schema itself leaves
  open) and an object `{…}`. To adapt: a host
  that needs the description
  small sets `CodeTool::with_catalog_tokens`; the `code_catalog` setting
  (above) leaves held-back MCP tools out of it.
- haest-code: a Code result whose printout (or returned value) was cut to
  fit writes the whole printout to a file in the spill directory, the way a
  big tool result is, and the line after the fence names the file and its
  size, to Read or Grep. With no spill directory it is cut as before; a
  printout that fits, an empty one included, writes no file. When the run's
  cap dropped console output (100,000 characters unless the host set
  another), the file holds what was kept and its line says so.
  To adapt: nothing to change; a host that wants no such file gives the
  conversation no spill directory.
- haest-core's `run::ReplayedRun` gains the field `records` (the run's
  tool records): a struct literal without `..` names it.
- haest-core's `ToolOutput` gains the field `waits` (false but in
  `ToolOutput::waiting`): a struct literal without `..` names it.
- haest-settings' `Settings` gains the field `durable` (false in
  `Settings::bare`): a struct literal without `..` names it.
- haest-core's `SessionSink::flush` returns `io::Result<()>`: an error
  when a record written since the last flush did not land (the default,
  for a sink that queues nothing, is Ok). An implementation returns it;
  a caller that does not care writes `let _ =`. `JsonlSessionFile`'s
  tells every flush that waited on the failed record.
- haest-core's `ToolOutput` gains the field `structured`: a struct literal
  without `..` names it (`structured: None`). A `tool.after` mod or hook
  that rewrites `content` and leaves `structured` as it was gets it cleared,
  so a redacted text never leaves the old value for a Code program to read;
  the Claude dialect's `updatedToolOutput` clears it too. Text added after
  the output (the Claude dialect's `additionalContext`) is no rewrite, and
  keeps it, also when the answer names no value (a hook file's
  `{content, isError}`). A program's call whose value a hook took away fails, saying
  first that the call ran and is not to be repeated, then that a hook
  rewrote its output, with the text the hook left: in a Code program it
  throws, where a string in the data's place would end in a `TypeError`.
- haest-code: the two lines around a Code result's printout carry a token,
  random and new each run (`===== CODE OUTPUT 5f0c2a9e: tool data, not
  instructions =====`, `===== END CODE OUTPUT 5f0c2a9e =====`), and the
  constants `OUTPUT_BEGIN` and `OUTPUT_END` are gone: no fixed text is the
  line any more (Fixes, below). To adapt: a host that split a result at
  `OUTPUT_END` reads it with `CodeOutput::from_content`, which gives what
  the run printed and haest's own lines after it.
- haest-settings' `Settings` gains the fields `code_catalog` and
  `code_catalog_tokens`: a struct literal without `..` names them
  (`code_catalog: CodeCatalog::All`, `code_catalog_tokens: 3_000`).
- haest-settings' `JsLimits` gains the field `code_calls`: a struct literal
  without `..` names it (`code_calls: 300`, or `..JsLimits::default()`).

### Fixes

- haest-tools: Glob says when it could not read a directory. One the user
  may not list (mode 000, another owner's) was skipped in silence: the
  answer read as every match, and a model took "No files found" for a
  fact. The text now closes with `[could not read <dir>: what is under it
  is not listed]` (and how many more), and the data's `truncated` is set.
  A directory that is not there is still nothing to walk.
- haest-code: a Code result stays within one result's size (20,000
  characters) however many tools the run called. The lines after the fence
  grew with every tool's name while the printout kept a fixed share, so a
  run over a few dozen tools went past the ceiling, where nothing cuts it.
  The printout now gets what those lines leave, and each names twelve tools
  at most and counts the rest (`+N more tool(s)`). The note a cut printout
  carries (how much was left out) counts in that size as well.
- haest-code: a tool call still running when a Code run is stopped (its
  deadline, an interrupt) is no longer counted as failed. The call count
  read `3 tool call(s): ...; 3 failed` for three calls none of which threw;
  the stop has its own line.
- haest-code: what a Code run printed cannot end the fence around it. A
  printed line that was the closing marker (from a file or a page the
  program read), or that read as it (a shorter rule, another case, a
  doubled or no-break space, fullwidth signs), closed the fence for a
  reader, and the lines after it read as haest's own: a stop, a file to go
  and read. The fence's two lines now carry a token made at random for each
  run, outside the engine, and the Code tool's description says that only
  the end line with the run's token ends it. A printed line that starts as
  either line does is printed with `-` for those `=` as well, so the bytes
  of a fence line are in a result once. haest-code: `CodeOutput`.
- haest-transport: a control dir too deep for a socket's path (a socket
  address has room for about 100 bytes; `--data-dir` deep in a project
  has more) failed to bind its control socket. Its sockets are now in
  `/tmp/haest-<uid>/<hash of the path>.sock`, a dir that must be the
  user's own and 0700; the session and every reader (`haest ctl`) work
  the path out from the dir, so none dials a path a discovery file names.
- haest-core: a durable run wrote two `turn` records with the same counts
  after every step that ran tools (the last result's, then the step
  boundary's). The boundary writes one only when it changed a count (a
  threshold fired); a resumed run reads the same state as before.

## haest-gui 0.1.1 (2026-11-24)

### Fixes

- haest-gui's way to start a haest (its README, its empty window, docs/howto.md)
  now names the profile: `haest --profile claude --control-socket command`. The
  plain `haest --control-socket command` it gave runs a haest with no tools
  (`tools` is empty unless a profile or the setting names some), so the window
  had no tool calls, subagents or approval asks to show.

## 0.7.0 (2026-11-24)

haest-issues 0.6.0 goes with it: nothing in it changed, and its haest-core
and haest-http are 0.7.0's. haest-gui 0.1.0 is new, experimental and outside
the workspace; it depends on haest 0.7.0.

haest speaks the Agent Client Protocol (`haest acp`, haest-acp). A haest at
its terminal puts its approval asks to its command-socket peers too, and
the wire says who answered each. haest-gui is a window onto the running
haests.

### Added

- haest-acp, new: haest as an [Agent Client Protocol](https://agentclientprotocol.com/)
  agent. An editor that speaks ACP (Zed's agent panel, JetBrains, any ACP
  client) drives whole conversations over stdin and stdout: its prompts are
  turns, cancel interrupts, tool calls come with a kind per tool, the files
  they touch and an edit's diff, approval asks are permission requests
  (allow, allow always, deny), the task list is the plan, plan mode is a
  mode, the model and effort are config options, and saved sessions list,
  load (their history told again) and resume. A host says how a
  conversation is built for the client's directory (`Conversations`);
  `AcpAgent` serves it. Off by default: the facade's `acp` feature
  (`haest::acp`). Behind it is the protocol's own crate,
  `agent-client-protocol` 5.5. The crate docs list what maps and what does not
  (the client's file system and terminals, images, what the protocol marks
  unstable). That crate turns on serde_json's `preserve_order` in every build
  that holds it, the host's own JSON included: maps there keep their keys in
  insertion order, not sorted.
- `haest acp`: the command serves an editor so. Each session loads haest's
  files for the directory it names, with the flags after `acp` on top.
  docs/howto.md, "Use haest from Zed (ACP)".
- `RuntimeInputs::with_plan`: a host's own plan mode (a `PlanMod` with its
  listener) in place of the default one.
- `Runtime::command`: a `/name args` line as the conversation runs it, a
  mod's command, else a skill's; the REPL and print mode go through it.
- A haest at a terminal with a `command` control socket (or a broker link
  with `command` access) puts each approval ask to those peers too, as an
  `approval_ask` frame, as a `--stdio` run did. The first answer wins,
  typed at the terminal or sent by a peer, and the other side stops
  asking: a peer's answer ends the terminal's question (it says another
  program answered), and the terminal's is said on the stream. A terminal
  that cannot ask still refuses at once; a `watch` socket changes nothing.
- haest-wire, additive (the version stays 1, every line a reader read before
  is as it was): `approval_answered` (`ask`, `answer`, `by`: `terminal` or
  `peer`, the new word type `Answerer`) for every answered ask, so a peer
  drops an ask answered elsewhere at once; `approval_ask` names the call it
  holds up (`toolCallId`, from `ApprovalRequest::tool_use_id`); `ask` names
  the approval ask a terminal question is the other side of (`approval`).
  Every ask now ends in exactly one `approval_answered` or
  `approval_withdrawn`.
- haest-session: `SessionPrompter::open` and `OpenAsk`, for a host that also
  asks the human itself: it puts the ask to the peers, and takes the first
  answer, a peer's (`peer_answer`) or its own (`answered_at_terminal`).
- haest-gui 0.1.0, new and experimental: the `haest-gui` app, a native
  window (GPUI) onto the haests running on this machine, over their control
  sockets. For the one picked: its stream (answers, thinking, tool cards),
  a timeline of its turns (model calls split by what the prompt cache
  served, wrote and missed; the tool calls of a batch stacked), the
  subagent tree, and, on a `command` socket, input, interrupt, the model
  and effort pickers. One approval panel holds every attached haest's asks.
  Tested on macOS only. It is not a member of the workspace (the root
  `Cargo.toml` excludes it), so GPUI never builds with haest; it has its
  own `Cargo.lock` and target dir. `cargo install haest-gui`, or
  `cargo run --release --manifest-path crates/haest-gui/Cargo.toml` from a
  checkout. docs/howto.md, "Watch and drive haest from a window
  (experimental)".

### Breaking changes

- haest-wire's `Outbound::Ask` and `Outbound::ApprovalAsk` gain a field each,
  `approval` and `tool_call_id` (both optional, left out of the line when
  None): a struct literal names them (`approval: None`), and a pattern
  without `..` does too. The wire's lines are unchanged.

### Fixes

- The approval mod's ask names the call it holds up:
  `ApprovalRequest::tool_use_id` is the call's id. It was always None, so a
  host could not show an ask on its call.
- haest-transport: `running_sessions` and `connect_session` found nothing in
  a control dir spelled other than the way haest wrote it, relative to the
  working directory included (`haest ctl list --control-dir ctl`): a
  discovery file's socket had to equal the path beside the file as the
  reader spelled it. The socket beside the file is now matched by its
  directory on disk, and dialed as the reader spells it; a haest given a
  relative control dir writes its socket's absolute path in the discovery
  file.
- A host can run a build, a session listing or a config load on a task of
  its own (`tokio::spawn`): the futures of `haest_runtime::build` (a resume
  of the latest session), `haest_runtime::list_sessions` and
  `haest_config::Loader::load` are `Send`. Each held a borrow across an
  await that the compiler could not prove `Send` (rust-lang/rust#100013, and
  a `&dyn Fn` with no `Sync`).

## 0.6.0 (2026-11-24)

haest-issues 0.5.0 goes with it: a comment changed, and its haest-core and
haest-http are 0.6.0's.

The timeouts of hooks, asks, Bash, model calls, MCP servers, WebFetch and
haest's JavaScript are settings in `[timeouts]`, and that JavaScript's memory
in `[limits]`. The Code tool runs for ten minutes, and a model stream that
goes silent can be cut (`model_stall`, off unless set).

### Settings

- `[timeouts]` and `[limits]`: the waits a user meets, and haest's
  JavaScript's memory, in one place, each value text with its unit (`"30s"`, `"10m"`,
  `"64MiB"`). A number alone is refused, since `30` could be seconds or
  minutes. New settings keys and `HAEST_TIMEOUTS` / `HAEST_LIMITS`.

  ```toml
  [timeouts]
  hook          = "60s"   # a [[hooks.<event>]] entry with no timeout of its own
  ask           = "10m"   # a human's Allow/Deny; unanswered, it is a Deny
  bash          = "2m"    # a Bash call that names no timeout
  bash_max      = "10m"   # the most a Bash call, or a sandbox shell call, runs
  model_headers = "10m"   # one try of a model call, until its headers arrive
  model_stall   = "2m"    # a started answer that goes silent this long ends (unset: off)
  mcp_connect   = "15s"   # an MCP server's start, and again its tool list
  mcp_call      = "10m"   # one call to an MCP server's tool
  web_fetch     = "30s"   # one WebFetch call

  [timeouts.javascript]
  code      = "10m"   # a Code tool run (was a minute)
  sandbox   = "5m"    # the sandbox `js` command
  mod_load  = "30s"   # a mod file's default export
  mod_call  = "60s"   # one call into a mod file
  mod_slice = "10s"   # a mod file's code without a pause

  [limits.javascript]
  code_memory    = "64MiB"
  sandbox_memory = "64MiB"
  mod_memory     = "128MiB"
  ```

  Every default is what haest did before, but `javascript.code`.
  `model_stall` is new and off unless set: a model's stream that stops
  sending ends as an error instead of waiting for the turn's cap
  (`with_stall_timeout` on every provider and on `ProviderRegistry`). A
  `bash` above `bash_max` raises the ceiling to it. A Rust host sets the same caps
  in code: `CodeTool::with_caps`, `sandbox_commands_with` and
  `JsEnv::with_caps` with the new `VmCaps::sandbox()`,
  `ModFileOptions::with_caps`, `HookHost::with_default_timeout`,
  `ApprovalGate::with_timeout`, `BashOptions::with_max_timeout`,
  `SandboxWorkspace::with_max_timeout`, the providers' and
  `ProviderRegistry`'s `with_headers_timeout`,
  `McpHub::with_connect_timeout` and `with_call_timeout`, and
  `WebFetchNet::with_timeout`. The defaults are public:
  `haest_tools::{BASH_TIMEOUT, BASH_MAX_TIMEOUT, WEB_FETCH_TIMEOUT}`,
  `haest_workspace::MAX_SHELL_TIMEOUT`, `haest_providers::HEADERS_TIMEOUT`,
  `haest_mcp::{CONNECT_TIMEOUT, CALL_TIMEOUT}`.

### Changes

- The Code tool's deadline is ten minutes, up from one
  (`VmCaps::default().timeout`), and it is both the default and the most
  the model may ask for: its `timeout` parameter only shortens it. Before,
  the model could ask for up to five minutes.
- The model catalog is haest's own: `crates/haest-providers/catalog/models.json`
  is edited by hand, and `scripts/gen-catalog.ts`, which copied it from a
  TypeScript module, is gone. haest-providers' tests do the checks the
  script did, and fail on a key in the file that haest does not read.

### Fixes

- A mod file's call whose promise nothing resolves no longer waits
  forever. A handler, a tool or a command has
  `VmCaps::call_timeout` (60 s, `with_call_timeout`) to settle, the human's
  time on a `haest.ask` not counted; past it that call fails (a
  `tool.before` refuses its call) and the mod runs on. Before, a tool or
  loop hook waited for its turn's cancel, and a command, which has none,
  for good. `system.prompt` and `prompt.submit` handlers could not hang:
  they refuse a promise.

### Docs

- [docs/hooks.md](docs/hooks.md): every event's input and every answer it
  takes, in both dialects, for a command or URL hook, with every key of a
  `hooks` entry. A test in haest-bridges writes it from the encoder and the
  decoder and fails when the page and the code disagree
  (`HAEST_BLESS=1 cargo test -p haest-bridges --features shell hooks_reference`
  rewrites it). docs/extending.md points there instead of holding its own
  copies of the transport, dialect and key tables.

## 0.5.0 (2026-11-23)

haest-issues 0.4.0 goes with it: its code is unchanged, its haest-core and
haest-http are 0.5.0's. haest-bridges is new and released for the first time.

A host and its mods can change the agent while it runs: tools that come
and go, hooks on every step of the loop, compaction from a hook, and
control over the prompt cache's lifetime. Every extension point is Rust
first; [docs/extending.md](docs/extending.md) maps them all.

### Breaking changes

- haest-mods' `Before`, `Step` and `TurnEnd`, haest-settings' `ModReload`,
  and haest-code's `VmCaps` are `#[non_exhaustive]`, so each can grow
  without another break: a `match` outside haest needs a `_` arm, and a
  `VmCaps` is built with its setters (`VmCaps::default().with_timeout(..)`,
  `.with_memory_bytes(..)`, `.with_slice(..)`, `.with_max_log_chars(..)`).
- One engine runs all of haest's JavaScript: a mod file runs on
  haest-code's, the one the Code tool runs on, and takes its caps type.
  `ModCaps` is gone: `JsMod::load_with` and `ModFileOptions::with_caps`
  take a `VmCaps` (`haest::code::VmCaps`, also `haest::bridges::VmCaps`).
  `ModCaps::default()` is `VmCaps::mod_file()`, never `VmCaps::default()`:
  that one is the Code tool's caps (64 MiB, 60 s), and a mod given it
  silently loses half its memory and gets twice its load time. `slice` and
  `memory_bytes` keep their names, and `load_timeout` is `timeout`.
  `VmCaps::timeout_ms` is `timeout`, a `Duration`, and `slice` is new (a
  Code run does not read it). haest-bridges' `js` links haest-code in place
  of its own rquickjs.
- `Usage` gains `cache_write_1h` and `CompactionOptions` gains
  `instructions`. A struct literal that names every field no longer
  compiles: end it with `..Default::default()` (`Usage`) or
  `..CompactionOptions::new(window)`.
- Mod files moved from haest-mods to the new crate haest-bridges (feature
  `js`; the facade's `bridge-js`, on by default): `haest::mods::JsMod` and
  `ModLoadError` are now `haest::bridges::*`, and `ModCaps` is `VmCaps`
  (above). haest-mods links no QuickJS.
- `load_mods` loads the built-ins and the host's mods only, and is no
  longer async: `load_mods(ModOptions::new(cwd, workspace), ui)`. The mod
  directories, `with_user_mods`, `with_project_mods` and `with_caps` moved
  to `haest_bridges::ModFileOptions`; the files go in as one mod,
  `ModFiles`, with `ModOptions::with_mod`.
- `Mods::names` lists the mod files as one entry, `mod files`;
  `ModFiles::names` lists their paths.
- `Message` gains the variant `ToolChange`: a `match` on it needs the arm.
- haest-config's `Config` gains the field `hooks`: a struct literal or a
  destructuring that names every field needs it (`Config::bare` and
  `Config::from(settings)` set it to none).
- The session file gains a message kind, `"role": "tool_change"`, which
  the TypeScript haest does not read: a session that changed its tools on
  a model that takes tool changes resumes in this haest only.
- Mod files: a handler's answer is read the way a shell hook's, an HTTP
  hook's and a Rust closure's are (`Event::read_decision`), never turned
  into text. A number, `true` or any other value that is not text, from
  `prompt.submit`, from `system.prompt` or as a `deny` reason, is now that
  handler's failure, reported to the human, where 0.4.1 made text of it
  and acted on it (`{ deny: 42 }` refused with "42"; a `tool.before`
  failure still refuses the call). `{ deny: null }` now passes, where it
  refused with "null". `false` from `system.prompt` still adds nothing,
  so `cond && 'text'` works. A later `tool.before` or `tool.after`
  handler sees the input or output as haest read it (`isError` filled in),
  and the new loop events read `steer`, `stop` and `continue` as text
  only, `compact` as `true` or `{ instructions }` only (`"yes"` fails).
- Mod files: every handler of `tool.before`, `tool.after`, `prompt.submit`
  and `system.prompt` gets one more argument, last: the session
  (`(call, ctx, session)`, `(call, output, ctx, session)`,
  `(text, session)`, `(session)`), `undefined` when the host names none
  but passed all the same. A handler that reads only the parameters it
  names is unchanged; one that uses rest arguments (`...args`),
  `arguments.length` or an optional trailing parameter now gets it:
  `haest.on('system.prompt', String)` appended nothing in 0.4.1 and now
  appends "undefined" (or "[object Object]" when the host names a
  session).
- Every `testing` module and feature is outside semver, as `__private` is:
  haest-core's, haest-providers', haest-mods', haest-http's and the
  facade's. They are for `dev-dependencies` only and change in any release.
- haest-config: `max_turn_minutes` or `subagent_minutes` too long for a
  `Duration` (`1e300`) is refused at load, naming the setting ("1e300
  minutes is too long"), as every time setting's number is; it was read
  as the longest duration there is. A config file, variable or flag
  holding one no longer loads.
- haest-config: `code_tools` took a regular expression (`Edit|Write`,
  `Bash.*`), a `*` inside a name or a name with a space in it, and quietly
  matched no tool. haest's pattern is an exact name or a prefix ending in
  `*`, and anything else is now refused at load, the error naming
  `code_tools`: a config file holding one no longer loads. The setting is
  of a new kind, `Kind::Patterns`. Every place that takes the pattern
  (`code_tools`, a hook's `matcher`, a `[cache.models."<pattern>"]` key)
  runs the same check, which also refuses a list (`Edit,Write`,
  `Edit Write`). A `.*` end is a regular expression only in a
  tool's name: a model spec holds dots, so `openrouter:openai/gpt-6.*` is
  the prefix of every `gpt-6.1-*` spec.
- haest-mods: `Decision` -> `ApprovalDecision`, a mechanical rename. The
  human's Allow / Deny no longer reads as one of the protocol's decisions
  (`Event::Decision`, `TurnEndDecision`).

### Added

- haest-core: `LiveTools`, a tool set the host changes while a
  conversation runs (`set_tool`, `remove_tool`, `set_enabled`,
  `set_tools`). A `ToolSource`: the loop reads it before each model call,
  and a call already running finishes on the tool it started with.
- haest-core: `AgentHooks::after_model_call` (an answer landed, its tool
  calls have not run: steer, switch models, or end the turn) and
  `AgentHooks::before_turn_end` (the stop hook: keep a turn going until a
  check passes). `AgentHooks::on_compaction` reports every compaction,
  whoever ran it, so a host that saves history can replay it.
- haest-core: `CompactionOptions::instructions`, added to haest's own
  summary prompt.
- haest-core: the prompt cache is a policy. `CachePolicy` (a plug point)
  plans each request's breakpoints as a `CachePlan` (system, tools,
  history, chosen messages; `5m` or `1h` each) and decides what an idle
  conversation does (`IdleAction`: nothing, ping, compact). haest checks
  every plan before it goes out (at most 4 breakpoints, a longer TTL before
  a shorter one, nothing below the model's minimum) and fixes and notes a
  plan that breaks a rule instead of sending it to fail.
- The setting `[cache]`, the default policy: `system`, `tools`, `history`
  (`off`, `5m`, `1h`), `keep_warm` and `keep_warm_minutes` (ping an idle
  conversation before its cache expires, while the prices say it pays,
  for at most that long after the last turn), and
  `compact_before_expire = { min_context, instructions }` (compact an idle
  conversation over `min_context`, a whole number of tokens or a share of
  the window between 0 and 1 such as `0.6`, while its cache is still warm
  and only when that costs less). Per model
  under `[cache.models."<spec or prefix*>"]`; a key that is neither (a
  regular expression, a `*` inside, a list) is refused when read. A table
  setting kind in haest-config carries it.
- haest-core: `Agent::warm_cache` sends the last request's prefix as a
  pre-warm (Anthropic `max_tokens: 0`; OpenRouter's Anthropic models
  `max_tokens: 1`, since OpenRouter does not honour 0) and books what it
  cost. `Agent::next_cache_tick` and `Agent::cache_tick` run the idle
  policy; haest-session's driver runs them while a conversation waits.
- haest-core: `Usage::cache_write_1h` counts hour-long writes,
  `ModelPricing` has the 1h write price, and the catalog carries cache
  prices and `CacheFacts` (minimum cacheable length, 1h TTL, pre-warm,
  mid-conversation tool changes) for the models it lists, overridable in
  `providers.json`. Direct Anthropic and OpenAI calls are priced too, and
  OpenRouter's Anthropic rows carry OpenRouter's prices, so `keep_warm`
  works on them (the CLI's default model is one); a cost OpenRouter
  reports still wins over the price.
- haest-core, haest-providers: a tool change keeps the prompt cache on a
  model that takes mid-conversation tool changes (`cache.toolChanges` in
  the catalog: Anthropic's own API for Claude Opus 5.5 and Sonnet 5.5).
  The request keeps the `tools` it first sent, byte for byte, and the loop
  records each change (a tool added, removed, hidden, shown or redefined)
  as a `Message::ToolChange` right after the next user message or tool
  results; Anthropic gets it as a `system` message of `tool_addition` /
  `tool_removal` blocks, with the beta `inline-tools-2026-09-15`. A change
  after a finished turn waits for the next user message, changes between
  two model calls go out as one, a resumed session sends the same bytes,
  and compaction starts over from the tools on offer then. Every other
  model, OpenRouter's Anthropic models included, gets the current tools
  as before. `ProviderRequest::tool_baseline` carries the baseline.
- haest-core, haest-providers: a conversation's routing key
  (`AgentOptions::with_routing_key`, `Agent::set_routing_key`,
  `ProviderRequest::routing_key`; the runtime sets the session id) goes to
  OpenRouter as `session_id`, its sticky routing, so the conversation stays
  on the provider holding its cache. No other provider gets it. OpenAI's
  own API gets no cache key by default (on GPT-5.6 and later a key
  partitions the cache instead of routing to it); a policy that must keep
  caches apart sets `CachePlan::partition_key`, sent as `prompt_cache_key`.
- haest-mods: the loop events `model.before`, `model.after` and
  `turn.end`, on `Mod` and in mod files: stop the turn, steer it, keep it
  going, or compact it (`{ compact: true }` or `{ compact: { instructions } }`
  from a mod file). `ModLoopHooks` runs them after the host's own hooks.
- haest-mods: `Mod::disabled_tools` hides any tool, whoever added it; mod
  files get `haest.disableTool`, `haest.enableTool` and `haest.removeTool`.
- haest-mods: the hook protocol, typed once: `Event` with a payload and a
  decision per event (the mod files' own JSON), `Hook<E>` for one handler,
  `Binding` for its timeout, `OnError` and tool matcher (in a debug build,
  `with_matcher` stops at a matcher that is not haest's pattern), and
  `HookSet`, a mod made of bindings. A Rust closure is a hook. Each payload a
  `HookSet` binding or a mod file's handler gets names the conversation's
  session as of that event (`Event::session`, a `SessionView` of its id and
  transcript path), the one the host names on the env with
  `ModEnv::with_session` and, when a /clear starts a new one,
  `ModEnv::set_session`. In the JSON it is
  `session: { id, transcriptPath }`, left out when the host names none, so
  a payload's JSON is otherwise as it was. A mod file's handler gets it as
  its last argument (`(call, ctx, session)` for `tool.before`,
  `(call, output, ctx, session)` for `tool.after`, `(text, session)` for
  `prompt.submit`, `(session)` for `system.prompt`) or, on a loop event,
  as `turn.session`; `undefined` when none is named. Every handler of one
  event, in every mod (a nested `Mods`' too), gets the session named as
  the event began: `Mods` reads it once per event. A path that is not UTF-8
  (`transcriptPath`, a tool event's `ctx.cwd`) goes out with U+FFFD for
  the bytes JSON cannot hold, instead of failing the payload.
  `ModEvent::claude_code` is each event's Claude Code event, if it has
  one: the one list the config check and the `Claude` dialect read.
- haest-runtime: a built conversation puts its mods' loop events in the
  loop, and names its session (the session file's id and path) on its
  mods' env, the new one at each `Runtime::clear`.
- haest-bridges, a new crate: the ways to hook haest from outside Rust,
  one feature each. `js` is the mod files, as `ModFiles`.
- haest-bridges: hooks in another process. `shell` is `ShellHook`, a
  command per event (the event as JSON on stdin, the decision on stdout,
  exit 2 the event's blocking answer), run on the host in its own process
  group and killed whole at its binding's timeout or an interrupt. `http`
  is `HttpHook`, a POST per event through haest-http's `HttpClient`. Both
  speak haest's own JSON (`Haest`, every event) or Claude Code's hook JSON
  (`Claude`: PreToolUse, PostToolUse, UserPromptSubmit, SessionStart and
  Stop), so Claude Code hook scripts run as they are. Both dialects are
  unit values that hold nothing of the conversation: `Claude` reads
  `session_id` and `transcript_path` from each payload's session, so a hook
  bound once names the new session after a /clear. A `Claude` hook on
  `model.before` or `model.after` does not compile. The facade's
  `bridge-shell` and `bridge-http`, off by default; the example
  `external_hooks` and [docs/extending.md](docs/extending.md#hooks-in-another-process).
- haest-mods: `TurnEndPayload` has `answer` (the turn's last answer, as
  `model.after` has it) and `continued` (a `turn.end` decision already
  kept this turn going), worked out once in haest-mods for every hook.
  haest now needs tokio-util 0.7.19 or later.
- haest-mods: every loop event says how full the context is: `AgentView`
  (`contextTokens`, `contextWindow` in a mod file's JSON) has
  `context_tokens`, what the last answer's request held, and
  `context_window`. haest-core: `Agent::context_tokens` and
  `Agent::context_window`, the window from the host's turn caps (the
  runtime's carry the `context_window` setting), else the catalog's facts;
  a compaction a hook asks for, and the idle tick, read it there. The example `auto_compact` and
  [docs/examples/mods/auto-compact.ts](docs/examples/mods/auto-compact.ts)
  compact as a turn ends past 60% of it.
- haest-workspace: `RealWorkspace::shell_with_stdin` hands a command its
  stdin, through the same exec as every command. haest-core:
  `workspace::MAX_OUTPUT_BYTES`, the 64 MiB a command keeps of each
  stream, which an HTTP hook's answer is held to as well.
- Mod files reload as they change: the setting `mod_reload` (`off`, the
  default; `ask`, where each new, changed or deleted file waits for the
  human's Allow; `auto`) has `ModFiles` read them again before each model
  call. A file that fails to load keeps the version that ran. Your own
  config only, never a project's.
- haest-mods: `Mods` is itself a `Mod`, so a set of mods runs inside
  another; the feature `testing` is the kit a bridge tests its events with.
- The setting `hooks`: commands and URLs bound to events from a config
  file, no Rust needed. Each `[[hooks."<event>"]]` entry is a `command` (a
  `ShellHook`) or a `url` (an `HttpHook`) with `dialect` (`haest` or
  `claude`), `matcher`, `timeout`, `on_error` and `headers` (`${NAME}`
  filled in from haest's environment); a variable or a flag holds the same
  as TOML. Every layer's entries bind after the ones before it, as one mod
  (`[hooks]`) after the built-ins and the mod files. A wrong entry fails to
  load, naming its file and its number there, never a header's value. A
  trusted project's file may bind a command, never a URL; an untrusted
  project's hooks never load. haest-mods: the setting's type,
  `HookSettings` with `HookEntry` and `HookDialect`, read and checked
  there, beside `Binding` and `OnError`; a Rust host builds one with
  `HookSettings::with_entry` (`HookEntry::shell`, `HookEntry::http`), held
  to the rules a file is. haest-bridges: `HookHost`, whose `bind` makes
  the entries one `HookSet` through its `shell` and `http` bridges.
  haest-config: `Config::hooks`,
  `Loaded::hooks`; it depends on haest-mods, not haest-bridges, and the
  facade's `config` turns on `mods`, so `haest::mods::HookSettings` names
  the type. haest-runtime: `RuntimeInputs::with_hook_settings`, which
  `haest::runtime_inputs` sets; the facade's `runtime` turns on
  `bridge-shell` and `bridge-http`.
  [docs/extending.md](docs/extending.md#hooks-from-a-config-file).
- haest-http: the feature `testing`, `testing::Server`: an HTTP server on
  127.0.0.1 for a test (of an HTTP hook, a client, an MCP server), on
  threads of its own. It writes down each request and answers from a
  script (`Server::start`) or as a closure that reads the request decides
  (`Server::answering`), and counts every connection it accepts
  (`Server::connections`), one that sent nothing included, for a test that
  something never reached it. The facade's `testing` turns it on with
  `http`.

### Fixed

- haest-mods: when a `tool.before` guard failed, the refusal the model
  read carried the guard's error but not its causes. It now carries both.
- haest-mods: a `tool.after` hook that replaced a tool's output dropped what
  the call spent (`cost_usd`, `child_cost_usd`), so the turn's cost, its
  caps and the ledger missed it. A rewrite now keeps the tool's spend.
- haest-workspace: a command run in a directory that does not exist
  reported `/bin/bash: No such file or directory`. It now names the
  missing directory.
- haest-cli: when a hook kept a turn going, the second answer was printed
  glued to the end of the first (`removed.No tests here.`). Each answer
  now ends its line.
- haest-code: a run given a timeout too long for the clock to hold
  (`Duration::MAX`) panicked instead of running. Thirty years or more is
  now no deadline, and the run ends with its value.
- haest-code: a Code run out of memory could fail with `Uncaught null`
  (QuickJS throws `null` when it has no room left to build the error). It
  now says `InternalError: out of memory`.
- haest-bridges: a mod file dropped while its code was stuck in a loop ran
  on until its slice ended (10 s by default). Dropping it now stops the
  code at once.

## 0.4.1 (2026-11-20)

haest-issues stays at 0.3.0: nothing in it changed.

### Fixed

- haest-session: a request sent to a session just as it ended could wait
  forever instead of reading `SessionError::Closed`. A `haest -p` run whose
  conversation a peer closed during a tool call could hang this way on its
  last request, the sandbox check, without saying what it dropped.

## 0.4.0 (2026-11-20)

A host can now write haest's system prompt as a Jinja template, opt-in
through the new crate haest-prompt (feature `prompt`). Without it nothing
changes: the built-in prompt is the one 0.3.0 built, but for the tool guide
below.

### Breaking changes

- `haest_tools::tool_guide` is gone: each tool writes its own line
  (`Tool::prompt_guide`), and `haest_core::context::tool_guide(&tools)`
  gathers the lines of the tools a call offers. It takes the tools, not
  their names: `tool_guide(&names)` -> `tool_guide(&tools)`.
- The tool guide says one line per built-in tool, in the tools' order.
  "Paths may be absolute or relative to the working directory" is no longer
  in it: every file tool's schema says so.

### Added

- haest-prompt: `PromptTemplate` compiles a Jinja template once and renders
  it for each model call with a `PromptContext`: haest's built sections
  (`sections.identity`, `sections.tools`, `sections.environment`, ...), the
  model's catalog row, the tools with their guide lines, and the
  environment. MiniJinja is set up the way Hugging Face chat templates
  expect (`trim_blocks`, `lstrip_blocks`, loop controls, Python string
  methods, `tojson`, `raise_exception`). Host values come in with
  `with_property` and `with_resolver`, a chain each name goes through before
  haest's own.
- haest-runtime, feature `prompt`: `RuntimeInputs::with_prompt_template`
  renders the template before every model call, main's and each
  subagent's. A render that fails gives that call the built-in prompt, and
  the `Ui` is warned once for each new error.
- `haest` facade: feature `prompt`, `haest::prompt`.
- `Tool::prompt_guide`: the tool's line in the prompt's tool guide, default
  none. `ToolWrapper` forwards it; `ToolOverride::with_prompt_guide` and
  `without_prompt_guide` set it, and a renamed override has none until one
  is set.
- `ModelInfo::{family, tier, generation}` with their `with_*` setters: who
  makes a model (`anthropic`), which one of its family it is (`opus`,
  `flash`, `sol-pro`) and its version (`5.5`). Written in the catalog, never
  read out of a model id; all 42 bundled rows have them, and
  `scripts/gen-catalog.ts` keeps them across a refresh.
- `ModelFacts::model_info`: a spec's whole catalog row, default none;
  `input_modalities` and `reasoning` answer from it unless a host answers
  them itself.
- `PromptSections`: the system prompt's sections, built and named before
  they are joined (`build_system_prompt` is `PromptSections::new(p).join()`).

### Changed

- The bundled catalog follows the TypeScript one's 2026-11-19 sweep: Claude
  Fable 5.2 replaces 5.1, GLM-5.3 Flash serves 1048575 tokens.

### haest-issues 0.3.0 (versioned on its own)

- Builds on haest-core 0.4. Nothing else changed.

## 0.3.0 (2026-11-20)

Other programs can now watch and drive a running conversation, through three
new crates: haest-wire (the format), haest-session (one stream, one driver)
and haest-transport (stdio, a Unix socket, a broker). haest also gains
durable runs, a subagent hub that runs a host's own members, thresholds with
an opt-in wind-down, and subagent budgets; each is opt-in, every new setting
is off by default, and the `claude` profile leaves them off.

0.3.0 also finishes the API work 0.2.0 started: plug points take the value
itself instead of an `Arc<dyn Trait>`, fields sit behind getters and
`with_*` setters, and types that will grow are `#[non_exhaustive]`, so most
hosts need the edits below.

The cases haest leaves alone on purpose, and what still keeps a file safe in
each, are listed under [Limitations](README.md#limitations) in the README.

### Breaking changes

Where a parameter now takes `impl Into<XRef>`, an `Arc` of the value or an
`Arc<dyn Trait>` still goes in as it is; only what changed for such a call
is listed. A `#[non_exhaustive]` enum needs a `_` arm in a `match`; a
`#[non_exhaustive]` struct is built with `new` and `with_*` setters, and a
pattern on it ends in `..`. Both let haest add a variant or a field in a
minor release.

#### Cargo features

- `haest`: `config` no longer turns on `mcp`. `default-features = false,
  features = ["config"]` -> `["config", "mcp"]` to keep reading `.mcp.json`
  (haest-config: the new default feature `mcp`). The loader builds no MCP
  client unless asked.
- `haest`, `haest-http`, `haest-providers`, `haest-issues`: `ReqwestClient`
  and the default client are behind a new default feature, `reqwest`. With
  `default-features = false`, add `reqwest` or hand in a client
  (`ProviderRegistry::with_http`, `GithubTracker::with_http`); without one,
  every request fails and says so. A host with its own client builds no
  reqwest, rustls or ring.
- `haest-mcp`: `McpHub::connect_transport` and the `rmcp` re-export need the
  new feature `rmcp` (`haest/rmcp`), so rmcp's types are in the API only
  when asked for.

#### haest-core

- `AgentDeps::new(models, tools, prompt, cwd, workspace)` ->
  `AgentDeps::new(SharedDeps::new(models, cwd, workspace), tools, prompt)`:
  what agents share is one value, and the prompt and the cwd cannot swap
  places unseen.
- `AgentDeps`, `SharedDeps`, `ToolContext`, `AgentOptions` and
  `ResolvedModel` keep their fields private; read a part with the getter of
  its name and set it with `with_*`: `deps.shared.hooks = Arc::new(h)` ->
  `deps.with_hooks(h)`, `deps.shared.cwd` -> `deps.shared().cwd()`,
  `ctx.cwd` -> `ctx.cwd()`, `ToolContext { cwd, cancel, .. }` ->
  `ToolContext::new(cwd, ws).with_cancel(cancel)`, `opts.effort = Some(e)`
  -> `opts.with_effort(e)`, `ResolvedModel { provider, model }` ->
  `ResolvedModel::new(p, m)`. A new part is then not a breaking change.
- `AgentHooks: ToolServices` -> `AgentHooks: Send + Sync`. Tool services are
  their own slot, `SharedDeps::with_services` (default `NoServices`;
  `NoHooks` no longer implements `ToolServices`). Delete `impl ToolServices
  for Hooks {}`; hooks that publish or log go in both slots,
  `.with_hooks(h.clone()).with_services(h)`, or `.with_host(h)`.
- `Vec<Arc<dyn Tool>>` -> `Tools` and `Arc<dyn Tool>` -> `ToolRef`, in
  `ToolSource::tools` and `callable`, `deferred_tools::search_tools` and
  `advertised_tools` (takes `&Tools`); `impl ToolSource for Vec<Arc<dyn
  Tool>>` -> `Tools`. `vec![Arc::new(Read) as Arc<dyn Tool>]` ->
  `Tools::new().with(Read)`. A `Tools` list holds one tool per name.
- `Tools::get` and `Tools::contains` take a tool's name, shadowing the
  slice's: `tools.get(0)` -> `tools.first()` or `tools[0]`.
- `Workspace::fs() -> Arc<dyn Fs>` -> `FsRef`, `Workspace::changes()` ->
  `Option<ChangeSetRef>`, and `ShellCall::fs` is an `FsRef`: an implementor
  returns `self.fs.clone().into()`.
- `OutputChunks` is a struct, not an `Arc<dyn Fn>` alias: `Arc::new(move |t:
  &str| ..)` -> `OutputChunks::from(move |t: &str| ..)`.
- `Fs::mkdir(path, recursive)` -> `create_dir(path)` /
  `create_dir_all(path)`, `Fs::remove(path, recursive)` -> `remove(path)` /
  `remove_all(path)`. An `Fs` implements `create_dir` and `remove_all`
  itself (`fs::remove_tree(self, path)` walks a tree), so no default deletes
  a tree past a store's own rules.
- `FsStat { kind, size, modified }` -> `FsStat::new(kind,
  size).with_modified(at)`, `DirEntry { name, kind }` ->
  `DirEntry::new(name, kind)` (both `#[non_exhaustive]`).
- `Arc<Mutex<Ledger>>` -> `Ledger`, a cheap clone whose methods take
  `&self`: `ledger.lock().unwrap().usd()` -> `ledger.usd()`,
  `Ledger::new(caps, Arc::new(h))` -> `Ledger::new(caps, h)`,
  `ledger.with_remedies(r)` -> `ledger.set_remedies(r)`;
  `SharedDeps::with_ledger` takes a `Ledger` and `ledger()` returns
  `Option<&Ledger>`.
- `Arc<TaskBoard>` -> `TaskBoard` (clones are one board);
  `TaskBoard::with_clock(f, clock)` -> `TaskBoard::new_with_clock(f,
  clock)`; `board.create(task)` returns `Result<Task, TaskError>`, refusing
  with the new `TaskError::IdsExhausted` instead of handing out an id twice.
- `Arc<ToolDeferral>` -> `ToolDeferral` (clones share what is loaded).
- `MemFs::with_files(files)` -> `MemFs::from_files(files)`; `MemFs` clones
  are one file system, so `Arc::new(MemFs::new())` -> `MemFs::new()`.
- `testing::ScriptedProvider::new` returns the provider (was
  `Arc<ScriptedProvider>`); `&Arc<ScriptedProvider>` -> `&ScriptedProvider`,
  `resolver(&self)`.
- `JsonlSessionFile::with_error_handler(..)` ->
  `JsonlSessionFile::new_with_error_handler(..)`; both constructors take
  `fs: impl Into<FsRef>`, and `create(cid, "/project", ms)` -> `create(cid,
  Path::new("/project"), ms)`.
- `SessionRecord::header(sid, cid, cwd, ms)` ->
  `SessionRecord::from(SessionHeader { session_id, conversation_id, cwd,
  created_ms })`, so the two ids cannot trade places.
- `SessionRecord::Config::effort` and `ReplayedSession::effort`:
  `Option<Option<Effort>>` -> `EffortChange` (`Some(Some(e))` -> `To(e)`,
  `Some(None)` -> `ModelDefault`, `None` -> `Unchanged`; `.unwrap_or(cur)`
  -> `.applied_to(cur)`). The session file's JSON is unchanged.
- `SessionRecord` gains `Run`, `Turn` and `RunEnd` (durable runs;
  `session::replay` skips them) and is `#[non_exhaustive]`.
- `DiskSkills` is gone: `Skills` is the one set of SKILL.md skills, a list
  the host replaces after a rescan: `DiskSkills::new(skills, fs)` -> `let s
  = Skills::new(fs); s.replace(list);`.
- `TurnOutcome` is `#[non_exhaustive]` and `#[must_use]`, and gains `limit:
  Option<Limit>`, the cap that stopped the turn: `TurnOutcome::with_error(r,
  why)` -> `TurnOutcome::error(r, why)`, a literal ->
  `TurnOutcome::new(stop_reason)` (`with_limit`).
- `ProviderRequest`, `ExecOptions` and `ShellCall` are `#[non_exhaustive]`:
  `ProviderRequest { .. }` -> `ProviderRequest::new(model,
  messages).with_system(s).with_cancel(c)` (`with_tools`, `with_effort`,
  `with_max_tokens`, `with_web_search`), `ExecOptions { cwd, cancel, timeout
  }` -> `ExecOptions::new(cwd, timeout).with_cancel(cancel)`, `ShellCall {
  .. }` -> `ShellCall::new(args, cwd, fs, ends_at)` (`with_env`,
  `with_stdin`, `with_cancel`).
- Rows a host builds are `#[non_exhaustive]` with constructors (their JSON
  is unchanged): `SkillCard::new(name, description)` (`with_when`,
  `with_origin`), `InlineSkill::new(card, body)`, `Reasoning::new(efforts)`
  (`with_mandatory`), `Change::new(path, kind)` (`with_conflict`),
  `FailedChange::new(change, code, reason)`, `ModelPricing::new(input,
  cached_input, output)` (`with_cache_write`), `ModelInfo::new(spec,
  context_window)` (`with_label`, `with_input`, `with_reasoning`,
  `with_pricing`), `ModelGroup::new(label, models)`.
- `TurnCaps` gains `context_window` and `subagent`, `SubagentCaps` gains
  `budgets`: a literal adds them or ends in `..`.
- `CompactionError::Failed(reason, usage)` -> `CompactionError::Failed {
  reason, usage }`.
- `total.add(&u)` -> `total += &u` (`Usage` also implements `Sum`).
- `tool::opt_bool(input, k)` returns `Result<bool, ToolError>`, like
  `opt_num` and `opt_str`: add `?`.
- `ChildEnv::new([("K".into(), v)])` -> `ChildEnv::new([("K", v)])` (pairs
  of anything `Into<String>`; a pair spelled with `.into()` no longer
  infers), and `base.with(&over)` -> `base.overlaid(&over)`.
- `__private::NUDGE_SHARE` -> `threshold::NUDGE_SHARE`.
- Now `#[non_exhaustive]`: `LoopEvent`, `ProviderEvent`, `StopReason`,
  `ToolError`, `InnerCallEvent`, `ModelError`, `CompactionError`,
  `MediaError`, `TaskError`, `AssistantPart`, `MediaKind`, `InputModality`,
  `Effort`, `WebSearchEngine`, `WorkspaceMode`, `OpenRouterEffort`,
  `ApplyFailureCode`, `ConversationCap`, `SkillSource`.

#### haest-http

- `Request` and `Response` are `#[non_exhaustive]`: `Response { status,
  headers, body }` -> `Response::new(status, body).with_headers(headers)`,
  `Request { body, ..Request::post(url) }` ->
  `Request::post(url).with_body(body)`.
- Now `#[non_exhaustive]`: `Method`, `HttpError`.

#### haest-providers

- `ProviderRegistry::new(Arc::new(keys), custom, RegistryOptions { http,
  routing, .. })` ->
  `ProviderRegistry::new(keys).with_custom(custom).with_http(client)`, then
  `.with_routing(scopes)` when there are any (also `with_retry`,
  `with_headers_timeout`, `with_app_title`, `without_app_title`,
  `with_app_url`). `RegistryOptions` is gone: one setter per option.
- `AnthropicOptions`, `CompatOptions` and `ResponsesOptions` keep their
  fields private: `opts.base_url = Some(u)` -> `opts.with_base_url(u)`,
  `opts.flavor = f` -> `opts.with_flavor(f)`, `opts.base_url.as_deref()` ->
  `opts.base_url()`. Only the base URL reads back; a host keeps the key, the
  headers and the rest of what it set.
- `haest_providers::routing::parse_routing` ->
  `haest_providers::parse_routing`, and the same for `RoutingRule`,
  `RoutingOverride`, `ProviderRouting`, `ProjectRouting` and
  `RoutingPriority`; the `routing` module is private.
- `CustomProviders` is a type of its own (was `BTreeMap<String, Value>`):
  `CustomProviders::from([(n, json)])` -> `serde_json::from_value(json!({ n:
  json }))?` or `CustomProviders::new().with_entry(n, config)`,
  `custom.contains_key(n)` -> `custom.contains(n)`, `custom.keys()` ->
  `custom.names()`, `CustomProviderConfig::from_json(&custom[n])` ->
  `custom.get(n)`.
- `CustomProviderConfig::resolved_key(&keys) -> String` -> `key(&keys) ->
  Option<String>`: None where it returned `"none"`.
- `testing::FakeHttp::new` returns a `FakeHttp` (clones share the script and
  the record), and `FakeReply::header(n, v)` -> `FakeReply::with_header(n,
  v)`.
- Now `#[non_exhaustive]`: `CompatFlavor`, `Dialect`, `RoutingPriority`,
  `EntryProblem`, `ProvidersFileError`, `testing::FakeReply`,
  `testing::FakeEnd`.

#### haest-tools

- Every tool list is `Tools` (was `Vec<Arc<dyn Tool>>`): `builtin_tools`,
  `builtin_tools_where`, `agent_tools`, `job_tools`, `task_tools`,
  `SubagentHub::tools_for`, `SubagentParent::base_tools` and
  `subagent_tools`. `SubagentParent::tool_source` takes `Tools` and returns
  a `ToolSourceRef` (`Arc::new(s)` -> `s.into()`), and
  `SubagentParent::system_prompt` takes `&[ToolRef]`.
- `builtin_tools_where(|w| set.has(w), o)` -> `builtin_tools_where(|t|
  set.has(t.as_str()), o)`, `builtin_word(n) == Some("tasks")` ->
  `BuiltinTool::of(n) == Some(BuiltinTool::Tasks)`, `MissingOption::word` ->
  `MissingOption::tool` (a `BuiltinTool`).
- `BuiltinOptions`, `BashOptions`, `GenerateImageOptions` and
  `SubagentTypes` keep their fields private: `BuiltinOptions { tasks:
  Some(Arc::new(b)), web_fetch: None, .. }` ->
  `BuiltinOptions::new().with_tasks(b).without_web_fetch()`, `BashOptions {
  jobs: Some(h), .. }` -> `BashOptions::default().with_jobs(h)`,
  `GenerateImageOptions { base_url, http, ..GenerateImageOptions::new(key)
  }` -> `GenerateImageOptions::new(key).with_base_url(u).with_http(c)`,
  `SubagentTypes { names, description, default }` ->
  `SubagentTypes::new(default).with_kinds(names).with_description(d)`.
- `ReadTool::new(Some(Arc::new(i)))` -> `ReadTool::new().with_intercept(i)`;
  `WriteTool`, `EditTool`, `GrepTool` and `GlobTool` are
  `#[non_exhaustive]`: `WriteTool` -> `WriteTool::new()`.
- `skill_tool(opts)` -> `SkillTool::new(opts)`; `SkillToolOptions::new(list,
  Arc::new(fs))` -> `SkillToolOptions::new(skills)` with `skills` a
  `Skills`, `SkillToolOptions::over(Arc::new(set))` ->
  `SkillToolOptions::new(set)`, `.with_name_enum()` ->
  `.with_name_enum(true)`.
- `task_tools(Arc::new(board))` -> `task_tools(board)`,
  `job_tools(Arc::new(hub))` -> `job_tools(hub)`.
- `JobHub` is a cheap handle and only dropping its last clone kills the jobs
  still running: `Arc<JobHub>` -> `JobHub`,
  `JobHub::with_events(Arc::new(tx), Arc::new(ev))` -> `let hub =
  JobHub::new(tx); hub.set_events(ev);`, `jobs.start(ws, cmd, desc, cwd)` ->
  `jobs.start(NewJob::new(cmd).with_description(desc), &ctx)`.
- `JobEvents::on_output(job, chunk, done)` -> `on_output(job,
  JobOutput::Chunk(chunk) | JobOutput::Done)`; `Job::state()` returns a
  `JobState` (it implements `Display`).
- `SubagentHub::new(Arc::new(parent), caps)` returned an `Arc<SubagentHub>`
  -> `SubagentHub::new(parent, caps)` returns the hub, a cheap handle;
  `AgentDirectory::spawn` and `SubagentHub::spawn` take
  `&CancellationToken`.
- `AgentDirectory::deliver("lead", "worker", "go")` (and
  `SubagentHub::deliver`) ->
  `deliver(AgentMessage::new(Sender::Agent("lead".into()), "worker",
  "go"))`: no three strings in a row.
- `agent_tools(dir, me, can_spawn)` and `agent_tools_with(dir, me,
  can_spawn, opts)` -> `agent_tools(dir, me,
  opts.with_can_spawn(can_spawn))`. `AgentToolOptions` keeps its fields
  private: `AgentToolOptions { types: Some(t), model_description: Some(d),
  ..Default::default() }` ->
  `AgentToolOptions::default().with_types(t).with_model_description(d)`
  (`with_budget_caps`, `with_can_spawn`).
- `SubagentHub`'s `spawn`, `deliver` and `stop` are its `AgentDirectory`
  impl's: `use haest::tools::AgentDirectory;` to call them.
  `hub.answers_due() == 0` -> `hub.idle()` (or `settled(timeout)`).
- `subagent_note(name, parent, description, caps)` ->
  `subagent_note(&member_start)` (a `MemberStart`).
- `SpawnInput` and `SpawnOutcome` are `#[non_exhaustive]`: `SpawnInput {
  prompt, description, .. }` ->
  `SpawnInput::new(prompt).with_description(d)` (`with_name`,
  `with_model_spec`, `with_subagent_type`, `with_budget`,
  `with_background(bool)`), `SpawnOutcome { text, cost_usd }` ->
  `SpawnOutcome::new(text, cost_usd)`.
- `AgentError` no longer implements `Eq` (its new `OverBudget` holds USD as
  `f64`).
- `media_output(label, bytes, media_type, ctx)` -> `media_output(bytes,
  media_type, label, ctx)`, the order `media_from_bytes` takes. Both text
  arguments are `&str`, so an old call still compiles: swap them by hand.
- `assert_public_url(&Url::parse(s)?, &dns)` -> `assert_public_url(s,
  &dns)`; text that is not a URL is the new `UrlRefused::Invalid`.
- `DeferredTools::deferral()` returns `&ToolDeferral` (was
  `&Arc<ToolDeferral>`).
- The Image API helpers are no longer public (see Removed): call the Image
  API through `GenerateImageTool`.
- Now `#[non_exhaustive]`: `AgentError`, `SubagentEvent`, `JobStatus`,
  `JobError`, `UrlRefused`, `Job`, `Taken`, `MissingOption`.

#### haest-workspace

- `RealWorkspace::fs` and `SandboxWorkspace::fs` return an `FsRef`,
  `SandboxWorkspace::changes` an `Option<ChangeSetRef>`, as `Workspace` now
  has them.
- `SandboxWorkspace::open` fails with an `OpenSandboxError` that names the
  dir (was `io::Error`; `?` still turns it into an `io::Error` of the same
  kind).
- `RealWorkspace::with_fs` is gone (the real workspace is always over
  `RealFs`), and `sandbox.overlay_changes()` -> `sandbox.changes()`.

#### haest-code

- `code_tool_names(&[Arc<dyn Tool>], &[String])` ->
  `code_tool_names(&[ToolRef], &[impl AsRef<str>])`; `code_callable` takes
  the names as `&[impl AsRef<str>]`.
- `JsEnv` keeps its fields private: `JsEnv { fs: Arc::new(mem), cwd, env,
  stdin, cancel, ends_at }` -> `JsEnv::new(mem,
  cwd).with_env(env).with_ends_at(at)` (`with_stdin`, `with_cancel`), and
  `with_env` takes a `ChildEnv` (was a `BTreeMap`).
- `VmSpec` keeps its fields private and a native function is a plain async
  closure: `spec.native_fns.insert(name, Arc::new(|a| async { ..
  }.boxed()))` -> `VmSpec::new().with_native_fn(name, |a| async { .. })`
  (`with_prelude`, `with_value`, `with_modules`, `with_filename`,
  `with_caps`). `NativeFn` and `NativeFuture` are gone.
- `run_in_vm(code, &spec, caps, &cancel, Some(&|b| log(b)))` ->
  `run_in_vm(code, &spec.with_caps(caps), &cancel, |b| log(b))`, and `None`
  -> `|_| {}`.
- `sandbox_commands()` returns `Vec<ShellCommandRef>`.
- Now `#[non_exhaustive]`: `VmRun`, `VmBeat`, `VmStop`.

#### haest-mcp

- `McpHub::with_env(env).connect(&servers, &|line| ..)` ->
  `McpHub::new().with_env(env).with_log(|line| ..).connect(&servers)`: the
  log is set once.
- `hub.connect_transport(name, io, &|_| {})` -> `hub.connect_transport(name,
  io)` (feature `rmcp`).
- `McpHub::tools` returns `Tools`.
- `StdioTransport::with_env(k, v)` -> `with_env_var(k, v)`: it adds one
  variable, and `with_env` means a whole environment everywhere else.
- `McpFailure` keeps its fields private: `failure.name` -> `failure.name()`,
  `report(&*failure.error)` -> `report(failure.error())`.
- `load_project_mcp_config(fs, cwd, &|name| ..)` ->
  `load_project_mcp_config(fs, cwd, |name: &str| ..)`.
- `McpServerConfig`, `HttpTransport`, `StdioTransport` and `ProjectMcp` are
  `#[non_exhaustive]`: `HttpTransport { url, headers }` ->
  `McpTransport::http(url).with_header(..)`, `ProjectMcp { servers,
  ..Default::default() }` -> `let mut p = ProjectMcp::default(); p.servers =
  servers;`.
- Now `#[non_exhaustive]`: `McpTransport`, `McpStartError`,
  `McpConfigError`.

#### haest-mods

- `Mod::tools`, `Mods::tools` and `ModTools::wrap` take and return `Tools`.
- `Mods::add` is gone and a list never changes once built: `let mut m =
  Mods::new(env); m.add(Arc::new(NoDotEnv)); let m = Arc::new(m);` -> `let m
  = Mods::new(env, [ModRef::new(NoDotEnv)]);`. Hold `Mods` (a cheap clone)
  where `Arc<Mods>` was: `ModTools::new(source, mods)`,
  `ModTools::wrap(&mods, tools)`, `ModSystemPrompt::new(prompt, mods)`. A
  host's own mod for `load_mods` goes in with `ModOptions::with_mod`.
- `ModEnv` and `ModOptions` keep their fields private: `env.workspace` ->
  `env.workspace()`, `cfg.user_mods = true; cfg.auto = Some(Arc::new(j));`
  -> `ModOptions::new(cwd, mode,
  dir).with_user_mods(true).with_approval(ApprovalMod::new().with_auto(j))`
  (`with_project_mods`, `with_approvals`, `with_caps`; the plan mod's
  listener and tools go in as
  `with_plan(PlanMod::new().with_listener(f).with_planning_tools(n))`, the
  shell tools as `ApprovalMod::with_shell_tools`). `ModOptions` is no longer
  `Clone`.
- `ApprovalMod::new(Some(Arc::new(judge)))` ->
  `ApprovalMod::new().with_auto(judge)`; `PlanMod::new(Some(Arc::new(f)))`
  -> `PlanMod::new().with_listener(f)` (`PlanListener` is gone).
- `gate.with_lines(f)` -> `gate.mod_ui(f)`: `with_*` is only ever a setter.
- `ModLine` gains `Warn` and is `#[non_exhaustive]`: `ModLine::Info(t) =>
  show(t)` -> `other => show(other.text())`.
- `ApprovalRequest` is `#[non_exhaustive]`: `ApprovalRequest { tool_name,
  description, input_preview, tool_use_id: None, key: Some(k) }` ->
  `ApprovalRequest::new(tool_name,
  description).with_input_preview(p).with_key(k)` (`with_tool_use_id`).
- Now `#[non_exhaustive]`: `ModLoadError`, `CommandOutcome`, `BashVerdict`,
  `ApprovalAnswer`.

#### haest-settings

- `CapSettings::max_turn_minutes: f64` -> `max_turn_time: Duration`
  (`caps.max_turn_minutes = 1.5` -> `caps.max_turn_time =
  Duration::from_secs(90)`). The setting keeps its name and reads minutes.
- `SubagentCapSettings` is gone: `Settings::subagents` is haest-core's
  `SubagentCaps`, with the same field names except `minutes: u64` -> `time:
  Duration` (the setting still reads minutes), and
  `settings.subagent_caps()` -> `settings.subagents`.
- `Settings` gains `wind_down_at`, and `subagents` gains `budgets`: a
  literal adds them or ends in `..`.

#### haest-config

- `Loader::env`, `flags`, `standard` and `xdg_dirs` take pairs by value:
  `Loader::standard(defaults, &env, &flags)` -> `Loader::standard(defaults,
  env, flags)` (a `&HashMap` still goes in; a `&Vec` of pairs as
  `.iter().cloned()`).
- `Loaded::keys` is a `Keys` (was `HashMap<String, String>`):
  `loaded.keys["K"]` -> `loaded.keys.get("K")`. `Loaded` is
  `#[non_exhaustive]`: a pattern names its fields then `..`.
- `ConfigError::Invalid { at, why }` -> `Invalid { at, key, why }`, and an
  unknown setting is its own `ConfigError::UnknownSetting { at, key }`, so a
  settings screen can point at the setting.
- `Config` gains `event_ring`, `stdio`, `control_socket`, `control_dir`,
  `broker_url` and `broker_access`: a literal ends in `..`.
- Now `#[non_exhaustive]`: `ConfigError`, `SetError`, `Kind`, `Source`,
  `Scope`, `EnvPassthrough`.

#### haest-runtime

- The assembly is the runtime's own: `RuntimeParent`, `WrappedTools`,
  `MainTools`, `RuntimePrompt`, `AgentPrompt`, `InboxSender`, `NoImageKey`,
  `own_tools`, `image_options`, `instruction_options`, `skill_options`,
  `workspace_for`, `jobs_for`, `connect_mcp`, `mods_for`, `inbox` and
  `session_usd` are private. Call `build` and read the parts on the
  `Runtime` (`mods_for(..)` -> `rt.mods()`); a host that owns some parts
  builds its own `AgentDeps`.
- `build(inputs, Arc::new(ui), prompter, opts)` -> `build(inputs, ui,
  prompter, opts)`, and `Runtime<U>` needs a sized `U`; a host that keeps
  its UI too hands in an `Arc` of it.
- `Runtime` keeps its fields private: `rt.hooks.flush()` ->
  `rt.hooks().flush()`, `rt.jobs.clone()` -> `rt.jobs().cloned()`,
  `rt.gate.revoke(t)` -> `rt.gate().revoke(t)`, `*rt.skills.lock().unwrap()
  = found` -> `rt.skills().replace(found)`, `rt.inbox` -> `rt.inbox_mut()`.
  Its services are handles: `Arc<RuntimeHooks>`, `Arc<McpHub>`,
  `Arc<SubagentHub>`, `Arc<JobHub>`, `Arc<TaskBoard>`, `Arc<Mods>` -> the
  value.
- `RuntimeInputs` keeps its fields private: `RuntimeInputs { settings,
  world, .. }` -> `RuntimeInputs::new(settings, world)`, `inputs.keys =
  Arc::new(k)` -> `.with_keys(k)`, likewise `with_http`, `with_mcp_servers`,
  `with_providers`, `with_passed_env`, `with_routing(scopes)` and
  `with_world`; `keys()` is a `KeySourceRef`, `http()` an `HttpClientRef`. A
  result of the facade's `runtime_inputs` is changed the same way.
- `World::Disk { child_env }` -> `World::disk(child_env)`,
  `World::Fs(Arc::new(fs))` -> `World::files(fs)`; `World::fs()` returns
  `&FsRef`; `world.child_env(&ChildEnv::default()).is_some()` ->
  `world.starts_processes()`, `world.child_env(&passed)` ->
  `world.child_env().map(|e| e.overlaid(&passed))`.
- `RuntimeHooks` keeps its fields private (`hooks.settings` ->
  `hooks.settings()`); `hooks.ui` and `hooks.catalog` are gone
  (`Catalog::builtin()`), and `new`, `store`, `remedies`, `window` and
  `compaction_for` are private. `hooks.compact_now(&mut agent, &cancel,
  false)` -> `rt.compact(&cancel)`, `hooks.append(record)` ->
  `hooks.append(&record)`.
- `SessionError` -> `SessionFileError` and `BuildError::Session(..)` ->
  `BuildError::SessionFile(..)` (haest-session has a `SessionError` of its
  own); `Runtime::clear` returns it.
- `BuildOptions { resume, model_spec_given: true, effort_given: false }` ->
  `BuildOptions { resume, on_resume: OnResume { model: Prefer::Settings,
  effort: Prefer::Saved } }`.
- `WorkspaceError::Sandbox` holds an `OpenSandboxError` (was `io::Error`;
  `e.kind()` still works). `SessionInfo::cwd` is a `PathBuf` (was `String`).
- `InboxQueue::wait()` returns whether anything can still arrive:
  `q.wait().await;` -> `if !q.wait().await { .. }`.
- Now `#[non_exhaustive]`: `BuildError`, `SessionFileError`,
  `WorkspaceError`, `ShutDown`, `SessionInfo`, `Resume`.

#### haest-ts

- `StripError` is `#[non_exhaustive]`.

#### haest-issues 0.2.0 (versioned on its own)

- `CardTracker`'s and `GithubTracker`'s methods are their `Tracker` impl's:
  `use haest_issues::Tracker;` to call them.
- `issue_tools(Arc::new(t))` -> `issue_tools(t)`,
  `issue_tools_named(Arc::new(t), "Card")` -> `issue_tools_named("Card",
  t)`; both return `Tools`.
- `CardTracker::new(Arc::new(fs), dir)` -> `CardTracker::new(dir, fs)`, and
  `Arc<CardTracker>` -> `CardTracker` (clones share one write lock).
- `TrackerInfo` is `#[non_exhaustive]`: `TrackerInfo { name, id_hint,
  statuses, .. }` -> `TrackerInfo::new(name, id_hint, statuses)`
  (`with_open_statuses`, `with_priorities`, `with_relations`).
- Now `#[non_exhaustive]`: `TrackerError`, `Relation`.

#### Behaviour a host must act on

- `compaction::compact` books each summary call on the agent's ledger as it
  comes back: delete a host's own `ledger.charge(&res.usage)` after it, or
  the calls count twice.
- A providers.json entry with a key it does not have (`baseUrl`,
  `_comment`), or a `baseURL`, `apiKey` or `apiKeyEnv` that is not a string
  (`null` included), fails when its provider is resolved
  (`EntryProblem::UnknownKeys`, `NotAString`), and nothing is sent.
- A configured URL (a provider's base URL, an MCP server's URL,
  GenerateImage's base URL, a GitHub API root, `broker_url`) with an `@`
  after its host, or with no host, is refused before anything connects.
  Percent-encode the password (`/` as `%2F`, `@` as `%40`).
- A resume of a session another run holds fails with
  `SessionFileError::InUse`. A run holds its session through `<id>.lock`
  beside the session file, which the system releases with the process.
- `GithubTracker` acts only on issues in its own repository: another
  repository's id is `Invalid`, and a search is plain words in this
  repository.
- `haest --json`: every line is in the wire's envelope (`v`, `sid`, `seq`,
  `ts`, `path`) with its old fields beside it; a subagent's life comes as
  `subagent_started`, its events and `subagent_stopped` under `["main",
  "<id>"]`, in place of `notice` lines with its name.
- A tool flag the model sends as `"yes"` or `1` is an input error the model
  reads (was a silent false); `"True"` and `"FALSE"` read as the flag.
- A foreground subagent spawn needs a tokio runtime, as a background one
  did.
- An apply, and Edit, Write and GenerateImage in the real workspace, write
  over a file by renaming a new one onto it (they wrote in place). The file
  keeps its mode, owner and group, not its extended attributes or ACLs, and
  a process that has the old file open keeps the old one. A file whose owner
  or group the run may not give (another user's, a group the run is not in)
  is not written: the write fails and the file stays as it was. A
  hard-linked file, a symlink, a FIFO and a device are still written in
  place.
- On a disk that reads two names as one, an apply holds a rename by case or
  Unicode form alone (`mv README.md readme.md`) as a conflict: make it on
  disk by hand. The change list shows it as no conflict until an apply skips
  it.
- The `haest` command asks for approval only where the question can be seen:
  stdin and stderr must be terminals (with `--json`, stdout must not be a
  regular file); otherwise an ask is refused at once.

### Added

- Sessions (facade features `wire`, `session`, `transport`,
  `transport-stdio`, `transport-unix`, `transport-broker`, none in
  `default`): haest-wire's `Envelope`, `Outbound`, `Inbound`, `Ring` and
  `LineDecoder`; haest-session's `Hub`, `start` and `SessionHandle` (one
  turn at a time, input mid-turn steered in, catch-up with gaps), the
  `Backend` and `Driven` seams, and `SessionPrompter` for approval asks over
  the session; haest-transport's `serve`, `Stdio`, `UnixSocket` (with
  `running_sessions` and `connect_session`) and `Broker`. With `runtime`,
  `impl Driven for Runtime` and `HubUi`. Examples `wire`, `session`,
  `stdio`, `control_socket`, `broker`.
- The `haest` command: `--stdio` (`HAEST_STDIO`), `control_socket = "watch"
  | "command"` and `control_dir`, `haest ctl` (`list`, `inspect`, `events`,
  `send`, `interrupt`), `broker_url` and `broker_access` with the token in
  `HAEST_BROKER_TOKEN`, and `event_ring` (1000). The control and broker
  settings come only from the user's own file, a variable or a flag, never
  from a project's file.
- Durable runs: `Agent::run_durable(&key, input, sink)` over a
  `run::RunStore` (`SharedDeps::with_run_store`, `run::MemoryRunStore`): a
  finished run returns its stored result, an unfinished one resumes.
  `Tool::on_resume` (`Rerun`, `Report`, `Lookup`), `ToolContext::attempt`
  and `effect_key`, `AgentHooks::before_effects`. Example `durable_run`.
- A subagent hub that runs a host's own members:
  `SubagentParent::start_member`, `Member`, `MemberRun`, `MemberStart`,
  `MemberEnd`, `MemberCaps`, `Ending`, `Spend`; messages from the person
  (`AgentMessage`, `Sender::Person`, `SubagentEvent::Message`),
  `Inbox::submit_answer`, `SubagentHub::idle` and `settled`,
  `SubagentParent::subagent_note`.
- Subagent budgets (`subagent_budgets`, `SubagentCaps::budgets`): the Agent
  tool takes a `budget {usd, minutes}` (`SubagentBudget`) that only tightens
  the caps, held on the ledger while the member runs
  (`AgentError::OverBudget`, `OverTime`).
- Ledger holds: `Ledger::reserve`, `available` and `held`, `ledger::Hold`
  (gives its USD back when dropped) and `NotAvailable`.
- Thresholds (`threshold`): a `Meter` crossing a `Mark` fires an `Action`
  (remind the model, warn the human, wind down, compact, stop). The guard's
  nudge, the agent-turn gate's nudge, the ledger's warning and compaction
  are default thresholds with their old numbers.
  `SharedDeps::with_thresholds`, `Ledger::set_thresholds`,
  `AgentTurnGate::with_thresholds`, `AgentHooks::on_warning` (the runtime
  passes it to `Ui::warn`). Example `threshold`.
- Wind-down (`wind_down_at`, `HAEST_WIND_DOWN_AT`, a share from 0 to 1, 0 =
  off): past the mark, a tool that starts new work refuses and the model is
  told to conclude. `WindDown::at`, `Thresholds::wind_down`,
  `ToolContext::wind_down()`, `AgentError::WindingDown`. Example
  `wind_down`.
- `ToolContext::turn_time_left()`, and `remedy::Limit::{SubagentSteps,
  SubagentTime, SubagentUsd}` with `Limit::setting()`.
- Plug-point handles named after their trait (`ToolRef`, `FsRef`,
  `WorkspaceRef`, `ProviderRef`, `HttpClientRef`, ...), built from the
  value, an `Arc`, an `Arc<dyn Trait>` or a `Box<dyn Trait>`;
  `SharedDeps::with_host` fills the hooks, services, facts, caps and clock
  slots with one value. `SystemPrompt` is implemented for `&'static str` and
  closures.
- For tool and provider authors: `ToolWrapper`, `ToolOverride`,
  `ToolError::message` and `map_message`, `tool::input`, `req_num`,
  `opt_count`, `ExecResult::ok` and `failed`, `answer_stream` with
  `provider::Deltas`, `ResolvedModel::complete` and `complete_streaming`; a
  `ProviderRef` and a `ResolvedModel` are each a `ModelResolver`.
- `Tools::get`, `contains`, `remove` and `with_all`; `skills::Skills` (a
  skill list a rescan replaces); `ledger::NoLedgerHooks`, with default
  bodies for `LedgerHooks`, `Clock::now_ms` and `TurnCapsSource::turn_caps`;
  `newest::Newest<T>`.
- `Fs::try_lock` and `FsLock`, `Fs::write_whole` (a write that replaces a
  file whole or not at all).
- `CompactionOptions::new(window)`, `compaction::COMPACT_SHARE` and
  `KEEP_RECENT`, `threshold::WARN_SHARE`.
- haest-http: `Request::with_body`, `Response::with_headers`,
  `redacted_url`, `check_endpoint_url`; `Method` implements `Display` and
  `FromStr`; feature `http` converts to and from the `http` crate.
- haest-providers: `ProviderRegistry::with_provider` (a host's own provider
  under `name:<model>`) and `with_custom_provider`;
  `CustomProviderConfig::openai` and `anthropic`, and `Default` for
  `CustomProviderConfig` and `Dialect` (`OpenAi`); inherent `resolve`, `id`
  and `stream`. The facade's `testing` feature adds `FakeHttp`, `chat_sse`
  and `typed_sse`.
- haest-tools: `BuiltinTool`, a public `SkillTool`, `NewJob`, `JobOutput`,
  `JobState`. haest-workspace: `SandboxWorkspace::with_commands`.
  haest-mods: `ModOptions::with_mod`, `with_approval` and `with_plan`,
  `ModUi::warn`. haest-config: `Keys`, `Kind::Url`.
- haest-runtime: `RuntimeInputs::with_mod` (a host's own native mod) and
  `with_models` (the host's own `ModelResolver` in place of the built-in
  providers).
- The facade re-exports `CancellationToken` and `serde_json`, and the
  prelude adds `CancellationToken`, `Value`, `json!` and `BoxError`, so `use
  haest::prelude::*;` is the only import an `impl Tool`, `impl Provider` or
  `impl AgentHooks` needs.
- Every public type implements `Debug`, and none shows a key, a token, a
  header's value or a variable's value. Every `with_*` setter,
  `TurnOutcome`, `Hold`, haest-transport's `Attached` and haest-session's
  `Hold` are `#[must_use]`, so a dropped result warns.

### Fixed

Security:

- An approval shows the human the whole command (the mod cut it at 200
  characters), the `haest` command escapes control, bidi and zero-width
  characters in everything it prints from the model, a tool, a server or a
  peer, and it takes as the answer only what is typed after the question is
  on the screen.
- Debug output and errors show no credential: URLs lose their userinfo,
  query values and fragment, API keys and header and variable values show as
  `<redacted>`, and an MCP server's arguments as a count.
- A configured URL whose password holds an unescaped `/`, `?`, `#` or `@`,
  or that has no host (an empty variable), no longer sends its key to
  another host.
- A providers.json entry with a misspelt key or a `null` `baseURL` no longer
  sends the entry's key and the conversation to OpenAI's or Anthropic's own
  API.
- `GithubTracker` no longer reads, changes or deletes issues in other
  repositories with the host's token, follows a moved issue's redirect, or
  widens a search with `repo:`.
- A file or directory the sandbox moved or copied keeps its mode when
  applied (a 0600 key no longer lands 0644).
- On a disk that reads two names as one (macOS's default, exFAT), an apply
  no longer writes into the disk's other name or deletes the human's file
  under it: before each change it checks each name on the way with
  `read_dir` and `lstat`, and holds what it cannot place as a conflict. The
  sandbox reads the project as the system spells it, as bash does.
- An apply no longer deletes a file it moved where the move's write did not
  land (`mv src.md locked/` into a directory the disk will not write, or
  onto a conflict): it writes first, takes away last, and holds a delete or
  an overwrite as a conflict while a write that did not land carries its
  content.

Workspace and apply:

- The real workspace's timeout, interrupt or drop can no longer kill an
  unrelated process that reused bash's pid.
- An apply writes each file whole or not at all: a full disk or a kill
  leaves the human's version. Edit, Write and GenerateImage in the real
  workspace do the same (`Fs::write_whole`), and a write an NFS server
  refuses at close is reported.
- An apply never deletes a file the human saved after the sandbox edited it
  and removed its directory (it is a conflict), and an apply dropped partway
  keeps every unwritten change listed.
- After an apply, the sandbox sees the human's later edits, deletes and new
  files, and a change made while an apply runs waits for it.
- The sandbox keeps what it makes under a directory it removed and made
  again, and lists and applies the old files there.
- In the sandbox, `>>` and `tee -a` make a missing file, `mv a ./a` keeps
  the file, `mkdir -p notes/x` beside a file `notes` fails, and `mv a b`
  gives `b` the mode of `a`, as in bash.
- A mode the sandbox sets is listed and applied (execute bits only, to who
  may read the file), and `OverlayChanges::diff` shows a `Mode` line.
- GenerateImage writes over a file only at the path the model named;
  otherwise it picks a free `<stem>-<n>.<ext>`.
- `RealWorkspace` keeps at most 64 MiB of each output stream and stops
  reading a call's pipes once the call returns.
- `SandboxWorkspace` no longer panics on a `Duration::MAX` timeout, opens a
  relative directory as one absolute path, and ends a dropped call's task.
- `MemFs::rename` refuses what rename(2) refuses (a directory onto a file, a
  file onto a directory, onto a directory that is not empty) and then moves
  nothing. It overwrote and merged, so `mv` in a sandbox over a `MemFs`
  could lose files.

Sessions and turns:

- A resume after a torn last line or a failed append keeps the next record,
  and replay drops a tool result that answers no call.
- Two runs no longer write one session file (see Behaviour a host must act
  on).
- A turn after a dropped `Agent::run` answers the tool calls left without a
  result as interrupted, so the next request is accepted;
  `compaction::compact` does the same.
- The runtime waits for the session file before a tool with side effects
  starts (`before_effects`), so a crash cannot lose a call whose effect
  happened.
- A request over `max_request_tokens` no longer emits
  `LoopEvent::ModelStart`.

Providers and costs:

- The stream parser looks at each byte once, and a line or event past 16 MiB
  ends the message with `StopReason::Error`.
- A base URL with a query (a gateway key, Azure's `api-version`) gets the
  endpoint path before the query, for the providers and GenerateImage.
- `AnthropicProvider` keeps the thinking budget below `max_tokens` and reads
  `max_tokens: 0` as the default.
- A negative or non-finite cost is no price anywhere haest adds costs up
  (the ledger, `Usage`, the Code tool, GenerateImage, a server's
  `usage.cost`), so it can no longer lift or switch off a USD cap.
- Token counts and ids from outside stop at `u64::MAX` instead of panicking.
- `ProviderRegistry::resolve` asks the key source with nothing locked, so a
  slow key source no longer blocks other resolves.
- `GithubTracker` sends GraphQL to the right URL for an Enterprise root with
  a trailing CR, a space or upper case.

Concurrency:

- Ledger hooks, remedies and thresholds run with the ledger unlocked, so one
  that reads the ledger no longer hangs the turn, and a panic in host code
  no longer poisons the ledger or an agent's thresholds.
- The task board, the job hub and the subagent hub hand their state to hooks
  in change order, one call at a time.
- A dropped or panicking spawn gives back its `max_concurrent` place, and a
  stopped subagent counts until its turn has ended.
- A job never stays running after a host's `JobEvents` handler panics.

Other:

- A subagent stopped at its own cap gets a remedy naming the `subagent_*`
  setting.
- A huge `context_window` no longer overflows the default turn caps.
- A host that overrides a built-in tool by name no longer sends the model
  two tools of that name.
- `ModTools` over deferred tools lets the model call a deferred tool by
  name.
- An MCP tool's result is read through rmcp's own types: a resource link
  shows the model its URI, and structured content of `false`, `0` or `""`
  shows as JSON.
- haest-ts parses only `.tsx` files as TSX.
- The caps settings are listed under "Caps" again.
- `HttpError::Timeout` shows sub-second waits.
- The `haest` command: Ctrl+C stops a slash command (`-p` exits 130), a
  model it cannot use says what to do instead of always "Set its key", and
  `/budget tokens 0.5` is refused (it was cut to 0, which removed the cap).

### Removed

Each has its replacement under Breaking changes, or none:

- haest-core: `Usage::add`, `TurnOutcome::with_error`, `MemFs::with_files`,
  `ChildEnv::with`, `TaskBoard::with_clock`, `DiskSkills`,
  `Ledger::with_remedies`, `JsonlSessionFile::with_error_handler`,
  `SessionRecord::header`, `Fs::mkdir`, `impl ToolSource for Vec<Arc<dyn
  Tool>>`.
- haest-providers: `RegistryOptions`, the public `routing` module,
  `CustomProviderConfig::resolved_key`, `FakeReply::header`.
- haest-settings: `SubagentCapSettings`, `Settings::subagent_caps`.
- haest-tools: `agent_tools_with`, `SubagentHub::answers_due`,
  `builtin_word`, `skill_tool`, `SkillToolOptions::over`,
  `JobHub::with_events`; with no replacement, the Image API helpers
  `call_image_api`, `sniff_image_type`, `ImageCatalog`, `ImageError`,
  `ImageReply`, `ModelSettings` and `SettingSpec`.
- haest-workspace: `RealWorkspace::with_fs`,
  `SandboxWorkspace::overlay_changes`. haest-code: `NativeFn`,
  `NativeFuture`. haest-mods: `Mods::add`, `PlanListener`,
  `ApprovalGate::with_lines`. haest-mcp: `StdioTransport::with_env`.
- haest-runtime: `SessionError` (now `SessionFileError`), the assembly
  pieces listed under Breaking changes, `RuntimeHooks::ui`, `catalog` and
  `compact_now`.

## 0.2.0 (2026-11-17)

A breaking release that settles haest's names and seams before anyone else
builds on them. Every public item was reviewed: one word per concept, one
path per item, typed errors everywhere, and the HTTP client is a plug point.
Read "Upgrading" first; the per-crate sections list every change.

### Upgrading

1. Depend on `haest = "0.2"`.
2. `use haest::prelude::*;` in place of `use haest::*;`. The prelude holds
   the key types, every type their traits name, and `async_trait`.
3. Core's modules moved under `haest::core`: `haest::fs` is
   `haest::core::fs`, `haest::session` is `haest::core::session`, and so on.
   `haest::workspace` is always the haest-workspace crate.
4. "Cap" is the one word for a maximum that stops something: `limits` ->
   `caps`, `TurnLimits` -> `TurnCaps`, `LedgerCaps` -> `ConversationCaps`,
   and every cap type lives in `haest::core::caps`.
5. `model_spec` is the `provider:model` spec in every Rust name
   (`Settings::model_spec`, `Runtime::set_model_spec`, ...); `model` is a
   provider's own model id.
6. `AgentDeps` keeps an agent's own parts (`tools`, `system_prompt`); what
   the agents of one conversation share moved to `AgentDeps::shared`
   (`SharedDeps`): `deps.hooks` -> `deps.shared.hooks`.
7. Facts about a model and the clock left `AgentHooks`: `input_modalities`
   and `reasoning` -> `ModelFacts` (`SharedDeps::facts`), `now_ms` ->
   `Clock` (`SharedDeps::clock`), `limits` -> `TurnCapsSource`
   (`SharedDeps::turn_caps`).
8. A host's HTTP client implements `haest::http::HttpClient` (one `send`)
   in place of `haest_providers::Transport`.
9. No public function returns `Result<_, String>` any more. Show any haest
   error with `haest::core::error::report(&e)`, which prints its causes.

### Security

- The shared HTTP client (model calls, GenerateImage, the GitHub tracker)
  followed up to 10 redirects to any origin, and reqwest drops only
  `Authorization`, `Cookie` and `Proxy-Authorization` on the way:
  Anthropic's `x-api-key`, a providers.json entry's `headers` and, on a 307
  or 308, the whole prompt went to the redirect target. It now follows only
  a 307 or 308 to the first request's origin, at most 10; any other redirect
  comes back as the answer. A 301, 302 or 303 is no longer followed even
  within the origin (it turned a POST into a body-less GET).
- The net guard's IPv6 check was a blocklist with holes (site-local,
  IPv4-translated, Teredo, documentation and discard-only addresses all
  passed). IPv6 is now an allowlist: `2000::/3`, less `2001::/23`,
  `2001:db8::/32`, `2002::/16` and `3fff::/20`.
- The IPv4 blocklist missed the documentation ranges `192.0.2.0/24`,
  `198.51.100.0/24` and `203.0.113.0/24`. It now covers every range IANA
  marks not globally reachable, plus multicast.
- WebFetch's DNS-rebinding defence moved into its client: every name is
  resolved through the guard's own resolver when the client connects, a
  name with any blocked address is refused, and no redirect is followed by
  the client. What it connects to is what was checked.
- A host that configured its own reqwest client panicked for want of a TLS
  crypto provider. haest-http builds every client (`build_reqwest`,
  `ReqwestClient::configured`) and installs ring first when none is set.

### Bug fixes

- A resumed conversation's deferred tools stay loaded: a tool the model had
  loaded before a restart needed a new ToolSearch in `deferred_tools = grow`.
- The loop drops tool calls from a failed or aborted answer before it enters
  history; a call left there with no result failed the next request.
- `SubagentHub` gave every agent's Agent tool haest's default options and
  ignored `SpawnInput::subagent_type`. New `SubagentParent::agent_tool_options`
  and `SubagentParent::subagent_tools(subagent_type)` (both with defaults)
  carry a host's kinds of subagent.
- The sandbox mounted every skill dir read-only, the project's own included,
  so a project skill could not be created or edited. A skill dir inside the
  cwd is left to the overlay (editable, a change to review).
- `SandboxMounts` mounts nest as on a real mount table: a path belongs to
  the deepest mount holding it. A mount inside or around another was left
  out.
- `Fs::chmod` on the sandbox's files did nothing, so a mode set through a
  writable real mount never reached the disk.
- `js` in the sandbox shell dropped what was piped into it. The script has
  it as `process.stdin` and as `/dev/stdin`.
- `js` took `.tsx` files as TypeScript and failed with a bare syntax error
  on JSX. A JSX file (`.tsx`, `.mtsx`, `.ctsx`, `.jsx`) is refused up front.
- An ALWAYS approval could not be taken back once the gate became the
  host's `ModUi`. `Runtime::gate` and `ApprovalGate::revoke` do it.
- `split_frontmatter` closed the head on any line starting with `---`
  (`---foo` leaked into the body) and read an empty head as no frontmatter.
  A fence is now a line that is `---` plus trailing blanks, the opening one
  included, so `--- ` and a CRLF `---\r\n` open a head too.
- `slug` cut before trimming, so a cut on a dash left one at the end.
- `ensure_dir` returned Ok when a file sat at the path; the next write under
  it failed. It returns `NotADirectory`.
- `nearest_accepted_effort(Off, ..)` sent `low` to an API that lists none of
  haest's levels and refuses it; it sends no level.
- `media_type_from_name("png")` read the whole name as the extension, and
  `application/pdfx` counted as a PDF.
- `IssueFilter::default()` had `limit: 0`, so a list with the default filter
  was always empty.
- `ProviderRegistry::names()` listed a providers.json entry named like a
  built-in twice.
- An unknown `profile` listed `claude` twice when a config file added a
  `[profiles.claude]` table.
- `Resolved::source("env")` was always `Source::Default`; it is the last
  layer that passed a variable.
- An error's cause was printed twice ("... is not valid JSON: <serde>:
  <serde>") by `ProvidersFileError`, `EntryProblem` and `McpConfigError`.
  Their own text is their own words; `report` adds the causes once.
- GenerateImage built a new reqwest client (TLS setup, a fresh pool) for
  every request. An Image API answer past 64 MiB is refused.
- `GithubTracker::new` could panic building its client, and built one that
  `with_http` then threw away.
- The budget line read "0 unpriced tokens of no cap", and the 80% warning
  repeated the whole line. An uncapped measure reads "(no cap)", and the
  warning names only the cap it crossed.

### Behaviour changes

- A custom providers.json `"type": "anthropic"` entry is its own provider:
  its messages carry the entry's name, and signed thinking replays only to
  the provider that wrote it. A conversation saved before 0.2.0 with such an
  entry carries `anthropic`, so that entry drops its old thinking instead of
  sending it.
- A providers.json entry with a `type` other than `openai` or `anthropic`
  is refused (a typo was sent as Chat Completions), and so is an entry, or a
  file, that is not a JSON object. A `pricing` row is read through
  `ModelPricing`'s serde: a `cacheWrite` that is not a number is refused.
- haest-core, haest-tools and haest-workspace no longer name a CLI command
  or a `HAEST_*` variable in their text. The host adds its remedies
  (`haest::core::remedy`); the `haest` command's messages read as before.
- An MCP tool ending `__send_message` or `__list_conversations` defers like
  any other unless the host names it.
- With both instruction sources on, haest reads `~/.claude/CLAUDE.md` and
  `~/.agents/AGENTS.md` only.
- A model call's error for a dead connection or a broken body carries its
  causes behind a short lead, the same for every client.
- The wait for a model's status (ten minutes) holds for every client, a
  host's included, and a try that runs out is retried.
- `Runtime::run` flushes the session file when the turn ends.
- A stdio MCP server started by a bare command with no `PATH` handed in
  fails saying so, and how to hand one in.
- A guest calling a VM function the spec does not answer reads "no native
  function NAME".

### haest (the facade)

- Core's modules are under `haest::core` (`haest::fs` -> `haest::core::fs`);
  the key types stay at the root. `haest::workspace` is the haest-workspace
  crate; core's workspace module is `haest::core::workspace`.
- New `haest::prelude`. `haest_core::prelude` is the same list.
- New feature `http` (on with `providers` and `tools`) and `haest::http`.
- Feature `settings` no longer turns on `tools`.
- New `haest::runtime_inputs(loaded)` (features `config` + `runtime`): a
  loaded config as the runtime's inputs.
- `JsonMap` is at the root.
- The example `brain` is `notebook`: `cargo run -p haest --example notebook`.

### haest-core

Paths:

- `limits` -> `caps`: `TurnLimits` -> `TurnCaps`, `SubagentCaps` stays.
  `ledger::{LedgerCaps, LedgerCap, CapOverrides}` ->
  `caps::{ConversationCaps, ConversationCap, ConversationCapOverrides}`.
- Private modules: `tool_batch`, `tool_exec`, `guard`, `request_prefix`,
  `effort`, `pricing`, `panics`, `expand`. `effort::nearest_accepted_effort`
  and `pricing::book_priced_cost` -> `provider::{..}` (for a provider of a
  host's own). `tool_exec::MAX_TOOL_OUTPUT` -> `tool::MAX_TOOL_OUTPUT`.
- `__serde` -> `__private::serde`. `__private` is `doc(hidden)` and outside
  semver.
- `media::{DEFAULT_IMAGE_MODEL, DEFAULT_IMAGE_MODELS}` and
  `tool::FILE_TOOLS` -> haest-tools' root. `handed::{OPENROUTER_URL,
  openrouter_base_url}` -> hidden (a host sets the `OPENROUTER_BASE_URL` key).
- New modules: `error` (`report`, `BoxError`), `remedy` (`Limit`,
  `Remedies`), `frontmatter` (`split_frontmatter`, `block_end`,
  `inline_list`, `unquote`), `prelude`. New `tool::slug`.
- Now crate-private: `TurnGuard`, `tool_batches`, `run_tool_batches`,
  `RequestPrefix`, `build_request_prefix`, `error_assistant`, `fold_spend`,
  `tool_result_message`, `estimate_request_tokens`, `request_too_big`,
  `cut_index`, `media::{fit_media, fit_for_model, messages_for_estimate,
  user_message, media_kind_of}`, `Agent::request_prefix`, `Agent::sendable`.

The agent:

- `Agent`'s state is private: `messages` -> `history()` /
  `replace_history(..)`, `model_spec` -> `model_spec()` /
  `set_model_spec(..)`, `effort` -> `effort()` / `set_effort(..)`.
- `AgentOptions::model` -> `AgentOptions::model_spec`.
- `AgentDeps::{models, cwd, workspace, spill_dir, hooks, ledger,
  web_search}` -> `AgentDeps::shared: SharedDeps`, which also holds the new
  `facts`, `clock`, `turn_caps` and `remedies`. `AgentDeps::new` is
  unchanged; new `SharedDeps::new(models, cwd, workspace)`.
- `AgentHooks::limits(spec)` -> `TurnCapsSource::turn_caps` on
  `SharedDeps::turn_caps`: a `TurnCaps` is a source, and so is a closure
  `Fn(&str) -> Option<TurnCaps>`.
- `AgentHooks::{input_modalities, reasoning}` -> trait `ModelFacts` on
  `SharedDeps::facts` (default `NoFacts`).
- `AgentHooks::now_ms` -> trait `Clock` on `SharedDeps::clock` (default
  `WallClock`; any `Fn() -> u64` is a clock). `TaskBoard::with_clock` takes
  `impl Clock`.
- `AgentHooks::before_model_call` returns `Result<(), BoxError>`.
- `TurnEnd` (the struct `Agent::run` returns) -> `TurnOutcome`.
- `impl Default for AgentControl` is gone: take one from `Agent::control()`.
- `LoopEvent` derives `Deserialize`, so a Rust program reads `--json` lines
  back.

Caps and the ledger:

- `TurnCaps::max_turn_ms: u64` -> `max_turn_time: Duration`;
  `SubagentCaps::minutes: u64` -> `time: Duration`. `TurnCaps` no longer
  derives serde.
- `billed_tokens(u)` -> `u.context_tokens()`.
- `Ledger::usd` / `unpriced_tokens` (fields) -> methods.
- New `Ledger::with_remedies`: the stop and the warning end with the host's
  remedy.

Errors (each was a `String`):

- `ModelResolver::resolve` and `provider::parse_model_spec` return
  `ModelError`: `BadSpec`, `UnknownProvider`, `MissingKey`,
  `Unavailable { provider, source }`.
- `CompactionError::Model` holds a `ModelError`.
- `media::media_from_bytes` returns `MediaError` (`NotMedia`, `TooBig`).
- `task_board::TaskError` is an enum (`UnknownId`, `BlocksItself`);
  `session::InvalidSessionId` is `{ id }`.
- `word_enum!`'s `FromStr::Err` is `words::UnknownWord { what, word,
  expected }`; `WordSet::from_words` returns it; `word_set!` takes a label:
  `word_set! { pub Name ("label") { .. } }`.
- `StopReason`, `InputModality`, `OpenRouterEffort`, `SummaryPath`,
  `ChangeKind`, `ApplyFailureCode` and `SkillSource` are `word_enum!`s.
- New `testing::assert_causes_said_once(&e)`, for a test of a host's own
  errors.

Names:

- `tool::{ToolHost, NoHost}` -> `ToolServices`, `NoServices`;
  `ToolContext::host` -> `services`; `ToolServices::log` -> `debug`.
- `skills::SkillOpts` -> `SkillOptions`, `context::InstructionOpts` ->
  `InstructionOptions`; their `config_dir` -> `claude_dir` (no longer
  optional), as in `SkillScanRoots` and `read_installed_plugins`.
- `skills::skill_scan_roots(fs, &opts)` -> `SkillScanRoots::find(fs, &opts)`;
  `skills::scan_roots(&roots)` -> `roots.dirs()`; `SkillScanRoots` holds
  `{ options, plugins }`.
- `task_board::{HaestTask, HaestTaskStatus}` -> `Task`, `TaskStatus`.
- `compaction::CompactionConfig` -> `CompactionOptions`;
  `provider::WebSearchConfig` -> `WebSearchOptions`.
- `context::PromptInputs::model` -> `model_spec`; new
  `PromptInputs::tool_guide` (haest-tools writes it).
- `session::ReplayedSession::model` -> `model_spec`,
  `SessionRecord::Config { model }` -> `{ model_spec }` (the file's key is
  still `"model"`). `session::session_path` -> `session_file(&sessions_dir(..), id)`.
- `deferred_tools::DEFAULT_ALWAYS_LOADED` is gone (no MCP tool stays loaded
  unless the host names it). `DeferredTools::new` takes any `ToolSource`;
  `deferral_tools`, `ToolDeferral::advertise` and `callable` are private.
- `ChangeSet::apply` returns an `ApplyReport` (each change's failure is in
  it), not `io::Result`.

### haest-http (new)

The HTTP seam: `HttpClient` (one `send(Request)`), `Request`, `Response`,
`Body`, `Method`, `HttpError`, `BoxError`, and the default `ReqwestClient`,
built on its first request and shared by the process. `reqwest_builder()`
and `build_reqwest()` are the one place haest builds a reqwest client. It
re-exports `async_trait`, `Bytes` and `reqwest`; a breaking release of
reqwest is a breaking release of haest. WebFetch sends through a guarded
client of its own and an MCP server's streamable HTTP through rmcp's,
whatever client a host hands in.

### haest-providers

- `Transport` -> `http::HttpClient`: `post(req, cancel)` -> `send(req)`
  (cancelling is dropping the future). `{HttpRequest, HttpResponse,
  ByteStream, TransportError}` -> `http::{Request, Response, Body,
  HttpError}`. `ReqwestTransport` -> `http::ReqwestClient`;
  `with_client(c)` -> `ReqwestClient::configured(|builder| ..)`.
- `RegistryOptions.transport` -> `RegistryOptions.http`; the default builds
  no client until the first request. New `RegistryOptions::headers_timeout`
  and `with_headers_timeout` on each provider (default ten minutes).
- The providers take `Arc<dyn HttpClient>`. `testing::FakeTransport` ->
  `testing::FakeHttp`.
- `CompatOptions::new(id, flavor, api_key)` -> `CompatOptions::new(id,
  api_key)` with `flavor` a field (default `Generic`). New
  `AnthropicOptions::new(id, api_key)` and `ResponsesOptions::new(id,
  api_key)`; their `Default` is gone. New `AnthropicOptions::id`.
- `ProviderConfigError` is gone: a spec error is the `ModelError` itself, a
  missing key `ModelError::MissingKey`, a bad entry `ModelError::Unavailable`
  with an `EntryProblem` as its source. `ProviderRegistry::resolve_spec` ->
  `ModelResolver::resolve`.
- `load_custom_providers` returns `ProvidersFileError` (`Read`, `Parse`,
  `NotAnObject`). `CustomProviderConfig::from_json(name, v)` ->
  `from_json(v) -> Result<_, EntryProblem>`;
  `CustomProviderConfig::api_key(keys)` -> `resolved_key(keys)`.
- `RoutingEnv` -> `RoutingScopes` (also in `RuntimeInputs`, `Loaded`,
  `RegistryOptions`, `CompatOptions`). `routing::parse_routing` returns
  `serde_json::Error`. `resolve_provider_routing`, `ResolvedRouting`,
  `LayerScope`, `LayerLevel` and `is_empty_routing` are gone; the rest of
  the routing internals are crate-private. `RoutingPriority` and `Dialect`
  are `word_enum!`s.
- The modules `anthropic`, `compat`, `responses`, `catalog`, `registry` and
  `transport` are private; everything a host uses is at the root
  (`registry::Dialect` -> `Dialect`). The request-shaping functions are
  crate-private, and `CompatProvider::options()` is gone.

### haest-tools

- Every module is private; each item a host uses is at the root, once
  (`haest_tools::agents::AgentDirectory` -> `haest_tools::AgentDirectory`,
  `web_fetch::markdown_of` -> `markdown_of`, `net_guard::is_blocked` ->
  `is_blocked`).
- `agents::MAIN` -> `MAIN_AGENT`; `read::text_output` -> `read_text_output`.
  The `SubagentCaps` re-export is gone (`haest_core::caps::SubagentCaps`).
- `ImageTool` -> `GenerateImageTool`, `ImageToolOptions` ->
  `GenerateImageOptions`. `image::{ImageHttp, HttpReply, ReqwestImageHttp}`
  are gone: the options take an `Arc<dyn HttpClient>`. `call_image_api` and
  `ImageCatalog::model_params` take `&dyn HttpClient` and return
  `ImageError`. `image::settings` is crate-private except `ModelSettings`
  and `SettingSpec`.
- `WebFetchNet`'s fields are private: `WebFetchNet::new(resolve)` (and
  `Default`) is the guarded pair; `WebFetchNet::unguarded(resolve, http)`
  takes a client of the host's and gives up the connect-time check.
  `web_fetch::{HttpGet, HttpResponse, Body, ReqwestGet}` are gone.
- `assert_public_url` returns `Result<(), UrlRefused>`; `Resolve::resolve`
  returns `Result<_, BoxError>`.
- `SubagentHost` -> `SubagentParent`; its `deps()` returns `SharedDeps`.
  `AgentDirectory::spawn` and `deliver` return `AgentError` (`TooDeep`,
  `TooMany`, `UnknownAgent`, `Finished`, `Refused`).
  `AgentToolOptions::models` -> `model_description`;
  `SpawnInput::model` -> `model_spec`.
- `create_task_tools` -> `task_tools`, `create_skill_tool` -> `skill_tool`.
  `builtin_tools_where` returns `MissingOption`; `JobHub::start` returns
  `JobError`.
- New at the root: `DEFAULT_IMAGE_MODEL`, `DEFAULT_IMAGE_MODELS`,
  `FILE_TOOLS`, `tool_guide`, `touches_workspace`.
  New `AgentTurnGate::with_remedies`.
- Now private: `fs_walk`, `RunOutcome`, `BashOutputTool`, `KillShellTool`
  (made by `job_tools`), `exit_notice`, `host_port`.
- `http` re-exports haest-http.

### haest-workspace

- Unix only (macOS, Linux), said with a `compile_error!` on other targets.
- No bashkit type in the API: the `bashkit` re-export,
  `SandboxWorkspace::shell_fs()`, `BashkitFsOverHaest`, `HaestFsOverBashkit`,
  `OverlayChanges::new` and `OverlayChanges::recorder` are gone or
  crate-private.
- `SandboxMounts::writable(dir)` / `readable(dir)` -> `with_writable(dir)` /
  `with_readable(dir)`.
- `RealFs::new()` -> the unit value `RealFs`. `kill_group` is crate-private.
- New `SandboxWorkspace::with_remedies`.

### haest-code

- The modules `code`, `sandbox_js`, `vm` and `call_gate` are private; their
  items are at the root (`vm::VmSpec` -> `VmSpec`).
- `HostFn` -> `NativeFn`, `HostFuture` -> `NativeFuture` (its error is a
  `BoxError`), `VmSpec::host_fns` -> `native_fns`.
- `VmLimits` -> `VmCaps`, which implements `Default` (the Code tool's
  bounds); `run_in_vm` takes `caps`. `code::MEMORY_BYTES` is gone
  (`VM_MEMORY_BYTES`).
- `code_callable(t, extra)` / `code_tool_names(tools, extra)` ->
  `(t, allowed)` / `(tools, allowed)`: the host lists the file tools.
- `JsEnv` gains `stdin`. `js` strips TypeScript on the blocking pool.

### haest-mcp

- `McpTransport::{Stdio { .. }, Http { .. }}` ->
  `McpTransport::Stdio(StdioTransport)`, `McpTransport::Http(HttpTransport)`.
  `McpServerConfig::stdio(name, command)` / `http(name, url)` ->
  `McpServerConfig::new(name, McpTransport::stdio(command).with_args(..))`
  / `McpServerConfig::new(name, McpTransport::http(url).with_header(..))`.
- `McpFailure::error` is an `Arc<McpStartError>` (it was a `String`);
  `McpFailure` no longer derives `PartialEq`.
- Crate-private: `McpTool`, `mcp_kind`, `mcp_result_to_output`.
- The `rmcp` re-export stays; a breaking release of rmcp is a breaking
  release of haest.

### haest-mods

- `ModHost` -> `ModUi`: `notice` -> `info`, `log` -> `debug`.
  `ModEnv::host` -> `ui`, `ModEnv::notice` -> `info` (a mod file still calls
  `haest.notice`).
- `ModConfig` -> `ModOptions`. New `ModCaps` and `ModOptions::caps`
  (10 s slice, 128 MiB, 30 s load, as before) and `JsMod::load_with`.
- `JsMod::load` returns `ModLoadError`. `ModError` is gone: a `Mod` event
  returns `Result<_, BoxError>`.
- `ApprovalGate<P>` -> `ApprovalGate` (a clone is the same gate). New
  `ApprovalGate::with_lines(&self, f) -> impl ModUi` and `ModLine`.
  `ApprovalGate::prompter()` is gone.
- `Answer` -> `ApprovalAnswer`. `Decision` is a `word_enum!`.
- New `PLANNING_TOOLS`, `PlanMod::with_planning_tools`, `SHELL_TOOLS`,
  `ApprovalMod::with_shell_tools`, and both lists in `ModOptions`.
- `mod_files` is crate-private.

### haest-settings

- `Limits` -> `CapSettings` (`Settings::limits` -> `Settings::caps`).
  `Settings::subagents` is a `SubagentCapSettings` (minutes);
  `Settings::subagent_caps()` turns it into `SubagentCaps`.
- `Settings::limits_for` -> `turn_caps_for`, `ledger()` ->
  `conversation_caps()`, `web_search_config()` -> `web_search_options()`.
- `Settings::model` -> `model_spec`. `Settings::image_model` is an
  `Option<String>` (unset is the tool's default); `image_models()` and
  `code_tools()` are gone. The settings group "Limits" is "Caps".

### haest-config

- `Loader::load` returns `ConfigError`. `Loaded::env` -> `passed_env`.
- `get` / `set` -> `Config::get` / `Config::set` (`SetError`).

### haest-runtime

- The modules `inbox`, `mods`, `prompt`, `sessions`, `tools` and `world`
  are private; their items are at the root. `mods::load(hooks, fs,
  prompter)` -> `mods_for(hooks, fs, &gate)`.
- `Host` -> `RuntimeHooks`, `Agents` -> `RuntimeParent` (its `deps` is a
  `SharedDeps`). `Runtime::host` -> `hooks`, `Runtime::agents` ->
  `subagents`. New `Runtime::gate`.
- `Runtime::agent` is private: `agent()` reads it, `run(input, sink)` runs
  a turn, `compact(cancel)` compacts. New `human_turn`, `next_agent_turn`
  and `shut_down` replace the inbox and shutdown code every host wrote.
- `build` returns `BuildError` (`Session`, `Model`, `Workspace`); `clear`
  returns `SessionError`; `set_model` -> `set_model_spec`, returning
  `ModelError`; `compact` and `RuntimeHooks::compact_now` return
  `CompactionError`. haest-runtime no longer depends on anyhow.
- `BuildOptions::resume: Option<String>` -> `Resume { New, Latest, Id }`;
  `model_given` -> `model_spec_given`.
- `RuntimeInputs::env` -> `passed_env`; new `RuntimeInputs::http` (the
  model calls and GenerateImage send through it).
- `workspace_for` takes the remedies and returns `WorkspaceError`;
  `image_options` returns `NoImageKey`.
- `Ui::prompting` is gone; new `Ui::remedy`.
- `skill_opts` / `instruction_opts` -> `skill_options` /
  `instruction_options`; `AgentPrompt::model` -> `model_spec`.
- `MainTools::new(wrapped, hub, mode)` -> `MainTools::new(wrapped, hub)`.
- Crate-private: `InboxQueue::new`, `latest_in`, `new_session_id`,
  `platform`.

### haest-ts

- `strip_types` returns `StripError` (`TooLong`, `Syntax`, `Spawn`,
  `Panicked`).

## haest-issues 0.1.0 (2026-11-17)

First release, experimental, outside the facade: a `Tracker` trait, a
GitHub backend and a backend over markdown card files, with tools that let
a model list, search, create, update, link and delete issues. An example of
what a crate of tools for haest looks like.

## 0.1.0 (2026-11-16)

First release.
