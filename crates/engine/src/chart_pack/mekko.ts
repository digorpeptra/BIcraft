// BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko"): 100 % stacked columns whose width is
// each category's share of the total, so every segment's area is its share of the whole. The
// TypeScript twin of crates/render/src/chart_pack/mekko.rs.
"use strict";

import { Out, PAD, axisInk, cellLabel, cellNum, cellText, dressed, est, fmtFixed, gridLine, highlighted, hlNum, langOf, legend, legendAside, legendFoot, legendRow, legendPlace, legendTitle, line, lookOfInput, namesOf, pctLabel, optBool, optColor, optEnum, optNum, optionsOf, otherInk, outlined, placesOf, plotBack, rowsOf, shownOr, text, textIn, titleAbove, titleBelow, titleRow } from "./kit";
import { color, dim, ledBy, minimal, onColor, part, pushCard, textW, tile, valueWeight } from "./runtime/style";
import { marked } from "./runtime/marks";
import { namedInks } from "./runtime/named";
import { inked } from "./runtime/contrast";
import { rowColorIn } from "./runtime/fills";
import { Cut, MAX_ROWS, cut, nothing, sums } from "./runtime/cuts";
import { wrapped } from "./runtime/clear";
import { every, titled } from "./runtime/room";
import { word } from "./runtime/strings";

/** Most columns, and most series; past them the last one, Other, adds up the rest, so that every share is of all the data. */
export const MAX_CATEGORIES = 50;
export const MAX_SERIES = 20;
/** Series with a colour option (`color1` … `color20`): every series drawn. */
export const SERIES_COLORS = MAX_SERIES;

/** Lays out `{rows: [[category, series, value]], options}` in a `w`×`h` visual. */
export function layoutMekko(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const lang = langOf(input);
    let k = lookOfInput(input);
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label);
    const tg = textIn(input, "legend", k.name, k.label);
    const tx = textIn(input, "x", k.tick, k.text);
    const ty = textIn(input, "y", k.tick, k.text);
    const showLabels = shownOr(tl, optBool(o, "showLabels", true));
    const showLegend = shownOr(tg, optBool(o, "showLegend", true));
    const place = legendPlace(input, "Top", w, h);
    const legendTop = place !== "Bottom";
    const lgTitle = legendTitle(input, 1);
    // the axis titles, drawn when their card's Title switch is on: the fields' names
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const xTitle = shownOr(txt, false) && titled(h) ? namesOf(input, [0]) : "";
    const yTitle = shownOr(tyt, false) && titled(h) ? namesOf(input, [2]) : "";
    const showX = shownOr(tx, true);
    const showY = shownOr(ty, true);
    const size = tl.set.size;
    // the labels' decimals (a share in percent)
    const dec = tl.decimals !== null ? tl.decimals : 0;
    const sortColumns = optBool(o, "sortColumns", false);
    const widthAxis = optBool(o, "widthAxis", false);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    const cats: string[] = [];
    const series: string[] = [];
    // value and first row by category, then series
    const cell: number[][] = [];
    const first: number[][] = [];
    // highlighted: the highlighted part of each segment (undefined: none of its rows is)
    const lit = highlighted(input);
    const hcell: number[][] = [];
    // the values below zero, and whether there is a value
    let negative = 0;
    let any = false;
    const rows = rowsOf(input, MAX_ROWS);
    const catAt = placesOf(rows.map((r) => cellText(r[0])), MAX_CATEGORIES);
    const serAt = placesOf(rows.map((r) => cellText(r[1])), MAX_SERIES);
    const other = (more: number, i: number, most: number) => more > 0 && i + 1 === most;
    const otherName = word(lang, "Other");
    cut(cuts, "Categories grouped as Other: {0}", catAt.more);
    cut(cuts, "Series grouped as Other: {0}", serAt.more);
    for (let i = 0; i < rows.length; i++) {
        const ci = catAt.at.get(cellText(rows[i][0])) as number;
        const si = serAt.at.get(cellText(rows[i][1])) as number;
        if (ci === cats.length) {
            cats.push(other(catAt.more, ci, MAX_CATEGORIES) ? otherName : cellLabel(input, 0, rows[i][0]));
            cell.push([]);
            first.push([]);
            hcell.push([]);
        }
        if (si === series.length) {
            series.push(other(serAt.more, si, MAX_SERIES) ? otherName : cellLabel(input, 1, rows[i][1]));
        }
        const v = cellNum(rows[i][2]);
        if (first[ci][si] === undefined) {
            first[ci][si] = i;
            cell[ci][si] = 0;
        }
        if (v !== null) {
            any = true;
            if (v > 0) {
                cell[ci][si] += v;
            } else if (v < 0) {
                negative++;
            }
        }
        const hv = hlNum(input, i);
        if (hv !== null && hv > 0) {
            hcell[ci][si] = (hcell[ci][si] === undefined ? 0 : hcell[ci][si]) + hv;
        }
    }
    cut(cuts, "Negative values not drawn: {0}", negative);
    sums(cuts, input, rows.length > 1);
    if (!cell.some((c) => c.some((v) => v > 0))) {
        nothing(cuts, any);
        return out;
    }
    const p = out.prims;
    k = ledBy(k, series);
    const byName = namedInks(k);
    // a series takes the look's palette colour (the theme's or BIcraft's), or its colour option
    // when one is set
    // over them, the default colour when set
    const colors = series.map((s, i) => {
        if (other(serAt.more, i, MAX_SERIES)) {
            return otherInk(k);
        }
        const base = optColor(o, "segmentFill", color(k, i));
        return byName(s, i < SERIES_COLORS ? optColor(o, "color" + (i + 1), base) : base);
    });
    const fills = input ? input.fills : undefined;
    pushCard(p, k, w, h);
    // Modern and Bold part the columns and the segments with a surface gap
    const gap = minimal(k) ? 0 : 2;
    const named = showLegend && place !== "" && !(series.length === 1 && series[0] === "");
    // the legend at the left or right takes its column from the plot
    const side = named ? legendAside(out, input, k, place, lgTitle, series, colors, w, h, tg, "hatch") : 0;
    w -= side;
    const withLegend = named && side === 0;
    // the legend's row: at the top, or at the bottom under the category names
    const rowH = withLegend ? legendRow(k, tg) : 0;
    if (withLegend && legendTop) {
        legend(out, input, k, lgTitle, series, colors, PAD, PAD + 4, w - PAD, tg, "hatch");
    }
    const x0 = PAD + (showY ? Math.max(36, est(pctLabel(100, 0, lang), ty.set.size) + 6) : 6);
    const x1 = w - PAD;
    const above = titleAbove(p, k, yTitle, tyt, withLegend && legendTop ? PAD + rowH : PAD, w);
    const y0 = (withLegend && legendTop ? PAD + rowH + 4 : PAD + 6) + above + (widthAxis ? 14 : 0);
    const totals = cats.map((c, ci) => {
        let t = 0;
        for (let si = 0; si < series.length; si++) {
            const v = cell[ci][si];
            t += v === undefined ? 0 : v;
        }
        return t;
    });
    let grand = 0;
    for (const t of totals) {
        grand += t;
    }
    // a name wider than its column is written on two lines when more of it is read so
    const nameOf = (name: string, cw: number, most: number) => wrapped(name, tx.set.size, cw - 2, most);
    const two = showX && titled(h) && cats.some((name, ci) => totals[ci] > 0 && nameOf(name, ((x1 - x0) * totals[ci]) / grand, 2).length > 1);
    const foot = h - PAD - (legendTop ? 0 : rowH);
    const y1 = foot - (showX ? 18 + Math.max(tx.set.size - k.tick, 0) + (two ? tx.set.size + 2 : 0) : 4) - titleRow(k, xTitle, txt);
    if (withLegend && !legendTop) {
        legend(out, input, k, lgTitle, series, colors, PAD, legendFoot(k, tg, h), w - PAD, tg, "hatch");
    }
    const pw = x1 - x0;
    const ph = y1 - y0;
    if (pw < 8 || ph < 8) {
        return out;
    }
    out.chart = [x0, y0, pw, ph];
    plotBack(p, o, x0, y0, pw, ph);
    const axis = axisInk(o, k);
    const step = every(5, ph / 4, ty.set.size + 1);
    for (const t of [0, 25, 50, 75, 100]) {
        const y = y1 - (ph * t) / 100;
        gridLine(p, o, k, x0, y, x1, y);
        if (showY && (t / 25) % step === 0) {
            p.push(dressed(text(x0 - 4, y, pctLabel(t, 0, lang), ty.set.size, k.text, "end"), ty));
        }
    }
    if (widthAxis) {
        // the columns' widths: shares of the grand total along the top
        const apart = every(5, pw / 4, est(pctLabel(100, 0, lang), k.tick) + 6);
        for (const t of [0, 25, 50, 75, 100]) {
            const x = x0 + (pw * t) / 100;
            p.push(line(x, y0 - 3, x, y0, axis, 1));
            if ((t / 25) % apart !== 0) {
                continue;
            }
            p.push(text(x, y0 - 9, pctLabel(t, 0, lang), k.tick - 1, k.text, t === 0 ? "start" : t === 100 ? "end" : "middle"));
        }
    }
    // the columns in row order, or widest first (ties in row order)
    const order = cats.map((c, ci) => ci);
    if (sortColumns) {
        order.sort((a, b) => totals[b] - totals[a] || a - b);
    }
    if (grand > 0) {
        let x = x0;
        for (const ci of order) {
            const total = totals[ci];
            if (!(total > 0)) {
                continue;
            }
            const cw = (pw * total) / grand;
            const inner = gap > 0 && cw >= 6 ? cw - gap : cw >= 3 ? cw - 1 : cw;
            let base = y1;
            let lowest = true;
            for (let si = 0; si < series.length; si++) {
                const v = cell[ci][si];
                if (v === undefined || !(v > 0)) {
                    continue;
                }
                const share = v / total;
                const sh = ph * share;
                // a segment of Other stands for several categories or series: it has no row
                const grouped = other(catAt.more, ci, MAX_CATEGORIES) || other(serAt.more, si, MAX_SERIES);
                const row = grouped ? -1 : first[ci][si];
                const more = grouped ? { other: true, categoryLabel: cats[ci], seriesLabel: series[si], value: v } : {};
                out.hits.push(Object.assign({ row, prim: p.length, category: ci, series: si, share }, more));
                // the gap under every segment but the lowest, when the segment keeps 2 px
                const g = !lowest && sh - gap >= 2 ? gap : 0;
                // a colour from a measure on the segment's first row, else its series'
                const fx = rowColorIn(fills, "colors.default", row);
                const ink = fx !== null ? fx : colors[si];
                const seg = outlined(marked(tile(k, x, base - sh, inner, sh - g, ink, 0, true), "tile"), o, k);
                const top = seg.grad ? seg.grad : ink;
                p.push(lit ? inked(dim(seg), "empty") : inked(seg, "hatch", si));
                // its highlighted part from its foot, over the dimmed segment
                const hv = lit ? part(v, hcell[ci][si] === undefined ? null : hcell[ci][si]) : null;
                if (hv !== null) {
                    const hp = ((sh - g) * hv) / v;
                    out.hits.push(Object.assign({ row, prim: p.length, category: ci, series: si, share }, more));
                    p.push(inked(marked(tile(k, x, base - g - hp, inner, hp, ink, 0, true), "tile"), "hatch", si));
                }
                if (showLabels) {
                    const label = pctLabel(share * 100, dec, lang);
                    if (est(label, size) + 4 <= inner && sh >= size + 4) {
                        p.push(dressed(textW(x + inner / 2, base - (sh + g) / 2, label, size, onColor(k, top, ink), "middle", 0, valueWeight(k)), tl));
                    }
                }
                base -= sh;
                lowest = false;
            }
            const mid = x + cw / 2;
            (showX ? nameOf(cats[ci], cw, two ? 2 : 1) : []).forEach((l, n) => {
                p.push(dressed(text(mid, y1 + 9 + (tx.set.size - k.tick) / 2 + n * (tx.set.size + 2), l, tx.set.size, k.text, "middle"), tx));
            });
            x += cw;
        }
    }
    p.push(line(x0, y1, x1, y1, axis, 1));
    titleBelow(p, k, xTitle, txt, x0, x1, foot);
    return out;
}
