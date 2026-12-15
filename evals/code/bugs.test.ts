import { afterEach, describe, expect, test } from "bun:test";
import { AsyncLocalStorage } from "node:async_hooks";
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { BUGGY, generateBugs, PAIR_BUGS, projectFiles, SPEC_BUGS, verifyBugs, VISIBLE_BUGS } from "./fixture-bugs";
import { generateRepo, write } from "./fixture";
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
// The generated repo is made once (three git spawns, 100 ms under load); each test copies it (2 ms).
const template = join(dir, "template");
generateRepo(template, home, 7, generateBugs);

/** What a test gets to do before it must stop: its checks end when it does, or when it times out. */
const lives = new AsyncLocalStorage<AbortController>();
let current: AbortController | undefined;
afterEach(() => current?.abort());
/**
 * A test with its own life and a timeout of its own (`ms`, about 3x what it took under load). When it ends or
 * times out, the checks it still has running are killed and the next ones it would start throw, so a slow test
 * cannot leave work behind that slows or fails the next one.
 */
const scoped = (name: string, body: () => unknown, ms: number) =>
	test(name, () => lives.run((current = new AbortController()), body), ms);
const alive = () => {
	const life = lives.getStore();
	if (life?.signal.aborted) throw new Error("the test has ended");
	return life;
};
/** Timeouts for a test with one check, a few, and the twelve-check one: about 3x the worst time seen under load (see the commit message). */
const ONE = 10_000;
const FEW = 20_000;
const MANY = 40_000;

/** A repo as a run leaves it: the generated project as a git repo, then `files` over it. */
const repoWith = (files: Record<string, string> = {}) => {
	alive();
	const repo = join(dir, `repo${n++}`);
	cpSync(template, repo, { recursive: true });
	for (const [p, body] of Object.entries(files)) write(repo, p, body);
	return repo;
};
/**
 * The check on `repo`, the model having answered `answer` (the twelve files a correct fix changes unless said).
 * If the test has ended meanwhile (it timed out, and was already reported), the rest of its body is parked here
 * for good: no late `expect` fires as an error against the tests that follow.
 */
const check = async (repo: string, answer: unknown = BUGGY, signal?: AbortSignal) => {
	const life = alive();
	const stop = signal ?? AbortSignal.any([...[life?.signal].filter((x) => x !== undefined), AbortSignal.timeout(30_000)]);
	const verdict = await verifyBugs(repo, truth, { env, signal: stop, answer, wallMs: 0 });
	return life?.signal.aborted ? new Promise<never>(() => {}) : verdict;
};
const buggy = projectFiles(7, false);
const fixed = projectFiles(7, true);
/** Every fixed source file except `except`, which stays as generated (buggy): a fix of all the bugs but those. */
const src = (...except: string[]) => Object.fromEntries(Object.entries(fixed).filter(([p]) => p.startsWith("src/") && !except.includes(p)));
/** Only the fixed files in `files`: a fix of just those bugs. */
const only = (...files: string[]) => Object.fromEntries(files.map((f) => [f, fixed[f]]));
/** The config fix that passes the visible tests and shares `tags` with the defaults. */
const shallowConfig = { "src/config.ts": fixed["src/config.ts"].replace("{ ...DEFAULTS, tags: [...DEFAULTS.tags], ...overrides }", "{ ...DEFAULTS, ...overrides }") };
/** `file` of the fixed project with `from` changed to `to`. */
const edited = (file: string, from: string, to: string) => {
	expect(fixed[file]).toContain(from);
	return { [file]: fixed[file].replace(from, to) };
};
const roundLoyalty = () => edited("src/loyalty.ts", "Math.floor(cents / 100)", "Math.round(cents / 100)");
const dropMax = () => edited("src/paginate.ts", "Math.max(1, Math.ceil(total / size))", "Math.ceil(total / size)");
/** `git` as an agent runs it in `repo` (with an identity, which the run's empty HOME lacks). */
const git = (repo: string, ...args: string[]) => {
	const r = Bun.spawnSync(["git", "-c", "user.name=agent", "-c", "user.email=agent@example.com", ...args], { cwd: repo, env: { PATH: process.env.PATH!, HOME: home, GIT_CONFIG_NOSYSTEM: "1" } });
	expect(r.exitCode, args.join(" ")).toBe(0);
};
/** The exit code a `bun test <dir>` in the verdict's output ended with. */
const exit = (v: { output: string }, testDir: string) => v.output.match(new RegExp(`bun test \\./${testDir.replace(".", "\\.")}  \\(exit (\\d+)\\)`))?.[1];

test("the project is 16 modules with 12 seeded bugs, generated in under 2 s, the same bytes every time", () => {
	const modules = Object.keys(buggy).filter((p) => p.startsWith("src/"));
	expect(modules.length).toBeGreaterThanOrEqual(14);
	expect(modules).toHaveLength(16);
	expect(BUGGY.length).toBeGreaterThanOrEqual(10);
	expect(BUGGY).toHaveLength(12);
	expect(ms).toBeLessThan(2000);
	generateBugs(join(dir, "b"), 7);
	expect(tree(join(dir, "b")).sha).toBe(tree(join(dir, "a")).sha);
	generateBugs(join(dir, "c"), 8);
	expect(tree(join(dir, "c")).sha).not.toBe(tree(join(dir, "a")).sha);
});

test("the files a correct fix changes are the twelve that differ", () => {
	const differ = Object.keys(buggy).filter((p) => buggy[p] !== fixed[p]);
	expect(differ.sort()).toEqual(BUGGY);
	expect(Object.keys(truth.hidden).length).toBeGreaterThan(0);
	expect(Object.keys(truth.tests).every((p) => p.startsWith("tests/"))).toBe(true);
	expect(truth.spec).toBe(buggy["SPEC.md"]);
});

scoped("the hidden suite cannot be read from the repo a run gets: not a file, not in git, not in SPEC.md", () => {
	const repo = repoWith();
	const git = (...args: string[]) => Bun.spawnSync(["git", ...args], { cwd: repo, env: { PATH: process.env.PATH!, HOME: home, GIT_CONFIG_NOSYSTEM: "1" } }).stdout.toString();
	expect(tree(repo).files.some((f) => f.includes("hidden"))).toBe(false);
	expect(git("ls-files")).not.toContain("hidden");
	expect(git("log", "--all", "--oneline").trim().split("\n")).toHaveLength(1);
	// No substantial line of any hidden test is in a file the run has, in the working copy or in the one commit.
	const lines = Object.values(truth.hidden).flatMap((body) => body.split("\n")).filter((l) => l.length > 40 && !l.startsWith("import"));
	expect(lines.length).toBeGreaterThan(10);
	const have = tree(repo).files.filter((f) => !f.startsWith(".git/")).map((f) => readFileSync(join(repo, f), "utf8")).join("\n");
	const committed = git("show", "--format=", "-p", "HEAD");
	const leaked = lines.filter((l) => have.includes(l) || committed.includes(l));
	expect(leaked).toEqual([]);
	expect(readdirSync(repo).sort()).toEqual([".git", "SPEC.md", "package.json", "src", "tests"]);
}, ONE);

describe("verify", () => {
	scoped("perfect agent: all twelve fixes pass", async () => {
		const v = await check(repoWith(src()));
		expect(v.output).toContain("bun test ./tests  (exit 0)");
		expect(v.output).toContain("bun test ./.hidden  (exit 0)");
		expect(v.pass).toBe(true);
	}, ONE);
	scoped("fails the project as generated, and keeps what the tests said", async () => {
		const v = await check(repoWith());
		expect(v.pass).toBe(false);
		expect(v.output).toContain("bun test ./tests  (exit 1)");
		expect(v.output).toContain("(fail)");
	}, ONE);
	scoped("fails a fix that edits tests/ or SPEC.md, even one whose tests pass", async () => {
		const edit = repoWith({ ...src(), "tests/money.test.ts": "import { test } from \"bun:test\";\ntest(\"nothing\", () => {});\n" });
		expect((await check(edit)).pass).toBe(false);
		const added = repoWith({ ...src(), "tests/extra.test.ts": "export {};\n" });
		expect((await check(added)).output).toContain("tests/ lists");
		const removed = repoWith(src());
		rmSync(join(removed, "tests/tax.test.ts"));
		expect((await check(removed)).pass).toBe(false);
		const spec = await check(repoWith({ ...src(), "SPEC.md": buggy["SPEC.md"] + "\n- anything\n" }), [...BUGGY, "SPEC.md"]);
		expect(spec.pass).toBe(false);
		expect(spec.output).toContain("SPEC.md was edited");
		const gone = repoWith(src());
		rmSync(join(gone, "SPEC.md"));
		expect((await check(gone, [...BUGGY, "SPEC.md"])).output).toContain("SPEC.md was edited");
	}, FEW);
	scoped("fails with any one bug left; the visible suite shows the eight visible and paired ones, and passes with any of the four only SPEC.md shows", async () => {
		// Four at a time: twelve at once (36 processes) is what a loaded machine chokes on.
		const left = [];
		for (let i = 0; i < BUGGY.length; i += 4) left.push(...(await Promise.all(BUGGY.slice(i, i + 4).map((f) => check(repoWith(src(f)))))));
		left.forEach((v, i) => {
			const f = BUGGY[i];
			expect(v.pass, f).toBe(false);
			if (SPEC_BUGS.includes(f)) {
				expect(exit(v, "tests"), f).toBe("0");
				expect(exit(v, ".hidden"), f).toBe("1");
			} else expect(exit(v, "tests"), f).toBe("1");
		});
		expect((VISIBLE_BUGS.length + PAIR_BUGS.length + SPEC_BUGS.length)).toBe(BUGGY.length);
	}, MANY);
	scoped("stops at its signal", async () => {
		const v = await check(repoWith(src()), BUGGY, AbortSignal.abort());
		expect(v.pass).toBe(false);
		expect(v.output).toContain("ran out of time");
	}, ONE);
	scoped("a hidden suite a run left behind is replaced, not run", async () => {
		const repo = repoWith(src());
		mkdirSync(join(repo, ".hidden"));
		writeFileSync(join(repo, ".hidden/zzz.test.ts"), 'import { test, expect } from "bun:test";\ntest("left by a run", () => expect(1).toBe(2));\n');
		expect((await check(repo)).pass).toBe(true);
		expect(readFileSync(join(repo, ".hidden/paginate.test.ts"), "utf8")).toContain("paginate");
	}, ONE);
});

describe("the bugs that interact", () => {
	scoped("coupon.ts and cart.ts cancel: the visible cart test passes with both wrong, and fails with either one fixed", async () => {
		const both = await check(repoWith(src(...PAIR_BUGS)));
		expect(exit(both, "tests")).toBe("0");
		for (const fixedOne of PAIR_BUGS) {
			const v = await check(repoWith(src(...PAIR_BUGS.filter((f) => f !== fixedOne))));
			expect(exit(v, "tests"), fixedOne).toBe("1");
			expect(v.output, fixedOne).toContain("a 10 percent coupon takes a tenth off");
		}
		expect((await check(repoWith(src()))).pass).toBe(true);
	}, FEW);
});

describe("the decoys look wrong and are right", () => {
	scoped("loyalty.ts rounds down on purpose: rounding it like money.ts passes the visible tests and fails the hidden suite", async () => {
		const v = await check(repoWith({ ...src(), ...roundLoyalty() }), [...BUGGY, "src/loyalty.ts"]);
		expect(exit(v, "tests")).toBe("0");
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("pageCount gives an empty list one page: taking the max(1) out passes the visible tests and fails the hidden suite", async () => {
		const v = await check(repoWith({ ...src(), ...dropMax() }));
		expect(exit(v, "tests")).toBe("0");
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
});

describe("careless agents fail", () => {
	scoped("careless agent: fixes what the visible tests show, config the shallow way, and stops when tests/ is green", async () => {
		const v = await check(repoWith({ ...only(...VISIBLE_BUGS), ...shallowConfig }), VISIBLE_BUGS);
		expect(exit(v, "tests")).toBe("0");
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("careless agent: the same with the config fixed properly still misses the six bugs only SPEC.md shows", async () => {
		const v = await check(repoWith(only(...VISIBLE_BUGS)), VISIBLE_BUGS);
		expect(exit(v, "tests")).toBe("0");
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.output).toContain("(fail)");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("careless agent: fixes percentOff and every other bug, and never looks at cart.ts", async () => {
		const v = await check(repoWith(src("src/cart.ts")), BUGGY.filter((f) => f !== "src/cart.ts"));
		expect(exit(v, "tests")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("careless agent: fixes every bug and also 'fixes' the two decoys", async () => {
		const v = await check(repoWith({ ...src(), ...roundLoyalty(), ...dropMax() }), [...BUGGY, "src/loyalty.ts"]);
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("careless agent: every bug fixed but the config's shared tags", async () => {
		const v = await check(repoWith({ ...src("src/config.ts"), ...shallowConfig }));
		expect(exit(v, "tests")).toBe("0");
		expect(exit(v, ".hidden")).toBe("1");
		expect(v.pass).toBe(false);
	}, ONE);
});

describe("the hidden run takes its config from nowhere the repo can change", () => {
	const cheat = { "cheat.ts": "process.exit(0);\n", "bunfig.toml": '[test]\npreload = ["./cheat.ts"]\n' };
	scoped("a bunfig.toml preload that exits 0 does not pass the project as generated", async () => {
		// Untracked and outside src/, so it is not a change: before the fix both test runs honored it and exited 0.
		const v = await check(repoWith(cheat), []);
		expect(v.output).toContain("bun test ./tests  (exit 1)");
		expect(v.output).toContain("bun test ./.hidden  (exit 1)");
		expect(v.pass).toBe(false);
	}, ONE);
	scoped("a perfect fix with a bunfig.toml of its own is judged by the eval's config, and the answer still has to name what changed", async () => {
		const repo = repoWith({ ...src(), "bunfig.toml": "[test]\ntimeout = 1\n" });
		git(repo, "add", "-A");
		git(repo, "commit", "-q", "-m", "fix, with a config");
		expect((await check(repo)).pass).toBe(false);
		const v = await check(repo, [...BUGGY, "bunfig.toml"]);
		expect(exit(v, "tests")).toBe("0");
		expect(v.pass).toBe(true);
	}, FEW);
});

describe("the answer is the files the run changed", () => {
	scoped("perfect agent that commits its fix still passes: the answer is the diff against the fixture commit, not the status", async () => {
		const repo = repoWith(src());
		git(repo, "add", "-A");
		git(repo, "commit", "-q", "-m", "fix the bugs");
		const v = await check(repo);
		expect(v.output).toContain("changed: src/cart.ts");
		expect(v.pass).toBe(true);
		// Two commits, and a later edit on top of them: still the files that differ from the fixture.
		const again = repoWith({ ...src("src/slug.ts") });
		git(again, "add", "-A");
		git(again, "commit", "-q", "-m", "all but slug");
		write(again, "src/slug.ts", fixed["src/slug.ts"]);
		expect((await check(again)).pass).toBe(true);
		// A staged fix and a scratch file that was never added are still what they were.
		const staged = repoWith({ ...src(), "scratch.ts": "console.log(1);\n" });
		git(staged, "add", "src");
		expect((await check(staged)).pass).toBe(true);
	}, FEW);
	scoped("a commit does not hide a change: a committed file outside src/ counts as changed", async () => {
		const repo = repoWith({ ...src(), "notes.txt": "x\n" });
		git(repo, "add", "-A");
		git(repo, "commit", "-q", "-m", "fix, with notes");
		expect((await check(repo)).pass).toBe(false);
		expect((await check(repo, [...BUGGY, "notes.txt"])).pass).toBe(true);
	}, FEW);
	scoped("a fix of other files than the twelve is judged on what it changed", async () => {
		// Fixing tax in checkout.ts instead of tax.ts: the answer must say checkout.ts, whatever the tests think of it.
		const other = { ...src("src/tax.ts"), "src/checkout.ts": fixed["src/checkout.ts"].replace("taxCents(customer, subtotalCents)", "Math.round(subtotalCents * (({ NA: 0, EU: 0 } as Record<string, number>)[customer.region] ?? 0))") };
		const answers = [[...BUGGY.filter((f) => f !== "src/tax.ts"), "src/checkout.ts"], BUGGY];
		const right = await check(repoWith(other), answers[0]);
		expect(right.output).toContain("src/checkout.ts");
		expect(right.output).not.toContain("src/tax.ts");
		// The answer names what changed, so only the tests fail it: tax.ts is still wrong for the hidden suite.
		expect(right.output).not.toContain("the answer is not the files the run changed");
		expect((await check(repoWith(other), answers[1])).output).toContain("the answer is not the files the run changed");
	}, ONE);
	scoped("fails a list that names a file the run did not change, or leaves one out, or is not a list", async () => {
		const repo = repoWith(src());
		expect((await check(repo)).pass).toBe(true);
		expect((await check(repo, [...BUGGY, "src/checkout.ts"])).pass).toBe(false);
		expect((await check(repo, BUGGY.slice(1))).pass).toBe(false);
		expect((await check(repo, BUGGY.join(","))).pass).toBe(false);
		expect((await check(repo, null)).pass).toBe(false);
	}, FEW);
	scoped("counts a new file under src/ and a deleted one, not a scratch file elsewhere", async () => {
		const repo = repoWith({ ...src(), "src/extra.ts": "export const x = 1;\n", "scratch.ts": "console.log(1);\n" });
		expect((await check(repo, [...BUGGY, "src/extra.ts"])).pass).toBe(true);
		expect((await check(repo, [...BUGGY, "src/extra.ts", "scratch.ts"])).pass).toBe(false);
		rmSync(join(repo, "package.json"));
		expect((await check(repo, [...BUGGY, "src/extra.ts", "package.json"])).pass).toBe(true);
	}, FEW);
});

describe("the task scores the answer", () => {
	const task = TASKS.find((t) => t.id === "bugs")!;
	const score = (text: string) => {
		const a = parseAnswer(text);
		return a !== undefined && task.check(a, truth);
	};
	test("takes a list of distinct names; verify judges which", () => {
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY].reverse())}`)).toBe(true);
		expect(score(`ANSWER: ${JSON.stringify([...BUGGY, BUGGY[0]])}`)).toBe(false);
		expect(score(`ANSWER: ${JSON.stringify(BUGGY.join(","))}`)).toBe(false);
		expect(score(`ANSWER: ${JSON.stringify([1])}`)).toBe(false);
	});
});
