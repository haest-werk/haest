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
not with guesses.

## Run

```bash
cd evals/replay
bun run.ts --list                                     # scenarios and variants
ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" \
  bun run.ts --scenario cosmic-why-refuse,cosmic-after-edit \
             --variants asis,wording,answer-param,implicit --samples 4 --label probe1
```

Options: `--samples` (default 3), `--model` (override the scenario's; thinking
signatures belong to the model that wrote them, so another model gets a
history whose old thinking it cannot verify, and the API drops old-turn
thinking anyway), `--hide-thinking` (send `thinking` as haest does, with no
`display`, to confirm the visible thinking changes nothing), `--max-tokens`
(default 8000), `--max-usd` (default 5; the run stops once it has spent this),
`--concurrency` (default 4), `--label`.

Output: a line per sample (outcome, block layout, cost, the first 90
characters of the answer), then a table per scenario and variant. Every raw API
reply goes to `results/<label>/<scenario>/<variant>-<sample>-s<step>.json`
and the rows to `results/<label>/rows.jsonl`. `results/` and `fixtures/` are
gitignored: they hold session content and the user's instruction files.

## Outcomes

| Outcome | The reply |
|---|---|
| `answer+end` | visible text (or EndTurn's `answer`) and a sole EndTurn |
| `bare-end` | a sole EndTurn and **no visible text**: the user sees nothing |
| `mixed-end` | EndTurn beside other calls |
| `tools` | other tool calls: the work goes on |
| `text` | text and no call: the answer under an implicit end; under haest's explicit end, a reply that gets bounced |
| `empty` | nothing |

A scenario's `bad` list names the outcomes that count as failures there.
The layout column shows the API's blocks in order (`th,th,call:EndTurn`). A
`th` block whose text reads as a message to the user, while
`usage.output_tokens_details.thinking_tokens` does not count it, is an answer
the model put where no one sees it. Read the raw reply to check.

## Fixtures: capture what haest really sends

`capture.ts` runs a haest binary against a local stand-in for
api.anthropic.com. It saves the first `/v1/messages` body (system prompt,
tools, every field) and the `anthropic-*` headers, and answers with a 400, so
no model is called:

```bash
bun capture.ts --out fixtures/claude-profile.request.json \
  -- ~/.cargo/bin/haest -p --profile claude -C ~/projects/haest -m anthropic:claude-sonnet-5-5 "hi"
```

A session a host drove (rclaude runs `haest --stdio --profile claude`) also
gets the host's `HAEST_APPEND_SYSTEM_PROMPT`, `HAEST_MCP_CONFIG` and
`HAEST_WORKSPACE`. Pass them as a JSON file with `--env <file>`, and point
`HAEST_DATA_DIR` at a scratch dir. Copy those variables out of the live
process (`ps eww -o command= -p <pid>`) without printing the rest: the
environment holds keys.

Check fidelity before you trust a fixture. Run the fixture through `count_tokens`
and compare it with the session's first `cacheWrite` + `input`. Then confirm
that `asis` reproduces the recorded failure at the scenario's message.
`fixtures/rclaude-cosmic.request.json` is 56,167 tokens against 63,176 in the
real request (probably the MCP tool listing). `asis` still reproduces the
recorded `th,th,call:EndTurn` at cosmic-comet message 62.

## Scenarios

One JSON file per known failure in `scenarios/`: `name`, `session` (path, `~`
allowed), `at` (the message number to regenerate; the history is every message
before it), `request` (a fixture), `issue` (one sentence), `bad`, and
optionally `model`. When a session shows a new kind of failure, add the file.
The scenario then reproduces that failure for any later change.

Session files live in `~/.local/share/haest/sessions/` (haest run directly)
and `~/.rclaude/haest/sessions/` (sessions rclaude drives). Each one is local
to this machine.

## Variants

`variants.ts`. A variant rewrites the captured request, and the history where
that can be done honestly: past EndTurn calls and bounces are made to read as
the variant's protocol would have written them, and a bare EndTurn the model
really sent stays bare. A variant can also carry a loop `policy`, the
follow-up haest would send after the reply (the bounce, a rejected bare end).
The sample then runs up to `maxSteps` calls.

`bun run.ts --list` prints the set: `asis`, `asis-bounce` (haest's real
text-only bounce), `wording`, `reject-bare`, `answer-param` (Cline-style
answer inside the end call), `implicit` (no end tool, the way Claude Code,
Codex, OpenCode and pi end a turn).
