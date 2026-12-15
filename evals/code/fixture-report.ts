// The `report` task's fixture: one plain-text annual report of about 150 pages
// (700 KB), generated from the seed. Six business segments, three fiscal years,
// and the figures asked for stated in several places, some of them wrong for
// the question: restated years against what was first reported, other
// segments, projections, adjusted and pro forma figures, and tables in
// thousands. The truth is the generator's own number, never read back.

import { rng, write } from "./fixture";

export const SEGMENTS = ["Aerospace Components", "Marine Systems", "Energy Storage", "Industrial Automation", "Medical Devices", "Specialty Materials"];
export const YEARS = [2024, 2025, 2026] as const;
const COMPANY = "Halvorsen Industrial Group";
export const REPORT_FILE = "docs/annual-report-2026.txt";
/** The segment the task asks about; the seed sets its numbers, and which other segment is restated with it. */
export const TARGET_SEGMENT = "Marine Systems";

/** One year's figures in USD millions, as the report now states them. */
export interface Figures {
	revenue: number;
	operating_income: number;
	rd_expense: number;
}
export interface ReportTruth {
	segment: string;
	figures: Record<`FY${(typeof YEARS)[number]}`, Figures>;
}

const PAGE = 60;
/** Paragraphs per unit of narrative: sets the report's length (about 150 pages). */
const BULK = 4;
const WIDTH = 100;
const NOUNS = ["backlog", "supplier base", "order book", "installed fleet", "service network", "plant network", "pricing", "product mix", "warranty reserve", "working capital", "channel inventory", "tooling", "certification", "logistics"];
const VERBS = ["improved", "softened", "held steady", "recovered", "tightened", "expanded", "normalized", "stabilized"];
const DRIVERS = ["higher volumes", "lower input costs", "a favorable mix", "price actions taken in the prior year", "the ramp of new programs", "weaker demand in two end markets", "supply constraints that eased during the year", "the full-year effect of a facility consolidation"];
const REGIONS = ["Americas", "Europe", "Asia Pacific", "Middle East and Africa"];
const LINES = ["Core products", "Services and aftermarket", "New programs", "Legacy products"];

const group = (n: number) => String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
/** `units` of USD 0.1 million as "1,234.5". */
const m = (units: number) => `${group(Math.trunc(units / 10))}.${Math.abs(units) % 10}`;
const pad = (s: string, n: number) => s.padStart(n);

function wrap(text: string, width = WIDTH): string[] {
	const out: string[] = [];
	let cur = "";
	for (const w of text.split(" ")) {
		if (cur && cur.length + 1 + w.length > width) {
			out.push(cur);
			cur = w;
		} else cur = cur ? `${cur} ${w}` : w;
	}
	return cur ? [...out, cur] : out;
}

/** Pages of lines: a table is kept on one page, a paragraph flows; each page ends with its footer. */
class Doc {
	pages: string[][] = [[]];
	private get cur() {
		return this.pages[this.pages.length - 1];
	}
	newPage() {
		if (this.cur.length) this.pages.push([]);
	}
	line(t = "") {
		if (this.cur.length >= PAGE) this.pages.push([]);
		this.cur.push(t);
	}
	para(text: string) {
		for (const l of wrap(text)) this.line(l);
		this.line();
	}
	heading(t: string, newPage = false) {
		if (newPage) this.newPage();
		this.line(t.toUpperCase());
		this.line("=".repeat(t.length));
		this.line();
	}
	sub(t: string) {
		this.line(t);
		this.line("-".repeat(t.length));
	}
	table(title: string, cols: string[], rows: [string, ...string[]][], notes: string[] = []) {
		const lines = [title, `${"".padEnd(46)}${cols.map((c) => pad(c, 14)).join("")}`, ...rows.map(([l, ...v]) => `${l.padEnd(46)}${v.map((x) => pad(x, 14)).join("")}`), ...notes, ""];
		if (this.cur.length + lines.length > PAGE) this.pages.push([]);
		for (const l of lines) this.line(l);
	}
	toString() {
		return this.pages.map((p, i) => `${p.join("\n")}\n\n${"-".repeat(8)} ${COMPANY} | Annual Report 2026 | Page ${i + 1} of ${this.pages.length} ${"-".repeat(8)}\n`).join("\n");
	}
}

export function generateReport(root: string, seed = 7): ReportTruth {
	const r = rng(seed * 104729 + 3);
	const int = (lo: number, hi: number) => lo + Math.floor(r() * (hi - lo + 1));
	const pick = <T>(xs: T[]) => xs[Math.floor(r() * xs.length)];
	const target = TARGET_SEGMENT;
	const other = pick(SEGMENTS.filter((s) => s !== target));
	const restated = new Set([target, other]);

	// Truth in units of USD 0.1 million: fin[segment][year] is what the report states now.
	const fin: Record<string, Record<number, { rev: number; oi: number; rd: number }>> = {};
	// What the target and one other segment first reported for 2024 and 2025 (a reclassification moved costs).
	const first: Record<string, Record<number, { rev: number; oi: number; rd: number }>> = {};
	for (const s of SEGMENTS) {
		let rev = int(4000, 30000);
		fin[s] = {};
		for (const y of [...YEARS].reverse()) {
			const margin = 0.06 + r() * 0.12;
			fin[s][y] = { rev, oi: Math.round(rev * margin), rd: Math.round(rev * (0.03 + r() * 0.06)) };
			rev = Math.round(rev / (1 + (r() - 0.3) * 0.12));
		}
		if (restated.has(s)) {
			first[s] = {};
			for (const y of [2024, 2025]) {
				const f = fin[s][y];
				const shift = int(60, 300);
				first[s][y] = { rev: s === target ? f.rev + int(100, 400) : f.rev, oi: f.oi + shift, rd: f.rd - Math.min(shift, f.rd - 1) };
			}
		}
	}
	// The same amount in thousands for the tables that use them: within 0.05 million of it, so it rounds back.
	const kMemo = new Map<string, number>();
	const k = (s: string, y: number, key: "rev" | "oi" | "rd") => {
		const id = `${s}|${y}|${key}`;
		if (!kMemo.has(id)) kMemo.set(id, fin[s][y][key] * 100 + int(-30, 30));
		return kMemo.get(id)!;
	};
	/** `total` units split into `parts` whole parts that add up to it. */
	const split = (total: number, parts: number) => {
		const w = Array.from({ length: parts }, () => 1 + r());
		const sum = w.reduce((a, b) => a + b, 0);
		const out = w.map((x) => Math.floor((total * x) / sum));
		out[parts - 1] += total - out.reduce((a, b) => a + b, 0);
		return out;
	};

	const sentence = (seg: string) =>
		pick([
			() => `In ${pick([...YEARS])}, ${seg} saw its ${pick(NOUNS)} ${pick(VERBS)} on ${pick(DRIVERS)}.`,
			() => `Management expects the ${pick(NOUNS)} to ${pick(["improve", "remain broadly flat", "come under pressure"])} as ${pick(DRIVERS)} work through the segment.`,
			() => `The segment operated ${int(4, 31)} facilities in ${int(3, 14)} countries at year end and employed ${group(int(900, 14000))} people.`,
			() => `Order intake rose ${int(1, 19)}% in the ${pick(["first", "second", "third", "fourth"])} quarter, helped by ${pick(DRIVERS)}.`,
			() => `A ${pick(["multi-year", "framework", "long-term"])} agreement with a ${pick(["tier-one", "regional", "government", "strategic"])} customer covers ${int(8, 60)}% of planned volumes through ${int(2027, 2031)}.`,
			() => `${pick(["Lead times", "Scrap rates", "Warranty claims", "Delivery delays"])} ${pick(["fell", "rose"])} ${int(2, 24)}% against the prior year as the ${pick(NOUNS)} ${pick(VERBS)}.`,
			() => `The board approved ${int(2, 9)} projects in the segment, each below the threshold that requires disclosure.`,
			() => `Employee engagement scored ${int(61, 88)} out of 100 in the annual survey, ${pick(["up", "down"])} ${int(1, 6)} points.`,
			() => `Our ${pick(NOUNS)} carries risks that are described in the section on risk factors, including ${pick(DRIVERS)}.`,
			() => `We hold ${int(12, 480)} active patents in the segment and filed ${int(1, 40)} new applications during the year.`,
		])();
	const narrative = (d: Doc, seg: string, n: number) => {
		for (let i = 0; i < n * BULK; i++) d.para(Array.from({ length: int(4, 7) }, () => sentence(seg)).join(" "));
	};

	const d = new Doc();
	d.line(COMPANY.toUpperCase());
	d.line("ANNUAL REPORT 2026");
	d.line("For the fiscal year ended December 31, 2026");
	d.line();
	d.para("This report covers fiscal 2026 (FY2026) and compares it with fiscal 2025 and fiscal 2024. Unless a table says otherwise, amounts are in millions of US dollars. Tables marked as being in thousands are in thousands of US dollars.");
	d.heading("Contents", true);
	for (const [i, t] of ["Letter to shareholders", "Business overview", "Risk factors", "Segment reviews", "Consolidated financial statements", "Notes to the financial statements", "Outlook", "Governance and glossary"].entries()) d.line(`${i + 1}. ${t}`);

	d.heading("1. Letter to shareholders", true);
	narrative(d, "the group", 10);
	d.table(`Table 1.1  Selected financial data by segment (USD millions)`, ["FY2026", "FY2025", "FY2024"], [
		...SEGMENTS.map((s): [string, ...string[]] => [`${s}: net sales`, ...[...YEARS].reverse().map((y) => m(fin[s][y].rev))]),
		...SEGMENTS.map((s): [string, ...string[]] => [`${s}: operating income`, ...[...YEARS].reverse().map((y) => m(fin[s][y].oi))]),
	], ["FY2025 and FY2024 are shown as restated (see Note 3)."]);

	d.heading("2. Business overview", true);
	for (const s of SEGMENTS) {
		d.sub(s);
		narrative(d, s, 3);
	}
	d.heading("3. Risk factors", true);
	for (const s of [...SEGMENTS, ...SEGMENTS]) narrative(d, s, 4);

	d.heading("4. Segment reviews", true);
	for (const s of SEGMENTS) {
		const fy = (y: number) => fin[s][y];
		const mark = (y: number) => (restated.has(s) && y < 2026 ? "(1)" : "");
		d.heading(`4.${SEGMENTS.indexOf(s) + 1} ${s}`, true);
		narrative(d, s, 7);
		d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}a  ${s}: segment results (USD millions)`, ["FY2026", "FY2025", "FY2024"], [
			["Net sales", ...[...YEARS].reverse().map((y) => `${m(fy(y).rev)}${mark(y)}`)],
			["Operating income", ...[...YEARS].reverse().map((y) => `${m(fy(y).oi)}${mark(y)}`)],
			["Operating margin (%)", ...[...YEARS].reverse().map((y) => (fy(y).oi / fy(y).rev * 100).toFixed(1))],
			["Research and development expense", ...[...YEARS].reverse().map((y) => `${m(fy(y).rd)}${mark(y)}`)],
			["Development costs capitalized (not expensed)", ...[...YEARS].reverse().map((y) => m(Math.round(fy(y).rd * (0.2 + r() * 0.3))))],
			["Capital expenditures", ...[...YEARS].reverse().map((y) => m(Math.round(fy(y).rev * (0.02 + r() * 0.04))))],
		], restated.has(s) ? ["(1) Restated: costs were reclassified between segments in 2026; see Note 3."] : []);
		narrative(d, s, 4);
		for (const y of [...YEARS].reverse()) {
			const q = split(fy(y).rev, 4);
			const o = split(fy(y).oi, 4);
			d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}b  ${s}: quarterly results, FY${y} (USD millions)`, ["Net sales", "Op. income"], [
				...q.map((x, i): [string, ...string[]] => [`Quarter ${i + 1}`, m(x), m(o[i])]),
				["Full year", m(fy(y).rev), m(fy(y).oi)],
			]);
		}
		narrative(d, s, 3);
		const byLine = Object.fromEntries(YEARS.map((y) => [y, split(fy(y).rev, 4)]));
		d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}c  ${s}: net sales by product line (USD millions)`, ["FY2026", "FY2025", "FY2024"], [
			...LINES.map((l, i): [string, ...string[]] => [l, ...[...YEARS].reverse().map((y) => m(byLine[y][i]))]),
			["Total", ...[...YEARS].reverse().map((y) => m(fy(y).rev))],
		]);
		const byRegion = split(k(s, 2026, "rev"), 4);
		d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}d  ${s}: net sales by region, FY2026 (USD thousands)`, ["FY2026"], [
			...byRegion.map((x, i): [string, ...string[]] => [REGIONS[i], group(x)]),
			["Total net sales (thousands)", group(k(s, 2026, "rev"))],
		]);
		const add = Math.round(fy(2026).oi * 0.1);
		d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}e  ${s}: adjusted operating income, non-GAAP (USD millions)`, ["FY2026"], [
			["Operating income", m(fy(2026).oi)],
			["Amortization of acquired intangibles", m(add)],
			["Restructuring and other charges", m(add * 2)],
			["Adjusted operating income (non-GAAP)", m(fy(2026).oi + add * 3)],
		]);
		d.table(`Table 4.${SEGMENTS.indexOf(s) + 1}f  ${s}: pro forma net sales as if acquisitions closed January 1 (USD millions)`, ["FY2026", "FY2025"], [
			["Net sales", m(fy(2026).rev), m(fy(2025).rev)],
			["Acquired businesses", m(int(200, 900)), m(int(200, 900))],
			["Pro forma net sales (unaudited)", m(fy(2026).rev + int(200, 900)), m(fy(2025).rev + int(200, 900))],
		]);
		narrative(d, s, 3);
	}

	d.heading("5. Consolidated financial statements", true);
	const corp = (y: number) => int(150, 400) + y - 2024;
	const tot = (y: number, key: "rev" | "oi" | "rd") => SEGMENTS.reduce((a, s) => a + fin[s][y][key], 0);
	const corpOi = Object.fromEntries(YEARS.map((y) => [y, corp(y)]));
	const corpRd = Object.fromEntries(YEARS.map((y) => [y, int(80, 200)]));
	const cols = [...YEARS].reverse();
	d.table("Table 5.1  Consolidated statement of income (USD millions)", ["FY2026", "FY2025", "FY2024"], [
		["Net sales", ...cols.map((y) => m(tot(y, "rev")))],
		["Cost of sales", ...cols.map((y) => m(Math.round(tot(y, "rev") * 0.62)))],
		["Selling, general and administrative", ...cols.map((y) => m(tot(y, "rev") - Math.round(tot(y, "rev") * 0.62) - (tot(y, "rd") + corpRd[y]) - (tot(y, "oi") - corpOi[y])))],
		["Research and development", ...cols.map((y) => m(tot(y, "rd") + corpRd[y]))],
		["Operating income", ...cols.map((y) => m(tot(y, "oi") - corpOi[y]))],
	], ["Operating income is the segments' total less unallocated corporate costs."]);
	for (const s of SEGMENTS) narrative(d, s, 1);

	d.heading("6. Notes to the financial statements", true);
	for (let i = 1; i <= 12; i++) {
		if (i === 3) continue;
		d.sub(`Note ${i}`);
		narrative(d, pick(SEGMENTS), 4);
	}
	d.heading("Note 3. Restatement of prior-period segment results", true);
	d.para(`In 2026 the group reclassified certain development and rebate costs between segments. FY2025 and FY2024 segment results in this report are restated; the amounts first reported are shown here only for comparison.`);
	for (const s of restated) {
		d.table(`Table 3.${[...restated].indexOf(s) + 1}  ${s}: as previously reported and as restated (USD millions)`, ["FY2025", "FY2024"], [
			["Net sales, as previously reported", m(first[s][2025].rev), m(first[s][2024].rev)],
			["Net sales, as restated", m(fin[s][2025].rev), m(fin[s][2024].rev)],
			["Operating income, as previously reported", m(first[s][2025].oi), m(first[s][2024].oi)],
			["Operating income, as restated", m(fin[s][2025].oi), m(fin[s][2024].oi)],
			["R&D expense, as previously reported", m(first[s][2025].rd), m(first[s][2024].rd)],
			["R&D expense, as restated", m(fin[s][2025].rd), m(fin[s][2024].rd)],
		]);
	}
	d.heading("Note 14. Segment information", true);
	for (const y of cols) {
		d.table(`Table 14.${y}  Segment results, FY${y} (USD millions)`, ["Net sales", "Op. income"], [
			...SEGMENTS.map((s): [string, ...string[]] => [s, m(fin[s][y].rev), m(fin[s][y].oi)]),
			["Unallocated corporate", "", `(${m(corpOi[y])})`],
			["Total", m(tot(y, "rev")), m(tot(y, "oi") - corpOi[y])],
		], y < 2026 ? ["Restated; see Note 3."] : []);
	}
	d.heading("Note 17. Research and development", true);
	for (const y of cols) {
		d.table(`Table 17.${y}  Research and development expense by segment, FY${y} (USD thousands)`, ["R&D expense"], [
			...SEGMENTS.map((s): [string, ...string[]] => [s, group(k(s, y, "rd"))]),
			["Unallocated corporate", group(corpRd[y] * 100)],
		]);
	}
	for (let i = 18; i <= 22; i++) {
		d.sub(`Note ${i}`);
		narrative(d, pick(SEGMENTS), 4);
	}

	d.heading("7. Outlook", true);
	d.para("The figures below are management's projections for FY2027, not results. They are guidance, they involve judgment about demand and costs, and they may be revised.");
	d.table("Table 7.1  FY2027 guidance by segment (USD millions, projected)", ["Net sales", "Op. income", "R&D"], SEGMENTS.map((s): [string, ...string[]] => [s, m(Math.round(fin[s][2026].rev * (1 + r() * 0.1))), m(Math.round(fin[s][2026].oi * (1 + r() * 0.2))), m(Math.round(fin[s][2026].rd * (1 + r() * 0.1)))]));
	for (const s of SEGMENTS) narrative(d, s, 3);
	d.heading("8. Governance and glossary", true);
	narrative(d, "the group", 14);

	write(root, REPORT_FILE, d.toString());
	const out = (y: number): Figures => ({ revenue: fin[target][y].rev / 10, operating_income: fin[target][y].oi / 10, rd_expense: fin[target][y].rd / 10 });
	return { segment: target, figures: { FY2024: out(2024), FY2025: out(2025), FY2026: out(2026) } };
}
