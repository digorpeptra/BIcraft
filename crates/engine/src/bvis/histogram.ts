// The BIcraft Histogram's layout (docs/formats/bicraft-visuals.md "Histogram"), the same as
// crates/render/src/bvis_histogram.rs.
"use strict";

import { Domain, FormatUnit, Prim, domain, dressed, est, fmtAuto, localNum, shownOr, unitText } from "./spec";
import { unitOfRoles, Data, Out, axisDomain, axisOf, fade, PAD, col, density, gutterExtra, langIn, linesOf, namesOf, num, optChoice, optColor, optFlag, optInt, optNum, outlined, path, plotBack, rowExtra, rows, scale, textAt, titleBelow, titleBeside, titleOf, titleWithin, xAxis, yGrid, yLabels } from "./common";
import { cut, nothing, sums } from "./runtime/cuts";
import { Taken, every } from "./runtime/room";
import { inked } from "./runtime/contrast";
import { Look, bar, bold, color, lookOf, minimal, mix, pushCard, valueLabel } from "./runtime/style";
import { word } from "./runtime/strings";

export const MAX_BINS = 200;
/** The steps tried one after the other for the least that makes few enough bins. */
const STEPS = 64;
/** Points of the density curve. */
const CURVE_POINTS = 64;

export interface Bins {
    start: number;
    size: number;
    counts: number[];
    /** The data rows counted in each bin. */
    members: number[][];
}

/** `[value, weight, row]` for rows with a value and a positive weight. */
function values(d: Data): number[][] {
    const vc = col(d, "values", 0);
    const out: number[][] = [];
    if (!vc) {
        return out;
    }
    const fc = col(d, "frequency", 0);
    const n = rows(d);
    for (let i = 0; i < n; i++) {
        const v = num(vc, i);
        if (v === null) {
            continue;
        }
        let f = 1;
        if (fc) {
            const x = num(fc, i);
            if (x === null || !(x > 0)) {
                continue;
            }
            f = x;
        }
        out.push([v, f, i]);
    }
    return out;
}

/** Where bins of `size` start for values from `lo` to `hi`, and how many they are. */
function cutBins(lo: number, hi: number, size: number): [number, number] {
    const start = Math.floor(lo / size) * size;
    return [start, Math.floor((hi - start) / size) + 1];
}

/**
 * The least multiple of `size` whose bins are `MAX_BINS` or fewer: the bins keep falling on the steps of the data, where a size
 * that divides the range would give every few of them a step more (G1407).
 */
function widened(lo: number, hi: number, size: number): number {
    const n = cutBins(lo, hi, size)[1];
    if (!(n > MAX_BINS)) {
        return size;
    }
    const least = Math.ceil(n / MAX_BINS);
    for (let k = 0; k < STEPS; k++) {
        const s = (least + k) * size;
        if (cutBins(lo, hi, s)[1] <= MAX_BINS) {
            return s;
        }
    }
    // (of a far smaller size, the next that surely does)
    return Math.ceil(n / (MAX_BINS - 2)) * size;
}

export function bins(vals: number[][], count: number, size: number): Bins | null {
    let lo = Infinity;
    let hi = -Infinity;
    for (const p of vals) {
        lo = Math.min(lo, p[0]);
        hi = Math.max(hi, p[0]);
    }
    if (!(isFinite(lo) && isFinite(hi))) {
        return null;
    }
    let start: number;
    let n: number;
    if (size > 0) {
        size = widened(lo, hi, size);
        const c = cutBins(lo, hi, size);
        start = c[0];
        n = Math.min(Math.max(c[1], 1), MAX_BINS);
    } else if (hi === lo) {
        start = lo - 0.5;
        size = 1;
        n = 1;
    } else {
        n = Math.min(Math.max(count, 1), MAX_BINS);
        start = lo;
        size = (hi - lo) / n;
    }
    if (!(size > 0 && isFinite(size) && isFinite(start) && isFinite(start + size * n))) {
        return null;
    }
    const counts: number[] = [];
    const members: number[][] = [];
    for (let k = 0; k < n; k++) {
        counts.push(0);
        members.push([]);
    }
    for (const p of vals) {
        const k = Math.min(Math.max(Math.floor((p[0] - start) / size), 0), n - 1);
        counts[k] += p[1];
        members[k].push(p[2]);
    }
    return { start, size, counts, members };
}

/** What the values count when they are durations, whose axis is then in hours and minutes. */
export const TIMES = ["none", "days", "hours", "minutes", "seconds"];
/** The seconds between two ticks of an axis of durations; over the last, 1, 2 or 5 of a power of ten of days. */
const TICKS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800];

/** The seconds of one of the values of option `bins.time`; 0 when they are numbers. */
export function secondsOf(time: string): number {
    return time === "days" ? 86400 : time === "hours" ? 3600 : time === "minutes" ? 60 : time === "seconds" ? 1 : 0;
}

/** Whether `x` is no whole number. */
export function notWhole(x: number): boolean {
    return x - Math.floor(x) > 1e-9;
}

/** `s` seconds as hours and minutes, `3:30`, and with `fine` their seconds, `3:30:05`. */
export function durationText(s: number, fine: boolean): string {
    const all = fine ? Math.round(Math.abs(s)) : Math.round(Math.abs(s) / 60) * 60;
    const hours = Math.floor(all / 3600);
    const rest = all - hours * 3600;
    const minutes = Math.floor(rest / 60);
    const two = (n: number) => (n < 10 ? "0" : "") + n.toFixed(0);
    return (s < 0 && all > 0 ? "-" : "") + hours.toFixed(0) + ":" + two(minutes) + (fine ? ":" + two(rest - minutes * 60) : "");
}

/** The axis of durations from `lo` to `hi`, values of `unit` seconds: about `marks` ticks on whole seconds, minutes, hours or days. */
function durationAxis(lo: number, hi: number, unit: number, marks: number): Domain {
    const least = ((hi - lo) * unit) / Math.max(marks, 1);
    let step = TICKS.filter((t) => t >= least)[0];
    if (step === undefined) {
        const days = least / 86400;
        const ten = Math.pow(10, Math.floor(Math.log10(days)));
        step = ([1, 2, 5].filter((n) => n * ten >= days)[0] || 10) * ten * 86400;
    }
    step /= unit;
    const first = Math.ceil(lo / step - 1e-9);
    const n = Math.min(Math.max(Math.floor(hi / step + 1e-9) - first + 1, 0), 100);
    const ticks: number[] = [];
    for (let i = 0; i < n; i++) {
        ticks.push((first + i) * step);
    }
    return { lo, hi, step, ticks };
}

/** What the bars measure: the frequency's name or a count, else a density or a share of the total. */
function heightName(d: Data, dens: boolean, cumulative: boolean, lang: string): string {
    if (dens) {
        return word(lang, cumulative ? "Share of the total" : "Density");
    }
    return namesOf(d, ["frequency"]) || word(lang, "Count");
}

/** The curve's colour: darker than the bars, on a dark page much lighter. */
export function curveInk(k: Look, fill: string): string {
    return k.night ? mix(fill, "#FFFFFF", 0.75) : mix(fill, "#000000", minimal(k) ? 0.35 : 0.5);
}

/** Lays the histogram out (`draw`). Another visual's selection dims the bins none of whose rows it highlights (`fade`; docs/formats/bicraft-visuals.md "Highlights"). */
export function layout(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims = draw(d, o, w, h, out);
    if (out) {
        fade(d, out);
    }
    return prims;
}

/** Lays the histogram out; `out` gets one unit per bin (stats: from, to, count, cumulative and, with `bins.density`, the bar's density or cumulative share). */
function draw(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const count = optInt(o, "bins", "count", 10, 1, MAX_BINS);
    const size = optNum(o, "bins", "size", 0, 0, 1e15);
    const k = lookOf(o && o.style, o && o.$theme);
    const fill = optColor(o, "colors", "fill", color(k, 0));
    const curveC = optColor(o, "colors", "curve", curveInk(k, fill));
    const ln = linesOf(o, k);
    const lang = langIn(d);
    const tl = textAt(o, "labels", k.value, k.label);
    const tx = textAt(o, "x", k.tick, k.text);
    const ty = textAt(o, "y", k.tick, k.text);
    const labels = shownOr(tl, optFlag(o, "labels", "show", false));
    const cumulative = optFlag(o, "bins", "cumulative", false);
    const dens = optFlag(o, "bins", "density", false);
    const showCurve = optFlag(o, "bins", "curve", false) && !cumulative;
    const vals = values(d);
    const b = bins(vals, count, size);
    if (!b) {
        nothing((out && out.cuts) || [], false);
        return prims;
    }
    if (size > 0 && b.size > size) {
        cut((out && out.cuts) || [], "Bins widened: at most {0}", MAX_BINS);
    }
    const weights = col(d, "frequency", 0);
    if (weights && weights.notAdding) {
        sums((out && out.cuts) || [], { notAdding: [weights.name] }, vals.length > 1);
    }
    let total = 0;
    for (const c of b.counts) {
        total += c;
    }
    if (cumulative) {
        // each bar counts its bin and every bin before it
        for (let k = 1; k < b.counts.length; k++) {
            b.counts[k] += b.counts[k - 1];
        }
        let acc: number[] = [];
        for (let k = 0; k < b.members.length; k++) {
            acc = acc.concat(b.members[k]);
            b.members[k] = acc;
        }
    }
    const n = b.counts.length;
    const end = b.start + b.size * n;
    // the bars' heights: counts, or densities (areas adding up to 1; cumulative: shares of the total)
    const per = cumulative ? total : total * b.size;
    const heights = dens && per > 0 ? b.counts.map((c) => c / per) : b.counts.slice();
    // the density curve on the bars' scale
    let curve: number[] = [];
    if (showCurve) {
        const f = dens ? 1 : total * b.size;
        curve = (density(vals, b.start, end, CURVE_POINTS) || []).map((y) => y * f);
    }
    // a wide axis has more marks, so that the bins' bounds are read
    const marks = Math.min(Math.max(Math.floor((w - 2 * PAD - 36) / 40), 5), 10);
    const time = secondsOf(optChoice(o, "bins", "time", TIMES));
    const xd = time > 0 ? durationAxis(b.start, end, time, marks) : domain([], false, b.start, end, marks);
    const ax = axisOf(o);
    const yd = axisDomain(ax, heights.concat(curve), true);
    const most = Math.max(Math.abs(yd.lo), Math.abs(yd.hi));
    // the axis titles: the values' name below, what the bars measure at the left
    const xt = titleWithin(titleOf(o, "xTitle", "x", k, namesOf(d, ["values"]), ax.title), h);
    const yt = titleWithin(titleOf(o, "yTitle", "y", k, heightName(d, dens, cumulative, lang), false), h);
    const left = PAD + yt.h + 36 + gutterExtra(k, ty, yd, new FormatUnit("", lang));
    const right = w - PAD;
    const top = PAD + 6;
    const bottom = h - PAD - 18 - rowExtra(k, tx) - xt.h;
    if (right - left < 8 || bottom - top < 8) {
        return prims;
    }
    pushCard(prims, k, w, h);
    if (out) {
        out.chart = [left, top, right - left, bottom - top];
    }
    plotBack(prims, ln, left, right, top, bottom);
    if (ax.gridlines) {
        yGrid(prims, ln, yd, left, right, top, bottom);
    }
    // the bars' labels, every other one where a bar is narrower than its label
    const label = (c: number) => unitText(tl, c, most, lang, localNum(fmtAuto(c), lang));
    const widest = heights.reduce((a, c) => (labels && c > 0 ? Math.max(a, est(label(c), tl.set.size)) : a), 0);
    const step = every(n, (right - left) / n, widest + (k.pills ? 12 : 2));
    const across = (j: number) => [scale(xd, left, right, b.start + b.size * j), scale(xd, left, right, b.start + b.size * (j + 1))];
    const taken = new Taken(w);
    heights.forEach((c, j) => {
        if (c > 0) {
            taken.bar(across(j)[0], across(j)[1], scale(yd, bottom, top, c), bottom);
        }
    });
    for (let j = 0; j < n; j++) {
        const c = heights[j];
        if (out) {
            const stats = [cumulative ? b.start : b.start + b.size * j, b.start + b.size * (j + 1), b.counts[j], cumulative ? 1 : 0];
            if (dens) {
                stats.push(c);
            }
            out.units.push({ rows: b.members[j], stats });
        }
        if (c <= 0) {
            continue;
        }
        const [x0, x1] = across(j);
        const bw = x1 - x0;
        // a surface gap between touching bars: 2 px in the modern looks when they are wide
        const gap = !minimal(k) && bw > 6 ? 2 : bw > 3 ? 1 : 0;
        const y = scale(yd, bottom, top, c);
        if (out) {
            out.hits.push({ unit: j, prim: prims.length });
        }
        prims.push(outlined(bar(k, x0 + gap / 2, y, bw - gap, bottom - y, fill, "b"), o, k));
        const half = est(label(c), tl.set.size) / 2 + (k.pills ? 5 : 0);
        const mid = (x0 + x1) / 2;
        const place = [mid - half, y - 2 - (tl.set.size + (k.pills ? 6 : 0)), mid + half, y - 2];
        if (labels && j % step === 0 && place[0] >= left - 3 && place[2] <= w && taken.place(place, false)) {
            const t = valueLabel(prims, k, (x0 + x1) / 2, y, label(c), "n", 7, tl.set.size);
            prims[t] = dressed(prims[t], tl);
            if (out) {
                out.hits.push({ unit: j, prim: t });
            }
        }
    }
    if (curve.length >= 2) {
        const pts: number[][] = [];
        for (let i = 0; i < curve.length; i++) {
            const x = b.start + ((end - b.start) * i) / (curve.length - 1);
            pts.push([scale(xd, left, right, x), scale(yd, bottom, top, curve[i])]);
        }
        const width = minimal(k) ? 1.5 : bold(k) ? 4 : 2;
        // over the bars and the page alike: an edge of the page's colour parts it from both
        if (!minimal(k) || k.night) {
            prims.push(inked(path(pts, k.surface, width + 2.5), "empty"));
        }
        prims.push(path(pts, curveC, width));
    }
    yLabels(prims, k, yd, left - 4, top, bottom, ty, new FormatUnit("", lang));
    xAxis(prims, k, ln.axis, xd, left, right, bottom, w, tx, unitOfRoles(d, ["values"], lang), time > 0 ? (v) => durationText(v * time, notWhole((xd.step * time) / 60)) : undefined);
    titleBelow(prims, k, xt, left, right, h - PAD);
    titleBeside(prims, k, yt, top, bottom);
    return prims;
}
