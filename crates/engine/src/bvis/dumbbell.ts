// The BIcraft Dumbbell and slope chart's layout (docs/formats/bicraft-visuals.md "Dumbbell and
// slope chart"), the same as crates/render/src/bvis_dumbbell.rs.
"use strict";

import { FormatUnit, Prim, TextOpts, dressed, est, inside, line, shownOr, text } from "./spec";
import { unitOfRoles, Axis, Data, Lines, Out, Title, axisDomain, axisOf, fade, PAD, col, fit, labelOf, labelWidth, langIn, legend, legendRow, linesOf, namesOf, num, optColor, optFlag, outlined, path, plotBack, rowColor, rowExtra, roomFor, rows, scale, textAt, titleBelow, titleBeside, titleOf, titleWithin, turnedOptions, valueText, xAxis, xGrid, ownText } from "./common";
import { legendFirst } from "./runtime/legend";
import { LEGEND_GAP, Look, along, bold, clipTo, color, dot, ledBy, lineWidth, lookOf, minimal, mix, pushCard, stemWidth, valueLabel } from "./runtime/style";
import { inked } from "./runtime/contrast";
import { cut, nothing } from "./runtime/cuts";
import { shift } from "./runtime/direction";
import { SCALE, legendIn, nameIn } from "./runtime/room";
import { LEFT, SEEN, SIDE, View, shiftBar } from "./runtime/scroll";
import { PLACES, aside, placed, sideLegend, sideWidth } from "./runtime/side_legend";
import { Item } from "./runtime/zones";

/** Most rows in view, and the least pixels each one takes: the others scroll. A slope chart, whose lines share one room, draws the first of them. */
export const MAX_ROWS = 200;
const LEAST = 3;

/** The roles whose format string writes the values' labels. */
const VALUES = ["start", "end"];
const LINE = "#A6A6A6";

/** The text settings: the value labels, the category names (`x`), the value scale (`y`), the legend (the start and end names), the axis titles; the value axis's card, the lines and the legend's place and title. */
interface Texts {
    l: TextOpts;
    x: TextOpts;
    y: TextOpts;
    g: TextOpts;
    lang: string;
    unit: FormatUnit;
    axis: Axis;
    lines: Lines;
    /** The dumbbell's axis titles (the slope chart has no scale to title). */
    xt: Title;
    yt: Title;
    at: string;
    title: string;
    /** The legend's first entry, as the reader scrolled it. */
    first: number;
}

interface Colors {
    start: string;
    end: string;
    line: string;
    /** The vertical gridlines. */
    grid: string;
}

class Rows {
    constructor(public d: Data, public n: number, public o: any) {}
    start(i: number): number | null {
        return num(col(this.d, "start", 0), i);
    }
    end(i: number): number | null {
        return num(col(this.d, "end", 0), i);
    }
    /** Row `i`'s value of `role` as its label: with its own format string, else the fields'. */
    label(role: string, i: number, tt: Texts, most: number): string | null {
        const c = col(this.d, role, 0);
        const v = num(c, i);
        if (v === null) {
            return null;
        }
        const own = ownText(c, i, v, tt.lang);
        return tt.unit.label(tt.l, v, most, own !== null ? own : valueText(this.d, VALUES, v, tt.lang));
    }
    name(i: number): string {
        const c = col(this.d, "category", 0);
        return c ? clipTo(labelOf(c, i), 24) : "";
    }
    values(): number[] {
        const out: number[] = [];
        for (let i = 0; i < this.n; i++) {
            const a = this.start(i);
            const b = this.end(i);
            if (a !== null) {
                out.push(a);
            }
            if (b !== null) {
                out.push(b);
            }
        }
        return out;
    }
    field(role: string, def: string): string {
        const c = col(this.d, role, 0);
        return c && c.name !== "" ? c.name : def;
    }
}

/**
 * The start, end and line colours: the options', else the palette's first two and a line in
 * their mixed hue lightened towards the surface (Minimal: a grey line).
 */
export function colorsOf(o: any, k: Look): Colors {
    const start = optColor(o, "colors", "start", color(k, 0));
    const end = optColor(o, "colors", "end", color(k, 1));
    return { start, end, line: optColor(o, "colors", "line", minimal(k) ? LINE : mix(mix(start, end, 0.5), k.surface, 0.55)), grid: optColor(o, "colors", "grid", k.grid) };
}

/** The legend's place (`legend.position`, Top by default). */
export function legendAt(o: any): string {
    const v = o && o.legend && typeof o.legend === "object" ? o.legend.position : undefined;
    return PLACES.indexOf(v) >= 0 ? v : PLACES[0];
}

/** The legend's title as set (`legend.titleText`), "" when there is none. */
export function legendTitleText(o: any): string {
    const v = o && o.legend && typeof o.legend === "object" ? o.legend.titleText : undefined;
    return typeof v === "string" ? Array.from(v).slice(0, 200).join("").trim() : "";
}

/** Lays the dumbbells or slopes out (`draw`). Another visual's selection dims the rows it does not highlight (`fade`; docs/formats/bicraft-visuals.md "Highlights"). */
export function layout(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims = draw(d, o, w, h, out);
    if (out) {
        fade(d, out);
    }
    return prims;
}

/** Lays the chart out; `out` gets one unit per row (stats: start, end). */
function draw(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const slopeMode = optFlag(o, "style", "slope", false);
    const r = new Rows(d, slopeMode ? Math.min(rows(d), MAX_ROWS) : rows(d), o);
    if (r.values().length === 0) {
        nothing((out && out.cuts) || [], false);
        return prims;
    }
    const k = ledBy(lookOf(o && o.style, o && o.$theme), [r.field("start", "Start"), r.field("end", "End")]);
    k.align = along(o && o.legend ? o.legend.align : undefined);
    const c = colorsOf(o, k);
    const tl = textAt(o, "labels", slopeMode ? k.tick : k.value, k.label);
    const labels = shownOr(tl, optFlag(o, "labels", "show", true));
    const tt: Texts = { l: tl, x: textAt(o, "x", k.name, k.label), y: textAt(o, "y", k.tick, k.text), g: textAt(o, "legend", k.name, k.text), lang: langIn(d), unit: unitOfRoles(d, VALUES, langIn(d)), axis: axisOf(o), lines: linesOf(o, k), xt: titleWithin(titleOf(o, "xTitle", "x", k, namesOf(d, ["category"]), false), h), yt: titleWithin(titleOf(o, "yTitle", "y", k, namesOf(d, VALUES), false), h), at: k.pass === "chart" ? "" : legendIn(placed(legendAt(o), turnedOptions(o, d.locale)), w, h), title: optFlag(o, "legend", "showTitle", false) ? legendTitleText(o) : "", first: legendFirst(o ? o.$legendFirst : 0) };
    if (slopeMode) {
        cut((out && out.cuts) || [], LEFT, rows(d) - r.n);
        slope(r, c, k, labels, tt, w, h, prims, out);
    } else {
        dumbbell(r, c, k, labels, tt, w, h, prims, out);
    }
    return prims;
}

/** A line joining two points: Minimal's plain line, else a path with round caps. */
function join(k: Look, x1: number, y1: number, x2: number, y2: number, stroke: string, width: number): Prim {
    // a line of the data, whatever its colour: high contrast keeps it
    return inked(minimal(k) ? line(x1, y1, x2, y2, stroke, width) : path([[x1, y1], [x2, y2]], stroke, width), "dash");
}

function unit(r: Rows, i: number, marks: number[], out?: Out): void {
    if (out) {
        const a = r.start(i);
        const b = r.end(i);
        const at = out.units.length;
        out.units.push({ rows: [i], stats: [a === null ? NaN : a, b === null ? NaN : b] });
        for (const p of marks) {
            out.hits.push({ unit: at, prim: p });
        }
    }
}

function dumbbell(r: Rows, c: Colors, k: Look, labels: boolean, tt: Texts, w: number, h: number, prims: Prim[], out?: Out): void {
    const names: string[] = [];
    for (let i = 0; i < r.n; i++) {
        names.push(r.name(i));
    }
    const hasCat = col(r.d, "category", 0) !== null;
    const showX = hasCat && shownOr(tt.x, true);
    const showG = shownOr(tt.g, true) && tt.at !== "";
    // the legend at the left or right takes its column from the plot
    const keys = [r.field("start", "Start"), r.field("end", "End")];
    if (out && showG && k.pass === "key") {
        const items: Item[] = [{ name: keys[0], color: c.start, ink: "hollow", n: 0 }, { name: keys[1], color: c.end, ink: "", n: 0 }];
        out.key = { title: tt.title, items, key: "disc", size: tt.g.set.size, ink: k.text, dress: (p) => dressed(p, tt.g), place: tt.at };
    }
    const side = showG && aside(tt.at) ? sideWidth(tt.title, keys, "disc", tt.g.set.size, w) : 0;
    const full = w;
    w -= side;
    const rowed = showG && side === 0;
    const ls = tt.l.set.size;
    const lw = showX ? labelWidth(names, tt.x.set.size, (w - 2 * PAD) * 0.4) : 0;
    const row = rowed ? legendRow(k, tt.g) : 0;
    const below = tt.at === "Bottom";
    const top = rowed && !below ? PAD + row : PAD + 6;
    const bottom = h - PAD - 18 - rowExtra(k, tt.y) - tt.yt.h - (below ? row : 0);
    if (bottom - top < 8) {
        return;
    }
    // the rows that have the room to be read; the others scroll, or are counted. The scale, the
    // names' column and the labels' margins are those of every row, in view or not
    const n = Math.min(r.n, MAX_ROWS, roomFor(bottom - top, showX ? tt.x.set.size * 0.9 : LEAST));
    const view = new View(r.o, r.n, n, 1);
    const rh = (bottom - top) / n;
    view.countIn((out && out.cuts) || [], LEFT, SEEN, tt.lang);
    const mid = (i: number) => top + rh * (i - view.first + 0.5);
    // the bar's room, at the right
    const edge = view.bar ? w - SIDE : w;
    const rad = Math.min(Math.max(rh * 0.3, 2), minimal(k) ? 6 : bold(k) ? 10 : 7);
    const stem = Math.min(stemWidth(k), rad * 1.2);
    const gap = rad + 4;
    const padX = k.pills ? 5 : 0;
    // each row's smaller and larger value (one alone counts as the larger)
    const ends = (i: number): (number | null)[] => {
        const a = r.start(i);
        const b = r.end(i);
        if (a !== null && b !== null) {
            return a > b ? [b, a] : [a, b];
        }
        return [null, a !== null ? a : b];
    };
    const dom = axisDomain(tt.axis, r.values(), false);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const width = (s: string) => est(s, ls) + 2 * padX;
    // each row's two labels, the smaller value's first
    const tagTexts: (string | null)[][] = [];
    for (let i = 0; i < r.n; i++) {
        const a = r.start(i);
        const b = r.end(i);
        const start = r.label("start", i, tt, most);
        const end = r.label("end", i, tt, most);
        tagTexts.push(a !== null && b !== null ? (a > b ? [end, start] : [start, end]) : [null, a !== null ? start : end]);
    }
    // the margins beside the scale: room for the widest smaller value's label on the left and
    // the widest larger one's on the right (at least the look's margin, at most 30% of the plot)
    let wLo = 0;
    let wHi = 0;
    if (labels) {
        for (let i = 0; i < r.n; i++) {
            const [lo, hi] = tagTexts[i];
            if (lo !== null) {
                wLo = Math.max(wLo, width(lo));
            }
            if (hi !== null) {
                wHi = Math.max(wHi, width(hi));
            }
        }
    }
    const base = 28 + (k.value - 10) * 3 + (k.pills ? 10 : 0);
    const room = (w - 2 * PAD - tt.xt.h - lw) * 0.3;
    const margin = (wd: number) => (labels ? Math.max(base, Math.min(gap + wd + 2, room)) : 0);
    const nameX = PAD + tt.xt.h + lw;
    let left = nameX + margin(wLo);
    let right = edge - PAD - margin(wHi);
    // the dots come before their labels where there is no room for both
    if (labels && right - left < SCALE) {
        labels = false;
        left = nameX + rad;
        right = edge - PAD - rad;
    }
    if (right - left < 8) {
        return;
    }
    pushCard(prims, k, full, h);
    if (side > 0) {
        const view = sideLegend(prims, k, tt.at, side, tt.title, keys, [c.start, c.end], "disc", tt.g.set.size, k.text, full, h, (p) => dressed(p, tt.g), (i) => ({ kind: i === 0 ? "hollow" : "", n: 0 }), tt.first);
        if (out) {
            out.legend = view;
        }
    }
    const plot = prims.length;
    const xs = (v: number) => scale(dom, left, right, v);
    if (out) {
        out.chart = [left, top, right - left, bottom - top];
    }
    plotBack(prims, tt.lines, left, right, top, bottom);
    if (tt.axis.gridlines) {
        xGrid(prims, tt.lines, dom, left, right, top, bottom);
    }
    // the value labels: the smaller value on the left of its dot, the larger on the right (on
    // the other side where a margin capped at 30% leaves it no room, left out where neither side
    // has room), moved apart where they would overlap (`spreadBoxes`, kept above the axis),
    // those that cannot fit in the plot left out (`fitInside`)
    const loX = nameX;
    const hiX = view.bar ? edge - PAD : w - 2;
    const tags: Tag[] = [];
    if (labels) {
        for (let i = view.first; i < view.end; i++) {
            const y = mid(i);
            const [lo, hi] = ends(i);
            const sides: [number | null, string | null, string][] = [[lo, tagTexts[i][0], "w"], [hi, tagTexts[i][1], "e"]];
            for (const [v, s, want] of sides) {
                if (v === null || s === null) {
                    continue;
                }
                const x = xs(v);
                const wd = width(s);
                const fitsW = x - gap - wd >= loX;
                const fitsE = x + gap + wd <= hiX;
                let side = want;
                if (side === "w" && !fitsW && fitsE) {
                    side = "e";
                } else if (side === "e" && !fitsE && fitsW) {
                    side = "w";
                }
                if ((side === "w" && !fitsW) || (side === "e" && !fitsE)) {
                    continue;
                }
                tags.push({ row: i, x, y, s, side });
            }
        }
    }
    const spans = tags.map((t) => {
        const wd = est(t.s, ls) + 2 * padX;
        return t.side === "w" ? [t.x - gap - wd, t.x - gap] : [t.x + gap, t.x + gap + wd];
    });
    const ys = tags.map((t) => t.y);
    const gapY = ls + 1 + (k.pills ? 6 : 0);
    const lo = Math.min(top + ls / 2, top + rh / 2);
    // a label over the dots or the line of a row is left out
    const over = (ty: number, span: number[]) => {
        for (let i = view.first; i < view.end; i++) {
            const y = mid(i);
            const x = [r.start(i), r.end(i)].filter((v) => v !== null).map((v) => xs(v as number));
            if (Math.abs(y - ty) < ls * 0.35 + stem / 2 && Math.min(...x) - rad < span[1] && Math.max(...x) + rad > span[0]) {
                return true;
            }
        }
        return false;
    };
    const at = fitInside(ys, lo, (keep) =>
        spreadBoxes(
            keep.map((i) => ys[i]),
            keep.map((i) => spans[i]),
            gapY,
            bottom - ls / 2
        )
    ).map((y, j) => (y !== null && over(y, spans[j]) ? null : y));
    for (let i = view.first; i < view.end; i++) {
        const y = mid(i);
        const a = r.start(i);
        const b = r.end(i);
        const [ra, rb] = a !== null && b !== null ? radii(rad, Math.abs(xs(a) - xs(b))) : [rad, rad];
        const marks: number[] = [];
        const dots: number[] = [];
        if (a !== null && b !== null) {
            marks.push(prims.length);
            prims.push(join(k, xs(a), y, xs(b), y, c.line, stem));
        }
        if (a !== null) {
            dots.push(prims.length);
            prims.push(inked(outlined(dot(k, xs(a), y, ra, rowColor(r.d, "colors.start", i) || c.start, 1), r.o, k), "hollow"));
        }
        if (b !== null) {
            dots.push(prims.length);
            prims.push(outlined(dot(k, xs(b), y, rb, rowColor(r.d, "colors.end", i) || c.end, 1), r.o, k));
        }
        for (let j = 0; j < tags.length; j++) {
            const t = tags[j];
            if (t.row !== i || at[j] === null) {
                continue;
            }
            const ty = at[j] as number;
            if (Math.abs(ty - y) > 1) {
                marks.push(prims.length);
                prims.push(leader(k, t.x, y, rad, t.side === "w" ? t.x - gap : t.x + gap, ty));
            }
            const vi = valueLabel(prims, k, t.x, ty, t.s, t.side, gap, ls);
            prims[vi] = dressed(prims[vi], tt.l);
            marks.push(vi);
        }
        if (showX) {
            const xs2 = tt.x.set.size;
            prims.push(dressed(text(nameX - 6, y, fit(names[i], lw - 6, xs2), xs2, k.label, "end", 0), tt.x));
        }
        // a dot first: it takes the keyboard focus
        unit(r, i, dots.concat(marks), out);
    }
    xAxis(prims, k, tt.lines.axis, dom, left, right, bottom, w, tt.y, tt.unit);
    if (rowed) {
        const view = legend(prims, k, tt.title, [[keys[0], c.start], [keys[1], c.end]], below ? h - PAD - row + LEGEND_GAP : PAD, w, tt.g, 0, tt.first);
        if (out) {
            out.legend = view;
        }
    }
    titleBelow(prims, k, tt.yt, left, right, h - PAD - (below ? row : 0));
    titleBeside(prims, k, tt.xt, top, bottom);
    const start = PAD + (rowed && !below ? row : 0);
    // (a legend at the left has its column moved in below)
    const by = side > 0 && tt.at === "Left" ? side : 0;
    const strip = view.down(prims, k, "categories", rh, w, top, bottom, [0, start, w, h - PAD - (below ? row : 0) - start]);
    if (out) {
        out.scroll = strip && by > 0 ? shiftBar(strip, by) : strip;
    }
    if (side > 0 && tt.at === "Left") {
        shift(prims, plot, side);
    }
}

/** A dumbbell's value label: its row, its dot's centre, its text and its side (`w` or `e`). */
interface Tag {
    row: number;
    x: number;
    y: number;
    s: string;
    side: string;
}

/** The radii of a row's start and end dots, `apart` pixels from each other: smaller where they would touch; where even small ones would, the end's lies on the start's, both seen. */
function radii(rad: number, apart: number): number[] {
    const r = (apart - 2) / 2;
    return r >= rad ? [rad, rad] : r >= Math.min(3.5, rad) ? [r, r] : [rad, rad * 0.5];
}

/** A thin line from the edge of the dot at (`cx`, `cy`) of radius `rad` to a label moved away from it, at (`x`, `y`). */
export function leader(k: Look, cx: number, cy: number, rad: number, x: number, y: number): Prim {
    const dx = x - cx;
    const dy = y - cy;
    const len = Math.sqrt(dx * dx + dy * dy);
    const f = len > rad ? rad / len : 0;
    return line(cx + dx * f, cy + dy * f, x, y, k.axis, 0.75);
}

/**
 * Label positions `ys` (any order) moved apart as `spread` moves them, but only between labels
 * whose horizontal spans (`spans`, `[from, to]`) come within 2 px of each other.
 */
export function spreadBoxes(ys: number[], spans: number[][], gap: number, hi: number): number[] {
    const order = ys.map((y, i) => i);
    order.sort((a, b) => ys[a] - ys[b] || a - b);
    const near = (a: number, b: number) => spans[a][0] < spans[b][1] + 2 && spans[b][0] < spans[a][1] + 2;
    const out = ys.slice();
    for (let p = 0; p < order.length; p++) {
        const i = order[p];
        for (let q = 0; q < p; q++) {
            if (near(order[q], i)) {
                out[i] = Math.max(out[i], out[order[q]] + gap);
            }
        }
    }
    for (let p = order.length - 1; p >= 0; p--) {
        const i = order[p];
        out[i] = Math.min(out[i], hi);
        for (let q = p + 1; q < order.length; q++) {
            if (near(order[q], i)) {
                out[i] = Math.min(out[i], out[order[q]] - gap);
            }
        }
    }
    return out;
}

/**
 * Label positions `ys` (any order) placed by `place` (given the indices of the labels kept, it
 * returns their positions in that order), keeping only those it leaves at `lo` or below: a label
 * placed above `lo` is left out (null) and the others placed again, until all of them fit.
 */
export function fitInside(ys: number[], lo: number, place: (keep: number[]) => number[]): (number | null)[] {
    let keep = ys.map((y, i) => i);
    // each round leaves one label out at least, so it ends with every label kept placed
    for (let round = 0; round <= ys.length; round++) {
        const at = place(keep);
        const fits = (p: number) => p < at.length && at[p] >= lo - 1e-9;
        if (keep.every((i, p) => fits(p))) {
            const out: (number | null)[] = ys.map(() => null);
            keep.forEach((i, p) => {
                out[i] = at[p];
            });
            return out;
        }
        keep = keep.filter((i, p) => fits(p));
    }
    return ys.map(() => null);
}

/**
 * Label positions `ys` (any order) moved apart to at least `gap` in their order from the top
 * (ties in list order), pushed down, then up where they would pass `hi`.
 */
export function spread(ys: number[], gap: number, hi: number): number[] {
    const order = ys.map((y, i) => i);
    order.sort((a, b) => ys[a] - ys[b] || a - b);
    const out = ys.slice();
    let prev = -Infinity;
    for (const i of order) {
        out[i] = Math.max(out[i], prev + gap);
        prev = out[i];
    }
    let next = hi + gap;
    for (let j = order.length - 1; j >= 0; j--) {
        const i = order[j];
        out[i] = Math.min(out[i], next - gap);
        next = out[i];
    }
    return out;
}

function slope(r: Rows, c: Colors, k: Look, labels: boolean, tt: Texts, w: number, h: number, prims: Prim[], out?: Out): void {
    const ls = tt.l.set.size;
    const dom = axisDomain(tt.axis, r.values(), false);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const leftText = (i: number) => {
        const s = r.label("start", i, tt, most);
        return s === null ? null : [r.name(i), s];
    };
    const rightText = (i: number) => {
        const s = r.label("end", i, tt, most);
        return s === null ? null : [r.name(i), s];
    };
    let lw = 0;
    if (labels) {
        const texts: string[] = [];
        for (let i = 0; i < r.n; i++) {
            for (const s of [leftText(i), rightText(i)]) {
                if (s !== null) {
                    texts.push(s.join(" "));
                }
            }
        }
        lw = labelWidth(texts, ls, (w - 2 * PAD) * 0.3);
    }
    // a row's name and value in the room of a side: the name is cut, never the value
    const beside = (t: string[], before: boolean) => {
        const name = nameIn(t[0], ls, lw - 8 - est(t[1], ls) - ls * 0.55);
        // no room for the value either: a value cut short is another value
        return name === "" ? (est(t[1], ls) > lw - 4 ? "" : t[1]) : before ? `${name} ${t[1]}` : `${t[1]} ${name}`;
    };
    const showG = shownOr(tt.g, true);
    const x0 = PAD + Math.max(lw, 4);
    const x1 = w - PAD - Math.max(lw, 4);
    const top = PAD + 24 + (showG ? Math.max(tt.g.set.size - k.name, 0) : 0);
    const bottom = h - PAD - 6;
    if (x1 - x0 < 8 || bottom - top < 8) {
        return;
    }
    pushCard(prims, k, w, h);
    const ys = (v: number) => scale(dom, bottom, top, v);
    // each side's labels moved apart so they do not overlap
    const at: (number | null)[][] = [[], []];
    for (let side = 0; side < 2; side++) {
        const want: number[] = [];
        const which: number[] = [];
        for (let i = 0; i < r.n; i++) {
            const v = side === 0 ? r.start(i) : r.end(i);
            at[side].push(null);
            if (labels && v !== null) {
                want.push(ys(v));
                which.push(i);
            }
        }
        // those that cannot fit below the axes' top are left out
        const got = fitInside(want, top, (keep) => spread(keep.map((i) => want[i]), ls + 1, bottom));
        for (let j = 0; j < which.length; j++) {
            at[side][which[j]] = got[j];
        }
    }
    const heads: [number, string, string][] = [[x0, "start", "Start"], [x1, "end", "End"]];
    for (const [x, role, def] of heads) {
        const gs = tt.g.set.size;
        const name = nameIn(clipTo(r.field(role, def), 30), gs, w / 2 - 4);
        if (showG) {
            // each on its own half
            const half = est(name, gs) / 2;
            const cx = role === "start" ? Math.min(x, w / 2 - 2 - half) : Math.max(x, w / 2 + 2 + half);
            prims.push(dressed(text(inside(cx, name, gs, w), PAD + 7 + Math.max(gs - k.name, 0) / 2, name, gs, k.text, "middle", 0), tt.g));
        }
        prims.push(line(x, top, x, bottom, tt.lines.axis, 1));
    }
    const dotR = minimal(k) ? 4 : bold(k) ? 7 : 4.5;
    for (let i = 0; i < r.n; i++) {
        const a = r.start(i);
        const b = r.end(i);
        const marks: number[] = [];
        const dots: number[] = [];
        if (a !== null && b !== null) {
            marks.push(prims.length);
            prims.push(join(k, x0, ys(a), x1, ys(b), c.line, lineWidth(k)));
        }
        if (a !== null) {
            dots.push(prims.length);
            prims.push(inked(outlined(dot(k, x0, ys(a), dotR, rowColor(r.d, "colors.start", i) || c.start, 1), r.o, k), "hollow"));
            const s = leftText(i);
            const ly = at[0][i];
            if (labels && s !== null && ly !== null) {
                const at = beside(s, true);
                if (Math.abs(ly - ys(a)) > 1 && at !== "") {
                    marks.push(prims.length);
                    prims.push(leader(k, x0, ys(a), dotR, x0 - 8, ly));
                }
                if (at !== "") {
                    marks.push(prims.length);
                    prims.push(dressed(text(x0 - 8, ly, at, ls, k.label, "end", 0), tt.l));
                }
            }
        }
        if (b !== null) {
            dots.push(prims.length);
            prims.push(outlined(dot(k, x1, ys(b), dotR, rowColor(r.d, "colors.end", i) || c.end, 1), r.o, k));
            const s = rightText(i);
            const ry = at[1][i];
            if (labels && s !== null && ry !== null) {
                const at = beside(s, false);
                if (Math.abs(ry - ys(b)) > 1 && at !== "") {
                    marks.push(prims.length);
                    prims.push(leader(k, x1, ys(b), dotR, x1 + 8, ry));
                }
                if (at !== "") {
                    marks.push(prims.length);
                    prims.push(dressed(text(x1 + 8, ry, at, ls, k.label, "start", 0), tt.l));
                }
            }
        }
        unit(r, i, dots.concat(marks), out);
    }
}
