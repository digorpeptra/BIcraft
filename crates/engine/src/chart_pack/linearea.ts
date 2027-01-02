// BIcraft Line / Area+ (docs/formats/chart-pack.md "Line / Area+"): lines or areas by series on
// a continuous date axis (or a numeric or category axis), with a band between two measures
// coloured by which one is above, shading beyond a threshold, an area fill formatted apart from
// its line, labels on all, the last, or the lowest and highest points, line colours and widths
// by series or by rule, a dashed stretch from a forecast date on, and series named at the end of
// their line instead of in a legend, one series in colour among grey ones and notes on the curve
// (./story), and what happened over it (./events). The TypeScript twin of
// crates/render/src/chart_pack/linearea.rs; its date ticks follow the steps of
// crates/render/src/timeaxis.rs (`stepsOf` here is the twin of `steps_of` there).
"use strict";

import { unitIn, MS_PER_DAY, Out, PAD, axisInk, gridLine, plotBack, fmtFixed, localNum, percentText, Prim, cellLabel, dressed, legendAside, legendPlace, legendTitle, shownOr, textIn, cellNum, cellText, circle, civilFromDays, compact, dashes, daysFromCivil, est, fit, formatIn, highlighted, hlNum, langOf, legend, lookOfInput, line, optBool, optColor, optEnum, optNum, optNumOrNull, optText, optionsOf, otherInk, parseIso, placesOf, poly, r2, respelled, rowsOf, text, dateText, namesOf, titleAbove, titleBelow, titleRow, ownText, rect, legendFoot, legendRow } from "./kit";
import { Domain, domain, inside, tickDecimals } from "./spec";
import { Events, STRIP } from "./events";
import { Note, changedMost, typedNotes, writeNotes } from "./story";
import { Spans, spanNames, typed } from "./bands";
import { Clear } from "./runtime/clear";
import { namedInks } from "./runtime/named";
import { Look, color, contrast, dim, dot, lineWidth, mix, pushCard, textW, valueLabel, valueWeight, ledAt, ledBy } from "./runtime/style";
import { spot, wider } from "./runtime/identity";
import { marked } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { everyTick, meets, nameIn, titled } from "./runtime/room";
import { cultureOf, word } from "./runtime/strings";
import { Cut, MAX_ROWS, cut, nothing, sums } from "./runtime/cuts";
import { dateLabel, tickText } from "./runtime/format";

/** Most series; stacked, the last one past them, Other, adds up the rest, so that a stack and its shares are of all the data. */
export const MAX_SERIES = 12;
/** Most points of one series (distinct axis values; of all of them together when stacked). */
export const MAX_POINTS = 2000;
/** The least width of a visual whose series are named at their lines' ends. */
const ENDS = 150;
/** The width a category's name is given at least, in its text size: some 14 letters. */
const LONG_NAME = 7.7;
/** Most points with their own hit target (above it, each line is one target). */
export const MAX_HIT_POINTS = 3000;
/** Most labels of one series in the `all` mode (above it, none). */
export const MAX_ALL_LABELS = 60;
/** Thresholds and colour rules of the format pane (`threshold`, `threshold2`, `threshold3`; `colorRule`…). */
export const MAX_RULES = 3;
/** The default colours of the first, second and third threshold or rule. */
const RULE_COLORS = ["#E23D4F", "#BF8700", "#1C8FCC"];

// ---------------------------------------------------------------------------------------------
// Date ticks: the steps of crates/render/src/timeaxis.rs, over OLE serials (days)

/** The OLE serial of 1970-01-01. */
const EPOCH = 25569;
/** Most ticks one step may generate. */
const MAX_TICKS = 400;
const STEPS: [string, number][] = [
    ["minute", 1], ["minute", 5], ["minute", 15], ["minute", 30],
    ["hour", 1], ["hour", 3], ["hour", 6], ["hour", 12],
    ["day", 1], ["day", 2], ["week", 1],
    ["month", 1], ["month", 2], ["month", 3], ["month", 6],
    ["year", 1], ["year", 2], ["year", 5], ["year", 10], ["year", 20], ["year", 50], ["year", 100], ["year", 200], ["year", 500], ["year", 1000],
];
/** Month `m` (1 to 12) with its year, or with its day, as the culture writes them (`Jan 2024`, `2024年1月`). */
function monthWith(lang: string, m: number, n: number, year: boolean): string {
    const c = cultureOf(lang);
    return (year ? c.monthYear : c.monthDay).replace("{m}", c.shortMonths[m - 1] || "").replace(year ? "{y}" : "{d}", String(n));
}

function approxDays(u: string, k: number): number {
    const per = u === "minute" ? 1 / 1440 : u === "hour" ? 1 / 24 : u === "day" ? 1 : u === "week" ? 7 : u === "month" ? 30.44 : 365.25;
    return k * per;
}

function civilOf(serial: number): number[] {
    return civilFromDays(serial - EPOCH);
}

function serialOf(y: number, m: number, d: number): number {
    return daysFromCivil(y, m, d) + EPOCH;
}

function mod(a: number, b: number): number {
    return ((a % b) + b) % b;
}

/** The serials of step (`u`, `k`) within [`a`, `b`] (the twin of timeaxis.rs `steps_of`). */
export function stepsOf(u: string, k: number, a: number, b: number): number[] {
    const out: number[] = [];
    if (!isFinite(a) || !isFinite(b) || b < a || k <= 0 || b - a > 4e6) {
        return out;
    }
    if (u === "minute" || u === "hour") {
        const per = u === "minute" ? k : k * 60;
        let m = Math.ceil((a * 1440) / per);
        while (out.length < MAX_TICKS) {
            const x = (m * per) / 1440;
            if (x > b + 1e-9) {
                break;
            }
            out.push(x);
            m += 1;
        }
    } else if (u === "day" || u === "week") {
        const d0 = Math.ceil(a);
        const end = Math.floor(b);
        let d = d0;
        while (d <= end && out.length < MAX_TICKS && d - d0 < 8 * MAX_TICKS) {
            // serial 1 (1899-12-31) was a Sunday
            const keep = u === "week" ? mod(d, 7) === 1 : (civilOf(d)[2] - 1) % k === 0;
            if (keep) {
                out.push(d);
            }
            d += 1;
        }
    } else if (u === "month") {
        const c = civilOf(Math.floor(a));
        let y = c[0];
        let m = c[1];
        const n = Math.min(MAX_TICKS * k + 2, 20000);
        for (let i = 0; i < n; i++) {
            const x = serialOf(y, m, 1);
            if (x > b) {
                break;
            }
            if (x >= a && (m - 1) % k === 0) {
                out.push(x);
            }
            if (m >= 12) {
                y += 1;
                m = 1;
            } else {
                m += 1;
            }
        }
    } else {
        let y = civilOf(Math.floor(a))[0];
        for (let i = 0; i < 20000; i++) {
            const x = serialOf(y, 1, 1);
            if (x > b || out.length >= MAX_TICKS) {
                break;
            }
            if (x >= a && mod(y, k) === 0) {
                out.push(x);
            }
            y += 1;
        }
    }
    return out;
}

/** A day tick: the column's date format when it writes at most 12 characters, else ISO; `short`, the day and the month's short name ("Jan 5", "5 janv."). */
function dayText(x: number, fmt: string, lang: string, short: boolean): string {
    const day = Math.floor(x);
    if (short) {
        const c = civilOf(day);
        return monthWith(lang, c[1], c[2], false);
    }
    const ms = (day - EPOCH) * MS_PER_DAY;
    const l = fmt !== "" ? dateLabel(ms, fmt, lang) : null;
    return l !== null && Array.from(l).length <= 12 ? l : dateText(ms, false);
}

function tickLabel(u: string, x: number, fmt: string, lang: string, short: boolean): string {
    const c = civilOf(Math.floor(x));
    if (u === "year") {
        return String(c[0]);
    }
    if (u === "month") {
        return monthWith(lang, c[1], c[0], true);
    }
    if (u === "day" || u === "week") {
        return dayText(x, fmt, lang, short);
    }
    const whole = Math.floor(x + 0.5);
    if (Math.abs(x - whole) < 1e-7) {
        return dayText(whole, fmt, lang, short);
    }
    return Array.from(dateText((x - EPOCH) * MS_PER_DAY, true)).slice(11).join("");
}

/** The ticks of a date axis from serial `lo` to `hi` over [`x0`, `x1`]: the finest step whose labels keep 8 px apart (steps finer than the data's smallest `gap` skipped). */
function timeTicks(lo: number, hi: number, gap: number, x0: number, x1: number, size: number, fmt: string, lang: string): [number, string][] {
    const s = (x1 - x0) / (hi - lo);
    const pos = (t: number) => x0 + (t - lo) * s;
    let last: [number, string][] = [];
    for (const [u, k] of STEPS) {
        const d = approxDays(u, k);
        if (d < gap * 0.9 || (hi - lo) / d > MAX_TICKS) {
            continue;
        }
        const ts = stepsOf(u, k, lo, hi);
        if (ts.length === 0) {
            continue;
        }
        const shorts = u === "month" || u === "year" ? [false] : [false, true];
        for (const short of shorts) {
            const ticks: [number, string][] = ts.map((t) => [pos(t), tickLabel(u, t, fmt, lang, short)]);
            let widest = 0;
            let room = x1 - x0;
            for (let i = 0; i < ticks.length; i++) {
                widest = Math.max(widest, est(ticks[i][1], size));
                if (i > 0) {
                    room = Math.min(room, ticks[i][0] - ticks[i - 1][0]);
                }
            }
            if (room >= widest + 8) {
                return ticks;
            }
            last = ticks;
        }
    }
    if (last.length > 0) {
        return [last[0]];
    }
    return [[x0, dayText(lo, fmt, lang, false)]];
}

// ---------------------------------------------------------------------------------------------
// The layout

interface LP {
    key: number;
    v: number | null;
    v2: number | null;
    hl: number | null;
    row: number;
    /** Its value written with its own dynamic format, when one row gives it. */
    text: string | null;
    /** The point's own value (`v` is its top when stacked). */
    own: number | null;
    /** The values of its rows added up, before a share of 100 % is made of it. */
    sum: number | null;
    /** Stacked: the top of the series below at this point (0 for the first). */
    base: number;
    /** The note its row gives ("": none). */
    note: string;
}

/** A threshold (`side`: shade above or below `v`) or a colour rule (`side`: colour above or below `v`). */
interface Rule {
    v: number;
    side: string;
    color: string;
}

/** The thresholds or rules set, suffixes "", "2", "3" (`on(suffix)`: the side set, null when off). */
function rulesOf(o: any, on: (s: string) => string | null, value: string, color: string): Rule[] {
    const out: Rule[] = [];
    for (let i = 1; i <= MAX_RULES; i++) {
        const s = i === 1 ? "" : String(i);
        const side = on(s);
        if (side !== null) {
            out.push({ v: optNum(o, value + s, -1e15, 1e15, 0), side, color: optColor(o, color + s, RULE_COLORS[i - 1]) });
        }
    }
    return out;
}

/** A share in percent with `d` decimals: `42%`, `42,5 %` in French, with an ordinary space. */
function pctText(v: number, d: number, lang: string): string {
    return percentText(localNum(fmtFixed(v, d), lang), lang).replace("\u00a0%", " %");
}

/** A share's decimals: none when it is within 0.05 of a whole number, else one. */
function pctDecimals(v: number): number {
    return Math.abs(v - Math.round(v)) < 0.05 ? 0 : 1;
}

function pathP(points: number[][], stroke: string, width: number): Prim {
    return { t: "path", points: points.map((q) => [r2(q[0]), r2(q[1])]), stroke, width: r2(width) };
}

/**
 * Shades between `a` and `b` (per point, null breaks a run) over the points' `xs`: each run where
 * `a - b` keeps its sign is one polygon, split where the two cross, in `colorOf(sign)` (null: not
 * shaded).
 */
function shade(p: Prim[], xs: number[], a: (number | null)[], b: (number | null)[], sy: (v: number) => number, colorOf: (sign: number) => string | null, opacity: number, inks: [number, number]): void {
    let top: number[][] = [];
    let bot: number[][] = [];
    let sign = 0;
    const flush = () => {
        const c = sign !== 0 && top.length >= 2 ? colorOf(sign) : null;
        if (c !== null) {
            const m = poly(top.concat(bot.slice().reverse()), c, opacity);
            // `signed`: the two signs keep apart without their colours
            p.push(inked(m, "veil", sign > 0 ? inks[0] : inks[1]));
        }
        top = [];
        bot = [];
        sign = 0;
    };
    let px = 0;
    let pa = 0;
    let pb = 0;
    for (let i = 0; i < xs.length; i++) {
        const va = a[i];
        const vb = b[i];
        if (va === null || vb === null) {
            flush();
            continue;
        }
        const d = va - vb;
        const s = d > 0 ? 1 : d < 0 ? -1 : 0;
        if (top.length > 0 && s !== 0 && sign !== 0 && s !== sign) {
            const d0 = pa - pb;
            const t = d0 / (d0 - d);
            const xc = px + (xs[i] - px) * t;
            const yc = sy(pa + (va - pa) * t);
            top.push([xc, yc]);
            bot.push([xc, yc]);
            flush();
            top.push([xc, yc]);
            bot.push([xc, yc]);
        }
        top.push([xs[i], sy(va)]);
        bot.push([xs[i], sy(vb)]);
        if (s !== 0) {
            sign = s;
        }
        px = xs[i];
        pa = va;
        pb = vb;
    }
    flush();
}

/** A plate of the surface's colour under a word that a line would cross. */
function plate(k: Look, b: number[]): Prim {
    const p = rect(b[0] - 1, b[1], b[2] - b[0] + 2, b[3] - b[1], k.surface, 0.9);
    p.rx = 2;
    p.role = "pill";
    return p;
}

/** The places of `xs` half a pixel or more after the one kept before. */
function apart(xs: number[][]): Set<number> {
    const all = xs.reduce((a, l) => a.concat(l), [] as number[]).sort((a, b) => a - b);
    const kept = new Set<number>();
    let last = -Infinity;
    for (const x of all) {
        if (x === last || x - last >= 0.5) {
            kept.add(x);
            last = x;
        }
    }
    return kept;
}

/** Lays out `{rows: [[axis, series, value, value2, note, events]], formats, options, today?}` in a `w`×`h` visual. */
export function layoutLineArea(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    let k = lookOfInput(input);
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    const p = out.prims;
    const rows = rowsOf(input, MAX_ROWS);
    // the axis: dates, numbers, else categories
    const axisType = optEnum(o, "axisType", ["auto", "category"], "auto");
    let any = false;
    let dates = true;
    let nums = true;
    for (const r of rows) {
        const c = r[0];
        if (c === null || c === undefined) {
            continue;
        }
        any = true;
        if (!(typeof c === "string" && parseIso(c) !== null)) {
            dates = false;
        }
        if (cellNum(c) === null) {
            nums = false;
        }
    }
    const kind = axisType === "category" || !any ? "category" : dates ? "time" : nums ? "number" : "category";
    const cats: string[] = [];
    const catIx = new Map<string, number>();
    const series: string[] = [];
    const serIx = new Map<string, number>();
    const pts: LP[][] = [];
    const keyIx: Map<number, number>[] = [];
    let several = false;
    // stacked: the series past the last place are one, Other
    const stacks = optBool(o, "stacked", false);
    const places = placesOf(stacks ? rows.map((r) => cellText(r[1])) : [], MAX_SERIES);
    const others: boolean[] = [];
    const axisKeys = new Set<number>();
    // the series and the points past the limits
    const leftSeries = new Set<string>();
    const leftPoints = new Set<string>();
    const lit = highlighted(input);
    const events = new Events();
    for (let i = 0; i < rows.length; i++) {
        const c = rows[i][0];
        const here = kind === "time" ? (typeof c === "string" ? parseIso(c) : null) : kind === "number" ? cellNum(c) : cellText(c);
        if (here !== null && events.read(rows[i], here)) {
            continue;
        }
        let key: number;
        if (kind === "time") {
            const ms = typeof c === "string" ? parseIso(c) : null;
            if (ms === null) {
                continue;
            }
            key = ms + 0;
        } else if (kind === "number") {
            const n = cellNum(c);
            if (n === null) {
                continue;
            }
            key = n + 0;
        } else {
            const t = cellText(c);
            let ci = catIx.get(t);
            if (ci === undefined) {
                if (cats.length >= MAX_POINTS) {
                    leftPoints.add(cellText(rows[i][1]) + "\u0001" + t);
                    continue;
                }
                ci = cats.length;
                catIx.set(t, ci);
                cats.push(cellLabel(input, 0, c));
            }
            key = ci;
        }
        const name = cellText(rows[i][1]);
        const point = name + "\u0001" + cellText(c);
        if (stacks && !axisKeys.has(key)) {
            if (axisKeys.size >= MAX_POINTS) {
                leftPoints.add(point);
                continue;
            }
            axisKeys.add(key);
        }
        const other = places.more > 0 && places.at.get(name) === MAX_SERIES - 1;
        const sk = other ? "\u0001" : name;
        let si = serIx.get(sk);
        if (si === undefined) {
            if (series.length >= MAX_SERIES) {
                leftSeries.add(sk);
                continue;
            }
            si = series.length;
            serIx.set(sk, si);
            others.push(other);
            series.push(other ? word(lang, "Other") : cellLabel(input, 1, rows[i][1]));
            pts.push([]);
            keyIx.push(new Map());
        }
        let pi = keyIx[si].get(key);
        if (pi === undefined) {
            if (pts[si].length >= MAX_POINTS) {
                leftPoints.add(point);
                continue;
            }
            pi = pts[si].length;
            keyIx[si].set(key, pi);
            pts[si].push({ key, v: null, v2: null, hl: null, row: i, text: null, own: null, sum: null, base: 0, note: "" });
        }
        const q = pts[si][pi];
        const v = cellNum(rows[i][2]);
        const v2 = cellNum(rows[i][3]);
        const hv = hlNum(input, i);
        if (v !== null) {
            // a sum of several rows has no format of its own
            q.text = q.v === null ? ownText(input, 2, i, v) : null;
            several = several || q.v !== null;
            q.v = (q.v === null ? 0 : q.v) + v;
        }
        if (v2 !== null) {
            q.v2 = (q.v2 === null ? 0 : q.v2) + v2;
        }
        if (hv !== null) {
            q.hl = (q.hl === null ? 0 : q.hl) + hv;
        }
        if (q.note === "") {
            q.note = Array.from(cellText(rows[i][4]).trim()).slice(0, 200).join("");
        }
    }
    cut(cuts, "Series grouped as Other: {0}", places.more);
    cut(cuts, "Series not drawn: {0}", leftSeries.size);
    cut(cuts, "Points not drawn: {0}", leftPoints.size);
    for (const l of pts) {
        l.sort((a, b) => a.key - b.key);
        for (const q of l) {
            q.sum = q.v;
        }
    }
    // stacked: each series' values on the ones before it at the same axis value (rises on the
    // rises, falls under the falls), no second measure; labels keep each point's own value
    const stacked = stacks && pts.length > 1;
    // stacked to 100 %: each value (and its second value and highlight) as its share of the
    // values' sizes at its axis value
    const percent = stacked && optBool(o, "percent", false);
    sums(cuts, input, percent || places.more > 0 || several);
    if (percent) {
        const tot = new Map<number, number>();
        for (const l of pts) {
            for (const q of l) {
                if (q.v !== null) {
                    tot.set(q.key, (tot.has(q.key) ? (tot.get(q.key) as number) : 0) + Math.abs(q.v));
                }
            }
        }
        for (const l of pts) {
            for (const q of l) {
                const t = tot.has(q.key) ? (tot.get(q.key) as number) : 0;
                const share = (x: number | null) => (x === null ? null : t > 0 ? (x / t) * 100 : 0);
                q.v = share(q.v);
                q.v2 = share(q.v2);
                q.hl = share(q.hl);
            }
        }
    }
    // the second value stands on the same base as the value, so the band runs between the
    // two inside the series' layer
    const ups = new Map<number, number>();
    const downs = new Map<number, number>();
    for (const l of pts) {
        for (const q of l) {
            q.own = q.v;
            if (!stacked) {
                continue;
            }
            if (q.v === null) {
                q.v2 = null;
                continue;
            }
            const m = q.v >= 0 ? ups : downs;
            const b = m.has(q.key) ? (m.get(q.key) as number) : 0;
            q.base = b;
            q.v = b + q.v;
            if (q.v2 !== null) {
                q.v2 = b + q.v2;
            }
            if (q.hl !== null) {
                q.hl = b + q.hl;
            }
            m.set(q.key, q.v);
        }
    }
    const vals: number[] = [];
    let hasV2 = false;
    let count = 0;
    for (const l of pts) {
        for (const q of l) {
            if (q.v !== null) {
                vals.push(q.v);
                count++;
            }
            if (q.v2 !== null) {
                vals.push(q.v2);
                hasV2 = true;
            }
        }
    }
    if (count === 0) {
        nothing(cuts, false);
        return out;
    }
    // the events, on the values the lines have
    const fmts: any[] = input && Array.isArray(input.formats) ? input.formats : [];
    const axisFmt = typeof fmts[0] === "string" ? Array.from(fmts[0] as string).slice(0, 200).join("") : "";
    const keysAt = new Set<number>();
    for (const l of pts) {
        for (const q of l) {
            keysAt.add(q.key);
        }
    }
    const [unread, strays] = events.settle(Array.from(keysAt).sort((a, b) => a - b), kind === "category" ? catIx : null, kind === "time", axisFmt, lang);
    cut(cuts, "Events not drawn: {0}", unread);
    cut(cuts, "Events outside the data: {0}", strays);
    const area = optBool(o, "area", false);
    const areaOpacity = optNum(o, "areaOpacity", 0, 100, 25) / 100;
    const areaFill = optColor(o, "areaFill", "");
    const lineColor = optColor(o, "lineColor", "");
    const width = optNum(o, "lineWidth", 0.5, 8, lineWidth(k));
    const markers = optBool(o, "markers", false);
    const labelMode = optEnum(o, "labelMode", ["last", "minmax", "all", "none"], "last");
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label);
    const fontSize = tl.set.size;
    const showLabels = labelMode !== "none" && shownOr(tl, true);
    // the names at the lines' ends leave most of a narrow visual to the lines: the legend names them there
    const endLabels = optBool(o, "endLabels", true) && w >= ENDS;
    const tg = textIn(input, "legend", k.name, k.label);
    const place = legendPlace(input, "Top", w, h);
    const showLegend = shownOr(tg, optBool(o, "showLegend", true)) && (endLabels || place !== "");
    const legendTop = place !== "Bottom";
    const lgTitle = legendTitle(input, 1);
    const tx = textIn(input, "x", k.tick, k.text);
    const ty = textIn(input, "y", k.tick, k.text);
    // the axis titles, drawn when their card's Title switch is on: the fields' names
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const xTitle = shownOr(txt, false) && titled(h) ? namesOf(input, [0]) : "";
    const yTitle = shownOr(tyt, false) && titled(h) ? namesOf(input, [2, 3]) : "";
    const showX = shownOr(tx, true);
    const showY = shownOr(ty, true);
    const band = optBool(o, "band", true);
    const bandUp = optColor(o, "bandUp", "#0E9F84");
    const bandDown = optColor(o, "bandDown", "#E23D4F");
    const bandOpacity = optNum(o, "bandOpacity", 5, 100, 30) / 100;
    const thresholds = rulesOf(o, (s) => (optBool(o, "threshold" + s, false) ? optEnum(o, "thresholdSide" + s, ["above", "below"], "above") : null), "thresholdValue", "thresholdColor");
    const rules = rulesOf(
        o,
        (s) => {
            const m = optEnum(o, "colorRule" + s, ["none", "above", "below"], "none");
            return m === "none" ? null : m;
        },
        "ruleValue",
        "ruleColor",
    );
    const emphasize = optText(o, "emphasize", 200);
    const forecastFrom = optText(o, "forecastFrom", 40);
    const yZero = optBool(o, "yZero", area || stacked);
    for (const t of thresholds) {
        vals.push(t.v);
    }
    // where a date, a number or a name typed in the format pane is on the axis
    const modelLang = optText(o, "modelLanguage", 35);
    const keyOf = (s: string): number | null => {
        if (kind === "time") {
            return parseIso(s);
        }
        if (kind === "number") {
            return typed(s);
        }
        const i = cats.indexOf(respelled([s], cats, modelLang)[0]);
        return i >= 0 ? i : null;
    };
    const spans = new Spans(o, keyOf);
    vals.push(...spans.values());
    const yd = domain(vals, yZero, optNumOrNull(o, "yStart"), optNumOrNull(o, "yEnd"), 5);
    const maxAbs = Math.max(Math.abs(yd.lo), Math.abs(yd.hi));
    const named = !(series.length === 1 && series[0] === "");
    // emphasis: one series wider, the others muted
    const story = optBool(o, "story", false) && pts.length > 1;
    let hot = -1;
    // (a series named for the colour in Style is the chosen one too)
    const chosen = emphasize !== "" || !story ? emphasize : k.focus;
    if (chosen !== "") {
        // a name typed in another case is the same series (a measure's name too)
        hot = series.indexOf(respelled([chosen], series, modelLang)[0]);
    }
    // one series in colour, the others in grey: the one named, else the one that changed most
    const valued = pts.map((l) => l.filter((q) => q.own !== null));
    const most = story && hot < 0 ? changedMost(valued.map((l, i) => (others[i] || l.length === 0 ? null : [l[0].own as number, l[l.length - 1].own as number]))) : -1;
    const hero = story ? (hot >= 0 ? hot : most >= 0 ? most : 0) : hot;
    // the names stand at the lines' ends
    const atEnds = named && endLabels && showLegend;
    // the same colours as Bold's: one in colour among greys; the series emphasized is that one, unless another is named
    k = story ? ledAt(k, hero, !atEnds) : ledBy(k.focus !== "" ? k : Object.assign({}, k, { focus: emphasize }), series);
    const byName = namedInks(k);
    // a series' own colour (`seriesColor1`…), else the line colour of one unnamed series, else the palette's
    const colors = series.map((s, i) => (others[i] && !story ? otherInk(k) : byName(s, optColor(o, "seriesColor" + (i + 1), lineColor !== "" && !named ? lineColor : color(k, i)))));
    pushCard(p, k, w, h);
    let top = PAD;
    // the legend at the left or right takes its column from the plot
    const side = named && !endLabels && showLegend ? legendAside(out, input, k, place, lgTitle, series, colors, w, h, tg, "dash", 0, markers ? "dotted" : "line") : 0;
    w -= side;
    // else its row: at the top, or at the bottom under the x labels
    const rowH = named && !endLabels && showLegend && side === 0 ? legendRow(k, tg) : 0;
    if (rowH > 0 && legendTop) {
        legend(out, input, k, lgTitle, series, colors, PAD, PAD + 4, w - PAD, tg, "dash", 0, markers ? "dotted" : "line");
        top = PAD + rowH;
    }
    // a value as its label writes it
    const unit = unitIn(input, 2);
    const written = (v: number, own: string | null) => (percent ? pctText(v, pctDecimals(v), lang) : unit.label(tl, v, maxAbs, own !== null ? own : unit.short(v)));
    // which series is in colour, and why when the author named none
    const why: string[] = [];
    if (story && emphasize !== "" && hot < 0) {
        why.push(word(lang, "No series is named {0}", emphasize));
    }
    if (most >= 0) {
        const l = valued[most];
        const said = (q: LP) => written(q.own as number, q.text);
        why.push(word(lang, "{0} changed most: from {1} to {2}", series[most], said(l[0]), said(l[l.length - 1])));
    }
    const caption = fit(why.join(" · "), k.name, w - 2 * PAD);
    const captioned = caption !== "" && titled(h);
    if (captioned) {
        p.push(textW(PAD, top + k.name / 2 + 1, caption, k.name, k.label, "start", 0, 600));
        top += k.name + 8;
    }
    top += titleAbove(p, k, yTitle, tyt, top, w);
    // the last values after the names at the lines' ends, those of the lines that reach the end
    let endKey = -Infinity;
    for (const l of pts) {
        for (const q of l) {
            endKey = q.v !== null ? Math.max(endKey, q.key) : endKey;
        }
    }
    let tails: (string | null)[] = valued.map((l) => {
        const last = l[l.length - 1];
        return atEnds && showLabels && labelMode === "last" && last && last.key === endKey ? written(last.own as number, last.text) : null;
    });
    const ends: string[] = series.map((s) => nameIn(s, tg.set.size, Math.min(110, w * 0.3)));
    const tailW = (si: number): number => (tails[si] !== null ? est(tails[si] as string, fontSize) + 5 : 0);
    // the end labels' room
    let endW = 0;
    if (atEnds) {
        const widestEnd = () => ends.reduce((a, s, si) => Math.max(a, est(s, tg.set.size) + tailW(si)), 0);
        // the values stay at their points where they would take too much from the lines
        if (widestEnd() + 20 > Math.max(130, w * 0.34)) {
            tails = tails.map(() => null);
        }
        endW = widestEnd();
        endW = endW > 0 ? Math.min(endW + 20, Math.max(130, w * 0.34)) : 0;
    }
    const mid = top + STRIP / 2;
    // (in a low visual the marks stand over the plot's own top)
    if (events.any() && titled(h)) {
        top += STRIP;
    }
    top += showLabels && !(labelMode === "last" && tails.every((t) => t !== null)) ? fontSize + 6 : 6;
    const yLabels = yd.ticks.map((t) => (percent ? pctText(t, tickDecimals(yd.step), lang) : unit.tick(ty, t, yd.step, maxAbs, true)));
    let lw = 0;
    for (const l of showY ? yLabels : []) {
        lw = Math.max(lw, est(l, ty.set.size));
    }
    const x0 = PAD + Math.max(lw, 10) + 6;
    const x1 = w - PAD - (endW > 0 ? endW : 4);
    const y0 = top;
    const xRow = showX ? 18 + Math.max(tx.set.size - k.tick, 0) : 4;
    const foot = h - PAD - (legendTop ? 0 : rowH);
    const y1 = foot - xRow - titleRow(k, xTitle, txt);
    if (x1 - x0 < 20 || y1 - y0 < 20) {
        return out;
    }
    const sy = (v: number) => y1 - ((v - yd.lo) / (yd.hi - yd.lo)) * (y1 - y0);
    // the x scale
    let lo = 0;
    let hi = 1;
    let gap = 1;
    let xd: Domain | null = null;
    if (kind === "time") {
        const keys: number[] = [];
        for (const l of pts) {
            for (const q of l) {
                keys.push(q.key / MS_PER_DAY + EPOCH);
            }
        }
        keys.sort((a, b) => a - b);
        lo = keys[0];
        hi = keys[keys.length - 1];
        gap = Infinity;
        for (let i = 1; i < keys.length; i++) {
            if (keys[i] - keys[i - 1] > 1e-9) {
                gap = Math.min(gap, keys[i] - keys[i - 1]);
            }
        }
        if (!(hi > lo)) {
            lo -= 1;
            hi += 1;
        }
        if (!isFinite(gap)) {
            gap = 1;
        }
    } else if (kind === "number") {
        const keys: number[] = [];
        for (const l of pts) {
            for (const q of l) {
                keys.push(q.key);
            }
        }
        xd = domain(keys, false, null, null, 5);
    }
    const n = cats.length;
    const sx = (key: number): number => {
        if (kind === "time") {
            return x0 + ((key / MS_PER_DAY + EPOCH - lo) * (x1 - x0)) / (hi - lo);
        }
        if (xd !== null) {
            return x0 + ((key - xd.lo) / (xd.hi - xd.lo)) * (x1 - x0);
        }
        return n <= 1 ? (x0 + x1) / 2 : x0 + (key * (x1 - x0)) / (n - 1);
    };
    // grid, y ticks, x ticks
    out.chart = [x0, y0, x1 - x0, y1 - y0];
    plotBack(p, o, x0, y0, x1 - x0, y1 - y0);
    const zoned = spans.fill(p, k, [x0, y0, x1, y1], (across, v) => (across ? sx(v) : sy(v)));
    const axis = axisInk(o, k);
    const everyY = everyTick(yd, y1 - y0, ty.set.size);
    for (let i = 0; i < yd.ticks.length; i++) {
        const yy = sy(yd.ticks[i]);
        gridLine(p, o, k, x0, yy, x1, yy);
        if (showY && i % everyY === 0) {
            p.push(dressed(text(x0 - 4, yy, yLabels[i], ty.set.size, k.text, "end"), ty));
        }
    }
    let xt: [number, string][] = [];
    if (kind === "time") {
        xt = timeTicks(lo, hi, gap, x0, x1, tx.set.size, axisFmt, lang);
    } else if (xd !== null) {
        const d = xd;
        for (const t of d.ticks) {
            const s = tickText(t, formatIn(input, 0), lang);
            if (s !== "") {
                xt.push([sx(t), s !== null ? s : compact(t, tickDecimals(d.step), lang)]);
            }
        }
    } else {
        xt = cats.map((c, i) => [sx(i), c]);
    }
    let widest = 0;
    for (const t of xt) {
        widest = Math.max(widest, est(t[1], tx.set.size));
    }
    if (kind === "category") {
        // a long name is cut rather than the only one written
        widest = Math.min(widest, LONG_NAME * tx.set.size);
    }
    const room = xt.length > 1 ? (x1 - x0) / (xt.length - 1) : x1 - x0;
    const every = kind === "time" ? 1 : Math.max(1, Math.ceil((widest + 6) / Math.max(room, 1)));
    let end = -Infinity;
    for (let i = 0; i < xt.length && showX; i++) {
        if (i % every !== 0) {
            continue;
        }
        const long = Math.min(Math.max(LONG_NAME * tx.set.size, room * every - 4), x1 - x0);
        const s = kind === "category" ? nameIn(xt[i][1], tx.set.size, Math.max(long, 0)) : xt[i][1];
        // (the first name, moved inside the visual, can reach the second)
        const mid = inside(xt[i][0], s, tx.set.size, w);
        const half = est(s, tx.set.size) / 2;
        if (s === "" || mid - half < end + 2) {
            continue;
        }
        end = mid + half;
        p.push(line(xt[i][0], y1, xt[i][0], y1 + 3, axis, 1));
        p.push(dressed(text(mid, y1 + 10 + (tx.set.size - k.tick) / 2, s, tx.set.size, k.text, "middle"), tx));
    }
    p.push(line(x0, y1, x1, y1, axis, 1));
    titleBelow(p, k, xTitle, txt, x0, x1, foot);
    if (rowH > 0 && !legendTop) {
        legend(out, input, k, lgTitle, series, colors, PAD, legendFoot(k, tg, h), w - PAD, tg, "dash", 0, markers ? "dotted" : "line");
    }
    // the forecast cutoff (dates only, inside the data's range)
    let cutoff: number | null = null;
    if (kind === "time" && forecastFrom !== "") {
        const ms = forecastFrom === "today" ? (input && typeof input.today === "number" && isFinite(input.today) ? input.today : null) : parseIso(forecastFrom);
        if (ms !== null) {
            const sr = ms / MS_PER_DAY + EPOCH;
            if (sr > lo && sr <= hi) {
                cutoff = sx(ms);
            }
        }
    }
    const xs = pts.map((l) => l.map((q) => sx(q.key)));
    // without colours, the series that tells the story is the solid line
    const dashOf = (si: number): number => (!story ? si : si === hero ? 0 : si < hero ? si + 1 : si);
    // what the words keep clear of: the lines, then the words themselves
    const clear = new Clear();
    pts.forEach((l, si) => {
        for (const second of [false, true]) {
            let run: number[][] = [];
            l.forEach((q, i) => {
                const v = second ? q.v2 : q.v;
                if (v === null) {
                    clear.line(si, run);
                    run = [];
                } else {
                    run.push([xs[si][i], sy(v)]);
                }
            });
            clear.line(si, run);
        }
        l.forEach((q, i) => {
            if (markers && q.v !== null) {
                clear.mark([xs[si][i] - 4, sy(q.v) - 4, xs[si][i] + 4, sy(q.v) + 4]);
            }
        });
    });
    // what happened, behind the lines
    events.draw(p, out.hits, clear, pts.length, k, input, lang, sx, [x0, y0, x1, y1], mid);
    // shading beyond the threshold and between the two measures
    thresholds.forEach((t, at) => {
        for (let si = 0; si < pts.length; si++) {
            shade(p, xs[si], pts[si].map((q) => q.v), pts[si].map(() => t.v), sy, (s) => ((t.side === "above" ? s > 0 : s < 0) ? t.color : null), 0.25, [5 + at, 5 + at]);
        }
    });
    if (hasV2 && band) {
        for (let si = 0; si < pts.length; si++) {
            shade(p, xs[si], pts[si].map((q) => q.v), pts[si].map((q) => q.v2), sy, (s) => (s > 0 ? bandUp : bandDown), bandOpacity, [1, 2]);
        }
    }
    // areas, under each run of the line
    const base = sy(Math.min(Math.max(0, yd.lo), yd.hi));
    if (area) {
        for (let si = 0; si < pts.length; si++) {
            let run: number[][] = [];
            // stacked: down to the series below, else to zero
            let low: number[][] = [];
            const flush = () => {
                if (run.length >= 2) {
                    const shape = stacked ? run.concat(low.slice().reverse()) : run.concat([[run[run.length - 1][0], base], [run[0][0], base]]);
                    const m = marked(poly(shape, areaFill !== "" ? areaFill : colors[si], areaOpacity), "area");
                    p.push(inked(lit ? dim(m) : m, "veil", pts.length > 1 ? (si % 4) + 1 : 0));
                }
                run = [];
                low = [];
            };
            for (let i = 0; i < pts[si].length; i++) {
                const v = pts[si][i].v;
                if (v === null) {
                    flush();
                } else {
                    run.push([xs[si][i], sy(v)]);
                    low.push([xs[si][i], sy(Math.min(Math.max(pts[si][i].base, yd.lo), yd.hi))]);
                }
            }
            flush();
        }
    }
    // the second measure's lines
    if (hasV2) {
        for (let si = 0; si < pts.length; si++) {
            let run: number[][] = [];
            const flush = () => {
                if (run.length >= 2) {
                    p.push(inked(pathP(run, mix(colors[si], k.surface, 0.45), Math.max(width * 0.6, 1)), "dash", dashOf(si)));
                }
                run = [];
            };
            for (let i = 0; i < pts[si].length; i++) {
                const v2 = pts[si][i].v2;
                if (v2 === null) {
                    flush();
                } else {
                    run.push([xs[si][i], sy(v2)]);
                }
            }
            flush();
        }
    }
    // the lines: runs of points with a value, split where the rule or the forecast changes
    const firstPrim: number[] = pts.map(() => -1);
    // the line in colour over the grey ones
    const lineOrder = pts.map((_, si) => si).filter((si) => !(story && si === hero)).concat(story ? [hero] : []);
    for (const si of lineOrder) {
        const muted = lit || (!story && hot >= 0 && hot !== si);
        const c = muted ? mix(colors[si], k.surface, lit ? 0.6 : 0.55) : colors[si];
        const wd = hero === si ? width * (story ? 1.4 : 1.6) : hero >= 0 ? Math.max(width * 0.7, 1) : width;
        const rcs = rules.map((r) => (muted ? mix(r.color, k.surface, lit ? 0.6 : 0.55) : r.color));
        // `ruled`: the rule colouring the stretch (-1: none)
        const emit = (pp: number[][], dashed: boolean, ruled: number) => {
            if (firstPrim[si] < 0) {
                firstPrim[si] = p.length;
            }
            const stroke = ruled >= 0 ? rcs[ruled] : c;
            if (dashed) {
                dashes(p, pp, stroke, wd, 6, 4);
            } else {
                const m = pathP(pp, stroke, wd);
                p.push(ruled >= 0 ? inked(m, "ruled", dashOf(si), ruled) : inked(m, "dash", dashOf(si)));
            }
        };
        let run: number[] = [];
        const flush = () => {
            if (run.length === 1) {
                const q = pts[si][run[0]];
                if (!markers && q.v !== null) {
                    if (firstPrim[si] < 0) {
                        firstPrim[si] = p.length;
                    }
                    p.push(circle(xs[si][run[0]], sy(q.v), wd / 2 + 1.5, c, 1));
                }
            }
            let cur: number[][] = [];
            let curDashed = false;
            let curRuled = -1;
            for (let j = 1; j < run.length; j++) {
                const a = run[j - 1];
                const b = run[j];
                const ax = xs[si][a];
                const bx = xs[si][b];
                const va = pts[si][a].v as number;
                const vb = pts[si][b].v as number;
                const ts: number[] = [0, 1];
                if (cutoff !== null && ax < cutoff && bx > cutoff) {
                    ts.push((cutoff - ax) / (bx - ax));
                }
                for (const r of rules) {
                    if ((va - r.v) * (vb - r.v) < 0) {
                        ts.push((r.v - va) / (vb - va));
                    }
                }
                ts.sort((x, y) => x - y);
                for (let t = 1; t < ts.length; t++) {
                    const ta = ts[t - 1];
                    const tb = ts[t];
                    if (!(tb > ta)) {
                        continue;
                    }
                    const tm = (ta + tb) / 2;
                    const dashed = cutoff !== null && ax + (bx - ax) * tm >= cutoff;
                    const mv = va + (vb - va) * tm;
                    // the first rule the stretch's middle meets
                    let ruled = -1;
                    for (let ri = 0; ri < rules.length && ruled < 0; ri++) {
                        if (rules[ri].side === "above" ? mv > rules[ri].v : mv < rules[ri].v) {
                            ruled = ri;
                        }
                    }
                    const pa = [ax + (bx - ax) * ta, sy(va + (vb - va) * ta)];
                    const pb = [ax + (bx - ax) * tb, sy(va + (vb - va) * tb)];
                    if (cur.length > 0 && (dashed !== curDashed || ruled !== curRuled)) {
                        emit(cur, curDashed, curRuled);
                        cur = [];
                    }
                    if (cur.length === 0) {
                        cur.push(pa);
                        curDashed = dashed;
                        curRuled = ruled;
                    }
                    cur.push(pb);
                }
            }
            if (cur.length >= 2) {
                emit(cur, curDashed, curRuled);
            }
            run = [];
        };
        for (let i = 0; i < pts[si].length; i++) {
            if (pts[si][i].v === null) {
                flush();
            } else {
                run.push(i);
            }
        }
        flush();
        // another visual's selection: the highlighted parts over the muted line
        // (a lone highlighted point is a dot, as a lone point of the line is)
        if (lit) {
            let hr: number[][] = [];
            const hflush = () => {
                if (hr.length >= 2) {
                    p.push(inked(pathP(hr, colors[si], wd), "dash", dashOf(si)));
                } else if (hr.length === 1 && !markers) {
                    p.push(circle(hr[0][0], hr[0][1], wd / 2 + 1.5, colors[si], 1));
                }
                hr = [];
            };
            for (let i = 0; i < pts[si].length; i++) {
                const hv = pts[si][i].hl;
                if (hv === null || pts[si][i].v === null) {
                    hflush();
                } else {
                    hr.push([xs[si][i], sy(hv)]);
                }
            }
            hflush();
        }
    }
    for (const t of thresholds) {
        if (t.v >= yd.lo && t.v <= yd.hi) {
            const ty = sy(t.v);
            dashes(p, [[x0, ty], [x1, ty]], t.color, 1.5, 6, 4);
            const s = percent ? pctText(t.v, pctDecimals(t.v), lang) : unit.short(t.v);
            // at the right over its line, else where no line crosses it
            const wd = est(s, k.tick);
            const half = k.tick / 2;
            const over = Math.max(ty - 8, y0 + 4);
            const under = Math.min(ty + 8, y1 - half);
            const boxAt = (q: number[]) => [q[0] - wd - 1, q[1] - half, q[0] + 1, q[1] + half];
            const third = (x1 - x0) / 3;
            const places: number[][] = [];
            for (const x of [x1 - 2, x0 + wd + 4, x1 - 2 - third, x1 - 2 - 2 * third]) {
                places.push([x, over], [x, under]);
            }
            const free = places.filter((q) => clear.free(boxAt(q)));
            const at = free.length > 0 ? free[0] : places[0];
            const b = boxAt(at);
            // (on a plate: the shading may be under it)
            p.push(plate(k, b));
            clear.mark(b);
            p.push(text(at[0], at[1], s, k.tick, k.text, "end"));
        }
    }
    const unsaid = spanNames(p, k, zoned, clear);
    if (cutoff !== null) {
        dashes(p, [[cutoff, y0], [cutoff, y1]], optColor(o, "forecastColor", k.axis), 1, 4, 3);
        // whole at the right of its line, else at the left, where no line crosses it when it can
        const s = word(lang, "Forecast");
        const wd = est(s, k.tick);
        const half = k.tick / 2;
        const cx = cutoff;
        const boxAt = (q: { right: boolean; y: number }) => {
            const a = q.right ? cx + 4 : cx - 4 - wd;
            return [a - 1, q.y - half, a + wd + 1, q.y + half];
        };
        const places = [{ right: true, y: y0 + 6 }, { right: false, y: y0 + 6 }, { right: true, y: y1 - 8 }, { right: false, y: y1 - 8 }].filter((q) => (q.right ? cx + 4 + wd <= x1 + 1 : cx - 4 - wd >= x0));
        const at = places.filter((q) => clear.free(boxAt(q))).concat(places)[0];
        if (at) {
            const b = boxAt(at);
            if (!clear.uncrossed(b, -1)) {
                p.push(plate(k, b));
            }
            clear.mark(b);
            p.push(text(at.right ? cx + 4 : cx - 4, at.y, s, k.tick, k.text, at.right ? "start" : "end"));
        }
    }
    // the points' targets: markers (or invisible ones), else each line
    const hitPoints = count <= MAX_HIT_POINTS;
    // a curve alone shows the point its identity makes stand out
    const at = pts.length === 1 && !markers && hitPoints ? spot(k, pts[0].map((q) => q.v)) : -1;
    for (let si = 0; si < pts.length; si++) {
        if (!hitPoints) {
            if (firstPrim[si] >= 0 && pts[si].length > 0) {
                out.hits.push({ row: others[si] ? -1 : pts[si][0].row, prim: firstPrim[si], series: si, line: true });
            }
            continue;
        }
        for (let i = 0; i < pts[si].length; i++) {
            const q = pts[si][i];
            if (q.v === null) {
                continue;
            }
            const x = xs[si][i];
            const y = sy(q.v);
            const m = markers ? dot(k, x, y, Math.max(width + 1, 3), colors[si], 1) : i === at ? dot(k, x, y, Math.max(width + 2, 5), colors[si], 1) : circle(x, y, 4, colors[si], 0);
            const fade = lit && q.hl === null;
            const hit: any = { row: q.row, prim: p.length, series: si, point: i };
            if (fade) {
                hit.fade = true;
            }
            if (others[si]) {
                // several series' values: no row's own
                hit.other = true;
                hit.value = q.sum;
            }
            out.hits.push(hit);
            p.push(fade ? dim(m) : m);
        }
    }
    // what the pointer reads between them; past so many, one category every half pixel is enough
    const seen = hitPoints ? null : apart(xs);
    out.near = { area: [x0, y0, x1 - x0, y1 - y0], points: [] };
    for (let si = 0; si < pts.length; si++) {
        for (let i = 0; i < pts[si].length; i++) {
            const q = pts[si][i];
            if (q.v !== null && (seen === null || seen.has(xs[si][i]))) {
                const hit: any = { row: q.row, prim: -1, series: si, point: i };
                if (others[si]) {
                    hit.other = true;
                    hit.value = q.sum;
                }
                out.near.points.push({ x: xs[si][i] - x0, y: sy(q.v) - y0, color: colors[si], hit });
            }
        }
    }
    // value labels: the series' own order, one that would run into a label written goes under its
    // point, or is left out
    if (showLabels) {
        const boxes: number[][] = [];
        // from a point to its label
        const gap = markers ? 12 : at >= 0 ? 15 : 9;
        // the lines' ends: no label lies over another line's
        const dots = pts.map((l, si) => {
            for (let i = l.length - 1; i >= 0; i--) {
                const v = l[i].v;
                if (v !== null) {
                    return [xs[si][i] - 2, sy(v) - 2, xs[si][i] + 2, sy(v) + 2];
                }
            }
            return null;
        });
        for (let si = 0; si < pts.length; si++) {
            const l = pts[si];
            const at: [number, string][] = [];
            let first = -1;
            let last = -1;
            let lo2 = -1;
            let hi2 = -1;
            let nv = 0;
            for (let i = 0; i < l.length; i++) {
                const v = l[i].own;
                if (v === null) {
                    continue;
                }
                nv++;
                if (first < 0) {
                    first = i;
                }
                last = i;
                if (lo2 < 0 || v < (l[lo2].own as number)) {
                    lo2 = i;
                }
                if (hi2 < 0 || v > (l[hi2].own as number)) {
                    hi2 = i;
                }
            }
            if (labelMode === "last" && last >= 0) {
                // (written after its name, where that has room)
                if (tails[si] === null) {
                    at.push([last, "n"]);
                }
            } else if (labelMode === "minmax" && hi2 >= 0) {
                at.push([hi2, "n"]);
                if (lo2 !== hi2) {
                    at.push([lo2, "s"]);
                }
            } else if (labelMode === "all" && nv <= MAX_ALL_LABELS) {
                for (let i = 0; i < l.length; i++) {
                    if (l[i].v !== null) {
                        at.push([i, "n"]);
                    }
                }
            }
            for (const [i, side] of at) {
                const own = l[i].own as number;
                const s = written(own, l[i].text);
                const half = est(s, fontSize) / 2 + (k.pills ? 5 : 0);
                // clear of the names at the lines' ends
                const edge = endW > 0 ? x1 + 3 : w;
                const from = showY ? x0 - 3 : 0;
                const x = Math.max(Math.min(xs[si][i], edge - half), from + half);
                const tall = fontSize / 2 + (k.pills ? 3 : 0);
                const away = gap + tall - 5;
                const top = sy(l[i].v as number);
                // (a value beyond another line would be read as that line's)
                const px = xs[si][i];
                const stem = (b: number[]): number[] => {
                    const [from, to] = b[3] < top ? [b[3], top - 1] : [top + 1, b[1]];
                    return [px - 1, Math.min(from, to), px + 1, Math.max(from, to)];
                };
                const boxAt = (sd: string, crossed: number): number[] | null => {
                    const y = top + (sd === "n" ? -away : away);
                    const b = [x - half, y - tall, x + half, y + tall];
                    return !boxes.some((q) => meets(b, q)) && !dots.some((q, o) => o !== si && q !== null && meets(b, q)) && (sd === "n" || b[3] <= y1) && (crossed === 0 ? clear.free(b) : crossed === 1 ? clear.open(b) && clear.uncrossed(b, si) : true) && clear.uncrossed(stem(b), si) ? b : null;
                };
                const other = side === "n" ? "s" : "n";
                // on a side no line crosses, when there is one, else on its own line, else anywhere
                let on = side;
                let b: number[] | null = null;
                let under = false;
                for (const [sd, crossed] of [[side, 0], [other, 0], [side, 1], [other, 1], [side, 2], [other, 2]] as [string, number][]) {
                    if (b === null) {
                        on = sd;
                        b = boxAt(sd, crossed);
                        under = crossed > 0;
                    }
                }
                if (b === null) {
                    continue;
                }
                if (under && !k.pills) {
                    p.push(plate(k, b));
                }
                boxes.push(b);
                clear.mark(b);
                const at2 = valueLabel(p, k, x, top, s, on, gap, fontSize);
                p[at2] = dressed(p[at2], tl);
            }
        }
    }
    // the series' names at the end of their lines, never one over another: those without room are counted
    let unnamed = 0;
    if (atEnds && endW > 0) {
        let ends2: { si: number; y: number; at: number }[] = [];
        for (let si = 0; si < pts.length; si++) {
            for (let i = pts[si].length - 1; i >= 0; i--) {
                const v = pts[si][i].v;
                if (v !== null) {
                    ends2.push({ si, y: sy(v), at: sy(v) });
                    if (story && si === hero) {
                        const x = xs[si][i];
                        p.push(dot(k, x, sy(v), 4.5, colors[si], 1));
                        clear.mark([x - 5, sy(v) - 5, x + 5, sy(v) + 5]);
                    }
                    break;
                }
            }
        }
        const gapY = (tails.some((t) => t !== null) ? Math.max(tg.set.size, fontSize) : tg.set.size) + 3;
        const floor = captioned || events.any() ? y0 : tg.set.size / 2 + 1;
        const places = Math.max(Math.floor((y1 - floor) / gapY), 0) + 1;
        if (ends2.length > places) {
            // the series in colour first, then the largest last values
            const last = (si: number) => (valued[si].length > 0 ? Math.abs(valued[si][valued[si].length - 1].own as number) : 0);
            ends2.sort((a, b) => (b.si === hero ? 1 : 0) - (a.si === hero ? 1 : 0) || last(b.si) - last(a.si) || a.si - b.si);
            unnamed = ends2.length - places;
            ends2 = ends2.slice(0, places);
        }
        ends2.sort((a, b) => a.y - b.y || a.si - b.si);
        let low = floor;
        for (const e of ends2) {
            e.y = Math.max(e.y, low);
            low = e.y + gapY;
        }
        let high = y1;
        for (const e of ends2.slice().reverse()) {
            e.y = Math.min(e.y, high);
            high = e.y - gapY;
        }
        for (const e of ends2) {
            const tail = tails[e.si];
            const s = fit(ends[e.si], tg.set.size, w - x1 - 16 - tailW(e.si));
            const c = colors[e.si];
            const main = story && e.si === hero;
            if (s !== "" || tail !== null) {
                // a story: a thin line to a name moved away from its line's end
                p.push(story ? line(x1 + (main ? 5 : 1), e.at, x1 + 12, e.y, c, 1) : circle(x1 + 8, e.y, 3.5, c, 1));
            }
            const ink = !story ? k.label : !main ? k.text : contrast(c, k.surface) >= 4.5 ? c : k.label;
            const x = x1 + 15;
            if (s !== "") {
                p.push(dressed(textW(x, e.y, s, tg.set.size, ink, "start", 0, !story ? 600 : main ? 700 : 400), tg));
            }
            if (tail !== null) {
                p.push(dressed(textW(x + (s !== "" ? est(s, tg.set.size) * wider(k, "names") + 5 : 0), e.y, tail, fontSize, ink, "start", 0, valueWeight(k)), tl));
            }
        }
    }
    // the notes: the author's on the series in colour, the field's on their own points
    const notes: Note[] = [];
    let outside = 0;
    const of = Math.max(hero, 0);
    const main = pts[of].filter((q) => q.v !== null);
    for (const n of typedNotes(o)) {
        const key = keyOf(n.at);
        // the nearest point of the series, for a date between two
        let near: LP | null = null;
        if (key !== null && main.length > 0 && key >= main[0].key && key <= main[main.length - 1].key) {
            for (const q of main) {
                if (near === null || Math.abs(q.key - key) < Math.abs(near.key - key)) {
                    near = q;
                }
            }
        }
        if (near === null || (kind === "category" && near.key !== key)) {
            outside++;
        } else {
            notes.push({ x: sx(near.key), y: sy(near.v as number), of, text: n.text, color: colors[of] });
        }
    }
    const given: Note[] = [];
    pts.forEach((l, si) => {
        l.forEach((q) => {
            if (q.note !== "" && q.v === null) {
                outside++;
            } else if (q.note !== "") {
                given.push({ x: sx(q.key), y: sy(q.v as number), of: si, text: q.note, color: colors[si] });
            }
        });
    });
    given.sort((a, b) => a.x - b.x || a.of - b.of);
    const unwritten = writeNotes(p, k, notes.concat(given), clear, [x0, y0, x1, y1]);
    cut(cuts, "Zones not drawn: {0}", spans.left);
    cut(cuts, "Names not written: {0}", unnamed + unsaid);
    cut(cuts, "Notes not written: {0}", unwritten);
    cut(cuts, "Notes outside the data: {0}", outside);
    return out;
}
