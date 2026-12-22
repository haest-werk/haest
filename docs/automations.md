# Automations

EXPERIMENTAL. An automation is a rule: `on` something, `if` it matters, do
some `steps`. A rule can watch a command's answer, the lines of a log, files,
the clock or another rule, run commands when something happens, tell you, or wake
the model. Waiting costs no model call: a turn is spent only when a rule says
so.

Automations are off by default. The [`automations`](settings.md#automations)
setting turns them on, and the `claude` and `full` profiles have it on.

A rule made in a conversation ends with it. One that is to run whether a haest
is open or not is a file of yours: see
[permanent automations](permanent-automations.md).

You make one by asking: "tell me when CI on PR 412 goes red", "run the tests
every night and only bother me if they fail". The model writes the rule, tries
it, and arms it.

```yaml
name: red-ci
description: PR 412 is to go in today; a red check has to be fixed.
on:
  poll:
    run: gh pr checks 412 --json name,bucket
    every: 1m
    for: 2m
  cooldown: 15m
if: event.json.exists(c, c.bucket == 'fail')
steps:
  - uses: prompt
    with:
      prompt: CI is red on PR 412. Read the failing job and fix it.
```

The syntax is GitHub Actions' wherever the thing is the same. A rule is one
job on this machine, so `steps` sit at the top and there is no `jobs` or
`runs-on`.

## Turn them on

```sh
haest --profile claude          # on in `claude` and `full`
haest --tools all -w real --automations
```

or `automations = true` in `~/.config/haest/config.toml`. The `haest` command is
always built with them. Until a release has them, build it from the repository
(Rust 1.95 or newer):

```sh
cargo install --git https://github.com/haest-werk/haest haest-cli
cargo install --path crates/haest-cli      # the same from a checkout
```

A program that embeds haest, or wants the rules without it, picks
[a cargo feature](#in-a-program-of-yours).

## Which tool for what

| You want | Use |
| --- | --- |
| a prompt again on an interval, or until a goal is met | [`/loop`](loop.md) |
| a prompt at a time | a cron job (`CronCreate`) |
| the output of one command over the next minutes | Monitor |
| anything with a condition, steps that need no model, or a watch over days | an automation |

## Looking after them

| You type | What happens |
| --- | --- |
| `/automations` | lists them, with the loops |
| `/automations show red-ci` | the rule, where it stands, the last of its log |
| `/automations log red-ci` | every event it heard, and why it did or did not fire |
| `/automations pause red-ci`, `resume red-ci` | it hears nothing in between |
| `/automations run deploy env=staging` | runs it now, with inputs |
| `/automations rerun deploy` | does its last run again, from the step that failed; `rerun deploy all` from the start |
| `/automations stop red-ci`, `stop all` | ends it, and its run |

`haest automations check rule.yml` reads a rule and says every mistake in it
with its line. It runs nothing.

## `on`: what wakes it

| Trigger | Event | Its fields |
| --- | --- | --- |
| `poll` | a command's answer, `every` so often | `exit_code`, `text`, `json`, `changed` |
| `poll` with `each` and `key` | one for each new item of a list | the same, and `item` |
| `command` | each line of a command that keeps running (`tail -F app.log`) | `type`, `line`, `json`, `exit_code` |
| `job` | the same for a background job of the conversation | the same |
| `file` | files that match `paths` came, changed or went | `path`, `type`, `paths`, `files` |
| `process` | the process with this `pid` ended | `pid` |
| `socket` | each line written to a Unix socket at `path` | `line`, `json` |
| `schedule` | a `cron` expression, an interval (`every`) or a time (`at`) | `scheduled`, `missed` |
| `repository_dispatch` | another rule sent it (`uses: dispatch`) | `type`, `client_payload` |
| `workflow_dispatch` | you ran it by hand | `inputs` |
| `workflow_run` | another rule's run began or ended | `type`, `workflow`, `conclusion` |
| `session` | something happened in the conversation | see [below](#the-conversation-itself) |
| `quiet` | nothing came from the rule's other triggers for this long | `seconds` |

A `poll` with an `if` fires when the condition starts to hold, and again only
after it was false in between (`fire: rise`). Without an `if` it fires when
the answer changes (`fire: change`); `fire: every` fires each time. `for: 2m`
asks that it hold that long first. With `each`, what is in the list at the
first poll is learned and does not fire, unless `initial: fire`.

### Files

```yaml
name: test-on-save
on:
  file:
    paths: ['crates/**/*.rs']
    paths-ignore: ['**/generated/**']
    self-events: true
concurrency: { group: tests, cancel-in-progress: true }
steps:
  - run: cargo test -p haest-core --lib
  - if: failure()
    uses: prompt
    with:
      prompt: The tests fail since the last save. Say which and why. Change nothing.
```

`*` stays in one directory, `**` goes into all. A relative pattern starts where
the conversation works. `types` names `created`, `modified` or `deleted`; all
three when it is not there. `.git`, `target` and `node_modules` are left out
unless a pattern names them.

- **A burst is one event.** A `git checkout` of 4,000 files fires once, half a
  second after the last (10 s at most): `files` is how many, `paths` the first
  20, `path` and `type` those of the first.
- **A rule does not wake itself.** What changed while a step was at work is
  taken for that step's doing, so a rule that formats `*.rs` on save does not
  loop, nor do two rules that write each other's files. haest cannot know who
  wrote a file, so your own save at that moment is left out too, and the log
  says so. A step that still waits (for the running turn, or for plan mode to
  end) is not at work yet. A rule
  that changes nothing it watches sets `self-events: true` and hears all.
- **A directory that is not there yet**, `dist/` before the first build, has no
  files in it: the rule hears of them when it comes. Links are not followed.
- **Disks that tell nothing**, on the network for one: `every: 10s` looks that
  often.

### A process, a socket

`process: { pid: 4231 }` fires once, when that process is gone; whether it
failed is not known. After a restart of haest a new process may have the same
number: it cannot tell.

`socket: { path: run/build.sock }` makes a Unix socket that only you can write
to (mode 0600; root can too), for as long as the rule is armed. Any program of yours can wake
the rule with a line:

```bash
echo '{"done": true}' | nc -U run/build.sock
```

There is no network port to listen on: whoever reached it could start
commands. A log needs none of these: `command: { run: tail -F app.log }` with
an `if` on `event.line`.

These three need the real machine: in a sandboxed conversation they are refused.

### The conversation itself

`session: { types: [turn.end] }` hears the conversation. With no `types` it
hears all four:

| `type` | When | Its fields |
| --- | --- | --- |
| `turn.end` | the model's turn ended | `ok`, `error`, `seconds`, `usd` (the turn), `total_usd` (the conversation), `tokens` and `window` (its context) |
| `tool.after` | one of the model's tool calls came back | `tool`, `input`, `ok`, `text`, `seconds` |
| `subagent.end` | a subagent ended | `agent`, `ok` |
| `compacted` | the context was compacted | `tokens` |

```yaml
name: spend
on:
  session: { types: [turn.end] }
  cooldown: 1h
if: event.total_usd > 5
steps:
  - uses: notify
    with: { text: This conversation has cost more than $5 }
```

A rule does not hear a turn its own `prompt` started, nor the end of its own
agent (`max-chain` lets it). What a turn started that reports back later, a
background job for one, begins a turn of its own, and that one is heard. A
subagent's tool calls are not heard.

### Quiet

`quiet: 10m` fires once when none of the rule's other triggers brought
anything for that long, and again only after one did. Everything they bring
counts, what the `if` turns down too. A machine that slept, or a paused rule, is
not quiet. `event.trigger` says which one it was:

```yaml
name: training
on:
  command: { run: tail -F train.log }
  quiet: 10m
if: event.trigger == 'quiet'
steps:
  - uses: prompt
    with:
      prompt: The training log has said nothing for ten minutes. Is it stuck?
```

Beside the triggers: `cooldown` (not again so soon), `settle` (wait until
events stop coming, then fire once), `settle-max`, and `stop-after`. A rule
that names no `stop-after` ends after 30 days.

Schedules are in local time unless a `timezone` says otherwise. When the
machine slept through a time, the rule makes one late run.

## `if`: conditions

A [CEL](https://cel.dev) expression, or a list that must all hold. It reads
`event`, `prev` (the event before), `item`, `inputs`, `rule` and `now`. A name
that does not exist is an error, never false. Write `has(event.json.x)` where
a field may be missing.

## `steps`: what it does

They run in order. The first that fails ends the run, but for steps that say
`if: failure()` or `if: always()`.

| Step | What it does |
| --- | --- |
| `run` | a command, through the conversation's shell and sandbox |
| `uses: prompt` | wakes the model with a prompt and what the rule read; always the last step |
| `uses: agent` | a subagent does it; the conversation's context stays as it is |
| `uses: judge` | asks a small model one yes-or-no question about what the rule read |
| `uses: code` | a [Code](settings.md#code) program over the event and the tools |
| `uses: notify` | tells you, with no turn |
| `uses: dispatch` | sends an event to other rules |
| `uses: exit` | ends the run here |

What woke the rule is there for every step. A `run` step reads it in two ways:

```yaml
name: errors
on:
  command: { run: tail -F app.log }
if: event.line.contains('ERROR')
env:
  LINE: ${{ event.line }}
steps:
  - run: echo "$LINE" >> errors.txt
  - run: jq -r .event.line >> all.txt
```

The first step has it by name, the second as JSON on standard input. So never
write a bare `bash` or `python3` there: it would run its input.

`${{ }}` stands only for a whole value of `env` or `with`. It is refused
inside a command, so nothing an event says can become part of one, and for
what decides which program runs (`PATH`, `BASH_ENV`, `LD_PRELOAD` and their
like). A `prompt` is written out too: what the rule read goes along as data.
`shell` is one program's name or path (`bash`), without arguments.

A step with an `id` hands on what it printed: `steps.<id>.outputs.stdout`,
`.stderr`, `.exit_code` and `.json`.

### Steps that think

A `prompt` step is a turn in this conversation, with all of its context to pay
for. These are not:

```yaml
name: triage
on:
  poll:
    run: gh issue list --json number,title,body
    every: 10m
    each: event.json
    key: item.number
steps:
  - id: urgent
    uses: judge
    with: { question: Does this issue say that data is lost or that nobody can log in? }
  - if: "!steps.urgent.outputs.yes"
    uses: exit
  - id: cause
    uses: agent
    with:
      prompt: Find out which change caused this issue. Name the commit.
      max-daily-usd: 2
  - uses: notify
    with: { text: "${{ steps.cause.outputs.text }}" }
```

- `agent`: `prompt`, and `description`, `model`, `schema` (a JSON Schema for
  its answer), `isolation`, `max-daily-usd`. Outputs: `text`, `json`,
  `cost_usd`, `worktree`. **It can
  only read** unless the rule says `permissions: write`: no tool that changes a
  file, runs a command or starts another agent. It can still fetch a web page
  where the conversation can. With `write` its calls ask as any subagent's do.
  With `isolation: worktree` beside it, the agent works in a git worktree of
  its own and your files stay as they are: made from the last commit, removed
  when it changed nothing, else kept, and `outputs.worktree` is where. It
  needs the `agents` setting.
- `judge`: `question`, and `model` (else the subagents'), `max-daily-usd`.
  Outputs: `yes` (true or false) and `text`. It has no tools. An answer that is
  neither yes nor no fails the step.
- `code`: `code`, the body of an async function with `event`, `item`, `inputs`
  and `steps` as variables and `tools` as in Code. What it returns is
  `outputs.json`, what it printed `outputs.text`. The program is approved when
  the rule is made; each call it makes is judged when it makes it. It needs the
  `code` setting.

`prompt`, `question`, `permissions`, `isolation` and `code` are written out in the rule: no
`${{ }}`. What the rule read goes along as data.

### Ending a run early

A step's `if` skips that step. To stop because of what a step found out, use
`uses: exit`:

```yaml
name: ready
on: workflow_dispatch
steps:
  - id: pr
    run: gh pr view 412 --json state
  - if: steps.pr.outputs.json.state == 'MERGED'
    uses: exit
    with: { status: success, message: PR 412 is merged already }
  - uses: prompt
    with:
      prompt: Get PR 412 ready to merge.
```

| `status` | The run | You |
| --- | --- | --- |
| `success` (or none) | ended well | see it in the log |
| `warning` | ended well | are told, with the `message` |
| `failure` | failed, as when a step fails | are told after three failed runs in a row |

Steps running beside it are stopped. Steps after it with `if: always()` still
run.

### Side by side

`background: true` starts a step and goes on; a later `wait: <id>`, or
`wait-all:`, waits for it, and `cancel: <id>` stops it. `parallel:` takes a
list of steps that run at the same time. At most 10 run at once.

## When runs meet

One run of a rule goes at a time. While it goes, one event waits, and later
ones are added to it (`event.count`, `event.earlier`); with `each`, every item
waits its turn. `concurrency` changes that: a `group` shared by several rules,
`cancel-in-progress: true`, or `queue: max` to make none one.

A rule with a `prompt`, an `agent` or a `judge` runs 12 times an hour at most, any other 60 times;
`max-per-hour` changes it. A rule does not fire on what its own run caused,
unless `max-chain` lets it.

## Three to start from

A nightly run that needs no model unless it fails:

```yaml
name: nightly
on:
  schedule: { cron: '0 3 * * *' }
steps:
  - run: cargo test --workspace
    timeout-minutes: 30
  - if: failure()
    uses: prompt
    with:
      prompt: The nightly tests failed. Find the commit that broke them. Change nothing.
```

A deploy you start by hand (`/automations run deploy env=staging`), with two
checks side by side before it:

```yaml
name: deploy
on:
  workflow_dispatch:
    inputs:
      env: { type: choice, options: [staging, production], default: staging }
env:
  TARGET: ${{ inputs.env }}
steps:
  - parallel:
      - run: cargo test --workspace
      - run: cargo clippy --workspace -- -D warnings
  - run: ./deploy.sh "$TARGET"
    timeout-minutes: 20
  - uses: dispatch
    with:
      event-type: deployed
      client-payload: { env: "${{ inputs.env }}" }
```

And one that hears it, waits for the new version to answer, and tells you
if it does not:

```yaml
name: smoke
on:
  repository_dispatch: { types: [deployed] }
env:
  TARGET: ${{ event.client_payload.env }}
steps:
  - id: health
    run: curl -fsS --retry 10 --retry-all-errors "https://$TARGET.example.com/health"
    continue-on-error: true
  - if: steps.health.outcome == 'success'
    uses: exit
  - uses: notify
    with: { text: The new version does not answer }
```

## Rules and limits

- **Approved once.** Every command a rule names is approved when the rule is
  made, as a Bash command is: by the approvals, auto mode and your hooks. They
  see it with its directory, its `env` and its shell, since those decide what
  it does. It runs later without asking. Changing any of them asks again.
- **No Bash, no commands.** With Bash switched off (`/disable-tool Bash`), a
  rule starts no command until it is on again. One that runs already goes on.
- **The model's turns.** A `prompt` wakes the model between turns, never in
  the middle of one. Its turn counts against
  [`max_agent_turns`](settings.md#max_agent_turns) and the conversation's
  budget as any turn you did not type. `max-daily-usd` under a step's `with`
  is a cap on what that rule's steps cost in a day of this machine's clock; the
  step that goes over it is the last.
- **What it read is data.** The event and the steps' outputs reach the model
  in a block marked as data from outside.
- **Plan mode.** Steps that may change something (`run`, `code`, an `agent`
  with `permissions: write`) wait until it is off. Polls go on.
- **`-p`** ends when its turn does, and the rules with it. A rule with
  `hold: true` keeps it open for as long as the rule is armed.
- **Stopping** a rule, or `/clear`, which ends them all, takes back a prompt
  the model has not read yet.
- **Resume.** With `durable` on, each rule is in the session file. A resume
  goes on with it where it stood, and a command that may have run already is
  not run twice (a `prompt` or a `notify` is sent again). `-p --resume` runs
  none of them and keeps them for the next resume. With `durable` off they end
  with haest.
- A conversation holds 50. Subagents make none.
- They fire only while a haest runs their conversation. The
  [permanent ones](permanent-automations.md) do not need one.
- `secrets` are for permanent rules: a conversation's shell shows a command's
  environment to `ps`.

## In a program of yours

| You want | You take |
| --- | --- |
| the rules without haest, with steps of your own | the crate `haest-automations`, feature `runner` (and `watch`, to hear of files at once) |
| the rules beside your own agent on haest's parts | `haest`, feature `automations`: the same crate as `haest::automations` |
| a haest conversation that has them | `haest`, features `runtime` and `automations`, and the setting |

`haest-automations` has no other haest crate under it. Its
[README](../crates/haest-automations/README.md) starts there, and
[run_file.rs](../crates/haest-automations/examples/run_file.rs) is a whole
program that runs a rule file.

For a conversation, the feature builds them in and the setting turns them on.
Without the feature the setting is said and ignored:

```toml
[dependencies]
haest = { git = "https://github.com/haest-werk/haest", features = ["runtime", "automations"] }
```

```rust
let settings = Settings {
    automations: true,
    tools: BuiltinTools { bash: true, ..BuiltinTools::NONE },
    workspace: WorkspaceMode::Real,
    ..Settings::bare("/work", "/home/me")
};
```

A rule's prompt arrives as a job's end does: `Runtime::inbox_mut().wait()`, then
`next_agent_turn()`. `Ui::automations` hears of every change.
[automations.rs](../crates/haest/examples/automations.rs) is all of it:

```sh
cargo run -p haest --example automations --features runtime,automations
```

The crates on crates.io are 0.11 and have none of this yet, which is why both
name the repository.
