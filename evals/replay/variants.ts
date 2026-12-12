// What a replay changes about the request haest sent, and how the loop
// answers the reply. A variant is a counterfactual: "had haest offered THIS
// tool text / THIS end protocol, what would the model have done here?"
// Each one rewrites the captured request (tools, system prompt) and the
// history, so the history reads as if haest had always worked that way where
// it can (past EndTurn calls, past bounces), and keeps what really happened
// where it cannot (a bare EndTurn the model really sent stays bare).

import { isEndTurn } from "./score.ts";
import { type ApiMessage, type Block, mergeRoles } from "./session.ts";

export type Request = {
	model: string;
	max_tokens: number;
	system?: string | Block[];
	tools?: { name: string; description: string; input_schema: Record<string, unknown> }[];
	messages: ApiMessage[];
	thinking?: Record<string, unknown>;
	[key: string]: unknown;
};

/**
 * What the loop sends back after a reply, or null when the turn ends there.
 * `stop` is the reply's stop_reason: a reply cut off at max_tokens is never
 * answered (haest's loop leaves it alone, explicit_end.rs).
 */
export type Policy = (reply: Block[], stop?: string) => Block[] | null;

const cutOff = (stop?: string) => stop === "max_tokens";

/** What a variant may read besides the request: the reply the session recorded at the cut. */
export type Context = { recorded?: Block[] };

export type Variant = {
	name: string;
	about: string;
	apply: (req: Request, ctx: Context) => Request;
	/** Follow-ups after the first reply, as the loop would send them. Default: none. */
	policy?: Policy;
	maxSteps?: number;
	/** The policy is haest's quiet nudge: a reply to it that calls nothing is hidden from the user (PLAN D101), so it is not what they saw. */
	quiet?: boolean;
};

/** haest's pre-T92 texts, byte for byte: frozen as the history these replays rewrite. Haest has no EndTurn since T92; `asis` variants stay comparable only because these stay. */
export const HAEST = {
	guide:
		"End every turn with EndTurn, alone, after your final answer. A reply with no tool call is sent back to you: if you said you would do something, make that call now.",
	nudge:
		"No tool call was made. If the work for this turn is done, call EndTurn with a status. If it is not, make the calls it needs. A turn ends only on a successful EndTurn call.",
};

const clone = <T>(v: T): T => structuredClone(v);

export function mapSystem(req: Request, f: (text: string) => string): void {
	if (typeof req.system === "string") req.system = f(req.system);
	else if (Array.isArray(req.system))
		req.system = req.system.map((b) => (b.type === "text" ? { ...b, text: f(b.text as string) } : b));
}

function replaceGuide(req: Request, line: string | null): void {
	let found = false;
	mapSystem(req, (text) => {
		if (!text.includes(HAEST.guide)) return text;
		found = true;
		return line === null ? text.replace(`- ${HAEST.guide}\n`, "").replace(HAEST.guide, "") : text.replace(HAEST.guide, line);
	});
	// A post-T92 fixture has no guide to remove (haest's prompt is already
	// implicit, CC lines in the identity): removing nothing is that case.
	if (!found && line !== null) throw new Error("the captured system prompt has no EndTurn guide line");
}

/** The system prompt's text, every block joined. */
export const systemText = (r: Request) => (typeof r.system === "string" ? r.system : (r.system ?? []).map((b) => String(b.text ?? "")).join("\n"));

/** Add a paragraph at the end of the system prompt (its last text block). */
function appendSystem(req: Request, line: string): void {
	if (typeof req.system === "string") req.system = `${req.system}\n\n${line}`;
	else {
		const last = req.system?.findLast((b) => b.type === "text");
		if (!last) throw new Error("the captured request has no system text");
		last.text = `${last.text}\n\n${line}`;
	}
}

/** The system prompt's `- Tools:` line without EndTurn, wherever it sits in the list. */
function dropFromToolsLine(text: string): string {
	return text.replace(/^(- Tools: )(.*)$/m, (_, head: string, list: string) =>
		head + list.split(", ").filter((t) => t !== "EndTurn").join(", "),
	);
}

function endTurnTool(req: Request) {
	const tool = req.tools?.find((t) => t.name === "EndTurn");
	if (!tool) throw new Error("the captured request offers no EndTurn");
	return tool;
}

const isText = (b: Block) => b.type === "text" && typeof b.text === "string" && b.text.trim() !== "";
const isThinking = (b: Block) => String(b.type).includes("thinking");

/** Merge neighbours of one role; drop messages left empty, and assistant messages left with thinking only. */
function normalize(messages: ApiMessage[]): ApiMessage[] {
	return mergeRoles(messages, (_, m) => !(m.role === "assistant" && m.content.every(isThinking)));
}

/** The ids of every EndTurn call in the history. */
function endTurnIds(messages: ApiMessage[]): Set<string> {
	return new Set(messages.flatMap((m) => m.content.filter(isEndTurn).map((b) => b.id as string)));
}

const isNudge = (b: Block) => b.type === "text" && b.text === HAEST.nudge;

/** The history without the given EndTurn calls, their results, and the blocks `drop` names. */
function withoutCalls(messages: ApiMessage[], ids: Set<string>, drop: (b: Block) => boolean): ApiMessage[] {
	return normalize(
		messages.map((m) => ({
			role: m.role,
			content: m.content.filter(
				(b) =>
					!(isEndTurn(b) && ids.has(b.id as string)) &&
					!(b.type === "tool_result" && ids.has(b.tool_use_id as string)) &&
					!drop(b),
			),
		})),
	);
}

/** The history as a loop with no EndTurn would have it: no EndTurn calls, results or bounces. */
const withoutEndTurn = (messages: ApiMessage[]) => withoutCalls(messages, endTurnIds(messages), isNudge);

/** An assistant message that is a bare EndTurn: no text, nothing but thinking and EndTurn. */
const isBareEnd = (m: ApiMessage) =>
	m.role === "assistant" && m.content.some(isEndTurn) && !m.content.some(isText) && m.content.every((b) => isThinking(b) || isEndTurn(b));

/**
 * The history with the model's bare EndTurns removed, each with its result
 * and the bounce it answered, if one came right before it. `implicit` loses
 * all of those as a side effect of dropping EndTurn; this lets the EndTurn
 * protocol run on that history, so a difference between the two is the
 * protocol's alone. (EndTurns with text beside them stay: implicit keeps
 * their text.)
 */
function withoutBareEnds(messages: ApiMessage[]): ApiMessage[] {
	const bare = new Set<string>();
	const bounces = new Set<Block>();
	messages.forEach((m, i) => {
		if (!isBareEnd(m)) return;
		for (const b of m.content.filter(isEndTurn)) bare.add(b.id as string);
		for (const b of messages[i - 1]?.content.filter(isNudge) ?? []) bounces.add(b);
	});
	return withoutCalls(messages, bare, (b) => bounces.has(b));
}

/** How many bare EndTurns (no text in their message) the model sent before the cut. */
export const priorBareEnds = (messages: ApiMessage[]) => messages.filter(isBareEnd).length;

/** True when a user message holds a bounce glued to other text: a history rewrite went wrong (check.ts). */
export const gluedBounce = (m: ApiMessage) => m.role === "user" && m.content.some(isNudge) && m.content.some((b) => isText(b) && !isNudge(b));

/** A bare EndTurn (no answer text beside it) answered with an error; the loop asks again. */
export const rejectBareEnd =
	(text: string): Policy =>
	(reply, stop) => {
		const end = reply.find(isEndTurn);
		if (cutOff(stop) || !end || reply.some(isText) || reply.some((b) => b.type === "tool_use" && !isEndTurn(b))) return null;
		return [{ type: "tool_result", tool_use_id: end.id, content: text, is_error: true }];
	};

/** A reply with no tool call gets `text` back as a user message (haest's loop today, under EndTurn). */
const bounce =
	(text: string): Policy =>
	(reply, stop) =>
		cutOff(stop) || reply.some((b) => b.type === "tool_use") ? null : [{ type: "text", text }];

const WORDING_DESCRIPTION =
	"End the turn. The user reads only the text of your messages, never your thinking: write your answer to the user as text in this same message, then call EndTurn. EndTurn is the only tool call in that message, and never the whole message. Status: complete if finished, blocked if you cannot proceed, needs_input if the user must answer a question.";
const WORDING_GUIDE =
	"Every turn ends with one message that holds your answer to the user as text, followed by an EndTurn call. A message with only EndTurn shows the user nothing. A reply with no tool call is sent back to you: if you said you would do something, make that call now.";

const ANSWER_DESCRIPTION =
	"End the turn with your answer to the user. `answer` is everything the user reads for this turn (markdown): the result, what you changed, or the question you need answered. The user never sees your thinking. Status: complete if finished, blocked if you cannot proceed, needs_input if the user must answer a question. Call EndTurn alone.";

/** No EndTurn anywhere: tool, guide line, tool list, history. Then `lines` added to the system prompt. */
function implicit(req: Request, ...lines: string[]): Request {
	const r = clone(req);
	r.tools = r.tools?.filter((t) => t.name !== "EndTurn");
	replaceGuide(r, null);
	mapSystem(r, dropFromToolsLine);
	r.messages = withoutEndTurn(r.messages);
	for (const line of lines) appendSystem(r, line);
	return r;
}

/**
 * T142: a sub-agent request as haest sends it now: implicit end with Claude
 * Code's two lines (added only where the fixture's identity lacks them: a
 * post-T92 fixture carries them already), history phase-labelled as the
 * Responses route derives it.
 */
function subWithPhases(req: Request): Request {
	const r = implicit(req);
	for (const line of [CC_FINAL_LINE, CC_END_LINE]) if (!systemText(r).includes(line)) appendSystem(r, line);
	r.messages = withPhases(r.messages);
	return r;
}

/** Claude Code 2.1.327, verbatim (turn-end.md, binary @297084198). */
const CC_FINAL_LINE =
	"Text you write between tool calls may not be shown to the user. Everything the user needs from this turn, including answers, summaries, findings, conclusions, and deliverables, must be in the final text message of your turn, with no tool calls after it. Keep text between tool calls to brief status notes.";

/** Claude Code 2.1.327, verbatim (binary @297094229): when to end the turn. */
const CC_END_LINE = "End your turn when the request is done or nothing is left that you can do without them.";

/** Codex prompt.md:125, verbatim. */
const CODEX_PERSIST_LINE =
	"Please keep going until the query is completely resolved, before ending your turn and yielding back to the user. Only terminate your turn when you are sure that the problem is solved.";

/** haest's nudge with EndTurn taken out: what a "no tool call" bounce says when there is no end tool. */
const GENERIC_NUDGE =
	"No tool call was made. If the work for this turn is not done, make the calls it needs now. If it is done, reply without a tool call and the turn ends.";

/** The generic nudge, asking for nothing back when the turn is done: the user already has the answer. */
const QUIET_NUDGE =
	"No tool call was made. If you said you would do something this turn and have not, make that call now. If the turn is done, or you are waiting for the user's answer, reply with an empty message: the user already has your last message.";

/** A candidate haest guide line for the implicit end: the contract, and the one way to break it. */
const FINAL_LINE =
	"Your turn ends when you reply without a tool call, and that reply is what the user reads. Never end a turn on work you announce: a step you can take now, take before you reply; a step that needs the user, ask for it and stop.";

/** Claude Code's loop: a reply with no call and no visible text gets one re-prompt (@305038045). */
const ccEmptyReply: Policy = (reply, stop) =>
	cutOff(stop) || reply.some((b) => b.type === "tool_use") || reply.some(isText)
		? null
		: [{ type: "text", text: "[Your previous response had no visible output. Please continue and produce a user-visible response.]" }];

/**
 * T135: the history as a Responses route would have recorded it. A text block
 * in a message that also calls a tool is commentary (a progress note before
 * its call); a message with no call is a final answer. The model's real phase
 * was lost on the Chat Completions route these sessions took, so a past note
 * that ended a turn is labelled final_answer: the conservative reading.
 */
function withPhases(messages: ApiMessage[]): ApiMessage[] {
	return messages.map((m) => {
		if (m.role !== "assistant") return m;
		const phase = m.content.some((b) => b.type === "tool_use") ? "commentary" : "final_answer";
		return { ...m, content: m.content.map((b) => (b.type === "text" ? { ...b, phase } : b)) };
	});
}

/** implicit-current's request with the history phase-labelled (withPhases). */
function implicitWithPhases(req: Request): Request {
	const r = implicit(req);
	r.messages = withPhases(r.messages);
	return r;
}

/** A reply that calls nothing and whose every text block the model labelled commentary: a progress note, not an answer. */
const commentaryOnly = (reply: Block[], stop?: string) =>
	!cutOff(stop) &&
	!reply.some((b) => b.type === "tool_use") &&
	reply.some(isText) &&
	reply.filter(isText).every((b) => b.phase === "commentary");

/** Codex's shape: a sample that ends on commentary is not the answer; sample again with nothing added. */
const continueOnCommentary: Policy = (reply, stop) => (commentaryOnly(reply, stop) ? [] : null);

const COMMENTARY_NUDGE =
	"Your last message was a progress note, not a final answer, and it made no tool call, so nothing ran. Continue the task now: make the call for the step you described. If the task is finished or you need the user, write your final answer instead.";

/** The phase-gated nudge: only a commentary-only reply gets it, so a final answer or a question never does. */
const nudgeOnCommentary: Policy = (reply, stop) => (commentaryOnly(reply, stop) ? [{ type: "text", text: COMMENTARY_NUDGE }] : null);

/**
 * The phase-gated nudge, widened to an unlabelled reply: on a route whose
 * model labels its messages, a text-only reply with no phase is as unknown
 * as Chat Completions' (T135: the 3% left after phase-history were all
 * unlabelled). A final_answer is still never nudged.
 */
const nudgeUnlessFinal: Policy = (reply, stop) =>
	!cutOff(stop) &&
	!reply.some((b) => b.type === "tool_use") &&
	reply.some(isText) &&
	!reply.filter(isText).some((b) => b.phase === "final_answer")
		? [{ type: "text", text: COMMENTARY_NUDGE }]
		: null;

const TEXT_NUDGE =
	"Your last message made no tool call. If you described a step you have not taken, take it now with a tool call. If the task is finished or you need the user, reply with your final answer.";

/**
 * T135: the nudge that asks for nothing visible back when the turn is really
 * over, so a finished answer or a question is not answered twice. An empty
 * reply after it ends the turn (the user already has the last message).
 */
const QUIET_TEXT_NUDGE =
	"Your last message made no tool call, so the turn ends here unless you act. If you described a step you have not taken, take it now with a tool call. If you asked the user something, are waiting on them, or are finished, reply with an empty message: they already have your last message.";

const quietNudgeOnText: Policy = (reply, stop) =>
	cutOff(stop) || reply.some((b) => b.type === "tool_use") || !reply.some(isText) ? null : [{ type: "text", text: QUIET_TEXT_NUDGE }];

/** A nudge with no phase to gate it: every text-only reply gets it (Chat Completions has nothing better). */
const nudgeOnText: Policy = (reply, stop) =>
	cutOff(stop) || reply.some((b) => b.type === "tool_use") || !reply.some(isText) ? null : [{ type: "text", text: TEXT_NUDGE }];

const ANSWER_NUDGE =
	"No tool call was made, so the turn has not ended. If the work for this turn is done, call EndTurn with your answer and a status. If it is not, make the calls it needs.";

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
		// Past bounces read as this protocol's bounce.
		if (m.role === "user") m.content = m.content.map((b) => (isNudge(b) ? { ...b, text: ANSWER_NUDGE } : b));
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

/** Claude Code's auto-mode sub-agent end (T92 correction, binary @303899280): the report is the call's argument. */
const HANDBACK_TOOL = {
	name: "SubagentHandback",
	description:
		"Deliver your report to the agent that spawned you and end your run. `message` is the whole report: your findings, what you changed, or the question you need your caller to answer. The caller reads only `message`, never your other text. Call it alone, once, when the work is done.",
	input_schema: {
		type: "object",
		properties: {
			message: { type: "string", description: "Your full report to the caller." },
		},
		required: ["message"],
		additionalProperties: false,
	},
};

/** The guide line the handback variant adds beside CC's final-message line (T95). */
const HANDBACK_LINE =
	"You are a sub-agent: the agent that spawned you reads no text you write outside a tool call. Your run ends only when you call SubagentHandback with your full report in `message`. A reply with no tool call delivers nothing and is sent back to you.";

/** Claude Code's enforce re-prompt (@304878434), sent after a text-only or empty reply, up to 3 times (maxSteps). */
const HANDBACK_ENFORCE =
	"[handback-send-enforce] Your report has not been delivered. Call SubagentHandback({message: <your full report>}) now; the call ends your run.";

/**
 * The handback loop: a sole SubagentHandback with a message ends the run (no follow-up); any other
 * tool call also gets none (the sample stops at this decision point, scored still-working); a
 * text-only, empty or empty-message reply gets the enforce re-prompt while steps remain.
 */
const handbackEnforce: Policy = (reply, stop) => {
	if (cutOff(stop)) return null;
	const calls = reply.filter((b) => b.type === "tool_use");
	const hand = calls.find((b) => b.name === "SubagentHandback");
	if (calls.length === 1 && hand && String((hand.input as { message?: string })?.message ?? "").trim() !== "") return null;
	if (calls.length > 0 && !hand) return null;
	return [{ type: "text", text: HANDBACK_ENFORCE }];
};

/** haest's wind-down tail (wind_down/fact.rs `notice`), as the handback loop would have written it. */
const WIND_DOWN_TAIL = "end your turn with your answer";
const HANDBACK_WIND_DOWN_TAIL = "call SubagentHandback with your full report in `message`";

function subHandback(req: Request): Request {
	const r = implicit(req, CC_FINAL_LINE);
	r.tools = [...(r.tools ?? []), structuredClone(HANDBACK_TOOL)];
	appendSystem(r, HANDBACK_LINE);
	for (const m of r.messages)
		for (const b of m.content)
			if (b.type === "text" && typeof b.text === "string") b.text = b.text.replace(WIND_DOWN_TAIL, HANDBACK_WIND_DOWN_TAIL);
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
		policy: bounce(HAEST.nudge),
		maxSteps: 3,
	},
	"asis-bounce-clean": {
		name: "asis-bounce-clean",
		about: "asis-bounce on a history with the model's past bare EndTurns removed, as implicit removes them: the control for implicit",
		apply(req) {
			const r = clone(req);
			r.messages = withoutBareEnds(r.messages);
			return r;
		},
		policy: bounce(HAEST.nudge),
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
		policy: bounce(ANSWER_NUDGE),
		maxSteps: 3,
	},
	"answer-param-empty-retry": {
		name: "answer-param-empty-retry",
		about: "answer-param after the model's recorded bare end came as EndTurn{answer:\"\"} and was rejected: what does it send next?",
		apply(req, ctx) {
			const r = answerParam(req);
			const recorded = ctx.recorded;
			const end = recorded?.find(isEndTurn);
			if (!recorded || !end || recorded.some((b) => b.type === "tool_use" && !isEndTurn(b)))
				throw new Error("answer-param-empty-retry needs a scenario whose recorded reply is a sole EndTurn");
			r.messages.push(
				{
					role: "assistant",
					content: recorded
						.filter((b) => b.type !== "text")
						.map((b) => (isEndTurn(b) ? { ...b, input: { answer: "", ...(b.input as object) } } : b)),
				},
				{
					role: "user",
					content: [
						{
							type: "tool_result",
							tool_use_id: end.id,
							is_error: true,
							content:
								"EndTurn was not run: `answer` is empty, and the user reads only `answer`. The turn is still open. Call EndTurn again with your answer to the user in `answer`.",
						},
					],
				},
			);
			return r;
		},
		policy: bounce(ANSWER_NUDGE),
		maxSteps: 2,
	},
	implicit: {
		name: "implicit",
		about: "pi / OpenCode: no EndTurn tool; a reply with no tool call ends the turn, nothing else",
		apply: (req) => implicit(req),
	},
	"implicit-cc": {
		name: "implicit-cc",
		about: "Claude Code: implicit end + its final-message prompt line + its one empty-reply re-prompt",
		apply: (req) => implicit(req, CC_FINAL_LINE),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"implicit-codex": {
		name: "implicit-codex",
		about: "Codex: implicit end + its keep-going prompt line",
		apply: (req) => implicit(req, CODEX_PERSIST_LINE),
	},
	"implicit-nudge": {
		name: "implicit-nudge",
		about: "no EndTurn, but haest's bounce kept as a generic nudge: a reply with no tool call is sent back once, and a second one ends the turn",
		apply: (req) => implicit(req),
		policy: bounce(GENERIC_NUDGE),
		maxSteps: 2,
	},
	"implicit-nudge-quiet": {
		name: "implicit-nudge-quiet",
		about: "implicit-nudge whose nudge asks for an empty reply when the turn is done, so a finished turn shows one message, not two",
		apply: (req) => implicit(req),
		policy: bounce(QUIET_NUDGE),
		maxSteps: 2,
	},
	"implicit-final": {
		name: "implicit-final",
		about: "implicit + one haest guide line: the reply with no tool call ends the turn, so never end it on announced work",
		apply: (req) => implicit(req, FINAL_LINE),
	},
	"implicit-cc-end": {
		name: "implicit-cc-end",
		about: "Claude Code's whole turn end: implicit, its final-message line, its \"End your turn when...\" line, its empty-reply re-prompt",
		apply: (req) => implicit(req, CC_FINAL_LINE, CC_END_LINE),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"implicit-cc-codex": {
		name: "implicit-cc-codex",
		about: "implicit-cc plus Codex's keep-going line: Claude Code's final-message rule and re-prompt, Codex's persistence",
		apply: (req) => implicit(req, CC_FINAL_LINE, CODEX_PERSIST_LINE),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"implicit-sub": {
		name: "implicit-sub",
		about: "T95 O1: a sub-agent as claude -p ends one: implicit end, CC's two lines, its one empty-reply re-prompt; the last text is the report",
		apply: (req) => implicit(req, CC_FINAL_LINE, CC_END_LINE),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"implicit-current": {
		name: "implicit-current",
		about: "post-T92 haest as it ships: implicit end (CC lines already in the identity of a new fixture), EndTurn history stripped, CC's empty-reply re-prompt",
		apply: (req) => implicit(req),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"implicit-current-final": {
		name: "implicit-current-final",
		about: "implicit-current plus haest's never-end-on-announced-work line appended (T92 D4 candidate, unmeasured on top of CC's lines)",
		apply: (req) => implicit(req, FINAL_LINE),
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"phase-history": {
		name: "phase-history",
		about: "T135: implicit-current with each past assistant text labelled commentary (beside a call) or final_answer, as a Responses route records it",
		apply: implicitWithPhases,
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"phase-continue": {
		name: "phase-continue",
		about: "T135 O1: phase-history, and a commentary-only reply does not end the turn: sampled again with nothing added (Codex's shape), up to 2 more",
		apply: implicitWithPhases,
		policy: continueOnCommentary,
		maxSteps: 3,
	},
	"phase-nudge": {
		name: "phase-nudge",
		about: "T135 O2: phase-history, and a commentary-only reply gets a nudge (a final answer or a question never does), up to 2",
		apply: implicitWithPhases,
		policy: nudgeOnCommentary,
		maxSteps: 3,
	},
	"phase-nudge-unlabelled": {
		name: "phase-nudge-unlabelled",
		about: "T135: phase-history, and every text-only reply NOT labelled final_answer (commentary or no phase) gets the nudge, up to 2",
		apply: implicitWithPhases,
		policy: nudgeUnlessFinal,
		maxSteps: 3,
	},
	"phase-text-nudge": {
		name: "phase-text-nudge",
		about: "T135: phase-history, and every text-only reply gets the neutral nudge once (ember labels no final answer, so phase cannot gate it)",
		apply: implicitWithPhases,
		policy: nudgeOnText,
		maxSteps: 2,
	},
	"phase-quiet-nudge": {
		name: "phase-quiet-nudge",
		about: "T135: phase-history, and every text-only reply gets the quiet nudge once: act if a step is untaken, else reply empty",
		apply: implicitWithPhases,
		policy: quietNudgeOnText,
		maxSteps: 2,
		quiet: true,
	},
	"sub-phase": {
		name: "sub-phase",
		about: "T142 baseline: a sub-agent as it ships (implicit-sub: implicit end, CC's two lines, the empty-reply re-prompt), history phase-labelled as haest's Responses route derives it",
		apply: subWithPhases,
		policy: ccEmptyReply,
		maxSteps: 2,
	},
	"sub-phase-quiet-nudge": {
		name: "sub-phase-quiet-nudge",
		about: "T142: sub-phase, and a text-only reply gets the quiet nudge once; a reply to it that calls nothing is hidden, so the handback is the reply before it",
		apply: subWithPhases,
		policy: quietNudgeOnText,
		maxSteps: 2,
		quiet: true,
	},
	"text-nudge": {
		name: "text-nudge",
		about: "T135: no phase; every text-only reply gets a nudge once (what Chat Completions allows): the control for phase-nudge",
		apply: (req) => implicit(req),
		policy: nudgeOnText,
		maxSteps: 2,
	},
	"implicit-sub-handback": {
		name: "implicit-sub-handback",
		about: "T95 O2: Claude Code auto mode's SubagentHandback{message} ends the sub-agent run; text-only replies get the enforce re-prompt, up to 3",
		apply: subHandback,
		policy: handbackEnforce,
		maxSteps: 4,
	},
};
