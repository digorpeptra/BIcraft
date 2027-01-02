// BIcraft's chart pack (docs/formats/chart-pack.md): what the visuals' `IVisual` classes
// share. A visual reads its roles from the categorical data view into the layout's input
// (`{rows, options, lang}`), lays it out with the same code the golden tests run (./kit and its
// layout), draws the primitives as SVG and wires the data points to BIcraft's visual runtime
// (./runtime: tooltips, selection, context menu, keyboard focus, high contrast, landing page).
// Only the types of powerbi-visuals-api are used: the host page provides the API at run time.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import VisualUpdateOptions = powerbi.extensibility.visual.VisualUpdateOptions;
import { Hit, Out, Prim, paneText, said, textOpts, turn, turnedInput } from "./kit";
import { Contrast, contrastOf, contrastPrim } from "./runtime/contrast";
import { MAX_ROWS, unreadOf } from "./runtime/cuts";
import { boundRoles, flagOf, mayNotAdd, objectValue, rowFormat } from "./runtime/data";
import { turnRoot } from "./runtime/direction";
import { formatValue } from "./runtime/format";
import { Interactions, Target } from "./runtime/interactions";
import { landingText, noDataText, showLanding, showMessage } from "./runtime/landing";
import { Framed, autoTitle } from "./runtime/frame";
import { Near, Reading } from "./runtime/near";
import { Later } from "./runtime/selection";
import { LegendScroll } from "./runtime/legend";
import { HostTheme, decorate, freshData, hostTheme, iconElement, lookSvg, motionAllowed, runOf, runShape, svgOf } from "./runtime/paint";
import { Shape, Sheet } from "./runtime/sheet";
import { Card, Slice, alignment, card, color, dropdown, group, model, number, textInput, toggle, withLook } from "./runtime/formatting";
import { PLACES } from "./runtime/side_legend";
import { langOf, word } from "./runtime/strings";
import { Look, gridOf, lookFlat } from "./runtime/style";
import { TextShown, textOf, withText } from "./runtime/textsettings";
import { TooltipItem, tooltipText } from "./runtime/tooltips";
import { Unchanged } from "./runtime/unchanged";

/** Most elements drawn. */
const MAX_PRIMS = 40000;

/** A role's column of the categorical data view. */
export interface RoleColumn {
    name: string;
    format: string;
    values: any[];
    /** The data view's column (for selection ids). */
    source: any;
}

function columnOf(c: any): RoleColumn {
    const src = c && c.source ? c.source : {};
    return {
        name: typeof src.displayName === "string" ? src.displayName : "",
        format: typeof src.format === "string" ? src.format : "",
        values: c && Array.isArray(c.values) ? c.values.slice(0, MAX_ROWS) : [],
        source: c,
    };
}

function hasRole(c: any, role: string): boolean {
    return !!(c && c.source && c.source.roles && c.source.roles[role]);
}

/** The column of `role` among the categories, then the values, of the data view. */
export function roleColumn(dataView: any, role: string): RoleColumn | null {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const cats: any[] = cat && Array.isArray(cat.categories) ? cat.categories : [];
    for (const c of cats) {
        if (hasRole(c, role)) {
            return columnOf(c);
        }
    }
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    for (let k = 0; k < vals.length && k < 64; k++) {
        if (hasRole(vals[k], role)) {
            return columnOf(vals[k]);
        }
    }
    return null;
}

function pad(n: number, w: number): string {
    let s = String(Math.abs(n));
    while (s.length < w) {
        s = "0" + s;
    }
    return n < 0 ? "-" + s : s;
}

/** A value as the layout's input takes it: a Date as ISO text on its own clock, numbers, texts and booleans as they are, else null. */
export function cellOf(v: any): any {
    if (v instanceof Date) {
        if (!isFinite(v.getTime())) {
            return null;
        }
        return `${pad(v.getFullYear(), 4)}-${pad(v.getMonth() + 1, 2)}-${pad(v.getDate(), 2)}T${pad(v.getHours(), 2)}:${pad(v.getMinutes(), 2)}:${pad(v.getSeconds(), 2)}`;
    }
    if (typeof v === "number" || typeof v === "string" || typeof v === "boolean") {
        return v;
    }
    return null;
}

/** The category columns of a role of several fields, in the data view's order, `max` at most. */
export function categoriesOf(dataView: any, role: string, max: number): RoleColumn[] {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const cats: any[] = cat && Array.isArray(cat.categories) ? cat.categories : [];
    return cats.filter((c) => hasRole(c, role)).slice(0, max).map(columnOf);
}

/** The rows of the columns (one cell per column, null for a missing one). */
export function rowsOf(cols: (RoleColumn | null)[]): any[][] {
    let n = 0;
    for (const c of cols) {
        n = Math.max(n, c ? c.values.length : 0);
    }
    const out: any[][] = [];
    for (let i = 0; i < n && i < MAX_ROWS; i++) {
        out.push(cols.map((c) => (c ? cellOf(c.values[i]) : null)));
    }
    return out;
}

/** The columns' format strings, in the order of the rows' cells ("" for a missing column). */
export function formatsOf(cols: (RoleColumn | null)[]): string[] {
    return cols.map((c) => (c ? c.format : ""));
}

/**
 * The rows' own format strings (kit.ts `ownFormat`), in the order of the rows' cells: a list by
 * row for each column with one, null for the others; undefined when no value has its own.
 */
export function ownFormatsOf(cols: (RoleColumn | null)[]): any[] | undefined {
    const out = cols.map((c) => {
        const l = c && c.source && Array.isArray(c.source.objects) ? c.values.map((_, i) => rowFormat(c.source, i)) : [];
        return l.some((f) => f !== null) ? l : null;
    });
    return out.some((l) => l !== null) ? out : undefined;
}

/** The columns' fields' names, in the order of the rows' cells ("" for a missing column): the axis titles. */
export function namesOfColumns(cols: (RoleColumn | null)[]): string[] {
    return cols.map((c) => (c ? c.name : ""));
}

/** The roles whose values a visual of the pack may add up (`SUMMED` of chart_pack.rs). */
const SUMMED = ["value", "values", "weight"];

/** The names of the measures whose rows may not add up (`mayNotAdd`), for the layouts that add them (cuts.ts `sums`). */
export function notAdding(dataView: any): string[] | undefined {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    const out: string[] = [];
    for (let k = 0; k < vals.length && k < 64; k++) {
        const c = columnOf(vals[k]);
        const name = Array.from(c.name).slice(0, 80).join("");
        if (SUMMED.some((r) => hasRole(vals[k], r)) && mayNotAdd(vals[k]) && out.indexOf(name) < 0) {
            out.push(name);
        }
    }
    return out.length > 0 ? out : undefined;
}

/** The selection id of a row over the given category columns (undefined without them or a host). */
export function idOf(host: any, cols: (RoleColumn | null)[], row: number): any {
    if (!host || typeof host.createSelectionIdBuilder !== "function" || row < 0) {
        return undefined;
    }
    try {
        let b = host.createSelectionIdBuilder();
        let any = false;
        for (const c of cols) {
            if (c) {
                b = b.withCategory(c.source, row);
                any = true;
            }
        }
        return any ? b.createSelectionId() : undefined;
    } catch (e) {
        return undefined;
    }
}

/** From this many rows on, a mark's ids are made when it is chosen. */
const MANY_IDS = 50;

/** The selection ids of a mark of several rows: one alone, or a list (`Later`: when it is long); undefined without one. */
export function idsOf(host: any, cols: (RoleColumn | null)[], rows: number[]): any {
    const all = () => rows.map((r) => idOf(host, cols, r)).filter((id) => id !== undefined);
    // (the first tells whether the rows have any)
    if (rows.length >= MANY_IDS) {
        return idOf(host, cols, rows[0]) === undefined ? undefined : new Later(all);
    }
    const ids = all();
    return ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids;
}

/** The most fields the Tooltips well takes (`bicraft_render::chart_pack::MAX_TOOLTIPS`). */
const MAX_TOOLTIPS = 10;

/** The Tooltips well's columns (G151), in the well's order. */
export function tooltipColumns(dataView: any): RoleColumn[] {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    const out: RoleColumn[] = [];
    for (let k = 0; k < vals.length && k < 64 && out.length < MAX_TOOLTIPS; k++) {
        if (hasRole(vals[k], "tooltips")) {
            out.push(columnOf(vals[k]));
        }
    }
    return out;
}

/** The Tooltips well's lines at `row`, after a point's own lines. */
export function tooltipLines(cols: RoleColumn[], row: number, locale: string): TooltipItem[] {
    const out: TooltipItem[] = [];
    for (const c of cols) {
        out.push(...tipLine(c, row, locale));
    }
    return out;
}

/** A tooltip line: the column's name and its value at `row` written with its format. */
export function tipLine(c: RoleColumn | null, row: number, locale: string): TooltipItem[] {
    return c && row >= 0 && row < c.values.length ? [{ displayName: c.name, value: formatValue(dateOf(c, c.values[row]), rowFormat(c.source, row) || c.format, locale) }] : [];
}

/**
 * A date column's value as a Date: Power BI Desktop hands some date columns to the visual as ISO
 * text (the Gauge / KPI+'s trend beside a small multiples field, seen in Desktop 2.160.1151.0 on
 * 2026-12-02: `2026-01-25T23:00:00.000Z`), which the tooltip would write as it is.
 */
function dateOf(c: RoleColumn, v: any): any {
    const src = c.source && c.source.source;
    const dated = !!(src && src.type && src.type.dateTime);
    if (dated && typeof v === "string" && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(v)) {
        const d = new Date(v);
        return isFinite(d.getTime()) ? d : v;
    }
    return v;
}

/** The Style card's options (format object `style`) as the layouts' flat keys. */
export function styleOptions(dv: any): { [k: string]: any } {
    const out: { [k: string]: any } = {};
    const keys: [string, string][] = [["preset", "stylePreset"], ["palette", "stylePalette"], ["rounded", "styleRounded"], ["gradient", "styleGradient"], ["shadow", "styleShadow"], ["animation", "styleAnimation"], ["card", "styleCard"], ["pills", "stylePills"], ["direction", "styleDirection"], ["focus", "styleFocus"]];
    const objects = dv && dv.metadata ? dv.metadata.objects : undefined;
    const style = objects && typeof objects === "object" ? objects.style : undefined;
    for (const [p, k] of keys) {
        const v = style && typeof style === "object" ? style[p] : undefined;
        if (typeof v === "string" || typeof v === "boolean") {
            out[k] = v;
        }
    }
    return out;
}

/**
 * The gridline, axis line, plot area and outline options (kit.ts `gridLine`, `axisInk`,
 * `plotBack`, `outlined`) from the format objects `valueAxis`, `plotArea` and `outline`; a
 * value left unset is one the layout replaces with its default.
 */
export function lineOptions(dv: any): { [k: string]: any } {
    return {
        gridShow: flagOf(dv, "valueAxis", "gridlineShow"),
        gridColor: objectValue(dv, "valueAxis", "gridlineColor", ""),
        gridWidth: objectValue(dv, "valueAxis", "gridlineThickness", NaN),
        gridStyle: objectValue(dv, "valueAxis", "gridlineStyle", ""),
        axisColor: objectValue(dv, "valueAxis", "axisColor", ""),
        plotColor: objectValue(dv, "plotArea", "color", ""),
        plotTransparency: objectValue(dv, "plotArea", "transparency", NaN),
        ...outlineOptions(dv),
    };
}

/** The outline options (kit.ts `outlined`) of a visual without gridlines. */
export function outlineOptions(dv: any): { [k: string]: any } {
    return {
        outlineShow: objectValue(dv, "outline", "show", false),
        outlineColor: objectValue(dv, "outline", "color", ""),
        outlineWidth: objectValue(dv, "outline", "width", NaN),
    };
}

/** The line styles' items (solid, dashed, dotted) in the format pane's language. */
export function lineStyleItems(locale: string): { value: string; displayName: string }[] {
    const L = (text: string) => word(locale, text);
    return [
        { value: "solid", displayName: L("Solid") },
        { value: "dashed", displayName: L("Dashed") },
        { value: "dotted", displayName: L("Dotted") },
    ];
}

/** What a hit becomes: its selection id and tooltip lines (null: not a data point). */
export interface Point {
    id: any;
    tip: TooltipItem[];
    /** Its name for a screen reader, when it is known without the lines (`tip` may then be made when it is first read). */
    label?: string;
}

export abstract class PackVisual {
    protected readonly root: HTMLElement;
    protected readonly host: any;
    protected readonly locale: string;
    protected readonly interactions: Interactions;
    private readonly legend: LegendScroll;
    protected dataView: any = null;
    private readonly unchanged = new Unchanged();
    private readonly sheet: Sheet;
    protected w = 0;
    protected h = 0;
    private readonly frame: Framed;
    /** The whole visual, its frame included. */
    private full = { w: 0, h: 0 };
    /** The next drawing plays the entry animation (new data). */
    private fresh = true;

    constructor(options: VisualConstructorOptions, cls: string) {
        this.host = (options as any).host;
        this.locale = this.host && typeof this.host.locale === "string" ? this.host.locale : "";
        this.root = document.createElement("div");
        this.root.className = "bicraft-pack " + cls;
        options.element.appendChild(this.root);
        this.sheet = new Sheet(this.root);
        this.frame = new Framed(options.element, this.root);
        this.interactions = new Interactions(this.host, this.root);
        this.legend = new LegendScroll(this.root, this.locale, () => this.draw());
    }

    /** The visual's name (the landing page's title and the points' container label). */
    protected abstract title(): string;
    /** The roles that must have a field, with their display names in English (the catalogue's keys). */
    protected abstract required(): { role: string; label: string }[];
    /** The layout's input (`rows`, `options`) from the data view. */
    protected abstract input(dataView: any): any;
    protected abstract layout(input: any, w: number, h: number): Out;
    /** Most rows the layout reads. */
    protected maxRows(): number {
        return MAX_ROWS;
    }
    /** A finished layout in its input's reading direction. */
    protected turn(input: any, out: Out): Out {
        return turn(input, out, this.w);
    }
    /** A hit's selection id and tooltip, or null when it is no data point (a toggle). */
    protected abstract point(hit: Hit): Point | null;
    /** The role of the measure whose `highlights` the layout reads (null: none). */
    protected measureRole(): string | null {
        return null;
    }
    /** What a value of a line says at its category (`Out.near`). */
    protected reading(hit: Hit): Reading {
        const pt = this.point(hit);
        return { row: hit.row, id: pt ? pt.id : undefined, head: "", lines: pt ? pt.tip : [] };
    }

    /** After drawing: the hits that are no data points get their own handling. */
    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        // nothing by default
    }

    public update(options: VisualUpdateOptions): void {
        this.unchanged.update(options, this.host, () => this.sheet.guard(() => this.redraw(options)), () => this.interactions.refresh());
    }

    private redraw(options: VisualUpdateOptions): void {
        this.dataView = options.dataViews ? options.dataViews[0] : null;
        this.w = options.viewport ? options.viewport.width : 0;
        this.h = options.viewport ? options.viewport.height : 0;
        this.full = { w: this.w, h: this.h };
        this.fresh = freshData(options);
        this.changed();
        this.draw();
    }

    /** The look the visual draws with (its Style options and the report theme). */
    protected look(): Look {
        const input = this.input(this.dataView);
        return lookFlat(Object.assign({}, input && input.options, styleOptions(this.dataView)), this.theme());
    }

    /** The report's theme, and the identity the visual is drawn in. */
    private theme(): HostTheme {
        const dv = this.dataView;
        return hostTheme(this.host, dv && dv.metadata ? dv.metadata.objects : undefined);
    }

    /** The palette option as set (`theme` or `bicraft`). */
    protected paletteOption(): string {
        return String(objectValue(this.dataView, "style", "palette", "theme"));
    }

    /** The text cards' settings (`{part: {key: value}}`, docs/formats/bicraft-visuals-format-gaps.md) of the format pane. */
    protected text(): any {
        const dv = this.dataView;
        return textOf(dv && dv.metadata ? dv.metadata.objects : undefined);
    }

    /** The text elements the visual draws, each as the format pane shows it (none: no text cards). */
    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        return {};
    }

    /**
     * Text element `part` as the format pane shows it: its settings over the layout's defaults
     * `size` and `color`, shown unless set off or `show` is false; `numbers` false for names
     * (no display units or decimals).
     */
    protected shownText(text: any, part: string, size: number, color: string, show: boolean, numbers?: boolean): TextShown {
        const s: TextShown = paneText(textOpts(text, part, size, color), show, false);
        s.numbers = numbers !== false;
        return s;
    }

    /** The legend's rows: its position (`legend.position`, one of PLACES), `place` when it is not set, its place along that side (`legend.align`, `align` when it is not set), its title's switch and text. */
    protected legendRows(place: string = "Top", align: string = "start"): Slice[] {
        const L = (text: string) => word(this.locale, text);
        const dv = this.dataView;
        const v = String(objectValue(dv, "legend", "position", place));
        const items = [
            { value: "Top", displayName: L("Top") },
            { value: "Bottom", displayName: L("Bottom") },
            { value: "Left", displayName: L("Left") },
            { value: "Right", displayName: L("Right") },
        ];
        return [
            dropdown("legend", "position", L("Position"), PLACES.indexOf(v) >= 0 ? v : place, items),
            alignment(this.locale, objectValue(dv, "legend", "align", ""), align),
            toggle("legend", "showTitle", L("Title"), objectValue(dv, "legend", "showTitle", false)),
            textInput("legend", "titleText", L("Title text"), objectValue(dv, "legend", "titleText", "")),
        ];
    }

    /** An axis's range rows (`start`, `end` of `object`: empty for automatic, 0 shown). */
    protected rangeRows(object: string): Slice[] {
        const L = (text: string) => word(this.locale, text);
        return [
            number(object, "start", L("Start"), objectValue(this.dataView, object, "start", 0)),
            number(object, "end", L("End"), objectValue(this.dataView, object, "end", 0)),
        ];
    }

    /** The gridline and axis line rows of the value axis card (`valueAxis`), with the look's inks as defaults. */
    protected gridRows(): Slice[] {
        const L = (text: string) => word(this.locale, text);
        const dv = this.dataView;
        const k = this.look();
        const style = String(objectValue(dv, "valueAxis", "gridlineStyle", gridOf(k).style));
        return [
            toggle("valueAxis", "gridlineShow", L("Gridlines"), objectValue(dv, "valueAxis", "gridlineShow", gridOf(k).show)),
            color("valueAxis", "gridlineColor", L("Gridline color"), objectValue(dv, "valueAxis", "gridlineColor", k.grid)),
            number("valueAxis", "gridlineThickness", L("Gridline width"), objectValue(dv, "valueAxis", "gridlineThickness", gridOf(k).width), 0.5, 10),
            dropdown("valueAxis", "gridlineStyle", L("Gridline style"), style, lineStyleItems(this.locale)),
            color("valueAxis", "axisColor", L("Axis line color"), objectValue(dv, "valueAxis", "axisColor", k.axis)),
        ];
    }

    /** The plot area card (`plotArea`: a background colour and its transparency). */
    protected plotAreaCard(): Card {
        const L = (text: string) => word(this.locale, text);
        const dv = this.dataView;
        const title = L("Plot area");
        return card("plotArea", title, [
            group("plotArea_group", title, [
                color("plotArea", "color", L("Background color"), objectValue(dv, "plotArea", "color", "#FFFFFF")),
                number("plotArea", "transparency", L("Background transparency (%)"), objectValue(dv, "plotArea", "transparency", 0), 0, 100),
            ]),
        ]);
    }

    /** The outline card (`outline`: an edge around each mark, its colour and width). */
    protected outlineCard(): Card {
        const L = (text: string) => word(this.locale, text);
        const dv = this.dataView;
        const title = L("Outline");
        return card("outline", title, [
            group("outline_group", title, [
                toggle("outline", "show", L("Show"), objectValue(dv, "outline", "show", false)),
                color("outline", "color", L("Color"), objectValue(dv, "outline", "color", this.look().label)),
                number("outline", "width", L("Width"), objectValue(dv, "outline", "width", 1), 0.5, 10),
            ]),
        ]);
    }

    /** The format pane's model: the visual's own `cards`, its text cards and the Style settings. */
    protected pane(cards: Card[], tail?: Card[]): any {
        const k = this.look();
        const all = withText(cards, this.locale, this.textShown(this.text(), k)).concat(tail || []);
        return model(withLook(all, this.locale, k, this.paletteOption(), objectValue(this.dataView, "style", "direction", ""), this.frame.lost));
    }

    /** Called with each update before drawing. */
    protected changed(): void {
        // nothing by default
    }

    private nearOf(out: Out, contrast: Contrast | null, ink: string, through: { [row: number]: boolean }): Near | undefined {
        if (!out.near) {
            return undefined;
        }
        const { area, points } = out.near;
        const at = points.map((q) => ({ x: area[0] + q.x, y: area[1] + q.y, color: contrast ? contrast.foreground : q.color }));
        return { size: [this.w, this.h], plots: [{ area, points: at }], read: (_, i) => this.reading(points[i].hit), guide: contrast ? contrast.foreground : ink, through };
    }

    protected draw(): void {
        const contrast = contrastOf(this.host);
        this.root.classList.toggle("bicraft-hc", contrast !== null);
        this.root.style.background = contrast ? contrast.background : "";
        this.root.style.setProperty("--bicraft-fg", contrast ? contrast.foreground : "");
        this.root.style.setProperty("--bicraft-focus", contrast ? contrast.selected : "");
        this.frame.none();
        const rtl = turnedInput({ options: styleOptions(this.dataView), locale: this.locale });
        turnRoot(this.root, rtl);
        const bound = boundRoles(this.dataView);
        const missing = this.required().filter((r) => bound.indexOf(r.role) < 0);
        const names = missing.map((r) => word(this.locale, r.label));
        if (bound.length === 0 || missing.length > 0) {
            this.sheet.none();
        }
        if (bound.length === 0) {
            showLanding(this.root, this.title(), noDataText(this.locale, this.required().map((r) => word(this.locale, r.label))));
            return;
        }
        if (missing.length > 0) {
            showMessage(this.root, landingText(this.locale, names));
            return;
        }
        const input = this.input(this.dataView);
        input.lang = langOf(this.locale);
        input.locale = this.locale;
        input.options = Object.assign({}, input.options, styleOptions(this.dataView));
        input.theme = this.theme();
        const box = this.frame.fit(lookFlat(input.options, input.theme), autoTitle(this.dataView, this.locale), this.full.w, this.full.h, rtl);
        this.w = box.w;
        this.h = box.h;
        input.theme.area = box.area;
        input.text = this.text();
        input.legendFirst = this.legend.first;
        // another visual's selection highlighting this one: the measure's highlighted parts
        const role = this.measureRole();
        const measure = role ? roleColumn(this.dataView, role) : null;
        const hl = measure && measure.source && Array.isArray(measure.source.highlights) ? measure.source.highlights : null;
        if (hl) {
            input.highlights = hl.slice(0, MAX_ROWS).map(cellOf);
        }
        // a data view cut by Power BI, and what the layout leaves out, are said under the drawing
        input.unread = unreadOf(this.dataView);
        input.notAdding = notAdding(this.dataView);
        input.$most = MAX_PRIMS;
        const out = this.turn(input, said(input, this.w, this.h, this.maxRows(), (i, w, h) => this.layout(i, w, h)));
        this.frame.told(out.zones);
        const shape = svgOf(this.w, this.h, this.sheet.name);
        lookSvg(shape, motionAllowed(lookFlat(input.options, input.theme).motion, contrast !== null), this.fresh, out.prims.length, rtl);
        this.fresh = false;
        const shapes: (Shape | null)[] = [];
        const hitPrims: { [k: number]: boolean } = {};
        for (const hit of out.hits) {
            hitPrims[hit.prim] = true;
        }
        // high contrast tells what stands for a value (filled) from what does not (an outline)
        const hollow: { [k: number]: boolean } = {};
        const solid: { [k: number]: boolean } = {};
        for (const i of (contrast && out.hollow) || []) {
            hollow[i] = true;
        }
        for (const i of (contrast && out.solid) || []) {
            solid[i] = true;
        }
        const prims = out.prims;
        for (let i = 0, n = 0; i < prims.length && n < 2 * MAX_PRIMS; i++, n++) {
            if (prims[i].left) {
                shapes.push(null);
                continue;
            }
            const end = contrast ? i : runOf(prims, i, hitPrims);
            if (end > i) {
                const one = decorate(shape, prims[i], runShape(prims.slice(i, end)));
                for (; i < end; i++) {
                    shapes.push(null);
                }
                i--;
                if (one) {
                    shape.appendChild(one);
                }
                continue;
            }
            const q = contrast ? contrastPrim(prims[i], contrast, hollow[i] ? "hollow" : solid[i] ? "solid" : undefined) : prims[i];
            const el = decorate(shape, q, element(q));
            if (el && prims[i].t === "text" && !hitPrims[i]) {
                // labels let the pointer through to the mark below
                el.setAttribute("pointer-events", "none");
            }
            shapes.push(el);
            if (el) {
                shape.appendChild(el);
            }
        }
        const targets: Target[] = [];
        const ids: any[] = [];
        const points: Point[] = [];
        const through: { [row: number]: boolean } = {};
        for (const hit of out.hits) {
            const el = hit.prim < shapes.length ? shapes[hit.prim] : null;
            const pt = el ? this.point(hit) : null;
            if (el && pt) {
                const row = ids.length;
                // (a mark of several primitives: they fade and are chosen together)
                const target = (part: Shape | null) => part && targets.push({ row, el: part, fade: hit.fade === true, hit: hit.ring === true && !contrast });
                target(el);
                for (const n of hit.more || []) {
                    target(shapes[n]);
                }
                through[row] = hit.series !== undefined && !Array.isArray(hit.tip);
                ids.push(pt.id);
                points.push(pt);
            }
        }
        shape.setAttribute("aria-label", this.interactions.summary(this.title(), ids.length));
        const wiring = {
            container: shape,
            targets,
            ids: ids.some((id) => id !== undefined) ? ids : [],
            tooltip: (t: number) => (t >= 0 && t < points.length ? points[t].tip : []),
            label: (t: number) => {
                const pt = points[t];
                return pt && pt.label !== undefined ? pt.label : tooltipText(pt ? pt.tip : []);
            },
            contrast,
            rtl,
            near: this.nearOf(out, contrast, lookFlat(input.options, input.theme).text, through),
        };
        this.interactions.wire(wiring, () => this.sheet.show(shape));
        const svg: Element = shape.el;
        const drawn = shapes.map((s) => (s ? (s.el as Element) : null));
        this.legend.show(svg, out.legend, contrast ? contrast.foreground : undefined);
        this.wired(svg, out, drawn);
    }
}

/** What parts one cut from another in the page. */
let cuts = 0;

/** The shape of a primitive. */
export function element(p: Prim): Shape | null {
    const el = (name: string, attrs: { [k: string]: any }) => new Shape(name, attrs);
    switch (p.t) {
        case "rect":
            return el("rect", { x: p.x, y: p.y, width: Math.max(p.w, 0), height: Math.max(p.h, 0), fill: p.fill, "fill-opacity": p.opacity });
        case "line":
            return el("line", { x1: p.x1, y1: p.y1, x2: p.x2, y2: p.y2, stroke: p.stroke, "stroke-width": p.width });
        case "path": {
            // an open polyline (a series' line, a calendar's month edge)
            const pts = Array.isArray(p.points) ? p.points.map((q: number[]) => q[0] + "," + q[1]).join(" ") : "";
            return el("polyline", { points: pts, fill: "none", stroke: p.stroke, "stroke-width": p.width, "stroke-linejoin": "round", "stroke-linecap": "round" });
        }
        case "poly": {
            const pts = Array.isArray(p.points) ? p.points.map((q: number[]) => q[0] + "," + q[1]).join(" ") : "";
            const attrs: { [k: string]: any } = { points: pts, fill: p.fill, "fill-opacity": p.opacity };
            if (typeof p.stroke === "string") {
                // high contrast draws an area as an outline
                attrs.stroke = p.stroke;
                attrs["stroke-width"] = 1;
            }
            if (p.hole > 0) {
                // (a ring that is one part: no edge from its outline to its hole's)
                const ring = (l: number[][]) => "M" + l.map((q) => q[0] + "," + q[1]).join("L") + "Z";
                attrs.d = ring(p.points.slice(0, p.hole)) + ring(p.points.slice(p.hole));
                delete attrs.points;
                return el("path", attrs);
            }
            return el("polygon", attrs);
        }
        case "bands": {
            // shapes of many outlines, painted one over the other and cut together at the coasts
            const d = (rings: number[][][]) => rings.map((r) => "M" + r.map((q) => q[0] + "," + q[1]).join("L") + "Z").join("");
            const g = el("g", { "pointer-events": "none" });
            if (p.clip.length > 0 && p.bands.length > 0) {
                const id = `bicraft-cut-${++cuts}`;
                const clip = el("clipPath", { id });
                clip.appendChild(el("path", { d: d(p.clip) }));
                g.appendChild(clip);
                g.setAttribute("clip-path", `url(#${id})`);
            }
            for (const b of p.bands) {
                const attrs: { [k: string]: any } = { d: d(b.rings), fill: b.fill, "fill-rule": "evenodd" };
                if (typeof p.stroke === "string") {
                    attrs.stroke = p.stroke;
                    attrs["stroke-width"] = 0.5;
                }
                g.appendChild(el("path", attrs));
            }
            return g;
        }
        case "icon":
            return iconElement(p);
        case "circle":
            return el("circle", { cx: p.cx, cy: p.cy, r: Math.max(p.r, 0), fill: p.fill, "fill-opacity": p.opacity });
        case "text": {
            const t = el("text", { x: p.x, y: p.y, fill: p.fill, "font-size": p.size, "text-anchor": p.anchor, "dominant-baseline": "central" });
            t.text = String(p.text);
            return t;
        }
        default:
            return null;
    }
}

