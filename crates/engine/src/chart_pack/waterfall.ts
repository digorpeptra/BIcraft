// BIcraft Waterfall+ (docs/formats/chart-pack.md "Waterfall+"): a running total drawn step by
// step, each step a bar floating from the total before it to the total after it, with subtotal
// bars (after each group of the group role, after a row whose subtotal flag is set, or after
// every N steps) and a final total; vertical or horizontal; steps coloured by sign, by category or
// by a rule; connectors between bars; value and percent labels; a target drawn as a marker
// across the final bar with the variance of the total from it. Several measures in the value
// role become the steps themselves (each measure's total over the rows), or, broken down, a step
// for each category of each measure with a subtotal after each measure. Drawn with BIcraft's
// look (docs/formats/visual-look.md). The TypeScript twin of
// crates/render/src/chart_pack/waterfall.rs.
"use strict";

import { GRID_STYLES, Out, PAD, axisInk, cellLabel, cellNum, cellText, compact, dressed, est, fit, fmtAuto, fmtFixed, gridLine, highlighted, line, langOf, ownFormat, lookOfInput, optBool, optColor, optEnum, optNum, optNumOrNull, optionsOf, outlined, plotBack, Prim, r2, rect, rowsOf, shownOr, styledLine, text, textIn, unitText } from "./kit";
import { TextOpts, domain, localNum, percentText, tickDecimals } from "./spec";
import { Look, bar, color, dim, minimal, mix, part, pushCard, valueLabel } from "./runtime/style";
import { inked } from "./runtime/contrast";
import { bandNames, every, everyTick, meets, titled } from "./runtime/room";
import { word } from "./runtime/strings";
import { formatNumber } from "./runtime/format";
import { rowColorIn } from "./runtime/fills";
import { Cut, MAX_ROWS, cut, nothing, unread } from "./runtime/cuts";

/** Most bars drawn (steps, subtotals and the total); the steps past them are one step, Other. */
export const MAX_STEPS = 200;
/** The least width of a bar's place: past those it leaves room for, the steps are one, Other. */
const LEAST = 2.5;
/** Most measures in the value role. */
export const MAX_MEASURES = 8;
/** Values beyond this size are not read (they would make the scale meaningless). */
export const MAX_ABS = 1e15;
/** The cells before the measures: category, group, subtotal flag, target. */
export const FIRST_MEASURE = 4;
export const INCREASE = "#1F9D55";
export const DECREASE = "#D64545";
export const RULE_ABOVE = "#1C8FCC";
export const RULE_BELOW = "#BF8700";

/** One bar: a step (`step`), a subtotal (`sub`) or the total (`total`). */
interface Item {
    kind: string;
    label: string;
    /** A step's change, a subtotal's or the total's value. */
    value: number;
    start: number;
    end: number;
    /** The row of a step (-1: none, several measures or a total). */
    row: number;
    measure: number;
    /** The step's index among the steps (its colour by category). */
    index: number;
    /** The highlighted part of a step's change (null: none). */
    hl: number | null;
    /** The step that adds up those past the last place. */
    other?: boolean;
}

/** A finite number of moderate size, else null. */
export function numOf(v: any): number | null {
    const n = cellNum(v);
    return n !== null && Math.abs(n) <= MAX_ABS ? n : null;
}

/** A number written with a column's format string (`f`), or as BIcraft writes numbers without one. */
export function fmtNum(v: number, f: string, lang: string): string {
    const g = Array.from(f).slice(0, 200).join("");
    return g.trim() === "" ? localNum(fmtAuto(v), lang) : formatNumber(v, g, lang);
}

/** `s` with a plus sign when `v` is above zero and the text has no sign of its own. */
export function signed(v: number, s: string): string {
    return v > 0 && s !== "" && s.charAt(0) !== "+" && s.charAt(0) !== "-" ? "+" + s : s;
}

/** A change as a signed percentage with one decimal. */
export function pctText(p: number, lang?: string): string {
    const l = lang || "";
    return signed(p, percentText(localNum(fmtFixed(p * 100, 1), l), l));
}

/**
 * A value axis tick with `d` decimals, its digits grouped and its decimals marked by the
 * culture: `1,000.5` in English, `1 000,5` in French (a no-break space, as the runtime's
 * `formatNumber` groups them).
 */
export function tickText(t: number, d: number, lang: string): string {
    return localNum(fmtFixed(t, d), lang);
}

/** Whether a subtotal flag cell is set: true, a number other than 0, or a text other than "", "0", "false", "no", "non". */
export function flagSet(v: any): boolean {
    if (typeof v === "boolean") {
        return v;
    }
    if (typeof v === "number") {
        return isFinite(v) && v !== 0;
    }
    if (typeof v === "string") {
        const t = v.trim().toLowerCase();
        return t !== "" && t !== "0" && t !== "false" && t !== "no" && t !== "non";
    }
    return false;
}

function formatAt(input: any, k: number): string {
    const l: any[] = input && Array.isArray(input.formats) ? input.formats : [];
    return typeof l[k] === "string" ? l[k] : "";
}

/** The highlighted part of measure `m` of row `i` (null: not highlighted). */
function hlAt(input: any, i: number, m: number): number | null {
    if (!highlighted(input) || i < 0 || i >= input.highlights.length) {
        return null;
    }
    const r = input.highlights[i];
    return Array.isArray(r) && m < r.length ? numOf(r[m]) : null;
}

/** A field's name as an axis title takes it (its first 80 characters; "" when it is not a text). */
function titleText(v: any): string {
    return typeof v === "string" ? Array.from(v).slice(0, 80).join("") : "";
}

/** The value axis title: the measures' names, joined by commas. */
function measureTitle(input: any): string {
    const names: any[] = input && Array.isArray(input.names) ? input.names : [];
    const out: string[] = [];
    for (let m = 0; m < names.length && m < MAX_MEASURES; m++) {
        const s = titleText(names[m]);
        if (s !== "") {
            out.push(s);
        }
    }
    return out.join(", ");
}

/** `items` within `most` bars: the steps past them become one, Other, so that the total stays the total of them all; how many steps it stands for (0: every step has its bar). */
function grouped(items: Item[], most: number, lang: string): number {
    if (items.length <= most) {
        return 0;
    }
    const steps = items.splice(most - 1).filter((i) => i.kind === "step");
    if (steps.length === 0) {
        return 0;
    }
    let value = 0;
    let hl: number | null = null;
    for (const i of steps) {
        value += i.value;
        if (i.hl !== null) {
            hl = (hl === null ? 0 : hl) + i.hl;
        }
    }
    items.push({ kind: "step", label: word(lang, "Other"), value, start: steps[0].start, end: steps[steps.length - 1].end, row: -1, measure: 0, index: steps[0].index, hl, other: true });
    return steps.length;
}

/** The steps, subtotals and total of the input. Without every row (the input's `unread`) there is no total: it would be the total of a part. */
function itemsOf(input: any, o: any, lang: string, most: number, cuts: Cut[]): Item[] {
    const rows = rowsOf(input, MAX_ROWS);
    let nm = 0;
    for (const r of rows) {
        nm = Math.max(nm, Math.min(r.length - FIRST_MEASURE, MAX_MEASURES));
    }
    const names: any[] = input && Array.isArray(input.names) ? input.names : [];
    const every = Math.floor(optNum(o, "subtotalEvery", 0, 100, 0));
    const subName = word(lang, "Subtotal");
    const items: Item[] = [];
    let run = 0;
    let steps = 0;
    const sub = (label: string) => {
        const last = items.length > 0 ? items[items.length - 1] : null;
        if (last && last.kind === "step") {
            items.push({ kind: "sub", label, value: run, start: 0, end: run, row: -1, measure: 0, index: -1, hl: null });
        }
    };
    const step = (label: string, v: number, row: number, m: number, hl: number | null) => {
        items.push({ kind: "step", label, value: v, start: run, end: run + v, row, measure: m, index: steps, hl });
        run += v;
        steps += 1;
    };
    if (nm === 1) {
        let group: string | null = null;
        let groupLabel = "";
        for (let i = 0; i < rows.length; i++) {
            const r = rows[i];
            const v = numOf(r[FIRST_MEASURE]);
            if (v === null) {
                continue;
            }
            const g = cellText(r[1]);
            if (group !== null && g !== group) {
                sub(groupLabel);
            }
            step(cellLabel(input, 0, r[0]), v, i, 0, hlAt(input, i, 0));
            group = g;
            groupLabel = cellLabel(input, 1, r[1]);
            if (flagSet(r[2]) || (every > 0 && steps % every === 0)) {
                sub(subName);
            }
        }
    } else if (nm > 1 && optBool(o, "breakdown", false)) {
        // each measure broken down by category: a step per row, a subtotal after each measure
        // named after it
        for (let m = 0; m < nm; m++) {
            for (let i = 0; i < rows.length; i++) {
                const v = numOf(rows[i][FIRST_MEASURE + m]);
                if (v === null) {
                    continue;
                }
                step(cellLabel(input, 0, rows[i][0]), v, i, m, hlAt(input, i, m));
                if (every > 0 && steps % every === 0) {
                    sub(subName);
                }
            }
            const name = typeof names[m] === "string" ? names[m] : "";
            sub(name !== "" ? name : subName);
        }
    } else if (nm > 1) {
        for (let m = 0; m < nm; m++) {
            let sum = 0;
            let any = false;
            let hs = 0;
            let lit = false;
            for (let i = 0; i < rows.length; i++) {
                const v = numOf(rows[i][FIRST_MEASURE + m]);
                if (v !== null) {
                    sum += v;
                    any = true;
                }
                const h = hlAt(input, i, m);
                if (h !== null) {
                    hs += h;
                    lit = true;
                }
            }
            if (!any) {
                continue;
            }
            step(typeof names[m] === "string" ? names[m] : "", sum, -1, m, lit ? hs : null);
            if (every > 0 && steps % every === 0) {
                sub(subName);
            }
        }
    }
    let large = 0;
    for (const r of rows) {
        for (let m = FIRST_MEASURE - 1; m < r.length && m < FIRST_MEASURE + nm; m++) {
            const n = cellNum(r[m]);
            large += n !== null && Math.abs(n) > MAX_ABS ? 1 : 0;
        }
    }
    const total = steps > 0 && optBool(o, "showTotal", true) && unread(input, MAX_ROWS) === null;
    if (total && items[items.length - 1].kind === "sub") {
        items.pop();
    }
    cut(cuts, "Steps grouped as Other: {0}", grouped(items, total ? most - 1 : most, lang));
    cut(cuts, "Values too large to draw: {0}", large);
    if (total) {
        items.push({ kind: "total", label: word(lang, "Total"), value: run, start: 0, end: run, row: -1, measure: 0, index: -1, hl: null });
    }
    return items;
}

/** The fill of an item (a step's colour by sign from a measure, row by row, when one is bound). */
function fillOf(input: any, k: Look, o: any, it: Item): string {
    const total = optColor(o, "totalFill", color(k, 0));
    if (it.kind === "total") {
        return total;
    }
    if (it.kind === "sub") {
        return optColor(o, "subtotalFill", mix(total, "#FFFFFF", 0.35));
    }
    const by = o.colorBy;
    if (by === "category") {
        return color(k, it.index);
    }
    if (by === "rule") {
        const t = optNum(o, "ruleValue", -MAX_ABS, MAX_ABS, 0);
        return it.value >= t ? optColor(o, "ruleAbove", RULE_ABOVE) : optColor(o, "ruleBelow", RULE_BELOW);
    }
    const fills = input ? input.fills : undefined;
    const fx = rowColorIn(fills, it.value >= 0 ? "colors.increase" : "colors.decrease", it.row);
    if (fx !== null) {
        return fx;
    }
    return it.value >= 0 ? optColor(o, "increaseFill", INCREASE) : optColor(o, "decreaseFill", DECREASE);
}

/** Bar `p` of item `it`: a fall is hatched in high contrast, where a rise is plain (`lit`: its highlighted part tells). */
function fall(p: Prim, it: Item, lit: boolean): Prim {
    return it.kind === "step" && it.value < 0 && !lit ? inked(p, "hatch", 1) : p;
}

/** The label of an item for the label mode (`value`, `percent`, `both`, `none`). */
/**
 * The Data labels card's background (`labelBackground`, `labelBackgroundColor`, white by
 * default, `labelBackgroundTransparency` in percent), when it is on: [colour, opacity].
 */
function labelBack(o: any): [string, number] | null {
    if (!optBool(o, "labelBackground", false)) {
        return null;
    }
    return [optColor(o, "labelBackgroundColor", "#FFFFFF"), r2(1 - optNum(o, "labelBackgroundTransparency", 0, 100, 0) / 100)];
}

/**
 * Puts the label background `back` behind the value label at `at`: a box 8 px beyond its
 * estimated width and 3 px above and below it, its corners rounded 3 px, as BIcraft draws a
 * label background on Power BI's own charts.
 */
function backLabel(p: Prim[], at: number, back: [string, number]): void {
    const t: any = p[at];
    if (t === undefined || t.t !== "text") {
        return;
    }
    const w = est(t.text, t.size) + 16;
    const h = t.size + 6;
    const x0 = t.anchor === "start" ? t.x - 8 : t.anchor === "end" ? t.x - w + 8 : t.x - w / 2;
    const chip: any = rect(x0, t.y - h / 2, w, h, back[0], back[1]);
    chip.rx = 3;
    chip.role = "pill";
    p.splice(at, 0, chip);
}

function labelOf(input: any, it: Item, mode: string, lang: string, t: TextOpts, maxAbs: number): string {
    if (mode === "none") {
        return "";
    }
    const own = ownFormat(input, FIRST_MEASURE + it.measure, it.row);
    const f = own !== null ? own : formatAt(input, FIRST_MEASURE + it.measure);
    // the Data labels card's display units and decimals, when set, over the field's format
    const num = unitText(t, it.value, maxAbs, lang, fmtNum(it.value, f, lang));
    const v = it.kind === "step" ? signed(it.value, num) : num;
    const p = it.kind === "step" && it.start !== 0 ? pctText(it.value / Math.abs(it.start), lang) : "";
    if (mode === "percent") {
        return p !== "" ? p : v;
    }
    if (mode === "both" && p !== "") {
        return v + " (" + p + ")";
    }
    return v;
}

/** The hit of item `i` on primitive `prim`. */
function hitOf(it: Item, i: number, prim: number): any {
    const hit: any = { row: it.row, prim, item: i, kind: it.kind, label: it.label, value: it.value, start: it.start, end: it.end, measure: it.measure };
    if (it.other) {
        hit.other = true;
    }
    return hit;
}

/** Lays out `{rows: [[category, group, subtotal, target, value…]], names, categoryName, formats, options}` in a `w`×`h` visual. */
export function layoutWaterfall(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const k = lookOfInput(input);
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    // as many bars as the plot has the room to tell apart
    const horizontal = o.orientation === "horizontal";
    const most = Math.min(Math.floor(Math.max((horizontal ? h - 48 : w - 60) / LEAST, 8)), MAX_STEPS);
    const items = itemsOf(input, o, lang, most, cuts);
    if (items.length === 0) {
        nothing(cuts, false);
        return out;
    }
    const rows = rowsOf(input, MAX_ROWS);
    let target = 0;
    let hasTarget = false;
    for (const r of rows) {
        const t = numOf(r[3]);
        if (t !== null) {
            target += t;
            hasTarget = true;
        }
    }
    const p = out.prims;
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label);
    const tx = textIn(input, "x", k.tick, k.text);
    const ty = textIn(input, "y", k.tick, k.text);
    const showX = shownOr(tx, true);
    const showY = shownOr(ty, true);
    // the axis titles, drawn when their card's Title switch is on: the category field's name and
    // the measures' names
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const catTitle = shownOr(txt, false) && titled(h) ? titleText(input ? input.categoryName : undefined) : "";
    const valTitle = shownOr(tyt, false) && titled(h) ? measureTitle(input) : "";
    const size = tl.set.size;
    const modeSet = o.labelMode === "percent" || o.labelMode === "both" || o.labelMode === "none" ? o.labelMode : "value";
    // the Data labels switch: off draws none, on draws the values when the mode is none
    const mode = !shownOr(tl, modeSet !== "none") ? "none" : modeSet === "none" ? "value" : modeSet;
    // a target stands across the total: neither is drawn of a part of the rows
    hasTarget = hasTarget && unread(input, MAX_ROWS) === null;
    const connectors = optBool(o, "showConnectors", true);
    const back = labelBack(o);
    const lit = highlighted(input);
    const levels: number[] = [];
    for (const it of items) {
        levels.push(it.start, it.end);
    }
    if (hasTarget) {
        levels.push(target);
    }
    const dom = domain(levels, true, optNumOrNull(o, "yStart"), optNumOrNull(o, "yEnd"), 5);
    const span = dom.hi - dom.lo > 0 ? dom.hi - dom.lo : 1;
    const dec = tickDecimals(dom.step);
    const maxAbs = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const ticks = dom.ticks.map((t) => unitText(ty, t, maxAbs, lang, tickText(t, dec, lang)));
    const labels = items.map((it) => labelOf(input, it, mode, lang, tl, maxAbs));
    pushCard(p, k, w, h);
    const last = items[items.length - 1];
    const fin = last.end;
    // the variance of the total from the target, in the header
    let header = "";
    if (hasTarget) {
        const f = formatAt(input, FIRST_MEASURE);
        const diff = fin - target;
        header = signed(diff, fmtNum(diff, f, lang));
        if (target !== 0) {
            header += " (" + pctText(diff / Math.abs(target), lang) + ")";
        }
        header = word(lang, "vs target: {0}", header);
    }
    let top = PAD + (header !== "" ? k.name + 8 : 0);
    if (header !== "") {
        const s = fit(header, k.name, w - 2 * PAD);
        if (s !== "") {
            out.hits.push({ row: -1, prim: p.length, kind: "variance", value: fin - target, total: fin, target });
            p.push(text(w - PAD, PAD + k.name / 2 + 1, s, k.name, optColor(o, "varianceColor", k.label), "end"));
        }
    }
    // the title of the axis along the side (the value axis upright, the categories lying) on a
    // row of its own above the plot, the other one's centred under the axis's labels
    const upTitle = horizontal ? catTitle : valTitle;
    const upT = horizontal ? txt : tyt;
    const downTitle = horizontal ? valTitle : catTitle;
    const downT = horizontal ? tyt : txt;
    if (upTitle !== "") {
        const grow = Math.max(upT.set.size - k.tick, 0);
        const s = fit(upTitle, upT.set.size, w - 2 * PAD);
        if (s !== "") {
            p.push(dressed(text(PAD, top + 6 + grow / 2, s, upT.set.size, k.text, "start"), upT));
        }
        top += 16 + grow;
    }
    const downRow = downTitle !== "" ? 14 + Math.max(downT.set.size - k.tick, 0) : 0;
    const downText = (x0: number, x1: number) => {
        const s = downTitle !== "" ? fit(downTitle, downT.set.size, x1 - x0) : "";
        if (s !== "") {
            p.push(dressed(text((x0 + x1) / 2, h - PAD - downRow / 2, s, downT.set.size, k.text, "middle"), downT));
        }
    };
    const n = items.length;
    const lw = (s: string) => est(s, size) + (k.pills ? 10 : 0);
    const targetFill = optColor(o, "targetFill", k.label);
    const targetW = optNum(o, "targetWidth", 1, 10, minimal(k) ? 2 : 3);
    const targetStyle = optEnum(o, "targetStyle", GRID_STYLES, "solid");
    const connector = optColor(o, "connectorColor", k.axis);
    const axis = axisInk(o, k);
    // a bar's share of its slot (`barWidth`, in percent)
    const barShare = optNum(o, "barWidth", 10, 100, minimal(k) ? 60 : 68) / 100;
    if (!horizontal) {
        let gutter = 0;
        for (const t of showY ? ticks : []) {
            gutter = Math.max(gutter, est(t, ty.set.size));
        }
        const x0 = PAD + gutter + 6;
        const x1 = w - PAD;
        const y1 = h - PAD - (showX ? tx.set.size : 0) - 6 - downRow;
        // in a low place the bars come before their labels
        const room = mode !== "none" && y1 - top - size - 8 >= 24;
        const y0 = top + (room ? size + 8 : 4);
        const pw = x1 - x0;
        const ph = y1 - y0;
        if (!(pw >= 20 && ph >= 20)) {
            return out;
        }
        downText(x0, x1);
        const yOf = (v: number) => y1 - ((v - dom.lo) / span) * ph;
        plotBack(p, o, x0, y0, pw, ph);
        const every = everyTick(dom, ph, ty.set.size);
        for (let i = 0; i < dom.ticks.length; i++) {
            const y = yOf(dom.ticks[i]);
            gridLine(p, o, k, x0, y, x1, y);
            if (showY && i % every === 0) {
                p.push(dressed(text(x0 - 4, y, ticks[i], ty.set.size, k.text, "end"), ty));
            }
        }
        const slot = pw / n;
        const bw = slot * barShare;
        // a value too wide for its slot is written short (`9.9bn`) when its format only groups
        for (let i = 0; i < n && mode === "value"; i++) {
            const it = items[i];
            if (lw(labels[i]) > slot && /^[#,0.]*$/.test(formatAt(input, FIRST_MEASURE + it.measure))) {
                const short = compact(it.value, null, lang);
                labels[i] = it.kind === "step" ? signed(it.value, short) : short;
            }
        }
        const nameAt = bandNames(items.map((it) => it.label), tx.set.size, slot, w);
        // the places of the labels drawn: one that would lie over another is left out
        const placed: number[][] = [];
        for (let i = 0; i < n; i++) {
            const it = items[i];
            const cx = x0 + slot * (i + 0.5);
            const a = yOf(it.start);
            const b = yOf(it.end);
            const y = Math.min(a, b);
            const bh = Math.max(Math.abs(a - b), 1);
            const fill = fillOf(input, k, o, it);
            const sq = it.kind === "step" ? "" : it.value >= 0 ? "b" : "t";
            const hit = hitOf(it, i, p.length);
            out.hits.push(hit);
            const mark = outlined(bar(k, cx - bw / 2, y, bw, bh, fill, sq), o, k);
            p.push(fall(lit && it.kind === "step" ? inked(dim(mark), "empty") : mark, it, lit));
            const hv = lit && it.kind === "step" ? part(it.value, it.hl) : null;
            if (hv !== null) {
                const c = yOf(it.start + hv);
                out.hits.push(Object.assign({}, hit, { prim: p.length }));
                p.push(fall(outlined(bar(k, cx - bw / 2, Math.min(a, c), bw, Math.max(Math.abs(a - c), 1), fill, ""), o, k), it, false));
            }
            if (connectors && i + 1 < n) {
                const ly = yOf(it.end);
                p.push(line(cx + bw / 2, ly, cx + slot - bw / 2, ly, connector, 1));
            }
            const s = labels[i];
            const half = lw(s) / 2;
            // a fall's label is under its bar, over it when it would reach the names
            const up = it.value >= 0 || y + bh + 7 + size / 2 > y1 + 4;
            const ly = up ? y - 7 : y + bh + 7;
            const place = [cx - half - 1, ly - size / 2, cx + half + 1, ly + size / 2];
            const clear = place[0] >= -1 && place[2] <= w + 1 && !placed.some((b) => meets(b, place));
            if (room && s !== "" && lw(s) <= slot + 6 && clear) {
                placed.push(place);
                const at = up ? valueLabel(p, k, cx, y, s, "n", 7, size) : valueLabel(p, k, cx, y + bh, s, "s", 7, size);
                p[at] = dressed(p[at], tl);
                if (back !== null) {
                    backLabel(p, at, back);
                }
            }
            const name = nameAt(i, cx, it.label);
            if (showX && name !== null) {
                p.push(dressed(text(name.x, y1 + 4 + tx.set.size / 2, name.s, tx.set.size, k.text, "middle"), tx));
            }
            if (hasTarget && i === n - 1) {
                const ty = yOf(target);
                out.hits.push({ row: -1, prim: p.length, kind: "target", value: target, total: fin });
                styledLine(p, [cx - bw / 2 - 4, ty], [cx + bw / 2 + 4, ty], targetFill, targetW, targetStyle);
            }
        }
        const zy = yOf(0);
        p.push(line(x0, zy, x1, zy, axis, 1));
        return out;
    }
    // horizontal: the steps top to bottom, the values along x
    let gutter = 0;
    for (const it of showX ? items : []) {
        gutter = Math.max(gutter, est(it.label, tx.set.size));
    }
    gutter = Math.min(gutter, w * 0.3);
    let right = 0;
    for (const s of labels) {
        right = Math.max(right, lw(s));
    }
    right = Math.min(right, w * 0.25);
    const x0 = PAD + gutter + 6;
    const x1 = w - PAD - (right > 0 ? right + 6 : 0);
    const y0 = top + 2;
    const y1 = h - PAD - (showY ? ty.set.size : 0) - 6 - downRow;
    const pw = x1 - x0;
    const ph = y1 - y0;
    if (!(pw >= 20 && ph >= 20)) {
        return out;
    }
    downText(x0, x1);
    const xOf = (v: number) => x0 + ((v - dom.lo) / span) * pw;
    plotBack(p, o, x0, y0, pw, ph);
    const widest = ticks.reduce((a, s) => Math.max(a, est(s, ty.set.size)), 0);
    const apart = every(ticks.length, (dom.step / span) * pw, widest + 6);
    for (let i = 0; i < dom.ticks.length; i++) {
        const x = xOf(dom.ticks[i]);
        gridLine(p, o, k, x, y0, x, y1);
        const t = ticks[i];
        const half = est(t, ty.set.size) / 2;
        if (showY && i % apart === 0) {
            p.push(dressed(text(Math.min(Math.max(x, half), w - half), y1 + 4 + ty.set.size / 2, t, ty.set.size, k.text, "middle"), ty));
        }
    }
    const slot = ph / n;
    const bh = slot * barShare;
    for (let i = 0; i < n; i++) {
        const it = items[i];
        const cy = y0 + slot * (i + 0.5);
        const a = xOf(it.start);
        const b = xOf(it.end);
        const x = Math.min(a, b);
        const bw = Math.max(Math.abs(a - b), 1);
        const fill = fillOf(input, k, o, it);
        const sq = it.kind === "step" ? "" : it.value >= 0 ? "l" : "r";
        const hit = hitOf(it, i, p.length);
        out.hits.push(hit);
        const mark = outlined(bar(k, x, cy - bh / 2, bw, bh, fill, sq), o, k);
        p.push(fall(lit && it.kind === "step" ? inked(dim(mark), "empty") : mark, it, lit));
        const hv = lit && it.kind === "step" ? part(it.value, it.hl) : null;
        if (hv !== null) {
            const c = xOf(it.start + hv);
            out.hits.push(Object.assign({}, hit, { prim: p.length }));
            p.push(fall(outlined(bar(k, Math.min(a, c), cy - bh / 2, Math.max(Math.abs(a - c), 1), bh, fill, ""), o, k), it, false));
        }
        if (connectors && i + 1 < n) {
            const lx = xOf(it.end);
            p.push(line(lx, cy + bh / 2, lx, cy + slot - bh / 2, connector, 1));
        }
        const s = labels[i];
        // a rise's label after its bar's end; a fall's before its bar, inside the plot so it
        // keeps clear of the category names, else after the bar's other end
        const room = (from: number) => from + 4 + lw(s) <= w - 2;
        if (s !== "" && slot >= size + 2) {
            let at = -1;
            if (it.value >= 0 && room(x + bw)) {
                at = valueLabel(p, k, x + bw, cy, s, "e", 4, size);
            } else if (it.value < 0 && x - 4 - lw(s) >= x0 + 2) {
                at = valueLabel(p, k, x, cy, s, "w", 4, size);
            } else if (it.value < 0 && room(x + bw)) {
                at = valueLabel(p, k, x + bw, cy, s, "e", 4, size);
            }
            if (at >= 0) {
                p[at] = dressed(p[at], tl);
                if (back !== null) {
                    backLabel(p, at, back);
                }
            }
        }
        const name = showX ? fit(it.label, tx.set.size, gutter + 2) : "";
        if (name !== "" && slot >= tx.set.size) {
            p.push(dressed(text(x0 - 6, cy, name, tx.set.size, k.text, "end"), tx));
        }
        if (hasTarget && i === n - 1) {
            const tx = xOf(target);
            out.hits.push({ row: -1, prim: p.length, kind: "target", value: target, total: fin });
            styledLine(p, [tx, cy - bh / 2 - 4], [tx, cy + bh / 2 + 4], targetFill, targetW, targetStyle);
        }
    }
    const zx = xOf(0);
    p.push(line(zx, y0, zx, y1, axis, 1));
    return out;
}
