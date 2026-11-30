// What one run did, read from haest's `--json` events.

export interface Metrics {
	steps: number;
	codeCalls: number;
	codeErrors: number;
	innerCalls: number;
	innerFailed: number;
	directCalls: number;
	inputTokens: number;
	outputTokens: number;
	costUsd: number;
	stopReason?: string;
	finalText: string;
}

export interface Row extends Partial<Metrics> {
	label: string;
	model: string;
	task: string;
	rep: number;
	pass: boolean;
	answer?: unknown;
	killed?: boolean;
	exitCode?: number | null;
	wallMs?: number;
	error?: string;
}

type Part = { type: string; name?: string; text?: string };

export function metrics(stdout: string): Metrics {
	const m: Metrics = {
		steps: 0,
		codeCalls: 0,
		codeErrors: 0,
		innerCalls: 0,
		innerFailed: 0,
		directCalls: 0,
		inputTokens: 0,
		outputTokens: 0,
		costUsd: 0,
		finalText: "",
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
			for (const p of parts) if (p.type === "tool_call") p.name === "Code" ? m.codeCalls++ : m.directCalls++;
			const text = parts.filter((p) => p.type === "text").map((p) => p.text).join("\n");
			if (text.trim()) m.finalText = text;
		}
		if (ev.type === "tool_result" && ev.call?.name === "Code") {
			if (ev.message?.isError) m.codeErrors++;
			const content = String(ev.message?.content ?? "");
			const calls = content.match(/\[(\d+) tool call\(s\):[^\]]*?(?:; (\d+) failed)?\]/);
			if (calls) {
				m.innerCalls += Number(calls[1]);
				m.innerFailed += Number(calls[2] ?? 0);
			}
		}
		if (ev.type === "turn_end") {
			const u = ev.usage ?? {};
			m.inputTokens += (u.input ?? 0) + (u.cacheRead ?? 0) + (u.cacheWrite ?? 0);
			m.outputTokens += u.output ?? 0;
			m.costUsd += u.costUsd ?? 0;
			m.stopReason = ev.stopReason;
		}
	}
	return m;
}
