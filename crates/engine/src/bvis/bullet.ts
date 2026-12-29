// The BIcraft Bullet chart's layout (docs/formats/bicraft-visuals.md "Bullet chart"), the same
// as crates/render/src/bvis_bullet.rs.
"use strict";

import { Prim, dressed, est, fmtAuto, line, localNum, percentText, r2, shownOr, text, unitText } from "./spec";
import { Data, Out, PAD, axisDomain, axisOf, col, count, fit, gutterExtra, highlighted, hlOf, labelOf, labelWidth, langIn, linesOf, namesOf, num, optColor, ownText, optFlag, optNum, outlined, plotBack, roomFor, rowColor, rowExtra, rows, scale, textAt, titleBelow, titleBeside, titleOf, titleWithin, xAxis, xGrid, yGrid, yLabels } from "./common";
import { nothing } from "./runtime/cuts";
import { SCALE, bandNames } from "./runtime/room";
import { LEFT, SEEN, SIDE, View } from "./runtime/scroll";
import { Look, band, bar, clipTo, color, dim, lookOf, minimal, part, pushCard, valueLabel } from "./runtime/style";

/** Most bullets in view, and the least pixels each one takes: the others scroll. */
export const MAX_ROWS = 100;
const LEAST = 3;
export const MAX_BANDS = 4;

/** Which side of band `j` of `n` stays square, from the low end (the outer ends of the track are rounded). */
function bandSide(j: number, n: number, first: string, last: string): string {
    if (j === 0) {
        return j + 1 === n ? "" : first;
    }
    return j + 1 === n ? last : "x";
}

/** Band `j` of `n` in colour `c`: the lowest band the most opaque (`a`), each next one lighter. */
function shaded(p: Prim, a: number, j: number, n: number): Prim {
    return Object.assign({}, p, { opacity: r2((a * (n - j)) / n) });
}

function targetWidth(k: Look): number {
    return minimal(k) ? 2 : 3;
}

/** Whether every target is 1 (at least one): the values are ratios to their target, read as percentages. */
function normalised(d: Data, n: number): boolean {
    let any = false;
    for (let i = 0; i < n; i++) {
        const t = num(col(d, "target", 0), i);
        if (t !== null) {
            if (Math.abs(t - 1) > 1e-9) {
                return false;
            }
            any = true;
        }
    }
    return any;
}

function thresholds(d: Data, i: number, pct: number[], m: number): number[] {
    let t: number[] = [];
    if (count(d, "bands") > 0) {
        for (let k = 0; k < MAX_BANDS; k++) {
            const v = num(col(d, "bands", k), i);
            if (v !== null) {
                t.push(v);
            }
        }
    } else {
        const target = num(col(d, "target", 0), i);
        if (target !== null) {
            t = pct.filter((p) => p > 0).map((p) => (target * p) / 100);
        }
    }
    t.sort((a, b) => a - b);
    return t.map((x) => x * m);
}

/** Row `i`'s value bar (`draw` draws a value's): highlighted, the full value dimmed and its highlighted part over it (docs/formats/bicraft-visuals.md "Highlights"). */
function valueBar(d: Data, i: number, v: number, draw: (v: number) => Prim, prims: Prim[], marks: number[]): void {
    marks.push(prims.length);
    if (!highlighted(d)) {
        prims.push(draw(v));
        return;
    }
    prims.push(dim(draw(v)));
    const p = part(v, hlOf(col(d, "value", 0), i));
    if (p !== null) {
        marks.push(prims.length);
        prims.push(draw(p));
    }
}

function clamp(v: number, lo: number, hi: number): number {
    return Math.min(Math.max(v, lo), hi);
}

/** Lays the bullets out; `out` gets one unit per row (stats: value, target, as the data has them). */
export function layout(d: Data, o: any, w: number, h: number, out?: Out): Prim[] {
    const prims: Prim[] = [];
    const pct = [optNum(o, "bands", "first", 60, 0, 1000), optNum(o, "bands", "second", 80, 0, 1000), optNum(o, "bands", "third", 100, 0, 1000)];
    const lk = lookOf(o && o.style, o && o.$theme);
    const vcolor = optColor(o, "colors", "value", color(lk, 0));
    const tcolor = optColor(o, "colors", "target", lk.label);
    // the bands: one colour (the value's by default), translucent, lighter band by band
    const bcolor = optColor(o, "bands", "color", vcolor);
    const bopacity = optNum(o, "bands", "opacity", 30, 0, 100) / 100;
    // the value bar's and the target tick's share of the track's thickness
    const thick = optNum(o, "bar", "thickness", 100 / 3, 5, 100) / 100;
    const tlen = optNum(o, "target", "length", 70, 10, 100) / 100;
    const twidth = optNum(o, "target", "width", targetWidth(lk), 1, 12);
    const lang = langIn(d);
    const tl = textAt(o, "labels", lk.value, lk.label);
    let labels = shownOr(tl, optFlag(o, "labels", "show", false));
    const vertical = optFlag(o, "style", "vertical", false);
    // the category names are the X axis's text, the value scale the Y axis's (whatever the orientation)
    const tx = textAt(o, "x", vertical ? lk.tick : lk.name, lk.label);
    const ty = textAt(o, "y", lk.tick, lk.text);
    const all = rows(d);
    const has = (role: string) => {
        const c = col(d, role, 0);
        for (let i = 0; i < all; i++) {
            if (num(c, i) !== null) {
                return true;
            }
        }
        return false;
    };
    if (!has("value") && !has("target")) {
        nothing((out && out.cuts) || [], false);
        return prims;
    }
    // ratios to a target of 1 are drawn and read as percentages
    const mul = normalised(d, all) ? 100 : 1;
    // French writes a no-break space before the sign
    const sfx = mul === 100 ? percentText("", lang) : "";
    const times = (v: number | null) => (v === null ? null : v * mul);
    const val = (i: number) => times(num(col(d, "value", 0), i));
    const tgt = (i: number) => times(num(col(d, "target", 0), i));
    const max = (i: number) => times(num(col(d, "maximum", 0), i));
    const vcolorOf = (i: number) => rowColor(d, "colors.value", i) || vcolor;
    // the axis titles: the categories' name along the bullets' names, the value's along the scale
    const ct = titleWithin(titleOf(o, "xTitle", "x", lk, namesOf(d, ["category"]), false), h);
    const vt = titleWithin(titleOf(o, "yTitle", "y", lk, namesOf(d, ["value"]), false), h);
    // a hidden value axis takes no room
    const showY = shownOr(ty, true);
    const cat = col(d, "category", 0);
    const showX = cat !== null && shownOr(tx, true);
    const xsz = tx.set.size;
    // the rows that have the room to be read; the others scroll, or are counted
    const along = vertical ? w - 2 * PAD - vt.h - (showY ? 36 : 0) : h - 2 * PAD - (showY ? 18 + rowExtra(lk, ty) : 0) - vt.h;
    const n = Math.min(all, MAX_ROWS, roomFor(along, showX ? (vertical ? 14 : xsz * 0.9) : LEAST));
    // one scale, one column of names and one room for the labels for every row, in view or not
    const vals: number[] = [];
    for (let i = 0; i < all; i++) {
        for (const v of [val(i), tgt(i), max(i)]) {
            if (v !== null) {
                vals.push(v);
            }
        }
        for (const v of thresholds(d, i, pct, mul)) {
            vals.push(v);
        }
    }
    // no gridlines unless the axis card turns them on: the bands carry the scale
    const ax = axisOf(o, false);
    const ln = linesOf(o, lk);
    const dom = axisDomain(ax, vals, true);
    const most = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    // row i's value `v` (on the drawn scale), with its own format string off a percent scale
    const valText = (i: number, v: number) => {
        const own = sfx === "" ? ownText(col(d, "value", 0), i, v, lang) : null;
        return unitText(tl, v, most, lang, own !== null ? own : localNum(fmtAuto(v), lang)) + sfx;
    };
    const names: string[] = [];
    for (let i = 0; i < all; i++) {
        names.push(cat ? clipTo(labelOf(cat, i), 24) : "");
    }
    if (vertical) {
        // one column per row: the scale on the left, the category names below
        const left = PAD + vt.h + (showY ? 36 + gutterExtra(lk, ty, dom, lang, sfx) : 0);
        const right = w - PAD;
        const top = PAD + 6;
        const bottom = h - PAD - (showX ? 18 + Math.max(xsz - lk.tick, 0) : 0) - ct.h;
        if (right - left < 8 || bottom - top < 8) {
            return prims;
        }
        const fits = Math.min(n, Math.floor((right - left) / LEAST));
        const cw = (right - left) / fits;
        const view = new View(o, all, fits, 1);
        view.countIn((out && out.cuts) || [], LEFT, SEEN, lang);
        const bw = Math.min(cw * 0.7, 32);
        pushCard(prims, lk, w, h);
        plotBack(prims, ln, left, right, top, bottom);
        if (ax.gridlines) {
            yGrid(prims, ln, dom, left, right, top, bottom);
        }
        const ys = (v: number) => scale(dom, bottom, top, v);
        const zero = ys(clamp(0, dom.lo, dom.hi));
        const row = bandNames(names.slice(view.first, view.end), xsz, cw, w);
        for (let i = view.first; i < view.end; i++) {
            const x0 = left + cw * (i - view.first) + (cw - bw) / 2;
            const mid = x0 + bw / 2;
            const th = thresholds(d, i, pct, mul).map((t) => clamp(t, dom.lo, dom.hi));
            const m = max(i);
            const end = m === null ? dom.hi : clamp(m, dom.lo, dom.hi);
            const k = th.length + 1;
            const bands: number[] = [];
            let from = dom.lo;
            const edges = th.concat([end]);
            for (let j = 0; j < edges.length; j++) {
                const a = ys(from);
                const b = ys(Math.max(edges[j], from));
                if (a > b) {
                    bands.push(prims.length);
                    prims.push(shaded(band(lk, x0, b, bw, a - b, bcolor, bandSide(j, k, "t", "b")), bopacity, j, k));
                }
                from = Math.max(edges[j], from);
            }
            const v = val(i);
            const marks: number[] = [];
            if (v !== null) {
                const y = ys(v);
                const sq = v >= 0 ? "b" : "t";
                const vc = vcolorOf(i);
                valueBar(d, i, v, (q) => outlined(bar(lk, x0 + (bw * (1 - thick)) / 2, Math.min(ys(q), zero), bw * thick, Math.abs(ys(q) - zero), vc, sq), o, lk), prims, marks);
                if (labels) {
                    const s = valText(i, v);
                    const high = tl.set.size + 4;
                    // past the target's tick when it would cross the label
                    const g = tgt(i);
                    const gy = g === null ? y : ys(clamp(g, dom.lo, dom.hi));
                    const at = v >= 0 ? gy < y && gy > y - high : gy > y && gy < y + high;
                    if (est(s, tl.set.size) <= cw && (v >= 0 || (at ? gy : y) + 7 + tl.set.size / 2 <= bottom + 3)) {
                        const vi = valueLabel(prims, lk, mid, at ? gy : y, s, v >= 0 ? "n" : "s", 7, tl.set.size);
                        prims[vi] = dressed(prims[vi], tl);
                        marks.push(vi);
                    }
                }
            }
            const t = tgt(i);
            if (t !== null) {
                const y = ys(clamp(t, dom.lo, dom.hi));
                marks.push(prims.length);
                prims.push(line(x0 + (bw * (1 - tlen)) / 2, y, x0 + (bw * (1 + tlen)) / 2, y, tcolor, twidth));
            }
            const name = showX ? row(i, mid, names[i]) : null;
            if (name !== null) {
                prims.push(dressed(text(name.x, bottom + 9 + (xsz - lk.tick) / 2, name.s, xsz, lk.label, "middle", 0), tx));
            }
            if (out) {
                out.units.push({ rows: [i], stats: [v === null ? NaN : v / mul, t === null ? NaN : t / mul] });
                for (const p of marks.concat(bands)) {
                    out.hits.push({ unit: i - view.first, prim: p });
                }
                out.outline = (out.outline || []).concat(bands);
            }
        }
        yLabels(prims, lk, dom, left - 4, top, bottom, ty, lang, sfx);
        prims.push(line(left, bottom, right, bottom, ln.axis, 1));
        titleBeside(prims, lk, vt, top, bottom);
        titleBelow(prims, lk, ct, left, right, h - PAD);
        const strip = view.across(prims, lk, "categories", cw, left, right, h, [0, 0, w, h]);
        if (out) {
            out.scroll = strip;
        }
        return prims;
    }
    const lw = showX ? labelWidth(names, xsz, (w - 2 * PAD) * 0.4) : 0;
    // the labels keep their room past the longest bars (at most a quarter of the width)
    const pill = lk.pills ? 10 : 0;
    let before = 0;
    let after = 0;
    for (let i = 0; i < all && labels; i++) {
        const v = val(i);
        if (v !== null) {
            const wd = Math.min(est(valText(i, v), tl.set.size) + pill + 8, w * 0.25);
            if (v >= 0) {
                after = Math.max(after, wd);
            } else {
                before = Math.max(before, wd);
            }
        }
    }
    const top = PAD;
    const bottom = h - PAD - (showY ? 18 + rowExtra(lk, ty) : 0) - vt.h;
    const fits = Math.min(n, Math.floor((bottom - top) / LEAST));
    const view = new View(o, all, fits, 1);
    // the bar's room, at the right
    const edge = view.bar ? w - SIDE : w;
    const nameX = PAD + ct.h + lw;
    // the bars come before their labels where there is no room for both
    if (labels && edge - PAD - after - nameX - before < SCALE) {
        labels = false;
        before = 0;
        after = 0;
    }
    const left = nameX + before;
    const right = edge - PAD - after;
    if (right - left < 8 || bottom - top < 8) {
        return prims;
    }
    const rh = (bottom - top) / fits;
    view.countIn((out && out.cuts) || [], LEFT, SEEN, lang);
    const bh = Math.min(rh * 0.7, 32);
    pushCard(prims, lk, w, h);
    plotBack(prims, ln, left, right, top, bottom);
    if (ax.gridlines) {
        xGrid(prims, ln, dom, left, right, top, bottom);
    }
    const xs = (v: number) => scale(dom, left, right, v);
    const zero = xs(clamp(0, dom.lo, dom.hi));
    for (let i = view.first; i < view.end; i++) {
        const y0 = top + rh * (i - view.first) + (rh - bh) / 2;
        const mid = y0 + bh / 2;
        const th = thresholds(d, i, pct, mul).map((t) => clamp(t, dom.lo, dom.hi));
        const m = max(i);
        const end = m === null ? dom.hi : clamp(m, dom.lo, dom.hi);
        const k = th.length + 1;
        const bands: number[] = [];
        let from = dom.lo;
        const edges = th.concat([end]);
        for (let j = 0; j < edges.length; j++) {
            const a = xs(from);
            const b = xs(Math.max(edges[j], from));
            if (b > a) {
                bands.push(prims.length);
                prims.push(shaded(band(lk, a, y0, b - a, bh, bcolor, bandSide(j, k, "r", "l")), bopacity, j, k));
            }
            from = Math.max(edges[j], from);
        }
        const v = val(i);
        const marks: number[] = [];
        if (v !== null) {
            const x = xs(v);
            const sq = v >= 0 ? "l" : "r";
            const vc = vcolorOf(i);
            valueBar(d, i, v, (q) => outlined(bar(lk, Math.min(xs(q), zero), y0 + (bh * (1 - thick)) / 2, Math.abs(xs(q) - zero), bh * thick, vc, sq), o, lk), prims, marks);
            if (labels) {
                const s = valText(i, v);
                const wd = est(s, tl.set.size) + pill;
                // past the target's tick when it would cross the label
                const g = tgt(i);
                const gx = g === null ? x : xs(clamp(g, dom.lo, dom.hi));
                const crossed = v >= 0 ? gx > x && gx < x + wd + 5 : gx < x && gx > x - wd - 5;
                const at = crossed ? gx : x;
                if (v >= 0 ? at + 4 + wd <= (view.bar ? edge - PAD : w) : at - 4 - wd >= nameX - 4) {
                    const vi = valueLabel(prims, lk, at, mid, s, v >= 0 ? "e" : "w", 4, tl.set.size);
                    prims[vi] = dressed(prims[vi], tl);
                    marks.push(vi);
                }
            }
        }
        const t = tgt(i);
        if (t !== null) {
            const x = xs(clamp(t, dom.lo, dom.hi));
            marks.push(prims.length);
            prims.push(line(x, y0 + (bh * (1 - tlen)) / 2, x, y0 + (bh * (1 + tlen)) / 2, tcolor, twidth));
        }
        if (showX) {
            prims.push(dressed(text(nameX - 6, mid, fit(names[i], lw - 6, xsz), xsz, lk.label, "end", 0), tx));
        }
        if (out) {
            out.units.push({ rows: [i], stats: [v === null ? NaN : v / mul, t === null ? NaN : t / mul] });
            // the value bar first: it takes the keyboard focus
            for (const p of marks.concat(bands)) {
                out.hits.push({ unit: i - view.first, prim: p });
            }
            out.outline = (out.outline || []).concat(bands);
        }
    }
    if (showY) {
        xAxis(prims, lk, ln.axis, dom, left, right, bottom, w, ty, lang, sfx);
    }
    titleBelow(prims, lk, vt, left, right, h - PAD);
    titleBeside(prims, lk, ct, top, bottom);
    const strip = view.down(prims, lk, "categories", rh, w, top, bottom, [0, 0, w, h]);
    if (out) {
        out.scroll = strip;
    }
    return prims;
}
