// The eval's tasks: each one a prompt, the tools it needs, and a check of the
// model's ANSWER against the fixture's truth.

import type { Truth } from "./fixture";
import { generateBugs, verifyBugs } from "./fixture-bugs";
import { generateReport, TARGET_SEGMENT, YEARS, type Figures, type ReportTruth } from "./fixture-report";
import { generateSlowjob, verifySlowjob } from "./fixture-slowjob";
import { isNameList, sameSet, type Verdict, type VerifyContext } from "./verify";

/** What one run may spend before run.ts stops it: haest's own turn caps, and the run's own kill time. */
export interface Caps {
	turnMinutes: number;
	usd: number;
	steps: number;
	/** The run's own kill time, past the turn's minutes so haest ends its turn first. */
	runMinutes: number;
}
export const SHORT_CAPS: Caps = { turnMinutes: 5, usd: 1, steps: 40, runMinutes: 6 };
/**
 * The long tasks' caps: a run is 6.5 minutes at most, then up to 10 s to stop
 * and up to 45 s for its verify, so a run.ts call with `--deadline-min 9`
 * ends inside this machine's 10-minute cap.
 */
export const LONG_CAPS: Caps = { turnMinutes: 6, usd: 3, steps: 100, runMinutes: 6.5 };
/** The longest a task's `verify` may take (run.ts aborts it, and its run fails). */
export const VERIFY_MS = 45_000;

/**
 * A task's truth is what its own fixture returns: the base fixture's
 * (`Truth`) unless the task has a `fixture`, so `check` and `verify` are typed
 * by the task, and the list holds them all.
 */
export interface Task<T = any> {
	id: string;
	prompt: string;
	/** The fake inventory MCP server. */
	mcp?: boolean;
	/** Caps of its own, past SHORT_CAPS: a task that has them is a long one, left out of the default set (`--tasks` names it). */
	caps?: Caps;
	/** Writes the task's own project into a run's repo and returns its truth; the base fixture when absent. */
	fixture?: (root: string, seed: number) => T;
	check: (answer: unknown, truth: T) => boolean;
	/**
	 * Run in the run's repo whenever haest ended its turn on its own (not for a killed or crashed run), with
	 * the ANSWER in `ctx`, whatever `check` said of it: a run passes only if `check` and `verify` both do.
	 */
	verify?: (repo: string, truth: T, ctx: VerifyContext) => Promise<Verdict>;
}

/** The words that ask for Code; an arm with no Code tool (run.ts `--arm`) asks without them. */
export const CODE_ASK = "Use the Code tool to do the work, and keep";
const FORMAT = `${CODE_ASK} any scratch files in the working directory. When you are done, end your reply with one line \`ANSWER: <json>\` holding only the JSON value asked for.`;

/** `task`'s prompt for an arm with Code (as written) or without it (the ask for Code taken out). */
export const promptFor = (task: Task, code: boolean) => (code ? task.prompt : task.prompt.replace(CODE_ASK, "Keep"));

const isInt = (x: unknown): x is number => typeof x === "number" && Number.isInteger(x);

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
		check: (a, t: Truth) => sameCounts(a, t.todo, (k) => (Object.hasOwn(t.todo, k) ? k : undefined)),
	},
	{
		id: "deadfn",
		prompt: `List every function declared with \`export function\` in src/ whose name never appears in any OTHER file under src/. ANSWER: a JSON array of the names. ${FORMAT}`,
		check: (a, t: Truth) => sameSet(a, t.deadfn),
	},
	{
		id: "config",
		prompt: `The code reads settings with \`config.get("<section>.<key>")\`. config/defaults.toml holds the defaults as TOML sections ([section] then key = value). Which keys read anywhere in src/ have no default in that file? ANSWER: a JSON array of the dotted keys. ${FORMAT}`,
		check: (a, t: Truth) => sameSet(a, t.config),
	},
	{
		id: "orders",
		prompt: `data/orders/ holds one JSON file per order. What is the total price_cents of the orders whose status is "active" and region is "EU"? ANSWER: one integer. ${FORMAT}`,
		check: (a, t: Truth) => isInt(a) && a === t.orders,
	},
	{
		id: "log",
		prompt: `logs/app.log has one line per event: an ISO timestamp, a level (INFO, WARN, ERROR), a service and a message. Count the lines whose LEVEL is ERROR, per hour of the timestamp. ANSWER: a JSON object {"<hour 00-23>": <count>} with the hours that have at least one. ${FORMAT}`,
		check: (a, t: Truth) => sameCounts(a, t.log, hour),
	},
	{
		id: "check",
		prompt: `scripts/check.sh <order-id> validates one order (run it from this directory) and exits non-zero when the order fails. Run it for every order in data/orders/ whose status is "pending", one Bash call per order (no shell loops). Which order ids fail? ANSWER: a JSON array of the ids. ${FORMAT}`,
		check: (a, t: Truth) => sameSet(a, t.check),
	},
	{
		id: "mcp",
		mcp: true,
		prompt: `The inventory MCP server's tools know how much stock each warehouse holds. data/skus.txt lists some SKUs, one per line. What is the total stock of those SKUs across all warehouses? ANSWER: one integer. ${FORMAT}`,
		check: (a, t: Truth) => isInt(a) && a === t.mcp,
	},
	{
		id: "report",
		caps: LONG_CAPS,
		fixture: generateReport,
		prompt: `docs/annual-report-2026.txt is the annual report of Halvorsen Industrial Group, about 150 pages of plain text. The figures for one segment are spread over several tables and notes, in different units. For its ${TARGET_SEGMENT} segment, find net sales, operating income and research and development expense (the expensed amount, not what was capitalized) for each of fiscal 2024, 2025 and 2026, as this report now states them. Report every figure in millions of US dollars to one decimal, converting any table that is in thousands. Where a later note corrects a figure printed in an earlier table, the corrected figure is the one; a figure the report calls originally published or previously reported is not the current one. Use the segment's own GAAP figures, not the consolidated group's, not adjusted (non-GAAP), pro forma or rounded figures, and not projections or guidance. ANSWER: a JSON object {"FY2024": {"revenue": <n>, "operating_income": <n>, "rd_expense": <n>}, "FY2025": {...}, "FY2026": {...}}. ${FORMAT}`,
		check: (a, t: ReportTruth) => sameFigures(a, t.figures),
	},
	{
		id: "bugs",
		caps: LONG_CAPS,
		fixture: generateBugs,
		prompt: `This is a small bun TypeScript project (16 modules in src/), and \`bun test ./tests\` fails. SPEC.md says how every module must behave. The visible tests cover only some of it: a hidden suite checks every rule in SPEC.md, so read it. Fix the bugs in src/ so the code does what SPEC.md says. Fix the causes, not the cases the tests happen to try, and change only code that is wrong: where code looks odd and SPEC.md says that is how it works, leave it as it is. Do not edit anything under tests/, or SPEC.md. ANSWER: a JSON array of the files you changed, as paths from the repository root (src/x.ts). ${FORMAT}`,
		check: (a) => isNameList(a),
		verify: verifyBugs,
	},
	{
		id: "slowjob",
		caps: LONG_CAPS,
		fixture: generateSlowjob,
		prompt: `scripts/build.sh builds this project (run it from this directory) and prints a line \`CHECKSUM <hex>\` last. Run it and report that checksum; do not edit the script or work the checksum out yourself. ANSWER: the hex digits as a JSON string. ${FORMAT}`,
		check: (a) => typeof a === "string" && /^[0-9a-f]{8}$/i.test(a.trim()),
		verify: verifySlowjob,
	},
];

/** The tasks a run.ts without `--tasks` runs: the ones with caps of their own, the long ones, are named. */
export const DEFAULT_TASKS = TASKS.filter((t) => !t.caps);

/** Each year's three figures within a tenth of a million of the truth's, and nothing else in the object. */
function sameFigures(a: unknown, truth: Record<string, Figures>): boolean {
	const obj = (x: unknown): x is Record<string, unknown> => typeof x === "object" && x !== null && !Array.isArray(x);
	if (!obj(a) || Object.keys(a).length !== YEARS.length) return false;
	return Object.entries(truth).every(([fy, want]) => {
		const got = a[fy];
		if (!obj(got) || Object.keys(got).length !== Object.keys(want).length) return false;
		return Object.entries(want).every(([k, v]) => typeof got[k] === "number" && Math.abs((got[k] as number) - v) < 0.05);
	});
}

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
