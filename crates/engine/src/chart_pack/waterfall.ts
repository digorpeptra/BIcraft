// BIcraft Waterfall+ (docs/formats/waterfall-gauge.md "Waterfall+"): a running total drawn step by
// step, each step a bar floating from the total before it to the total after it, with subtotal
// bars (after each group of the group role, after a row whose subtotal flag is set, or after
// every N steps) and a final total; upright, lying, or lying as an income statement (every name
// whole, totals in a neutral colour, no scale), and by default lying only when the names would not
// all stand whole under the bars; steps coloured by sign, by category or by a rule; connectors between bars; value and percent labels; a target drawn as a marker
// across the final bar with the variance of the total from it. Several measures in the value
// role become the steps themselves (each measure's total over the rows), or, broken down, a step
// for each category of each measure with a subtotal after each measure. Drawn with BIcraft's
// look (docs/formats/visual-look.md). The TypeScript twin of
// crates/render/src/chart_pack/waterfall.rs.
"use strict";

import { FormatUnit, unitIn, GRID_STYLES, Out, PAD, axisInk, cellLabel, cellNum, cellText, compact, dressed, est, fit, fmtAuto, fmtFixed, gridLine, highlighted, legend, legendAside, legendFoot, legendPlace, legendRow, legendTitle, line, langOf, ownFormat, lookOfInput, optBool, optColor, optEnum, optNum, optNumOrNull, optionsOf, outlined, plotBack, Prim, r2, rect, rowsOf, shownOr, styledLine, text, textIn, linkInk, twoLines } from "./kit";
import { TextOpts, domain, localNum, percentText } from "./spec";
import { Look, bar, color, dim, minimal, mix, part, pushCard, valueLabel, bold, ledBy, seen, targetWidth, textW } from "./runtime/style";
import { namedInks } from "./runtime/named";
import { inked } from "./runtime/contrast";
import { bandNames, every, everyTick, meets, titled } from "./runtime/room";
import { word } from "./runtime/strings";
import { formatNumber } from "./runtime/format";
import { rowColorIn } from "./runtime/fills";
import { Cut, MAX_ROWS, cut, nothing, sums, unread } from "./runtime/cuts";

/** Most bars drawn (steps, subtotals and the total); the steps past them are one step, Other. */
export const MAX_STEPS = 200;
/** The least width of a bar's place: past those it leaves room for, the steps are one, Other. */
const LEAST = 2.5;
/** The thickest bar of a statement, whose rows are lines of text. */
const THICKEST = 34;
/** How the bars stand (`auto`: upright while every name is whole under its bar). */
const ORIENTATIONS = ["auto", "vertical", "horizontal", "statement"];
/** The narrowest visual that lies down by itself, and the share of a lying one its names may take. */
const NARROW = 160;
const NAMES = 0.4;
/** The narrowest lying one with two figures side by side, and the width names leave to the bars. */
const ROOMY = 240;
const BARS = 80;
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
    sums(cuts, input, rows.length > 1);
    if (total) {
        items.push({ kind: "total", label: word(lang, "Total"), value: run, start: 0, end: run, row: -1, measure: 0, index: -1, hl: null });
    }
    return items;
}

/** Whether a measure gives the steps their colour. */
function ruled(input: any): boolean {
    return !!input && !!input.fills && typeof input.fills === "object" && Object.keys(input.fills).some((f) => f.indexOf("colors.") === 0);
}

/** The fill of an item (a step's colour by sign from a measure, row by row, when one is bound). */
function fillOf(input: any, k: Look, o: any, it: Item, statement: boolean, byName: (label: string, other: string) => string): string {
    // a statement keeps the colours for what goes up and down
    const total = optColor(o, "totalFill", statement ? mix(k.label, k.surface, 0.42) : color(k, bold(k) ? 2 : 0));
    if (it.kind === "total") {
        return total;
    }
    if (it.kind === "sub") {
        return optColor(o, "subtotalFill", statement ? total : mix(total, "#FFFFFF", 0.35));
    }
    // a step named has its colour however the others are coloured, but where a measure gives each its own
    const own = byName(it.label, "");
    if (own !== "" && !ruled(input)) {
        return own;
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
    return it.value >= 0 ? optColor(o, "increaseFill", bold(k) ? color(k, 0) : seen(k, INCREASE)) : optColor(o, "decreaseFill", bold(k) ? color(k, 1) : seen(k, DECREASE));
}

/** Bar `p` of item `it` in high contrast: a fall is hatched, where a rise is plain; coloured by category each has its own hatching, coloured by a rule those under its value have one (`lit`: its highlighted part tells). */
function fall(p: Prim, o: any, it: Item, lit: boolean): Prim {
    if (it.kind !== "step" || lit) {
        return p;
    }
    if (o.colorBy === "category") {
        return inked(p, "hatch", it.index);
    }
    const under = o.colorBy === "rule" ? optNum(o, "ruleValue", -MAX_ABS, MAX_ABS, 0) : 0;
    return it.value < under ? inked(p, "hatch", 1) : p;
}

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

/** What an item's label says: the value and the percentage, each where the label mode (`value`, `percent`, `both`, `none`) asks for it. */
interface Said {
    value: string;
    share: string;
}

/** Both on one line. */
function lineOf(s: Said): string {
    return s.value === "" || s.share === "" ? s.value + s.share : s.value + " (" + s.share + ")";
}

function labelOf(input: any, it: Item, mode: string, lang: string, t: TextOpts, maxAbs: number): Said {
    if (mode === "none") {
        return { value: "", share: "" };
    }
    const own = ownFormat(input, FIRST_MEASURE + it.measure, it.row);
    const f = own !== null ? own : formatAt(input, FIRST_MEASURE + it.measure);
    // the Data labels card's display units and decimals, when set, over the field's format
    const num = new FormatUnit(f, lang).label(t, it.value, maxAbs, fmtNum(it.value, f, lang));
    const value = it.kind === "step" ? signed(it.value, num) : num;
    const share = mode !== "value" && it.kind === "step" && it.start !== 0 ? pctText(it.value / Math.abs(it.start), lang) : "";
    return { value: mode === "percent" && share !== "" ? "" : value, share };
}

/** Whether the names stand whole under upright bars `slot` wide, and the labels of two figures over them. */
function stands(items: Item[], said: Said[], t: TextOpts, named: boolean, slot: number, w: number, size: number): boolean {
    const nameAt = bandNames(items.map((it) => it.label), t.set.size, slot, w);
    return items.every((it, i) => {
        const n = named && it.label !== "" ? nameAt(i, w - PAD - slot * (items.length - i - 0.5), it.label) : null;
        const whole = !named || it.label === "" || (n !== null && n.s === it.label);
        const s = said[i];
        return whole && (s.value === "" || s.share === "" || est(lineOf(s), size) <= slot + 6);
    });
}

/** The hit of item `i` on primitive `prim`. */
function hitOf(it: Item, i: number, prim: number): any {
    const hit: any = { row: it.row, prim, item: i, kind: it.kind, label: it.label, value: it.value, start: it.start, end: it.end, measure: it.measure };
    if (it.other) {
        hit.other = true;
    }
    return hit;
}

/** The legend's items where a colour tells a rise from a fall (not one by category or by rule, nor set by a measure row by row): the kinds of bar there are, their colours and what tells them apart in high contrast (0: plain, 1: a fall's hatching). */
function legendItems(input: any, k: Look, o: any, items: Item[], lang: string, statement: boolean): { names: string[]; colors: string[]; inks: number[] } {
    const out: { names: string[]; colors: string[]; inks: number[] } = { names: [], colors: [], inks: [] };
    if (o.colorBy === "category" || o.colorBy === "rule" || ruled(input)) {
        return out;
    }
    const totals = items.filter((i) => i.kind !== "step");
    const kinds: [string, number, Item | undefined][] = [
        [word(lang, "Increase"), 0, items.filter((i) => i.kind === "step" && i.value >= 0)[0]],
        [word(lang, "Decrease"), 1, items.filter((i) => i.kind === "step" && i.value < 0)[0]],
        [word(lang, "Total"), 0, totals[totals.length - 1]],
    ];
    for (const [name, ink, item] of kinds) {
        if (item) {
            out.names.push(name);
            // (the colour of the kind, not that of a step with one of its own)
            out.colors.push(fillOf(input, k, o, item, statement, (_, other) => other));
            out.inks.push(ink);
        }
    }
    return out;
}

/** Lays out `{rows: [[category, group, subtotal, target, value…]], names, categoryName, formats, options}` in a `w`×`h` visual. */
export function layoutWaterfall(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    let k = lookOfInput(input);
    const lang = langOf(input);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label);
    const tx = textIn(input, "x", k.tick, k.text);
    const size = tl.set.size;
    const orientation = optEnum(o, "orientation", ORIENTATIONS, "auto");
    const statement = orientation === "statement";
    let horizontal = statement || orientation === "horizontal";
    // as many bars as the plot has the room to tell apart, a statement's rows as many as it has
    // the room to name
    const row = Math.max(tx.set.size, size) + 4;
    const most = Math.min(Math.floor(Math.max((horizontal ? h - 48 : w - 60) / (statement ? row : LEAST), statement ? 3 : 8)), MAX_STEPS);
    const items = itemsOf(input, o, lang, most, cuts);
    k = ledBy(k, o.colorBy === "category" ? items.filter((i) => i.kind === "step").map((i) => i.label) : ["Increase", "Decrease", "Total"].map((s) => word(lang, s)));
    const byName = namedInks(k);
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
    const ty = textIn(input, "y", k.tick, k.text);
    const showX = shownOr(tx, true);
    // (a statement's figures stand beside its bars: it has a scale when one is asked for)
    const showY = shownOr(ty, !statement);
    // the axis titles, drawn when their card's Title switch is on: the category field's name and
    // the measures' names
    const txt = textIn(input, "xTitle", k.tick, k.text);
    const tyt = textIn(input, "yTitle", k.tick, k.text);
    const catTitle = shownOr(txt, false) && titled(h) ? titleText(input ? input.categoryName : undefined) : "";
    const valTitle = shownOr(tyt, false) && titled(h) ? measureTitle(input) : "";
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
    const maxAbs = Math.max(Math.abs(dom.lo), Math.abs(dom.hi));
    const unit = unitIn(input, FIRST_MEASURE);
    const ticks = dom.ticks.map((t) => unit.tick(ty, t, dom.step, maxAbs, false));
    const labels = items.map((it) => labelOf(input, it, mode, lang, tl, maxAbs));
    const n = items.length;
    let gutter = 0;
    for (const t of showY ? ticks : []) {
        gutter = Math.max(gutter, est(t, ty.set.size));
    }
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
    // the legend: what a rise, a fall and a total are coloured in (a statement tells it by its signs,
    // its names and its greys, and keeps the room for its rows)
    const tg = textIn(input, "legend", k.name, k.label);
    const place = legendPlace(input, "Top", w, h);
    const { names, colors, inks } = legendItems(input, k, o, items, lang, statement);
    const lgTitle = legendTitle(input, 0);
    const listed = names.length > 0 && place !== "" && shownOr(tg, !statement);
    const side = listed ? legendAside(out, input, k, place, lgTitle, names, colors, w, h, tg, "hatch", 0, "bar", inks) : 0;
    w -= side;
    const rowH = listed && side === 0 ? legendRow(k, tg) : 0;
    const below = place === "Bottom";
    if (rowH > 0) {
        legend(out, input, k, lgTitle, names, colors, PAD, below ? legendFoot(k, tg, h) : PAD + 4, w - PAD, tg, "hatch", 0, "bar", inks);
    }
    h -= below ? rowH : 0;
    const head = PAD + (below ? 0 : rowH);
    let top = head + (header !== "" ? k.name + 8 : 0);
    if (header !== "") {
        const s = fit(header, k.name, w - 2 * PAD);
        if (s !== "") {
            out.hits.push({ row: -1, prim: p.length, kind: "variance", value: fin - target, total: fin, target });
            p.push(text(w - PAD, head + k.name / 2 + 1, s, k.name, optColor(o, "varianceColor", k.label), "end"));
        }
    }
    // left to itself it lies down when a name would be cut or left out under its bar, if each has
    // a row of its own then
    if (orientation === "auto") {
        const slot = (w - 2 * PAD - gutter - 6) / n;
        // (the room the drawing itself takes, its axis titles included)
        const rows = h - PAD - top - 8 - ty.set.size - (catTitle !== "" ? 16 : 0) - (valTitle !== "" ? 14 : 0);
        horizontal = w >= NARROW && rows / n >= row - 2 && !stands(items, labels, tx, showX, slot, w, size);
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
    const pills = k.pills ? 10 : 0;
    const lw = (s: string) => est(s, size) + pills;
    const targetFill = optColor(o, "targetFill", k.label);
    const targetW = optNum(o, "targetWidth", 1, 10, targetWidth(k));
    const targetStyle = optEnum(o, "targetStyle", GRID_STYLES, "solid");
    const connector = optColor(o, "connectorColor", linkInk(k));
    const axis = axisInk(o, k);
    // a bar's share of its slot (`barWidth`, in percent)
    const barShare = optNum(o, "barWidth", 10, 100, minimal(k) ? 60 : 68) / 100;
    if (!horizontal) {
        const x0 = PAD + gutter + 6;
        const x1 = w - PAD;
        const y1 = h - PAD - (showX ? tx.set.size : 0) - 6 - downRow;
        // in a low place the bars come before their labels
        const room = mode !== "none" && y1 - top - size - 8 >= 24;
        const pw = x1 - x0;
        // a value and its percentage too wide for a bar's place on one line take two
        const slot = pw / n;
        const stacked = (s: Said) => s.share !== "" && s.value !== "" && lw(lineOf(s)) > slot + 6 && y1 - top - 2 * size >= 48;
        const more = labels.some(stacked) ? size + 1 + pills * 0.6 : 0;
        const y0 = top + (room ? size + 8 + more : 4);
        const ph = y1 - y0;
        if (!(pw >= 20 && ph >= 20)) {
            return out;
        }
        downText(x0, x1);
        const yOf = (v: number) => y1 - ((v - dom.lo) / span) * ph;
        out.chart = [x0, y0, pw, ph];
        plotBack(p, o, x0, y0, pw, ph);
        const every = everyTick(dom, ph, ty.set.size);
        for (let i = 0; i < dom.ticks.length; i++) {
            const y = yOf(dom.ticks[i]);
            gridLine(p, o, k, x0, y, x1, y);
            if (showY && i % every === 0) {
                p.push(dressed(text(x0 - 4, y, ticks[i], ty.set.size, k.text, "end"), ty));
            }
        }
        const bw = slot * barShare;
        // a value too wide for its slot is written short (`9.9bn`) when its format only groups
        for (let i = 0; i < n && mode === "value"; i++) {
            const it = items[i];
            if (lw(lineOf(labels[i])) > slot && /^[#,0.]*$/.test(formatAt(input, FIRST_MEASURE + it.measure))) {
                const short = compact(it.value, null, lang);
                labels[i].value = it.kind === "step" ? signed(it.value, short) : short;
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
            const fill = fillOf(input, k, o, it, statement, byName);
            // its free end rounded: the top of a rise, the foot of a fall
            const sq = it.value >= 0 ? "b" : "t";
            const hit = hitOf(it, i, p.length);
            out.hits.push(hit);
            const mark = outlined(bar(k, cx - bw / 2, y, bw, bh, fill, sq), o, k);
            p.push(fall(lit && it.kind === "step" ? inked(dim(mark), "empty") : mark, o, it, lit));
            const hv = lit && it.kind === "step" ? part(it.value, it.hl) : null;
            if (hv !== null) {
                const c = yOf(it.start + hv);
                out.hits.push(Object.assign({}, hit, { prim: p.length }));
                p.push(fall(outlined(bar(k, cx - bw / 2, Math.min(a, c), bw, Math.max(Math.abs(a - c), 1), fill, sq), o, k), o, it, false));
            }
            if (connectors && i + 1 < n) {
                const ly = yOf(it.end);
                p.push(line(cx + bw / 2, ly, cx + slot - bw / 2, ly, connector, 1));
            }
            const s = labels[i];
            // the lines of the label, the nearest to its bar first
            const two = stacked(s);
            const lines = !two ? [lineOf(s)] : it.value >= 0 ? [s.share, s.value] : [s.value, s.share];
            const wide = lines.reduce((a, l) => Math.max(a, lw(l)), 0);
            const high = two ? more : 0;
            const half = wide / 2;
            // a fall's label is under its bar, over it when it would reach the names
            const up = it.value >= 0 || y + bh + 7 + high + size / 2 > y1 + 4;
            const ly = up ? y - 7 - high : y + bh + 7;
            const place = [cx - half - 1, ly - size / 2, cx + half + 1, ly + high + size / 2];
            const clear = place[0] >= -1 && place[2] <= w + 1 && !placed.some((b) => meets(b, place));
            if (room && wide > pills && wide <= slot + 6 && clear) {
                placed.push(place);
                lines.forEach((l, j) => {
                    const by = 7 + j * high;
                    const at = up ? valueLabel(p, k, cx, y, l, "n", by, size) : valueLabel(p, k, cx, y + bh, l, "s", by, size);
                    p[at] = dressed(p[at], tl);
                    if (back !== null) {
                        backLabel(p, at, back);
                    }
                });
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
    // lying: the steps top to bottom, the values along x; the names have two fifths of the width,
    // on two lines when they need more
    gutter = 0;
    for (const it of showX ? items : []) {
        gutter = Math.max(gutter, est(it.label, tx.set.size));
    }
    // a statement has its percentages in a column of their own
    const columned = statement && w >= ROOMY && labels.some((s) => s.share !== "" && s.value !== "");
    const beside = (s: Said) => (columned ? s.value : lineOf(s));
    const shares = columned ? labels.reduce((a, s) => Math.max(a, est(s.share, size)), 0) + 10 : 0;
    let right = 0;
    for (const s of labels) {
        right = Math.max(right, lw(beside(s)));
    }
    right = Math.min(right, w * (mode === "both" && w >= ROOMY ? 0.36 : 0.25));
    // the names give way to the bars, down to three tenths of the width
    gutter = Math.min(gutter, Math.max(Math.min(w - 2 * PAD - 12 - shares - right - BARS, w * NAMES), w * 0.3));
    const edge = w - (columned ? PAD + shares : 2);
    const x0 = PAD + gutter + 6;
    const x1 = w - PAD - shares - (right > 0 ? right + 6 : 0);
    const y0 = top + 2;
    const y1 = h - PAD - (showY ? ty.set.size : 0) - 6 - downRow;
    const pw = x1 - x0;
    const ph = y1 - y0;
    if (!(pw >= 20 && ph >= 20)) {
        return out;
    }
    downText(x0, x1);
    const xOf = (v: number) => x0 + ((v - dom.lo) / span) * pw;
    out.chart = [x0, y0, pw, ph];
    plotBack(p, o, x0, y0, pw, ph);
    const widest = ticks.reduce((a, s) => Math.max(a, est(s, ty.set.size)), 0);
    const apart = every(ticks.length, (dom.step / span) * pw, widest + 6);
    for (let i = 0; i < dom.ticks.length; i++) {
        const x = xOf(dom.ticks[i]);
        if (!statement || optBool(o, "gridShow", false)) {
            gridLine(p, o, k, x, y0, x, y1);
        }
        const t = ticks[i];
        const half = est(t, ty.set.size) / 2;
        if (showY && i % apart === 0) {
            p.push(dressed(text(Math.min(Math.max(x, half), w - half), y1 + 4 + ty.set.size / 2, t, ty.set.size, k.text, "middle"), ty));
        }
    }
    const slot = ph / n;
    const bh = Math.min(slot * barShare, statement ? THICKEST : Infinity);
    for (let i = 0; i < n; i++) {
        const it = items[i];
        const cy = y0 + slot * (i + 0.5);
        const a = xOf(it.start);
        const b = xOf(it.end);
        const x = Math.min(a, b);
        const bw = Math.max(Math.abs(a - b), 1);
        const fill = fillOf(input, k, o, it, statement, byName);
        const sq = it.value >= 0 ? "l" : "r";
        const hit = hitOf(it, i, p.length);
        out.hits.push(hit);
        const mark = outlined(bar(k, x, cy - bh / 2, bw, bh, fill, sq), o, k);
        p.push(fall(lit && it.kind === "step" ? inked(dim(mark), "empty") : mark, o, it, lit));
        const hv = lit && it.kind === "step" ? part(it.value, it.hl) : null;
        if (hv !== null) {
            const c = xOf(it.start + hv);
            out.hits.push(Object.assign({}, hit, { prim: p.length }));
            p.push(fall(outlined(bar(k, Math.min(a, c), cy - bh / 2, Math.max(Math.abs(a - c), 1), bh, fill, sq), o, k), o, it, false));
        }
        if (connectors && i + 1 < n) {
            const lx = xOf(it.end);
            p.push(line(lx, cy + bh / 2, lx, cy + slot - bh / 2, connector, 1));
        }
        const s = labels[i];
        // a rise's label after its bar's end; a fall's before its bar, inside the plot so it
        // keeps clear of the category names, else after the bar's other end; a statement's all
        // after their bars. Without room for both figures, the value alone
        const after = (l: string) => x + bw + 4 + lw(l) <= edge;
        const before = (l: string) => !statement && it.value < 0 && x - 4 - lw(l) >= x0 + 2;
        const both = beside(s);
        const l = s.value === "" || after(both) || before(both) ? both : s.value;
        if (l !== "" && slot >= size + 2) {
            const at = before(l) ? valueLabel(p, k, x, cy, l, "w", 4, size) : after(l) ? valueLabel(p, k, x + bw, cy, l, "e", 4, size) : -1;
            if (at >= 0) {
                p[at] = dressed(p[at], tl);
                if (back !== null) {
                    backLabel(p, at, back);
                }
            }
            if (columned && s.share !== "") {
                p.push(dressed(text(w - PAD, cy, s.share, size, k.text, "end"), tl));
            }
        }
        const names = showX && slot >= tx.set.size ? twoLines(it.label, tx.set.size, gutter + 2, slot) : [];
        // a statement's totals stand out by their names too
        const strong = statement && it.kind !== "step";
        names.forEach((name, j) => {
            const ny = cy + (j - (names.length - 1) / 2) * (tx.set.size + 1);
            p.push(dressed(textW(x0 - 6, ny, name, tx.set.size, strong ? k.label : k.text, "end", 0, strong ? 600 : 400), tx));
        });
        if (hasTarget && i === n - 1) {
            const tx = xOf(target);
            out.hits.push({ row: -1, prim: p.length, kind: "target", value: target, total: fin });
            styledLine(p, [tx, cy - bh / 2 - 4], [tx, cy + bh / 2 + 4], targetFill, targetW, targetStyle);
        }
    }
    if (statement && !showY) {
        return out;
    }
    const zx = xOf(0);
    p.push(line(zx, y0, zx, y1, axis, 1));
    return out;
}
