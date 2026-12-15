import { expect, test } from "bun:test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { checksum, generateSlowjob, STAGE_SECONDS, STAGES } from "./fixture-slowjob";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const started = performance.now();
const truth = generateSlowjob(join(dir, "a"), 7);
const ms = performance.now() - started;
const script = readFileSync(join(dir, "a/scripts/build.sh"), "utf8");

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

test("the checksum is what the script prints (run with its sleeps taken out)", () => {
	const fast = join(dir, "a/scripts/fast.sh");
	writeFileSync(fast, script.replace(`sleep ${STAGE_SECONDS}`, "true"), { mode: 0o755 });
	const r = Bun.spawnSync(["bash", fast], { cwd: join(dir, "a"), env: { PATH: process.env.PATH! } });
	const out = r.stdout.toString().trim().split("\n");
	expect(r.exitCode).toBe(0);
	expect(out.at(-1)).toBe(`CHECKSUM ${truth.checksum}`);
	expect(out.filter((l) => l.startsWith("[")).length).toBe(STAGES * 2);
	expect(out.at(-2)).toBe(`build finished: ${STAGES} modules`);
	expect(truth.checksum).toMatch(/^[0-9a-f]{8}$/);
});

test("the checksum depends on every stage and their order", () => {
	expect(checksum(5, [1, 2, 3])).not.toBe(checksum(5, [1, 2, 4]));
	expect(checksum(5, [1, 2, 3])).not.toBe(checksum(5, [3, 2, 1]));
});

test("the task scores the checksum as a JSON string", () => {
	const task = TASKS.find((t) => t.id === "slowjob")!;
	const score = (text: string) => {
		const a = parseAnswer(text);
		return a !== undefined && task.check(a, truth);
	};
	expect(score(`ANSWER: "${truth.checksum}"`)).toBe(true);
	expect(score(`ANSWER: "${truth.checksum.toUpperCase()}"`)).toBe(true);
	expect(score(`ANSWER: "00000000"`)).toBe(false);
	expect(score(`ANSWER: ${parseInt(truth.checksum, 16)}`)).toBe(false);
	expect(score(`ANSWER: ["${truth.checksum}"]`)).toBe(false);
});
