// BIcraft's chart pack (ROADMAP M12.3, docs/formats/chart-pack.md): what the layouts of the
// organization chart, Venn diagram, Marimekko and calendar heatmap share. This is the TypeScript
// twin of crates/render/src/chart_pack.rs: both compute the same primitives from the same input
// (`{rows, options, lang}`), held equal by the engine's golden tests
// (crates/engine/tests/report/chart_pack_tests.rs). A change here goes to the Rust too. Nothing
// here touches the browser, so the tests run the layouts under Node.
"use strict";

import { GRID_STYLES, TextOpts, dashes, dateText, dressed, fmtAuto, fmtFixed, localNum, numText, paneText, parseIso, percentText, r2, shownOr, styledLine, textOpts, unitText } from "./spec";
import { Look, clipTo, lookFlat, swatch, widthUnits } from "./runtime/style";
import { Kept, mirror, turned } from "./runtime/direction";
import { dateLabel, formatNumber } from "./runtime/format";
import { Ink, inked } from "./runtime/contrast";
import { langOf as langOfTag } from "./runtime/strings";
import { LegendView, SWATCH, legendFirst, legendRowOf, mirrorLegend } from "./runtime/legend";

export { GRID_STYLES, dashes, dateText, dressed, fmtAuto, fmtFixed, localNum, paneText, parseIso, percentText, r2, shownOr, styledLine, textOpts, unitText };

/** Text element `part`'s settings from the input's `text` (the text cards), `size` and `color` by default. */
export function textIn(input: any, part: string, size: number, color: string): TextOpts {
    return textOpts(input ? input.text : undefined, part, size, color);
}

/** The height a legend row of text `t` takes beyond the look's (larger text only). */
export function legendExtra(k: Look, t: TextOpts): number {
    return Math.max(t.set.size - k.name, 0);
}

/** A drawing primitive (`t`: rect, line, poly, circle, text), in the visual's pixels. */
export type Prim = { [key: string]: any };
/** A drawn element that belongs to data: `prim` its index, `row` its first data row (or -1). */
export type Hit = { [key: string]: any };
/** A layout's result. */
export interface Out {
    prims: Prim[];
    hits: Hit[];
    /** The primitives a visual read from right to left keeps as they are (a dial). */
    kept?: Kept[];
    /** High contrast only: the primitives drawn as outlines (a day without data, a gauge's bands). */
    hollow?: number[];
    /** High contrast only: the areas drawn filled (a gauge's value). */
    solid?: number[];
    /** The legend whose entries overflow its row. */
    legend?: LegendView;
}

/** Whether the input's visual is read from right to left (the Style card's `direction` and the host's `locale`). */
export function turnedInput(input: any): boolean {
    return turned(optionsOf(input).styleDirection, input ? input.locale : undefined);
}

/** A finished layout in the reading direction of its input, `w` pixels wide. */
export function turn(input: any, out: Out, w: number): Out {
    const rtl = turnedInput(input);
    return { prims: rtl ? mirror(out.prims, w, out.kept) : out.prims, hits: out.hits, hollow: out.hollow, solid: out.solid, legend: rtl && out.legend ? mirrorLegend(out.legend, w) : out.legend };
}

export const PAD = 8;
export const MS_PER_DAY = 86400000;

export function isObj(v: any): boolean {
    return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** A text's estimated width (no font is measured, so both drawers agree). */
export function est(s: string, size: number): number {
    return widthUnits(s) * size * 0.55;
}

/** `s` shortened with an ellipsis so its estimated width fits `width` ("" when not 2 characters fit). */
export function fit(s: string, size: number, width: number): string {
    if (est(s, size) <= width) {
        return s;
    }
    const n = Math.floor(width / (size * 0.55));
    return n < 2 ? "" : clipTo(s, n);
}

/** A cell as text: numbers as BIcraft writes them, booleans as true / false, else "". */
export function cellText(v: any): string {
    if (typeof v === "string") {
        return v;
    }
    if (typeof v === "number") {
        return isFinite(v) ? fmtAuto(v) : "";
    }
    if (typeof v === "boolean") {
        return v ? "true" : "false";
    }
    return "";
}

/** Cell `k` of a row as a label: a date written with its column's format string (the input's `formats[k]`, `dateLabel`), else as cellText writes it. */
export function cellLabel(input: any, k: number, v: any): string {
    const formats: any[] = input && Array.isArray(input.formats) ? input.formats : [];
    const f = typeof formats[k] === "string" ? Array.from(formats[k] as string).slice(0, 200).join("") : "";
    if (typeof v === "string" && f !== "") {
        const ms = parseIso(v);
        const l = ms === null ? null : dateLabel(ms, f, langOf(input));
        if (l !== null) {
            return l;
        }
    }
    // a number with the culture's marks (`1,5` in French)
    return typeof v === "number" ? localNum(cellText(v), langOf(input)) : cellText(v);
}

/** The format string of cell `k` of row `row` when its measure's is dynamic: the input's `own`, one list of a format string per row for each such cell of the rows, else null (chart_pack.rs `own_format`). */
export function ownFormat(input: any, k: number, row: number): string | null {
    const l = input && Array.isArray(input.own) ? input.own[k] : null;
    const f = Array.isArray(l) && row >= 0 ? l[row] : null;
    return typeof f === "string" ? f : null;
}

/** `v`, cell `k` of row `row`, written with its own format string (`ownFormat`), null without one. */
export function ownText(input: any, k: number, row: number, v: number): string | null {
    const f = ownFormat(input, k, row);
    return f === null || f.trim() === "" ? null : formatNumber(v, Array.from(f).slice(0, 200).join(""), langOf(input));
}

export function cellNum(v: any): number | null {
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** Whether another visual's selection highlights the visual: the input has `highlights`, the highlighted part of each row's measure (docs/formats/bicraft-visuals.md "Highlights"). */
export function highlighted(input: any): boolean {
    return !!input && Array.isArray(input.highlights);
}

/** Row `i`'s highlighted part (null: not highlighted). */
export function hlNum(input: any, i: number): number | null {
    return highlighted(input) && i >= 0 && i < input.highlights.length ? cellNum(input.highlights[i]) : null;
}

/** The input's rows (arrays), at most `max`. */
export function rowsOf(input: any, max: number): any[][] {
    const l: any[] = input && Array.isArray(input.rows) ? input.rows : [];
    const out: any[][] = [];
    for (let i = 0; i < l.length && i < max; i++) {
        out.push(Array.isArray(l[i]) ? l[i] : []);
    }
    return out;
}

export function optionsOf(input: any): any {
    return input && isObj(input.options) ? input.options : {};
}

/** The look of the visual (docs/formats/visual-look.md): its flat Style options and the input's `theme`. */
export function lookOfInput(input: any): Look {
    return lookFlat(optionsOf(input), input ? input.theme : undefined);
}

export function langOf(input: any): string {
    return langOfTag(input ? input.lang : "");
}

export function optNum(o: any, k: string, lo: number, hi: number, def: number): number {
    const v = o[k];
    return typeof v === "number" && isFinite(v) ? Math.min(Math.max(v, lo), hi) : def;
}

/** A number option within ±1e15 as set, else null (an axis end left automatic). */
export function optNumOrNull(o: any, k: string): number | null {
    const v = o[k];
    return typeof v === "number" && isFinite(v) && Math.abs(v) <= 1e15 ? v : null;
}

export function optBool(o: any, k: string, def: boolean): boolean {
    const v = o[k];
    return typeof v === "boolean" ? v : def;
}

export function optColor(o: any, k: string, def: string): string {
    const v = o[k];
    return typeof v === "string" && /^#[0-9A-Fa-f]{6}$/.test(v) ? v.toUpperCase() : def;
}

/** `s` with its ASCII letters in lower case. */
function asciiLower(s: string): string {
    return s.replace(/[A-Z]+/g, (x) => x.toLowerCase());
}

/** `named` as `texts` spell them: a name that is one of them itself, else the first of them equal to it up to the case of ASCII letters, else the name (Power BI takes the two for one value, and does not tell a visual the model's language). */
export function respelled(named: string[], texts: string[]): string[] {
    const all = new Set<string>(texts);
    if (named.every((n) => all.has(n))) {
        return named;
    }
    const low = new Map<string, string>();
    for (const t of texts) {
        const k = asciiLower(t);
        if (!low.has(k)) {
            low.set(k, t);
        }
    }
    return named.map((n) => {
        const t = all.has(n) ? n : low.get(asciiLower(n));
        return t === undefined ? n : t;
    });
}

/** A list of texts (at most `max`). */
export function optTexts(o: any, k: string, max: number): string[] {
    const v = o[k];
    const out: string[] = [];
    if (!Array.isArray(v)) {
        return out;
    }
    for (let i = 0; i < v.length && out.length < max; i++) {
        if (typeof v[i] === "string") {
            out.push(v[i]);
        }
    }
    return out;
}

export function rect(x: number, y: number, w: number, h: number, fill: string, opacity: number): Prim {
    return { t: "rect", x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill, opacity };
}

export function line(x1: number, y1: number, x2: number, y2: number, stroke: string, width: number): Prim {
    return { t: "line", x1: r2(x1), y1: r2(y1), x2: r2(x2), y2: r2(y2), stroke, width: r2(width) };
}

/** A filled polygon (a Sankey link's ribbon). */
export function poly(points: number[][], fill: string, opacity: number): Prim {
    return { t: "poly", points: points.map((q) => [r2(q[0]), r2(q[1])]), fill, opacity };
}

export function circle(cx: number, cy: number, r: number, fill: string, opacity: number): Prim {
    return { t: "circle", cx: r2(cx), cy: r2(cy), r: r2(r), fill, opacity };
}

export function text(x: number, y: number, s: string, size: number, fill: string, anchor: string): Prim {
    return { t: "text", x: r2(x), y: r2(y), text: s, size, fill, anchor, rotate: 0 };
}

function hexOf(c: string): number[] {
    const p = (i: number) => {
        const v = parseInt(c.slice(i, i + 2), 16);
        return isNaN(v) ? 0 : v;
    };
    return [p(1), p(3), p(5)];
}

export function lerpColor(a: string, b: string, t: number): string {
    const x = hexOf(a);
    const y = hexOf(b);
    const ch = (p: number, q: number) => {
        const v = Math.min(Math.max(Math.floor(p + (q - p) * t + 0.5), 0), 255);
        const h = v.toString(16).toUpperCase();
        return h.length < 2 ? "0" + h : h;
    };
    return "#" + ch(x[0], y[0]) + ch(x[1], y[1]) + ch(x[2], y[2]);
}

/** Days since 1970-01-01 of a proleptic Gregorian date. */
export function daysFromCivil(y: number, m: number, d: number): number {
    y = m <= 2 ? y - 1 : y;
    const era = Math.trunc((y >= 0 ? y : y - 399) / 400);
    const yoe = y - era * 400;
    const mp = m > 2 ? m - 3 : m + 9;
    const doy = Math.trunc((153 * mp + 2) / 5) + d - 1;
    const doe = yoe * 365 + Math.trunc(yoe / 4) - Math.trunc(yoe / 100) + doy;
    return era * 146097 + doe - 719468;
}

/** [year, month, day] of a day number. */
export function civilFromDays(z: number): number[] {
    z = z + 719468;
    const era = Math.trunc((z >= 0 ? z : z - 146096) / 146097);
    const doe = z - era * 146097;
    const yoe = Math.trunc((doe - Math.trunc(doe / 1460) + Math.trunc(doe / 36524) - Math.trunc(doe / 146096)) / 365);
    const doy = doe - (365 * yoe + Math.trunc(yoe / 4) - Math.trunc(yoe / 100));
    const mp = Math.trunc((5 * doy + 2) / 153);
    const d = doy - Math.trunc((153 * mp + 2) / 5) + 1;
    const m = mp < 10 ? mp + 3 : mp - 9;
    return [yoe + era * 400 + (m <= 2 ? 1 : 0), m, d];
}

/**
 * A legend row at `y` (swatch 10×10 and name in the legend's text `t`), from `x0`, from the entry
 * the reader scrolled to (the input's `legendFirst`) with how many are out of view when they do
 * not all fit; `ink` what tells the items apart in high contrast, the first being `from`.
 */
export function legend(out: Out, input: any, k: Look, names: string[], colors: string[], x0: number, y: number, right: number, t: TextOpts, ink: Ink["kind"], from?: number): void {
    const size = t.set.size;
    const extra = legendExtra(k, t);
    const cy = y + 5 + extra / 2;
    const at = { x0, right, top: y - 4, height: 20 + extra, bar: y + 12 + extra, gap: 14, size };
    const row = legendRowOf(names, (s) => fit(s, size, 140), at, legendFirst(input ? input.legendFirst : 0), k.text);
    for (const e of row.entries) {
        out.prims.push(inked(swatch(k, e.x, cy - 5, 10, colors[e.i]), ink, e.i + (from || 0)));
        out.prims.push(dressed(text(e.x + SWATCH, cy, e.name, size, k.label, "start"), t));
    }
    if (row.mark) {
        out.prims.push(dressed(text(row.mark.x, cy, row.mark.name, size, k.label, "start"), t));
    }
    if (row.view) {
        out.legend = row.view;
    }
}

/** One of `items` (`def` when the option is missing or not one of them). */
export function optEnum(o: any, k: string, items: string[], def: string): string {
    const v = o[k];
    return typeof v === "string" && items.indexOf(v) >= 0 ? v : def;
}

/** A text option, at most `max` characters ("" when missing). */
export function optText(o: any, k: string, max: number): string {
    const v = o[k];
    return typeof v === "string" ? Array.from(v).slice(0, max).join("") : "";
}

/** A number short enough for an axis or a label, as `lang`'s culture writes it: in thousands from 10,000, in millions or billions with its suffix (`1.5M`, `1,5 Mio.`; one decimal when not whole), else with `d` decimals (null: 0 or 2, as fmtAuto). */
export function compact(v: number, d: number | null, lang: string): string {
    const a = Math.abs(v);
    const u = a >= 1e9 ? 1e9 : a >= 1e6 ? 1e6 : a >= 1e4 ? 1e3 : 1;
    if (u === 1) {
        return numText(v, d, 1, lang);
    }
    const x = v / u;
    return numText(v, Math.abs(x - Math.floor(x)) < 1e-9 ? 0 : 1, u, lang);
}

/** A share in percent with `d` decimals: `42%`, `42,5 %` in French (a no-break space). */
export function pctLabel(v: number, d: number, lang: string): string {
    return percentText(localNum(fmtFixed(v, d), lang), lang);
}

/**
 * A gridline from (x1, y1) to (x2, y2) as the options draw it (`gridShow`, `gridColor`,
 * `gridWidth`, `gridStyle`: solid, dashed or dotted), else as the look does (solid, 1 px).
 */
export function gridLine(out: Prim[], o: any, k: Look, x1: number, y1: number, x2: number, y2: number): void {
    if (!optBool(o, "gridShow", true)) {
        return;
    }
    const c = optColor(o, "gridColor", k.grid);
    const w = optNum(o, "gridWidth", 0.5, 10, 1);
    styledLine(out, [x1, y1], [x2, y2], c, w, optEnum(o, "gridStyle", GRID_STYLES, "solid"));
}

/** The ink of an axis or zero line (`axisColor`, else the look's). */
export function axisInk(o: any, k: Look): string {
    return optColor(o, "axisColor", k.axis);
}

/** The plot area's background (`plotColor` with `plotTransparency` in percent), when one is set (`role: plot`: left out in high contrast). */
export function plotBack(out: Prim[], o: any, x: number, y: number, w: number, h: number): void {
    const c = optColor(o, "plotColor", "");
    if (c !== "") {
        const p = rect(x, y, w, h, c, r2(1 - optNum(o, "plotTransparency", 0, 100, 0) / 100));
        p.role = "plot";
        out.push(p);
    }
}

/** The input's names of its `fields` (columns of `names`), joined by commas: an axis title. */
export function namesOf(input: any, fields: number[]): string {
    const l: any[] = input && Array.isArray(input.names) ? input.names : [];
    const out: string[] = [];
    for (const i of fields) {
        if (typeof l[i] === "string" && l[i] !== "") {
            out.push(Array.from(l[i] as string).slice(0, 80).join(""));
        }
    }
    return out.join(", ");
}

/** The value axis's title `s` in a row above the plot from `top`; the row's height (0 without a title). */
export function titleAbove(out: Prim[], k: Look, s: string, t: TextOpts, top: number, w: number): number {
    if (s === "") {
        return 0;
    }
    const grow = Math.max(t.set.size - k.tick, 0);
    const f = fit(s, t.set.size, w - 2 * PAD);
    if (f !== "") {
        out.push(dressed(text(PAD, top + 6 + grow / 2, f, t.set.size, k.text, "start"), t));
    }
    return 16 + grow;
}

/** The height of the category axis's title row (0 without a title). */
export function titleRow(k: Look, s: string, t: TextOpts): number {
    return s === "" ? 0 : 14 + Math.max(t.set.size - k.tick, 0);
}

/** The category axis's title `s` between `x0` and `x1`, its row ending at `foot`. */
export function titleBelow(out: Prim[], k: Look, s: string, t: TextOpts, x0: number, x1: number, foot: number): void {
    const f = s === "" ? "" : fit(s, t.set.size, x1 - x0);
    if (f !== "") {
        out.push(dressed(text(x1, foot - 5 - Math.max(t.set.size - k.tick, 0) / 2, f, t.set.size, k.text, "end"), t));
    }
}

/** A mark with the outline the options set (`outlineShow`, `outlineColor`, `outlineWidth`). */
export function outlined(p: Prim, o: any, k: Look): Prim {
    if (optBool(o, "outlineShow", false) && (p.t === "rect" || p.t === "circle")) {
        p.stroke = optColor(o, "outlineColor", k.label);
        p.sw = r2(optNum(o, "outlineWidth", 0.5, 10, 1));
    }
    return p;
}
