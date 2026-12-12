// Offline check of every variant against every scenario, no model called:
// the request a replay would send must be one the API takes (roles
// alternate, every tool call answered before the next assistant turn) and
// must say what the variant claims (no EndTurn left in an implicit variant,
// each added line present exactly once). Run it after touching a variant:
//
//   bun evals/replay/check.ts

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { isEndTurn } from "./score.ts";
import { historyBefore, readSession, recordedBlocks } from "./session.ts";
import { gluedBounce, HAEST, type Request, systemText, VARIANTS } from "./variants.ts";

const HERE = import.meta.dir;
const count = (hay: string, needle: string) => hay.split(needle).length - 1;

let failures = 0;
const fail = (where: string, what: string) => {
	failures++;
	console.log(`FAIL ${where}: ${what}`);
};

for (const f of readdirSync(join(HERE, "scenarios")).filter((f) => f.endsWith(".json"))) {
	const s = JSON.parse(readFileSync(join(HERE, "scenarios", f), "utf8"));
	const { _headers, ...captured } = JSON.parse(readFileSync(resolve(HERE, s.request), "utf8"));
	const session = readSession(s.session);
	const base: Request = { ...captured, messages: historyBefore(session, s.at) };
	for (const v of Object.values(VARIANTS)) {
		const where = `${s.name} / ${v.name}`;
		let r: Request;
		try {
			r = v.apply(base, { recorded: recordedBlocks(session, s.at) });
		} catch (e) {
			console.log(`skip ${where}: ${(e as Error).message}`);
			continue;
		}
		const sys = systemText(r);
		if (sys.includes("[object ")) fail(where, "an object was written into the system prompt");
		const open = new Set<string>();
		r.messages.forEach((m, i) => {
			if (i > 0 && r.messages[i - 1].role === m.role) fail(where, `two ${m.role} messages in a row at ${i}`);
			if (m.content.length === 0) fail(where, `empty message at ${i}`);
			if (gluedBounce(m)) fail(where, `a bounce glued to the user's text at ${i}`);
			if (m.role === "user") {
				for (const b of m.content) if (b.type === "tool_result") open.delete(b.tool_use_id as string);
				const texts = m.content.map((b) => b.type);
				const firstText = texts.indexOf("text");
				if (firstText >= 0 && texts.slice(firstText).includes("tool_result")) fail(where, `user text before a tool result at ${i}`);
			} else {
				if (open.size) fail(where, `assistant turn at ${i} with unanswered calls ${[...open].join(",")}`);
				for (const b of m.content) if (b.type === "tool_use") open.add(b.id as string);
			}
		});
		if (r.messages.at(-1)?.role !== "user") fail(where, "the history does not end on a user message");
		const ends = r.messages.flatMap((m) => m.content.filter(isEndTurn)).length;
		if (v.name.startsWith("implicit")) {
			if (r.tools?.some((t) => t.name === "EndTurn")) fail(where, "EndTurn still offered");
			if (sys.includes("EndTurn")) fail(where, "the system prompt still names EndTurn");
			if (ends) fail(where, `${ends} EndTurn call(s) left in the history`);
			if (r.messages.some((m) => m.content.some((b) => b.type === "text" && b.text === HAEST.nudge))) fail(where, "a bounce left in the history");
		}
		for (const [needle, variants] of [
			["Text you write between tool calls may not be shown to the user.", ["implicit-cc", "implicit-cc-codex", "implicit-cc-end", "implicit-sub", "implicit-sub-handback"]],
			["Please keep going until the query is completely resolved", ["implicit-codex", "implicit-cc-codex"]],
		] as const) {
			// Fixture-relative since T92: a post-T92 fixture's identity already carries the line.
			const had = count(systemText(base), needle);
			// The sub-phase variants add Claude Code's lines only where the fixture lacks them.
			const ensures = v.name.startsWith("sub-phase") && needle.startsWith("Text you write");
			const want = ensures ? Math.max(had, 1) : had + ((variants as readonly string[]).includes(v.name) ? 1 : 0);
			if (count(sys, needle) !== want) fail(where, `"${needle.slice(0, 30)}..." appears ${count(sys, needle)} times, want ${want}`);
		}
	}
}
console.log(failures ? `${failures} failure(s)` : "all variants well-formed on every scenario");
process.exit(failures ? 1 : 0);
