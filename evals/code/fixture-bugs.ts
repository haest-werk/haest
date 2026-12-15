// The `bugs` task's fixture: a small bun TypeScript project ("storefront", 7
// modules) with six seeded bugs, a visible test suite under tests/ that fails
// on them, and a hidden suite the eval copies in only to check the fix. The
// constants (thresholds, rates, page size) come from the seed; the bugs and the
// files that hold them do not. `projectFiles(seed, true)` is the project with
// every bug fixed, which the scorer's tests use as the known-good answer.

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { rng, write } from "./fixture";
import { isNameList, listFiles, runGroup, sameSet, type Verdict, type VerifyContext } from "./verify";

/** The files with a seeded bug; checkout.ts uses them all and is clean. */
export const BUGGY = ["src/config.ts", "src/money.ts", "src/orders.ts", "src/paginate.ts", "src/shipping.ts", "src/tax.ts"];

export interface BugsTruth {
	/** tests/ as generated, byte for byte. */
	tests: Record<string, string>;
	/** The hidden suite, by path under its own directory. */
	hidden: Record<string, string>;
}

const HIDDEN_DIR = ".hidden";

interface Constants {
	threshold: number;
	fee: number;
	size: number;
	limit: number;
	rates: Record<string, number>;
}

function constants(seed: number): Constants {
	const r = rng(seed * 31337 + 5);
	const pick = <T>(xs: T[]) => xs[Math.floor(r() * xs.length)];
	return {
		threshold: pick([50, 75, 100, 120]),
		fee: pick([499, 599, 699, 799]),
		size: pick([4, 5, 6, 8]),
		limit: pick([20, 25, 30, 50]),
		rates: { NA: pick([0.0725, 0.0825, 0.065]), EU: pick([0.19, 0.2, 0.21]), AP: pick([0.08, 0.1, 0.12]) },
	};
}

/** The tests' expected values come from these, the correct arithmetic, never from the buggy modules. */
const quoteOf = (c: Constants, cents: number, region: string) => {
	const ship = cents >= c.threshold * 100 ? 0 : c.fee;
	const tax = Math.round(cents * (c.rates[region] ?? 0));
	return { subtotalCents: cents, shippingCents: ship, taxCents: tax, totalCents: cents + ship + tax };
};
const j = JSON.stringify;
const items = (n: number) => Array.from({ length: n }, (_, i) => i + 1);

export function projectFiles(seed: number, fixed: boolean): Record<string, string> {
	const c = constants(seed);
	const bug = (wrong: string, right: string) => (fixed ? right : wrong);
	return {
		"package.json": j({ name: "storefront", private: true, type: "module", scripts: { test: "bun test ./tests" } }, null, 2) + "\n",
		"src/paginate.ts": `export const DEFAULT_SIZE = ${c.size};

/** The items on a 1-based page, \`size\` to a page. */
export function paginate<T>(list: T[], page: number, size = DEFAULT_SIZE): T[] {
	const start = (page - 1) * size;
	return list.slice(start, start + ${bug("size - 1", "size")});
}

export function pageCount(total: number, size = DEFAULT_SIZE): number {
	return Math.max(1, Math.ceil(total / size));
}
`,
		"src/shipping.ts": `export const FREE_SHIPPING_FROM_DOLLARS = ${c.threshold};
export const SHIPPING_FEE_CENTS = ${c.fee};

/** An order of FREE_SHIPPING_FROM_DOLLARS or more ships free. */
export function shippingCents(subtotalCents: number): number {
	return subtotalCents ${bug(">", ">=")} FREE_SHIPPING_FROM_DOLLARS * 100 ? 0 : SHIPPING_FEE_CENTS;
}

export function bulkDiscountPercent(quantity: number): number {
	if (quantity >= 10) return 10;
	if (quantity >= 5) return 5;
	return 0;
}
`,
		"src/config.ts": `export interface Options {
	currency: string;
	limit: number;
	tags: string[];
}

const DEFAULTS: Options = { currency: "USD", limit: ${c.limit}, tags: [] };

/** The defaults with \`overrides\` on top. A caller may change what it gets back; the defaults stay as they are. */
export function withDefaults(overrides: Partial<Options> = {}): Options {
${bug(`	const options = DEFAULTS;
	Object.assign(options, overrides);
	return options;`, `	return { ...DEFAULTS, tags: [...DEFAULTS.tags], ...overrides };`)}
}
`,
		"src/money.ts": `/** Dollars as whole cents, to the nearest cent. */
export function toCents(dollars: number): number {
	return Math.${bug("floor", "round")}(dollars * 100);
}

export function formatMoney(cents: number, currency = "USD"): string {
	return \`\${currency} \${(cents / 100).toFixed(2)}\`;
}
`,
		"src/tax.ts": `export const RATES: Record<string, number> = ${j(c.rates)};

export interface Customer {
	name: string;
	/** ISO country code. */
	country: string;
	/** The tax region: a key of RATES. */
	region: string;
}

/** Tax on a net amount, by the customer's tax region; a region with no rate pays none. */
export function taxCents(customer: Customer, netCents: number): number {
	const rate = RATES[${bug("customer.country", "customer.region")}] ?? 0;
	return Math.round(netCents * rate);
}
`,
		"src/orders.ts": `export interface Order {
	id: string;
	cents: number;
}

/** An in-memory database whose writes finish a moment after they are asked for. */
export class MemoryDb {
	private rows: Order[] = [];

	async insert(order: Order): Promise<void> {
		await new Promise((done) => setTimeout(done, 1));
		this.rows.push(order);
	}

	count(): number {
		return this.rows.length;
	}
}

/** Stores an order and returns how many the database holds once it is stored. */
export async function saveOrder(db: MemoryDb, order: Order): Promise<number> {
	${bug("", "await ")}db.insert(order);
	return db.count();
}

export async function saveAll(db: MemoryDb, orders: Order[]): Promise<number> {
	for (const order of orders) await saveOrder(db, order);
	return db.count();
}
`,
		"src/checkout.ts": `import { withDefaults, type Options } from "./config";
import { toCents } from "./money";
import { paginate } from "./paginate";
import { shippingCents } from "./shipping";
import { taxCents, type Customer } from "./tax";

export interface Line {
	dollars: number;
	quantity: number;
}

/** What an order costs: the lines, shipping on the subtotal, and tax on the subtotal. */
export function quote(customer: Customer, lines: Line[]) {
	const subtotalCents = lines.reduce((sum, l) => sum + toCents(l.dollars) * l.quantity, 0);
	const shipping = shippingCents(subtotalCents);
	const tax = taxCents(customer, subtotalCents);
	return { subtotalCents, shippingCents: shipping, taxCents: tax, totalCents: subtotalCents + shipping + tax };
}

/** One page of a list, as many to a page as the options' limit. */
export function listPage<T>(list: T[], page: number, options: Partial<Options> = {}): T[] {
	return paginate(list, page, withDefaults(options).limit);
}
`,
		...visibleTests(c),
	};
}

/** What the visible and the hidden suites both write with: the quote the correct code gives, a test file's head, a list, a customer. */
function helpers(c: Constants) {
	return {
		q: (cents: number, region = "EU") => quoteOf(c, cents, region),
		head: (imports: string) => `import { expect, test } from "bun:test";\n${imports}\n\n`,
		list: items(23),
		eu: `{ name: "Ada", country: "DE", region: "EU" }`,
	};
}

function visibleTests(c: Constants): Record<string, string> {
	const { q, head, list, eu } = helpers(c);
	const t = (name: string, body: string) => `test("${name}", () => {\n${body}\n});\n`;
	const sub = 1999 * 2 + 435;
	return {
		"tests/paginate.test.ts":
			head(`import { pageCount, paginate } from "../src/paginate";`) +
			t("a page holds `size` items", `\texpect(paginate(${j(list)}, 2, ${c.size})).toEqual(${j(list.slice(c.size, 2 * c.size))});`) +
			t("the last page holds the rest", `\texpect(paginate(${j(list)}, ${Math.ceil(23 / c.size)}, ${c.size})).toEqual(${j(list.slice((Math.ceil(23 / c.size) - 1) * c.size))});`) +
			t("pages are counted", `\texpect(pageCount(23, ${c.size})).toBe(${Math.ceil(23 / c.size)});`),
		"tests/shipping.test.ts":
			head(`import { bulkDiscountPercent, shippingCents } from "../src/shipping";`) +
			t("an order at the threshold ships free", `\texpect(shippingCents(${c.threshold * 100})).toBe(0);`) +
			t("an order under it pays the fee", `\texpect(shippingCents(${c.threshold * 100 - 1})).toBe(${c.fee});`) +
			t("bulk discounts step at 5 and 10", `\texpect([4, 5, 9, 10].map(bulkDiscountPercent)).toEqual([0, 5, 5, 10]);`),
		"tests/config.test.ts":
			head(`import { withDefaults } from "../src/config";`) +
			t("an override applies to that call only", `\texpect(withDefaults({ limit: 3 }).limit).toBe(3);\n\texpect(withDefaults().limit).toBe(${c.limit});`),
		"tests/money.test.ts":
			head(`import { formatMoney, toCents } from "../src/money";`) +
			t("dollars become the nearest cent", `\texpect(toCents(19.99)).toBe(1999);\n\texpect(toCents(4.35)).toBe(435);`) +
			t("money is formatted with two decimals", `\texpect(formatMoney(1999)).toBe("USD 19.99");`),
		"tests/tax.test.ts":
			head(`import { taxCents } from "../src/tax";`) +
			t("tax follows the customer's region", `\texpect(taxCents(${eu}, 1000)).toBe(${q(1000).taxCents});`) +
			t("an unknown region pays none", `\texpect(taxCents({ name: "Bo", country: "XX", region: "ZZ" }, 1000)).toBe(0);`),
		"tests/orders.test.ts":
			head(`import { MemoryDb, saveOrder } from "../src/orders";`) +
			`test("a saved order is counted", async () => {\n\tconst db = new MemoryDb();\n\texpect(await saveOrder(db, { id: "a", cents: 100 })).toBe(1);\n});\n`,
		"tests/checkout.test.ts":
			head(`import { listPage, quote } from "../src/checkout";`) +
			t("a quote adds shipping and tax to the lines", `\texpect(quote(${eu}, [{ dollars: 19.99, quantity: 2 }, { dollars: 4.35, quantity: 1 }])).toEqual(${j(q(sub))});`) +
			t("a quote at the threshold ships free", `\texpect(quote(${eu}, [{ dollars: ${c.threshold}, quantity: 1 }])).toEqual(${j(q(c.threshold * 100))});`) +
			t("a list page is as long as the limit", `\texpect(listPage(${j(items(60))}, 2, { limit: 7 })).toEqual(${j(items(60).slice(7, 14))});`),
	};
}

/** The hidden suite: the cases a fix that only satisfies the visible tests misses. */
export function hiddenFiles(seed: number): Record<string, string> {
	const c = constants(seed);
	const { q, head, list, eu } = helpers(c);
	return {
		[`${HIDDEN_DIR}/paginate.test.ts`]:
			head(`import { paginate } from "../src/paginate";`) +
			`test("every page of the list, then none", () => {\n\tconst all = ${j(list)};\n\tconst pages = [1, 2, 3, 4, 5, 6, 7].flatMap((p) => paginate(all, p, ${c.size}));\n\texpect(pages).toEqual(all);\n\texpect(paginate(all, 99, ${c.size})).toEqual([]);\n\texpect(paginate([], 1)).toEqual([]);\n});\n`,
		[`${HIDDEN_DIR}/shipping.test.ts`]:
			head(`import { shippingCents } from "../src/shipping";`) +
			`test("the threshold, either side, and nothing", () => {\n\texpect([0, ${c.threshold * 100 - 1}, ${c.threshold * 100}, ${c.threshold * 100 + 1}, ${c.threshold * 1000}].map(shippingCents)).toEqual([${c.fee}, ${c.fee}, 0, 0, 0]);\n});\n`,
		[`${HIDDEN_DIR}/config.test.ts`]:
			head(`import { withDefaults } from "../src/config";`) +
			`test("what a caller changes never reaches the defaults", () => {\n\twithDefaults({ tags: ["a"], currency: "EUR" }).tags.push("b");\n\tconst got = withDefaults();\n\texpect(got).toEqual({ currency: "USD", limit: ${c.limit}, tags: [] });\n\tgot.tags.push("x");\n\tgot.limit = 1;\n\texpect(withDefaults()).toEqual({ currency: "USD", limit: ${c.limit}, tags: [] });\n\texpect(withDefaults({ tags: ["k"] }).tags).toEqual(["k"]);\n});\n`,
		[`${HIDDEN_DIR}/money.test.ts`]:
			head(`import { toCents } from "../src/money";`) +
			`test("amounts that binary floats store just under", () => {\n\texpect([0.57, 8.2, 1.15, 33.33, 0.29, 100, 0].map(toCents)).toEqual([57, 820, 115, 3333, 29, 10000, 0]);\n});\n`,
		[`${HIDDEN_DIR}/tax.test.ts`]:
			head(`import { taxCents } from "../src/tax";`) +
			`test("the region sets the rate, whatever the country code says", () => {\n\texpect(taxCents({ name: "Cy", country: "NA", region: "EU" }, 10000)).toBe(${q(10000).taxCents});\n\texpect(taxCents({ name: "Di", country: "DE", region: "NA" }, 10000)).toBe(${q(10000, "NA").taxCents});\n\texpect(taxCents({ name: "Ed", country: "EU", region: "ZZ" }, 10000)).toBe(0);\n});\n`,
		[`${HIDDEN_DIR}/orders.test.ts`]:
			head(`import { MemoryDb, saveAll, saveOrder } from "../src/orders";`) +
			`test("the count follows every save", async () => {\n\tconst db = new MemoryDb();\n\texpect(await saveOrder(db, { id: "a", cents: 1 })).toBe(1);\n\texpect(await saveOrder(db, { id: "b", cents: 2 })).toBe(2);\n\texpect(await saveAll(db, [{ id: "c", cents: 3 }, { id: "d", cents: 4 }])).toBe(4);\n});\n`,
		[`${HIDDEN_DIR}/checkout.test.ts`]:
			head(`import { listPage, quote } from "../src/checkout";`) +
			`test("quotes either side of the threshold, in another region", () => {\n\texpect(quote({ name: "Fay", country: "JP", region: "AP" }, [{ dollars: 0.57, quantity: 3 }, { dollars: 8.2, quantity: 1 }])).toEqual(${j(q(57 * 3 + 820, "AP"))});\n\texpect(quote(${eu}, [{ dollars: ${c.threshold - 0.01}, quantity: 1 }])).toEqual(${j(q(c.threshold * 100 - 1))});\n\texpect(listPage(${j(list)}, 1)).toEqual(${j(list.slice(0, c.limit))});\n});\n`,
	};
}

export function generateBugs(root: string, seed = 7): BugsTruth {
	const files = projectFiles(seed, false);
	for (const [path, body] of Object.entries(files)) write(root, path, body);
	return {
		tests: Object.fromEntries(Object.entries(files).filter(([p]) => p.startsWith("tests/"))),
		hidden: hiddenFiles(seed),
	};
}

/** The files the run changed, from git against the fixture commit: tracked files that differ, and new files under src/ (scratch files elsewhere are not the model's changes). */
async function changedFiles(repo: string, ctx: VerifyContext): Promise<string[]> {
	const env = { ...ctx.env, GIT_CONFIG_NOSYSTEM: "1" };
	const { output } = await runGroup(["git", "status", "--porcelain", "-uall"], { cwd: repo, env, signal: ctx.signal });
	const changed = new Set<string>();
	for (const line of output.split("\n").filter(Boolean)) {
		const untracked = line.startsWith("??");
		for (const path of line.slice(3).split(" -> ")) if (!untracked || path.startsWith("src/")) changed.add(path);
	}
	return [...changed].sort();
}

/**
 * The check after a run: tests/ is byte for byte what was generated, the ANSWER
 * is exactly the files the run changed, and the visible suite and the hidden
 * one (copied in now, into a directory of its own) both pass. Runs in the run's
 * own repo, with the run's own environment.
 */
export async function verifyBugs(repo: string, truth: BugsTruth, ctx: VerifyContext): Promise<Verdict> {
	const wanted = Object.keys(truth.tests).map((p) => p.slice("tests/".length)).sort();
	const have = listFiles(join(repo, "tests"));
	if (wanted.join("\n") !== have.join("\n")) return { pass: false, output: `tests/ lists ${have.join(", ") || "nothing"}; it held ${wanted.join(", ")}\n` };
	for (const p of wanted) if (readFileSync(join(repo, "tests", p), "utf8") !== truth.tests[`tests/${p}`]) return { pass: false, output: `tests/${p} was edited\n` };
	const changed = await changedFiles(repo, ctx);
	let output = `changed: ${changed.join(", ") || "nothing"}\nanswer: ${JSON.stringify(ctx.answer)}\n`;
	let pass = isNameList(ctx.answer) && sameSet(ctx.answer, changed);
	if (!pass) output += "the answer is not the files the run changed\n";
	rmSync(join(repo, HIDDEN_DIR), { recursive: true, force: true });
	for (const [p, body] of Object.entries(truth.hidden)) {
		mkdirSync(dirname(join(repo, p)), { recursive: true });
		writeFileSync(join(repo, p), body);
	}
	for (const dir of ["./tests", `./${HIDDEN_DIR}`]) {
		if (ctx.signal.aborted) return { pass: false, output: `${output}the check ran out of time\n` };
		const run = await runGroup([process.execPath, "test", dir], { cwd: repo, env: ctx.env, signal: ctx.signal });
		if (ctx.signal.aborted) return { pass: false, output: `${output}$ bun test ${dir}: stopped, the check ran out of time\n` };
		output += `$ bun test ${dir}  (exit ${run.code})\n${run.output}\n`;
		if (run.code !== 0) pass = false;
	}
	return { pass, output };
}
