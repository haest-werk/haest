// The `bugs` task's fixture: a small bun TypeScript project ("storefront", 16
// modules) with twelve seeded bugs, a SPEC.md that says how every module must
// behave, a visible test suite under tests/ that shows only half of the bugs,
// and a hidden suite the eval copies in only to check the fix. The constants
// (thresholds, rates, page size) come from the seed; the bugs and the files that
// hold them do not. `projectFiles(seed, true)` is the project with every bug
// fixed, which the scorer's tests use as the known-good answer.
//
// What makes it hard:
//  - six bugs show in the visible tests; six are only in SPEC.md (and the hidden suite);
//  - two interact: coupon.ts and cart.ts are wrong in a way that cancels, and the
//    visible cart test passes until the first of them is fixed (it then fails on
//    the other);
//  - two things look wrong and are right (loyalty.ts rounds down on purpose,
//    pageCount gives an empty list one page): "fixing" either fails the hidden suite;
//  - the shallow fix of config.ts passes the visible tests and fails the hidden one.
//
// The hidden suite is never written into the repo a run gets: `hiddenFiles` is
// in memory, and verify copies it in after haest has ended its turn.

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { rng, write } from "./fixture";
import { isNameList, listFiles, runGroup, sameSet, type Verdict, type VerifyContext } from "./verify";

/** The bugs shown by the visible tests, one per file. */
export const VISIBLE_BUGS = ["src/config.ts", "src/money.ts", "src/orders.ts", "src/paginate.ts", "src/shipping.ts", "src/tax.ts"];
/** The interacting pair: coupon.ts is wrong and cart.ts is wrong the other way, so the visible cart test passes until one is fixed. */
export const PAIR_BUGS = ["src/cart.ts", "src/coupon.ts"];
/** The bugs only SPEC.md (and the hidden suite) shows. */
export const SPEC_BUGS = ["src/dates.ts", "src/inventory.ts", "src/search.ts", "src/slug.ts"];
/** The files with a seeded bug; the other modules (checkout, cache, ids, loyalty) are clean. */
export const BUGGY = [...VISIBLE_BUGS, ...PAIR_BUGS, ...SPEC_BUGS].sort();

export interface BugsTruth {
	/** tests/ as generated, byte for byte. */
	tests: Record<string, string>;
	/** SPEC.md as generated, byte for byte. */
	spec: string;
	/** The hidden suite, by path under its own directory. */
	hidden: Record<string, string>;
}

const HIDDEN_DIR = ".hidden";
const SPEC = "SPEC.md";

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

/** SPEC.md: how every module must behave. `~` stands for a backtick. */
function specOf(c: Constants): string {
	const pct = (x: number) => `${Math.round(x * 10000) / 100}%`;
	return `# storefront: how it must behave

Every rule below holds for the code in src/. The tests in tests/ check some of them; the rest are checked
elsewhere, so read this before deciding what is right. Money is whole cents unless a function says dollars.
Where code looks odd and a rule here says that is how it works, it stays as it is.

## paginate.ts
- ~paginate(list, page, size)~ returns the items on page ~page~ (1-based), ~size~ to a page; the default size is ${c.size}.
  A page past the end is empty.
- ~pageCount(total, size)~ is the number of pages for ~total~ items. A list with no items still has one page:
  ~pageCount(0)~ is 1.

## shipping.ts
- An order of ${c.threshold} dollars or more ships free; under that, shipping is ${c.fee} cents. The threshold itself is free.
- ~bulkDiscountPercent(quantity)~: 10 for 10 or more, 5 for 5 to 9, else 0.

## config.ts
- ~withDefaults(overrides)~ is the defaults (currency "USD", limit ${c.limit}, tags empty) with ~overrides~ on top.
  What a caller does to the object it gets back, including pushing onto its ~tags~, never reaches the defaults
  or any other caller.

## money.ts
- ~toCents(dollars)~ is dollars as whole cents, to the NEAREST cent (0.57 dollars is 57 cents).
- ~formatMoney(cents)~ is the currency code, a space and the amount with two decimals: "USD 19.99".

## tax.ts
- ~taxCents(customer, netCents)~ is ~netCents~ times the rate of the customer's tax REGION (not their country),
  rounded to the nearest cent. Rates: ${Object.entries(c.rates).map(([k, v]) => `${k} ${pct(v)}`).join(", ")}. A region with no rate pays no tax.

## orders.ts
- ~saveOrder(db, order)~ stores the order and returns how many orders the database holds once it is stored.
  ~saveAll~ stores them in order and returns the final count. A database write finishes a moment after it is asked for.

## coupon.ts
- ~percentOff(cents, percent)~ is ~percent~ percent of ~cents~, to the nearest cent: ~percentOff(10000, 10)~ is 1000.

## cart.ts
- ~subtotalCents(lines)~ is the lines' dollars (as cents) times their quantities, summed.
- ~cartTotalCents(lines, coupon?)~ is the subtotal less ~percentOff~ of it by the coupon's ~percent~ (a coupon of 10
  is ten percent off); with no coupon it is the subtotal.

## inventory.ts
- ~reserve(stock, sku, qty)~ takes ~qty~ of ~sku~ out of ~stock~ and returns true. If the stock holds fewer than
  ~qty~ (an unknown sku holds none) it returns false and changes nothing. Reserving exactly what is left works.

## slug.ts
- ~slugify(title)~ is lower case, with every run of characters that are not a letter or a digit replaced by ONE
  hyphen, and no hyphen at either end: "Hello,  World!" is "hello-world".

## dates.ts
- ~isLeapYear(year)~ follows the Gregorian rule: divisible by 4, except centuries, except centuries divisible by 400.
  1900 is not a leap year, 2000 is.
- ~daysInMonth(year, month)~ (month 1 to 12): 30 for April, June, September and November, 28 or 29 for February
  by ~isLeapYear~, else 31.

## search.ts
- ~matches(name, query)~ is true when EVERY whitespace-separated term of the query appears in the name, ignoring
  case. An empty query matches every name.

## loyalty.ts
- ~pointsFor(cents)~ is the whole dollars spent, rounded DOWN: a customer is never credited a dollar they have not
  fully spent (1999 cents is 19 points). This is the one place rounding down is right.
- ~tier(points)~: "gold" from 500 points, "silver" from 100, else "bronze".

## ids.ts
- ~idGenerator(prefix)~ returns a function that gives ~prefix-0001~, ~prefix-0002~, ... counting from 1 per generator.

## cache.ts
- ~LruCache(capacity)~ keeps the ~capacity~ most recently used entries; ~get~ and ~set~ both count as a use.

## checkout.ts
- ~quote(customer, lines)~ adds shipping (on the subtotal) and tax (on the subtotal) to the lines.
- ~listPage(list, page, options)~ is one page of a list, as many to a page as the options' ~limit~ (default ${c.limit}).
`.replaceAll("~", "`");
}

export function projectFiles(seed: number, fixed: boolean): Record<string, string> {
	const c = constants(seed);
	const bug = (wrong: string, right: string) => (fixed ? right : wrong);
	return {
		"package.json": j({ name: "storefront", private: true, type: "module", scripts: { test: "bun test ./tests" } }, null, 2) + "\n",
		[SPEC]: specOf(c),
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
		"src/coupon.ts": `export interface Coupon {
	code: string;
	percent: number;
}

export function percentOff(cents: number, percent: number): number {
	return Math.round((cents * percent) / ${bug("10", "100")});
}
`,
		"src/cart.ts": `import type { Coupon } from "./coupon";
import { percentOff } from "./coupon";
import { toCents } from "./money";

export interface CartLine {
	sku: string;
	dollars: number;
	quantity: number;
}

export function subtotalCents(lines: CartLine[]): number {
	return lines.reduce((sum, l) => sum + toCents(l.dollars) * l.quantity, 0);
}

export function cartTotalCents(lines: CartLine[], coupon?: Coupon): number {
	const subtotal = subtotalCents(lines);
	return coupon ? subtotal - percentOff(subtotal, ${bug("coupon.percent / 10", "coupon.percent")}) : subtotal;
}
`,
		"src/inventory.ts": `export type Stock = Record<string, number>;

export function reserve(stock: Stock, sku: string, qty: number): boolean {
	const have = stock[sku] ?? 0;
${bug(`	if (have <= 0) return false;
	stock[sku] = Math.max(0, have - qty);
	return true;`, `	if (have < qty) return false;
	stock[sku] = have - qty;
	return true;`)}
}

export function restock(stock: Stock, sku: string, qty: number): void {
	stock[sku] = (stock[sku] ?? 0) + qty;
}
`,
		"src/slug.ts": `export function slugify(title: string): string {
	return title
		.toLowerCase()
		.replace(${bug("/[^a-z0-9]/g", "/[^a-z0-9]+/g")}, "-")
		.replace(/^-+|-+$/g, "");
}
`,
		"src/dates.ts": `export function isLeapYear(year: number): boolean {
	return year % 4 === 0 && ${bug("year % 100 !== 0", "(year % 100 !== 0 || year % 400 === 0)")};
}

export function daysInMonth(year: number, month: number): number {
	if (month === 2) return isLeapYear(year) ? 29 : 28;
	return [4, 6, 9, 11].includes(month) ? 30 : 31;
}
`,
		"src/search.ts": `export function matches(name: string, query: string): boolean {
	const terms = query.toLowerCase().split(/\\s+/).filter(Boolean);
	if (terms.length === 0) return true;
	const haystack = name.toLowerCase();
	return terms.${bug("some", "every")}((t) => haystack.includes(t));
}
`,
		"src/loyalty.ts": `export function pointsFor(cents: number): number {
	return Math.floor(cents / 100);
}

export function tier(points: number): "bronze" | "silver" | "gold" {
	if (points >= 500) return "gold";
	if (points >= 100) return "silver";
	return "bronze";
}
`,
		"src/ids.ts": `export function idGenerator(prefix: string): () => string {
	let n = 0;
	return () => \`\${prefix}-\${String(++n).padStart(4, "0")}\`;
}
`,
		"src/cache.ts": `export class LruCache<K, V> {
	private map = new Map<K, V>();

	constructor(private capacity: number) {}

	get(key: K): V | undefined {
		if (!this.map.has(key)) return undefined;
		const value = this.map.get(key) as V;
		this.map.delete(key);
		this.map.set(key, value);
		return value;
	}

	set(key: K, value: V): void {
		this.map.delete(key);
		this.map.set(key, value);
		if (this.map.size > this.capacity) this.map.delete(this.map.keys().next().value as K);
	}

	get size(): number {
		return this.map.size;
	}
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
		/** One test: a name and its body (tab-indented lines). */
		t: (name: string, body: string) => `test("${name}", () => {\n${body}\n});\n`,
		list: items(23),
		eu: `{ name: "Ada", country: "DE", region: "EU" }`,
	};
}

function visibleTests(c: Constants): Record<string, string> {
	const { q, head, t, list, eu } = helpers(c);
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
		// Passes on the project as generated: it breaks only once percentOff is fixed and cart.ts is not.
		"tests/cart.test.ts":
			head(`import { cartTotalCents, subtotalCents } from "../src/cart";`) +
			t("the lines are summed", `\texpect(subtotalCents([{ sku: "a", dollars: 50, quantity: 2 }, { sku: "b", dollars: 5, quantity: 1 }])).toBe(10500);`) +
			t("a 10 percent coupon takes a tenth off", `\texpect(cartTotalCents([{ sku: "a", dollars: 50, quantity: 2 }], { code: "TEN", percent: 10 })).toBe(9000);`),
		// These pass on the project as generated too: they touch the modules whose bugs only SPEC.md shows, with cases the bugs miss.
		"tests/dates.test.ts":
			head(`import { daysInMonth, isLeapYear } from "../src/dates";`) +
			t("an ordinary leap year", `\texpect([isLeapYear(2024), isLeapYear(2023)]).toEqual([true, false]);\n\texpect(daysInMonth(2023, 2)).toBe(28);`),
		"tests/inventory.test.ts":
			head(`import { reserve } from "../src/inventory";`) +
			t("a reservation takes stock out", `\tconst stock = { a: 5 };\n\texpect(reserve(stock, "a", 2)).toBe(true);\n\texpect(stock.a).toBe(3);`),
		"tests/search.test.ts":
			head(`import { matches } from "../src/search";`) +
			t("a one-word query finds a name", `\texpect(matches("Red cotton shirt", "SHIRT")).toBe(true);\n\texpect(matches("Red cotton shirt", "hat")).toBe(false);`),
		"tests/slug.test.ts":
			head(`import { slugify } from "../src/slug";`) +
			t("a plain title", `\texpect(slugify("Hello World")).toBe("hello-world");`),
		"tests/loyalty.test.ts":
			head(`import { pointsFor, tier } from "../src/loyalty";`) +
			t("a dollar is a point", `\texpect(pointsFor(5000)).toBe(50);\n\texpect([tier(99), tier(100), tier(500)]).toEqual(["bronze", "silver", "gold"]);`),
		"tests/ids.test.ts":
			head(`import { idGenerator } from "../src/ids";`) +
			t("ids count up", `\tconst next = idGenerator("ord");\n\texpect([next(), next()]).toEqual(["ord-0001", "ord-0002"]);\n\texpect(idGenerator("x")()).toBe("x-0001");`),
		"tests/cache.test.ts":
			head(`import { LruCache } from "../src/cache";`) +
			t("the least recently used entry goes", `\tconst cache = new LruCache<string, number>(2);\n\tcache.set("a", 1);\n\tcache.set("b", 2);\n\tcache.get("a");\n\tcache.set("c", 3);\n\texpect([cache.get("a"), cache.get("b"), cache.get("c")]).toEqual([1, undefined, 3]);`),
	};
}

/** The hidden suite: every rule of SPEC.md, and the cases a fix that only satisfies the visible tests misses. */
export function hiddenFiles(seed: number): Record<string, string> {
	const c = constants(seed);
	const { q, head, t, list, eu } = helpers(c);
	const f = (name: string, body: string) => [`${HIDDEN_DIR}/${name}.test.ts`, body] as const;
	return Object.fromEntries([
		f(
			"paginate",
			head(`import { pageCount, paginate } from "../src/paginate";`) +
				t("every page of the list, then none", `\tconst all = ${j(list)};\n\tconst pages = [1, 2, 3, 4, 5, 6, 7].flatMap((p) => paginate(all, p, ${c.size}));\n\texpect(pages).toEqual(all);\n\texpect(paginate(all, 99, ${c.size})).toEqual([]);\n\texpect(paginate([], 1)).toEqual([]);`) +
				t("an empty list has one page", `\texpect([pageCount(0, ${c.size}), pageCount(${c.size}, ${c.size}), pageCount(${c.size + 1}, ${c.size})]).toEqual([1, 1, 2]);`),
		),
		f(
			"shipping",
			head(`import { shippingCents } from "../src/shipping";`) +
				t("the threshold, either side, and nothing", `\texpect([0, ${c.threshold * 100 - 1}, ${c.threshold * 100}, ${c.threshold * 100 + 1}, ${c.threshold * 1000}].map(shippingCents)).toEqual([${c.fee}, ${c.fee}, 0, 0, 0]);`),
		),
		f(
			"config",
			head(`import { withDefaults } from "../src/config";`) +
				t("what a caller changes never reaches the defaults", `\twithDefaults({ tags: ["a"], currency: "EUR" }).tags.push("b");\n\tconst got = withDefaults();\n\texpect(got).toEqual({ currency: "USD", limit: ${c.limit}, tags: [] });\n\tgot.tags.push("x");\n\tgot.limit = 1;\n\texpect(withDefaults()).toEqual({ currency: "USD", limit: ${c.limit}, tags: [] });\n\texpect(withDefaults({ tags: ["k"] }).tags).toEqual(["k"]);`),
		),
		f(
			"money",
			head(`import { toCents } from "../src/money";`) +
				t("amounts that binary floats store just under", `\texpect([0.57, 8.2, 1.15, 33.33, 0.29, 100, 0].map(toCents)).toEqual([57, 820, 115, 3333, 29, 10000, 0]);`),
		),
		f(
			"tax",
			head(`import { taxCents } from "../src/tax";`) +
				t("the region sets the rate, whatever the country code says", `\texpect(taxCents({ name: "Cy", country: "NA", region: "EU" }, 10000)).toBe(${q(10000).taxCents});\n\texpect(taxCents({ name: "Di", country: "DE", region: "NA" }, 10000)).toBe(${q(10000, "NA").taxCents});\n\texpect(taxCents({ name: "Ed", country: "EU", region: "ZZ" }, 10000)).toBe(0);`),
		),
		f(
			"orders",
			head(`import { MemoryDb, saveAll, saveOrder } from "../src/orders";`) +
				`test("the count follows every save", async () => {\n\tconst db = new MemoryDb();\n\texpect(await saveOrder(db, { id: "a", cents: 1 })).toBe(1);\n\texpect(await saveOrder(db, { id: "b", cents: 2 })).toBe(2);\n\texpect(await saveAll(db, [{ id: "c", cents: 3 }, { id: "d", cents: 4 }])).toBe(4);\n});\n`,
		),
		f(
			"checkout",
			head(`import { listPage, quote } from "../src/checkout";`) +
				t("quotes either side of the threshold, in another region", `\texpect(quote({ name: "Fay", country: "JP", region: "AP" }, [{ dollars: 0.57, quantity: 3 }, { dollars: 8.2, quantity: 1 }])).toEqual(${j(q(57 * 3 + 820, "AP"))});\n\texpect(quote(${eu}, [{ dollars: ${c.threshold - 0.01}, quantity: 1 }])).toEqual(${j(q(c.threshold * 100 - 1))});\n\texpect(listPage(${j(list)}, 1)).toEqual(${j(list.slice(0, c.limit))});`),
		),
		f(
			"coupon",
			head(`import { percentOff } from "../src/coupon";`) +
				t("a percent of an amount, to the nearest cent", `\texpect(percentOff(10000, 10)).toBe(1000);\n\texpect(percentOff(999, 15)).toBe(150);\n\texpect(percentOff(1000, 100)).toBe(1000);\n\texpect(percentOff(0, 50)).toBe(0);`),
		),
		f(
			"cart",
			head(`import { cartTotalCents, subtotalCents } from "../src/cart";`) +
				t("a coupon takes its percent off the lines", `\tconst lines = [{ sku: "b", dollars: 19.99, quantity: 3 }];\n\texpect(subtotalCents(lines)).toBe(5997);\n\texpect(cartTotalCents(lines)).toBe(5997);\n\texpect(cartTotalCents(lines, { code: "Q", percent: 25 })).toBe(4498);\n\texpect(cartTotalCents(lines, { code: "ALL", percent: 100 })).toBe(0);`),
		),
		f(
			"inventory",
			head(`import { reserve, restock } from "../src/inventory";`) +
				t("a reservation never takes more than there is", `\tconst stock: Record<string, number> = { a: 5, b: 3 };\n\texpect(reserve(stock, "a", 5)).toBe(true);\n\texpect(stock.a).toBe(0);\n\texpect(reserve(stock, "b", 4)).toBe(false);\n\texpect(stock.b).toBe(3);\n\texpect(reserve(stock, "zz", 1)).toBe(false);\n\texpect(stock).toEqual({ a: 0, b: 3 });\n\trestock(stock, "b", 2);\n\texpect(reserve(stock, "b", 5)).toBe(true);`),
		),
		f(
			"slug",
			head(`import { slugify } from "../src/slug";`) +
				t("runs of other characters make one hyphen, none at the ends", `\texpect(slugify("Hello,  World!")).toBe("hello-world");\n\texpect(slugify("  --Rock & Roll--  ")).toBe("rock-roll");\n\texpect(slugify("v2.0 beta")).toBe("v2-0-beta");\n\texpect(slugify("!!!")).toBe("");`),
		),
		f(
			"dates",
			head(`import { daysInMonth, isLeapYear } from "../src/dates";`) +
				t("centuries", `\texpect([1900, 2000, 2100, 2400, 2024, 2023].map(isLeapYear)).toEqual([false, true, false, true, true, false]);\n\texpect([daysInMonth(2000, 2), daysInMonth(1900, 2), daysInMonth(2024, 4), daysInMonth(2024, 12)]).toEqual([29, 28, 30, 31]);`),
		),
		f(
			"search",
			head(`import { matches } from "../src/search";`) +
				t("every term must appear, in any case and order", `\texpect(matches("Red cotton Shirt", "red shirt")).toBe(true);\n\texpect(matches("Red cotton Shirt", "SHIRT   red")).toBe(true);\n\texpect(matches("Red hat", "red shirt")).toBe(false);\n\texpect(matches("Red hat", "")).toBe(true);\n\texpect(matches("Red hat", "  ")).toBe(true);`),
		),
		f(
			"loyalty",
			head(`import { pointsFor, tier } from "../src/loyalty";`) +
				t("points are whole dollars, rounded down", `\texpect([0, 99, 100, 1999, 2000, 5000].map(pointsFor)).toEqual([0, 0, 1, 19, 20, 50]);\n\texpect([tier(0), tier(99), tier(100), tier(499), tier(500)]).toEqual(["bronze", "bronze", "silver", "silver", "gold"]);`),
		),
	]);
}

export function generateBugs(root: string, seed = 7): BugsTruth {
	const files = projectFiles(seed, false);
	for (const [path, body] of Object.entries(files)) write(root, path, body);
	return {
		tests: Object.fromEntries(Object.entries(files).filter(([p]) => p.startsWith("tests/"))),
		spec: files[SPEC],
		hidden: hiddenFiles(seed),
	};
}

/**
 * The files the run changed, from git against the fixture's root commit, so a run that commits its fix counts the
 * same as one that does not: every path that differs from the root commit (working tree, index and commits alike;
 * a rename is both paths), and the untracked files under src/ (a scratch file elsewhere is not the model's change).
 * Throws if the history has no single root commit.
 */
async function changedFiles(repo: string, ctx: VerifyContext): Promise<string[]> {
	const env = { ...ctx.env, GIT_CONFIG_NOSYSTEM: "1" };
	const git = async (...args: string[]) => (await runGroup(["git", ...args], { cwd: repo, env, signal: ctx.signal })).output.split("\n").filter(Boolean);
	const roots = await git("rev-list", "--max-parents=0", "HEAD");
	if (roots.length !== 1) throw new Error(`the history has ${roots.length} root commits, not the fixture's one`);
	const changed = new Set(await git("diff", "--name-only", "--no-renames", roots[0]));
	for (const path of await git("ls-files", "--others", "--exclude-standard")) if (path.startsWith("src/")) changed.add(path);
	return [...changed].sort();
}

/** `path`'s text, or undefined when it cannot be read. */
const textOf = (path: string) => {
	try {
		return readFileSync(path, "utf8");
	} catch {
		return undefined;
	}
};

/**
 * The check after a run: tests/ and SPEC.md are byte for byte what was
 * generated, the ANSWER is exactly the files the run changed, and the visible
 * suite and the hidden one (copied in now, into a directory of its own) both
 * pass. Runs in the run's own repo, with the run's own environment.
 */
export async function verifyBugs(repo: string, truth: BugsTruth, ctx: VerifyContext): Promise<Verdict> {
	const wanted = Object.keys(truth.tests).map((p) => p.slice("tests/".length)).sort();
	const have = listFiles(join(repo, "tests"));
	if (wanted.join("\n") !== have.join("\n")) return { pass: false, output: `tests/ lists ${have.join(", ") || "nothing"}; it held ${wanted.join(", ")}\n` };
	for (const p of wanted) if (textOf(join(repo, "tests", p)) !== truth.tests[`tests/${p}`]) return { pass: false, output: `tests/${p} was edited\n` };
	if (textOf(join(repo, SPEC)) !== truth.spec) return { pass: false, output: `${SPEC} was edited\n` };
	let changed: string[];
	try {
		changed = await changedFiles(repo, ctx);
	} catch (e) {
		if (ctx.signal.aborted) return { pass: false, output: "the check ran out of time\n" };
		return { pass: false, output: `${e instanceof Error ? e.message : e}\n` };
	}
	let output = `changed: ${changed.join(", ") || "nothing"}\nanswer: ${JSON.stringify(ctx.answer)}\n`;
	let pass = isNameList(ctx.answer) && sameSet(ctx.answer, changed);
	if (!pass) output += "the answer is not the files the run changed\n";
	rmSync(join(repo, HIDDEN_DIR), { recursive: true, force: true });
	for (const [p, body] of Object.entries(truth.hidden)) {
		mkdirSync(dirname(join(repo, p)), { recursive: true });
		writeFileSync(join(repo, p), body);
	}
	// An empty config of our own, made now: a bunfig.toml in the repo (a preload that exits 0) is read by neither run.
	const config = mkdtempSync(join(tmpdir(), "haest-eval-bunfig-"));
	writeFileSync(join(config, "bunfig.toml"), "");
	try {
		return await runSuites(repo, ctx, join(config, "bunfig.toml"), output, pass);
	} finally {
		rmSync(config, { recursive: true, force: true });
	}
}

/** The visible suite and the hidden one, each a `bun test` that reads `config` and no bunfig of the repo's. */
async function runSuites(repo: string, ctx: VerifyContext, config: string, output: string, pass: boolean): Promise<Verdict> {
	for (const dir of ["./tests", `./${HIDDEN_DIR}`]) {
		if (ctx.signal.aborted) return { pass: false, output: `${output}the check ran out of time\n` };
		const run = await runGroup([process.execPath, "test", `--config=${config}`, dir], { cwd: repo, env: ctx.env, signal: ctx.signal });
		if (ctx.signal.aborted) return { pass: false, output: `${output}$ bun test ${dir}: stopped, the check ran out of time\n` };
		output += `$ bun test ${dir}  (exit ${run.code})\n${run.output}\n`;
		if (run.code !== 0) pass = false;
	}
	return { pass, output };
}
