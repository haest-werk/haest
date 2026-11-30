import { expect, test } from "bun:test";
import { metrics, outcome } from "./metrics";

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

// A provider error as haest reports it (recorded against a server answering 429): the turn ends, stop reason "error", exit 1.
const zero = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0 };
const rateLimited = [
	ev({ type: "model_start", provider: "openrouter", model: "anthropic/claude-haiku-5.5" }),
	ev({ type: "assistant", message: { content: [], usage: zero, stopReason: "error", errorMessage: "429 Rate limit exceeded" } }),
	ev({ type: "turn_end", stopReason: "error", usage: zero, error: "429 Rate limit exceeded" }),
].join("\n");
const ended = (answer: string, tools: string[]) =>
	metrics([call("", tools, u1), call(answer, [], u2), ev({ type: "turn_end", stopReason: "end_turn", usage: u2 })].join("\n"));

test("a turn that ends on a provider error is errored, with its error, not a completed fail", () => {
	const m = metrics(rateLimited);
	expect(m).toMatchObject({ turnEnded: true, stopReason: "error", turnError: "429 Rate limit exceeded", steps: 1, costUsd: 0 });
	expect(outcome(m, false, 1, false)).toEqual({ status: "errored", pass: false, passViaCode: false });
});

test("status: killed by the eval, crashed with no turn_end, completed otherwise", () => {
	const m = ended("ANSWER: 1", ["Code"]);
	expect(outcome(m, true, null, true).status).toBe("killed");
	expect(outcome(metrics(call("ANSWER: 1", [], u1)), false, 1, true).status).toBe("crashed");
	expect(outcome(m, false, 0, true)).toEqual({ status: "completed", pass: true, passViaCode: true });
	expect(outcome(m, false, 1, true).pass).toBe(false);
	expect(outcome(m, false, 0, false).pass).toBe(false);
});

test("pass via Code needs a Code call and no direct work", () => {
	expect(outcome(ended("ANSWER: 1", []), false, 0, true)).toEqual({ status: "completed", pass: true, passViaCode: false });
	expect(outcome(ended("ANSWER: 1", ["ToolSearch", "Code"]), false, 0, true).passViaCode).toBe(true);
	expect(outcome(ended("ANSWER: 1", ["Code", "Bash"]), false, 0, true).passViaCode).toBe(false);
});
