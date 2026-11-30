// Runs the Code tool eval: every (model, task, rep) as one `haest -p --json`
// on a fresh copy of the fixture, scored against the fixture's truth.
//
//   OPENROUTER_API_KEY=... bun evals/code/run.ts --bin <haest> --label baseline \
//     [--models a,b] [--tasks todo,log] [--reps 2] [--concurrency 16] [--deadline-min 10] [--append]
//
// Each run works in a temp dir of its own, removed after it: the fixture as a
// git repo of its own, its own TMPDIR, haest's config and data dirs, and no
// HAEST_* variables from the caller. Writes one JSON row per job (skipped ones
// too) to evals/code/results/<label>.jsonl and keeps each run's events under
// evals/code/results/<label>/ for reading failures. One run.ts writes results
// at a time: a second one refuses to start.

import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { generateRepo } from "./fixture";
import { parseAnswer, TASKS, type Task } from "./tasks";
import { metrics, type Row } from "./metrics";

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
const label = opt.label;
const bin = resolve(opt.bin);
const models = opt.models ? opt.models.split(",") : MODELS;
const taskIds = opt.tasks?.split(",");
const unknown = taskIds?.filter((id) => !TASKS.some((t) => t.id === id));
if (unknown?.length) throw new Error(`unknown task ${unknown.join(", ")}; the tasks are ${TASKS.map((t) => t.id).join(", ")}`);
const tasks = taskIds ? TASKS.filter((t) => taskIds.includes(t.id)) : TASKS;
const reps = Number(opt.reps);
const deadline = Date.now() + Number(opt["deadline-min"]) * 60_000;
const out = join(RESULTS, `${label}.jsonl`);
const kept = join(RESULTS, label);
const binSha256 = new Bun.CryptoHasher("sha256").update(await Bun.file(bin).arrayBuffer()).digest("hex");
/** The caller's environment without haest's own settings, which would change every run. */
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("HAEST_"))) as Record<string, string>;

mkdirSync(RESULTS, { recursive: true });
lock(join(RESULTS, ".lock"));
if (!opt.append && (existsSync(out) || existsSync(kept)))
	throw new Error(`label ${label} has results in ${RESULTS}; pass --append to add runs, or pick another label`);

/** Holds `path` for this process until it exits; refuses while another live run.ts holds it. */
function lock(path: string) {
	const alive = (pid: number) => {
		try {
			process.kill(pid, 0);
			return true;
		} catch (e) {
			return (e as NodeJS.ErrnoException).code === "EPERM";
		}
	};
	for (;;) {
		try {
			writeFileSync(path, String(process.pid), { flag: "wx" });
			process.on("exit", () => rmSync(path, { force: true }));
			return;
		} catch (e) {
			if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;
		}
		const pid = Number(readFileSync(path, "utf8"));
		if (pid > 0 && alive(pid)) throw new Error(`another run.ts (pid ${pid}) is writing results (${path}); wait for it to finish`);
		rmSync(path, { force: true }); // left by a run.ts that is gone
	}
}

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
		const truth = generateRepo(repo, SEED);
		const scratch = join(tmp, "tmp");
		mkdirSync(scratch);
		if (task.mcp) {
			const server = { command: "bun", args: [join(HERE, "mcp-inventory.ts"), String(SEED), opt["mcp-tools"]!] };
			writeFileSync(join(repo, ".mcp.json"), JSON.stringify({ mcpServers: { inventory: server } }));
			appendFileSync(join(repo, ".git/info/exclude"), ".mcp.json\n");
		}
		const argv = [bin, ...args(task, model, tmp, repo)];
		const started = Date.now();
		// Its own process group, so a stop reaches the shells and servers it started too.
		const proc = Bun.spawn(argv, { cwd: repo, stdout: "pipe", stderr: "pipe", env: { ...env, TMPDIR: scratch }, detached: true });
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
		const status = killed ? "killed" : m.turnEnded ? "completed" : "crashed";
		const answer = parseAnswer(m.finalText);
		const pass = status === "completed" && proc.exitCode === 0 && m.stopReason === "end_turn" && answer !== undefined && task.check(answer, truth);
		return {
			label,
			model,
			task: task.id,
			rep,
			status,
			pass,
			passViaCode: pass && m.directCalls === 0,
			answer,
			exitCode: proc.exitCode,
			wallMs,
			...(status === "crashed" ? { error: stderr.trim().split("\n").slice(-3).join("\n") || `exit ${proc.exitCode}, no turn_end` } : {}),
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
console.log(`${jobs.length} runs: ${models.length} models x ${tasks.length} tasks x ${reps} reps, ${opt.concurrency} at once; binary sha256 ${binSha256.slice(0, 12)}`);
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
		const shown = row.status === "completed" ? (row.pass ? (row.passViaCode ? "PASS" : "PASS (direct calls)") : "fail") : row.status;
		console.log(`[${++done}/${jobs.length}] ${shown} ${model} ${task.id}#${rep}`);
	}
}
await Promise.all(Array.from({ length: Number(opt.concurrency) }, worker));
console.log(`${Object.entries(tally).map(([s, n]) => `${n} ${s}`).join(", ")}; rows in ${out}`);
