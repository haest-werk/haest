import { expect, test } from "bun:test";
import { metrics } from "./metrics";

const ev = (o: object) => JSON.stringify(o);
const call = (text: string, tools: string[], usage: object) =>
	ev({ type: "assistant", message: { content: [{ type: "text", text }, ...tools.map((name) => ({ type: "tool_call", name }))], usage } });
const u1 = { input: 10, output: 5, cacheRead: 100, cacheWrite: 0, costUsd: 0.01 };
const u2 = { input: 20, output: 7, cacheRead: 0, cacheWrite: 50, costUsd: 0.02 };

test("a finished turn takes its usage from turn_end", () => {
	const m = metrics(
		[
			ev({ type: "model_start" }),
			call("", ["Code", "Read"], u1),
			ev({ type: "model_start" }),
			call("ANSWER: 1", [], u2),
			ev({ type: "turn_end", stopReason: "end_turn", usage: { input: 30, output: 12, cacheRead: 100, cacheWrite: 50, costUsd: 0.03 } }),
		].join("\n"),
	);
	expect(m).toMatchObject({ steps: 2, codeCalls: 1, directCalls: 1, directWork: 1, turnEnded: true, stopReason: "end_turn", finalText: "ANSWER: 1" });
	expect(m.costUsd).toBeCloseTo(0.03);
	expect(m.inputTokens).toBe(180);
	expect(m.outputTokens).toBe(12);
});

test("a ToolSearch is a direct call that did no work; CallTool and MCP tools did", () => {
	const m = metrics(
		[call("", ["ToolSearch"], u1), call("", ["Code"], u1), call("", ["CallTool", "mcp__inventory__stock_level", "ToolSearch"], u1), call("ANSWER: 1", [], u2)].join("\n"),
	);
	expect(m).toMatchObject({ codeCalls: 1, directCalls: 4, directWork: 2 });
});

test("a run stopped before turn_end sums its model calls' usage", () => {
	const m = metrics([ev({ type: "model_start" }), call("x", ["Code"], u1), ev({ type: "model_start" }), call("ANSWER: 1", ["Bash"], u2), "not json"].join("\n"));
	expect(m.turnEnded).toBe(false);
	expect(m.stopReason).toBeUndefined();
	expect(m.costUsd).toBeCloseTo(0.03);
	expect(m.inputTokens).toBe(180);
	expect(m.outputTokens).toBe(12);
});
