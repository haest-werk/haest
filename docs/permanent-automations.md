# Permanent automations

EXPERIMENTAL. An [automation](automations.md) made in a conversation ends with
it. A permanent one is a file of yours. One small process, the supervisor, runs
them all, whether a haest is open or not. It has no model and no key, and it
costs nothing until a rule starts a session.

```yaml
name: triage
description: New bugs get a first look within ten minutes.
on:
  poll:
    run: gh issue list -R me/app --label bug --json number,title,body
    every: 10m
    each: event.json
    key: item.number
steps:
  - id: look
    uses: session
    with:
      prompt: A new bug came in. Find the likely cause in this repository. Change nothing.
      working-directory: ~/projects/app
      profile: claude
      max-daily-usd: 3
  - uses: notify
    with: { text: "${{ steps.look.outputs.text }}" }
```

## From a file to a running rule

1. Write `~/.config/haest/automations/triage.yml`. The file is called as its
   rule is. (With `config_dir` set, it is `automations` in there.)
2. `haest automations test triage` runs its poll once and says whether it would
   fire. No step runs.
3. `haest automations approve triage` shows the rule and asks. A person at a
   terminal answers; no flag does.
4. `haest automations install`, once, has the system run the approved rules: at
   every login, and again after a crash (launchd on macOS, a systemd user unit
   on Linux). Without it, `haest automations serve` runs them in a terminal,
   until that is closed.

**What runs is what you approved.** haest keeps a copy, and only that copy runs.
When the file changes, by your hand or a model's, you are told, and the
approved version goes on until you approve the new one. `approve` then shows
what changed. When the file goes away, the rule stops.

Ask a haest to write one for you: it writes the file and tells you what to
approve. It cannot approve it. (A program that runs as you, unsandboxed, can
change any file of yours, these included.)

A repository may bring rules along in `.haest/automations/`. They never run by
themselves: `haest automations list` names them, and `haest automations approve
.haest/automations/x.yml` copies one into yours. `haest automations test` on
such a file shows it and asks first: its poll is a command, and runs as you.

## Looking after them

| You type (`haest automations ...`) | What happens |
| --- | --- |
| `list` | every rule and where it stands |
| `show triage` | the rule that runs, and the last of its log |
| `log triage` | every event it heard, and why it did or did not fire |
| `run triage env=staging` | runs it now (`on: workflow_dispatch`) |
| `rerun triage` | does its last run again from the step that failed; `--all` from the start |
| `cancel triage` | stops its runs, not the rule |
| `pause triage`, `resume triage` | it hears nothing in between |
| `dispatch deployed '{"to":"prod"}'` | sends every rule an event (`on: repository_dispatch`) |
| `revoke triage` | takes the approval back: it stops, and what it still had to do is dropped. The file stays |
| `uninstall` | undoes `install` |

`list`, `show` and `log` take `--json`.

You are told on the desktop when a rule failed three times in a row, when its
trigger cannot be read, when a session waits for your answer and when a rule
waits for your approval. The same lines are in the supervisor's log
(`~/.local/share/haest/automations/serve.log` on macOS, `journalctl --user -u
haest-automations` on Linux).

## What is different here

| In a conversation | Permanent |
| --- | --- |
| `prompt`, `agent`, `judge`, `code` | `session` |
| `on: session`, `on: job` | not there |
| ends after 30 days | goes on until its `stop-after`, if it names one |
| commands start in the conversation's directory | commands and relative paths start in your home |
| no `secrets` | `secrets` |
| `run` waits in plan mode | nothing waits |

Everything else in [automations](automations.md) is the same: the triggers, the
conditions, `run`, `notify`, `dispatch`, `exit`, steps side by side, and how
runs meet.

### `uses: session`

Starts a haest in the background, gives it the prompt and what the rule read
(as data), waits for its answer and ends it. The next step reads
`outputs.text`, `outputs.json` when the answer is JSON, `outputs.cost_usd` and
`outputs.session`.

| Under `with` | |
| --- | --- |
| `prompt` | what to do. Written out in the rule: no `${{ }}` |
| `name` | keeps one conversation over many runs of this rule. `${{ }}` may give it |
| `working-directory` | where it works; your home without it |
| `profile`, `model` | as `--profile` and `--model`; else your settings |
| `max-daily-usd` | no more starts this day once the rule has cost that much |

With a `name` the same conversation is resumed each time, and joined where it
runs already. One for each pull request:

```yaml
name: reviews
on:
  poll:
    run: gh pr list -R me/app --json number,headRefOid,title
    every: 5m
    each: event.json
    key: item.headRefOid
steps:
  - id: which
    run: jq '"review-\(.item.number)"'
  - uses: session
    with:
      name: ${{ steps.which.outputs.json }}
      prompt: This pull request has a new commit. Review what is new since your last look.
      working-directory: ~/projects/app
      profile: claude
  - if: failure()
    uses: notify
    with: { text: A review failed }
```

- It works on the real disk, or not at all. haest's own default is a sandbox,
  so name `profile: claude`, or have `workspace = "real"` in your settings.
- It is a session like any: `haest ctl list` shows it, `haest attach` opens it,
  `haest sessions` keeps it.
- **Its approvals wait for you.** When it asks to do something your settings
  do not allow by themselves, you are told, and answer in `haest attach`. The
  rule waits as long, up to the step's `timeout-minutes`. Such a session is
  left open; `haest ctl stop` ends it.
- It runs with the `haest` on your `PATH`, so a wrapper there may hand it its
  keys. The supervisor's own environment, which `install` writes to a file any
  program of yours can read, has no key in it, only a `..._API_KEY_COMMAND`
  that prints one.

### `secrets`

A command prints each secret when a step needs it. It is never in the rule or
in what haest keeps, and `***` stands for it in what the step prints, as it is
or as JSON writes it. A step that encodes it (base64, say) prints it:

```yaml
name: ship
on:
  repository_dispatch: { types: [released] }
secrets:
  TOKEN: op read op://work/deploy/token
steps:
  - run: ./deploy.sh
    working-directory: projects/app
    env:
      TOKEN: ${{ secrets.TOKEN }}
      VERSION: ${{ event.client_payload.version }}
```

`${{ secrets.NAME }}` stands only for a whole value of an `env`.

## After a crash, a restart, an update

Every rule goes on where it stood: what a poll has seen, what waits, how often
it ran, what it cost today. A time it slept through is made up once. A command
that was cut off may have run already, so it is not run again: you are told,
and `rerun` does it when you say so. When a new version of haest is put in
place, the supervisor takes it up by itself between two runs.

There is one supervisor for each data directory. A second `serve` says so and
ends.
