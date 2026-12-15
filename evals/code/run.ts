// Runs the Code tool eval: every (model, task, rep) as one `haest -p --json`
// on a fresh copy of the fixture, scored against the fixture's truth.
//
//   OPENROUTER_API_KEY=... bun evals/code/run.ts --bin <haest> --label baseline \
//     [--models a,b] [--tasks todo,log] [--reps 2] [--concurrency 16] [--deadline-min 10] [--append]
//   bun evals/code/run.ts ... --tasks report,bugs,slowjob --deadline-min 9   # the long tasks
//
// Each run works in a temp dir of its own, removed after it: the fixture as a
// git repo of its own, an empty HOME, its own TMPDIR, haest's config and data
// dirs, and a bundled copy of the mcp task's server. It gets PATH, LANG and
// OPENROUTER_API_KEY from the caller's environment and nothing else. Writes
// one JSON row per job (skipped ones too) to evals/code/results/<label>.jsonl
// and keeps each run's events under evals/code/results/<label>/ for reading
// failures. One run.ts writes results at a time: a second one refuses to start.
// A task with a `verify` (bugs, slowjob) is checked once more after haest exits,
// in the run's repo with its own allow-listed environment (no API key); its
// output is kept as verify.txt, and a run it fails fails.

import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { generate, generateRepo } from "./fixture";
import { lock } from "./lock";
import { metrics, outcome, type Row } from "./metrics";
import { DEFAULT_TASKS, parseAnswer, promptFor, SHORT_CAPS, TASKS, VERIFY_MS, type Task, type Verdict } from "./tasks";

export const MODELS = [
	"anthropic/claude-haiku-5.5",
	"openai/gpt-6.1-terra",
	"google/gemini-4-hydrogen",
	"deepseek/deepseek-v4.1-flash-1017",
	"meta/muse-spark-open",
];
const SEED = 7;
const HERE = import.meta.dir;
const RESULTS = join(HERE, "results");
/** How long a stopped haest gets to end its turn before its process group is killed. */
const GRACE_MS = 10_000;
/** What a run takes from the caller's environment: what haest and bun need, and nothing that changes what a run sees. */
const PASSED = ["PATH", "LANG", "OPENROUTER_API_KEY"];
/** What an arm hands haest before the shared caps: the eval's own tool set, or a built-in profile as a user runs it. */
const ARMS: Record<string, string[]> = {
	code: ["--tools", "read,grep,glob,bash", "--code", "--code-tools", "Bash"],
	// claude hands bash every variable, and a run has OPENROUTER_API_KEY: core keeps the key from the model.
	// Every arm is `env_passthrough = core` (checked with `haest settings`: code and freehand by default), and core
	// includes TMPDIR, so the run's own TMPDIR reaches the model's shell with no `--env`: slowjob's script leaves its receipt there.
	claude: ["--profile", "claude", "--env-passthrough", "core"],
	freehand: ["--profile", "freehand"],
};

const { values: opt } = parseArgs({
	options: {
		bin: { type: "string" },
		label: { type: "string" },
		models: { type: "string" },
		tasks: { type: "string" },
		reps: { type: "string", default: "2" },
		concurrency: { type: "string", default: "16" },
		"deadline-min": { type: "string", default: "10" },
		/** Add runs to a label that has results (their reps are numbered after the ones there). */
		append: { type: "boolean", default: false },
		/** One more haest argument for every run (repeat it), e.g. --arg=--limits --arg='javascript = { code_calls = 300 }'. */
		arg: { type: "string", multiple: true },
		/** How the mcp task's tools reach the model: `off` (all listed) or `proxy` (haest's default, behind ToolSearch). */
		"mcp-deferral": { type: "string", default: "off" },
		/** How many tools the mcp task's server offers (36 by default; up to 324), to test a catalog too big to list. */
		"mcp-tools": { type: "string", default: "36" },
		/** What haest hands the model: `code` (file tools, Bash, Code; the eval's own), `claude` or `freehand` (that built-in profile). */
		arm: { type: "string", default: "code" },
	},
});
if (!opt.bin || !opt.label) throw new Error("--bin and --label are required");
if (!/^[\w.-]+$/.test(opt.label)) throw new Error(`--label ${opt.label}: letters, digits, '.', '-' and '_' only`);
if (!process.env.OPENROUTER_API_KEY) throw new Error("OPENROUTER_API_KEY is not set");
const count = (name: "reps" | "concurrency" | "mcp-tools") => {
	if (!/^\d+$/.test(opt[name]!) || Number(opt[name]) <= 0) throw new Error(`--${name} ${opt[name]}: a positive whole number`);
	return Number(opt[name]);
};
const reps = count("reps");
const concurrency = count("concurrency");
const mcpTools = count("mcp-tools");
const deadlineMin = Number(opt["deadline-min"]);
if (!(deadlineMin > 0 && Number.isFinite(deadlineMin))) throw new Error(`--deadline-min ${opt["deadline-min"]}: a positive number of minutes`);
const deadline = Date.now() + deadlineMin * 60_000;
const label = opt.label;
const bin = resolve(opt.bin);
const models = opt.models ? opt.models.split(",") : MODELS;
const taskIds = opt.tasks?.split(",");
const unknown = taskIds?.filter((id) => !TASKS.some((t) => t.id === id));
if (unknown?.length) throw new Error(`unknown task ${unknown.join(", ")}; the tasks are ${TASKS.map((t) => t.id).join(", ")}`);
const arm = opt.arm!;
if (!(arm in ARMS)) throw new Error(`--arm ${arm}: one of ${Object.keys(ARMS).join(", ")}`);
// freehand starts no MCP server (its profile turns mcp off, and a flag would turn it back on).
if (arm === "freehand" && taskIds?.includes("mcp")) throw new Error("--arm freehand has no MCP tools: leave out the mcp task");
// The long tasks run only when named: they take minutes each, and --deadline-min 9 keeps a run.ts call inside 10.
const tasks = (taskIds ? TASKS.filter((t) => taskIds.includes(t.id)) : DEFAULT_TASKS).filter((t) => !(arm === "freehand" && t.mcp));
const out = join(RESULTS, `${label}.jsonl`);
const kept = join(RESULTS, label);
const binSha256 = new Bun.CryptoHasher("sha256").update(await Bun.file(bin).arrayBuffer()).digest("hex");
const passed: Record<string, string> = {};
for (const k of PASSED) if (process.env[k] !== undefined) passed[k] = process.env[k]!;
/** What a task's verify, which runs the model's code, takes from the caller's environment: an allow-list, so no key. */
const VERIFY_PASSED = ["PATH", "LANG"];
const verifyEnv = (home: string, tmp: string): Record<string, string> => ({
	...Object.fromEntries(VERIFY_PASSED.filter((k) => process.env[k] !== undefined).map((k) => [k, process.env[k]!])),
	HOME: home,
	XDG_CONFIG_HOME: home,
	TMPDIR: tmp,
});
// The mcp task's server as one self-contained file (its inventory computed inside it, no comments naming
// source paths). Each run gets a copy outside its repo: nothing in a run points back into this checkout.
const built = await Bun.build({ entrypoints: [join(HERE, "mcp-inventory.ts")], target: "bun", minify: { whitespace: true } });
if (!built.success) throw new AggregateError(built.logs, "could not bundle mcp-inventory.ts");
const server = await built.outputs[0].text();

type Job = { task: Task; model: string; rep: number };
/** A job that has started and has no row yet: its temp dir, and how to stop (ctrl-c, then kill) or kill its haest. */
type Live = { job: Job; tmp: string; stop?: () => void; kill?: () => void };
const live = new Set<Live>();
let jobs: Job[] = [];
let next = 0;
let done = 0;
const tally: Record<string, number> = {};
const base = ({ task, model, rep }: Job) => ({ label, model, task: task.id, rep, pass: false, passViaCode: false, binSha256 });

/** Prints a line; a terminal that has gone away (a SIGHUP) must not stop the run. */
function say(line: string) {
	try {
		console.log(line);
	} catch {}
}
process.stdout.on?.("error", () => {});

function write(row: Row) {
	appendFileSync(out, JSON.stringify(row) + "\n");
	tally[row.status] = (tally[row.status] ?? 0) + 1;
	const shown = row.status === "completed" ? (row.pass ? (row.passViaCode ? "PASS" : "PASS (not via Code)") : "fail") : row.status;
	say(`[${++done}/${jobs.length}] ${shown} ${row.model} ${row.task}#${row.rep}`);
}

/** Removes a run's temp dir. A dir the run left read-only is made writable first; a failure is reported, never costs the row. */
function removeTree(dir: string) {
	try {
		rmSync(dir, { recursive: true, force: true });
		return;
	} catch {}
	Bun.spawnSync(["chmod", "-R", "u+w", dir]);
	try {
		rmSync(dir, { recursive: true, force: true });
	} catch (e) {
		say(`could not remove ${dir}: ${e}`);
	}
}

mkdirSync(RESULTS, { recursive: true });
const release = lock(join(RESULTS, ".lock"));
// However run.ts ends (a second signal, an error), no haest it started outlives it, no temp dir is left,
// every job has a row, and the lock goes.
process.on("exit", () => {
	for (const run of live) run.kill?.();
	for (const run of live) removeTree(run.tmp);
	try {
		for (const run of live) write({ ...base(run.job), status: "killed", error: "run.ts quit before the run ended" });
		live.clear();
		while (next < jobs.length) write({ ...base(jobs[next++]), status: "skipped" });
	} catch (e) {
		say(`rows not written: ${e}`);
	}
	release();
});
let stopping = false;
for (const sig of ["SIGINT", "SIGTERM", "SIGHUP"] as const) {
	process.on(sig, () => {
		if (stopping) process.exit(130);
		stopping = true;
		say(`${sig}: the running jobs get ctrl-c and the rest are skipped (a second signal quits now)`);
		for (const run of live) run.stop?.();
	});
}
if (!opt.append && (existsSync(out) || existsSync(kept)))
	throw new Error(`label ${label} has results in ${RESULTS}; pass --append to add runs, or pick another label`);

function args(task: Task, model: string, tmp: string, repo: string): string[] {
	const a = ["-p", "--json", "-m", `openrouter:${model}`, ...ARMS[arm]];
	// The task's caps, whatever the arm: the same flags for claude and freehand (whose profiles set no turn cap, and a flag wins over a profile).
	const caps = task.caps ?? SHORT_CAPS;
	a.push("-w", "real", "-C", repo, "--max-turn-minutes", String(caps.turnMinutes), "--max-turn-usd", String(caps.usd), "--max-turn-steps", String(caps.steps));
	a.push("--config-dir", join(tmp, "config"), "--data-dir", join(tmp, "data"));
	if (task.mcp) a.push("--mcp", "--trusted-dirs", repo, "--deferred-tools", opt["mcp-deferral"]!);
	return [...a, ...(opt.arg ?? []), promptFor(task, arm === "code")];
}

async function runOne(run: Live): Promise<Row> {
	const { task, model, rep } = run.job;
	const keep = join(kept, model.replace(/\//g, "_"), `${task.id}-${rep}`);
	rmSync(keep, { recursive: true, force: true });
	mkdirSync(keep, { recursive: true });
	const repo = join(run.tmp, "repo");
	const home = join(run.tmp, "home");
	const scratch = join(run.tmp, "tmp");
	mkdirSync(home);
	mkdirSync(scratch);
	const truth = generateRepo(repo, home, SEED, task.fixture ?? generate);
	if (task.mcp) {
		mkdirSync(join(run.tmp, "mcp"));
		const file = join(run.tmp, "mcp", "inventory.js");
		writeFileSync(file, server);
		writeFileSync(join(repo, ".mcp.json"), JSON.stringify({ mcpServers: { inventory: { command: "bun", args: [file, String(SEED), String(mcpTools)] } } }));
		mkdirSync(join(repo, ".git/info"), { recursive: true });
		appendFileSync(join(repo, ".git/info/exclude"), ".mcp.json\n");
	}
	const argv = [bin, ...args(task, model, run.tmp, repo)];
	const started = Date.now();
	// Its own process group, so a stop reaches haest and what shares its group (an MCP server). A shell
	// command does not: haest gives each one a group of its own (README, "Known limits").
	const proc = Bun.spawn(argv, {
		cwd: repo,
		stdout: "pipe",
		stderr: "pipe",
		env: { ...passed, HOME: home, XDG_CONFIG_HOME: home, TMPDIR: scratch },
		detached: true,
	});
	const group = (sig: NodeJS.Signals) => {
		try {
			process.kill(-proc.pid, sig);
		} catch {}
	};
	let killed = false;
	let grace: Timer | undefined;
	run.stop = () => {
		if (killed) return;
		killed = true;
		group("SIGINT");
		grace = setTimeout(() => group("SIGKILL"), GRACE_MS);
	};
	run.kill = () => group("SIGKILL");
	const timer = setTimeout(run.stop, Math.max(Math.min(deadline, started + (task.caps ?? SHORT_CAPS).runMinutes * 60_000) - Date.now(), 1000));
	const output = Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
	await proc.exited;
	clearTimeout(timer);
	clearTimeout(grace);
	group("SIGKILL"); // anything haest left in its group
	const [stdout, stderr] = await output;
	const wallMs = Date.now() - started;
	writeFileSync(join(keep, "events.jsonl"), stdout);
	writeFileSync(join(keep, "stderr.txt"), stderr);
	const m = metrics(stdout);
	const answer = parseAnswer(m.finalText);
	const answered = answer !== undefined && task.check(answer, truth);
	// A check that runs the model's code, once haest ended its turn on its own (a killed run's repo is left as it was).
	let verdict: Verdict | undefined;
	if (task.verify && m.turnEnded && !killed) {
		verdict = await task.verify(repo, truth, { env: verifyEnv(home, scratch), signal: AbortSignal.timeout(VERIFY_MS), answer, wallMs }).catch(
			(e): Verdict => ({ pass: false, output: `the check failed to run: ${e}\n` }),
		);
		writeFileSync(join(keep, "verify.txt"), verdict.output);
	}
	const o = outcome(m, killed, proc.exitCode, answered && (verdict?.pass ?? true));
	const error =
		o.status === "errored"
			? m.turnError ?? "the turn ended on an error"
			: o.status === "crashed"
				? stderr.trim().split("\n").slice(-3).join("\n") || `exit ${proc.exitCode}, no turn_end`
				: verdict && !verdict.pass && o.status === "completed"
					? "the check of the project failed (verify.txt)"
					: undefined;
	return {
		label,
		model,
		task: task.id,
		rep,
		...o,
		answer,
		...(verdict ? { verified: verdict.pass } : {}),
		exitCode: proc.exitCode,
		wallMs,
		...(error ? { error } : {}),
		...m,
		finalText: m.finalText.slice(-400),
		binSha256,
		argv,
	};
}

// Reps continue after the ones already in the file, so an appended run never repeats one.
const last = new Map<string, number>();
if (existsSync(out))
	for (const line of readFileSync(out, "utf8").split("\n").filter(Boolean)) {
		const r = JSON.parse(line) as Row;
		last.set(`${r.model}|${r.task}`, Math.max(last.get(`${r.model}|${r.task}`) ?? 0, r.rep));
	}
jobs = models.flatMap((model) =>
	tasks.flatMap((task) => Array.from({ length: reps }, (_, i) => ({ task, model, rep: (last.get(`${model}|${task.id}`) ?? 0) + i + 1 }))),
);
say(`${jobs.length} runs: ${models.length} models x ${tasks.length} tasks x ${reps} reps, ${concurrency} at once; binary sha256 ${binSha256.slice(0, 12)}`);
async function worker() {
	while (next < jobs.length) {
		const job = jobs[next++];
		if (stopping || Date.now() >= deadline) {
			write({ ...base(job), status: "skipped" });
			continue;
		}
		const run: Live = { job, tmp: realpathSync(mkdtempSync(join(tmpdir(), "haest-eval-"))) };
		live.add(run);
		const row = await runOne(run).catch((e): Row => ({ ...base(job), status: "crashed", error: String(e) }));
		removeTree(run.tmp);
		live.delete(run);
		write(row);
	}
}
await Promise.all(Array.from({ length: concurrency }, worker));
say(`${Object.entries(tally).map(([s, n]) => `${n} ${s}`).join(", ")}; rows in ${out}`);
