// BIcraft Matrix (docs/formats/table-pack.md "Matrix"): row and column members with their values
// where they meet. The rows' names stand in one column, each level further in, a member's
// subtotal on its own row; column members stand over their columns, the grand total at the foot.
// Headers and the grand total stay in place while the rows scroll down and the columns sideways,
// by whole rows and columns. The columns share the width there is; a value may have a bar in its
// cells, and the dates of the last column field may be one small line for each row. The TypeScript
// twin of crates/render/src/chart_pack/matrix.rs.
"use strict";

import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { GRID_STYLES, MS_PER_DAY, PAD, langOf, cellNum, circle, dressed, est, fit, gridLine, line, linkInk, lookOfInput, optBool, optColor, optEnum, optNum, optText, optionsOf, parseIso, poly, r2, rect, shownOr, styledLine, textIn } from "./kit";
import { TextOpts } from "./spec";
import { inked } from "./runtime/contrast";
import { dateLabel } from "./runtime/format";
import { bold, color, mix, onColor, pushCard, reads, seen, textW } from "./runtime/style";
import { based } from "./runtime/marks";
import { tagged } from "./runtime/value_icons";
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
/** The width a line for each row takes at least, and what a bar adds to its column. */
const LINE_W = 110;
const BAR_W = 64;
/** How much higher a row grows in a visual with room for it. */
const ROOMIER = 8;
/** The room of the arrow beside the header the rows are sorted by. */
const ARROW = 11;
/** The colour of a bar under zero (the waterfall's fall). */
export const NEGATIVE = "#D64545";
/** What is said of a value to colour that is none of the matrix's. */
const NO_RULED = "The value to color by rule is not one of the matrix's.";
/** The room of an icon before the figure of its cell. */
const ICON_W = 14;
/** What the rule of the cells colours. */
const PAINTS = ["ground", "text", "icon"];
/** Its colours: under zero's, one between, the rise's. */
export const RULED = [NEGATIVE, "#E3A93C", "#1F9D55"];

/** The colours and icons of the cells of one value (options `rules…`): by the author's limits, else along the values of its members' columns. Totals have none: they are no members. */
interface Rules {
    /** The value's place. */
    v: number;
    /** `ground`, `text` or `icon`. */
    paint: string;
    /** The colours from the lowest to the highest. */
    inks: string[];
    /** The limits set, in their order. */
    limits: number[];
    /** The least and the greatest value. */
    lo: number;
    hi: number;
}

/** The part of value `v`: 0 the lowest, 2 the highest. One limit makes two parts; none, three equal ones. */
function partOf(u: Rules, v: number): number {
    const third = (u.hi - u.lo) / 3;
    if (u.limits.length === 0) {
        return v < u.lo + third ? 0 : v < u.hi - third ? 1 : 2;
    }
    return v < u.limits[0] ? 0 : u.limits.length > 1 && v < u.limits[1] ? 1 : 2;
}

/** The colour of value `v`: its part's, or along the three without a limit. */
function ruleInk(u: Rules, v: number): string {
    if (u.limits.length === 0 && u.hi > u.lo) {
        const t = Math.min(Math.max(((v - u.lo) / (u.hi - u.lo)) * 2, 0), 2);
        return t <= 1 ? mix(u.inks[0], u.inks[1], t) : mix(u.inks[1], u.inks[2], t - 1);
    }
    return u.inks[partOf(u, v)];
}

/** The icon of value `v` at `x`, `cy`: a triangle down, a dot, a triangle up, each in its part's colour. */
function ruleIcon(u: Rules, v: number, x: number, cy: number): any {
    const part = partOf(u, v);
    const a = part === 0 ? cy - 3.5 : cy + 3.5;
    const b = part === 0 ? cy + 3.5 : cy - 3.5;
    return part === 1 ? circle(x + 4, cy, 3.5, u.inks[1], 1) : poly([[x, a], [x + 8, a], [x + 4, b]], u.inks[part], 1);
}

/** The least time between two dates written by their months alone. */
const TWO_MONTHS = 62 * MS_PER_DAY;
const NO_DATES = "A line for each row needs a date field last in Columns.";
const NO_VALUE = "The value to draw as bars is not one of the matrix's.";

/** A column: its members' names from the top level (a total's last is its name), each one's own number, and its value's index. */
interface Col {
    path: string[];
    ids: number[];
    v: number;
    /** The date of its last member (ms since 1970), else null. */
    time: number | null;
}

/** A column drawn: the input's `at`, or a line over the dates (each its column and its time) from that one on. */
interface Shown {
    at: number;
    line: number[][];
}

/** The columns drawn: with `lined`, those of the dates under one member are one line for each value. */
function shownOf(cols: Col[], levels: number, lined: boolean): Shown[] {
    const out: Shown[] = [];
    const lines = new Map<string, Shown>();
    cols.forEach((c, at) => {
        if (!lined || c.time === null || c.path.length !== levels || levels === 0) {
            out.push({ at, line: [] });
            return;
        }
        const key = c.ids.slice(0, -1).concat([c.v]).join();
        let s = lines.get(key);
        if (s === undefined) {
            s = { at, line: [] };
            lines.set(key, s);
            out.push(s);
        }
        s.line.push([at, c.time]);
    });
    for (const s of out) {
        s.line.sort((a, b) => a[1] - b[1]);
    }
    return out;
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

/** The widths of `text`, by the value they are of: `Sales = 120; Margin = 80`. */
function widthsOf(text: string): Map<string, number> {
    const out = new Map<string, number>();
    for (const part of text.split(";")) {
        const at = part.lastIndexOf("=");
        const digits = part.slice(at + 1).trim();
        const key = part.slice(0, Math.max(at, 0)).trim().toLowerCase();
        if (at > 0 && key !== "" && /^[0-9]{1,4}$/.test(digits) && !out.has(key)) {
            out.set(key, Math.min(Number(digits), 2000));
        }
    }
    return out;
}

function colOf(c: any): Col {
    const path: any[] = c && Array.isArray(c.path) ? c.path : [];
    const ids: any[] = c && Array.isArray(c.ids) ? c.ids : [];
    return { path: path.slice(0, MAX_LEVELS).map((s) => lineOf(s, 200)), ids: path.slice(0, MAX_LEVELS).map((_, i) => whole(ids[i], 1e9, 0)), v: whole(c ? c.v : 0, MAX_VALUES, 0), time: c && typeof c.at === "string" ? parseIso(c.at) : null };
}

function rowOf(input: any, r: any): Row {
    const s = r ? r.state : "";
    const label = lineOf(r ? r.label : "", 200);
    const icons = input && !(r && r.total === true) && r && typeof r.label === "string" ? input.$icons : null;
    return { depth: whole(r ? r.depth : 0, MAX_LEVELS, 0), label: tagged(icons, r ? r.label : "", label), state: s === "open" || s === "closed" ? s : "", total: !!r && r.total === true, cells: r && Array.isArray(r.cells) ? r.cells : [], formats: r && Array.isArray(r.formats) ? r.formats : [] };
}

/** Lays out `{body: [{depth, label, state, total, cells, formats?}…], cols: [{path, ids, v, at?}…], names, formats, rowName, options, text, first, firstAcross}` in a `w`×`h` visual. */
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
    const vt = textIn(input, "labels", k.name + (bold(k) ? 2 : 0), k.label);
    const values = shownOr(vt, true);
    const ct = optsOf(o, "colHead", k.name, k.label);
    const rt = optsOf(o, "rowHead", k.name, k.label);
    const vs = vt.set.size;
    const cs = ct.set.size;
    const rs = rt.set.size;
    const x0 = PAD;
    const x1 = w - PAD;
    const y1 = h - PAD;
    let rowH = Math.max(vs, rs) + optNum(o, "rowPadding", 0, 40, bold(k) ? 14 : 10);
    const headH = cs + (bold(k) ? 14 : 10);
    const levels = cols.reduce((a, c) => Math.max(a, c.path.length), 0);
    const lined = optBool(o, "lineShow", false);
    const shown = shownOf(cols, levels, lined);
    if (lined && shown.every((s) => s.line.length === 0)) {
        cut(cuts, NO_DATES, 1);
    }
    // the values' names have a row of their own when there are several, or no column members
    const named = names.length > 1 || levels === 0;
    const heads = levels + (named ? 1 : 0);
    const y0 = top + heads * headH;
    // the grand total: the last row, or the last ones with the values on rows
    let feet = 0;
    while (feet < n && body[n - 1 - feet] && body[n - 1 - feet].total === true) {
        feet++;
    }
    let m = n - feet;
    const cell = (r: Row, c: number) => {
        const v = r.cells[c];
        return !values || v === null || v === undefined ? "" : valueText(input, cols[c].v, v, vt, r.formats[c]);
    };
    // the value drawn as bars: the one named, else the first
    const barName = optText(o, "barsValue", 200).trim();
    let barV = -1;
    if (optBool(o, "barsShow", false)) {
        barV = barName === "" ? 0 : names.findIndex((n) => n.trim().toLowerCase() === barName.toLowerCase());
        cut(cuts, NO_VALUE, barV < 0 ? 1 : 0);
    }
    const barred = (s: Shown) => s.line.length === 0 && cols[s.at].v === barV;
    // the bars' scale, of the members' columns and of the totals': the least and the greatest value
    // and their texts' width; the grand total has no bar
    const scales = [[0, 0, 0], [0, 0, 0]];
    for (const s of shown.filter(barred)) {
        const scale = scales[cols[s.at].ids.indexOf(TOTAL) >= 0 ? 1 : 0];
        let lo = 0;
        let hi = 0;
        let low = -1;
        let high = -1;
        for (let i = 0; i < m; i++) {
            const v = cellNum(body[i] && Array.isArray(body[i].cells) ? body[i].cells[s.at] : null);
            if (v !== null && v < lo) {
                lo = v;
                low = i;
            } else if (v !== null && v > hi) {
                hi = v;
                high = i;
            }
        }
        scale[0] = Math.min(scale[0], lo);
        scale[1] = Math.max(scale[1], hi);
        for (const i of [low, high]) {
            scale[2] = Math.max(scale[2], i >= 0 ? est(cell(rowOf(input, body[i]), s.at), vs) : 0);
        }
    }
    const ruleName = optText(o, "rulesValue", 200).trim();
    let ruleV = -1;
    if (optBool(o, "rulesShow", false)) {
        ruleV = ruleName === "" ? 0 : names.findIndex((n) => n.trim().toLowerCase() === ruleName.toLowerCase());
        cut(cuts, NO_RULED, ruleV < 0 ? 1 : 0);
    }
    const ruled = (s: Shown) => ruleV >= 0 && s.line.length === 0 && cols[s.at].ids.indexOf(TOTAL) < 0 && cols[s.at].v === ruleV;
    const rules: Rules = {
        v: ruleV,
        paint: optEnum(o, "rulesPaint", PAINTS, "ground"),
        inks: ["rulesLow", "rulesMiddle", "rulesHigh"].map((key, i) => optColor(o, key, seen(k, RULED[i]))),
        limits: [o.rulesLimit1, o.rulesLimit2].map(cellNum).filter((v): v is number => v !== null).sort((a, b) => a - b),
        lo: Infinity,
        hi: -Infinity,
    };
    for (const s of shown.filter(ruled)) {
        for (let i = 0; i < m; i++) {
            const v = cellNum(body[i] && Array.isArray(body[i].cells) ? body[i].cells[s.at] : null);
            if (v !== null) {
                rules.lo = Math.min(rules.lo, v);
                rules.hi = Math.max(rules.hi, v);
            }
        }
    }
    if (rules.lo > rules.hi) {
        rules.lo = 0;
        rules.hi = 0;
    }
    const iconed = (s: Shown) => (rules.paint === "icon" && ruled(s) ? ICON_W : 0);
    const measured: Row[] = body.slice(0, Math.min(m, MEASURED, Math.max(Math.floor(MEASURED_CELLS / Math.max(cols.length, 1)), 8))).map((r) => rowOf(input, r));
    for (let i = m; i < Math.min(n, m + MAX_VALUES + 1); i++) {
        measured.push(rowOf(input, body[i]));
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
    hw = n > 0 ? Math.min(hw, inner - Math.min(COL_MIN, inner * 0.5)) : 0;
    const own = optNum(o, "columnWidth", 0, 2000, 0);
    const fills = optBool(o, "fillWidth", true);
    const head = (c: Col) => (named ? names[c.v] || "" : c.path[c.path.length - 1] || "");
    // the width set for the columns of a value, else for them all (0: automatic)
    const each = widthsOf(optText(o, "columnWidths", 2000));
    const fixed: number[] = shown.map((s) => each.get((names[cols[s.at].v] || "").trim().toLowerCase()) || own);
    const wide: number[] = shown.map((s, i) => {
        if (fixed[i] > 0) {
            return Math.max(fixed[i], 8);
        }
        if (s.line.length > 0) {
            return LINE_W;
        }
        const widest = measured.reduce((a, r) => Math.max(a, est(cell(r, s.at), vs)), est(head(cols[s.at]), cs));
        return Math.min(Math.max(widest + 16, COL_MIN), COL_MAX) + (barred(s) ? BAR_W : 0) + iconed(s);
    });
    let sum = wide.reduce((a, b) => a + b, 0);
    // the bars each take room the other then lacks
    let down = false;
    let across = false;
    let vis = 0;
    let room = 0;
    for (let pass = 0; pass < 3; pass++) {
        vis = Math.max(Math.floor((y1 - y0 - feet * rowH - (across ? BAR : 0)) / rowH), 0);
        down = m > vis;
        room = inner - hw - (down ? BAR : 0);
        across = sum > room + 0.01;
        // where the total alone has room, it gives way to the rows and comes last among them
        if (vis === 0 && m > 0 && feet > 0 && y1 - y0 - (across ? BAR : 0) >= rowH) {
            feet = 0;
            m = n;
            vis = 1;
            down = m > vis;
            room = inner - hw - (down ? BAR : 0);
            across = sum > room + 0.01;
        }
    }
    // (only when nothing scrolls: higher rows never hide one)
    if (fills && !down && !across && (typeof o.rowPadding !== "number" || !isFinite(o.rowPadding))) {
        rowH = Math.max(rowH, Math.min(Math.floor((y1 - y0) / n), rowH + ROOMIER));
    }
    // the width left is shared: the row names' column grows to two fifths at most, unless it is set
    const kept = wide.reduce((a, b, i) => a + (fixed[i] > 0 ? b : 0), 0);
    if (fills && sum > kept && sum < room) {
        if (optNum(o, "rowHeadWidth", 0, 2000, 0) <= 0 && hw > 0) {
            const grown = Math.floor(Math.max(Math.min((hw * (hw + room)) / (hw + sum), inner * 0.4), hw));
            room -= grown - hw;
            hw = grown;
        }
        const free = sum - kept;
        for (let i = 0; i < wide.length; i++) {
            // (rounded down: together they never pass the room)
            wide[i] = fixed[i] > 0 ? wide[i] : Math.floor(((wide[i] * (room - kept)) / free) * 100) / 100;
        }
        sum = wide.reduce((a, b) => a + b, 0);
    }
    if (!(room >= 8) || y0 + (vis === 0 && m > 0 ? 0 : 1) > y1) {
        return out;
    }
    // the last columns that fit whole end the view
    let last = shown.length;
    let used = 0;
    while (last > 0 && used + wide[last - 1] <= room + 0.01) {
        used += wide[last - 1];
        last--;
    }
    last = Math.min(last, Math.max(shown.length - 1, 0));
    const c0 = Math.min(whole(input.firstAcross, 1e9, 0), last);
    const xs: number[] = [];
    const ws: number[] = [];
    let x = x0 + hw;
    for (let c = c0; c < shown.length; c++) {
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
    // for a presentation the headers stand on the colour
    const headFill = optColor(o, "colHeadFill", bold(k) ? color(k, 0) : soft);
    const headInk = bold(k) ? onColor(k, headFill, headFill) : k.label;
    back(top, y0 - top, headFill);
    // what the headers sort by, where a click on one can (`sort`: the value, or -1 for the rows, and its direction)
    const sort: any = input.sort && typeof input.sort === "object" ? input.sort : null;
    const sorted = (v: number): boolean | null => (sort && sort.v === v && typeof sort.desc === "boolean" ? sort.desc : null);
    const arrow = (x: number, cy: number, desc: boolean) => {
        const d = desc ? 2.5 : -2.5;
        put(poly([[x - 7, cy - d], [x, cy - d], [x - 3.5, cy + d]], headInk, 1), null);
    };
    const rowsBy = sorted(-1);
    const corner = fit(rowName, cs, hw - 8 - (rowsBy !== null ? ARROW : 0));
    if (sort && rowName !== "" && hw > 8) {
        const z = put(zone(x0, top, hw, y0 - top), null);
        out.hits.push({ row: -1, prim: z, with: corner === "" ? [] : [z + 1], part: "corner", r: -1, c: -1, sort: -1, label: rowName });
    }
    if (corner !== "") {
        put(textW(x0 + 4, y0 - headH / 2, corner, cs, headInk, "start", 0, 600), ct);
        if (rowsBy !== null) {
            arrow(x0 + hw - 6, y0 - headH / 2, rowsBy);
        }
    }
    for (let l = 0; l < heads; l++) {
        const y = top + l * headH;
        for (let i = 0; i < xs.length; ) {
            const s1 = shown[c0 + i];
            const c = cols[s1.at];
            const last1 = named && l === heads - 1;
            // a line stands under the first and the last of its dates
            const dates = s1.line.length > 0 && l + 1 >= levels;
            const same = (d: Col) => !last1 && !dates && l < d.path.length && l < c.path.length && d.ids.slice(0, l + 1).join() === c.ids.slice(0, l + 1).join();
            let j = i + 1;
            while (j < xs.length && same(cols[shown[c0 + j].at])) {
                j++;
            }
            const xa = xs[i];
            const xb = xs[j - 1] + ws[j - 1];
            const of = (at: number) => cols[at].path[l] || "";
            const ends = dates ? [s1.line[0][0], s1.line[s1.line.length - 1][0]] : [s1.at, s1.at];
            let label = last1 ? names[c.v] || "" : ends[0] !== ends[1] ? of(ends[0]) + " – " + of(ends[1]) : of(s1.at);
            if (dates && !last1 && ends[0] !== ends[1] && est(label, cs) > xb - xa - 12) {
                // two dates too long for their place are written short
                const [a, b] = [s1.line[0][1], s1.line[s1.line.length - 1][1]];
                const f = b - a >= TWO_MONTHS ? "mmm yyyy" : "d mmm";
                const from = dateLabel(a, f, langOf(input));
                const to = dateLabel(b, f, langOf(input));
                label = from !== null && to !== null ? from + " – " + to : label;
            }
            const marked = last1 && sort ? sorted(c.v) : null;
            const side = marked !== null ? ARROW : 0;
            const s = fit(label, cs, xb - xa - 12 - side);
            if (label !== "") {
                const z = put(zone(xa, y, xb - xa, headH), null);
                const more: number[] = [];
                const [hx, ha] = anchored(headAlign !== "auto" ? headAlign : j - i > 1 || dates ? "center" : "end", xa + 8, xb - 8 - side);
                if (s !== "") {
                    more.push(put(textW(hx, y + headH / 2, s, cs, headInk, ha, 0, 600), ct));
                }
                if (marked !== null) {
                    arrow(xb - 8, y + headH / 2, marked);
                }
                // (the header of a line is no member's)
                if (!dates) {
                    const hit: any = { row: -1, prim: z, with: more, part: "col", r: -1, c: s1.at, level: l, label };
                    if (last1 && sort) {
                        hit.sort = c.v;
                    }
                    out.hits.push(hit);
                }
                if (l < heads - 1) {
                    put(line(xa + 4, y + headH, xb - 4, y + headH, k.grid, 1), null);
                }
            }
            i = j;
        }
    }
    put(line(x0, y0, right, y0, optColor(o, "axisColor", k.axis), bold(k) ? 2 : 1), null);
    const heavy = bold(k) ? 700 : 600;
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
    const totalFill = optColor(o, "totalFill", "");
    const barFill = optColor(o, "barsColor", color(k, 0));
    const lowFill = optColor(o, "barsNegative", seen(k, NEGATIVE));
    const lineFill = optColor(o, "lineColor", color(k, 0));
    const drawRow = (r: Row, at: number, y: number) => {
        const strong = r.total || r.state === "open";
        if (r.total) {
            if (totalFill !== "") {
                back(y, rowH, totalFill);
            }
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
                more.push(put(totalled(textW(x0 + inset(r), cy, s, rs, k.label, "start", 0, strong ? heavy : 400), rt, r.total), null));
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
            const sh = shown[c0 + i];
            if (sh.line.length > 0) {
                smallLine(out, r, at, sh, [xs[i], y, ws[i], rowH], lineFill);
                continue;
            }
            const given = ruled(sh) && !r.total ? cellNum(r.cells[sh.at]) : null;
            const lead = iconed(sh);
            const s = fit(cell(r, sh.at), vs, ws[i] - 12 - lead);
            if (s === "") {
                continue;
            }
            let ink = "";
            if (given !== null && rules.paint === "ground") {
                const fill = ruleInk(rules, given);
                back(y, rowH, fill, xs[i], xs[i] + ws[i]);
                ink = onColor(k, fill, fill);
            }
            const z = put(zone(xs[i], y, ws[i], rowH), null);
            const summed = cols[sh.at].ids.indexOf(TOTAL) >= 0;
            const [vx, va] = anchored(valueAlign === "auto" || barred(sh) ? "end" : valueAlign, xs[i] + 8 + lead, xs[i] + ws[i] - 8);
            const more: number[] = [];
            if (given !== null && rules.paint === "icon" && ws[i] >= lead + 16) {
                more.push(put(ruleIcon(rules, given, xs[i] + 8, cy), null));
            } else if (given !== null && rules.paint === "text") {
                const on = valueFill !== "" ? valueFill : k.surface;
                ink = reads(k, ruleInk(rules, given), on, on);
            }
            const v = barred(sh) && !r.total ? cellNum(r.cells[sh.at]) : null;
            if (v !== null) {
                const [lo, hi, texts] = scales[summed ? 1 : 0];
                const wide = ws[i] - 8 - lead - texts - 16;
                if (hi > lo && wide >= 8 && v !== 0) {
                    const xOf = (q: number) => xs[i] + 8 + lead + ((q - lo) / (hi - lo)) * wide;
                    const a = Math.min(xOf(0), xOf(v));
                    const high = Math.min(Math.max(rowH - 8, 4), 16);
                    const b = based(rect(a, cy - high / 2, Math.max(xOf(0), xOf(v)) - a, high, v < 0 ? lowFill : barFill, 1), v < 0 ? "r" : "l");
                    if (k.rounded) {
                        b.rx = 2;
                    }
                    more.push(put(v < 0 ? inked(b, "hatch", 1) : b, null));
                }
            }
            const value = totalled(textW(vx, cy, s, vs, k.label, va, 0, strong || summed ? heavy : 400), vt, r.total || summed);
            if (ink !== "") {
                value.fill = ink;
            }
            more.push(put(value, null));
            out.hits.push({ row: at, prim: z, with: more, part: "cell", r: at, c: sh.at });
        }
    };
    for (let i = from; i < Math.min(from + vis, m); i++) {
        const y = y0 + (i - from) * rowH;
        drawRow(rowOf(input, body[i]), i, y);
        gridLine(out.prims, o, k, x0, y + rowH, right, y + rowH);
    }
    const foot = y0 + Math.min(vis, m) * rowH;
    const under = Math.min(feet, Math.max(Math.floor((y1 + 0.01 - foot) / rowH), 0));
    for (let i = 0; i < under; i++) {
        drawRow(rowOf(input, body[m + i]), m + i, foot + i * rowH);
    }
    if (under > 0) {
        // the total stands under a stroke
        put(line(x0, foot, right, foot, optColor(o, "axisColor", bold(k) ? k.label : totalFill === "" ? linkInk(k) : k.axis), bold(k) ? 3 : totalFill === "" ? 2 : 1), null);
    }
    if (optBool(o, "verticalShow", false)) {
        // between the row names and the values, and between two columns
        const end = foot + under * rowH;
        const w1 = optNum(o, "gridWidth", 0.5, 10, 1);
        for (const v of xs) {
            styledLine(out.prims, [v, y0], [v, end], optColor(o, "gridColor", k.grid), w1, optEnum(o, "gridStyle", GRID_STYLES, "solid"));
        }
    }
    if (down && vis > 0) {
        scrollBar(out, k, { unit: "rows", across: false, first: from, shown: vis, count: m, per: 1, step: rowH, area: [0, top, w, y1 - top], bar: [w - BAR, y0, BAR, vis * rowH] });
    }
    if (across && last > 0) {
        scrollBar(out, k, { unit: "columns", across: true, first: c0, shown: shown.length - last, count: shown.length, per: 1, step: r2(sum / shown.length), area: [0, top, w, y1 - top], bar: [x0 + hw, y1 - BAR + 4, room, BAR] });
    }
    return out;
}

/** Draws row `r` (the body's `at`) as a line over the dates of column `s` in the cell `[x, y, w, h]`, on a scale of its own: broken where a date has no value, a dot at its last one. */
function smallLine(out: Drawn, r: Row, at: number, s: Shown, [x, y, w, h]: number[], ink: string): void {
    const values = s.line.map((l) => cellNum(r.cells[l[0]]));
    let lo = Infinity;
    let hi = -Infinity;
    let a = -1;
    let b = -1;
    values.forEach((v, i) => {
        if (v !== null) {
            lo = Math.min(lo, v);
            hi = Math.max(hi, v);
            a = a < 0 ? i : a;
            b = i;
        }
    });
    if (a < 0) {
        return;
    }
    const left = x + 10;
    const wide = Math.max(w - 20, 0);
    const first = s.line[0][1];
    const span = s.line[s.line.length - 1][1] - first;
    const point = (i: number, v: number) => {
        const up = hi > lo ? (v - lo) / (hi - lo) : 0.5;
        return [r2(left + (span > 0 ? (s.line[i][1] - first) / span : 0.5) * wide), r2(y + h - 5 - up * (h - 10))];
    };
    const z = out.prims.length;
    out.prims.push(zone(x, y, w, h));
    let run: number[][] = [];
    for (let i = a; i <= b + 1; i++) {
        const v = i <= b ? values[i] : null;
        if (v !== null) {
            run.push(point(i, v));
            continue;
        }
        if (run.length > 1) {
            out.prims.push({ t: "path", points: run, stroke: ink, width: 1.6 });
        } else if (run.length === 1 && i <= b) {
            // (a value between two blanks; the last one has its dot)
            out.prims.push(circle(run[0][0], run[0][1], 1.2, ink, 1));
        }
        run = [];
    }
    const end = point(b, values[b] as number);
    out.prims.push(circle(end[0], end[1], 2.6, ink, 1));
    out.hits.push({ row: at, prim: z, with: out.prims.map((_, i) => i).slice(z + 1), part: "line", r: at, c: s.at, from: s.line[a][0], to: s.line[b][0] });
}

/** The number a total's column has in the place of a member's. */
export const TOTAL = 1000000000;
