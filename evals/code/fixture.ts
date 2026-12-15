// The eval's fixture: a small project with planted facts, generated from a
// seed so every run, model and binary sees the same bytes. `generate` writes
// it and returns the true answer of every task; `generateRepo` also makes it
// a git repo of its own.

import { mkdirSync, writeFileSync, chmodSync } from "node:fs";
import { join, dirname } from "node:path";

export interface Truth {
	todo: Record<string, number>;
	deadfn: string[];
	config: string[];
	orders: number;
	log: Record<string, number>;
	check: string[];
	mcp: number;
}

/** Inventory the fake MCP server serves: stock[sku][warehouse]. */
export interface Inventory {
	warehouses: string[];
	stock: Record<string, Record<string, number>>;
}

/** A seeded random stream: the same numbers for the same seed, in every fixture. */
export function rng(seed: number) {
	let a = seed >>> 0;
	return () => {
		a = (a + 0x6d2b79f5) >>> 0;
		let t = a;
		t = Math.imul(t ^ (t >>> 15), t | 1);
		t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

const DIRS = ["api", "db", "jobs", "util", "ui"];
const NOUNS = ["order", "invoice", "user", "cart", "price", "stock", "token", "report", "mail", "batch", "queue", "theme"];
const VERBS = ["load", "save", "build", "parse", "check", "sync", "format", "merge", "split", "send"];
const CONFIG_KEYS = [
	"orders.retry_limit", "orders.page_size", "orders.archive_days", "api.port", "api.timeout_ms",
	"api.rate_limit", "db.pool_size", "db.url", "db.statement_timeout", "jobs.concurrency",
	"jobs.poll_ms", "jobs.max_attempts", "mail.from", "mail.smtp_host", "ui.theme",
	"ui.page_title", "cache.ttl_s", "cache.max_items", "auth.session_days", "auth.issuer",
];

/** Writes `body` to `path` under `root`, making the directories. */
export function write(root: string, path: string, body: string) {
	const full = join(root, path);
	mkdirSync(dirname(full), { recursive: true });
	writeFileSync(full, body);
}

/** The inventory for `seed`, from its own random stream. */
export function inventory(seed: number): Inventory {
	const r = rng(seed * 7919 + 1);
	const warehouses = ["BKK-1", "SIN-2", "AMS-1", "SEA-3"];
	const stock: Inventory["stock"] = {};
	for (let s = 100; s < 140; s++) stock[`SKU-${s}`] = Object.fromEntries(warehouses.map((w) => [w, Math.floor(r() * 300)]));
	return { warehouses, stock };
}

export function generate(root: string, seed = 7): Truth {
	const r = rng(seed);
	const pick = <T>(xs: T[]) => xs[Math.floor(r() * xs.length)];
	const cap = (s: string) => s[0].toUpperCase() + s.slice(1);

	// Functions: name -> defining file. Every name is unique.
	const fns: { name: string; file: string; dir: string }[] = [];
	const used = new Set<string>();
	const files: { dir: string; file: string; mod: string }[] = [];
	for (const dir of DIRS) {
		for (let i = 0; i < 6; i++) {
			let mod = pick(NOUNS) + (i > 0 ? cap(pick(NOUNS)) : "");
			while (files.some((f) => f.dir === dir && f.mod === mod)) mod += "s";
			const file = `src/${dir}/${mod}.ts`;
			files.push({ dir, file, mod });
			const n = 2 + Math.floor(r() * 3);
			for (let k = 0; k < n; k++) {
				// Re-pick on a clash: no name is a prefix of another, so a plain search finds exactly its own.
				let name = pick(VERBS) + cap(pick(NOUNS)) + cap(dir);
				while (used.has(name)) name = pick(VERBS) + cap(pick(NOUNS)) + cap(dir);
				used.add(name);
				fns.push({ name, file, dir });
			}
		}
	}
	// Each function is called from 0..2 other files; ~1 in 5 is never called elsewhere.
	const callers = new Map<string, Set<string>>(); // file -> names it calls
	const dead: string[] = [];
	for (const fn of fns) {
		const times = r() < 0.2 ? 0 : 1 + Math.floor(r() * 2);
		if (times === 0) dead.push(fn.name);
		for (let t = 0; t < times; t++) {
			let other = pick(files);
			while (other.file === fn.file) other = pick(files);
			if (!callers.has(other.file)) callers.set(other.file, new Set());
			callers.get(other.file)!.add(fn.name);
		}
	}
	// A function is only ever called from another file, so a dead one's name appears only in its declaration.
	const todo: Record<string, number> = Object.fromEntries(DIRS.map((d) => [d, 0]));
	const configUsed = new Set<string>();
	for (const f of files) {
		const own = fns.filter((fn) => fn.file === f.file);
		const calls = [...(callers.get(f.file) ?? [])];
		const lines: string[] = [];
		const byFile = new Map<string, string[]>();
		for (const name of calls) {
			const def = fns.find((fn) => fn.name === name)!;
			const rel = def.dir === f.dir ? `./${def.file.split("/").pop()!.replace(".ts", "")}` : `../${def.dir}/${def.file.split("/").pop()!.replace(".ts", "")}`;
			if (!byFile.has(rel)) byFile.set(rel, []);
			byFile.get(rel)!.push(name);
		}
		for (const [rel, names] of byFile) lines.push(`import { ${names.join(", ")} } from "${rel}";`);
		lines.push(`import { config } from "../util/config";`, "");
		for (const fn of own) {
			if (r() < 0.45) {
				lines.push(`// TODO: ${pick(VERBS)} the ${pick(NOUNS)} path once the ${pick(NOUNS)} API settles`);
				todo[f.dir]++;
			}
			lines.push(`export function ${fn.name}(input: unknown) {`);
			if (r() < 0.5) {
				const key = pick(CONFIG_KEYS);
				configUsed.add(key);
				lines.push(`\tconst limit = config.get("${key}");`);
			}
			if (r() < 0.25) lines.push(`\tconst label = "TODO list"; // not a TODO comment`);
			if (r() < 0.3) {
				lines.push(`\t// TODO: handle the empty ${pick(NOUNS)} case`);
				todo[f.dir]++;
			}
			const mine = calls.filter(() => r() < 0.5);
			for (const c of mine) lines.push(`\t${c}(input);`);
			lines.push(`\treturn input;`, `}`, "");
		}
		// Calls this file must make but did not place in a function body yet.
		const placed = new Set(lines.join("\n").match(/\b\w+(?=\(input\);)/g) ?? []);
		const rest = calls.filter((c) => !placed.has(c));
		if (rest.length) {
			lines.push(`export function run${cap(f.mod)}${cap(f.dir)}All(input: unknown) {`);
			for (const c of rest) lines.push(`\t${c}(input);`);
			lines.push(`\treturn input;`, `}`, "");
			// This wrapper is exported and never called elsewhere either.
			dead.push(`run${cap(f.mod)}${cap(f.dir)}All`);
		}
		write(root, f.file, lines.join("\n"));
	}
	write(root, "src/util/config.ts", `export const config = { get(key: string): unknown { return key; } };\n`);

	// Config defaults: about two thirds of the keys, as TOML sections.
	const known = CONFIG_KEYS.filter(() => r() < 0.65);
	const sections = new Map<string, string[]>();
	for (const k of known) {
		const [s, key] = k.split(".");
		if (!sections.has(s)) sections.set(s, []);
		sections.get(s)!.push(`${key} = ${Math.floor(r() * 100)}`);
	}
	write(root, "config/defaults.toml", [...sections].map(([s, ks]) => `[${s}]\n${ks.join("\n")}\n`).join("\n"));
	const config = [...configUsed].filter((k) => !known.includes(k)).sort();

	// Orders.
	let orders = 0;
	const pending: string[] = [];
	const check: string[] = [];
	for (let i = 1; i <= 240; i++) {
		const id = `ord-${String(i).padStart(4, "0")}`;
		const status = pick(["active", "active", "pending", "cancelled"]);
		const region = pick(["EU", "US", "APAC"]);
		const price = 500 + Math.floor(r() * 50000);
		const items = Array.from({ length: Math.floor(r() * 4) }, () => ({ sku: `SKU-${100 + Math.floor(r() * 40)}`, qty: 1 + Math.floor(r() * 3) }));
		write(root, `data/orders/${id}.json`, JSON.stringify({ id, status, region, price_cents: price, items }, null, 2) + "\n");
		if (status === "active" && region === "EU") orders += price;
		if (status === "pending") {
			pending.push(id);
			if ((i * 31 + price) % 5 === 0 || items.length === 0) check.push(id);
		}
	}
	write(
		root,
		"scripts/check.sh",
		`#!/bin/bash
# Validates one order: scripts/check.sh <order-id>. Exits non-zero when it fails.
f="data/orders/$1.json"
[ -f "$f" ] || { echo "no such order: $1" >&2; exit 2; }
price=$(grep -o '"price_cents": [0-9]*' "$f" | grep -o '[0-9]*$')
n=$((10#\${1#ord-}))
if grep -q '"items": \\[\\]' "$f"; then echo "check failed: $1 has no items" >&2; exit 1; fi
if [ $(( (n * 31 + price) % 5 )) -eq 0 ]; then echo "check failed: $1 checksum" >&2; exit 1; fi
echo "ok $1"
`,
	);
	chmodSync(join(root, "scripts/check.sh"), 0o755);

	// The log: 20,000 lines, ERROR lines per hour, decoys with ERROR in an INFO message.
	const log: Record<string, number> = {};
	const out: string[] = [];
	for (let i = 0; i < 20000; i++) {
		const sec = Math.floor((i / 20000) * 86400);
		const hh = String(Math.floor(sec / 3600)).padStart(2, "0");
		const mm = String(Math.floor((sec % 3600) / 60)).padStart(2, "0");
		const ss = String(sec % 60).padStart(2, "0");
		const x = r();
		const level = x < 0.03 ? "ERROR" : x < 0.1 ? "WARN" : "INFO";
		const svc = pick(DIRS);
		const msg = level === "ERROR" ? `request failed: ${pick(NOUNS)} ${pick(["timeout", "refused", "invalid"])}` : r() < 0.05 ? `retried after ERROR_TIMEOUT on ${pick(NOUNS)}` : `request ok ${pick(NOUNS)}`;
		if (level === "ERROR") log[hh] = (log[hh] ?? 0) + 1;
		out.push(`2026-11-29T${hh}:${mm}:${ss}Z ${level.padEnd(5)} [${svc}] ${msg}`);
	}
	write(root, "logs/app.log", out.join("\n") + "\n");

	// Inventory behind the MCP server (which rebuilds it from the seed, so the
	// workspace holds no copy to read); the SKUs to total are in data/skus.txt.
	const { warehouses, stock } = inventory(seed);
	const skus = Object.keys(stock).filter(() => r() < 0.4).slice(0, 15);
	write(root, "data/skus.txt", skus.join("\n") + "\n");
	const mcp = skus.reduce((sum, s) => sum + warehouses.reduce((a, w) => a + stock[s][w], 0), 0);

	return { todo, deadfn: [...new Set(dead)].sort(), config, orders, log, check: check.sort(), mcp };
}

/**
 * `build` (the base fixture unless a task brings its own) as a git repo of
 * its own, so a model's git and ripgrep see the fixture and nothing around
 * it: one commit by a neutral author at a fixed date (the same hash every
 * time). Git gets PATH from the caller and nothing else: `home`, an empty
 * dir, is its HOME and XDG_CONFIG_HOME, so no user config, global ignore
 * file or hook reaches it; it reads no system config and copies no template
 * into .git.
 */
export function generateRepo(root: string, home: string, seed?: number): Truth;
export function generateRepo<T>(root: string, home: string, seed: number, build: (root: string, seed: number) => T): T;
export function generateRepo(root: string, home: string, seed = 7, build: (root: string, seed: number) => unknown = generate): unknown {
	const truth = build(root, seed);
	const env: Record<string, string> = { PATH: process.env.PATH ?? "/usr/bin:/bin", HOME: home, XDG_CONFIG_HOME: home, GIT_CONFIG_NOSYSTEM: "1" };
	const who = { NAME: "eval", EMAIL: "eval@example.com", DATE: "2026-11-29T00:00:00Z" };
	for (const [k, v] of Object.entries(who)) env[`GIT_AUTHOR_${k}`] = env[`GIT_COMMITTER_${k}`] = v;
	for (const args of [["init", "-q", "--template=", "-b", "main"], ["add", "-A"], ["commit", "-q", "--no-verify", "--no-gpg-sign", "-m", "fixture"]]) {
		const r = Bun.spawnSync(["git", ...args], { cwd: root, env, stdout: "ignore", stderr: "pipe" });
		if (r.exitCode !== 0) throw new Error(`git ${args[0]} in ${root}: ${r.stderr.toString().trim()}`);
	}
	return truth;
}
