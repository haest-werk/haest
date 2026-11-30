// The eval's tasks: each one a prompt, the tools it needs, and a check of the
// model's ANSWER against the fixture's truth.

import type { Truth } from "./fixture";

export interface Task {
	id: keyof Truth;
	prompt: string;
	/** Bash callable from Code (`code_tools`). */
	bash?: boolean;
	/** The fake inventory MCP server. */
	mcp?: boolean;
	check: (answer: unknown, truth: Truth) => boolean;
}

const FORMAT =
	"Use the Code tool to do the work. When you are done, end your reply with one line `ANSWER: <json>` holding only the JSON value asked for.";

const sameSet = (a: unknown, b: string[]) =>
	Array.isArray(a) && a.length === b.length && [...a].map(String).sort().every((x, i) => x === [...b].sort()[i]);

const sameCounts = (a: unknown, b: Record<string, number>, key = (k: string) => k) => {
	if (typeof a !== "object" || a === null || Array.isArray(a)) return false;
	const norm = (o: Record<string, unknown>) =>
		Object.fromEntries(Object.entries(o).filter(([, v]) => Number(v) !== 0).map(([k, v]) => [key(k), Number(v)]));
	const x = norm(a as Record<string, unknown>);
	const y = norm(b);
	const keys = new Set([...Object.keys(x), ...Object.keys(y)]);
	return [...keys].every((k) => x[k] === y[k]);
};

export const TASKS: Task[] = [
	{
		id: "todo",
		prompt: `Count the TODO comments in src/: lines whose first non-blank characters are \`// TODO\`. Give the count per directory directly under src/ (api, db, jobs, ui, util), as a JSON object {"<dir>": <count>}. ${FORMAT}`,
		check: (a, t) => sameCounts(a, t.todo),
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
		check: (a, t) => Number(a) === t.orders,
	},
	{
		id: "log",
		prompt: `logs/app.log has one line per event: an ISO timestamp, a level (INFO, WARN, ERROR), a service and a message. Count the lines whose LEVEL is ERROR, per hour of the timestamp. ANSWER: a JSON object {"<hour 00-23>": <count>} with the hours that have at least one. ${FORMAT}`,
		check: (a, t) => sameCounts(a, t.log, (k) => String(Number(k))),
	},
	{
		id: "check",
		bash: true,
		prompt: `scripts/check.sh <order-id> validates one order (run it from this directory) and exits non-zero when the order fails. Run it for every order in data/orders/ whose status is "pending", one Bash call per order (no shell loops). Which order ids fail? ANSWER: a JSON array of the ids. ${FORMAT}`,
		check: (a, t) => sameSet(a, t.check),
	},
	{
		id: "mcp",
		mcp: true,
		prompt: `The inventory MCP server's tools know how much stock each warehouse holds. data/skus.txt lists some SKUs, one per line. What is the total stock of those SKUs across all warehouses? ANSWER: one integer. ${FORMAT}`,
		check: (a, t) => Number(a) === t.mcp,
	},
];

/** The JSON after the last `ANSWER:` in the final reply, or undefined. */
export function parseAnswer(text: string): unknown {
	const at = text.lastIndexOf("ANSWER:");
	if (at < 0) return undefined;
	let rest = text.slice(at + "ANSWER:".length).trim();
	rest = rest.replace(/^```(?:json)?/i, "").replace(/```\s*$/, "").replace(/^`+|`+$/g, "").trim();
	try {
		return JSON.parse(rest);
	} catch {
		const m = rest.match(/(\{[\s\S]*\}|\[[\s\S]*\]|-?\d+)/);
		if (!m) return undefined;
		try {
			return JSON.parse(m[1]);
		} catch {
			return undefined;
		}
	}
}
