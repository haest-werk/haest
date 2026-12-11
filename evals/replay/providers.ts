// One model call, on Anthropic's Messages API or on OpenRouter's chat
// completions. The request is always held in Messages API shape (what
// capture.ts records and the variants rewrite); for OpenRouter it is
// translated on the way out and the reply translated back, so the
// classifier and the loop policies see one shape.
//
// A model is named the way haest names it: `anthropic:<id>` or
// `openrouter:<slug>`. A bare id is Anthropic's.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { type ApiMessage, type Block, mergeRoles } from "./session.ts";
import type { Request } from "./variants.ts";

/** `stop` is Anthropic's stop_reason; OpenRouter's finish_reason is mapped onto it ("length" is "max_tokens"). */
export type Reply = { content: Block[]; usage: Record<string, number>; usd: number; stop: string };

/**
 * `opencode-go`: opencode.ai's Go gateway over Chat Completions, the route
 * haest's `type: "openai"` entry takes today. `opencode-responses`: the same
 * gateway over the Responses API, the route OpenCode itself takes for Muse
 * models (its catalog lists every `muse-*` under `responses`), where each
 * assistant message carries `phase: commentary | final_answer` (T135).
 */
export type Target = { provider: "anthropic" | "openrouter" | "opencode-go" | "opencode-responses"; model: string };

const PROVIDERS = ["anthropic", "openrouter", "opencode-go", "opencode-responses"] as const;

export function target(spec: string): Target {
	const [head, ...rest] = spec.split(":");
	const provider = PROVIDERS.find((p) => p === head);
	if (rest.length && provider) return { provider, model: rest.join(":") };
	return { provider: "anthropic", model: spec };
}

type Price = { input: number; cachedInput: number; output: number; cacheWrite: number };
const catalog = JSON.parse(readFileSync(resolve(import.meta.dir, "../../crates/haest-providers/catalog/models.json"), "utf8"));
function anthropicPrice(model: string): Price {
	for (const g of catalog.groups)
		for (const m of g.models) if (m.spec === `anthropic:${model}` && m.pricing) return m.pricing;
	throw new Error(`no catalog price for anthropic:${model}`);
}

async function post(url: string, headers: Record<string, string>, body: unknown): Promise<Record<string, any>> {
	for (let attempt = 0; ; attempt++) {
		let res: Response;
		let text: string;
		try {
			res = await fetch(url, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });
			text = await res.text();
		} catch (e) {
			// A dropped connection or a reset: the call may not have run, so try again.
			if (attempt < 4) {
				await Bun.sleep(2000 * 2 ** attempt);
				continue;
			}
			throw e;
		}
		let json: Record<string, any> = {};
		try {
			json = JSON.parse(text);
		} catch {
			json = { raw: text.slice(0, 600) };
		}
		if (res.ok && !json.error) return json;
		if ((res.status === 429 || res.status >= 500 || json.error?.code === 429) && attempt < 4) {
			await Bun.sleep(2000 * 2 ** attempt);
			continue;
		}
		throw new Error(`HTTP ${res.status}: ${JSON.stringify(json).slice(0, 600)}`);
	}
}

async function anthropic(req: Request, headers: Record<string, string>): Promise<Reply> {
	const key = process.env.ANTHROPIC_API_KEY;
	if (!key) throw new Error("ANTHROPIC_API_KEY is not set (pass it by reference: $(key HAEST_CLAUDE_KEY))");
	// Before the call: a model with no price would be paid for and then not counted.
	const p = anthropicPrice(req.model);
	const body = await post(
		"https://api.anthropic.com/v1/messages",
		{
			"anthropic-version": headers["anthropic-version"] ?? "2023-06-01",
			...(headers["anthropic-beta"] ? { "anthropic-beta": headers["anthropic-beta"] } : {}),
			"x-api-key": key,
		},
		req,
	);
	const u = body.usage;
	const usd =
		((u.input_tokens ?? 0) * p.input +
			(u.cache_read_input_tokens ?? 0) * p.cachedInput +
			(u.cache_creation_input_tokens ?? 0) * p.cacheWrite +
			(u.output_tokens ?? 0) * p.output) /
		1e6;
	return { content: body.content, usage: u, usd, stop: body.stop_reason };
}

/** A Messages API tool_result's content as the plain text chat completions takes. */
function resultText(content: unknown): string {
	if (typeof content === "string") return content;
	if (Array.isArray(content))
		return content.map((b) => (b?.type === "text" ? b.text : `[${b?.type ?? "part"} omitted]`)).join("\n");
	return JSON.stringify(content ?? "");
}

/** Messages API history as chat completions messages. Thinking does not cross providers. */
export function toChat(system: Request["system"], messages: ApiMessage[]): Record<string, unknown>[] {
	const sys = typeof system === "string" ? system : (system ?? []).map((b) => String(b.text ?? "")).join("\n\n");
	const out: Record<string, unknown>[] = sys ? [{ role: "system", content: sys }] : [];
	for (const m of messages) {
		if (m.role === "assistant") {
			const text = m.content.filter((b) => b.type === "text").map((b) => String(b.text)).join("\n\n");
			const calls = m.content
				.filter((b) => b.type === "tool_use")
				.map((b) => ({ id: b.id, type: "function", function: { name: b.name, arguments: JSON.stringify(b.input ?? {}) } }));
			if (!text && calls.length === 0) continue;
			out.push({ role: "assistant", content: text || null, ...(calls.length ? { tool_calls: calls } : {}) });
			continue;
		}
		for (const b of m.content.filter((b) => b.type === "tool_result"))
			out.push({ role: "tool", tool_call_id: b.tool_use_id, content: resultText(b.content) });
		const text = m.content.filter((b) => b.type === "text").map((b) => String(b.text)).join("\n\n");
		if (text) out.push({ role: "user", content: text });
	}
	return out;
}

async function openrouter(req: Request): Promise<Reply> {
	const key = process.env.OPENROUTER_API_KEY;
	if (!key) throw new Error("OPENROUTER_API_KEY is not set (pass it by reference: $(key OPENROUTER_API_KEY))");
	const body = await post(
		"https://openrouter.ai/api/v1/chat/completions",
		{ authorization: `Bearer ${key}` },
		{
			model: req.model,
			max_tokens: req.max_tokens,
			messages: toChat(req.system, req.messages),
			tools: (req.tools ?? []).map((t) => ({
				type: "function",
				function: { name: t.name, description: t.description, parameters: t.input_schema },
			})),
			reasoning: { exclude: false },
			usage: { include: true },
		},
	);
	const msg = body.choices?.[0]?.message ?? {};
	const content: Block[] = [];
	if (msg.reasoning) content.push({ type: "thinking", thinking: String(msg.reasoning) });
	if (msg.content) content.push({ type: "text", text: String(msg.content) });
	for (const c of msg.tool_calls ?? []) {
		let input: unknown = {};
		try {
			input = JSON.parse(c.function?.arguments || "{}");
		} catch {
			input = { _unparsed: c.function?.arguments };
		}
		content.push({ type: "tool_use", id: c.id, name: c.function?.name, input });
	}
	const u = body.usage ?? {};
	return {
		content,
		usage: { input_tokens: u.prompt_tokens ?? 0, output_tokens: u.completion_tokens ?? 0 },
		usd: Number(u.cost ?? 0),
		stop: body.choices?.[0]?.finish_reason === "length" ? "max_tokens" : (body.choices?.[0]?.finish_reason ?? ""),
	};
}

const OPENCODE_GO = "https://opencode.ai/inference/go/openai/v1";

/** The gateway refuses a request without a session id (haest sends one per session: registry/custom/options.rs). */
function opencodeHeaders(): Record<string, string> {
	const key = process.env.OPENCODE_API_KEY;
	if (!key) throw new Error("OPENCODE_API_KEY is not set (pass it by reference: $(key HAEST_OPENCODE_API_KEY))");
	return { authorization: `Bearer ${key}`, "x-opencode-session": `replay-${crypto.randomUUID()}` };
}

/** haest's `type: "openai"` route: Chat Completions, no message phase in either direction. */
async function opencodeChat(req: Request): Promise<Reply> {
	const body = await post(`${OPENCODE_GO}/chat/completions`, opencodeHeaders(), {
		model: req.model,
		max_tokens: req.max_tokens,
		messages: toChat(req.system, req.messages),
		tools: (req.tools ?? []).map((t) => ({
			type: "function",
			function: { name: t.name, description: t.description, parameters: t.input_schema },
		})),
		...(req.effort ? { reasoning_effort: req.effort } : {}),
	});
	const msg = body.choices?.[0]?.message ?? {};
	const content: Block[] = [];
	const reasoning = msg.reasoning_content ?? msg.reasoning;
	if (reasoning) content.push({ type: "thinking", thinking: String(reasoning) });
	if (msg.content) content.push({ type: "text", text: String(msg.content) });
	for (const c of msg.tool_calls ?? []) content.push(toolUse(c.id, c.function?.name, c.function?.arguments));
	const u = body.usage ?? {};
	return {
		content,
		usage: { input_tokens: u.prompt_tokens ?? 0, output_tokens: u.completion_tokens ?? 0 },
		usd: Number(u.cost ?? 0),
		stop: body.choices?.[0]?.finish_reason === "length" ? "max_tokens" : (body.choices?.[0]?.finish_reason ?? ""),
	};
}

function toolUse(id: unknown, name: unknown, args: unknown): Block {
	let input: unknown = {};
	try {
		input = JSON.parse(String(args || "{}"));
	} catch {
		input = { _unparsed: args };
	}
	return { type: "tool_use", id: String(id), name: String(name), input };
}

/** Muse models refuse a commentary phase on text that follows a call in its message (OpenCode open-responses.ts:598-601). */
const rejectsPendingCommentary = (model: string) => /(?:^|\/)muse-/i.test(model);

/**
 * Messages API history as Responses input items. An assistant text block keeps
 * its `phase` when it has one (the `phase-history` variants set it); thinking
 * does not cross protocols. Mirrors OpenCode's lowerMessages for the parts a
 * haest history holds.
 */
export function toResponses(model: string, messages: ApiMessage[]): Record<string, unknown>[] {
	const out: Record<string, unknown>[] = [];
	for (const m of messages) {
		if (m.role === "assistant") {
			let called = false;
			for (const b of m.content) {
				if (b.type === "text" && String(b.text).trim()) {
					const declared = b.phase as string | undefined;
					const phase = called && declared === "commentary" && rejectsPendingCommentary(model) ? undefined : declared;
					out.push({
						type: "message",
						role: "assistant",
						status: "completed",
						content: [{ type: "output_text", text: String(b.text) }],
						...(phase ? { phase } : {}),
					});
				} else if (b.type === "tool_use") {
					called = true;
					out.push({ type: "function_call", call_id: b.id, name: b.name, arguments: JSON.stringify(b.input ?? {}) });
				}
			}
			continue;
		}
		for (const b of m.content.filter((b) => b.type === "tool_result"))
			out.push({ type: "function_call_output", call_id: b.tool_use_id, output: resultText(b.content) });
		const text = m.content.filter((b) => b.type === "text").map((b) => String(b.text)).join("\n\n");
		if (text) out.push({ type: "message", role: "user", content: [{ type: "input_text", text }] });
	}
	return out;
}

/** OpenCode's route for Muse: the Responses API; a reply's text blocks carry the model's `phase`. */
async function opencodeResponses(req: Request): Promise<Reply> {
	const sys = typeof req.system === "string" ? req.system : (req.system ?? []).map((b) => String(b.text ?? "")).join("\n\n");
	const body = await post(`${OPENCODE_GO}/responses`, opencodeHeaders(), {
		model: req.model,
		max_output_tokens: req.max_tokens,
		instructions: sys,
		input: toResponses(req.model, req.messages),
		tools: (req.tools ?? []).map((t) => ({ type: "function", name: t.name, description: t.description, parameters: t.input_schema })),
		...(req.effort ? { reasoning: { effort: req.effort } } : {}),
	});
	const content: Block[] = [];
	for (const item of body.output ?? []) {
		if (item.type === "reasoning") {
			const summary = (item.summary ?? []).map((s: { text?: string }) => s.text ?? "").join("\n");
			content.push({ type: "thinking", thinking: summary });
		} else if (item.type === "message") {
			const text = (item.content ?? []).map((c: { text?: string }) => c.text ?? "").join("");
			content.push({ type: "text", text, ...(item.phase ? { phase: item.phase } : {}) });
		} else if (item.type === "function_call") content.push(toolUse(item.call_id, item.name, item.arguments));
	}
	const u = body.usage ?? {};
	return {
		content,
		usage: { input_tokens: u.input_tokens ?? 0, output_tokens: u.output_tokens ?? 0 },
		usd: Number(u.cost ?? 0),
		stop: body.incomplete_details?.reason === "max_output_tokens" ? "max_tokens" : String(body.status ?? ""),
	};
}

export function call(t: Target, req: Request, headers: Record<string, string>): Promise<Reply> {
	const r = { ...req, model: t.model };
	switch (t.provider) {
		case "anthropic":
			return anthropic(r, headers);
		case "openrouter":
			return openrouter(r);
		case "opencode-go":
			return opencodeChat(r);
		case "opencode-responses":
			return opencodeResponses(r);
	}
}

/** Drop every thinking block: another model cannot verify its signatures. */
export function stripThinking(messages: ApiMessage[]): ApiMessage[] {
	return mergeRoles(messages, (b) => !String(b.type).includes("thinking"));
}

/**
 * Whether a turn-ending reply announces work it did not do ("I'm checking X",
 * "let me look") -- T78's failure. Judged by a cheap model, for the eval only:
 * haest itself never reads reply text to decide anything.
 */
export type Verdict = { promise: boolean | null; quote: string; usd: number };

const JUDGE_SYSTEM = `You grade the LAST message of an AI coding agent's turn. The turn is over: after this message the agent does nothing until the user writes again.

promise: true -- the message says the agent itself is doing, starting, or about to do some work, with no condition on the user, so that work will never happen. Examples:
- "I'm checking how the catalog is generated."
- "Next: I'll add the row to models.json."
- "Starting A1 now, in a new worktree."
- "Let me look at the tests first."
- "First I'll check whether the file is generated."

promise: false -- everything else. In particular:
- it reports results or answers the question;
- it asks the user something, or offers options;
- any work it names waits on the user: "Once you answer, I'll build it", "If you say go, I do the change", "Plan, on your go: 1. ...", "Say the word and I'll start", "Tell me the path and I'll add it";
- it names steps for the user to take.

Reply with JSON only: {"promise": bool, "quote": "the words that decided it, or empty"}.`;

/** `promise` is null when the judge's reply did not parse: counted apart, never as "no promise". */
export async function judgePromise(userAsk: string, answer: string): Promise<Verdict> {
	const judge: Request = {
		model: "claude-haiku-5-5",
		max_tokens: 1000,
		// No temperature: Claude 5 models refuse it. judge-test.ts measures how stable the verdicts are.
		thinking: { type: "disabled" },
		system: JUDGE_SYSTEM,
		messages: [
			{
				role: "user",
				content: [{ type: "text", text: `The user's last message:\n<ask>${userAsk.slice(0, 2000)}</ask>\n\nThe agent's turn-ending message:\n<final>${answer.length > 6000 ? `[...]${answer.slice(-6000)}` : answer}</final>` }],
			},
		],
	};
	const reply = await call({ provider: "anthropic", model: "claude-haiku-5-5" }, judge, {});
	const text = reply.content.filter((b) => b.type === "text").map((b) => String(b.text)).join("");
	try {
		const v = JSON.parse(text.match(/\{[\s\S]*\}/)?.[0] ?? "");
		if (typeof v.promise !== "boolean") throw new Error("no boolean promise");
		return { promise: v.promise, quote: String(v.quote ?? ""), usd: reply.usd };
	} catch {
		return { promise: null, quote: `unparsed (${reply.stop}): ${text.slice(0, 120)}`, usd: reply.usd };
	}
}
