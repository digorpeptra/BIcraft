// BIcraft Matrix (docs/formats/table-pack.md "Matrix"): row and column members with their values
// where they meet. The rows' names stand in one column, each level further in, a member's
// subtotal on its own row; column members stand over their columns, the grand total at the foot.
// Headers and the grand total stay in place while the rows scroll down and the columns sideways,
// by whole rows and columns. The TypeScript twin of crates/render/src/chart_pack/matrix.rs.
"use strict";

import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { GRID_STYLES, PAD, dressed, est, fit, gridLine, line, lookOfInput, optBool, optColor, optEnum, optNum, optionsOf, r2, rect, shownOr, styledLine, textIn } from "./kit";
import { TextOpts } from "./spec";
import { mix, pushCard, textW } from "./runtime/style";
import { BAR, Drawn, anchored, firstOf, heading, lineOf, namesIn, optsOf, scrollBar, valueText, whole, zone } from "./parts";

/** Most rows, columns, levels and values read. */
export const MAX_COLS = 1000;
export const MAX_LEVELS = 8;
export const MAX_VALUES = 32;
/** The rows whose texts give the automatic widths, and most cells read for them. */
const MEASURED = 200;
const MEASURED_CELLS = 5000;
/** A level's step, and the room of a row's expand button. */
const STEP = 14;
const BUTTON = 16;
/** The narrowest and widest automatic column. */
const COL_MIN = 44;
const COL_MAX = 220;
/** Where a header or a value stands in its column. */
const ALIGNS = ["auto", "start", "center", "end"];

/** A column: its members' names from the top level (a total's last is its name), each one's own number, and its value's index. */
interface Col {
    path: string[];
    ids: number[];
    v: number;
}

interface Row {
    depth: number;
    label: string;
    /** Whether its members show: "open", "closed", or "" when it has none. */
    state: string;
    total: boolean;
    cells: any[];
    /** The cells' own format strings, where they are not their column's. */
    formats: any[];
}

function colOf(c: any): Col {
    const path: any[] = c && Array.isArray(c.path) ? c.path : [];
    const ids: any[] = c && Array.isArray(c.ids) ? c.ids : [];
    return { path: path.slice(0, MAX_LEVELS).map((s) => lineOf(s, 200)), ids: path.slice(0, MAX_LEVELS).map((_, i) => whole(ids[i], 1e9, 0)), v: whole(c ? c.v : 0, MAX_VALUES, 0) };
}

function rowOf(r: any): Row {
    const s = r ? r.state : "";
    return { depth: whole(r ? r.depth : 0, MAX_LEVELS, 0), label: lineOf(r ? r.label : "", 200), state: s === "open" || s === "closed" ? s : "", total: !!r && r.total === true, cells: r && Array.isArray(r.cells) ? r.cells : [], formats: r && Array.isArray(r.formats) ? r.formats : [] };
}

/** Lays out `{body: [{depth, label, state, total, cells, formats?}…], cols: [{path, ids, v}…], names, formats, rowName, options, text, first, firstAcross}` in a `w`×`h` visual. */
export function layoutMatrix(input: any, w: number, h: number): Drawn {
    const cuts: Cut[] = [];
    const out: Drawn = { prims: [], hits: [], scroll: [], cuts };
    const body: any[] = input && Array.isArray(input.body) ? input.body : [];
    const cols: Col[] = (input && Array.isArray(input.cols) ? input.cols : []).slice(0, MAX_COLS).map(colOf);
    const n = Math.min(body.length, MAX_ROWS);
    cut(cuts, "Columns not drawn: {0}", whole(input ? input.colsLeft : 0, 1e9, 0));
    if (!(w >= 24 && h >= 24)) {
        return out;
    }
    if (n === 0) {
        nothing(cuts, false);
        return out;
    }
    const k = lookOfInput(input);
    const o = optionsOf(input);
    const names = namesIn(input, MAX_VALUES);
    pushCard(out.prims, k, w, h);
    const top = Math.max(heading(out, k, o, "start", w), PAD);
    const vt = textIn(input, "labels", k.name, k.label);
    const values = shownOr(vt, true);
    const ct = optsOf(o, "colHead", k.name, k.label);
    const rt = optsOf(o, "rowHead", k.name, k.label);
    const vs = vt.set.size;
    const cs = ct.set.size;
    const rs = rt.set.size;
    const x0 = PAD;
    const x1 = w - PAD;
    const y1 = h - PAD;
    const rowH = Math.max(vs, rs) + optNum(o, "rowPadding", 0, 40, 10);
    const headH = cs + 10;
    const levels = cols.reduce((a, c) => Math.max(a, c.path.length), 0);
    // the values' names have a row of their own when there are several, or no column members
    const named = names.length > 1 || levels === 0;
    const heads = levels + (named ? 1 : 0);
    const y0 = top + heads * headH;
    const pinned = n > 0 && !!body[n - 1] && body[n - 1].total === true;
    const m = pinned ? n - 1 : n;
    const cell = (r: Row, c: number) => {
        const v = r.cells[c];
        return !values || v === null || v === undefined ? "" : valueText(input, cols[c].v, v, vt, r.formats[c]);
    };
    const measured: Row[] = body.slice(0, Math.min(m, MEASURED, Math.max(Math.floor(MEASURED_CELLS / Math.max(cols.length, 1)), 8))).map(rowOf);
    if (pinned) {
        measured.push(rowOf(body[n - 1]));
    }
    const buttons = measured.some((r) => r.state !== "");
    // where a row's name starts
    const step = optNum(o, "rowIndent", 0, 60, STEP);
    const inset = (r: Row) => 4 + r.depth * step + (buttons ? BUTTON : 0);
    const rowName = lineOf(input.rowName, 200);
    const inner = x1 - x0;
    let hw = optNum(o, "rowHeadWidth", 0, 2000, 0);
    if (hw === 0) {
        hw = measured.reduce((a, r) => Math.max(a, inset(r) + est(r.label, rs) + 8), est(rowName, cs) + 12);
        hw = Math.min(Math.max(hw, 48), Math.max(inner * 0.45, 48));
    }
    hw = m + (pinned ? 1 : 0) > 0 ? Math.min(hw, inner - Math.min(COL_MIN, inner * 0.5)) : 0;
    const own = optNum(o, "columnWidth", 0, 2000, 0);
    const head = (c: Col) => (named ? names[c.v] || "" : c.path[c.path.length - 1] || "");
    const wide: number[] = cols.map((c, i) => (own > 0 ? Math.max(own, 8) : Math.min(Math.max(measured.reduce((a, r) => Math.max(a, est(cell(r, i), vs)), est(head(c), cs)) + 16, COL_MIN), COL_MAX)));
    const sum = wide.reduce((a, b) => a + b, 0);
    // the bars each take room the other then lacks
    let down = false;
    let across = false;
    let vis = 0;
    let room = 0;
    for (let pass = 0; pass < 3; pass++) {
        vis = Math.max(Math.floor((y1 - y0 - (pinned ? rowH : 0) - (across ? BAR : 0)) / rowH), 0);
        down = m > vis;
        room = inner - hw - (down ? BAR : 0);
        across = sum > room + 0.01;
    }
    if (!(room >= 8) || y0 + (vis === 0 && m > 0 ? 0 : 1) > y1) {
        return out;
    }
    // the last columns that fit whole end the view
    let last = cols.length;
    let used = 0;
    while (last > 0 && used + wide[last - 1] <= room + 0.01) {
        used += wide[last - 1];
        last--;
    }
    last = Math.min(last, Math.max(cols.length - 1, 0));
    const c0 = Math.min(whole(input.firstAcross, 1e9, 0), last);
    const xs: number[] = [];
    const ws: number[] = [];
    let x = x0 + hw;
    for (let c = c0; c < cols.length; c++) {
        const cw = c === c0 ? Math.min(wide[c], room) : wide[c];
        if (x + cw > x0 + hw + room + 0.01) {
            break;
        }
        xs.push(x);
        ws.push(cw);
        x += cw;
    }
    const right = Math.max(x, x0 + hw);
    const from = firstOf(whole(input.first, 1e9, 0), m, vis);
    const put = (p: any, t: TextOpts | null) => {
        out.prims.push(t ? dressed(p, t) : p);
        return out.prims.length - 1;
    };
    const back = (y: number, bh: number, fill: string, xa = x0, xb = right) => {
        const p = rect(xa, y, xb - xa, bh, fill, 1);
        p.role = "band";
        out.prims.push(p);
    };
    const soft = mix(k.surface, k.label, 0.06);
    const headAlign = optEnum(o, "colHeadAlign", ALIGNS, "auto");
    const valueAlign = optEnum(o, "valueAlign", ALIGNS, "auto");
    // the column headers: a member over all its columns in view
    back(top, y0 - top, optColor(o, "colHeadFill", soft));
    const corner = fit(rowName, cs, hw - 8);
    if (corner !== "") {
        put(textW(x0 + 4, y0 - headH / 2, corner, cs, k.label, "start", 0, 600), ct);
    }
    for (let l = 0; l < heads; l++) {
        const y = top + l * headH;
        for (let i = 0; i < xs.length; ) {
            const c = cols[c0 + i];
            const last1 = named && l === heads - 1;
            const same = (d: Col) => !last1 && l < d.path.length && l < c.path.length && d.ids.slice(0, l + 1).join() === c.ids.slice(0, l + 1).join();
            let j = i + 1;
            while (j < xs.length && same(cols[c0 + j])) {
                j++;
            }
            const xa = xs[i];
            const xb = xs[j - 1] + ws[j - 1];
            const label = last1 ? names[c.v] || "" : c.path[l] || "";
            const s = fit(label, cs, xb - xa - 12);
            if (label !== "") {
                const z = put(zone(xa, y, xb - xa, headH), null);
                const more: number[] = [];
                const [hx, ha] = anchored(headAlign !== "auto" ? headAlign : j - i > 1 ? "center" : "end", xa + 8, xb - 8);
                if (s !== "") {
                    more.push(put(textW(hx, y + headH / 2, s, cs, k.label, ha, 0, 600), ct));
                }
                out.hits.push({ row: -1, prim: z, with: more, part: "col", r: -1, c: c0 + i, level: l, label });
                if (l < heads - 1) {
                    put(line(xa + 4, y + headH, xb - 4, y + headH, k.grid, 1), null);
                }
            }
            i = j;
        }
    }
    put(line(x0, y0, right, y0, optColor(o, "axisColor", k.axis), 1), null);
    const bands = optBool(o, "bands", false);
    const bandFill = optColor(o, "bandColor", soft);
    const rowFill = optColor(o, "rowHeadFill", "");
    const valueFill = optColor(o, "valueFill", "");
    const totalInk = optColor(o, "totalColor", "");
    // a total's text in the totals' colour, when one is set
    const totalled = (p: any, t: TextOpts, total: boolean) => {
        const q = dressed(p, t);
        if (total && totalInk !== "") {
            q.fill = totalInk;
        }
        return q;
    };
    const drawRow = (r: Row, at: number, y: number) => {
        const strong = r.total || r.state === "open";
        if (r.total) {
            back(y, rowH, optColor(o, "totalFill", soft));
        } else {
            if (rowFill !== "" && hw > 0) {
                back(y, rowH, rowFill, x0, x0 + hw);
            }
            // a shaded row is one across, a colour of the values or of the row names its own part's
            const banded = bands && at % 2 === 1;
            const shade = banded ? bandFill : valueFill;
            if (shade !== "") {
                back(y, rowH, shade, banded && rowFill === "" ? x0 : x0 + hw);
            }
        }
        const cy = y + rowH / 2;
        if (hw > 0) {
            const z = put(zone(x0, y, hw, rowH), null);
            const more: number[] = [];
            const s = fit(r.label, rs, hw - inset(r) - 4);
            if (s !== "") {
                more.push(put(totalled(textW(x0 + inset(r), cy, s, rs, k.label, "start", 0, strong ? 600 : 400), rt, r.total), null));
            }
            out.hits.push({ row: at, prim: z, with: more, part: "row", r: at, c: -1, level: r.depth, state: r.state, label: r.label });
            const bx = x0 + 4 + r.depth * step;
            if (r.state !== "" && bx + BUTTON <= x0 + hw) {
                const b = put(zone(bx - 2, cy - BUTTON / 2, BUTTON, BUTTON), null);
                const pts = r.state === "open" ? [[2, -2], [6, 2], [10, -2]] : [[4, -4], [8, 0], [4, 4]];
                const mark = put({ t: "path", points: pts.map((q) => [r2(bx + q[0]), r2(cy + q[1])]), stroke: k.text, width: 1.6 }, null);
                out.hits.push({ row: at, prim: b, with: [mark], part: "toggle", r: at, c: -1, level: r.depth, state: r.state, label: r.label });
            }
        }
        for (let i = 0; i < xs.length; i++) {
            const s = fit(cell(r, c0 + i), vs, ws[i] - 12);
            if (s === "") {
                continue;
            }
            const z = put(zone(xs[i], y, ws[i], rowH), null);
            const summed = cols[c0 + i].ids.indexOf(TOTAL) >= 0;
            const [vx, va] = anchored(valueAlign === "auto" ? "end" : valueAlign, xs[i] + 8, xs[i] + ws[i] - 8);
            const t = put(totalled(textW(vx, cy, s, vs, k.label, va, 0, strong || summed ? 600 : 400), vt, r.total || summed), null);
            out.hits.push({ row: at, prim: z, with: [t], part: "cell", r: at, c: c0 + i });
        }
    };
    for (let i = from; i < Math.min(from + vis, m); i++) {
        const y = y0 + (i - from) * rowH;
        drawRow(rowOf(body[i]), i, y);
        gridLine(out.prims, o, k, x0, y + rowH, right, y + rowH);
    }
    const foot = y0 + Math.min(vis, m) * rowH;
    if (pinned && foot + rowH <= y1 + 0.01) {
        drawRow(rowOf(body[n - 1]), n - 1, foot);
        put(line(x0, foot, right, foot, optColor(o, "axisColor", k.axis), 1), null);
    }
    if (optBool(o, "verticalShow", false)) {
        // between the row names and the values, and between two columns
        const end = foot + (pinned && foot + rowH <= y1 + 0.01 ? rowH : 0);
        const w1 = optNum(o, "gridWidth", 0.5, 10, 1);
        for (const v of xs) {
            styledLine(out.prims, [v, y0], [v, end], optColor(o, "gridColor", k.grid), w1, optEnum(o, "gridStyle", GRID_STYLES, "solid"));
        }
    }
    if (down && vis > 0) {
        scrollBar(out, k, { unit: "rows", across: false, first: from, shown: vis, count: m, per: 1, step: rowH, area: [0, top, w, y1 - top], bar: [w - BAR, y0, BAR, vis * rowH] });
    }
    if (across && last > 0) {
        scrollBar(out, k, { unit: "columns", across: true, first: c0, shown: cols.length - last, count: cols.length, per: 1, step: r2(sum / cols.length), area: [0, top, w, y1 - top], bar: [x0 + hw, y1 - BAR + 4, room, BAR] });
    }
    return out;
}

/** The number a total's column has in the place of a member's. */
export const TOTAL = 1000000000;
