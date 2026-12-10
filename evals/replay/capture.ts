// Capture the exact Messages API request a haest binary sends, without
// calling a model: a local server stands in for api.anthropic.com, saves the
// first request body and answers 400. The capture is the replay's base: the
// system prompt, the tools with their descriptions, thinking and every other
// field as that binary and profile build them.
//
//   bun evals/replay/capture.ts --out fixtures/claude-profile.request.json \
//     -- ~/.cargo/bin/haest -p --profile claude -C ~/projects/haest -m anthropic:claude-sonnet-5-5 hi
//
// The haest run gets ANTHROPIC_BASE_URL pointed here and a dummy key, so it
// reaches nothing else. Port: REPLAY_CAPTURE_PORT, default 4877.

import { mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";

const args = process.argv.slice(2);
const sep = args.indexOf("--");
const outFlag = args.indexOf("--out");
if (sep < 0 || outFlag < 0 || outFlag > sep) {
	console.error("usage: capture.ts --out <file> -- <haest command...>");
	process.exit(2);
}
const out = resolve(import.meta.dir, args[outFlag + 1]);
const command = args.slice(sep + 1);
// `--env <file>`: extra variables for the haest run, a JSON object. A host's
// HAEST_APPEND_SYSTEM_PROMPT, HAEST_MCP_CONFIG and HAEST_WORKSPACE change the
// prompt and the tools, so a capture of a session a host drove needs them.
// `ps eww` writes a newline as \012: such escapes are read back.
const envFlag = args.indexOf("--env");
const extraEnv: Record<string, string> =
	envFlag >= 0 && envFlag < sep
		? Object.fromEntries(
				Object.entries(JSON.parse(await Bun.file(resolve(args[envFlag + 1])).text())).map(([k, v]) => [
					k,
					String(v).replace(/\\([0-7]{3})/g, (_, o) => String.fromCharCode(Number.parseInt(o, 8))),
				]),
			)
		: {};
const port = Number(process.env.REPLAY_CAPTURE_PORT ?? 4877);

let captured: string | undefined;
// The headers that change what the model gets (betas, version); never the key.
let headers: Record<string, string> = {};
const server = Bun.serve({
	port,
	hostname: "127.0.0.1",
	async fetch(req) {
		const body = await req.text();
		const path = new URL(req.url).pathname;
		// Only a real turn's request: haest may also count tokens or pre-warm.
		if (!captured && path.endsWith("/v1/messages") && body.includes('"messages"')) {
			captured = body;
			// The key travels as x-api-key or authorization, never under anthropic-*.
			headers = Object.fromEntries([...req.headers].filter(([k]) => k.startsWith("anthropic-")));
		}
		return Response.json(
			{ type: "error", error: { type: "invalid_request_error", message: "capture only" } },
			{ status: 400 },
		);
	},
});

const child = Bun.spawn(command, {
	env: {
		...process.env,
		...extraEnv,
		ANTHROPIC_BASE_URL: `http://127.0.0.1:${port}`,
		ANTHROPIC_API_KEY: "capture-only",
	},
	stdout: "ignore",
	stderr: "ignore",
});
const timer = setTimeout(() => child.kill(), 30_000);
await child.exited;
clearTimeout(timer);
server.stop(true);

if (!captured) {
	console.error("no /v1/messages request was captured");
	process.exit(1);
}
mkdirSync(dirname(out), { recursive: true });
const req = JSON.parse(captured);
await Bun.write(out, `${JSON.stringify({ ...req, _headers: headers }, null, 2)}\n`);
console.log(`headers: ${JSON.stringify(headers)}`);
const tools = (req.tools ?? []).map((t: { name: string }) => t.name);
console.log(`${out}: model ${req.model}, ${tools.length} tools, thinking ${JSON.stringify(req.thinking)}`);
console.log(`tools: ${tools.join(", ")}`);
