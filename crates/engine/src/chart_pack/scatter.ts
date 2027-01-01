// BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+"): a scatter chart that draws its points one
// by one, turns into a heat map of hexagonal cells past MANY of them or when asked,
// can add marginal histograms or box strips on both axes, a least-squares trend line, quadrant
// lines at averages or given values with their labels, and labels on the top N or the selected
// points, and zones coloured by thresholds (./bands). Markers can be filled, bordered or both, sized by a measure and coloured by a legend.
// The TypeScript twin of crates/render/src/chart_pack/scatter.rs.
"use strict";

import { Out, PAD, Prim, axisInk, cellLabel, cellNum, cellText, circle, compact, dashes, dressed, est, fit, fmtFixed, gridLine, highlighted, hlNum, langOf, legend, legendAside, legendPlace, legendTitle, line, localNum, pctLabel, lookOfInput, optBool, optColor, optEnum, optNum, optNumOrNull, optText, optionsOf, otherInk, placesOf, plotBack, poly, rect, rowsOf, shownOr, text, textIn, unitText, legendFoot, legendRow } from "./kit";
import { Bands, plateOf, quantile, thresholds } from "./bands";
import { Clear } from "./runtime/clear";
import { namedInks } from "./runtime/named";
import { rowColorIn } from "./runtime/fills";
import { Domain, TextOpts, domain, inside, tickDecimals } from "./spec";
import { Look, bar, boxed, color, dim, mix, pushCard, textW, valueWeight, bold, ledBy } from "./runtime/style";
import { marked } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { Cut, cut, nothing, unread } from "./runtime/cuts";
import { everyTick, meets, nameIn, titled } from "./runtime/room";
import { word } from "./runtime/strings";

/** Most points read, and drawn when asked for one by one. */
export const MAX_POINTS = 100000;
/** Most points an automatic drawing shows one by one: past them it is a heat map. */
export const MANY = 10000;
/** Most points in a cell, and in none of those around it, that stay points; most points kept so. */
const FAR = 2;
const MAX_FAR = 300;
/** Most legend groups; past them the last one, Other, holds the rest. */
export const MAX_GROUPS = 12;
/** Most point labels. */
export const MAX_LABELS = 50;
/** Bins of a marginal histogram. */
const BINS = 20;
/** The side of a marginal strip. */
const STRIP = 40;
/** The least width and height of a visual with marginal strips. */
const STRIPS = [200, 160];

interface Pt {
    row: number;
    x: number;
    y: number;
    s: number | null;
    g: number;
    /** Not left out by another visual's highlight. */
    lit: boolean;
}

function nameOf(input: any, k: number): string {
    const l: any[] = input && Array.isArray(input.names) ? input.names : [];
    return typeof l[k] === "string" ? Array.from(l[k] as string).slice(0, 80).join("") : "";
}

function tickText(t: number, d: Domain, lang: string): string {
    return compact(t, tickDecimals(d.step), lang);
}

/** The five numbers of a box strip: whisker ends (the extreme values within 1.5 IQR), quartiles, median. */
function fiveOf(vals: number[]): number[] {
    const s = vals.slice().sort((a, b) => a - b);
    const q1 = quantile(s, 0.25);
    const med = quantile(s, 0.5);
    const q3 = quantile(s, 0.75);
    const iqr = q3 - q1;
    let lo = q1;
    let hi = q3;
    for (const v of s) {
        if (v >= q1 - 1.5 * iqr && v < lo) {
            lo = v;
        }
        if (v <= q3 + 1.5 * iqr && v > hi) {
            hi = v;
        }
    }
    return [lo, q1, med, q3, hi];
}

function binOf(v: number, d: Domain): number {
    const b = Math.floor(((v - d.lo) / (d.hi - d.lo)) * BINS);
    return Math.min(Math.max(b, 0), BINS - 1);
}

/** 0 for an even row of hexagons, 1 for an odd one. */
function odd(j: number): number {
    return j - 2 * Math.floor(j / 2);
}

/** Lays out `{rows: [[details, legend, x, y, size]], names, options, selected?}` in a `w`×`h` visual. */
export function layoutScatter(input: any, w: number, h: number): Out {
    const asked = { full: false };
    const out = laid(input, w, h, false, asked);
    // no room for a name among its quadrant's points: a row of its own over the plot
    return asked.full ? laid(input, w, h, true, asked) : out;
}

/** `layoutScatter`; `row`: the upper quadrants' names have a row over the plot. `asked.full`: one of them found no place among the points. */
function laid(input: any, w: number, h: number, row: boolean, asked: { full: boolean }): Out {
    const o = optionsOf(input);
    let k = lookOfInput(input);
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    const p = out.prims;
    const rows = rowsOf(input, MAX_POINTS);
    const lit = highlighted(input);
    const groups: string[] = [];
    // the groups past the last place are one, Other
    const places = placesOf(rows.filter((r) => cellNum(r[2]) !== null && cellNum(r[3]) !== null).map((r) => cellText(r[1])), MAX_GROUPS);
    const other = (g: number) => places.more > 0 && g + 1 === MAX_GROUPS;
    cut(cuts, "Series grouped as Other: {0}", places.more);
    const pts: Pt[] = [];
    for (let i = 0; i < rows.length; i++) {
        const x = cellNum(rows[i][2]);
        const y = cellNum(rows[i][3]);
        if (x === null || y === null) {
            continue;
        }
        const g = places.at.get(cellText(rows[i][1])) as number;
        if (g === groups.length) {
            groups.push(other(g) ? word(lang, "Other") : cellLabel(input, 1, rows[i][1]));
        }
        pts.push({ row: i, x, y, s: cellNum(rows[i][4]), g, lit: !lit || hlNum(input, i) !== null });
    }
    if (pts.length === 0) {
        nothing(cuts, false);
        return out;
    }
    const size = optNum(o, "markerSize", 2, 20, bold(k) ? 7 : 5);
    let fill = optBool(o, "markerFill", true);
    const border = optBool(o, "markerBorder", true);
    if (!fill && !border) {
        fill = true;
    }
    const fillOpacity = optNum(o, "fillOpacity", 10, 100, 70) / 100;
    const density = optEnum(o, "density", ["auto", "on", "off"], "auto");
    const threshold = optNum(o, "densityThreshold", 100, MANY, MANY);
    const hexSize = optNum(o, "hexSize", 4, 40, 10);
    const marginals = optEnum(o, "marginals", ["none", "histogram", "box"], "none");
    const trend = optBool(o, "trendLine", false);
    let quadrants = optBool(o, "quadrants", false);
    const quadrantAt = optEnum(o, "quadrantAt", ["average", "value"], "average");
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.tick), k.label);
    const modeSet = optEnum(o, "labelMode", ["none", "top", "selected"], "none");
    // the Data labels switch: off draws none, on draws the top points when no mode is set
    const labelMode = !shownOr(tl, modeSet !== "none") ? "none" : modeSet === "none" ? "top" : modeSet;
    const labelCount = Math.floor(optNum(o, "labelCount", 1, MAX_LABELS, 5));
    const tg = textIn(input, "legend", k.name, k.label);
    const showLegend = shownOr(tg, optBool(o, "showLegend", true));
    const place = legendPlace(input, "Top", w, h);
    const legendTop = place !== "Bottom";
    const lgTitle = legendTitle(input, 1);
    const fontSize = tl.set.size;
    const tx = textIn(input, "x", k.tick, k.text);
    const ty = textIn(input, "y", k.tick, k.text);
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const showX = shownOr(tx, true);
    const showY = shownOr(ty, true);
    let mx = 0;
    let my = 0;
    for (const q of pts) {
        mx += q.x;
        my += q.y;
    }
    mx /= pts.length;
    my /= pts.length;
    const qx = quadrantAt === "value" ? optNum(o, "quadrantX", -1e15, 1e15, 0) : mx;
    const qy = quadrantAt === "value" ? optNum(o, "quadrantY", -1e15, 1e15, 0) : my;
    const xs = pts.map((q) => q.x);
    const ys = pts.map((q) => q.y);
    const zoneCuts = cutsOfZones(cuts, input, o, pts, xs, ys, quadrants ? [qx, qy] : null);
    // the zones take the quadrants' place
    const corners = quadrants && zoneCuts !== null;
    quadrants = quadrants && !corners;
    if (quadrants) {
        xs.push(qx);
        ys.push(qy);
    }
    if (zoneCuts !== null) {
        xs.push(...zoneCuts[0]);
        ys.push(...zoneCuts[1]);
    }
    const xd = domain(xs, false, optNumOrNull(o, "xStart"), optNumOrNull(o, "xEnd"), 5);
    const yd = domain(ys, false, optNumOrNull(o, "yStart"), optNumOrNull(o, "yEnd"), 5);
    k = ledBy(k, groups);
    const byName = namedInks(k);
    // the groups' colours, or the one marker colour set
    const colors = groups.map((g, i) => (other(i) ? otherInk(k) : byName(g, optColor(o, "markerColor", color(k, i)))));
    const cornerNames = ["labelBottomLeft", "labelBottomRight", "labelTopLeft", "labelTopRight"].map((n) => optText(o, n, 60));
    const zones = zoneCuts === null ? null : new Bands(o, k, lang, zoneCuts[0], zoneCuts[1], pts, corners ? cornerNames : null);
    const useDensity = density === "on" || (density === "auto" && pts.length > threshold);
    // (cells of several values take the colour of most of their points: the legend stays, their scale goes under it)
    const several = useDensity && groups.length > 1 && optColor(o, "densityColor", "") === "";
    const scaled = useDensity && !several;
    pushCard(p, k, w, h);
    // (points in their zone's colour have none of their group)
    const zoned = zones !== null && zones.points && !useDensity;
    const named = showLegend && !zoned && place !== "" && !(groups.length === 1 && groups[0] === "");
    // the legend at the left or right takes its column from the plot
    // (cells of a density view have no group: a scale of their colours takes the legend's row)
    const side = named && !scaled ? legendAside(out, input, k, place, lgTitle, groups, colors, w, h, tg, "shape") : 0;
    w -= side;
    const withLegend = named && side === 0;
    let top = PAD;
    // the legend's row: at the top, or at the bottom under the x title
    const rowH = withLegend ? legendRow(k, tg) : 0;
    if (withLegend && legendTop && !scaled) {
        legend(out, input, k, lgTitle, groups, colors, PAD, PAD + 4, w - PAD, tg, "shape");
    }
    if (legendTop) {
        top = PAD + rowH;
    }
    const bottom = legendTop ? 0 : rowH;
    // the zones' names, in rows of their own
    const zoneRows = zones === null ? null : zones.rows(p, k, PAD, top, w - PAD, h, tg);
    const parts = zoneRows === null ? [] : zoneRows.parts;
    top += zoneRows === null ? 0 : zoneRows.high;
    const yMax = Math.max(Math.abs(yd.lo), Math.abs(yd.hi));
    const yLabels = yd.ticks.map((t) => unitText(ty, t, yMax, lang, tickText(t, yd, lang)));
    let lw = 0;
    for (const l of showY ? yLabels : []) {
        lw = Math.max(lw, est(l, ty.set.size));
    }
    const x0 = PAD + Math.max(lw, 10) + 6;
    const yTitle = shownOr(tyt, true) && titled(h) ? nameOf(input, 3) : "";
    const xTitle = shownOr(txt, true) && titled(h) ? nameOf(input, 2) : "";
    if (yTitle !== "") {
        const grow = Math.max(tyt.set.size - k.tick, 0);
        const s = fit(yTitle, tyt.set.size, w - 2 * PAD);
        if (s !== "") {
            p.push(dressed(text(PAD, top + 6 + grow / 2, s, tyt.set.size, k.text, "start"), tyt));
        }
        top += 20 + grow;
    } else {
        top += 6;
    }
    const namesAt = top + 5;
    top += row ? k.tick + 5 : 0;
    // the strips leave a small visual to the points
    const strips = marginals !== "none" && w >= STRIPS[0] && h >= STRIPS[1];
    const y0 = top + (strips ? STRIP : 0);
    // (half a point stands past the plot's right edge)
    const past = side > 0 && place === "Right" ? 5 : 0;
    const x1 = w - PAD - (strips ? STRIP : past);
    const xRow = showX ? 18 + Math.max(tx.set.size - k.tick, 0) : 4;
    // (without a title, the notes have its row to themselves)
    const read = unread(input, MAX_POINTS);
    const densitySaid = useDensity && titled(h);
    // points asked for one by one where they are too many to be read
    const forced = !useDensity && pts.length > MANY;
    const titleRow = xTitle === "" && (densitySaid || forced || (read !== null && read.length > 1)) ? 14 : xTitle !== "" ? 14 + Math.max(txt.set.size - k.tick, 0) : 0;
    const y1 = h - PAD - xRow - titleRow - bottom;
    if (x1 - x0 < 20 || y1 - y0 < 20) {
        return out;
    }
    const sx = (v: number) => x0 + ((v - xd.lo) / (xd.hi - xd.lo)) * (x1 - x0);
    const sy = (v: number) => y1 - ((v - yd.lo) / (yd.hi - yd.lo)) * (y1 - y0);
    out.chart = [x0, y0, x1 - x0, y1 - y0];
    plotBack(p, o, x0, y0, x1 - x0, y1 - y0);
    const at = (across: boolean, v: number) => (across ? sx(v) : sy(v));
    const boxes = zones === null ? [] : zones.fill(p, [x0, y0, x1, y1], at);
    const everyY = everyTick(yd, y1 - y0, ty.set.size);
    for (let i = 0; i < yd.ticks.length; i++) {
        const yy = sy(yd.ticks[i]);
        gridLine(p, o, k, x0, yy, x1, yy);
        if (showY && i % everyY === 0) {
            p.push(dressed(text(x0 - 4, yy, yLabels[i], ty.set.size, k.text, "end"), ty));
        }
    }
    const xLabels = xd.ticks.map((t) => tickText(t, xd, lang));
    let widest = 0;
    for (const l of xLabels) {
        widest = Math.max(widest, est(l, tx.set.size));
    }
    const room = xd.ticks.length > 1 ? (x1 - x0) / (xd.ticks.length - 1) : x1 - x0;
    const every = Math.max(1, Math.ceil((widest + 6) / Math.max(room, 1)));
    for (let i = 0; i < xd.ticks.length; i++) {
        const xx = sx(xd.ticks[i]);
        gridLine(p, o, k, xx, y0, xx, y1);
        if (i % every === 0 && showX) {
            p.push(dressed(text(inside(xx, xLabels[i], tx.set.size, w), y1 + 9 + (tx.set.size - k.tick) / 2, xLabels[i], tx.set.size, k.text, "middle"), tx));
        }
    }
    const axis = axisInk(o, k);
    p.push(line(x0, y1, x1, y1, axis, 1));
    p.push(line(x0, y0, x0, y1, axis, 1));
    if (withLegend && !legendTop && !scaled) {
        legend(out, input, k, lgTitle, groups, colors, PAD, legendFoot(k, tg, h), w - PAD, tg, "shape");
    }
    // the notes: the points left out past the cap, the density view
    const notes: string[] = [];
    if (read !== null && read.length > 1) {
        const a = localNum(fmtFixed(read[0], 0), lang);
        const b = localNum(fmtFixed(read[1], 0), lang);
        notes.push(word(lang, "First {0} of {1} points", a, b));
    }
    if (densitySaid) {
        notes.push(word(lang, "Heat map of {0} points", localNum(fmtFixed(pts.length, 0), lang)));
    }
    if (forced) {
        notes.push(word(lang, "{0} points: slow to draw and hard to read", localNum(fmtFixed(pts.length, 0), lang)));
    }
    // a click draws them the other way, where someone can click
    const otherWay = !input || input.asks !== true ? null : useDensity ? ["Show the points", "points"] : forced ? ["Show the heat map", "heat"] : null;
    // where the scale of the counts goes, when the legend has its own row
    let scaleAt = 0;
    if (notes.length > 0) {
        const s = fit(notes.join(" · "), k.tick, xTitle !== "" ? (x1 - x0) / 2 : x1 - x0);
        const y = h - PAD - 5 - bottom;
        const taken = xTitle === "" ? 0 : est(xTitle, txt.set.size) + 8;
        if (otherWay !== null && s !== "") {
            const said = word(lang, otherWay[0]);
            const x = x0 + est(s, k.tick) + 10;
            out.hits.push({ row: -1, prim: p.length, drawing: otherWay[1], say: otherWay[0] });
            // (without room beside the note, the word is said by the note's own tooltip)
            if (x + est(said, k.tick) <= x1 - taken) {
                scaleAt = x + est(said, k.tick) + 14;
                p.push(textW(x, y, said, k.tick, k.label, "start", 0, 600));
            }
        }
        if (s !== "") {
            if (scaleAt === 0 && x0 + est(s, k.tick) + 150 <= x1 - taken) {
                scaleAt = x0 + est(s, k.tick) + 14;
            }
            if (scaleAt + 140 > x1 - taken) {
                scaleAt = 0;
            }
            p.push(text(x0, y, s, k.tick, k.text, "start"));
        }
    }
    if (xTitle !== "") {
        const s = fit(xTitle, txt.set.size, notes.length > 0 ? (x1 - x0) / 2 - 6 : x1 - PAD);
        if (s !== "") {
            p.push(dressed(text(x1, h - PAD - 5 - bottom - Math.max(txt.set.size - k.tick, 0) / 2, s, txt.set.size, k.text, "end"), txt));
        }
    }
    if (quadrants) {
        quadrantLines(p, k, o, qx, qy, xd, yd, sx, sy, x0, x1, y0, y1);
    }
    if (zones !== null) {
        zones.lines(p, [x0, y0, x1, y1], at, [xd.lo, xd.hi], [yd.lo, yd.hi]);
    }
    // the marks: points (largest behind), or cells and the points far from the others
    const radius: number[] = pts.map(() => 0);
    let alone: number[] = [];
    if (useDensity) {
        const cells = densityCells(out, k, o, pts, several ? colors : null, groups, hexSize, sx, sy, x0, y0, zones);
        alone = cells.alone;
        // (a legend's row holds it, when cells have no value of the legend to say)
        if (showLegend && (several || !withLegend) && scaleAt > 0) {
            const own = Object.assign({}, tg, { set: Object.assign({}, tg.set, { size: k.tick }) });
            densityScale(p, k, several ? { densityColor: otherInk(k) } : o, cells.most, scaleAt, h - PAD - 5 - bottom, x1 + PAD, lang, own);
        }
        if (withLegend && scaled) {
            densityScale(p, k, o, cells.most, PAD, (legendTop ? PAD + 4 : legendFoot(k, tg, h)) + 5 + Math.max(tg.set.size - k.name, 0) / 2, w, lang, tg);
        }
    } else {
        alone = pts.map((q, i) => i);
    }
    {
        let smin = Infinity;
        let smax = -Infinity;
        for (const q of pts) {
            if (q.s !== null) {
                smin = Math.min(smin, q.s);
                smax = Math.max(smax, q.s);
            }
        }
        const sized = smin <= smax;
        for (const i of alone) {
            const q = pts[i];
            let r = size;
            if (sized) {
                r = q.s === null ? size * 0.6 : smax > smin ? size * 0.6 + size * 1.8 * Math.sqrt((q.s - smin) / (smax - smin)) : size;
            }
            radius[i] = r;
        }
        const order = alone.slice();
        order.sort((a, b) => radius[b] - radius[a] || a - b);
        for (const i of order) {
            const q = pts[i];
            // a colour from a measure on the point's row, else its group's
            const fx = rowColorIn(input ? input.fills : undefined, "markers.color", q.row);
            const zone = zones === null ? -1 : zones.zone(q.x, q.y);
            const c = zones !== null && zones.points ? zones.zones[zone].color : fx !== null ? fx : colors[q.g];
            const m = marked(circle(sx(q.x), sy(q.y), radius[i], c, fill ? fillOpacity : 0), "dot");
            let edge = border ? optColor(o, "markerBorderColor", mix(c, "#000000", 0.3)) : "";
            // (an edge the reader chose stays theirs)
            if (zones !== null && (!border || optColor(o, "markerBorderColor", "") === "")) {
                edge = zones.edge(k, zone, c, fill ? fillOpacity : 0, edge);
            }
            if (edge !== "") {
                m.stroke = edge;
                m.sw = 1.25;
            }
            const hit: any = { row: q.row, prim: p.length, group: q.g };
            if (zones !== null) {
                hit.zone = zones.zones[zone].label;
            }
            if (!q.lit) {
                hit.fade = true;
            }
            out.hits.push(hit);
            p.push(inked(q.lit ? m : dim(m), "shape", q.g));
        }
    }
    if (strips) {
        stripMarks(p, k, o, marginals, pts, xd, yd, sx, sy, x0, x1, y0, y1);
    }
    // what a word keeps clear of: the points (or the cells) and the trend's line
    const clear = new Clear();
    if (quadrants || trend || zones !== null) {
        pts.forEach((q, i) => {
            // (a cell's middle may be as far as its radius from a point in it)
            const r = useDensity && radius[i] === 0 ? 2 * hexSize : radius[i] + 1;
            clear.mark([sx(q.x) - r, sy(q.y) - r, sx(q.x) + r, sy(q.y) + r]);
        });
        const fitted = trend ? trendOf(pts, mx, my) : null;
        if (fitted !== null) {
            clear.line(0, [xd.lo, xd.hi].map((x) => [sx(x), sy(fitted[0] + fitted[1] * x)]));
        }
    }
    // the quadrants' names keep their place: no label lies over them
    const held = zones !== null ? zones.written(p, k, boxes, clear, parts) : quadrants ? quadrantNames(p, k, o, pts, qx, qy, sx, sy, x0, x1, y0, y1, lang, clear, row ? namesAt : null, asked) : [];
    if (zones !== null) {
        zones.hits(out, parts);
    }
    // the point labels: the top N by y, or the selected rows
    let chosen: number[] = [];
    if (labelMode === "top") {
        chosen = pts.map((q, i) => i);
        chosen.sort((a, b) => pts[b].y - pts[a].y || a - b);
        chosen = chosen.slice(0, labelCount);
    } else if (labelMode === "selected" && input && Array.isArray(input.selected)) {
        const want: { [r: number]: boolean } = {};
        for (let i = 0; i < input.selected.length && i < 1000; i++) {
            const r = input.selected[i];
            if (typeof r === "number" && Number.isInteger(r)) {
                want[r] = true;
            }
        }
        for (let i = 0; i < pts.length && chosen.length < MAX_LABELS; i++) {
            if (want[pts[i].row]) {
                chosen.push(i);
            }
        }
    }
    // a label that would lie over one already placed is left out
    const tags: Tag[] = [];
    for (const i of chosen) {
        const q = pts[i];
        let s = fit(cellLabel(input, 0, rows[q.row][0]), fontSize, 140);
        if (s === "") {
            continue;
        }
        const cx = sx(q.x);
        const r = radius[i];
        const at = Math.min(Math.max(sy(q.y), y0 + fontSize / 2), y1 - fontSize / 2);
        let gx = cx + r + 3;
        let anchor = "start";
        const half = fontSize / 2;
        // whether another point is under a text from `a` to `b`
        const over = (a: number, b: number, ty: number) =>
            !useDensity &&
            pts.some((o, j) => {
                const px = sx(o.x);
                const py = sy(o.y);
                return j !== i && px + radius[j] > a && px - radius[j] < b && py + radius[j] > ty - half && py - radius[j] < ty + half;
            });
        const wide = est(s, fontSize);
        const beside = [cx - r - 3 - wide, at - half, cx - r - 3, at + half];
        const clear = beside[0] >= x0 && !over(beside[0], beside[2], at) && !tags.some((t) => meets(t.box, beside));
        if (gx + wide > x1 || (over(gx, gx + wide, at) && clear)) {
            gx = cx - r - 3;
            anchor = "end";
            s = nameIn(s, fontSize, gx - x0 - 3);
            if (s === "") {
                continue;
            }
        }
        const tw = est(s, fontSize);
        const bx0 = anchor === "start" ? gx : gx - tw;
        // a label that would lie over a quadrant's share goes a line down, or up
        const boxAt = (t: number) => [bx0, t - half, bx0 + tw, t + half];
        const down = fontSize + 4;
        // (nor over a point, where one of the three is free)
        const open = [at, at + down, at - down].filter((t) => t - half >= y0 - 0.01 && t + half <= y1 + 0.01 && !held.some((b) => meets(b, boxAt(t))));
        const ty = open.filter((t) => !over(bx0, bx0 + tw, t)).concat(open)[0];
        if (ty === undefined) {
            continue;
        }
        const box = boxAt(ty);
        if (tags.some((t) => meets(t.box, box))) {
            continue;
        }
        tags.push({ x: gx, y: ty, s, anchor, box, plate: useDensity || over(box[0], box[2], ty) });
    }
    // the trend's R² text keeps clear of the point labels; a label it cannot avoid is left out
    let r2box: number[] | null = null;
    if (trend) {
        r2box = trendMarks(p, k, o, pts, mx, my, xd, yd, sx, sy, x0, x1, y0, y1, tags.map((t) => t.box).concat(held), clear, lang);
    }
    if (r2box !== null) {
        const b = r2box;
        const under = pts.some((o, j) => sx(o.x) + radius[j] > b[0] && sx(o.x) - radius[j] < b[2] && sy(o.y) + radius[j] > b[1] && sy(o.y) - radius[j] < b[3]);
        if (useDensity || under) {
            p.splice(p.length - 1, 0, plateOf(k, b));
        }
    }
    for (const t of tags) {
        if (r2box !== null && meets(t.box, r2box)) {
            continue;
        }
        if (t.plate) {
            p.push(plateOf(k, t.box));
        }
        p.push(dressed(textW(t.x, t.y, t.s, fontSize, k.label, t.anchor, 0, valueWeight(k)), tl));
    }
    return out;
}

/** The thresholds of the zones on each axis (null: no zones): those set, else the quadrants' (`corners`). Those left out are said. */
function cutsOfZones(cuts: Cut[], input: any, o: any, pts: Pt[], xs: number[], ys: number[], corners: number[] | null): number[][] | null {
    if (!optBool(o, "zones", false)) {
        return null;
    }
    const rows = pts.map((q) => q.row);
    const x = thresholds(input, o, "x", rows, xs);
    const y = thresholds(input, o, "y", rows, ys);
    cut(cuts, "Thresholds not drawn: {0}", x.left + y.left);
    if (x.at.length + y.at.length > 0) {
        return [x.at, y.at];
    }
    return corners === null ? null : [[corners[0]], [corners[1]]];
}

/** A point's label: its anchor point, text, anchor and box (`[x0, y0, x1, y1]`). */
interface Tag {
    x: number;
    y: number;
    s: string;
    anchor: string;
    box: number[];
    /** It lies over other points: a plate of the surface's colour is behind it. */
    plate: boolean;
}

/** The five tones of the density cells, from one point to `most`, from `x` on. */
function densityScale(p: Prim[], k: Look, o: any, most: number, from: number, cy: number, w: number, lang: string, t: TextOpts): void {
    const size = t.set.size;
    const title = word(lang, "Points");
    const one = localNum(fmtFixed(1, 0), lang);
    const last = localNum(fmtFixed(most, 0), lang);
    const tile = 20;
    const a = from + est(title, size) + 10;
    const b = est(one, size) + 5;
    if (a + b + 5 * tile + 5 + est(last, size) > w - PAD) {
        return;
    }
    const say = (x: number, s: string, weight: number) => p.push(dressed(textW(x, cy, s, size, k.label, "start", 0, weight), t));
    say(from, title, 600);
    say(a, one, 400);
    const low = Math.sqrt(1 / Math.max(most, 1));
    for (let i = 0; i < 5; i++) {
        const share = low + ((1 - low) * i) / 4;
        p.push(inked(rect(a + b + i * tile, cy - 5, tile, 10, densityTone(k, o, share), 1), "size", share));
    }
    say(a + b + 5 * tile + 5, last, 400);
}

/** The colour of a cell that holds the share `t` (its root) of the fullest one's points. */
function densityTone(k: Look, o: any, t: number): string {
    return toneOf(optColor(o, "densityColor", color(k, 0)), k, t);
}

function toneOf(base: string, k: Look, t: number): string {
    return mix(mix(base, k.surface, 0.82), mix(base, "#000000", 0.15), t);
}

function quadrantLines(p: Prim[], k: Look, o: any, qx: number, qy: number, xd: Domain, yd: Domain, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number): void {
    const ink = optColor(o, "quadrantColor", k.axis);
    if (qx >= xd.lo && qx <= xd.hi) {
        dashes(p, [[sx(qx), y0], [sx(qx), y1]], ink, 1, 4, 3);
    }
    if (qy >= yd.lo && qy <= yd.hi) {
        dashes(p, [[x0, sy(qy)], [x1, sy(qy)]], ink, 1, 4, 3);
    }
}

/** The quadrants' names and shares: each in its corner, or at the nearest place of its quadrant that no point (`clear`) is under, else on a plate. Returns their boxes. */
function quadrantNames(p: Prim[], k: Look, o: any, pts: Pt[], qx: number, qy: number, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number, lang: string, clear: Clear, over: number | null, asked: { full: boolean }): number[][] {
    const held: number[][] = [];
    if (y1 - y0 < 60 || x1 - x0 < 160) {
        return held;
    }
    // top right, top left, bottom left, bottom right
    const n = [0, 0, 0, 0];
    for (const q of pts) {
        const right = q.x >= qx;
        const up = q.y >= qy;
        n[up ? (right ? 0 : 1) : right ? 3 : 2]++;
    }
    const keys = ["labelTopRight", "labelTopLeft", "labelBottomLeft", "labelBottomRight"];
    const at: [number, number, string][] = [
        [x1 - 6, y0 + 8, "end"],
        [x0 + 6, y0 + 8, "start"],
        [x0 + 6, y1 - 8, "start"],
        [x1 - 6, y1 - 8, "end"],
    ];
    for (let i = 0; i < 4; i++) {
        const label = optText(o, keys[i], 60);
        const share = pctLabel((n[i] / pts.length) * 100, 0, lang);
        const s = nameIn(label !== "" ? `${label} · ${share}` : share, k.tick, (x1 - x0) / 2 - 8);
        if (s === "") {
            continue;
        }
        // from the corner along the edge, then line by line towards the middle
        const [cx, cy, anchor] = at[i];
        const wide = est(s, k.tick);
        const boxAt = (x: number, y: number) => {
            const a = anchor === "end" ? x - wide : x;
            return [a - 2, y - k.tick / 2 - 1, a + wide + 2, y + k.tick / 2 + 1];
        };
        const across = anchor === "end" ? -12 : 12;
        const down = cy < y0 + 9 ? 7 : -7;
        const mx = Math.min(Math.max(sx(qx), x0), x1);
        const my = Math.min(Math.max(sy(qy), y0), y1);
        const upper = cy < y0 + 9;
        let found: number[] | null = upper && over !== null ? [cx, over] : null;
        for (let row = 0; row < 12 && found === null; row++) {
            for (let step = 0; step < 40 && found === null; step++) {
                const x = cx + across * step;
                const y = cy + down * row;
                const b = boxAt(x, y);
                const within = across > 0 ? b[2] <= mx : b[0] >= mx;
                const level = down > 0 ? b[3] <= my : b[1] >= my;
                if ((row > 0 && !level) || (step > 0 && !within)) {
                    break;
                }
                if (clear.free(b)) {
                    found = [x, y];
                }
            }
        }
        const [tx, ty] = found !== null ? found : [cx, cy];
        const b = boxAt(tx, ty);
        if (found === null) {
            asked.full = asked.full || (upper && over === null && y1 - y0 >= 100);
            p.push(plateOf(k, b));
        }
        p.push(textW(tx, ty, s, k.tick, k.text, anchor, 0, 600));
        held.push(b);
    }
    return held;
}

/** The six cells around one (crowd.rs `around`). */
function around(i: number, j: number): string[] {
    const k = odd(j);
    return [`${i - 1},${j}`, `${i + 1},${j}`, `${i - 1 + k},${j - 1}`, `${i + k},${j - 1}`, `${i - 1 + k},${j + 1}`, `${i + k},${j + 1}`];
}

/** Draws the cells, each of the colour of the legend's value of most of its points (`inks`, null: of one colour); returns the points of the fullest, and those far from the others, which it does not draw. */
function densityCells(out: Out, k: Look, o: any, pts: Pt[], inks: string[] | null, names: string[], r: number, sx: (v: number) => number, sy: (v: number) => number, x0: number, y0: number, zones: Bands | null): { most: number; alone: number[] } {
    const p = out.prims;
    const dx = r * Math.sqrt(3);
    const dy = r * 1.5;
    const ix = new Map<string, number>();
    let cells: { i: number; j: number; rows: number[]; points: number[]; n: number; lit: boolean; zones: number[] }[] = [];
    for (let at = 0; at < pts.length; at++) {
        const q = pts[at];
        const px = sx(q.x) - x0;
        const py = sy(q.y) - y0;
        // the nearest centre among the two nearest rows of hexagons
        const fj = py / dy;
        const j0 = Math.floor(fj + 0.5);
        const j1 = fj >= j0 ? j0 + 1 : j0 - 1;
        let bi = 0;
        let bj = j0;
        let best = Infinity;
        for (const j of [j0, j1]) {
            const i = Math.floor(px / dx - odd(j) / 2 + 0.5);
            const cx = (i + odd(j) / 2) * dx;
            const cy = j * dy;
            const d = (px - cx) * (px - cx) + (py - cy) * (py - cy);
            if (d < best) {
                best = d;
                bi = i;
                bj = j;
            }
        }
        const key = `${bi},${bj}`;
        let c = ix.get(key);
        if (c === undefined) {
            c = cells.length;
            ix.set(key, c);
            cells.push({ i: bi, j: bj, rows: [], points: [], n: 0, lit: false, zones: [] });
        }
        const cell = cells[c];
        cell.n++;
        cell.rows.push(q.row);
        cell.points.push(at);
        cell.lit = cell.lit || q.lit;
        const zone = zones === null ? -1 : zones.zone(q.x, q.y);
        if (zone >= 0 && cell.zones.indexOf(zone) < 0) {
            cell.zones.push(zone);
        }
    }
    let alone: number[] = [];
    const isFar = (c: { i: number; j: number; n: number }) => c.n <= FAR && !around(c.i, c.j).some((q) => ix.has(q));
    for (const c of cells) {
        if (isFar(c)) {
            alone = alone.concat(c.points);
        }
    }
    if (alone.length > 0 && alone.length <= MAX_FAR && alone.length * 20 <= pts.length) {
        cells = cells.filter((c) => !isFar(c));
    } else {
        alone = [];
    }
    let most = 1;
    for (const c of cells) {
        most = Math.max(most, c.n);
    }
    const rr = r * 0.95;
    const s = Math.sqrt(3) / 2;
    for (let b = 0; b < cells.length; b++) {
        const c = cells[b];
        const cx = x0 + (c.i + odd(c.j) / 2) * dx;
        const cy = y0 + c.j * dy;
        const shape = [
            [cx, cy - rr],
            [cx + rr * s, cy - rr / 2],
            [cx + rr * s, cy + rr / 2],
            [cx, cy + rr],
            [cx - rr * s, cy + rr / 2],
            [cx - rr * s, cy - rr / 2],
        ];
        const share = Math.sqrt(c.n / most);
        const hit: any = { row: c.rows[0], prim: p.length, cell: b, n: c.n, rows: c.rows };
        const ends = (v: (q: Pt) => number) => c.points.reduce((e, i) => [Math.min(e[0], v(pts[i])), Math.max(e[1], v(pts[i]))], [Infinity, -Infinity]);
        hit.x = ends((q) => q.x);
        hit.y = ends((q) => q.y);
        let tone = densityTone(k, o, share);
        if (inks !== null) {
            // the legend value of most of its points, the first of the legend when two are as many
            const n = inks.map(() => 0);
            for (const i of c.points) {
                n[pts[i].g]++;
            }
            const lead = n.indexOf(Math.max(...n));
            tone = toneOf(inks[lead], k, share);
            hit.lead = [names[lead], n[lead]];
        }
        const m = inked(poly(shape, tone, 1), "size", share);
        if (zones !== null) {
            hit.zone = c.zones.sort((a, b) => a - b).map((i) => zones.zones[i].label).join(", ");
        }
        if (!c.lit) {
            hit.fade = true;
        }
        out.hits.push(hit);
        p.push(c.lit ? m : dim(m));
    }
    return { most, alone };
}

function stripMarks(p: Prim[], k: Look, o: any, mode: string, pts: Pt[], xd: Domain, yd: Domain, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number): void {
    const ink = optColor(o, "marginalColor", color(k, 0));
    const whisker = axisInk(o, k);
    const tone = mix(ink, k.surface, 0.35);
    const xs = pts.map((q) => q.x);
    const ys = pts.map((q) => q.y);
    if (mode === "histogram") {
        const cx: number[] = [];
        const cy: number[] = [];
        for (let b = 0; b < BINS; b++) {
            cx.push(0);
            cy.push(0);
        }
        for (const q of pts) {
            cx[binOf(q.x, xd)]++;
            cy[binOf(q.y, yd)]++;
        }
        let most = 1;
        for (let b = 0; b < BINS; b++) {
            most = Math.max(most, cx[b], cy[b]);
        }
        const tall = STRIP - 8;
        const bw = (x1 - x0) / BINS;
        const bh = (y1 - y0) / BINS;
        for (let b = 0; b < BINS; b++) {
            if (cx[b] > 0) {
                const hh = (tall * cx[b]) / most;
                p.push(bar(k, x0 + b * bw + 0.5, y0 - 4 - hh, Math.max(bw - 1, 0.5), hh, tone, "b"));
            }
            if (cy[b] > 0) {
                const ww = (tall * cy[b]) / most;
                p.push(bar(k, x1 + 4, y1 - (b + 1) * bh + 0.5, ww, Math.max(bh - 1, 0.5), tone, "l"));
            }
        }
        return;
    }
    const fx = fiveOf(xs);
    const fy = fiveOf(ys);
    // along x, over the plot
    const cy = y0 - STRIP / 2;
    p.push(line(sx(fx[0]), cy, sx(fx[1]), cy, whisker, 1));
    p.push(line(sx(fx[3]), cy, sx(fx[4]), cy, whisker, 1));
    p.push(line(sx(fx[0]), cy - 4, sx(fx[0]), cy + 4, whisker, 1));
    p.push(line(sx(fx[4]), cy - 4, sx(fx[4]), cy + 4, whisker, 1));
    p.push(boxed(k, sx(fx[1]), cy - 7, sx(fx[3]) - sx(fx[1]), 14, ink));
    p.push(line(sx(fx[2]), cy - 7, sx(fx[2]), cy + 7, ink, 2));
    // along y, beside the plot
    const cx = x1 + STRIP / 2;
    p.push(line(cx, sy(fy[0]), cx, sy(fy[1]), whisker, 1));
    p.push(line(cx, sy(fy[3]), cx, sy(fy[4]), whisker, 1));
    p.push(line(cx - 4, sy(fy[0]), cx + 4, sy(fy[0]), whisker, 1));
    p.push(line(cx - 4, sy(fy[4]), cx + 4, sy(fy[4]), whisker, 1));
    p.push(boxed(k, cx - 7, sy(fy[3]), 14, sy(fy[1]) - sy(fy[3]), ink));
    p.push(line(cx - 7, sy(fy[2]), cx + 7, sy(fy[2]), ink, 2));
}

/** The least-squares line of `pts`, their means `mx` and `my`: its height at 0 and its slope (null: none). */
function trendOf(pts: Pt[], mx: number, my: number): number[] | null {
    let sxx = 0;
    let sxy = 0;
    for (const q of pts) {
        sxx += (q.x - mx) * (q.x - mx);
        sxy += (q.x - mx) * (q.y - my);
    }
    return pts.length >= 2 && sxx > 0 ? [my - (sxy / sxx) * mx, sxy / sxx] : null;
}

/** The least-squares line and its R² text, placed clear of the boxes `avoid`, and of the points and the line (`clear`), where it can; returns the text's box (null: no line). */
function trendMarks(p: Prim[], k: Look, o: any, pts: Pt[], mx: number, my: number, xd: Domain, yd: Domain, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number, avoid: number[][], clear: Clear, lang: string): number[] | null {
    let sxx = 0;
    let sxy = 0;
    let syy = 0;
    for (const q of pts) {
        sxx += (q.x - mx) * (q.x - mx);
        sxy += (q.x - mx) * (q.y - my);
        syy += (q.y - my) * (q.y - my);
    }
    if (pts.length < 2 || !(sxx > 0)) {
        return null;
    }
    const b = sxy / sxx;
    const a = my - b * mx;
    const xa = xd.lo;
    const xb = xd.hi;
    const ya = a + b * xa;
    const dyv = a + b * xb - ya;
    let t0 = 0;
    let t1 = 1;
    if (dyv !== 0) {
        const tl = (yd.lo - ya) / dyv;
        const th = (yd.hi - ya) / dyv;
        t0 = Math.max(t0, Math.min(tl, th));
        t1 = Math.min(t1, Math.max(tl, th));
    }
    if (!(t0 < t1)) {
        return null;
    }
    const ax = sx(xa + (xb - xa) * t0);
    const ay = sy(ya + dyv * t0);
    const bx = sx(xa + (xb - xa) * t1);
    const by = sy(ya + dyv * t1);
    const ink = optColor(o, "trendColor", k.label);
    p.push(line(ax, ay, bx, by, ink, 1.5));
    const r2v = syy > 0 ? (sxy * sxy) / (sxx * syy) : 1;
    const s = `R² = ${localNum(fmtFixed(r2v, 2), lang)}`;
    const tw = est(s, k.tick);
    // above the line's end, below it, a line further up and down, above and below its start,
    // then the plot's top left and bottom right corners and its middle: the first place clear of every point
    // label (`avoid`), else the first
    const far = 8 + k.tick + 3;
    const places = [
        [bx - 4, by - 8],
        [bx - 4, by + 8],
        [bx - 4, by - far],
        [bx - 4, by + far],
        [ax + 4 + tw, ay - 8],
        [ax + 4 + tw, ay + 8],
        [x0 + 4 + tw, y0 + 6],
        [x1 - 4, y1 - 6],
        [(x0 + x1 + tw) / 2, y0 + 6],
        [(x0 + x1 + tw) / 2, y1 - 6],
    ];
    const boxOf = (q: number[]) => {
        const tx = Math.max(q[0], x0 + tw + 2);
        const ty = Math.min(Math.max(q[1], y0 + 6), y1 - 6);
        return [tx, ty, tx - tw, ty - k.tick / 2, tx, ty + k.tick / 2];
    };
    const open = places.map(boxOf).filter((c) => !avoid.some((b) => meets(b, c.slice(2))));
    const at = open.filter((c) => clear.free(c.slice(2))).concat(open, [boxOf(places[0])])[0];
    p.push(textW(at[0], at[1], s, k.tick, ink, "end", 0, 600));
    return at.slice(2);
}
