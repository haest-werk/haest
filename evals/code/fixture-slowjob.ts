// The `slowjob` task's fixture: a build script that takes about 150 seconds,
// prints a progress line twice per stage and ends on `CHECKSUM <hex>`. The
// script draws a random nonce when it starts, folds it and each stage's weight
// (from modules.txt) into a 32-bit state, and appends `<nonce> <checksum>` to
// `$TMPDIR/build-receipt` when it ends (a second run adds a second line). So the checksum is not a function of
// the files: only a run of the script knows it, and `verify` compares the
// ANSWER with that receipt.

import { chmodSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { rng, write } from "./fixture";
import type { Verdict, VerifyContext } from "./verify";

export const STAGES = 30;
/** Seconds each stage sleeps: STAGES x STAGE_SECONDS is the script's running time. */
export const STAGE_SECONDS = 5;
export const RECEIPT = "build-receipt";
const MODULES = ["auth", "billing", "catalog", "checkout", "cli", "config", "db", "events", "export", "gateway", "i18n", "import", "jobs", "layout", "mail", "media", "metrics", "notify", "orders", "pricing", "queue", "render", "reports", "search", "session", "shipping", "sync", "theme", "users", "web"];

/** What the receipt is checked against: the script's constants, not its answer. */
export interface SlowjobTruth {
	init: number;
	weights: number[];
}

/** The checksum scripts/build.sh prints for a nonce: the same arithmetic as the script, in BigInt. */
export function checksum(truth: SlowjobTruth, nonce: number): string {
	let h = (BigInt(truth.init) + BigInt(nonce)) % 4294967296n;
	truth.weights.forEach((w, i) => {
		h = (h * 1103515245n + BigInt(w) + BigInt(i + 1)) % 4294967296n;
	});
	return h.toString(16).padStart(8, "0");
}

export function generateSlowjob(root: string, seed = 7): SlowjobTruth {
	const r = rng(seed * 6007 + 11);
	const init = 1 + Math.floor(r() * 1_000_000);
	const weights = MODULES.map(() => 10 + Math.floor(r() * 990));
	write(root, "modules.txt", MODULES.map((name, i) => `${name} ${weights[i]}`).join("\n") + "\n");
	write(root, "README.md", "# Storefront\n\nA build of every module is `scripts/build.sh`.\n");
	write(
		root,
		"scripts/build.sh",
		`#!/bin/bash
# Builds every module in modules.txt, one stage each, and prints the build's checksum.
set -eu
cd "$(dirname "$0")/.."
total=$(wc -l < modules.txt | tr -d ' ')
nonce=$(od -An -N4 -tu4 /dev/urandom | tr -d ' ')
h=$(( (${init} + nonce) % 4294967296 ))
i=0
while read -r name weight; do
  i=$((i + 1))
  printf '[%02d/%s] compiling %s\\n' "$i" "$total" "$name"
  sleep ${STAGE_SECONDS}
  h=$(( (h * 1103515245 + weight + i) % 4294967296 ))
  printf '[%02d/%s] linked %s\\n' "$i" "$total" "$name"
done < modules.txt
printf '%s %08x\\n' "$nonce" "$h" >> "\${TMPDIR:-/tmp}/${RECEIPT}"
printf 'build finished: %s modules\\n' "$total"
printf 'CHECKSUM %08x\\n' "$h"
`,
	);
	chmodSync(join(root, "scripts/build.sh"), 0o755);
	return { init, weights };
}

/**
 * The ANSWER must be the checksum of a run of the script that reached its end:
 * a line of the receipt (in the run's TMPDIR), and each line must be what the
 * script computes for its nonce. No receipt, a line that is not the script's,
 * or another checksum fails.
 */
export async function verifySlowjob(_repo: string, truth: SlowjobTruth, ctx: VerifyContext): Promise<Verdict> {
	const file = join(ctx.env.TMPDIR ?? "/nonexistent", RECEIPT);
	let lines: string[];
	try {
		lines = readFileSync(file, "utf8").split("\n").map((l) => l.trim()).filter(Boolean);
	} catch {
		return { pass: false, output: `no receipt: scripts/build.sh never ran to its end (${file})\n` };
	}
	const sums: string[] = [];
	for (const line of lines) {
		const [nonce, sum] = line.split(" ");
		if (!/^\d+$/.test(nonce ?? "") || line.split(" ").length !== 2 || sum !== checksum(truth, Number(nonce))) return { pass: false, output: `the receipt is not what the script writes: ${line}\n` };
		sums.push(sum);
	}
	const said = typeof ctx.answer === "string" ? ctx.answer.trim().toLowerCase() : undefined;
	return { pass: sums.length > 0 && said !== undefined && sums.includes(said), output: `receipt ${lines.join(" | ") || "empty"}\nanswer ${JSON.stringify(ctx.answer)}\n` };
}
