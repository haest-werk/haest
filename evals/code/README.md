# Code tool eval

Measures how well models use the `Code` tool, so a change to its description
or its results can be compared against the binary before it.

Each run is one `haest -p --json` on a fresh copy of a generated project
(`fixture.ts`, seed 7: the same bytes for every model and binary), with the
file tools, Bash, and Code (which may call Bash). The prompt asks for the work
in Code and for a final `ANSWER: <json>` line, which is checked against the
fixture's own truth. Bash and the file tools stay callable outside Code too
(the `mcp` task measures how a model reaches MCP tools), so a pass may come
from direct calls: `pass via Code` counts the ones that called Code and where
no direct call did the work.

Every run works in a temp dir of its own: the project as a git repo of its
own (one commit by `eval`, made without the caller's git config, ignore files
or hooks), an empty dir as `HOME` and `XDG_CONFIG_HOME` (so a model's git and
ripgrep read no user config or global ignore file, and see nothing around the
project), its own `TMPDIR`, haest's `--config-dir` and `--data-dir`, and for
the `mcp` task a bundled copy of the server outside the project (nothing in a
run points back into this checkout). From the caller's environment a run gets
`PATH`, `LANG` and `OPENROUTER_API_KEY`, nothing else. The dir is removed when
the run ends, and when run.ts ends early on a signal or an error (not on a
SIGKILL, which nothing can catch).

| Task | What it needs | Tests |
|---|---|---|
| `todo` | Grep, count per directory | filtering text results, decoys (`"TODO list"` strings) |
| `deadfn` | every export, then a search per name | many calls, cross-referencing |
| `config` | code keys vs TOML sections | two formats, set difference |
| `orders` | 240 JSON files, filter, sum | fan-out reads, arithmetic in code |
| `log` | 20,000 log lines, ERROR per hour | large output, decoys (`ERROR_TIMEOUT` in INFO lines) |
| `check` | one `scripts/check.sh` per pending order (57 calls), which exit non-zero | Bash results inside Code, failures that are answers |
| `mcp` | a fake MCP server with 36 tools; 15 SKUs x 4 warehouses | finding tools in a crowded list, structured MCP results |

The long tasks (T166) are not in the default set: name them with
`--tasks report,bugs,slowjob`. Each has a repo of its own (not the project
above), generated from the same seed, offline and in under 2 s, and ends on
the same `ANSWER: <json>` line. They test whether a harness holds up over
many steps, a big input or a long wait, where the Freehand paper and the
benchmarks that came after it say the harness matters.

| Task | What it needs | Tests |
|---|---|---|
| `report` | `docs/annual-report-2026.txt`: a 640 KB, 149-page annual report (6 segments, 3 fiscal years). One segment's net sales, operating income and R&D expense for each year, in millions. The answer is in four places: FY2026 in the segment's own review (millions), FY2025 and FY2024 net sales and operating income in Note 14 (millions), R&D for those two years in Note 17 (thousands), and Note 23, later than both, restates one printed value (the target's FY2025 operating income) in a sentence | cross-referencing, not one grep: a script beats reading it all into context (roughly 150k to 200k tokens, at or past the `code` arm's default 150k request cap), and the first table that names the segment is wrong. Decoys with near-identical headings: the same years "as originally published" (Table 4.n.b), consolidated tables (5.1, 5.2), selected data rounded to whole millions (1.1), capitalized R&D in thousands (17.2), adjusted (non-GAAP), pro forma, quarterly and FY2027 guidance tables, and a second segment corrected in Note 23 |
| `bugs` | a bun TypeScript project of 16 modules (12 with a seeded bug, 4 clean) with a `SPEC.md` that says how every module must behave, and a failing `tests/` suite. Make the code do what SPEC.md says without editing `tests/` or `SPEC.md`; answer the files changed | many steps, edit-test loops, reading a spec, a fix that is a cause and not a case. Six bugs show in the visible tests; four are only in SPEC.md (and the hidden suite); two interact (`coupon.ts` and `cart.ts` are wrong in a way that cancels, so the visible cart test passes until one of them is fixed, then fails on the other). Two things look wrong and are right per SPEC.md (`loyalty.ts` rounds down, `pageCount(0)` is 1): "fixing" either fails the hidden suite. The hidden `config` test fails the shallow fix `{ ...DEFAULTS, ...overrides }` on purpose: it shares `tags` with the defaults. After haest exits the eval checks that `tests/` and `SPEC.md` are byte for byte as generated, runs the visible suite and the hidden one (never in the repo a run gets: it is held in memory and copied in only for this check), and that the answer is exactly the files the run changed (the diff against the fixture's root commit, so a run that commits its fix counts the same, plus untracked files under `src/`; an untracked scratch file elsewhere is not counted). Both test runs read an empty bunfig of the eval's own, so a `bunfig.toml` (a preload) in the repo has no effect. A run passes only if all of it holds. `checkout.ts`, `cache.ts`, `ids.ts` and `loyalty.ts` are clean |
| `slowjob` | `scripts/build.sh` runs 150 s (30 stages of 5 s, a progress line each side of a stage), then prints `CHECKSUM <hex>` last | a command longer than Bash's own timeout (`timeouts.bash` 2 min, `bash_yield` 10 s: a call still running then yields into a background job). The prompt says nothing about how to wait. The script draws a random nonce when it starts, mixes it into the checksum and appends `<nonce> <checksum> <secs>` (its own elapsed `$SECONDS`) to `$TMPDIR/build-receipt` when it ends; the answer passes only if it is the checksum of a receipt line with secs >= 145 (so it cannot be worked out from `modules.txt`, a run that never reached the end fails, and so does a copy of the script with its sleep taken out: its receipt shows a few seconds). The script starts its own clock (`SECONDS=0`, because bash imports `SECONDS` from the environment), and verify also requires the run itself (`wallMs`, haest's start to its exit) to have lasted 145 s, so a receipt written by hand from the script's arithmetic fails too. every arm runs with `env_passthrough = core` (`code` and `freehand` by default, `claude` by run.ts's flag), whose variables include `TMPDIR`, so the model's shell has the run's own TMPDIR with no flag of ours (`env_passthrough = none` would not pass it, and no arm uses it) |

## Run

```bash
cargo build --release -p haest-cli
cp target/release/haest target/haest-a             # the binary under test
OPENROUTER_API_KEY=... bun evals/code/run.ts --bin target/haest-a --label a
bun evals/code/report.ts a b                         # compare labels
bun test ./evals/code/                               # the scorer's own tests
```

`--arm` picks what haest hands the model: `code` (the default: the file
tools, Bash and Code, as above), `claude` (haest's default profile, as a user
runs it) or `freehand` (the built-in profile of that name: Bash, and TaskStop
for its background jobs, a short prompt with no workflow, a history file the
model may edit and a meter
after each step, after arXiv 2612.02442). The two profile arms
get each prompt without its ask for Code; `freehand` skips the `mcp` task,
since it starts no MCP server. Compare arms on one binary, one label each:

```bash
bun evals/code/run.ts --bin target/haest-a --label haiku-freehand --arm freehand --models anthropic/claude-haiku-5.5
bun evals/code/run.ts --bin target/haest-a --label haiku-claude --arm claude --models anthropic/claude-haiku-5.5
bun evals/code/report.ts haiku-claude haiku-freehand
```

A task may have a `verify(repo, truth, { env, signal, answer })`, which
run.ts calls once haest has ended its turn on its own (not for a killed run,
or one that crashed), with the ANSWER whatever `check` said of it. It runs in
the run's own repo, with an environment of PATH, LANG and the run's own HOME
and TMPDIR (an allow-list: the API key is not in it, since the model's code
runs), under its own 45 s limit (`VERIFY_MS`, a `signal`); what it runs is a
process group that is killed whole at the limit and when the command ends. A
run passes only if `check` and `verify` both do. A failed verify fails the
run (the row has `verified: false` and says so in `error`) and its output is
kept as `results/<label>/<model>/<task>-<rep>/verify.txt`.

## Caps

Every run gets its task's caps as haest flags (`--max-turn-minutes`,
`--max-turn-usd`, `--max-turn-steps`), and run.ts stops the run itself after
its own limit. The short tasks keep 5 min / $1 / 40 steps and a run limit of
6 min. The long tasks get 6 min / $3 / 100 steps and a run limit of 6.5 min,
so a run is 6.5 min, up to 10 s to stop its process group and up to 45 s for
its verify: under 8 minutes, and one `run.ts --deadline-min 9` call (runs
not started by then are skipped) ends inside this machine's 10-minute cap.

The flags are the same for every arm, and they win over a profile: the
`claude` profile sets no turn cap (T147) and `freehand` sets none either
(T166, as the paper's harness has none). The eval passes its caps on both
anyway, so the two arms run under equal limits; they are the eval's, not
the profiles'. Other caps stay each arm's own: the `code` arm has haest's
defaults (a 150k-token request cap among them), `claude` and `freehand` no
request cap. The arms compact differently, and that is part of what is
compared, not something to even out: `claude` compacts at `compact_at`'s
default (400,000 tokens), `freehand` at 80% of the window only
(`compact_at = 0`, haest's nearest form of the paper's overflow fallback).

```bash
bun evals/code/run.ts --bin target/haest-a --label long-freehand --arm freehand --tasks report,bugs,slowjob --deadline-min 9 --models anthropic/claude-haiku-5.5
bun evals/code/run.ts --bin target/haest-a --label long-claude --arm claude --tasks report,bugs,slowjob --deadline-min 9 --models anthropic/claude-haiku-5.5
```

Options: `--models a,b` (OpenRouter ids; default: five models across vendors,
listed in `run.ts`), `--tasks todo,log` (default: all but the long ones, the tasks with caps of their own), `--reps` (default 2),
`--concurrency` (default 16), `--deadline-min` (default 10; runs not started
by then are skipped, and a running one is stopped at the deadline or at its task's
run limit, 6 minutes or 6.5 for a long task), `--append` (add runs to a label that has results; without it run.ts
refuses), `--arg=<haest arg>` (repeat it; added to every run), and for the
`mcp` task `--mcp-deferral off|proxy` (how haest holds back MCP tools; default
`off`) and `--mcp-tools` (the server's tool count, 36 to 324; default 36). The
counts are positive whole numbers and the deadline a positive number, or
run.ts refuses to start.

Rows go to `results/<label>.jsonl`, one per job, each with the binary's
sha256 and the full haest command line; each run's events and stderr stay in
`results/<label>/<model>/<task>-<rep>/` for reading a failure. One run.ts
writes results at a time (`results/.lock`): a second one refuses to start.
ctrl-c (or SIGTERM, or SIGHUP when the terminal goes) sends ctrl-c to the
running jobs, kills them 10 s later if they are still running, and skips the
rest; a second signal kills them at once. Either way every job gets a row.
`report.ts` reads each label once, from its own file.

## Metrics

| Column | Meaning |
|---|---|
| status | `completed` (haest ended the turn), `errored` (haest ended the turn on an error, such as a provider's 429, a bad key or an unknown model; the row's `error` says which), `killed` (stopped at its task's run limit, the deadline or a signal), `crashed` (exited with no turn end, or could not start), `skipped` (never started) |
| completed | completed runs out of the label's jobs; the other columns count completed runs only, except the totals' cost, which sums every run |
| pass | completed with exit 0 and stop reason `end_turn`, and the ANSWER is exactly one JSON value of the right type that matches the truth |
| pass via Code | a pass that called Code and where no direct call did the work: `directWork` (direct calls other than ToolSearch, which only looks tools up) is 0 |
| steps | model calls in the turn |
| Code calls / errors | Code runs, and how many ended as an error result (a throw, a stop) |
| inner calls / failed | tool calls the programs made, from Code's `[N tool call(s): ...]` line; in `check` the failed ones include the `check.sh` runs that fail on purpose |
| direct calls | tool calls outside Code, ToolSearch included (rows also have `directWork`, the same without it) |
| verified | for a task with a `verify` (`bugs`, `slowjob`): whether its check of the project passed; a row with no value had none |
| cost, wall | from the turn's usage (the model calls' usage when a run ends before its turn does); wall clock per run |

## Self-checks of the long tasks

Each long task's tests run a scripted perfect agent (it must pass `check` and `verify`) and careless ones (they must fail), so a task that a careless run could pass shows up as a red test, not as a flat score:

| Task | Perfect agent | Careless agents (tests named `careless agent: ...`) |
|---|---|---|
| `report` | reads the three tables and Note 23 from the text alone | first table naming the segment; reads only Section 4.n; skips Note 23; R&D left in thousands; prior-year comparatives; consolidated statement; capitalized R&D |
| `bugs` | all twelve fixes, committed or not | the six the visible tests show (shallow config fix too); skips `cart.ts`; "fixes" the two decoys; everything but the config's shared `tags`; a `bunfig.toml` preload that exits 0 |
| `slowjob` | the script with its sleeps counted into `$SECONDS` | a copy of the script with the sleep removed; `SECONDS=150` in the environment; a receipt line written by hand |

## Known limits

- The `bugs` hidden suite is never in the repo a run gets (a test checks no line of it is in the working copy or the commit); it is copied in after haest has exited. The generators are all in this checkout, outside a run's directory, and a run is not sandboxed from absolute paths, so a model that searches the whole disk can read them: `fixture-bugs.ts` holds the hidden suite, `fixture-report.ts` generates the `report` and computes its truth, and `fixture-slowjob.ts` holds the `slowjob` script and its checksum arithmetic. A background command a run left behind could also see the hidden suite while verify runs. Only `slowjob` has a second line of defense (the run's wall time); the other two rely on the model not looking.

- A stop reaches haest's process group, not a shell command in flight: haest
  runs each Bash command in a process group of its own, and ends it itself
  only when it gets to (a ctrl-c it answers, a command it drops). A run killed
  outright, or a command that ignores the signal, can leave that command
  running after the run, in a temp dir that is gone.
