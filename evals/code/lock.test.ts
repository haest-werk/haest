import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { lock } from "./lock";

const dir = mkdtempSync(join(tmpdir(), "haest-eval-lock-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
let n = 0;
const fresh = () => join(dir, `${++n}.lock`);

/** The pid of a process that has exited. */
function deadPid() {
	const p = Bun.spawnSync(["sh", "-c", "echo $$"]);
	return Number(p.stdout.toString().trim());
}

test("takes a free lock with this pid, and its release removes it", () => {
	const path = fresh();
	const release = lock(path);
	expect(readFileSync(path, "utf8")).toBe(String(process.pid));
	release();
	expect(existsSync(path)).toBe(false);
	expect(readdirSync(dir).filter((f) => f.startsWith(`${n}.lock`))).toEqual([]);
});

test("refuses a lock a live process holds", () => {
	const path = fresh();
	writeFileSync(path, String(process.ppid));
	expect(() => lock(path)).toThrow(`pid ${process.ppid}`);
	expect(readFileSync(path, "utf8")).toBe(String(process.ppid));
});

test("refuses an empty or unparsable lock: another starter may be writing it", () => {
	const path = fresh();
	writeFileSync(path, "");
	expect(() => lock(path)).toThrow("holds no pid");
	writeFileSync(path, "12ab");
	expect(() => lock(path)).toThrow();
	expect(existsSync(path)).toBe(true);
});

test("takes over a lock whose process is gone", () => {
	const path = fresh();
	writeFileSync(path, String(deadPid()));
	const release = lock(path);
	expect(readFileSync(path, "utf8")).toBe(String(process.pid));
	release();
});

test("a release leaves a lock that is no longer this process's", () => {
	const path = fresh();
	const release = lock(path);
	writeFileSync(path, String(process.ppid));
	release();
	expect(readFileSync(path, "utf8")).toBe(String(process.ppid));
});
