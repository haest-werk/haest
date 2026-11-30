import { afterAll, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { generate, generateRepo } from "./fixture";

const dir = realpathSync(mkdtempSync(join(tmpdir(), "haest-eval-test-")));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const git = (cwd: string, ...args: string[]) => {
	const r = Bun.spawnSync(["git", ...args], { cwd, env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" } });
	return { code: r.exitCode, out: r.stdout.toString().trim() };
};

test("the fixture is a git repo of its own: one neutral commit, nothing ignored", () => {
	const a = join(dir, "a");
	const b = join(dir, "b");
	expect(generateRepo(a, 7)).toEqual(generate(join(dir, "plain"), 7));
	generateRepo(b, 7);
	expect(git(a, "rev-parse", "--show-toplevel").out).toBe(a);
	expect(git(a, "log", "--all", "--format=%an <%ae> %s").out).toBe("eval <eval@example.com> fixture");
	expect(git(a, "status", "--porcelain").out).toBe("");
	expect(git(a, "check-ignore", "logs/app.log").code).toBe(1);
	expect(git(a, "ls-files", "logs/app.log").out).toBe("logs/app.log");
	// The same commit every time.
	expect(git(a, "rev-parse", "HEAD").out).toBe(git(b, "rev-parse", "HEAD").out);
});
