// The BIcraft Spec visual's chart spec (docs/formats/spec-visual.md): parsing, defaults and the
// layout into drawing primitives. This is the TypeScript twin of BIcraft's renderer
// (crates/render/src/spec.rs): both compute the same primitives from the same spec and data, and
// the engine's golden tests compare them (crates/engine/tests/report/spec_visual_tests.rs). A
// change here goes to the Rust too. Widths are estimated from character counts, numbers and dates
// are formatted by our own code, so both agree to the hundredth of a pixel.
"use strict";

import { DIRECTIONS, mirror, turned } from "./runtime/direction";
import { dateLabel, formatNumber, numberText, shapeOf, tickText } from "./runtime/format";
import { cultureOf, langOf, word } from "./runtime/strings";
import { Ink, inked } from "./runtime/contrast";
import { nothing, roomOver, sayCuts, sayEmpty, unitCut, unplaced, unread, whyEmpty, withImages, withRows } from "./runtime/cuts";
import { Key, LegendView, keyOf, legendFirst, legendRowOf, legendTitleBefore, mirrorLegend, pushKey, reach, settleRow } from "./runtime/legend";
import { Clear } from "./runtime/clear";
import { Taken, everyTick, legendIn, nameIn, titled } from "./runtime/room";
import { settle } from "./runtime/readable";
import { aside, placed, sideLegend, sideWidth } from "./runtime/side_legend";
import { Described, Drawing, Pass, Zones, arrange, insideOf, mirrorZones, noticeOf } from "./runtime/zones";
import { ALIGNS, LEGEND_GAP, Look, PALETTES, PRESETS, along, bar, bold, clipTo, dim, dot, estW, gridOf, ledBy, lineWidth, lookOf, minimal, onColor, part, pushCard, radius, tile, valueLabel, widthUnits } from "./runtime/style";
import { Row, rowsDrawn, standOut } from "./runtime/identity";
import { Table, Tags, keepsNames, put, repeatIcons, tableOf, tagged, tagsOf, untagged } from "./runtime/value_icons";
import { marked, ownInk, owned } from "./runtime/marks";
import { namedInks } from "./runtime/named";

export const SPEC_VERSION = 1;
export const MAX_SPEC_BYTES = 32 * 1024;
const MAX_MARKS = 16;
const MAX_VALUES = 16;
export const MAX_ROWS = 1000;
const MAX_PALETTE = 32;
const MAX_TEXT = 200;
const MARK_TYPES = ["bar", "line", "point", "area", "text", "rule", "rect"];
const DEFAULT_PALETTE = ["#1F6F8B", "#E07A1F", "#5A9E3A", "#C23B5A", "#7A5BA8", "#2E9C9C", "#B08A1E", "#6B6B6B"];
const VALUE_RANGE = ["#D6E6EE", "#1F6F8B"];
/** The colour of a palette slot that is missing (never drawn: palettes are not empty). */
const TEXT = "#555555";
const MS_PER_DAY = 86400000;
const MAX_TICKS = 50;
/** Most small-multiple panels drawn (the rest are named in the notice line). */
const MAX_PANELS = 36;
/** Most columns of a small-multiple grid. */
const MAX_FACET_COLUMNS = 12;
/** Most points of a line drawn with a marker on each (Modern and Bold). */
const MAX_LINE_DOTS = 40;
/** Most marks once every bound measure is drawn as its own series ("Series" in spec-visual.md). */
const MAX_SERIES_MARKS = 64;
/** The text elements of `spec.text` and their settings (docs/formats/spec-visual.md "Text"). */
const TEXT_PARTS = ["labels", "x", "y", "xTitle", "yTitle", "legend"];
const TEXT_KEYS = ["show", "size", "family", "color", "bold", "italic", "underline"];
/** The legend's places in `spec.legendPosition`. */
const LEGEND_PLACES = ["top", "bottom", "left", "right"];
/** Display units: 0 automatic, 1 none, then thousands to trillions. */
export const UNITS = [0, 1, 1000, 1000000, 1000000000, 1000000000000];

// ---------------------------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------------------------

/** A field: the category (`k: "c"`) or the measure at index `i` of the values role. */
export interface Ref { k: "c" | "v"; i: number; }
/** A position encoding: a field, a number or a text. */
export interface Enc { f?: Ref; n?: number; s?: string; }
export interface Color { fixed?: string; byCategory?: boolean; byValue?: Ref; range?: string[]; }
export interface Size { fixed?: number; byValue?: Ref; range?: number[]; }
export interface Mark {
    kind: string;
    name: string | null;
    x: Enc | null;
    y: Enc | null;
    x2: Enc | null;
    y2: Enc | null;
    color: Color | null;
    size: Size | null;
    label: Ref | null;
    opacity: number;
    decimals: number | null;
    /** A bar, area or line stacked on the stacked marks of its kind before it (positive values above, negative below). */
    stack: boolean;
    /** A stacked mark of a 100 % stack: segments are shares of the row's stacked values. */
    percent: boolean;
    /** `y` (and `y2`) read on the right axis (`spec.y2`). */
    right: boolean;
}
/** A band scale's row order: by a field (null: by the first stacked kind's total), ascending or descending. */
export interface Sort { by: Ref | null; descending: boolean; }
/** Small multiples (docs/formats/spec-visual.md "Small multiples"): the grid's columns (null: about a square grid) and whether each panel has scales of its own. */
export interface Facet { columns: number | null; independent: boolean; }
export interface Axis {
    scale: string;
    axis: boolean;
    title: string | null;
    grid: boolean;
    min: number | null;
    max: number | null;
    zero: boolean;
    padding: number;
    /** The order of a band scale's rows (null: the data view's). */
    sort: Sort | null;
}
/** How the gridlines are drawn (`spec.grid`; a null colour: the look's), whichever axis draws them. */
export interface GridLook { color: string | null; width: number; style: string; }
/** The plot area's background (`spec.plotArea`; a null colour: none) and its transparency in percent. */
export interface PlotLook { color: string | null; transparency: number; }
/** The border of the bars, rectangles and points (`spec.outline`; a null colour: the look's). */
export interface OutlineLook { show: boolean; color: string | null; width: number; }
export interface Spec {
    padding: number;
    palette: string[];
    /** The spec gives its palette (else the look's: the report theme's or BIcraft's). */
    ownPalette: boolean;
    /** The Style options (docs/formats/visual-look.md), checked; `{}` when not given. */
    style: any;
    /** The text settings by element (`labels`, `x`, `y`, `xTitle`, `yTitle`, `legend`), checked; `{}` when not given. */
    text: any;
    x: Axis;
    y: Axis;
    /** The right axis of the marks whose `y` says `"axis": "right"`. */
    y2: Axis;
    legend: boolean | null;
    /** The legend is under the plot (`legendPosition` bottom). */
    legendBelow: boolean;
    /** The side the legend stands at (`Left` or `Right`; "": at the top or under the plot). */
    legendSide: string;
    /** Where the legend stands along its side (`legendAlign`; null: at its start). */
    legendAlign: number | null;
    /** The legend's title (`legendTitle`): drawn when `show`; without a text the category field's name, where the legend names categories. */
    legendTitle: { show: boolean; text: string };
    grid: GridLook;
    /** The X axis's line (null: the look's). */
    axisColor: string | null;
    plotArea: PlotLook;
    outline: OutlineLook;
    marks: Mark[];
    /** The small multiples' options (panels are drawn when the `facet` role has a field). */
    facet: Facet;
}
/** A category value: text, number or date (milliseconds, the value's own clock). */
export interface Cat { kind: "text" | "num" | "date"; s: string; n: number; }
/** The rows, the category column's format string (its dates are labelled with it) and the labels' language (one of the catalogue's). */
export interface SpecData {
    cats: Cat[];
    values: (number | null)[][];
    catFormat: string;
    lang: string;
    /** The host's locale tag itself, which `style.direction: auto` follows. */
    locale?: string;
    /** The highlighted part of each value, by value column then row (the data view's `highlights`: docs/formats/bicraft-visuals.md "Highlights"); absent or empty when nothing is highlighted. */
    highlights?: (number | null)[][];
    /** The place of each row's category among those of every panel, in a small multiple with its own scales: a category has one colour in all of them. Absent or empty: the row's own place. */
    tints?: number[];
    /** The category field's name and each value field's name (series names and default axis titles). */
    catName?: string;
    names?: string[];
    /** The `facet` role's value of each row (absent or empty: no small multiples). */
    facets?: Cat[];
    /** That column's format string. */
    facetFormat?: string;
    /** The text of each value cell that is not a number (a measure returning text), by value column then row; absent or empty when every value is a number or blank. A text mark's label shows it (G146). */
    texts?: (string | null)[][];
    /** The legend's first entry, as the reader scrolled it. */
    legendFirst?: number;
    /** Each value's own format string, when its measure's is dynamic, by value column then row; absent or empty without one. */
    formats?: (string | null)[][];
    /** The format string of each value column. */
    valueFormats?: string[];
    /** How many rows are read, and of how many when that is known, when some are not. */
    unread?: number[] | null;
    /** The tags of its values that have an icon (./runtime/value_icons). */
    tags?: Tags;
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

/** What a layout says besides its primitives and points: the legend whose entries overflow its row. */
export interface Extra {
    legend?: LegendView | null;
    /** The plot area (x, y, w, h), the legend, for a layout run for it, and where the zones stand, when one is set (./runtime/zones). */
    chart?: number[];
    key?: Described;
    zones?: Zones;
}
export type Prim = { [key: string]: any };
/**
 * A data point the layout drew, for the visual's interactions only (not part of the layout the
 * Rust twin computes): its row (category index) and the index of its primitive in the output, or
 * for a vertex of a line or area (`prim` −1) its position; `label` for a value label.
 */
export interface Hit { row: number; prim: number; x?: number; y?: number; label?: boolean; fade?: boolean; /** Of a line or an area: its colour and its plot's left, top, right and bottom edges, from the point. */ line?: { color: string; reach: number[] }; }

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

/**
 * A fault of the spec at the place `at` ("" for the whole of it): an Error whose message is in English, with what
 * `faultText` writes it from in another language (`key`, a phrase of the catalogue, and its `args`).
 */
function fault(key: string, at: string, ...args: (string | number)[]): Error {
    const said = word("en", key, ...args);
    return Object.assign(new Error(at === "" ? said : `${at}: ${said}`), { key, at, args });
}

function isObj(v: any): boolean {
    return v !== null && typeof v === "object" && !Array.isArray(v);
}

function chars(s: string): number {
    return Array.from(s).length;
}

function keys(o: any, allowed: string[], at: string): void {
    for (const k of Object.keys(o)) {
        if (allowed.indexOf(k) < 0) {
            throw fault("unknown key `{0}` (allowed: {1})", at, clip(k, 40), allowed.join(", "));
        }
    }
}

function textOf(v: any, at: string): string {
    if (typeof v !== "string") {
        throw fault("a string is needed", at);
    }
    if (chars(v) > MAX_TEXT || /[\u0000-\u001f\u007f-\u009f]/.test(v)) {
        throw fault("at most {0} characters, without control characters", at, MAX_TEXT);
    }
    return v;
}

function numOf(v: any, at: string, lo: number, hi: number): number {
    if (typeof v !== "number" || !isFinite(v) || v < lo || v > hi) {
        throw fault("a number from {0} to {1} is needed", at, lo, hi);
    }
    return v;
}

function boolOf(v: any, at: string): boolean {
    if (typeof v !== "boolean") {
        throw fault("true or false is needed", at);
    }
    return v;
}

function colorOf(v: any, at: string): string {
    if (typeof v === "string" && /^#[0-9A-Fa-f]{6}$/.test(v)) {
        return v.toUpperCase();
    }
    throw fault("a colour as #RRGGBB is needed", at);
}

export function parseRef(s: string): Ref | null {
    if (s === "category") {
        return { k: "c", i: 0 };
    }
    if (s === "value") {
        return { k: "v", i: 0 };
    }
    const m = /^value\.([0-9]{1,2})$/.exec(s);
    if (!m) {
        return null;
    }
    const i = parseInt(m[1], 10);
    return i < MAX_VALUES ? { k: "v", i } : null;
}

function refOf(v: any, at: string): Ref {
    const r = typeof v === "string" ? parseRef(v) : null;
    if (!r) {
        throw fault("a field is `category`, `value` (the first measure) or `value.N` (N from 0 to {0})", at, MAX_VALUES - 1);
    }
    return r;
}

/** A position encoding; `axis`: whether it may name its y axis (a mark's `y`). */
function encOf(v: any, at: string, axis: boolean): Enc {
    if (typeof v === "string") {
        return { f: refOf(v, at) };
    }
    if (isObj(v)) {
        keys(v, axis ? ["field", "value", "axis"] : ["field", "value"], at);
        const hasF = v.field !== undefined;
        const hasV = v.value !== undefined;
        if (hasF && !hasV) {
            return { f: refOf(v.field, `${at}.field`) };
        }
        if (!hasF && hasV) {
            if (typeof v.value === "string") {
                return { s: textOf(v.value, at) };
            }
            return { n: numOf(v.value, `${at}.value`, -1e15, 1e15) };
        }
        throw fault("give `field` or `value`", at);
    }
    throw fault("a field name or {field} / {value} is needed", at);
}

function markOf(v: any, i: number): Mark {
    const at = `marks[${i}]`;
    if (!isObj(v)) {
        throw fault("an object is needed", at);
    }
    keys(v, ["type", "name", "x", "y", "x2", "y2", "color", "size", "label", "opacity", "decimals", "stack"], at);
    const kind = v.type;
    if (typeof kind !== "string" || MARK_TYPES.indexOf(kind) < 0) {
        throw fault("one of {0}", `${at}.type`, MARK_TYPES.join(", "));
    }
    const enc = (k: string): Enc | null => (v[k] === undefined ? null : encOf(v[k], `${at}.${k}`, k === "y"));
    const rule = kind === "rule";
    let x = enc("x");
    if (x === null && !rule) {
        x = { f: { k: "c", i: 0 } };
    }
    let y = enc("y");
    if (y === null && !rule) {
        y = { f: { k: "v", i: 0 } };
    }
    if (rule && (x !== null) === (y !== null)) {
        throw fault("a rule takes `x` (a vertical line) or `y` (a horizontal one)", at);
    }
    let color: Color | null = null;
    if (v.color !== undefined) {
        const cat = `${at}.color`;
        if (typeof v.color === "string") {
            color = { fixed: colorOf(v.color, cat) };
        } else if (isObj(v.color)) {
            keys(v.color, ["field", "range"], cat);
            const f = refOf(v.color.field === undefined ? null : v.color.field, `${cat}.field`);
            if (f.k === "c") {
                if (v.color.range !== undefined) {
                    throw fault("colours by category come from the palette (no range)", cat);
                }
                color = { byCategory: true };
            } else {
                let range = VALUE_RANGE.slice();
                if (v.color.range !== undefined) {
                    const l = v.color.range;
                    if (!Array.isArray(l) || l.length !== 2) {
                        throw fault("two colours are needed", `${cat}.range`);
                    }
                    range = [colorOf(l[0], `${cat}.range[0]`), colorOf(l[1], `${cat}.range[1]`)];
                }
                color = { byValue: f, range };
            }
        } else {
            throw fault("#RRGGBB or {field, range?} is needed", `${at}.color`);
        }
    }
    let size: Size | null = null;
    if (v.size !== undefined) {
        const sat = `${at}.size`;
        if (isObj(v.size)) {
            keys(v.size, ["field", "range"], sat);
            const r = refOf(v.size.field === undefined ? null : v.size.field, `${sat}.field`);
            if (r.k === "c") {
                throw fault("a size comes from a measure", `${sat}.field`);
            }
            let range = [3, 12];
            if (v.size.range !== undefined) {
                const l = v.size.range;
                if (!Array.isArray(l) || l.length !== 2) {
                    throw fault("two numbers are needed", `${sat}.range`);
                }
                range = [numOf(l[0], `${sat}.range[0]`, 0, 200), numOf(l[1], `${sat}.range[1]`, 0, 200)];
            }
            size = { byValue: r, range };
        } else {
            size = { fixed: numOf(v.size, sat, 0, 200) };
        }
    }
    const label = v.label === undefined ? null : refOf(v.label, `${at}.label`);
    if (kind === "text" && label === null) {
        throw fault("a text mark needs `label` (the field it writes)", at);
    }
    let opacity = kind === "area" ? 0.35 : 1;
    if (v.opacity !== undefined) {
        opacity = numOf(v.opacity, `${at}.opacity`, 0, 1);
    }
    const decimals = v.decimals === undefined ? null : Math.floor(numOf(v.decimals, `${at}.decimals`, 0, 6));
    let name = v.name === undefined ? null : textOf(v.name, `${at}.name`);
    if (name !== null && name.trim() === "") {
        name = null;
    }
    let stack = false;
    let percent = false;
    if (v.stack === "percent") {
        stack = true;
        percent = true;
    } else if (typeof v.stack === "boolean") {
        stack = v.stack;
    } else if (v.stack !== undefined) {
        throw fault("true, false or \"percent\" (a 100 % stack)", `${at}.stack`);
    }
    let right = false;
    const ax = isObj(v.y) ? v.y.axis : undefined;
    if (ax !== undefined) {
        if (ax === "right") {
            right = true;
        } else if (ax !== "left") {
            throw fault("left or right", `${at}.y.axis`);
        }
    }
    if (stack && kind !== "bar" && kind !== "area" && kind !== "line") {
        throw fault("only bars, areas and lines stack", `${at}.stack`);
    }
    if (right && stack) {
        throw fault("stacked marks use the left axis", `${at}.y.axis`);
    }
    if (stack && (!y || !y.f || y.f.k !== "v" || v.y2 !== undefined)) {
        throw fault("a stacked mark takes `y` as a measure and no `y2`", at);
    }
    if (stack && kind !== "bar" && (!x || !x.f || x.f.k !== "c")) {
        throw fault("a stacked area or line takes `x` as the category", `${at}.x`);
    }
    return { kind, name, x, y, x2: enc("x2"), y2: enc("y2"), color, size, label, opacity, decimals, stack, percent, right };
}

function axisOf(v: any, at: string, isX: boolean): Axis {
    const a: Axis = {
        scale: isX ? "band" : "linear",
        axis: true,
        title: null,
        grid: !isX,
        min: null,
        max: null,
        zero: !isX,
        padding: 0.2,
        sort: null,
    };
    if (v === undefined) {
        return a;
    }
    if (!isObj(v)) {
        throw fault("an object is needed", at);
    }
    keys(v, ["scale", "axis", "title", "grid", "min", "max", "zero", "padding", "sort"], at);
    if (v.scale !== undefined) {
        const s = v.scale;
        if (isX && (s === "band" || s === "linear" || s === "time")) {
            a.scale = s;
        } else if (!isX && s === "linear") {
            a.scale = s;
        } else if (isX) {
            throw fault("band, linear or time", `${at}.scale`);
        } else {
            throw fault("the y scale is linear", `${at}.scale`);
        }
    }
    if (v.axis !== undefined) {
        a.axis = boolOf(v.axis, `${at}.axis`);
    }
    if (v.title !== undefined) {
        const t = textOf(v.title, `${at}.title`);
        a.title = t.trim() === "" ? null : t;
    }
    if (v.grid !== undefined) {
        a.grid = boolOf(v.grid, `${at}.grid`);
    }
    if (v.zero !== undefined) {
        a.zero = boolOf(v.zero, `${at}.zero`);
    }
    if (v.min !== undefined) {
        a.min = numOf(v.min, `${at}.min`, -1e15, 1e15);
    }
    if (v.max !== undefined) {
        a.max = numOf(v.max, `${at}.max`, -1e15, 1e15);
    }
    if (v.padding !== undefined) {
        a.padding = numOf(v.padding, `${at}.padding`, 0, 0.9);
    }
    if (v.sort !== undefined) {
        const sat = `${at}.sort`;
        if (!isX) {
            throw fault("only the x axis sorts its categories", sat);
        }
        if (!isObj(v.sort)) {
            throw fault("{field, order?} is needed", sat);
        }
        keys(v.sort, ["field", "order"], sat);
        let by: Ref | null = null;
        if (v.sort.field !== "stack") {
            by = typeof v.sort.field === "string" ? parseRef(v.sort.field) : null;
            if (by === null) {
                throw fault("`category`, `value`, `value.N` (N from 0 to {0}) or `stack` (the total of the stack)", `${sat}.field`, MAX_VALUES - 1);
            }
        }
        const o = v.sort.order;
        if (o !== undefined && o !== "ascending" && o !== "descending") {
            throw fault("ascending or descending", `${sat}.order`);
        }
        a.sort = { by, descending: o === "descending" };
    }
    return a;
}

/** The spec's `facet` (small multiples' options), checked. */
function facetOf(v: any): Facet {
    if (v === undefined) {
        return { columns: null, independent: false };
    }
    if (!isObj(v)) {
        throw fault("an object is needed", "spec.facet");
    }
    keys(v, ["columns", "scales"], "spec.facet");
    let columns: number | null = null;
    if (v.columns !== undefined) {
        const c = v.columns;
        if (typeof c !== "number" || !isFinite(c) || Math.floor(c) !== c || c < 1 || c > MAX_FACET_COLUMNS) {
            throw fault("a whole number from 1 to {0}", "spec.facet.columns", MAX_FACET_COLUMNS);
        }
        columns = c;
    }
    const s = v.scales;
    if (s !== undefined && s !== "shared" && s !== "independent") {
        throw fault("shared or independent", "spec.facet.scales");
    }
    return { columns, independent: s === "independent" };
}

/** An optional object of the spec with none but the keys `allowed` (`{}` when not given). */
function partOf(v: any, allowed: string[], at: string): any {
    if (v === undefined) {
        return {};
    }
    if (!isObj(v)) {
        throw fault("an object is needed", at);
    }
    keys(v, allowed, at);
    return v;
}

/** Parses and checks a spec; throws an Error naming the faulty place. */
export function parse(v: any): Spec {
    if (!isObj(v)) {
        throw fault("the spec must be a JSON object", "");
    }
    keys(v, ["$schema", "version", "padding", "palette", "style", "text", "x", "y", "y2", "legend", "legendPosition", "legendAlign", "legendTitle", "grid", "axisColor", "plotArea", "outline", "marks", "facet"], "spec");
    if (v.version !== undefined && v.version !== SPEC_VERSION) {
        throw fault("{0} is the version BIcraft reads", "spec.version", SPEC_VERSION);
    }
    const padding = v.padding === undefined ? 8 : numOf(v.padding, "spec.padding", 0, 64);
    let palette = DEFAULT_PALETTE.slice();
    if (v.palette !== undefined) {
        if (!Array.isArray(v.palette) || v.palette.length === 0 || v.palette.length > MAX_PALETTE) {
            throw fault("1 to {0} colours as #RRGGBB", "spec.palette", MAX_PALETTE);
        }
        palette = v.palette.map((c: any, i: number) => colorOf(c, `spec.palette[${i}]`));
    }
    const ownPalette = v.palette !== undefined;
    const style = styleOf(v.style);
    const text = textSetOf(v.text);
    const x = axisOf(v.x, "spec.x", true);
    const y = axisOf(v.y, "spec.y", false);
    const y2 = axisOf(v.y2, "spec.y2", false);
    if (!(isObj(v.y2) && v.y2.grid !== undefined)) {
        // the left axis draws the gridlines
        y2.grid = false;
    }
    const facet = facetOf(v.facet);
    if (x.sort !== null && x.scale !== "band") {
        throw fault("only a band scale sorts (a linear or time scale places rows by their value)", "spec.x.sort");
    }
    const legend = v.legend === undefined ? null : boolOf(v.legend, "spec.legend");
    if (v.legendPosition !== undefined && LEGEND_PLACES.indexOf(v.legendPosition) < 0) {
        throw fault("one of {0}", "spec.legendPosition", LEGEND_PLACES.join(", "));
    }
    if (v.legendAlign !== undefined && ALIGNS.indexOf(v.legendAlign) < 0) {
        throw fault("one of {0}", "spec.legendAlign", ALIGNS.join(", "));
    }
    const legendAlign = along(v.legendAlign);
    const legendBelow = v.legendPosition === "bottom";
    const legendSide = v.legendPosition === "left" ? "Left" : v.legendPosition === "right" ? "Right" : "";
    const lt = partOf(v.legendTitle, ["show", "text"], "spec.legendTitle");
    const legendTitle = {
        show: lt.show === undefined ? false : boolOf(lt.show, "spec.legendTitle.show"),
        text: lt.text === undefined ? "" : textOf(lt.text, "spec.legendTitle.text"),
    };
    const gl = partOf(v.grid, ["color", "width", "style"], "spec.grid");
    const grid: GridLook = {
        color: gl.color === undefined ? null : colorOf(gl.color, "spec.grid.color"),
        width: gl.width === undefined ? 1 : numOf(gl.width, "spec.grid.width", 0.5, 10),
        style: gl.style === undefined ? "solid" : gl.style,
    };
    if (GRID_STYLES.indexOf(grid.style) < 0) {
        throw fault("one of {0}", "spec.grid.style", GRID_STYLES.join(", "));
    }
    const axisColor = v.axisColor === undefined ? null : colorOf(v.axisColor, "spec.axisColor");
    const pa = partOf(v.plotArea, ["color", "transparency"], "spec.plotArea");
    const plotArea: PlotLook = {
        color: pa.color === undefined ? null : colorOf(pa.color, "spec.plotArea.color"),
        transparency: pa.transparency === undefined ? 0 : numOf(pa.transparency, "spec.plotArea.transparency", 0, 100),
    };
    const ol = partOf(v.outline, ["show", "color", "width"], "spec.outline");
    const outline: OutlineLook = {
        show: ol.show === undefined ? false : boolOf(ol.show, "spec.outline.show"),
        color: ol.color === undefined ? null : colorOf(ol.color, "spec.outline.color"),
        width: ol.width === undefined ? 1 : numOf(ol.width, "spec.outline.width", 0.5, 10),
    };
    if (!Array.isArray(v.marks) || v.marks.length === 0 || v.marks.length > MAX_MARKS) {
        throw fault("a list of 1 to {0} marks is needed", "spec.marks", MAX_MARKS);
    }
    const marks: Mark[] = v.marks.map((m: any, i: number) => markOf(m, i));
    marks.forEach((m, i) => {
        const at = `marks[${i}]`;
        const xs: [string, Enc | null][] = [["x", m.x], ["x2", m.x2]];
        for (const [k, e] of xs) {
            if (e === null) {
                continue;
            }
            if (x.scale === "band" && e.n !== undefined) {
                throw fault("the x scale is a band (categories): give `category` or a category's text, or make spec.x.scale linear or time", `${at}.${k}`);
            }
            if (x.scale === "band" && e.f && e.f.k === "v") {
                throw fault("a measure on x needs spec.x.scale linear (a band scale places categories)", `${at}.${k}`);
            }
            if (x.scale === "linear" && e.s !== undefined) {
                throw fault("the linear x scale takes numbers", `${at}.${k}`);
            }
            if (x.scale === "time" && e.s !== undefined && parseIso(e.s) === null) {
                throw fault("the time scale takes ISO dates (2024-01-31)", `${at}.${k}`);
            }
        }
        const ys: [string, Enc | null][] = [["y", m.y], ["y2", m.y2]];
        for (const [k, e] of ys) {
            if (e !== null && e.f && e.f.k === "c") {
                throw fault("y is a measure (`value`, `value.N`) or a number", `${at}.${k}`);
            }
            if (e !== null && e.s !== undefined) {
                throw fault("y takes numbers", `${at}.${k}`);
            }
        }
        if (m.kind === "bar" && x.scale !== "band") {
            throw fault("bars need the band x scale (use rect on a linear scale)", at);
        }
        if (m.kind === "rect" && x.scale !== "band" && m.x2 === null) {
            throw fault("a rect on a linear or time x scale needs `x2`", at);
        }
    });
    // a 100 % stack: every stacked mark stacks the same way, and the left axis is in percent
    const first = marks.find((m) => m.stack);
    const percent = first !== undefined && first.percent;
    const measure = (e: Enc | null) => e !== null && !!e.f && e.f.k === "v";
    marks.forEach((m, i) => {
        if (m.stack && m.percent !== percent) {
            throw fault("every stacked mark of a spec stacks the same way (true or \"percent\")", `marks[${i}].stack`);
        }
        if (percent && !m.stack && !m.right && (measure(m.y) || measure(m.y2))) {
            throw fault("the left axis of a 100 % stack is in percent: put this mark on the right axis (\"y\": {\"field\": …, \"axis\": \"right\"})", `marks[${i}]`);
        }
    });
    if (v.y2 !== undefined && !marks.some((m) => m.right)) {
        throw fault("no mark reads the right axis (give a mark \"y\": {\"field\": …, \"axis\": \"right\"})", "spec.y2");
    }
    if (x.sort !== null && x.sort.by === null && !marks.some((m) => m.stack)) {
        throw fault("`stack` sorts by the total of the stack, and no mark has `stack`", "spec.x.sort.field");
    }
    return { padding, palette, ownPalette, style, text, x, y, y2, legend, legendBelow, legendSide, legendAlign, legendTitle, grid, axisColor, plotArea, outline, marks, facet };
}

/** The spec's `text` (font and number settings of its text elements), checked; colours upper case, decimals whole. */
function textSetOf(v: any): any {
    if (v === undefined) {
        return {};
    }
    if (!isObj(v)) {
        throw fault("an object is needed", "spec.text");
    }
    keys(v, TEXT_PARTS, "spec.text");
    const out: any = {};
    for (const part of TEXT_PARTS) {
        const o = v[part];
        if (o === undefined) {
            continue;
        }
        const at = `spec.text.${part}`;
        if (!isObj(o)) {
            throw fault("an object is needed", at);
        }
        const numeric = part === "labels" || part === "y";
        keys(o, numeric ? TEXT_KEYS.concat(["units", "decimals"]) : TEXT_KEYS, at);
        const s: any = {};
        for (const k of ["show", "bold", "italic", "underline"]) {
            if (o[k] !== undefined) {
                s[k] = boolOf(o[k], `${at}.${k}`);
            }
        }
        if (o.size !== undefined) {
            s.size = numOf(o.size, `${at}.size`, 6, 60);
        }
        if (o.family !== undefined) {
            s.family = textOf(o.family, `${at}.family`);
        }
        if (o.color !== undefined) {
            s.color = colorOf(o.color, `${at}.color`);
        }
        if (o.units !== undefined) {
            if (!(typeof o.units === "number" && UNITS.indexOf(o.units) >= 0)) {
                throw fault("one of 0 (automatic), 1 (none), {0}", `${at}.units`, UNITS.slice(2).join(", "));
            }
            s.units = o.units;
        }
        if (o.decimals !== undefined) {
            s.decimals = Math.floor(numOf(o.decimals, `${at}.decimals`, 0, 6));
        }
        out[part] = s;
    }
    return out;
}

/** The measures the spec reads (highest index plus one), as `Spec::values_used` in spec.rs. */
export function valuesUsed(spec: Spec): number {
    let n = 0;
    const see = (r: Ref | null | undefined) => {
        if (r && r.k === "v") {
            n = Math.max(n, r.i + 1);
        }
    };
    for (const m of spec.marks) {
        for (const e of [m.x, m.y, m.x2, m.y2]) {
            if (e && e.f) {
                see(e.f);
            }
        }
        if (m.color && m.color.byValue) {
            see(m.color.byValue);
        }
        if (m.size && m.size.byValue) {
            see(m.size.byValue);
        }
        see(m.label);
    }
    return n;
}

/** The spec's `style` (the Style options of BIcraft's look), checked. */
function styleOf(v: any): any {
    if (v === undefined) {
        return {};
    }
    if (!isObj(v)) {
        throw fault("an object is needed", "spec.style");
    }
    keys(v, ["preset", "palette", "rounded", "gradient", "shadow", "animation", "card", "pills", "direction", "focus"], "spec.style");
    const lists: [string, string[]][] = [["preset", PRESETS], ["palette", PALETTES], ["direction", DIRECTIONS]];
    for (const [k, list] of lists) {
        if (v[k] !== undefined && !(typeof v[k] === "string" && list.indexOf(v[k]) >= 0)) {
            throw fault("one of {0}", `spec.style.${k}`, list.join(", "));
        }
    }
    for (const k of ["rounded", "gradient", "shadow", "animation", "card", "pills"]) {
        if (v[k] !== undefined) {
            boolOf(v[k], `spec.style.${k}`);
        }
    }
    if (v.focus !== undefined) {
        textOf(v.focus, "spec.style.focus");
    }
    return v;
}

/** Parses spec text. */
export function parseText(text: string): Spec {
    if (text.length > MAX_SPEC_BYTES) {
        throw fault("the spec is {0} characters; at most {1}", "", text.length, MAX_SPEC_BYTES);
    }
    let v: any;
    try {
        v = JSON.parse(text);
    } catch (e) {
        throw fault("the spec is not valid JSON: {0}", "", e && (e as any).message ? (e as any).message : e);
    }
    return parse(v);
}

// ---------------------------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------------------------

function catFromJson(v: any): Cat {
    if (typeof v === "number") {
        return isFinite(v) ? { kind: "num", s: "", n: v } : { kind: "text", s: "", n: 0 };
    }
    if (isObj(v)) {
        const ms = typeof v.date === "string" ? parseIso(v.date) : null;
        return ms === null ? { kind: "text", s: "", n: 0 } : { kind: "date", s: "", n: ms };
    }
    if (typeof v === "string") {
        return { kind: "text", s: v, n: 0 };
    }
    if (typeof v === "boolean") {
        return { kind: "text", s: String(v), n: 0 };
    }
    return { kind: "text", s: "", n: 0 };
}

function numCell(v: any): number | null {
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** The text of a value cell that is not a number (null for a number, a blank or nothing). */
export function textCell(v: any): string | null {
    return typeof v === "string" && v !== "" ? clip(v, MAX_TEXT) : null;
}

/** `texts` kept only when one of them is set. */
export function someTexts(texts: (string | null)[][]): (string | null)[][] {
    return texts.some((c) => c.some((t) => t !== null)) ? texts : [];
}

/** The golden tests' data form (as SpecData::from_json). */
export function dataFromJson(v: any): SpecData {
    const cats = v && Array.isArray(v.categories) ? v.categories.slice(0, MAX_ROWS).map(catFromJson) : [];
    const values = v && Array.isArray(v.values)
        ? v.values.slice(0, MAX_VALUES).map((c: any) => (Array.isArray(c) ? c.slice(0, MAX_ROWS).map(numCell) : []))
        : [];
    const highlights = v && Array.isArray(v.highlights)
        ? v.highlights.slice(0, MAX_VALUES).map((c: any) => (Array.isArray(c) ? c.slice(0, MAX_ROWS).map(numCell) : []))
        : [];
    // the rows given: the longest column's
    const columns: any[] = [v ? v.categories : null].concat(v && Array.isArray(v.values) ? v.values : []);
    const given = columns.reduce((a, c) => (Array.isArray(c) && c.length > a.length ? c : a), []);
    const name = (x: any) => (typeof x === "string" ? clip(x, MAX_TEXT) : "");
    const names = v && Array.isArray(v.names) ? v.names.slice(0, MAX_VALUES).map(name) : [];
    const facets = v && Array.isArray(v.facets) ? v.facets.slice(0, MAX_ROWS).map(catFromJson) : [];
    const texts = someTexts(v && Array.isArray(v.values)
        ? v.values.slice(0, MAX_VALUES).map((c: any) => (Array.isArray(c) ? c.slice(0, MAX_ROWS).map(textCell) : []))
        : []);
    const formats = someTexts(v && Array.isArray(v.formats)
        ? v.formats.slice(0, MAX_VALUES).map((c: any) => (Array.isArray(c) ? c.slice(0, MAX_ROWS).map(textCell) : []))
        : []);
    return { cats, values, highlights, catFormat: formatOf(v ? v.categoryFormat : ""), lang: langOf(v && typeof v.locale === "string" ? v.locale : ""), locale: v && typeof v.locale === "string" ? v.locale : "", catName: name(v ? v.categoryName : ""), names, facets, facetFormat: formatOf(v ? v.facetFormat : ""), texts, formats, valueFormats: v && Array.isArray(v.valueFormats) ? v.valueFormats.slice(0, MAX_VALUES).map(formatOf) : [], legendFirst: legendFirst(v ? v.legendFirst : 0), unread: unread({ rows: given, unread: v ? v.unread : null }, MAX_ROWS) };
}

/** A format string as the layout reads it (its first 200 characters). */
export function formatOf(f: any): string {
    return typeof f === "string" ? Array.from(f).slice(0, 200).join("") : "";
}

/** A category value Power BI hands over (a Date is read on its own clock). */
export function catOf(v: any): Cat {
    if (v instanceof Date) {
        const t = v.getTime();
        if (!isFinite(t)) {
            return { kind: "text", s: "", n: 0 };
        }
        const ms = Date.UTC(v.getFullYear(), v.getMonth(), v.getDate(), v.getHours(), v.getMinutes(), v.getSeconds(), v.getMilliseconds());
        return { kind: "date", s: "", n: ms };
    }
    if (v === null || v === undefined) {
        return { kind: "text", s: "", n: 0 };
    }
    return catFromJson(v);
}

function rows(d: SpecData): number {
    let n = d.cats.length;
    for (const c of d.values) {
        n = Math.max(n, c.length);
    }
    return Math.min(n, MAX_ROWS);
}

/** The text of value `k` at row `i` when it is not a number. */
function valueText(d: SpecData, k: number, i: number): string | null {
    const c = d.texts ? d.texts[k] : undefined;
    const t = c ? c[i] : undefined;
    return typeof t === "string" ? t : null;
}

/** The format string of value column `k` ("": none). */
function formatAt(d: SpecData, k: number): string {
    const f = d.valueFormats ? d.valueFormats[k] : "";
    return typeof f === "string" ? f : "";
}

/** The unit of the measures `of`, for their axis: the one they all have, else none. */
function unitFor(d: SpecData, of: number[]): FormatUnit {
    const all = of.map((k) => new FormatUnit(formatAt(d, k), d.lang));
    return all.length > 0 && all.every((u) => u.same(all[0])) ? all[0] : new FormatUnit("", d.lang);
}

/** Value `v`, `k` at row `i`, written with its own format string (as `SpecData::own_text`), else with its measure's; null without one. */
function ownText(d: SpecData, k: number, i: number, v: number): string | null {
    const c = d.formats ? d.formats[k] : undefined;
    const f = c ? c[i] : undefined;
    const s = typeof f === "string" ? numberText(v, f, d.lang) : null;
    return s !== null ? s : numberText(v, formatAt(d, k), d.lang);
}

function value(d: SpecData, k: number, i: number): number | null {
    const c = d.values[k];
    if (!c) {
        return null;
    }
    const v = c[i];
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** The place that gives row `i`'s category its colour (`own` without one). */
function tintOf(d: SpecData, i: number, own: number): number {
    const t = d.tints ? d.tints[i] : undefined;
    return typeof t === "number" ? t : own;
}

/** Whether another visual's selection highlights this one. */
function highlighted(d: SpecData): boolean {
    return !!d.highlights && d.highlights.length > 0;
}

/** The highlighted part of value `k` at row `i` (null: not highlighted). */
function highlightOf(d: SpecData, k: number, i: number): number | null {
    const c = d.highlights ? d.highlights[k] : undefined;
    const v = c ? c[i] : null;
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** Whether row `i`'s marks are drawn dimmed: the visual is highlighted and no value of the row is. */
function faded(d: SpecData, i: number): boolean {
    if (!highlighted(d)) {
        return false;
    }
    const n = d.highlights ? d.highlights.length : 0;
    for (let k = 0; k < n; k++) {
        if (highlightOf(d, k, i) !== null) {
            return false;
        }
    }
    return true;
}

// ---------------------------------------------------------------------------------------------
// Numbers, dates and text (the same in spec.rs)
// ---------------------------------------------------------------------------------------------

export function r2(v: number): number {
    return Math.floor(v * 100 + 0.5) / 100;
}

export function fmtFixed(v: number, d: number): string {
    if (!isFinite(v)) {
        return "";
    }
    d = Math.min(d, 6);
    const scale = Math.pow(10, d);
    const a = Math.floor(Math.abs(v) * scale + 0.5);
    if (a > 9.0e15) {
        return "#";
    }
    const s = Math.pow(10, d);
    const int = String(Math.floor(a / s));
    let out = "";
    if (v < 0 && a !== 0) {
        out += "-";
    }
    const len = int.length;
    for (let i = 0; i < len; i++) {
        if (i > 0 && (len - i) % 3 === 0) {
            out += ",";
        }
        out += int.charAt(i);
    }
    if (d > 0) {
        const frac = String(a % s);
        out += ".";
        for (let i = frac.length; i < d; i++) {
            out += "0";
        }
        out += frac;
    }
    return out;
}

export function fmtAuto(v: number): string {
    return fmtFixed(v, Math.abs(v - Math.floor(v)) < 1e-9 ? 0 : 2);
}

/** `s` (written by fmtFixed) with the culture's marks: `1 000,5` in French (a no-break space), unchanged in English. */
export function localNum(s: string, lang: string): string {
    if (s.indexOf(",") < 0 && s.indexOf(".") < 0) {
        return s;
    }
    const c = cultureOf(lang);
    // a whole part of four digits has no separator where the culture leaves it out (es: `1234`, `12.345`)
    const t = c.minGrouping > 1 ? s.replace(/^(\D*\d),(\d{3})(?![\d,])/, "$1$2") : s;
    return t.replace(/[,.]/g, (x) => (x === "," ? c.group : c.decimal));
}

/** The display unit an automatic setting takes for values up to `maxAbs`. */
export function autoUnit(maxAbs: number): number {
    return maxAbs >= 1e12 ? 1e12 : maxAbs >= 1e9 ? 1e9 : maxAbs >= 1e6 ? 1e6 : maxAbs >= 1e3 ? 1e3 : 1;
}

/** The unit drawn for setting `units` (null: none, 0: automatic from `maxAbs`). */
export function unitOf(units: number | null, maxAbs: number): number {
    return units === null ? 1 : units === 0 ? autoUnit(maxAbs) : units;
}

/** `v` in unit `u` with `d` decimals (null: none for whole numbers, else 2), in the culture of `lang`, with the unit's suffix. */
export function numText(v: number, d: number | null, u: number, lang: string): string {
    const x = u > 1 ? v / u : v;
    const s = localNum(d !== null ? fmtFixed(x, d) : fmtAuto(x), lang);
    const at = [1e3, 1e6, 1e9, 1e12].indexOf(u);
    const suffix = at >= 0 ? cultureOf(lang).units[at] : "";
    return s + suffix;
}

export function tickDecimals(step: number): number {
    if (step >= 1 || step <= 0) {
        return 0;
    }
    return Math.min(Math.max(Math.ceil(-Math.log10(step) - 1e-9), 0), 6);
}

function daysFromCivil(y: number, m: number, d: number): number {
    y = m <= 2 ? y - 1 : y;
    const era = Math.trunc((y >= 0 ? y : y - 399) / 400);
    const yoe = y - era * 400;
    const mp = m > 2 ? m - 3 : m + 9;
    const doy = Math.trunc((153 * mp + 2) / 5) + d - 1;
    const doe = yoe * 365 + Math.trunc(yoe / 4) - Math.trunc(yoe / 100) + doy;
    return era * 146097 + doe - 719468;
}

function civilFromDays(z: number): number[] {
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

function digits(s: string | undefined, n: number): number | null {
    if (s === undefined || s.length !== n || !/^[0-9]+$/.test(s)) {
        return null;
    }
    return parseInt(s, 10);
}

/** The number of the two digits of `s` at `i`, -1 when they are not digits. */
function pair(s: string, i: number): number {
    const a = s.charCodeAt(i) - 48;
    const b = s.charCodeAt(i + 1) - 48;
    return a >= 0 && a <= 9 && b >= 0 && b <= 9 ? a * 10 + b : -1;
}

/** A text as data views write dates, `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`, without cutting it: thousands of them are read at each drawing. NaN for any other. */
function plainDate(s: string): number {
    if ((s.length !== 10 && s.length !== 19) || s.charCodeAt(4) !== 45 || s.charCodeAt(7) !== 45) {
        return NaN;
    }
    const c = pair(s, 0);
    const y = pair(s, 2);
    const m = pair(s, 5);
    const d = pair(s, 8);
    if (c < 0 || y < 0 || m < 1 || m > 12 || d < 1 || d > 31) {
        return NaN;
    }
    const day = daysFromCivil(c * 100 + y, m, d) * 86400000;
    if (s.length === 10) {
        return day;
    }
    const hh = pair(s, 11);
    const mi = pair(s, 14);
    const ss = pair(s, 17);
    if (s.charCodeAt(10) !== 84 || s.charCodeAt(13) !== 58 || s.charCodeAt(16) !== 58 || hh < 0 || hh > 23 || mi < 0 || mi > 59 || ss < 0 || ss > 59) {
        return NaN;
    }
    return day + ((hh * 60 + mi) * 60 + ss) * 1000;
}

/** `YYYY-MM-DD[THH:MM[:SS[.fff]]][zone]` as milliseconds since 1970-01-01 (zone ignored). */
export function parseIso(s: string): number | null {
    const plain = plainDate(s);
    if (plain === plain) {
        return plain;
    }
    const at = s.charCodeAt(0);
    if (at > 32 && at < 128 && (at < 48 || at > 57)) {
        // (a name: a date begins with a digit)
        return null;
    }
    s = s.trim();
    if (s.length > 40 || !/^[\x00-\x7f]*$/.test(s)) {
        return null;
    }
    let date = s;
    let time = "";
    const cut = s.search(/[T ]/);
    if (cut >= 0) {
        date = s.slice(0, cut);
        time = s.slice(cut + 1);
    }
    const dp = date.split("-");
    if (dp.length !== 3) {
        return null;
    }
    const y = digits(dp[0], 4);
    const m = digits(dp[1], 2);
    const d = digits(dp[2], 2);
    if (y === null || m === null || d === null || m < 1 || m > 12 || d < 1 || d > 31) {
        return null;
    }
    time = time.replace(/Z+$/, "");
    const z = time.search(/[+-]/);
    if (z >= 0) {
        time = time.slice(0, z);
    }
    let hh = 0, mi = 0, ss = 0, ms = 0;
    if (time !== "") {
        let hms = time;
        let frac: string | null = null;
        const dot = time.indexOf(".");
        if (dot >= 0) {
            hms = time.slice(0, dot);
            frac = time.slice(dot + 1);
        }
        const tp = hms.split(":");
        if (tp.length < 2 || tp.length > 3) {
            return null;
        }
        const h1 = digits(tp[0], 2);
        const m1 = digits(tp[1], 2);
        const s1 = tp.length === 3 ? digits(tp[2], 2) : 0;
        if (h1 === null || m1 === null || s1 === null || h1 > 23 || m1 > 59 || s1 > 59) {
            return null;
        }
        hh = h1;
        mi = m1;
        ss = s1;
        if (frac !== null) {
            if (frac.length === 0 || frac.length > 9 || !/^[0-9]+$/.test(frac)) {
                return null;
            }
            ms = parseInt((frac + "00").slice(0, 3), 10);
        }
    }
    return daysFromCivil(y, m, d) * MS_PER_DAY + (hh * 3600000 + mi * 60000 + ss * 1000 + ms);
}

function pad(n: number, w: number): string {
    let s = String(Math.abs(n));
    while (s.length < w) {
        s = "0" + s;
    }
    return n < 0 ? "-" + s : s;
}

export function dateText(ms: number, time: boolean): string {
    if (!isFinite(ms)) {
        return "";
    }
    ms = Math.min(Math.max(ms, -8.64e15), 8.64e15);
    const days = Math.floor(ms / MS_PER_DAY);
    const ymd = civilFromDays(days);
    let out = `${pad(ymd[0], 4)}-${pad(ymd[1], 2)}-${pad(ymd[2], 2)}`;
    if (time) {
        const rem = ms - days * MS_PER_DAY;
        const h = Math.floor(rem / 3600000);
        const mi = Math.floor((rem - h * 3600000) / 60000);
        out += ` ${pad(h, 2)}:${pad(mi, 2)}`;
    }
    return out;
}

export function clip(s: string, n: number): string {
    const a = Array.from(s);
    if (a.length <= n) {
        return s;
    }
    return a.slice(0, Math.max(n - 1, 0)).join("") + "…";
}

export function est(s: string, size: number): number {
    return widthUnits(s) * size * 0.55;
}

// The centre of a centred text moved so its estimated width stays within [0, w] (the first and
// last x tick labels; a text wider than the visual starts at 0).
export function inside(x: number, s: string, size: number, w: number): number {
    const half = est(s, size) / 2;
    return Math.max(Math.min(x, w - half), half);
}

function catText(c: Cat | undefined): string {
    if (!c) {
        return "";
    }
    if (c.kind === "num") {
        return fmtAuto(c.n);
    }
    if (c.kind === "date") {
        return dateText(c.n, Math.floor(c.n / MS_PER_DAY) * MS_PER_DAY !== c.n);
    }
    return c.s;
}

/** `catLabel` with the tag of its icon. */
function catName(d: SpecData, i: number): string {
    const c = d.cats[i];
    return c && c.kind === "text" ? tagged(d.tags, c.s, catLabel(d, i)) : catLabel(d, i);
}

/** A category as a label: a date or a number written with the category's format string (`dateLabel`, as `cat_label` in spec.rs), else as catText writes it. */
function catLabel(d: SpecData, i: number): string {
    return labelIn(d.cats[i], d.catFormat, d.lang);
}

/** Value `c` of a column whose format string is `f`, as a label. */
function labelIn(c: Cat | undefined, f: string, lang: string): string {
    if (c && c.kind === "date") {
        const l = dateLabel(c.n, f, lang);
        return l !== null ? l : catText(c);
    }
    if (c && c.kind === "num") {
        const s = numberText(c.n, f, lang);
        return s !== null ? s : localNum(fmtAuto(c.n), lang);
    }
    return catText(c);
}

function hexOf(c: string): number[] {
    const p = (i: number) => {
        const v = parseInt(c.slice(i, i + 2), 16);
        return isNaN(v) ? 0 : v;
    };
    return [p(1), p(3), p(5)];
}

function lerpColor(a: string, b: string, t: number): string {
    const x = hexOf(a);
    const y = hexOf(b);
    const ch = (p: number, q: number) => {
        const v = Math.min(Math.max(Math.floor(p + (q - p) * t + 0.5), 0), 255);
        const h = v.toString(16).toUpperCase();
        return h.length < 2 ? "0" + h : h;
    };
    return "#" + ch(x[0], y[0]) + ch(x[1], y[1]) + ch(x[2], y[2]);
}

// ---------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------

export interface Domain { lo: number; hi: number; step: number; ticks: number[]; }

function niceStep(raw: number): number {
    if (!(raw > 0) || !isFinite(raw)) {
        return 1;
    }
    const p = Math.pow(10, Math.floor(Math.log10(raw)));
    const f = raw / p;
    const m = f <= 1 ? 1 : f <= 2 ? 2 : f <= 5 ? 5 : 10;
    return m * p;
}

export function domain(vals: number[], zero: boolean, min: number | null, max: number | null, count: number): Domain {
    let lo = Infinity;
    let hi = -Infinity;
    for (const v of vals) {
        lo = Math.min(lo, v);
        hi = Math.max(hi, v);
    }
    if (zero) {
        lo = Math.min(lo, 0);
        hi = Math.max(hi, 0);
    }
    if (!isFinite(lo) || !isFinite(hi)) {
        lo = 0;
        hi = 1;
    }
    if (min !== null) {
        lo = min;
    }
    if (max !== null) {
        hi = max;
    }
    if (hi < lo) {
        const t = lo;
        lo = hi;
        hi = t;
    }
    if (hi === lo) {
        if (lo === 0) {
            hi = 1;
        } else {
            const d = Math.abs(lo) * 0.1;
            lo -= d;
            hi += d;
        }
    }
    const step = niceStep((hi - lo) / count);
    if (min === null) {
        lo = Math.floor(lo / step) * step;
    }
    if (max === null) {
        hi = Math.ceil(hi / step) * step;
    }
    const k0 = Math.ceil(lo / step - 1e-9);
    const k1 = Math.floor(hi / step + 1e-9);
    const ticks: number[] = [];
    for (let k = k0; k <= k1 && ticks.length < MAX_TICKS; k += 1) {
        ticks.push(k * step);
    }
    return { lo, hi, step, ticks };
}

class Frame {
    constructor(
        public spec: Spec,
        public data: SpecData,
        public n: number,
        public left: number,
        public right: number,
        public top: number,
        public bottom: number,
        public y: Domain,
        public x: Domain | null,
        public look: Look,
        /** The palette drawn with: the spec's, else the look's. */
        public pal: string[],
        /** The colours given by name (./runtime/named). */
        public byName: (label: string, other: string) => string,
        /** By mark, a stacked mark's segment at each row: where it starts, its length and whether it is the outermost of its side (empty for a mark that is not stacked). */
        public stack: Seg[][],
    ) {}

    /** Stacked mark `mi`'s segment at row `i`. */
    stackAt(mi: number, i: number): Seg | null {
        const c = this.stack[mi];
        return c && c[i] ? c[i] : null;
    }

    ys(v: number): number {
        return this.ysIn(this.y, v);
    }

    /** `v`'s position, kept inside the axis. */
    ysKept(v: number): number {
        return this.ys(Math.min(Math.max(v, this.y.lo), this.y.hi));
    }

    /** Where the stack of `mi`'s kind has come to at row `i` before mark `mi`, on the rises or (`below`) under the falls. */
    sideTotal(mi: number, i: number, below: boolean): number {
        let sum = 0;
        for (let j = 0; j < mi; j++) {
            const s = this.spec.marks[j].kind === this.spec.marks[mi].kind ? this.stackAt(j, i) : null;
            if (s !== null && s[1] < 0 === below) {
                sum += s[1];
            }
        }
        return sum;
    }

    /** `v`'s position on domain `d` (the right axis's ticks). */
    ysIn(d: Domain, v: number): number {
        return this.bottom - (v - d.lo) / (d.hi - d.lo) * (this.bottom - this.top);
    }

    xs(v: number): number {
        const d = this.x;
        return d ? this.left + (v - d.lo) / (d.hi - d.lo) * (this.right - this.left) : this.left;
    }

    band(i: number): number[] {
        const step = (this.right - this.left) / Math.max(this.n, 1);
        const p = this.spec.x.padding;
        return [this.left + step * i + step * p / 2, step * (1 - p)];
    }

    bandOfText(t: string): number | null {
        for (let i = 0; i < this.n; i++) {
            if (catText(this.data.cats[i]) === t) {
                return i;
            }
        }
        return null;
    }

    catNum(i: number): number | null {
        return catNumOf(this.spec, this.data, i);
    }

    xValue(e: Enc, i: number): number | null {
        return xValueOf(this.spec, this.data, e, i);
    }

    xPos(e: Enc, i: number): number | null {
        if (this.spec.x.scale === "band") {
            let row = i;
            if (e.s !== undefined) {
                const b = this.bandOfText(e.s);
                if (b === null) {
                    return null;
                }
                row = b;
            }
            const [x0, bw] = this.band(row);
            return x0 + bw / 2;
        }
        const v = this.xValue(e, i);
        return v === null ? null : this.xs(v);
    }

    /** Whether encoding `e` reads a text value at row `i`. */
    textAt(e: Enc, i: number): boolean {
        return !!(e.f && e.f.k === "v" && valueText(this.data, e.f.i, i) !== null);
    }

    yValue(e: Enc, i: number): number | null {
        if (e.f && e.f.k === "v") {
            return value(this.data, e.f.i, i);
        }
        return e.n !== undefined ? e.n : null;
    }

    base(m: Mark, i: number): number {
        let v = m.y2 ? this.yValue(m.y2, i) : null;
        if (v === null) {
            v = 0;
        }
        return this.ys(Math.min(Math.max(v, this.y.lo), this.y.hi));
    }

    refValue(r: Ref, i: number): number | null {
        return r.k === "v" ? value(this.data, r.i, i) : this.catNum(i);
    }

    tOf(r: Ref, i: number): number | null {
        const v = this.refValue(r, i);
        if (v === null) {
            return null;
        }
        let lo = Infinity;
        let hi = -Infinity;
        for (let j = 0; j < this.n; j++) {
            const x = this.refValue(r, j);
            if (x !== null) {
                lo = Math.min(lo, x);
                hi = Math.max(hi, x);
            }
        }
        // (one category of 40 is the most there is; where all are zero, none is: G534)
        return hi > lo ? (v - lo) / (hi - lo) : hi === 0 ? 0 : 1;
    }

    palette(i: number): string {
        const p = this.pal;
        return p[i % Math.max(p.length, 1)] || TEXT;
    }

    markColor(m: Mark, mi: number): string {
        return m.color && m.color.fixed ? m.color.fixed : this.palette(mi);
    }

    colorAt(m: Mark, mi: number, i: number): string {
        const c = m.color;
        if (!c) {
            return this.palette(mi);
        }
        if (c.fixed) {
            return c.fixed;
        }
        if (c.byCategory) {
            return this.byName(catName(this.data, i), this.palette(tintOf(this.data, i, i)));
        }
        const range = c.range || VALUE_RANGE;
        const t = c.byValue ? this.tOf(c.byValue, i) : null;
        return t === null ? range[0] : lerpColor(range[0], range[1], t);
    }

    sizeAt(m: Mark, i: number, dflt: number): number {
        const s = m.size;
        if (!s) {
            return dflt;
        }
        if (s.fixed !== undefined) {
            return s.fixed;
        }
        const range = s.range || [3, 12];
        const t = s.byValue ? this.tOf(s.byValue, i) : null;
        return t === null ? range[0] : range[0] + t * (range[1] - range[0]);
    }

    labelText(m: Mark, i: number): string | null {
        const r = m.label;
        if (!r) {
            return null;
        }
        if (r.k === "c") {
            const s = catName(this.data, i);
            return s === "" ? null : s;
        }
        const v = value(this.data, r.i, i);
        if (v === null) {
            // a text value (a measure returning text) is its own label
            return valueText(this.data, r.i, i);
        }
        // the text settings' display units and decimals over the mark's decimals
        const t = this.spec.text.labels || {};
        let maxAbs = 0;
        if (t.units === 0) {
            for (let j = 0; j < this.n; j++) {
                const x = value(this.data, r.i, j);
                if (x !== null) {
                    maxAbs = Math.max(maxAbs, Math.abs(x));
                }
            }
        }
        const d = typeof t.decimals === "number" ? t.decimals : m.decimals;
        const own = typeof t.units !== "number" && typeof d !== "number" ? ownText(this.data, r.i, i, v) : null;
        if (own !== null) {
            return own;
        }
        const lang = this.data.lang;
        if (typeof t.units !== "number" && typeof d !== "number") {
            return localNum(fmtAuto(v), lang);
        }
        const unit = unitFor(this.data, [r.i]);
        if (unit.counts() && typeof d !== "number") {
            return numberText(v, formatAt(this.data, r.i), lang) || "";
        }
        return withUnit(unit, v, d, typeof t.units === "number" ? t.units : null, maxAbs, lang);
    }
}

export function text(x: number, y: number, s: string, size: number, fill: string, anchor: string, rotate: number): Prim {
    return { t: "text", x: r2(x), y: r2(y), text: s, size, fill, anchor, rotate };
}

export function line(x1: number, y1: number, x2: number, y2: number, stroke: string, width: number): Prim {
    return { t: "line", x1: r2(x1), y1: r2(y1), x2: r2(x2), y2: r2(y2), stroke, width: r2(width) };
}

export function rect(x: number, y: number, w: number, h: number, fill: string, opacity: number): Prim {
    return { t: "rect", x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill, opacity };
}

/** Most dashes one call draws. */
export const MAX_DASHES = 4000;

/**
 * A dashed polyline as line primitives (`on` pixels drawn, `off` skipped, the pattern carried
 * across corners), at most MAX_DASHES; pushed onto `out`.
 */
export function dashes(out: Prim[], points: number[][], stroke: string, width: number, on: number, off: number): void {
    let phase = 0;
    let n = 0;
    const period = on + off;
    if (!(on > 0) || !(off >= 0)) {
        return;
    }
    for (let i = 1; i < points.length && n < MAX_DASHES; i++) {
        const a = points[i - 1];
        const b = points[i];
        const dx = b[0] - a[0];
        const dy = b[1] - a[1];
        const len = Math.sqrt(dx * dx + dy * dy);
        if (!(len > 0) || !isFinite(len)) {
            continue;
        }
        let s = 0;
        while (s < len && n < MAX_DASHES) {
            const inOn = phase < on;
            const step = Math.min(inOn ? on - phase : period - phase, len - s);
            if (inOn) {
                const t0 = s / len;
                const t1 = (s + step) / len;
                out.push(line(a[0] + dx * t0, a[1] + dy * t0, a[0] + dx * t1, a[1] + dy * t1, stroke, width));
                n++;
            }
            s += step;
            phase += step;
            if (phase >= period - 1e-9) {
                phase = 0;
            }
        }
    }
}

/** Most dashes the gridlines of a chart, or of a whole grid of small multiples, are drawn with: past them the dashes and gaps grow longer. */
const MAX_GRID_DASHES = 12000;

/** The gridline styles (`gridStyle`). */
export const GRID_STYLES = ["solid", "dashed", "dotted"];

/** A line in style `s` (GRID_STYLES): one line, or dashes 4 by 3 widths, or dots 1 by 2. */
export function styledLine(out: Prim[], a: number[], b: number[], c: string, w: number, s: string): void {
    if (s === "dashed") {
        dashes(out, [a, b], c, w, 4 * w, 3 * w);
    } else if (s === "dotted") {
        dashes(out, [a, b], c, w, w, 2 * w);
    } else {
        out.push(line(a[0], a[1], b[0], b[1], c, w));
    }
}

/** A text element's drawing settings: the spec's `text` over the look's defaults. */
export interface TextSet { size: number; family: string; color: string; bold: boolean | null; italic: boolean; underline: boolean; /** It writes the values. */ value: boolean; }

/** The settings of text element `part` (`labels`, `x`, `y`, `xTitle`, `yTitle`, `legend`), `size` and `color` by default. */
export function textSet(spec: Spec, part: string, size: number, color: string): TextSet {
    const o = spec.text && spec.text[part] ? spec.text[part] : {};
    return {
        size: typeof o.size === "number" ? o.size : size,
        family: typeof o.family === "string" ? o.family : "",
        color: typeof o.color === "string" ? o.color : color,
        bold: typeof o.bold === "boolean" ? o.bold : null,
        italic: o.italic === true,
        underline: o.underline === true,
        value: part === "labels",
    };
}

/** `p` (a text primitive) with the font of `t`: its weight when bold is set, its family, italic and underline when set. */
export function styled(p: Prim, t: TextSet): Prim {
    marked(p, t.value ? "value" : "name");
    if (t.bold !== null) {
        owned(p);
    }
    if (t.bold === true) {
        p.weight = 700;
    } else if (t.bold === false) {
        delete p.weight;
    }
    if (t.family !== "") {
        p.family = t.family;
    }
    if (t.italic) {
        p.italic = true;
    }
    if (t.underline) {
        p.underline = true;
    }
    return p;
}

/**
 * A text element's settings as BIcraft's other visuals take them (docs/formats/bicraft-visuals-format-gaps.md):
 * the font of `textSet`, whether the colour was set (else the layout keeps its own ink), the
 * show switch (null: the visual's own default), and the display units and decimals (null: not set).
 */
export interface TextOpts { set: TextSet; inked: boolean; show: boolean | null; units: number | null; decimals: number | null; }

/** Element `part` of `text` (`{part: {key: value}}`, the text cards' settings; hostile: a value out of range is ignored), `size` and `color` by default. */
export function textOpts(text: any, part: string, size: number, color: string): TextOpts {
    const o = isObj(text) && isObj(text[part]) ? text[part] : {};
    const fam = o.family;
    const famOk = typeof fam === "string" && chars(fam) <= MAX_TEXT && !/[\u0000-\u001f\u007f-\u009f]/.test(fam);
    const ink = typeof o.color === "string" && /^#[0-9A-Fa-f]{6}$/.test(o.color) ? o.color.toUpperCase() : null;
    const sz = typeof o.size === "number" && isFinite(o.size) && o.size >= 6 && o.size <= 60 ? o.size : size;
    return {
        set: {
            size: sz,
            family: famOk ? fam : "",
            color: ink !== null ? ink : color,
            bold: typeof o.bold === "boolean" ? o.bold : null,
            italic: o.italic === true,
            underline: o.underline === true,
            value: part === "labels",
        },
        inked: ink !== null,
        show: typeof o.show === "boolean" ? o.show : null,
        units: typeof o.units === "number" && UNITS.indexOf(o.units) >= 0 ? o.units : null,
        decimals: typeof o.decimals === "number" && isFinite(o.decimals) && o.decimals >= 0 && o.decimals <= 6 ? Math.floor(o.decimals) : null,
    };
}

/** Whether the element is drawn: its show switch, else `def`. */
export function shownOr(t: TextOpts, def: boolean): boolean {
    return t.show !== null ? t.show : def;
}

/** What the format pane shows of element `t` (`TextShown` in runtime/textsettings.ts): `show` and `bold` the visual's own defaults. */
export function paneText(t: TextOpts, show: boolean, bold: boolean): any {
    return { show: shownOr(t, show), size: t.set.size, family: t.set.family, color: t.set.color, bold: t.set.bold !== null ? t.set.bold : bold, italic: t.set.italic, underline: t.set.underline, units: t.units !== null ? t.units : 0, decimals: t.decimals };
}

/** Text primitive `p` in the element's colour (when set) and font. */
export function dressed(p: Prim, t: TextOpts): Prim {
    if (t.inked) {
        p.fill = t.set.color;
        ownInk(p);
    }
    return styled(p, t.set);
}

/** `v` as the element's display units and decimals write it (units automatic from `maxAbs`) when either is set, else `fallback`. */
export function unitText(t: TextOpts, v: number, maxAbs: number, lang: string, fallback: string): string {
    if (t.units === null && t.decimals === null) {
        return fallback;
    }
    return numText(v, t.decimals, unitOf(t.units, maxAbs), lang);
}

/** Most letters of a unit written at each tick of an axis: a longer text stays with the whole figures. */
const UNIT = 4;

/** The unit in `s`, a text of a format string, without the signs of a growth (`+0%;-0%`); null when it is none. */
function unitInText(s: string): string | null {
    s = s.replace(/[-+]/g, "");
    return Array.from(s.trim()).length <= UNIT && /^[\p{L}\s%°./²³'’$¢£¤¥฿\u20a0-\u20cf]*$/u.test(s) ? s : null;
}

/**
 * What a measure's format string says of a number that one of BIcraft's own visuals writes short or on an axis:
 * its currency or its short unit, before or after it, and whether it is a percentage or a number of thousands.
 * The twin of `FormatUnit` in crates/render/src/fmt.rs.
 */
export class FormatUnit {
    private readonly before: string = "";
    private readonly after: string = "";
    private readonly percent: boolean = false;
    private readonly thousands: number = 0;

    /** What format string `f` says ("": nothing); `after` is written after each number besides. */
    constructor(private readonly f: string, private readonly lang: string, after?: string) {
        const shape = shapeOf(Array.from(f).slice(0, 200).join(""), lang);
        this.after = after || "";
        if (shape !== null) {
            const [a, b] = [unitInText(shape.before), unitInText(shape.after)];
            // (a number of thousands whose unit is left out would be another number)
            if (shape.thousands === 0 || (a !== null && b !== null)) {
                this.before = a || "";
                this.after = b || "";
                this.percent = shape.percent;
                this.thousands = Math.min(shape.thousands, 5);
            }
        }
    }

    /** Whether the format counts otherwise than the number: in percent, in thousands. Display units do not go with it. */
    public counts(): boolean {
        return this.percent || this.thousands > 0;
    }

    /** Whether its unit is a word (`GWh`). */
    public worded(): boolean {
        return /\p{L}/u.test(this.before + this.after);
    }

    /** Whether `o` says the same of a number. */
    public same(o: FormatUnit): boolean {
        return this.before === o.before && this.after === o.after && this.percent === o.percent && this.thousands === o.thousands;
    }

    /** `v` as the format counts it: in percent, in thousands. */
    public count(v: number): number {
        return (this.percent ? v * 100 : v) / Math.pow(1000, this.thousands);
    }

    /** `s`, a number, with its unit; the sign of a negative one comes first. */
    public wrap(s: string): string {
        return s.charAt(0) === "-" ? "-" + this.before + s.slice(1) + this.after : this.before + s + this.after;
    }

    /** `v` written short, as the labels of a line are: a percentage or a number of thousands with its format. */
    public short(v: number): string {
        return this.percent || this.thousands > 0 ? formatNumber(v, Array.from(this.f).slice(0, 200).join(""), this.lang) : this.wrap(compact(v, null, this.lang));
    }

    /** `v` in the display units and decimals of `t` when they are set, else `whole`, as its format writes it. */
    public label(t: TextOpts, v: number, most: number, whole: string): string {
        if (t.units === null && t.decimals === null) {
            return whole;
        }
        if (this.percent || (this.thousands > 0 && t.units === null)) {
            // (a share of a million is no share)
            return t.decimals !== null ? this.wrap(localNum(fmtFixed(this.count(v), t.decimals), this.lang)) : whole;
        }
        const s = unitText(t, v, most, this.lang, "");
        // (without display units the number is alone but for its currency: that is how one drops `GWh`)
        const alone = t.units === 1 && this.worded();
        return alone || this.thousands > 0 ? s : this.wrap(s);
    }

    /** Tick `v` of an axis whose ticks are `step` apart, in the units and decimals of `t`; `short`: in thousands or millions when it is large. */
    public tick(t: TextOpts, v: number, step: number, most: number, short: boolean): string {
        const d = tickDecimals(this.count(step));
        const x = this.count(v);
        return this.label(t, v, most, this.wrap(short && this.thousands === 0 ? compact(x, d, this.lang) : localNum(fmtFixed(x, d), this.lang)));
    }
}

/** Whether mark `m` draws the first measure as one plain series (so it can be repeated for each other measure). */
function plainSeries(m: Mark): boolean {
    return (m.kind === "bar" || m.kind === "line" || m.kind === "area" || m.kind === "point")
        && !!m.y && !!m.y.f && m.y.f.k === "v" && m.y.f.i === 0
        && (m.x === null || (!!m.x.f && m.x.f.k === "c"))
        && m.x2 === null
        && (m.y2 === null || m.y2.n !== undefined)
        && (m.color === null || m.color.fixed !== undefined)
        && (m.size === null || m.size.fixed !== undefined)
        && (m.label === null || (m.label.k === "v" && m.label.i === 0));
}

/** Whether the spec's marks are plain series of the first measure, or marks that read no measure (rules at a value), with at least one series. */
function oneSeries(spec: Spec): boolean {
    if (spec.x.scale === "linear") {
        return false;
    }
    const reads = (m: Mark) => valuesUsed(Object.assign({}, spec, { marks: [m] }));
    return spec.marks.some(plainSeries) && spec.marks.every((m) => plainSeries(m) || reads(m) === 0);
}

/** A value field's name (its series name), else `value.N`. */
function seriesName(d: SpecData, k: number): string {
    const n = d.names && typeof d.names[k] === "string" ? d.names[k] : "";
    return n.trim() !== "" ? n : k === 0 ? "value" : `value.${k}`;
}

/** What a mark's name says in the place of its measure's name. */
const MEASURE_NAME = "{value}";

/**
 * The spec as drawn over `data` (docs/formats/spec-visual.md "Series" and "Text"): every bound
 * measure as its own series when the spec draws only the first one as one plain series; the
 * text settings' `show` over the axes, the axis titles, the legend and the value labels. Also
 * how many bound measures stay undrawn (the visual says so).
 */
export function resolve(spec: Spec, data: SpecData, pal: string[]): { spec: Spec; hidden: number } {
    const cols = Math.min(data.values.length, MAX_VALUES);
    const used = valuesUsed(spec);
    let marks = spec.marks;
    let hidden = Math.max(cols - used, 0);
    if (cols > 1 && used === 1 && oneSeries(spec)) {
        const plain = spec.marks.filter(plainSeries).length;
        const first = spec.marks.findIndex(plainSeries);
        const series = Math.min(cols, Math.max(Math.floor(MAX_SERIES_MARKS / plain), 1));
        const out: Mark[] = [];
        for (let k = 0; k < series; k++) {
            const c = pal[k % Math.max(pal.length, 1)] || TEXT;
            spec.marks.forEach((m, j) => {
                if (!plainSeries(m)) {
                    // a mark that reads no measure (a rule at a value) is drawn once
                    if (k === 0) {
                        out.push(m);
                    }
                    return;
                }
                out.push({
                    kind: m.kind,
                    name: j === first ? clip(seriesName(data, k), MAX_TEXT) : null,
                    x: m.x,
                    y: { f: { k: "v", i: k } },
                    x2: m.x2,
                    y2: m.y2,
                    color: k === 0 && m.color !== null ? m.color : { fixed: c },
                    size: m.size,
                    label: m.label !== null ? { k: "v", i: k } : null,
                    opacity: m.opacity,
                    decimals: m.decimals,
                    stack: m.stack,
                    percent: m.percent,
                    right: m.right,
                });
            });
        }
        marks = out;
        hidden = cols - series;
    }
    const t = spec.text || {};
    const show = (part: string): boolean | null => (t[part] && typeof t[part].show === "boolean" ? t[part].show : null);
    const labels = show("labels");
    if (labels !== null) {
        marks = marks.map((m) => {
            if (m.kind === "text" || m.kind === "rule" || m.kind === "rect") {
                return m;
            }
            if (labels === false) {
                return Object.assign({}, m, { label: null });
            }
            const y = m.y && m.y.f && m.y.f.k === "v" ? m.y.f : null;
            return m.label === null && y !== null ? Object.assign({}, m, { label: y }) : m;
        });
    }
    // a name may say its mark's measure (`{value}`)
    marks = marks.map((m) => {
        const f = m.y && m.y.f && m.y.f.k === "v" ? m.y.f.i : -1;
        return m.name === null || m.name.indexOf(MEASURE_NAME) < 0 ? m : Object.assign({}, m, { name: clip(m.name.split(MEASURE_NAME).join(f >= 0 ? seriesName(data, f) : ""), MAX_TEXT) });
    });
    const xs = show("x");
    const ys = show("y");
    const xt = show("xTitle");
    const yt = show("yTitle");
    const valueNames: string[] = [];
    for (let k = 0; k < Math.min(cols, Math.max(used, cols - hidden)); k++) {
        valueNames.push(seriesName(data, k));
    }
    const xTitle = xt === false ? null : spec.x.title !== null ? spec.x.title : xt === true && data.catName && data.catName.trim() !== "" ? data.catName : null;
    const yTitle = yt === false ? null : spec.y.title !== null ? spec.y.title : yt === true && valueNames.length > 0 ? valueNames.join(", ") : null;
    const x: Axis = Object.assign({}, spec.x, { axis: xs !== null ? xs : spec.x.axis, title: xTitle });
    const y: Axis = Object.assign({}, spec.y, { axis: ys !== null ? ys : spec.y.axis, title: yTitle });
    // the right axis takes the y axis's switches
    const y2: Axis = Object.assign({}, spec.y2, { axis: ys !== null ? ys : spec.y2.axis, title: yt === false ? null : spec.y2.title });
    const lg = show("legend");
    return { spec: Object.assign({}, spec, { marks, x, y, y2, legend: lg !== null ? lg : spec.legend }), hidden };
}

/** Whether a value axis's labels, written in full, pass the 36 px beside the plot and the padding before them: they are then written short (`10bn`). */
function tooWide(ticks: string[], size: number, tick: number): boolean {
    const room = (40 * size) / tick;
    return ticks.some((s) => est(s, size) > room);
}

/** `v` with `d` decimals and the unit its format says, in display units `units` (automatic from `maxAbs`) unless the format counts in percent or in thousands itself. */
function withUnit(unit: FormatUnit, v: number, d: number | null, units: number | null, maxAbs: number, lang: string): string {
    const s = numText(unit.count(v), d, unitOf(unit.counts() ? null : units, maxAbs), lang);
    // (without display units a number is alone but for its currency: that is how one drops `GWh`)
    return units === 1 && unit.worded() && !unit.counts() ? s : unit.wrap(s);
}

/** The labels of the ticks of value axis `y`, in the display units and decimals of its text settings `set`, with the unit of its measures; short (`10bn`) where they are too wide. `percent`: the axis of a 100 % stack. */
function valueTicks(y: Domain, set: any, unit: FormatUnit, percent: boolean, lang: string, size: number, tick: number): string[] {
    const units = !percent && typeof set.units === "number" ? set.units : null;
    const most = Math.max(Math.abs(y.lo), Math.abs(y.hi));
    const u = unitOf(unit.counts() ? null : units, most);
    const d = typeof set.decimals === "number" ? set.decimals : tickDecimals(unit.count(y.step) / u);
    const all = y.ticks.map((v) => {
        const s = withUnit(unit, v, d, units, most, lang);
        return percent ? percentText(s, lang) : s;
    });
    if (percent || typeof set.units === "number" || !tooWide(all, size, tick)) {
        return all;
    }
    return y.ticks.map((v) => unit.wrap(compact(unit.count(v), null, lang)));
}

/** The measures the encodings `ends` read. */
function measuresOf(ends: (Enc | null)[]): number[] {
    const out: number[] = [];
    for (const e of ends) {
        if (e && e.f && e.f.k === "v") {
            out.push(e.f.i);
        }
    }
    return out;
}

/** The measures of the marks of one value axis, the right one or the left. */
function axisMeasures(spec: Spec, right: boolean): number[] {
    const ends: (Enc | null)[] = [];
    for (const m of spec.marks.filter((x) => x.right === right)) {
        ends.push(m.y, m.y2);
    }
    return measuresOf(ends);
}

/** The label of tick `v` of a linear x axis whose ticks are `step` apart: as the format of the category or of the measures it is of writes it; null for a part of a whole number (2017.5 on an axis of years in `0`). */
function numberTick(spec: Spec, data: SpecData, v: number, step: number): string | null {
    const ends: (Enc | null)[] = [];
    for (const m of spec.marks) {
        ends.push(m.x, m.x2);
    }
    const s = ends.some((e) => !!e && !!e.f && e.f.k === "c") ? tickText(v, data.catFormat, data.lang) : null;
    if (s !== null) {
        return s !== "" ? s : null;
    }
    const unit = unitFor(data, measuresOf(ends));
    return unit.wrap(localNum(fmtFixed(unit.count(v), tickDecimals(unit.count(step))), data.lang));
}

/** The line saying how many bound measures the spec leaves undrawn. */
function noticeText(hidden: number, cols: number, lang: string): string {
    return word(lang, "{0} of {1} measures not drawn: the spec does not read them", hidden, cols);
}

/**
 * Lays out `spec` over `data` in a `w`×`h` visual (docs/formats/spec-visual.md "Layout"). With
 * `hits`, also lists the data points drawn (the primitives are the same with or without it).
 * `theme` is the report theme's colours, or `{colors, background}`. With a field in the `facet`
 * role (`data.facets`), a grid of small multiples.
 */
export function layout(given: Spec, data: SpecData, w: number, h: number, hits?: Hit[], theme?: any, extra?: Extra): Prim[] {
    const more: Extra = extra || {};
    const points = hits || [];
    const k = lookFor(given, data, theme);
    const zone = noticeOf(k, w, h);
    const rtl = turned(given.style && given.style.direction, data.locale);
    // the rows not read are said on a line under the drawing
    const cuts = withImages(withRows([], data.unread), k);
    if (rows(data) === 0) {
        nothing(cuts, false);
    }
    const icons = iconsIn(data, k);
    // what an icon of a pictogram stands for is said under it
    if (icons && icons.icons.repeat > 0 && data.values.length === 1) {
        unitCut(cuts, localNum(fmtAuto(icons.icons.repeat), data.lang), (data.names || [])[0] || "");
    }
    const room = roomOver(cuts, h, zone);
    // each part in its zone, when one is set
    const base = Array.isArray(theme) ? { colors: theme } : theme;
    const run = (of: SpecData, p: Pass, bw: number, bh: number) => {
        const mine: Hit[] = [];
        const e: Extra = {};
        const prims = laidOut(given, of, bw, bh, mine, Object.assign({}, base, { pass: p }), e);
        return { prims, hits: mine, chart: e.chart, key: e.key } as Drawing;
    };
    const rest = (d: Drawing, dx: number, dy: number) => {
        for (const hit of d.hits || []) {
            if (typeof hit.x === "number") {
                hit.x = r2(hit.x + dx);
                hit.y = r2(hit.y + dy);
            }
        }
    };
    const whole = (of: SpecData): { out: Prim[]; points: Hit[]; more: Extra } => {
        if (insideOf(k)) {
            const d = arrange(k, rtl, legendFirst(data.legendFirst), w, h, room, (p, bw, bh) => run(of, p, bw, bh), rest);
            return { out: d.prims, points: d.hits || [], more: { legend: d.legend || null, zones: d.zones } };
        }
        const [mine, e]: [Hit[], Extra] = [[], {}];
        return { out: laidOut(given, of, w, room, mine, theme, e), points: mine, more: e };
    };
    let laid = whole(data);
    if (icons) {
        const x = whole(Object.assign({}, data, { tags: tagsOf(icons) }));
        // a name goes before its icon does
        laid = keepsNames(icons, x.out, laid.out) ? x : laid;
    }
    const out = laid.out;
    points.push(...laid.points);
    Object.assign(more, laid.more);
    let drawn: Row[] = [];
    if (k.id || icons) {
        drawn = rowsDrawn(points, (r) => ({ names: [catLabel(data, r)] }));
        standOut(out, k, drawn);
    }
    settle(out, k, w, h);
    if (icons) {
        if (data.values.length === 1 && !repeatIcons(out, k, icons, drawn, 0, (r) => valueAt(data, 0, r))) {
            for (let i = cuts.length - 1; i >= 0; i--) {
                if (cuts[i].said !== undefined) {
                    cuts.splice(i, 1);
                }
            }
        }
        put(out, k, icons, w, h, drawn);
        more.legend = untagged(more.legend);
    }
    if (room < h) {
        sayCuts(cuts, out, k, data.lang, w, h, zone);
    }
    // some marks are of the data's rows, not a rule or a band that stands alone
    const ofRows = given.marks.some((m) => m.kind !== "rule" && m.kind !== "rect");
    const count = rows(data);
    const none = (l: any[][] | undefined) => (l || []).every((c) => c.every((v) => v === null || v === undefined));
    if (points.length === 0 && ofRows && count > 0 && data.values.length > 0 && none(data.values) && none(data.texts)) {
        nothing(cuts, false);
    }
    const why = whyEmpty(cuts);
    if (why !== null || unplaced(cuts, points.length > 0 || !ofRows, count, w, h)) {
        // no value, or no room for them: the visual says so rather than draw an axis of nothing
        out.length = 0;
        points.length = 0;
        more.legend = null;
        more.zones = undefined;
    }
    sayEmpty(why, out, k, data.lang, w, h, count);
    if (!rtl) {
        return out;
    }
    for (const hit of points) {
        if (typeof hit.x === "number") {
            hit.x = r2(w - hit.x);
        }
    }
    if (more.legend) {
        more.legend = mirrorLegend(more.legend, w);
    }
    if (more.zones) {
        more.zones = mirrorZones(more.zones, w);
    }
    return mirror(out, w);
}

/** The icons of the categories of `data`, when look `k` has some. */
function iconsIn(data: SpecData, k: Look): Table | null {
    const one = data.values.length === 1;
    return tableOf(k, () => data.cats.map((c, i) => ({ names: c && c.kind === "text" ? [c.s] : [], figure: one ? valueAt(data, 0, i) : null, target: null })), (s) => parseIso(s) !== null);
}

/** Value `m` of row `i`, null for one that is no number. */
function valueAt(data: SpecData, m: number, i: number): number | null {
    const v = (data.values[m] || [])[i];
    return typeof v === "number" && isFinite(v) ? v : null;
}

function laidOut(given: Spec, data: SpecData, w: number, h: number, hits: Hit[] | undefined, theme: any, extra: Extra): Prim[] {
    if (data.facets && data.facets.length > 0) {
        return layoutFacets(given, data, w, h, hits, theme, false, extra);
    }
    return layoutSorted(given, data, w, h, hits, theme, noPanel(), extra);
}

/** What a layout draws besides its spec: a small multiple's title (in place of the notice and the legend) and the grid's shared scales; `beside`: the legend's column and the card behind both are drawn already; `count`: how many panels the grid has. */
interface Panel { title: string | null; y: Domain | null; y2: Domain | null; x: Domain | null; beside: boolean; count: number; }

function noPanel(): Panel {
    return { title: null, y: null, y2: null, x: null, beside: false, count: 1 };
}

/** One chart (or panel) with its rows sorted; the hits keep the data's row numbers. */
function layoutSorted(given: Spec, data: SpecData, w: number, h: number, hits: Hit[] | undefined, theme: any, panel: Panel, extra: Extra): Prim[] {
    const sort = given.x.scale === "band" ? given.x.sort : null;
    if (sort === null) {
        return layoutRows(given, data, w, h, hits, theme, panel, extra);
    }
    // a sorted band scale lays out the rows in its order; the hits keep the data's row numbers
    const order = sortOrder(given, data, sort);
    const mine: Hit[] = [];
    const out = layoutRows(given, reordered(data, order), w, h, hits ? mine : undefined, theme, panel, extra);
    if (hits) {
        for (const hit of mine) {
            hit.row = order[hit.row] !== undefined ? order[hit.row] : hit.row;
            hits.push(hit);
        }
    }
    return out;
}

/** Texts by code point (as Rust compares strings). */
function cmpText(a: string, b: string): number {
    const x = Array.from(a);
    const y = Array.from(b);
    for (let i = 0; i < Math.min(x.length, y.length); i++) {
        const d = (x[i].codePointAt(0) || 0) - (y[i].codePointAt(0) || 0);
        if (d !== 0) {
            return d < 0 ? -1 : 1;
        }
    }
    return x.length === y.length ? 0 : x.length < y.length ? -1 : 1;
}

/** The rows of `data` in the order `sort` gives (stable; a row without the value last). A sort by the stack reads the stacked marks of `spec` as drawn over `data` (resolve): those of the first stacked mark's kind, so an area and the line on its edge count once. */
function sortOrder(spec: Spec, data: SpecData, sort: Sort): number[] {
    const n = rows(data);
    const order: number[] = [];
    for (let i = 0; i < n; i++) {
        order.push(i);
    }
    const keyed = (keys: (number | null)[]) => {
        order.sort((a, b) => {
            const x = keys[a];
            const y = keys[b];
            if (x !== null && x !== undefined && y !== null && y !== undefined) {
                const d = sort.descending ? y - x : x - y;
                return d < 0 ? -1 : d > 0 ? 1 : 0;
            }
            return x !== null && x !== undefined ? -1 : y !== null && y !== undefined ? 1 : 0;
        });
    };
    if (sort.by === null) {
        // the sum of the stack's values at each row (null: no stacked value)
        const ks: number[] = [];
        const marks = resolve(spec, data, []).spec.marks;
        const lead = marks.find((m) => m.stack);
        for (const m of marks) {
            if (m.stack && lead && m.kind === lead.kind && m.y && m.y.f && m.y.f.k === "v") {
                ks.push(m.y.f.i);
            }
        }
        const keys: (number | null)[] = [];
        for (let i = 0; i < n; i++) {
            let t: number | null = null;
            for (const k of ks) {
                const v = value(data, k, i);
                if (v !== null) {
                    t = (t === null ? 0 : t) + v;
                }
            }
            keys.push(t);
        }
        keyed(keys);
    } else if (sort.by.k === "v") {
        const keys: (number | null)[] = [];
        for (let i = 0; i < n; i++) {
            keys.push(value(data, sort.by.i, i));
        }
        keyed(keys);
    } else {
        // numbers and dates before texts; texts by code point
        const key = (i: number): [number, number, string] => {
            const c = data.cats[i];
            return c && (c.kind === "num" || c.kind === "date") ? [0, c.n, ""] : [1, 0, c ? c.s : ""];
        };
        order.sort((a, b) => {
            const x = key(a);
            const y = key(b);
            const o = x[0] !== y[0] ? (x[0] < y[0] ? -1 : 1) : x[1] !== y[1] ? (x[1] < y[1] ? -1 : 1) : cmpText(x[2], y[2]);
            return sort.descending ? -o : o;
        });
    }
    return order;
}

/** `data`'s rows `rowsOf` (null: a row without values) under categories `cats`. */
function subset(data: SpecData, cats: Cat[], rowsOf: (number | null)[]): SpecData {
    const cols = (c: (number | null)[][]) => c.map((col) => rowsOf.map((i) => (i !== null && typeof col[i] === "number" && isFinite(col[i] as number) ? col[i] : null)));
    const kept = (c: (string | null)[][] | undefined) => (c || []).map((col) => rowsOf.map((i) => (i !== null && typeof col[i] === "string" ? col[i] : null)));
    return Object.assign({}, data, { cats, values: cols(data.values), highlights: cols(data.highlights || []), facets: [], texts: kept(data.texts), formats: kept(data.formats), tints: (data.tints || []).length > 0 ? rowsOf.map((i, at) => tintOf(data, i === null ? -1 : i, at)) : [] });
}

/** `data` with its rows in `order`. */
function reordered(data: SpecData, order: number[]): SpecData {
    const cats = order.map((i) => data.cats[i] || { kind: "text" as const, s: "", n: 0 });
    return subset(data, cats, order.slice());
}

/** A stacked mark's segment at a row: where it starts, its length (the value, or its share of the row's stacked sizes in a 100 % stack) and whether it is the outermost of its side. */
type Seg = [number, number, boolean];

/** Where each stacked mark's segment starts at each row, its length and whether it is the outermost of its side: positive values pile up from 0, negative ones down, in the marks' order. Bars stack on bars, areas on areas and lines on lines, so a stacked line over the same measures runs along the stacked areas' edges. A missing value adds nothing. */
function stackBases(spec: Spec, data: SpecData, n: number): Seg[][] {
    const out: Seg[][] = spec.marks.map(() => []);
    for (const kind of ["bar", "area", "line"]) {
        if (spec.marks.some((m) => m.stack && m.kind === kind)) {
            stackKind(spec, data, n, kind, out);
        }
    }
    return out;
}

/** The segments of the stacked marks of `kind` (stackBases). */
function stackKind(spec: Spec, data: SpecData, n: number, kind: string, out: Seg[][]): void {
    const stacked = (m: Mark): number => (m.stack && m.kind === kind && m.y && m.y.f && m.y.f.k === "v" ? m.y.f.i : -1);
    // a 100 % stack: the sizes of each row's stacked values make 100
    const sizes: number[] = [];
    const pos: number[] = [];
    const neg: number[] = [];
    const lastPos: number[] = [];
    const lastNeg: number[] = [];
    for (let i = 0; i < n; i++) {
        sizes.push(0);
        pos.push(0);
        neg.push(0);
        lastPos.push(-1);
        lastNeg.push(-1);
    }
    for (const m of spec.marks) {
        const k = stacked(m);
        if (m.percent && k >= 0) {
            for (let i = 0; i < n; i++) {
                const v = value(data, k, i);
                if (v !== null) {
                    sizes[i] += Math.abs(v);
                }
            }
        }
    }
    spec.marks.forEach((m, mi) => {
        const k = stacked(m);
        if (k < 0) {
            return;
        }
        const col: Seg[] = [];
        for (let i = 0; i < n; i++) {
            const v = value(data, k, i);
            if (v === null) {
                col.push([0, 0, false]);
                continue;
            }
            const len = m.percent ? (sizes[i] > 0 ? v / sizes[i] * 100 : 0) : v;
            const sum = v < 0 ? neg : pos;
            col.push([sum[i], len, false]);
            sum[i] += len;
            (v < 0 ? lastNeg : lastPos)[i] = mi;
        }
        out[mi] = col;
    });
    for (const last of [lastPos, lastNeg]) {
        last.forEach((mi, i) => {
            if (mi >= 0 && out[mi][i]) {
                out[mi][i][2] = true;
            }
        });
    }
}

/** The values a y domain holds: every y and y2 of the marks on the left (or right) axis, a stacked mark's end. */
function yValues(spec: Spec, data: SpecData, stack: Seg[][], right: boolean): number[] {
    const n = rows(data);
    const yv: number[] = [];
    spec.marks.forEach((m, mi) => {
        if (m.right !== right) {
            return;
        }
        for (const e of [m.y, m.y2]) {
            if (e === null) {
                continue;
            }
            if (e.f && e.f.k === "v") {
                for (let i = 0; i < n; i++) {
                    const v = value(data, e.f.i, i);
                    if (v !== null) {
                        const s = stack[mi] ? stack[mi][i] : undefined;
                        yv.push(s ? s[0] + s[1] : 0 + v);
                    }
                }
            } else if (e.n !== undefined) {
                yv.push(e.n);
            }
        }
    });
    return yv;
}

/** Row `i`'s category as a number on a linear or time scale. */
function catNumOf(spec: Spec, data: SpecData, i: number): number | null {
    const c = data.cats[i];
    if (!c) {
        return null;
    }
    if (c.kind === "num" || c.kind === "date") {
        return c.n;
    }
    return spec.x.scale === "time" ? parseIso(c.s) : null;
}

/** An x encoding's value at row `i` on a linear or time scale. */
function xValueOf(spec: Spec, data: SpecData, e: Enc, i: number): number | null {
    if (e.f) {
        return e.f.k === "c" ? catNumOf(spec, data, i) : value(data, e.f.i, i);
    }
    if (e.n !== undefined) {
        return e.n;
    }
    return e.s !== undefined ? parseIso(e.s) : null;
}

/** The values a linear or time x domain holds. */
function xValues(spec: Spec, data: SpecData): number[] {
    const xv: number[] = [];
    for (const m of spec.marks) {
        for (const e of [m.x, m.x2]) {
            if (e === null) {
                continue;
            }
            for (let i = 0; i < rows(data); i++) {
                const v = xValueOf(spec, data, e, i);
                if (v !== null) {
                    xv.push(v);
                }
            }
        }
    }
    return xv;
}

/** What tells series `n` drawn by `m` from another without colour (high contrast). */
function inkOf(m: Mark, n: number): Ink {
    // stacked areas lie side by side: nothing to see through
    const kind = m.kind === "line" ? "dash" : m.kind === "area" && !m.stack ? "veil" : m.kind === "point" ? "shape" : "hatch";
    return { kind, n };
}

/** A legend item: its name, its colour and its ink. */
type Item = [string, string, Ink];

/** The marks of the series that have a colour by their name, or by their measure's, in it. */
function namedMarks(r: { spec: Spec; hidden: number }, data: SpecData, byName: (label: string, other: string) => string): { spec: Spec; hidden: number } {
    const marks = r.spec.marks.map((m) => {
        if (m.color && !m.color.fixed) {
            return m;
        }
        const f = m.y && m.y.f && m.y.f.k === "v" ? m.y.f.i : -1;
        const own = byName(m.name || "", f >= 0 ? byName(seriesName(data, f), "") : "");
        return own === "" ? m : Object.assign({}, m, { color: { fixed: own } });
    });
    return { spec: Object.assign({}, r.spec, { marks }), hidden: r.hidden };
}

/** The legend's items: the named marks, else the categories of a mark coloured by category. */
function legendItems(spec: Spec, data: SpecData, palette: string[], byName: (label: string, other: string) => string = (_, other) => other): Item[] {
    const pal = (i: number) => palette[i % Math.max(palette.length, 1)] || "";
    const items: Item[] = [];
    spec.marks.forEach((m, mi) => {
        if (m.name !== null) {
            items.push([m.name, m.color && m.color.fixed ? m.color.fixed : pal(mi), inkOf(m, mi)]);
        }
    });
    const by = spec.marks.filter((m) => !!(m.color && m.color.byCategory))[0];
    if (items.length === 0 && by) {
        for (let i = 0; i < Math.min(rows(data), 20); i++) {
            items.push([catName(data, i), byName(catName(data, i), pal(i)), inkOf(by, i)]);
        }
    }
    return items;
}

/** The legend's title: the text given, else the category field's name where the legend names categories; "" when it is not shown. */
function legendTitleOf(spec: Spec, data: SpecData): string {
    if (!spec.legendTitle.show) {
        return "";
    }
    const own = spec.legendTitle.text.trim();
    if (own !== "") {
        return own;
    }
    return spec.marks.some((m) => m.name !== null) || !data.catName ? "" : data.catName.trim();
}

/** A visual whose legend stands at one side: the legend in its column, then `plot` drawn in the width that is left (null: no side named, or no room for both). `card`: the card behind both; `extra` takes the view of a legend that overflows its column. */
function withSide(spec: Spec, data: SpecData, look: Look, items: Item[], w: number, h: number, hits: Hit[] | undefined, card: boolean, extra: Extra, plot: (w: number, hits: Hit[] | undefined) => Prim[]): Prim[] | null {
    if (!aside(spec.legendSide)) {
        return null;
    }
    const place = placed(spec.legendSide, turned(spec.style && spec.style.direction, data.locale));
    const t = textOpts(spec.text, "legend", look.name, look.text);
    const title = legendTitleOf(spec, data);
    const names = items.map((i) => i[0]);
    const key = keyFor(items);
    const wide = sideWidth(title, names, key, t.set.size, w);
    const mine: Hit[] = [];
    const inner = wide > 0 ? plot(w - wide, hits ? mine : undefined) : [];
    if (inner.length === 0) {
        return null;
    }
    const out: Prim[] = [];
    if (card) {
        pushCard(out, look, w, h);
    }
    extra.legend = sideLegend(out, look, place, wide, title, names, items.map((i) => i[1]), key, t.set.size, look.text, w, h, (p) => dressed(p, t), (i) => items[i][2], legendFirst(data.legendFirst));
    const dx = place === "Left" ? wide : 0;
    const base = out.length;
    for (const hit of mine) {
        if (hit.prim >= 0) {
            hit.prim += base;
        }
        if (typeof hit.x === "number") {
            hit.x = r2(hit.x + dx);
        }
        (hits || []).push(hit);
    }
    for (const p of inner) {
        out.push(shifted(p, dx, 0));
    }
    return out;
}

/** The legend of `items` for a layout run for it (./runtime/zones). */
function described(spec: Spec, data: SpecData, look: Look, items: Item[]): Described {
    const t = textOpts(spec.text, "legend", look.name, look.text);
    const place = aside(spec.legendSide) ? placed(spec.legendSide, turned(spec.style && spec.style.direction, data.locale)) : spec.legendBelow ? "Bottom" : "Top";
    return { title: legendTitleOf(spec, data), items: items.map(([name, color, ink]) => ({ name, color, ink: ink.kind, n: ink.n })), key: keyFor(items), size: t.set.size, ink: look.text, dress: (p) => dressed(p, t), place };
}

/** The room each of the legend's `items` gives its swatch: a line's when one is a line. */
function keyFor(items: Item[]): Key {
    return items.some((i) => i[2].kind === "dash") ? "dotted" : "bar";
}

/** The legend row at `head`, after its `title` ("": none): a swatch and a name per item, from item `first` with how many are out of view when they do not all fit. Returns the view of a row that overflows. */
function pushLegend(out: Prim[], look: Look, title: string, items: Item[], pad: number, head: number, w: number, TL: TextSet, name: number, first: number): LegendView | null {
    const ly = head + (TL.size - name) / 2;
    const height = 18 + (TL.size - name);
    const before = out.length;
    const x0 = legendTitleBefore(out, look, title, pad, ly + 9, w - pad, TL.size, (p) => styled(TL.color === look.text ? p : Object.assign(p, { fill: TL.color }), TL));
    const at = { x0, right: w - pad, top: head, height, bar: head + height - 1, gap: 12, size: TL.size, key: reach(keyFor(items)) };
    const row = legendRowOf(items.map((i) => i[0]), (s) => clipTo(s, 30), at, first, look.text);
    if ((row.entries.length === 0 || (row.squeezed && !look.earlier)) && title !== "") {
        // the title left too little room for the entries: the entries alone
        out.length = before;
        return pushLegend(out, look, "", items, pad, head, w, TL, name, first);
    }
    const written = (x: number, s: string) => styled(text(x, ly + 9, s, TL.size, TL.color, "start", 0), TL);
    for (const e of row.entries) {
        const it = items[e.i];
        pushKey(out, look, keyOf(it[2].kind), e.x, ly + 9, it[1], it[2].kind, it[2].n);
        out.push(written(e.x + at.key, e.name));
    }
    if (row.mark) {
        out.push(written(row.mark.x, row.mark.name));
    }
    settleRow(out, before, row.end, w - pad, look);
    return row.view;
}

/** The notice line (which measures or small multiples are not drawn). */
function pushNotice(out: Prim[], look: Look, s: string, pad: number, w: number): void {
    out.push(text(pad, pad + 6, clipTo(s, Math.max(Math.floor((w - 2 * pad) / (look.tick * 0.55)), 1)), look.tick, look.text, "start", 0));
}

/** A tick label of a 100 % stack's axis: the share with a percent sign. */
export function percentText(s: string, lang: string): string {
    return s + cultureOf(lang).percent;
}

/** The gridlines `lines` ([x1, y1, x2, y2] each) of one of `count` panels, as the spec's `grid` draws them. */
function pushGrid(out: Prim[], g: GridLook, look: Look, lines: number[][], count: number): void {
    const ink = g.color !== null ? g.color : look.grid;
    if (look.id && g.color === null && g.width === 1 && g.style === "solid") {
        // the spec says nothing of them: as the identity draws them
        const own = gridOf(look);
        if (!own.show) {
            return;
        }
        g = Object.assign({}, g, own);
    }
    const [on, off] = g.style === "dashed" ? [4 * g.width, 3 * g.width] : [g.width, 2 * g.width];
    let long = 0;
    for (const l of lines) {
        long += l[2] - l[0] + (l[3] - l[1]);
    }
    const f = Math.max((long / (on + off)) * count / MAX_GRID_DASHES, 1);
    for (const l of lines) {
        if (g.style === "solid" || f === 1) {
            styledLine(out, [l[0], l[1]], [l[2], l[3]], ink, g.width, g.style);
        } else {
            dashes(out, [[l[0], l[1]], [l[2], l[3]]], ink, g.width, on * f, off * f);
        }
    }
}

/** `layout` over the rows in the data's order. */
/** The look a spec asks for over `data` in a report whose theme is `theme` (its colours alone, or `{colors, background}`). */
function lookFor(given: Spec, data: SpecData, theme: any): Look {
    const k = lookOf(given.style, Array.isArray(theme) ? { colors: theme } : theme && typeof theme === "object" ? theme : { colors: [] });
    k.align = given.legendAlign;
    // under Bold one of the series the legend names is in colour
    return k.focus === "" || !bold(k) ? k : ledBy(k, legendItems(resolve(given, data, k.palette).spec, data, k.palette).map((i) => i[0]));
}

function layoutRows(given: Spec, data: SpecData, w: number, h: number, hits: Hit[] | undefined, theme: any, panel: Panel, extra: Extra): Prim[] {
    const out: Prim[] = [];
    if (!isFinite(w) || !isFinite(h)) {
        return out;
    }
    const look = lookFor(given, data, theme);
    const tick = look.tick;
    const name = look.name;
    const palette = given.ownPalette ? given.palette : look.palette;
    const byName = namedInks(look);
    const { spec: resolved, hidden } = namedMarks(resolve(given, data, palette), data, byName);
    const { spec, legendAt } = giveWay(resolved, panel, w, h);
    const TX = textSet(spec, "x", tick, look.text);
    const TY = textSet(spec, "y", tick, look.text);
    const TXT = textSet(spec, "xTitle", name, look.text);
    const TYT = textSet(spec, "yTitle", name, look.text);
    const TL = textSet(spec, "legend", name, look.text);
    const n = rows(data);
    const pad = spec.padding;
    // the legend (none in a small multiple: the grid has it)
    const items = panel.title !== null || panel.beside ? [] : legendItems(spec, data, palette, byName);
    let legend = legendAt && look.pass !== "chart" && (spec.legend === null ? true : spec.legend) && items.length > 0;
    if (legend && look.pass === "key") {
        extra.key = described(spec, data, look, items);
    }
    const sided = legend ? withSide(spec, data, look, items, w, h, hits, true, extra, (room, mine) => layoutRows(given, data, room, h, mine, theme, Object.assign({}, panel, { beside: true }), {})) : null;
    if (sided !== null) {
        return sided;
    }
    // the right axis: its ticks and title take room on the right
    const rightMarks = spec.marks.some((m) => m.right);
    const raxis = rightMarks && spec.y2.axis;
    const rtitle = rightMarks ? spec.y2.title : null;
    const percent = spec.marks.some((m) => m.stack && m.percent);
    const below = spec.legendBelow;
    const legendH = 18 + LEGEND_GAP + (TL.size - name);
    // a line saying which measures are not drawn (a small multiple: its title), then the legend
    // row, then half the top y tick label (10 px text centred on its tick) and 1 px; larger text
    // takes more room
    let notice = panel.title !== null ? panel.title : hidden > 0 ? noticeText(hidden, Math.min(data.values.length, MAX_VALUES), data.lang) : null;
    const headOf = (n: boolean) => pad + (n ? 14 : 0);
    const topOf = (n: boolean) => headOf(n) + (legend && !below ? legendH : 0) + (((legend && !below) || n) && (spec.y.axis || raxis) ? 6 + (TY.size - tick) / 2 : 0);
    // the plot, its axes and titles end here: over the legend when it is below
    const footOf = () => h - (legend && below ? legendH : 0);
    let head = headOf(notice !== null);
    let top = topOf(notice !== null);
    const left = pad + (spec.y.axis ? 36 * TY.size / tick : 0) + (spec.y.title !== null ? 14 + (TYT.size - name) : 0);
    const bottomOf = () => footOf() - pad - (spec.x.axis ? 18 + (TX.size - tick) : 0) - (spec.x.title !== null ? 14 + (TXT.size - name) : 0);
    let bottom = bottomOf();
    const right = w - pad - (raxis ? 36 * TY.size / tick : 0) - (rtitle !== null ? 14 + (TYT.size - name) : 0);
    if (notice !== null && (right - left < 8 || bottom - top < 8)) {
        // a visual too small for the notice still draws its plot
        notice = null;
        head = headOf(false);
        top = topOf(false);
    }
    if (legend && (right - left < 8 || bottom - top < 8)) {
        // nor for the legend
        legend = false;
        top = topOf(false);
        bottom = bottomOf();
    }
    if (right - left < 8 || bottom - top < 8) {
        return out;
    }
    if (!panel.beside) {
        pushCard(out, look, w, h);
    }
    if (panel.title === null) {
        extra.chart = [left, top, right - left, bottom - top];
    }
    if (spec.plotArea.color !== null) {
        // (`role: plot`: the host's background in high contrast)
        out.push(Object.assign(rect(left, top, right - left, bottom - top, spec.plotArea.color, r2(1 - spec.plotArea.transparency / 100)), { role: "plot" }));
    }
    // the y domains: every y and y2 (a stacked mark's end) of the marks on each axis, unless the
    // grid of small multiples shares them
    const stack = stackBases(spec, data, n);
    const ydom = panel.y !== null ? panel.y : domain(yValues(spec, data, stack, false), spec.y.zero, spec.y.min, spec.y.max, 5);
    const y2dom = !rightMarks ? null : panel.y2 !== null ? panel.y2 : domain(yValues(spec, data, stack, true), spec.y2.zero, spec.y2.min, spec.y2.max, 5);
    const f = new Frame(spec, data, n, left, right, top, bottom, ydom, null, look, palette, byName, stack);
    if (spec.x.scale !== "band") {
        f.x = panel.x !== null ? panel.x : domain(xValues(spec, data), spec.x.zero, spec.x.min, spec.x.max, spec.x.scale === "time" ? 4 : 5);
    }
    const grid: number[][] = [];
    const gridline = (x1: number, y1: number, x2: number, y2: number) => {
        grid.push([x1, y1, x2, y2]);
    };
    if (spec.y.grid) {
        for (const t of f.y.ticks) {
            const yy = f.ys(t);
            gridline(left, yy, right, yy);
        }
    }
    if (spec.x.grid && f.x) {
        for (const t of f.x.ticks) {
            const xx = f.xs(t);
            gridline(xx, top, xx, bottom);
        }
    }
    if (spec.y2.grid && y2dom !== null) {
        for (const t of y2dom.ticks) {
            const yy = f.ysIn(y2dom, t);
            gridline(left, yy, right, yy);
        }
    }
    pushGrid(out, spec.grid, look, grid, panel.count);
    // each bar mark has its slot of the band, the stacked ones share the slot of the first
    const slots: number[] = spec.marks.map(() => 0);
    let nb = 0;
    let stacked = -1;
    spec.marks.forEach((m, mi) => {
        if (m.kind !== "bar") {
            return;
        }
        let slot: number;
        if (m.stack && stacked >= 0) {
            slot = stacked;
        } else {
            slot = nb;
            nb += 1;
        }
        if (m.stack) {
            stacked = slot;
        }
        slots[mi] = slot;
    });
    const labels: Label[] = [];
    const taken = new Taken(w);
    // the lines of the marks
    const lines = new Clear();
    const stackedAreas = spec.marks.map((m, i) => (m.stack && m.kind === "area" ? i : -1)).filter((i) => i >= 0);
    spec.marks.forEach((m, mi) => {
        // the stacked areas are drawn together where the first one comes, so that none covers a
        // line or a label of another
        if (stackedAreas[0] === mi) {
            for (const ai of stackedAreas) {
                const a = spec.marks[ai];
                for (const r of runsOf(f, a, ai)) {
                    stackedArea(f, a, ai, r, f.markColor(a, ai), false, out);
                    if (litValue(f, a) >= 0) {
                        stackedArea(f, a, ai, r, f.markColor(a, ai), true, out);
                    }
                }
            }
        }
        if (m.right && y2dom !== null) {
            // a mark on the right axis is drawn on its scale
            const left = f.y;
            f.y = y2dom;
            mark(f, m, mi, [Math.max(nb, 1), slots[mi]], out, hits, labels, taken, lines);
            f.y = left;
        } else {
            mark(f, m, mi, [Math.max(nb, 1), slots[mi]], out, hits, labels, taken, lines);
        }
    });
    // the values over the marks, those that have a place of their own
    const foot = spec.x.axis ? bottom + 3 : h;
    for (const l of labels) {
        // over the line that would cross it, where there is room
        if (l.over >= 0) {
            const at = l.at;
            let up = 0;
            while (up <= RISE && (up === 0 || at[1] - up >= 0) && !lines.uncrossed([at[0], at[1] - up - 3, at[2], at[3] - up + 3], l.over)) {
                up += RISE_STEP;
            }
            if (up > 0 && up <= RISE && at[1] - up >= 0) {
                l.at = [at[0], at[1] - up, at[2], at[3] - up];
                l.prims = l.prims.map((p) => Object.assign({}, p, { y: r2(p.y - up) }));
            }
        }
        if (l.at[3] > foot || (spec.y.axis && l.at[0] < left - 3.01) || !taken.place(l.at, l.within)) {
            continue;
        }
        const base = out.length;
        for (const p of l.prims) {
            out.push(p);
        }
        if (hits) {
            hits.push({ row: l.row, prim: base + l.text, label: true, fade: faded(data, l.row) });
        }
    }
    if (spec.y.axis) {
        const ty = spec.text.y || {};
        // (a 100 % stack is in percent of its own)
        const all = valueTicks(f.y, ty, unitFor(data, percent ? [] : axisMeasures(spec, false)), percent, data.lang, TY.size, tick);
        const every = everyTick(f.y, bottom - top, TY.size);
        f.y.ticks.forEach((t, i) => {
            if (i % every === 0) {
                out.push(styled(text(left - 4, f.ys(t), all[i], TY.size, TY.color, "end", 0), TY));
            }
        });
    }
    if (raxis && y2dom !== null) {
        const ty = spec.text.y || {};
        const all = valueTicks(y2dom, ty, unitFor(data, axisMeasures(spec, true)), false, data.lang, TY.size, tick);
        const every = everyTick(y2dom, bottom - top, TY.size);
        y2dom.ticks.forEach((t, i) => {
            if (i % every === 0) {
                out.push(styled(text(right + 4, f.ysIn(y2dom, t), all[i], TY.size, TY.color, "start", 0), TY));
            }
        });
    }
    if (spec.x.axis) {
        out.push(line(left, bottom, right, bottom, spec.axisColor !== null ? spec.axisColor : look.axis, 1));
        const ly = bottom + 9 + (TX.size - tick) / 2;
        const dx = f.x;
        if (dx === null) {
            const labels: string[] = [];
            for (let i = 0; i < n; i++) {
                labels.push(clipTo(catName(data, i), 20));
            }
            let maxw = 0;
            for (const l of labels) {
                maxw = Math.max(maxw, est(l, TX.size));
            }
            maxw += 6;
            const k = Math.max(Math.ceil(n * maxw / (right - left)), 1);
            let end = -Infinity;
            labels.forEach((name, i) => {
                if (i % k === 0) {
                    const [x0, bw] = f.band(i);
                    const l = nameIn(name, TX.size, w - 4);
                    const x = inside(x0 + bw / 2, l, TX.size, w);
                    // (a name moved inside the visual can reach the one before)
                    const half = est(l, TX.size) / 2;
                    if (l === "" || x - half < end + 2) {
                        return;
                    }
                    end = x + half;
                    out.push(styled(text(x, ly, l, TX.size, TX.color, "middle", 0), TX));
                }
            });
        } else {
            let end = -Infinity;
            for (const t of dx.ticks) {
                // a tick of days or more: in the category's date format
                const label = spec.x.scale === "time" && dx.step >= MS_PER_DAY ? dateLabel(t, data.catFormat, data.lang) : null;
                const s = spec.x.scale === "time" ? (label !== null ? label : dateText(t, dx.step < MS_PER_DAY)) : numberTick(spec, data, t, dx.step);
                if (s === null) {
                    continue;
                }
                const x = inside(f.xs(t), s, TX.size, w);
                const half = est(s, TX.size) / 2;
                if (x - half < end + 2) {
                    continue;
                }
                end = x + half;
                out.push(styled(text(x, ly, s, TX.size, TX.color, "middle", 0), TX));
            }
        }
    }
    if (spec.y.title !== null) {
        out.push(styled(text(pad + 7 + (TYT.size - name) / 2, (top + bottom) / 2, clipTo(spec.y.title, 60), TYT.size, TYT.color, "middle", -90), TYT));
    }
    if (rtitle !== null) {
        out.push(styled(text(w - pad - 7 - (TYT.size - name) / 2, (top + bottom) / 2, clipTo(rtitle, 60), TYT.size, TYT.color, "middle", 90), TYT));
    }
    if (spec.x.title !== null) {
        out.push(styled(text((left + right) / 2, footOf() - pad - 7 - (TXT.size - name) / 2, clipTo(spec.x.title, 60), TXT.size, TXT.color, "middle", 0), TXT));
    }
    if (notice !== null && panel.title !== null) {
        // a small multiple's title, centred above its plot
        out.push(text(w / 2, pad + 7, clipTo(notice, Math.max(Math.floor((w - 2 * pad) / (name * 0.55)), 1)), name, look.text, "middle", 0));
    } else if (notice !== null) {
        pushNotice(out, look, notice, pad, w);
    }
    if (legend) {
        extra.legend = pushLegend(out, look, legendTitleOf(spec, data), items, pad, below ? footOf() - pad + LEGEND_GAP : head, w, TL, name, legendFirst(data.legendFirst));
    }
    return out;
}

/** What a chart in a low place leaves out (./runtime/room): its axis titles, and its legend's row, for a column at the side; whether the legend is still drawn. */
function giveWay(spec: Spec, panel: Panel, w: number, h: number): { spec: Spec; legendAt: boolean } {
    if (panel.title !== null) {
        return { spec, legendAt: true };
    }
    const out: Spec = Object.assign({}, spec);
    if (!titled(h)) {
        out.x = Object.assign({}, spec.x, { title: null });
        out.y = Object.assign({}, spec.y, { title: null });
        out.y2 = Object.assign({}, spec.y2, { title: null });
    }
    const place = aside(spec.legendSide) ? spec.legendSide : legendIn(spec.legendBelow ? "Bottom" : "Top", w, h);
    if (aside(place)) {
        out.legendSide = place;
    }
    return { spec: out, legendAt: place !== "" };
}

/** The line saying how many small multiples of `total` are left out where at most `most` are drawn. */
function panelsNotice(total: number, most: number, lang: string): string {
    return word(lang, "{0} of {1} small multiples not drawn: at most {2}", total - most, total, most);
}

function sameCat(a: Cat, b: Cat): boolean {
    return a.kind === b.kind && a.s === b.s && a.n === b.n;
}

/** Primitive `p` moved by (`dx`, `dy`) (a small multiple into its place in the grid). */
function shifted(p: Prim, dx: number, dy: number): Prim {
    const q: Prim = Object.assign({}, p);
    const mv = (k: string, d: number) => {
        if (typeof q[k] === "number") {
            q[k] = r2(q[k] + d);
        }
    };
    if (q.t === "rect" || q.t === "text") {
        mv("x", dx);
        mv("y", dy);
    } else if (q.t === "circle") {
        mv("cx", dx);
        mv("cy", dy);
    } else if (q.t === "line") {
        mv("x1", dx);
        mv("y1", dy);
        mv("x2", dx);
        mv("y2", dy);
    } else if (Array.isArray(q.points)) {
        q.points = q.points.map((pt: number[]) => [r2(pt[0] + dx), r2(pt[1] + dy)]);
    }
    return q;
}

/**
 * Small multiples (docs/formats/spec-visual.md "Small multiples"): one panel per value of the
 * `facet` role (in the order the values first come, at most MAX_PANELS) in a grid, each laid out
 * as the spec over its rows and titled with its value; the notice line and the legend above the
 * grid (`beside`: the legend is drawn already, in its column). The panels without room are left out,
 * the last ones first, and counted. With shared scales every panel has every category (each once, in the data's order,
 * sorted by the totals over the panels) and the same y, right y and x domains.
 */
function layoutFacets(given: Spec, data: SpecData, w: number, h: number, hits: Hit[] | undefined, theme: any, beside: boolean, extra: Extra): Prim[] {
    const out: Prim[] = [];
    if (!isFinite(w) || !isFinite(h)) {
        return out;
    }
    const n = rows(data);
    const blank: Cat = { kind: "text", s: "", n: 0 };
    const cat = (i: number): Cat => data.cats[i] || blank;
    const facets = data.facets || [];
    // the panels, in the order their values first come
    const keys: Cat[] = [];
    const panelOf: number[] = [];
    for (let i = 0; i < n; i++) {
        const c = facets[i] || blank;
        let k = keys.findIndex((x) => sameCat(x, c));
        if (k < 0) {
            keys.push(c);
            k = keys.length - 1;
        }
        panelOf.push(k);
    }
    const shown = Math.min(keys.length, MAX_PANELS);
    const drawn = (i: number) => panelOf[i] < shown;
    const independent = given.facet.independent;
    const look = lookFor(given, data, theme);
    const name = look.name;
    const palette = given.ownPalette ? given.palette : look.palette;
    const byName = namedInks(look);
    const { spec, hidden } = namedMarks(resolve(given, data, palette), data, byName);
    const TL = textSet(spec, "legend", name, look.text);
    const pad = spec.padding;
    // the categories every panel shares: each once, in the data's order, sorted by their totals
    let union: Cat[] = [];
    for (let i = 0; i < n; i++) {
        if (drawn(i) && !union.some((u) => sameCat(u, cat(i)))) {
            union.push(cat(i));
        }
    }
    const sort = given.x.scale === "band" ? given.x.sort : null;
    if (!independent && sort !== null) {
        const sums = data.values.map((_, k) => union.map((u) => {
            let t: number | null = null;
            for (let i = 0; i < n; i++) {
                if (drawn(i) && sameCat(cat(i), u)) {
                    const v = value(data, k, i);
                    if (v !== null) {
                        t = (t === null ? 0 : t) + v;
                    }
                }
            }
            return t;
        }));
        const totals: SpecData = Object.assign({}, data, { cats: union.slice(), values: sums, highlights: [], facets: [], formats: [] });
        const order = sortOrder(given, totals, sort);
        union = order.map((i) => union[i]).filter((c) => c !== undefined);
    }
    // each panel's data and the data row of each of its rows
    const panels: [SpecData, (number | null)[]][] = [];
    for (let p = 0; p < shown; p++) {
        const mine: number[] = [];
        for (let i = 0; i < n; i++) {
            if (panelOf[i] === p) {
                mine.push(i);
            }
        }
        let cats: Cat[];
        let map: (number | null)[];
        if (independent) {
            cats = mine.map(cat);
            map = mine.slice();
        } else {
            cats = union.slice();
            map = union.map((u) => {
                const i = mine.find((r) => sameCat(cat(r), u));
                return i === undefined ? null : i;
            });
        }
        const d = subset(data, cats, map);
        if (independent) {
            d.tints = mine.map((i) => {
                const at = union.findIndex((u) => sameCat(cat(i), u));
                return at < 0 ? i : at;
            });
        }
        panels.push([d, map]);
    }
    // shared scales: the domains over every panel
    const shared = noPanel();
    if (!independent) {
        const yl: number[] = [];
        const yr: number[] = [];
        const xv: number[] = [];
        for (const [d] of panels) {
            const st = stackBases(spec, d, rows(d));
            yl.push(...yValues(spec, d, st, false));
            yr.push(...yValues(spec, d, st, true));
            if (spec.x.scale !== "band") {
                xv.push(...xValues(spec, d));
            }
        }
        shared.y = domain(yl, spec.y.zero, spec.y.min, spec.y.max, 5);
        if (spec.marks.some((m) => m.right)) {
            shared.y2 = domain(yr, spec.y2.zero, spec.y2.min, spec.y2.max, 5);
        }
        if (spec.x.scale !== "band") {
            shared.x = domain(xv, spec.x.zero, spec.x.min, spec.x.max, spec.x.scale === "time" ? 4 : 5);
        }
    }
    // the notice line and the legend above the grid
    const notes: string[] = [];
    if (hidden > 0) {
        notes.push(noticeText(hidden, Math.min(data.values.length, MAX_VALUES), data.lang));
    }
    if (keys.length > shown) {
        notes.push(panelsNotice(keys.length, shown, data.lang));
    }
    const items = beside ? [] : legendItems(spec, subset(data, union.slice(), union.map(() => null)), palette, byName);
    let legend = look.pass !== "chart" && (spec.legend === null ? true : spec.legend) && items.length > 0;
    if (legend && look.pass === "key") {
        extra.key = described(spec, data, look, items);
    }
    const sided = legend ? withSide(spec, data, look, items, w, h, hits, false, extra, (room, mine) => layoutFacets(given, data, room, h, mine, theme, true, {})) : null;
    if (sided !== null) {
        return sided;
    }
    const half = pad / 2;
    const pspec: Spec = Object.assign({}, given, { padding: half });
    if (!independent) {
        // the shared categories are already in order
        pspec.x = Object.assign({}, given.x, { sort: null });
    }
    const headOf = (n: boolean) => pad + (n ? 14 : 0);
    const below = spec.legendBelow;
    const legendH = 18 + LEGEND_GAP + (TL.size - name);
    const topOf = (n: boolean, lg: boolean) => headOf(n) + (lg ? legendH : 0);
    // the grid of `count` panels under a notice and a legend: about square unless the spec gives its
    // columns, panels inset by half the padding: its top, columns and a panel's sides
    const grid = (count: number, notice: boolean, lg: boolean): number[] => {
        const gy = topOf(notice, lg && !below) - half;
        const foot = h - (lg && below ? legendH : 0);
        const cols = Math.min(Math.max(given.facet.columns !== null ? given.facet.columns : Math.ceil(Math.sqrt(count)), 1), Math.max(count, 1));
        return [gy, cols, (w - pad) / cols, (foot - half - gy) / Math.max(Math.ceil(count / cols), 1)];
    };
    const panelAt = (p: number): Panel => ({ title: keys[p] ? labelIn(keys[p], data.facetFormat || "", data.lang) : "", y: shared.y, y2: shared.y2, x: shared.x, beside: false, count: shown });
    // the most panels that have the room for a plot (every panel of a grid has the same)
    const fits = (notice: boolean, lg: boolean): number => {
        for (let count = shown; count > 0; count--) {
            const [, , cw, ch] = grid(count, notice, lg);
            if (layoutSorted(pspec, panels[0][0], cw, ch, undefined, theme, panelAt(0), {}).length > 0) {
                return count;
            }
        }
        return 0;
    };
    let noted = notes.length > 0;
    if (h - topOf(noted, legend) < 8) {
        noted = false;
        legend = false;
    }
    let count = fits(noted, legend);
    if (count < shown && !noted) {
        // (the line that says so takes its room)
        noted = true;
        count = fits(noted, legend);
    }
    if (count === 0 && shown > 0) {
        // a panel comes before the line and the legend
        noted = false;
        legend = false;
        count = fits(noted, legend);
    }
    if (count < shown) {
        notes.length = hidden > 0 ? 1 : 0;
        notes.push(panelsNotice(keys.length, count, data.lang));
    }
    const notice = noted ? notes.join("; ") : null;
    if (count === 0 && shown > 0) {
        return out;
    }
    panels.length = count;
    const head = headOf(noted);
    const foot = h - (legend && below ? legendH : 0);
    const [gy, cols, cw, ch] = grid(count, noted, legend);
    panels.forEach(([d, map], p) => {
        const px = half + cw * (p % cols);
        const py = gy + ch * Math.floor(p / cols);
        const mine: Hit[] = [];
        const prims = layoutSorted(pspec, d, cw, ch, hits ? mine : undefined, theme, panelAt(p), {});
        const base = out.length;
        if (hits) {
            for (const hit of mine) {
                const row = map[hit.row];
                if (row === null || row === undefined) {
                    continue;
                }
                const q: Hit = Object.assign({}, hit, { row, prim: hit.prim >= 0 ? hit.prim + base : hit.prim });
                if (typeof hit.x === "number" && typeof hit.y === "number") {
                    q.x = r2(hit.x + px);
                    q.y = r2(hit.y + py);
                }
                hits.push(q);
            }
        }
        for (const q of prims) {
            out.push(shifted(q, px, py));
        }
    });
    if (notice !== null) {
        pushNotice(out, look, notice, pad, w);
    }
    if (legend) {
        extra.legend = pushLegend(out, look, legendTitleOf(spec, data), items, pad, below ? foot - pad + LEGEND_GAP : head, w, TL, name, legendFirst(data.legendFirst));
    }
    return out;
}

/** The points of a line or an area by run: a missing value ends one. */
function runsOf(f: Frame, m: Mark, mi: number): number[][][] {
    const runs: number[][][] = [[]];
    for (let i = 0; i < f.n; i++) {
        let p: number[] | null = null;
        if (m.x && m.y) {
            const x = f.xPos(m.x, i);
            const v = f.yValue(m.y, i);
            if (x !== null && v !== null) {
                // a stacked mark's point is its segment's end, kept inside the axis
                const s = f.stackAt(mi, i);
                p = [x, s !== null ? f.ysKept(s[0] + s[1]) : f.ys(v)];
            }
        }
        const last = runs[runs.length - 1];
        if (p !== null) {
            last.push([r2(p[0]), r2(p[1]), i]);
        } else if (last.length > 0) {
            runs.push([]);
        }
    }
    return runs.filter((r) => r.length > 0);
}

/** The value whose highlighted part a bar or an area from zero draws over its dimmed whole, when another visual highlights this one; -1: none. */
function litValue(f: Frame, m: Mark): number {
    return m.y && m.y.f && m.y.f.k === "v" && !m.y2 && highlighted(f.data) ? m.y.f.i : -1;
}

/** The share of its value that is highlighted at row `i`, 0 to 1. */
function litShare(f: Frame, m: Mark, i: number): number {
    const k = litValue(f, m);
    const v = k >= 0 && f.data.values[k] ? f.data.values[k][i] : null;
    const p = typeof v === "number" ? part(v, highlightOf(f.data, k, i)) : null;
    return p !== null ? p / (v as number) : 0;
}

/** A stacked area's layer over one run of its points: a polygon for each stretch of its values of 0 or more on the rises and one for each stretch of its negative values under the falls, a stretch reaching the next point of the other side at no height, so the layers of a row never cover each other. A point alone between missing ones is an upright stroke of its height. `lit`: the highlighted part alone of each value, over the layer. */
function stackedArea(f: Frame, m: Mark, mi: number, r: number[][], c: string, lit: boolean, out: Prim[]): void {
    const behind = !lit && litValue(f, m) >= 0;
    if (r.length === 1) {
        const s = f.stackAt(mi, r[0][2]);
        if (s !== null && !lit) {
            out.push(line(r[0][0], f.ysKept(s[0]), r[0][0], f.ysKept(s[0] + s[1]), c, 3));
        }
        return;
    }
    const ink = inkOf(m, mi);
    for (const below of [false, true]) {
        // the layer's ends on this side at each point of the run, and whether it has a height there
        const side = r.map(([x, , i]): [number, number, number, boolean] => {
            const s = f.stackAt(mi, i) || [0, 0, false];
            if (s[1] < 0 === below) {
                const high = lit ? s[1] * litShare(f, m, i) : s[1];
                return [x, r2(f.ysKept(s[0] + high)), r2(f.ysKept(s[0])), high !== 0];
            }
            // the other side's total of the marks before this one: this layer is flat there
            const at = r2(f.ysKept(f.sideTotal(mi, i, below)));
            return [x, at, at, false];
        });
        const there = (k: number) => k >= 0 && k < side.length && side[k][3];
        let piece: number[][] = [];
        for (let k = 0; k < side.length; k++) {
            const near = there(k) || there(k - 1) || there(k + 1);
            if (near) {
                piece.push([side[k][0], side[k][1], side[k][2]]);
            }
            // a stretch ends where this side has no height before the next point
            const ends = !near || k + 1 === side.length || !(there(k) || there(k + 1));
            if (ends && piece.length > 0) {
                const points = piece.map((q) => [q[0], q[1]]).concat(piece.slice().reverse().map((q) => [q[0], q[2]]));
                const layer: Prim = { t: "poly", points, fill: c, opacity: m.opacity };
                out.push(marked(behind ? inked(dim(layer), "empty") : inked(layer, ink.kind, ink.n), "area"));
                piece = [];
            }
        }
    }
}

/** Bar, rectangle or point `p` with the border the spec sets (`outline`). */
function bordered(f: Frame, p: Prim): Prim {
    const o = f.spec.outline;
    if (o.show) {
        p.stroke = o.color !== null ? o.color : f.look.label;
        p.sw = r2(o.width);
        owned(p);
    }
    return p;
}

/** `slot`: how many bar slots a band has, and this mark's. */
/** A value to write over the marks: its primitives (a pill, then its text), the index of its text, its row and its place; `within` its own mark, or clear of the bars. */
interface Label {
    prims: Prim[];
    text: number;
    row: number;
    at: number[];
    within: boolean;
    /** The mark it is over, and may go higher (-1: it stays). */
    over: number;
}

/** How far over its place a value goes to keep clear of another mark's line, and by which step. */
const RISE = 36;
const RISE_STEP = 2;

function mark(f: Frame, m: Mark, mi: number, slot: number[], out: Prim[], hits: Hit[] | undefined, labels: Label[], taken: Taken, lines: Clear): void {
    const n = f.n;
    // the data labels' text settings (their colour by default: the look's ink, on a chip when it has one)
    const tl = textSet(f.spec, "labels", f.look.value, "");
    // `upright`: the foot and the width of the upright bar under the label, and its colour
    const label = (i: number, x: number, y: number, side: string, gap: number, upright?: [number, number, string]) => {
        const s = f.labelText(m, i);
        if (s !== null) {
            const wide = estW(s, tl.size) + (f.look.pills ? 10 : 0);
            // a bar up to the visual's top has its value inside it, else none
            const high = tl.size + (f.look.pills ? 6 : 0);
            let ink: string | null = null;
            if (upright && side === "n" && y - gap - (tl.size - 10) / 2 - high / 2 < 0) {
                if (upright[0] - y < high + 4 || upright[1] < wide) {
                    return;
                }
                y += high / 2 + 3;
                side = "c";
                ink = onColor(f.look, upright[2], upright[2]);
            }
            // the label of a mark at the right end stays inside the visual
            if (side === "n" || side === "s") {
                const half = estW(s, tl.size) / 2 + (f.look.pills ? 5 : 0);
                // (and that of one at the left end clear of the axis's values)
                x = Math.max(Math.min(x, Math.max(f.right + 8 - half, half)), f.left - 3 + half);
            }
            const ps: Prim[] = [];
            const t = valueLabel(ps, f.look, x, y, s, side, gap, tl.size);
            if (tl.color !== "") {
                ownInk(ps[t]).fill = tl.color;
            } else if (ink !== null && !f.look.pills) {
                ps[t].fill = ink;
            }
            styled(ps[t], tl);
            const q = ps[t];
            labels.push({ prims: ps, text: t, row: i, at: [q.x - wide / 2, q.y - high / 2, q.x + wide / 2, q.y + high / 2], within: side === "c", over: side === "n" ? mi : -1 });
        }
    };
    // row i's primitive with what tells its series, category or value in high contrast
    const told = (p: Prim, i: number): Prim => {
        const c = m.color;
        if (c && c.byValue) {
            const t = f.tOf(c.byValue, i);
            return m.kind === "rect" && t !== null ? inked(p, "size", t) : p;
        }
        const ink = inkOf(m, c && c.byCategory ? tintOf(f.data, i, i) : mi);
        return inked(p, ink.kind, ink.n);
    };
    // the primitive just pushed is row i's (`fade`: dimmed when the row is not highlighted)
    const hitAs = (i: number, fade: boolean) => {
        if (hits) {
            hits.push({ row: i, prim: out.length - 1, fade });
        }
    };
    const hit = (i: number) => hitAs(i, faded(f.data, i));
    if (m.kind === "bar" || m.kind === "rect") {
        let nb = 1;
        let j = 0;
        if (m.kind === "bar") {
            nb = slot[0];
            j = slot[1];
        }
        for (let i = 0; i < n; i++) {
            const v = m.y ? f.yValue(m.y, i) : null;
            if (v === null) {
                continue;
            }
            let x0: number;
            let x1: number;
            if (f.x === null) {
                const [b0, bw] = f.band(i);
                const sub = bw / nb;
                x0 = b0 + sub * j;
                x1 = b0 + sub * (j + 1);
            } else if (m.x && m.x2) {
                const a = f.xValue(m.x, i);
                const b = f.xValue(m.x2, i);
                if (a === null || b === null) {
                    continue;
                }
                const pa = f.xs(a);
                const pb = f.xs(b);
                x0 = Math.min(pa, pb);
                x1 = Math.max(pa, pb);
            } else {
                continue;
            }
            // a stacked segment starts where the one below it ends; only the outermost of its
            // side keeps the rounded end
            const seg = f.stackAt(mi, i);
            const base = seg !== null ? f.ys(Math.min(Math.max(seg[0], f.y.lo), f.y.hi)) : f.base(m, i);
            const from = seg !== null ? seg[0] : 0;
            // the segment's length: the value, or its share in a 100 % stack
            const len = seg !== null ? seg[1] : v;
            const c = f.colorAt(m, mi, i);
            const draw = (val: number): Prim => {
                const yv = f.ys(from + val);
                const y0 = Math.min(yv, base);
                const y1 = Math.max(yv, base);
                const p = m.kind === "bar" ? bar(f.look, x0, y0, x1 - x0, y1 - y0, c, yv <= base ? "b" : "t") : tile(f.look, x0, y0, x1 - x0, y1 - y0, c, radius(f.look) / 2, false);
                p.opacity = m.opacity;
                if (seg !== null && !seg[2]) {
                    delete p.rx;
                    delete p.sq;
                }
                return bordered(f, p);
            };
            // highlighted: a bar of a value from zero draws its highlighted part over the dimmed
            // full value; other bars are dimmed with their row
            const k = litValue(f, m);
            if (k >= 0) {
                out.push(inked(dim(draw(len)), "empty"));
                hitAs(i, false);
                const p = part(v, highlightOf(f.data, k, i));
                const pv = p !== null && m.percent ? p * len / v : p;
                if (pv !== null) {
                    out.push(told(draw(pv), i));
                    hitAs(i, false);
                }
            } else {
                out.push(told(draw(len), i));
                hit(i);
            }
            const yv = f.ys(from + len);
            const y0 = Math.min(yv, base);
            const y1 = Math.max(yv, base);
            const upright = m.kind === "bar" && f.x === null;
            if (upright) {
                taken.bar(x0, x1, y0, y1);
            }
            if (seg !== null) {
                // a stacked segment's label sits in its middle
                label(i, (x0 + x1) / 2, (y0 + y1) / 2, "c", 0);
            } else if (yv <= base) {
                label(i, (x0 + x1) / 2, y0, "n", 7, upright ? [y1, x1 - x0, c] : undefined);
            } else {
                label(i, (x0 + x1) / 2, y1, "s", 7);
            }
        }
    } else if (m.kind === "line" || m.kind === "area") {
        const runs = runsOf(f, m, mi);
        const c = f.markColor(m, mi);
        for (const r of runs) {
            if (m.kind === "line") {
                lines.line(mi, r);
                const modern = !minimal(f.look);
                if (r.length >= 2) {
                    out.push(inked({ t: "path", points: r.map((q) => [q[0], q[1]]), stroke: c, width: r2(f.sizeAt(m, 0, lineWidth(f.look))) }, "dash", mi));
                }
                // Modern and Bold: a marker on each point of a short line, ringed in the surface;
                // a stacked line's lone point has one in every look
                if ((modern && r.length <= MAX_LINE_DOTS) || (m.stack && r.length === 1)) {
                    for (const q of r) {
                        out.push(dot(f.look, q[0], q[1], 3.5, c, 1));
                    }
                }
            } else if (!m.stack) {
                // (the stacked areas are drawn together: layoutRows)
                const filled = (run: number[][]): Prim => {
                    const pts = run.map((q) => [q[0], q[1]]);
                    for (let k = run.length - 1; k >= 0; k--) {
                        pts.push([run[k][0], r2(f.base(m, run[k][2]))]);
                    }
                    return { t: "poly", points: pts, fill: c, opacity: m.opacity };
                };
                const k = litValue(f, m);
                if (k < 0) {
                    out.push(marked(inked(filled(r), "veil", mi), "area"));
                } else {
                    // highlighted: its part over the dimmed whole, down to the base where a row has none
                    out.push(marked(inked(dim(filled(r)), "empty"), "area"));
                    const partOf = (i: number): number => {
                        const v = f.data.values[k] ? f.data.values[k][i] : null;
                        return (typeof v === "number" ? part(v, highlightOf(f.data, k, i)) : null) || 0;
                    };
                    if (r.some((q) => partOf(q[2]) !== 0)) {
                        out.push(marked(inked(filled(r.map((q) => [q[0], r2(f.ys(partOf(q[2]))), q[2]])), "veil", mi), "area"));
                    }
                }
            }
            for (const q of r) {
                if (hits) {
                    hits.push({ row: q[2], prim: -1, x: q[0], y: q[1], fade: faded(f.data, q[2]), line: { color: c, reach: [f.left - q[0], f.top - q[1], f.right - q[0], f.bottom - q[1]] } });
                }
                const s = m.kind === "area" ? f.stackAt(mi, q[2]) : null;
                if (s !== null) {
                    // a stacked area's label sits in the middle of its layer
                    label(q[2], q[0], (q[1] + f.ysKept(s[0])) / 2, "c", 0);
                } else {
                    label(q[2], q[0], q[1], "n", 8);
                }
            }
        }
    } else if (m.kind === "point" || m.kind === "text") {
        for (let i = 0; i < n; i++) {
            if (!m.x || !m.y) {
                break;
            }
            const x = f.xPos(m.x, i);
            if (x === null) {
                continue;
            }
            const v = f.yValue(m.y, i);
            // a text mark on a text value: in the plot's middle, as there is no number
            const textOnly = v === null && m.kind === "text" && f.textAt(m.y, i);
            if (v === null && !textOnly) {
                continue;
            }
            const y = v !== null ? f.ys(v) : (f.top + f.bottom) / 2;
            if (m.kind === "point") {
                const r = f.sizeAt(m, i, 4);
                out.push(told(bordered(f, dot(f.look, x, y, r, f.colorAt(m, mi, i), m.opacity)), i));
                hit(i);
                label(i, x, y, "n", r + 6);
            } else {
                const s = f.labelText(m, i);
                if (s !== null) {
                    out.push(text(x, y, s, r2(f.sizeAt(m, i, 11)), f.colorAt(m, mi, i), "middle", 0));
                    hit(i);
                }
            }
        }
    } else if (m.kind === "rule") {
        const c = f.markColor(m, mi);
        const wd = f.sizeAt(m, 0, 1);
        if (m.x === null && m.y !== null && m.y.n !== undefined) {
            const y = f.ys(m.y.n);
            out.push(line(f.left, y, f.right, y, c, wd));
        } else if (m.x === null && m.y !== null) {
            for (let i = 0; i < n; i++) {
                const v = f.yValue(m.y, i);
                if (v === null) {
                    continue;
                }
                const y = f.ys(v);
                let x0: number;
                let x1: number;
                if (f.x === null) {
                    const [b0, bw] = f.band(i);
                    x0 = b0;
                    x1 = b0 + bw;
                } else {
                    const x = f.xPos({ f: { k: "c", i: 0 } }, i);
                    if (x === null) {
                        continue;
                    }
                    x0 = x - 5;
                    x1 = x + 5;
                }
                out.push(line(x0, y, x1, y, c, wd));
                hit(i);
            }
        } else if (m.x !== null && m.y === null && (m.x.n !== undefined || m.x.s !== undefined)) {
            const x = f.xPos(m.x, 0);
            if (x !== null) {
                out.push(line(x, f.top, x, f.bottom, c, wd));
            }
        } else if (m.x !== null && m.y === null) {
            for (let i = 0; i < n; i++) {
                const x = f.xPos(m.x, i);
                if (x !== null) {
                    out.push(line(x, f.top, x, f.bottom, c, wd));
                }
            }
        }
    }
}
