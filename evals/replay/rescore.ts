// Score saved rows again under the current score.ts and promise judge, with
// no model call but the judge's: each row's turn is recomputed from its steps
// and, when the turn ended with text, the judge reads the last text the user
// saw. The label's old rows.jsonl is kept as rows.v1.jsonl (once).
//
//   ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" bun evals/replay/rescore.ts 'm3-*' 'm4-*'

import { copyFileSync, existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { judgePromise } from "./providers.ts";
import { isBad, type Row, turnOf } from "./score.ts";
import { historyBefore, lastUserText, readSession } from "./session.ts";

const HERE = import.meta.dir;
const RESULTS = join(HERE, "results");
const patterns = process.argv.slice(2);
const glob = (p: string) => new RegExp(`^${p.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")}$`);
const labels = readdirSync(RESULTS).filter((l) => patterns.some((p) => glob(p).test(l)) && existsSync(join(RESULTS, l, "rows.jsonl")));
if (labels.length === 0) throw new Error(`no label with rows matched ${patterns.join(" ")}`);

const asks = new Map<string, string>();
for (const f of readdirSync(join(HERE, "scenarios")).filter((f) => f.endsWith(".json"))) {
	const s = JSON.parse(readFileSync(join(HERE, "scenarios", f), "utf8"));
	asks.set(s.name, lastUserText(historyBefore(readSession(s.session), s.at)));
}

let usd = 0;
for (const label of labels) {
	const file = join(RESULTS, label, "rows.jsonl");
	const v1 = join(RESULTS, label, "rows.v1.jsonl");
	if (!existsSync(v1)) copyFileSync(file, v1);
	const rows: Row[] = readFileSync(v1, "utf8")
		.split("\n")
		.filter((x) => x.trim())
		.map((x) => JSON.parse(x));
	const out: Row[] = new Array(rows.length);
	let next = 0;
	await Promise.all(
		Array.from({ length: 8 }, async () => {
			while (next < rows.length) {
				const i = next++;
				const r = rows[i];
				const ask = asks.get(r.scenario);
				if (ask === undefined) throw new Error(`${label}: no scenario ${r.scenario}`);
				const { turn, seen } = turnOf(r.steps);
				let promise: Row["promise"];
				if (!r.error && turn === "ended") {
					try {
						const j = await judgePromise(ask, seen);
						usd += j.usd;
						promise = { promise: j.promise, quote: j.quote };
					} catch (e) {
						promise = { promise: null, quote: `judge failed: ${(e as Error).message.slice(0, 200)}` };
					}
				}
				out[i] = { ...r, turn, promise, bad: !r.error && isBad(turn, promise) };
			}
		}),
	);
	writeFileSync(file, out.map((r) => JSON.stringify(r)).join("\n") + "\n");
	const flipped = out.filter((r, i) => (rows[i].promise?.promise ?? false) !== (r.promise?.promise ?? false)).length;
	console.log(`${label}: ${out.length} rows, ${flipped} promise verdicts changed`);
}
console.log(`judge $${usd.toFixed(3)}`);
