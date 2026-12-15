import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { generateReport, REPORT_FILE, SEGMENTS, TARGET_SEGMENT, YEARS } from "./fixture-report";
import { parseAnswer, TASKS } from "./tasks";
import { scratchDir, tree } from "./test-util";

const dir = scratchDir();
const started = performance.now();
const truth = generateReport(join(dir, "a"), 7);
const ms = performance.now() - started;
const text = readFileSync(join(dir, "a", REPORT_FILE), "utf8");
const lines = text.split("\n");

/** The numbers on a table row, in order, with footnote marks like (1) taken out. */
const nums = (line: string) => (line.replace(/\(\d\)/g, "").match(/\d[\d,]*\.?\d*/g) ?? []).map((x) => Number(x.replaceAll(",", "")));
/** The rows of the table whose title starts with `title`, up to its blank line. */
const table = (title: string) => {
	const at = lines.findIndex((l) => l.startsWith(title));
	expect(at).toBeGreaterThanOrEqual(0);
	const end = lines.indexOf("", at);
	return lines.slice(at + 1, end).filter((l) => !l.startsWith("("));
};
const row = (rows: string[], label: string) => {
	const r = rows.find((l) => l.startsWith(label));
	expect(r, label).toBeDefined();
	return nums(r!.slice(label.length));
};
const fy = (y: number) => truth.figures[`FY${y}` as keyof typeof truth.figures];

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

describe("the truth is what the report states", () => {
	test("the target's segment table, newest year first", () => {
		const rows = table(`Table 4.${SEGMENTS.indexOf(TARGET_SEGMENT) + 1}a`);
		expect(row(rows, "Net sales")).toEqual([fy(2026).revenue, fy(2025).revenue, fy(2024).revenue]);
		expect(row(rows, "Operating income")).toEqual([fy(2026).operating_income, fy(2025).operating_income, fy(2024).operating_income]);
		expect(row(rows, "Research and development expense")).toEqual([fy(2026).rd_expense, fy(2025).rd_expense, fy(2024).rd_expense]);
	});
	test("Note 14 (millions) and Note 17 (thousands, converted)", () => {
		for (const y of YEARS) {
			const [rev, oi] = row(table(`Table 14.${y}`), TARGET_SEGMENT);
			expect([rev, oi]).toEqual([fy(y).revenue, fy(y).operating_income]);
			const [thousands] = row(table(`Table 17.${y}`), TARGET_SEGMENT);
			expect(Math.round(thousands / 100) / 10).toBe(fy(y).rd_expense);
			expect(thousands).not.toBe(fy(y).rd_expense * 1000);
		}
	});
	test("the quarters add up to the year", () => {
		const n = SEGMENTS.indexOf(TARGET_SEGMENT) + 1;
		for (const y of YEARS) {
			const [rev, oi] = row(table(`Table 4.${n}b  ${TARGET_SEGMENT}: quarterly results, FY${y}`), "Full year");
			expect([rev, oi]).toEqual([fy(y).revenue, fy(y).operating_income]);
		}
	});
});

describe("the decoys are there and are not the answer", () => {
	test("the restated years differ from what was first reported, for the target", () => {
		const rows = table("Table 3.1");
		const first = row(rows, "Operating income, as previously reported");
		const now = row(rows, "Operating income, as restated");
		expect(now).toEqual([fy(2025).operating_income, fy(2024).operating_income]);
		expect(first[0]).not.toBe(now[0]);
		expect(row(rows, "Net sales, as previously reported")[1]).not.toBe(fy(2024).revenue);
		expect(row(rows, "R&D expense, as previously reported")[0]).not.toBe(fy(2025).rd_expense);
	});
	test("adjusted, pro forma, guidance and a table in thousands name the target too", () => {
		expect(text).toContain(`${TARGET_SEGMENT}: adjusted operating income, non-GAAP`);
		expect(text).toContain(`${TARGET_SEGMENT}: pro forma net sales`);
		expect(text).toContain("Table 7.1  FY2027 guidance by segment (USD millions, projected)");
		expect(text).toContain(`${TARGET_SEGMENT}: net sales by region, FY2026 (USD thousands)`);
		const n = SEGMENTS.indexOf(TARGET_SEGMENT) + 1;
		const [adjusted] = row(table(`Table 4.${n}e`), "Adjusted operating income (non-GAAP)");
		expect(adjusted).toBeGreaterThan(fy(2026).operating_income);
		const guided = row(table("Table 7.1"), TARGET_SEGMENT);
		expect(guided).not.toContain(fy(2026).operating_income);
	});
});

describe("the task scores the answer", () => {
	const task = TASKS.find((t) => t.id === "report")!;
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
