// BIcraft Venn (docs/formats/chart-pack.md "Venn diagram"): two to four sets read from an item
// and set membership table, drawn as fixed overlapping circles, or four ellipses (the layout does not depend on
// the counts, so it never moves; two sets can be drawn area-proportional) with the count of
// items in each region; five sets or more as a combination matrix (the eight largest sets, a
// column per combination of sets holding items). The TypeScript twin of
// crates/render/src/chart_pack/venn.rs.
"use strict";

import { Out, PAD, Prim, cellLabel, cellText, circle, dressed, est, fit, fmtFixed, legend, legendAside, legendFoot, legendRow, legendPlace, legendTitle, line, localNum, langOf, lookOfInput, optBool, optColor, optEnum, optNum, optionsOf, outlined, poly, r2, rowsOf, shownOr, text, textIn, unitText } from "./kit";
import { Look, bar, blob, bold, color, dot, minimal, pushCard, valueLabel, ledBy } from "./runtime/style";
import { namedInks } from "./runtime/named";
import { marked } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { word } from "./runtime/strings";
import { TextOpts } from "./spec";

/** Most sets the combination matrix draws (five sets or more). */
export const MATRIX_SETS = 8;
/** The smallest size of a count. */
const SMALLEST = 8;
/** Most combinations (columns) the matrix draws. */
export const MATRIX_COMBOS = 40;

/** The note of what is left out: `more` sets, `cut` combinations. */
function leftOut(more: number, cut: number, lang: string): string {
    const parts: string[] = [];
    if (more > 0) {
        parts.push(more === 1 ? word(lang, "1 more set not drawn") : word(lang, "{0} more sets not drawn", localNum(fmtFixed(more, 0), lang)));
    }
    if (cut > 0) {
        parts.push(cut === 1 ? word(lang, "1 more combination not drawn") : word(lang, "{0} more combinations not drawn", cut));
    }
    return parts.join("; ");
}

/**
 * Five sets or more as a combination matrix (docs/formats/chart-pack.md "Venn diagram"): the
 * eight largest sets as rows (name, size bar), each combination of sets that holds items as a
 * column (its bar, its count, a dot per set, filled for the sets it is in), largest first.
 */
function matrix(sets: VennSet[], colors: string[], lk: Look, o: any, tl: TextOpts, tg: TextOpts, showCounts: boolean, lang: string, w: number, h: number): Out {
    const out: Out = { prims: [], hits: [] };
    const p = out.prims;
    // the eight largest sets (ties: the first seen), in the order they were seen
    const ranked = sets.map((s, i) => i);
    ranked.sort((a, b) => sets[b].items.size - sets[a].items.size || a - b);
    const drawn = ranked.slice(0, MATRIX_SETS).sort((a, b) => a - b);
    const more = sets.length - drawn.length;
    const n = drawn.length;
    const masks = new Map<string, number>();
    for (let j = 0; j < n; j++) {
        sets[drawn[j]].items.forEach((item) => {
            masks.set(item, (masks.get(item) || 0) | (1 << j));
        });
    }
    const counts = new Array<number>(1 << MATRIX_SETS).fill(0);
    masks.forEach((m) => {
        counts[m] += 1;
    });
    // the combinations holding items, largest first (ties: the smaller mask)
    const combos: number[][] = [];
    for (let m = 1; m < counts.length; m++) {
        if (counts[m] > 0) {
            combos.push([m, counts[m]]);
        }
    }
    combos.sort((a, b) => b[1] - a[1] || a[0] - b[0]);
    const colorOf = (j: number) => (j < colors.length ? colors[j] : color(lk, j));
    pushCard(p, lk, w, h);
    const ns = tg.set.size;
    const ax = PAD;
    const aw = w - 2 * PAD;
    const ay = PAD + 2;
    // the names' column, the sizes' bars, then the combinations' columns
    let widest = 0;
    for (const d of drawn) {
        widest = Math.max(widest, est(sets[d].name, ns));
    }
    const lw = Math.min(widest + 6, aw * 0.3);
    const sw = Math.min(aw * 0.15, 60);
    const mx = ax + lw + sw + 6;
    const avail = ax + aw - mx;
    const fits = avail > 0 ? Math.floor(avail / 12) : 0;
    const shown = Math.min(combos.length, fits, MATRIX_COMBOS);
    const cut = combos.length - shown;
    const note = leftOut(more, cut, lang);
    if (note !== "") {
        p.push(text(PAD, h - PAD - 6, note, lk.tick, lk.text, "start"));
    }
    const ah = h - ay - PAD - (more > 0 || cut > 0 ? 14 : 0);
    if (shown === 0 || n === 0 || ah < 40) {
        return out;
    }
    const rh = Math.min((ah * 0.55) / n, 18);
    const my = ay + ah - rh * n;
    const size = tl.set.size;
    const bt = ay + (showCounts ? size + 4 : 0);
    const bb = my - 4;
    if (bb - bt < 8) {
        return out;
    }
    const cw = Math.min(avail / shown, 28);
    const most = Math.max(combos.length > 0 ? combos[0][1] : 1, 1);
    const rowY = (j: number) => my + rh * (j + 0.5);
    const combo = optColor(o, "comboColor", lk.text);
    const emptyDot = optColor(o, "emptyDotColor", lk.grid);
    for (let c = 0; c < shown; c++) {
        const m = combos[c][0];
        const count = combos[c][1];
        const xc = mx + cw * (c + 0.5);
        const bw = cw * 0.6;
        const bh = (count / most) * (bb - bt);
        const y = bb - bh;
        out.hits.push({ row: -1, prim: p.length, region: m, n: count });
        p.push(outlined(bar(lk, xc - bw / 2, y, bw, bh, combo, "b"), o, lk));
        if (showCounts) {
            const t = valueLabel(p, lk, xc, y, unitText(tl, count, most, lang, localNum(fmtFixed(count, 0), lang)), "n", 7, size);
            p[t] = dressed(p[t], tl);
            out.hits.push({ row: -1, prim: t, region: m, n: count });
        }
        // the dots: a line from the first set of the combination to its last, then a dot per set
        const inside: number[] = [];
        for (let j = 0; j < n; j++) {
            if (m & (1 << j)) {
                inside.push(j);
            }
        }
        if (inside.length > 0 && inside[inside.length - 1] > inside[0]) {
            p.push(line(xc, rowY(inside[0]), xc, rowY(inside[inside.length - 1]), combo, 2));
        }
        const r = Math.min(rh, cw) * 0.3;
        for (let j = 0; j < n; j++) {
            p.push(m & (1 << j) ? dot(lk, xc, rowY(j), r, colorOf(j), 1) : circle(xc, rowY(j), r, emptyDot, 1));
        }
    }
    // the names in the height of their rows: smaller, then one row in two, in three…
    const row = rh / 1.15;
    const small = row < ns;
    const nameSize = small ? Math.max(row, SMALLEST) : ns;
    const every = small ? Math.max(Math.ceil(SMALLEST / row), 1) : 1;
    // a row per set: its name and a bar of its size, which select the set
    let biggest = 1;
    for (const d of drawn) {
        biggest = Math.max(biggest, sets[d].items.size);
    }
    for (let j = 0; j < n; j++) {
        const s = sets[drawn[j]];
        const y = rowY(j);
        if (j % every === 0) {
            p.push(dressed(text(ax + lw - 4, y, fit(s.name, nameSize, lw - 5.5), nameSize, lk.text, "end"), tg));
        }
        const bw = (s.items.size / biggest) * (sw - 4);
        out.hits.push({ row: s.first, prim: p.length, set: j, n: s.items.size });
        p.push(outlined(bar(lk, ax + lw, y - rh * 0.3, bw, rh * 0.6, colorOf(j), "l"), o, lk));
    }
    return out;
}

interface VennSet {
    name: string;
    first: number;
    items: Set<string>;
}

/** The area of the overlap of two circles of radii `a` and `b` whose centres are `d` apart. */
function lens(a: number, b: number, d: number): number {
    const ca = Math.min(Math.max((d * d + a * a - b * b) / (2 * d * a), -1), 1);
    const cb = Math.min(Math.max((d * d + b * b - a * a) / (2 * d * b), -1), 1);
    const k = Math.max((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b), 0);
    return a * a * Math.acos(ca) + b * b * Math.acos(cb) - 0.5 * Math.sqrt(k);
}

/**
 * The distance between the centres of two circles of radii `a` and `b` whose overlap has the
 * area π·`ab` (60 halvings): touching when `ab` is 0, one inside the other when it is the
 * smaller circle's whole area.
 */
export function apart(a: number, b: number, ab: number): number {
    let lo = Math.abs(a - b);
    let hi = a + b;
    if (ab <= 0) {
        return hi;
    }
    if (ab >= Math.min(a * a, b * b)) {
        return lo;
    }
    const target = Math.PI * ab;
    for (let i = 0; i < 60; i++) {
        const d = (lo + hi) / 2;
        if (lens(a, b, d) > target) {
            lo = d;
        } else {
            hi = d;
        }
    }
    return (lo + hi) / 2;
}

/**
 * The four-set layout (BIcraft's own, docs/formats/chart-pack.md "Venn diagram"): four equal
 * ellipses of semi-axes ELLIPSE_A and ELLIPSE_B at 45°, the first and last centred at
 * (∓ELLIPSE_U, ELLIPSE_V) leaning in, the middle two crossed at the origin, y down.
 */
export const ELLIPSE_A = 1.43;
export const ELLIPSE_B = 0.68;
export const ELLIPSE_U = 0.33;
export const ELLIPSE_V = 0.38;
/** Each four-set ellipse's centre and lean (+1: its long axis down to the right). */
const ELLIPSES = [
    [-ELLIPSE_U, ELLIPSE_V, 1],
    [0, 0, 1],
    [0, 0, -1],
    [ELLIPSE_U, ELLIPSE_V, -1],
];
/** The count's point of each of the fifteen regions of four sets (index: the mask of its sets), in the ellipses' units. */
const REGION_POINTS = [
    [0, 0], [-1.12, -0.01], [-0.44, -0.8], [-0.8, -0.42], [0.44, -0.8], [-0.8, 0.41], [0, -0.56], [-0.42, -0.18],
    [1.12, -0.01], [0, 1.13], [0.8, 0.41], [0.45, 0.79], [0.8, -0.42], [-0.45, 0.79], [0.42, -0.18], [0, 0.35],
];

/** A polyline (a four-set ellipse's edge). */
function pathP(points: number[][], stroke: string, width: number): Prim {
    return { t: "path", points: points.map((q) => [r2(q[0]), r2(q[1])]), stroke, width: r2(width) };
}

/** Where the sets are drawn: the circles' radii and centres, or the ellipses' outlines, and the counts' points by region (bit j: drawn set j). */
interface Shapes {
    rs: number[];
    cs: number[][];
    at: number[][];
    ellipses: number[][][];
}

/** The leftmost and the rightmost point. */
function sidesOf(s: Shapes): number[] {
    let a = Infinity;
    let b = -Infinity;
    s.cs.forEach((c, i) => {
        a = Math.min(a, c[0] - s.rs[i]);
        b = Math.max(b, c[0] + s.rs[i]);
    });
    for (const pts of s.ellipses) {
        for (const q of pts) {
            a = Math.min(a, q[0]);
            b = Math.max(b, q[0]);
        }
    }
    return [a, b];
}

/** The sets as far right as they must go to leave the box `row` free; null when that is past `right`. */
function besideRow(s: Shapes, row: number[], right: number): Shapes | null {
    const slack = right - sidesOf(s)[1];
    const near = (x: number, y: number) => [Math.min(Math.max(x, row[0]), row[2]) - x, Math.min(Math.max(y, row[1]), row[3]) - y];
    const free = (by: number) =>
        s.cs.every((c, i) => {
            const [dx, dy] = near(c[0] + by, c[1]);
            return dx * dx + dy * dy >= s.rs[i] * s.rs[i];
        }) &&
        s.ellipses.every((pts) =>
            pts.every((q) => {
                const [dx, dy] = near(q[0] + by, q[1]);
                return dx !== 0 || dy !== 0;
            })
        );
    for (let i = 0; i < 500 && i * 4 <= slack; i++) {
        const by = i * 4;
        if (free(by)) {
            const moved = (q: number[]) => (q.length === 2 ? [q[0] + by, q[1]] : q);
            return { rs: s.rs, cs: s.cs.map(moved), at: s.at.map(moved), ellipses: s.ellipses.map((pts) => pts.map(moved)) };
        }
    }
    return null;
}

/** Lays out `{rows: [[item, set]], options, lang}` in a `w`×`h` visual. */
export function layoutVenn(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    let lk = lookOfInput(input);
    const colorsOf = (names: string[]) => {
        const byName = namedInks(lk);
        return [1, 2, 3, 4].map((i) => byName(names[i - 1] || "", optColor(o, "color" + i, color(lk, i - 1))));
    };
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 24, 12 + lk.value - 10), lk.label);
    const tg = textIn(input, "legend", lk.name, lk.label);
    const showCounts = shownOr(tl, optBool(o, "showCounts", true));
    const place = legendPlace(input, "Top", w, h);
    const showLegend = shownOr(tg, true) && place !== "";
    const legendTop = place !== "Bottom";
    const proportional = optBool(o, "proportional", false);
    const size = tl.set.size;
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    const sets: VennSet[] = [];
    const byName = new Map<string, number>();
    const rows = rowsOf(input, MAX_ROWS);
    let blank = 0;
    for (let i = 0; i < rows.length; i++) {
        const item = cellText(rows[i][0]);
        const name = cellText(rows[i][1]);
        if (item === "" || name === "") {
            blank++;
            continue;
        }
        let k = byName.get(name);
        if (k === undefined) {
            k = sets.length;
            byName.set(name, k);
            sets.push({ name: cellLabel(input, 1, rows[i][1]), first: i, items: new Set<string>() });
        }
        sets[k].items.add(item);
    }
    cut(cuts, "Rows left out, blank item or set: {0}", lk.earlier ? 0 : blank);
    if (sets.length === 0) {
        nothing(cuts, false);
        return out;
    }
    // five sets or more: the combination matrix, unless the four largest are asked for
    if (sets.length >= 5 && optEnum(o, "manySets", ["matrix", "largest"], "matrix") === "matrix") {
        lk = ledBy(lk, sets.map((s) => s.name));
        return matrix(sets, colorsOf(sets.map((s) => s.name)), lk, o, tl, tg, showCounts, lang, w, h);
    }
    // the four largest sets (ties: the first seen), in the order they were seen
    const ranked = sets.map((s, i) => i);
    ranked.sort((a, b) => sets[b].items.size - sets[a].items.size || a - b);
    const drawn = ranked.slice(0, 4).sort((a, b) => a - b);
    const more = sets.length - drawn.length;
    const k = drawn.length;
    const masks = new Map<string, number>();
    for (let j = 0; j < k; j++) {
        sets[drawn[j]].items.forEach((item) => {
            masks.set(item, (masks.get(item) || 0) | (1 << j));
        });
    }
    const counts = new Array<number>(16).fill(0);
    masks.forEach((m) => {
        counts[m] += 1;
    });
    const p = out.prims;
    const names = drawn.map((i) => sets[i].name);
    lk = ledBy(lk, names);
    const colors = colorsOf(names);
    pushCard(p, lk, w, h);
    const lgTitle = legendTitle(input, 1);
    // the legend (the sets' names) at the left or right takes its column from the diagram
    const side = showLegend ? legendAside(out, input, lk, place, lgTitle, names, colors, w, h, tg, "veil", 1, "disc") : 0;
    w -= side;
    // else its row: at the top, or at the bottom
    const rowed = showLegend && side === 0;
    const rowH = rowed ? legendRow(lk, tg) : 0;
    const bottom = legendTop ? 0 : rowH;
    if (rowed) {
        legend(out, input, lk, lgTitle, names, colors, PAD, legendTop ? PAD + 4 : legendFoot(lk, tg, h), w - PAD, tg, "veil", 1, "disc");
    }
    if (more > 0) {
        const note = leftOut(more, 0, lang);
        p.push(text(PAD, h - PAD - 6 - bottom, note, lk.tick, lk.text, "start"));
    }
    const ax = PAD;
    const aw = w - 2 * PAD;
    const ay = PAD + (legendTop ? rowH : 0) + 2;
    const ah = h - ay - PAD - (more > 0 ? 14 : 0) - bottom;
    if (aw < 16 || ah < 16) {
        return out;
    }
    const drawnIn = (cx: number, cy: number, aw: number, ah: number): Shapes => {
        const s3 = Math.sqrt(3);
        const rs: number[] = [];
        const cs: number[][] = [];
        // region label points by mask (bit j: drawn set j)
        const at: number[][] = [];
        for (let m = 0; m < 16; m++) {
            at.push([]);
        }
        // four sets: the ellipses scaled to fit the area, centred
        const ellipses: number[][][] = [];
        if (k === 4) {
            const e = Math.sqrt((ELLIPSE_A * ELLIPSE_A + ELLIPSE_B * ELLIPSE_B) / 2);
            const f = Math.min(aw / (2 * (ELLIPSE_U + e)), ah / (ELLIPSE_V + 2 * e));
            const to = (x: number, y: number) => [cx + x * f, cy + (y - ELLIPSE_V / 2) * f];
            const r = Math.SQRT1_2;
            for (const el of ELLIPSES) {
                const pts: number[][] = [];
                for (let i = 0; i < 72; i++) {
                    const t = (Math.PI * i) / 36;
                    const u = ELLIPSE_A * Math.cos(t);
                    const v = ELLIPSE_B * Math.sin(t);
                    pts.push(to(el[0] + (u - el[2] * v) * r, el[1] + (el[2] * u + v) * r));
                }
                ellipses.push(pts);
            }
            for (let m = 1; m < 16; m++) {
                at[m] = to(REGION_POINTS[m][0], REGION_POINTS[m][1]);
            }
        } else if (k === 1) {
            rs.push(Math.min(aw, ah) / 2);
            cs.push([cx, cy]);
            at[1] = [cx, cy];
        } else if (k === 2 && proportional) {
            // areas as the counts: radii √n, the overlap's area the shared items', scaled to fit
            const a = Math.sqrt(sets[drawn[0]].items.size);
            const b = Math.sqrt(sets[drawn[1]].items.size);
            const d = apart(a, b, counts[3]);
            const lo = Math.min(-a, d - b);
            const hi = Math.max(a, d + b);
            const f = Math.min(aw / (hi - lo), ah / (2 * Math.max(a, b)));
            const xa = cx - ((lo + hi) / 2) * f;
            const xb = xa + d * f;
            rs.push(a * f, b * f);
            cs.push([xa, cy], [xb, cy]);
            const al = xa - a * f;
            const ar = xa + a * f;
            const bl = xb - b * f;
            const br = xb + b * f;
            at[1] = [(al + Math.max(al, Math.min(bl, ar))) / 2, cy];
            at[2] = [(br + Math.min(br, Math.max(ar, bl))) / 2, cy];
            at[3] = [(Math.max(al, bl) + Math.min(ar, br)) / 2, cy];
        } else if (k === 2) {
            const r = Math.min(aw / 3, ah / 2);
            rs.push(r, r);
            cs.push([cx - r / 2, cy], [cx + r / 2, cy]);
            at[1] = [cx - r, cy];
            at[2] = [cx + r, cy];
            at[3] = [cx, cy];
        } else {
            const r = Math.min(aw / 3, ah / (2 + s3 / 2));
            rs.push(r, r, r);
            const gy = cy - (r * s3) / 12;
            cs.push([cx - r / 2, gy - r / (2 * s3)], [cx + r / 2, gy - r / (2 * s3)], [cx, gy + r / s3]);
            // the point of each region farthest from every edge
            for (let j = 0; j < 3; j++) {
                at[1 << j] = [cs[j][0] + (cs[j][0] - cx) * 0.906, cs[j][1] + (cs[j][1] - gy) * 0.906];
            }
            const pairs = [[0, 1], [0, 2], [1, 2]];
            for (const pr of pairs) {
                const mx = (cs[pr[0]][0] + cs[pr[1]][0]) / 2;
                const my = (cs[pr[0]][1] + cs[pr[1]][1]) / 2;
                at[(1 << pr[0]) | (1 << pr[1])] = [mx + (mx - cx) * 1.583, my + (my - gy) * 1.583];
            }
            at[7] = [cx, gy];
        }
        return { rs, cs, at, ellipses };
    };
    let shapes = drawnIn(ax + aw / 2, ay + ah / 2, aw, ah);
    if (rowed && !out.legend) {
        // the legend is short: larger sets, the whole height theirs, beside it
        const high = ah + rowH;
        const taller = drawnIn(ax + aw / 2, PAD + 2 + high / 2, aw, high);
        let end = 0;
        for (const q of p) {
            end = q.t === "text" ? Math.max(end, q.x + est(q.text, q.size)) : end;
        }
        const row = legendTop ? [0, 0, end + 6, PAD + rowH] : [0, h - PAD - rowH, end + 6, h];
        const size = (q: Shapes) => sidesOf(q)[1] - sidesOf(q)[0];
        if (size(taller) > size(shapes) * 1.03) {
            shapes = besideRow(taller, row, w - PAD) || shapes;
        }
    }
    const { rs, cs, at, ellipses } = shapes;
    for (let j = 0; j < cs.length; j++) {
        out.hits.push({ row: sets[drawn[j]].first, prim: p.length, set: j, n: sets[drawn[j]].items.size });
        p.push(inked(outlined(blob(lk, cs[j][0], cs[j][1], rs[j], colors[j], minimal(lk) ? 0.35 : 0.28), o, lk), "veil", j + 1));
    }
    for (let j = 0; j < ellipses.length && j < k; j++) {
        out.hits.push({ row: sets[drawn[j]].first, prim: p.length, set: j, n: sets[drawn[j]].items.size });
        const m = minimal(lk);
        p.push(marked(inked(poly(ellipses[j], colors[j], m ? 0.35 : 0.28), "veil", j + 1), "area"));
        if (!m) {
            p.push(pathP(ellipses[j].concat([ellipses[j][0]]), colors[j], bold(lk) ? 3 : 1.5));
        }
    }
    if (showCounts) {
        let most = 0;
        for (let m = 1; m < 16; m++) {
            most = Math.max(most, counts[m]);
        }
        const label = (m: number) => unitText(tl, counts[m], most, lang, localNum(fmtFixed(counts[m], 0), lang));
        // small circles: the largest counts have a place, those that would lie over them are left out
        const order: number[] = [];
        for (let m = 1; m < 16; m++) {
            order.push(m);
        }
        order.sort((a, b) => counts[b] - counts[a] || a - b);
        const fits = (size: number) => {
            const boxes: number[][] = [];
            const kept: boolean[] = [];
            let zeros = 0;
            let hidden = 0;
            for (const m of order) {
                if (at[m].length !== 2) {
                    continue;
                }
                const half = est(label(m), size) / 2 + (lk.pills ? 5 : 0);
                const tall = size * 0.42 + (lk.pills ? 3 : 0);
                const b = [at[m][0] - half, at[m][1] - tall, at[m][0] + half, at[m][1] + tall];
                if (!boxes.some((a) => a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3])) {
                    boxes.push(b);
                    kept[m] = true;
                } else if (counts[m] > 0) {
                    hidden++;
                } else {
                    zeros++;
                }
            }
            return { kept, zeros, hidden };
        };
        // written smaller before any is left out
        let small = size;
        let found = fits(small);
        while (found.zeros + found.hidden > 0 && small - 1 >= SMALLEST) {
            small -= 1;
            found = fits(small);
        }
        const { kept, hidden } = found;
        cut(cuts, hidden === 1 ? "1 more combination not drawn" : "{0} more combinations not drawn", hidden);
        for (let m = 1; m < 16; m++) {
            if (kept[m]) {
                const t = valueLabel(p, lk, at[m][0], at[m][1], label(m), "c", 0, small);
                p[t] = dressed(p[t], tl);
                out.hits.push({ row: -1, prim: t, region: m, n: counts[m] });
            }
        }
    }
    return out;
}
