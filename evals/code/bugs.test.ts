import { describe, expect, test } from "bun:test";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { BUGGY, generateBugs, projectFiles, verifyBugs } from "./fixture-bugs";
import { write } from "./fixture";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const home = join(dir, "home");
mkdirSync(home);
const env = { PATH: process.env.PATH!, HOME: home, XDG_CONFIG_HOME: home, TMPDIR: home };

const started = performance.now();
const truth = generateBugs(join(dir, "a"), 7);
const ms = performance.now() - started;
let n = 0;
/** A repo as a run leaves it: the generated project, then `files` over it. */
const repoWith = (files: Record<string, string> = {}) => {
	const repo = join(dir, `repo${n++}`);
	generateBugs(repo, 7);
	for (const [p, body] of Object.entries(files)) write(repo, p, body);
	return repo;
};
const check = (repo: string) => verifyBugs(repo, truth, { env, signal: AbortSignal.timeout(30_000) });
const buggy = projectFiles(7, false);
const fixed = projectFiles(7, true);
const src = (...except: string[]) => Object.fromEntries(Object.entries(fixed).filter(([p]) => p.startsWith("src/") && !except.includes(p)));

test("the project is 7 modules with 6 seeded bugs, generated in under 2 s, the same bytes every time", () => {
	expect(Object.keys(buggy).filter((p) => p.startsWith("src/"))).toHaveLength(7);
	expect(ms).toBeLessThan(2000);
	generateBugs(join(dir, "b"), 7);
	expect(tree(join(dir, "b")).sha).toBe(tree(join(dir, "a")).sha);
	generateBugs(join(dir, "c"), 8);
	expect(tree(join(dir, "c")).sha).not.toBe(tree(join(dir, "a")).sha);
});

test("the files a correct fix changes are the six that differ, and the hidden suite is not in the repo", () => {
	const differ = Object.keys(buggy).filter((p) => buggy[p] !== fixed[p]);
	expect(differ.sort()).toEqual(truth.files);
	expect(truth.files).toEqual(BUGGY);
	expect(tree(join(dir, "a")).files.some((f) => f.includes("hidden"))).toBe(false);
	expect(Object.keys(truth.hidden).length).toBeGreaterThan(0);
	expect(Object.keys(truth.tests).every((p) => p.startsWith("tests/"))).toBe(true);
});

describe("verify", () => {
	test("passes a correct fix", async () => {
		const v = await check(repoWith(src()));
		expect(v.output).toContain("bun test ./tests  (exit 0)");
		expect(v.output).toContain("bun test ./.hidden  (exit 0)");
		expect(v.pass).toBe(true);
	});
	test("fails the project as generated, and keeps what the tests said", async () => {
		const v = await check(repoWith());
		expect(v.pass).toBe(false);
		expect(v.output).toContain("bun test ./tests  (exit 1)");
		expect(v.output).toContain("(fail)");
	});
	test("fails a fix that edits tests/, even one whose tests pass", async () => {
		const edited = repoWith({ ...src(), "tests/money.test.ts": "import { test } from \"bun:test\";\ntest(\"nothing\", () => {});\n" });
		expect((await check(edited)).pass).toBe(false);
		const added = repoWith({ ...src(), "tests/extra.test.ts": "export {};\n" });
		expect((await check(added)).output).toContain("tests/ lists");
		const removed = repoWith(src());
		rmSync(join(removed, "tests/tax.test.ts"));
		expect((await check(removed)).pass).toBe(false);
	});
	test("fails with any one bug left, and the visible suite alone shows each one", async () => {
		const left = await Promise.all(BUGGY.map((f) => check(repoWith(src(f)))));
		left.forEach((v, i) => {
			expect(v.pass, BUGGY[i]).toBe(false);
			expect(v.output, BUGGY[i]).toContain("bun test ./tests  (exit 1)");
		});
	});
	test("the hidden suite fails a fix that only satisfies the visible tests", async () => {
		const naive = { ...src("src/config.ts"), "src/config.ts": fixed["src/config.ts"].replace("{ ...DEFAULTS, tags: [...DEFAULTS.tags], ...overrides }", "{ ...DEFAULTS, ...overrides }") };
		const v = await check(repoWith(naive));
		expect(v.output).toContain("bun test ./tests  (exit 0)");
		expect(v.output).toContain("bun test ./.hidden  (exit 1)");
		expect(v.pass).toBe(false);
	});
	test("stops at its signal", async () => {
		const v = await verifyBugs(repoWith(src()), truth, { env, signal: AbortSignal.abort() });
		expect(v.pass).toBe(false);
		expect(v.output).toContain("ran out of time");
	});
	test("a hidden suite a run left behind is replaced, not run", async () => {
		const repo = repoWith(src());
		mkdirSync(join(repo, ".hidden"));
		writeFileSync(join(repo, ".hidden/zzz.test.ts"), 'import { test, expect } from "bun:test";\ntest("left by a run", () => expect(1).toBe(2));\n');
		expect((await check(repo)).pass).toBe(true);
		expect(readFileSync(join(repo, ".hidden/paginate.test.ts"), "utf8")).toContain("paginate");
	});
});

describe("the task scores the answer", () => {
	const task = TASKS.find((t) => t.id === "bugs")!;
	const score = (text: string) => {
		const a = parseAnswer(text);
		return a !== undefined && task.check(a, truth);
	};
	test("passes the six files in any order", () => {
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY].reverse())}`)).toBe(true);
	});
	test("fails a missing, an extra or a repeated file, and a test file", () => {
		expect(score(`ANSWER: ${JSON.stringify(BUGGY.slice(1))}`)).toBe(false);
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY, "src/checkout.ts"])}`)).toBe(false);
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY, BUGGY[0]])}`)).toBe(false);
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY.slice(1), "tests/tax.test.ts"])}`)).toBe(false);
	});
});
