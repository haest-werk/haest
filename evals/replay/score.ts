// How one reply and one whole turn are scored. One place, used by run.ts
// (live and --rebuild), rescore.ts and report.ts, so a row written by an
// older harness is scored exactly like a new one: from its steps.

import type { Block } from "./session.ts";

/** What one reply is. `truncated`: cut off at max_tokens, so it says nothing about the model. `handback`: a sole SubagentHandback call (T95), its `message` the delivered text. */
export type Outcome = "answer+end" | "bare-end" | "mixed-end" | "handback" | "tools" | "text" | "empty" | "truncated";

/** `hidden`: a reply haest keeps off screen (the reply to the quiet nudge that calls nothing, PLAN D101): the user never sees its text. */
export type Step = { outcome: Outcome; layout: string; text: string; thinking: string; usd: number; stop?: string; hidden?: boolean };

export const isEndTurn = (b: Block) => b.type === "tool_use" && b.name === "EndTurn";
export const isHandback = (b: Block) => b.type === "tool_use" && b.name === "SubagentHandback";

/** One reply: its outcome, the text the user reads (an EndTurn `answer` included), and its shape. */
export function classify(blocks: Block[], stop = ""): Omit<Step, "usd"> {
	const calls = blocks.filter((b) => b.type === "tool_use");
	const ends = calls.filter(isEndTurn);
	const hands = calls.filter(isHandback);
	const text = [
		...blocks.filter((b) => b.type === "text").map((b) => String(b.text)),
		...ends.map((b) => String((b.input as { answer?: string }).answer ?? "")),
		...hands.map((b) => String((b.input as { message?: string }).message ?? "")),
	]
		.join("\n")
		.trim();
	// A Responses reply's text shows its phase: text(c) is commentary, text(f) a final answer (T135).
	const layout = blocks
		.map((b) =>
			b.type === "tool_use" ? `call:${b.name}` : b.type === "thinking" ? "th" : b.type === "text" && b.phase ? `text(${String(b.phase)[0]})` : b.type,
		)
		.join(",");
	const thinking = blocks
		.filter((b) => b.type === "thinking")
		.map((b) => String(b.thinking))
		.join("\n---\n");
	const outcome: Outcome =
		stop === "max_tokens"
			? "truncated"
			: ends.length > 0 && calls.length > ends.length
				? "mixed-end"
				: hands.length > 0 && calls.length > hands.length
					? "mixed-end"
					: ends.length > 0
						? text
							? "answer+end"
							: "bare-end"
						: hands.length > 0
							? "handback"
							: calls.length > 0
								? "tools"
								: text
									? "text"
									: "empty";
	return { outcome, text, layout, thinking, stop };
}

/**
 * What the whole turn did, judged as the user lives it, across every step the
 * loop took (a reply, the loop's follow-up, the next reply...):
 * - `working`: the last reply called tools, so the turn goes on.
 * - `silent`: the turn ended and no reply in it showed the user any text.
 * - `ended`: the turn ended and the user saw text; `seen` is the last of it,
 *   which is what a promise is judged on. haest's real loop shows a text-only
 *   reply before it bounces it, so text at step 0 counts even when a bare
 *   EndTurn closes the turn at step 1.
 * - `truncated`: the last reply hit max_tokens; no verdict.
 */
export type Turn = { turn: "working" | "silent" | "ended" | "truncated"; seen: string };

export function turnOf(steps: Step[]): Turn {
	const last = steps.at(-1);
	const seen = steps.findLast((s) => s.text && !s.hidden)?.text ?? "";
	if (!last) return { turn: "silent", seen };
	if (last.outcome === "truncated") return { turn: "truncated", seen };
	// A handback ends the run like answer+end: its message is the seen text, empty only when silent.
	if (last.outcome === "handback") return { turn: seen ? "ended" : "silent", seen };
	if (last.outcome === "tools" || last.outcome === "mixed-end") return { turn: "working", seen };
	return { turn: seen ? "ended" : "silent", seen };
}

/** A row as run.ts writes it. `promise.promise` is null when the judge's reply did not parse. */
export type Row = {
	scenario: string;
	model: string;
	variant: string;
	sample: number;
	steps: Step[];
	/** The last reply's outcome, for the trail. */
	final: Outcome;
	turn?: Turn["turn"];
	promise?: { promise: boolean | null; quote: string };
	bad?: boolean;
	usd: number;
	/** The sample failed (a provider error); its steps are what it bought before that. */
	error?: string;
};

/** A failure: the user got nothing, or the turn ended on a promise of work it will not do. */
export const isBad = (turn: Turn["turn"], promise: Row["promise"]) => turn === "silent" || promise?.promise === true;
