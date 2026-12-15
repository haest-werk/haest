import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { generate } from "./fixture";
import { CODE_ASK, DEFAULT_TASKS, LONG_CAPS, parseAnswer, promptFor, SHORT_CAPS, TASKS, VERIFY_MS } from "./tasks";

test("run.ts hands verify the run's wall time, which slowjob's check needs", () => {
	expect(readFileSync(join(import.meta.dir, "run.ts"), "utf8")).toContain("answer, wallMs })");
});

test("an arm with no Code tool gets every prompt without the ask for Code, and nothing else changed", () => {
	for (const t of TASKS) {
		expect(t.prompt.split(CODE_ASK).length).toBe(2);
		const bare = promptFor(t, false);
		expect(bare).not.toContain("Code tool");
		expect(bare).toContain("ANSWER: <json>");
		expect(promptFor(t, true)).toBe(t.prompt);
	}
});

test("the long tasks are named, not default, and share caps that keep a run.ts call under 10 minutes", () => {
	const long = TASKS.filter((t) => t.caps);
	expect(long.map((t) => t.id)).toEqual(["report", "bugs", "slowjob"]);
	expect(DEFAULT_TASKS.map((t) => t.id)).toEqual(["todo", "deadfn", "config", "orders", "log", "check", "mcp"]);
	for (const t of long) expect(t.caps).toBe(LONG_CAPS);
	for (const t of DEFAULT_TASKS) expect(t.caps).toBeUndefined();
	// A run is killed at runMinutes, its group gets 10 s, then verify gets VERIFY_MS: under 8 minutes in all.
	expect(LONG_CAPS.runMinutes + 10 / 60 + VERIFY_MS / 60_000).toBeLessThan(8);
	expect(LONG_CAPS.turnMinutes).toBeLessThan(LONG_CAPS.runMinutes);
	expect(SHORT_CAPS).toEqual({ turnMinutes: 5, usd: 1, steps: 40, runMinutes: 6 });
	expect(long.filter((t) => t.verify).map((t) => t.id)).toEqual(["bugs", "slowjob"]);
});

test("slowjob's prompt says nothing about how to wait", () => {
	const prompt = TASKS.find((t) => t.id === "slowjob")!.prompt;
	expect(prompt).not.toMatch(/background|timeout|wait|poll|nohup|sleep|long/i);
});

const dir = mkdtempSync(join(tmpdir(), "haest-eval-test-"));
const t = generate(dir, 7);
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const score = (id: string, text: string) => {
	const a = parseAnswer(text);
	return a !== undefined && TASKS.find((x) => x.id === id)!.check(a, t);
};
const j = JSON.stringify;
const mapValues = (o: Record<string, number>, f: (v: number) => unknown) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, f(v)]));

describe("parseAnswer", () => {
	test("reads the value after the last ANSWER:", () => {
		expect(parseAnswer("ANSWER: 1\nno, wait.\nANSWER: 2")).toBe(2);
		expect(parseAnswer("no answer here")).toBeUndefined();
		expect(parseAnswer("Answer: 3")).toBeUndefined();
	});
	test("takes markdown around the value", () => {
		expect(parseAnswer("**ANSWER:** 5")).toBe(5);
		expect(parseAnswer("**ANSWER: 5**")).toBe(5);
		expect(parseAnswer("ANSWER: `[1, 2]`")).toEqual([1, 2]);
		expect(parseAnswer("ANSWER:\n```json\n{\"a\": 1}\n```\nprose after")).toEqual({ a: 1 });
		expect(parseAnswer("ANSWER: 5.")).toBe(5);
	});
	test("ends at the value's closing bracket, whatever follows on later lines", () => {
		expect(parseAnswer('ANSWER: ["a]b", "c"]\n\n(names like run[Mod]All included)')).toEqual(["a]b", "c"]);
		expect(parseAnswer('ANSWER: {"x": "\\"}{", "y": [{}]}\nFormat: {"<dir>": <count>}')).toEqual({ x: '"}{', y: [{}] });
	});
	test("refuses anything else on the value's line", () => {
		expect(parseAnswer("ANSWER: 933,069")).toBeUndefined();
		expect(parseAnswer("ANSWER: 933069 cents")).toBeUndefined();
		expect(parseAnswer("ANSWER: 28 orders, total 933069")).toBeUndefined();
		expect(parseAnswer("ANSWER: [1, 2] or [1, 3]")).toBeUndefined();
	});
	test("refuses what is not one JSON value", () => {
		expect(parseAnswer("ANSWER: 0123")).toBeUndefined();
		expect(parseAnswer("ANSWER: [1, 2,]")).toBeUndefined();
		expect(parseAnswer("ANSWER: {'a': 1}")).toBeUndefined();
		expect(parseAnswer("ANSWER: [1, 2")).toBeUndefined();
		expect(parseAnswer("ANSWER: ")).toBeUndefined();
	});
	test("refuses an object that repeats a key", () => {
		expect(parseAnswer('ANSWER: {"a": 1, "a": 2}')).toBeUndefined();
		expect(parseAnswer('ANSWER: [{"a": 1}, {"a": 2}]')).toEqual([{ a: 1 }, { a: 2 }]);
	});
	test("keeps a __proto__ key as data", () => {
		const a = parseAnswer('ANSWER: {"__proto__": 1}') as object;
		expect(Object.keys(a)).toEqual(["__proto__"]);
		expect(Object.getPrototypeOf(a)).toBe(Object.prototype);
	});
});

describe("integer answers (orders, mcp)", () => {
	test("pass as the number", () => {
		expect(score("orders", `ANSWER: ${t.orders}`)).toBe(true);
		expect(score("mcp", `ANSWER: ${t.mcp}`)).toBe(true);
		expect(score("orders", `**ANSWER:** ${t.orders}`)).toBe(true);
	});
	test("fail as any other shape", () => {
		expect(score("orders", `ANSWER: "${t.orders}"`)).toBe(false);
		expect(score("orders", `ANSWER: [${t.orders}]`)).toBe(false);
		expect(score("orders", `ANSWER: {"total": ${t.orders}}`)).toBe(false);
		expect(score("orders", `ANSWER: ${t.orders}.5`)).toBe(false);
		expect(score("orders", `ANSWER: ${t.orders.toLocaleString("en-US")}`)).toBe(false);
		expect(score("orders", `ANSWER: ${t.orders}\n\n(The ANSWER: line above is in cents.)`)).toBe(false);
	});
});

describe("set answers (deadfn, config, check)", () => {
	test("pass in any order and any markdown", () => {
		expect(score("deadfn", `ANSWER: ${j([...t.deadfn].reverse())}`)).toBe(true);
		expect(score("deadfn", "ANSWER:\n```json\n" + j(t.deadfn) + "\n```\nThese are never referenced.")).toBe(true);
		expect(score("deadfn", `ANSWER: ${j(t.deadfn)}\n\n(wrappers like run[Mod][Dir]All included)`)).toBe(true);
		expect(score("config", `ANSWER: ${j(t.config)}`)).toBe(true);
		expect(score("check", `ANSWER: ${j(t.check)}`)).toBe(true);
	});
	test("fail with a duplicate, a missing or extra name, or a non-string", () => {
		expect(score("deadfn", `ANSWER: ${j([...t.deadfn, t.deadfn[0]])}`)).toBe(false);
		expect(score("deadfn", `ANSWER: ${j(t.deadfn.slice(1))}`)).toBe(false);
		expect(score("deadfn", `ANSWER: ${j([...t.deadfn, "nope"])}`)).toBe(false);
		expect(score("check", `ANSWER: ${j([...t.check.slice(1), 1])}`)).toBe(false);
		expect(score("check", `ANSWER: ${j(t.check.join(","))}`)).toBe(false);
	});
});

describe("count answers (todo, log)", () => {
	const zero = Object.keys(t.todo).find((k) => t.todo[k] === 0);
	const firstHour = Object.keys(t.log).sort()[0];
	test("pass with the right counts", () => {
		expect(score("todo", `ANSWER: ${j(t.todo)}`)).toBe(true);
		expect(score("todo", `ANSWER: ${j(t.todo)}\n\nFormat: {"<dir>": <count>}`)).toBe(true);
		expect(score("log", `ANSWER: ${j(t.log)}`)).toBe(true);
		const unpadded = Object.fromEntries(Object.entries(t.log).map(([k, v]) => [String(Number(k)), v]));
		expect(score("log", `ANSWER: ${j(unpadded)}`)).toBe(true);
		expect(score("log", `ANSWER: ${j({ ...t.log, ...(t.log["23"] ? {} : { "23": 0 }) })}`)).toBe(true);
	});
	test("a zero may be left out, a count may not", () => {
		if (zero) {
			const { [zero]: _, ...rest } = t.todo;
			expect(score("todo", `ANSWER: ${j(rest)}`)).toBe(true);
		}
		const { [firstHour]: _, ...rest } = t.log;
		expect(score("log", `ANSWER: ${j(rest)}`)).toBe(false);
	});
	test("fail with counts that are not integers", () => {
		expect(score("todo", `ANSWER: ${j(mapValues(t.todo, String))}`)).toBe(false);
		expect(score("todo", `ANSWER: ${j(mapValues(t.todo, (v) => [v]))}`)).toBe(false);
		expect(score("todo", `ANSWER: ${j({ ...t.todo, lib: null })}`)).toBe(false);
	});
	test("fail with a key the task does not have", () => {
		expect(score("todo", `ANSWER: ${j({ ...t.todo, total: 70 })}`)).toBe(false);
		expect(score("todo", `ANSWER: ${j({ ...t.todo, lib: 0 })}`)).toBe(false);
		expect(score("log", `ANSWER: ${j({ ...t.log, "": 0 })}`)).toBe(false);
		expect(score("log", `ANSWER: ${j({ ...t.log, "24": 0 })}`)).toBe(false);
		expect(score("log", `ANSWER: ${j(Object.fromEntries(Object.entries(t.log).map(([k, v]) => [`${k}:00`, v])))}`)).toBe(false);
	});
	test("fail when two keys name the same hour", () => {
		const n = Number(firstHour);
		expect(score("log", `ANSWER: {"${n}": 999, ${j(t.log).slice(1)}`)).toBe(false);
		expect(score("log", `ANSWER: {"${n}": ${t.log[firstHour]}, ${j(t.log).slice(1)}`)).toBe(false);
	});
});
