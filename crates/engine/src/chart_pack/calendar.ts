// BIcraft Calendar Heatmap (docs/formats/chart-pack.md "Calendar heatmap"): one cell per day of
// each year of the data (or of its months only), weeks as columns and weekdays (Monday or Sunday
// first) as rows, coloured from the low to the high colour by the day's value; months and
// weekdays labelled in English or French.
// The TypeScript twin of crates/render/src/chart_pack/calendar.rs.
"use strict";

import { MS_PER_DAY, Out, PAD, Prim, beside, cellNum, civilFromDays, daysFromCivil, dressed, est, fit, fmtAuto, highlighted, localNum, hlNum, langOf, legendPlace, legendTitle, ownText, lerpColor, lookOfInput, optBool, optColor, optNum, optionsOf, parseIso, r2, rowsOf, shownOr, text, textOpts, titleBefore, unitText } from "./kit";
import { TextOpts } from "./spec";
import { Look, color, dim, minimal, mix, onColor, part, pushCard, textW, tile } from "./runtime/style";
import { inked } from "./runtime/contrast";
import { aside, sideHolds, sideLeft, sideTitle, sideWidth } from "./runtime/side_legend";
import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { cultureOf, word } from "./runtime/strings";

/** Most years drawn (the latest ones). */
export const MAX_YEARS = 4;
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

function dayOf(v: any): number | null {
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

/** What the modern drawing of the days needs. */
interface Grid {
    firstYear: number;
    lastYear: number;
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
    /** The days one row gives, written with their value's own dynamic format. */
    own: Map<number, string | null>;
}

/** Day `z`'s value `v` in the middle of a day's cell `b` coloured `c`, in an ink read on it, where it fits. */
function dayValue(out: Out, lk: Look, b: number[], c: string, z: number, v: number, s: Values): void {
    const [x, y, w, h] = b;
    const size = s.t.set.size;
    const own = s.own.get(z);
    const label = unitText(s.t, v, s.most, s.lang, typeof own === "string" ? own : localNum(fmtAuto(v), s.lang));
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
    const t = tile(lk, x, y, w, h, c, corner, false);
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
        out.prims.push(tile(lk, x, y + h - ph, w, ph, c, corner, false));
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
function modern(out: Out, lk: Look, g: Grid, days: Map<number, number[]>, row: (z: number) => number, span: (y: number) => number[], lang: string, w: number, h: number): void {
    const p = out.prims;
    const years = g.lastYear - g.firstYear + 1;
    const tick = lk.tick;
    const tx = textOpts(g.text, "x", tick, lk.text);
    const tg = textOpts(g.text, "legend", tick, lk.text);
    const showX = shownOr(tx, true);
    const { months, wds } = namesIn(lang);
    const gutter = g.gutter;
    const hdr = tick + 10;
    const yearGap = 12;
    // the scale at the left or right takes its column from the days
    const full = w;
    const lo = localNum(fmtAuto(g.vmin), lang);
    const hi = localNum(fmtAuto(g.vmax), lang);
    const flat = g.vmax <= g.vmin;
    const side = g.showLegend ? scaleWidth(g.place, g.title, lo, hi, tg.set.size, 12 + 3, w, h) : 0;
    w -= side;
    const rowed = g.showLegend && side === 0 && h >= SCALED;
    const legendTop = g.place !== "Bottom";
    const legendH = rowed ? 30 : 0;
    const aw = w - 2 * PAD - gutter;
    const ah = h - 2 * PAD - legendH - (years - 1) * yearGap;
    let cw = Math.min(aw / g.weeks, 48);
    let ch = Math.min((ah / years - hdr) / 7, 48);
    cw = Math.min(cw, ch * 2);
    ch = Math.min(ch, cw * 1.6);
    if (!(cw >= 3 && ch >= 3)) {
        return;
    }
    const m = Math.min(cw, ch);
    const gap = m >= 12 ? 3 : m >= 6 ? 2 : 1;
    const corner = Math.min((m - gap) * 0.3, 6);
    const gw = g.weeks * cw;
    const blockH = hdr + 7 * ch;
    const total = years * blockH + (years - 1) * yearGap;
    const x0 = PAD + gutter + Math.max((aw - gw) / 2, 0);
    // the legend's row is under the days, or above them
    const head = PAD + Math.max((h - 2 * PAD - legendH - total) / 2, 0);
    const y0 = head + (legendTop ? legendH : 0);
    pushCard(p, lk, full, h);
    if (side > 0) {
        scaleAside(out, lk, g.place, side, g.title, lo, hi, g.low, g.high, tg, 12, 3, full, flat);
    }
    for (let y = g.firstYear; y <= g.lastYear; y++) {
        const top = y0 + (y - g.firstYear) * (blockH + yearGap);
        const ty = top + hdr;
        const [z0, z1] = span(y);
        const start = z0 - row(z0);
        const title = yearLabel(y, g.fiscal, lang);
        // without room at the left the year heads its row, over the first months
        let end = gutter > 0 ? -Infinity : x0 + est(title, lk.name) + 6;
        p.push(textW(gutter > 0 ? x0 - 8 : x0, top + hdr / 2, title, lk.name, lk.label, gutter > 0 ? "end" : "start", 0, 600));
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
                    p.push(pathP([[xb, ty - gap / 2], [xb, yb]], g.edge, 1.5));
                } else {
                    const yr = ty + r * ch - gap / 2;
                    p.push(pathP([[xb + cw, ty - gap / 2], [xb + cw, yr], [xb, yr], [xb, yb]], g.edge, 1.5));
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
                dayCell(out, lk, [x, yy, cw - gap, ch - gap], lerpColor(g.low, g.high, t), t, corner, z, d[1], d[0], g.parts, g.values);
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
        const right = Math.min(x0 + gw - gap, w - PAD);
        const xs = right - est(maxText, tg.set.size) - 6 - 5 * (s + 3) + 3;
        if (xs - 6 - est(minText, tg.set.size) >= PAD) {
            titleBefore(p, lk, g.title, PAD, ly + s / 2, xs - 6 - est(minText, tg.set.size) - 14, tg);
            // every day with the same value: one step of the scale, and its value
            if (!flat) {
                p.push(dressed(text(xs - 6, ly + s / 2, minText, tg.set.size, lk.text, "end"), tg));
            }
            for (let k = flat ? 4 : 0; k < 5; k++) {
                p.push(inked(tile(lk, xs + k * (s + 3), ly, s, s, lerpColor(g.low, g.high, k / 4), 3, false), "size", k / 4));
            }
            p.push(dressed(text(xs + 5 * (s + 3) - 3 + 6, ly + s / 2, maxText, tg.set.size, lk.text, "start"), tg));
        }
    }
}

/** The width the scale takes at a side, its steps `pitch` pixels apart (0: in a row, above the days when the side has no room for it). */
function scaleWidth(place: string, title: string, lo: string, hi: string, size: number, pitch: number, w: number, h: number): number {
    return aside(place) && sideHolds(title, size, 2 * (size + 4) + 5 * pitch, h) ? sideWidth(title, [lo, hi], size, w) : 0;
}

/** The scale in its column at the side, from the highest value down: its title, `hi`, five steps of `s` pixels parted by `gap`, `lo`; the days drawn after it stand beside it. */
function scaleAside(out: Out, lk: Look, place: string, wide: number, title: string, lo: string, hi: string, low: string, high: string, t: TextOpts, s: number, gap: number, w: number, flat: boolean): void {
    const p = out.prims;
    const size = t.set.size;
    const x = sideLeft(place, wide, w);
    let y = sideTitle(p, lk, title, x, wide, size, (q) => dressed(q, t));
    p.push(dressed(text(x, y + size / 2, fit(hi, size, wide - PAD), size, lk.text, "start"), t));
    y += size + 4;
    for (let k = 4; k >= (flat ? 4 : 0); k--) {
        p.push(inked(tile(lk, x, y, s, s, lerpColor(low, high, k / 4), 3, false), "size", k / 4));
        y += s + gap;
    }
    if (!flat) {
        p.push(dressed(text(x, y + size / 2, fit(lo, size, wide - PAD), size, lk.text, "start"), t));
    }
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

/** Lays out `{rows: [[date, value]], options, lang}` in a `w`×`h` visual. */
export function layoutCalendar(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const lk = lookOfInput(input);
    // Modern and Bold: one hue, light to dark, from the palette's first colour and its tint
    const high = optColor(o, "high", minimal(lk) ? "#1F6F8B" : color(lk, 0));
    const low = optColor(o, "low", minimal(lk) ? "#D6E6EE" : mix(high, lk.night ? lk.surface : "#FFFFFF", 0.86));
    const empty = optColor(o, "empty", minimal(lk) ? "#EFEFEF" : lk.empty);
    const text9 = input ? input.text : undefined;
    const showLegend = shownOr(textOpts(text9, "legend", 9, lk.text), optBool(o, "showLegend", true));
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
    // the value (summed) and first row of each day, and its highlighted part
    const days = new Map<number, number[]>();
    const own = new Map<number, string | null>();
    const partOf = new Map<number, number>();
    const rows = rowsOf(input, MAX_ROWS);
    let maxDay = -Infinity;
    for (let i = 0; i < rows.length; i++) {
        const z = dayOf(rows[i][0]);
        const v = cellNum(rows[i][1]);
        if (z === null || v === null) {
            continue;
        }
        const d = days.get(z);
        if (d) {
            d[0] += v;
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
    const tall = minimal(lk) ? 36 : 50;
    const fits = Math.min(Math.max(Math.floor((h - 2 * PAD - (showLegend && h >= SCALED ? 30 : 0)) / tall), 1), 100);
    firstYear = Math.max(firstYear, lastYear - (Math.min(MAX_YEARS, fits) - 1));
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
    const values: Values | null = shownOr(tl, false) ? { t: tl, most: Math.max(Math.abs(vmin), Math.abs(vmax)), lang, own } : null;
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
    const lo = localNum(fmtAuto(vmin), lang);
    const hi = localNum(fmtAuto(vmax), lang);
    const flat = vmax <= vmin;
    const scaled = minimal(lk) ? tg9 : textOpts(text9, "legend", lk.tick, lk.text);
    const side = showLegend ? scaleWidth(place, title, lo, hi, scaled.set.size, minimal(lk) ? 12 : 15, w, h) : 0;
    const kept = fitWeeks({ firstYear, firstDay, lastDay, gutter, cut: false }, lastYear, fiscal, days, row, w - side - 2 * PAD, minimal(lk) ? 2 : 3);
    firstYear = kept.firstYear;
    firstDay = kept.firstDay;
    lastDay = kept.lastDay;
    gutter = kept.gutter;
    let left = 0;
    if (kept.cut) {
        days.forEach((d, z) => {
            left += z < firstDay && z >= from ? 1 : 0;
        });
        cut(cuts, "Days not drawn: {0}", left);
    }
    left = 0;
    seen.forEach((y) => {
        left += y < firstYear ? 1 : 0;
    });
    cut(cuts, "Years not drawn: {0}", left);
    const span = (y: number) => [Math.max(yearStart(y, fiscal), firstDay), Math.min(yearStart(y + 1, fiscal) - 1, lastDay)];
    const years = lastYear - firstYear + 1;
    let weeks = 0;
    for (let y = firstYear; y <= lastYear; y++) {
        const [z0, z1] = span(y);
        const start = z0 - row(z0);
        weeks = Math.max(weeks, Math.floor((z1 - start) / 7) + 1);
    }
    if (!minimal(lk)) {
        // Modern and Bold: the cells fill the visual (calendar.rs `modern`)
        const g: Grid = { firstYear, lastYear, weeks, sundayFirst, fiscal, gutter, showLegend, place, title, vmin, vmax, low, high, empty, edge: optColor(o, "monthEdge", lk.axis), parts, values, text: text9 };
        modern(out, lk, g, days, row, span, lang, w, h);
        return out;
    }
    const rowed = showLegend && side === 0 && h >= SCALED;
    const legendH = rowed ? 18 : 0;
    const block = (h - 2 * PAD - legendH) / years;
    const c = Math.min(24, (w - side - 2 * PAD - gutter) / weeks, (block - 22) / 7);
    if (!(c >= 2)) {
        return out;
    }
    const gap = c >= 10 ? 2 : c >= 4 ? 1 : 0;
    const cs = c - gap;
    const corner = Math.min(cs * 0.25, 3);
    const x0 = PAD + gutter;
    const p = out.prims;
    if (side > 0) {
        scaleAside(out, lk, place, side, title, lo, hi, low, high, tg9, 10, 2, w, flat);
    }
    for (let y = firstYear; y <= lastYear; y++) {
        const top = PAD + (legendTop ? legendH : 0) + (y - firstYear) * (14 + 7 * c + 8);
        const [z0, z1] = span(y);
        const start = z0 - row(z0);
        const head = yearLabel(y, fiscal, lang);
        let end = PAD + est(head, 11) + 4;
        p.push(text(PAD, top + 6, head, 11, lk.label, "start"));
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
                dayCell(out, lk, [x, yy, cs, cs], lerpColor(low, high, t), t, corner, z, d[1], d[0], parts, values);
            } else {
                (out.hollow = out.hollow || []).push(p.length);
                p.push(tile(lk, x, yy, cs, cs, empty, corner, false));
            }
        }
    }
    if (rowed) {
        const ly = legendTop ? PAD : h - PAD - 12;
        const minText = lo;
        const maxText = hi;
        const xs = w - PAD - est(maxText, tg9.set.size) - 4 - 5 * 12;
        if (xs - 4 - est(minText, tg9.set.size) >= PAD) {
            titleBefore(p, lk, title, PAD, ly + 5, xs - 4 - est(minText, tg9.set.size) - 14, tg9);
            if (!flat) {
                p.push(dressed(text(xs - 4, ly + 5, minText, tg9.set.size, lk.text, "end"), tg9));
            }
            for (let k = flat ? 4 : 0; k < 5; k++) {
                p.push(inked(tile(lk, xs + k * 12, ly, 10, 10, lerpColor(low, high, k / 4), 2, false), "size", k / 4));
            }
            p.push(dressed(text(xs + 5 * 12 + 2, ly + 5, maxText, tg9.set.size, lk.text, "start"), tg9));
        }
    }
    return out;
}
