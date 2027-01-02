// The BIcraft Box plot's layout (docs/formats/bicraft-visuals.md "Box plot"), the same as
// crates/render/src/bvis_box.rs.
"use strict";

import { Prim, dressed, est, inside, line, shownOr, text } from "./spec";
import { unitOfRoles, Data, Out, axisDomain, axisOf, fade, PAD, col, density, fit, gutterExtra, labelOf, labelWidth, langIn, linesOf, namesOf, num, optChoice, optColor, optFlag, path, plotBack, poly, roomFor, rowExtra, rows, scale, textAt, textOf, titleBelow, titleBeside, titleOf, titleWithin, valueText, xAxis, xGrid, yGrid, yLabels } from "./common";
import { ranges, values } from "./box_spread";
import { cut, nothing } from "./runtime/cuts";
import { bandNames } from "./runtime/room";
import { Look, bold, boxPlain, boxed, clipTo, color, dot, lookOf, minimal, mix, pushCard } from "./runtime/style";
import { marked } from "./runtime/marks";
import { LEFT, SEEN, SIDE, View } from "./runtime/scroll";

/** Most boxes in view: the others scroll. */
export const MAX_BOXES = 100;
export const MAX_OUTLIERS = 500;
/** The shapes a category takes: its box, its range, each of its values. */
export const SHAPES = ["boxes", "ranges", "values"];
/** Points along each side of a violin. */
const VIOLIN_POINTS = 32;

export interface Stats {
    n: number;
    min: number;
    q1: number;
    median: number;
    q3: number;
    max: number;
    low: number;
    high: number;
    mean: number;
    outliers: number[];
}

function quantile(s: number[], p: number): number {
    const h = Math.max(s.length - 1, 0) * p;
    const lo = Math.floor(h);
    const a = lo < s.length ? s[lo] : 0;
    const b = lo + 1 < s.length ? s[lo + 1] : a;
    return a + (h - lo) * (b - a);
}

export function stats(vals: number[]): Stats | null {
    if (vals.length === 0) {
        return null;
    }
    const s = vals.slice().sort((a, b) => a - b);
    const min = s[0];
    const max = s[s.length - 1];
    const q1 = quantile(s, 0.25);
    const median = quantile(s, 0.5);
    const q3 = quantile(s, 0.75);
    const iqr = q3 - q1;
    const lf = q1 - 1.5 * iqr;
    const hf = q3 + 1.5 * iqr;
    let low = min;
    for (const v of s) {
        if (v >= lf) {
            low = v;
            break;
        }
    }
    let high = max;
    for (let i = s.length - 1; i >= 0; i--) {
        if (s[i] <= hf) {
            high = s[i];
            break;
        }
    }
    let sum = 0;
    for (const v of s) {
        sum += v;
    }
    return { n: s.length, min, q1, median, q3, max, low, high, mean: sum / s.length, outliers: s.filter((v) => v < lf || v > hf) };
}

export interface Group {
    name: string;
    values: number[];
    rows: number[];
}

/** The categories in the order seen, each with its values and rows. */
export function groups(d: Data): Group[] {
    const out: Group[] = [];
    const vc = col(d, "value", 0);
    if (!vc) {
        return out;
    }
    const cat = col(d, "category", 0);
    const index: { [k: string]: number } = {};
    const n = rows(d);
    for (let i = 0; i < n; i++) {
        const v = num(vc, i);
        if (v === null) {
            continue;
        }
        const key = cat ? textOf(cat, i) : "";
        const at = Object.prototype.hasOwnProperty.call(index, key) ? index[key] : -1;
        if (at >= 0) {
            out[at].values.push(v);
            out[at].rows.push(i);
        } else {
            index[key] = out.length;
            out.push({ name: cat ? labelOf(cat, i) : "", values: [v], rows: [i] });
        }
    }
    return out;
}

/** The median's colour: a shade of the boxes' that stands out on the page. */
export function medianInk(k: Look, fill: string): string {
    return minimal(k) ? fill : k.night ? mix(fill, "#FFFFFF", 0.6) : mix(fill, "#000000", 0.25);
}

/** Lays the box plot out (`draw`). Another visual's selection dims the boxes none of whose rows it highlights (`fade`; docs/formats/bicraft-visuals.md "Highlights"). */
export function layout(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims = draw(d, o, w, h, out);
    if (out) {
        fade(d, out);
    }
    return prims;
}

/** The order of the categories: the data's, or that of the value marked in their middle. */
export const ORDERS = ["data", "highest", "lowest"];

/** Lays the boxes out; `out` gets one unit per box (stats: n, min, q1, median, q3, max, mean, outliers). */
function draw(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const k = lookOf(o && o.style, o && o.$theme);
    const fill = optColor(o, "colors", "fill", color(k, 0));
    const plain = boxPlain(k);
    const whisker = minimal(k) ? 1 : bold(k) ? 3 : 1.5;
    const medianW = minimal(k) ? 2 : bold(k) ? 5 : 2.5;
    const medianC = optColor(o, "colors", "median", medianInk(k, fill));
    const meanC = optColor(o, "colors", "mean", k.label);
    const outC = optColor(o, "colors", "outliers", fill);
    const ln = linesOf(o, k);
    const showMean = optFlag(o, "box", "mean", true);
    const showOut = optFlag(o, "box", "outliers", true);
    const horizontal = optFlag(o, "box", "horizontal", false);
    const notch = optFlag(o, "box", "notch", false);
    const violin = optFlag(o, "box", "violin", false);
    const boxes: { g: Group; s: Stats }[] = [];
    const cuts = (out && out.cuts) || [];
    for (const g of groups(d)) {
        const s = stats(g.values);
        if (s) {
            boxes.push({ g, s });
        }
    }
    if (boxes.length === 0) {
        nothing(cuts, false);
        return prims;
    }
    if (out) {
        out.things = boxes.length;
    }
    const shape = optChoice(o, "box", "shape", SHAPES);
    // the value a reader sees in the middle: a box's stroke is its median, whatever the other shapes mark
    const mean = shape !== "boxes" && optChoice(o, "box", "center", ["median", "mean"]) === "mean";
    const middle = (b: { s: Stats }) => (mean ? b.s.mean : b.s.median);
    const order = optChoice(o, "box", "order", ORDERS);
    if (order !== "data") {
        boxes.sort((a, b) => (order === "highest" ? middle(b) - middle(a) : middle(a) - middle(b)));
    }
    if (shape === "ranges") {
        return ranges(d, o, k, boxes, fill, w, h, out);
    }
    if (shape === "values") {
        return values(d, o, k, boxes, fill, medianC, w, h, out);
    }
    const hasCat = col(d, "category", 0) !== null;
    const lang = langIn(d);
    // the category names are the X axis's text, the values the Y axis's (whatever the orientation)
    const tx = textAt(o, "x", k.tick, k.text);
    const ty = textAt(o, "y", k.tick, k.text);
    const showX = hasCat && shownOr(tx, true);
    // the boxes that have the room to be read; the others scroll, or are counted
    const along = horizontal ? h - 2 * PAD - 18 : w - 2 * PAD - 36;
    const n = Math.min(boxes.length, MAX_BOXES, roomFor(along, showX ? (horizontal ? tx.set.size * 0.9 : 14) : 6));
    const view = new View(o, boxes.length, n, 1);
    const shown = boxes.slice(view.first, view.end);
    if (showOut) {
        cut(cuts, "Outliers not drawn: {0}", shown.reduce((a, b) => a + Math.max(b.s.outliers.length - MAX_OUTLIERS, 0), 0));
    }
    view.countIn(cuts, LEFT, SEEN, lang);
    // the medians' values, beside their boxes
    const tl = textAt(o, "labels", k.value, k.label);
    const labels = shownOr(tl, false);
    // one scale for every box, in view or not
    const vals: number[] = [];
    for (const b of boxes) {
        vals.push(b.s.low, b.s.high);
        if (violin) {
            // a violin spans every value
            vals.push(b.s.min, b.s.max);
        }
        if (showMean) {
            vals.push(b.s.mean);
        }
        if (showOut) {
            for (const v of b.s.outliers.slice(0, MAX_OUTLIERS)) {
                vals.push(v);
            }
        }
    }
    const ax = axisOf(o);
    const dom = axisDomain(ax, vals, false);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const unit = unitOfRoles(d, ["value"], lang);
    // the axis titles: the values' name at the left and the categories' below, or the other way round when horizontal
    const vt = titleWithin(titleOf(o, "yTitle", "y", k, namesOf(d, ["value"]), ax.title), h);
    const ct = titleWithin(titleOf(o, "xTitle", "x", k, namesOf(d, ["category"]), false), h);
    const side = horizontal ? ct : vt;
    const foot = horizontal ? vt : ct;
    // horizontal: the category names in a column on the left, the values along the bottom
    const names = boxes.map((b) => clipTo(b.g.name, 24));
    const lw = horizontal && showX ? labelWidth(names, tx.set.size, (w - 2 * PAD) * 0.4) : 0;
    const left = horizontal ? PAD + side.h + lw : PAD + side.h + 36 + gutterExtra(k, ty, dom, unit);
    // the bar's room, at the right
    const edge = horizontal && view.bar ? w - SIDE : w;
    const right = edge - PAD;
    const top = horizontal ? PAD : PAD + 6;
    const bottom = horizontal ? h - PAD - 18 - rowExtra(k, ty) - foot.h : h - PAD - (showX ? 18 + Math.max(tx.set.size - k.tick, 0) : 0) - foot.h;
    if (right - left < 8 || bottom - top < 8) {
        return prims;
    }
    // the point at value `v` and `u` across the value axis
    const pt = (v: number, u: number) => (horizontal ? [scale(dom, left, right, v), u] : [u, scale(dom, bottom, top, v)]);
    const seg = (v1: number, u1: number, v2: number, u2: number, width: number) => {
        const a = pt(v1, u1);
        const b = pt(v2, u2);
        return line(a[0], a[1], b[0], b[1], fill, width);
    };
    pushCard(prims, k, w, h);
    if (out) {
        out.chart = [left, top, right - left, bottom - top];
    }
    plotBack(prims, ln, left, right, top, bottom);
    if (ax.gridlines) {
        (horizontal ? xGrid : yGrid)(prims, ln, dom, left, right, top, bottom);
    }
    const step = (horizontal ? bottom - top : right - left) / n;
    // with violins, each violin as wide as 80 % of its band (at most 96 px), the box a quarter of it
    const vw = Math.min(step * 0.8, 96);
    const bw = violin ? vw / 4 : Math.min(step * 0.5, 48);
    const lineW = minimal(k) ? 1 : 1.5;
    for (let g = 0; g < shown.length; g++) {
        const s = shown[g].s;
        const c = (horizontal ? top : left) + step * (g + 0.5);
        const first = prims.length;
        if (violin) {
            const ds = density(shown[g].g.values.map((v) => [v, 1]), s.min, s.max, VIOLIN_POINTS);
            if (ds) {
                let most = 0;
                for (const y of ds) {
                    most = Math.max(most, y);
                }
                if (most > 0) {
                    const at = (i: number) => s.min + ((s.max - s.min) * i) / (VIOLIN_POINTS - 1);
                    const half = (y: number) => ((y / most) * vw) / 2;
                    const pts: number[][] = [];
                    for (let i = 0; i < ds.length; i++) {
                        pts.push(pt(at(i), c - half(ds[i])));
                    }
                    for (let i = ds.length - 1; i >= 0; i--) {
                        pts.push(pt(at(i), c + half(ds[i])));
                    }
                    prims.push(marked(poly(pts, fill, minimal(k) ? 0.2 : 0.16), "area"));
                    prims.push(path(pts.concat([pts[0]]), fill, lineW));
                }
            }
        }
        prims.push(seg(s.low, c, s.q1, c, whisker));
        prims.push(seg(s.q3, c, s.high, c, whisker));
        prims.push(seg(s.low, c - bw / 4, s.low, c + bw / 4, whisker));
        prims.push(seg(s.high, c - bw / 4, s.high, c + bw / 4, whisker));
        const box = prims.length;
        const q1 = pt(s.q1, c - bw / 2);
        const q3 = pt(s.q3, c + bw / 2);
        // a notch: the box narrows to half its width at the median, over median ± 1.58 IQR / √n
        const nd = (1.58 * (s.q3 - s.q1)) / Math.sqrt(s.n);
        const nLo = Math.max(s.median - nd, s.q1);
        const nHi = Math.min(s.median + nd, s.q3);
        const half = notch ? bw / 4 : bw / 2;
        if (notch) {
            const a = c - bw / 2;
            const b = c + bw / 2;
            const na = c - bw / 4;
            const nb = c + bw / 4;
            const pts = [pt(s.q1, a), pt(nLo, a), pt(s.median, na), pt(nHi, a), pt(s.q3, a), pt(s.q3, b), pt(nHi, b), pt(s.median, nb), pt(nLo, b), pt(s.q1, b)];
            prims.push(marked(poly(pts, fill, plain ? 0.3 : 0.22), "area"));
            prims.push(path(pts.concat([pt(s.q1, a)]), fill, lineW));
        } else {
            prims.push(boxed(k, Math.min(q1[0], q3[0]), Math.min(q1[1], q3[1]), Math.abs(q3[0] - q1[0]), Math.abs(q3[1] - q1[1]), fill));
        }
        if (plain && !notch) {
            prims.push(path([pt(s.q3, c - bw / 2), pt(s.q3, c + bw / 2), pt(s.q1, c + bw / 2), pt(s.q1, c - bw / 2), pt(s.q3, c - bw / 2)], fill, 1));
        }
        const ma = pt(s.median, c - half);
        const mb = pt(s.median, c + half);
        prims.push(line(ma[0], ma[1], mb[0], mb[1], medianC, medianW));
        if (showMean) {
            // beside a notch, whose waist it would hide
            const m = pt(s.mean, notch ? c + bw / 4 + 5 : c);
            prims.push(dot(k, m[0], m[1], minimal(k) ? 3 : 3.5, meanC, 1));
        }
        if (showOut) {
            for (const v of s.outliers.slice(0, MAX_OUTLIERS)) {
                const q = pt(v, c);
                prims.push(dot(k, q[0], q[1], minimal(k) ? 2.5 : 3, outC, minimal(k) ? 0.6 : 0.75));
            }
        }
        if (labels) {
            // clear of the box (or violin) and of the next one, else left out
            const s2 = unit.label(tl, s.median, most, valueText(d, ["value"], s.median, lang));
            const wide = est(s2, tl.set.size);
            const half2 = (violin ? vw : bw) / 2;
            const at = pt(s.median, c + half2 + 4);
            const free = g + 1 < n ? step - 2 * half2 - 8 : step / 2 - half2 - 4;
            if (horizontal ? tl.set.size <= free : wide <= free) {
                const x = horizontal ? inside(at[0], s2, tl.set.size, w) : at[0];
                prims.push(dressed(text(x, horizontal ? at[1] + tl.set.size / 2 : at[1], s2, tl.set.size, k.label, horizontal ? "middle" : "start", 0), tl));
            }
        }
        if (out) {
            out.units.push({ rows: shown[g].g.rows, stats: [s.n, s.min, s.q1, s.median, s.q3, s.max, s.mean, s.outliers.length] });
            // the box first: it takes the keyboard focus
            out.hits.push({ unit: g, prim: box });
            out.outline = (out.outline || []).concat([box]);
            for (let p = first; p < prims.length; p++) {
                if (p !== box) {
                    out.hits.push({ unit: g, prim: p });
                }
            }
        }
    }
    const size = tx.set.size;
    if (horizontal) {
        xAxis(prims, k, ln.axis, dom, left, right, bottom, w, ty, unit);
        titleBelow(prims, k, foot, left, right, h - PAD);
        titleBeside(prims, k, side, top, bottom);
        if (showX) {
            for (let g = 0; g < shown.length; g++) {
                prims.push(dressed(text(left - 6, top + step * (g + 0.5), fit(names[view.first + g], lw - 6, size), size, k.text, "end", 0), tx));
            }
        }
        const strip = view.down(prims, k, "categories", step, w, top, bottom, [0, 0, w, h]);
        if (out) {
            out.scroll = strip;
        }
        return prims;
    }
    yLabels(prims, k, dom, left - 4, top, bottom, ty, unit);
    titleBeside(prims, k, side, top, bottom);
    titleBelow(prims, k, foot, left, right, h - PAD);
    prims.push(line(left, bottom, right, bottom, ln.axis, 1));
    if (showX) {
        const row = bandNames(shown.map((b) => b.g.name), size, step, w);
        for (let g = 0; g < shown.length; g++) {
            const at = row(view.first + g, left + step * (g + 0.5), shown[g].g.name);
            if (at !== null) {
                prims.push(dressed(text(at.x, bottom + 9 + (size - k.tick) / 2, at.s, size, k.text, "middle", 0), tx));
            }
        }
    }
    const strip = view.across(prims, k, "categories", step, left, right, h, [0, 0, w, h]);
    if (out) {
        out.scroll = strip;
    }
    return prims;
}
