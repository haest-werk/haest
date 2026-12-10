// What a replay changes about the request haest sent, and how the loop
// answers the reply. A variant is a counterfactual: "had haest offered THIS
// tool text / THIS end protocol, what would the model have done here?"
// Each one rewrites the captured request (tools, system prompt) and the
// history, so the history reads as if haest had always worked that way where
// it can (past EndTurn calls, past bounces), and keeps what really happened
// where it cannot (a bare EndTurn the model really sent stays bare).

import type { ApiMessage, Block } from "./session.ts";

export type Request = {
	model: string;
	max_tokens: number;
	system?: string | Block[];
	tools?: { name: string; description: string; input_schema: Record<string, unknown> }[];
	messages: ApiMessage[];
	thinking?: Record<string, unknown>;
	[key: string]: unknown;
};

/** What the loop sends back after a reply, or null when the turn ends there. */
export type Policy = (reply: Block[]) => Block[] | null;

export type Variant = {
	name: string;
	about: string;
	apply: (req: Request) => Request;
	/** Follow-ups after the first reply, as the loop would send them. Default: none. */
	policy?: Policy;
	maxSteps?: number;
};

/** haest's current texts, byte for byte (crates/haest-tools/src/end_turn.rs, explicit_end.rs). */
export const HAEST = {
	guide:
		"End every turn with EndTurn, alone, after your final answer. A reply with no tool call is sent back to you: if you said you would do something, make that call now.",
	nudge:
		"No tool call was made. If the work for this turn is done, call EndTurn with a status. If it is not, make the calls it needs. A turn ends only on a successful EndTurn call.",
};

const clone = <T>(v: T): T => structuredClone(v);

function mapSystem(req: Request, f: (text: string) => string): void {
	if (typeof req.system === "string") req.system = f(req.system);
	else if (Array.isArray(req.system))
		req.system = req.system.map((b) => (b.type === "text" ? { ...b, text: f(b.text as string) } : b));
}

function replaceGuide(req: Request, line: string | null): void {
	mapSystem(req, (text) => {
		if (!text.includes(HAEST.guide)) throw new Error("the captured system prompt has no EndTurn guide line");
		return line === null ? text.replace(`- ${HAEST.guide}\n`, "").replace(HAEST.guide, "") : text.replace(HAEST.guide, line);
	});
}

function endTurnTool(req: Request) {
	const tool = req.tools?.find((t) => t.name === "EndTurn");
	if (!tool) throw new Error("the captured request offers no EndTurn");
	return tool;
}

const isText = (b: Block) => b.type === "text" && typeof b.text === "string" && b.text.trim() !== "";
const isEndTurn = (b: Block) => b.type === "tool_use" && b.name === "EndTurn";

/** Merge neighbours of one role and drop messages left empty. */
function normalize(messages: ApiMessage[]): ApiMessage[] {
	const out: ApiMessage[] = [];
	for (const m of messages) {
		const content = m.role === "assistant" && m.content.every((b) => String(b.type).includes("thinking")) ? [] : m.content;
		if (content.length === 0) continue;
		const last = out.at(-1);
		if (last?.role === m.role) last.content.push(...content);
		else out.push({ role: m.role, content: [...content] });
	}
	return out;
}

/** The ids of every EndTurn call in the history. */
function endTurnIds(messages: ApiMessage[]): Set<string> {
	return new Set(messages.flatMap((m) => m.content.filter(isEndTurn).map((b) => b.id as string)));
}

const isNudge = (b: Block) => b.type === "text" && b.text === HAEST.nudge;

/** The history as a loop with no EndTurn would have it: no EndTurn calls, results or bounces. */
function withoutEndTurn(messages: ApiMessage[]): ApiMessage[] {
	const ids = endTurnIds(messages);
	return normalize(
		messages.map((m) => ({
			role: m.role,
			content: m.content.filter(
				(b) => !isEndTurn(b) && !(b.type === "tool_result" && ids.has(b.tool_use_id as string)) && !isNudge(b),
			),
		})),
	);
}

/** A bare EndTurn (no answer text beside it) answered with an error; the loop asks again. */
export const rejectBareEnd =
	(text: string): Policy =>
	(reply) => {
		const end = reply.find(isEndTurn);
		if (!end || reply.some(isText) || reply.some((b) => b.type === "tool_use" && !isEndTurn(b))) return null;
		return [{ type: "tool_result", tool_use_id: end.id, content: text, is_error: true }];
	};

/** haest today: a text-only reply gets the nudge as a user message. */
const haestBounce: Policy = (reply) =>
	reply.some((b) => b.type === "tool_use") ? null : [{ type: "text", text: HAEST.nudge }];

const WORDING_DESCRIPTION =
	"End the turn. The user reads only the text of your messages, never your thinking: write your answer to the user as text in this same message, then call EndTurn. EndTurn is the only tool call in that message, and never the whole message. Status: complete if finished, blocked if you cannot proceed, needs_input if the user must answer a question.";
const WORDING_GUIDE =
	"Every turn ends with one message that holds your answer to the user as text, followed by an EndTurn call. A message with only EndTurn shows the user nothing. A reply with no tool call is sent back to you: if you said you would do something, make that call now.";

const ANSWER_DESCRIPTION =
	"End the turn with your answer to the user. `answer` is everything the user reads for this turn (markdown): the result, what you changed, or the question you need answered. The user never sees your thinking. Status: complete if finished, blocked if you cannot proceed, needs_input if the user must answer a question. Call EndTurn alone.";

/** answer-param's loop: a text-only reply is sent back, as haest does today. */
const answerParamBounce: Policy = (reply) =>
	reply.some((b) => b.type === "tool_use")
		? null
		: [
				{
					type: "text",
					text: "No tool call was made, so the turn has not ended. If the work for this turn is done, call EndTurn with your answer and a status. If it is not, make the calls it needs.",
				},
			];

function answerParam(req: Request): Request {
	const r = clone(req);
	const tool = endTurnTool(r);
	tool.description = ANSWER_DESCRIPTION;
	tool.input_schema = {
		type: "object",
		properties: {
			answer: { type: "string", description: "Everything the user reads for this turn, markdown." },
			status: { type: "string", enum: ["complete", "blocked", "needs_input"] },
		},
		required: ["answer", "status"],
		additionalProperties: false,
	};
	replaceGuide(
		r,
		"End every turn with EndTurn alone; its `answer` is the whole reply the user reads. A reply with no tool call is sent back to you: if you said you would do something, make that call now.",
	);
	for (const m of r.messages) {
		if (m.role !== "assistant" || !m.content.some(isEndTurn)) continue;
		const answer = m.content
			.filter((b) => b.type === "text")
			.map((b) => b.text)
			.join("\n\n");
		m.content = m.content
			.filter((b) => b.type !== "text")
			.map((b) => (isEndTurn(b) ? { ...b, input: { answer, ...(b.input as object) } } : b));
	}
	return r;
}

export const VARIANTS: Record<string, Variant> = {
	asis: {
		name: "asis",
		about: "the request as haest sent it",
		apply: clone,
	},
	"asis-bounce": {
		name: "asis-bounce",
		about: "as sent, with haest's real loop: a text-only reply gets the nudge (up to 2)",
		apply: clone,
		policy: haestBounce,
		maxSteps: 3,
	},
	wording: {
		name: "wording",
		about: "EndTurn description + guide say the answer is text in the same message, never a bare call",
		apply(req) {
			const r = clone(req);
			endTurnTool(r).description = WORDING_DESCRIPTION;
			replaceGuide(r, WORDING_GUIDE);
			return r;
		},
	},
	"reject-bare": {
		name: "reject-bare",
		about: "as sent, but the loop answers a bare EndTurn with an error and asks again",
		apply: clone,
		policy: rejectBareEnd(
			"EndTurn was not run: this message has no text, so the user sees nothing for this turn. Write your answer to the user as text, then call EndTurn alone.",
		),
		maxSteps: 2,
	},
	"answer-param": {
		name: "answer-param",
		about: "Cline-style: EndTurn takes a required `answer` (the user-facing text) + status; past calls rewritten to carry their text",
		apply: answerParam,
	},
	"answer-param-bounce": {
		name: "answer-param-bounce",
		about: "answer-param with the loop: a text-only reply is sent back (up to 2)",
		apply: answerParam,
		policy: answerParamBounce,
		maxSteps: 3,
	},
	implicit: {
		name: "implicit",
		about: "Claude Code / Codex / OpenCode / pi: no EndTurn tool; a reply with no tool call ends the turn",
		apply(req) {
			const r = clone(req);
			r.tools = r.tools?.filter((t) => t.name !== "EndTurn");
			replaceGuide(r, null);
			mapSystem(r, (text) => text.replace(", EndTurn,", ","));
			r.messages = withoutEndTurn(r.messages);
			return r;
		},
	},
};
