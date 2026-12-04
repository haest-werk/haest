# haest

One Rust agent loop and tool harness. A model call, the tools it asks for, the
results fed back, until the model answers without tools. Two hosts embed it:
the `haest` CLI and brain.

New here: [docs/quickstart.md](https://github.com/haest-werk/haest/blob/main/docs/quickstart.md)
(the command and an embedded host, five minutes each), then
[docs/howto.md](https://github.com/haest-werk/haest/blob/main/docs/howto.md) (one recipe per
task). Decisions and status live in
[PLAN.md](https://github.com/haest-werk/haest/blob/main/PLAN.md), what is not built yet in
[ROADMAP.md](https://github.com/haest-werk/haest/blob/main/ROADMAP.md), working rules in
[CONTRIBUTING.md](https://github.com/haest-werk/haest/blob/main/CONTRIBUTING.md),
what each release changed in
[CHANGELOG.md](https://github.com/haest-werk/haest/blob/main/CHANGELOG.md).

On crates.io as [`haest`](https://crates.io/crates/haest) (docs on
[docs.rs](https://docs.rs/haest/)), source at
[github.com/haest-werk/haest](https://github.com/haest-werk/haest/).

## Crates

| Crate | What |
|---|---|
| `haest-core` | the loop and the contracts: messages, `Provider`, `Tool`, `Fs`, `Workspace`, `AgentHooks`, events; turn guard, caps, ledger, thresholds (a host's own beside the guard's nudge, the ledger's warning, compaction and wind-down, opt-in), session log, compaction, task board |
| `haest-http` | the HTTP seam (`HttpClient`) the model calls, GenerateImage and the GitHub tracker send through, and its default over reqwest and rustls; the one place haest builds a reqwest client. WebFetch sends through a guarded client of its own, MCP servers through rmcp's |
| `haest-providers` | Anthropic Messages, OpenAI Chat Completions (any compatible server, OpenRouter), OpenAI Responses; `providers.json`; the model catalog; requests over any `HttpClient` |
| `haest-workspace` | the real disk and bash, or a bashkit sandbox over a copy-on-write overlay (or over any `Fs`) whose edits are a change set the human reviews and applies |
| `haest-tools` | Read, Write, Edit, Glob, Grep, Bash (+ background jobs), WebFetch, tasks, ToolSearch, Skill, Agent / SendMessage / StopAgent, GenerateImage |
| `haest-mcp` | MCP client: stdio and streamable HTTP servers, their tools as haest tools |
| `haest-code` | embedded QuickJS, the one engine all of haest's JavaScript runs on: the Code tool, the sandbox `js` command, and (through `haest-bridges`) mod files |
| `haest-mods` | mods: change how haest behaves without forking it, in Rust: native mods, hooks bound per event, the events' protocol (payloads and decisions, typed once), approvals, plan mode and ANVIL questions (off until asked). Links no script engine |
| `haest-bridges` | mods and hooks written outside Rust, speaking haest-mods' protocol, one feature per bridge: `js` runs `.js`/`.ts` mod files in embedded QuickJS and reloads a conversation's mod files as they change (`mod_reload`); `shell` runs a command per event (`ShellHook`), `http` POSTs each event to a URL (`HttpHook`), both in haest's JSON or Claude Code's hook JSON, so Claude Code hook scripts run as they are |
| `haest-ts` | the one TypeScript stripper Code, `js` and mod files share |
| `haest-settings` | the settings as plain typed values (`Settings::bare`), no files, no environment, no flags |
| `haest-config` | the opt-in loader, a builder (`Loader`): TOML files, `HAEST_*` variables and flags in the order a host adds them, profiles, trust; plus what the runtime is handed beside the settings (keys, `providers.json`, `.mcp.json`, a child's environment) |
| `haest-runtime` | a whole conversation built from what a host hands it, behind its `Ui`; what the CLI is made of |
| `haest-prompt` | opt-in: the system prompt as the host's Jinja template, rendered by MiniJinja the way Hugging Face chat templates are; it sees haest's built sections, the model's catalog row (`family`, `tier`, `generation`), the tools and the host's own values |
| `haest-durable` | EXPERIMENTAL, opt-in: durable turns kept in the conversation's own session file (`SessionRunStore`, `DurableSession`), so a turn a kill, a crash or a deploy stopped part way goes on where it stopped when the session is resumed; the Wait tool (`WaitTool`), whose turn waits for a time or an event and goes on after a restart too, and `TimerWaker`, the in-process waker. haest-runtime's `durable` feature and setting, the CLI's `--durable` |
| `haest-wire` | the wire format another program reads and drives a conversation with: the envelope around its events (`v`, `sid`, `seq`, `ts`, `path`), the requests a peer sends, a replay ring with gaps, an NDJSON codec; serde only |
| `haest-session` | a conversation another program watches and drives while it runs: the session driver (one turn at a time, input mid-turn steered in, the rest queued through the turn gate), its handle (`Backend`), a numbered stream every subscriber reads with catch-up and one `gap` when it falls behind, approval asks answered over it |
| `haest-transport` | the session served to another program: one connection's rules (`hello`, a reply per request, the stream as asked for, the access check) over any line source and sink, and `Peer`, the asking side; `Stdio` for a parent process (feature `stdio`), `UnixSocket` for programs on this machine (feature `unix`), `Broker` to dial out to a broker (feature `broker`) |
| `haest-acp` | haest as an Agent Client Protocol agent: an editor (Zed's agent panel, JetBrains, any ACP client) drives whole conversations over stdin and stdout, its prompts as turns, tool calls with their kinds, files and diffs, approval asks as permission requests, plan mode as a mode; the host says how a conversation is built for a directory (`Conversations`). `haest acp` serves it |
| `haest` | the facade a host depends on: `use haest::...` |
| `haest-cli` | the `haest` binary |
| [`haest-issues`](https://github.com/haest-werk/haest/tree/main/crates/haest-issues/) | experimental, and an example of how to write tools: issue-tracker tools over one trait, for GitHub Issues and markdown board cards. Not in the `haest` facade: depend on it directly |
| [`haest-gui`](https://github.com/haest-werk/haest/tree/main/crates/haest-gui/) | experimental: the `haest-gui` app, a native window (GPUI, macOS) onto the haests running on this machine over their control sockets: the stream, a turn timeline, the subagent tree, one approval queue. Not in the `haest` facade and not in the workspace: `cargo install haest-gui` |

## haest features

`haest::core` is always there: its key types at the root (`haest::Agent`,
`haest::Tool`) and in `haest::prelude` (glob-import that one), its modules under
`haest::core` (`haest::core::fs`, `haest::core::session`). The rest is opt-in,
each part a module of its name (`haest::workspace` is always the workspace crate):

| Feature | Brings | Default |
|---|---|---|
| `http` | `haest::http` (the HTTP seam: `HttpClient`, how every model request travels; not WebFetch's or MCP's clients); on with `providers` and `tools` | yes |
| `reqwest` | the default `HttpClient`, `haest::http::ReqwestClient`, over reqwest and rustls. Off, a host hands the providers its own client; `tools` and `mcp` build reqwest anyway (WebFetch and rmcp run on it) | yes |
| `providers` | `haest::providers` | yes |
| `workspace` | `haest::workspace` | yes |
| `tools` | `haest::tools` | yes |
| `mcp` | `haest::mcp` | yes |
| `rmcp` | `haest::mcp::rmcp` and `McpHub::connect_transport` (an MCP server over a transport the host opened; rmcp's types in haest's API); turns on `mcp` | no |
| `code` | `haest::code` (the Code tool, the sandbox `js` command) | yes |
| `mods` | `haest::mods` (native mods and hooks, approvals, plan mode, ANVIL; no script engine) | yes |
| `bridge-js` | `haest::bridges` (`.js`/`.ts` mod files in embedded QuickJS, reloaded as they change); turns on `mods` | yes |
| `bridge-shell` | `haest::bridges::ShellHook`: a hook that is a command run on the host per event, JSON on its stdin and stdout, in haest's dialect or Claude Code's; turns on `mods` | no |
| `bridge-http` | `haest::bridges::HttpHook`: a hook behind a URL, a POST per event through `haest::http`, in the same two dialects; turns on `mods` and `http` | no |
| `settings` | `haest::settings` (the values, plain) | yes |
| `config` | `haest::config` (the loader: files, variables, flags, profiles, trust) | no |
| `runtime` | `haest::runtime` (the conversation built from what it is handed) and everything above but `config` | no |
| `testing` | `haest::core::testing` (a scripted model that records every request, for a host's tests); with `providers` `haest::providers::testing` (a fake HTTP client, SSE bodies), with `http` `haest::http::testing::Server` (an HTTP server on 127.0.0.1). For `dev-dependencies` only: every `testing` module and feature in haest is outside semver and changes in any release | no |
| `wire` | `haest::wire` (the envelope, requests, replay ring, NDJSON codec) | no |
| `session` | `haest::session` (the session driver, its handle and stream); with `runtime`, the whole conversation as one | no |
| `transport` | `haest::transport` (the session served to another program, over any line source and sink) | no |
| `transport-stdio` | `haest::transport::Stdio` (a parent process drives the conversation over stdin and stdout) | no |
| `transport-unix` | `haest::transport::UnixSocket` (programs on this machine watch or drive the conversation over a Unix socket) | no |
| `transport-broker` | `haest::transport::Broker` (the conversation dials out to a broker over a WebSocket; pulls a WebSocket client on rustls) | no |
| `prompt` | `haest::prompt` (the system prompt as the host's Jinja template); with `runtime`, `RuntimeInputs::with_prompt_template` renders it before every model call | no |
| `durable` | EXPERIMENTAL: `haest::durable` (durable turns in the session file); with `runtime`, the `durable` setting makes every turn of main one. Off unless a host turns it on, then off unless the setting is | no |
| `acp` | `haest::acp` (haest as an Agent Client Protocol agent: `AcpAgent` serves an editor over stdin and stdout); turns on `runtime` and `session`. The protocol's crate turns on serde_json's `preserve_order` for the whole build: every `serde_json::Map`, yours too, keeps keys in insertion order, not sorted | no |

```toml
[dependencies]
haest = "0.10"
# or, the whole conversation with haest's own files, variables and flags (the CLI's way):
# haest = { version = "0.10", features = ["runtime", "config"] }
# or, a host with its own HTTP client, files and tools (the notebook example);
# `tools` still builds reqwest for WebFetch, so drop it too for a tree with none:
# haest = { version = "0.10", default-features = false, features = ["providers", "workspace", "tools", "settings"] }
```

## Run the CLI

```sh
brew install haest-werk/tap/haest     # macOS, Linux; prebuilt, puts `haest` on your PATH
cargo install haest-cli               # or from source (Unix only); every release's page has a shell installer too
export OPENROUTER_API_KEY=...         # openrouter: models; anthropic: takes ANTHROPIC_API_KEY, openai: OPENAI_API_KEY
export HAEST_ANTHROPIC_API_KEY_COMMAND='pass show anthropic'  # or: HAEST_ first, a _COMMAND prints the key (docs/environment.md)
haest -p "say hi"                     # bare: a model and nothing else
haest --tools read,grep,glob -p "what is this project?"
haest --profile claude                # a conversation with what haest reads of Claude Code
haest --resume                        # continue the latest session in this directory
haest --ui tui                        # a pane at the bottom of the terminal (or ui = "tui"); the transcript goes into its scrollback
haest --theme dracula                 # one of bat's 32 themes or a .tmTheme of your own; /theme picks one on the spot
haest --durable -w real -p "migrate"  # EXPERIMENTAL: each turn kept in the session file as it runs (not in the sandbox)
haest -r <id> --durable -w real -p    # a turn a kill stopped part way goes on where it stopped
haest -r <id> --durable -w real --wake deploy='{"ok":true}' -p   # EXPERIMENTAL: a turn that waits for the event goes on
haest ctl wake <id> deploy '{"ok":true}'   # the same, to a haest running with control_socket = "command"
haest --stdio                         # driven by a parent process: wire requests on stdin, frames on stdout
haest ctl events <id> --follow        # watch a haest running with control_socket = "watch" (haest ctl list finds it)
haest --bg -w real "fix the build"    # the conversation runs on in the background: prints its id
haest attach [id]                     # open it in this terminal (several may): Ctrl+D detaches, /stop ends it
haest ctl logs <id> --follow          # its log; haest ctl stop <id> ends it
HAEST_BACKGROUND_SESSION=true haest -w real   # every interactive haest runs in the background and attaches
haest --broker-url wss://broker.example/agents   # a broker watches the conversation; its token is HAEST_BROKER_TOKEN
haest acp --profile claude            # an editor's agent (Zed, JetBrains): docs/howto.md, "Use haest from Zed (ACP)"
haest settings                        # every setting, its value and where it came from
haest models                          # the models haest knows
```

From a checkout, `cargo run -p haest-cli --` takes the same arguments. Every
provider's key and endpoint variable is in
[docs/environment.md](https://github.com/haest-werk/haest/blob/main/docs/environment.md#provider-keys).

## Settings

haest starts bare: no tools, no instruction files, no skills, no MCP, no mods,
no web search, in the sandbox. Every brake is on: approvals, turn caps and
conversation caps. A run gets what you turn on. New behaviour is opt-in too:
`wind_down_at = 0.8` stops new subagents at 80% of a cap and tells the model
once to conclude; it is off unless set, the `claude` profile included.

Every setting has one name, written three ways:

| Where | Spelled | Example |
|---|---|---|
| `config.toml` | snake_case | `skill_catalog = true` |
| the environment | `HAEST_` + upper snake | `HAEST_SKILL_CATALOG=1` |
| the command line | kebab-case | `--skill-catalog` |

The `haest` command reads these layers, each winning over the ones before it:

1. the bare defaults (`$XDG_DATA_HOME` / `$XDG_CONFIG_HOME` move their dirs)
2. `~/.config/haest/config.toml` (`$XDG_CONFIG_HOME/haest`; `HAEST_CONFIG_DIR` or `--config-dir` moves it)
3. the project's `.haest/config.toml` (the nearest from here up), only inside `trusted_dirs`
4. the profile (`profile = "claude"`, `HAEST_PROFILE`, `--profile`)
5. `HAEST_*` variables
6. flags

`haest settings` shows each value and the layer it came from; it takes the same
flags (`haest settings --profile claude`). `haest --help` lists every flag with
its variable. A switch alone is on (`--mcp`); `--mcp=false` turns off what a
file turned on (the `=` is required, so a prompt after the flag stays the
prompt). A list is a comma list or a TOML array, plus `all` and `none`. An
unknown key or a bad value is an error that names the file, variable or flag.

```toml
# ~/.config/haest/config.toml
tools = ["read", "grep", "glob", "bash"]
context = ["agents"]
trusted_dirs = ["~/projects"]

[env]
GH_TOKEN = "${GITHUB_TOKEN}"

[profiles.review]
tools = ["read", "grep", "glob"]
```

The rest is in `docs/`:

| Doc | What |
|---|---|
| [docs/quickstart.md](https://github.com/haest-werk/haest/blob/main/docs/quickstart.md) | the command (a key, tools, a hook script, a mod file) and an embedded host (one turn, a hook), five minutes each |
| [docs/howto.md](https://github.com/haest-werk/haest/blob/main/docs/howto.md) | one recipe per task, as a config entry, a mod file and Rust: guard a tool, keep a turn going, a mod file's tool, reload mod files, tools that change, compaction, the prompt cache, a URL hook |
| [docs/settings.md](https://github.com/haest-werk/haest/blob/main/docs/settings.md) | every setting: what it does, what it takes, its default, where it may be set, and an example in all three spellings; the built-in profiles. Written from the registry, so it is always the code's |
| [docs/environment.md](https://github.com/haest-werk/haest/blob/main/docs/environment.md) | the variables haest reads (`HAEST_*`, `HOME`, the XDG dirs, provider keys), what a process haest starts gets (`env_passthrough`), passing a variable on purpose (`-E`, `[env]`), `${NAME}` in config files, recipes |
| [docs/extending.md](https://github.com/haest-werk/haest/blob/main/docs/extending.md) | every way to change the agent while it runs: the host's `AgentHooks`, mods and their events, hooks bound per event in a `HookSet`, tools that change (`LiveTools`), compaction from a hook (an auto-compact mod file and its Rust twin), the prompt cache policy, mod files and their reloading, hooks in another process (`ShellHook`, `HttpHook`); which form to use |
| [docs/examples/](https://github.com/haest-werk/haest/tree/main/docs/examples/) | every runnable example, one line each, and the files: a whole `config.toml`, a project's `.haest/config.toml`, `.mcp.json`, `providers.json`, `HAEST_*` exports, a Claude Code hook script, a mod file; each run or loaded by a test |

### Trust

A repo's own files are someone else's code. Its `.haest/config.toml`, its
`.mcp.json` (it names commands to start) and its `.haest/mods` (they run) are
read only when the working dir is inside a `trusted_dirs` entry. `trusted_dirs`
comes from your own `config.toml`, `HAEST_TRUSTED_DIRS` or `--trusted-dirs`,
never from a project's file or a profile: a repo cannot trust itself.
`config_dir` comes only from the environment or a flag. Codex does the same
(`projects.<path>.trust_level`).

### The `claude` profile

`--profile claude` turns on what haest reads of Claude Code: AGENTS.md and the
CLAUDE.md family, skills from `.agents`, `.claude` and installed plugins, the
skill catalog, every built-in tool, subagents, native web search, the project's
MCP servers (in a trusted dir), the real workspace, and your whole environment
for what haest starts (`env_passthrough = all`). It is NOT parity: haest
does not read Claude Code's agents, commands, hooks, permissions, user or
plugin MCP servers, `@` imports, rules, memory or output styles. Claude
Code's hook scripts do run as they are when you bind them with the `hooks`
setting (`dialect = "claude"`).

That context costs tokens on every call. One "reply ok" turn on this machine
(2026-11-10, claude-sonnet-5.5): bare sent 179 input tokens ($0.0004),
`--profile claude` sent 45,764 ($0.11).

## Background jobs, sessions, files

Background jobs (`run_in_background` on Bash, with BashOutput and KillShell)
exist only in the real workspace; haest kills them when it exits on its
own. A kill (`kill -9`) or a crash leaves it no chance: a job, or a command
still running in the foreground, runs on, unwatched. A job that
exits, a subagent's message for main or a background subagent's answer is a
turn you did not start: during a turn it is read at the turn's next step; at
the prompt it is announced above the line you are typing and runs when you
press Enter. `haest -p` waits for background subagents before it exits.

More providers go in `<config dir>/providers.json`
([an example](https://github.com/haest-werk/haest/blob/main/docs/examples/providers.json)), your mods in
`<config dir>/mods`; sessions are saved under `~/.local/share/haest/sessions`
(`data_dir`). In the REPL, `/help` lists the commands (`/plan` included).

## Embed it

```toml
[dependencies]
haest = "0.10"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

One turn with a real model and haest's built-in tools, in the current
directory:

<!-- The same code as the Quickstart in crates/haest/src/lib.rs, where it compiles. -->

```rust
use haest::providers::ProviderRegistry;
use haest::tools::{BuiltinOptions, builtin_tools};
use haest::workspace::RealWorkspace;
use haest::{Agent, AgentDeps, AgentOptions, BoxError, ChildEnv, LoopEvent, SharedDeps};

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The host decides where keys come from; here, this process's environment.
    let keys = |name: &str| std::env::var(name).ok();
    // The built-in providers; `.with_custom(..)` adds providers.json's.
    let models = ProviderRegistry::new(keys);

    // Bash runs with only the variables you pass on.
    let pass = |k: &'static str| (k, std::env::var(k).unwrap_or_default());
    let env = ChildEnv::new([pass("PATH"), pass("HOME")]);

    // What the conversation runs on: models, a working directory, files and shell.
    let shared = SharedDeps::new(models, std::env::current_dir()?, RealWorkspace::new(env));
    // The agent's own: its tools and its system prompt.
    let tools = builtin_tools(BuiltinOptions::default());
    let deps = AgentDeps::new(shared, tools, "You are a careful engineer.");
    let model = AgentOptions::new("openrouter:anthropic/claude-sonnet-5.5");
    let mut agent = Agent::new(deps, model);

    // Every event of the turn goes to the sink, in order.
    // This one prints the answer as it streams.
    let mut sink = |ev: LoopEvent| match ev {
        LoopEvent::TextDelta { text } => print!("{text}"),
        LoopEvent::ToolCallStart { name, .. } => println!("\n[{name}]"),
        _ => {}
    };
    let end = agent.run("What does this project do?", &mut sink).await;
    println!("\n{:?}", end.stop_reason);
    Ok(())
}
```

Run it with `OPENROUTER_API_KEY` set. `anthropic:` and `openai:` models take
`ANTHROPIC_API_KEY` and `OPENAI_API_KEY`; a `providers.json` adds any
OpenAI-compatible server.

A host builds `AgentDeps` (the agent's tools and system prompt, and the
`SharedDeps` every agent of the conversation shares: models, workspace, hooks
and the rest), makes an `Agent` and calls `run(input, &mut sink)` once per
human turn. Each part goes in as the value itself (a closure, a string, a
host's own type), with no `Arc` around it; a part the host already shares
goes in as its `Arc`, so one object can fill several slots.

Every place a host differs is a trait: `HttpClient` for how requests
travel, `Fs` and `Workspace` for files and shell, `Tool` and
`ReadIntercept` for tools, `AgentHooks` for saving each message and compacting
before a model call, `ModelFacts` for what the host knows of each model,
`TurnCapsSource` for each turn's caps, `Clock` for the time a turn's cap reads,
`EventSink` for events, `SessionSink` for session records, `SubagentParent` for
subagents on haest's hub (`start_member` runs one on a run of the host's own,
or refuses it), `AgentDirectory` for a hub of the host's own.

Nothing in the library reads a file, a variable or a flag of its own accord.
A host writes its settings out:

```rust
use haest::settings::{BuiltinTools, Settings};

let settings = Settings {
    tools: BuiltinTools { read: true, bash: true, ..BuiltinTools::NONE },
    agents: true,
    ..Settings::bare("/work", "/home/me")
};
```

or opts into haest's own files, variables and flags with the `config` feature,
picking the layers and their order. Each layer wins over the ones before it;
a layer left out is not read:

```rust
use haest::config::Loader;

let loaded = Loader::new(Settings::bare(&cwd, &home)) // the defaults: bare, or the host's own
    .xdg_dirs(&env)     // the dirs under $XDG_DATA_HOME, $XDG_CONFIG_HOME
    .user_file()        // <config dir>/config.toml; .file(path) for one the host names
    .project_file()     // the project's .haest/config.toml, inside trusted_dirs only
    .profile()          // the profile `profile` names
    .env(env)           // HAEST_* variables (and the provider keys), as pairs or a map
    .flags(flags)       // --model, -e, ...
    .load(&fs)
    .await?;
```

That chain is `Loader::standard(defaults, env, flags)`, what the `haest`
command reads. `loaded` holds the settings and everything the runtime is handed
beside them. `haest::runtime::build` takes a `RuntimeInputs`: the settings, the
`World` (the real disk with the environment a child gets, or the host's own
`Fs`, where no real process starts), the variables passed on purpose, a
`KeySource` for provider keys (a closure, a map, a vault), the custom
providers, the MCP servers, the OpenRouter routing and the `HttpClient` the
model calls go through. What is not in there does not exist for haest. It
builds a whole conversation behind a `Ui` and an approval `Prompter` -- the CLI
is that plus a terminal. The host runs it through the `Runtime`: `human_turn`
for what the human types, `next_agent_turn` for what a job or a subagent left
in the inbox, `shut_down` at the end. In between it changes it with
`set_model_spec`, `set_effort`, `clear` (a fresh session file) and
`rescan_skills`, each applied to the agent, the runtime's hooks and the session
file together. A host that owns some parts builds its own `AgentDeps` instead,
with `haest::tools::builtin_tools_where(|t| settings.tools.has(t.as_str()), ..)`
for haest's tools.

[`crates/haest/examples/notebook`](https://github.com/haest-werk/haest/tree/main/crates/haest/examples/notebook/)
is a host that brings its own parts (a knowledge base whose node runs the
agent). It wires all of them against fakes (no network, no keys) and asserts
each one. Its settings are written out in Rust, one per kind of run; no
`HAEST_*` variable reaches it:

```sh
cargo run -p haest --example notebook
```

`cargo test` runs it as well. A host that takes haest's own pieces where the
notebook brings its own -- its own `Provider`, a `ShellCommand` in the sandbox shell,
a tool that titles its calls, haest's `SubagentHub` running its members in
process (no member hooks), steering a running turn, a hook that ends the turn, its own skills
behind haest's Skill tool (`SkillSet`, `InlineSkills`), its own tools held back
behind ToolSearch with a list that always loads (`DeferredTools`,
`ToolDeferral::deferring_all_except`) -- is
[`crates/haest/tests/plug_in.rs`](https://github.com/haest-werk/haest/blob/main/crates/haest/tests/plug_in.rs), from
outside the crate, the public API only.

## Limitations

haest leaves these cases alone on purpose: handling each would cost more
code than the case is worth. Where a file is at stake, the line says what
still keeps it safe.

The sandbox and its apply:

- On a disk that reads two names as one (macOS's default ignores case and
  Unicode form; so do exFAT, FAT, Linux vfat and case-folding directories),
  a rename by case or Unicode form alone (`mv README.md readme.md`), or a
  new file beside one the disk reads as the same name, is held as a
  conflict when applied. Nothing is overwritten; rename it on disk. The
  change list does not ask the disk, so it shows such a change as no
  conflict until an apply skips it.
- A swap through a temporary name (`mv a t && mv b a && mv t b`) is applied
  in path order. If the disk refuses its second write, the first has
  already gone over its file; that file's old text is then only in the
  sandbox, which keeps the change listed.
- A 0700 directory the sandbox changed something under before moving or
  copying it (`echo x > certs/new && mv certs keys`) lands at the umask's
  mode (0755). A moved or copied file keeps its mode.
- A save that lands between the apply's last look at a file and its
  replace is lost. The window is the time it takes to write that one file;
  Edit and Write in the real workspace have the same window.
- Writing over a file (the apply, and Edit and Write in the real
  workspace) renames a new file onto it. The new file keeps the mode,
  owner and group, not extended attributes or ACLs, and whatever holds the
  old file keeps the old one: a process that has it open (a log a server
  appends to, `tail -f`), an inotify watch, a container it is bind-mounted
  into on its own. A file whose owner or group the run may not give
  (another user's, a group the run is not in), or whose mode the disk does
  not keep, is not written: the write fails and the file stays as it was.
- A file with a second name (a hard link), a symlink, a FIFO or a device
  is written in place, so a full disk can cut it short; the write says so.
  Where the sandbox deletes one name of a hard-linked file and edits
  another (`rm a && echo y >> b`), the edit changes the deleted name too,
  so that delete is held as a conflict. Nothing is removed.
- A file written over by a rename survives a kill (the old file or the
  whole new one stays), but is not synced before the rename: after a power cut, a disk that does
  not flush data ahead of a rename (XFS) can hold an empty file.
- The overlay lives in the process: edits not applied before it exits are
  gone, and a resumed session starts from a clean overlay.

Sessions:

- Only the real disk locks a session file (`flock`). Over `MemFs`, or a
  host `Fs` without `try_lock`, two runs resumed on one session both write
  it.
- Durable turns (the `durable` setting, `--durable`) are EXPERIMENTAL: they
  work and are tested, but need more use before you rely on them. They
  need `-w real` (`workspace = real`): the sandbox keeps its edits in
  memory, so a resumed turn would not find them, and haest refuses to
  start with it. The human's interrupt (Esc, Ctrl+C at a terminal) ends
  a turn: a resume does not go on with it. A SIGINT to a haest whose
  stdin is not a terminal (`-p` in CI, `timeout -s INT`, a parent over
  `--stdio`) comes from a supervisor: it suspends the turn, as a kill
  stops it, and a resume goes on with it. After a suspend no turn starts
  on its own (on a background answer, a job's end): what came waits for
  the resume, and `-p` exits once the turn has stopped. A turn you start
  after a suspend (over `--stdio`) starts after it, as after an error:
  the suspended turn is not gone on with. A
  `parallel` or `pipeline` flow is not durable: a resumed turn answers a
  call of one a stop cut off as interrupted. A tool result still queued for the session file when the
  process is killed is lost, and its call is answered as interrupted on
  resume (it ran once, never twice). Written means handed to the file
  system: a kill keeps it, a power cut may not. A shell command still
  running in the foreground at a kill runs on (it has its own process
  group, and nothing is left to stop it): the resumed turn answers its
  call as interrupted, may or may not have run, while it may still be
  running. A background job is another matter (below).
- A durable turn can wait (EXPERIMENTAL): with the `durable` setting on,
  main has the Wait tool, which waits until a time (`seconds`, `until`)
  and/or for an event (`event`), with a `reason`. The turn ends waiting
  (`StopReason::Waiting`), the session file keeps the wait, and the turn
  goes on where it stopped when its time comes, when its event is sent
  (`Runtime::wake`, the wire's `control` verb `wake` from a `command`
  peer, `haest ctl wake <id> <event> [payload]`, or
  `haest --resume <id> --durable -w real --wake '<event>=<payload>'`; the
  payload, at most 16 KiB of JSON, lands whole in the model's context,
  so send a path or a link to more), or early when a message comes in.
  An event sent while a turn runs is refused at once, not kept: the
  wire's reply has `"code": "retry_later"`, and `haest ctl wake` exits 75
  (send it again once the turn waits); any other refusal exits 1.
  Over `--stdio` and in a haest-session host it goes on by itself; the
  REPL says the wait is over and goes on when you press Enter at its
  prompt (the prompt holds the conversation while it is up). A restart
  arms the wait again, and one whose time passed while nothing ran goes
  on at once. `-p` does not wait: it
  exits with code 75 and says how to go on. The timer lives in the
  process (`TimerWaker`, a `run::Waker` a host may replace): nothing wakes
  a conversation while no haest runs it, and after the clock steps or the
  machine sleeps a ring may come up to a minute late. Wait is offered to
  main only, never to a subagent. Schedules (cron) are not built.
- A durable turn's background jobs (EXPERIMENTAL) outlive haest: with the
  `durable` setting on, Bash's `run_in_background` starts the job with its
  output going to a file beside the session file (`<id>.d/jobs/`), not a
  pipe, and records it (its pid and the time the system says that process
  started) before the model hears it started. A resume takes the jobs on
  again: one still running is watched again (BashOutput reads what is new
  since the model last read, KillShell kills it, its end reaches the
  model, so a Wait for it hears it); one that ended meanwhile is reported
  to the model with its exit code and the end of its output; one whose
  end is not known (gone with no exit code: killed from outside, the
  machine went down) is reported as not known. A pid the system has given
  another process since is never taken for the job, and never signalled.
  When haest stops after a turn that ended (an answer, a cap, the human's
  interrupt), the turn's jobs are killed, as without durable turns; when
  the turn is not over (a supervisor's SIGINT suspended it, it failed, or
  it waits), they run on for the resume, and haest says how many it left
  running. A job nothing holds kills itself after an hour (its lease), so
  a session not resumed by then finds it `killed when its lease ran out`.
- Durable background jobs, as built: macOS and Linux only (elsewhere a
  job runs on pipes, and dies with haest). A job's end counts as told
  once main took its notice in (or read the ended job with BashOutput):
  a haest stopped before that tells it again at the resume, so a kill
  right after main took it in, before the note landed, may tell it twice.
  A read is noted without waiting for the disk, so one lost to a kill
  shows its output again. The model reads the last 1 MB of the output at
  most: a job that prints faster than haest reads is skipped ahead, and
  BashOutput says how much was missed. The output file is cut back once
  it passes 64 MB, starting with a line that says so; it is checked each
  second, so a job printing hundreds of MB a second overshoots by that
  much, and a cut that comes after the model's last read and before a
  stop, once the file grew past that read again, makes the resume start
  from that offset of the new file. A job haest killed (KillShell, or the
  end of its turn) leaves no files. An ended job's other files stay until
  the model has read all it printed (when its notice showed all of it:
  once main took the notice in), or 16 newer jobs have ended, cut down to
  the last 1 MB the model has not read; a session never resumed leaves
  them in its dir. A job is taken on only by a resume of its own session
  (one started before `/clear` stays with the old one). A job ends when
  its command does, and what it left running in its group (`server &`) is
  killed with it, a second later at most. A TERM, HUP, INT, QUIT, USR1,
  USR2, PIPE or ALRM sent to the job's group is the command's to answer:
  the wrapper, its watchdog and its output writer outlive it. Any other
  signal sent to the group (KILL, or one not named here) can end them
  with the command: a command that outlives it then runs on with no
  lease, or (only the writer killed) dies at its next print, reported as
  `exited with code 141`. Each job runs under a small bash wrapper with a watchdog and an
  output writer beside it: three processes more; their tools (`sleep`,
  `mkfifo`, `cat`) come from `/bin:/usr/bin`, then the job's PATH. The
  wrapper waits for its writer in steps of `sleep 0.05`: a `sleep` that
  takes no fractions (some busybox builds) does not wait, and the end of
  the output can be lost. A writer that dies before it opens the pipe
  leaves the wrapper waiting for it, the job running its lease out without
  running its command (not seen). A job whose wrapper ended before haest
  looked at it (it ran and exited within microseconds of its start) is
  reported as not started (not seen in 640 starts). A haest killed between
  a job's start and its record of the process leaves a job that runs on
  until its lease, reported as not known. A pid the system hands to
  another process between haest's check and its signal (a window of
  microseconds) is beyond what signalling by pid can rule out.
- A durable turn's subagents (EXPERIMENTAL) go on after a stop: with the
  `durable` setting on, each subagent keeps its own run in a file beside
  the session file (`<id>.d/runs/<n>%2F<name>.jsonl`, its turn's number
  and its name), and its Agent call records it before it runs. A resume
  goes on with it under the same name: a model call whose answer landed
  is not paid again, a tool call whose result landed does not run again,
  and a call a stop cut off is answered as any durable turn's is
  (interrupted, unless its tool can run again or look up what happened). A
  foreground subagent goes on when its Agent call does, in the resumed
  turn; one whose run had ended answers how it ended, no model asked. A
  background one is taken on as the session opens (haest says so), and
  its answer reaches main once: it counts as handed over when main (or
  the subagent that started it) reads it, so a turn suspended before that
  gets it again at the resume. What reached a subagent that it had not
  read when it was suspended (a SendMessage, an answer of a background
  subagent it started), background or foreground, is recorded with the
  suspend and read first when it goes on; a kill records nothing, so what
  a subagent had not read then is lost. An answer for a foreground
  subagent that is not back yet waits for it, until the resumed turn is
  over (then main gets it); one whose Agent call had its answer before
  the stop does not come back, so an answer for it goes to main at once.
  SendMessage and StopAgent reach a subagent that went on, and a new
  subagent never gets the name of one from before the stop. When haest
  stops after a turn that ended, its subagents are stopped for good (none
  comes back at a resume, its answer read or not); when the turn is not
  over, they are suspended (haest says how many) and go on at the resume.
  Either way haest waits for them, 3 s at most, so each one's run records
  where it stopped (those `-p` stopped at a Ctrl+C between turns too,
  counted in "Stopped N subagents"); the second Ctrl+C in a turn does the
  same and exits without waiting. With durable turns off haest stops them and waits for none, as
  it always did. A subagent's background jobs survive as main's do.
- Durable subagents, as built: a background answer is noted handed over
  as its starter reads it, without waiting for the disk, so a kill right
  after may hand it over again at the resume. A SendMessage to main
  queued when its turn is suspended is not kept; a background answer is,
  and so is a job's end (it is told again). A foreground subagent
  whose turn the human interrupted keeps an unfinished run nothing goes on
  with (its call already has the answer it had so far). A subagent that
  goes on takes its seat again without the caps' check (it counted when it
  started), its time is not fitted again, and its spend hold takes what
  still fits of its budget. A foreground subagent that goes on with no
  `model` in its call runs on main's model of now; a background one on the
  model it started on. A host that runs a subagent on deps of its own
  (`MemberRun::deps`) makes it durable only when those deps have a run
  store. A subagent's own subagents (`max_agent_depth` above 1) take the
  same path; one test covers a foreground subagent's background one. A
  foreground subagent of a background one at a suspend, and a session file
  renamed by hand (its subagents' runs then go into the file itself), are
  untested. A subagent that read what was kept for it and is killed
  before its next suspend reads it again at the following resume. A
  background answer that reaches a foreground subagent after it finished
  goes into that subagent's answer, unread, and does not count as handed
  over: a later suspend and resume gives it to main again. At depth 3 or
  more, or after a kill with no turn left open, an answer for a foreground
  subagent of a background one that goes on can reach main before that
  subagent is back. When a host's `start_member` refuses a subagent that
  goes on, the answers that waited for it are dropped with it, and noted
  handed over at the next quit. An answer that waits for a foreground
  subagent not back yet does not end main's Wait early. The second Ctrl+C
  at a terminal notes main's background subagents done with in the
  session file before it exits; a note for one a subagent started may not
  land, so a resume may take that one on again. When the session's records cannot be read
  at a resume (haest warns), no old name is remembered. After `/clear` the old session's
  subagents run on and keep their runs in the old session's dir; a resume
  of the old session in another haest while they run has two writers on
  those files. A run file is never removed, as the session file is not.
- Waits, as built: an event sent before the turn waits is refused
  (`WakeError::NotWaiting`; over a session, "send it again once the turn
  waits"), not kept for it. Events carry no id: a second send of one the
  turn already took, before it went on, is refused (`WakeError::Woken`),
  and one sent after it went on wakes a later Wait for the same event
  name. `until` is read by haest-durable's own small RFC 3339 reader: a
  day past its month's end rolls over (`2026-02-31` is March 3) and an
  offset is taken as written. A Wait cut off before its record
  landed is answered as interrupted, as any call with side effects is.
  ACP has no waiting stop: a turn that waits ends there as `end_turn`. A
  keep-warm ping answers the open Wait as interrupted, in the ping's
  request only (the history keeps it open). `Runtime::wake` can say
  `WakeError::Record` after an earlier record failed to land although
  the event itself landed (it reads the file back). A host's own waker
  that rings early prints "The wait is over" on each early ring.
- Durable runs, as built: a provider's repeated call id is made unique
  as the answer lands, so over ACP the `ToolCallStart` streamed before it
  carries the provider's id and the answer the new one, and a client
  shows a pending call that never ends. A run whose input never landed
  (killed right after its `run` record) that plain turns then went past
  (durable turns off for a while) reads as a turn that stopped part way,
  the plain turns' messages as its own: a resume with durable turns on
  goes on with it.
- Control sockets too deep for a socket's path go in
  `/tmp/haest-<uid>`, the uid of the control dir's owner: a haest run as
  root on a user's dir creates it root-owned, and that user's own haest
  then refuses it until it is removed. A fallback socket a crash left
  there is never cleared, and a reader (`haest ctl list`) creates the
  dir when it is missing.
- EXPERIMENTAL: a durable run replays a Code program only when every
  call it had made was a read or a subagent's. A program records its
  inner calls as it goes (one with side effects before it starts, every
  one when it ends: its tool, its inputs' names and its input's hash,
  never a value; the hash is of the input's JSON with its keys sorted,
  and is not salted: an input that is easy to guess can be guessed from
  it). A Code call that a stop cut off (a kill, or a suspended turn) runs
  again from the start when its program may call only read-only tools, or
  when each call on record was a read, or ran beside the others and is
  one its tool can answer, go on with or run again (Agent, StopAgent): a
  subagent that finished answers from its record with no model call, and
  one cut off goes on from its own run. Anything else is not run again,
  so no inner call runs twice: a program that wrote a file or ran a
  command, and one that sent a message (SendMessage is never sent again).
  The resumed run answers that Code call with a list, the calls that
  finished (ok or failed) and the ones that started and may have run, and
  says the program did not finish. (At a suspend such a program is
  answered there and then instead, with what it printed and
  `[stopped: interrupted]`: the Code call asks of its records what a
  resume would, and stays open only for a program that will run again.)
  A call that ended only after the stop reads as one that may have run,
  whatever it answered. The calls it made stay done: a file it
  wrote stays written, a command it ran stays run. A read's end is not
  waited for, so a kill can leave a read that finished off the list. A
  program that finished, cut off before its result landed, is answered as
  one that did not finish: the records cannot tell the two apart (its
  list is right either way).
- EXPERIMENTAL: a replayed program need not make its calls in the same
  order. A call that runs beside the others (a subagent's) is matched by
  its tool and its input's hash among the calls on record not yet
  matched: one on record is the same call, one on no record is a new
  call, and two with the same tool and input are interchangeable. A read
  just runs again, and may answer differently than before. So a program
  that goes another way (an input worked out from `Date.now()`,
  `Math.random()` or a file that changed since) does not stop: it makes
  new calls, and the calls on record it did not make again are named on
  a `[resumed: ...]` line after the fence (tool, inputs' names, and ok,
  failed or may have run). Their work is paid for, done or (for one cut
  off) half done, and the program never saw it. A replay that is itself
  stopped has no such line. Only a call with side effects that does not run
  beside the others (a write, a shell command) is held to its place: made
  before the program has made again every call with side effects on
  record, the program stops there, and its call is answered as above,
  saying it ran again from the start.
- EXPERIMENTAL: each replay adds records, a start and an end for every
  call it goes on with and an end for every call it answers (at most 2
  for each of a run's 300 calls), and nothing trims them: a session
  resumed many times while one program is cut off grows by that much each
  time.
- EXPERIMENTAL: a stop that is final for a program (its deadline,
  StopCode, a replay that stopped, a quit after its turn ended) stops the
  durable subagents it has running, and no resume waits for them. A
  suspend, or a kill, of a program that is then not run again (it wrote,
  or sent a message) leaves the subagents it had running with their runs
  unfinished, and nothing goes on with them. So does the human's
  interrupt of a program: it may be a suspend, so the subagents are
  suspended, and the Code call is answered. And so does a replay that
  never makes a cut-off call again (it went another way): the call is
  named on the `[resumed: ...]` line, and its subagent is neither gone on
  with nor stopped. Such a subagent's name stays taken, and its run stays
  unfinished in the session file.
- EXPERIMENTAL: a program stopped (a kill, a suspend) in the moment
  between Code's record of a subagent call's start and the subagent's own
  first record is not replayed: that call may have run and has nothing of
  its own on record to go on from, so the whole program is answered
  instead (from its records after a kill, where it was stopped at a
  suspend). The window is one subagent's start-up.
- EXPERIMENTAL: on a replay, a recorded call that ended failed and wrote
  no record of its own runs again as a new call: haest takes it for one
  refused before it started anything (a subagent over the cap). That
  holds for Agent, which is on record before its subagent starts. A
  host's own tool that says `runs_together`, keeps no records and failed
  part way is run again too. To have such a call reported instead, the
  tool records before its work starts (`ToolContext::record`): with a
  record of its own, what `Tool::on_resume_call` says holds.
- Read-only is the tool's own word: a built-in's, an MCP server's
  `readOnlyHint`, a mod's flag. A cut-off call to a read-only tool runs
  again on resume, and so does a Code program that may call only
  read-only tools: a tool that says it only reads and writes may write
  twice.
- A durable turn that stopped before it left a call open (in a model
  call, or on an error), with turns outside any run after it (the
  `durable` setting off for a while), is still the turn a resume goes on
  with, from the last message those turns left. One that stopped with a
  call open is not (those turns went past it).
- Every durable turn's start reads and parses the whole session file: a
  very long conversation pays for that on each turn.
- `JsonlSessionFile::load` ends a torn last line (a write a crash cut
  off) before the next record. A host that opens `DurableSession` over a
  file it did not load so must do it itself, or the first record after
  is lost with the torn line.

Code a host plugs in is trusted to keep its contract; haest does not
guard against it:

- A panic in a host's backend, line source or line sink ends a transport
  connection at once and reaches the host. The peer sees the connection
  close with no reply to that request, and catches up with
  `events {after}` when it connects again.
- A `JobEvents` handler must not panic. One that panics on a job's output
  loses the rest of that output and the job is reported ended with exit
  code -1; the job table stays right, so BashOutput and KillShell still
  read it.
- A `Threshold`'s `Drop` must not panic: it can run while the agent holds
  its threshold list, and every later turn of that agent would panic too.
  No conversation data is lost.
- `LineSink::keepalive` must wait for a reason to send. One that returns
  at once takes the writer over and the connection hangs; nothing is lost
  or half sent.

Tool results:

- A Rust mod's `tool.after` that swaps only the text
  (`ToolOutput { content, ..out }`) takes the data (`structured`) out with
  it, but not the transcript's `result`, which the mod must change itself.
  `result` goes to the host and `--json`, never to the model or a Code
  program.
- A Code program's Read and Grep are held to "4 MiB", counted in
  characters, not bytes: text outside ASCII can be up to four times that
  in memory.
- A program's Grep whose first line alone is over that size shows no
  match: `matches: []` with `truncated: true`. Narrow the pattern or the
  path.

The Code tool:

- What a wrong call is told is judged from the top of the tool's schema
  only, and leniently where the schema is hard to read: an `anyOf` that
  only adds constraints, a `required` stated inside an `allOf` or `oneOf`,
  `patternProperties`, and a field past 64 schemas of alternatives are
  left to the tool.
- A dotted call of a tool whose name is no identifier gets its hint only
  when the program wrote the name whole and the word the engine tripped
  on is not a JavaScript keyword or a global that exists.
- A signature has no cap on one `enum`: a very long one is moved out of
  the tool list by its budget (`+N more`), but `describe()` and the
  `Expected:` line of a refusal carry it whole.
- `describe()` renders on the engine's thread, outside the engine's memory
  cap: a schema nested as deep as the rendering goes (2,000 schemas a
  tool) relies on that thread's 8 MB stack, and a `describe()` of very
  many names builds its whole answer before the cap sees it.
- A host's own tool whose name holds a newline can put a line of its own
  among haest's lines after the fence. An MCP server cannot: its tools'
  names are held to letters, digits, `_` and `-`.
- A program's subagents (`code_tools` naming `Agent`) run side by side on
  one workspace: two that write the same file race, and nothing locks a
  file between them. How many run at once is the `subagents` caps' (a call
  over `max_concurrent` throws at once in the program).
- A program that waits on its subagents holds one of the process's 4
  JavaScript engines for as long as it waits, and a subagent's own program
  needs another. A host that runs many conversations with such programs
  in one process, or nested programs (a subagent's Code calling Agent,
  which the default `max_agent_depth` of 2 allows), should expect a
  further program to find no engine free: it waits up to its own deadline
  (the wait counts against it), then fails, saying why. Nested programs on
  the same deadline end at the outer program's, which comes first, so the
  wait frees nothing sooner there; an inner program with a shorter
  `timeout` fails sooner.
- A program's Agent `schema` is checked for types, `enum`, `const`,
  `required`, `properties`, `additionalProperties`, `items`, a local
  `$ref` and `anyOf`/`oneOf`/`allOf` (a `oneOf` is not held to exactly
  one). String formats and patterns, lengths, counts, ranges, `not`,
  `if`/`then` and `patternProperties` are not checked, and pass; beside
  `patternProperties`, neither is `additionalProperties`, since a field may
  be one a pattern names. A `type` JSON Schema does not have (`int`,
  `OBJECT`), at any depth or where a local `$ref` points, is refused
  before the subagent starts, by the hub, whoever spawns. A very large
  answer is checked up to its first 65,536 schemas (an item of three
  fields takes four; a schema's `enum`, `required` or `type` list counts
  one more for every 64 names in it), and a deeply nested one up to 256
  schemas checked inside each other (a level of a recursive tree takes
  about three); the rest passes. A value not in a long `enum` is told its first
  8 members and how many more there are. The value is the whole answer,
  else what its last fence holds (of any language), else the value the
  fence or the answer starts with. A fence or an answer that starts with
  `{` or `[` is read as JSON from there: one that breaks (a bracketed
  word at the start too) is told the parser's words, and is not searched
  for a value inside it. Only an answer that is prose around a value is
  searched: the first JSON value in it from a `{` or `[` (one that starts
  no JSON is passed over, up to 64), so in prose a value that breaks may
  be passed over for a value inside it. A subagent is told what is wrong at most twice (a host's
  `AgentToolOptions::with_schema_retries` changes it); each try is one
  more model call of its turn, under its caps. A host's own
  `AgentDirectory` gets the schema in `SpawnInput::schema` and must hand
  the value back in `SpawnOutcome::value`, or the call fails.
- A program in the background (`code_background`) runs in main's Code
  only, at most 2 at once, each holding one of the 4 JavaScript engines
  the process has until it ends. What it printed comes back as text:
  pictures it put up with `see()` do not reach the model. Its own tools'
  spend goes on the conversation's spend when it ends, not as each call
  answers, so the conversation's USD cap sees it late. Its inner calls
  show no rows of their own. One that hit its deadline or threw is headed
  `did not finish` or `failed`, not `finished`. EXPERIMENTAL, with
  durable turns: one cut off when haest stopped runs again from the start
  at the resume, as a cut-off foreground program does (above): a program
  that is not run again so has what its records say arrive as its result.
  One that had ended, its result not yet read by the model, has that
  result handed on again and is not run. One stopped for good (StopCode,
  the end of the conversation after its turn ended) is not taken on. A
  program taken on sees the tools known when the session opens: an MCP
  server that connects later is missing from it (a call to its tool on
  record means the program is not run again; a new call to it throws as
  unknown). A session resumed with `code_background` or `durable` off
  takes none on, and says which it leaves; a later resume with both on
  still takes them on.
- A program cut off (its deadline, an interrupt) with subagents still
  running stops them and waits up to 2 seconds for them to end, so what
  they spent is on the Code call and the turn's total. One that takes
  longer to stop is left behind: its spend is on the conversation's
  ledger only. The answers of the subagents that had finished are lost
  with the program's `return` unless it printed them: a long fan-out
  should `console.log` each batch.

The answer drawn as markdown at a terminal (`markdown = auto`):

- A table, a paragraph or a quote shows once it ends, and until then is
  read again at each new line, so its cost grows with the square of its
  length: a 1000-row table streamed a row at a time takes about 0.1 s in
  all (a release build). A list and a code block are read once.
- Each block is drawn on its own, so a link by reference (`[text][name]`)
  shows as written and its `[name]: url` line shows dimmed where it is.
  Both in one quote or one list resolve.
- Code is coloured a line at a time from the lines before it, never from
  the lines after, as each line shows when it comes. A line longer than
  16 KiB (a minified file) is drawn plain, and the rest of its block too.

Tool calls drawn as blocks at a terminal:

- A light terminal that sets no `COLORFGBG` gets the diff's dark shades
  under `theme = "ansi"` (a theme with a background of its own picks
  shades on its own side).
- Edit and Write draw no diff past 64 KB of diff, or for a write over a
  file over 1 MB; the block then shows what the model read.
- `/expand` and Ctrl+O show the last output a block cut, not an earlier
  one.

Themes:

- haest never paints the terminal's background, so a theme reads as meant
  only on a background like its own: GitHub's dark text on a black
  terminal is hard to read. Pick one near your terminal's background.
- A theme's roles come from its own text colors by hue: one with no red
  among them shows a failed call in the terminal's red.
- `/theme` keeps a theme until haest exits; haest never writes
  `config.toml`, so add the `theme = "..."` line it prints.
- `haest attach` has no `/theme`; the `theme` setting applies there, and
  to `haest ctl events` at a terminal.

Elsewhere:

- Unix only (macOS, Linux).
- `ui = "tui"`: resizing the terminal redraws the pane at the bottom, but
  lines already written above it into the scrollback stay wrapped at the
  old width; a terminal that rewraps its own lines (most do) shows them
  as it chooses.
- The `claude` profile reads part of Claude Code's setup, not all of it
  (see [The `claude` profile](#the-claude-profile)).
- A shell or HTTP hook in Claude Code's dialect runs Claude Code's hook
  scripts as they are, but haest's events take less than Claude Code's: an
  `ask` refuses the call, a prompt cannot be refused, `continue: false` is
  ignored, and matchers are haest's, not regular expressions. The list is in
  [haest-bridges' README](crates/haest-bridges/README.md#dialects).

## License

MIT, see [LICENSE](https://github.com/haest-werk/haest/blob/main/LICENSE).
