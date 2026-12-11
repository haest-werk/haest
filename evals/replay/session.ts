// A haest session file (`~/.local/share/haest/sessions/<id>.jsonl`, or
// `~/.rclaude/haest/sessions/` for a session rclaude drives) turned back into
// the Messages API history haest sent: user text, assistant parts (thinking
// with its signature, text, tool calls) and tool results. Consecutive tool
// results and a user message after them share one user message, as the API
// requires alternating roles.

import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";

export type Block = Record<string, unknown> & { type: string };
export type ApiMessage = { role: "user" | "assistant"; content: Block[] };

type HaestPart =
	| { type: "text"; text: string }
	| { type: "thinking"; thinking: string; signature?: string; redacted?: string }
	| { type: "tool_call"; id: string; name: string; input: Record<string, unknown> };

type HaestMessage =
	| { role: "user"; content: string | Block[] }
	| { role: "assistant"; content: HaestPart[]; provider?: string; model?: string }
	| { role: "tool"; toolCallId: string; content: string | Block[]; isError?: boolean };

export type SessionMessage = { n: number; message: HaestMessage };

/**
 * A session's messages, plus where its history was rewritten: for each
 * history edit, the number of the first message after it. A replay cut after
 * one of those would need haest's replay of the edit, which this harness does
 * not do, so `historyBefore` refuses it. Compactions it does replay
 * (`events`), as haest's session/replay.rs `compact` does: the `kept` latest
 * messages stay behind the summary message.
 */
export type Session = { path: string; messages: SessionMessage[]; compactions: number[]; events: SessionEvent[] };

type SessionEvent = { kind: "message"; m: SessionMessage } | { kind: "compaction"; summary: string; kept: number };

/** haest's compaction_summary_message (crates/haest-core/src/session.rs), byte for byte. */
const compactionSummary = (summary: string): HaestMessage => ({
	role: "user",
	content: `[Earlier conversation was compacted. Summary of what happened so far:]\n\n${summary}`,
});

export function expandHome(path: string): string {
	if (path.startsWith("~/")) return `${homedir()}${path.slice(1)}`;
	// A relative path is a session committed beside the harness (T95's synthetic sub-agent sessions).
	return path.startsWith("/") ? path : resolve(import.meta.dir, path);
}

export function readSession(path: string): Session {
	const messages: SessionMessage[] = [];
	const compactions: number[] = [];
	const events: SessionEvent[] = [];
	let rewritten = false;
	for (const line of readFileSync(expandHome(path), "utf8").split("\n")) {
		if (!line.trim()) continue;
		const rec = JSON.parse(line);
		if (rec.type === "history") rewritten = true;
		if (rec.type === "compaction") events.push({ kind: "compaction", summary: String(rec.summary), kept: Number(rec.kept) });
		if (rec.type !== "message") continue;
		if (rewritten) compactions.push(rec.n);
		rewritten = false;
		const m = { n: rec.n, message: rec.message };
		messages.push(m);
		events.push({ kind: "message", m });
	}
	return { path, messages, compactions, events };
}

/** Merge neighbours of one role, after dropping the blocks `keep` rejects and messages left empty. */
export function mergeRoles(messages: ApiMessage[], keep: (b: Block, m: ApiMessage) => boolean = () => true): ApiMessage[] {
	const out: ApiMessage[] = [];
	for (const m of messages) {
		const content = m.content.filter((b) => keep(b, m));
		if (content.length === 0) continue;
		const last = out.at(-1);
		if (last?.role === m.role) last.content.push(...content);
		else out.push({ role: m.role, content: [...content] });
	}
	return out;
}

function userBlocks(content: string | Block[]): Block[] {
	return typeof content === "string" ? [{ type: "text", text: content }] : content;
}

function assistantBlock(part: HaestPart): Block {
	switch (part.type) {
		case "text":
			return { type: "text", text: part.text };
		case "thinking":
			return part.redacted
				? { type: "redacted_thinking", data: part.redacted }
				: { type: "thinking", thinking: part.thinking, signature: part.signature ?? "" };
		case "tool_call":
			return { type: "tool_use", id: part.id, name: part.name, input: part.input };
	}
}

/** The history before message `at` (exclusive), as the API reads it. */
export function historyBefore(session: Session, at: number): ApiMessage[] {
	const rewrite = session.compactions.find((n) => n <= at);
	if (rewrite !== undefined)
		throw new Error(`${session.path}: history edited before message ${rewrite}, so the history before ${at} cannot be rebuilt`);
	let live: HaestMessage[] = [];
	for (const e of session.events) {
		if (e.kind === "compaction") {
			live = [compactionSummary(e.summary), ...live.slice(live.length - Math.min(e.kept, live.length))];
			continue;
		}
		if (e.m.n >= at) break;
		live.push(e.m.message);
	}
	return mergeRoles(
		live.map((message): ApiMessage => {
				if (message.role === "assistant") return { role: "assistant", content: message.content.map(assistantBlock) };
				if (message.role === "tool")
					return {
						role: "user",
						content: [
							{
								type: "tool_result",
								tool_use_id: message.toolCallId,
								content: message.content,
								...(message.isError ? { is_error: true } : {}),
							},
						],
					};
				return { role: "user", content: userBlocks(message.content) };
			}),
	);
}

/** The message the session recorded at `at`. */
export function recordedAt(session: Session, at: number): HaestMessage | undefined {
	return session.messages.find((m) => m.n === at)?.message;
}

/** The recorded assistant message at `at` as Messages API blocks, if it is one. */
export function recordedBlocks(session: Session, at: number): Block[] | undefined {
	const m = recordedAt(session, at);
	return m?.role === "assistant" ? m.content.map(assistantBlock) : undefined;
}

/** Every provider:model that wrote an assistant message before `at`. */
export function writersBefore(session: Session, at: number): Set<string> {
	return new Set(
		session.messages
			.filter(({ n, message }) => n < at && message.role === "assistant")
			.map(({ message }) => (message.role === "assistant" ? `${message.provider ?? ""}:${message.model ?? ""}` : "")),
	);
}

/** The user's last words in a history: what a judge reads as the ask. */
export function lastUserText(messages: ApiMessage[]): string {
	return (
		[...messages]
			.reverse()
			.flatMap((m) => (m.role === "user" ? m.content.filter((b) => b.type === "text").map((b) => String(b.text)) : []))
			.at(0) ?? ""
	);
}
