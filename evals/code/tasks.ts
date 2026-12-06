// The eval's tasks: each one a prompt, the tools it needs, and a check of the
// model's ANSWER against the fixture's truth.

import type { Truth } from "./fixture";

export interface Task {
	id: keyof Truth;
	prompt: string;
	/** The fake inventory MCP server. */
	mcp?: boolean;
	check: (answer: unknown, truth: Truth) => boolean;
}

/** The words that ask for Code; an arm with no Code tool (run.ts `--arm`) asks without them. */
export const CODE_ASK = "Use the Code tool to do the work, and keep";
const FORMAT = `${CODE_ASK} any scratch files in the working directory. When you are done, end your reply with one line \`ANSWER: <json>\` holding only the JSON value asked for.`;

/** `task`'s prompt for an arm with Code (as written) or without it (the ask for Code taken out). */
export const promptFor = (task: Task, code: boolean) => (code ? task.prompt : task.prompt.replace(CODE_ASK, "Keep"));

const isInt = (x: unknown): x is number => typeof x === "number" && Number.isInteger(x);

/** An array of distinct strings holding exactly the truth's. */
const sameSet = (a: unknown, b: string[]) =>
	Array.isArray(a) &&
	a.every((x) => typeof x === "string") &&
	new Set(a).size === a.length &&
	a.length === b.length &&
	b.every((x) => a.includes(x));

/**
 * An object of counts: every key names something `norm` knows (no two keys
 * naming the same one), every count a non-negative integer, and each equal to
 * the truth's (0 for one the truth lacks, so a zero may be left out).
 */
const sameCounts = (a: unknown, truth: Record<string, number>, norm: (k: string) => string | undefined) => {
	if (typeof a !== "object" || a === null || Array.isArray(a)) return false;
	const got = new Map<string, number>();
	for (const [k, v] of Object.entries(a)) {
		const key = norm(k);
		if (key === undefined || got.has(key) || !isInt(v) || v < 0) return false;
		got.set(key, v);
	}
	return [...new Set([...got.keys(), ...Object.keys(truth)])].every((k) => (got.get(k) ?? 0) === (truth[k] ?? 0));
};

/** An hour key, `0`-`23` with or without its leading zero, as the truth writes it (`09`). */
const hour = (k: string) => (/^\d{1,2}$/.test(k) && Number(k) < 24 ? k.padStart(2, "0") : undefined);

export const TASKS: Task[] = [
	{
		id: "todo",
		prompt: `Count the TODO comments in src/: lines whose first non-blank characters are \`// TODO\`. Give the count per directory directly under src/ (api, db, jobs, ui, util), as a JSON object {"<dir>": <count>}. ${FORMAT}`,
		check: (a, t) => sameCounts(a, t.todo, (k) => (Object.hasOwn(t.todo, k) ? k : undefined)),
	},
	{
		id: "deadfn",
		prompt: `List every function declared with \`export function\` in src/ whose name never appears in any OTHER file under src/. ANSWER: a JSON array of the names. ${FORMAT}`,
		check: (a, t) => sameSet(a, t.deadfn),
	},
	{
		id: "config",
		prompt: `The code reads settings with \`config.get("<section>.<key>")\`. config/defaults.toml holds the defaults as TOML sections ([section] then key = value). Which keys read anywhere in src/ have no default in that file? ANSWER: a JSON array of the dotted keys. ${FORMAT}`,
		check: (a, t) => sameSet(a, t.config),
	},
	{
		id: "orders",
		prompt: `data/orders/ holds one JSON file per order. What is the total price_cents of the orders whose status is "active" and region is "EU"? ANSWER: one integer. ${FORMAT}`,
		check: (a, t) => isInt(a) && a === t.orders,
	},
	{
		id: "log",
		prompt: `logs/app.log has one line per event: an ISO timestamp, a level (INFO, WARN, ERROR), a service and a message. Count the lines whose LEVEL is ERROR, per hour of the timestamp. ANSWER: a JSON object {"<hour 00-23>": <count>} with the hours that have at least one. ${FORMAT}`,
		check: (a, t) => sameCounts(a, t.log, hour),
	},
	{
		id: "check",
		prompt: `scripts/check.sh <order-id> validates one order (run it from this directory) and exits non-zero when the order fails. Run it for every order in data/orders/ whose status is "pending", one Bash call per order (no shell loops). Which order ids fail? ANSWER: a JSON array of the ids. ${FORMAT}`,
		check: (a, t) => sameSet(a, t.check),
	},
	{
		id: "mcp",
		mcp: true,
		prompt: `The inventory MCP server's tools know how much stock each warehouse holds. data/skus.txt lists some SKUs, one per line. What is the total stock of those SKUs across all warehouses? ANSWER: one integer. ${FORMAT}`,
		check: (a, t) => isInt(a) && a === t.mcp,
	},
];

/**
 * The one JSON value after the last `ANSWER:` in the final reply, or
 * undefined. Markdown around it is fine (`**ANSWER:** 1`, a backtick pair, a
 * ```json fence) and so is text on the lines after it; anything else on its
 * own line (`933,069`, `12 cents`) is not, and neither is an object that
 * repeats a key.
 */
export function parseAnswer(text: string): unknown {
	const at = text.lastIndexOf("ANSWER:");
	if (at < 0) return undefined;
	const lead = /[\s*_`]*(?:json\b)?/iy;
	lead.lastIndex = at + "ANSWER:".length;
	lead.exec(text);
	const read = readJson(text, lead.lastIndex);
	if (!read) return undefined;
	const restOfLine = text.slice(read.end).split("\n", 1)[0];
	return /^[\s*_`.]*$/.test(restOfLine) ? read.value : undefined;
}

const BLANK = /[ \t\r\n]*/y;
const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
const SCALAR = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null/y;

function skip(s: string, i: number): number {
	BLANK.lastIndex = i;
	BLANK.exec(s);
	return BLANK.lastIndex;
}

/** One JSON value at `s[i]` (after blanks) and the index after it; undefined if there is none or an object repeats a key. */
function readJson(s: string, i: number): { value: unknown; end: number } | undefined {
	i = skip(s, i);
	const open = s[i];
	if (open === "[" || open === "{") {
		const close = open === "[" ? "]" : "}";
		const items: unknown[] = [];
		const fields = new Map<string, unknown>();
		i = skip(s, i + 1);
		if (s[i] === close) return { value: open === "[" ? items : {}, end: i + 1 };
		for (;;) {
			if (open === "{") {
				const key = readJson(s, i);
				if (!key || typeof key.value !== "string" || fields.has(key.value)) return undefined;
				i = skip(s, key.end);
				if (s[i] !== ":") return undefined;
				const v = readJson(s, i + 1);
				if (!v) return undefined;
				fields.set(key.value, v.value);
				i = v.end;
			} else {
				const v = readJson(s, i);
				if (!v) return undefined;
				items.push(v.value);
				i = v.end;
			}
			i = skip(s, i);
			if (s[i] === close) return { value: open === "[" ? items : Object.fromEntries(fields), end: i + 1 };
			if (s[i] !== ",") return undefined;
			i++;
		}
	}
	const re = open === '"' ? STRING : SCALAR;
	re.lastIndex = i;
	const m = re.exec(s);
	return m ? { value: JSON.parse(m[0]), end: i + m[0].length } : undefined;
}
