// A haest session file (`~/.local/share/haest/sessions/<id>.jsonl`, or
// `~/.rclaude/haest/sessions/` for a session rclaude drives) turned back into
// the Messages API history haest sent: user text, assistant parts (thinking
// with its signature, text, tool calls) and tool results. Consecutive tool
// results and a user message after them share one user message, as the API
// requires alternating roles.

import { readFileSync } from "node:fs";
import { homedir } from "node:os";

export type Block = Record<string, unknown> & { type: string };
export type ApiMessage = { role: "user" | "assistant"; content: Block[] };

type HaestPart =
	| { type: "text"; text: string }
	| { type: "thinking"; thinking: string; signature?: string; redacted?: string }
	| { type: "tool_call"; id: string; name: string; input: Record<string, unknown> };

type HaestMessage =
	| { role: "user"; content: string | Block[] }
	| { role: "assistant"; content: HaestPart[] }
	| { role: "tool"; toolCallId: string; content: string | Block[]; isError?: boolean };

export type SessionMessage = { n: number; message: HaestMessage };

export function expandHome(path: string): string {
	return path.startsWith("~/") ? `${homedir()}${path.slice(1)}` : path;
}

export function readSession(path: string): SessionMessage[] {
	return readFileSync(expandHome(path), "utf8")
		.split("\n")
		.filter((line) => line.trim())
		.map((line) => JSON.parse(line))
		.filter((rec) => rec.type === "message")
		.map((rec) => ({ n: rec.n, message: rec.message }));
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
export function historyBefore(messages: SessionMessage[], at: number): ApiMessage[] {
	const out: ApiMessage[] = [];
	const push = (role: ApiMessage["role"], blocks: Block[]) => {
		const last = out.at(-1);
		if (last?.role === role) last.content.push(...blocks);
		else out.push({ role, content: [...blocks] });
	};
	for (const { n, message } of messages) {
		if (n >= at) break;
		if (message.role === "assistant") push("assistant", message.content.map(assistantBlock));
		else if (message.role === "tool")
			push("user", [
				{
					type: "tool_result",
					tool_use_id: message.toolCallId,
					content: message.content,
					...(message.isError ? { is_error: true } : {}),
				},
			]);
		else push("user", userBlocks(message.content));
	}
	return out;
}

/** The assistant message the session recorded at `at`, for the report. */
export function recordedAt(messages: SessionMessage[], at: number): HaestMessage | undefined {
	return messages.find((m) => m.n === at)?.message;
}
