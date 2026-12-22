# How to

One recipe per task, each in the forms it comes in: a config entry for the `haest` command, a
mod file (TypeScript or JavaScript, run in embedded QuickJS), and Rust for a host that embeds
haest. [extending.md](extending.md) is the reference behind every one: what each event may
decide, in which order hooks run, what fails how.

New to haest? Start with [quickstart.md](quickstart.md).

| Task | Recipe |
|---|---|
| Refuse or rewrite a tool call | [Guard a tool](#guard-a-tool) |
| Send a turn back until a check passes | [Keep a turn going](#keep-a-turn-going) |
| Tell which session a hook runs in | [Know the session](#know-the-session) |
| Give the model a tool from a mod file | [Add a tool from a mod file](#add-a-tool-from-a-mod-file) |
| Edit a mod file while haest runs | [Reload mod files as they change](#reload-mod-files-as-they-change) |
| Add, replace or hide a host tool mid-conversation | [Change the host's tools while it runs](#change-the-hosts-tools-while-it-runs) |
| Keep long conversations small | [Compact on your own terms](#compact-on-your-own-terms) |
| Pay less for the prompt cache | [Tune the prompt cache](#tune-the-prompt-cache) |
| Set caps by profile, steer subagents, or give them a budget | [Tune turn and subagent caps](#tune-turn-and-subagent-caps) |
| Run a hook as a service | [Hook a URL](#hook-a-url) |
| Use haest in an editor's agent panel | [Use haest from Zed (ACP)](#use-haest-from-zed-acp) |
| Watch, drive and approve haest from a window | [Watch and drive haest from a window (experimental)](#watch-and-drive-haest-from-a-window-experimental) |
| Leave a conversation running, come back to it from any terminal | [Keep a conversation running in the background](#keep-a-conversation-running-in-the-background) |
| Use a Claude.ai token and a Claude Code system prompt | [Use a Claude subscription and a Claude Code prompt](#use-a-claude-subscription-and-a-claude-code-prompt) |

## Tune turn and subagent caps

Put profile-specific caps in `~/.config/haest/config.toml`. For example:

```toml
[profiles.full]
max_turn_steps = 0
max_turn_tokens = 0
subagent_usd = 5
```

Zero removes the model-call count and billed-token caps for each turn. The turn's USD
and time caps, the per-request input cap, and the conversation caps still apply. Subagents
use their own step, time and USD caps, but inherit the turn-token and request-token caps.
`max_agent_turns` still limits consecutive turns started without a human message.
`haest settings --profile full` shows which layer supplied each value. Use `haest settings
--profile claude` to check that profile separately. See the [settings reference](settings.md)
for every flag, environment variable, and default.

To let the main agent reserve a slice of the conversation's budget for a subagent, opt in
for a run. A subagent that ended can be resumed up to eight times in every profile;
`--subagent-resumes 0` turns that off and keeps no subagent history:

```sh
haest --profile full --subagent-budgets capped
```

- `Agent` can take `budget: {"usd": 1, "minutes": 5}`. With `capped`, those values can
  only tighten the configured subagent caps. With `main`, the main agent may ask for more;
  nested agents still use `capped`. The ledger holds the USD allocation against the remaining
  conversation budget while the subagent runs. The time must fit the caller's remaining turn.
- `SendMessage` takes `to` and `message`. A running subagent reads the message at its next
  step. With resumes enabled, main can send to a subagent that ended, however it ended
  (its result says it can be resumed). That starts a new background turn on its whole
  history, with fresh caps; its spend still counts against the
  same conversation. `SendMessage` can take `budget` for that new turn when budgets are on.
  `StopAgent` stops a running subagent by name. See [resume limits](limitations.md) for which
  subagents are retained and what survives a restart.
- `Agent` can take `isolation: "worktree"` (`subagent_isolation`, on in the `claude` and
  `full` profiles; it needs a git repository and `workspace = real`). The subagent then works
  in a git worktree of its own, `.haest/worktrees/<name>` on the branch `haest/<name>`, so
  several can change the same files at once and yours stay as they are. It starts from the
  last commit. Changed nothing: the worktree and its branch go when the subagent ends. Else
  both stay, its answer says where, and merging them is yours or the main agent's:
  `git merge haest/<name>`, then `git worktree remove` and `git branch -d`. See
  [its limits](limitations.md).

`haest ctl send` sends to the main conversation. The CLI and wire have no direct command
for addressing a subagent or changing its running budget, and haest does not expose the
native subagent tools as an MCP server. There is no separate subagent token-cap setting or
CLI cap for per-response output tokens.

## Guard a tool

A `tool.before` hook sees each call before the tool runs and may pass it, refuse it (the model
reads the reason) or replace its input. A `matcher` narrows it to one tool, or a prefix ending
in `*`.

A Claude Code `PreToolUse` script, as it is, from `~/.config/haest/config.toml`
([no-rm-rf.sh](examples/hooks/no-rm-rf.sh)):

```toml
[[hooks."tool.before"]]
command = "sh ~/.config/haest/hooks/no-rm-rf.sh"
dialect = "claude"
matcher = "Bash"
```

A mod file:

```ts
export default function (haest: any): void {
  haest.on('tool.before', (call: any) => {
    if (call.name === 'Bash' && /rm -rf/.test(call.input.command ?? ''))
      return { deny: 'rm -rf is not allowed here' }
    return undefined // pass; { input: {..} } replaces the input
  })
}
```

Rust: `HookSet::new().on_tool_before(Binding::new(closure).with_matcher("Bash"))`, the closure
answering `Before::Pass`, `Before::Deny(reason)` or `Before::Input(map)`
([quickstart.md](quickstart.md#3-add-a-hook) has it whole). The script from Rust is
`ShellHook::new("sh no-rm-rf.sh").with_dialect(Claude)` in that binding; its `session_id` is
the session the mods' `ModEnv` names (`with_session`, and `set_session` at a /clear). A guard
that fails or times out refuses the call (`on_error = "block"`, the default on `tool.before`).

## Keep a turn going

A `turn.end` hook runs as the model stops on its own. `{ continue: text }` sends `text` back as
the next user message; the turn's `continued` says whether a `turn.end` decision already did,
so a hook that sends it back once checks it.

```ts
export default function (haest: any): void {
  haest.on('turn.end', (turn: any) =>
    turn.continued ? undefined : { continue: 'Run the tests before you stop.' })
}
```

As a command (`[[hooks."turn.end"]]` with `command = ...`) it prints that JSON, or exits 2
with the text on stderr; in the `claude` dialect it is Claude Code's `Stop` hook
(`{ "decision": "block", "reason": ... }`).
[external_hooks.rs](../crates/haest/examples/external_hooks.rs) runs a reviewer service that
does it, against a scripted model.

## Know the session

Every hook is told the session the conversation is on, `{ id, transcriptPath }`: a way to
key what a mod keeps per conversation, or to read the transcript. The `haest` command names
its session file (its id and path), and the new one after a /clear. A host that embeds haest
names it on the mods' `ModEnv` (`with_session`, `set_session`); when it names none, a handler
gets `undefined`, and `transcriptPath` is `undefined` when the host keeps no transcript.

A mod file's handler gets it as its last argument, or, on a loop event, as a field of the one
object it gets:

| Event | Handler |
|---|---|
| `tool.before` | `(call, ctx, session)` |
| `tool.after` | `(call, output, ctx, session)` |
| `prompt.submit` | `(text, session)` |
| `system.prompt` | `(session)` |
| `model.before`, `model.after`, `turn.end` | `(turn)`, as `turn.session` |

```ts
export default function (haest: any): void {
  haest.on('tool.after', (call: any, _output: any, _ctx: any, session: any) => {
    if (session) haest.notice(`${call.name} ran in session ${session.id}`)
  })
}
```

Every handler of one event, in every mod, gets the session the event began on, even when the
host names a new one while the event runs. A command or URL hook gets it as `session` in its
JSON (`session_id` and `transcript_path` in the `claude` dialect), and a Rust hook as
`payload.session`. [hooks.md](hooks.md) has every payload, as JSON.

## Add a tool from a mod file

```ts
export default function (haest: any): void {
  haest.tool({
    name: 'word_count',
    description: 'Count the words in a text.',
    parameters: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] },
    readOnly: true,
    execute: (input: any) => `words=${input.text.split(/\s+/).filter(Boolean).length}`,
  })
}
```

`execute` returns a string or `{ content, isError }`. A mod file also has
`haest.removeTool(name)` (a tool it added), `haest.disableTool(name)` and
`haest.enableTool(name)` (any tool, whoever added it), `haest.command(name, run)` (a `/name`
command) and `haest.notice(text)` (a line for the human). A change shows in the model's next
request.

## Reload mod files as they change

```toml
mods = true           # your mods in <config dir>/mods
mod_reload = "ask"    # or "auto"; "off" is the default
```

Before each model call haest reads the files again. A new or changed file loads, a deleted one
unloads with its tools; under `ask` each change waits for your Allow, and a Deny keeps the
version that runs. A file that fails to load keeps the version before it, and haest says why.
`mod_reload` comes only from your own config, a variable or a flag, never a project's file.
Rust mods never reload.

## Change the host's tools while it runs

Hand the agent a [`LiveTools`](../crates/haest-core/src/tool/live.rs) and keep a clone:

```rust
let live = LiveTools::new();
live.set_tool(Search::new());                 // add, or replace in its place
let deps = AgentDeps::new(shared, live.clone(), "You research.");
// later, from anywhere, between two model calls:
live.set_enabled("Search", false);            // hidden from the model, back in its place later
live.remove_tool("Search");                   // gone
live.set_tools(reloaded);                     // the whole set at once, e.g. a Vec<ToolRef>
```

A call already running finishes on the tool it started with. On a model whose catalog row has
`cache.toolChanges` (Anthropic's own API for Claude Opus 5.5 and Sonnet 5.5), a change costs no
cache miss; elsewhere the next call pays one ([extending.md](extending.md#tools-that-change-while-the-conversation-runs)).

## Compact on your own terms

Three ways, by what decides:

| Decides | How |
|---|---|
| a size | the built-in threshold: 80% of the window, or `compact_at` tokens (default 400000) when that is lower |
| your own rule, as a turn ends | a `turn.end` hook answering `{ compact: { instructions } }`: [auto-compact.ts](examples/mods/auto-compact.ts), or its Rust twin in [auto_compact.rs](../crates/haest/examples/auto_compact.rs) |
| the cache's clock | `[cache] compact_before_expire = { min_context = 0.6 }` (a share of the window; or a number of tokens, `120000`): an idle conversation compacts while its cache is still warm, when that costs less than writing it again |

`instructions` are added to haest's own summary prompt ("keep every file path"). Every
compaction reaches the host's `AgentHooks::on_compaction`, so a saved session records it.

## Tune the prompt cache

```toml
[cache]
system = "1h"         # the system prompt's breakpoint: off, 5m (default) or 1h
keep_warm = true      # ping a little before an idle conversation's cache expires
keep_warm_minutes = 60  # for at most this long after the last turn
compact_before_expire = { min_context = 120000, instructions = "Keep the open tasks." }

[cache.models."openrouter:google/*"]
history = "off"
```

`1h` costs more to write (2x the input price against 1.25x on Anthropic) and pays when you
pause longer than five minutes. `keep_warm` pings only while the model's prices say a ping
costs less than writing the cache again, and only on Anthropic's API and OpenRouter's
`anthropic/` models. A host with its own rules implements `CachePolicy`
([cache_policy.rs](../crates/haest/examples/cache_policy.rs)).

## Hook a URL

```toml
[[hooks."turn.end"]]
url = "https://review.internal/haest/turn-end"
headers = { authorization = "Bearer ${REVIEW_TOKEN}" }
timeout = 10
```

Each event is a POST of its JSON; the response body is the decision (empty passes). `${NAME}`
is filled in from haest's environment. A `url` entry is read only from your own config, a
variable or a flag, never from a project's file. In Rust it is `HttpHook::new(url)`, bound like
any hook.

## Use haest from Zed (ACP)

`haest acp` serves an editor over the [Agent Client Protocol](https://agentclientprotocol.com/):
Zed's agent panel (or JetBrains', or any ACP client) starts haest and drives whole conversations
through it. In Zed's `settings.json`:

```json
{
  "agent_servers": {
    "haest": {
      "type": "custom",
      "command": "haest",
      "args": ["acp", "--profile", "claude"],
      "env": { "OPENROUTER_API_KEY": "sk-or-..." }
    }
  }
}
```

Each session the panel opens is a conversation in the directory it names, over haest's files
there as `haest` would load them, with the flags after `acp` on top. An editor started from the
Dock may not have your shell's variables: give haest its key in `env`. What you get in the
panel:

| In the panel | In haest |
|---|---|
| the answer and its reasoning, streamed | the turn's text and thinking |
| tool calls, each with its kind, files and an edit's diff | the conversation's tool calls and results |
| Allow / Allow always / Reject | the approval mod's ask (Allow always: the same tool and key, as `always` is in the terminal) |
| the plan | the task list |
| `/compact`, `/plan`, your skills | the conversation's commands |
| the Default and Plan modes | plan mode |
| the model and effort pickers | `/model` and `/effort` |
| past sessions, loaded with their history | `haest sessions`, `haest -r <id>` |

haest's tools work in its own workspace (`--workspace real` for the disk, else its sandbox),
not through the editor, so an unsaved buffer is not what haest reads. Images in a prompt are
refused. `dev: open acp logs` in Zed's command palette shows every message; what haest notes
while it loads its files (a setting skipped, a project not trusted) goes to its stderr. A Rust host serves its own conversations with `haest::acp::AcpAgent` (feature
`acp`).

## Watch and drive haest from a window (experimental)

`haest-gui` is a desktop window onto the haests running on this machine: each one's stream as it
happens, a timeline of its turns (model calls split by what the prompt cache served), its
subagent tree, and one Waiting panel, the approvals and questions of every haest attached. It
reads each haest's control socket, the one `haest ctl` reads. Experimental, and tested on macOS
only (Linux and Windows are not supported yet).

```sh
cargo install haest-cli haest-gui                      # `haest` and `haest-gui`
haest --profile claude --control-socket command        # one terminal
haest-gui                                              # another
```

`--profile claude` gives the model its tools and subagents in the real workspace: without a
profile or `tools`, haest offers none, and the window has no tool calls or approval asks to
show. `command` lets the window send input, interrupt, switch the model and effort, and answer
approvals; `watch` only shows. An approval ask goes to the terminal and to the window at once:
the first answer counts, and the other side stops asking. From a checkout of haest, the window
builds through its own manifest (it is not in the workspace, so GPUI never builds with haest):
`cargo run --release --manifest-path crates/haest-gui/Cargo.toml`. Its
[README](https://github.com/haest-werk/haest/blob/main/crates/haest-gui/README.md) has the rest:
the flags, replaying a recording, screenshots without a display.

## Keep a conversation running in the background

`haest --bg` starts the conversation in a process of its own, with no terminal, and returns
its id. The conversation goes on when you close the terminal, log out of the ssh session or
start another haest. `haest attach` opens it in a terminal; several terminals may attach to
one conversation at once.

```sh
haest --bg --profile claude -w real "fix the build"   # prints its id, e.g. 3f9a0c1e
haest attach                  # the one running (or: haest attach 3f9a)
haest ctl list                # every haest on this machine; a background one says so
haest ctl logs 3f9a --follow  # what its terminal would have shown, and why it stopped
haest ctl stop 3f9a           # ends it; its session is saved (haest --resume goes on with it)
```

At an attached prompt you see what ran while nobody watched, then type as at haest's own
prompt: a turn, or a slash command (`/model`, `/compact`, your skills), which runs in the
background conversation. Ctrl+D or `/detach` leaves it running; `/stop` ends it; Ctrl+C stops
the turn that runs, and a second Ctrl+C before that turn ends leaves it running too, where haest
in one process would quit. Each terminal sees the input the others type. An approval is asked at every
attached terminal as haest asks it in one process: the prompt makes way for the question (what
you typed there waits for you), `y`, `a` (always) or `n` answers it, and the first answer from
any terminal counts. Keys typed before the question showed answer nothing; a line typed at the
prompt is always input for the conversation, `y` included.

To make every interactive haest run this way, turn on
[`background_session`](settings.md#background_session) in your own config file
(`background_session = true`), with `HAEST_BACKGROUND_SESSION=true` or with
`--background-session`: `haest` starts the conversation in the background and attaches. A
`--resume <id>` of a session that already runs in the background attaches to it instead of
starting a second one. `-p`, `--json` and `--stdio` run as always.

What holds for a background conversation:

- It needs the real workspace (`-w real` or `workspace = "real"`): the sandbox keeps its edits
  in memory, where nothing attached could `/apply` them. haest refuses to start one in the
  sandbox.
- With nobody attached, an approval waits until someone attaches and answers it. If you set
  [`timeouts`](settings.md#timeouts) yourself, its `ask` applies instead.
- Each conversation is its own process: one that crashes takes no other with it. SIGTERM ends
  it as `haest ctl stop` does; SIGHUP does nothing.
- Only you reach it: its control socket is in [`control_dir`](settings.md#control_dir),
  readable by you alone, and what an attached terminal types counts as your own input.
- Its log is `<data_dir>/background/<id>.log`, kept after it ends. Nothing removes old logs
  yet.
- Unix only (macOS, Linux), as the CLI is. All of it is haest-cli's `daemon` feature, on by
  default: `cargo install haest-cli --no-default-features` builds a haest without it.

## Use a Claude subscription and a Claude Code prompt

Two settings, independent of each other: the credential and the system prompt.

### The subscription token

`claude setup-token` prints a one-year OAuth token for your Claude Pro, Max,
Ultra, Team or Enterprise subscription. Set it as `CLAUDE_CODE_OAUTH_TOKEN` and pick
an `anthropic:` model:

```sh
claude setup-token
export CLAUDE_CODE_OAUTH_TOKEN='the-token-it-prints'
haest --profile claude -m anthropic:claude-sonnet-5-5
```

haest sends `Authorization: Bearer` with Claude Code's OAuth headers. If both
`ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` are set, the gateway bearer
wins; then the OAuth token; then `ANTHROPIC_API_KEY`. Each also accepts haest's
`HAEST_` prefix and `_COMMAND` form (for example
`HAEST_CLAUDE_CODE_OAUTH_TOKEN_COMMAND`), through the same key lookup as
[`ANTHROPIC_API_KEY`](environment.md#provider-keys).

### The prompt

`--profile claude` reads your `CLAUDE.md` files and Claude skills, but it does
not copy Claude Code's own system prompt. Keep a versioned copy and append it:

```sh
mkdir -p ~/.config/haest/prompts
cp ~/path/to/claude-code-2.1.327-system-prompt.md \
  ~/.config/haest/prompts/claude-code-2.1.327.md

haest --profile claude -m anthropic:claude-sonnet-5-5 \
  --append-system-prompt "$(cat ~/.config/haest/prompts/claude-code-2.1.327.md)"
```

Append is the right default: haest keeps its own tool guide, workspace notes,
loaded instruction files and safety sections. `--system-prompt` replaces only
haest's identity paragraph, not those sections (unlike Claude Code's flag,
which replaces its whole default prompt). haest has no
`--system-prompt-file`; the shell's `$(cat ...)` is the file form.

`--profile claude` sets `env_passthrough = all`, so real shell commands and
MCP servers started by that run inherit the token. Use `env_passthrough =
core` or `none` in `[profiles.claude]` in your own config file when the tools
should not see it.
