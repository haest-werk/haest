# Code tool eval: results

2026-12-01. Five models over OpenRouter: Claude Haiku 5.5, GPT-6.1 Terra,
Gemini 3.8 Flash, DeepSeek V4.1 Flash, Muse Spark Open. Seven tasks (see
README), three runs per model and task, every run in its own temp repo (see
README). All 310 runs below completed; none errored, was killed or skipped.

| Label | Binary | What it is |
|---|---|---|
| r-baseline | a1834f11 | Code before this work: text results, a list of names, 100 calls |
| r-main | 92ecd069 | main after this work and its review: data results, TypeScript signatures, errors that carry the fix, spilled printouts, program-scale file calls, 300 calls, all defaults |

The `mcp` task runs with `--deferred-tools off` in both, so its 36 tools are
listed to the model and to Code alike.

## Totals

| Label | Pass | Pass via Code | Code errors / run | Steps / run | Cost (105 runs) |
|---|---|---|---|---|---|
| r-baseline | 103/105 (98%) | 60/105 (57%) | 0.53 | 5.3 | $1.53 |
| r-main | 104/105 (99%) | 73/105 (70%) | 0.10 | 4.6 | $1.54 |

Pass barely moves: the models find an answer either way. What changed is how:
programs fail a fifth as often, more passes come from Code instead of direct
calls, and a turn takes fewer steps, at the same cost.

## Per model

| Model | Pass via Code | Code errors / run | Steps / run | Cost / run | Wall |
|---|---|---|---|---|---|
| Haiku 5.5 | 10% -> 48% | 0.33 -> 0.05 | 4.0 -> 3.1 | $0.0016 -> $0.0015 | 10s -> 8s |
| GPT-6.1 Terra | 95% -> 100% | 0.14 -> 0.14 | 3.6 -> 3.4 | $0.0100 -> $0.0107 | 15s -> 14s |
| Gemini 3.8 Flash | 81% -> 71% | 0.76 -> 0.05 | 9.6 -> 8.8 | $0.0396 -> $0.0425 | 51s -> 53s |
| DeepSeek V4.1 Flash | 33% -> 43% | 0.76 -> 0.10 | 5.3 -> 4.7 | $0.0020 -> $0.0024 | 9s -> 9s |
| Muse Spark Open | 67% -> 86% | 0.67 -> 0.14 | 3.9 -> 3.0 | $0.0197 -> $0.0162 | 12s -> 10s |

Pass was 100% for every model in both labels except Muse Spark Open (19/21 ->
20/21).

## Per task: passes via Code (of 15)

| Task | r-baseline | r-main |
|---|---|---|
| todo | 12 | 12 |
| deadfn | 7 | 11 |
| config | 11 | 10 |
| orders | 8 | 14 |
| log | 9 | 12 |
| check | 7 | 5 |
| mcp | 6 | 9 |

The "inner failed" column of `report.ts` is not comparable across these two
labels: r-baseline counts a Bash call that exits non-zero as failed (the
`check` task's 24 failing scripts included), r-main counts only calls that
threw.

## Code's catalog: MCP tools listed or deferred

The `mcp` task, five runs per model, MCP tools held back behind ToolSearch
(`--mcp-deferral proxy`), binary 92ecd069. `all` (the default) lists the MCP
tools' signatures in Code's description within the catalog's 3,000-token
budget and ends a longer list with `+N more`: at 36 tools everything fits, at
300 it is cut. `deferred` (`--code-catalog deferred`) lists one line per
server, and the program asks `describe('mcp__<server>__*')` for the
signatures.

| MCP tools | Catalog | Pass | Pass via Code | Code errors / run | Steps / run | Cost (25 runs) |
|---|---|---|---|---|---|---|
| 36 | all | 25/25 | 12/25 | 0.16 | 3.8 | $0.25 |
| 36 | deferred | 25/25 | 5/25 | 0.04 | 4.4 | $0.24 |
| 300 | all | 25/25 | 7/25 | 0.20 | 4.7 | $0.50 |
| 300 | deferred | 25/25 | 8/25 | 0.16 | 5.1 | $0.50 |

No difference worth a default: the same cost at both sizes, errors within
noise. With the tools held back, most models do the MCP work outside Code
(ToolSearch, then direct calls), so this task measures the whole agent more
than Code's catalog; only GPT-6.1 Terra answered from Code in every run. An
earlier measurement (2026-12-01, the harness before its review: concurrent
labels sharing `/tmp`, and before a fix to how `all` fits its list) showed
`deferred` 28% cheaper at 300 tools; it did not hold up. The default stays
`all`; `auto` (lists while the catalog fits, defers servers past it) is there
for hosts that want the shorter description.

## Freehand arm (2026-12-06)

`--arm freehand` against `claude` and `code`, `anthropic/claude-haiku-5.5`,
six tasks (no `mcp`), 2 reps each, one binary (`wt/freehand`, `1c29322d`):

| arm | pass | cost/run | steps | wall |
|---|---|---|---|---|
| claude | 12/12 | $0.0022 | 3.3 | 11s |
| code | 12/12 | $0.0020 | 3.3 | 10s |
| freehand | 12/12 | $0.0017 | 3.5 | 12s |

Every arm passes everything, so these tasks cannot show the paper's score
gap (arXiv 2612.02442: freehand ahead on frontier models, behind on lower
tiers); only cost separates the arms, freehand about 23% under claude on
12 runs. A real test of the claim needs harder tasks, where Haiku fails some,
and a frontier model beside it.

With the history file and the meter on (T10, `e92ef1c1`), freehand on the
same six tasks: 12/12, $0.0017/run, 3.3 steps, 10s. No change: the turns are
too short for the model to edit its history.

## Freehand vs claude across tiers (T166, 2026-12-15)

Two rounds, both `--arm claude` against `--arm freehand` on haiku, sonnet and
opus 5.5 over OpenRouter.

**Short tasks:** the six base tasks, 4 reps, on 0.11.1 plus T10 (144 runs).
- Pass rate: claude 71/72, freehand 71/72.
- Cost per run, claude vs freehand:

| tier | claude | freehand | saved |
|---|---|---|---|
| haiku | $0.0030 | $0.0019 | 37% |
| sonnet | $0.0423 | $0.0274 | 35% |
| opus | $0.0909 | $0.0567 | 38% |

**Long tasks:** `report`, `bugs` and `slowjob` (see the README), 10 reps (180 runs). One binary, `wt/t166-long` with main's T168 merged (`8605cfc7`). The freehand profile there has no turn caps, compacts at 80% only, and runs Bash in the foreground.

| tier | claude: pass, cost, input tokens | freehand: pass, cost, input tokens | cost saved |
|---|---|---|---|
| haiku | 28/30, $0.19, 6.3M | 27/30, $0.08, 1.2M | 58% |
| sonnet | 28/30, $2.25, 4.7M | 30/30, $1.15, 1.0M | 49% |
| opus | 30/30, $3.62, 2.9M | 30/30, $1.91, 0.8M | 47% |

Per task, out of 10, claude / freehand:

| task | haiku | sonnet | opus |
|---|---|---|---|
| report | 10 / 10 | 10 / 10 | 10 / 10 |
| bugs | 9 / 7 | 10 / 10 | 10 / 10 |
| slowjob | 9 / 10 | 8 / 10 | 10 / 10 |

- **Score is a tie** (claude 86/90, freehand 87/90). The paper's tier effect shows only on haiku and `bugs`. Freehand haiku missed the same slug rule 3 times; SPEC.md is the only place that rule is written. claude haiku missed it once.
- **Every claude `slowjob` loss is a run that hung after its answer** (T170). The model watched the build with a `tail -f` Monitor and was done once it had read the checksum. `-p` then waits on that Monitor until it ends, and the run's 6.5-minute cap killed it. Monitor's description already warns against this shape. Freehand has no Monitor, so it cannot fall into this.
- **Cost is roughly half on every tier.** The driver is input tokens:
  - A claude call carries about 6.5k fixed tokens: a 1.1k system prompt and 5.5k of tool schemas. A freehand call carries about 0.8k.
  - The tool juggling costs more steps on top. On `slowjob`, claude haiku took 24.8 steps and 386k input tokens per run; freehand haiku took 7 steps and 22k.
- **Before T168 the long tasks could not measure this.** In the 1-rep pilot, 3 of 6 `slowjob` runs failed because `-p` killed a Bash call that had yielded into a background job.
- **The haiku freehand rerun after T169 (`3ff3e775`) came out the same.** That build adds TaskStop and drops "Prefer Read/Grep/Glob" from freehand's Bash. 30 runs gave 27/30 for $0.082, against 27/30 for $0.081 before.
  - `bugs` 8/10: same slug rule.
  - `report` 10/10.
  - `slowjob` 9/10. The one fail: the build hit Bash's 2-minute default, haiku relaunched it with `nohup &` inside a background job, that process died, and the turn ran out at its 6-minute cap.
  - Fixed tokens per call went from 0.8k to 0.86k.
- **Not covered:** the work where freehand's missing pieces would cost it. That means large multi-file edits with no Edit tool, web research, parallel subagents, and the project's own instruction files. These tasks still mostly saturate.

## What the eval caught along the way

Earlier rounds (2026-11-30, the harness before its review) measured each step
of this work; their numbers are superseded by the table above, but these
findings shaped it:

- Data results made three things silent that text had made visible: Glob's
  200-path cap (programs summed 200 of 240 orders), Read's 2,000-line default
  (a program counted errors in the first three hours of a 24-hour log), and
  path forms (Grep's relative, Glob's absolute, so a join found nothing). Now a
  program's file calls work at a program's scale, a partial result is named
  after the output, and every path in data is absolute.
- With every match listed, the 100-call cap became most of the remaining
  program errors; at 300 they went away at the same cost, so 300 is the
  default.
- Before the change, the main causes of a failed program were the call cap, a
  tool called without `tools.`, a shell command's non-zero exit thrown as an
  error, and Read's numbered lines taken as data.

## Open

- Models still write regexes ripgrep refuses (unescaped `(`), the main source
  of the remaining program errors.
- Bash's output inside a program keeps the model-sized cap (30k); a cut result
  is named after the output.
- A durable run does not replay a Code program (PLAN.md G12).
