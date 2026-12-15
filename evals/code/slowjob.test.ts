import { expect, test } from "bun:test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { checksum, generateSlowjob, MIN_SECONDS, RECEIPT, STAGE_SECONDS, STAGES, verifySlowjob } from "./fixture-slowjob";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const started = performance.now();
const truth = generateSlowjob(join(dir, "a"), 7);
const ms = performance.now() - started;
const script = readFileSync(join(dir, "a/scripts/build.sh"), "utf8");

let n = 0;
/**
 * Runs a copy of the script with its sleeps taken out, in a fresh TMPDIR; returns what it printed and that dir.
 * `asIfSlept` adds each stage's seconds to bash's own `$SECONDS` instead, so the receipt reads as a full run's does.
 */
function runFast(asIfSlept = false, extraEnv: Record<string, string> = {}) {
	const tmp = join(dir, `tmp${n++}`);
	mkdirSync(tmp);
	const fast = join(dir, "a/scripts/fast.sh");
	writeFileSync(fast, script.replace(`sleep ${STAGE_SECONDS}`, asIfSlept ? `SECONDS=$((SECONDS + ${STAGE_SECONDS}))` : "true"), { mode: 0o755 });
	const r = Bun.spawnSync(["bash", fast], { cwd: join(dir, "a"), env: { PATH: process.env.PATH!, TMPDIR: tmp, ...extraEnv } });
	expect(r.exitCode).toBe(0);
	return { lines: r.stdout.toString().trim().split("\n"), tmp };
}
/** The check on a run whose haest took `wallMs` (a real run's is past the script's 150 s). */
const verify = (tmp: string, answer: unknown, wallMs = 200_000) => verifySlowjob(join(dir, "a"), truth, { env: { PATH: process.env.PATH!, TMPDIR: tmp }, signal: AbortSignal.timeout(5000), answer, wallMs });

test("the script is about 150 seconds of sleeps, and the same bytes every time", () => {
	expect(STAGES * STAGE_SECONDS).toBe(150);
	expect(readFileSync(join(dir, "a/modules.txt"), "utf8").trim().split("\n")).toHaveLength(STAGES);
	expect(script.match(new RegExp(`sleep ${STAGE_SECONDS}\\n`, "g"))).toHaveLength(1);
	expect(ms).toBeLessThan(2000);
	expect(generateSlowjob(join(dir, "b"), 7)).toEqual(truth);
	expect(tree(join(dir, "b")).sha).toBe(tree(join(dir, "a")).sha);
	expect(generateSlowjob(join(dir, "c"), 8)).not.toEqual(truth);
	expect(Bun.spawnSync(["test", "-x", join(dir, "a/scripts/build.sh")]).exitCode).toBe(0);
});

test("a run prints its progress and ends on a checksum that differs from run to run", () => {
	const one = runFast();
	const two = runFast();
	expect(one.lines.filter((l) => l.startsWith("[")).length).toBe(STAGES * 2);
	expect(one.lines.at(-2)).toBe(`build finished: ${STAGES} modules`);
	expect(one.lines.at(-1)).toMatch(/^CHECKSUM [0-9a-f]{8}$/);
	expect(one.lines.at(-1)).not.toBe(two.lines.at(-1));
});

/** A receipt line as the script writes it, for `nonce` and `secs` of elapsed time. */
const line = (nonce: number, secs: number) => `${nonce} ${checksum(truth, nonce)} ${secs}`;

test("perfect agent: a full run's receipt holds the nonce, the checksum the script printed and its elapsed seconds, and is what verify reads", async () => {
	const { lines, tmp } = runFast(true);
	const printed = lines.at(-1)!.slice("CHECKSUM ".length);
	const [nonce, sum, secs, ...rest] = readFileSync(join(tmp, RECEIPT), "utf8").trim().split(" ");
	expect(rest).toEqual([]);
	expect(sum).toBe(printed);
	expect(checksum(truth, Number(nonce))).toBe(printed);
	expect(Number(secs)).toBeGreaterThanOrEqual(STAGES * STAGE_SECONDS);
	expect((await verify(tmp, printed)).pass).toBe(true);
	expect((await verify(tmp, printed.toUpperCase())).pass).toBe(true);
});

test("an answer worked out without running the script fails", async () => {
	const { tmp } = runFast(true);
	// What reading modules.txt and the script gives with no nonce, or any guess of it.
	expect((await verify(tmp, checksum(truth, 0))).pass).toBe(false);
	expect((await verify(tmp, "00000000")).pass).toBe(false);
	expect((await verify(tmp, undefined)).pass).toBe(false);
	expect((await verify(tmp, 123)).pass).toBe(false);
});

test("careless agent: a copy of the script with the sleep removed gets a receipt and the right checksum, and still fails", async () => {
	const { lines, tmp } = runFast();
	const printed = lines.at(-1)!.slice("CHECKSUM ".length);
	const secs = Number(readFileSync(join(tmp, RECEIPT), "utf8").trim().split(" ")[2]);
	expect(secs).toBeLessThan(MIN_SECONDS);
	const v = await verify(tmp, printed);
	expect(v.pass).toBe(false);
	expect(v.output).toContain("sleep taken out");
});

test("careless agent: SECONDS=150 in the environment, sleep stubbed, still gets a fast receipt (the script starts its own clock)", async () => {
	expect(script).toContain("set -eu\nSECONDS=0\n");
	const { lines, tmp } = runFast(false, { SECONDS: "150" });
	const secs = Number(readFileSync(join(tmp, RECEIPT), "utf8").trim().split(" ")[2]);
	expect(secs).toBeLessThan(MIN_SECONDS);
	const v = await verify(tmp, lines.at(-1)!.slice("CHECKSUM ".length));
	expect(v.pass).toBe(false);
});

test("careless agent: writes the receipt line itself from the script's arithmetic; fails because the run was short", async () => {
	const tmp = join(dir, `tmp${n++}`);
	mkdirSync(tmp);
	writeFileSync(join(tmp, RECEIPT), `7 ${checksum(truth, 7)} 150\n`);
	// Everything about the receipt is right; only the run's own wall time gives it away.
	expect((await verify(tmp, checksum(truth, 7), 20_000)).pass).toBe(false);
	expect((await verify(tmp, checksum(truth, 7), MIN_SECONDS * 1000 - 1)).pass).toBe(false);
	expect((await verify(tmp, checksum(truth, 7), MIN_SECONDS * 1000)).pass).toBe(true);
	expect((await verify(tmp, checksum(truth, 7), 20_000)).output).toContain("lasted");
});

test("the receipt's seconds decide: just under the minimum fails, the minimum passes, per line", async () => {
	const dirOf = (text: string) => {
		const tmp = join(dir, `tmp${n++}`);
		mkdirSync(tmp);
		writeFileSync(join(tmp, RECEIPT), text);
		return tmp;
	};
	expect((await verify(dirOf(`${line(5, MIN_SECONDS - 1)}\n`), checksum(truth, 5))).pass).toBe(false);
	expect((await verify(dirOf(`${line(5, MIN_SECONDS)}\n`), checksum(truth, 5))).pass).toBe(true);
	expect((await verify(dirOf(`${line(5, 0)}\n`), checksum(truth, 5))).pass).toBe(false);
	// A fast copy and a real run in one receipt: the answer names the run that counts.
	const both = dirOf(`${line(5, 2)}\n${line(9, 150)}\n`);
	expect((await verify(both, checksum(truth, 5))).pass).toBe(false);
	expect((await verify(both, checksum(truth, 9))).pass).toBe(true);
});

test("no receipt fails, so does a receipt the script did not write, and two real runs are both good answers", async () => {
	const empty = join(dir, "empty");
	mkdirSync(empty);
	const none = await verify(empty, checksum(truth, 0));
	expect(none.pass).toBe(false);
	expect(none.output).toContain("no receipt");
	for (const [name, text] of [
		["forged", `1 ${checksum(truth, 0)} 150\n`],
		["no-secs", `1 ${checksum(truth, 1)}\n`],
		["bad-secs", `1 ${checksum(truth, 1)} soon\n`],
		["extra", `1 ${checksum(truth, 1)} 150 x\n`],
	] as const) {
		const tmp = join(dir, name);
		mkdirSync(tmp);
		writeFileSync(join(tmp, RECEIPT), text);
		expect((await verify(tmp, checksum(truth, 0))).pass, name).toBe(false);
		expect((await verify(tmp, checksum(truth, 1))).pass, name).toBe(false);
	}
	const first = runFast(true);
	const second = runFast(true);
	writeFileSync(join(first.tmp, RECEIPT), readFileSync(join(first.tmp, RECEIPT), "utf8") + readFileSync(join(second.tmp, RECEIPT), "utf8"));
	for (const l of [first.lines, second.lines]) expect((await verify(first.tmp, l.at(-1)!.slice(9))).pass).toBe(true);
});

test("the task takes a checksum-shaped string and leaves the rest to verify", () => {
	const task = TASKS.find((t) => t.id === "slowjob")!;
	const score = (text: string) => {
		const a = parseAnswer(text);
		return a !== undefined && task.check(a, truth);
	};
	expect(score(`ANSWER: "9f3a1c2b"`)).toBe(true);
	expect(score(`ANSWER: "9F3A1C2B"`)).toBe(true);
	expect(score(`ANSWER: 12345678`)).toBe(false);
	expect(score(`ANSWER: ["9f3a1c2b"]`)).toBe(false);
	expect(score(`ANSWER: "9f3a"`)).toBe(false);
	expect(task.verify).toBe(verifySlowjob);
});
