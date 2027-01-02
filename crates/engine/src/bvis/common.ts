// BIcraft's own chart visuals (docs/formats/bicraft-visuals.md): the data, options and drawing
// helpers their layouts share, the same as crates/render/src/bvis.rs. Nothing here touches the
// browser, so BIcraft's golden tests run the layouts under Node.
"use strict";

import { Domain, FormatUnit, fmtFixed, tickDecimals, GRID_STYLES, Prim, TextOpts, dateText, domain, dressed, est, fmtAuto, localNum, parseIso, r2, rect, shownOr, styledLine, text, textOpts, line } from "./spec";
import { mirror, turned } from "./runtime/direction";
import { dateLabel, numberText } from "./runtime/format";
import { } from "./runtime/contrast";
import { legendFirst, LegendView, legendRowOf, mirrorLegend, pushKey, reach, settleRow } from "./runtime/legend";
import { Described, Drawing, Pass, Zones, arrange, insideOf, mirrorZones, noticeOf } from "./runtime/zones";
import { mayNotAdd, rowFormat } from "./runtime/data";
import { Cut, MAX_ROWS, laidOver, sayCuts, sayEmpty, unitCut, unplaced, unread, unreadOf, whyEmpty, withImages, withMarks, withRows, leaveMarks } from "./runtime/cuts";
import { everyTick, titled } from "./runtime/room";
import { langOf, word } from "./runtime/strings";
import { Bar, mirrorBar } from "./runtime/scroll";
import { settle } from "./runtime/readable";
import { LEGEND_GAP, Look, clipTo, gridOf, lookOf, textW } from "./runtime/style";
import { ACCENT_RULE, Row, rowsDrawn, standOut } from "./runtime/identity";
import { Table, Tags, keepsNames, put, repeatIcons, tableOf, tagged, tagsOf, untagged } from "./runtime/value_icons";
import { owned } from "./runtime/marks";
import { Fills, fillsFromJson, fillsOf, rowColorIn } from "./runtime/fills";

export const MAX_COLUMNS = 16;
const MAX_CELL = 200;

export const PAD = 8;
const MS_PER_DAY = 86400000;

/** A cell: a finite number, a text (dates as `YYYY-MM-DD[ HH:MM]`) or null. */
export type Cell = number | string | null;

export interface Column {
    role: string;
    name: string;
    /** Its format string (the labels of dates are written with it). */
    format: string;
    /** The labels' language: one of the catalogue's (`langOf` of `host.locale`). */
    lang: string;
    cells: Cell[];
    /** The highlighted part of each row (a value column's `highlights`: another visual's selection highlights this one, docs/formats/bicraft-visuals.md "Highlights"); null when nothing is highlighted. */
    hl: Cell[] | null;
    /** Each row's own format string, when its measure's is dynamic; null without one. */
    own: (string | null)[] | null;
    /** The data view's column (for selection ids); null in the golden tests. */
    source: any;
    /** Whether its rows may not add up to its total (`mayNotAdd`): a visual that adds them says so. */
    notAdding?: boolean;
    /** The tags of its values that have an icon (./runtime/value_icons). */
    tags?: Tags;
}

export interface Data {
    cols: Column[];
    /** Colours set row by row (`object.property` to one `#RRGGBB` or null per row): a conditional format's results, the data view's `categories[0].objects`. */
    fills?: Fills;
    /** The host's locale (the reading direction). */
    locale: string;
    /** How many rows are read, and of how many when that is known, when some are not. */
    unread?: number[] | null;
}

/** Row `i`'s colour of property `key` (`object.property`) when a conditional format set one, else null. */
export function rowColor(d: Data, key: string, i: number): string | null {
    return rowColorIn(d.fills, key, i);
}

/** A unit the user selects and hovers (a bin, a bullet, a box, a row): its data rows and numbers. */
export interface Unit {
    rows: number[];
    stats: number[];
}

/** A drawn primitive that belongs to unit `unit`. */
export interface Hit {
    unit: number;
    prim: number;
}

/** What a layout gives the visual besides its primitives. */
export interface Out {
    units: Unit[];
    hits: Hit[];
    /** Primitives drawn as outlines in high contrast (bands, a box's fill). */
    outline?: number[];
    /** The units drawn dimmed because another visual's selection highlights none of their rows (`fade`), ascending. */
    faded?: number[];
    /** The legend whose entries overflow its row. */
    legend?: LegendView | null;
    /** The scroll bar of the items without room. */
    scroll?: Bar | null;
    /** What the layout leaves out past its limits. */
    cuts?: Cut[];
    /** How many things it draws, when they are not its rows (a box is of many values). */
    things?: number;
    /** The plot area (x, y, w, h), its legend, for a layout run for it, and where its zones stand, when one is set (./runtime/zones). */
    chart?: number[];
    key?: Described;
    zones?: Zones;
}

/** A visual's layout (`layout` of each visual's module). */
export type Layout = (d: Data, o: any, w: number, h: number, out: Out) => Prim[];

/** The layout `lay` of `d`, what it leaves out said on a line under it: laid out again a line lower (bvis.rs `layout_units`). */
export function layoutSaid(lay: Layout, d: Data, o: any, w: number, h: number, out: Out): Prim[] {
    const k = lookOf(o && o.style, o && o.$theme);
    const icons = iconsIn(d, k);
    // what an icon of a pictogram stands for is said under it
    const each = icons ? icons.icons.repeat : 0;
    const counted = d.cols.filter((c) => c.role === "value")[0];
    const run = (of: Data, given: any, bw: number, bh: number) => {
        const u: Out = { units: [], hits: [], cuts: [] };
        const prims = lay(of, given, bw, bh, u);
        return { u, prims, chart: u.chart, key: u.key } as { u: Out; prims: Prim[] } & Drawing;
    };
    // each part in its zone, when one is set
    const pass = (of: Data) => (p: Pass, bw: number, bh: number) => run(of, Object.assign({}, o, { $theme: Object.assign({}, o.$theme, { pass: p }) }), bw, bh);
    const rest = (x: { u: Out }, dx: number, dy: number) => {
        const s = x.u.scroll;
        const by = (b: number[]) => [r2(b[0] + dx), r2(b[1] + dy), b[2], b[3]];
        x.u.scroll = s ? Object.assign({}, s, { area: by(s.area), bar: by(s.bar) }) : s;
    };
    const withUnit = <T extends { u: Out }>(x: T): T => {
        if (each > 0 && counted) {
            x.u.cuts = x.u.cuts || [];
            unitCut(x.u.cuts, localNum(fmtAuto(each), langIn(d)), counted.name);
        }
        return x;
    };
    const one = (of: Data) => (room: number) => {
        if (!insideOf(k)) {
            return withUnit(run(of, o, w, room));
        }
        const x = arrange(k, turnedOptions(o, d.locale), legendFirst(o.$legendFirst), w, h, room, pass(of), rest);
        x.u.legend = x.legend || null;
        x.u.zones = x.zones;
        return withUnit(x);
    };
    const zone = noticeOf(k, w, h);
    const over = (of: Data) => laidOver(one(of), h, (x) => withMarks(withImages(withRows(x.u.cuts, d.unread), k), x.prims, o && o.$most), (x) => x.prims, zone);
    let l = over(d);
    if (icons) {
        const tags = tagsOf(icons);
        const x = over(Object.assign({}, d, { cols: d.cols.map((c) => Object.assign({}, c, { tags })) }));
        // a name goes before its icon does
        l = keepsNames(icons, x.out.prims, l.out.prims) ? x : l;
    }
    leaveMarks(l.out.prims, o && o.$most);
    let rows: Row[] = [];
    if (k.id || icons) {
        const { units, hits } = l.out.u;
        const drawn = rowsDrawn(hits.map((x) => ({ row: x.unit, prim: x.prim })), (u) => {
            const r = units[u].rows.length > 0 ? units[u].rows[0] : -1;
            return { names: d.cols.map((c) => (typeof c.cells[r] === "string" ? (c.cells[r] as string) : "")), rule: rowColor(d, ACCENT_RULE, r) };
        });
        for (const x of drawn) {
            // a box's median, the end of a pair: the marks' size does not say them
            const s = units[x.row].stats;
            if (s.length === 8) {
                x.value = s[3];
            } else if (l.out.prims[x.prims[0]].t === "circle") {
                x.value = s[1];
            }
        }
        rows = drawn;
        standOut(l.out.prims, k, drawn);
    }
    settle(l.out.prims, k, w, h);
    if (icons) {
        const { units } = l.out.u;
        if (each > 0 && !repeatIcons(l.out.prims, k, icons, rows, 0.45, (u) => (counted && units[u] && units[u].rows.length > 0 ? num(counted, units[u].rows[0]) : null))) {
            l.cuts = l.cuts.filter((c) => c.said === undefined);
        }
        put(l.out.prims, k, icons, w, h, rows);
        l.out.u.legend = untagged(l.out.u.legend);
    }
    const why = whyEmpty(l.out.u.cuts);
    const things = l.out.u.things;
    const items = things !== undefined ? things : d.cols.reduce((n, c) => Math.max(n, c.cells.length), 0);
    const none = unplaced(l.out.u.cuts, l.out.u.hits.length > 0, items, w, h);
    if (why !== null || none) {
        l.out.prims = [];
        l.out.u.scroll = null;
        l.out.u.zones = undefined;
        if (none) {
            l.out.u.units = [];
            l.out.u.legend = null;
            l.out.u.outline = [];
        }
    } else if (l.cuts.length > 0) {
        sayCuts(l.cuts, l.out.prims, k, langIn(d), w, h, zone);
    }
    sayEmpty(why, l.out.prims, k, langIn(d), w, h, items);
    Object.assign(out, l.out.u);
    return l.out.prims;
}

/** The icons of the values of `d`, when look `k` has some. */
function iconsIn(d: Data, k: Look): Table | null {
    const first = (roles: string[]) => roles.map((r) => d.cols.filter((c) => c.role === r)[0]).filter((c) => !!c)[0];
    // (a change is read against where it started)
    const [figure, target] = [first(["value", "end"]), first(["target", "start"])];
    const rows = () => {
        const n = Math.min(d.cols.reduce((a, c) => Math.max(a, c.cells.length), 0), MAX_ROWS);
        const out: { names: string[]; figure: number | null; target: number | null }[] = [];
        for (let i = 0; i < n; i++) {
            out.push({ names: d.cols.map((c) => c.cells[i]).filter((v) => typeof v === "string") as string[], figure: figure ? num(figure, i) : null, target: target ? num(target, i) : null });
        }
        return out;
    };
    return tableOf(k, rows, (s) => parseIso(s) !== null);
}

function cellText(s: string): string {
    return s.length <= MAX_CELL ? s : Array.from(s).slice(0, MAX_CELL).join("");
}

/** A data view or JSON value as a cell. */
export function cellOf(v: any): Cell {
    if (typeof v === "number") {
        return isFinite(v) ? v : null;
    }
    if (typeof v === "string") {
        return cellText(v);
    }
    if (typeof v === "boolean") {
        return String(v);
    }
    if (v instanceof Date) {
        const t = v.getTime();
        if (!isFinite(t)) {
            return null;
        }
        // the date on its own clock, as BIcraft reads a date column
        const ms = Date.UTC(v.getFullYear(), v.getMonth(), v.getDate(), v.getHours(), v.getMinutes(), v.getSeconds(), v.getMilliseconds());
        return dateText(ms, Math.floor(ms / MS_PER_DAY) * MS_PER_DAY !== ms);
    }
    return null;
}

/** A format string as the layouts read it (its first 200 characters). */
function formatOf(f: any): string {
    return typeof f === "string" ? cellText(f) : "";
}

/** The longest of the lists. */
function longest(lists: any[]): any[] {
    return lists.reduce((a, l) => (Array.isArray(l) && l.length > a.length ? l : a), []);
}

/** The golden tests' form: `{locale?, columns: [{role, name?, format?, values, formats?}]}`. */
export function dataFromJson(v: any): Data {
    const list: any[] = v && Array.isArray(v.columns) ? v.columns.slice(0, MAX_COLUMNS) : [];
    const lang = langOf(v && typeof v.locale === "string" ? v.locale : "");
    return {
        cols: list.map((c) => ({
            role: c && typeof c.role === "string" ? c.role : "",
            name: c && typeof c.name === "string" ? cellText(c.name) : "",
            format: formatOf(c ? c.format : ""),
            lang,
            cells: c && Array.isArray(c.values) ? c.values.slice(0, MAX_ROWS).map(cellOf) : [],
            hl: c && Array.isArray(c.highlights) ? c.highlights.slice(0, MAX_ROWS).map(cellOf) : null,
            own: c && Array.isArray(c.formats) ? c.formats.slice(0, MAX_ROWS).map((f: any) => (typeof f === "string" ? formatOf(f) : null)) : null,
            source: null,
            notAdding: !!c && c.notAdding === true,
        })),
        fills: fillsFromJson(v ? v.fills : undefined, MAX_ROWS),
        locale: v && typeof v.locale === "string" ? v.locale : "",
        unread: unread({ rows: longest(list.map((c) => (c ? c.values : null))), unread: v ? v.unread : null }, MAX_ROWS),
    };
}

/** The categorical data view as columns: one per role each category or value column is bound to; labels in `locale`'s language. */
export function dataOf(dataView: any, locale?: string): Data {
    const lang = langOf(locale);
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const cols: Column[] = [];
    const add = (c: any, value: boolean) => {
        const source = c && c.source ? c.source : {};
        const roles = source.roles && typeof source.roles === "object" ? Object.keys(source.roles).filter((k) => !!source.roles[k]) : [];
        const values: any[] = c && Array.isArray(c.values) ? c.values.slice(0, MAX_ROWS) : [];
        // a value column's highlighted parts (`supportsHighlight`)
        const hl: any[] | null = value && c && Array.isArray(c.highlights) ? c.highlights.slice(0, MAX_ROWS) : null;
        for (const role of roles) {
            if (cols.length < MAX_COLUMNS) {
                cols.push({
                    role,
                    name: typeof source.displayName === "string" ? cellText(source.displayName) : "",
                    format: formatOf(source.format),
                    lang,
                    cells: values.map(cellOf),
                    hl: hl ? hl.map(cellOf) : null,
                    own: value && c && Array.isArray(c.objects) ? values.map((_, i) => rowFormat(c, i)) : null,
                    source: c,
                    notAdding: value && mayNotAdd(c),
                });
            }
        }
    };
    const cats: any[] = cat && Array.isArray(cat.categories) ? cat.categories : [];
    for (const c of cats.slice(0, MAX_COLUMNS)) {
        add(c, false);
    }
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    for (let k = 0; k < vals.length && k < MAX_COLUMNS; k++) {
        add(vals[k], true);
    }
    const given = longest(cats.concat(Array.from(vals)).map((c) => (c ? c.values : null)));
    return { cols, fills: fillsOf(cats, MAX_ROWS), locale: locale || "", unread: unread({ rows: given, unread: unreadOf(dataView) }, MAX_ROWS) };
}

export function rows(d: Data): number {
    let n = 0;
    for (const c of d.cols) {
        n = Math.max(n, c.cells.length);
    }
    return Math.min(n, MAX_ROWS);
}

/** The `k`-th column of `role` (roles compared ignoring case). */
export function col(d: Data, role: string, k: number): Column | null {
    // (asked for each row: nothing is made for it)
    let left = k;
    for (const c of d.cols) {
        if ((c.role === role || (c.role.length === role.length && c.role.toLowerCase() === role.toLowerCase())) && left-- === 0) {
            return c;
        }
    }
    return null;
}

export function count(d: Data, role: string): number {
    const r = role.toLowerCase();
    return d.cols.filter((c) => c.role.toLowerCase() === r).length;
}

/** Row `i`'s number (a finite one), else null. */
export function num(c: Column | null, i: number): number | null {
    if (!c || i < 0 || i >= c.cells.length) {
        return null;
    }
    const v = c.cells[i];
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** Row `i`'s highlighted part (a finite number), else null (not highlighted). */
export function hlOf(c: Column | null, i: number): number | null {
    if (!c || !c.hl || i < 0 || i >= c.hl.length) {
        return null;
    }
    const v = c.hl[i];
    return typeof v === "number" && isFinite(v) ? v : null;
}

/** Whether another visual's selection highlights this one (a column has `highlights`). */
export function highlighted(d: Data): boolean {
    return d.cols.some((c) => c.hl !== null);
}

/** Whether row `i` is highlighted: a value column has a highlighted part for it. */
export function lit(d: Data, i: number): boolean {
    return d.cols.some((c) => hlOf(c, i) !== null);
}

/** Records in `out.faded` the units none of whose rows is highlighted while the visual is (the visuals whose marks have no highlighted part to draw, as Data::fade in bvis.rs). */
export function fade(d: Data, out: Out): void {
    if (!highlighted(d)) {
        return;
    }
    const f: number[] = [];
    for (let k = 0; k < out.units.length; k++) {
        if (!out.units[k].rows.some((r) => lit(d, r))) {
            f.push(k);
        }
    }
    out.faded = f;
}

/** Row `i`'s number `v` written with its own format string (as `Column::own_text` in bvis.rs), null without one. */
export function ownText(c: Column | null, i: number, v: number, lang: string): string | null {
    const f = c && c.own ? c.own[i] : null;
    return typeof f === "string" ? numberText(v, f, lang) : null;
}

/** Row `i` as text (numbers as fmtAuto writes them, blanks empty). */
export function textOf(c: Column | null, i: number): string {
    if (!c || i < 0 || i >= c.cells.length) {
        return "";
    }
    const v = c.cells[i];
    if (typeof v === "number") {
        return fmtAuto(v);
    }
    return typeof v === "string" ? v : "";
}

/** Row `i` as a label: a date or a number written with the column's format string (`dateLabel`, as `Column::label` in bvis.rs), a number without one with the culture's marks, else as textOf writes it. */
export function labelOf(c: Column | null, i: number): string {
    const v = c && i >= 0 && i < c.cells.length ? c.cells[i] : null;
    if (c && typeof v === "string") {
        const ms = parseIso(v);
        const l = ms === null ? null : dateLabel(ms, c.format, c.lang);
        return l !== null ? l : tagged(c.tags, v, v);
    }
    if (c && typeof v === "number") {
        const s = numberText(v, c.format, c.lang);
        return s !== null ? s : localNum(textOf(c, i), c.lang);
    }
    if (c && v === null && i >= 0 && i < c.cells.length) {
        return word(c.lang, "(Blank)");
    }
    return textOf(c, i);
}

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

export function isColor(c: any): boolean {
    return typeof c === "string" && /^#[0-9A-Fa-f]{6}$/.test(c);
}

/** The visual's format objects as plain JSON (a `{solid: {color}}` fill as its colour). */
export function plainObjects(objects: any): any {
    const out: any = {};
    if (!objects || typeof objects !== "object") {
        return out;
    }
    for (const o of Object.keys(objects).slice(0, 64)) {
        const props = objects[o];
        if (!props || typeof props !== "object") {
            continue;
        }
        const p: any = {};
        for (const k of Object.keys(props).slice(0, 64)) {
            const v = props[k];
            p[k] = v && typeof v === "object" && v.solid && typeof v.solid.color === "string" ? v.solid.color : v;
        }
        out[o] = p;
    }
    return out;
}

function optGet(o: any, obj: string, prop: string): any {
    const x = o && typeof o === "object" ? o[obj] : undefined;
    return x && typeof x === "object" ? x[prop] : undefined;
}

/** A number within lo..hi, else `def`. */
export function optNum(o: any, obj: string, prop: string, def: number, lo: number, hi: number): number {
    const v = optGet(o, obj, prop);
    return typeof v === "number" && isFinite(v) ? Math.min(Math.max(v, lo), hi) : def;
}

/** A whole number within lo..hi (rounded down), else `def`. */
export function optInt(o: any, obj: string, prop: string, def: number, lo: number, hi: number): number {
    return Math.floor(optNum(o, obj, prop, def, lo, hi));
}

/** One of the texts `items`, else the first. */
export function optChoice(o: any, obj: string, prop: string, items: string[]): string {
    const v = optGet(o, obj, prop);
    return items.indexOf(v) >= 0 ? v : items[0];
}

export function optFlag(o: any, obj: string, prop: string, def: boolean): boolean {
    const v = optGet(o, obj, prop);
    return typeof v === "boolean" ? v : def;
}

export function optColor(o: any, obj: string, prop: string, def: string): string {
    const v = optGet(o, obj, prop);
    return isColor(v) ? String(v).toUpperCase() : def;
}

/** The value axis's card (`axis`): its start and end (unset: from the data), gridlines and title. */
export interface Axis {
    start: number | null;
    end: number | null;
    gridlines: boolean;
    title: boolean;
}

/** The card's settings; `grid`: whether the visual draws gridlines when the option is not set. */
export function axisOf(o: any, grid?: boolean): Axis {
    const bound = (p: string) => {
        const v = optGet(o, "axis", p);
        return typeof v === "number" && isFinite(v) ? v : null;
    };
    return { start: bound("start"), end: bound("end"), gridlines: optFlag(o, "axis", "gridlines", grid !== false), title: optFlag(o, "axis", "title", false) };
}

/** The value axis's scale over `vals`: the card's start and end, each moved out where it would hide a value. */
export function axisDomain(a: Axis, vals: number[], zero: boolean): Domain {
    let lo = zero ? 0 : Infinity;
    let hi = zero ? 0 : -Infinity;
    for (const v of vals) {
        lo = Math.min(lo, v);
        hi = Math.max(hi, v);
    }
    return domain(vals, zero, a.start === null ? null : Math.min(a.start, lo), a.end === null ? null : Math.max(a.end, hi), 5);
}

/** Whether the visual is read from right to left (the options' `style.direction` under the host's `locale`). */
export function turnedOptions(o: any, locale: string): boolean {
    return turned(optGet(o, "style", "direction"), locale);
}

/** A finished layout in the reading direction of its options, `w` pixels wide, with `out`'s legend and scroll bar. */
export function turn(prims: Prim[], o: any, locale: string, w: number, out?: Out): Prim[] {
    if (!turnedOptions(o, locale)) {
        return prims;
    }
    if (out && out.legend) {
        out.legend = mirrorLegend(out.legend, w);
    }
    if (out && out.scroll) {
        out.scroll = mirrorBar(out.scroll, w);
    }
    if (out && out.zones) {
        out.zones = mirrorZones(out.zones, w);
    }
    return mirror(prims, w);
}

/** The height an axis title takes. */
export const TITLE_H = 16;

/** The lines and plot area around the data (the options `axis`, `colors.grid`, `plotArea`), by default the look's. */
export interface Lines {
    /** The identity draws no gridlines, and the visual does not ask for them. */
    hide: boolean;
    grid: string;
    gridWidth: number;
    gridStyle: string;
    axis: string;
    /** The plot area's background ("": none) and its opacity. */
    plot: string;
    plotOpacity: number;
}

export function linesOf(o: any, k: Look): Lines {
    const style = optGet(o, "axis", "gridStyle");
    const g = gridOf(k);
    return {
        hide: !g.show && optGet(o, "axis", "gridlines") !== true,
        grid: optColor(o, "colors", "grid", k.grid),
        gridWidth: optNum(o, "axis", "gridWidth", g.width, 0.5, 10),
        gridStyle: typeof style === "string" && GRID_STYLES.indexOf(style) >= 0 ? style : g.style,
        axis: optColor(o, "axis", "color", k.axis),
        plot: optColor(o, "plotArea", "color", ""),
        plotOpacity: r2(1 - optNum(o, "plotArea", "transparency", 0, 0, 100) / 100),
    };
}

/** The plot area's background, when one is set (`role: plot`: left out in high contrast). */
export function plotBack(out: Prim[], l: Lines, left: number, right: number, top: number, bottom: number): void {
    if (l.plot !== "") {
        const p = rect(left, top, right - left, bottom - top, l.plot, l.plotOpacity);
        p.role = "plot";
        out.push(p);
    }
}

/** Bar or point `p` with the border the options set (`outline`). */
export function outlined(p: Prim, o: any, k: Look): Prim {
    if (optFlag(o, "outline", "show", false)) {
        p.stroke = optColor(o, "outline", "color", k.label);
        p.sw = r2(optNum(o, "outline", "width", 1, 0.5, 10));
        owned(p);
    }
    return p;
}

/** An axis title: its text ("": none), its settings and the height it takes. */
export interface Title {
    s: string;
    t: TextOpts;
    h: number;
}

/**
 * The title `name` of the axis whose labels are text element `axis`: the settings of its own
 * element (`xTitle`, `yTitle`), else the labels' font. Drawn when its show switch, else `show`, says so.
 */
export function titleOf(o: any, part: string, axis: string, k: Look, name: string, show: boolean): Title {
    const all = o && o.$text && typeof o.$text === "object" ? o.$text : {};
    const own = all[part] && typeof all[part] === "object" ? all[part] : {};
    const base = all[axis] && typeof all[axis] === "object" ? all[axis] : {};
    const t = textOpts({ t: Object.assign({}, base, { show: undefined }, own) }, "t", k.tick, k.text);
    const s = shownOr(t, show) ? name : "";
    // a size of its own takes the room it needs, the labels' keeps the row
    const sized = textOpts({ t: own }, "t", 0, k.text).set.size;
    return { s, t, h: s === "" ? 0 : Math.max(TITLE_H, sized + 5) };
}

/** Title `t` in a visual `h` high: none in a low one (./runtime/room). */
export function titleWithin(t: Title, h: number): Title {
    return titled(h) ? t : { s: "", t: t.t, h: 0 };
}

/** Draws title `t` along the bottom, its row ending at `foot`. */
export function titleBelow(out: Prim[], k: Look, t: Title, left: number, right: number, foot: number): void {
    if (t.s !== "") {
        axisTitle(out, k, t.s, (left + right) / 2, foot - t.h / 2, right - left, 0, t.t);
    }
}

/** Draws title `t` at the left, read bottom to top. */
export function titleBeside(out: Prim[], k: Look, t: Title, top: number, bottom: number): void {
    if (t.s !== "") {
        axisTitle(out, k, t.s, PAD + t.h / 2, (top + bottom) / 2, bottom - top, -90, t.t);
    }
}

/** The names of the fields of `roles`, joined by commas (a value axis's title). */
export function namesOf(d: Data, roles: string[]): string {
    const out: string[] = [];
    for (const r of roles) {
        const c = col(d, r, 0);
        if (c && c.name !== "") {
            out.push(c.name);
        }
    }
    return out.join(", ");
}

/** A value's label: with the format string of the first of `roles` that has one, else with up to two decimals (as `value_text` in bvis.rs). */
export function valueText(d: Data, roles: string[], v: number, lang: string): string {
    for (const role of roles) {
        const c = col(d, role, 0);
        const s = c ? numberText(v, c.format, lang) : null;
        if (s !== null) {
            return s;
        }
    }
    return localNum(fmtAuto(v), lang);
}

/** An axis title: `s` centred on (x, y) in the axis text `t`, turned by `rotate`, clipped to `room`. */
export function axisTitle(out: Prim[], k: Look, s: string, x: number, y: number, room: number, rotate: number, t: TextOpts): void {
    out.push(dressed(text(x, y, fit(s, room, t.set.size), t.set.size, k.text, "middle", rotate), t));
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers (the same in bvis.rs)
// ---------------------------------------------------------------------------------------------

export function path(points: number[][], stroke: string, width: number): Prim {
    return { t: "path", points: points.map((p) => [r2(p[0]), r2(p[1])]), stroke, width: r2(width) };
}

/** A filled polygon (a violin, a notched box). */
export function poly(points: number[][], fill: string, opacity: number): Prim {
    return { t: "poly", points: points.map((p) => [r2(p[0]), r2(p[1])]), fill, opacity };
}

/**
 * The Gaussian kernel density of the weighted values `[value, weight]` at `n` points from `lo` to
 * `hi` (docs/formats/bicraft-visuals.md "Density"): bandwidth `1.06 σ N^(−1/5)` (σ the weighted
 * standard deviation, N the total weight), each value's kernel cut at 8 bandwidths. Null when the
 * values do not spread or the range is empty.
 */
export function density(vals: number[][], lo: number, hi: number, n: number): number[] | null {
    let total = 0;
    for (const p of vals) {
        total += p[1];
    }
    if (!(total > 0 && hi > lo && n >= 2)) {
        return null;
    }
    let m = 0;
    for (const p of vals) {
        m += p[0] * p[1];
    }
    const mean = m / total;
    let v = 0;
    for (const p of vals) {
        v += p[1] * (p[0] - mean) * (p[0] - mean);
    }
    const bw = 1.06 * Math.sqrt(v / total) * Math.pow(total, -0.2);
    if (!(bw > 0 && isFinite(bw))) {
        return null;
    }
    const norm = 1 / (total * bw * 2.5066282746310002);
    const out: number[] = [];
    for (let i = 0; i < n; i++) {
        const x = lo + ((hi - lo) * i) / (n - 1);
        let d = 0;
        for (const p of vals) {
            const z = (x - p[0]) / bw;
            if (z > -8 && z < 8) {
                d += p[1] * Math.exp(-0.5 * z * z);
            }
        }
        out.push(d * norm);
    }
    return out;
}

export function scale(d: Domain, a: number, b: number, v: number): number {
    return a + ((v - d.lo) / (d.hi - d.lo)) * (b - a);
}

/** The text settings of element `part` (the options' `$text`, the Format pane's text cards) over the layout's `size` and `color`. */
export function textAt(o: any, part: string, size: number, color: string): TextOpts {
    return textOpts(o ? o.$text : undefined, part, size, color);
}

/** The labels' language (the first column's; `en` without data). */
export function langIn(d: Data): string {
    return d.cols.length > 0 ? d.cols[0].lang : "en";
}

/** The largest magnitude of domain `d` (the display units' automatic choice). */
function most(d: Domain): number {
    return Math.max(Math.abs(d.lo), Math.abs(d.hi));
}

/** A tick's label: in the display units and decimals of `t` when set, else with the step's decimals. */
export function tickText(t: TextOpts, d: Domain, v: number, unit: FormatUnit): string {
    return unit.tick(t, v, d.step, most(d), false);
}

/** The unit of the values of the first of `roles` with a format string, for their axis. */
export function unitOfRoles(d: Data, roles: string[], lang: string): FormatUnit {
    const f = roles.map((r) => (col(d, r, 0) || { format: "" }).format || "").filter((f) => f.trim() !== "")[0];
    return new FormatUnit(f || "", lang);
}

/** How much wider than at the look's size the widest tick label of `d` is in the text of `t` (0 when not shown or not wider). */
export function gutterExtra(k: Look, t: TextOpts, d: Domain, unit: FormatUnit): number {
    if (!shownOr(t, true)) {
        return 0;
    }
    // (the gutter is 36 px, 4 of them between the labels and the plot)
    let a = 0;
    let b = 0;
    for (const v of d.ticks) {
        a = Math.max(a, est(tickText(t, d, v, unit), t.set.size));
        b = Math.max(b, est(fmtFixed(v, tickDecimals(d.step)), k.tick));
    }
    return Math.max(a - b, a - 32, 0);
}

/** How many rows of `least` pixels fit in `along` (one at least). */
export function roomFor(along: number, least: number): number {
    return Math.min(Math.max(Math.floor(along / least), 1), 1e6);
}

export function yLabels(out: Prim[], k: Look, d: Domain, x: number, top: number, bottom: number, t: TextOpts, unit: FormatUnit): void {
    if (!shownOr(t, true)) {
        return;
    }
    const every = everyTick(d, bottom - top, t.set.size);
    for (const v of d.ticks.filter((_, i) => i % every === 0)) {
        out.push(dressed(text(x, scale(d, bottom, top, v), tickText(t, d, v, unit), t.set.size, k.text, "end", 0), t));
    }
}

/** Horizontal gridlines at the ticks of `d`. */
export function yGrid(out: Prim[], l: Lines, d: Domain, left: number, right: number, top: number, bottom: number): void {
    for (const t of l.hide ? [] : d.ticks) {
        const y = scale(d, bottom, top, t);
        styledLine(out, [left, y], [right, y], l.grid, l.gridWidth, l.gridStyle);
    }
}

/** Vertical gridlines at the ticks of `d`. */
export function xGrid(out: Prim[], l: Lines, d: Domain, left: number, right: number, top: number, bottom: number): void {
    for (const t of l.hide ? [] : d.ticks) {
        const x = scale(d, left, right, t);
        styledLine(out, [x, top], [x, bottom], l.grid, l.gridWidth, l.gridStyle);
    }
}

export function xAxis(out: Prim[], k: Look, ink: string, d: Domain, left: number, right: number, bottom: number, w: number, t: TextOpts, unit: FormatUnit, said?: (v: number) => string): void {
    out.push(line(left, bottom, right, bottom, ink, 1));
    if (!shownOr(t, true)) {
        return;
    }
    const size = t.set.size;
    let end = -Infinity;
    for (const v of d.ticks) {
        const s = said ? said(v) : tickText(t, d, v, unit);
        const half = est(s, size) / 2;
        const x = tickInside(scale(d, left, right, v), s, size, w);
        if (x - half < end + 4) {
            continue;
        }
        end = x + half;
        out.push(dressed(text(x, bottom + 9 + (size - k.tick) / 2, s, size, k.text, "middle", 0), t));
    }
}

/**
 * The centre of a tick label moved so it stays 1 px within [0, w], a percent sign counted at the
 * 0.86 em it draws (the estimate's 0.55 em left "150%" clipped at the edge).
 */
export function tickInside(x: number, s: string, size: number, w: number): number {
    const wide = s.split("%").length - 1;
    const half = (est(s, size) + wide * 0.31 * size) / 2 + 1;
    return Math.max(Math.min(x, w - half), half);
}

/** The height an axis's labels of text `t` take beyond the look's (larger text only). */
export function rowExtra(k: Look, t: TextOpts): number {
    return shownOr(t, true) ? Math.max(t.set.size - k.tick, 0) : 0;
}

/** The height of a legend row of text `t`, what follows it 11 px away. */
export function legendRow(k: Look, t: TextOpts): number {
    return 18 + LEGEND_GAP + Math.max(t.set.size - k.name, 0);
}

/** A legend row from `top`: its `title` ("": none), then the `items` (name, colour) from `first` with how many are out of view when they do not all fit; item `hollow` is a ring in high contrast. Returns the view of a row that overflows. */
export function legend(out: Prim[], k: Look, title: string, items: string[][], top: number, w: number, t: TextOpts, hollow: number, first: number): LegendView | null {
    const from = out.length;
    const size = t.set.size;
    const cy = top + 9 + Math.max(size - k.name, 0) / 2;
    let x = PAD;
    const s = title === "" ? "" : fit(title, 140, size);
    if (s !== "" && PAD + est(s, size) <= w - PAD) {
        out.push(dressed(textW(PAD, cy, s, size, k.label, "start", 0, 600), t));
        x += est(s, size) + 14;
    }
    const height = legendRow(k, t) - LEGEND_GAP;
    const at = { x0: x, right: w - PAD, top, height, bar: top + height - 1, gap: 12, size, key: reach("disc") };
    const row = legendRowOf(items.map((i) => i[0]), (s) => clipTo(s, 30), at, first, k.text);
    if (row.squeezed && !k.earlier && title !== "") {
        // the title left too little room for the entries: the entries alone
        out.length = from;
        return legend(out, k, "", items, top, w, t, hollow, first);
    }
    for (const e of row.entries) {
        pushKey(out, k, "disc", e.x, cy, items[e.i][1], e.i === hollow ? "hollow" : "", 0);
        out.push(dressed(text(e.x + at.key, cy, e.name, size, k.text, "start", 0), t));
    }
    if (row.mark) {
        out.push(dressed(text(row.mark.x, cy, row.mark.name, size, k.text, "start", 0), t));
    }
    settleRow(out, from, row.end, w - PAD, k);
    return row.view;
}

export function labelWidth(labels: string[], size: number, max: number): number {
    let m = 0;
    for (const l of labels) {
        m = Math.max(m, est(l, size));
    }
    return Math.min(m + 8, max);
}

export function fit(s: string, width: number, size: number): string {
    const n = Math.min(Math.max(Math.floor(width / (size * 0.55)), 1), 60);
    return clipTo(s, n);
}
