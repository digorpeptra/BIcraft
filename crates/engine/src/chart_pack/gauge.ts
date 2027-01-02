// BIcraft Gauge / KPI+ (docs/formats/waterfall-gauge.md "Gauge / KPI+"): one value against its range
// (minimum, up to three thresholds, maximum, each from a role or the format pane), the range
// drawn as free colour bands, a target marker and the variance from the target or the previous
// value, in four styles: a radial arc, a linear bullet, a KPI card, or the trend over its usual
// range (bounds given, or found from the earlier values). With a trend field the
// value is the latest point's and a sparkline of every point runs along the foot. Values are
// written with their field's format string. Drawn with BIcraft's look
// (docs/formats/visual-look.md). The TypeScript twin of crates/render/src/chart_pack/gauge.rs.
"use strict";

import { FormatUnit, Out, PAD, Prim, axisInk, cellLabel, cellNum, circle, dressed, est, fit, fmtAuto, fmtFixed, hlNum, highlighted, line, langOf, ownFormat, lookOfInput, optBool, optColor, optNum, optionsOf, poly, r2, rect, rowsOf, shownOr, styledLine, text, textIn } from "./kit";
import { TextOpts, domain, inside, localNum, percentText, textOpts } from "./spec";
import { Look, band, bar, bold, color, dim, dot, lineWidth, mix, part, pushCard, targetWidth, textW, minimal } from "./runtime/style";
import { marked } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { nameIn } from "./runtime/room";
import { LEFT_MULTIPLES, SEEN_MULTIPLES } from "./runtime/scroll";
import { word } from "./runtime/strings";
import { sinCos } from "./arcs";
import { Cells, GAP, GridOut, groups, put } from "./multiples";
import { formatNumber } from "./runtime/format";
import { rowColorIn } from "./runtime/fills";
import { widerIn } from "./runtime/identity";

/** Most sparkline points drawn as dots (each a data point); beyond, only the latest. */
export const MAX_DOTS = 60;
/** Values beyond this size are not read. */
export const MAX_ABS = 1e15;
/** The input cell of the `multiples` role. */
const MULTIPLES = 9;
/** The band colours' bases, worst to best (drawn softened unless a band colour is set). */
export const BAND_BASES = ["#D64545", "#E0A100", "#2E9E5B", "#1C7A45"];
/** The bases each band count takes, worst to best. */
const BAND_PICKS = [[0], [0, 2], [0, 1, 2], [0, 1, 2, 3]];
const GOOD = ["#137A3F", "#5BD08A"];
const BAD = ["#C0392B", "#FF7B6E"];
/** The fewest earlier values a usual range is found from, and how many standard deviations it reaches on each side of their average. */
const EARLIER = 5;
const DEVIATIONS = 2;
const NO_TREND = "The usual range needs a field in Trend.";
const TOO_FEW = "Too few earlier values to find a usual range: give its bounds.";

interface Pt {
    row: number;
    v: number;
    label: string;
}

function numOf(v: any): number | null {
    const n = cellNum(v);
    return n !== null && Math.abs(n) <= MAX_ABS ? n : null;
}

function optVal(o: any, k: string): number | null {
    return numOf(o[k]);
}

/** A value written with its field's whole format string (scaling commas included); without one, as the pack writes numbers. */
export function fmtNum(v: number, f: string, lang: string): string {
    const g = Array.from(f).slice(0, 200).join("");
    return g.trim() === "" ? localNum(fmtAuto(v), lang) : formatNumber(v, g.trim(), lang);
}

export function signed(v: number, s: string): string {
    return v > 0 && s !== "" && s.charAt(0) !== "+" && s.charAt(0) !== "-" ? "+" + s : s;
}

export function pctText(p: number, lang?: string): string {
    const l = lang || "";
    return signed(p, percentText(localNum(fmtFixed(p * 100, 1), l), l));
}

/** A ring sector of the half-circle gauge from fraction `f0` to `f1` (0 at the left end, 1 at the right), between radii `r0` and `r1`. */
function arc(cx: number, cy: number, r0: number, r1: number, f0: number, f1: number, fill: string): Prim {
    const segs = Math.max(2, Math.ceil(48 * (f1 - f0)));
    const pts: number[][] = [];
    for (let i = 0; i <= segs; i++) {
        const sc = sinCos(Math.PI * (1 - (f0 + ((f1 - f0) * i) / segs)));
        pts.push([cx + r1 * sc[1], cy - r1 * sc[0]]);
    }
    for (let i = segs; i >= 0; i--) {
        const sc = sinCos(Math.PI * (1 - (f0 + ((f1 - f0) * i) / segs)));
        pts.push([cx + r0 * sc[1], cy - r0 * sc[0]]);
    }
    return poly(pts, fill, 1);
}

/** What every style draws from. */
interface G {
    pts: Pt[];
    row: number;
    val: number;
    target: number | null;
    min: number;
    max: number;
    /** The lowest and the highest value of all the small multiples, when they share one scale. */
    seen: number[];
    edges: number[];
    bands: string[];
    valueFill: string;
    targetFill: string;
    targetW: number;
    /** The inks the format pane can set: the needle, the threshold ticks, the secondary texts (minimum, maximum, thresholds, trend axis, reference), the trend line and its axis. */
    needleInk: string;
    tickInk: string;
    scaleInk: string;
    trendInk: string;
    axisInk: string;
    valText: string;
    /** The Data labels card's settings of the value, and its size when set (else each style's own). */
    tl: TextOpts;
    /** The scale's texts (minimum, maximum, thresholds) and the KPI card's reference line: their cards' font, size and colour, by default the tick size and `scaleInk`. */
    st: TextOpts;
    rt: TextOpts;
    vsOwn: number | null;
    /** How much wider the value's font is than the layouts take a letter to be. */
    wide: number;
    minText: string;
    maxText: string;
    /** The variance line ("" without a target or previous value) and its ink. */
    varText: string;
    /** The variance line with less and less of it, for the arc's narrow middle: the whole line, then without its words, then the difference alone. */
    varTexts: string[];
    varInk: string;
    refText: string;
    ref: number | null;
    refKind: string;
    /** The highlighted part of the value (null: none). */
    hv: number | null;
    lit: boolean;
    /** The thresholds inside the range (the bands' inner edges) and their texts. */
    ticks: [number, string][];
    /** The value's format string, for the scale and the usual range. */
    scaleF: string;
    /** The inks of better and of worse than the reference. */
    judged: string[];
    /** The sparkline's lowest and highest values and their texts (its axis). */
    sparkLo: [number, string];
    sparkHi: [number, string];
}

/** A text card of the gauge's (`<prefix>Family`, `<prefix>Size`, `<prefix>Color`) over `size` and `ink`. */
function labelOpts(o: any, prefix: string, size: number, ink: string): TextOpts {
    return textOpts({ t: { family: o[prefix + "Family"], size: o[prefix + "Size"], color: o[prefix + "Color"] } }, "t", size, ink);
}

function frac(g: G, v: number): number {
    return Math.min(Math.max((v - g.min) / (g.max - g.min), 0), 1);
}

/** The difference `diff` of two percentages in points (`-8 pts`): in percent it would read as the relative change; null when format `f` writes no percentage. */
export function pointsText(diff: number, f: string, lang: string): string | null {
    const s = signed(diff, fmtNum(diff, f, lang)).trim();
    return s.charAt(s.length - 1) === "%" ? word(lang, "{0} pts", s.slice(0, -1).trim()) : null;
}

/** Bold's bands behind the one colour: greys from the lowest band up, lighter one by one. */
function stagedBand(k: Look, j: number): string {
    return mix(k.label, k.surface, 0.76 + 0.06 * Math.min(j, 3));
}

/** Number `key` of the gauge whose latest row is `r`: its field's in column `c`, else the option's. */
function numAt(o: any, r: any[], c: number, key: string): number | null {
    const x = numOf(r[c]);
    return x !== null ? x : optVal(o, key);
}

/** The thresholds of a gauge whose latest row is `r`, in the order given. */
function thresholds(o: any, r: any[]): number[] {
    return [0, 1, 2].map((j) => numAt(o, r, 5 + j, "threshold" + (j + 1))).filter((t): t is number => t !== null);
}

/** The ends of the scale of a gauge whose latest row is `r`, its value `val`: the fields' or the options', else from zero, or from under the value and its target when one is below it, to a round number over them and the thresholds. */
function rangeOf(o: any, r: any[], val: number): [number, number] {
    const target = numAt(o, r, 2, "target");
    const lo = numAt(o, r, 3, "min");
    const ends = [val].concat(target !== null ? [target] : []);
    const under = lo === null && ends.some((v) => v < 0);
    const min = lo !== null ? lo : under ? domain(ends, true, null, null, 4).lo : 0;
    const max = numAt(o, r, 4, "max");
    if (max !== null && max > min) {
        return [min, max];
    }
    const vals = [min, val].concat(thresholds(o, r), target !== null ? [target] : []);
    const hi = under ? domain(vals, true, null, null, 4).hi : domain(vals, false, min, null, 4).hi;
    return [min, hi > min ? hi : min + 1];
}

/** What the small multiples share when one scale is asked for all: the ends of the widest, and the lowest and the highest of their values and targets. */
interface Shared {
    ends: [number, number];
    seen: [number, number];
}

/** The scale of all the small multiples `groups`, those out of view too, so that it stays while they scroll. */
function shared(input: any, rows: any[][], groups: [string, number[]][]): Shared | null {
    const o = optionsOf(input);
    const ends: [number, number] = [Infinity, -Infinity];
    const seen: [number, number] = [Infinity, -Infinity];
    const widen = (a: [number, number], lo: number, hi: number) => {
        a[0] = Math.min(a[0], lo);
        a[1] = Math.max(a[1], hi);
    };
    for (const [, keep] of groups) {
        let last = -1;
        for (const i of keep) {
            const v = numOf(rows[i][1]);
            if (v !== null) {
                widen(seen, v, v);
                last = i;
            }
        }
        if (last >= 0) {
            const r = rows[last];
            const [lo, hi] = rangeOf(o, r, numOf(r[1]) as number);
            widen(ends, lo, hi);
            const t = numAt(o, r, 2, "target");
            if (t !== null) {
                widen(seen, t, t);
            }
        }
    }
    return seen[0] <= seen[1] ? { ends, seen } : null;
}

function prepare(input: any, k: Look, keep: number[], same: Shared | null): G | null {
    const o = optionsOf(input);
    const lang = langOf(input);
    // the value's text: the Data labels card (its size -1 when not set)
    const tl = textIn(input, "labels", -1, k.label);
    const rows = rowsOf(input, MAX_ROWS);
    const pts: Pt[] = [];
    for (const i of keep) {
        if (i < 0 || i >= rows.length) {
            continue;
        }
        const v = numOf(rows[i][1]);
        if (v !== null) {
            pts.push({ row: i, v, label: cellLabel(input, 0, rows[i][0]) });
        }
    }
    if (pts.length === 0) {
        return null;
    }
    const cur = pts[pts.length - 1];
    const r = rows[cur.row];
    const val = cur.v;
    const target = numAt(o, r, 2, "target");
    const [min, max] = same !== null ? same.ends : rangeOf(o, r, val);
    const ts = thresholds(o, r).filter((t) => t > min && t < max).sort((a, b) => a - b);
    const edges = [min];
    for (const t of ts) {
        if (t !== edges[edges.length - 1]) {
            edges.push(t);
        }
    }
    edges.push(max);
    const nb = edges.length - 1;
    const lower = optBool(o, "lowerIsBetter", false);
    const picks = BAND_PICKS[Math.min(nb, 4) - 1];
    const bases: string[] = [];
    for (let j = 0; j < nb; j++) {
        bases.push(BAND_BASES[picks[lower ? nb - 1 - j : j]]);
    }
    const bands = bases.map((b, j) => optColor(o, "band" + (j + 1), nb === 1 ? k.empty : bold(k) ? stagedBand(k, j) : mix(b, k.surface, 0.62)));
    // a colour from a measure on the gauge's row, else the option's
    let valueFill = rowColorIn(input ? input.fills : undefined, "colors.value", cur.row) || optColor(o, "valueFill", color(k, 0));
    if (optBool(o, "valueByBand", false) && nb > 1) {
        let j = 0;
        while (j < nb - 1 && val >= edges[j + 1]) {
            j++;
        }
        valueFill = typeof o["band" + (j + 1)] === "string" ? bands[j] : bases[j];
    }
    let prev = numOf(r[8]);
    if (prev === null && pts.length >= 2) {
        prev = pts[pts.length - 2].v;
    }
    // each value's own format, dynamic, else its field's; the scale and the difference keep the value's field's
    const fieldF = (i: number): string => (input && Array.isArray(input.formats) && typeof input.formats[i] === "string" ? input.formats[i] : "");
    const cellF = (i: number, row: number): string => {
        const own = ownFormat(input, i, row);
        return own !== null ? own : fieldF(i);
    };
    const scaleF = fieldF(1);
    const want = o.compareTo === "previous" ? "previous" : "target";
    const prevF = numOf(r[8]) !== null ? cellF(8, cur.row) || scaleF : cellF(1, pts.length >= 2 ? pts[pts.length - 2].row : cur.row);
    let ref: number | null = null;
    let refKind = "";
    if (want === "previous" && prev !== null) {
        ref = prev;
        refKind = "previous";
    } else if (target !== null) {
        ref = target;
        refKind = "target";
    } else if (prev !== null) {
        ref = prev;
        refKind = "previous";
    }
    const f = cellF(1, cur.row);
    const refF = refKind === "previous" ? prevF : cellF(2, cur.row) || scaleF;
    let varText = "";
    let varInk = k.label;
    let refText = "";
    let varTexts: string[] = [];
    if (ref !== null) {
        const diff = val - ref;
        const points = pointsText(diff, scaleF, lang);
        const diffText = points !== null ? points : signed(diff, fmtNum(diff, scaleF, lang));
        varText = diffText;
        if (ref !== 0 && points === null) {
            varText += " (" + pctText(diff / Math.abs(ref), lang) + ")";
        }
        const bare = varText;
        varText = word(lang, refKind === "target" ? "{0} vs target" : "{0} vs previous", varText);
        const good = lower ? diff <= 0 : diff >= 0;
        // a colour from a measure on the gauge's row, else the option's
        const fx = rowColorIn(input ? input.fills : undefined, good ? "colors.good" : "colors.bad", cur.row);
        varInk = fx !== null ? fx : optColor(o, good ? "goodColor" : "badColor", (good ? GOOD : BAD)[k.night ? 1 : 0]);
        refText = word(lang, refKind === "target" ? "Target: {0}" : "Previous: {0}", fmtNum(ref, refF, lang));
        varTexts = [varText, bare, diffText];
    }
    const lit = highlighted(input);
    const ticks: [number, string][] = edges.slice(1, edges.length - 1).map((t) => [t, fmtNum(t, scaleF, lang)] as [number, string]);
    let sLo = Infinity;
    let sHi = -Infinity;
    for (const q of pts) {
        sLo = Math.min(sLo, q.v);
        sHi = Math.max(sHi, q.v);
    }
    const scaleInk = optColor(o, "scaleColor", k.text);
    return {
        ticks,
        scaleF,
        judged: [optColor(o, "goodColor", GOOD[k.night ? 1 : 0]), optColor(o, "badColor", BAD[k.night ? 1 : 0])],
        sparkLo: [sLo, fmtNum(sLo, scaleF, lang)],
        sparkHi: [sHi, fmtNum(sHi, scaleF, lang)],
        pts,
        row: cur.row,
        val,
        target,
        min,
        max,
        seen: same !== null ? same.seen : [],
        edges,
        bands,
        valueFill,
        targetFill: optColor(o, "targetFill", k.label),
        targetW: optNum(o, "targetWidth", 1, 10, targetWidth(k)),
        needleInk: optColor(o, "needleColor", k.label),
        tickInk: optColor(o, "tickColor", k.text),
        scaleInk,
        st: labelOpts(o, "scaleLabel", k.tick, scaleInk),
        rt: labelOpts(o, "targetLabel", k.tick, scaleInk),
        trendInk: optColor(o, "trendColor", valueFill),
        axisInk: axisInk(o, k),
        valText: !shownOr(tl, true) ? "" : new FormatUnit(f, lang).label(tl, val, Math.abs(val), fmtNum(val, f, lang)),
        tl,
        vsOwn: tl.set.size > 0 ? tl.set.size : null,
        wide: widerIn(k, "values", tl.set.family),
        minText: fmtNum(min, scaleF, lang),
        maxText: fmtNum(max, scaleF, lang),
        varText,
        varTexts,
        varInk,
        refText,
        ref,
        refKind,
        hv: lit ? part(val, hlNum(input, cur.row)) : null,
        lit,
    };
}

function valueHit(g: G, prim: number): any {
    return { row: g.row, prim, part: "value", value: g.val, target: g.target, ref: g.ref, refKind: g.refKind, min: g.min, max: g.max };
}

/** The trend's sparkline in the box (`x0`, `y0`)–(`x1`, `y1`): a line through every point, each a dot (only the latest past MAX_DOTS points). */
function spark(out: Out, k: Look, g: G, input: any, x0: number, y0: number, x1: number, y1: number): void {
    const p = out.prims;
    const n = g.pts.length;
    const lo = g.sparkLo[0];
    const hi = g.sparkHi[0];
    // the axis (option `trendAxis`): the highest and lowest values left of a vertical line, when
    // the box is two text lines tall and the texts take at most a third of its width
    const size = k.tick - 1;
    const aw = Math.max(est(g.sparkLo[1], size), est(g.sparkHi[1], size));
    if (optBool(optionsOf(input), "trendAxis", false) && y1 - y0 >= 2 * size && aw + 6 <= (x1 - x0) / 3) {
        const ax = x0 + aw + 3;
        p.push(line(ax, y0, ax, y1, g.axisInk, 1));
        if (hi > lo) {
            p.push(text(x0 + aw, y0 + size / 2, g.sparkHi[1], size, g.scaleInk, "end"));
            p.push(text(x0 + aw, y1 - size / 2, g.sparkLo[1], size, g.scaleInk, "end"));
        } else {
            p.push(text(x0 + aw, (y0 + y1) / 2, g.sparkHi[1], size, g.scaleInk, "end"));
        }
        x0 = ax + 4;
    }
    const xs = (i: number) => (n === 1 ? (x0 + x1) / 2 : x0 + ((x1 - x0) * i) / (n - 1));
    const ys = (v: number) => (hi > lo ? y1 - ((v - lo) / (hi - lo)) * (y1 - y0) : (y0 + y1) / 2);
    const lw = lineWidth(k);
    for (let i = 1; i < n; i++) {
        p.push(line(xs(i - 1), ys(g.pts[i - 1].v), xs(i), ys(g.pts[i].v), g.trendInk, lw));
    }
    for (let i = n <= MAX_DOTS ? 0 : n - 1; i < n; i++) {
        const q = g.pts[i];
        out.hits.push({ row: q.row, prim: p.length, part: "point", value: q.v, label: q.label });
        const d = dot(k, xs(i), ys(q.v), i === n - 1 ? 3.5 : 2.5, g.trendInk, 1);
        p.push(g.lit && part(q.v, hlNum(input, q.row)) === null ? dim(d) : d);
    }
}

/** The most width the figure `s` takes in a bold face of wide letters (`est` is that of a plain one, which the needle would run over): 0.72 em a character, a quarter more for a percent sign. */
function broad(s: string, size: number): number {
    return est(s, size) * (0.72 / 0.55) + (s.split("%").length - 1) * size * 0.25;
}

/** Where a ray from (`cx`, `cy`) along (`dx`, `dy`) leaves the boxes it crosses (`[x0, y0, x1, y1]` each): the largest exit distance, 0 when it crosses none. */
function rayExit(cx: number, cy: number, dx: number, dy: number, boxes: number[][]): number {
    const slab = (p: number, d: number, a: number, b: number): number[] | null => {
        if (Math.abs(d) < 1e-12) {
            return a <= p && p <= b ? [-Infinity, Infinity] : null;
        }
        const t1 = (a - p) / d;
        const t2 = (b - p) / d;
        return [Math.min(t1, t2), Math.max(t1, t2)];
    };
    let far = 0;
    for (const b of boxes) {
        const sx = slab(cx, dx, b[0], b[2]);
        const sy = slab(cy, dy, b[1], b[3]);
        if (sx === null || sy === null) {
            continue;
        }
        const t0 = Math.max(sx[0], sy[0], 0);
        const t1 = Math.min(sx[1], sy[1]);
        if (t1 >= t0) {
            far = Math.max(far, t1);
        }
    }
    return far;
}

function arcStyle(out: Out, k: Look, g: G, input: any, trend: boolean, w: number, h: number): void {
    const p = out.prims;
    const o = optionsOf(input);
    const ss = g.st.set.size;
    const trendH = trend && h >= 120 ? Math.min(40, h * 0.22) : 0;
    const ah = h - 2 * PAD - (trendH > 0 ? trendH + 6 : 0) - (ss + 6);
    let R = Math.min((w - 2 * PAD) / 2 - 4, ah - 4);
    // threshold ticks (option `thresholdTicks`): their values outside the ring take room around
    // it when the ring keeps a radius of 16 px or more, else the ticks go without their values
    const ticks = optBool(o, "thresholdTicks", false) && g.ticks.length > 0;
    let side = 0;
    for (const t of g.ticks) {
        side = Math.max(side, est(t[1], ss));
    }
    side += 6;
    const top = ss + 6;
    const withR = Math.min((w - 2 * PAD) / 2 - 4 - side, ah - 4 - top);
    const tickTexts = ticks && withR >= 16;
    if (tickTexts) {
        R = withR;
    }
    if (!(R >= 16)) {
        const vs = wholeSize(g, Math.min(Math.max(h * 0.3, 10), 28), w - 2 * PAD);
        const s = wholeText(g, vs, w - 2 * PAD);
        if (s !== "") {
            out.hits.push(valueHit(g, p.length));
            p.push(dressed(textW(w / 2, h / 2, s, vs, k.label, "middle", 0, 700), g.tl));
        }
        return;
    }
    // the dial is read clockwise in every language: from right to left it is not turned
    const dial = p.length;
    const cx = w / 2;
    const cy = PAD + 4 + (tickTexts ? top : 0) + R;
    // for a presentation the value fills the whole ring
    const thick = R * (bold(k) ? 0.36 : 0.26);
    const margin = bold(k) ? 0 : 0.2;
    for (let j = 0; j < g.bands.length; j++) {
        (out.hollow = out.hollow || []).push(p.length);
        p.push(arc(cx, cy, R - thick, R, frac(g, g.edges[j]), frac(g, g.edges[j + 1]), g.bands[j]));
    }
    const fv = frac(g, g.val);
    const r0 = R - thick * (1 - margin);
    const r1 = R - thick * margin;
    if (fv > 0) {
        out.hits.push(valueHit(g, p.length));
        const a = marked(arc(cx, cy, r0, r1, 0, fv, g.valueFill), "block");
        // high contrast: the value filled over the outlined bands (highlighted, its part alone)
        (out.solid = out.solid || []).push(...(g.lit ? [] : [p.length]));
        p.push(g.lit ? dim(a) : a);
        if (g.hv !== null) {
            const fh = frac(g, g.hv);
            if (fh > 0) {
                out.hits.push(valueHit(g, p.length));
                out.solid.push(p.length);
                p.push(marked(arc(cx, cy, r0, r1, 0, fh, g.valueFill), "block"));
            }
        }
    }
    if (ticks) {
        // a tick across the band at each threshold, its value outside the ring (left out when
        // it would meet one placed before)
        const placed: number[][] = [];
        for (const t of g.ticks) {
            const sc = sinCos(Math.PI * (1 - frac(g, t[0])));
            const a = R - thick;
            const b = R + 4;
            p.push(line(cx + a * sc[1], cy - a * sc[0], cx + b * sc[1], cy - b * sc[0], g.tickInk, 1.5));
            if (!tickTexts) {
                continue;
            }
            const tw = est(t[1], ss);
            const px = cx + (R + 6) * sc[1] + (sc[1] * tw) / 2;
            const py = cy - (R + 6) * sc[0] - (sc[0] * ss) / 2;
            const bx = [px - tw / 2, py - ss / 2, px + tw / 2, py + ss / 2];
            if (placed.some((q) => bx[0] < q[2] && q[0] < bx[2] && bx[1] < q[3] && q[1] < bx[3])) {
                continue;
            }
            placed.push(bx);
            p.push(dressed(text(px, py, t[1], ss, g.scaleInk, "middle"), g.st));
        }
    }
    if (g.target !== null) {
        const sc = sinCos(Math.PI * (1 - frac(g, g.target)));
        const a = R - thick - 3;
        const b = R + 3;
        out.hits.push({ row: g.row, prim: p.length, part: "target", value: g.target });
        p.push(line(cx + a * sc[1], cy - a * sc[0], cx + b * sc[1], cy - b * sc[0], g.targetFill, g.targetW));
    }
    const ly = cy + 4 + ss / 2;
    const minX = inside(cx - R + thick / 2, g.minText, ss, w);
    const maxX = inside(cx + R - thick / 2, g.maxText, ss, w);
    const inner = R - thick;
    const vs = wholeSize(g, Math.min(Math.max(R * (bold(k) ? 0.38 : 0.3), 12), bold(k) ? 64 : 40), 2 * inner - 8);
    const vy = cy - inner * 0.35;
    const s = wholeText(g, vs, 2 * inner - 8);
    // the variance under the value: the most of it that fits whole inside the ring, and between
    // the minimum and the maximum when it reaches their line, at the name size, else the tick size
    const gap = Math.min(cx - minX - est(g.minText, ss) / 2, maxX - est(g.maxText, ss) / 2 - cx);
    const varY = (size: number) => vy + vs / 2 + 3 + size / 2;
    const room = (size: number) => (varY(size) + size / 2 > ly - ss / 2 ? Math.min(2 * inner - 8, 2 * gap - 8) : 2 * inner - 8);
    let pick: [string, number] | null = null;
    for (const t of g.varTexts) {
        for (const size of [k.name, k.tick]) {
            if (pick === null && t !== "" && est(t, size) <= room(size)) {
                pick = [t, size];
            }
        }
    }
    if (optBool(o, "needle", false)) {
        // the needle (option `needle`): from the middle, or from past the value and variance
        // texts when they are in its way, to the band, at the value
        const boxes: number[][] = [];
        if (s !== "") {
            const sw = Math.max(broad(s, vs), est(s, vs) * g.wide) / 2;
            boxes.push([cx - sw, vy - vs / 2, cx + sw, vy + vs / 2]);
        }
        if (pick !== null) {
            const vw = broad(pick[0], pick[1]) / 2;
            const y = varY(pick[1]);
            boxes.push([cx - vw, y - pick[1] / 2, cx + vw, y + pick[1] / 2]);
        }
        const sc = sinCos(Math.PI * (1 - fv));
        const sn = sc[0];
        const cs = sc[1];
        const exit = rayExit(cx, cy, cs, -sn, boxes);
        const hw = Math.min(Math.max(R * 0.035, 2), 6);
        const from = exit > 0 ? exit + hw + 2 : 0;
        const to = R - 1;
        if (to - from >= 6) {
            const bx = cx + from * cs;
            const by = cy - from * sn;
            const faded = g.lit && g.hv === null;
            out.hits.push(valueHit(g, p.length));
            const nd = poly([[bx + hw * sn, by + hw * cs], [cx + to * cs, cy - to * sn], [bx - hw * sn, by - hw * cs]], g.needleInk, 1);
            p.push(faded ? dim(nd) : nd);
            const hub = circle(bx, by, hw, g.needleInk, 1);
            p.push(faded ? dim(hub) : hub);
        }
    }
    p.push(dressed(text(minX, ly, g.minText, ss, g.scaleInk, "middle"), g.st));
    p.push(dressed(text(maxX, ly, g.maxText, ss, g.scaleInk, "middle"), g.st));
    if (s !== "") {
        out.hits.push(valueHit(g, p.length));
        p.push(dressed(textW(cx, vy, s, vs, k.label, "middle", 0, 700), g.tl));
    }
    // the target's number between the minimum and the maximum
    if (g.refKind === "target" && est(g.refText, ss) <= 2 * gap - 12 && (pick === null || varY(pick[1]) + pick[1] / 2 + 1 <= ly - ss / 2)) {
        p.push(dressed(text(cx, ly, g.refText, ss, g.scaleInk, "middle"), g.rt));
    }
    if (pick !== null) {
        p.push(textW(cx, varY(pick[1]), pick[0], pick[1], g.varInk, "middle", 0, 600));
    }
    out.kept = [{ from: dial, to: p.length, cx }];
    if (trendH > 0) {
        spark(out, k, g, input, PAD + 4, h - PAD - trendH, w - PAD - 4, h - PAD - 4);
    }
}

function bulletStyle(out: Out, k: Look, g: G, input: any, trend: boolean, w: number, h: number): void {
    const p = out.prims;
    const ss = g.st.set.size;
    const vs = wholeSize(g, Math.min(Math.max(h * (bold(k) ? 0.28 : 0.2), 12), bold(k) ? 44 : 30), (w - 2 * PAD) * 0.6);
    const trendH = trend && h >= 120 ? Math.min(36, h * 0.22) : 0;
    const avail = h - (PAD + vs + 10) - PAD - (ss + 8) - (trendH > 0 ? trendH + 6 : 0);
    const bh = Math.min(Math.max(avail, 0), 40);
    // the bar and its texts in the middle of a visual higher than they are
    const over = trendH > 0 ? 0 : Math.max((avail - bh) / 2, 0);
    const hy = over + PAD + vs / 2 + 2;
    const s = wholeText(g, vs, (w - 2 * PAD) * 0.6);
    if (s !== "") {
        out.hits.push(valueHit(g, p.length));
        p.push(dressed(textW(PAD + 2, hy, s, vs, k.label, "start", 0, 700), g.tl));
    }
    const room = w - 2 * PAD - est(s, vs) * g.wide - 12;
    const v = wholeVariance(g, k.name, room);
    if (v !== "") {
        p.push(textW(w - PAD - 2, hy, v, k.name, g.varInk, "end", 0, 600));
    }
    const by0 = over + PAD + vs + 10;
    const bx0 = PAD + 2;
    const bx1 = w - PAD - 2;
    const bw = bx1 - bx0;
    if (bh >= 6 && bw >= 20) {
        const xOf = (x: number) => bx0 + frac(g, x) * bw;
        const nb = g.bands.length;
        for (let j = 0; j < nb; j++) {
            const a = xOf(g.edges[j]);
            (out.hollow = out.hollow || []).push(p.length);
            p.push(band(a, by0, xOf(g.edges[j + 1]) - a, bh, g.bands[j]));
        }
        const vh = bh * (bold(k) ? 0.6 : 0.42);
        const vy = by0 + (bh - vh) / 2;
        const fv = frac(g, g.val);
        if (fv > 0) {
            out.hits.push(valueHit(g, p.length));
            const m = bar(k, bx0, vy, fv * bw, vh, g.valueFill, "l");
            p.push(g.lit ? dim(m) : m);
            if (g.hv !== null && frac(g, g.hv) > 0) {
                out.hits.push(valueHit(g, p.length));
                p.push(bar(k, bx0, vy, frac(g, g.hv) * bw, vh, g.valueFill, "l"));
            }
        }
        if (g.target !== null) {
            const tx = xOf(g.target);
            out.hits.push({ row: g.row, prim: p.length, part: "target", value: g.target });
            p.push(line(tx, by0 - 3, tx, by0 + bh + 3, g.targetFill, g.targetW));
        }
        const ly = by0 + bh + 4 + ss / 2;
        p.push(dressed(text(bx0, ly, fit(g.minText, ss, bw / 2 - 4), ss, g.scaleInk, "start"), g.st));
        p.push(dressed(text(bx1, ly, fit(g.maxText, ss, bw / 2 - 4), ss, g.scaleInk, "end"), g.st));
    }
    if (trendH > 0) {
        spark(out, k, g, input, PAD + 4, h - PAD - trendH, w - PAD - 4, h - PAD - 4);
    }
}

function kpiStyle(out: Out, k: Look, g: G, input: any, trend: boolean, w: number, h: number): void {
    const p = out.prims;
    const rs = g.rt.set.size;
    let trendH = trend && h >= 80 ? Math.min(h * 0.3, 60) : 0;
    const areaOf = (t: number) => h - 2 * PAD - (t > 0 ? t + 6 : 0);
    const vs = wholeSize(g, Math.min(Math.max(Math.min(areaOf(trendH) * (bold(k) ? 0.55 : 0.42), w * (bold(k) ? 0.22 : 0.16)), 12), bold(k) ? 72 : 48), w - 2 * PAD);
    let showVar = g.varText !== "";
    let showRef = g.refText !== "";
    const blockOf = (v: boolean, r: boolean) => vs + (v ? k.name + 6 : 0) + (r ? rs + 4 : 0);
    // the text first: the sparkline takes what it leaves (none under 16 px), then the reference
    // and the variance lines give way when even that is too little
    if (trendH > 0 && blockOf(showVar, showRef) > areaOf(trendH)) {
        trendH = h - 2 * PAD - 6 - blockOf(showVar, showRef);
        if (trendH < 16) {
            trendH = 0;
        }
    }
    const area = areaOf(trendH);
    if (blockOf(showVar, showRef) > area) {
        showRef = false;
    }
    if (blockOf(showVar, showRef) > area) {
        showVar = false;
    }
    const block = blockOf(showVar, showRef);
    let y = PAD + Math.max((area - block) / 2, 0);
    const cx = w / 2;
    const s = wholeText(g, vs, w - 2 * PAD);
    if (s !== "") {
        out.hits.push(valueHit(g, p.length));
        p.push(dressed(textW(cx, y + vs / 2, s, vs, g.lit && g.hv === null ? mix(k.label, k.surface, 0.6) : k.label, "middle", 0, 700), g.tl));
    }
    y += vs;
    // the most of the variance that fits whole, else the whole line shortened
    const v = wholeVariance(g, k.name, w - 2 * PAD);
    if (showVar && v !== "") {
        p.push(textW(cx, y + 6 + k.name / 2, v, k.name, g.varInk, "middle", 0, 600));
        y += k.name + 6;
    }
    const r = est(g.refText, rs) <= w - 2 * PAD ? g.refText : "";
    if (showRef && r !== "") {
        p.push(dressed(text(cx, y + 4 + rs / 2, r, rs, g.scaleInk, "middle"), g.rt));
    }
    if (trendH > 0) {
        spark(out, k, g, input, PAD + 6, h - PAD - trendH, w - PAD - 6, h - PAD - 4);
    }
}

/** The usual range of a trend: its bounds (null: open on that side) and whether they were found from the earlier values, rather than given (`zoneLow`, `zoneHigh`). */
interface Zone {
    lo: number | null;
    hi: number | null;
    found: boolean;
}

/** The usual range: as given, else the average of the values before the latest, DEVIATIONS standard deviations on each side; null when they are too few. */
function zoneOf(o: any, pts: Pt[]): Zone | null {
    const a = optVal(o, "zoneLow");
    const b = optVal(o, "zoneHigh");
    if (a !== null || b !== null) {
        return a !== null && b !== null ? { lo: Math.min(a, b), hi: Math.max(a, b), found: false } : { lo: a, hi: b, found: false };
    }
    const n = pts.length - 1;
    if (n < EARLIER) {
        return null;
    }
    let sum = 0;
    for (let i = 0; i < n; i++) {
        sum += pts[i].v;
    }
    const mean = sum / n;
    let squares = 0;
    for (let i = 0; i < n; i++) {
        squares += (pts[i].v - mean) * (pts[i].v - mean);
    }
    const reach = DEVIATIONS * Math.sqrt(squares / n);
    return { lo: mean - reach, hi: mean + reach, found: true };
}

/** A usual range's bounds in words, each written by `write`. */
export function zoneText(lo: number | null, hi: number | null, lang: string, write: (v: number) => string): string {
    if (lo !== null && hi !== null) {
        return write(lo) + " – " + write(hi);
    }
    return lo !== null ? word(lang, "From {0}", write(lo)) : hi !== null ? word(lang, "Up to {0}", write(hi)) : "";
}

/** The trend over its usual range: the value, a sentence saying where it stands and since when, the range as a band behind the line, and a ring on each point out of it. */
function zoneStyle(out: Out, k: Look, g: G, input: any, w: number, h: number): void {
    const p = out.prims;
    const o = optionsOf(input);
    const lang = langOf(input);
    const n = g.pts.length;
    const cuts = (out.cuts = out.cuts || []);
    if (n < 2) {
        cut(cuts, NO_TREND, 1);
        kpiStyle(out, k, g, input, false, w, h);
        return;
    }
    const zone = zoneOf(o, g.pts);
    if (zone === null) {
        cut(cuts, TOO_FEW, 1);
    }
    const side = (v: number) => (zone !== null && zone.lo !== null && v < zone.lo ? -1 : zone !== null && zone.hi !== null && v > zone.hi ? 1 : 0);
    const inner = w - 2 * PAD - 4;
    const left = PAD + 2;
    const vs = wholeSize(g, Math.min(Math.max(h * 0.16, 14), 30), inner * 0.6);
    const s = wholeText(g, vs, inner * 0.6);
    let y = PAD + vs + 4;
    const wide = est(s, vs) * g.wide;
    const hy = PAD + vs / 2 + 2;
    if (s !== "") {
        out.hits.push(valueHit(g, p.length));
        p.push(dressed(textW(left, hy, s, vs, k.label, "start", 0, 700), g.tl));
    }
    // where the value stands, and since which point (clear of large figures, wider than estimated)
    const gap = wide > 0 ? vs * 0.4 + 6 : 0;
    const now = side(g.val);
    const lower = optBool(o, "lowerIsBetter", false);
    const inkOf = (side: number) => (side === 0 ? g.trendInk : side < 0 === lower ? g.judged[0] : g.judged[1]);
    if (zone !== null) {
        let from = n - 1;
        while (from > 0 && side(g.pts[from - 1].v) === now) {
            from--;
        }
        const since = g.pts[from].label;
        const said = [word(lang, now === 0 ? "In the usual range" : now < 0 ? "Below the usual range" : "Above the usual range")];
        if (now !== 0 && since !== "") {
            said.unshift(word(lang, now < 0 ? "Below the usual range since {0}" : "Above the usual range since {0}", since));
        }
        const ink = now === 0 ? k.text : inkOf(now);
        const fits = (room: number) => said.filter((x) => est(x, k.name) <= room)[0];
        const beside = fits(inner - wide - gap);
        const under = h >= 96 ? fits(inner) : undefined;
        if (beside !== undefined) {
            p.push(textW(left + wide + gap, hy, beside, k.name, ink, "start", 0, 600));
        } else if (under !== undefined) {
            p.push(textW(left, y + k.name / 2 + 2, under, k.name, ink, "start", 0, 600));
            y += k.name + 5;
        }
    }
    // the range in numbers, and the difference from the target
    if (h - PAD - y >= 70) {
        let used = 0;
        const row = y + k.tick / 2 + 2;
        if (zone !== null) {
            const bounds = zoneText(zone.lo, zone.hi, lang, (v) => fmtNum(v, g.scaleF, lang));
            const said = [word(lang, zone.found ? "Usual range, from the past: {0}" : "Usual range: {0}", bounds), bounds].filter((x) => est(x, k.tick) <= inner)[0];
            if (said !== undefined) {
                used = est(said, k.tick) + 14;
                p.push(text(left, row, said, k.tick, g.scaleInk, "start"));
            }
        }
        const v = g.refKind === "target" ? wholeVariance(g, k.tick, inner - used) : "";
        if (v !== "") {
            used = Math.max(used, 1);
            p.push(textW(w - PAD - 2, row, v, k.tick, g.varInk, "end", 0, 600));
        }
        if (used > 0) {
            y += k.tick + 5;
        }
    }
    const x0 = PAD + 6;
    const x1 = w - PAD - 6;
    const y0 = y + 6;
    const named = h - PAD - y0 >= 50;
    const y1 = h - PAD - (named ? k.tick + 8 : 4);
    if (y1 - y0 < 12 || x1 - x0 < 20) {
        return;
    }
    let lo = g.sparkLo[0];
    let hi = g.sparkHi[0];
    for (const v of [zone ? zone.lo : null, zone ? zone.hi : null, g.target].concat(g.seen)) {
        if (v !== null) {
            lo = Math.min(lo, v);
            hi = Math.max(hi, v);
        }
    }
    const air = hi > lo ? (hi - lo) * 0.08 : 1;
    lo -= air;
    hi += air;
    const xs = (i: number) => x0 + ((x1 - x0) * i) / (n - 1);
    const ys = (v: number) => y1 - ((v - lo) / (hi - lo)) * (y1 - y0);
    if (zone !== null) {
        const a = zone.hi !== null ? ys(zone.hi) : y0;
        const b = zone.lo !== null ? ys(zone.lo) : y1;
        const edge = optColor(o, "zoneColor", BAND_BASES[2]);
        out.hits.push({ row: -1, prim: p.length, part: "zone", lo: zone.lo, hi: zone.hi, found: zone.found });
        p.push(inked(rect(x0 - 6, a, x1 - x0 + 12, Math.max(b - a, 1), mix(edge, k.surface, 0.82), 1), "empty"));
        for (const v of [zone.lo, zone.hi]) {
            if (v !== null) {
                p.push(line(x0 - 6, ys(v), x1 + 6, ys(v), edge, 1));
            }
        }
    }
    if (g.target !== null) {
        out.hits.push({ row: g.row, prim: p.length, part: "target", value: g.target });
        styledLine(p, [x0 - 6, ys(g.target)], [x1 + 6, ys(g.target)], g.targetFill, Math.min(g.targetW, 2), "dashed");
    }
    p.push({ t: "path", points: g.pts.map((q, i) => [r2(xs(i)), r2(ys(q.v))]), stroke: g.trendInk, width: lineWidth(k) });
    const away = g.pts.filter((q) => side(q.v) !== 0).length;
    for (let i = 0; i < n; i++) {
        const q = g.pts[i];
        const at = side(q.v);
        const last = i === n - 1;
        if (!last && n > MAX_DOTS && (at === 0 || away > MAX_DOTS)) {
            continue;
        }
        out.hits.push({ row: q.row, prim: p.length, part: "point", value: q.v, label: q.label });
        const faded = (d: Prim) => (g.lit && part(q.v, hlNum(input, q.row)) === null ? dim(d) : d);
        if (at === 0) {
            p.push(faded(dot(k, xs(i), ys(q.v), last ? 4 : 2.5, g.trendInk, 1)));
            continue;
        }
        // out of the range: a ring, the latest with its middle
        const ring = circle(xs(i), ys(q.v), last ? 6 : 4, k.surface, 1);
        ring.stroke = inkOf(at);
        ring.sw = 2;
        p.push(faded(inked(ring, "hollow")));
        if (last) {
            p.push(faded(circle(xs(i), ys(q.v), 3, inkOf(at), 1)));
        }
    }
    if (named) {
        const label = (i: number, x: number, anchor: string) => {
            const t = fit(g.pts[i].label, k.tick, (x1 - x0) / 2 - 6);
            if (t !== "") {
                p.push(text(x, y1 + 6 + k.tick / 2, t, k.tick, g.scaleInk, anchor));
            }
        };
        label(0, x0 - 4, "start");
        label(n - 1, x1 + 4, "end");
    }
}

/** The most of the variance that is whole in `room` pixels at `size`, else nothing. */
function wholeVariance(g: G, size: number, room: number): string {
    const whole = g.varTexts.filter((t) => t !== "" && est(t, size) <= room);
    return whole.length > 0 ? whole[0] : "";
}

/** The value where it is whole in `room` pixels at `size`, else nothing. */
function wholeText(g: G, size: number, room: number): string {
    return est(g.valText, size) * g.wide <= room ? g.valText : "";
}

/** The size the value is written at: the one set, else `def`, less when it takes more than `room` pixels (a number cut short is another number). */
function wholeSize(g: G, def: number, room: number): number {
    const size = g.vsOwn !== null ? g.vsOwn : def;
    const wide = est(g.valText, size) * g.wide;
    if (wide <= room || room <= 0) {
        return size;
    }
    // (a hair less: the division rounds)
    return Math.max(Math.floor(((size * room) / wide) * 100 - 0.5), 900) / 100;
}

/** The gauge `g` in a `w`×`h` box at the origin, in its style. */
function drawOne(out: Out, k: Look, g: G, input: any, w: number, h: number): void {
    const o = optionsOf(input);
    const trend = g.pts.length >= 2 && optBool(o, "showTrend", true);
    const style = o.gaugeStyle === "bullet" || o.gaugeStyle === "kpi" ? o.gaugeStyle : "arc";
    if (o.gaugeStyle === "zone") {
        zoneStyle(out, k, g, input, w, h);
    } else if (style === "bullet") {
        bulletStyle(out, k, g, input, trend, w, h);
    } else if (style === "kpi") {
        kpiStyle(out, k, g, input, trend, w, h);
    } else {
        arcStyle(out, k, g, input, trend, w, h);
    }
}

/** Lays out `{rows: [[trend, value, target, min, max, threshold1, threshold2, threshold3, previous, multiples]], formats, options}` in a `w`×`h` visual: one gauge, or with a `multiples` field a grid of gauges, one per value, each named above it. */
export function layoutGauge(input: any, w: number, h: number): GridOut {
    const k = lookOfInput(input);
    const cuts: Cut[] = [];
    const out: GridOut = { prims: [], hits: [], cuts };
    const rows = rowsOf(input, MAX_ROWS);
    cut(cuts, "Values too large to draw: {0}", rows.filter((r) => Math.abs(cellNum(r[1]) || 0) > MAX_ABS).length);
    const found = groups(input, rows, MULTIPLES);
    if (found === null) {
        const all: number[] = [];
        for (let i = 0; i < rows.length; i++) {
            all.push(i);
        }
        const g = prepare(input, k, all, null);
        if (!g) {
            nothing(cuts, false);
            return out;
        }
        if (!(w >= 24 && h >= 24)) {
            return out;
        }
        pushCard(out.prims, k, w, h);
        drawOne(out, k, g, input, w, h);
        return out;
    }
    // as many as have the room for a dial with its scale (a number needs less of it, a bar more)
    const band = k.name + 6;
    const style = optionsOf(input).gaugeStyle;
    const least = band + (style === "kpi" ? 40 : style === "bullet" ? 64 : style === "zone" ? 90 : 56);
    if (!rows.some((r) => numOf(r[1]) !== null)) {
        nothing(cuts, false);
        return out;
    }
    const cells = new Cells(input, found.length, w, h, least);
    const [view, cw, ch] = [cells.view, cells.wide, cells.high];
    view.countIn(cuts, LEFT_MULTIPLES, SEEN_MULTIPLES, langOf(input));
    const same = optBool(optionsOf(input), "sameScale", false) ? shared(input, rows, found) : null;
    const gauges: [string, G | null][] = found.slice(view.first, view.end).map((x) => [x[0], prepare(input, k, x[1], same)] as [string, G | null]);
    if (!(w >= 24 && h >= 24)) {
        return out;
    }
    pushCard(out.prims, k, w, h);
    // the name's band over each gauge
    for (let j = 0; j < gauges.length; j++) {
        const name = gauges[j][0];
        const g = gauges[j][1];
        const [ox, oy] = cells.at(j);
        const s = nameIn(name, k.name, cw - 2 * PAD);
        if (s !== "" && ch >= band) {
            out.prims.push(textW(ox + cw / 2, oy + 3 + k.name / 2, s, k.name, k.label, "middle", 0, 600));
        }
        if (g === null || !(cw >= 24 && ch - band >= 24)) {
            continue;
        }
        const one: Out = { prims: [], hits: [] };
        drawOne(one, k, g, input, cw, ch - band);
        // what the option lacks is said once
        for (const c of j === 0 ? one.cuts || [] : []) {
            cuts.push(c);
        }
        put(out, one, ox, oy + band);
    }
    out.scroll = view.down(out.prims, k, "multiples", ch + GAP, w, 0, h, [0, 0, w, h]);
    return out;
}
