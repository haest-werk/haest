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
runs it) or `freehand` (the built-in profile of that name: Bash alone, a
short prompt with no workflow, a history file the model may edit and a meter
after each step, after arXiv 2612.02442). The two profile arms
get each prompt without its ask for Code; `freehand` skips the `mcp` task,
since it starts no MCP server. Compare arms on one binary, one label each:

```bash
bun evals/code/run.ts --bin target/haest-a --label haiku-freehand --arm freehand --models anthropic/claude-haiku-5.5
bun evals/code/run.ts --bin target/haest-a --label haiku-claude --arm claude --models anthropic/claude-haiku-5.5
bun evals/code/report.ts haiku-claude haiku-freehand
```

Options: `--models a,b` (OpenRouter ids; default: five models across vendors,
listed in `run.ts`), `--tasks todo,log` (default: all), `--reps` (default 2),
`--concurrency` (default 16), `--deadline-min` (default 10; runs not started
by then are skipped, and a running one is stopped at the deadline or after 6
minutes), `--append` (add runs to a label that has results; without it run.ts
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
| status | `completed` (haest ended the turn), `errored` (haest ended the turn on an error, such as a provider's 429, a bad key or an unknown model; the row's `error` says which), `killed` (stopped at 6 minutes, the deadline or a signal), `crashed` (exited with no turn end, or could not start), `skipped` (never started) |
| completed | completed runs out of the label's jobs; the other columns count completed runs only, except the totals' cost, which sums every run |
| pass | completed with exit 0 and stop reason `end_turn`, and the ANSWER is exactly one JSON value of the right type that matches the truth |
| pass via Code | a pass that called Code and where no direct call did the work: `directWork` (direct calls other than ToolSearch, which only looks tools up) is 0 |
| steps | model calls in the turn |
| Code calls / errors | Code runs, and how many ended as an error result (a throw, a stop) |
| inner calls / failed | tool calls the programs made, from Code's `[N tool call(s): ...]` line; in `check` the failed ones include the `check.sh` runs that fail on purpose |
| direct calls | tool calls outside Code, ToolSearch included (rows also have `directWork`, the same without it) |
| cost, wall | from the turn's usage (the model calls' usage when a run ends before its turn does); wall clock per run |

## Known limits

- A stop reaches haest's process group, not a shell command in flight: haest
  runs each Bash command in a process group of its own, and ends it itself
  only when it gets to (a ctrl-c it answers, a command it drops). A run killed
  outright, or a command that ignores the signal, can leave that command
  running after the run, in a temp dir that is gone.
