// Helpers the scorer's tests share.

import { mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { afterAll } from "bun:test";

/** A fresh temp dir that goes when the test file ends. */
export function scratchDir(): string {
	const dir = realpathSync(mkdtempSync(join(tmpdir(), "haest-eval-test-")));
	afterAll(() => rmSync(dir, { recursive: true, force: true }));
	return dir;
}

/** Every file under `dir` (paths relative to it, sorted) and a sha256 over their paths and bytes. */
export function tree(dir: string): { files: string[]; sha: string } {
	const files = readdirSync(dir, { withFileTypes: true, recursive: true })
		.filter((e) => e.isFile())
		.map((e) => relative(dir, join(e.parentPath, e.name)))
		.sort();
	const h = new Bun.CryptoHasher("sha256");
	for (const f of files) h.update(`${f}\0`).update(readFileSync(join(dir, f))).update("\0");
	return { files, sha: h.digest("hex") };
}
