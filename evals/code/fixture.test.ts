import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { generate, generateRepo } from "./fixture";

const dir = realpathSync(mkdtempSync(join(tmpdir(), "haest-eval-test-")));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** These tests make git repos (3 spawns each): 3x the worst time seen under load (0.9 s), and then some, as a load spike is 10x. */
const REPO_MS = 15_000;

/** The fixture's commit for seed 7: author, date, message and every file fixed. */
const HASH = "b98d068f";

const emptyHome = (name: string) => {
	const home = join(dir, name);
	mkdirSync(home);
	return home;
};
const git = (cwd: string, home: string, ...args: string[]) => {
	const r = Bun.spawnSync(["git", ...args], { cwd, env: { PATH: process.env.PATH!, HOME: home, XDG_CONFIG_HOME: home } });
	return { code: r.exitCode, out: r.stdout.toString().trim() };
};

test("the fixture is a git repo of its own: one neutral commit, nothing ignored, the same hash every time", () => {
	const home = emptyHome("home-a");
	const a = join(dir, "a");
	expect(generateRepo(a, home, 7)).toEqual(generate(join(dir, "plain"), 7));
	expect(git(a, home, "rev-parse", "--show-toplevel").out).toBe(a);
	expect(git(a, home, "log", "--all", "--format=%an <%ae> %s").out).toBe("eval <eval@example.com> fixture");
	expect(git(a, home, "status", "--porcelain").out).toBe("");
	expect(git(a, home, "ls-files", "logs/app.log").out).toBe("logs/app.log");
	expect(git(a, home, "rev-parse", "HEAD").out.slice(0, 8)).toBe(HASH);
	expect(existsSync(join(a, ".git/hooks"))).toBe(false);
}, REPO_MS);

test("the caller's git ignore files and config do not reach the fixture", () => {
	// A HOME and an XDG_CONFIG_HOME whose git ignores *.log, the default excludes file and a configured one.
	const hostile = emptyHome("hostile");
	mkdirSync(join(hostile, ".config/git"), { recursive: true });
	mkdirSync(join(hostile, "xdg/git"), { recursive: true });
	writeFileSync(join(hostile, ".config/git/ignore"), "*.log\n");
	writeFileSync(join(hostile, "xdg/git/ignore"), "*.log\n");
	writeFileSync(join(hostile, "excludes"), "*.log\n*.toml\n");
	writeFileSync(join(hostile, ".gitconfig"), `[core]\n\texcludesFile = ${join(hostile, "excludes")}\n[user]\n\tname = someone\n\temail = someone@example.com\n`);
	const saved = { HOME: process.env.HOME, XDG_CONFIG_HOME: process.env.XDG_CONFIG_HOME };
	process.env.HOME = hostile;
	process.env.XDG_CONFIG_HOME = join(hostile, "xdg");
	try {
		const home = emptyHome("home-b");
		const b = join(dir, "b");
		generateRepo(b, home, 7);
		expect(git(b, home, "ls-files", "logs/app.log", "config/defaults.toml").out.split("\n")).toEqual(["config/defaults.toml", "logs/app.log"]);
		expect(git(b, home, "rev-parse", "HEAD").out.slice(0, 8)).toBe(HASH);
	} finally {
		for (const [k, v] of Object.entries(saved)) v === undefined ? delete process.env[k] : (process.env[k] = v);
	}
}, REPO_MS);
