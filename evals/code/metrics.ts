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
	/** The turn_end's error, when the turn ended on one (stop reason `error`: a provider's 429, a bad key, an unknown model). */
	turnError?: string;
	finalText: string;
}

/**
 * How a job ended: `completed` (haest ended the turn on its own), `errored`
 * (haest ended the turn on an error, such as the provider's; `error` says
 * which), `killed` (the eval stopped it: the task's run limit, the deadline, a
 * signal to run.ts), `crashed` (it exited with no turn_end, or could not be
 * run; `error` says why) or `skipped` (never started: the deadline or a
 * signal came first).
 */
export type Status = "completed" | "errored" | "killed" | "crashed" | "skipped";

export interface Row extends Partial<Metrics> {
	label: string;
	model: string;
	task: string;
	rep: number;
	status: Status;
	/** Completed, exit 0, stop reason end_turn, and the ANSWER matched the truth. */
	pass: boolean;
	/** A pass that called Code and where no direct call did the work (`directWork` is 0; a ToolSearch is fine). */
	passViaCode: boolean;
	answer?: unknown;
	/** For a task with a check that runs the model's code (bugs): whether it passed. */
	verified?: boolean;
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
			if (ev.error) m.turnError = String(ev.error);
		}
	}
	const used = m.turnEnded ? turns : calls;
	m.inputTokens = used.input;
	m.outputTokens = used.output;
	m.costUsd = used.cost;
	return m;
}

/** A finished run's status, pass and pass via Code, from its events, whether the eval killed it, its exit code, and whether its ANSWER matched. */
export function outcome(m: Metrics, killed: boolean, exitCode: number | null, matched: boolean): Pick<Row, "status" | "pass" | "passViaCode"> {
	const status: Status = killed ? "killed" : !m.turnEnded ? "crashed" : m.stopReason === "error" ? "errored" : "completed";
	const pass = status === "completed" && exitCode === 0 && m.stopReason === "end_turn" && matched;
	return { status, pass, passViaCode: pass && m.codeCalls > 0 && m.directWork === 0 };
}
