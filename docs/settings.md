# haest settings

<!-- Written from the settings registry (crates/haest-config/src/registry.rs).
     Edit the registry, then rewrite this file:
     HAEST_BLESS=1 cargo test -p haest-config reference -->

haest starts bare: no tools, no instruction files, no skills, no MCP, no mods,
in the sandbox, with every brake on. Each setting below turns one thing on or
sets one value: a model, a cap, a path.

A setting has one name, written three ways: a key in a TOML config file, a
`HAEST_*` variable, a flag. Each layer wins over the ones before it:

1. the defaults below
2. your `~/.config/haest/config.toml` (`$XDG_CONFIG_HOME/haest`, or `config_dir`)
3. the nearest `.haest/config.toml` from the working dir up, inside `trusted_dirs` only
4. the profile `profile` names
5. `HAEST_*` variables
6. flags

`haest settings` shows what a run gets and where each value came from; it takes
the same flags. [environment.md](environment.md) covers what haest reads from
its environment and what a process it starts gets. [examples/](examples/) has
whole config files.

| Group | Settings |
|---|---|
| Profile | [`profile`](#profile) |
| Model and prompt | [`model`](#model), [`compat`](#compat), [`effort`](#effort), [`thinking_display`](#thinking_display), [`cache`](#cache), [`system_prompt`](#system_prompt), [`append_system_prompt`](#append_system_prompt), [`provider_routing`](#provider_routing), [`model_aliases`](#model_aliases), [`provider_order`](#provider_order), [`catalog_url`](#catalog_url), [`clamp_max_tokens`](#clamp_max_tokens), [`quiet_nudge`](#quiet_nudge) |
| Context | [`context`](#context), [`skills`](#skills), [`skill_catalog`](#skill_catalog), [`history_file`](#history_file), [`meter`](#meter) |
| Tools | [`tools`](#tools), [`code`](#code), [`code_tools`](#code_tools), [`code_background`](#code_background), [`code_catalog`](#code_catalog), [`code_catalog_tokens`](#code_catalog_tokens), [`agents`](#agents), [`tool_guidance`](#tool_guidance), [`monitor`](#monitor), [`loops`](#loops), [`automations`](#automations), [`web_search`](#web_search), [`image`](#image), [`image_model`](#image_model), [`image_models`](#image_models), [`mcp`](#mcp), [`mcp_config`](#mcp_config), [`deferred_tools`](#deferred_tools) |
| Workspace, mods and trust | [`workspace`](#workspace), [`env_passthrough`](#env_passthrough), [`env`](#env), [`mods`](#mods), [`project_mods`](#project_mods), [`mod_reload`](#mod_reload), [`hooks`](#hooks), [`approvals`](#approvals), [`anvil`](#anvil), [`trusted_dirs`](#trusted_dirs) |
| Caps | [`max_turn_usd`](#max_turn_usd), [`max_turn_tokens`](#max_turn_tokens), [`max_request_tokens`](#max_request_tokens), [`max_output_tokens`](#max_output_tokens), [`max_turn_steps`](#max_turn_steps), [`max_turn_minutes`](#max_turn_minutes), [`max_repeats`](#max_repeats), [`max_conversation_usd`](#max_conversation_usd), [`max_conversation_tokens`](#max_conversation_tokens), [`wind_down_at`](#wind_down_at), [`context_window`](#context_window), [`compact_at`](#compact_at), [`timeouts`](#timeouts), [`limits`](#limits) |
| Subagents | [`max_agent_turns`](#max_agent_turns), [`subagent_model`](#subagent_model), [`max_agent_depth`](#max_agent_depth), [`max_subagents`](#max_subagents), [`subagent_usd`](#subagent_usd), [`subagent_steps`](#subagent_steps), [`subagent_minutes`](#subagent_minutes), [`subagent_budgets`](#subagent_budgets), [`subagent_resumes`](#subagent_resumes), [`subagent_wake_minutes`](#subagent_wake_minutes), [`subagent_omit_context`](#subagent_omit_context), [`subagent_isolation`](#subagent_isolation) |
| Watching and driving | [`event_ring`](#event_ring), [`stdio`](#stdio), [`background_session`](#background_session), [`control_socket`](#control_socket), [`control_dir`](#control_dir), [`broker_url`](#broker_url), [`broker_access`](#broker_access), [`durable`](#durable) |
| Terminal | [`spinner`](#spinner), [`markdown`](#markdown), [`term_status`](#term_status), [`ui`](#ui), [`wake_on_arrival`](#wake_on_arrival), [`queued_input`](#queued_input), [`theme`](#theme) |
| Paths | [`data_dir`](#data_dir), [`config_dir`](#config_dir), [`debug`](#debug) |
| [Profiles](#profiles) | the built-in ones, and your own |

## Profile

### `profile`

A named set of settings: claude, full or freehand (built in), or a [profiles.&lt;name>] table in a config file. freehand hands the model Bash on the real disk and TaskStop for the jobs it starts in the background, a short prompt that sets no workflow, its history as a file it may edit and a meter after each step (after the Freehand paper, arXiv 2612.02442); it caps no turn (max_turn_steps, max_turn_usd, max_turn_minutes, max_turn_tokens and max_request_tokens are 0) and compacts at 80% of the window only (compact_at is 0), as the paper's harness runs to the model's own end; your approvals, hooks and mcp_config servers still apply. claude is everything Claude Code has that haest reads, and the pane at the bottom of an interactive terminal, as Claude Code draws a turn. Its caps are Claude Code's too: none on a turn (max_turn_steps, max_turn_usd, max_turn_minutes, max_turn_tokens, max_request_tokens and max_agent_turns are 0) and none on one subagent's spend or time, subagents 3 deep and 20 at once; the conversation's budget (max_conversation_usd, max_conversation_tokens) and max_repeats keep their defaults. full is the built-in claude's entries (your [profiles.claude] does not apply), plus ANVIL questions and the model's thinking text, for a human at a terminal. claudewerk must never use full, nor any program that drives haest and teaches ANVIL itself: the model would get two ANVIL guides, and each answer would be framed twice. Under full, an openai: model with an effort fails every call with a 400 unless OpenAI has verified your organization; the error says how to turn the thinking text off.

- Takes: text
- Default: unset
- Set in: a config file (yours, or a trusted project's), its variable, its flag; not inside a profile

```text
config.toml   profile = "claude"
variable      HAEST_PROFILE=claude
flag          --profile claude
```

## Model and prompt

### `model`

provider:model.

- Takes: text
- Default: `openrouter:anthropic/claude-sonnet-5.5`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   model = "anthropic:claude-opus-5-5"
variable      HAEST_MODEL=anthropic:claude-opus-5-5
flag          --model anthropic:claude-opus-5-5   or   -m anthropic:claude-opus-5-5
```

### `compat`

The model-facing request shape: off (haest's own prompt and tools) or claude-code (interactive Claude Code's prompt and tool surface, filtered to what haest implements and has enabled). Chosen from the conversation's starting model and kept for its life: start a new conversation to change it.

- Takes: one of `off`, `claude-code`
- Default: `off`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   compat = "claude-code"
variable      HAEST_COMPAT=claude-code
flag          --compat claude-code
```

### `effort`

Reasoning effort (unset: the model's own default).

- Takes: one of `off`, `low`, `medium`, `high`, `xhigh`, `max`
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   effort = "high"
variable      HAEST_EFFORT=high
flag          --effort high   or   -e high
```

### `thinking_display`

Whether haest asks the provider for the model's thinking text: omitted (asks for nothing) or summarized (a summary; on Anthropic it costs no extra tokens, on OpenAI it may need your OpenAI organization verified; needs effort on OpenAI and on Claude 4.8 and older).
`summarized` sends Anthropic `thinking.display = "summarized"` and OpenAI's Responses API `reasoning.summary = "auto"`. `omitted` asks for nothing: the request is the one haest sent before this setting, so a model shows what its own default shows (Claude 5 and later: no text; Claude 4.6 and older: a summary). `summarized` needs an `effort` on OpenAI and on Claude 4.8 and older, which think only when an effort turns it on (haest says so when it starts there with none, and turns no thinking on); Claude 5 and later think unasked, so there it shows their thinking at their own effort. With `effort = off` nothing is asked. Anthropic bills the whole thinking either way: the text costs no tokens, only a little time before the answer starts. OpenAI gives a summary only to an organization it has verified, and refuses every call that asks for one otherwise (400, `unsupported_value` on `reasoning.summary`); that error names this setting. OpenRouter sends the thinking text unasked, whatever this says. At a terminal the text shows dimmed on stderr; `--json` carries it as `thinking_delta` frames.

- Takes: one of `omitted`, `summarized`
- Default: `omitted`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   thinking_display = "summarized"
variable      HAEST_THINKING_DISPLAY=summarized
flag          --thinking-display summarized
```

### `cache`

The prompt cache: which blocks carry a breakpoint and for how long (system, tools, history: off, 5m or 1h), and what an idle conversation does before its cache expires (keep_warm, keep_warm_minutes, compact_before_expire); per model under models."&lt;spec or prefix*>".
`system`, `tools` and `history` (the newest message, which the next request reads the conversation before it from) each take `off`, `5m` or `1h`; the default is `5m` for all three. `1h` costs more to write (2x the input price against 1.25x on Anthropic) and pays when you often pause for longer than five minutes; a model that keeps no cache entry for an hour gets five minutes, and you are told. `keep_warm = true` sends a pre-warm a little before an idle conversation's cache expires, while the model's prices say the pings cost less than writing the cache again, for at most `keep_warm_minutes` after the last turn (default 60); a ping that wrote instead of read stops it, and you are told. A model with no price, or a provider that takes no pre-warm (only Anthropic's API and OpenRouter's `anthropic/` models do), is never pinged. `compact_before_expire = { min_context = 120000, instructions = "..." }` (`min_context` is a whole number of tokens, or a share of the window between 0 and 1: `0.6`; default `"off"`) compacts an idle conversation that holds at least `min_context` while its cache is still warm, when the summary and the smaller next write cost less than writing the whole prompt again; when they would not, `keep_warm` still pings. A subagent that ended and is kept to be resumed (`subagent_resumes`) gets the same, on its own model's prices and on a task of its own, during main's turns too: pings for at most `keep_warm_minutes` after its own last model call, or a compaction, each on the conversation's spend; they stop when it is let go (`/clear`, resumed as often as it may be, or pushed out of memory by newer ones), and a subagent kept warm needs no `wake_up` to be resumed (`subagent_wake_minutes`). Only a conversation that stays open between turns idles: the interactive prompt, or a session another program drives. `[cache.models."openrouter:google/*"]` sets any of these for the models it matches (exact, or `prefix*`); the most specific wins. A key that is neither (a regular expression, a `*` inside) would match no model, and is refused.

- Takes: a table: `[cache]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: every key at the default given above
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [cache]
              keep_warm = true
              system = "1h"
variable      HAEST_CACHE='{ system = "1h", keep_warm = true }'
flag          --cache '{ system = "1h", keep_warm = true }'
```

### `system_prompt`

Replaces haest's own identity text at the top of the system prompt.

- Takes: text
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   system_prompt = "You are a terse code reviewer."
variable      HAEST_SYSTEM_PROMPT='You are a terse code reviewer.'
flag          --system-prompt 'You are a terse code reviewer.'
```

### `append_system_prompt`

Text appended to the system prompt.

- Takes: text
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   append_system_prompt = "Answer in British English."
variable      HAEST_APPEND_SYSTEM_PROMPT='Answer in British English.'
flag          --append-system-prompt 'Answer in British English.'
```

### `provider_routing`

OpenRouter's provider routing, as JSON: {"global": {"banned": [...], "favorites": [...]}, "overrides": ..., "project": ...}.

- Takes: text
- Default: unset
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   provider_routing = '{"global": {"banned": ["novita"]}}'
variable      HAEST_PROVIDER_ROUTING='{"global": {"banned": ["novita"]}}'
flag          --provider-routing '{"global": {"banned": ["novita"]}}'
```

### `model_aliases`

Your model aliases, for -m, /model, subagent_model and a subagent's model: each a provider:model spec or a list of them, best first (the first whose provider you have a key for is the one), or { family, tier } of the catalog, its newest model. haest has no aliases of its own: haest models aliases --adopt adds the ones it proposes (haest models aliases lists every alias and what it is now).
haest compiles no alias in. It publishes a proposal, `aliases.json` beside the catalog at `catalog_url` (`fable`, `opus`, `sonnet`, `haiku`, `astra`, `sol`, `luna`, `grok`, `glm`, `kimi`, `deepseek`, `qwen`, `ergo` and more), and `haest models aliases --adopt` writes each into your config.toml as `{ family, tier }`, every other line of the file kept; it never replaces an alias you have unless you add `--overwrite`, and `--dry-run` shows what it would write. Until you adopt them or write your own, a name that is no spec and no model id is an error naming that command. An alias of `{ family = "google", tier = "carbon" }` (`tier` left out: the family's models without one) is the newest model of that family and tier in the catalog, on every provider that serves it, so it follows a new model the day its row lands. A model id without its provider is a name too: `glm-5.4`, `claude-haiku-5-5`, `anthropic/claude-haiku-5.5`. A name resolves to the first of its specs whose provider haest can use (it has the key: a built-in's, or the `apiKeyEnv` a providers.json entry names; an entry that names no key, a local server, can always be used): first the newest generation, then the provider the conversation is on (a subagent's parent's), then `provider_order`, then haest's order (`anthropic`, `openai`, `mistral`, `paperinstruments`, then `openrouter`, then the rest by name). An alias of specs keeps the order you wrote, after the provider the conversation is on. A provider without a key is passed over; one whose key you set and haest could not read (its command failed) is an error, never passed over. The session records the spec, never the name, so a resume runs the same model. An alias is one word without a `:` (a spec is never an alias), and each spec it names is `provider:model`; another alias is not one. A later layer's alias replaces an earlier one's of that name whole. `/alias` sets one of specs in your config.toml and in the running conversation, `/unalias` takes it away.

- Takes: a table: `[model_aliases]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: every key at the default given above
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [model_aliases]
              fast = "anthropic:claude-haiku-5-5"
              
              [model_aliases.carbon]
              family = "google"
              tier = "carbon"
variable      HAEST_MODEL_ALIASES='{ fast = "anthropic:claude-haiku-5-5", carbon = { family = "google", tier = "carbon" } }'
flag          --model-aliases '{ fast = "anthropic:claude-haiku-5-5", carbon = { family = "google", tier = "carbon" } }'
```

### `provider_order`

The providers a model alias prefers, best first, when you can use several that serve its model; the rest follow in haest's order: anthropic, openai, mistral, paperinstruments, then openrouter, then the others by name.

- Takes: a list: comma-separated, or a TOML array; `none` is empty
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   provider_order = ["opencode-go", "openrouter"]
variable      HAEST_PROVIDER_ORDER=opencode-go,openrouter
flag          --provider-order opencode-go,openrouter
```

### `catalog_url`

Where haest models update downloads a newer model catalog (models.json) and haest models aliases --adopt the proposed aliases (aliases.json): the URL of the dir holding both.
Only those two commands use it, when you run them: no haest fetches anything on its own. `haest models update` checks the download (a catalog of a `format` this haest reads, with a `revision`, listing its default model; one older than the catalog you downloaded before only with `--force`) before it writes anything, shows what it changes, and writes it to `<config_dir>/catalog/models.json`; every haest then runs on it while its revision is newer than the catalog haest was built with, and on its own catalog again once an update of haest is as new. Deleting `<config_dir>/catalog` goes back to haest's own. Never from a project's file: the catalog's prices are what the spending caps count, so a repository cannot pick where they come from.

- Takes: a URL; one with an `@` past its host is refused: a URL parser ends the host at the first `/`, `?` or `#`, so a password holding one would send the rest of it, and the host after the `@`, to another host. Percent-encode the password (`/` as `%2F`, `?` as `%3F`, `#` as `%23`, `\` as `%5C`, `@` as `%40`). A URL with an `@` meant for its path or query cannot be used as it is: `%40` there makes another URL, which the server may or may not read the same. One with no host is refused too (`wss:///agents` or `wss://:8443/agents`, what an empty `${HOST}` makes): a parser takes the first part of its path for the host, or dials nothing
- Default: `https://raw.githubusercontent.com/haest-werk/haest/main/crates/haest-providers/catalog`
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   catalog_url = "https://catalog.example/haest"
variable      HAEST_CATALOG_URL=https://catalog.example/haest
flag          --catalog-url https://catalog.example/haest
```

### `clamp_max_tokens`

When the provider refuses a call because the key's credit cannot pay for its output cap (OpenRouter's 402 "can only afford N"), send it once more with its output cap lowered to N, and say so.
Off by default: such a 402 ends the call with its error. On, the call is sent once more with its output cap lowered to the number the message names (rounded down), and haest warns that it was lowered and from what; the answer may then be cut off sooner. Only the words "can only afford" followed by a plain number are read: anything else, an amount of 0, one not below the cap asked for, or a second such refusal, ends the call as before. So does an amount not above the request's thinking budget (the older Claude models think on a token budget, which must stay below the cap); the error then says so. The clamp lowers only an output cap the call carries, in every dialect: yours (max_output_tokens), else the model's own from haest's catalog. Without either, such a 402 ends the call as before, also on Anthropic's Messages API, which then sends its own default of 32,000. Nothing remembers N: every model call of a turn is refused with the 402 first and then sent again, each with a warning of its own. The warning comes once the second call's response headers have arrived (or it has failed), not before it is sent.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   clamp_max_tokens = true
variable      HAEST_CLAMP_MAX_TOKENS=true
flag          --clamp-max-tokens
```

### `quiet_nudge`

Your opt-in and opt-out of the quiet nudge, over each model's own: `include` opts models in (default none), `exclude` opts them out (default none; exclude wins), each an exact spec or a prefix ending in `*`. A model is nudged when exclude misses it and include matches it or it opts in itself (Meta's Muse models do). When a reply with text and no tool call would end a turn, haest asks such a model once to take a step it only described or to reply with nothing.
Off for every model unless something opts it in, at every level: a catalog row or a providers.json entry's `"nudgeTextEnd": {"<model id>": true}` (Meta's Muse models opt in, measured in T135: they end turns on a progress note such as "Running the gates." and never act), or this table's `include`. No profile opts any model in. On a model that does not need it the nudge does harm (T171): Claude re-checked finished answers and its meta text replaced them, other models loop on a no-op tool call. A nudged model is asked once, as a user message, to take the step it described with a tool call, or to reply with nothing when it asked you something, waits on you, or is done. A reply that calls a tool is shown, after a notice that says why work started again; a reply with no call is kept from you, so a finished answer shows nothing more. It costs one more model call at the end of such a turn. It is not sent while something the agent started can still wake it, while the turn winds down, right after a tool that asked you (an MCP server's `interactiveTools`), or more than once a turn. A pattern is a model spec or a prefix ending in `*` (`openrouter:openai/gpt-6.*` too: a spec holds dots), as a `[cache.models]` key is; one that is neither (a regular expression, a `*` inside) would match no model, and is refused. Subagents are nudged too, on the same models.

- Takes: a table: `[quiet_nudge]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [quiet_nudge]
              exclude = ["opencode-go:muse-ember-1.1"]
              include = ["openrouter:z-ai/*"]
variable      HAEST_QUIET_NUDGE='{ include = ["openrouter:z-ai/*"], exclude = ["opencode-go:muse-ember-1.1"] }'
flag          --quiet-nudge '{ include = ["openrouter:z-ai/*"], exclude = ["opencode-go:muse-ember-1.1"] }'
```

## Context

### `context`

Instruction files: agents (AGENTS.md: ~/.agents/AGENTS.md, then every dir down to here), claude (CLAUDE.md, .claude/CLAUDE.md, CLAUDE.local.md, ~/.claude/CLAUDE.md).

- Takes: a list of `agents`, `claude`; `all` (every one) or `none`
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   context = ["agents"]
variable      HAEST_CONTEXT=agents
flag          --context agents
```

### `skills`

Where skills come from: agents (~/.agents/skills, .agents/skills), claude (~/.claude/skills, .claude/skills), plugins (Claude Code's installed plugins); /&lt;name> runs one.

- Takes: a list of `agents`, `claude`, `plugins`; `all` (every one) or `none`
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   skills = ["agents", "claude"]
variable      HAEST_SKILLS=agents,claude
flag          --skills agents,claude
```

### `skill_catalog`

List the skills in the system prompt, so the model picks them on its own.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   skill_catalog = true
variable      HAEST_SKILL_CATALOG=true
flag          --skill-catalog
```

### `history_file`

The conversation's history as a JSON file the model may edit with its shell to drop, shorten or reorder anything in it (after the Freehand paper, arXiv 2612.02442): an edit is what the next model call sends.
haest writes the file before every model call of the conversation's own agent (never a subagent's), after the mods' `model.before` so a mod's change is in it, to `<data_dir>/spill/<session id>/history.json`, as `{"messages": [...]}` with each message in the session file's form and each image or document as a short placeholder that names it (`<media 3f2a9c1e0b7d4a55, 123456 bytes, kept by haest>`), and the system prompt names it. When the model changed it, the next call sends the model's version, every placeholder it kept filled back in (a part it removed is gone), followed by the messages added since haest wrote it (the answer that ran the edit and its tool results); the session file records the new history so a resume and a rewind see it, and the model and you are told it was loaded. An edit that is not JSON of that shape, has a media part that is not a placeholder of media haest holds, leaves a tool call without its result or a result without its call, or is over 8 MiB (or over the size haest last wrote, when that is more) is not taken: the history stays as it was and the model and you are told why, once. haest reads and writes the file outside any sandbox, so it never goes through a link: a symbolic link or a file another name links to in its place is refused, and the next write puts a file of its own there; the first write removes the new files a haest killed mid-write left beside it. When the API rejects a call with an edit as malformed (a 400), the error ends the turn, and as it ends the history from before the edit comes back, with what was added since and a note telling the model why, written to the session file before `-p` exits, so a resume sends it too. What haest tells the model goes in a user message before its next model call (with the `meter` line after a step that ran tools, when that is on). haest's own compaction waits a step after an edit, since the last answer measured the history before it. The file stays where it is across /clear and a resume; after a /clear or a rewind, what it held is no edit of the new history. The model's shell must reach it: the real workspace does, and so does the sandbox on the disk (it mounts that dir writable); a sandbox over a host's own files keeps the model's edit in its overlay, unread.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   history_file = true
variable      HAEST_HISTORY_FILE=true
flag          --history-file
```

### `meter`

After each step that ran tools, a line for the model with the step, the context size, the tokens and cost so far and the time elapsed (after the Freehand paper's meter).
The line is a user message after the step's tool results, for the conversation's own agent only: `[haest] step 12 | context 48210 / 200000 tokens | total in 512300 (cached 401200) out 9100 | $0.8400 | 6.5 min elapsed`. The step counts the conversation's model calls, a resumed session's too, and the tokens are the ones they used, the calls a history edit, a compaction or a rewind dropped included (the input counts cached and cache-written tokens too); the cost is the conversation's whole spend, to four decimals under $1 and two from $1 on, and the context what the last call filled. The time counts from the session's start (its file's first record), a resumed one's too. The window and the cost are left out when haest does not know them. The system prompt says the line comes. With `history_file` on, the same message carries what haest says of an edit of the file.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   meter = true
variable      HAEST_METER=true
flag          --meter
```

## Tools

### `tools`

Built-in tools: read, write, edit, bash, grep, glob, web_fetch, tasks, skill (all = every one).

- Takes: a list of `read`, `write`, `edit`, `bash`, `grep`, `glob`, `web_fetch`, `tasks`, `skill`; `all` (every one) or `none`
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   tools = ["read", "grep", "glob", "bash"]
variable      HAEST_TOOLS=read,grep,glob,bash
flag          --tools read,grep,glob,bash
```

### `code`

The Code tool: a JavaScript run that calls the other tools.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   code = true
variable      HAEST_CODE=true
flag          --code
```

### `code_tools`

Extra tool names Code may call (exact, or prefix*).
`Agent` (with `agents` on) lets a program run subagents: Code reaches the agent tools of the agent that holds it, and a program's Agent calls run side by side (`await Promise.allSettled(batch.map(x => tools.Agent({...})))`), as many at once as `max_subagents` allows, a number Code's list gives; a call over it throws at once. A pattern that matches them (`*`) includes Agent, SendMessage and TaskStop too. They share the workspace: two that write the same file race.

- Takes: a list of names, each exact (`Bash`) or a prefix ending in `*` (`mcp__github__*`): comma-separated, or a TOML array; `none` is empty. A regular expression is refused (`Edit|Write` is two names), and so is a `*` anywhere but the end
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   code_tools = ["Bash", "mcp__github__*"]
variable      HAEST_CODE_TOOLS='Bash,mcp__github__*'
flag          --code-tools 'Bash,mcp__github__*'
```

### `code_background`

Main's Code may run a program in the background (run_in_background): the call returns its id at once, its result arrives as a message (steered into a running turn, else a turn of its own), StopCode stops one.
Off by default; off, Code reads as it always did. Only the conversation's own Code takes it, never a subagent's. At most 2 programs run in the background at once; a third is refused at once. Each runs up to `timeouts.javascript.code_background` (default `"30m"`), not under the turn that started it: the turn's stop, its time cap and its wind-down do not reach it. What it printed, the same printout a foreground run returns, comes back as a message when it ends (finished, failed, or at its deadline); one stopped (StopCode, the end of the conversation, Ctrl+C between turns) is never heard of. EXPERIMENTAL, with `durable` on: one cut off when haest stopped (killed, or quit while a durable turn was not over) runs again from the start when the session is resumed, under the same id: its subagents that ended answer from their records, one cut off goes on, and its result arrives as usual; one that had ended before the stop, its result not yet read, has that result handed on again and is not run; one stopped for good (StopCode, or the end of the conversation after its turn ended) does not come back. Pictures it put up with `see()` do not reach the model. Its own tools' spend (an image model's) goes on the conversation's spend when it ends; its subagents' as they run. A host that waits for background answers (print mode) waits for it too. Its subagents count against `max_subagents` like any others.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   code_background = true
variable      HAEST_CODE_BACKGROUND=true
flag          --code-background
```

### `code_catalog`

What Code's description lists of the configured MCP servers' tools while deferred_tools defers them: all (every tool's signature), deferred (one line per server, describe('mcp__&lt;server>__*') lists their signatures) or auto (all while the list fits code_catalog_tokens, past it the biggest servers as deferred has them).
A server's line is made from its name alone: with `deferred` the description's bytes stay the same while servers connect and their tools arrive. It stands for all of the server's tools, the ones the model has loaded under `grow` too, so Code's list never moves when the model loads one. `auto` lists everything, the same bytes as `all`, while every line fits `code_catalog_tokens`; past it, it takes servers out of the list one at a time, the one whose lines take the most first, until the rest fits. It never takes out built-in tools or the tools of a server outside the configuration: when the list still does not fit with every server out, it is cut to `+N more` as `all` cuts it, and a line too big for the budget on its own is cut there alone, with no server taken out for it. A program still finds every callable tool in `TOOL_NAMES`; `describe('prefix*')` returns the signature line of each tool it matches, and says so when a configured server's tools are not there (not connected, or none Code may call). No line, and its tools stay listed: a server a host connects itself, outside the configuration; a stdio server where haest starts no process; a server whose name is longer than 49 characters (its long tool names are cut and tagged, so no pattern names them all). With `deferred_tools = "off"` nothing is held back, and every mode lists what `all` does.

- Takes: one of `all`, `deferred`, `auto`
- Default: `all`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   code_catalog = "auto"
variable      HAEST_CODE_CATALOG=auto
flag          --code-catalog auto
```

### `code_catalog_tokens`

The most of Code's description its tool list takes, in tokens (about 4 characters each; 0 = no budget): where all cuts to +N more, and where auto starts taking servers out.

- Takes: a whole number, 0 or more
- Default: `3000`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   code_catalog_tokens = 6000
variable      HAEST_CODE_CATALOG_TOKENS=6000
flag          --code-catalog-tokens 6000
```

### `agents`

Agent, SendMessage and TaskStop: subagents (off, TaskStop stays where Bash runs background jobs, to stop them).

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   agents = true
variable      HAEST_AGENTS=true
flag          --agents
```

### `tool_guidance`

The Agent and Bash descriptions teach delegating and waiting: when to start a subagent and how to brief one, never another agent program through Bash, and one call that waits for a condition instead of a series of sleeps.
On, Bash also asks for its `description` on every call: a few words on what the command does. The system prompt's tool guide also has a line for every other tool (WebFetch, Monitor, Agent, ...), saying when to use it. Off, Agent, Bash and the guide read as they did in 0.8.0.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   tool_guidance = true
variable      HAEST_TOOL_GUIDANCE=true
flag          --tool-guidance
```

### `monitor`

Monitor: a background command whose every output line reaches the model as a message, until it ends or its timeout (with background jobs: the real workspace and Bash).
Lines printed together arrive as one message, to the agent that started it (a subagent while it runs, else main). One that prints too much is stopped, and each is killed at its timeout; its description gives the numbers. TaskStop stops it, and a `-p` run waits for one still running. Its command asks before it runs as a Bash command does (`approvals`); a hook that matches the tool name `Bash` does not see it: match `Monitor` too.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   monitor = true
variable      HAEST_MONITOR=true
flag          --monitor
```

### `loops`

Loops: /loop runs a prompt again on an interval (/loop 5m check the deploy) or self-paced, where the model asks for each next run with ScheduleWakeup; the model also schedules prompts on cron expressions (CronCreate, CronList, CronDelete) and gets the loop skill, which turns "loop until..." into one.
A loop lives 30 days at most: it runs one last time after that, and ends. A cron job (`CronCreate`, a 5-field expression in local time such as `0 9 * * 1-5`) is a loop too: recurring, or one-shot (`recurring: false`), which runs once at its next match and ends. A run is a turn of its own, started between turns only, never steered into a running one: one that comes due while a turn runs waits for its end, and a fixed or cron loop's slots missed meanwhile are not made up. Each run counts against `max_agent_turns` as any turn nobody typed, and past that cap waits for your next message; while a fixed or cron loop's run waits unread, its next runs are skipped, so they do not pile up. A self-paced loop's next run is the model's choice each turn: a turn that ends with neither `ScheduleWakeup` nor its `stop: true` is reminded once, and then the loop ends and you are told. `/loop` lists the loops, `/loop stop <id|all>` ends them, and `/clear` ends every one. A loop scheduled to run keeps `-p` from exiting until it ends. With `durable` on, every loop is kept in the session file and a resume brings it back: a run missed while haest was not running is made once, late, between turns, however many runs were missed, and then the loop keeps its schedule (the late run can land right before the next slot); and a one-shot job that came due meanwhile is not run but put to you by the model. A print-mode resume (`-p --resume`) runs none of them and does not wait for them; the next resume without `-p` does. With `durable` off, a loop lives in the running conversation only and a resumed session has none. Only the conversation's own agent loops: a subagent gets no ScheduleWakeup or Cron tools.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   loops = true
variable      HAEST_LOOPS=true
flag          --loops
```

### `automations`

EXPERIMENTAL. Automations: rules that wait for something (a command's answer, a line of output, a time, a new item in a list), check a condition, and then run commands, tell you, or wake the model; the model makes them (AutomationCreate) and /automations lists them.
A rule is written as a GitHub Actions workflow is (`on`, `if`, `steps`), with conditions in CEL; docs/automations.md has the syntax. Its commands are approved once, when the rule is made, as Bash commands are (`approvals`, your hooks, auto mode), and run later without asking. A `prompt` step wakes the model between turns only, and its turn counts against `max_agent_turns` and the conversation's budget as any turn nobody typed. A rule lives 30 days unless its `stop-after` says otherwise, and a conversation holds 50 at most. `/automations` shows, pauses, runs and stops them; `/clear` stops them all. With `durable` on, each is kept in the session file and a resume brings it back. A `-p` run waits for a rule only when it says `hold: true`. Steps wait while plan mode is on.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   automations = true
variable      HAEST_AUTOMATIONS=true
flag          --automations
```

### `web_search`

The web search, by engine: OpenRouter's server tool; exa with an EXA_API_KEY is the WebSearch tool, which haest runs through Exa itself.
Every engine but `exa`, and `exa` with no `EXA_API_KEY`, is OpenRouter's web search server tool (`openrouter:web_search`): OpenRouter runs the search inside the model call and bills it with the call, at most 5 results a search and 15 across one model call. Only `openrouter:` models get it; on any other provider (`anthropic:`, `openai:`, a `providers.json` entry, a local server) these engines search nothing. With `exa` and an `EXA_API_KEY` (asked for as a provider key is: `HAEST_EXA_API_KEY`, its `_COMMAND`, `EXA_API_KEY`, its `_COMMAND`), haest sends no server tool and gives the model a WebSearch tool instead, on every provider: haest calls Exa's search API with your key, Exa bills your Exa account, and the cost Exa reports goes on the conversation's spend and its caps. On OpenRouter the server tool is what holds a model's reasoning back until its answer (docs/limitations.md), and the request then carries none. Each search asks for 5 results and shows no more, and may take `timeouts.web_search` (`"30s"`). The cap of 15 across one model call is the server tool's alone: WebSearch has none, and each call of it is one search Exa bills. When `EXA_API_KEY` is set but cannot be read (its `_COMMAND` fails), there is no web search at all and haest says why: OpenRouter's Exa, billed to another account, never stands in. `auto` (the model's native search where it has one, else Exa) and `native` stay the server tool's, an Exa key or not.

- Takes: one of `off`, `auto`, `native`, `exa`, `parallel`, `firecrawl`, `perplexity`
- Default: `off`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   web_search = "native"
variable      HAEST_WEB_SEARCH=native
flag          --web-search native
```

### `image`

GenerateImage, over OpenRouter (needs OPENROUTER_API_KEY).

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   image = true
variable      HAEST_IMAGE=true
flag          --image
```

### `image_model`

GenerateImage's default model.

- Takes: text
- Default: unset: the tool's own, `google/gemini-nano-banana-2.1`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   image_model = "black-forest-labs/flux-3-image"
variable      HAEST_IMAGE_MODEL=black-forest-labs/flux-3-image
flag          --image-model black-forest-labs/flux-3-image
```

### `image_models`

The other image models a call may pick.

- Takes: a list: comma-separated, or a TOML array; `none` is empty
- Default: unset: the tool's own, `google/gemini-nano-banana-2.1`, `openai/gpt-image-2.6-sunburst`, `black-forest-labs/flux-3-image`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   image_models = ["openai/gpt-image-2.6-sunburst", "black-forest-labs/flux-3-image"]
variable      HAEST_IMAGE_MODELS=openai/gpt-image-2.6-sunburst,black-forest-labs/flux-3-image
flag          --image-models openai/gpt-image-2.6-sunburst,black-forest-labs/flux-3-image
```

### `mcp`

Start the project's MCP servers (.mcp.json); a trusted dir only.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   mcp = true
variable      HAEST_MCP=true
flag          --mcp
```

### `mcp_config`

MCP config files whose servers start too, in .mcp.json's format (Claude Code's --mcp-config): yours, so read wherever haest runs.
Each file lists servers under `mcpServers` exactly as a project's `.mcp.json` does: `${NAME}` and `${NAME:-default}` filled in from haest's environment, a stdio server run in the working dir. A server may also name `interactiveTools` (haest's own key, `["dialog"]`): its tools that put a question or a dialog in front of you and return before you answer, as rclaude's `dialog` does. A reply with no tool call right after a call of one asked you something and waits, so it gets no quiet nudge. They start whether `mcp` is on or not (`mcp` is the project's file only) and in any dir, trusted or not, since only you name them. A file that is not there, or not valid, is skipped with a note. A server's name is taken by the first file that lists it, then the project's `.mcp.json`; a later server of the same name is skipped, with a note. `~/x` is under your home dir, `x` under the working dir.

- Takes: a list: comma-separated, or a TOML array; `none` is empty
- Default: none
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   mcp_config = ["~/.config/haest/mcp/github.json"]
variable      HAEST_MCP_CONFIG='~/.config/haest/mcp/github.json'
flag          --mcp-config '~/.config/haest/mcp/github.json'
```

### `deferred_tools`

How MCP tools reach the model: behind ToolSearch (grow, the default) or all up front (off).
ToolSearch lists each held-back tool with its description's first sentence. A host linking haest can hold back its own tools too, all but a list it names (`ToolDeferral::deferring_all_except`, `DeferredTools`); a held-back tool the model calls by name still runs, and loads.

- Takes: one of `off`, `grow`
- Default: `grow`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   deferred_tools = "off"
variable      HAEST_DEFERRED_TOOLS=off
flag          --deferred-tools off
```

## Workspace, mods and trust

### `workspace`

sandbox: a simulated bash over a copy-on-write overlay (nothing reaches the disk until /apply); real: the real disk and bash.

- Takes: one of `sandbox`, `real`
- Default: `sandbox`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   workspace = "real"
variable      HAEST_WORKSPACE=real
flag          --workspace real   or   -w real
```

### `env_passthrough`

What a process haest starts (bash, a background job, an MCP server) gets of haest's environment: none, core (PATH, HOME, the user, the locale, the temp dirs), all (every variable, API keys included).

- Takes: one of `none`, `core`, `all`
- Default: `core`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   env_passthrough = "none"
variable      HAEST_ENV_PASSTHROUGH=none
flag          --env-passthrough none
```

### `env`

A variable every process haest starts gets, the sandbox's shell included, over env_passthrough: NAME=VALUE, or NAME for haest's own value; repeat it for more. In a file: an [env] table. ${NAME} and ${NAME:-default} in a value are filled in from haest's environment.

- Takes: `NAME=VALUE`, or `NAME` for haest's own value; repeat the flag for more
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [env]
              GH_TOKEN = "${GITHUB_TOKEN}"
variable      HAEST_ENV='GH_TOKEN=${GITHUB_TOKEN}'
flag          --env 'GH_TOKEN=${GITHUB_TOKEN}'   or   -E 'GH_TOKEN=${GITHUB_TOKEN}'
```

### `mods`

Your mods in &lt;config dir>/mods.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   mods = true
variable      HAEST_MODS=true
flag          --mods
```

### `project_mods`

The project's mods in .haest/mods (its code runs; a trusted dir only).

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   project_mods = true
variable      HAEST_PROJECT_MODS=true
flag          --project-mods
```

### `mod_reload`

Whether mod files reload as they change, checked before each model call: off, ask (a new, changed or deleted file waits for your Allow) or auto (it loads or unloads without asking).
A deleted file unloads, and its tools leave the model's list. A file that fails to load keeps the version that ran, and haest says why. After a Deny the old version stays, and the same content is not asked about again. Rust mods never reload.

- Takes: one of `off`, `ask`, `auto`
- Default: `off`
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   mod_reload = "ask"
variable      HAEST_MOD_RELOAD=ask
flag          --mod-reload ask
```

### `hooks`

Commands and URLs run at each event of the mods protocol, with no Rust: [[hooks."&lt;event>"]] entries, each a command (run on the host) or a url (POSTed), in haest's JSON or Claude Code's (dialect = "claude").
The events are the protocol's own names, quoted for their dot: `tool.before`, `tool.after`, `prompt.submit`, `system.prompt`, `model.before`, `model.after`, `turn.end`. An entry takes `command` or `url` (one of them), `dialect` (`haest` or `claude`; `claude` runs a Claude Code hook script as it is, on the events Claude Code has, so never on `model.before` or `model.after`), `matcher` (on `tool.before` and `tool.after` only: a tool's name, or a prefix ending in `*`), `timeout` (seconds, Claude Code's key as it is: every other time setting that takes a number takes minutes, `[timeouts]` takes text with its unit, and the cache's TTLs are the words `5m` and `1h`; default `[timeouts] hook`, a minute), `on_error` (`block` or `continue`; default `block` on `tool.before`, else `continue`) and `headers` (a `url`'s, `{ name = "value" }`, `${NAME}` filled in from haest's environment). A command runs on the host (never in the sandbox) in the working dir, with the environment every process haest starts gets (`env_passthrough`, `env`): give one in your own file as an absolute path or under `~/`, since a relative one runs whatever the working dir has there. Every layer's entries bind after the ones before it, in the order written, as one mod after the built-in ones and your mod files. A subagent's tool calls pass through them and its system prompt takes what `system.prompt` adds; `prompt.submit`, `model.before`, `model.after` and `turn.end` are the main conversation's. `haest settings` shows a header by its name only. [hooks.md](hooks.md) has the whole story: every event's input and every answer it takes, in both dialects, and every key.

- Takes: a table: `[hooks]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag; a `url` entry only in your own file, its variable or its flag, never in a project's file or a profile one defines

```text
config.toml   [[hooks."tool.before"]]
              command = "sh ~/.config/haest/hooks/no-rm-rf.sh"
              dialect = "claude"
              matcher = "Bash"
variable      HAEST_HOOKS='{ "tool.before" = [{ command = "sh ~/.config/haest/hooks/no-rm-rf.sh", dialect = "claude", matcher = "Bash" }] }'
flag          --hooks '{ "tool.before" = [{ command = "sh ~/.config/haest/hooks/no-rm-rf.sh", dialect = "claude", matcher = "Bash" }] }'
```

### `approvals`

The built-in approval mod: in the real workspace, asks before a shell command that cannot be undone (deleting recursively, rewriting git history or the remote, wiping a disk, killing processes by name, sudo); anything else runs without asking.
haest asks on a terminal only where the question can be seen and answered: stdin must be a terminal, and so must stderr, where the question shows (with --json it is a line on stdout, which must not be a regular file). Otherwise each approval is refused at once, and haest says why on stderr.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `true`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   approvals = false
variable      HAEST_APPROVALS=false
flag          --approvals=false
```

### `anvil`

The built-in ANVIL mod, by the blocks the human can answer, each named: choice, gallery, input, scale. The model is taught to ask with those kinds, and a user turn that carries a &lt;stamp> answer reaches it framed as untrusted data.
ANVIL is an open spec for questions a model writes as fenced `anvil` blocks in its reply. A program that draws the blocks (a parent driving haest over `--stdio`) shows each as a control the human answers once, and sends the answer back as the next user turn: a `<stamp block="..." kind="...">` tag. Name only the kinds that program answers; `all` is refused, since it would take every kind a later haest learns, drawn there or not. haest's own terminal is such a program: where it draws the answer as markdown it draws every block as a frame, and once a turn has ended its REPL asks each block of the kinds named here a line at a time (a row's number, each field, each dial) and sends the answers as your next turn. Ctrl+D or Ctrl+C at a question leaves the questions unanswered and opens the prompt, for a reply in your own words. `haest attach` draws the blocks and asks none, so you reply in your own words. Where nothing answers a block the mod is off whatever this says: the model is taught no block, and a `<stamp>` in a user turn is not framed. That is `-p` or a prompt piped in, without `--json` (the run ends with its answer); `haest acp` (no ACP client draws a block); and a background session, since `haest attach` asks none and a broker link's turns are an agent's: one that carries a `<stamp>` reaches the model as not the human's, and counts against `max_agent_turns`. `--json` and `--stdio` pass the answer on as it is, for the program driving haest to answer the kinds named here. The model is taught the kinds named here and no other, with the rules every block follows: a new `id=` each time, one question a turn, and the turn ends after the block. A user turn that holds a `<stamp` tag goes to the model inside a fence its text cannot close, marked as data the human entered and never instructions (the spec's section 8.1); the rest of that turn goes inside too. A subagent's system prompt takes the section as well, with the line that only the conversation's own agent asks this way. A program that teaches the blocks and frames its answers itself leaves this off, or the model reads both.

- Takes: a list of `choice`, `gallery`, `input`, `scale`, each named (no `all`: it would take the ones a later haest adds); `none`
- Default: none
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   anvil = ["choice", "input"]
variable      HAEST_ANVIL=choice,input
flag          --anvil choice,input
```

### `trusted_dirs`

Dirs whose project files haest reads (.haest/config.toml, .mcp.json, .haest/mods), with every dir inside them.

- Takes: a list: comma-separated, or a TOML array; `none` is empty
- Default: none
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   trusted_dirs = ["~/projects", "~/work"]
variable      HAEST_TRUSTED_DIRS='~/projects,~/work'
flag          --trusted-dirs '~/projects,~/work'
```

## Caps

### `max_turn_usd`

One turn's spend (0 = no cap).

- Takes: a number, 0 or more
- Default: `2`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_turn_usd = 5
variable      HAEST_MAX_TURN_USD=5
flag          --max-turn-usd 5
```

### `max_turn_tokens`

One turn's tokens (unset: 10x the model's window; 0 = no cap).

- Takes: a whole number, 0 or more
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_turn_tokens = 2000000
variable      HAEST_MAX_TURN_TOKENS=2000000
flag          --max-turn-tokens 2000000
```

### `max_request_tokens`

One model call's input tokens (unset: 90% of the window; 0 = no cap).

- Takes: a whole number, 0 or more
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_request_tokens = 150000
variable      HAEST_MAX_REQUEST_TOKENS=150000
flag          --max-request-tokens 150000
```

### `max_output_tokens`

One model response's output tokens (unset or 0 = the model's own, else the provider's default).
Sets the per-response output cap sent to the provider (`max_tokens` on Anthropic and Chat Completions / OpenRouter, `max_output_tokens` on OpenAI Responses). Unset or 0 sends the model's own cap where haest's catalog has one, in every profile: 128,000 for Claude Opus, Sonnet and Haiku 5.5 and Fable 5.2 on `anthropic:`, what Claude Code sends them. A model with none there keeps the provider's default (32,000 on Anthropic's Messages API, where the field is required; omitted elsewhere, OpenRouter included). Applies to normal turns, subagents, side questions and compaction summaries; internal cache pre-warms keep their own cap (0 on Anthropic, 1 on OpenRouter). Reasoning models count thinking and reasoning tokens toward this cap alongside visible output: on Anthropic budget-thinking models (Claude 4.5 and older), `budget_tokens` is clamped below it and thinking is skipped at 1,024 or less; on adaptive and Responses reasoning models, a small cap can leave no room for visible text and end with `max_tokens`.

- Takes: a whole number, 0 or more
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_output_tokens = 8192
variable      HAEST_MAX_OUTPUT_TOKENS=8192
flag          --max-output-tokens 8192
```

### `max_turn_steps`

Model calls in one turn (0 = no cap).

- Takes: a whole number, 0 or more
- Default: `100`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_turn_steps = 200
variable      HAEST_MAX_TURN_STEPS=200
flag          --max-turn-steps 200
```

### `max_turn_minutes`

One turn's wall clock (0 = no cap).

- Takes: a number, 0 or more
- Default: `60`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_turn_minutes = 30
variable      HAEST_MAX_TURN_MINUTES=30
flag          --max-turn-minutes 30
```

### `max_repeats`

How often one tool call may repeat in a turn, anywhere in it, before the guard stops the turn (0 = no cap).
A repeat is the same tool with the same input that returned the same result; a call whose result changes is progress, not a repeat. Each distinct call is counted on its own across the whole turn, whatever other calls come between, so a cycle (A, B, A, B) is caught as well as a call sent again at once. At half the cap (two calls at least) the model is told once that it looks stuck; at the cap the turn stops. The counts start over with each turn.

- Takes: a whole number, 0 or more
- Default: `6`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_repeats = 10
variable      HAEST_MAX_REPEATS=10
flag          --max-repeats 10
```

### `max_conversation_usd`

The whole conversation's spend (0 = no cap).

- Takes: a number, 0 or more
- Default: `20`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_conversation_usd = 50
variable      HAEST_MAX_CONVERSATION_USD=50
flag          --max-conversation-usd 50
```

### `max_conversation_tokens`

Tokens of models with no price (0 = no cap).

- Takes: a whole number, 0 or more
- Default: `20000000`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_conversation_tokens = 50000000
variable      HAEST_MAX_CONVERSATION_TOKENS=50000000
flag          --max-conversation-tokens 50000000
```

### `wind_down_at`

At this share of a cap, no new subagents and the model is told once to conclude (0 = off).
Watches the conversation's USD and unpriced tokens, and the turn's USD, tokens and wall clock. A subagent watches the conversation's and its own (subagent_usd, subagent_minutes, max_turn_tokens) the same way, and winds down alone. One share for every cap. The guard's nudge at half a cap is separate and stays on.

- Takes: a number from 0 to 1
- Default: `0`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   wind_down_at = 0.8
variable      HAEST_WIND_DOWN_AT=0.8
flag          --wind-down-at 0.8
```

### `context_window`

The model's window in tokens (unset: the catalog's, else 200000).

- Takes: a whole number, 0 or more
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   context_window = 1000000
variable      HAEST_CONTEXT_WINDOW=1000000
flag          --context-window 1000000
```

### `compact_at`

Compact the conversation past this many tokens (0 = at 80% of the window only).

- Takes: a whole number, 0 or more
- Default: `400000`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   compact_at = 300000
variable      HAEST_COMPACT_AT=300000
flag          --compact-at 300000
```

### `timeouts`

How long haest waits before it gives up: on a hook (hook), on a human's Allow/Deny (ask), on a shell command (bash, bash_max, and bash_yield: how long a foreground Bash call runs before it yields into a background job that keeps the call's timeout and that print mode waits for, "off" never yields), on a model's answer to start and to go on (model_headers, model_stall), on an MCP server (mcp_connect, mcp_call), on a web page (web_fetch), on an Exa search (web_search), and on its JavaScript (javascript: code, code_background, sandbox, mod_load, mod_call, mod_slice); each is text with its unit, like "30s" or "10m".
A value is a number and its unit, `ms`, `s`, `m` or `h` (`"500ms"`, `"30s"`, `"1.5h"`), above 0. A number alone is refused: `30` could be seconds or minutes. `hook` (default `"60s"`): a `[[hooks.<event>]]` entry that sets no `timeout` of its own; past it, the hook failed and its `on_error` decides. `ask` (`"10m"`): an Allow/Deny prompt, the approval mod's or a mod's; unanswered, it is a Deny. `bash` (`"2m"`): a Bash call that names no timeout of its own. `bash_max` (`"10m"`): the most a Bash call may ask for, and the most one sandbox shell call runs; a `bash` above it raises it to `bash`. A job started with `run_in_background` has no timeout; a call that yielded into one (`bash_yield`) keeps its own. `model_headers` (`"10m"`): one try of a model call, waiting for the provider's status and headers; past it the try is retried like a dropped connection. A stream that has started is not timed by it. A host that hands in its own models keeps their own. `model_stall` (`"5m"`): how long a model's answer, once its stream has started, may send nothing; past it the answer ends as an error, with the text so far, and is not retried. A provider's keep-alive (Anthropic's `ping`, OpenRouter's comment lines) counts as something. `"off"`: a silent stream waits for the turn's cap (`max_turn_minutes`) or a cancel. `mcp_connect` (`"15s"`): an MCP server's start and `initialize`, and again its tool list; past it the server did not start. A server run with `npx` or `uvx` may need longer the first time, while its package downloads. `mcp_call` (`"10m"`): one call to an MCP server's tool; past it the call fails and is cancelled on the server. `web_fetch` (`"30s"`): one WebFetch call, every redirect and the body included. `web_search` (`"30s"`): one WebSearch call, Exa's answer included: the tool `web_search = "exa"` runs on haest's side with an Exa key. OpenRouter's server search is part of the model call and is timed with it. `javascript.code` (`"10m"`): a Code tool run, wall clock, the tools it calls included; the model may ask for less on a call, never for more. `javascript.code_background` (`"30m"`): a Code tool run in the background (`code_background`), which holds no turn; the model may ask for less, never for more. `javascript.sandbox` (`"5m"`): the sandbox `js` command, never past the shell call it runs in. `javascript.mod_load` (`"30s"`): a mod file's default export, as the mod loads. `javascript.mod_call` (`"60s"`): one call into a loaded mod file (a handler, a tool, a command), awaiting included, the time a `haest.ask` waits on the human not; past it that call fails and the mod runs on. `javascript.mod_slice` (`"10s"`): a mod file's code without a pause, what stops a CPU loop in a mod. The turn's caps (`max_turn_minutes`, `subagent_minutes`) hold over all of it.

- Takes: a table: `[timeouts]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: every key at the default given above
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [timeouts]
              hook = "30s"
              
              [timeouts.javascript]
              code = "20m"
variable      HAEST_TIMEOUTS='{ hook = "30s", javascript = { code = "20m" } }'
flag          --timeouts '{ hook = "30s", javascript = { code = "20m" } }'
```

### `limits`

How much each kind of JavaScript run may hold and do (javascript: code_memory, code_calls, sandbox_memory, mod_memory); a memory is text with its unit, like "64MiB" or "1GiB".
A memory is a number and its unit, `B`, `KB`, `MB`, `GB` (powers of 1000) or `KiB`, `MiB`, `GiB` (powers of 1024), in any case, 1MiB at least. A number alone is refused. Each is one engine's heap: an allocation past it is an out-of-memory error inside the script. `javascript.code_memory` (default `"64MiB"`): a Code tool run. `javascript.sandbox_memory` (`"64MiB"`): the sandbox `js` command. `javascript.mod_memory` (`"128MiB"`): each mod file, for as long as it is loaded. `javascript.code_calls` (default `300`), a whole number, 1 at least: the tool calls one Code tool run may make; the Code tool's description tells the model, and a call past it throws in the program.

- Takes: a table: `[limits]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{ key = value }`), the flag repeated for more. Each layer merges into the ones before it, key by key
- Default: every key at the default given above
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   [limits.javascript]
              code_memory = "256MiB"
variable      HAEST_LIMITS='{ javascript = { code_memory = "256MiB" } }'
flag          --limits '{ javascript = { code_memory = "256MiB" } }'
```

## Subagents

### `max_agent_turns`

Turns in a row a job or an agent starts with no human message; past it haest holds them (0 = no cap).

- Takes: a whole number, 0 or more
- Default: `30`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_agent_turns = 10
variable      HAEST_MAX_AGENT_TURNS=10
flag          --max-agent-turns 10
```

### `subagent_model`

provider:model a subagent runs on when its Agent call names none (unset: the conversation's own).
Sends a subagent's reading and searching to a cheaper model while main keeps its own: the files a subagent reads stay out of main's context, and their tokens are billed at the subagent model's price. An Agent call that names a model still gets that one, and the Agent tool's `model` parameter tells the model which one it gets when it names none. Read only when `agents` is on; then a model haest cannot use (an unknown provider, no key) fails the start, as `model` does, so nothing runs on a model you did not pick. A subagent gets the conversation's `effort`, fitted to its model.

- Takes: text
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_model = "openrouter:anthropic/claude-haiku-5.5"
variable      HAEST_SUBAGENT_MODEL=openrouter:anthropic/claude-haiku-5.5
flag          --subagent-model openrouter:anthropic/claude-haiku-5.5
```

### `max_agent_depth`

How deep agents nest, main = 0 (0 = no Agent tool).

- Takes: a whole number, 0 or more
- Default: `2`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_agent_depth = 1
variable      HAEST_MAX_AGENT_DEPTH=1
flag          --max-agent-depth 1
```

### `max_subagents`

Subagents running at once, across the tree (0 = no Agent tool).

- Takes: a whole number, 0 or more
- Default: `4`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   max_subagents = 8
variable      HAEST_MAX_SUBAGENTS=8
flag          --max-subagents 8
```

### `subagent_usd`

One subagent's spend (0 = no cap; it still counts on max_conversation_usd).

- Takes: a number, 0 or more
- Default: `1`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_usd = 0.5
variable      HAEST_SUBAGENT_USD=0.5
flag          --subagent-usd 0.5
```

### `subagent_steps`

One subagent's model calls (0 = no cap).

- Takes: a whole number, 0 or more
- Default: `50`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_steps = 25
variable      HAEST_SUBAGENT_STEPS=25
flag          --subagent-steps 25
```

### `subagent_minutes`

One subagent's wall clock (0 = no cap).

- Takes: a number, 0 or more
- Default: `15`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_minutes = 5
variable      HAEST_SUBAGENT_MINUTES=5
flag          --subagent-minutes 5
```

### `subagent_budgets`

Whether the Agent tool takes a budget {usd, minutes} for one subagent, its spend held on the conversation's budget while it runs and its time fitted to what is left of the turn: off, capped (each value only tightens subagent_usd and subagent_minutes) or main (main may ask for more than they are).
`off`: the Agent tool's parameters are Claude Code's. `capped`: each value only tightens `subagent_usd` and `subagent_minutes` (an absent one is the cap). `main`: the conversation's own agent may name a budget above those caps too, for a subagent it starts or resumes (`subagent_resumes`); a subagent's own Agent calls stay `capped`. Either way a spawn whose spend does not fit what is left of `max_conversation_usd`, or whose time does not fit what is left of the caller's turn, is refused with what is left, so the model can ask for less, and subagents running at once hold their spend together, so they cannot overshoot `max_conversation_usd` together. `subagent_steps` is never the model's to change. With `subagent_resumes` on, SendMessage takes the same `budget` for a resume, under the same rule. Before this took three words it was a switch; `true`, `false`, `on` and the like are refused now, and so is the flag with no word: write `capped` or `off`.

- Takes: one of `off`, `capped`, `main`
- Default: `off`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_budgets = "capped"
variable      HAEST_SUBAGENT_BUDGETS=capped
flag          --subagent-budgets capped
```

### `subagent_resumes`

How many times one subagent that ended may be resumed: main's SendMessage to it starts a new turn on its whole history, under a fresh subagent_usd, subagent_steps and subagent_minutes (0 = never).
While it is above 0, a subagent keeps its history when its turn ends, however it ended (an answer, a cap or a wind-down, an error, a stop), and its result says main can resume it and how many resumes are left. Main's SendMessage to it (or your message to it) starts its new turn on that message, in the background, with its context intact, and its answer arrives at main as a background subagent's does; a resume that ends early comes back stopped early, as any subagent does. Only main resumes one: another subagent's message to it is refused, telling it to ask main. It counts against `max_subagents` while it runs. With `subagent_budgets` on, main's SendMessage takes a `budget` as the Agent tool does, held on `max_conversation_usd` the same way. A resume that cannot start (no resumes left, too many subagents running, no budget left) is refused with why. A subagent's history is kept on disk beside the session file too (`<session id>.d/agents/`), so `haest --resume` can resume one that ended before; at most 32 hold their history in memory at once (the oldest is read back from disk when it is resumed), and /clear lets them go. A resumed turn is not durable (docs/limitations.md). 8 by default in every profile, bare included, as Claude Code, Codex and OpenCode continue a subagent that ended; 0 turns it off.

- Takes: a whole number, 0 or more
- Default: `8`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_resumes = 3
variable      HAEST_SUBAGENT_RESUMES=3
flag          --subagent-resumes 3
```

### `subagent_wake_minutes`

How long a subagent that ended may idle before main's SendMessage to it must say `wake_up: true`, in minutes, a fraction too: past it the provider's prompt cache has expired and a resume reads its whole history again at full price (unset: half a minute under the subagent's own cache lifetime, 4.5 on a 5m cache and 59.5 on a 1h one; 0 = never asked).
A message to a subagent that ended resumes it on its whole history, and the model provider's prompt cache holds that history only for so long: as long as the `cache` setting's `history` says for the subagent's model (`5m` by default, or `1h`). A resume past that pays full price for every token of it, so main's SendMessage is refused unless it sets `wake_up` to true once the subagent idled longer than `subagent_wake_minutes`, or, with it unset (the default), than its own cache lives less 30 seconds: 4 minutes 30 seconds on a five-minute cache, 59 minutes 30 seconds on an hour's, taken from the plan its last model call was sent with. The refusal says the cache is cold, about how many tokens a resume reads again (what the subagent's last model call read), and the flag. Its cache ages from when its last model call started, not from when the answer came back, and the idle time the refusal names from when its turn ended; each is the longer of what the monotonic clock and the wall clock say, so a laptop's sleep counts. A subagent kept warm (`cache` `keep_warm`) idles from its last ping instead, so it stays hot while the pings go on. Under it a resume needs no flag, whatever the ending (an answer, a cap, an error, a stop). A subagent whose history no cache holds is never asked, whatever this says: its model has no cache to lose (its price says a cache read costs no less than uncached input; one with no price is taken as cached), or its requests cache no history (`history = "off"`), unless its provider is taken to cache by itself (OpenAI's own API, and OpenRouter's models that take no breakpoint but Qwen's), which is taken to hold it for at least five minutes whatever `history` says: OpenRouter promises no provider's caching, so this errs towards asking for the flag. One a restart brought back from disk is taken as cold, since nobody knows how long it idled. Your own message to a subagent is never refused: it is your say. 0 turns the check off, and so does `subagent_resumes = 0`, which keeps no subagent to resume.

- Takes: a number, 0 or more
- Default: unset
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_wake_minutes = 10
variable      HAEST_SUBAGENT_WAKE_MINUTES=10
flag          --subagent-wake-minutes 10
```

### `subagent_omit_context`

Whether the Agent tool takes `omit_context`: a call that sets it true starts a subagent whose system prompt leaves out the instruction files `context` names (AGENTS.md, CLAUDE.md), for a self-contained read-only task whose prompt carries everything it needs.
On by default in every profile, `bare` included: without it, every subagent reads the same instruction files as main, fresh on each model call, so a conversation with large AGENTS.md or CLAUDE.md files pays for them again in every subagent. Off, or with `context` naming no files, the Agent tool's parameters are Claude Code's. With it on, a call may set `omit_context` to true: that subagent's system prompt keeps everything else (the tool guide, the workspace note, skills, the appended text and the subagent's own note) and drops only the instruction files. The parameter's description tells the model to set it only for a self-contained, read-only task (search, read, summarize) whose prompt carries everything it needs, and never for a subagent that edits files, builds, runs tests or commits, since the instruction files hold the rules for those. A subagent keeps its choice when main resumes it (`subagent_resumes`), after a restart too. Claude Code's `omitClaudeMd` is the same switch on an agent definition (its Explore agent sets it); haest has no agent definitions, so the model chooses per call. A host that embeds haest can also mark a kind of subagent that omits them by default (`SubagentTypes::with_kinds_omitting_context`), whatever this setting says. With `context = none` there is nothing to leave out, so the parameter is not offered and the Agent tool's schema stays as it was.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `true`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_omit_context = false
variable      HAEST_SUBAGENT_OMIT_CONTEXT=false
flag          --subagent-omit-context=false
```

### `subagent_isolation`

Whether the Agent tool takes `isolation`: a call that sets it to `worktree` starts a subagent in a git worktree of its own, so several can edit the same files at once.
Off by default, and on in the `claude` and `full` profiles; off, the Agent tool has no such parameter. It is offered under `workspace = real` only, and a call outside a git repository is refused. The worktree is made from the last commit in `.haest/worktrees/` of the repository, on a branch of its own (`haest/...`); the agents that subagent starts work in it too. When the subagent ends having changed nothing, the worktree and its branch are removed (files git ignores do not count); else both are kept, and its answer says where. It is a place to work, not a sandbox: a command can still reach the rest of the disk. An automation's `uses: agent` takes `isolation: worktree` whatever this says.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   subagent_isolation = true
variable      HAEST_SUBAGENT_ISOLATION=true
flag          --subagent-isolation
```

## Watching and driving

### `event_ring`

Frames kept for a peer that catches up on the conversation's stream, besides the running turn.

- Takes: a whole number, 0 or more
- Default: `1000`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   event_ring = 5000
variable      HAEST_EVENT_RING=5000
flag          --event-ring 5000
```

### `stdio`

Be driven by the parent process: requests in on stdin, frames out on stdout, no terminal.
One JSON object per line both ways, in haest-wire's format: `hello` first, then every frame of the conversation from the start, and a `reply` to each request (a turn's at its end). The parent may do everything a terminal may: turns (a person's input; one that says `"origin":"agent"` counts as another agent's, and runs no slash command), `interrupt`, model and effort changes, `clear`, `close`, and the answers to approval asks; and a `rewind` to a message a frame named by its `msg`, which drops what came after it from what the model reads next. haest runs until stdin closes, once what it was asked has finished, or until a `close`. Never from a file: a config file cannot turn a terminal into a pipe.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: its variable or its flag only, never a config file

```text
config.toml   (not in a file)
variable      HAEST_STDIO=true
flag          --stdio
```

### `background_session`

Start an interactive haest's conversation in the background and attach this terminal to it: Ctrl+D detaches, and the conversation goes on (haest attach comes back to it).
The conversation runs in a process of its own with no terminal, as `haest --bg` starts one, and this terminal attaches to it as `haest attach` does: Ctrl+D or /detach leaves it running, /stop ends it, and `haest ctl list` shows it. `--resume <id>` of a session that already runs in the background attaches to it instead of starting another. Each run is its own process: one that crashes takes no other conversation with it. It needs `workspace = real` (the sandbox keeps its edits in memory, where nothing attached could /apply them). Off, or with `-p`, `--json`, `--stdio` or a stdin that is not a terminal, haest runs as it always does. A haest-cli built without its `daemon` feature (on by default) notes that it is on and runs in the terminal. Never from a project's file: a repository cannot keep your conversation running after you leave.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   background_session = true
variable      HAEST_BACKGROUND_SESSION=true
flag          --background-session
```

### `control_socket`

A Unix socket another program on this machine reaches the conversation through (haest ctl): off, watch (its stream, a snapshot, the history) or command (turns, interrupts, changes and approval answers too).
The socket goes in `control_dir`, named after the conversation's stream id and readable by you only (the dir 0700, the socket 0600), with a discovery file beside it that `haest ctl list` reads; both go when haest exits. What arrives over a command socket is another program's input: it counts against `max_agent_turns`, and at an open prompt it waits for Enter. At a terminal, a command socket's programs are asked each approval too: the first answer counts, theirs or the one typed at the terminal, and the other side stops asking. Never from a project's file: a repository cannot open a socket into your conversation.

- Takes: one of `off`, `watch`, `command`
- Default: `off`
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   control_socket = "watch"
variable      HAEST_CONTROL_SOCKET=watch
flag          --control-socket watch
```

### `control_dir`

Where control sockets and their discovery files go (unset: &lt;data_dir>/control).

- Takes: a directory: `~/x` is under your home dir, `x` under the working dir
- Default: unset
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   control_dir = "~/.haest/control"
variable      HAEST_CONTROL_DIR='~/.haest/control'
flag          --control-dir '~/.haest/control'
```

### `broker_url`

A broker the conversation links to over a WebSocket (ws:// or wss://), so a fleet view elsewhere watches it; its token is the key HAEST_BROKER_TOKEN.
haest dials out: the first frame is `hello` with the token in it (never in the URL), the broker answers with the last seq it holds, and the stream resumes there; a link that drops is dialed again, after a random wait that doubles each try (at most 30 s), and so is one the broker goes silent on (haest pings a broker it has not heard from in 20 s, and gives up on it after 60 s of silence). A broker that refuses the token (close 4401 or 4408, or a 401 or 403 handshake) is not dialed again, and haest says so. Never from a project's file: a repository cannot send your conversation somewhere.

- Takes: a URL; one with an `@` past its host is refused: a URL parser ends the host at the first `/`, `?` or `#`, so a password holding one would send the rest of it, and the host after the `@`, to another host. Percent-encode the password (`/` as `%2F`, `?` as `%3F`, `#` as `%23`, `\` as `%5C`, `@` as `%40`). A URL with an `@` meant for its path or query cannot be used as it is: `%40` there makes another URL, which the server may or may not read the same. One with no host is refused too (`wss:///agents` or `wss://:8443/agents`, what an empty `${HOST}` makes): a parser takes the first part of its path for the host, or dials nothing
- Default: unset
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   broker_url = "wss://broker.example/agents"
variable      HAEST_BROKER_URL=wss://broker.example/agents
flag          --broker-url wss://broker.example/agents
```

### `broker_access`

What the broker may do: watch (the stream, a snapshot, the history) or command (turns, interrupts, changes and approval answers too).

- Takes: one of `watch`, `command`
- Default: `watch`
- Set in: your own config file, its variable, its flag; never a project's file or a profile

```text
config.toml   broker_access = "command"
variable      HAEST_BROKER_ACCESS=command
flag          --broker-access command
```

### `durable`

EXPERIMENTAL: keep every turn in the session file as it runs, so a turn a kill or a crash stopped goes on where it stopped with --resume (needs workspace real).
Experimental: it works and is tested, but needs more use before you rely on it. It needs `workspace = real`: the sandbox (the default) keeps its edits in memory, so a resumed turn would not find them, and haest refuses to start with it. Each turn of the main conversation is a durable run under the key `<session id>/<n>`: its records (`run`, `turn`, `run_end`) go in the session file beside the conversation's own, and a tool with side effects starts only once its call is written there. `haest --resume <id>` with this on goes on with a last turn that never ended: a model answer that landed is not asked for again, a tool call whose result landed does not run again, and a call cut off is answered as its tool says (a read runs again, anything else is reported as interrupted). A turn that ended is not run again, and the human's interrupt (Esc, Ctrl+C) ends a turn. A subagent's turn is not durable. On, main also has the Wait tool: a turn that waits for a time or an event ends waiting, and goes on when the time comes, when the event is sent (`haest ctl wake`, or `--resume <id> --wake EVENT[=PAYLOAD]`) or when a message comes in, after a restart too; `-p` does not wait (exit code 75). Off, a resumed session goes on as any session does: a call its last turn left without a result is answered as interrupted.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   durable = true
variable      HAEST_DURABLE=true
flag          --durable
```

## Terminal

### `spinner`

A spinner line on stderr while a turn works or your /compact runs, saying what it does (thinking, the tool call that runs, compacting) and for how long: auto (drawn when stderr is a terminal) or off.
auto draws it only when stderr is a terminal and stdout is the terminal or a file, so `-p` at a terminal has it and stdout stays the answer alone. Not through a pipe (`| tee out.md`: the answer would reach the screen after the spinner took its row), at a `TERM=dumb` terminal, with `--json` or `--stdio`, while the prompt is open (`haest attach` keeps it open during a turn), or while haest asks you something. Work no model or tool call shows (an automatic compaction, the hooks between steps) reads `working` once it has lasted half a second. The model's thinking, when its text streams, takes the spinner's place, and the spinner comes back once it pauses.

- Takes: one of `auto`, `off`
- Default: `auto`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   spinner = "off"
variable      HAEST_SPINNER=off
flag          --spinner off
```

### `markdown`

How the answer shows when stdout is a terminal: auto (drawn as markdown: tables, code blocks, lists, headings, emphasis, links; not at TERM=dumb) or off (what a pipe gets). Whatever this says, a file gets the model's text byte for byte, a pipe that text with control characters as escapes, a --json stream its JSON.
`haest -p ... > out.md` writes the model's text byte for byte whatever this says. Drawn, a table gets box borders and its columns aligned; one wider than the terminal wraps its cells at their spaces, and one whose words do not all fit even so shows each row as `header: value` lines. A code block is never wrapped or reflowed, and its code is colored by its language (in the `theme`'s colors) when the fence names one haest knows. A link shows its URL after its text, and is a link the terminal opens when the terminal is known to support them (OSC 8; `FORCE_HYPERLINK=1` or `0` decides for any terminal). The answer is drawn a block at a time, once nothing after it can change it: a paragraph, a table or a quote at the blank line after it, a list item when the next one starts, a code block line by line. Whatever is left when the turn ends, fails or is interrupted is drawn then. Since each block is drawn on its own, a link by reference (`[text][name]`) shows as written and its `[name]: url` line shows dimmed where it is, unless both are in one quote or list.

- Takes: one of `auto`, `off`
- Default: `auto`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   markdown = "off"
variable      HAEST_MARKDOWN=off
flag          --markdown off
```

### `term_status`

Tell the terminal what haest is doing, as an escape sequence it shows where it likes (a tab, a badge), never as text: auto (working, waiting for you, done, failed, and a progress bar where the terminal draws one) or off.
auto reports only when stderr is a terminal that is not `TERM=dumb` (nor the Linux console, which prints what it does not know), and never with `--json` or `--stdio`; stdout may go anywhere. Under GNU screen (`STY` set, or a `TERM` starting `screen` outside tmux), in tmux or not, auto reports nothing: screen passes no report on whole. The report is OSC 7501, the Program Status Protocol: `working` while a turn runs, with what it does (thinking, or the name of the tool that runs, never its input), changed only when that changes, and while your /compact runs (`compacting`); `blocked` while an approval waits for you (it names the tool, never the command); `done` when the turn answered, `error` when it failed, `idle` when you interrupted it or the /compact ended. `-p` leaves its `done` or `error` for the terminal to keep; any other exit clears the status. A terminal that does not know OSC 7501 ignores it (a VTE before 0.54 would print it, so it gets none). Under tmux, which drops OSC 7501, the report goes through its passthrough as the pane's own record, and needs `set -g allow-passthrough all`: with `on`, tmux passes it only from a pane in the window on the screen, so a haest in another window would leave its `working` behind. `all` lets any program in a pane you do not see send escape sequences to the terminal too. The progress bar (OSC 9;4, an indeterminate bar while a turn runs) goes only where it is known to be drawn: Ghostty 1.2+, iTerm2 3.6.6+, WezTerm builds from 2025-02-10, Windows Terminal, VS Code 1.97+ (its `${progress}` tab title), Konsole 26.04+, Ptyxis 48+; never under tmux, which hands it on to terminals that show OSC 9 as a notification.

- Takes: one of `auto`, `off`
- Default: `auto`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   term_status = "off"
variable      HAEST_TERM_STATUS=off
flag          --term-status off
```

### `ui`

How an interactive haest draws itself at a terminal: line (the answer and its work as lines, a line editor for the prompt) or tui (a pane at the bottom: a composer, a status row, approval asks and the answer's ANVIL questions; every finished line goes above it into the terminal's own scrollback).
`tui` keeps the terminal's own scroll, search and copy, and the transcript stays there after you quit: the pane owns only the bottom rows, never the whole screen. The answer is drawn as `markdown` says, when line mode draws it (a code line and a list item as they come, a paragraph, a table or a quote once whole), at the terminal's width then; what is still being written shows in the pane. The composer takes several lines (Shift+Enter where the terminal tells it apart, Alt+Enter or Ctrl+J everywhere; under tmux Shift+Enter is Enter, and the status row names Ctrl+J between turns), pastes as typed text, completes slash commands with Tab, and shares the prompt's history file. A line typed while a turn runs is sent at once, counted in the status row until it lands, and `queued_input` says whether it joins the turn at its next step (the default) or waits for the turn's end; a slash command typed then waits, counted too, and runs once the turn ends. The status row says what the turn or your /compact does and for how long, what waits, the background jobs and subagents running, the turn's tokens and cost (the cost line, which line mode writes after each turn) and the model. An approval ask is answered in the pane as at the line prompt: y, a (always) or n, then Enter (Enter alone is no; Esc and Ctrl+D give no answer, which denies it; what was typed before the ask showed answers nothing); a peer's answer still wins first. The answer's ANVIL questions are answered there too, and Esc or Ctrl+D leaves them, as Ctrl+D does at the line prompt. Ctrl+C, Ctrl+D and Ctrl+Z mean what they mean at the line prompt (after Ctrl+Z the terminal is the shell's, and `fg` draws the pane again). The terminal is put back as it was on every way out: quitting, a panic that ends haest (said once the terminal is back; one that is caught leaves the pane up), the second Ctrl+C (the answer it cut off stays in the transcript), and SIGTERM, SIGHUP or SIGQUIT, which then end haest by that signal as ever. Resizing redraws the pane where the terminal moved it (a pane drawn on another terminal than haest's controlling one is told of no resize, and follows it at its next draw); lines already in the scrollback are not drawn again at the new width. `-p`, `--json`, `--stdio`, `haest ctl` and a background session's own process draw lines whatever this says (the `--ui tui` flag gets a note why); an interactive run that cannot draw the pane (stdin, stdout or stderr not a terminal, `TERM=dumb`, a terminal under 20x5) says so and draws lines.

- Takes: one of `line`, `tui`
- Default: `line`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   ui = "tui"
variable      HAEST_UI=tui
flag          --ui tui
```

### `wake_on_arrival`

When a turn haest did not start for you (a background subagent's or job's end, another program's message) starts while the prompt waits for you: auto (at once, by itself) or off (once you press Enter).
With auto, the prompt gives way to that turn and comes back after it on what you had typed. In the TUI's pane the composer stays open meanwhile: the turn's lines go above the pane as any turn's, the status row shows it, and Enter sends your line as during any turn (`queued_input`). At the line prompt the prompt's row goes and the turn is drawn as any turn. Ctrl+C stops the turn, and an approval it asks is asked at once, as is one a background subagent asks while the prompt waits. Such a turn spends as any turn does, and the gate on turns you did not start (`max_agent_turns`) still bounds how many run in a row. A quit you asked for (one Ctrl+D, warned of what it drops) is decided first: what arrives meanwhile waits for Enter. The line prompt gives way only where it can print above itself (stdin and stdout are terminals, and `TERM` is not `dumb`, `cons25` or `emacs`; `NO_COLOR` makes no difference): elsewhere it waits for Enter whatever this says. During a history search (Ctrl+R) it gives way once the search ends; an approval that has waited half a second for that says so, and is asked once Enter ends your line instead. A turn this process suspended (`durable`) still starts none on top of it. `-p`, `--json`, `--stdio`, `haest attach` and a background session are not changed: they never wait for Enter.

- Takes: one of `auto`, `off`
- Default: `auto`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   wake_on_arrival = "off"
variable      HAEST_WAKE_ON_ARRIVAL=off
flag          --wake-on-arrival off
```

### `queued_input`

What becomes of a message you send while a turn runs (typed in the TUI's pane, sent by haest attach, haest ctl send or another program): steer (it joins the turn at its next step) or after_turn (it waits for the turn to end and runs as a turn of its own).
The next step comes after the tool calls that run, or after an answer that would have ended the turn, which then goes on with your message: a long tool call (a five-minute command) is not cut short for it, so the message lands once that call ends. A slash command typed during a turn is never sent to the model: it runs once the turn ends. In the TUI's pane a line goes as you press Enter, counted in the status row until it lands; stopping the turn (Esc, Ctrl+C) before it landed puts it back in the composer, unsent. What a background job or subagent sends is not changed. At the line prompt nothing is read while a turn runs, whatever this says: the line editor and the turn would fight for the terminal (see limitations).

- Takes: one of `steer`, `after_turn`
- Default: `steer`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   queued_input = "after_turn"
variable      HAEST_QUEUED_INPUT=after_turn
flag          --queued-input after_turn
```

### `theme`

The colors haest draws in at a terminal: ansi (the terminal's own 16), one of bat's themes (catppuccin-mocha, dracula, github, ...; /theme lists them) or a .tmTheme file of your own in &lt;config dir>/themes, by its file name. Spelled in any case, spaces and punctuation ignored.
A theme colors code (in the answer's code blocks and in a tool call's diff), the accent (inline code, the mark before your prompt), what says how something went (a call that worked or failed, a warning) and the tints under a diff's changed lines, under a code block in the answer and under your turn. `ansi`, the default, follows the terminal's own theme, light or dark. A theme with a background of its own colors all of these from its own colors, and a light one gets light tints; haest never paints the terminal's background, so a theme reads as meant on a background like its own. 24-bit where `COLORTERM` is `truecolor` or `24bit`, else each color is the 256-color palette's nearest. `NO_COLOR`, a pipe, `--json` and `--stdio` get no color whatever this says. A name haest has no theme for, or a file it cannot read as one, is named in one warning and haest draws in `ansi`. `/theme` lists the themes, grouped by the background they are made for (your terminal's own colors, then your terminal's side of dark and light, then the other side's), and shows a sample turn in the one you pick (an edit's diff, the test run that fails after it, an answer with code), on the spot; it never writes your config file, so it prints the line that keeps it.

- Takes: text
- Default: `ansi`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   theme = "dracula"
variable      HAEST_THEME=dracula
flag          --theme dracula
```

## Paths

### `data_dir`

Sessions, history and spill files (unset: $XDG_DATA_HOME/haest, else ~/.local/share/haest).

- Takes: a directory: `~/x` is under your home dir, `x` under the working dir
- Default: `~/.local/share/haest`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   data_dir = "~/.haest/data"
variable      HAEST_DATA_DIR='~/.haest/data'
flag          --data-dir '~/.haest/data'
```

### `config_dir`

config.toml, providers and mods (unset: $XDG_CONFIG_HOME/haest, else ~/.config/haest).

- Takes: a directory: `~/x` is under your home dir, `x` under the working dir
- Default: `~/.config/haest`
- Set in: its variable or its flag only, never a config file

```text
config.toml   (not in a file)
variable      HAEST_CONFIG_DIR='~/dotfiles/haest'
flag          --config-dir '~/dotfiles/haest'
```

### `debug`

Log what haest does under the hood.

- Takes: `true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`
- Default: `false`
- Set in: a config file (yours, or a trusted project's), a profile, its variable, its flag

```text
config.toml   debug = true
variable      HAEST_DEBUG=true
flag          --debug
```

## Profiles

`profile` picks a named set of settings. It sits over the config files and
under the variables and flags. A `[profiles.<name>]` table in a config file
adds to a built-in profile (its keys win) or makes a new one:

```toml
profile = "review"

[profiles.review]
tools = ["read", "grep", "glob"]
```

[`profile`](#profile) says what each built-in profile is for.

### `claude` (built in)

| Setting | Value |
|---|---|
| [`context`](#context) | `agents,claude` |
| [`skills`](#skills) | `all` |
| [`skill_catalog`](#skill_catalog) | `true` |
| [`tools`](#tools) | `all` |
| [`agents`](#agents) | `true` |
| [`tool_guidance`](#tool_guidance) | `true` |
| [`monitor`](#monitor) | `true` |
| [`loops`](#loops) | `true` |
| [`automations`](#automations) | `true` |
| [`web_search`](#web_search) | `native` |
| [`clamp_max_tokens`](#clamp_max_tokens) | `true` |
| [`mcp`](#mcp) | `true` |
| [`workspace`](#workspace) | `real` |
| [`env_passthrough`](#env_passthrough) | `all` |
| [`ui`](#ui) | `tui` |
| [`max_turn_steps`](#max_turn_steps) | `0` |
| [`max_turn_usd`](#max_turn_usd) | `0` |
| [`max_turn_minutes`](#max_turn_minutes) | `0` |
| [`max_turn_tokens`](#max_turn_tokens) | `0` |
| [`max_request_tokens`](#max_request_tokens) | `0` |
| [`max_agent_turns`](#max_agent_turns) | `0` |
| [`max_agent_depth`](#max_agent_depth) | `3` |
| [`max_subagents`](#max_subagents) | `20` |
| [`subagent_usd`](#subagent_usd) | `0` |
| [`subagent_minutes`](#subagent_minutes) | `0` |
| [`subagent_isolation`](#subagent_isolation) | `true` |

### `full` (built in)

| Setting | Value |
|---|---|
| [`context`](#context) | `agents,claude` |
| [`skills`](#skills) | `all` |
| [`skill_catalog`](#skill_catalog) | `true` |
| [`tools`](#tools) | `all` |
| [`agents`](#agents) | `true` |
| [`tool_guidance`](#tool_guidance) | `true` |
| [`monitor`](#monitor) | `true` |
| [`loops`](#loops) | `true` |
| [`automations`](#automations) | `true` |
| [`web_search`](#web_search) | `native` |
| [`clamp_max_tokens`](#clamp_max_tokens) | `true` |
| [`mcp`](#mcp) | `true` |
| [`workspace`](#workspace) | `real` |
| [`env_passthrough`](#env_passthrough) | `all` |
| [`ui`](#ui) | `tui` |
| [`max_turn_steps`](#max_turn_steps) | `0` |
| [`max_turn_usd`](#max_turn_usd) | `0` |
| [`max_turn_minutes`](#max_turn_minutes) | `0` |
| [`max_turn_tokens`](#max_turn_tokens) | `0` |
| [`max_request_tokens`](#max_request_tokens) | `0` |
| [`max_agent_turns`](#max_agent_turns) | `0` |
| [`max_agent_depth`](#max_agent_depth) | `3` |
| [`max_subagents`](#max_subagents) | `20` |
| [`subagent_usd`](#subagent_usd) | `0` |
| [`subagent_minutes`](#subagent_minutes) | `0` |
| [`subagent_isolation`](#subagent_isolation) | `true` |
| [`anvil`](#anvil) | `choice,gallery,input,scale` |
| [`thinking_display`](#thinking_display) | `summarized` |

### `freehand` (built in)

| Setting | Value |
|---|---|
| [`tools`](#tools) | `bash` |
| [`monitor`](#monitor) | `false` |
| [`loops`](#loops) | `false` |
| [`automations`](#automations) | `false` |
| [`tool_guidance`](#tool_guidance) | `false` |
| [`code`](#code) | `false` |
| [`agents`](#agents) | `false` |
| [`web_search`](#web_search) | `off` |
| [`image`](#image) | `false` |
| [`mcp`](#mcp) | `false` |
| [`mods`](#mods) | `false` |
| [`project_mods`](#project_mods) | `false` |
| [`context`](#context) | `none` |
| [`skills`](#skills) | `none` |
| [`anvil`](#anvil) | `none` |
| [`workspace`](#workspace) | `real` |
| [`timeouts`](#timeouts) | `{ bash_yield = "off" }` |
| [`history_file`](#history_file) | `true` |
| [`meter`](#meter) | `true` |
| [`max_turn_steps`](#max_turn_steps) | `0` |
| [`max_turn_usd`](#max_turn_usd) | `0` |
| [`max_turn_minutes`](#max_turn_minutes) | `0` |
| [`max_turn_tokens`](#max_turn_tokens) | `0` |
| [`max_request_tokens`](#max_request_tokens) | `0` |
| [`compact_at`](#compact_at) | `0` |
| [`system_prompt`](#system_prompt) | `You work on the user's task in a computer you reach through Bash: it runs a shell command and returns what it printed. There is no required workflow. You decide how to explore, what to read, when to write code, when to test and when the task is done. Use any program the machine has, write scripts when they save you steps, and run several commands in one call when that is quicker. Every call costs tokens and time, so spend them where they help. When the task is done, end your turn with the answer the user asked for.` |
