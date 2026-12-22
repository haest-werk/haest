# haest

haest is a coding agent for your terminal, and a Rust library for embedding the
same agent in your own program. It calls a model, runs the tools the model asks
for, feeds the results back, and repeats until the model answers.

![haest in line mode at a terminal: the banner with its chestnut horse mascot, the model, low effort, a real workspace whose edits go straight to disk, and the directory with its git branch. Below the prompt come a Read, two Bash runs and an Edit drawn as blocks. The Edit's diff is numbered by the file's lines, with the removed line on red, the added one on green and the changed word marked in each. The answer is drawn as markdown with a heading, a three-item list and Python code, and the turn ends with a line saying how long it took and what it spent.](https://raw.githubusercontent.com/haest-werk/haest/main/docs/shots/cli/line.png)

New here: [Install](#install) it, then [Use the CLI](#use-the-cli). After that,
[docs/quickstart.md](https://github.com/haest-werk/haest/blob/main/docs/quickstart.md)
takes five minutes for the CLI and five for embedding haest in your own Rust program,
and [docs/howto.md](https://github.com/haest-werk/haest/blob/main/docs/howto.md) has one
recipe per task. The rest:

- [PLAN.md](https://github.com/haest-werk/haest/blob/main/PLAN.md): decisions and status
- [ROADMAP.md](https://github.com/haest-werk/haest/blob/main/ROADMAP.md): what is not built yet
- [CONTRIBUTING.md](https://github.com/haest-werk/haest/blob/main/CONTRIBUTING.md): working rules
- [CHANGELOG.md](https://github.com/haest-werk/haest/blob/main/CHANGELOG.md): what each release changed

On crates.io as [`haest`](https://crates.io/crates/haest) (docs on
[docs.rs](https://docs.rs/haest/)), source at
[github.com/haest-werk/haest](https://github.com/haest-werk/haest/).

## Install

haest runs on macOS and Linux. Pick one:

```sh
brew install haest-werk/tap/haest     # Homebrew: prebuilt, puts `haest` on your PATH
```

```sh
cargo install haest-cli               # from source
```

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/haest-werk/haest/releases/latest/download/haest-cli-installer.sh | sh
```

`cargo install` needs Rust 1.95 or newer; `rustup update` gets it.
[Releases](https://github.com/haest-werk/haest/releases/) from 0.11.0 on also have a
shell installer (the last block) for their prebuilt binaries: Apple Silicon and Intel
Macs, ARM64 and x86_64 Linux. It puts `haest` in `~/.cargo/bin`. The Linux binaries
need glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36, RHEL 10 or later); on
musl (Alpine) or an older glibc, use `cargo install`.

Then give it a key. The default model runs on OpenRouter, and
[openrouter.ai/keys](https://openrouter.ai/keys/) gives you one:

```sh
export OPENROUTER_API_KEY=...         # for the default model; anthropic:... models read ANTHROPIC_API_KEY, openai:... models OPENAI_API_KEY
```

haest looks for each key as `HAEST_<NAME>` first, so you can give haest its own key,
separate from other tools that read the plain variable (Claude Code bills
`ANTHROPIC_API_KEY`, for example). To keep the key out of your environment, give haest
a command that prints it: `export HAEST_OPENROUTER_API_KEY_COMMAND='pass show openrouter'`.
haest runs it the first time it needs the key. Every provider's key and endpoint
variable is in
[docs/environment.md](https://github.com/haest-werk/haest/blob/main/docs/environment.md#provider-keys).

A Claude Pro, Max, Ultra, Team or Enterprise subscription can be used with a
one-year token from `claude setup-token`: set it as `CLAUDE_CODE_OAUTH_TOKEN`
and pick an `anthropic:` model. haest sends it as a bearer token with Claude
Code's OAuth headers. `ANTHROPIC_AUTH_TOKEN` (a gateway's bearer token) takes
precedence when set, then the OAuth token, then `ANTHROPIC_API_KEY`.

From a checkout, `cargo run -p haest-cli --` takes the same arguments as `haest`.

## Use the CLI

### First run

```sh
haest -p "say hi"                     # one answer, then exit
haest                                 # a conversation: type, Enter sends, Ctrl+D quits
```

Out of the box haest is only a model. It has no tools, so it can't read or change
files, and it ignores AGENTS.md, CLAUDE.md, skills, MCP servers and mods. Tools you
turn on run in a sandbox unless you say otherwise. Turn on what a run needs:

```sh
haest --tools read,grep,glob -p "what is this project?"
haest --tools all                     # every built-in tool, in the sandbox
haest --tools all -w real             # the same on your real files, with your bash
haest --profile claude                # everything haest can use from your Claude Code setup
haest --profile full                  # the same, plus ANVIL questions and the model's thinking
haest --profile freehand              # only a shell and a short prompt, modeled on Microsoft's Freehand paper
```

The sandbox is a simulated bash working on a copy of the current directory, with no
network and none of your installed programs (no `python3`, no `cargo`). The model's
edits stay there until you type `/apply`. `/changes` lists them, and if you quit with
unapplied edits, haest warns you first. `-w real` (`--workspace real`) works on your
real files and runs your bash. In that mode haest asks before the commands it knows
you can't undo (a recursive delete, rewriting git history, `sudo`). Answer `y`, `a`
for always, or `n`. What you want on every run goes in `~/.config/haest/config.toml`
([Settings](#settings)).

The default model is `openrouter:anthropic/claude-sonnet-5.5`. `-m` picks another
(`-m anthropic:claude-haiku-5-5`), `-e` sets its reasoning effort (`-e low`), and
`haest models` lists the models haest knows, with their windows and prices.

haest has no model aliases until you adopt the ones it proposes or write your own.
`haest models aliases --adopt` writes the proposed ones (`haiku`, `opus`, `glm`,
`ergo` and more) into your config.toml; `--dry-run` shows them first, and one you
already have is kept unless you add `--overwrite`. Then `-m` takes an alias: `-m haiku`
is the newest Haiku, on the first provider you have a key for: Anthropic's own API
before OpenRouter, and before a providers.json entry such as `opencode-go`. A model
id without its provider needs no alias (`-m glm-5.4`). `haest models aliases` lists
every alias and what it runs on for you now. Write your own, or change which provider
goes first:

```toml
provider_order = ["opencode-go"]          # before haest's own order

[model_aliases]
fast = "anthropic:claude-haiku-5-5"
big = ["anthropic:claude-opus-5-5", "openrouter:anthropic/claude-opus-5.5"]   # best first
carbon = { family = "google", tier = "carbon" }   # the newest Gemini Carbon
```

`haest models update` downloads a newer model catalog (new models, prices, context
windows) without a new haest, shows what it changes, and every haest runs on it from
its next start; `--dry-run` only shows, and `--force` writes a download older than
the one you have. haest never downloads one on its own.

The banner has haest's mascot beside it: a chestnut horse or a chess knight, picked
at random each start. Now and then something else shows up.

### One answer, or a conversation

`-p` (`--print`) answers once and exits; with no prompt after it, it reads the prompt
from stdin. The answer goes to stdout and the work (tool blocks, the spinner, the
cost) to stderr, so `haest -p "..." > answer.md` keeps the answer alone, as the model
wrote it. `--json` prints every event instead (streamed text, each tool call and its
result), one JSON object per line.

Run it without `-p` and you get a conversation: type a line, Enter sends it, and the
answer streams in. When you quit a conversation that has started, haest prints the
command that picks it back up.

### Line mode or the TUI

```sh
haest --ui tui                        # or ui = "tui" in config.toml
```

The default, `line`, prints everything as normal terminal output and reads your next
message with a line editor. `tui` pins a panel to the bottom of the terminal: a
multi-line input box, a row with directory, branch, model and effort (and `sandbox`
while your edits wait in one for `/apply`), and a row with what the turn cost and how
full the context is. Output scrolls up into the normal scrollback, so scrolling,
search and copy work as usual, and it stays there after you quit. Approval questions
show up in the panel. `-p`, `--json` and `--stdio` always print plain lines.

![haest's TUI pane at the bottom of a terminal: the end of an answer in the scrollback above it, with a heading, a list and Python code, and the line saying how long the turn took and what it spent. Below that, the composer between two rules holds a message typed on two lines. Under it, one row shows the directory, its git branch, the model and its effort, and another shows the turn's tokens and spend, how full the context is and the Ctrl+J new line hint.](https://raw.githubusercontent.com/haest-werk/haest/main/docs/shots/cli/tui.png)

### Slash commands

`/help` lists them, with the ones your mods add.

| Command | What it does |
|---|---|
| `/help` | List the commands, your mods' and skills' included |
| `/model [provider:model \| alias]` | Show the model, or switch to another |
| `/alias [name [provider:model ...]]` | List the model aliases and what each runs on now, show one, or set one (saved in your config.toml) |
| `/unalias <name>` | Take away an alias you set, here and in your config.toml |
| `/effort [level]` | Show the reasoning effort, or set it (`default`: the model's own) |
| `/budget [usd]`, `/spend` | Show what you've spent and every limit, or set limits: `<usd>`, `tokens <n>` (models with no price), `turn <usd>`, `agent <usd>` (each subagent started from then on), `steps <n>` (model calls a turn) and `agent-turns <n>` (turns agents and jobs may start in a row with no message from you), several at once. `0` removes one. End with `for 2h`, `for 30m` or `today` to change them for a while; a turn limit without that lasts until haest exits. `off [30m\|2h\|today]` lifts them all (an hour by default), `on` ends that early |
| `/compact` | Summarize the conversation so far, to free its context window |
| `/btw <question>` | Ask a quick side question about the conversation; nothing is saved |
| `/clear` | Start a fresh session |
| `/skills` | Look for skills again and list them |
| `/changes`, `/apply` | List the sandbox's edits, write them to your real files |
| `/disable-tool [name]` | Refuse every call of a tool until `/enable-tool`, subagents included, kept across `/clear` and resume; the model still sees the tool, so the prompt cache holds. No name: list the refused ones |
| `/enable-tool <name>` | Take back a `/disable-tool` |
| `/automations [show\|log\|pause\|resume\|run\|rerun\|stop <name>]` | EXPERIMENTAL: list the conversation's automations and loops, or look after one ([docs/automations.md](https://github.com/haest-werk/haest/blob/main/docs/automations.md)) |
| `/plan [topic]` | Plan without changing anything: tools that are not read-only are refused until `/plan off` |
| `/<skill> [args]` | Run a skill |
| `/expand` | Show the full output of the last tool call that was cut short |
| `/theme [name]` | Pick a color theme, with a live preview ([Themes](#themes)) |
| `/exit` | End the conversation (`/quit` too) |

At `haest attach` the terminal is a window onto a session that runs on its own:
`/exit`, `/quit` and `/detach` leave it running, `/stop` ends it, and `/help` and
`/expand` work as above. Anything else you type is sent to the session.

### Keys

- Ctrl+C stops the current turn. Press it again before the turn has stopped and haest
  quits. At the prompt it clears the line.
- Ctrl+D on an empty line quits. If you have unapplied sandbox edits, haest warns you
  first; a second Ctrl+D quits anyway.
- Ctrl+Z hands the terminal back to your shell; `fg` brings haest back.
- Up and Down step through what you typed before. Line mode and the TUI share the
  history.
- In the TUI: Ctrl+J starts a new line (so do Alt+Enter, and Shift+Enter where the
  terminal tells it apart, which tmux does not); Tab completes a slash command;
  Ctrl+O does what `/expand` does, even while a turn is running.

### Tool calls and edits

Each tool call is drawn as a block: a green `●` when the call worked or a red `✗` when
it failed, the tool's name, and what it worked on (a path, a command, a pattern).
Under it is what the call did. Read says how many lines it read, never what they say.
Bash shows what the command printed, with the exit code in red when it failed. Edit
and Write count the lines added and removed, then show the diff, numbered by the
file's lines: removed rows on red, added rows on green, the changed words on a
stronger shade, the code colored by its language. Glob and Grep show what they found.
A call that took a second or more says how long. A long output shows its first rows
and `… +K lines`; `/expand` (or Ctrl+O in the TUI) shows all of it.

The answer is drawn as markdown at a terminal: headings, lists, quotes, tables that
wrap to the width, links, and code colored by its language on a faint shade of its
own (none when haest can't tell whether your terminal is light or dark). There's no
border around code, so you can copy it straight out. `--markdown off`
(`markdown = "off"`) prints the model's raw text.

### Sessions and profiles

```sh
haest --resume                        # continue the latest session in this directory
haest -r <id>                         # a session by its id; haest sessions lists them
```

Every conversation is saved as a session file under `~/.local/share/haest/sessions`
(the `data_dir` setting). `--profile claude` turns on Claude Code's instruction files
and skills, every built-in tool, subagents, web search, the project's MCP servers and
the real workspace, and at an interactive terminal draws the pane, as Claude Code
does. [The `claude` profile](#the-claude-profile) says what it reads and what that
costs. `--profile full` adds ANVIL questions and the model's thinking text
([The `full` profile](#the-full-profile)). `--profile freehand` goes the other
way: Bash and a short prompt, at about half the cost of `claude`
([The `freehand` profile](#the-freehand-profile)).

### Background, watching and driving

```sh
haest --bg -w real "fix the build"    # start it in the background and print the session id
haest attach [id]                     # open it in this terminal (several may): Ctrl+D detaches, /stop ends it
haest ctl logs <id> --follow          # its log; haest ctl stop <id> ends it
HAEST_BACKGROUND_SESSION=true haest -w real   # every interactive haest runs in the background and attaches
haest ctl events <id> --follow        # watch a haest running with control_socket = "watch" (haest ctl list finds it)
haest --stdio                         # let another program drive haest: JSON requests on stdin, events on stdout
haest --broker-url wss://broker.example/agents   # a broker watches the conversation; its token is HAEST_BROKER_TOKEN
haest acp --profile claude            # an editor's agent (Zed, JetBrains): docs/howto.md, "Use haest from Zed (ACP)"
haest --durable -w real -p "migrate"  # EXPERIMENTAL: save each turn to the session file as it runs (not in the sandbox)
haest -r <id> --durable -w real -p    # finish a turn that was killed halfway
haest -r <id> --durable -w real --wake deploy='{"ok":true}' -p   # EXPERIMENTAL: send `deploy` to the turn waiting for it, so it carries on
haest ctl wake <id> deploy '{"ok":true}'   # the same, to a haest running with control_socket = "command"
haest settings                        # every setting, its value and where it came from
haest models                          # the models haest knows
```

### The command line

Every setting is also a flag ([Settings](#settings);
[docs/settings.md](https://github.com/haest-werk/haest/blob/main/docs/settings.md)
lists them all). These are the CLI's own flags and commands:

| Flag or command | What it does |
|---|---|
| `[prompt]` | What to ask. Without it, at a terminal, haest starts a conversation |
| `-p`, `--print` | Answer once and exit; reads the prompt from stdin when none is given |
| `--json` | Every loop event as one JSON line on stdout (implies `--print`) |
| `-r`, `--resume [id]` | Continue a session: its id, or the latest one in this directory |
| `--bg` | Start the conversation in the background and print its id |
| `--wake event[=payload]` | EXPERIMENTAL: with `--resume` and `--durable`, send an event to the turn waiting for it |
| `-C`, `--cwd <dir>` | Work in this directory instead of the current one (after a command too) |
| `-V`, `--version` | Print the version |
| `haest models` | The models haest knows, with their windows and prices |
| `haest sessions [--here]` | Saved sessions, newest first; `--here`: only this directory's |
| `haest settings` | Every setting: its value and where it came from (takes every setting flag) |
| `haest automations check <file>` | EXPERIMENTAL: read an automation and say every mistake in it, by line |
| `haest automations list`, `test`, `approve`, `install`, ... | EXPERIMENTAL: rules that run with no haest open ([docs/permanent-automations.md](https://github.com/haest-werk/haest/blob/main/docs/permanent-automations.md)) |
| `haest attach [id]` | Open a background session in this terminal |
| `haest acp` | Serve an editor over the Agent Client Protocol on stdin and stdout |
| `haest ctl list [--json]` | The haests running here with a control socket |
| `haest ctl inspect <id> [--json]` | One conversation now: its model, state, messages and cost |
| `haest ctl events <id> [--after N] [-f] [--json]` | Its stream; `--follow` keeps showing new frames |
| `haest ctl send <id> <text>` | Send it input, as another program's; waits for the turn it joins to end |
| `haest ctl interrupt <id>` | Stop its running turn |
| `haest ctl stop <id>` | End the conversation; the session is saved |
| `haest ctl logs <id> [-f]` | A background session's log, also once it has ended |
| `haest ctl wake <id> <event> [payload]` | EXPERIMENTAL: send an event to its durable turn that waits for it |

`ctl send`, `interrupt`, `stop` and `wake` need `control_socket = "command"`;
the rest work with `"watch"` too. An id may be shortened to a prefix only it has.

### Themes

![Four haest themes in a two-by-two grid, each drawing the same sample turn: a prompt, an edit's diff, a failed cargo test marked with a cross, and an answer that ends with a line of Rust. ansi, catppuccin-mocha and dracula are on dark backgrounds, github on a light one.](https://raw.githubusercontent.com/haest-werk/haest/main/docs/shots/cli/themes.png)

```sh
haest --theme dracula                 # this run
export HAEST_THEME=catppuccin-mocha   # every run from this shell
```

```toml
# ~/.config/haest/config.toml
theme = "github"
```

The `theme` setting picks the colors haest draws in at a terminal: code in the answer
and in a diff, the accent (inline code, the `❯` before your prompt), the marks for a
call that worked or failed, the shades under a diff's rows, code blocks and the bar
under your turn. `ansi`, the default, uses the terminal's own 16 colors, so it follows
your terminal's theme, light or dark. It is one of bat's 32 themes, and any of bat's
other 31 works too (`catppuccin-mocha`, `dracula`, `github`, `gruvbox-dark`, `nord`,
`solarized-light`, ...). Case, spaces and punctuation don't matter, so
`Catppuccin Mocha` works.

`/theme` lists the themes, numbered, in three groups: your terminal's colors, Dark and
Light, with your terminal's side of dark and light first. Type a number or a name and
haest draws in that theme at once, with a sample: your turn, an edit's diff, a failed
command, then an answer with code. Enter keeps it for the run; Ctrl+D or Ctrl+C goes back to the one before.
`/theme <name>` skips the list. haest never writes your config file: when you keep a
theme, haest prints the line to paste into your config.

![The /theme picker: 32 numbered themes grouped under three headings, the terminal's own colors (ansi, base16, base16-256), Dark and Light, with ansi marked as the current one. The name dracula is typed at the prompt, its sample is drawn in dracula below, and the prompt offers Enter to keep dracula or Ctrl+D to go back to ansi.](https://raw.githubusercontent.com/haest-werk/haest/main/docs/shots/cli/theme-picker.png)

A theme of your own is a `.tmTheme` file (the TextMate format bat and Sublime Text
read) in `<config dir>/themes/`, which is `~/.config/haest/themes/` unless you moved
the config dir. Its name is its file name, spelled as a setting: `My Theme.tmTheme`
is `my-theme`. A file with the same name as a bat theme replaces it.

haest never paints the terminal's background, so a theme only looks right on a
terminal background close to its own: GitHub's dark text on a black terminal is hard
to read. Colors are 24-bit where `COLORTERM` is `truecolor` or `24bit`; otherwise
haest picks the nearest of the 256 colors. `NO_COLOR` (set to
anything but empty) turns color off and keeps bold and dim; a pipe, `--json` and
`--stdio` get no color either. `haest attach` and `haest ctl events` draw in the
`theme` setting; only the conversation's own terminal has `/theme`.

## Settings

haest starts bare: no tools, no instruction files, no skills, no MCP, no mods,
no web search, in the sandbox. Every brake is on: approvals, turn caps and
conversation caps. A run gets what you turn on. New behavior is opt-in too:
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
| [docs/automations.md](https://github.com/haest-werk/haest/blob/main/docs/automations.md) | EXPERIMENTAL: rules that wait for something and then run steps: every trigger, condition and step with an example, how to turn them on, and how to use them in a program of yours |
| [docs/permanent-automations.md](https://github.com/haest-werk/haest/blob/main/docs/permanent-automations.md) | EXPERIMENTAL: the same as files you approve, run by the system with no haest open |
| [docs/limitations.md](https://github.com/haest-werk/haest/blob/main/docs/limitations.md) | the rare edge cases haest deliberately doesn't handle, by area, and how your files stay safe in them |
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
skill catalog, every built-in tool, subagents, the Monitor tool, native web
search, the project's MCP servers (in a trusted dir), the real workspace, a
retry with a lower output cap when a key's credit can't pay for it
(`clamp_max_tokens`), and your whole environment for what haest starts
(`env_passthrough = all`). It is NOT parity: haest
does not read Claude Code's agents, commands, hooks, permissions, user or
plugin MCP servers, `@` imports, rules, memory or output styles. Claude
Code's hook scripts do run as they are when you bind them with the `hooks`
setting (`dialect = "claude"`).

At an interactive terminal it also draws a turn as Claude Code does: the
pane at the bottom of the terminal (`ui = "tui"`). `-p`, `--json` and
`--stdio` draw lines whatever `ui` says, so a program that drives haest
with this profile draws no pane. A profile's values win over your config
file's own, so to keep `ui = "line"` with it, put that under
`[profiles.claude]` in the file, or pass it as a variable or a flag.

Its caps are Claude Code's. No turn is capped: no limit on model calls, USD,
minutes or tokens per turn, no size check on a request before it is sent,
and no limit on turns that run with no message from you. One subagent has no
spend or time cap of its own, and subagents nest 3 deep, 20 at once. The
conversation's budget stays: `max_conversation_usd` ($20 unless you set it,
`/budget 40` during a session) and `max_conversation_tokens`, with
`max_repeats`. Each one stays yours to set, under `[profiles.claude]`, as a
variable or as a flag.

The `claude` and `full` profiles turn on every new setting that is off by
default, so a program that drives haest with one gets each new behavior as
it lands, the CHANGELOG naming it. Among them is `tool_guidance`: the Agent
and Bash descriptions teach when to start a subagent, how to brief one, and
how to wait for a condition, and Bash asks for its `description` on every
call. To keep one off, set it under
`[profiles.claude]`. The one exception is the quiet nudge: no profile opts a
model into it ([docs/turn-end.md](docs/turn-end.md)).

That context costs tokens on every call. One "reply ok" turn on this machine
(2026-11-10, claude-sonnet-5.5): bare sent 179 input tokens ($0.0004),
`--profile claude` sent 45,764 ($0.11).

### The `full` profile

`--profile full` is for you at a terminal. It sets the built-in `claude`'s
entries (your `[profiles.claude]` does not apply), plus two things `claude`
leaves off. The model may ask you questions as ANVIL
blocks (`anvil`, all four kinds): once its turn ends, haest asks you each
one and sends your answers as your next turn. And haest asks the
provider for the model's thinking text (`thinking_display = "summarized"`),
shown dimmed while it works. It leaves the model, the effort and the theme
to you. `-p`, `haest acp` and a background session turn ANVIL off, since
nothing there answers a block.

Two warnings:

- claudewerk must never use it, nor any program that drives haest and
  teaches ANVIL itself. `--stdio` and `--json` keep ANVIL on, so the model
  would get two ANVIL guides and each answer would be framed twice. Such a
  program uses `claude`.
- On an `openai:` model with an effort, every call fails with a 400 unless
  OpenAI has verified your organization. The error says how to turn the
  thinking text off (`--thinking-display omitted`, or
  `thinking_display = "omitted"` under `[profiles.full]` in your config file).

### The `freehand` profile

`--profile freehand` follows Microsoft's Freehand paper (arXiv 2612.02442).
The paper gives a model one shell, a prompt of about 200 words and no
workflow, and lets it decide how to work. haest builds that design itself
and uses none of Microsoft's code.

The model gets:

- Bash, on your real files. A call runs in the foreground until it ends or
  hits its timeout, and never moves into a background job on its own.
  `run_in_background` starts a job, and TaskStop stops one. Under `-p` a
  background job is stopped when the run ends with the final answer, and
  the model is told so when it starts one.
- A prompt of 100 words: work through the shell, no required workflow,
  every call costs tokens and time.
- Its history as a file it can edit (`history_file`). Before every model
  call haest writes the conversation to
  `<data_dir>/spill/<session id>/history.json`. The model can drop, shorten
  or reorder messages there with its shell, and the next call sends its
  version. If the edited file is not valid history (not JSON of that shape,
  a tool call without its result, over 8 MiB), haest keeps the history as
  it was and tells the model why.
- A meter (`meter`). After each step that ran tools, the model reads its
  step, context size, tokens, cost and elapsed time:
  `[haest] step 12 | context 48210 / 200000 tokens | total in 512300 (cached 401200) out 9100 | $0.8400 | 6.5 min elapsed`.

It turns off, whatever your config file says:

- every other tool: Read, Write, Edit, Grep, Glob, Monitor, Code,
  subagents, web search, image generation
- the project's MCP servers and mods
- AGENTS.md, CLAUDE.md and skills, which it reads only if it `cat`s them
- ANVIL and tool guidance

It keeps your own MCP servers (`mcp_config`; the project's stay off), your
approvals and hooks, and `append_system_prompt`.

Like the paper, it puts no cap on a turn. The conversation's budget
(`max_conversation_usd`) and `max_repeats` stay at their defaults.
Compaction runs only at 80% of the window. The paper turns compaction off
and summarizes only when the context overflows; haest has no compaction
that waits for overflow, so 80% is the closest it gets.

Cost and pass rate against `--profile claude`, measured on 2026-12-15 with
`evals/code` (180 runs: three long tasks, 10 reps per model and profile):

| model | `claude` pass, cost | `freehand` pass, cost | cheaper by |
|---|---|---|---|
| claude-haiku-5.5 | 28/30, $0.19 | 27/30, $0.08 | 58% |
| claude-sonnet-5.5 | 28/30, $2.25 | 30/30, $1.15 | 49% |
| claude-opus-5.5 | 30/30, $3.62 | 30/30, $1.91 | 47% |

The pass rates are within noise at 30 runs each. Most of the saving is the
context every call sends: about 0.9k tokens of prompt and tool schemas,
against about 6.5k under `claude`. Freehand also takes fewer steps where
`claude` reaches for Monitor and background jobs: on the task that waits
for a slow build, claude-haiku-5.5 took 25 steps a run under `claude` and 7
under `freehand`. The table was measured before TaskStop was added to this
profile. A rerun on claude-haiku-5.5 with TaskStop (30 runs) came out the
same: 27/30, $0.08.
[evals/code/RESULTS.md](https://github.com/haest-werk/haest/blob/main/evals/code/RESULTS.md)
has the per-task numbers.

What it gives up:

- Edits go through the shell (`perl -pi`, heredocs), with no Edit tool,
  no stale-file check and no diff of the edit.
- No subagents, so no parallel work.
- No web tools.
- No project instructions unless the model reads them.

The measured tasks needed no multi-file edits, subagents, web tools or
project instructions.

## Background jobs, sessions, files

With the `loops` setting on (the `claude` and `full` profiles), `/loop 5m
check the deploy` runs a prompt now and then every 5 minutes, and `/loop`
with no interval lets the model pace it with `ScheduleWakeup`, as in Claude
Code. The model can also schedule a prompt on a cron expression in local
time (`CronCreate`, `CronList`, `CronDelete`). A run is a turn of its own,
between turns only, for 30 days at most. With `durable` on, every loop is
kept in the session file and a resume brings it back. A recurring loop that
missed runs while haest was not running runs once, late, right after the
resume, however many runs it missed, and then keeps its schedule. A missed
one-shot job is not run: the model asks you whether to run it now. A print
mode resume (`haest -p --resume`) runs none of them. Details in
[docs/loop.md](docs/loop.md).

With the `automations` setting on (EXPERIMENTAL; the `claude` and `full`
profiles), the model can also arm rules that wait for something, check a
condition, and only then run commands, tell you or start a turn. Ask for "tell
me when CI on PR 412 goes red" and it writes this, in GitHub Actions' syntax:

```yaml
name: red-ci
on:
  poll:
    run: gh pr checks 412 --json name,bucket
    every: 1m
if: event.json.exists(c, c.bucket == 'fail')
steps:
  - uses: prompt
    with:
      prompt: CI is red on PR 412. Read the failing job and fix it.
```

Waiting costs no model call. Rules also wake on files, a log's lines, a
process, a socket, the clock or another rule, and `/automations` lists them:
[docs/automations.md](https://github.com/haest-werk/haest/blob/main/docs/automations.md).
A rule can also be a file that you approve and the system runs with no haest
open (`haest automations install`):
[docs/permanent-automations.md](https://github.com/haest-werk/haest/blob/main/docs/permanent-automations.md).
The engine is a crate you can use without haest:
[haest-automations](https://github.com/haest-werk/haest/blob/main/crates/haest-automations/README.md).

Background jobs (`run_in_background` on Bash, or a Bash call still running
after `bash_yield`; Monitor streams a command's lines, TaskStop stops either)
exist only in the real workspace; haest kills them when it exits on its
own. A kill (`kill -9`) or a crash leaves it no chance: a job, or a command
still running in the foreground, runs on, unwatched. A job that
exits, a subagent's message for main or a background subagent's answer is a
turn you did not start: during a turn it is read at the turn's next step; at
the prompt it runs at once, and the prompt comes back after it with what you
had typed (`wake_on_arrival = off` announces it above the prompt and runs it
when you press Enter). `haest -p` waits for background subagents before it
exits. The model reads each such turn as Claude Code's own
`<task-notification>` block (a task id, `completed`, `failed` or `killed`, a
one-line summary, then what it printed or answered), so it, and a host that
shows the conversation, never takes it for your words.

More providers go in `<config dir>/providers.json`
([an example](https://github.com/haest-werk/haest/blob/main/docs/examples/providers.json)), your mods in
`<config dir>/mods`, your themes in `<config dir>/themes`; sessions are saved under
`~/.local/share/haest/sessions` (`data_dir`). In a conversation, `/help` lists the
commands ([Slash commands](#slash-commands)).

A reply with text and no tool call ends the turn, as in Claude Code. A model
measured to end turns on a progress note without acting (Meta's Muse models)
is asked once, at such an end, to take the step it only described or to
reply with nothing (the quiet nudge), subagents too. A reply that acts is
shown after a notice that says why work started again; a reply that does
not is kept from you, so a finished answer shows nothing more. It costs one
more model call at such an end. It is opt-in at every level: a catalog row,
a providers.json entry (`"nudgeTextEnd": {"<model>": true}`), or your
`[quiet_nudge]` table (`include` opts models in, `exclude` opts them out and
wins). No profile turns it on. Why, and every switch:
[docs/turn-end.md](docs/turn-end.md).
An MCP tool that asks you something and returns before you answer (a
dialog) belongs in its server's `interactiveTools` in `.mcp.json`
([an example](https://github.com/haest-werk/haest/blob/main/docs/examples/mcp.json)):
a turn that ends right after it waits on you, and is not nudged.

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
| `haest-automations` | EXPERIMENTAL: automations as files in GitHub Actions' syntax: triggers, CEL conditions, steps, and the engine that runs them. On no other haest crate, so a program with no agent in it can use it ([README](https://github.com/haest-werk/haest/blob/main/crates/haest-automations/README.md)); a version of its own, not on crates.io yet |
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
| `automations` | EXPERIMENTAL: `haest::automations` (rules, the engine and its runner); with `runtime`, the `automations` setting gives a conversation its tools and `/automations`. Off unless a host turns it on, then off unless the setting is | no |
| `acp` | `haest::acp` (haest as an Agent Client Protocol agent: `AcpAgent` serves an editor over stdin and stdout); turns on `runtime` and `session`. The protocol's crate turns on serde_json's `preserve_order` for the whole build: every `serde_json::Map`, yours too, keeps keys in insertion order, not sorted | no |

```toml
[dependencies]
haest = "0.11"
# or, the whole conversation with haest's own files, variables and flags (the CLI's way):
# haest = { version = "0.11", features = ["runtime", "config"] }
# or, a host with its own HTTP client, files and tools (the notebook example);
# `tools` still builds reqwest for WebFetch, so drop it too for a tree with none:
# haest = { version = "0.11", default-features = false, features = ["providers", "workspace", "tools", "settings"] }
```

## Embed it

```toml
[dependencies]
haest = "0.11"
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

There are some rare edge cases haest deliberately doesn't handle, because the fix
would cost more code than the case is worth.
[docs/limitations.md](https://github.com/haest-werk/haest/blob/main/docs/limitations.md)
lists them by area and, where your files are at stake, explains how they stay safe
when you hit one.

## License

MIT, see [LICENSE](https://github.com/haest-werk/haest/blob/main/LICENSE).
