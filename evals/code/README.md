# Code tool eval

Measures how well models use the `Code` tool, so a change to its description
or its results can be compared against the binary before it.

Each run is one `haest -p --json` on a fresh copy of a generated project
(`fixture.ts`, seed 7: the same bytes for every model and binary), with the
file tools, Bash, and Code (which may call Bash). The prompt asks for the work
in Code and for a final `ANSWER: <json>` line, which is checked against the
fixture's own truth.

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
cp target/release/haest .claude/temp/haest-a       # the binary under test
OPENROUTER_API_KEY=... bun evals/code/run.ts --bin .claude/temp/haest-a --label a
bun evals/code/report.ts a b                         # compare labels
```

Options: `--models a,b` (OpenRouter ids; default: five models across vendors,
listed in `run.ts`), `--tasks todo,log`, `--reps 3`, `--concurrency 16`,
`--deadline-min 10` (runs not started by then are skipped; a running one is
stopped at the deadline or after 6 minutes), `--arg=<haest arg>` (repeat it;
added to every run), and for the `mcp` task `--mcp-deferral off|proxy` (how
haest holds back MCP tools; default `off`) and `--mcp-tools 300` (the server's
tool count, 36 to 324; default 36).

Rows go to `results/<label>.jsonl`; each run's events and stderr stay in
`.claude/temp/evals/<label>/<model>/<task>-<rep>/` for reading a failure.

## Metrics

| Column | Meaning |
|---|---|
| pass | the ANSWER matched the truth |
| steps | model calls in the turn |
| Code calls / errors | Code runs, and how many ended as an error result (a throw, a stop) |
| inner calls / failed | tool calls the programs made, from Code's `[N tool call(s): ...]` line |
| direct calls | tool calls outside Code |
| cost, wall | from the turn's usage; wall clock per run |
