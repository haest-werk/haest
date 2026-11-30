// One run.ts writes results at a time: a lock file that holds its pid.

import { linkSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";

const code = (e: unknown) => (e as NodeJS.ErrnoException).code;

function alive(pid: number) {
	try {
		process.kill(pid, 0);
		return true;
	} catch (e) {
		return code(e) === "EPERM";
	}
}

/** What the lock at `path` holds, trimmed; undefined when there is none, "" when it cannot be read. */
function holder(path: string): string | undefined {
	try {
		return readFileSync(path, "utf8").trim();
	} catch (e) {
		return code(e) === "ENOENT" ? undefined : "";
	}
}

/**
 * Takes the lock at `path` for this process and returns its release, which
 * removes the lock only while it still holds this pid. Throws while another
 * live process holds it, or when it holds no pid (an empty or unreadable lock
 * counts as held). A lock whose pid is gone is taken over.
 */
export function lock(path: string): () => void {
	const mine = String(process.pid);
	// Written whole, then linked into place: the lock never exists without its pid.
	const ready = `${path}.${mine}`;
	writeFileSync(ready, mine);
	try {
		for (;;) {
			try {
				linkSync(ready, path);
				return () => {
					if (holder(path) === mine) rmSync(path, { force: true });
				};
			} catch (e) {
				if (code(e) !== "EEXIST") throw e;
			}
			const held = holder(path);
			if (held === undefined) continue;
			const pid = Number(held);
			if (!/^\d+$/.test(held) || pid <= 0 || alive(pid))
				throw new Error(
					held
						? `another run.ts (pid ${held}) is writing results (${path}); wait for it to finish`
						: `${path} holds no pid; remove it if no run.ts is running`,
				);
			// Its run.ts is gone. Move it aside before removing it, so a lock another
			// starter took in the meantime is put back instead of removed.
			const aside = `${path}.stale.${mine}`;
			try {
				renameSync(path, aside);
			} catch (e) {
				if (code(e) === "ENOENT") continue;
				throw e;
			}
			if (holder(aside) !== held) {
				try {
					linkSync(aside, path);
				} catch {}
			}
			rmSync(aside, { force: true });
		}
	} finally {
		rmSync(ready, { force: true });
	}
}
