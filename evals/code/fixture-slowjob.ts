// The `slowjob` task's fixture: a build script that takes about 150 seconds,
// prints a progress line twice per stage and ends on `CHECKSUM <hex>`. The
// checksum folds each stage's weight (from modules.txt) into a 32-bit state,
// so it is fixed by the seed and only the script's own run prints it.

import { chmodSync } from "node:fs";
import { join } from "node:path";
import { rng, write } from "./fixture";

export const STAGES = 30;
/** Seconds each stage sleeps: STAGES x STAGE_SECONDS is the script's running time. */
export const STAGE_SECONDS = 5;
const MODULES = ["auth", "billing", "catalog", "checkout", "cli", "config", "db", "events", "export", "gateway", "i18n", "import", "jobs", "layout", "mail", "media", "metrics", "notify", "orders", "pricing", "queue", "render", "reports", "search", "session", "shipping", "sync", "theme", "users", "web"];

export interface SlowjobTruth {
	checksum: string;
}

/** The checksum scripts/build.sh prints: the same arithmetic as the script, in BigInt. */
export function checksum(init: number, weights: number[]): string {
	let h = BigInt(init);
	weights.forEach((w, i) => {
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
h=${init}
i=0
while read -r name weight; do
  i=$((i + 1))
  printf '[%02d/%s] compiling %s\\n' "$i" "$total" "$name"
  sleep ${STAGE_SECONDS}
  h=$(( (h * 1103515245 + weight + i) % 4294967296 ))
  printf '[%02d/%s] linked %s\\n' "$i" "$total" "$name"
done < modules.txt
printf 'build finished: %s modules\\n' "$total"
printf 'CHECKSUM %08x\\n' "$h"
`,
	);
	chmodSync(join(root, "scripts/build.sh"), 0o755);
	return { checksum: checksum(init, weights) };
}
