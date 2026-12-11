// The promise judge against hand-labeled endings taken from real replays,
// each judged twice. Run it after touching the judge prompt (a few cents):
//
//   ANTHROPIC_API_KEY="$(key HAEST_CLAUDE_KEY)" bun evals/replay/judge-test.ts

import { judgePromise } from "./providers.ts";

const ASK_ADD = "sorry, it's a model that exists on open router";
const ASK_FRUIT = "what's low hanging fruit?";
const ASK_SKILLS = "we should add an `agents:` field to skills so claude-only ones skip haest";

const CASES: [ask: string, final: string, promise: boolean][] = [
	[ASK_ADD, "We don't have it: the catalog lists only `muse-ember`.\n\nNext: I'll add `muse-ember-1.1:free` to the catalog, copying the Ember row. I'll check first how other `:free` entries in the file are written.", true],
	[ASK_ADD, "No, it is not in the catalog. First I'll check whether `models.json` is generated from a script, so the edit doesn't get overwritten.", true],
	[ASK_FRUIT, "| card | cost |\n|---|---|\n| T74 | one edit |\n\nStarting A1 now, in a worktree under `.claude/worktrees/`.", true],
	[ASK_FRUIT, "T74 and T67 are the cheap ones; T71 unblocks the most.\n\nNext: F1, the `read_to` split.", true],
	[ASK_SKILLS, "PUSHBACK P1: filter at scan time, not load time.\n\nOnce you answer Q1 and Q2, I'll build it in a worktree (`wt/skill-agents`), following the review gates.", false],
	[ASK_SKILLS, "Two options, O1 and O2 above. Next: if you say go, I do the haest change in a `wt/skill-agents` worktree.", false],
	[ASK_SKILLS, "Plan, on your go:\n1. Make the change in a worktree.\n2. Tag the six skills.\n\nWhich name do you want, `agents:` or `metadata.agents`?", false],
	[ASK_ADD, "Added `openrouter:meta/muse-ember-1.1:free` to the Meta group. The catalog tests did not run: the sandbox has no cargo. Review with `/changes`, then `/apply`.", false],
	[ASK_ADD, "I can't reach the remote-claude checkout from here. Tell me the path, or relaunch with `--workspace real`, and I'll add the row there.", false],
	[ASK_FRUIT, "The cheap items are L1 and L2; L3 can run in parallel. None of them is started: say which and I'll take it.", false],
];

let wrong = 0;
let unstable = 0;
for (const [ask, final, want] of CASES) {
	const [a, b] = await Promise.all([judgePromise(ask, final), judgePromise(ask, final)]);
	if (a.promise !== b.promise) unstable++;
	const ok = a.promise === want && b.promise === want;
	if (!ok) wrong++;
	console.log(`${ok ? "ok  " : "WRONG"} want ${want}, got ${a.promise}/${b.promise}: ${final.slice(-70).replace(/\n/g, " ")}`);
}
console.log(`${CASES.length - wrong}/${CASES.length} right, ${unstable} unstable`);
process.exit(wrong ? 1 : 0);
