An automation is a rule: `on` something, `if` it matters, do `steps`. The keys are GitHub Actions' wherever the thing is the same. What differs: a rule is one job on this machine, so `steps` sit at the top and there is no `jobs` or `runs-on`; conditions are CEL; schedules are in local time.

Make one with AutomationCreate, whose fields are these keys as JSON. The examples here are the same rules as files. Try it first with `dry_run: true`: the poll runs once and you see whether it would fire. A rule with a mistake in it is refused with every mistake named, and nothing is armed.

## Wake only when there is something to do

A `prompt` step costs a whole turn. Put every check a command can make into the poll, the `if` or a `run` step, and wake the conversation for what is left.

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

## `on`: what wakes it, one or more

- `poll`: `run` (a command), `every` (`30s`, `5m`, `1h`). With an `if` it fires when the conditions START to hold (`fire: rise`), and again only after they were false in between; without one, when the output changes (`fire: change`). `fire: every` fires each time. `for: 2m`: only once they have held that long. Event: `exit_code`, `text`, `json` (null when it is no JSON), `changed`.
- `poll` with `each` and `key`: one event for each NEW item of a list. What is there at the first poll is only learned, unless `initial: fire`.
- `command`: `run`, a command that keeps running; each line it prints is an event: `line`, `json`. `types: [line, end]` for its end too (`type`, `exit_code`). It is started again when it fails.
- `file`: `paths` (`src/**/*.rs`, from this conversation's directory), `paths-ignore`, `types: [created, modified, deleted]`. A burst of changes is one event: `path` and `type` of the first, `paths` (20 at most), `files` (how many). `.git`, `target` and `node_modules` count only when named. What changed while a step of the rule was at work does not fire it, so a formatter does not loop. A rule whose steps change none of the files it watches (tests on save) sets `self-events: true`, or saves made meanwhile are missed. `every: 10s` for a network drive, which tells of no changes.
- `process`: `pid`; fires once, when that process ends (its exit code is not known). A process gone already fires at once.
- `socket`: `path`; makes a Unix socket only this user can write to, and each line written to it is an event (`line`, `json`): `echo '{"go":true}' | nc -U <path>`.
- `job`: `id`, a background job of this conversation; events as for `command`.
- `schedule`: a list, each with `cron` (and `timezone`), `every` or `at` (`2026-12-24T09:00`).
- `repository_dispatch`: `types`, what another rule sent with `uses: dispatch`: `type`, `client_payload`.
- `workflow_dispatch`: `inputs`; the user runs it with `/automations run <name> key=value`.
- `workflow_run`: `workflows` (rule names), `types: [requested, completed]`; another rule's run: `workflow`, `conclusion`.

- `session`: this conversation. `types`: `turn.end` (`ok`, `error`, `seconds`, `usd`, `total_usd`, `tokens`, `window`), `tool.after` (`tool`, `input`, `ok`, `text`), `subagent.end` (`agent`, `ok`), `compacted`. A rule does not hear the turn its own prompt started.
- `quiet: 10m`, beside another trigger: nothing came from that one for so long. Fires once per silence; `event.trigger == 'quiet'` tells it from the others.

Beside them: `cooldown: 15m` (not again so soon), `settle: 5s` (wait until events stop coming, then fire once), `stop-after: +7d` (30 days when not given).

```yaml
name: new-issues
on:
  poll:
    run: gh issue list --json number,title,labels
    every: 10m
    each: event.json
    key: item.number
if: item.labels.exists(l, l.name == 'bug')
steps:
  - uses: prompt
    with:
      prompt: A new bug came in. Say in two lines what it is and whether it looks urgent.
```

```yaml
name: test-on-save
on:
  file:
    paths: ['crates/**/*.rs']
    self-events: true
concurrency: { group: tests, cancel-in-progress: true }
steps:
  - run: cargo test -p haest-core --lib
  - if: failure()
    uses: prompt
    with:
      prompt: The tests fail since the last save. Say which and why. Change nothing.
```

## `if`: CEL

One expression or a list that must all hold. It reads `event`, `prev` (the event before), `item` (with `each`), `inputs`, `rule` (`runs`, `failures`), `now`. A name that does not exist is a mistake, never false: write `has(event.json.x)` where a field may be missing. Functions are methods: `event.line.contains('ERROR')`, `.startsWith()`, `.matches('regex')`, `.size()`, `.exists(x, ...)`, `.all(x, ...)`, `.filter(x, ...)`. Put quotes around one that starts with `!`.

## `steps`: in order, the first failure ends the run

- `run`: a command, through this conversation's shell. It gets `{event, item, inputs, steps}` as one line of JSON on its standard input. A step with an `id` gives later ones `steps.<id>.outputs.stdout`, `.stderr`, `.exit_code` and `.json`, and `steps.<id>.outcome`.
- `uses: prompt`, `with: { prompt }`: wakes this conversation between turns, with what the rule read as data below the prompt. Always the last step. `max-daily-usd: 2` stops it for the day once its turns cost that.
- `uses: agent`, `with: { prompt }`: a subagent does it without this conversation's context, and its answer is `steps.<id>.outputs.text` (`.json` with a `schema`). Prefer it to `prompt` for work this conversation need not know of. It can only read, unless `permissions: write`; add `isolation: worktree` and it changes a git worktree of its own instead of the user's files, and `.worktree` is where it left changes. Also `description`, `model`, `max-daily-usd`.
- `uses: judge`, `with: { question }`: one cheap yes or no about what the rule read, for what no CEL condition can say: `steps.<id>.outputs.yes`. An unclear answer fails the step.
- `uses: code`, `with: { code }`: a Code program with `event`, `item`, `inputs`, `steps` as variables. What it returns is `outputs.json`.
- `uses: notify`, `with: { text }`: a line to the user, no turn.
- `uses: dispatch`, `with: { event-type, client-payload }`: an event for other rules.
- `uses: exit`, `with: { status, message }`: ends the run here, because of what a step found out. `success` (the default): there is nothing more to do. `warning`: the same, and the user is told. `failure`: the run failed. Give it an `if`; steps after it with `if: always()` still run.

Any `run` or `uses` step may have `if`, `continue-on-error: true`, `timeout-minutes`, `name`, `id`. In a step's `if`, `failure()`, `always()` and `cancelled()` work as on GitHub. Steps side by side: `background: true` with a later `wait: <id>` or `wait-all:`, or `parallel:` with a list of steps.

`${{ }}` stands only for a WHOLE value of `env` or `with`, never inside a command or a longer text: name the value under `env` and use `"$NAME"`. A `prompt`, a `question` and a `code` take none either (what the rule read goes along as data by itself), nor do `PATH` and the like. `shell` is one program (`bash`), without arguments.

```yaml
name: fix-on-save
on:
  file:
    paths: ['src/**/*.rs']
concurrency: { group: tests, cancel-in-progress: true }
steps:
  - id: test
    run: cargo test 2>&1 | tail -60
    continue-on-error: true
  - if: steps.test.outcome == 'failure'
    id: fix
    uses: agent
    with:
      prompt: The tests fail since the last save. Fix the cause, run them again, and say in two lines what it was.
      permissions: write
  - if: steps.fix.outcome == 'success'
    uses: notify
    with: { text: "${{ steps.fix.outputs.text }}" }
```

```yaml
name: nightly-tests
on:
  schedule:
    - cron: '30 3 * * *'
steps:
  - id: test
    run: cargo test --workspace 2>&1 | tail -40
    timeout-minutes: 30
    continue-on-error: true
  - if: steps.test.outcome == 'success'
    uses: notify
    with: { text: The nightly tests passed }
  - if: steps.test.outcome == 'failure'
    uses: prompt
    with:
      prompt: The nightly tests failed. Find out why and fix it.
```

```yaml
name: merge-ready
on:
  schedule:
    - every: 30m
steps:
  - id: pr
    run: gh pr view 412 --json state,reviewDecision
  - if: steps.pr.outputs.json.state == 'MERGED'
    uses: exit
    with: { message: PR 412 is merged already }
  - if: steps.pr.outputs.json.reviewDecision == 'APPROVED'
    uses: prompt
    with:
      prompt: PR 412 is approved. Bring it up to date with main and merge it.
```

```yaml
name: disk
on:
  poll:
    run: df -P / | awk 'NR==2 { print $5+0 }'
    every: 5m
  cooldown: 6h
if: event.json > 90
env:
  USED: ${{ event.text }}
steps:
  - run: osascript -e "display notification \"The disk is $USED% full\""
```

## Runs that meet

While a run goes on, one event waits and later ones are added to it (`event.count`, `event.earlier`); with `each`, every item waits its turn. `concurrency: { group: cargo }` shares that line between rules; `cancel-in-progress: true` stops the run going instead; `queue: max` makes none one. A rule with a `prompt`, `agent` or `judge` runs 12 times an hour at most, unless `max-per-hour` says otherwise. A rule whose own run causes its event does not fire again; `max-chain: 5` lets it, five times.

## One that outlives this conversation

A rule made with AutomationCreate ends with the conversation. When the user wants one that runs whether haest is open or not ("every night", "always when a PR comes in"), write it to `~/.config/haest/automations/<name>.yml` (the file called as the rule), run `haest automations check <file>`, and tell the user to run `haest automations approve <name>`. Only they can: it asks at a terminal. `haest automations list` says whether something runs the rules; if not, `haest automations install` does, once. There the steps are `run`, `notify`, `dispatch`, `exit` and `uses: session` (`with: { prompt, name, working-directory, profile, model, max-daily-usd }`), a haest session of its own; no `prompt`, `agent`, `judge` or `code`, and no `on: session` or `job`. Commands start in the home directory. An edit of the file runs only once the user has approved it again.

## After it is made

Tell the user its name, what it waits for, when it ends, and that `/automations` shows it. When it wakes you, do what it is for; once that is done for good, end it with AutomationUpdate, `status: deleted`. To change one, call AutomationCreate with the same name: the new one takes its place. "Why did it not fire?" is answered by AutomationGet, which has a line for every event it heard.
