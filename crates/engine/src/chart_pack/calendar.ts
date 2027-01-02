// BIcraft Calendar Heatmap (docs/formats/chart-pack.md "Calendar heatmap"): one cell per day of
// each year of the data (or of its months only), weeks as columns and weekdays (Monday or Sunday
// first) as rows, coloured from the low to the high colour by the day's value; months and
// weekdays labelled in English or French.
// The TypeScript twin of crates/render/src/chart_pack/calendar.rs.
"use strict";

import { MS_PER_DAY, Out, PAD, Prim, beside, cellNum, civilFromDays, daysFromCivil, describe, dressed, est, fit, fmtAuto, formatIn, highlighted, line, localNum, hlNum, langOf, legendPlace, legendTitle, ownText, lerpColor, lookOfInput, optBool, optColor, optNum, optionsOf, parseIso, r2, rowsOf, shownOr, text, textOpts, titleBefore, unitIn } from "./kit";
import { FormatUnit, TextOpts } from "./spec";
import { LEGACY_PALETTE, Look, bold, color, dim, minimal, mix, onColor, part, pushCard, textW, tile } from "./runtime/style";
import { numberText } from "./runtime/format";
import { reach } from "./runtime/legend";
import { inked } from "./runtime/contrast";
import { shift } from "./runtime/direction";
import { marked } from "./runtime/marks";
import { aside, sideHolds, sideLeft, sideTitle, sideWidth, settleSide, sideRoom } from "./runtime/side_legend";
import { Cut, MAX_ROWS, cut, nothing, sums } from "./runtime/cuts";
import { cultureOf, word } from "./runtime/strings";

/** Most years drawn (the latest ones), as cells and as stripes. */
export const MAX_YEARS = 4;
const STRIPED_YEARS = 10;
/** Stripes: the least height of a year's band, its gap included, when the years are counted; the gap between two; the least width of a visual that names its years. */
const LEAST_BAND = 24;
const BAND_GAP = 8;
const NAMED = 140;
/** The stripes' scale of colours: its pieces, their width and its height. */
const STEPS = 24;
const STEP = 4;
const SCALE_HIGH = 10;
/** A week's width when a visual has no room for every week with a value. */
const LEGIBLE = 6;
/** The least height of a visual whose scale has a row of its own. */
const SCALED = 96;

/** The months' short names, and Monday's, Wednesday's and Friday's. */
function namesIn(lang: string): { months: string[]; wds: string[] } {
    const c = cultureOf(lang);
    return { months: c.shortMonths, wds: [c.shortDays[1], c.shortDays[3], c.shortDays[5]] };
}

/** Monday 0 … Sunday 6 of a day number (1970-01-01 was a Thursday). */
export function weekday(z: number): number {
    return (((z + 3) % 7) + 7) % 7;
}

/**
 * The first day of year `y` whose first month is `fm` (1: the calendar year; else the fiscal year
 * named after the calendar year it ends in, `fm` of the year before to `fm − 1` of `y`).
 */
export function yearStart(y: number, fm: number): number {
    return fm > 1 ? daysFromCivil(y - 1, fm, 1) : daysFromCivil(y, 1, 1);
}

/** The year (as yearStart names it) day `z` falls in. */
export function yearOf(z: number, fm: number): number {
    const c = civilFromDays(z);
    return fm > 1 && c[1] >= fm ? c[0] + 1 : c[0];
}

/** The year's twelve months in order: their first and last days and their index (0: January). */
function monthsOf(y: number, fm: number): number[][] {
    const out: number[][] = [];
    for (let i = 0; i < 12; i++) {
        const mm = fm + i;
        const cy = fm > 1 ? (mm > 12 ? y : y - 1) : y;
        const mo = mm > 12 ? mm - 12 : mm;
        const m1 = mo === 12 ? daysFromCivil(cy, 12, 31) : daysFromCivil(cy, mo + 1, 1) - 1;
        out.push([daysFromCivil(cy, mo, 1), m1, mo - 1]);
    }
    return out;
}

/** A year's heading: the year, or `FY2026` (`Ex. 2026`) for a fiscal year. */
function yearLabel(y: number, fm: number, lang: string): string {
    return fm > 1 ? word(lang, "FY{0}", y) : String(y);
}

export function dayOf(v: any): number | null {
    let ms: number | null = null;
    if (typeof v === "string") {
        ms = parseIso(v);
    } else if (typeof v === "number" && isFinite(v)) {
        ms = v;
    }
    if (ms === null || !(Math.abs(ms) <= 8.64e15)) {
        return null;
    }
    return Math.floor(ms / MS_PER_DAY);
}

/** A row of weeks: its year, its first and last day, and whether it is headed by the year. */
interface Block {
    year: number;
    z0: number;
    z1: number;
    headed: boolean;
}

/** The most rows a year alone is drawn in, each of whole months. */
const MOST_PARTS = 4;
/** How much larger a day must get for a year to go on several rows. */
const LARGER = 1.5;
/** Between two rows of weeks in the modern drawing. */
const YEAR_GAP = 12;

/** Year `y` whole in `n` rows of whole months. */
function partsOf(y: number, fiscal: number, n: number): Block[] {
    const months = monthsOf(y, fiscal);
    const each = Math.ceil(months.length / n);
    const out: Block[] = [];
    for (let i = 0; i < months.length; i += each) {
        out.push({ year: y, z0: months[i][0], z1: months[Math.min(i + each, months.length) - 1][1], headed: i === 0 });
    }
    return out;
}

/** The most weeks one of `blocks` spans. */
function mostWeeks(blocks: Block[], row: (z: number) => number): number {
    return blocks.reduce((m, b) => Math.max(m, Math.floor((b.z1 - (b.z0 - row(b.z0))) / 7) + 1), 1);
}

/** A day's width and height in the modern drawing: `weeks` weeks and `rows` rows of them, each headed by `hdr` pixels, in `aw`×`ah`. */
function modernCell(aw: number, ah: number, weeks: number, rows: number, hdr: number): number[] {
    const ch = Math.min((ah / rows - hdr) / 7, 48);
    const cw = Math.min(aw / weeks, 48, ch * 2);
    return [cw, Math.min(ch, cw * 1.6)];
}

/** A day's side in the minimal drawing, as `modernCell`. */
function minimalCell(aw: number, ah: number, weeks: number, rows: number): number {
    return Math.min(24, aw / weeks, (ah / rows - 22) / 7);
}

/** What the modern drawing of the days needs. */
interface Grid {
    input: any;
    /** The rows of weeks, one over the other: a year each, or the parts of one year. */
    blocks: Block[];
    weeks: number;
    sundayFirst: boolean;
    /** The first month of the year (1: calendar years). */
    fiscal: number;
    /** The room left of the days (0: the years head their row). */
    gutter: number;
    showLegend: boolean;
    /** The legend's place: above the days (`Top`), under them, or at a side, and its title. */
    place: string;
    title: string;
    vmin: number;
    vmax: number;
    low: string;
    high: string;
    empty: string;
    /** The line between months (Modern and Bold). */
    edge: string;
    /** The highlighted part of each day (null: nothing is highlighted). */
    parts: Map<number, number> | null;
    /** The days' values (null: not written). */
    values: Values | null;
    /** The text cards' settings (`{part: {key: value}}`): `x` the month and weekday names, `legend` its values. */
    text: any;
}

/** How the days' values are written: their text, the largest magnitude and the language. */
interface Values {
    t: TextOpts;
    most: number;
    lang: string;
    /** What the measure's format says of a number. */
    unit: FormatUnit;
    input: any;
    /** The days one row gives, written with their value's own dynamic format. */
    own: Map<number, string | null>;
}

/** Day `z`'s value `v` in the middle of a day's cell `b` coloured `c`, in an ink read on it, where it fits. */
function dayValue(out: Out, lk: Look, b: number[], c: string, z: number, v: number, s: Values): void {
    const [x, y, w, h] = b;
    const size = s.t.set.size;
    const own = s.own.get(z);
    const label = s.unit.label(s.t, v, s.most, typeof own === "string" ? own : figure(s.input, v, s.lang));
    if (est(label, size) + 2 <= w && size + 1 <= h) {
        out.prims.push(dressed(text(x + w / 2, y + h / 2, label, size, onColor(lk, c, c), "middle"), s.t));
    }
}

/**
 * Day `z`'s cell (`b`: x, y, w, h), coloured `c` (`scale`: its value from 0 to 1 between the lowest and the highest), for its first row `row` and value `v`. When the
 * visual is highlighted (`parts`), the full cell is dimmed and the day's highlighted part fills it
 * from its foot in proportion (docs/formats/bicraft-visuals.md "Highlights").
 */
function dayCell(out: Out, lk: Look, b: number[], c: string, scale: number, corner: number, z: number, row: number, v: number, parts: Map<number, number> | null, values: Values | null): void {
    const [x, y, w, h] = b;
    out.hits.push({ row, prim: out.prims.length, day: z, value: v });
    const cell = (y: number, h: number) => marked(tile(lk, x, y, w, h, c, corner, false), "flow");
    const t = cell(y, h);
    if (!parts) {
        out.prims.push(inked(t, "size", scale));
        if (values) {
            dayValue(out, lk, b, c, z, v, values);
        }
        return;
    }
    out.prims.push(inked(dim(t), "empty"));
    const hv = parts.get(z);
    const p = part(v, hv === undefined ? null : hv);
    if (p !== null) {
        const ph = (h * p) / v;
        out.hits.push({ row, prim: out.prims.length, day: z, value: v });
        out.prims.push(cell(y + h - ph, ph));
    }
}

/** A polyline (a month's separator). */
function pathP(points: number[][], stroke: string, width: number): Prim {
    return { t: "path", points: points.map((q) => [r2(q[0]), r2(q[1])]), stroke, width: r2(width) };
}

/**
 * Modern and Bold: the year's weeks fill the visual's width and its weekdays its height (cells
 * at most 48 px and no more than twice as wide as tall or 1.6 times as tall as wide), centred;
 * each year headed by its number and its months, the months parted by a line along their first
 * days, three weekdays named, and a legend of five steps under the grid.
 */
function modern(out: Out, lk: Look, g: Grid, days: Map<number, number[]>, row: (z: number) => number, lang: string, w: number, h: number): void {
    const p = out.prims;
    const years = g.blocks.length;
    const tick = lk.tick;
    const tx = textOpts(g.text, "x", tick, lk.text);
    const tg = textOpts(g.text, "legend", tick, lk.text);
    const showX = shownOr(tx, true);
    const { months, wds } = namesIn(lang);
    const gutter = g.gutter;
    const hdr = tick + 10;
    const yearGap = YEAR_GAP;
    // the scale at the left or right takes its column from the days
    const full = w;
    const lo = figure(g.input, g.vmin, lang);
    const hi = figure(g.input, g.vmax, lang);
    const all = limitsOf(g.input, g.vmin, g.vmax, lang);
    const flat = g.vmax <= g.vmin;
    const side = g.showLegend ? scaleWidth(g.place, g.title, lo, hi, all, tg.set.size, 12 + 3, w, h) : 0;
    w -= side;
    const rowed = g.showLegend && side === 0 && h >= SCALED;
    const legendTop = g.place !== "Bottom";
    const legendH = rowed ? 36 : 0;
    const aw = w - 2 * PAD - gutter;
    const ah = h - 2 * PAD - legendH - (years - 1) * yearGap;
    const [cw, ch] = modernCell(aw, ah, g.weeks, years, hdr);
    if (!(cw >= 3 && ch >= 3)) {
        return;
    }
    const m = Math.min(cw, ch);
    const gap = m >= 12 ? 3 : m >= 6 ? 2 : 1;
    const corner = Math.min((m - gap) * 0.3, 2);
    const gw = g.weeks * cw;
    const blockH = hdr + 7 * ch;
    const total = years * blockH + (years - 1) * yearGap;
    const x0 = PAD + gutter + Math.max((aw - gw) / 2, 0);
    // the legend's row is under the days, or above them
    const head = PAD + Math.max((h - 2 * PAD - legendH - total) / 2, 0);
    const y0 = head + (legendTop ? legendH : 0);
    pushCard(p, lk, full, h);
    if (side > 0) {
        scaleAside(out, lk, g.place, side, g.title, lo, hi, all, g.low, g.high, tg, 12, 3, full, h, flat);
    }
    for (let i = 0; i < years; i++) {
        const { year: y, z0, z1, headed } = g.blocks[i];
        const top = y0 + i * (blockH + yearGap);
        const ty = top + hdr;
        const start = z0 - row(z0);
        const title = yearLabel(y, g.fiscal, lang);
        // without room at the left the year heads its row, over the first months
        let end = gutter > 0 || !headed ? -Infinity : x0 + est(title, lk.name) + 6;
        if (headed) {
            p.push(textW(gutter > 0 ? x0 - 8 : x0, top + hdr / 2, title, lk.name, lk.label, gutter > 0 ? "end" : "start", 0, 600));
        }
        for (const mon of monthsOf(y, g.fiscal)) {
            const label = months[mon[2]];
            const m0 = mon[0];
            const m1 = mon[1];
            if (m1 < z0 || m0 > z1) {
                continue;
            }
            const col = Math.floor((Math.max(m0, z0) - start) / 7);
            const mx = x0 + col * cw;
            const wide = est(label, tx.set.size);
            if (showX && mx >= end && mx + wide <= full - 2) {
                end = mx + wide + 4;
                p.push(dressed(text(mx, top + hdr / 2, label, tx.set.size, lk.text, "start"), tx));
            }
            if (m0 > z0 && m >= 8) {
                // the line between the month before and this one, along the gaps (cells of 8 px or more)
                const r = row(m0);
                const xb = x0 + col * cw - gap / 2;
                const yb = ty + 7 * ch - gap / 2;
                if (r === 0) {
                    p.push(pathP([[xb, ty - gap / 2], [xb, yb]], g.edge, bold(lk) ? 3 : 1.5));
                } else {
                    const yr = ty + r * ch - gap / 2;
                    p.push(pathP([[xb + cw, ty - gap / 2], [xb + cw, yr], [xb, yr], [xb, yb]], g.edge, bold(lk) ? 3 : 1.5));
                }
            }
        }
        if (ch >= 9 && showX && gutter > 0) {
            for (let k = 0; k < 3; k++) {
                const r = 2 * k + (g.sundayFirst ? 1 : 0);
                p.push(dressed(text(x0 - 8, ty + r * ch + (ch - gap) / 2, wds[k], tx.set.size - 1, lk.text, "end"), tx));
            }
        }
        for (let z = z0; z <= z1; z++) {
            const x = x0 + Math.floor((z - start) / 7) * cw;
            const yy = ty + row(z) * ch;
            const d = days.get(z);
            if (d) {
                const t = g.vmax > g.vmin ? (d[0] - g.vmin) / (g.vmax - g.vmin) : 1;
                dayCell(out, lk, [x, yy, cw - gap, ch - gap], shade(lk, g.low, g.high, t), t, corner, z, d[1], d[0], g.parts, g.values);
            } else {
                (out.hollow = out.hollow || []).push(p.length);
                p.push(tile(lk, x, yy, cw - gap, ch - gap, g.empty, corner, false));
            }
        }
    }
    if (rowed) {
        // the lowest value, five steps and the highest, right-aligned under the grid
        const minText = lo;
        const maxText = hi;
        const s = 12;
        const ly = (legendTop ? head : y0 + total) + (legendH - s) / 2;
        const size = tg.set.size;
        const plain = est(minText, size) + est(maxText, size) + 84;
        const limits = limitsInRow(all, size, plain, w - 2 * PAD);
        const more = limitsBefore(limits, Infinity, size);
        const wide = plain + more;
        const right = Math.min(Math.max(x0 + gw - gap, PAD + wide), w - PAD);
        const xs = right - est(maxText, tg.set.size) - 6 - 5 * (s + 3) + 3 - more;
        const from = xs - 6 - est(minText, tg.set.size);
        const start = p.length;
        if (from >= PAD) {
            const head = titleBefore(p, lk, g.title, PAD, ly + s / 2, from - 14, tg);
            // every day with the same value: one step of the scale, and its value
            if (!flat) {
                p.push(dressed(text(xs - 6, ly + s / 2, minText, tg.set.size, lk.text, "end"), tg));
            }
            const steps: number[][] = [];
            for (let k = flat ? 4 : 0; k < 5; k++) {
                const x = xs + k * (s + 3) + limitsBefore(limits, k / 4, size);
                steps.push([k / 4, x]);
                p.push(inked(tile(lk, x, ly, s, s, shade(lk, g.low, g.high, k / 4), 2, false), "size", k / 4));
            }
            markLimits(p, lk, tg, limits, steps, ly + s / 2, s + 6);
            p.push(dressed(text(xs + more + 5 * (s + 3) - 3 + 6, ly + s / 2, maxText, tg.set.size, lk.text, "start"), tg));
            rowAlong(p, start, lk, x0, head, from);
        }
    }
}

/** The stripes' colours: the strongest value is the darkest on a light page and the brightest on a dark one; `empty` the dash of a day without data. */
export function stripeEnds(lk: Look): { low: string; high: string; empty: string } {
    const hue = color(lk, 0);
    return { low: bold(lk) ? faint(lk) : mix(hue, lk.night ? lk.surface : "#FFFFFF", 0.76), high: mix(hue, lk.night ? "#FFFFFF" : "#000000", 0.35), empty: lk.text };
}

/** What the stripes are drawn from. */
interface Stripes {
    input: any;
    o: any;
    lk: Look;
    /** The text cards' settings. */
    text: any;
    firstYear: number;
    lastYear: number;
    /** The first month of the year (1: calendar years). */
    fiscal: number;
    /** The first and the last day drawn. */
    span: number[];
    showLegend: boolean;
    place: string;
    title: string;
    vmin: number;
    vmax: number;
    lang: string;
    /** The highlighted part of each day (null: nothing is highlighted). */
    parts: Map<number, number> | null;
}

/**
 * The years as stripes (docs/formats/chart-pack.md "The year as stripes"): a band per year, a
 * stroke per day over its whole height, coloured by the day's value, the months under the bands and
 * the scale of the colours under them. A day without data leaves the band empty but for a dash at
 * half its height, which no low value looks like. The same as calendar_stripes.rs.
 */
function stripes(out: Out, s: Stripes, days: Map<number, number[]>, w: number, h: number): void {
    const lk = s.lk;
    const p = out.prims;
    const ends = stripeEnds(lk);
    const high = optColor(s.o, "high", ends.high);
    const low = optColor(s.o, "low", ends.low);
    const missing = optColor(s.o, "empty", ends.empty);
    const tx = textOpts(s.text, "x", lk.tick, lk.text);
    const tg = textOpts(s.text, "legend", lk.tick, lk.text);
    const lo = figure(s.input, s.vmin, s.lang);
    const hi = figure(s.input, s.vmax, s.lang);
    const limits = limitsOf(s.input, s.vmin, s.vmax, s.lang);
    const flat = s.vmax <= s.vmin;
    const full = w;
    const side = s.showLegend ? scaleWidth(s.place, s.title, lo, hi, limits, tg.set.size, 15, w, h) : 0;
    w -= side;
    const years: number[][] = [];
    // the days of a year from its first one, the same stretch for every year
    let from = Infinity;
    let to = -Infinity;
    let gaps = false;
    for (let y = s.firstYear; y <= s.lastYear; y++) {
        const a = yearStart(y, s.fiscal);
        const z0 = Math.max(a, s.span[0]);
        const z1 = Math.min(yearStart(y + 1, s.fiscal) - 1, s.span[1]);
        years.push([y, a, z0, z1]);
        from = Math.min(from, z0 - a);
        to = Math.max(to, z1 - a + 1);
        for (let z = z0; z <= z1; z++) {
            gaps = gaps || !days.has(z);
        }
    }
    if (s.showLegend) {
        scaleKey(out, lk, s.place, s.title, [lo, hi], limits, [low, high], flat, s.lang, tg, gaps ? missing : "");
    }
    const rowed = s.showLegend && h >= SCALED && (side === 0 || gaps);
    const row = rowed ? tg.set.size + 13 : 0;
    const above = rowed && side === 0 && s.place !== "Bottom";
    const named = shownOr(tx, true) && h >= 60;
    const foot = named ? tx.set.size + 6 : 0;
    const left = PAD + (w >= NAMED ? est(yearLabel(s.lastYear, s.fiscal, s.lang), lk.name) + 12 : 0);
    const right = w - PAD;
    const top = PAD + (above ? row : 0);
    const n = years.length;
    const highBand = (h - 2 * PAD - row - foot - (n - 1) * BAND_GAP) / n;
    if (right - left < 24 || highBand < 4 || to <= from) {
        return;
    }
    pushCard(p, lk, full, h);
    if (side > 0) {
        scaleAside(out, lk, s.place, side, s.title, lo, hi, limits, low, high, tg, 12, 3, full, h, flat);
    }
    const one = (right - left) / (to - from);
    years.forEach(([y, start, z0, z1], k) => {
        const t = top + k * (highBand + BAND_GAP);
        if (left > PAD) {
            p.push(textW(left - 8, t + highBand / 2, yearLabel(y, s.fiscal, s.lang), lk.name, lk.label, "end", 0, 600));
        }
        const x = (z: number) => left + (z - start - from) * one;
        // the days without data: a dash over each run of them
        for (let z = z0; z <= z1; z++) {
            const a = z;
            while (z <= z1 && !days.has(z)) {
                z++;
            }
            if (z > a) {
                p.push(tile(lk, x(a), t + highBand / 2 - 1, one * (z - a), 2, missing, 0, false));
            }
        }
        for (let z = z0; z <= z1; z++) {
            const d = days.get(z);
            if (!d) {
                continue;
            }
            const v = d[0];
            const at = s.vmax > s.vmin ? (v - s.vmin) / (s.vmax - s.vmin) : 1;
            const c = shade(lk, low, high, at);
            // a little over the next day's stroke, so that no light shows between the two
            const wide = one + (days.has(z + 1) && z < z1 ? 0.4 : 0);
            const stroke = (y: number, high: number) => marked(tile(lk, x(z), y, wide, high, c, 0, false), "flow");
            out.hits.push({ row: d[1], prim: p.length, day: z, value: v });
            if (!s.parts) {
                p.push(inked(stroke(t, highBand), "rise", at));
                continue;
            }
            p.push(inked(dim(stroke(t, highBand)), "empty"));
            const hv = s.parts.get(z);
            const q = part(v, hv === undefined ? null : hv);
            if (q !== null) {
                const ph = (highBand * q) / v;
                out.hits.push({ row: d[1], prim: p.length, day: z, value: v });
                p.push(stroke(t + highBand - ph, ph));
            }
        }
    });
    if (named) {
        const y = h - PAD - (above ? 0 : row) - tx.set.size / 2;
        const months = namesIn(s.lang).months;
        const start = yearStart(s.lastYear, s.fiscal);
        let end = -Infinity;
        for (const [m0, m1, mi] of monthsOf(s.lastYear, s.fiscal)) {
            const a = Math.max(m0 - start, from);
            const x = left + (a - from) * one;
            const wide = est(months[mi], tx.set.size);
            if (m1 - start + 1 > from && a < to && x >= end && x + wide <= w - 2) {
                end = x + wide + 6;
                p.push(dressed(text(x, y, months[mi], tx.set.size, lk.text, "start"), tx));
            }
        }
    }
    if (rowed) {
        const y = above ? PAD + tg.set.size / 2 + 1 : h - PAD - tg.set.size / 2 - 1;
        stripesKey(p, s, tg, [lo, hi], limits, [low, high], flat, gaps ? missing : "", side, left, right, y);
    }
}

/** Describes the scale for a zone of its own: its five steps, the lowest and the highest value beside the first and the last, and what the dash of a day without data (`missing`: its colour) stands for. */
function scaleKey(out: Out, lk: Look, place: string, title: string, values: string[], limits: Limit[], colors: string[], flat: boolean, lang: string, t: TextOpts, missing: string): void {
    const steps = flat ? [1] : [0, 1, 2, 3, 4].map((i) => i / 4);
    const names = steps.map((_, i) => (i === steps.length - 1 ? values[1] : i === 0 ? values[0] : ""));
    const inks = steps.map((s) => shade(lk, colors[0], colors[1], s));
    // (each limit after the last step under it)
    for (const l of limits) {
        const i = steps.filter((s) => s <= l.t).length - 1;
        if (i >= 0) {
            names[i] += (names[i] === "" ? "| " : " | ") + l.s;
        }
    }
    if (missing !== "") {
        names.push(word(lang, "Day without data"));
        inks.push(missing);
    }
    describe(out, lk, place === "" ? "Bottom" : place, title, names, inks, t, "bar", (i) => (i < steps.length ? { kind: "size", n: steps[i] } : { kind: "empty", n: 0 }));
}

/** The scale of the colours at the right of a row, the lowest and the highest value at its ends, and at its left what the dash of a day without data (`missing`: its colour) stands for. */
function stripesKey(p: Prim[], s: Stripes, tg: TextOpts, values: string[], all: Limit[], colors: string[], flat: boolean, missing: string, side: number, left: number, right: number, y: number): void {
    const lk = s.lk;
    const size = tg.set.size;
    const put = (x: number, t: string, anchor: string) => p.push(dressed(text(x, y, t, size, lk.text, anchor), tg));
    // where the dash's words may stand: before the scale, or past it where the look puts it elsewhere than at the end
    let x = left;
    let end = right;
    if (side === 0) {
        const steps = flat ? 1 : STEPS;
        const first = flat ? 0 : 6 + est(values[0], size);
        const limits = limitsInRow(all, size, first + est(values[1], size) + 6 + STEP * STEPS, right - PAD);
        const more = limitsBefore(limits, Infinity, size);
        const xs = right - est(values[1], size) - 6 - STEP * STEPS - more;
        const from = xs - first;
        const drawn = from >= PAD;
        end = drawn ? from - 14 : right;
        x = titleBefore(p, lk, s.title, left, y, end, tg);
        if (drawn) {
            const row: Prim[] = [];
            if (!flat) {
                row.push(dressed(text(xs - 6, y, values[0], size, lk.text, "end"), tg));
            }
            const at: number[][] = [];
            for (let k = 0; k < steps; k++) {
                const t = flat ? 1 : k / (STEPS - 1);
                const wide = (STEP * STEPS) / steps;
                const x = xs + wide * k + limitsBefore(limits, t, size);
                at.push([t, x]);
                row.push(inked(tile(lk, x, y - SCALE_HIGH / 2, wide, SCALE_HIGH, shade(lk, colors[0], colors[1], t), 0, false), "rise", t));
            }
            markLimits(row, lk, tg, limits, at, y, SCALE_HIGH + 6);
            row.push(dressed(text(right, y, values[1], size, lk.text, "end"), tg));
            if (lk.align !== null && lk.align < 1) {
                const by = Math.max(from - x, 0) * (1 - lk.align);
                shift(row, 0, -by);
                x = right - by + 14;
                end = right;
            }
            p.push(...row);
        }
    }
    const words = word(s.lang, "Day without data");
    if (missing !== "" && x + 20 + est(words, size) <= end) {
        p.push(tile(lk, x, y - 1, 14, 2, missing, 0, false));
        put(x + 20, words, "start");
    }
}

/** Moves the scale's row, drawn from primitive `start` on against the days' end with its first text at `from`, to the place along the days the look gives: its title (it ends at `head`, from PAD) goes with it from their start `x0`. */
function rowAlong(p: Prim[], start: number, lk: Look, x0: number, head: number, from: number): void {
    if (lk.align === null || lk.align >= 1) {
        return;
    }
    const wide = head - PAD;
    const dx = Math.max(from - wide - x0, 0) * (1 - lk.align);
    const row = p.splice(start);
    const title = wide > 0 ? row.splice(0, 1) : [];
    shift(title, 0, from - wide - dx - PAD);
    shift(row, 0, -dx);
    p.push(...title, ...row);
}

/** The grey Bold's scale starts from. */
export function faint(lk: Look): string {
    return mix(lk.label, lk.surface, 0.9);
}

/** The colour at `t` (0 to 1) of the scale from `low` to `high`: under Bold greys up to its middle, so that only the highest days are in colour, unless `low` was chosen. */
function shade(lk: Look, low: string, high: string, t: number): string {
    if (!bold(lk) || low !== faint(lk)) {
        return lerpColor(low, high, t);
    }
    const mid = mix(lk.label, lk.surface, 0.62);
    return t <= 0.5 ? lerpColor(low, mid, t * 2) : lerpColor(mid, high, t * 2 - 1);
}

/** `v`, a value of the calendar, as its measure's format writes it. */
function figure(input: any, v: number, lang: string): string {
    const s = numberText(v, formatIn(input, 1), lang);
    return s !== null ? s : localNum(fmtAuto(v), lang);
}

/** A limit of the author's on the scale: where (0 to 1), and as text. */
interface Limit { t: number; s: string; }

/** The width of a limit in the scale's row beside its text: its line and the space round both. */
const LIMIT = 14;

/** The author's limits between the lowest and the highest value. */
function limitsOf(input: any, vmin: number, vmax: number, lang: string): Limit[] {
    const o = optionsOf(input);
    const l = [o.limit1, o.limit2]
        .filter((v) => typeof v === "number" && isFinite(v) && Math.abs(v) <= 1e15 && v > vmin && v < vmax)
        .map((v: number) => ({ t: (v - vmin) / (vmax - vmin), s: figure(input, v, lang) }))
        .sort((a, b) => a.t - b.t);
    return l.filter((x, i) => i === 0 || x.s !== l[i - 1].s);
}

/** `limits` where a row with them fits in `room` pixels, `wide` being its width without; else none. */
function limitsInRow(limits: Limit[], size: number, wide: number, room: number): Limit[] {
    return wide + limitsBefore(limits, Infinity, size) > room ? [] : limits;
}

/** The width the limits under step `t` take in the row. */
function limitsBefore(limits: Limit[], t: number, size: number): number {
    return limits.reduce((a, l) => (l.t < t ? a + est(l.s, size) + LIMIT : a), 0);
}

/** The limits of a row whose steps are `steps` (`[t, x]`), each before the first step over it: a line across the row, `high` pixels high, and its value. */
function markLimits(p: Prim[], lk: Look, t: TextOpts, limits: Limit[], steps: number[][], y: number, high: number): void {
    const size = t.set.size;
    limits.forEach((l, i) => {
        const over = steps.filter((s) => s[0] > l.t)[0];
        if (!over) {
            return;
        }
        // (two under one step stand side by side)
        const x = over[1] - limitsBefore(limits.slice(i), over[0], size) + 2;
        p.push(line(x, y - high / 2, x, y + high / 2, lk.label, 1.5));
        p.push(dressed(text(x + 4, y, l.s, size, lk.text, "start"), t));
    });
}

/** The width the scale takes at a side, its steps `pitch` pixels apart (0: in a row, above the days when the side has no room for it). */
function scaleWidth(place: string, title: string, lo: string, hi: string, limits: Limit[], size: number, pitch: number, w: number, h: number): number {
    return aside(place) && sideHolds(title, size, 2 * (size + 4) + 5 * pitch, h) ? sideWidth(title, [lo, hi].concat(limits.map((l) => l.s)), "bar", size, w) : 0;
}

/** The scale in its column at the side, from the highest value down: its title, `hi`, five steps of `s` pixels parted by `gap`, `lo`; the days drawn after it stand beside it. */
function scaleAside(out: Out, lk: Look, place: string, wide: number, title: string, lo: string, hi: string, limits: Limit[], low: string, high: string, t: TextOpts, s: number, gap: number, w: number, h: number, flat: boolean): void {
    const p = out.prims;
    const size = t.set.size;
    const x = sideLeft(place, wide, w);
    const from = p.length;
    let y = sideTitle(p, lk, title, x, wide, size, (q) => dressed(q, t));
    p.push(dressed(text(x, y + size / 2, fit(hi, size, sideRoom(wide, 0)), size, lk.text, "start"), t));
    y += size + 4;
    const head = y;
    let free = Infinity;
    for (let k = 4; k >= (flat ? 4 : 0); k--) {
        // a limit: a line between the step over it and the one under it, its value beside them
        for (const l of limits.filter((q) => q.t >= k / 4 && q.t < k / 4 + 0.25).reverse()) {
            const edge = y - gap / 2;
            const beside = Math.max(reach("bar"), s + 2);
            const v = fit(l.s, size, sideRoom(wide, beside));
            p.push(line(x - 2, edge, x + s, edge, lk.label, 1.5));
            if (v !== "" && (free === Infinity || edge - free >= size + 1)) {
                free = edge;
                p.push(dressed(text(x + beside, Math.max(edge, head), v, size, lk.text, "start"), t));
            }
        }
        p.push(inked(tile(lk, x, y, s, s, shade(lk, low, high, k / 4), 2, false), "size", k / 4));
        y += s + gap;
    }
    if (!flat) {
        p.push(dressed(text(x, y + size / 2, fit(lo, size, sideRoom(wide, 0)), size, lk.text, "start"), t));
        y += size;
    }
    settleSide(p, from, y, h, lk);
    beside(out, place, wide);
}

/** The weeks a calendar draws: its first year and first day, its last day, and the room at the left for the years and the weekdays (0: the years head their row); `cut`: whether days with a value are left out before `firstDay`. */
interface Weeks {
    firstYear: number;
    firstDay: number;
    lastDay: number;
    gutter: number;
    cut: boolean;
}

/** `g`, or fewer weeks when `room` pixels do not hold them, each at least `least` wide: the room at the left goes first, then the years but the last, then its weeks without a value, then the earliest ones. */
function fitWeeks(g: Weeks, lastYear: number, fiscal: number, days: Map<number, number[]>, row: (z: number) => number, room: number, least: number): Weeks {
    const weeks = (a: number, b: number) => Math.floor((b - (a - row(a))) / 7) + 1;
    let n = 1;
    for (let y = g.firstYear; y <= lastYear; y++) {
        n = Math.max(n, weeks(Math.max(yearStart(y, fiscal), g.firstDay), Math.min(yearStart(y + 1, fiscal) - 1, g.lastDay)));
    }
    const holds = (n: number, gutter: number) => (room - gutter) / n >= least;
    if (holds(n, g.gutter)) {
        return g;
    }
    if (holds(n, 0)) {
        return Object.assign({}, g, { gutter: 0 });
    }
    const from = yearStart(lastYear, fiscal);
    let a = Infinity;
    let b = -Infinity;
    days.forEach((d, z) => {
        if (z >= from) {
            a = Math.min(a, z);
            b = Math.max(b, z);
        }
    });
    a -= row(a);
    b += 6 - row(b);
    const gutter = holds(weeks(a, b), g.gutter) ? g.gutter : 0;
    if (holds(weeks(a, b), gutter)) {
        return { firstYear: lastYear, firstDay: Math.max(a, from), lastDay: b, gutter, cut: false };
    }
    // the last weeks, wide enough to be read
    const most = Math.min(Math.max(Math.floor(room / LEGIBLE), 1), 60);
    return { firstYear: lastYear, firstDay: Math.max(b + 1 - 7 * most, from), lastDay: b, gutter: 0, cut: true };
}

/** The colour of the highest value. */
export function deepOf(lk: Look): string {
    return bold(lk) && !lk.night ? mix(color(lk, 0), "#000000", 0.25) : color(lk, 0);
}

/** The colour of the lowest value, from that of the highest. */
export function tintOf(lk: Look, high: string): string {
    if (bold(lk)) {
        return faint(lk);
    }
    return minimal(lk) && !lk.night && color(lk, 0) === LEGACY_PALETTE[0] ? "#D6E6EE" : mix(high, lk.night ? lk.surface : "#FFFFFF", 0.86);
}

/** Lays out `{rows: [[date, value]], options, lang}` in a `w`×`h` visual. */
export function layoutCalendar(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const lk = lookOfInput(input);
    // one hue, light to dark: the palette's first colour and its tint (Minimal without a theme keeps
    // its own, Bold goes from a grey to its deep shade)
    const high = optColor(o, "high", deepOf(lk));
    const low = optColor(o, "low", tintOf(lk, high));
    const empty = optColor(o, "empty", lk.empty);
    const text9 = input ? input.text : undefined;
    // (in a zone of its own, the scale is drawn there: `scaleKey`)
    const showLegend = lk.pass !== "chart" && shownOr(textOpts(text9, "legend", 9, lk.text), optBool(o, "showLegend", true));
    const tx9 = textOpts(text9, "x", 9, lk.text);
    const tg9 = textOpts(text9, "legend", 9, lk.text);
    const showX9 = shownOr(tx9, true);
    const place = legendPlace(input, "Bottom", w, Infinity);
    const title = legendTitle(input, 1);
    const legendTop = place !== "Bottom";
    const monthsOnly = optBool(o, "monthsOnly", false);
    const sundayFirst = optBool(o, "sundayFirst", false);
    const weeksOnly = optBool(o, "weeksOnly", false);
    // the first month of the year (1: calendar years, else fiscal years)
    const fiscal = Math.floor(optNum(o, "fiscalStart", 1, 12, 1));
    // the row of a day: Monday (or Sunday) 0
    const row = (z: number) => (sundayFirst ? (((z + 4) % 7) + 7) % 7 : weekday(z));
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    // (the cells are all of one size: a day is told by its value)
    out.items = (l) => {
        const of = new Map((out.hits as any[]).map((h): [number, number] => [h.row, h.value]));
        return l.map((r) => Object.assign({}, r, { value: of.get(r.row) }));
    };
    // the value (summed) and first row of each day, and its highlighted part
    const days = new Map<number, number[]>();
    const own = new Map<number, string | null>();
    const partOf = new Map<number, number>();
    const rows = rowsOf(input, MAX_ROWS);
    let maxDay = -Infinity;
    let several = false;
    for (let i = 0; i < rows.length; i++) {
        const z = dayOf(rows[i][0]);
        const v = cellNum(rows[i][1]);
        if (z === null || v === null) {
            continue;
        }
        const d = days.get(z);
        if (d) {
            d[0] += v;
            several = true;
            // a sum of several rows has no format of its own
            own.set(z, null);
        } else {
            days.set(z, [v, i]);
            own.set(z, ownText(input, 1, i, v));
        }
        const hv = hlNum(input, i);
        if (hv !== null) {
            const q = partOf.get(z);
            partOf.set(z, (q === undefined ? 0 : q) + hv);
        }
        maxDay = Math.max(maxDay, z);
    }
    const parts = highlighted(input) ? partOf : null;
    sums(cuts, input, several);
    if (days.size === 0) {
        nothing(cuts, false);
        return out;
    }
    const lastYear = yearOf(maxDay, fiscal);
    let firstYear = lastYear;
    const seen = new Set<number>();
    days.forEach((d, z) => {
        seen.add(yearOf(z, fiscal));
        firstYear = Math.min(firstYear, yearOf(z, fiscal));
    });
    // the last years, as many as the height gives a day three pixels in
    const striped = optBool(o, "stripes", false);
    const tall = striped ? LEAST_BAND : minimal(lk) ? 36 : 50;
    const fits = Math.min(Math.max(Math.floor((h - 2 * PAD - (showLegend && h >= SCALED ? 30 : 0)) / tall), 1), 100);
    firstYear = Math.max(firstYear, lastYear - (Math.min(striped ? STRIPED_YEARS : MAX_YEARS, fits) - 1));
    const from = yearStart(firstYear, fiscal);
    let vmin = Infinity;
    let vmax = -Infinity;
    let minDay = maxDay;
    days.forEach((d, z) => {
        if (z >= from) {
            vmin = Math.min(vmin, d[0]);
            vmax = Math.max(vmax, d[0]);
            minDay = Math.min(minDay, z);
        }
    });
    const tl = textOpts(text9, "labels", lk.tick, lk.label);
    const values: Values | null = shownOr(tl, false) ? { t: tl, most: Math.max(Math.abs(vmin), Math.abs(vmax)), lang, unit: unitIn(input, 1), input, own } : null;
    // the days drawn: whole years, or from the first week (month) with data to the last
    const a = civilFromDays(minDay);
    const b = civilFromDays(maxDay);
    if (weeksOnly || monthsOnly) {
        firstYear = yearOf(minDay, fiscal);
    }
    let firstDay = from;
    let lastDay = yearStart(lastYear + 1, fiscal) - 1;
    if (weeksOnly) {
        firstDay = minDay - row(minDay);
        lastDay = maxDay - row(maxDay) + 6;
    } else if (monthsOnly) {
        firstDay = daysFromCivil(a[0], a[1], 1);
        lastDay = b[1] === 12 ? daysFromCivil(b[0], 12, 31) : daysFromCivil(b[0], b[1] + 1, 1) - 1;
    }
    if (striped) {
        let older = 0;
        seen.forEach((y) => {
            older += y < firstYear ? 1 : 0;
        });
        cut(cuts, "Years not drawn: {0}", older);
        stripes(out, { input, o, lk, text: text9, firstYear, lastYear, fiscal, span: [firstDay, lastDay], showLegend, place, title, vmin, vmax, lang, parts }, days, w, h);
        return out;
    }
    // a fiscal year's longer heading widens the gutter when it needs to
    const { months, wds } = namesIn(lang);
    let gutter = fiscal > 1 ? Math.max(30, est(yearLabel(lastYear, fiscal, lang), 11) + 4) : 30;
    if (!minimal(lk)) {
        const tx = textOpts(text9, "x", lk.tick, lk.text);
        gutter = est(yearLabel(lastYear, fiscal, lang), lk.name) + 10;
        for (const s of shownOr(tx, true) ? wds : []) {
            gutter = Math.max(gutter, est(s, tx.set.size - 1) + 10);
        }
    }
    // the scale at the left or right takes its column from the days
    const lo = figure(input, vmin, lang);
    const hi = figure(input, vmax, lang);
    const all = limitsOf(input, vmin, vmax, lang);
    const flat = vmax <= vmin;
    const scaled = minimal(lk) ? tg9 : textOpts(text9, "legend", lk.tick, lk.text);
    if (showLegend) {
        scaleKey(out, lk, place, title, [lo, hi], all, [low, high], flat, lang, scaled, "");
    }
    const side = showLegend ? scaleWidth(place, title, lo, hi, all, scaled.set.size, minimal(lk) ? 12 : 15, w, h) : 0;
    const least = minimal(lk) ? 2 : 3;
    // a year alone goes on several rows of whole months where that makes its days much larger
    const rowed = showLegend && side === 0 && h >= SCALED;
    const ah = h - 2 * PAD;
    const area = (l: Block[]) => {
        const weeks = mostWeeks(l, row);
        const aw = w - side - 2 * PAD - gutter;
        const c = minimalCell(aw, ah - (rowed ? 22 : 0), weeks, l.length);
        const [cw, ch] = minimal(lk) ? [c, c] : modernCell(aw, ah - (rowed ? 36 : 0) - (l.length - 1) * YEAR_GAP, weeks, l.length, lk.tick + 10);
        return cw >= least && ch >= least ? cw * ch : 0;
    };
    let blocks = partsOf(lastYear, fiscal, 1);
    if (firstYear === lastYear && firstDay === yearStart(lastYear, fiscal) && lastDay === yearStart(lastYear + 1, fiscal) - 1) {
        let most = area(blocks) * LARGER;
        for (let n = 2; n <= MOST_PARTS; n++) {
            const l = partsOf(lastYear, fiscal, n);
            const a = area(l);
            if (a > most) {
                blocks = l;
                most = a * LARGER;
            }
        }
    }
    let left = 0;
    if (blocks.length === 1) {
        const kept = fitWeeks({ firstYear, firstDay, lastDay, gutter, cut: false }, lastYear, fiscal, days, row, w - side - 2 * PAD, least);
        firstYear = kept.firstYear;
        firstDay = kept.firstDay;
        lastDay = kept.lastDay;
        gutter = kept.gutter;
        if (kept.cut) {
            days.forEach((d, z) => {
                left += z < firstDay && z >= from ? 1 : 0;
            });
            cut(cuts, "Days not drawn: {0}", left);
        }
        blocks = [];
        for (let y = firstYear; y <= lastYear; y++) {
            blocks.push({ year: y, z0: Math.max(yearStart(y, fiscal), firstDay), z1: Math.min(yearStart(y + 1, fiscal) - 1, lastDay), headed: true });
        }
    }
    left = 0;
    seen.forEach((y) => {
        left += y < firstYear ? 1 : 0;
    });
    cut(cuts, "Years not drawn: {0}", left);
    const years = blocks.length;
    const weeks = mostWeeks(blocks, row);
    if (!minimal(lk)) {
        // Modern and Bold: the cells fill the visual (calendar.rs `modern`)
        const g: Grid = { input, blocks, weeks, sundayFirst, fiscal, gutter, showLegend, place, title, vmin, vmax, low, high, empty, edge: optColor(o, "monthEdge", bold(lk) ? lk.label : lk.axis), parts, values, text: text9 };
        modern(out, lk, g, days, row, lang, w, h);
        return out;
    }
    const legendH = rowed ? 22 : 0;
    const c = minimalCell(w - side - 2 * PAD - gutter, ah - legendH, weeks, years);
    if (!(c >= 2)) {
        return out;
    }
    const gap = c >= 10 ? 2 : c >= 4 ? 1 : 0;
    const cs = c - gap;
    const corner = Math.min(cs * 0.25, 3);
    const x0 = PAD + gutter;
    const p = out.prims;
    if (side > 0) {
        scaleAside(out, lk, place, side, title, lo, hi, all, low, high, tg9, 10, 2, w, h, flat);
    }
    for (let i = 0; i < years; i++) {
        const { year: y, z0, z1, headed } = blocks[i];
        const top = PAD + (legendTop ? legendH : 0) + i * (14 + 7 * c + 8);
        const start = z0 - row(z0);
        const head = yearLabel(y, fiscal, lang);
        let end = headed ? PAD + est(head, 11) + 4 : -Infinity;
        if (headed) {
            p.push(text(PAD, top + 6, head, 11, lk.label, "start"));
        }
        for (const mon of monthsOf(y, fiscal)) {
            const label = months[mon[2]];
            const m0 = mon[0];
            const m1 = mon[1];
            const mx = x0 + Math.floor((Math.max(m0, z0) - start) / 7) * c;
            const wide = est(label, tx9.set.size);
            if (showX9 && m1 >= z0 && m0 <= z1 && mx >= end && mx + wide <= w - 2) {
                end = mx + wide + 4;
                p.push(dressed(text(mx, top + 6, label, tx9.set.size, lk.text, "start"), tx9));
            }
        }
        if (c >= 7 && showX9 && gutter > 0) {
            for (let k = 0; k < 3; k++) {
                p.push(dressed(text(x0 - 4, top + 14 + (2 * k + (sundayFirst ? 1 : 0)) * c + cs / 2, wds[k], tx9.set.size, lk.text, "end"), tx9));
            }
        }
        for (let z = z0; z <= z1; z++) {
            const col = Math.floor((z - start) / 7);
            const x = x0 + col * c;
            const yy = top + 14 + row(z) * c;
            const d = days.get(z);
            if (d) {
                const t = vmax > vmin ? (d[0] - vmin) / (vmax - vmin) : 1;
                dayCell(out, lk, [x, yy, cs, cs], shade(lk, low, high, t), t, corner, z, d[1], d[0], parts, values);
            } else {
                (out.hollow = out.hollow || []).push(p.length);
                p.push(tile(lk, x, yy, cs, cs, empty, corner, false));
            }
        }
    }
    if (rowed) {
        // under the last days, not at the foot of the visual
        const ly = legendTop ? PAD : Math.min(PAD + years * (22 + 7 * c) - 8 - gap + 12, h - PAD - 12);
        const minText = lo;
        const maxText = hi;
        const size = tg9.set.size;
        const plain = est(minText, size) + est(maxText, size) + 68;
        const limits = limitsInRow(all, size, plain, w - 2 * PAD);
        const more = limitsBefore(limits, Infinity, size);
        const wide = plain + more;
        const right = Math.min(Math.max(x0 + weeks * c - gap, PAD + wide), w - PAD);
        const xs = right - est(maxText, tg9.set.size) - 4 - 5 * 12 - more;
        const from = xs - 4 - est(minText, tg9.set.size);
        const start = p.length;
        if (from >= PAD) {
            const head = titleBefore(p, lk, title, PAD, ly + 5, from - 14, tg9);
            if (!flat) {
                p.push(dressed(text(xs - 4, ly + 5, minText, tg9.set.size, lk.text, "end"), tg9));
            }
            const steps: number[][] = [];
            for (let k = flat ? 4 : 0; k < 5; k++) {
                const x = xs + k * 12 + limitsBefore(limits, k / 4, size);
                steps.push([k / 4, x]);
                p.push(inked(tile(lk, x, ly, 10, 10, shade(lk, low, high, k / 4), 2, false), "size", k / 4));
            }
            markLimits(p, lk, tg9, limits, steps, ly + 5, 14);
            p.push(dressed(text(xs + more + 5 * 12 + 2, ly + 5, maxText, tg9.set.size, lk.text, "start"), tg9));
            rowAlong(p, start, lk, x0, head, from);
        }
    }
    return out;
}
