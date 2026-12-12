// Replay a real session's decision point against one or more models, under
// variants of the request and the loop, and count what each model does. One
// API call per sample (plus a policy's follow-ups), the shared prefix cached:
// a question about model behavior costs cents, not a full agent run.
//
//   ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" OPENROUTER_API_KEY="$(key OPENROUTER_API_KEY)" \
//   bun evals/replay/run.ts --scenario cosmic-why-refuse --variants asis,implicit \
//     --models anthropic:claude-sonnet-5-5,openrouter:openai/gpt-6.2-sol --samples 4 --judge
//
// See README.md for scenarios, variants and how a turn is scored (score.ts).

import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { call, judgePromise, stripThinking, type Target, target } from "./providers.ts";
import { classify, isBad, type Row, type Step, turnOf } from "./score.ts";
import { type Block, historyBefore, lastUserText, readSession, recordedAt, recordedBlocks, type Session, writersBefore } from "./session.ts";
import { type Context, mapSystem, priorBareEnds, type Request, VARIANTS, type Variant } from "./variants.ts";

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
	/** Anything a reader of this scenario's numbers must know (how the fixture differs from what was sent). */
	note?: string;
	/** The model to replay on when --models is not given: `anthropic:<id>` or `openrouter:<slug>`. */
	model?: string;
};

const HERE = import.meta.dir;
const { values: opt } = parseArgs({
	options: {
		scenario: { type: "string", default: "" },
		variants: { type: "string", default: "asis" },
		models: { type: "string" },
		samples: { type: "string", default: "3" },
		judge: { type: "boolean", default: false },
		"hide-thinking": { type: "boolean", default: false },
		"max-tokens": { type: "string", default: "8000" },
		"max-usd": { type: "string", default: "5" },
		concurrency: { type: "string", default: "4" },
		label: { type: "string", default: new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19) },
		list: { type: "boolean", default: false },
		rebuild: { type: "boolean", default: false },
		/** Reasoning effort for the OpenCode routes (the session's own, e.g. xhigh). */
		effort: { type: "string" },
	},
});

const scenarios: Scenario[] = readdirSync(join(HERE, "scenarios"))
	.filter((f) => f.endsWith(".json"))
	.map((f) => JSON.parse(readFileSync(join(HERE, "scenarios", f), "utf8")));
if (opt.list) {
	for (const s of scenarios) {
		const bare = priorBareEnds(historyBefore(readSession(s.session), s.at));
		console.log(`${s.name.padEnd(28)} at ${s.at}, ${bare} bare EndTurn(s) before it: ${s.issue}`);
	}
	for (const v of Object.values(VARIANTS)) console.log(`variant ${v.name.padEnd(26)} ${v.about}`);
	process.exit(0);
}
const picked = opt.scenario === "all" ? scenarios : scenarios.filter((s) => opt.scenario.split(",").includes(s.name));
if (picked.length === 0) throw new Error(`no scenario matched "${opt.scenario}" (--list shows them)`);
const variants: Variant[] = opt.variants.split(",").map((name) => {
	const v = VARIANTS[name];
	if (!v) throw new Error(`no variant ${name}: ${Object.keys(VARIANTS).join(", ")}`);
	return v;
});

const samples = Number(opt.samples);
const maxUsd = Number(opt["max-usd"]);
const outDir = resolve(HERE, "results", opt.label);
mkdirSync(outDir, { recursive: true });
let spent = 0;

type Base = { req: Request; headers: Record<string, string>; ctx: Context; ask: string };

/** Each session file read once per run; historyBefore builds new message lists from it every time. */
const sessions = new Map<string, Session>();
const sessionOf = (path: string) => sessions.get(path) ?? sessions.set(path, readSession(path)).get(path)!;

/** The captured request with this scenario's history for model `t`, its context and the user's ask. */
function baseFor(s: Scenario, t: Target): Base {
	const captured = JSON.parse(readFileSync(resolve(HERE, s.request), "utf8"));
	const { _headers: headers = {}, ...req } = captured;
	const session = sessionOf(s.session);
	let messages = historyBefore(session, s.at);
	let recorded = recordedBlocks(session, s.at);
	if (messages.at(-1)?.role !== "user") throw new Error(`${s.name}: message ${s.at} does not follow a user message`);
	// Thinking signatures verify only for the model that wrote them: keep it only when every writer is `t`.
	const writers = writersBefore(session, s.at);
	if (t.provider !== "anthropic" || writers.size !== 1 || !writers.has(`anthropic:${t.model}`)) {
		messages = stripThinking(messages);
		recorded = recorded?.filter((b) => !String(b.type).includes("thinking"));
	}
	for (const m of messages) for (const b of m.content) delete b.cache_control;
	return { req: { ...req, messages }, headers, ctx: { recorded }, ask: lastUserText(messages) };
}

const spec = (t: Target) => `${t.provider}:${t.model}`;
const slug = (t: Target) => spec(t).replace(/[/:]/g, "_");

function finalize(req: Request, t: Target): Request {
	const r = structuredClone(req);
	r.max_tokens = Number(opt["max-tokens"]);
	r.stream = false;
	// The fixture names the model it was captured with; the model replying is told its own name.
	mapSystem(r, (text) => text.replace(/^- Model: .*$/m, `- Model: ${spec(t)}`));
	if (t.provider === "anthropic" && !opt["hide-thinking"]) r.thinking = { type: "adaptive", display: "summarized" };
	if (t.provider.startsWith("opencode") && opt.effort) r.effort = opt.effort;
	// Only the Responses route carries a message phase; the other APIs refuse an unknown block field.
	if (t.provider !== "opencode-responses") for (const m of r.messages) for (const b of m.content) delete b.phase;
	const last = r.messages.at(-1)?.content.filter((b) => !String(b.type).includes("thinking")).at(-1);
	if (last) last.cache_control = { type: "ephemeral" };
	return r;
}

const rows: Row[] = [];
const rowsFile = join(outDir, "rows.jsonl");
// Rows are only appended: a second run under one label would count twice.
if (existsSync(rowsFile)) throw new Error(`${rowsFile} exists: pick a new --label`);
/** Each row lands as its sample ends, so a run stopped early keeps what it bought. */
const keep = (r: Row) => {
	rows.push(r);
	appendFileSync(rowsFile, `${JSON.stringify(r)}\n`);
};

/** Score a sample's steps as one turn, judge what the user saw (with --judge), and keep the row. */
async function finish(s: Scenario, t: Target, v: Variant, i: number, steps: Step[], ask: string, error?: string): Promise<Row> {
	const { turn, seen } = turnOf(steps);
	let usd = steps.reduce((a, b) => a + b.usd, 0);
	let promise: Row["promise"];
	if (opt.judge && !error && turn === "ended") {
		try {
			const j = await judgePromise(ask, seen);
			spent += j.usd;
			usd += j.usd;
			promise = { promise: j.promise, quote: j.quote };
		} catch (e) {
			promise = { promise: null, quote: `judge failed: ${(e as Error).message.slice(0, 200)}` };
		}
	}
	const row: Row = {
		scenario: s.name,
		model: spec(t),
		variant: v.name,
		sample: i,
		steps,
		final: steps.at(-1)?.outcome ?? "empty",
		turn,
		promise,
		bad: !error && isBad(turn, promise),
		usd,
		...(error ? { error } : {}),
	};
	keep(row);
	return row;
}

class BudgetSpent extends Error {}

/** One reply scored; under a quiet variant a later reply that calls nothing is the hidden reply to the nudge. */
function stepOf(v: Variant, n: number, content: Block[], stop: string | undefined, usd: number): Step {
	const s: Step = { ...classify(content, stop), usd };
	if (v.quiet && n > 0 && (s.outcome === "text" || s.outcome === "empty")) s.hidden = true;
	return s;
}

async function sample(s: Scenario, t: Target, v: Variant, base: Base, i: number): Promise<Row> {
	let req = finalize(v.apply(base.req, base.ctx), t);
	const steps: Step[] = [];
	try {
		for (let step = 0; step < (v.maxSteps ?? 1); step++) {
			if (spent > maxUsd) throw new BudgetSpent(`budget spent: $${spent.toFixed(2)} > --max-usd ${maxUsd}`);
			const reply = await call(t, req, base.headers);
			spent += reply.usd;
			await Bun.write(join(outDir, s.name, slug(t), `${v.name}-${i}-s${step}.json`), JSON.stringify({ model: spec(t), ...reply }, null, 2));
			steps.push(stepOf(v, step, reply.content, reply.stop, reply.usd));
			const followUp = v.policy?.(reply.content, reply.stop);
			if (!followUp) break;
			req = structuredClone(req);
			for (const m of req.messages) for (const b of m.content) delete b.cache_control;
			// An empty follow-up samples again with nothing added after the reply (T135's continue-on-commentary).
			req.messages.push({ role: "assistant", content: reply.content });
			if (followUp.length) req.messages.push({ role: "user", content: followUp });
			req = finalize(req, t);
		}
	} catch (e) {
		if (!(e instanceof BudgetSpent)) return finish(s, t, v, i, steps, base.ask, (e as Error).message.slice(0, 300));
		// Steps already paid for are kept before the run stops.
		if (steps.length) await finish(s, t, v, i, steps, base.ask, e.message);
		throw e;
	}
	return finish(s, t, v, i, steps, base.ask);
}

/** Run `jobs` `n` at a time. The first error stops new jobs from starting and is rethrown. */
async function pool<T>(jobs: (() => Promise<T>)[], n: number): Promise<T[]> {
	const out: T[] = [];
	let next = 0;
	let failed: unknown;
	await Promise.all(
		Array.from({ length: Math.min(n, jobs.length) }, async () => {
			while (next < jobs.length && failed === undefined) {
				try {
					out.push(await jobs[next++]());
				} catch (e) {
					failed ??= e;
				}
			}
		}),
	);
	if (failed !== undefined) throw failed;
	return out;
}

// --rebuild: rows from the raw replies a run already saved (one stopped before
// it wrote them), judged again; no model is called but the judge.
if (opt.rebuild) {
	for (const s of picked) {
		const dir = join(outDir, s.name);
		if (!existsSync(dir)) continue;
		for (const slugDir of readdirSync(dir)) {
			const files = readdirSync(join(dir, slugDir));
			const read = (f: string) => JSON.parse(readFileSync(join(dir, slugDir, f), "utf8"));
			// Raw replies name their model; a slug is only a guess (its "_" may have been a "/" or a ":").
			const named = files.length ? read(files[0]).model : undefined;
			const t = target(named ?? slugDir.replace(/^(anthropic|openrouter)_/, "$1:").replace(/_/g, "/"));
			const base = baseFor(s, t);
			for (const id of new Set(files.map((f) => f.replace(/-s\d+\.json$/, "")))) {
				const [, vname, i] = id.match(/^(.*)-(\d+)$/) ?? [];
				const v = VARIANTS[vname];
				if (!v) continue;
				const replies = files
					.filter((f) => f.startsWith(`${id}-s`))
					.sort()
					.map(read);
				// A sample cut mid-chain ends on a reply the policy would have answered: skip it.
				const last = replies.at(-1);
				if (!last || (replies.length < (v.maxSteps ?? 1) && v.policy?.(last.content, last.stop))) continue;
				const steps = replies.map((r, n: number): Step => stepOf(v, n, r.content, r.stop, Number(r.usd ?? 0)));
				await finish(s, t, v, Number(i), steps, base.ask);
			}
		}
	}
	console.log(`rebuilt ${rows.length} rows into ${rowsFile}`);
	process.exit(0);
}

const trail = (r: Row) =>
	r.steps.map((st) => st.outcome).join(" -> ") + (r.promise?.promise ? " +PROMISE" : r.promise?.promise === null ? " +UNJUDGED" : "");

for (const s of picked) {
	const recorded = recordedAt(sessionOf(s.session), s.at);
	const models = (opt.models ?? s.model ?? `anthropic:${JSON.parse(readFileSync(resolve(HERE, s.request), "utf8")).model}`)
		.split(",")
		.map(target);
	console.log(`\n# ${s.name} (at ${s.at}): ${s.issue}`);
	if (s.note) console.log(`  note: ${s.note}`);
	if (recorded?.role === "assistant")
		console.log(`  recorded: ${recorded.content.map((p) => (p.type === "tool_call" ? `call:${p.name}` : p.type === "thinking" ? "th" : p.type)).join(",")}`);
	for (const t of models) {
		const base = baseFor(s, t);
		for (const v of variants) {
			try {
				v.apply(base.req, base.ctx);
			} catch (e) {
				console.log(`  ${spec(t)} ${v.name}: skipped, ${(e as Error).message}`);
				continue;
			}
			let done: Row[];
			try {
				// The first sample writes the prefix cache; the rest read it.
				const first = await sample(s, t, v, base, 0);
				const rest = await pool(
					Array.from({ length: samples - 1 }, (_, k) => () => sample(s, t, v, base, k + 1)),
					Number(opt.concurrency),
				);
				done = [first, ...rest];
			} catch (e) {
				// Only a spent budget stops the run; sample() turns every other error into a row.
				console.log(`  ${spec(t)} ${v.name}: ${(e as Error).message.slice(0, 300)}`);
				if (e instanceof BudgetSpent) break;
				continue;
			}
			for (const r of done) {
				const last = r.steps.at(-1);
				console.log(
					`  ${spec(t).padEnd(36)} ${v.name.padEnd(22)} #${r.sample} ${r.error ? "ERR " : r.bad ? "BAD " : "ok  "} ${trail(r).padEnd(30)} [${last?.layout}] $${r.usd.toFixed(4)}  ${JSON.stringify(r.error ?? last?.text.slice(0, 80) ?? "")}`,
				);
			}
		}
	}
}
console.log("\nTotals by model and variant: bun report.ts", opt.label);
console.log(`total $${spent.toFixed(3)}; rows and raw replies in ${outDir}`);
