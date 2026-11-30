// Runs the Code tool eval: every (model, task, rep) as one `haest -p --json`
// on a fresh copy of the fixture, scored against the fixture's truth.
//
//   OPENROUTER_API_KEY=... bun evals/code/run.ts --bin <haest> --label baseline \
//     [--models a,b] [--tasks todo,log] [--reps 2] [--concurrency 16] [--deadline-min 10] [--append]
//
// Each run works in a temp dir of its own, removed after it: the fixture as a
// git repo of its own, an empty HOME, its own TMPDIR, haest's config and data
// dirs, and a bundled copy of the mcp task's server. It gets PATH, LANG and
// OPENROUTER_API_KEY from the caller's environment and nothing else. Writes
// one JSON row per job (skipped ones too) to evals/code/results/<label>.jsonl
// and keeps each run's events under evals/code/results/<label>/ for reading
// failures. One run.ts writes results at a time: a second one refuses to start.

import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { generateRepo } from "./fixture";
import { lock } from "./lock";
import { parseAnswer, TASKS, type Task } from "./tasks";
import { metrics, outcome, type Row } from "./metrics";

export const MODELS = [
	"anthropic/claude-haiku-5.5",
	"openai/gpt-6.1-terra",
	"google/gemini-3.8-flash",
	"deepseek/deepseek-v4.1-flash",
	"meta/muse-spark-open",
];
const SEED = 7;
const HERE = import.meta.dir;
const RESULTS = join(HERE, "results");
/** One run's own cap, past haest's 5-minute turn cap. */
const RUN_MS = 6 * 60_000;
/** How long a stopped haest gets to end its turn before its process group is killed. */
const GRACE_MS = 10_000;
/** What a run takes from the caller's environment: what haest and bun need, and nothing that changes what a run sees. */
const PASSED = ["PATH", "LANG", "OPENROUTER_API_KEY"];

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
const tasks = taskIds ? TASKS.filter((t) => taskIds.includes(t.id)) : TASKS;
const out = join(RESULTS, `${label}.jsonl`);
const kept = join(RESULTS, label);
const binSha256 = new Bun.CryptoHasher("sha256").update(await Bun.file(bin).arrayBuffer()).digest("hex");
const passed: Record<string, string> = {};
for (const k of PASSED) if (process.env[k] !== undefined) passed[k] = process.env[k]!;
// The mcp task's server as one self-contained file (its inventory computed inside it, no comments naming
// source paths). Each run gets a copy outside its repo: nothing in a run points back into this checkout.
const built = await Bun.build({ entrypoints: [join(HERE, "mcp-inventory.ts")], target: "bun", minify: { whitespace: true } });
if (!built.success) throw new AggregateError(built.logs, "could not bundle mcp-inventory.ts");
const server = await built.outputs[0].text();

mkdirSync(RESULTS, { recursive: true });
const release = lock(join(RESULTS, ".lock"));
process.on("exit", release);
if (!opt.append && (existsSync(out) || existsSync(kept)))
	throw new Error(`label ${label} has results in ${RESULTS}; pass --append to add runs, or pick another label`);

function args(task: Task, model: string, tmp: string, repo: string): string[] {
	const a = ["-p", "--json", "-m", `openrouter:${model}`, "--tools", "read,grep,glob,bash", "--code", "--code-tools", "Bash"];
	a.push("-w", "real", "-C", repo, "--max-turn-minutes", "5", "--max-turn-usd", "1", "--max-turn-steps", "40");
	a.push("--config-dir", join(tmp, "config"), "--data-dir", join(tmp, "data"));
	if (task.mcp) a.push("--mcp", "--trusted-dirs", repo, "--deferred-tools", opt["mcp-deferral"]!);
	return [...a, ...(opt.arg ?? []), task.prompt];
}

/** The running haest processes: `stop` sends ctrl-c, then kills the group after the grace; `kill` kills it now. */
const live = new Set<{ stop: () => void; kill: () => void }>();
let stopping = false;
for (const sig of ["SIGINT", "SIGTERM"] as const) {
	process.on(sig, () => {
		if (stopping) {
			for (const p of live) p.kill();
			process.exit(130);
		}
		stopping = true;
		console.log("stopping: the running jobs get ctrl-c and the rest are skipped (again to quit now)");
		for (const p of live) p.stop();
	});
}

async function runOne(task: Task, model: string, rep: number): Promise<Row> {
	const keep = join(kept, model.replace(/\//g, "_"), `${task.id}-${rep}`);
	rmSync(keep, { recursive: true, force: true });
	mkdirSync(keep, { recursive: true });
	const tmp = realpathSync(mkdtempSync(join(tmpdir(), "haest-eval-")));
	try {
		const repo = join(tmp, "repo");
		const home = join(tmp, "home");
		const scratch = join(tmp, "tmp");
		mkdirSync(home);
		mkdirSync(scratch);
		const truth = generateRepo(repo, home, SEED);
		if (task.mcp) {
			mkdirSync(join(tmp, "mcp"));
			const file = join(tmp, "mcp", "inventory.js");
			writeFileSync(file, server);
			writeFileSync(join(repo, ".mcp.json"), JSON.stringify({ mcpServers: { inventory: { command: "bun", args: [file, String(SEED), String(mcpTools)] } } }));
			mkdirSync(join(repo, ".git/info"), { recursive: true });
			appendFileSync(join(repo, ".git/info/exclude"), ".mcp.json\n");
		}
		const argv = [bin, ...args(task, model, tmp, repo)];
		const started = Date.now();
		// Its own process group, so a stop reaches the shells and servers it started too.
		const proc = Bun.spawn(argv, { cwd: repo, stdout: "pipe", stderr: "pipe", env: { ...passed, HOME: home, XDG_CONFIG_HOME: home, TMPDIR: scratch }, detached: true });
		const group = (sig: NodeJS.Signals) => {
			try {
				process.kill(-proc.pid, sig);
			} catch {}
		};
		let killed = false;
		let grace: Timer | undefined;
		const handle = {
			stop() {
				if (killed) return;
				killed = true;
				group("SIGINT");
				grace = setTimeout(() => group("SIGKILL"), GRACE_MS);
			},
			kill: () => group("SIGKILL"),
		};
		live.add(handle);
		const timer = setTimeout(handle.stop, Math.max(Math.min(deadline, started + RUN_MS) - Date.now(), 1000));
		const output = Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
		await proc.exited;
		live.delete(handle);
		clearTimeout(timer);
		clearTimeout(grace);
		group("SIGKILL"); // anything haest left running
		const [stdout, stderr] = await output;
		const wallMs = Date.now() - started;
		writeFileSync(join(keep, "events.jsonl"), stdout);
		writeFileSync(join(keep, "stderr.txt"), stderr);
		const m = metrics(stdout);
		const answer = parseAnswer(m.finalText);
		const o = outcome(m, killed, proc.exitCode, answer !== undefined && task.check(answer, truth));
		const error =
			o.status === "errored"
				? m.turnError ?? "the turn ended on an error"
				: o.status === "crashed"
					? stderr.trim().split("\n").slice(-3).join("\n") || `exit ${proc.exitCode}, no turn_end`
					: undefined;
		return {
			label,
			model,
			task: task.id,
			rep,
			...o,
			answer,
			exitCode: proc.exitCode,
			wallMs,
			...(error ? { error } : {}),
			...m,
			finalText: m.finalText.slice(-400),
			binSha256,
			argv,
		};
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
}

// Reps continue after the ones already in the file, so an appended run never repeats one.
const last = new Map<string, number>();
if (existsSync(out))
	for (const line of readFileSync(out, "utf8").split("\n").filter(Boolean)) {
		const r = JSON.parse(line) as Row;
		last.set(`${r.model}|${r.task}`, Math.max(last.get(`${r.model}|${r.task}`) ?? 0, r.rep));
	}
const jobs = models.flatMap((model) =>
	tasks.flatMap((task) => Array.from({ length: reps }, (_, i) => ({ task, model, rep: (last.get(`${model}|${task.id}`) ?? 0) + i + 1 }))),
);
console.log(`${jobs.length} runs: ${models.length} models x ${tasks.length} tasks x ${reps} reps, ${concurrency} at once; binary sha256 ${binSha256.slice(0, 12)}`);
let next = 0;
let done = 0;
const tally: Record<string, number> = {};
async function worker() {
	while (next < jobs.length) {
		const { task, model, rep } = jobs[next++];
		const base = { label, model, task: task.id, rep, pass: false, passViaCode: false, binSha256 };
		const row: Row =
			stopping || Date.now() >= deadline
				? { ...base, status: "skipped" }
				: await runOne(task, model, rep).catch((e): Row => ({ ...base, status: "crashed", error: String(e) }));
		appendFileSync(out, JSON.stringify(row) + "\n");
		tally[row.status] = (tally[row.status] ?? 0) + 1;
		const shown = row.status === "completed" ? (row.pass ? (row.passViaCode ? "PASS" : "PASS (not via Code)") : "fail") : row.status;
		console.log(`[${++done}/${jobs.length}] ${shown} ${model} ${task.id}#${rep}`);
	}
}
await Promise.all(Array.from({ length: concurrency }, worker));
console.log(`${Object.entries(tally).map(([s, n]) => `${n} ${s}`).join(", ")}; rows in ${out}`);
