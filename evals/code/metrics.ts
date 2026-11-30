// What one run did, read from haest's `--json` events.

export interface Metrics {
	steps: number;
	codeCalls: number;
	codeErrors: number;
	innerCalls: number;
	innerFailed: number;
	directCalls: number;
	/** Direct calls that did work: all but ToolSearch, which only looks tools up. */
	directWork: number;
	inputTokens: number;
	outputTokens: number;
	costUsd: number;
	/** A `turn_end` event came: haest finished the turn. */
	turnEnded: boolean;
	stopReason?: string;
	finalText: string;
}

/**
 * How a job ended: `completed` (haest ended the turn on its own), `killed`
 * (the eval stopped it: its 6 minutes, the deadline or a ctrl-c), `crashed`
 * (it exited with no turn_end, or could not be run; `error` says why) or
 * `skipped` (never started: the deadline or a ctrl-c came first).
 */
export type Status = "completed" | "killed" | "crashed" | "skipped";

export interface Row extends Partial<Metrics> {
	label: string;
	model: string;
	task: string;
	rep: number;
	status: Status;
	/** Completed, exit 0, stop reason end_turn, and the ANSWER matched the truth. */
	pass: boolean;
	/** A pass where no direct call did the work (`directWork` is 0; a ToolSearch is fine). */
	passViaCode: boolean;
	answer?: unknown;
	exitCode?: number | null;
	wallMs?: number;
	error?: string;
	/** sha256 of the haest binary, and the full command line it ran with. */
	binSha256?: string;
	argv?: string[];
}

type Part = { type: string; name?: string; text?: string };
type Usage = { input?: number; output?: number; cacheRead?: number; cacheWrite?: number; costUsd?: number };

export function metrics(stdout: string): Metrics {
	const m: Metrics = {
		steps: 0,
		codeCalls: 0,
		codeErrors: 0,
		innerCalls: 0,
		innerFailed: 0,
		directCalls: 0,
		directWork: 0,
		inputTokens: 0,
		outputTokens: 0,
		costUsd: 0,
		turnEnded: false,
		finalText: "",
	};
	// The turn's usage, and each model call's for a run stopped before its turn_end (which sums them).
	const turns = { input: 0, output: 0, cost: 0 };
	const calls = { input: 0, output: 0, cost: 0 };
	const add = (to: typeof turns, u: Usage = {}) => {
		to.input += (u.input ?? 0) + (u.cacheRead ?? 0) + (u.cacheWrite ?? 0);
		to.output += u.output ?? 0;
		to.cost += u.costUsd ?? 0;
	};
	for (const line of stdout.split("\n")) {
		if (!line.startsWith("{")) continue;
		let ev: any;
		try {
			ev = JSON.parse(line);
		} catch {
			continue;
		}
		if (ev.type === "model_start") m.steps++;
		if (ev.type === "assistant") {
			const parts: Part[] = ev.message?.content ?? [];
			for (const p of parts) {
				if (p.type !== "tool_call") continue;
				if (p.name === "Code") m.codeCalls++;
				else {
					m.directCalls++;
					if (p.name !== "ToolSearch") m.directWork++;
				}
			}
			const text = parts.filter((p) => p.type === "text").map((p) => p.text).join("\n");
			if (text.trim()) m.finalText = text;
			add(calls, ev.message?.usage);
		}
		if (ev.type === "tool_result" && ev.call?.name === "Code") {
			if (ev.message?.isError) m.codeErrors++;
			const content = String(ev.message?.content ?? "");
			const inner = content.match(/\[(\d+) tool call\(s\):[^\]]*?(?:; (\d+) failed)?\]/);
			if (inner) {
				m.innerCalls += Number(inner[1]);
				m.innerFailed += Number(inner[2] ?? 0);
			}
		}
		if (ev.type === "turn_end") {
			add(turns, ev.usage);
			m.turnEnded = true;
			m.stopReason = ev.stopReason;
		}
	}
	const used = m.turnEnded ? turns : calls;
	m.inputTokens = used.input;
	m.outputTokens = used.output;
	m.costUsd = used.cost;
	return m;
}
