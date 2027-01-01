// The box plot's two other shapes (docs/formats/bicraft-visuals.md "Ranges and each value"), one
// lying row per category: `ranges`, a bar from the lowest to the highest value on one common
// scale, coloured by value, with a dot at the median or the mean and both ends in figures; and
// `values`, the density of the values over each of them drawn as a point, the median a stroke.
// The same as crates/render/src/bvis_spread.rs.
"use strict";

import { FormatUnit, Domain, Prim, TextOpts, dressed, est, inside, line, r2, shownOr, text } from "./spec";
import { unitOfRoles, Data, Out, PAD, Title, axisDomain, axisOf, col, density, fit, labelWidth, langIn, linesOf, namesOf, optChoice, optColor, optFlag, path, plotBack, poly, roomFor, rowExtra, scale, textAt, titleBelow, titleBeside, titleOf, titleWithin, valueText, xAxis, xGrid } from "./common";
import { inked } from "./runtime/contrast";
import { cut } from "./runtime/cuts";
import { SCALE } from "./runtime/room";
import { LEFT, SEEN, SIDE, View } from "./runtime/scroll";
import { word } from "./runtime/strings";
import { Look, bold, clipTo, contrast, minimal, mix, pushCard } from "./runtime/style";

/** Most points drawn by one visual, shared between the categories in view; past them each one draws a sample. */
export const MAX_POINTS = 3000;
/** The fewest points of a category that has as many values. */
const FEWEST = 30;
/** Most rows in view: the others scroll. */
const MAX_BOXES = 100;
/** Points of a density. */
const SHAPE_POINTS = 64;
/** The least height of a visual that explains its marks. */
const KEYED = 110;
/** The most pieces a coloured bar is drawn in, and the width of one where they are fewer (up to 4 px with what goes under the next one: high contrast draws an edge around wider marks). */
const PIECES = 120;
const PIECE = 3.4;
/** The most pieces of all the bars of a visual. */
const ALL_PIECES = 4000;
/** The least height of a row of points. */
const POINTS_ROW = 26;

/** What a category's statistics give (box_plot.ts `Stats`). */
interface Stats {
    n: number;
    min: number;
    q1: number;
    median: number;
    q3: number;
    max: number;
    mean: number;
    outliers: number[];
}

/** A category: its name, values and rows, and its statistics. */
interface Box {
    g: { name: string; values: number[]; rows: number[] };
    s: Stats;
}

/** What both shapes read of the visual. */
interface Frame {
    d: Data;
    o: any;
    k: Look;
    boxes: Box[];
    names: string[];
    lang: string;
    unit: FormatUnit;
    /** The names', the figures' and the scale's texts. */
    tx: TextOpts;
    tl: TextOpts;
    ty: TextOpts;
    showX: boolean;
    /** The dot or the stroke is the mean (else the median). */
    mean: boolean;
    w: number;
    h: number;
}

function frameOf(d: Data, o: any, k: Look, boxes: Box[], w: number, h: number): Frame {
    const tx = textAt(o, "x", k.name, k.label);
    return {
        d,
        o,
        k,
        boxes,
        names: boxes.map((b) => clipTo(b.g.name, 40)),
        lang: langIn(d),
        unit: unitOfRoles(d, ["value"], langIn(d)),
        showX: col(d, "category", 0) !== null && shownOr(tx, true),
        tx,
        tl: textAt(o, "labels", k.value, k.label),
        ty: textAt(o, "y", k.tick, k.text),
        mean: optChoice(o, "box", "center", ["median", "mean"]) === "mean",
        w,
        h,
    };
}

/** The value the dot or the stroke marks. */
function center(f: Frame, s: Stats): number {
    return f.mean ? s.mean : s.median;
}

function centerName(f: Frame): string {
    return f.mean ? word(f.lang, "Mean") : word(f.lang, "Median");
}

/** The scale over the values of every category, in view or not. */
function domainOf(f: Frame, grid: boolean): Domain {
    const vals: number[] = [];
    for (const b of f.boxes) {
        vals.push(b.s.min, b.s.max);
    }
    return axisDomain(axisOf(f.o, grid), vals, false);
}

function figure(f: Frame, v: number, most: number): string {
    return f.unit.label(f.tl, v, most, valueText(f.d, ["value"], v, f.lang));
}

/** The height of the key over the rows (0: none). */
function keyHeight(f: Frame): number {
    return optFlag(f.o, "box", "key", true) && f.h >= KEYED ? f.k.name + 10 : 0;
}

/** The key: what each mark (`bar`, `dot`, `stroke`, `point`: its kind, colour and words) stands for, those that fit in the width. */
function key(f: Frame, out: Prim[], marks: string[][]): void {
    const k = f.k;
    if (keyHeight(f) === 0) {
        return;
    }
    let x = PAD;
    const y = PAD + k.name / 2 + 1;
    for (const [mark, color, s] of marks) {
        const wide = mark === "bar" ? 22 : 10;
        const end = x + wide + 6 + est(s, k.name);
        if (end > f.w - PAD) {
            break;
        }
        const mid = x + wide / 2;
        if (mark === "bar") {
            out.push(plainBar(k, x, y - 3, wide, 6, color));
        } else if (mark === "dot") {
            out.push(ring(k, mid, y, 4.5));
        } else if (mark === "stroke") {
            out.push(line(mid, y - 6, mid, y + 6, color, 2));
        } else {
            out.push(disc(mid, y, 2.5, color, 0.6));
        }
        out.push(text(x + wide + 6, y, s, k.name, k.text, "start", 0));
        x = end + 16;
    }
}

/** The names of the rows in view, ending at `right`, in a column `wide` pixels wide. */
function rowNames(f: Frame, out: Prim[], view: View, right: number, wide: number, mid: (g: number) => number): void {
    if (!f.showX) {
        return;
    }
    const size = f.tx.set.size;
    for (let i = view.first; i < view.end; i++) {
        out.push(dressed(text(right - 6, mid(i - view.first), fit(f.names[i], wide - 6, size), size, f.k.label, "end", 0), f.tx));
    }
}

/** The titles of the categories (at the left) and of the values (below). */
function titles(f: Frame): { side: Title; foot: Title } {
    const title = (part: string, axis: string, role: string, show: boolean) => titleWithin(titleOf(f.o, part, axis, f.k, namesOf(f.d, [role]), show), f.h);
    return { side: title("xTitle", "x", "category", false), foot: title("yTitle", "y", "value", axisOf(f.o).title) };
}

/** The names' column: as wide as the widest, at most two fifths of the visual. */
function namesWidth(f: Frame): number {
    return f.showX ? labelWidth(f.names, f.tx.set.size, (f.w - 2 * PAD) * 0.4) : 0;
}

/** Records a category's unit, drawn by the primitives from `first` on (its focus first). */
function unit(out: Out | undefined, b: Box, first: number, end: number): void {
    if (!out) {
        return;
    }
    const s = b.s;
    const at = out.units.length;
    out.units.push({ rows: b.g.rows, stats: [s.n, s.min, s.q1, s.median, s.q3, s.max, s.mean, s.outliers.length] });
    for (let p = first; p < end; p++) {
        out.hits.push({ unit: at, prim: p });
    }
}

/** A bar with round ends (square where the look's are). */
function plainBar(k: Look, x: number, y: number, w: number, h: number, fill: string): Prim {
    const p: Prim = { t: "rect", x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill, opacity: 1 };
    const rx = k.rounded ? r2(Math.min(h / 2, w / 2)) : 0;
    if (rx > 0) {
        p.rx = rx;
    }
    return p;
}

/** A ring in the ink of the values over the surface: the dot of a range. */
function ring(k: Look, x: number, y: number, r: number): Prim {
    return inked({ t: "circle", cx: r2(x), cy: r2(y), r: r2(r), fill: k.surface, opacity: 1, stroke: k.label, sw: 2 } as Prim, "hollow");
}

/** A round end of a bar, or a value as a point, seen through where several meet. */
function disc(x: number, y: number, r: number, fill: string, opacity: number): Prim {
    return { t: "circle", cx: r2(x), cy: r2(y), r: r2(r), fill, opacity };
}

/**
 * The colours of the scale, from its lowest to its highest value: those asked for, else the boxes'
 * colour from its lightest shade that still stands out (3:1) to a strong one, the bright one on a
 * dark page.
 */
export interface Ramp {
    low: string;
    middle: string;
    high: string;
}

export function rampOf(o: any, k: Look, fill: string): Ramp {
    const faint = [0.5, 0.4, 0.3, 0.2, 0.1].map((t) => mix(fill, k.surface, t)).filter((c) => contrast(c, k.surface) >= 3);
    return {
        low: optColor(o, "colors", "low", faint.length > 0 ? faint[0] : fill),
        middle: optColor(o, "colors", "middle", ""),
        high: optColor(o, "colors", "high", mix(fill, k.night ? "#FFFFFF" : "#000000", 0.4)),
    };
}

/** The colour at `t`, from 0 to 1 along the scale. */
export function rampAt(r: Ramp, t: number): string {
    t = Math.min(Math.max(t, 0), 1);
    if (r.middle === "") {
        return mix(r.low, r.high, t);
    }
    return t < 0.5 ? mix(r.low, r.middle, t * 2) : mix(r.middle, r.high, t * 2 - 1);
}

/** The ranges: `out` gets one unit per category, as the boxes give. */
export function ranges(d: Data, o: any, k: Look, boxes: Box[], fill: string, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const cuts = (out && out.cuts) || [];
    const f = frameOf(d, o, k, boxes, w, h);
    const ln = linesOf(o, k);
    // the figures say the values: the scale's own and its gridlines come only when asked for
    const numbers = shownOr(f.ty, false);
    const dom = domainOf(f, false);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const { side, foot } = titles(f);
    const top = PAD + keyHeight(f);
    const bottom = h - PAD - (numbers ? 18 + rowExtra(k, f.ty) : 0) - foot.h;
    if (bottom - top < 8) {
        return prims;
    }
    const size = f.tl.set.size;
    let figured = shownOr(f.tl, true);
    const row = f.showX ? f.tx.set.size * 1.1 : 6;
    const least = figured ? Math.max(row, size * 1.1) : row;
    const n = Math.min(boxes.length, MAX_BOXES, roomFor(bottom - top, least));
    const view = new View(o, boxes.length, n, 1);
    view.countIn(cuts, LEFT, SEEN, f.lang);
    const step = (bottom - top) / n;
    const mid = (g: number) => top + step * (g + 0.5);
    const edge = view.bar ? w - SIDE : w;
    const from = PAD + side.h + namesWidth(f);
    // the lowest figures end where the scale starts, the highest start where it ends
    const widest = (of: (s: Stats) => number) => boxes.reduce((a, b) => Math.max(a, est(figure(f, of(b.s), most), size)), 0) + 8;
    const lows = widest((s) => s.min);
    const highs = widest((s) => s.max);
    figured = figured && edge - PAD - highs - (from + lows) >= SCALE;
    const left = figured ? from + lows : from;
    const right = figured ? edge - PAD - highs : edge - PAD;
    if (right - left < 8) {
        return prims;
    }
    pushCard(prims, k, w, h);
    if (out) {
        out.chart = [left, top, right - left, bottom - top];
    }
    plotBack(prims, ln, left, right, top, bottom);
    if (axisOf(o, false).gridlines) {
        xGrid(prims, ln, dom, left, right, top, bottom);
    }
    const ramp = rampOf(o, k, fill);
    const lo = boxes.reduce((a, b) => Math.min(a, b.s.min), Infinity);
    const hi = boxes.reduce((a, b) => Math.max(a, b.s.max), -Infinity);
    // the colour at `x`: where its value lies between the lowest and the highest of all
    const a0 = scale(dom, left, right, lo);
    const b0 = scale(dom, left, right, hi);
    const at = (x: number) => rampAt(ramp, b0 > a0 ? (x - a0) / (b0 - a0) : 1);
    key(f, prims, [
        ["bar", rampAt(ramp, 0.5), word(f.lang, "Lowest and highest")],
        ["dot", "", centerName(f)],
    ]);
    const t = Math.min(Math.max(step * 0.34, 3), 8);
    const r = k.rounded ? t / 2 : 0;
    const pieces = Math.max(Math.min(PIECES, Math.floor(ALL_PIECES / n)), 1);
    for (let g = 0; g < view.end - view.first; g++) {
        const b = boxes[view.first + g];
        const s = b.s;
        const y = mid(g);
        prims.push(inked(plainBar(k, left, y - t / 2, right - left, t, k.empty), "empty"));
        const first = prims.length;
        const x1 = scale(dom, left, right, s.min);
        const x2 = scale(dom, left, right, s.max);
        if (x2 - x1 < t) {
            // one value alone, or nearly: a mark as wide as it is high
            const c = Math.min(Math.max((x1 + x2) / 2, left + t / 2), right - t / 2);
            prims.push(plainBar(k, c - t / 2, y - t / 2, t, t, at(c)));
        } else {
            prims.push(plainBar(k, x1, y - t / 2, x2 - x1, t, at((x1 + x2) / 2)));
            if (r > 0) {
                prims.push(disc(x1 + r, y, r, at(x1), 1), disc(x2 - r, y, r, at(x2), 1));
            }
            const from2 = x1 + r;
            const m = Math.min(Math.max(Math.ceil((x2 - r - from2) / PIECE), 1), pieces);
            const one = (x2 - r - from2) / m;
            for (let i = 0; i < m; i++) {
                const x = from2 + one * i;
                // a little under the next one, so that no light shows between the two
                prims.push({ t: "rect", x: r2(x), y: r2(y - t / 2), w: r2(i + 1 < m ? one + 0.6 : one), h: r2(t), fill: at(x + one / 2), opacity: 1 });
            }
        }
        // the dot keeps inside the scale's ends
        prims.push(ring(k, scale(dom, left, right, center(f, s)), y, t / 2 + 2));
        if (figured) {
            prims.push(dressed(text(left - 8, y, figure(f, s.min, most), size, k.label, "end", 0), f.tl));
            prims.push(dressed(text(right + 8, y, figure(f, s.max, most), size, k.label, "start", 0), f.tl));
        }
        unit(out, b, first, prims.length);
    }
    rowNames(f, prims, view, from, from - PAD - side.h, mid);
    if (numbers) {
        xAxis(prims, k, ln.axis, dom, left, right, bottom, w, f.ty, f.unit);
    }
    titleBelow(prims, k, foot, left, right, h - PAD);
    titleBeside(prims, k, side, top, bottom);
    const strip = view.down(prims, k, "categories", step, w, top, bottom, [0, 0, w, h]);
    if (out) {
        out.scroll = strip;
    }
    return prims;
}

/** The places of `m` values spread evenly over `n` sorted ones, the first and the last among them. */
function sampled(n: number, m: number): number[] {
    const out: number[] = [];
    if (n <= m || m < 2) {
        for (let i = 0; i < Math.min(n, Math.max(m, 1)); i++) {
            out.push(i);
        }
        return out;
    }
    for (let i = 0; i < m; i++) {
        out.push(Math.floor((i * (n - 1)) / (m - 1) + 0.5));
    }
    return out;
}

/** Each value under its category's density: `out` gets one unit per category, as the boxes give. */
export function values(d: Data, o: any, k: Look, boxes: Box[], fill: string, stroke: string, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const cuts = (out && out.cuts) || [];
    const f = frameOf(d, o, k, boxes, w, h);
    const ln = linesOf(o, k);
    const dom = domainOf(f, true);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const { side, foot } = titles(f);
    const top = PAD + keyHeight(f);
    const bottom = h - PAD - (shownOr(f.ty, true) ? 18 + rowExtra(k, f.ty) : 6) - foot.h;
    const n = Math.min(boxes.length, MAX_BOXES, roomFor(bottom - top, POINTS_ROW));
    const view = new View(o, boxes.length, n, 1);
    view.countIn(cuts, LEFT, SEEN, f.lang);
    const edge = view.bar ? w - SIDE : w;
    const left = PAD + side.h + namesWidth(f);
    const right = edge - PAD;
    if (right - left < 8 || bottom - top < 8) {
        return prims;
    }
    // the points of each category in view: every value, or a sample of them
    const share = Math.max(Math.floor(MAX_POINTS / n), FEWEST);
    const shown = boxes.slice(view.first, view.end);
    cut(cuts, "Values without a point, a sample is drawn: {0}", shown.reduce((a, b) => a + Math.max(b.g.values.length - share, 0), 0));
    pushCard(prims, k, w, h);
    if (out) {
        out.chart = [left, top, right - left, bottom - top];
    }
    plotBack(prims, ln, left, right, top, bottom);
    if (axisOf(o).gridlines) {
        xGrid(prims, ln, dom, left, right, top, bottom);
    }
    key(f, prims, [
        ["stroke", stroke, centerName(f)],
        ["point", fill, word(f.lang, "One value")],
    ]);
    const step = (bottom - top) / n;
    const xs = (v: number) => scale(dom, left, right, v);
    const size = f.tl.set.size;
    const figured = shownOr(f.tl, true) && step >= size * 3.5;
    // a row at most 110 px high, in the middle of its band: the figure, the shape, the points
    const high = Math.min(step, 110);
    const head = figured ? size + 3 : 2;
    const tall = (high - head) * 0.6;
    const r = step < 40 ? 2 : 2.5;
    for (let g = 0; g < shown.length; g++) {
        const s = shown[g].s;
        const vals = shown[g].g.values;
        const y0 = top + step * (g + 0.5) - high / 2;
        const base = y0 + head + tall;
        const end = y0 + high - 2;
        const first = prims.length;
        // the shape runs a little past the ends, where it comes down to nothing
        const past = (s.max - s.min) * 0.15;
        const a = Math.max(s.min - past, dom.lo);
        const b = Math.min(s.max + past, dom.hi);
        const shape = density(vals.map((v) => [v, 1]), a, b, SHAPE_POINTS) || [];
        const peak = shape.reduce((m, y) => Math.max(m, y), 0);
        if (peak > 0) {
            const over = shape.map((y, i) => [xs(a + ((b - a) * i) / (SHAPE_POINTS - 1)), base - (y / peak) * tall]);
            prims.push(poly([[xs(a), base]].concat(over, [[xs(b), base]]), fill, 0.25));
            prims.push(path(over, fill, minimal(k) ? 1 : 1.5));
        }
        // the points in the strip under it, spread down by the golden ratio so that few meet
        const sorted = vals.slice().sort((p, q) => p - q);
        const p0 = base + r + 2;
        const strip = Math.max(end - r - p0, 0);
        sampled(sorted.length, share).forEach((i, j) => {
            const at = (j + 1) * 0.6180339887498949;
            prims.push(disc(xs(sorted[i]), p0 + strip * (at - Math.floor(at)), r, fill, 0.6));
        });
        const x = xs(center(f, s));
        prims.push(line(x, y0 + head, x, end, stroke, bold(k) ? 4 : 2));
        if (figured) {
            const t = figure(f, center(f, s), most);
            prims.push(dressed(text(inside(x, t, size, w), y0 + size / 2, t, size, k.label, "middle", 0), f.tl));
        }
        unit(out, shown[g], first, prims.length);
    }
    xAxis(prims, k, ln.axis, dom, left, right, bottom, w, f.ty, f.unit);
    rowNames(f, prims, view, left, left - PAD - side.h, (g) => top + step * (g + 0.5));
    titleBelow(prims, k, foot, left, right, h - PAD);
    titleBeside(prims, k, side, top, bottom);
    const strip = view.down(prims, k, "categories", step, w, top, bottom, [0, 0, w, h]);
    if (out) {
        out.scroll = strip;
    }
    return prims;
}
