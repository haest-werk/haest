// Replay a real session's decision point against a model, under variants of
// the request and the loop, and count what the model does. One API call per
// sample (plus a policy's follow-ups), the shared prefix cached: a question
// about model behavior costs cents, not a full agent run.
//
//   ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" bun evals/replay/run.ts \
//     --scenario cosmic-why-refuse --variants asis,wording,implicit --samples 4
//
// See README.md for scenarios, variants and the outcome classes.

import { mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { type Block, historyBefore, readSession, recordedAt } from "./session.ts";
import { type Request, VARIANTS, type Variant } from "./variants.ts";

type Scenario = {
	name: string;
	/** The haest session file, `~` allowed. */
	session: string;
	/** The message number the replay regenerates: history is every message before it. */
	at: number;
	/** A capture.ts fixture, relative to this directory. */
	request: string;
	/** What went wrong at `at`, in a sentence. */
	issue: string;
	/** Outcomes that are failures here. */
	bad: Outcome[];
	model?: string;
};

type Outcome = "answer+end" | "bare-end" | "mixed-end" | "tools" | "text" | "empty";

const HERE = import.meta.dir;
const { values: opt } = parseArgs({
	options: {
		scenario: { type: "string", default: "" },
		variants: { type: "string", default: "asis" },
		samples: { type: "string", default: "3" },
		model: { type: "string" },
		"hide-thinking": { type: "boolean", default: false },
		"max-tokens": { type: "string", default: "8000" },
		"max-usd": { type: "string", default: "5" },
		concurrency: { type: "string", default: "4" },
		label: { type: "string", default: new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19) },
		list: { type: "boolean", default: false },
	},
});

const scenarios: Scenario[] = readdirSync(join(HERE, "scenarios"))
	.filter((f) => f.endsWith(".json"))
	.map((f) => JSON.parse(readFileSync(join(HERE, "scenarios", f), "utf8")));
if (opt.list) {
	for (const s of scenarios) console.log(`${s.name.padEnd(28)} at ${s.at}: ${s.issue}`);
	for (const v of Object.values(VARIANTS)) console.log(`variant ${v.name.padEnd(14)} ${v.about}`);
	process.exit(0);
}
const picked = opt.scenario === "all" ? scenarios : scenarios.filter((s) => opt.scenario.split(",").includes(s.name));
const variants: Variant[] = opt.variants.split(",").map((name) => {
	const v = VARIANTS[name];
	if (!v) throw new Error(`no variant ${name}: ${Object.keys(VARIANTS).join(", ")}`);
	return v;
});
if (picked.length === 0) throw new Error(`no scenario matched "${opt.scenario}" (--list shows them)`);
const key = process.env.ANTHROPIC_API_KEY;
if (!key) throw new Error("ANTHROPIC_API_KEY is not set (pass it by reference: $(key HAEST_CLAUDE_KEY))");

const samples = Number(opt.samples);
const maxUsd = Number(opt["max-usd"]);
const outDir = resolve(HERE, "results", opt.label);
mkdirSync(outDir, { recursive: true });

// Prices per million tokens, from haest's own catalog.
type Price = { input: number; cachedInput: number; output: number; cacheWrite: number };
const catalog = JSON.parse(readFileSync(resolve(HERE, "../../crates/haest-providers/catalog/models.json"), "utf8"));
function priceOf(model: string): Price {
	for (const g of catalog.groups)
		for (const m of g.models) if (m.spec === `anthropic:${model}` && m.pricing) return m.pricing;
	throw new Error(`no catalog price for anthropic:${model}`);
}
let spent = 0;
function cost(model: string, u: Record<string, number>): number {
	const p = priceOf(model);
	return (
		((u.input_tokens ?? 0) * p.input +
			(u.cache_read_input_tokens ?? 0) * p.cachedInput +
			(u.cache_creation_input_tokens ?? 0) * p.cacheWrite +
			(u.output_tokens ?? 0) * p.output) /
		1e6
	);
}

const isEnd = (b: Block) => b.type === "tool_use" && b.name === "EndTurn";
function classify(blocks: Block[]): { outcome: Outcome; text: string; layout: string; thinking: string } {
	const calls = blocks.filter((b) => b.type === "tool_use");
	const endAnswer = calls.filter(isEnd).map((b) => String((b.input as { answer?: string }).answer ?? ""));
	const text = [...blocks.filter((b) => b.type === "text").map((b) => String(b.text)), ...endAnswer].join("\n").trim();
	const layout = blocks
		.map((b) => (b.type === "tool_use" ? `call:${b.name}` : b.type === "thinking" ? "th" : b.type))
		.join(",");
	const thinking = blocks
		.filter((b) => b.type === "thinking")
		.map((b) => String(b.thinking))
		.join("\n---\n");
	const ends = calls.filter(isEnd).length;
	const outcome: Outcome =
		ends > 0 && calls.length > ends
			? "mixed-end"
			: ends > 0
				? text
					? "answer+end"
					: "bare-end"
				: calls.length > 0
					? "tools"
					: text
						? "text"
						: "empty";
	return { outcome, text, layout, thinking };
}

/** The captured request with this scenario's history, one cache breakpoint at its end. */
function baseRequest(s: Scenario): { req: Request; headers: Record<string, string> } {
	const captured = JSON.parse(readFileSync(resolve(HERE, s.request), "utf8"));
	const { _headers: headers = {}, ...req } = captured;
	const messages = historyBefore(readSession(s.session), s.at);
	if (messages.at(-1)?.role !== "user") throw new Error(`${s.name}: message ${s.at} does not follow a user message`);
	for (const m of messages) for (const b of m.content) delete b.cache_control;
	return { req: { ...req, messages, model: opt.model ?? s.model ?? req.model }, headers };
}

function finalize(req: Request): Request {
	const r = structuredClone(req);
	r.max_tokens = Number(opt["max-tokens"]);
	r.stream = false;
	if (!opt["hide-thinking"]) r.thinking = { type: "adaptive", display: "summarized" };
	const last = r.messages.at(-1)?.content.filter((b) => !String(b.type).includes("thinking")).at(-1);
	if (last) last.cache_control = { type: "ephemeral" };
	return r;
}

async function call(req: Request, headers: Record<string, string>): Promise<{ content: Block[]; usage: Record<string, number>; stop: string }> {
	for (let attempt = 0; ; attempt++) {
		const res = await fetch("https://api.anthropic.com/v1/messages", {
			method: "POST",
			headers: {
				"content-type": "application/json",
				"anthropic-version": headers["anthropic-version"] ?? "2023-06-01",
				...(headers["anthropic-beta"] ? { "anthropic-beta": headers["anthropic-beta"] } : {}),
				"x-api-key": key as string,
			},
			body: JSON.stringify(req),
		});
		const body = await res.json();
		if (res.ok) return { content: body.content, usage: body.usage, stop: body.stop_reason };
		if ((res.status === 429 || res.status >= 500) && attempt < 4) {
			await Bun.sleep(2000 * 2 ** attempt);
			continue;
		}
		throw new Error(`HTTP ${res.status}: ${JSON.stringify(body).slice(0, 600)}`);
	}
}

type Row = {
	scenario: string;
	variant: string;
	sample: number;
	steps: { outcome: Outcome; layout: string; text: string; thinking: string; usd: number; usage: Record<string, number> }[];
	final: Outcome;
	bad: boolean;
	usd: number;
};

async function sample(s: Scenario, v: Variant, base: Request, headers: Record<string, string>, i: number): Promise<Row> {
	let req = finalize(v.apply(base));
	const steps: Row["steps"] = [];
	for (let step = 0; step < (v.maxSteps ?? 1); step++) {
		if (spent > maxUsd) throw new Error(`budget spent: $${spent.toFixed(2)} > --max-usd ${maxUsd}`);
		const reply = await call(req, headers);
		const usd = cost(req.model, reply.usage);
		spent += usd;
		await Bun.write(join(outDir, s.name, `${v.name}-${i}-s${step}.json`), JSON.stringify(reply, null, 2));
		const c = classify(reply.content);
		steps.push({ ...c, usd, usage: reply.usage });
		const followUp = v.policy?.(reply.content);
		if (!followUp) break;
		req = structuredClone(req);
		for (const m of req.messages) for (const b of m.content) delete b.cache_control;
		req.messages.push({ role: "assistant", content: reply.content }, { role: "user", content: followUp });
		req = finalize(req);
	}
	const final = steps.at(-1)?.outcome ?? "empty";
	return {
		scenario: s.name,
		variant: v.name,
		sample: i,
		steps,
		final,
		bad: s.bad.includes(final),
		usd: steps.reduce((a, b) => a + b.usd, 0),
	};
}

async function pool<T>(jobs: (() => Promise<T>)[], n: number): Promise<T[]> {
	const out: T[] = [];
	let next = 0;
	await Promise.all(
		Array.from({ length: Math.min(n, jobs.length) }, async () => {
			while (next < jobs.length) out.push(await jobs[next++]());
		}),
	);
	return out;
}

const rows: Row[] = [];
const rowsFile = Bun.file(join(outDir, "rows.jsonl"));
const lines: string[] = [];
for (const s of picked) {
	const { req: base, headers } = baseRequest(s);
	const recorded = recordedAt(readSession(s.session), s.at);
	console.log(`\n# ${s.name} (at ${s.at}, ${base.model}): ${s.issue}`);
	if (recorded?.role === "assistant")
		console.log(`  recorded: ${recorded.content.map((p) => (p.type === "tool_call" ? `call:${p.name}` : p.type === "thinking" ? "th" : p.type)).join(",")}`);
	for (const v of variants) {
		// The first sample writes the prefix cache; the rest read it.
		const first = await sample(s, v, base, headers, 0);
		const rest = await pool(
			Array.from({ length: samples - 1 }, (_, k) => () => sample(s, v, base, headers, k + 1)),
			Number(opt.concurrency),
		);
		for (const r of [first, ...rest]) {
			rows.push(r);
			lines.push(JSON.stringify(r));
			const last = r.steps.at(-1);
			const trail = r.steps.map((st) => st.outcome).join(" -> ");
			console.log(`  ${v.name.padEnd(13)} #${r.sample} ${r.bad ? "BAD " : "ok  "} ${trail.padEnd(26)} [${last?.layout}] $${r.usd.toFixed(4)}  ${JSON.stringify(last?.text.slice(0, 90) ?? "")}`);
		}
	}
}
await Bun.write(rowsFile, `${lines.join("\n")}\n`);

console.log("\n| scenario | variant | bad | outcomes | $ |\n|---|---|---|---|---|");
for (const s of picked)
	for (const v of variants) {
		const rs = rows.filter((r) => r.scenario === s.name && r.variant === v.name);
		const counts: Record<string, number> = {};
		for (const r of rs) counts[r.final] = (counts[r.final] ?? 0) + 1;
		const usd = rs.reduce((a, r) => a + r.usd, 0);
		console.log(
			`| ${s.name} | ${v.name} | ${rs.filter((r) => r.bad).length}/${rs.length} | ${Object.entries(counts)
				.map(([k, n]) => `${k} ${n}`)
				.join(", ")} | ${usd.toFixed(3)} |`,
		);
	}
console.log(`\ntotal $${spent.toFixed(3)}; rows and raw replies in ${outDir}`);
