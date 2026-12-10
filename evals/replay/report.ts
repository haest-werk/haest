// Roll result labels up into one table: per model and variant, across every
// scenario the labels ran, how each turn ended for the user. Every row is
// scored from its steps (score.ts turnOf), so rows from older runs count the
// same way as new ones; the promise verdict is the row's (rescore.ts redoes it).
//
//   bun evals/replay/report.ts 'm3-*' 'm4-*'                   (labels or globs over results/)
//   bun evals/replay/report.ts --by-scenario 'm3-*'
//   bun evals/replay/report.ts --scenarios cosmic-first-answer,ergo-checking-promise 'm4-*'

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { type Row, turnOf } from "./score.ts";

const RESULTS = join(import.meta.dir, "results");
const { values: opt, positionals: patterns } = parseArgs({
	options: { "by-scenario": { type: "boolean", default: false }, scenarios: { type: "string" } },
	allowPositionals: true,
});
const only = opt.scenarios?.split(",");
const glob = (p: string) => new RegExp(`^${p.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")}$`);
const labels = readdirSync(RESULTS).filter((l) => patterns.some((p) => glob(p).test(l)));

const rows: Row[] = labels
	.flatMap((l) => {
		const f = join(RESULTS, l, "rows.jsonl");
		if (!existsSync(f)) return [];
		return readFileSync(f, "utf8")
			.split("\n")
			.filter((x) => x.trim())
			.map((x) => JSON.parse(x) as Row);
	})
	.filter((r) => !only || only.includes(r.scenario));

const pct = (n: number, d: number) => (d ? `${n}/${d} (${Math.round((100 * n) / d)}%)` : "-");
const group = (r: Row) => (opt["by-scenario"] ? `${r.scenario}\t${r.model}\t${r.variant}` : `${r.model}\t${r.variant}`);
const columns = ["silent", "promise", "real end", "still working", "unjudged", "truncated", "error", "$"];
const head = [...(opt["by-scenario"] ? ["scenario"] : []), "model", "variant", ...columns];
console.log(`| ${head.join(" | ")} |\n|${head.map(() => "---").join("|")}|`);
for (const k of [...new Set(rows.map(group))].sort()) {
	const rs = rows.filter((r) => group(r) === k);
	const ok = rs.filter((r) => !r.error);
	const turns = ok.map((r) => ({ r, turn: turnOf(r.steps).turn }));
	const n = (f: (x: (typeof turns)[number]) => boolean) => pct(turns.filter(f).length, ok.length);
	console.log(
		`| ${k.split("\t").join(" | ")} | ${[
			n((x) => x.turn === "silent"),
			n((x) => x.turn === "ended" && x.r.promise?.promise === true),
			n((x) => x.turn === "ended" && x.r.promise?.promise === false),
			n((x) => x.turn === "working"),
			n((x) => x.turn === "ended" && (x.r.promise === undefined || x.r.promise.promise === null)),
			n((x) => x.turn === "truncated"),
			`${rs.length - ok.length}`,
			rs.reduce((a, r) => a + r.usd, 0).toFixed(2),
		].join(" | ")} |`,
	);
}
console.log(`\n${rows.length} samples from ${labels.length} labels, $${rows.reduce((a, r) => a + r.usd, 0).toFixed(2)}`);
