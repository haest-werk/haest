// A fake MCP server over stdio (newline-delimited JSON-RPC), for the eval's
// crowded-catalog task: 36 read-only tools by default, two of which answer the
// question. A larger count adds more filler, for a catalog too big to list.
// Usage: bun mcp-inventory.ts <seed> [tool count]

import { inventory } from "./fixture";

const inv = inventory(Number(process.argv[2] ?? 7));
const wanted = Number(process.argv[3] ?? 0);

type Tool = {
	name: string;
	description: string;
	inputSchema: object;
	outputSchema?: object;
	run: (args: Record<string, unknown>) => unknown;
};

const str = (description: string) => ({ type: "string", description });
const obj = (properties: Record<string, object>, required: string[] = []) => ({ type: "object", properties, required });

const tools: Tool[] = [
	{
		name: "warehouse_list",
		description: "List the warehouses that hold stock.",
		inputSchema: obj({}),
		outputSchema: obj({ warehouses: { type: "array", items: { type: "string" } } }, ["warehouses"]),
		run: () => ({ warehouses: inv.warehouses }),
	},
	{
		name: "stock_level",
		description: "Units of one SKU on hand in one warehouse.",
		inputSchema: obj({ sku: str("SKU code, e.g. SKU-104"), warehouse: str("Warehouse code from warehouse_list") }, ["sku", "warehouse"]),
		outputSchema: obj({ sku: { type: "string" }, warehouse: { type: "string" }, quantity: { type: "integer" } }, ["sku", "warehouse", "quantity"]),
		run: (a) => {
			const row = inv.stock[String(a.sku)];
			if (!row) throw new Error(`unknown sku ${a.sku}`);
			if (!(String(a.warehouse) in row)) throw new Error(`unknown warehouse ${a.warehouse}; see warehouse_list`);
			return { sku: a.sku, warehouse: a.warehouse, quantity: row[String(a.warehouse)] };
		},
	},
];

// Filler: plausible neighbours a model must skip past.
const FILLER = [
	["supplier", ["list", "get", "contacts", "rating"]],
	["shipment", ["list", "get", "track", "eta", "carrier"]],
	["purchase_order", ["list", "get", "lines", "status"]],
	["audit", ["log", "get", "diff"]],
	["sku", ["info", "search", "barcode", "dimensions", "price_history"]],
	["stock", ["movements", "reservations", "reorder_point", "forecast"]],
	["warehouse", ["info", "zones", "capacity", "staff"]],
	["return", ["list", "get", "reason_codes"]],
	["report", ["daily", "weekly"]],
] as const;
for (const [noun, verbs] of FILLER) {
	for (const verb of verbs) {
		tools.push({
			name: `${noun}_${verb}`,
			description: `${verb.replace(/_/g, " ")} for ${noun.replace(/_/g, " ")} records.`,
			inputSchema: obj({ id: str(`${noun} id`) }),
			run: () => ({ note: `no ${noun} records in this demo` }),
		});
	}
}

// More filler up to the requested count: other back-office records, same shape.
const MORE_NOUNS = ["customer", "invoice", "payment", "pallet", "bin", "picker", "route", "vehicle", "driver", "dock", "label", "batch", "lot", "vendor", "contract", "quote", "promotion", "price_list", "tax_rate", "currency", "region", "store", "terminal", "device", "user", "role", "webhook", "export", "import", "job", "alert", "metric", "dashboard", "schedule", "shift", "cycle_count"];
const MORE_VERBS = ["list", "get", "search", "history", "summary", "stats", "notes", "export"];
outer: for (const noun of MORE_NOUNS) {
	for (const verb of MORE_VERBS) {
		if (tools.length >= wanted) break outer;
		tools.push({
			name: `${noun}_${verb}`,
			description: `${verb} for ${noun.replace(/_/g, " ")} records.`,
			inputSchema: obj({ id: str(`${noun.replace(/_/g, " ")} id`) }),
			run: () => ({ note: `no ${noun} records in this demo` }),
		});
	}
}

function reply(id: unknown, result: unknown) {
	process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n");
}
function fail(id: unknown, code: number, message: string) {
	process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, error: { code, message } }) + "\n");
}

let buf = "";
process.stdin.on("data", (chunk) => {
	buf += chunk.toString();
	let nl: number;
	while ((nl = buf.indexOf("\n")) >= 0) {
		const line = buf.slice(0, nl).trim();
		buf = buf.slice(nl + 1);
		if (!line) continue;
		const msg = JSON.parse(line);
		if (msg.id === undefined) continue; // notifications
		switch (msg.method) {
			case "initialize":
				reply(msg.id, {
					protocolVersion: msg.params?.protocolVersion ?? "2025-06-18",
					capabilities: { tools: {} },
					serverInfo: { name: "inventory", version: "1.0.0" },
				});
				break;
			case "ping":
				reply(msg.id, {});
				break;
			case "tools/list":
				reply(msg.id, {
					tools: tools.map(({ run, ...t }) => ({ ...t, annotations: { readOnlyHint: true } })),
				});
				break;
			case "tools/call": {
				const tool = tools.find((t) => t.name === msg.params?.name);
				if (!tool) {
					fail(msg.id, -32602, `unknown tool ${msg.params?.name}`);
					break;
				}
				try {
					const out = tool.run(msg.params?.arguments ?? {});
					reply(msg.id, {
						content: [{ type: "text", text: JSON.stringify(out) }],
						...(tool.outputSchema ? { structuredContent: out } : {}),
					});
				} catch (e) {
					reply(msg.id, { content: [{ type: "text", text: String((e as Error).message) }], isError: true });
				}
				break;
			}
			default:
				fail(msg.id, -32601, `method not found: ${msg.method}`);
		}
	}
});
