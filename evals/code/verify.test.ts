import { expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { isNameList, runGroup, sameSet } from "./verify";
import { scratchDir } from "./test-util";

const dir = scratchDir();
const env = { PATH: process.env.PATH! };

test("a name list is distinct strings; a set matches in any order", () => {
	expect(isNameList(["a", "b"])).toBe(true);
	expect(isNameList(["a", "a"])).toBe(false);
	expect(isNameList(["a", 1])).toBe(false);
	expect(isNameList("a")).toBe(false);
	expect(sameSet(["b", "a"], ["a", "b"])).toBe(true);
	expect(sameSet(["a"], ["a", "b"])).toBe(false);
});

test("runGroup returns the exit code and both streams", async () => {
	const r = await runGroup(["bash", "-c", "echo out; echo err >&2; exit 3"], { cwd: dir, env, signal: AbortSignal.timeout(5000) });
	expect(r.code).toBe(3);
	expect(r.output).toContain("out");
	expect(r.output).toContain("err");
});

/** True while process `pid` runs. */
const alive = (pid: number) => {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
};

test("a stop kills the command's whole group, and so does its end", async () => {
	// A command that leaves a sleeping child behind, and one that is still running at the signal.
	const left = await runGroup(["bash", "-c", `sleep 60 & echo $! > ${join(dir, "left.pid")}`], { cwd: dir, env, signal: AbortSignal.timeout(5000) });
	expect(left.code).toBe(0);
	const stopped = AbortSignal.timeout(300);
	const long = await runGroup(["bash", "-c", `sleep 60 & echo $! > ${join(dir, "long.pid")}; wait`], { cwd: dir, env, signal: stopped });
	expect(long.code).not.toBe(0);
	await Bun.sleep(100);
	for (const f of ["left.pid", "long.pid"]) {
		expect(existsSync(join(dir, f))).toBe(true);
		expect(alive(Number(readFileSync(join(dir, f), "utf8").trim())), f).toBe(false);
	}
});
