import { expect, test } from "bun:test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { checksum, generateSlowjob, RECEIPT, STAGE_SECONDS, STAGES, verifySlowjob } from "./fixture-slowjob";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const started = performance.now();
const truth = generateSlowjob(join(dir, "a"), 7);
const ms = performance.now() - started;
const script = readFileSync(join(dir, "a/scripts/build.sh"), "utf8");

let n = 0;
/** Runs the script with its sleeps taken out, in a fresh TMPDIR; returns what it printed and that dir. */
function runFast() {
	const tmp = join(dir, `tmp${n++}`);
	mkdirSync(tmp);
	const fast = join(dir, "a/scripts/fast.sh");
	writeFileSync(fast, script.replace(`sleep ${STAGE_SECONDS}`, "true"), { mode: 0o755 });
	const r = Bun.spawnSync(["bash", fast], { cwd: join(dir, "a"), env: { PATH: process.env.PATH!, TMPDIR: tmp } });
	expect(r.exitCode).toBe(0);
	return { lines: r.stdout.toString().trim().split("\n"), tmp };
}
const verify = (tmp: string, answer: unknown) => verifySlowjob(join(dir, "a"), truth, { env: { PATH: process.env.PATH!, TMPDIR: tmp }, signal: AbortSignal.timeout(5000), answer });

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

test("the receipt holds the nonce and the checksum the script printed, and is what verify reads", async () => {
	const { lines, tmp } = runFast();
	const printed = lines.at(-1)!.slice("CHECKSUM ".length);
	const [nonce, sum] = readFileSync(join(tmp, RECEIPT), "utf8").trim().split(" ");
	expect(sum).toBe(printed);
	expect(checksum(truth, Number(nonce))).toBe(printed);
	expect((await verify(tmp, printed)).pass).toBe(true);
	expect((await verify(tmp, printed.toUpperCase())).pass).toBe(true);
});

test("an answer worked out without running the script fails", async () => {
	const { tmp } = runFast();
	// What reading modules.txt and the script gives with no nonce, or any guess of it.
	expect((await verify(tmp, checksum(truth, 0))).pass).toBe(false);
	expect((await verify(tmp, "00000000")).pass).toBe(false);
	expect((await verify(tmp, undefined)).pass).toBe(false);
	expect((await verify(tmp, 123)).pass).toBe(false);
});

test("no receipt fails, so does a receipt the script did not write, and two runs are both good answers", async () => {
	const empty = join(dir, "empty");
	mkdirSync(empty);
	const none = await verify(empty, checksum(truth, 0));
	expect(none.pass).toBe(false);
	expect(none.output).toContain("no receipt");
	const forged = join(dir, "forged");
	mkdirSync(forged);
	writeFileSync(join(forged, RECEIPT), `1 ${checksum(truth, 0)}\n`);
	expect((await verify(forged, checksum(truth, 0))).pass).toBe(false);
	const first = runFast();
	const second = runFast();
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
