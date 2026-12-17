# How a turn ends

A reply with text and no tool call ends the turn. That reply is the answer
you read. Claude Code, Codex, OpenCode and pi all end a turn this way.

haest adds four things around that rule. Two of them are always on, and two
are opt-in.

| What | When | On by default |
| --- | --- | --- |
| Empty-reply re-prompt | a reply would end the turn with no visible text | yes, every model (Claude Code does the same) |
| Repeat guard | the same tool call with the same result, again and again | yes, every model ([`max_repeats`](settings.md#max_repeats)) |
| Quiet nudge | a text reply would end the turn, on a model that needs it | **no**: opt-in, per model |
| Loop check | a turn of a self-paced loop ends with nothing scheduling its next run | only with [`loops`](settings.md#loops) on |

## The empty-reply re-prompt

When a reply ends the turn with nothing you can see (no text, or only
thinking), haest sends it back once:

```text
[Your previous response had no visible output. Please continue and produce a user-visible response.]
```

This is Claude Code's message, word for word. It is sent once a turn.

## The repeat guard

When the model calls a tool with the same input and gets the same result
again and again in one turn, haest tells it once at half the cap that it looks
stuck, and stops the turn at the cap
([`max_repeats`](settings.md#max_repeats), default 6, `HAEST_MAX_REPEATS`).

## The quiet nudge

Some models end a turn on a progress note ("Running the gates.") and never
take the step they described. For such a model, haest sends one message when
a text reply would end the turn:

```text
Your last message made no tool call, so the turn ends here unless you act. If you described a step you have not taken, take it now with a tool call. If you asked the user something, are waiting on them, or are finished, reply with an empty message: they already have your last message.
```

- If the reply to it calls a tool, the work goes on. You see a notice that
  says why work started again, then the reply.
- If the reply calls no tool, you never see it. It stays in the history,
  marked hidden. You already have the answer it followed.
- It costs one more model call at the end of such a turn.
- It is sent at most once a turn.
- It is not sent while something the agent started can still wake the
  conversation (a subagent, a Monitor, a background job this turn started),
  while the turn winds down, or right after a tool that asked you something
  (an MCP server's `interactiveTools`).
- Subagents are nudged too, on the same models.

### Who gets it: opt-in at every level

A model is nudged only when something opts it in and nothing opts it out:

```text
nudged = not exclude(model) and (include(model) or the model opts in)
```

| Level | Opt in | Opt out | Default |
| --- | --- | --- | --- |
| Built-in catalog (`crates/haest-providers/catalog/models.json`) | `"nudgeTextEnd": true` on the row | leave it out | Meta's Muse rows opt in. No other row does. |
| Your providers.json entry | `"nudgeTextEnd": {"<model id>": true}` | `"nudgeTextEnd": {"<model id>": false}` withdraws the row's opt-in (your `include` still wins over it) | the catalog row's say, else off |
| The [`quiet_nudge`](settings.md#quiet_nudge) setting | `include = ["<spec or prefix*>"]` | `exclude = [...]` (wins over everything) | nothing included, nothing excluded |
| Profiles (`claude`, `full`, `freehand`) | none of them opts a model in | | |

Examples:

```toml
# ~/.config/haest/config.toml
[quiet_nudge]
include = ["openrouter:z-ai/*"]               # nudge these as well
exclude = ["opencode-go:muse-ember-1.1"]      # never nudge this one
```

```bash
HAEST_QUIET_NUDGE='{ exclude = ["openrouter:meta/*"] }' haest
haest --quiet-nudge '{ include = ["openrouter:z-ai/glm-5.4"] }'
```

A pattern is an exact model spec or a prefix ending in `*`. A regular
expression, or a `*` anywhere else, is refused.

### Why it is opt-in

The nudge was built for Meta's Muse models (T135, PLAN D101). Measured on
Muse Ember with `evals/replay`, it took the stops on a progress note from 3%
to 0, held a question for the user 6 of 6 times, and finished answers still
ended. Muse never marks an answer as final, so nothing else tells its
"done" from its "about to".

On 2026-12-12 it was turned on for every model (PLAN D102) without being
measured on any other model. That did harm (T171, PLAN D103):

- Across the `evals/code` runs, 39 replies to the nudge called a tool. 36 of
  them came right after a finished answer. Sonnet, Opus and Haiku re-ran the
  tests, re-counted, or ran no-ops (`true`, `echo done`). Their meta text
  then became the turn's answer in place of the real one ("the answer is in
  my last message", T167).
- The other 3 came after a real stop. In all 3 the model went back to waiting.
  The nudge rescued none of them.
- `amazon/ergo-1.0` answered it with `Bash true`, again and again, until the
  repeat guard stopped the turn.

No other harness sends anything after a finished text answer. Claude Code
re-prompts only a reply with no visible text. Codex sends nothing: OpenAI's
models mark their final answer themselves. OpenCode and pi send nothing. A
model nothing opts in ends its turn the way Claude Code's does.

Before you opt a model in, measure it: `evals/replay` replays real stop
points with and without the nudge (see `evals/replay/README.md`).

## Loops

With [`loops`](settings.md#loops) on, a [loop](loop.md) changes two things at
the end of a turn:

- A loop with a run scheduled can still wake the conversation. So a text
  reply then is not a real end, and the quiet nudge is not sent, as it is not
  while a subagent or a Monitor is still out.
- When a turn of a self-paced loop ends with neither `ScheduleWakeup` nor
  `ScheduleWakeup` with `stop: true`, haest reminds the model once, in the
  same turn, before any mod's `turn.end`. If the turn still ends without
  either, the loop ends and you are told. A turn that winds down is not
  reminded.
