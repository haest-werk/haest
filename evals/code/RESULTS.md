# Code tool eval: results

2026-11-30. Five models over OpenRouter: Claude Haiku 5.5, GPT-6.1 Terra,
Gemini 3.8 Flash, DeepSeek V4.1 Flash, Muse Spark Open. Seven tasks (see
README), three runs each per variant (two for `final`). The prompt asks every
run to use Code, but the file tools and Bash were callable directly as well as
from Code, and the pass counts below include passes that came from direct
calls (the harness had no `pass via Code` yet).

## The variants

| Label | Binary | What it is |
|---|---|---|
| baseline | a1834f11 | Code before this work: text results, a list of names, 100 calls |
| v2 | e12bff9f | data results (L1), TypeScript signatures (L2), errors with the fix (L3), spilled printouts (L4), batch/chain/filter lines |
| v2cap | e12bff9f | v2 with `code_calls = 300` |
| v3 | f8768760 | v2 plus the fixes below: program-scale file calls, loud partial results, one path form |
| v3cap | f8768760 | v3 with `code_calls = 300` |
| final | 808991d9 | main with its defaults (300 calls is now the default), except that the `mcp` task ran with `--deferred-tools off`, as it did for every label in this table |

The v2 and v3 binaries were built from commits that differ from e12bff9f and
f8768760 only in `evals/`.

## Totals

| Label | Pass | Code errors / run | Steps / run | Cost / run |
|---|---|---|---|---|
| baseline | 102/105 (97%) | 0.44 | 4.8 | $0.0132 |
| v2 | 102/105 (97%) | 0.26 | 4.2 | $0.0117 |
| v2cap | 98/105 (93%) | 0.06 | 4.3 | $0.0113 |
| v3 | 104/105 (99%) | 0.26 | 4.1 | $0.0111 |
| v3cap | 105/105 (100%) | 0.10 | 4.0 | $0.0112 |
| final | 69/70 (99%) | 0.07 | 4.1 | $0.0121 |

The one `final` failure is a model that ended its turn with no answer and no
tool call (it did the same three times in `baseline`).

## Per model, baseline against final

| Model | Pass | Steps | Code errors / run | Wall |
|---|---|---|---|---|
| Haiku 5.5 | 100% -> 100% | 3.6 -> 3.1 | 0.14 -> 0.00 | 10s -> 10s |
| GPT-6.1 Terra | 100% -> 100% | 3.7 -> 3.4 | 0.24 -> 0.14 | 19s -> 15s |
| Gemini 3.8 Flash | 100% -> 100% | 8.1 -> 7.7 | 0.67 -> 0.14 | 78s -> 52s |
| DeepSeek V4.1 Flash | 100% -> 100% | 4.8 -> 4.0 | 0.62 -> 0.07 | 12s -> 8s |
| Muse Spark Open | 86% -> 93% | 3.8 -> 2.6 | 0.52 -> 0.00 | 15s -> 8s |

## Why programs failed

| Cause | baseline | final |
|---|---|---|
| the 100-call cap | 10 | 0 |
| a tool called without `tools.` (`Glob(...)`) | 10 | 0 |
| a shell command's non-zero exit or empty output threw | 5 | 0 |
| Read's numbered lines taken as data (`1\tSKU-103`) | 2 | 0 |
| everything else: the program's own regex, awk, syntax or variable mistakes, a Read of `/`, a refused command | 19 | 5 |

## What the eval caught in v2 before it shipped

Data results made three things silent that text had made visible:

- Glob's 200-path cap: programs summed 200 of 240 orders (as text, the result ended
  `[40 more; narrow the pattern]`; as data, `truncated: true` went unread).
- Read's 2,000-line default: a program counted errors in the first three hours of a
  24-hour log.
- Path forms: Grep's paths were relative and Glob's absolute, so a program that
  joined them found nothing.

Fixed in v3: a program's file calls work at a program's scale (Glob up to
10,000 paths, Read the whole file up to 4 MiB), any partial result is named on
a line after the output, and every path in data is absolute. With every match
listed, the 100-call cap became most of the remaining errors; at 300 they are
gone at the same cost, so 300 is the default.

## Code's catalog: MCP tools listed or deferred

2026-12-01, the `mcp` task only, five runs per model, MCP tools held back
behind ToolSearch (`--mcp-deferral proxy`). `all` (the default) lists the
MCP tools' signatures in Code's description up to the catalog's 3,000-token
budget and ends a longer list with `+N more`: at 36 tools everything fits, at
300 the list is cut. `deferred` (`--code-catalog deferred`) lists one line
per server and the program asks `describe('mcp__<server>__*')` for the
signatures.

| MCP tools | Catalog | Pass | Code errors / run | Steps / run | Cost (25 runs) |
|---|---|---|---|---|---|
| 36 | all | 24/25 | 0.16 | 3.1 | $0.17 |
| 36 | deferred | 25/25 | 0.12 | 4.0 | $0.18 |
| 300 | all | 25/25 | 0.36 | 5.2 | $0.47 |
| 300 | deferred | 25/25 | 0.08 | 4.4 | $0.34 |

At 36 tools the two tie: `deferred` costs the `describe()` round trip, about
one step. At 300 tools `deferred` costs 28% less and makes under a quarter of
the errors; the largest change is the model that took 9 steps with the long list
and 5 with the short one. The default stays `all`.

## Open

- Models still write regexes ripgrep refuses (unescaped `(`), the main source of
  the remaining errors.
- Bash's output inside a program keeps the model-sized cap (30k); a cut result
  is named on the partial line.
- A durable run does not replay a Code program (PLAN.md G12).
