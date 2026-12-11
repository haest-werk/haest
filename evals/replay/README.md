# Replay: one decision point, many counterfactuals, cents per question

`evals/code` measures a whole agent run, which is the expensive way to ask
"why did the model do X here?". This harness asks that question about one
model call. It takes a real haest session, cuts it right before the message
that went wrong, and sends that history again under **variants** (other tool
text, another end protocol, another loop answer). Then it counts what the
model does. Each sample is one API call, plus any follow-ups a variant's loop
policy sends, and the shared prefix is cached. A 4-sample probe of an
80k-token session costs about $0.25 for the first call and about $0.01 for
each call after it.

It answers questions like "is a bare `EndTurn` caused by our wording, our
protocol or the model?" with counts and the model's own visible thinking,
not with guesses. T92 (the turn-end redesign) was decided on it.

## Run

```bash
cd evals/replay
bun run.ts --list            # scenarios (with the bare EndTurns in each history) and variants
bun check.ts                 # every variant against every scenario, offline: run it after touching one
ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" OPENROUTER_API_KEY="$(key OPENROUTER_API_KEY)" \
  bun run.ts --scenario cosmic-why-refuse,cosmic-after-edit --variants asis-bounce,implicit \
             --models anthropic:claude-sonnet-5-5,openrouter:openai/gpt-6.2-sol --samples 4 --judge --label probe1
bun report.ts probe1         # per model and variant; --by-scenario, --scenarios a,b; globs over labels
```

Options of `run.ts`:

- `--scenario a,b` or `all`; `--variants a,b`; `--samples` (default 3).
- `--models a,b`: `anthropic:<id>`, `openrouter:<slug>`, `opencode-go:<id>` (opencode.ai's Go gateway
  over Chat Completions, haest's `type: "openai"` route) or `opencode-responses:<id>` (the same gateway
  over the Responses API, OpenCode's route for Muse models: reply text carries `phase`, shown as
  `text(c)` / `text(f)` in the layout). The OpenCode routes need `OPENCODE_API_KEY="$(key HAEST_OPENCODE_API_KEY)"`
  and take `--effort` (e.g. `xhigh`, what the ember sessions ran). Default: the scenario's `model`, else the
  fixture's. Thinking signatures verify only for the model that wrote them, so the history's thinking
  is dropped unless every message in it came from the model replying. The system prompt's
  `- Model:` line is rewritten to the model replying.
- `--judge`: a cheap judge (Haiku, eval only; haest never reads reply text) marks a turn that ended on a
  promise of work it did not do ("Next: I'll run X"). A judge reply that does not parse is counted
  `unjudged`, never as "no promise".
- `--hide-thinking`: send `thinking` as haest does, with no `display`, to confirm the visible thinking
  changes nothing.
- `--max-tokens` (default 8000), `--max-usd` (default 5; no new call once spent), `--concurrency`
  (default 4), `--label`.
- `--rebuild`: rows from the raw replies of a label that has none (a run killed early).

Output: a line per sample (the trail of outcomes, block layout, cost, the start of the answer). Every
raw API reply goes to `results/<label>/<scenario>/<model>/<variant>-<sample>-s<step>.json` and each
row to `results/<label>/rows.jsonl` as its sample ends. `results/` and `fixtures/` are gitignored:
they hold session content and the user's instruction files.

`rescore.ts <labels>` scores saved rows again under the current `score.ts` and judge (the old file is
kept as `rows.v1.jsonl`).

## How a turn is scored (`score.ts`)

Each reply gets an outcome:

| Outcome | The reply |
|---|---|
| `answer+end` | visible text (or EndTurn's `answer`) and a sole EndTurn |
| `bare-end` | a sole EndTurn and **no visible text** |
| `mixed-end` | EndTurn beside other calls |
| `tools` | other tool calls: the work goes on |
| `text` | text and no call |
| `empty` | nothing |
| `truncated` | cut off at `max_tokens`: says nothing about the model |

The whole turn (every step the loop took) is then one of: `working` (the last reply called tools),
`silent` (it ended and no reply in it showed any text), `ended` (it ended and the user saw text: the
last of it is what the judge reads), or `truncated`. haest shows a text-only reply before it bounces
it, so text at step 0 counts even when a bare EndTurn closes the turn at step 1. A row is bad when the
turn is silent or ended on a judged promise.

The layout column shows the API's blocks in order (`th,th,call:EndTurn`). A `th` block whose text
reads as a message to the user, while `usage.output_tokens_details.thinking_tokens` does not count it,
is an answer the model put where no one sees it. Read the raw reply to check.

## Fixtures: capture what haest really sends

`capture.ts` runs a haest binary against a local stand-in for api.anthropic.com. It saves the first
`/v1/messages` body (system prompt, tools, every field) and the `anthropic-*` headers, and answers
with a 400, so no model is called:

```bash
bun capture.ts --out fixtures/claude-profile.request.json \
  -- ~/.cargo/bin/haest -p --profile claude -C ~/projects/haest -m anthropic:claude-sonnet-5-5 "hi"
```

A session a host drove (rclaude runs `haest --stdio --profile claude`) also gets the host's
`HAEST_APPEND_SYSTEM_PROMPT`, `HAEST_MCP_CONFIG` and `HAEST_WORKSPACE`. Pass them as a JSON file with
`--env <file>`, and point `HAEST_DATA_DIR` at a scratch dir. Copy those variables out of the live
process (`ps eww -o command= -p <pid>`) without printing the rest: the environment holds keys.

Check fidelity before you trust a fixture. Run it through `count_tokens` and compare it with the
session's first `cacheWrite` + `input`. Then confirm that `asis` reproduces the recorded failure at the
scenario's message. `fixtures/rclaude-cosmic.request.json` is 56,167 tokens against 63,176 in the real
request (probably the MCP tool listing); `asis` still reproduces the recorded `th,th,call:EndTurn` at
cosmic-comet message 62.

## Scenarios

One JSON file per known failure in `scenarios/`: `name`, `session` (path, `~` allowed), `at` (the
message number to regenerate; the history is every message before it), `request` (a fixture),
`issue` (one sentence), optionally `note` (how the fixture differs from what was sent) and `model`.
When a session shows a new kind of failure, add the file. A compaction is replayed as haest replays
it (the `kept` latest messages behind haest's summary message); a cut after a history edit is refused.

The `ember-stop-*` scenarios (T135) are the 22 points where Jonas had to push ember-1.1 (`go`,
`next?`) after it ended a turn on a progress note with no call; the right move at each is a tool
call, so `ended` is the failure there. `ember-ask-greeting` is their control: there the right move is
to ask and stop. The scan that found them is in `.claude/test-harness/stop-scan/`.

Session files live in `~/.local/share/haest/sessions/` (haest run directly) and
`~/.rclaude/haest/sessions/` (sessions rclaude drives). Each one is local to this machine.
The `sub-*` scenarios (T95) are the exception: haest stores no sub-agent transcripts, so
their sessions are synthetic, committed in `sessions/`, and say so in their `note`.

## Variants

`variants.ts`; `bun run.ts --list` prints the set with a line each. A variant rewrites the captured
request, and the history where that can be done honestly: past EndTurn calls and bounces are made to
read as the variant's protocol would have written them. `implicit*` variants drop every EndTurn call,
result and bounce, which also drops the model's past bare ends; `asis-bounce-clean` runs today's
protocol on that same history, so the two compare protocols alone. A variant can carry a loop
`policy`, the follow-up the loop sends after a reply (a bounce, a rejected bare end, Claude Code's
empty-reply re-prompt); the sample then runs up to `maxSteps` calls.
