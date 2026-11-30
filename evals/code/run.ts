// Runs the Code tool eval: every (model, task, rep) as one `haest -p --json`
// on a fresh copy of the fixture, scored against the fixture's truth.
//
//   OPENROUTER_API_KEY=... bun evals/code/run.ts --bin <haest> --label baseline \
//     [--models a,b] [--tasks todo,log] [--reps 2] [--concurrency 16] [--deadline-min 10]
//
// Writes one JSON row per run to evals/code/results/<label>.jsonl and keeps
// each run's events under .claude/temp/evals/<label>/ for reading failures.

import { appendFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { generate, type Truth } from "./fixture";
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
const ROOT = resolve(HERE, "../..");

const { values: opt } = parseArgs({
	options: {
		bin: { type: "string" },
		label: { type: "string" },
		models: { type: "string" },
		tasks: { type: "string" },
		reps: { type: "string", default: "2" },
		concurrency: { type: "string", default: "16" },
		"deadline-min": { type: "string", default: "10" },
		/** One more haest argument for every run (repeat it), e.g. --arg=--limits --arg='javascript = { code_calls = 300 }'. */
		arg: { type: "string", multiple: true },
		/** How the mcp task's tools reach the model: `off` (all listed) or `proxy` (haest's default, behind ToolSearch). */
		"mcp-deferral": { type: "string", default: "off" },
		/** How many tools the mcp task's server offers (36 by default; up to 324), to test a catalog too big to list. */
		"mcp-tools": { type: "string", default: "36" },
	},
});
if (!opt.bin || !opt.label) throw new Error("--bin and --label are required");
if (!process.env.OPENROUTER_API_KEY) throw new Error("OPENROUTER_API_KEY is not set");
const bin = resolve(opt.bin);
const models = opt.models ? opt.models.split(",") : MODELS;
const tasks = opt.tasks ? TASKS.filter((t) => opt.tasks!.split(",").includes(t.id)) : TASKS;
const reps = Number(opt.reps);
const deadline = Date.now() + Number(opt["deadline-min"]) * 60_000;
const work = join(ROOT, ".claude/temp/evals", opt.label);
const out = join(HERE, "results", `${opt.label}.jsonl`);
mkdirSync(join(HERE, "results"), { recursive: true });

function args(task: Task, model: string, repo: string): string[] {
	const a = ["-p", "--json", "-m", `openrouter:${model}`, "--tools", "read,grep,glob,bash", "--code", "--code-tools", "Bash"];
	a.push("-w", "real", "-C", repo, "--max-turn-minutes", "5", "--max-turn-usd", "1", "--max-turn-steps", "40");
	if (task.mcp) a.push("--mcp", "--trusted-dirs", repo, "--deferred-tools", opt["mcp-deferral"]!);
	return [...a, ...(opt.arg ?? []), task.prompt];
}

async function runOne(task: Task, model: string, rep: number): Promise<Row> {
	const dir = join(work, model.replace(/\//g, "_"), `${task.id}-${rep}`);
	rmSync(dir, { recursive: true, force: true });
	const repo = join(dir, "repo");
	const truth: Truth = generate(repo, SEED);
	if (task.mcp) {
		const server = { command: "bun", args: [join(HERE, "mcp-inventory.ts"), String(SEED), opt["mcp-tools"]!] };
		writeFileSync(join(repo, ".mcp.json"), JSON.stringify({ mcpServers: { inventory: server } }));
	}
	const started = Date.now();
	const proc = Bun.spawn([bin, ...args(task, model, repo)], {
		cwd: repo,
		stdout: "pipe",
		stderr: "pipe",
		env: process.env,
	});
	const killAt = Math.min(deadline, started + 6 * 60_000) - Date.now();
	let killed = false;
	const timer = setTimeout(() => {
		killed = true;
		proc.kill();
	}, Math.max(killAt, 1000));
	const [stdout, stderr] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
	await proc.exited;
	clearTimeout(timer);
	writeFileSync(join(dir, "events.jsonl"), stdout);
	writeFileSync(join(dir, "stderr.txt"), stderr);
	const m = metrics(stdout);
	const answer = parseAnswer(m.finalText);
	return {
		label: opt.label!,
		model,
		task: task.id,
		rep,
		pass: answer !== undefined && task.check(answer, truth),
		answer,
		killed,
		exitCode: proc.exitCode,
		wallMs: Date.now() - started,
		...m,
		finalText: m.finalText.slice(-400),
	};
}

const jobs = models.flatMap((model) => tasks.flatMap((task) => Array.from({ length: reps }, (_, i) => ({ task, model, rep: i + 1 }))));
console.log(`${jobs.length} runs: ${models.length} models x ${tasks.length} tasks x ${reps} reps, ${opt.concurrency} at once`);
let next = 0;
let done = 0;
async function worker() {
	while (next < jobs.length && Date.now() < deadline) {
		const { task, model, rep } = jobs[next++];
		const row = await runOne(task, model, rep).catch((e) => ({ label: opt.label!, model, task: task.id, rep, pass: false, error: String(e) }) as Row);
		appendFileSync(out, JSON.stringify(row) + "\n");
		done++;
		console.log(`[${done}/${jobs.length}] ${row.pass ? "PASS" : "fail"} ${model} ${task.id}#${rep}${row.killed ? " (killed)" : ""}`);
	}
}
await Promise.all(Array.from({ length: Number(opt.concurrency) }, worker));
if (done < jobs.length) console.log(`deadline: ${jobs.length - done} runs not started`);
console.log(`rows in ${out}`);
