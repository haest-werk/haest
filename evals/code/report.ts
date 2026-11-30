// Prints the eval's results as markdown: each label's runs, then per model
// and label, per task, and totals.
//   bun evals/code/report.ts baseline v2 [...labels]
//
// Pass rates and means count completed runs only (an errored, killed, crashed
// or skipped one says nothing about the model); the runs table shows how many
// those are. A label counts once, and its rows are the ones in its file.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Row, Status } from "./metrics";

const labels = [...new Set(process.argv.slice(2))];
if (!labels.length) throw new Error("usage: report.ts <label> [label...]");
const all: Row[] = labels.flatMap((l) => {
	const f = join(import.meta.dir, "results", `${l}.jsonl`);
	if (!existsSync(f)) throw new Error(`no results for label ${l} (${f})`);
	const rs = readFileSync(f, "utf8").split("\n").filter(Boolean).map((x) => JSON.parse(x) as Row);
	if (rs.some((r) => !r.status)) throw new Error(`${f} has rows with no status, from an older run.ts: run the label again`);
	return rs.map((r) => ({ ...r, label: l }));
});
const rows = all.filter((r) => r.status === "completed");

const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0);
const pct = (n: number, d: number) => (d ? `${Math.round((100 * n) / d)}%` : "-");
const short = (m: string) => m.split("/").pop()!;
const passes = (rs: Row[]) => `${rs.filter((r) => r.pass).length}/${rs.length} (${pct(rs.filter((r) => r.pass).length, rs.length)})`;
const viaCode = (rs: Row[]) => `${rs.filter((r) => r.passViaCode).length}/${rs.length} (${pct(rs.filter((r) => r.passViaCode).length, rs.length)})`;
const ran = (completed: Row[], jobs: Row[]) => `${completed.length}/${jobs.length}`;

function table(head: string[], body: (string | number)[][]) {
	console.log(`| ${head.join(" | ")} |`);
	console.log(`|${head.map(() => "---").join("|")}|`);
	for (const r of body) console.log(`| ${r.join(" | ")} |`);
	console.log();
}

const models = [...new Set(all.map((r) => r.model))];
const tasks = [...new Set(all.map((r) => r.task))];
const STATUSES: Status[] = ["completed", "errored", "killed", "crashed", "skipped"];

console.log("## Runs\n");
table(
	["label", "jobs", ...STATUSES],
	labels.map((l) => {
		const rs = all.filter((r) => r.label === l);
		return [l, rs.length, ...STATUSES.map((s) => rs.filter((r) => r.status === s).length)];
	}),
);

console.log("## Per model\n");
const byModel: (string | number)[][] = [];
for (const m of models) {
	for (const l of labels) {
		const jobs = all.filter((r) => r.model === m && r.label === l);
		if (!jobs.length) continue;
		const rs = rows.filter((r) => r.model === m && r.label === l);
		byModel.push([
			short(m),
			l,
			ran(rs, jobs),
			passes(rs),
			viaCode(rs),
			mean(rs.map((r) => r.steps ?? 0)).toFixed(1),
			mean(rs.map((r) => r.codeCalls ?? 0)).toFixed(1),
			mean(rs.map((r) => r.codeErrors ?? 0)).toFixed(2),
			mean(rs.map((r) => r.innerCalls ?? 0)).toFixed(1),
			mean(rs.map((r) => r.innerFailed ?? 0)).toFixed(2),
			mean(rs.map((r) => r.directCalls ?? 0)).toFixed(1),
			`$${mean(rs.map((r) => r.costUsd ?? 0)).toFixed(4)}`,
			`${(mean(rs.map((r) => r.wallMs ?? 0)) / 1000).toFixed(0)}s`,
		]);
	}
}
table(
	["model", "label", "completed", "pass", "pass via Code", "steps", "Code calls", "Code errors", "inner calls", "inner failed", "direct calls", "cost/run", "wall"],
	byModel,
);

console.log("## Per task (passes / completed runs, and the passes via Code)\n");
const byTask: (string | number)[][] = [];
for (const t of tasks) {
	const row: (string | number)[] = [t];
	for (const l of labels) {
		const rs = rows.filter((r) => r.task === t && r.label === l);
		row.push(`${rs.filter((r) => r.pass).length}/${rs.length} (${rs.filter((r) => r.passViaCode).length} via Code)`);
	}
	byTask.push(row);
}
table(["task", ...labels], byTask);

console.log("## Totals\n");
table(
	["label", "completed", "pass", "pass via Code", "Code errors / run", "steps / run", "cost (every run)"],
	labels.map((l) => {
		const jobs = all.filter((r) => r.label === l);
		const rs = rows.filter((r) => r.label === l);
		return [
			l,
			ran(rs, jobs),
			passes(rs),
			viaCode(rs),
			mean(rs.map((r) => r.codeErrors ?? 0)).toFixed(2),
			mean(rs.map((r) => r.steps ?? 0)).toFixed(1),
			`$${jobs.reduce((a, r) => a + (r.costUsd ?? 0), 0).toFixed(2)}`,
		];
	}),
);
