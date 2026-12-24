// BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko"): 100 % stacked columns whose width is
// each category's share of the total, so every segment's area is its share of the whole. The
// TypeScript twin of crates/render/src/chart_pack/mekko.rs.
"use strict";

import { Out, PAD, axisInk, cellLabel, cellNum, cellText, dressed, est, fit, fmtFixed, gridLine, highlighted, hlNum, langOf, legend, legendExtra, line, lookOfInput, namesOf, pctLabel, optBool, optColor, optEnum, optNum, optionsOf, outlined, plotBack, rowsOf, shownOr, text, textIn, titleAbove, titleBelow, titleRow } from "./kit";
import { color, dim, minimal, onColor, part, pushCard, textW, tile, valueWeight } from "./runtime/style";
import { inked } from "./runtime/contrast";
import { rowColorIn } from "./runtime/fills";

export const MAX_ROWS = 3000;
export const MAX_CATEGORIES = 50;
export const MAX_SERIES = 20;
/** Series with a colour option (`color1` … `color20`): every series drawn. */
export const SERIES_COLORS = MAX_SERIES;

/** Lays out `{rows: [[category, series, value]], options}` in a `w`×`h` visual. */
export function layoutMekko(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const lang = langOf(input);
    const k = lookOfInput(input);
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label);
    const tg = textIn(input, "legend", k.name, k.label);
    const tx = textIn(input, "x", k.tick, k.text);
    const ty = textIn(input, "y", k.tick, k.text);
    const showLabels = shownOr(tl, optBool(o, "showLabels", true));
    const showLegend = shownOr(tg, optBool(o, "showLegend", true));
    const legendTop = optEnum(o, "legendPosition", ["Top", "Bottom"], "Top") === "Top";
    // the axis titles, drawn when their card's Title switch is on: the fields' names
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const xTitle = shownOr(txt, false) ? namesOf(input, [0]) : "";
    const yTitle = shownOr(tyt, false) ? namesOf(input, [2]) : "";
    const showX = shownOr(tx, true);
    const showY = shownOr(ty, true);
    const size = tl.set.size;
    // the labels' decimals (a share in percent)
    const dec = tl.decimals !== null ? tl.decimals : 0;
    const sortColumns = optBool(o, "sortColumns", false);
    const widthAxis = optBool(o, "widthAxis", false);
    const out: Out = { prims: [], hits: [] };
    const cats: string[] = [];
    const series: string[] = [];
    const catIx = new Map<string, number>();
    const serIx = new Map<string, number>();
    // value and first row by category, then series
    const cell: number[][] = [];
    const first: number[][] = [];
    // highlighted: the highlighted part of each segment (undefined: none of its rows is)
    const lit = highlighted(input);
    const hcell: number[][] = [];
    const rows = rowsOf(input, MAX_ROWS);
    for (let i = 0; i < rows.length; i++) {
        const c = cellText(rows[i][0]);
        const s = cellText(rows[i][1]);
        let ci = catIx.get(c);
        if (ci === undefined) {
            if (cats.length >= MAX_CATEGORIES) {
                continue;
            }
            ci = cats.length;
            catIx.set(c, ci);
            cats.push(cellLabel(input, 0, rows[i][0]));
            cell.push([]);
            first.push([]);
            hcell.push([]);
        }
        let si = serIx.get(s);
        if (si === undefined) {
            if (series.length >= MAX_SERIES) {
                continue;
            }
            si = series.length;
            serIx.set(s, si);
            series.push(cellLabel(input, 1, rows[i][1]));
        }
        const v = cellNum(rows[i][2]);
        if (first[ci][si] === undefined) {
            first[ci][si] = i;
            cell[ci][si] = 0;
        }
        if (v !== null && v > 0) {
            cell[ci][si] += v;
        }
        const hv = hlNum(input, i);
        if (hv !== null && hv > 0) {
            hcell[ci][si] = (hcell[ci][si] === undefined ? 0 : hcell[ci][si]) + hv;
        }
    }
    if (cats.length === 0) {
        return out;
    }
    const p = out.prims;
    // a series takes the look's palette colour (the theme's or BIcraft's), or its colour option
    // when one is set
    // over them, the default colour when set
    const colors = series.map((s, i) => {
        const base = optColor(o, "segmentFill", color(k, i));
        return i < SERIES_COLORS ? optColor(o, "color" + (i + 1), base) : base;
    });
    const fills = input ? input.fills : undefined;
    pushCard(p, k, w, h);
    // Modern and Bold part the columns and the segments with a surface gap
    const gap = minimal(k) ? 0 : 2;
    const withLegend = showLegend && !(series.length === 1 && series[0] === "");
    // the legend's row: at the top, or at the bottom under the category names
    const legendRow = withLegend ? 20 + legendExtra(k, tg) : 0;
    if (withLegend && legendTop) {
        legend(out, input, k, series, colors, PAD, PAD + 4, w - PAD, tg, "hatch");
    }
    const x0 = PAD + (showY ? Math.max(36, est(pctLabel(100, 0, lang), ty.set.size) + 6) : 6);
    const x1 = w - PAD;
    const above = titleAbove(p, k, yTitle, tyt, withLegend && legendTop ? PAD + legendRow : PAD, w);
    const y0 = (withLegend && legendTop ? PAD + legendRow + 4 : PAD + 6) + above + (widthAxis ? 14 : 0);
    const foot = h - PAD - (legendTop ? 0 : legendRow);
    const y1 = foot - (showX ? 18 + Math.max(tx.set.size - k.tick, 0) : 4) - titleRow(k, xTitle, txt);
    if (withLegend && !legendTop) {
        legend(out, input, k, series, colors, PAD, h - PAD - legendRow + 4, w - PAD, tg, "hatch");
    }
    const pw = x1 - x0;
    const ph = y1 - y0;
    if (pw < 8 || ph < 8) {
        return out;
    }
    plotBack(p, o, x0, y0, pw, ph);
    const axis = axisInk(o, k);
    for (const t of [0, 25, 50, 75, 100]) {
        const y = y1 - (ph * t) / 100;
        gridLine(p, o, k, x0, y, x1, y);
        if (showY) {
            p.push(dressed(text(x0 - 4, y, pctLabel(t, 0, lang), ty.set.size, k.text, "end"), ty));
        }
    }
    if (widthAxis) {
        // the columns' widths: shares of the grand total along the top
        for (const t of [0, 25, 50, 75, 100]) {
            const x = x0 + (pw * t) / 100;
            p.push(line(x, y0 - 3, x, y0, axis, 1));
            p.push(text(x, y0 - 9, pctLabel(t, 0, lang), k.tick - 1, k.text, t === 0 ? "start" : t === 100 ? "end" : "middle"));
        }
    }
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
                out.hits.push({ row: first[ci][si], prim: p.length, category: ci, series: si, share });
                // the gap under every segment but the lowest, when the segment keeps 2 px
                const g = !lowest && sh - gap >= 2 ? gap : 0;
                // a colour from a measure on the segment's first row, else its series'
                const fx = rowColorIn(fills, "colors.default", first[ci][si]);
                const ink = fx !== null ? fx : colors[si];
                const seg = outlined(tile(k, x, base - sh, inner, sh - g, ink, 3, true), o, k);
                const top = seg.grad ? seg.grad : ink;
                p.push(lit ? inked(dim(seg), "empty") : inked(seg, "hatch", si));
                // its highlighted part from its foot, over the dimmed segment
                const hv = lit ? part(v, hcell[ci][si] === undefined ? null : hcell[ci][si]) : null;
                if (hv !== null) {
                    const hp = ((sh - g) * hv) / v;
                    out.hits.push({ row: first[ci][si], prim: p.length, category: ci, series: si, share });
                    p.push(inked(tile(k, x, base - g - hp, inner, hp, ink, 3, true), "hatch", si));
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
            const name = showX ? fit(cats[ci], tx.set.size, cw - 2) : "";
            if (name !== "") {
                p.push(dressed(text(x + cw / 2, y1 + 9 + (tx.set.size - k.tick) / 2, name, tx.set.size, k.text, "middle"), tx));
            }
            x += cw;
        }
    }
    p.push(line(x0, y1, x1, y1, axis, 1));
    titleBelow(p, k, xTitle, txt, x0, x1, foot);
    return out;
}
