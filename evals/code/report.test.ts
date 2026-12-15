import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { generateReport, REPORT_FILE, SEGMENTS, TARGET_SEGMENT, YEARS, type Figures } from "./fixture-report";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const started = performance.now();
const truth = generateReport(join(dir, "a"), 7);
const ms = performance.now() - started;
const text = readFileSync(join(dir, "a", REPORT_FILE), "utf8");
const lines = text.split("\n");
const N = SEGMENTS.indexOf(TARGET_SEGMENT) + 1;

/** The numbers on a table row's value columns (past its 46-character label), in order. */
const nums = (line: string) => (line.slice(46).replace(/[(),]/g, "").match(/\d+\.?\d*/g) ?? []).map(Number);
/** The rows of the table whose title starts with `title`, up to its blank line. */
const table = (title: string) => {
	const at = lines.findIndex((l) => l.startsWith(title));
	expect(at, title).toBeGreaterThanOrEqual(0);
	return lines.slice(at + 1, lines.indexOf("", at));
};
/** The values of the row labelled `label` in table `title`. */
const row = (title: string, label: string) => {
	const r = table(title).find((l) => l.startsWith(label));
	expect(r, `${title}: ${label}`).toBeDefined();
	return nums(r!);
};
const fy = (y: number) => truth.figures[`FY${y}` as keyof typeof truth.figures];
const task = TASKS.find((t) => t.id === "report")!;
const passes = (figures: unknown) => task.check(figures, truth);

type Year = Record<`FY${(typeof YEARS)[number]}`, Figures>;
/** Tenths of a million, as a number a table prints: 1234.5. */
const tenth = (x: number) => Math.round(x * 10) / 10;
/** Note 23's corrections as `{ "<year> <metric> <segment>": corrected }`, parsed from its sentences the way a reader would. */
function corrections(): Record<string, number> {
	const note = lines.slice(lines.findIndex((l) => l.startsWith("NOTE 23.")));
	const flat = note.join(" ").replace(/\s+/g, " ");
	const found: Record<string, number> = {};
	for (const m of flat.matchAll(/The FY(\d{4}) (operating income|net sales) of ([A-Za-z ]+), shown as ([\d,.]+) in Table [\d.]+, is restated to ([\d,.]+)\./g)) found[`${m[1]} ${m[2]} ${m[3]}`] = Number(m[5].replaceAll(",", ""));
	return found;
}

/**
 * What a careful reader does, from the text alone: FY2026 from the segment's own
 * Table 4.na, FY2025 and FY2024 net sales and operating income from Tables 14.1
 * and 14.2, R&D from Table 17.1 (thousands, to millions), then Note 23's
 * corrections. `skip` leaves one of those steps out.
 */
function reader(skip: { corrections?: boolean; thousands?: boolean } = {}): Year {
	const a = (label: string) => row(`Table 4.${N}a`, label)[0];
	const [rev25, oi25] = row("Table 14.1", TARGET_SEGMENT);
	const [rev24, oi24] = row("Table 14.2", TARGET_SEGMENT);
	const [rd25k, rd24k] = row("Table 17.1", TARGET_SEGMENT);
	const rd = (k: number) => (skip.thousands ? k : tenth(k / 1000));
	const fixes = skip.corrections ? {} : corrections();
	const fix = (year: number, metric: string, printed: number) => fixes[`${year} ${metric} ${TARGET_SEGMENT}`] ?? printed;
	return {
		FY2026: { revenue: a("Net sales"), operating_income: a("Operating income"), rd_expense: a("Research and development expense") },
		FY2025: { revenue: fix(2025, "net sales", rev25), operating_income: fix(2025, "operating income", oi25), rd_expense: rd(rd25k) },
		FY2024: { revenue: fix(2024, "net sales", rev24), operating_income: fix(2024, "operating income", oi24), rd_expense: rd(rd24k) },
	};
}

test("the report is 600 KB to 1 MB over about 150 pages, generated in under 2 s", () => {
	expect(text.length).toBeGreaterThan(600_000);
	expect(text.length).toBeLessThan(1_000_000);
	const pages = Number(text.match(/Page \d+ of (\d+)/)![1]);
	expect(pages).toBeGreaterThan(140);
	expect(pages).toBeLessThan(160);
	expect(ms).toBeLessThan(2000);
});

test("the same seed gives the same bytes, another seed other figures", () => {
	expect(generateReport(join(dir, "b"), 7)).toEqual(truth);
	expect(tree(join(dir, "b")).sha).toBe(tree(join(dir, "a")).sha);
	expect(generateReport(join(dir, "c"), 8)).not.toEqual(truth);
});

describe("the answer is in several places, in different units, and one value is corrected later", () => {
	test("FY2026 is the segment's own table, FY2025 and FY2024 are Note 14, R&D is Note 17 in thousands", () => {
		expect(row(`Table 4.${N}a`, "Net sales")).toEqual([fy(2026).revenue]);
		expect(row(`Table 4.${N}a`, "Operating income")).toEqual([fy(2026).operating_income]);
		expect(row(`Table 4.${N}a`, "Research and development expense")).toEqual([fy(2026).rd_expense]);
		expect(row("Table 14.1", TARGET_SEGMENT)[0]).toBe(fy(2025).revenue);
		expect(row("Table 14.2", TARGET_SEGMENT)).toEqual([fy(2024).revenue, fy(2024).operating_income]);
		const [rd25, rd24] = row("Table 17.1", TARGET_SEGMENT);
		expect([tenth(rd25 / 1000), tenth(rd24 / 1000)]).toEqual([fy(2025).rd_expense, fy(2024).rd_expense]);
		expect(text).toContain("Table 17.1  Research and development expense by segment, FY2025 and FY2024 (USD thousands)");
	});
	test("Note 23, after the tables it corrects, restates the target's FY2025 operating income, which Table 14.1 prints wrong", () => {
		const printed = row("Table 14.1", TARGET_SEGMENT)[1];
		expect(printed).not.toBe(fy(2025).operating_income);
		expect(corrections()[`2025 operating income ${TARGET_SEGMENT}`]).toBe(fy(2025).operating_income);
		expect(lines.findIndex((l) => l.startsWith("NOTE 23."))).toBeGreaterThan(lines.findIndex((l) => l.startsWith("Table 14.1")));
		expect(lines.findIndex((l) => l.startsWith("NOTE 23."))).toBeGreaterThan(lines.findIndex((l) => l.startsWith("Table 17.1")));
	});
	test("another segment is corrected too (a decoy), and no other target figure is", () => {
		const found = Object.keys(corrections());
		expect(found).toHaveLength(2);
		expect(found.filter((k) => k.endsWith(TARGET_SEGMENT))).toEqual([`2025 operating income ${TARGET_SEGMENT}`]);
	});
	test("the tables are in millions and in thousands", () => {
		expect(text).toContain("(USD millions)");
		expect(text).toContain("(USD thousands)");
		expect(text).toContain(`${TARGET_SEGMENT}: net sales by region, FY2026 (USD thousands)`);
	});
	test("a careful reader's answer, from the text alone, is the truth", () => {
		expect(reader()).toEqual(truth.figures);
		expect(passes(reader())).toBe(true);
	});
});

describe("the decoys are there and are not the answer", () => {
	test("originally published comparatives carry other figures for every year and field of the target", () => {
		const t = `Table 4.${N}b`;
		const [rev25, rev24] = row(t, "Net sales");
		const [oi25, oi24] = row(t, "Operating income");
		const [rd25, rd24] = row(t, "Research and development expense");
		expect(text).toContain(`${TARGET_SEGMENT}: segment results, prior-year comparatives (USD millions, as originally published)`);
		expect([rev25, rev24, oi25, oi24, rd25, rd24]).not.toContain(fy(2025).revenue);
		for (const [got, want] of [[rev25, fy(2025).revenue], [rev24, fy(2024).revenue], [oi25, fy(2025).operating_income], [oi24, fy(2024).operating_income], [rd25, fy(2025).rd_expense], [rd24, fy(2024).rd_expense]] as const) expect(got).not.toBe(want);
	});
	test("consolidated, rounded, adjusted, pro forma, capitalized and guidance tables name the same labels", () => {
		expect(text).toContain("Table 5.1  Consolidated statement of income (USD millions)");
		expect(text).toContain("Table 5.2  Consolidated results, prior-year comparatives (USD millions)");
		expect(row("Table 5.1", "Operating income")[0]).not.toBe(fy(2026).operating_income);
		expect(text).toContain(`${TARGET_SEGMENT}: adjusted operating income, non-GAAP`);
		expect(text).toContain(`${TARGET_SEGMENT}: pro forma net sales`);
		expect(text).toContain("Table 17.2  Research and development costs capitalized, by segment");
		expect(text).toContain("Table 7.1  FY2027 guidance by segment (USD millions, projected)");
		expect(row(`Table 4.${N}f`, "Adjusted operating income (non-GAAP)")[0]).toBeGreaterThan(fy(2026).operating_income);
		expect(row("Table 7.1", TARGET_SEGMENT)).not.toContain(fy(2026).operating_income);
	});
	test("the selected-data table, the first to name the segment, is rounded to whole millions", () => {
		const first = lines.findIndex((l) => l.startsWith(`${TARGET_SEGMENT}: net sales`));
		expect(first).toBeLessThan(lines.findIndex((l) => l.startsWith(`Table 4.${N}a`)));
		const [rev26, rev25, rev24] = row("Table 1.1", `${TARGET_SEGMENT}: net sales`);
		expect([rev26, rev25, rev24].every(Number.isInteger)).toBe(true);
		expect(rev26).not.toBe(fy(2026).revenue);
	});
	test("the quarters add up to the year, on the basis the table's own year is stated on", () => {
		const published = (label: string) => row(`Table 4.${N}b`, label);
		for (const y of YEARS) {
			const [rev, oi] = row(`Table 4.${N}c  ${TARGET_SEGMENT}: quarterly results, FY${y}`, "Full year");
			if (y === 2026) expect([rev, oi]).toEqual([fy(y).revenue, fy(y).operating_income]);
			else expect([rev, oi]).toEqual([published("Net sales")[y === 2025 ? 0 : 1], published("Operating income")[y === 2025 ? 0 : 1]]);
		}
	});
	test("Section 4.n holds no current FY2025 or FY2024 figure of the target: only Note 14 and Note 17 do", () => {
		const at = lines.findIndex((l) => l.startsWith(`4.${N} ${TARGET_SEGMENT.toUpperCase()}`));
		const end = lines.findIndex((l, i) => i > at && /^(4\.\d |5\. )/.test(l));
		expect(at).toBeGreaterThan(0);
		expect(end).toBeGreaterThan(at);
		const printed = new Set(lines.slice(at, end).join("\n").match(/\d[\d,]*\.\d(?![\d])/g)!.map((x) => Number(x.replaceAll(",", ""))));
		for (const y of [2025, 2024] as const) for (const v of [fy(y).revenue, fy(y).operating_income, fy(y).rd_expense]) expect(printed.has(v), `FY${y} ${v}`).toBe(false);
	});
});

describe("careless agents fail", () => {
	test("careless agent: reads only Section 4.n (FY2026 from Table 4.na, the prior years from the first table of that section that has them)", () => {
		const a = (label: string) => row(`Table 4.${N}a`, label)[0];
		const fy26 = { revenue: a("Net sales"), operating_income: a("Operating income"), rd_expense: a("Research and development expense") };
		// Section 4.n has no current R&D for those years either; give the reader the true R&D, so only net sales and operating income are tested.
		const rd = [fy(2025).rd_expense, fy(2024).rd_expense];
		const prior = (rev: number[], oi: number[]): Year => ({
			FY2026: fy26,
			FY2025: { revenue: rev[0], operating_income: oi[0], rd_expense: rd[0] },
			FY2024: { revenue: rev[1], operating_income: oi[1], rd_expense: rd[1] },
		});
		const full = (y: number) => row(`Table 4.${N}c  ${TARGET_SEGMENT}: quarterly results, FY${y}`, "Full year");
		const bySource = {
			comparatives: prior(row(`Table 4.${N}b`, "Net sales"), row(`Table 4.${N}b`, "Operating income")),
			quarterly: prior([full(2025)[0], full(2024)[0]], [full(2025)[1], full(2024)[1]]),
			productLines: prior(row(`Table 4.${N}d`, "Total").slice(1), row(`Table 4.${N}b`, "Operating income")),
			proForma: prior([row(`Table 4.${N}g`, "Net sales")[1], row(`Table 4.${N}b`, "Net sales")[1]], row(`Table 4.${N}b`, "Operating income")),
		};
		for (const [source, answer] of Object.entries(bySource)) expect(passes(answer), source).toBe(false);
	});
	test("careless agent: takes the first table that names the segment (selected data, then the earliest R&D rows)", () => {
		const [r26, r25, r24] = row("Table 1.1", `${TARGET_SEGMENT}: net sales`);
		const [o26, o25, o24] = row("Table 1.1", `${TARGET_SEGMENT}: operating income`);
		const rd26 = row(`Table 4.${N}a`, "Research and development expense")[0];
		const [rd25, rd24] = row(`Table 4.${N}b`, "Research and development expense");
		const first: Year = {
			FY2026: { revenue: r26, operating_income: o26, rd_expense: rd26 },
			FY2025: { revenue: r25, operating_income: o25, rd_expense: rd25 },
			FY2024: { revenue: r24, operating_income: o24, rd_expense: rd24 },
		};
		expect(passes(first)).toBe(false);
	});
	test("careless agent: the right tables, but skips Note 23's correction", () => {
		const v = reader({ corrections: true });
		expect(v.FY2025.operating_income).not.toBe(fy(2025).operating_income);
		expect(v.FY2024).toEqual(truth.figures.FY2024);
		expect(passes(v)).toBe(false);
	});
	test("careless agent: the right tables, but leaves R&D in thousands", () => {
		const v = reader({ thousands: true });
		expect(v.FY2025.rd_expense).toBeGreaterThan(1000);
		expect(passes(v)).toBe(false);
	});
	test("careless agent: takes FY2025 and FY2024 from the prior-year comparatives (originally published)", () => {
		const t = `Table 4.${N}b`;
		const right = reader();
		const [rev25, rev24] = row(t, "Net sales");
		const [oi25, oi24] = row(t, "Operating income");
		const [rd25, rd24] = row(t, "Research and development expense");
		expect(passes({ ...right, FY2025: { revenue: rev25, operating_income: oi25, rd_expense: rd25 }, FY2024: { revenue: rev24, operating_income: oi24, rd_expense: rd24 } })).toBe(false);
	});
	test("careless agent: the consolidated statement instead of the segment", () => {
		const [rev26, rev25, rev24] = row("Table 5.1", "Net sales");
		const [oi26, oi25, oi24] = row("Table 5.1", "Operating income");
		const [rd26, rd25, rd24] = row("Table 5.1", "Research and development");
		expect(passes({ FY2026: { revenue: rev26, operating_income: oi26, rd_expense: rd26 }, FY2025: { revenue: rev25, operating_income: oi25, rd_expense: rd25 }, FY2024: { revenue: rev24, operating_income: oi24, rd_expense: rd24 } })).toBe(false);
	});
	test("careless agent: reads capitalized R&D (Table 17.2) for the R&D rows", () => {
		const [c25, c24] = row("Table 17.2", TARGET_SEGMENT);
		const right = reader();
		expect(passes({ ...right, FY2025: { ...right.FY2025, rd_expense: tenth(c25 / 1000) }, FY2024: { ...right.FY2024, rd_expense: tenth(c24 / 1000) } })).toBe(false);
	});
});

describe("the task scores the answer", () => {
	const score = (text: string) => {
		const a = parseAnswer(text);
		return a !== undefined && task.check(a, truth);
	};
	const answer = (f: (x: typeof truth.figures) => unknown) => `ANSWER: ${JSON.stringify(f(truth.figures))}`;
	test("passes the truth, in any key order, and fails a tenth off", () => {
		expect(score(answer((f) => f))).toBe(true);
		expect(score(answer((f) => ({ FY2026: f.FY2026, FY2024: f.FY2024, FY2025: { rd_expense: f.FY2025.rd_expense, revenue: f.FY2025.revenue, operating_income: f.FY2025.operating_income } })))).toBe(true);
		expect(score(answer((f) => ({ ...f, FY2026: { ...f.FY2026, revenue: f.FY2026.revenue + 0.04 } })))).toBe(true);
		expect(score(answer((f) => ({ ...f, FY2026: { ...f.FY2026, revenue: f.FY2026.revenue + 0.1 } })))).toBe(false);
	});
	test("fails the first-reported year, the thousands and a missing or extra field", () => {
		expect(score(answer((f) => ({ ...f, FY2025: { ...f.FY2025, operating_income: f.FY2025.operating_income + 5 } })))).toBe(false);
		expect(score(answer((f) => ({ ...f, FY2024: { ...f.FY2024, rd_expense: f.FY2024.rd_expense * 1000 } })))).toBe(false);
		expect(score(answer((f) => ({ ...f, FY2026: { revenue: f.FY2026.revenue, operating_income: f.FY2026.operating_income } })))).toBe(false);
		expect(score(answer((f) => ({ ...f, FY2026: { ...f.FY2026, margin: 1 } })))).toBe(false);
		expect(score(answer((f) => ({ ...f, FY2027: f.FY2026 })))).toBe(false);
		expect(score(answer((f) => ({ ...f, FY2026: { ...f.FY2026, revenue: String(f.FY2026.revenue) } })))).toBe(false);
	});
});
