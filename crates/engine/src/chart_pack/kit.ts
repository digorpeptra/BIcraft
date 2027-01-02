// BIcraft's chart pack (ROADMAP M12.3, docs/formats/chart-pack.md): what the layouts of the
// organization chart, Venn diagram, Marimekko and calendar heatmap share. This is the TypeScript
// twin of crates/render/src/chart_pack.rs: both compute the same primitives from the same input
// (`{rows, options, lang}`), held equal by the engine's golden tests
// (crates/engine/tests/report/chart_pack_tests.rs). A change here goes to the Rust too. Nothing
// here touches the browser, so the tests run the layouts under Node.
"use strict";

import { FormatUnit, compact, GRID_STYLES, TextOpts, dashes, dateText, dressed, fmtAuto, fmtFixed, localNum, paneText, parseIso, percentText, r2, shownOr, styledLine, textOpts, unitText } from "./spec";
import { Cut, MAX_ROWS, laidOver, sayCuts, sayEmpty, unplaced, unread, whyEmpty, withImages, withMarks, withRows, leaveMarks } from "./runtime/cuts";
import { LEGEND_GAP, Look, clipTo, gridOf, lookFlat, mix, widthUnits, minimal, swatch } from "./runtime/style";
import { rowColorIn } from "./runtime/fills";
import { ACCENT_RULE, Row, rowsDrawn, standOut } from "./runtime/identity";
import { owned } from "./runtime/marks";
import { Kept, mirror, shift, turned } from "./runtime/direction";
import { dateLabel, formatNumber, numberText } from "./runtime/format";
import { Ink } from "./runtime/contrast";
import { PLACES, aside, placed, sideLegend, sideWidth } from "./runtime/side_legend";
import { settle } from "./runtime/readable";
import { Table, keepsNames, put, tableOf, tagged, tagsOf, untagged } from "./runtime/value_icons";
import { legendIn } from "./runtime/room";
import { langOf as langOfTag, word } from "./runtime/strings";
import { Key, LegendView, keyOf, legendFirst, legendRowOf, legendTitleBefore, mirrorLegend, pushKey, reach, settleRow } from "./runtime/legend";
import { Described, Pass, Zones, arrange, insideOf, mirrorZones, noticeOf, passOf } from "./runtime/zones";

export { FormatUnit, GRID_STYLES, compact, dashes, dateText, dressed, fmtAuto, fmtFixed, localNum, paneText, parseIso, percentText, r2, shownOr, styledLine, textOpts, unitText };

/** Text element `part`'s settings from the input's `text` (the text cards), `size` and `color` by default. */
export function textIn(input: any, part: string, size: number, color: string): TextOpts {
    return textOpts(input ? input.text : undefined, part, size, color);
}

/** The height a legend row of text `t` takes beyond the look's (larger text only). */
export function legendExtra(k: Look, t: TextOpts): number {
    return Math.max(t.set.size - k.name, 0);
}

/** The height of a legend's row of text `t`, what follows it 11 px away. */
export function legendRow(k: Look, t: TextOpts): number {
    return 20 + LEGEND_GAP + legendExtra(k, t);
}

/** Where the legend's row at the foot of a visual `h` tall starts (`legend`'s `y`). */
export function legendFoot(k: Look, t: TextOpts, h: number): number {
    return h - PAD - 16 - legendExtra(k, t);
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
    /** The primitives from `from` on stand `by` pixels further right (a legend at the left). */
    moved?: { from: number; by: number };
    /** What a map's marks have besides their first primitive, for the one that stands out. */
    rows?: (l: Row[]) => Row[];
    /** What may stand out, where that is not the rows as they are drawn. */
    items?: (l: Row[]) => Row[];
    /** What part of the world a map shows, which its reader moves (./map `View`). */
    view?: any;
    /** What the layout leaves out past its limits. */
    cuts?: Cut[];
    /** The plot area of a visual with axes (x, y, w, h). */
    chart?: number[];
    /** The plot of a line chart (x, y, w, h), which the pointer reads at any height, and its values: their place from its corner, their line's colour and what they stand for, as a hit. */
    near?: { area: number[]; points: { x: number; y: number; color: string; hit: Hit }[] };
    /** Its legend, for a layout run for it, and where its zones stand, when one is set (./runtime/zones). */
    key?: Described;
    zones?: Zones;
    /** What is said of it on the line under the drawing, `h` the visual's height; `bare`: a visual without a drawing says nothing. */
    said?: { cuts: Cut[]; h: number; bare: boolean };
}

/**
 * The layout `lay` of an input in a visual `w`×`h`: what it leaves out, and the input's rows past
 * `max`, is said on a line under it (`turn` draws the line), for which it is laid out again a line
 * lower; an empty drawing says why it is, unless `bare` (a slicer without an item is a slicer)
 * (chart_pack.rs `layout`).
 */
export function said<T extends Out>(input: any, w: number, h: number, max: number, lay: (input: any, w: number, h: number) => T, bare?: boolean): T {
    const k = lookOfInput(input);
    const zone = noticeOf(k, w, h);
    const rows = unread(input, max);
    // Scatter+ names the points it draws, of how many, in its own note
    const own = max !== MAX_ROWS && rows !== null && rows.length > 1;
    // (the line is not worth the data it would take the room of)
    const over = (given: any) => laidOver((room) => zoned(given, k, w, h, room, lay), h, (o: T) => withMarks(withImages(withRows(o.cuts, own ? null : rows), k), o.prims, input && input.$most), (o: T) => o.hits, zone);
    let l = over(input);
    const icons = iconsIn(input, k);
    if (icons) {
        const x = over(Object.assign({}, input, { $icons: tagsOf(icons) }));
        settleBeside(l.out);
        settleBeside(x.out);
        // a name goes before its icon does
        l = keepsNames(icons, x.out.prims, l.out.prims) ? x : l;
    }
    leaveMarks(l.out.prims, input && input.$most);
    l.out.said = { cuts: l.cuts, h, bare: !!bare };
    return l.out;
}

/** The icons of the values of `input`, when look `k` has some: each row's names are its texts, its figure its one number (chart_pack.rs `icons_of`). */
function iconsIn(input: any, k: Look): Table | null {
    const text = (v: any) => typeof v === "string";
    const rows = () => {
        if (input && Array.isArray(input.body)) {
            // a matrix's lines, with their labels
            return input.body.slice(0, MAX_ROWS).filter((r: any) => r && r.total !== true && text(r.label)).map((r: any) => ({ names: [r.label], figure: null, target: null }));
        }
        return rowsOf(input, MAX_ROWS).map((r) => {
            // (of several numbers, which one would it be?)
            const numbers = r.map(cellNum).filter((n) => n !== null);
            return { names: r.filter(text).map(cellText), figure: numbers.length === 1 ? (numbers[0] as number) : null, target: null };
        });
    };
    return tableOf(k, rows, (s) => parseIso(s) !== null);
}

/** The layout `lay` of a `w`×`h` visual whose notice leaves `room` of its height, each part in its zone when one is set (./runtime/zones). */
function zoned<T extends Out>(input: any, k: Look, w: number, h: number, room: number, lay: (input: any, w: number, h: number) => T): T {
    if (!insideOf(k)) {
        return lay(input, w, room);
    }
    const pass = (p: Pass, bw: number, bh: number) => {
        const out = lay(Object.assign({}, input, { theme: Object.assign({}, input.theme, { pass: p }) }), bw, bh);
        settleBeside(out);
        return out;
    };
    return arrange(k, turnedInput(input), legendFirst(input.legendFirst), w, h, room, pass, moveRest);
}

/** Moves what stands beside a legend at the left over. */
function settleBeside(out: Out): void {
    if (out.moved) {
        shift(out.prims, out.moved.from, out.moved.by);
        if (out.chart) {
            out.chart = [out.chart[0] + out.moved.by].concat(out.chart.slice(1));
        }
        if (out.near) {
            out.near.area = [out.near.area[0] + out.moved.by].concat(out.near.area.slice(1));
        }
        out.moved = undefined;
    }
}

/** Moves the scroll bars, the map's place and what is kept as it is by (`dx`, `dy`), with the primitives. */
function moveRest(out: any, dx: number, dy: number): void {
    const by = (b: number[]) => [r2(b[0] + dx), r2(b[1] + dy), b[2], b[3]];
    const bar = (s: any) => Object.assign({}, s, { area: by(s.area), bar: by(s.bar) });
    if (Array.isArray(out.scroll)) {
        out.scroll = out.scroll.map(bar);
    } else if (out.scroll) {
        out.scroll = bar(out.scroll);
    }
    if (out.view) {
        out.view = Object.assign({}, out.view, { area: by(out.view.area) });
    }
    if (out.near) {
        out.near = { area: by(out.near.area), points: out.near.points };
    }
    if (out.kept) {
        out.kept = out.kept.map((k: Kept) => Object.assign({}, k, { cx: k.cx + dx }));
    }
}

/** Makes the drawing readable (`settle`), then draws the line of `said`, or why there is no drawing, once the drawing is in place. */
export function drawSaid(input: any, out: Out, w: number): void {
    const k = lookOfInput(input);
    const icons = iconsIn(input, k);
    let drawn: Row[] = [];
    if (k.id || icons) {
        const cells = rowsOf(input, MAX_ROWS);
        const rows = rowsDrawn(out.hits, (r) => ({ names: (cells[r] || []).map(cellText), rule: rowColorIn(input.fills, ACCENT_RULE, r) }));
        drawn = out.rows ? out.rows(rows) : rows;
        standOut(out.prims, k, out.items ? out.items(drawn) : drawn);
    }
    settle(out.prims, k, w, out.said ? out.said.h : Infinity);
    if (icons) {
        out.kept = out.kept || [];
        put(out.prims, k, icons, w, out.said ? out.said.h : Infinity, drawn, out.kept);
        out.hits = untagged(out.hits);
        out.legend = untagged(out.legend);
    }
    if (!out.said) {
        return;
    }
    const { cuts, h, bare } = out.said;
    const why = whyEmpty(out.cuts);
    const given = input ? input.rows || input.body : null;
    const items = Array.isArray(given) ? given.length : 0;
    // (a matrix's headers are not its data)
    const none = unplaced(out.cuts, out.hits.some((x) => x.part !== "col" && x.part !== "corner"), items, w, h);
    if (why !== null || none) {
        out.prims.length = 0;
        out.hits.length = 0;
        // (a table's scroll bars are a list, a gauge has one)
        const bars = (out as any).scroll;
        (out as any).scroll = Array.isArray(bars) ? [] : null;
        out.hollow = out.solid = out.legend = out.view = out.zones = out.near = undefined;
    } else if (cuts.length > 0) {
        sayCuts(cuts, out.prims, k, langOf(input), w, h, noticeOf(k, w, h));
    }
    if (!bare || none) {
        sayEmpty(why, out.prims, k, langOf(input), w, h, items);
    }
}

/** Each text's place among `most`, in the order seen: when there are more, those past the first `most - 1` share the last place, Other; `more` how many they are (0: every text has its own) (chart_pack.rs `places_of`). */
export function placesOf(texts: string[], most: number): { at: Map<string, number>; more: number } {
    const at = new Map<string, number>();
    for (const t of texts) {
        if (!at.has(t)) {
            at.set(t, at.size);
        }
    }
    if (at.size <= most) {
        return { at, more: 0 };
    }
    const more = at.size - (most - 1);
    at.forEach((i, t) => at.set(t, Math.min(i, most - 1)));
    return { at, more };
}

/** The colour of what is grouped as Other: a grey of the look. */
export function otherInk(k: Look): string {
    return mix(k.text, k.surface, 0.5);
}

/** The ink of a line between two marks that belong together (a waterfall's steps, a parent and its children): grey, and read at 3:1 at least (chart_pack.rs `link_ink`). */
export function linkInk(k: Look): string {
    return minimal(k) ? k.axis : mix(k.text, k.surface, 0.25);
}

/** Whether the input's visual is read from right to left (the Style card's `direction` and the host's `locale`). */
export function turnedInput(input: any): boolean {
    return turned(optionsOf(input).styleDirection, input ? input.locale : undefined);
}

/** A finished layout in the reading direction of its input, `w` pixels wide. */
export function turn(input: any, out: Out, w: number): Out {
    settleBeside(out);
    drawSaid(input, out, w);
    const rtl = turnedInput(input);
    if (rtl && out.zones) {
        out.zones = mirrorZones(out.zones, w);
    }
    if (rtl && out.view) {
        const a = out.view.area;
        out.view = Object.assign({}, out.view, { area: [r2(w - a[0] - a[2]), a[1], a[2], a[3]] });
    }
    if (rtl && out.near) {
        const [x, y, wide, high] = out.near.area;
        out.near = { area: [w - x - wide, y, wide, high], points: out.near.points.map((q) => Object.assign({}, q, { x: wide - q.x })) };
    }
    return { near: out.near, prims: rtl ? mirror(out.prims, w, out.kept) : out.prims, hits: out.hits, hollow: out.hollow, solid: out.solid, legend: rtl && out.legend ? mirrorLegend(out.legend, w) : out.legend, view: out.view, zones: out.zones };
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

/** `s` whole in `width` pixels, on two lines cut at a space when one is too short and `high` pixels hold them, the last shortened when they are too short too (chart_pack.rs `two_lines`). */
export function twoLines(s: string, size: number, width: number, high: number): string[] {
    if (est(s, size) > width && high >= 2 * size + 1) {
        // the last space the first line holds
        let cut = -1;
        for (let i = s.indexOf(" "); i >= 0 && est(s.slice(0, i), size) <= width; i = s.indexOf(" ", i + 1)) {
            cut = i;
        }
        const b = cut >= 0 && s.slice(0, cut).trim() !== "" ? fit(s.slice(cut).replace(/^\s+/, ""), size, width) : "";
        if (b !== "") {
            return [s.slice(0, cut), b];
        }
    }
    const one = fit(s, size, width);
    return one === "" ? [] : [one];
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

/** Whether the input names the field of cell `k` (its `names`, or `categoryName` for the first cell when the names are those of a role of several fields). */
export function named(input: any, k: number): boolean {
    const some = (v: any) => typeof v === "string" && v !== "";
    if (input && input.categoryName !== undefined) {
        return k === 0 && some(input.categoryName);
    }
    return !!input && Array.isArray(input.names) && some(input.names[k]);
}

/** Cell `k` of a row as a label: a date written with its column's format string (the input's `formats[k]`, `dateLabel`), else as cellText writes it. */
export function cellLabel(input: any, k: number, v: any): string {
    // a blank of a field that is there (an unbound role has no name)
    if ((v === null || v === undefined) && named(input, k)) {
        return word(langOf(input), "(Blank)");
    }
    const formats: any[] = input && Array.isArray(input.formats) ? input.formats : [];
    const f = typeof formats[k] === "string" ? Array.from(formats[k] as string).slice(0, 200).join("") : "";
    if (typeof v === "string" && f !== "") {
        const ms = parseIso(v);
        const l = ms === null ? null : dateLabel(ms, f, langOf(input));
        if (l !== null) {
            return l;
        }
    }
    if (typeof v === "string") {
        return tagged(input ? input.$icons : null, v, cellText(v));
    }
    if (typeof v !== "number") {
        return cellText(v);
    }
    const s = isFinite(v) ? numberText(v, f, langOf(input)) : null;
    // a number without a format with the culture's marks (`1,5` in French)
    return s !== null ? s : localNum(cellText(v), langOf(input));
}

/** The format string of cell `k` of row `row` when its measure's is dynamic: the input's `own`, one list of a format string per row for each such cell of the rows, else null (chart_pack.rs `own_format`). */
export function ownFormat(input: any, k: number, row: number): string | null {
    const l = input && Array.isArray(input.own) ? input.own[k] : null;
    const f = Array.isArray(l) && row >= 0 ? l[row] : null;
    return typeof f === "string" ? f : null;
}

/** What the format string of cell `k` says of the numbers written short or on an axis. */
export function unitIn(input: any, k: number): FormatUnit {
    return new FormatUnit(formatIn(input, k), langOf(input));
}

/** The format string of cell `k` of the input's rows ("": none; chart_pack.rs `format_in`). */
export function formatIn(input: any, k: number): string {
    const f = input && Array.isArray(input.formats) ? input.formats[k] : "";
    return typeof f === "string" ? f : "";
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
/** What two spellings of one value have in common, as the model stores them (`TextIdentity` in crates/collation): in en-US the ASCII letters in lower case, elsewhere all of them as language `lang` writes them (a Turkish `I` is `ı`); "": unknown, a report BIcraft has not edited since. */
export function spellingKey(s: string, lang: string): string {
    if (lang === "" || lang.toLowerCase() === "en-us") {
        return asciiLower(s);
    }
    try {
        return s.toLocaleLowerCase(lang);
    } catch (_) {
        // (no language of that name)
        return asciiLower(s);
    }
}

function asciiLower(s: string): string {
    return s.replace(/[A-Z]+/g, (x) => x.toLowerCase());
}

/** `named` as `texts` spell them: a name that is one of them itself, else the first of them that the model's language `lang` takes for the same value (`spellingKey`), else the name. */
export function respelled(named: string[], texts: string[], lang: string): string[] {
    if (named.length === 0) {
        return named;
    }
    const all = new Set<string>(texts);
    if (named.every((n) => all.has(n))) {
        return named;
    }
    const low = new Map<string, string>();
    for (const t of texts) {
        const k = spellingKey(t, lang);
        if (!low.has(k)) {
            low.set(k, t);
        }
    }
    return named.map((n) => {
        const t = all.has(n) ? n : low.get(spellingKey(n, lang));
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
 * A legend row at `y` (swatch in the shape `key`, by default its ink's, and name in the legend's text `t`), from `x0`, after the
 * legend's `title` (""), from the entry the reader scrolled to (the input's `legendFirst`) with
 * how many are out of view when they do not all fit; `ink` what tells the items apart in high
 * contrast, the first being `from`.
 */
export function legend(out: Out, input: any, k: Look, title: string, names: string[], colors: string[], x0: number, y: number, right: number, t: TextOpts, ink: Ink["kind"], from?: number, key?: Key, inks?: number[]): void {
    const shape = key || keyOf(ink);
    // (a layout run for its legend alone: the row's own place)
    describe(out, k, optEnum(optionsOf(input), "legendPosition", PLACES, "Top") === "Bottom" ? "Bottom" : "Top", title, names, colors, t, shape, (i) => ({ kind: ink, n: inks ? inks[i] : i + (from || 0) }));
    const start = out.prims.length;
    const size = t.set.size;
    const extra = legendExtra(k, t);
    const cy = y + 5 + extra / 2;
    const at = { x0: titleBefore(out.prims, k, title, x0, cy, right, t), right, top: y - 4, height: 20 + extra, bar: y + 12 + extra, gap: 14, size, key: reach(shape) };
    const row = legendRowOf(names, (s) => fit(s, size, 140), at, legendFirst(input ? input.legendFirst : 0), k.text);
    if (row.squeezed && !k.earlier && title !== "") {
        // the title left too little room for the entries: the entries alone
        out.prims.length = start;
        return legend(out, input, k, "", names, colors, x0, y, right, t, ink, from, key, inks);
    }
    for (const e of row.entries) {
        pushKey(out.prims, k, shape, e.x, cy, colors[e.i], ink, inks ? inks[e.i] : e.i + (from || 0));
        out.prims.push(dressed(text(e.x + at.key, cy, e.name, size, k.label, "start"), t));
    }
    if (row.mark) {
        out.prims.push(dressed(text(row.mark.x, cy, row.mark.name, size, k.label, "start"), t));
    }
    settleRow(out.prims, start, row.end, right, k);
    if (row.view) {
        out.legend = row.view;
    }
}

/** A legend's title before its items, its middle at `cy`, when it fits; where the items start. */
export function titleBefore(out: Prim[], k: Look, title: string, x0: number, cy: number, right: number, t: TextOpts): number {
    return legendTitleBefore(out, k, title, x0, cy, right, t.set.size, (p) => dressed(p, t));
}

/** The legend's place in the input's options (`legendPosition`, else `def`), before the layout is turned, in a `w`×`h` visual ("": it has no room, `legendIn`). */
export function legendPlace(input: any, def: string, w: number, h: number): string {
    // (a chart run alone: its legend stands in its own zone)
    return passOf(input && input.theme) === "chart" ? "" : legendIn(placed(optEnum(optionsOf(input), "legendPosition", PLACES, def), turnedInput(input)), w, h);
}

/** The legend's title: the text set (`legendTitle`), else field `field`'s name; "" while its switch (`legendTitleShow`) is off. */
export function legendTitle(input: any, field: number): string {
    const o = optionsOf(input);
    if (!optBool(o, "legendTitleShow", false)) {
        return "";
    }
    const own = optText(o, "legendTitle", 200).trim();
    return own !== "" ? own : namesOf(input, [field]);
}

/** Draws the legend at the left or right (`place`) of a visual `w` by `h` and moves over what is drawn after it; the width it takes (0: at the top or bottom, or no room). */
export function legendAside(out: Out, input: any, k: Look, place: string, title: string, names: string[], colors: string[], w: number, h: number, t: TextOpts, ink: Ink["kind"], from?: number, key?: Key, inks?: number[]): number {
    const shape = key || keyOf(ink);
    if (aside(place)) {
        describe(out, k, place, title, names, colors, t, shape, (i) => ({ kind: ink, n: inks ? inks[i] : i + (from || 0) }));
    }
    const wide = aside(place) ? sideWidth(title, names, shape, t.set.size, w) : 0;
    if (wide > 0) {
        const view = sideLegend(out.prims, k, place, wide, title, names, colors, shape, t.set.size, k.label, w, h, (p) => dressed(p, t), (i) => ({ kind: ink, n: inks ? inks[i] : i + (from || 0) }), legendFirst(input ? input.legendFirst : 0));
        out.legend = view === null ? undefined : view;
        beside(out, place, wide);
    }
    return wide;
}

/** Notes the legend `title` over `names`, at `place`, for a layout run for it. */
export function describe(out: Out, k: Look, place: string, title: string, names: string[], colors: string[], t: TextOpts, key: Key, ink: (i: number) => Ink): void {
    if (k.pass === "key" && !out.key) {
        const items = names.map((name, i) => ({ name, color: colors[i], ink: ink(i).kind, n: ink(i).n }));
        out.key = { title, items, key, size: t.set.size, ink: k.label, dress: (p) => dressed(p, t), place };
    }
}

/** What is drawn from now on stands beside a column `wide` pixels wide at `place`. */
export function beside(out: Out, place: string, wide: number): void {
    if (place === "Left") {
        out.moved = { from: out.prims.length, by: wide };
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

/** A share in percent with `d` decimals: `42%`, `42,5 %` in French (a no-break space). */
export function pctLabel(v: number, d: number, lang: string): string {
    return percentText(localNum(fmtFixed(v, d), lang), lang);
}

/**
 * A gridline from (x1, y1) to (x2, y2) as the options draw it (`gridShow`, `gridColor`,
 * `gridWidth`, `gridStyle`: solid, dashed or dotted), else as the look does (solid, 1 px, or as its
 * identity says).
 */
export function gridLine(out: Prim[], o: any, k: Look, x1: number, y1: number, x2: number, y2: number): void {
    const g = gridOf(k);
    if (!optBool(o, "gridShow", g.show)) {
        return;
    }
    const c = optColor(o, "gridColor", k.grid);
    const w = optNum(o, "gridWidth", 0.5, 10, g.width);
    styledLine(out, [x1, y1], [x2, y2], c, w, optEnum(o, "gridStyle", GRID_STYLES, g.style));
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
        owned(p);
    }
    return p;
}
