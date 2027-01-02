// BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+"): a scatter chart that draws its points one
// by one, turns into a heat map of hexagonal cells past MANY of them or when asked,
// can add marginal histograms or box strips on both axes, a least-squares trend line, quadrant
// lines at averages or given values with their labels, and labels on the top N or the selected
// points, and zones coloured by thresholds (./bands). Markers can be filled, bordered or both, sized by a measure and coloured by a legend.
// The TypeScript twin of crates/render/src/chart_pack/scatter.rs.
"use strict";

import { Out, PAD, Prim, axisInk, beside, cellLabel, cellNum, cellText, circle, dashes, describe, dressed, est, fit, fmtFixed, gridLine, highlighted, hlNum, langOf, legend, legendAside, legendPlace, legendTitle, line, localNum, pctLabel, lookOfInput, optBool, optColor, optEnum, optNum, optNumOrNull, optText, optionsOf, otherInk, placesOf, plotBack, poly, rect, rowsOf, shownOr, text, textIn, unitIn, legendFoot, legendRow } from "./kit";
import { Bands, plateOf, quantile, thresholds, toldOf } from "./bands";
import { Scale } from "./scales";
import { Clear } from "./runtime/clear";
import { namedInks } from "./runtime/named";
import { rowColorIn } from "./runtime/fills";
import { Domain, TextOpts, inside } from "./spec";
import { Look, bar, boxed, color, dim, mix, pushCard, textW, valueWeight, bold, ledBy } from "./runtime/style";
import { marked, setting } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { Cut, cut, nothing, unread } from "./runtime/cuts";
import { legendFirst, reach } from "./runtime/legend";
import { every as everyOf, everyTick, meets, nameIn, titled } from "./runtime/room";
import { aside, sideLegend, sideRoom, sideWidth } from "./runtime/side_legend";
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

/** The input cell of the measure that colours the cells of the heat map. */
const COLOR = 5;

interface Pt {
    row: number;
    x: number;
    y: number;
    s: number | null;
    g: number;
    /** What it gives for the colour of its cell. */
    color: number | null;
    /** Not left out by another visual's highlight. */
    lit: boolean;
}

function nameOf(input: any, k: number): string {
    const l: any[] = input && Array.isArray(input.names) ? input.names : [];
    return typeof l[k] === "string" ? Array.from(l[k] as string).slice(0, 80).join("") : "";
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

function binOf(v: number, d: Domain, scale: Scale): number {
    return Math.min(Math.max(Math.floor(scale.place(v, d, 0, BINS)), 0), BINS - 1);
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
    const [across, up] = [new Scale(o, "x"), new Scale(o, "y")];
    const shown: { i: number; x: number; y: number }[] = [];
    const names: string[] = [];
    let unplaced = 0;
    for (let i = 0; i < rows.length; i++) {
        const x = cellNum(rows[i][2]);
        const y = cellNum(rows[i][3]);
        if (x === null || y === null) {
            continue;
        }
        if (!across.holds(x) || !up.holds(y)) {
            unplaced++;
            continue;
        }
        shown.push({ i, x, y });
        names.push(cellText(rows[i][1]));
    }
    const places = placesOf(names, MAX_GROUPS);
    const other = (g: number) => places.more > 0 && g + 1 === MAX_GROUPS;
    cut(cuts, "Series grouped as Other: {0}", places.more);
    const pts: Pt[] = [];
    for (let n = 0; n < shown.length; n++) {
        const { i, x, y } = shown[n];
        const g = places.at.get(names[n]) as number;
        if (g === groups.length) {
            groups.push(other(g) ? word(lang, "Other") : cellLabel(input, 1, rows[i][1]));
        }
        pts.push({ row: i, x, y, s: cellNum(rows[i][4]), g, color: cellNum(rows[i][COLOR]), lit: !lit || hlNum(input, i) !== null });
    }
    cut(cuts, "Zero or less, not on a logarithmic axis: {0}", unplaced);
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
    const xd = across.domain(xs, optNumOrNull(o, "xStart"), optNumOrNull(o, "xEnd"), 5);
    const yd = up.domain(ys, optNumOrNull(o, "yStart"), optNumOrNull(o, "yEnd"), 5);
    k = ledBy(k, groups);
    const byName = namedInks(k);
    // the groups' colours, or the one marker colour set
    const colors = groups.map((g, i) => (other(i) ? otherInk(k) : byName(g, optColor(o, "markerColor", color(k, i)))));
    const cornerNames = ["labelBottomLeft", "labelBottomRight", "labelTopLeft", "labelTopRight"].map((n) => optText(o, n, 60));
    const told = zoneCuts === null ? null : toldOf(input, pts.map((q) => q.row));
    cut(cuts, "Names and colors of zones not read: {0}", told === null ? 0 : told.left);
    const zones = zoneCuts === null ? null : new Bands(o, k, lang, zoneCuts[0], zoneCuts[1], pts, corners ? cornerNames : null, told);
    const useDensity = density === "on" || (density === "auto" && pts.length > threshold);
    // (cells of several values take the colour of most of their points: the legend stays, their scale goes under it)
    const byMeasure = useDensity && pts.some((q) => q.color !== null);
    const several = !byMeasure && useDensity && groups.length > 1 && optColor(o, "densityColor", "") === "";
    const scaled = useDensity && !several;
    // (the scale has the legend's zone where it takes its place, and where that zone is set)
    const ownZone = setting(k.zones, "legendZone", "side", "") !== "" || setting(k.zones, "legendZone", "size", null) !== null;
    const zonedScale = showLegend && scaled && (groups.length > 1 || groups.some((g) => g !== "") || ownZone);
    pushCard(p, k, w, h);
    // (points in their zone's colour have none of their group)
    const zoned = zones !== null && zones.points && !useDensity;
    const named = showLegend && !zoned && place !== "" && !(groups.length === 1 && groups[0] === "");
    // the legend at the left or right takes its column from the plot
    // (cells of a density view have no group: a scale of their colours takes the legend's row)
    // the zones' names go where the legend does, under those of the groups in a column
    let parts: number[][] = [];
    let side = 0;
    if (zones !== null && zones.listed() && k.pass === "" && aside(place)) {
        const own = named && !scaled ? groups.length : 0;
        const title = own > 0 ? lgTitle : "";
        const list = (width: number) => groups.slice(0, own).concat(zones.entries(tg.set.size, width));
        side = sideWidth(title, list(Infinity), "bar", tg.set.size, w);
        if (side > 0) {
            const from = p.length;
            const view = sideLegend(p, k, place, side, title, list(sideRoom(side, reach("bar"))), colors.slice(0, own).concat(zones.zones.map((z) => z.color)), "bar", tg.set.size, k.label, w, h, (q) => dressed(q, tg), (i) => (i < own ? { kind: "shape", n: i } : { kind: "empty", n: 0 }), legendFirst(input ? input.legendFirst : 0));
            out.legend = view === null ? undefined : view;
            parts = zones.inColumn(p, k, from, view === null ? 0 : Math.max(view.first - own, 0));
            beside(out, place, side);
        }
    }
    const inColumn = side > 0;
    if (!inColumn && named && !scaled) {
        side = legendAside(out, input, k, place, lgTitle, groups, colors, w, h, tg, "shape");
    }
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
    let bottom = legendTop ? 0 : rowH;
    // the zones' names, in rows of their own: under the legend's, or over it at the foot
    const inRows = (y: number) => {
        const l = (zones as Bands).rows(p, k, PAD, y, w - PAD, h, tg, out.legend ? null : legendFirst(input ? input.legendFirst : 0));
        parts = l.parts;
        if (l.view !== null) {
            out.legend = l.view;
        }
        return l.high;
    };
    let rowsAt: number | null = null;
    if (zones !== null && !inColumn && legendTop) {
        top += inRows(top);
    } else if (zones !== null && !inColumn) {
        bottom += zones.rows([], k, PAD, 0, w - PAD, h, tg, null).high;
        rowsAt = h - PAD - bottom;
    }
    const yMax = Math.max(Math.abs(yd.lo), Math.abs(yd.hi));
    const [unitX, unitY] = [unitIn(input, 2), unitIn(input, 3)];
    const yLabels = yd.ticks.map((t) => unitY.label(ty, t, yMax, up.tick(t, yd, unitY, lang)));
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
    const sx = (v: number) => across.place(v, xd, x0, x1);
    const sy = (v: number) => up.place(v, yd, y1, y0);
    out.chart = [x0, y0, x1 - x0, y1 - y0];
    plotBack(p, o, x0, y0, x1 - x0, y1 - y0);
    const at = (across: boolean, v: number) => (across ? sx(v) : sy(v));
    const boxes = zones === null ? [] : zones.fill(p, [x0, y0, x1, y1], at);
    const everyY = up.log ? everyOf(yd.ticks.length, up.apart(yd, y1 - y0), ty.set.size + 1) : everyTick(yd, y1 - y0, ty.set.size);
    for (let i = 0; i < yd.ticks.length; i++) {
        const yy = sy(yd.ticks[i]);
        gridLine(p, o, k, x0, yy, x1, yy);
        if (showY && i % everyY === 0) {
            p.push(dressed(text(x0 - 4, yy, yLabels[i], ty.set.size, k.text, "end"), ty));
        }
    }
    const xLabels = xd.ticks.map((t) => across.tick(t, xd, unitX, lang));
    let widest = 0;
    for (const l of xLabels) {
        widest = Math.max(widest, est(l, tx.set.size));
    }
    const room = across.apart(xd, x1 - x0);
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
    if (rowsAt !== null) {
        inRows(rowsAt);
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
        const said = scaleSaid(input, cells, lang);
        if (zonedScale) {
            const shares = [0, 1, 2, 3, 4].map((i) => said.low + ((1 - said.low) * i) / 4);
            describe(out, k, legendTop ? "Top" : "Bottom", said.title, [said.one, "", "", "", said.last], shares.map((t) => densityTone(k, o, t)), tg, "bar", (i) => ({ kind: "size", n: shares[i] }));
        }
        // (a legend's row holds it, when cells have no value of the legend to say)
        if (!(zonedScale && k.pass === "chart") && showLegend && (several || !withLegend) && scaleAt > 0) {
            const own = Object.assign({}, tg, { set: Object.assign({}, tg.set, { size: k.tick }) });
            densityScale(p, k, several ? { densityColor: otherInk(k) } : o, said, scaleAt, h - PAD - 5 - bottom, x1 + PAD, own);
        }
        if (withLegend && scaled) {
            densityScale(p, k, o, said, PAD, (legendTop ? PAD + 4 : legendFoot(k, tg, h)) + 5 + Math.max(tg.set.size - k.name, 0) / 2, w, tg);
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
        if (sized || useDensity) {
            order.sort((a, b) => radius[b] - radius[a] || a - b);
        }
        const edgeSet = optColor(o, "markerBorderColor", "");
        // (the edge of each fill, mixed once)
        const edges: { [fill: string]: string } = {};
        const edgeOf = (c: string) => edgeSet || edges[c] || (edges[c] = mix(c, "#000000", 0.3));
        for (const i of order) {
            const q = pts[i];
            // a colour from a measure on the point's row, else its group's
            const fx = rowColorIn(input ? input.fills : undefined, "markers.color", q.row);
            const zone = zones === null ? -1 : zones.zone(q.x, q.y);
            const c = zones !== null && zones.points ? zones.zones[zone].color : fx !== null ? fx : colors[q.g];
            const m = marked(circle(sx(q.x), sy(q.y), radius[i], c, fill ? fillOpacity : 0), "dot");
            let edge = border ? edgeOf(c) : "";
            // (an edge the reader chose stays theirs)
            if (zones !== null && (!border || edgeSet === "")) {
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
        stripMarks(p, k, o, marginals, pts, xd, yd, across, up, sx, sy, x0, x1, y0, y1);
    }
    // the least-squares line of what the axes show, and where a place of it stands
    // (one for each group of the legend but Other, when asked)
    const byGroup = trend && optBool(o, "trendGroups", false) && groups.length > 1;
    const fitted = trend && !byGroup ? fitOf(pts, across, up) : null;
    const evenly = (x: number, y: number) => [across.placeEven(x, xd, x0, x1), up.placeEven(y, yd, y1, y0)];
    const groupLines = !byGroup ? [] : groups.map((_, g) => ({ g, ends: other(g) ? null : groupLine(pts.filter((q) => q.g === g), xd, yd, across, up) })).filter((l) => l.ends !== null);
    // what a word keeps clear of: the points (or the cells) and the trend's line
    const clear = new Clear();
    if (quadrants || trend || zones !== null) {
        pts.forEach((q, i) => {
            // (a cell's middle may be as far as its radius from a point in it)
            const r = useDensity && radius[i] === 0 ? 2 * hexSize : radius[i] + 1;
            clear.mark([sx(q.x) - r, sy(q.y) - r, sx(q.x) + r, sy(q.y) + r]);
        });
        groupLines.forEach((l, i) => clear.line(i, (l.ends as number[][]).map((q) => evenly(q[0], q[1]))));
        if (fitted !== null) {
            clear.line(0, [xd.lo, xd.hi].map((x) => evenly(across.even(x), fitted.a + fitted.b * across.even(x))));
        }
    }
    // the quadrants' names keep their place: no label lies over them
    const held = zones !== null ? zones.written(p, k, boxes, clear, parts) : quadrants ? quadrantNames(p, k, o, pts, qx, qy, across.back, up.back, sx, sy, x0, x1, y0, y1, lang, clear, row ? namesAt : null, asked) : [];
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
    for (const l of groupLines) {
        const [a, b] = (l.ends as number[][]).map((q) => evenly(q[0], q[1]));
        p.push(inked(line(a[0], a[1], b[0], b[1], colors[l.g], 2), "dash", l.g));
    }
    if (trend && !byGroup) {
        r2box = trendMarks(p, k, o, fitted, xd, yd, across, up, evenly, x0, x1, y0, y1, tags.map((t) => t.box).concat(held), clear, lang);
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

/** What the cells drawn are coloured by: the points of the fullest, or the least and the greatest of the averages of a measure. */
interface Filled {
    most: number;
    span: [number, number] | null;
}

/** The scale of the cells: its title, its two ends, and where its first tone stands. */
interface Said {
    title: string;
    one: string;
    last: string;
    low: number;
}

function scaleSaid(input: any, f: Filled, lang: string): Said {
    if (f.span === null) {
        const whole = (n: number) => localNum(fmtFixed(n, 0), lang);
        return { title: word(lang, "Points"), one: whole(1), last: whole(f.most), low: Math.sqrt(1 / Math.max(f.most, 1)) };
    }
    const unit = unitIn(input, COLOR);
    return { title: word(lang, "Average of {0}", nameOf(input, COLOR)), one: unit.short(f.span[0]), last: unit.short(f.span[1]), low: 0 };
}

/** Where a cell of `n` points stands between the palest tone and the strongest; null: it has no average (`v`). */
function shareOf(f: Filled, n: number, v: number | null): number | null {
    if (f.span === null) {
        return Math.sqrt(n / f.most);
    }
    return v === null ? null : f.span[1] > f.span[0] ? (v - f.span[0]) / (f.span[1] - f.span[0]) : 1;
}

/** The five tones of the density cells, from the first number of `said` to the last, from `x` on. */
function densityScale(p: Prim[], k: Look, o: any, { title, one, last, low }: Said, from: number, cy: number, w: number, t: TextOpts): void {
    const size = t.set.size;
    const tile = 20;
    const a = from + est(title, size) + 10;
    const b = est(one, size) + 5;
    if (a + b + 5 * tile + 5 + est(last, size) > w - PAD) {
        return;
    }
    const say = (x: number, s: string, weight: number) => p.push(dressed(textW(x, cy, s, size, k.label, "start", 0, weight), t));
    say(from, title, 600);
    say(a, one, 400);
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
function quadrantNames(p: Prim[], k: Look, o: any, pts: Pt[], qx: number, qy: number, backX: boolean, backY: boolean, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number, lang: string, clear: Clear, over: number | null, asked: { full: boolean }): number[][] {
    const held: number[][] = [];
    if (y1 - y0 < 60 || x1 - x0 < 160) {
        return held;
    }
    // top right, top left, bottom left, bottom right
    const n = [0, 0, 0, 0];
    for (const q of pts) {
        // (a corner of the plot has the points that are there, whichever way the axes go)
        const right = q.x >= qx !== backX;
        const up = q.y >= qy !== backY;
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

/** Draws the cells, each of the colour of the legend's value of most of its points (`inks`, null: of one colour); returns what they are coloured by, and the points far from the others, which it does not draw. */
function densityCells(out: Out, k: Look, o: any, pts: Pt[], inks: string[] | null, names: string[], r: number, sx: (v: number) => number, sy: (v: number) => number, x0: number, y0: number, zones: Bands | null): Filled & { alone: number[] } {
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
    const averages = cells.map((c) => {
        const l = c.points.map((i) => pts[i].color).filter((v): v is number => v !== null);
        return l.length > 0 ? l.reduce((a, v) => a + v, 0) / l.length : null;
    });
    const known = averages.filter((v): v is number => v !== null);
    const filled: Filled = { most, span: known.length > 0 ? known.reduce<[number, number]>((a, v) => [Math.min(a[0], v), Math.max(a[1], v)], [Infinity, -Infinity]) : null };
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
        const value = averages[b];
        const stands = shareOf(filled, c.n, value);
        const share = stands === null ? 0 : stands;
        const hit: any = { row: c.rows[0], prim: p.length, cell: b, n: c.n, rows: c.rows };
        const ends = (v: (q: Pt) => number) => c.points.reduce((e, i) => [Math.min(e[0], v(pts[i])), Math.max(e[1], v(pts[i]))], [Infinity, -Infinity]);
        hit.x = ends((q) => q.x);
        hit.y = ends((q) => q.y);
        if (value !== null) {
            hit.value = value;
        }
        let tone = stands === null ? k.empty : densityTone(k, o, share);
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
    return Object.assign({ alone }, filled);
}

function stripMarks(p: Prim[], k: Look, o: any, mode: string, pts: Pt[], xd: Domain, yd: Domain, across: Scale, up: Scale, sx: (v: number) => number, sy: (v: number) => number, x0: number, x1: number, y0: number, y1: number): void {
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
            cx[binOf(q.x, xd, across)]++;
            cy[binOf(q.y, yd, up)]++;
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
    const fx = fiveOf(xs.map((v) => across.even(v))).map((v) => across.real(v));
    const fy = fiveOf(ys.map((v) => up.even(v))).map((v) => up.real(v));
    // along x, over the plot
    const cy = y0 - STRIP / 2;
    p.push(line(sx(fx[0]), cy, sx(fx[1]), cy, whisker, 1));
    p.push(line(sx(fx[3]), cy, sx(fx[4]), cy, whisker, 1));
    p.push(line(sx(fx[0]), cy - 4, sx(fx[0]), cy + 4, whisker, 1));
    p.push(line(sx(fx[4]), cy - 4, sx(fx[4]), cy + 4, whisker, 1));
    p.push(boxed(k, Math.min(sx(fx[1]), sx(fx[3])), cy - 7, Math.abs(sx(fx[3]) - sx(fx[1])), 14, ink));
    p.push(line(sx(fx[2]), cy - 7, sx(fx[2]), cy + 7, ink, 2));
    // along y, beside the plot
    const cx = x1 + STRIP / 2;
    p.push(line(cx, sy(fy[0]), cx, sy(fy[1]), whisker, 1));
    p.push(line(cx, sy(fy[3]), cx, sy(fy[4]), whisker, 1));
    p.push(line(cx - 4, sy(fy[0]), cx + 4, sy(fy[0]), whisker, 1));
    p.push(line(cx - 4, sy(fy[4]), cx + 4, sy(fy[4]), whisker, 1));
    p.push(boxed(k, cx - 7, Math.min(sy(fy[1]), sy(fy[3])), 14, Math.abs(sy(fy[1]) - sy(fy[3])), ink));
    p.push(line(cx - 7, sy(fy[2]), cx + 7, sy(fy[2]), ink, 2));
}

/** A least-squares line in what the axes are even in: its height at 0, its slope and its R². */
interface Fitted {
    a: number;
    b: number;
    r2: number;
}

/** The least-squares line of what the axes show of `pts` (null: none): a straight one on a logarithmic axis too. */
function fitOf(pts: Pt[], across: Scale, up: Scale): Fitted | null {
    const at = pts.map((q) => [across.even(q.x), up.even(q.y)]);
    const mx = at.reduce((a, q) => a + q[0], 0) / Math.max(at.length, 1);
    const my = at.reduce((a, q) => a + q[1], 0) / Math.max(at.length, 1);
    let [sxx, sxy, syy] = [0, 0, 0];
    for (const [x, y] of at) {
        sxx += (x - mx) * (x - mx);
        sxy += (x - mx) * (y - my);
        syy += (y - my) * (y - my);
    }
    return at.length >= 2 && sxx > 0 ? { a: my - (sxy / sxx) * mx, b: sxy / sxx, r2: syy > 0 ? (sxy * sxy) / (sxx * syy) : 1 } : null;
}

/** The ends of a group's least-squares line, in what the axes are even in, between its first point and its last, inside the plot; null without one. */
function groupLine(pts: Pt[], xd: Domain, yd: Domain, across: Scale, up: Scale): number[][] | null {
    const at = pts.map((q) => [across.even(q.x), up.even(q.y)]);
    const mx = at.reduce((a, q) => a + q[0], 0) / Math.max(at.length, 1);
    const my = at.reduce((a, q) => a + q[1], 0) / Math.max(at.length, 1);
    const sxx = at.reduce((a, q) => a + (q[0] - mx) * (q[0] - mx), 0);
    const sxy = at.reduce((a, q) => a + (q[0] - mx) * (q[1] - my), 0);
    if (at.length < 2 || !(sxx > 0)) {
        return null;
    }
    const slope = sxy / sxx;
    const y = (x: number) => my + slope * (x - mx);
    let a = Math.max(at.reduce((m, q) => Math.min(m, q[0]), Infinity), across.even(xd.lo));
    let b = Math.min(at.reduce((m, q) => Math.max(m, q[0]), -Infinity), across.even(xd.hi));
    if (slope !== 0) {
        // where the line meets the foot and the top of the plot
        const [p, q] = [yd.lo, yd.hi].map((v) => mx + (up.even(v) - my) / slope);
        a = Math.max(a, Math.min(p, q));
        b = Math.min(b, Math.max(p, q));
    }
    return a < b ? [[a, y(a)], [b, y(b)]] : null;
}

/** The least-squares line and its R² text, placed clear of the boxes `avoid`, and of the points and the line (`clear`), where it can; returns the text's box (null: no line). */
function trendMarks(p: Prim[], k: Look, o: any, fitted: Fitted | null, xd: Domain, yd: Domain, across: Scale, up: Scale, evenly: (x: number, y: number) => number[], x0: number, x1: number, y0: number, y1: number, avoid: number[][], clear: Clear, lang: string): number[] | null {
    if (fitted === null) {
        return null;
    }
    const { a, b } = fitted;
    const xa = across.even(xd.lo);
    const xb = across.even(xd.hi);
    const ya = a + b * xa;
    const dyv = a + b * xb - ya;
    let t0 = 0;
    let t1 = 1;
    if (dyv !== 0) {
        const tl = (up.even(yd.lo) - ya) / dyv;
        const th = (up.even(yd.hi) - ya) / dyv;
        t0 = Math.max(t0, Math.min(tl, th));
        t1 = Math.min(t1, Math.max(tl, th));
    }
    if (!(t0 < t1)) {
        return null;
    }
    // (from the left, whichever way the axis goes)
    const [[ax, ay], [bx, by]] = (across.back ? [t1, t0] : [t0, t1]).map((t) => evenly(xa + (xb - xa) * t, ya + dyv * t));
    const ink = optColor(o, "trendColor", k.label);
    p.push(line(ax, ay, bx, by, ink, 1.5));
    const s = `R² = ${localNum(fmtFixed(fitted.r2, 2), lang)}`;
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
