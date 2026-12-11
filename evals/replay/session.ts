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
 * A session's messages, plus where it was compacted: for each compaction or
 * history rewrite, the number of the first message after it. A replay cut
 * after one of those would need haest's own replay of the rewrite, which this
 * harness does not do, so `historyBefore` refuses it.
 */
export type Session = { path: string; messages: SessionMessage[]; compactions: number[] };

export function expandHome(path: string): string {
	if (path.startsWith("~/")) return `${homedir()}${path.slice(1)}`;
	// A relative path is a session committed beside the harness (T95's synthetic sub-agent sessions).
	return path.startsWith("/") ? path : resolve(import.meta.dir, path);
}

export function readSession(path: string): Session {
	const messages: SessionMessage[] = [];
	const compactions: number[] = [];
	let rewritten = false;
	for (const line of readFileSync(expandHome(path), "utf8").split("\n")) {
		if (!line.trim()) continue;
		const rec = JSON.parse(line);
		if (rec.type === "compaction" || rec.type === "history") rewritten = true;
		if (rec.type !== "message") continue;
		if (rewritten) compactions.push(rec.n);
		rewritten = false;
		messages.push({ n: rec.n, message: rec.message });
	}
	return { path, messages, compactions };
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
		throw new Error(`${session.path}: compacted before message ${rewrite}, so the history before ${at} cannot be rebuilt`);
	return mergeRoles(
		session.messages
			.filter(({ n }) => n < at)
			.map(({ message }): ApiMessage => {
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
