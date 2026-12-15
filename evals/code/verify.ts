// What a task's `verify` is given and returns, and the helpers the checks
// share: file listing, a list of names, and a command run in a process group
// of its own that is killed whole.

import { existsSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";

export interface Verdict {
	pass: boolean;
	/** What the check saw: the first thing wrong, and the test runs' output. */
	output: string;
}

/** What `verify` gets from run.ts besides the repo and the truth. */
export interface VerifyContext {
	/** The run's own environment (an allow-list: PATH, LANG, and HOME and TMPDIR of the run's own dirs). */
	env: Record<string, string>;
	/** Fires at the check's timeout. */
	signal: AbortSignal;
	/** The model's ANSWER (undefined when it gave none). */
	answer: unknown;
	/** How long the run lasted, from haest's start to its exit, in milliseconds. */
	wallMs: number;
}

/** Every file under `dir`, relative to it and sorted; none for a dir that is not there. */
export function listFiles(dir: string): string[] {
	if (!existsSync(dir)) return [];
	return readdirSync(dir, { withFileTypes: true, recursive: true })
		.filter((e) => e.isFile())
		.map((e) => relative(dir, join(e.parentPath, e.name)))
		.sort();
}

/** An array of distinct strings. */
export const isNameList = (a: unknown): a is string[] => Array.isArray(a) && a.every((x) => typeof x === "string") && new Set(a).size === a.length;

/** An array of distinct strings holding exactly `b`'s. */
export const sameSet = (a: unknown, b: string[]) => isNameList(a) && a.length === b.length && b.every((x) => a.includes(x));

/**
 * Runs `cmd` in a process group of its own and returns its exit code and
 * output. The whole group is killed when `signal` fires and again when the
 * command ends, so nothing it started outlives it (as run.ts does for haest).
 */
export async function runGroup(cmd: string[], opts: { cwd: string; env: Record<string, string>; signal: AbortSignal }): Promise<{ code: number | null; output: string }> {
	const proc = Bun.spawn(cmd, { cwd: opts.cwd, env: opts.env, stdout: "pipe", stderr: "pipe", detached: true });
	const kill = () => {
		try {
			process.kill(-proc.pid, "SIGKILL");
		} catch {}
	};
	opts.signal.addEventListener("abort", kill, { once: true });
	if (opts.signal.aborted) kill();
	// Read while it runs, but wait for its streams only after the group is gone: a child it left behind holds them open.
	const streams = Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
	await proc.exited;
	kill();
	opts.signal.removeEventListener("abort", kill);
	const [out, err] = await streams;
	return { code: proc.exitCode, output: out + err };
}
