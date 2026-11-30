// Prints the eval's results as markdown: per model and label, then per task.
//   bun evals/code/report.ts baseline v2 [...labels]

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Row } from "./metrics";

const labels = process.argv.slice(2);
if (!labels.length) throw new Error("usage: report.ts <label> [label...]");
const rows: Row[] = labels.flatMap((l) => {
	const f = join(import.meta.dir, "results", `${l}.jsonl`);
	return existsSync(f) ? readFileSync(f, "utf8").trim().split("\n").filter(Boolean).map((x) => JSON.parse(x) as Row) : [];
});

const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0);
const pct = (n: number, d: number) => (d ? `${Math.round((100 * n) / d)}%` : "-");
const short = (m: string) => m.split("/").pop()!;

function table(head: string[], body: (string | number)[][]) {
	console.log(`| ${head.join(" | ")} |`);
	console.log(`|${head.map(() => "---").join("|")}|`);
	for (const r of body) console.log(`| ${r.join(" | ")} |`);
	console.log();
}

const models = [...new Set(rows.map((r) => r.model))];
const tasks = [...new Set(rows.map((r) => r.task))];

console.log("## Per model\n");
const byModel: (string | number)[][] = [];
for (const m of models) {
	for (const l of labels) {
		const rs = rows.filter((r) => r.model === m && r.label === l);
		if (!rs.length) continue;
		byModel.push([
			short(m),
			l,
			`${rs.filter((r) => r.pass).length}/${rs.length} (${pct(rs.filter((r) => r.pass).length, rs.length)})`,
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
table(["model", "label", "pass", "steps", "Code calls", "Code errors", "inner calls", "inner failed", "direct calls", "cost/run", "wall"], byModel);

console.log("## Per task (passes / runs)\n");
const byTask: (string | number)[][] = [];
for (const t of tasks) {
	const row: (string | number)[] = [t];
	for (const l of labels) {
		const rs = rows.filter((r) => r.task === t && r.label === l);
		row.push(`${rs.filter((r) => r.pass).length}/${rs.length}`);
	}
	byTask.push(row);
}
table(["task", ...labels], byTask);

console.log("## Totals\n");
table(
	["label", "pass", "Code errors / run", "steps / run", "cost (all runs)"],
	labels.map((l) => {
		const rs = rows.filter((r) => r.label === l);
		return [
			l,
			`${rs.filter((r) => r.pass).length}/${rs.length} (${pct(rs.filter((r) => r.pass).length, rs.length)})`,
			mean(rs.map((r) => r.codeErrors ?? 0)).toFixed(2),
			mean(rs.map((r) => r.steps ?? 0)).toFixed(1),
			`$${rs.reduce((a, r) => a + (r.costUsd ?? 0), 0).toFixed(2)}`,
		];
	}),
);
