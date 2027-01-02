// The BIcraft Spec visual (docs/formats/spec-visual.md): draws the declarative chart spec stored
// in its `spec.json` format property over the data of its `category`, `values` and `facet` (small
// multiples) roles, as SVG.
// BIcraft writes this file and compiles it with its own TypeScript build (visual.build, no Node);
// the layout is in ./spec.ts, the interactions (tooltips, selection, context menu, keyboard,
// high contrast, landing page) in BIcraft's visual runtime (./runtime, docs/dev/community-visuals.md
// "Runtime"). Only the types of powerbi-visuals-api are used: the host page provides the API at
// run time.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import VisualUpdateOptions = powerbi.extensibility.visual.VisualUpdateOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import DataView = powerbi.DataView;
import { unread, unreadOf } from "./runtime/cuts";
import { Cat, Extra, GRID_STYLES, Hit, MAX_ROWS, Prim, Spec, SpecData, catOf, formatOf, layout, parseText, resolve, someTexts, textCell, textSet } from "./spec";
import { Contrast, contrastOf, contrastPrim } from "./runtime/contrast";
import { Table, boundRoles, rowFormat, tableOf } from "./runtime/data";
import { turnRoot, turned } from "./runtime/direction";
import { formatValue } from "./runtime/format";
import { alignment, card, color, dropdown, group, model, number, textArea, textInput, toggle, withLook } from "./runtime/formatting";
import { Interactions, Target } from "./runtime/interactions";
import { noDataText, showLanding, showMessage } from "./runtime/landing";
import { Framed, autoTitle } from "./runtime/frame";
import { LinePoint, Near } from "./runtime/near";
import { LegendScroll } from "./runtime/legend";
import { HostTheme, decorate, freshData, hostTheme, iconElement, lookSvg, motionAllowed, svgOf } from "./runtime/paint";
import { Shape, Sheet } from "./runtime/sheet";
import { categoryIds } from "./runtime/selection";
import { PLACES, aside } from "./runtime/side_legend";
import { ALIGNS, along, lookOf, valueWeight } from "./runtime/style";
import { TextShown, mergeText, textOf, withText } from "./runtime/textsettings";
import { langOf, word } from "./runtime/strings";
import { TooltipItem, tooltipItems, tooltipText } from "./runtime/tooltips";
import { Unchanged } from "./runtime/unchanged";

/** Most primitives drawn (the layout's own bounds keep far below). */
const MAX_PRIMS = 20000;
/** Radius of the invisible hit area around a line's or area's vertex. */
const HIT_RADIUS = 6;

const NO_SPEC = "This visual has no spec yet: set it with BIcraft (visual.set_spec).";

/** The categories column bound to `role` (the data view's own object), else null. */
function roleCategory(dataView: DataView | undefined, role: string): any {
    const categorical: any = dataView ? dataView.categorical : undefined;
    const cats: any[] = categorical && Array.isArray(categorical.categories) ? categorical.categories : [];
    for (const c of cats.slice(0, 8)) {
        const roles = c && c.source && c.source.roles;
        if (roles && typeof roles === "object" && roles[role]) {
            return c;
        }
    }
    return null;
}

/** One selection id per row from the category and the small multiple's value. */
function rowIds(host: any, category: any, facet: any, rows: number): any[] {
    const out: any[] = [];
    if (!host || typeof host.createSelectionIdBuilder !== "function") {
        return out;
    }
    try {
        for (let i = 0; i < rows; i++) {
            let b = host.createSelectionIdBuilder();
            if (category) {
                b = b.withCategory(category, i);
            }
            out.push(b.withCategory(facet, i).createSelectionId());
        }
    } catch (e) {
        return [];
    }
    return out;
}

/** The format pane's cards over the spec's own keys (as `over_spec` in spec_visual.rs): the Y axis's range and gridlines, the axis line, the legend's place and title, the plot area and the marks' border. A number out of range is brought into it. */
function overSpec(spec: Spec, objects: any): void {
    const at = (object: string, property: string) => (objects && objects[object] && typeof objects[object] === "object" ? objects[object][property] : undefined);
    const bound = (p: string, def: number | null): number | null => {
        const v = at("valueAxis", p);
        return typeof v === "number" && isFinite(v) && Math.abs(v) <= 1e15 ? v : def;
    };
    const flag = (o: string, p: string, def: boolean): boolean => (typeof at(o, p) === "boolean" ? at(o, p) : def);
    const ink = (o: string, p: string, def: string | null): string | null => {
        const v = at(o, p);
        const c = v && v.solid ? v.solid.color : v;
        return typeof c === "string" && /^#[0-9A-Fa-f]{6}$/.test(c) ? c.toUpperCase() : def;
    };
    const num = (o: string, p: string, lo: number, hi: number, def: number): number => {
        const v = at(o, p);
        return typeof v === "number" && isFinite(v) ? Math.min(Math.max(v, lo), hi) : def;
    };
    spec.y.min = bound("start", spec.y.min);
    spec.y.max = bound("end", spec.y.max);
    spec.y.grid = flag("valueAxis", "gridlineShow", spec.y.grid);
    const style = at("valueAxis", "gridlineStyle");
    spec.grid = {
        color: ink("valueAxis", "gridlineColor", spec.grid.color),
        width: num("valueAxis", "gridlineThickness", 0.5, 10, spec.grid.width),
        style: GRID_STYLES.indexOf(style) >= 0 ? style : spec.grid.style,
    };
    spec.axisColor = ink("valueAxis", "axisColor", spec.axisColor);
    const place = at("legend", "position");
    if (PLACES.indexOf(place) >= 0) {
        spec.legendBelow = place === "Bottom";
        spec.legendSide = aside(place) ? place : "";
    }
    const align = along(at("legend", "align"));
    spec.legendAlign = align !== null ? align : spec.legendAlign;
    const title = at("legend", "titleText");
    spec.legendTitle = {
        show: flag("legend", "showTitle", spec.legendTitle.show),
        text: typeof title === "string" && !/[\u0000-\u001f\u007f-\u009f]/.test(title) ? Array.from(title).slice(0, 200).join("") : spec.legendTitle.text,
    };
    spec.plotArea = { color: ink("plotArea", "color", spec.plotArea.color), transparency: num("plotArea", "transparency", 0, 100, spec.plotArea.transparency) };
    spec.outline = { show: flag("outline", "show", spec.outline.show), color: ink("outline", "color", spec.outline.color), width: num("outline", "width", 0.5, 10, spec.outline.width) };
}

/** What is wrong with a spec, in the locale's language: `spec.ts`'s faults from the catalogue, any other error as it says itself. */
function faultText(locale: string, e: any): string {
    if (!e || typeof e.key !== "string" || !Array.isArray(e.args)) {
        return e && e.message ? e.message : String(e);
    }
    const said = word(locale, e.key, ...e.args);
    return e.at === "" ? said : word(locale, "{0}: {1}", e.at, said);
}

export class Visual implements IVisual {
    private readonly root: HTMLElement;
    private readonly host: any;
    private readonly locale: string;
    private readonly interactions: Interactions;
    private readonly legend: LegendScroll;
    /** What the last update brought: a scrolled legend draws it again. */
    private last: any = null;
    private readonly unchanged = new Unchanged();
    private readonly sheet: Sheet;
    private specText = "";
    /** The look's settings drawn with (the spec's, under the Style card's) and the host theme. */
    private style: any = {};
    private readonly frame: Framed;
    private theme: HostTheme = { colors: [] };
    /** The text elements as drawn (the format pane's Data labels, X axis, Y axis and Legend cards). */
    private shown: { [part: string]: TextShown } = {};
    /** The spec as drawn, the format pane's cards over its own keys (null: none yet). */
    private drawn: Spec | null = null;

    constructor(options: VisualConstructorOptions) {
        this.host = (options as any).host;
        this.locale = this.host && typeof this.host.locale === "string" ? this.host.locale : "";
        this.root = document.createElement("div");
        this.root.className = "bicraft-spec";
        options.element.appendChild(this.root);
        this.sheet = new Sheet(this.root);
        this.frame = new Framed(options.element, this.root);
        this.interactions = new Interactions(this.host, this.root);
        this.legend = new LegendScroll(this.root, this.locale, () => this.draw(Object.assign({}, this.last, { type: 0 })));
    }

    public update(options: VisualUpdateOptions): void {
        this.unchanged.update(options, this.host, () => this.sheet.guard(() => this.draw(options)), () => this.interactions.refresh());
    }

    private draw(options: VisualUpdateOptions): void {
        this.last = options;
        const dataView: DataView | undefined = options.dataViews ? options.dataViews[0] : undefined;
        const objects: any = dataView && dataView.metadata ? dataView.metadata.objects : undefined;
        const text = objects && objects.spec && typeof objects.spec.json === "string" ? objects.spec.json : "";
        this.specText = text;
        const contrast = contrastOf(this.host);
        this.root.classList.toggle("bicraft-hc", contrast !== null);
        this.root.style.background = contrast ? contrast.background : "";
        this.root.style.setProperty("--bicraft-fg", contrast ? contrast.foreground : "");
        this.root.style.setProperty("--bicraft-focus", contrast ? contrast.selected : "");
        this.frame.none();
        const own = objects && objects.style && typeof objects.style === "object" ? objects.style : {};
        let rtl = turned(own.direction, this.locale);
        turnRoot(this.root, rtl);
        let w = options.viewport ? options.viewport.width : 0;
        let h = options.viewport ? options.viewport.height : 0;
        if (boundRoles(dataView).length === 0) {
            this.sheet.none();
            const roles = [word(this.locale, "Category"), word(this.locale, "Values")];
            showLanding(this.root, "BIcraft Spec", noDataText(this.locale, roles));
            return;
        }
        if (text.trim() === "") {
            this.sheet.none();
            showMessage(this.root, word(this.locale, NO_SPEC));
            return;
        }
        const table = tableOf(dataView);
        // the category by its role (the first categories column may be the small multiples')
        const category = roleCategory(dataView, "category");
        const facet = roleCategory(dataView, "facet");
        if (!category) {
            table.category = null;
        } else if (!table.category || table.category.source !== category) {
            const src = category.source || {};
            table.category = { name: typeof src.displayName === "string" ? src.displayName : "", format: typeof src.format === "string" ? src.format : "", roles: ["category"], values: Array.isArray(category.values) ? category.values : [], source: category };
        }
        const facetSource = facet && facet.source ? facet.source : {};
        const facetTip = (row: number) => (facet && Array.isArray(facet.values) && row >= 0 && row < facet.values.length
            ? [{ displayName: typeof facetSource.displayName === "string" ? facetSource.displayName : "", value: formatValue(facet.values[row], facetSource.format, this.locale) }]
            : []);
        const hits: Hit[] = [];
        const extra: Extra = {};
        let prims: Prim[];
        let motion = false;
        try {
            const spec = parseText(text);
            // the Style card's settings over the spec's own
            spec.style = Object.assign({}, spec.style, own);
            rtl = turned(spec.style.direction, this.locale);
            overSpec(spec, objects);
            this.drawn = spec;
            // the text cards' settings over the spec's own `text`
            spec.text = mergeText(spec.text, textOf(objects));
            this.style = spec.style;
            const theme = hostTheme(this.host, objects);
            this.theme = theme;
            const look = lookOf(spec.style, theme);
            motion = look.motion;
            const box = this.frame.fit(look, autoTitle(dataView, this.locale), w, h, rtl);
            w = box.w;
            h = box.h;
            theme.area = box.area;
            const data = this.data(dataView, category, facet);
            this.shown = this.textShown(spec, data, look);
            data.legendFirst = this.legend.first;
            data.unread = unread({ rows: data.cats, unread: unreadOf(dataView) }, MAX_ROWS);
            prims = layout(spec, data, w, h, hits, theme, extra);
            this.frame.told(extra.zones);
        } catch (e) {
            this.sheet.none();
            showMessage(this.root, word(this.locale, "The spec cannot be drawn: {0}", faultText(this.locale, e)));
            return;
        }
        const shape = svgOf(w, h, this.sheet.name);
        lookSvg(shape, motionAllowed(motion, contrast !== null), freshData(options), prims.length, rtl);
        const drawn: (Shape | null)[] = [];
        for (const p of prims.slice(0, MAX_PRIMS)) {
            const q = contrast ? contrastPrim(p, contrast) : p;
            const el = decorate(shape, q, this.element(q));
            drawn.push(el);
            if (el) {
                shape.appendChild(el);
            }
        }
        const targets = this.targets(hits, drawn, shape, contrast);
        shape.setAttribute("aria-label", this.interactions.summary("BIcraft Spec", table.rows));
        const wiring = {
            container: shape,
            targets,
            ids: facet ? rowIds(this.host, category, facet, table.rows) : categoryIds(this.host, category, table.rows),
            tooltip: (row: number) => tooltipItems(table, row, this.locale).concat(facetTip(row)),
            label: (row: number) => tooltipText(tooltipItems(table, row, this.locale).concat(facetTip(row))),
            contrast,
            rtl,
            near: this.near(hits, [w, h], contrast, lookOf(this.style, this.theme).text, (row) => tooltipItems(table, row, this.locale).concat(facetTip(row))),
        };
        this.interactions.wire(wiring, () => this.sheet.show(shape));
        const svg: Element = shape.el;
        this.legend.show(svg, extra.legend, contrast ? contrast.foreground : undefined);
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        // the reset button would erase the spec: the card has none
        const name = word(this.locale, "Spec");
        const json = word(this.locale, "Spec (JSON)");
        const spec = card("spec", name, [group("spec_group", name, [textArea("spec", "json", json, this.specText)])], false);
        const L = (text: string) => word(this.locale, text);
        const d = this.drawn;
        const look = lookOf(this.style, this.theme);
        const items = (list: [string, string][]) => list.map(([value, name]) => ({ value, displayName: L(name) }));
        const g = d ? d.grid : { color: null, width: 1, style: "solid" };
        const axis = card("valueAxis", L("Y axis"), [
            group("valueAxis_range", L("Range"), [
                number("valueAxis", "start", L("Start"), d && d.y.min !== null ? d.y.min : (undefined as any)),
                number("valueAxis", "end", L("End"), d && d.y.max !== null ? d.y.max : (undefined as any)),
            ]),
            group("valueAxis_gridlines", L("Gridlines"), [
                toggle("valueAxis", "gridlineShow", L("Gridlines"), d ? d.y.grid : true),
                color("valueAxis", "gridlineColor", L("Gridline color"), g.color !== null ? g.color : look.grid),
                number("valueAxis", "gridlineThickness", L("Gridline width"), g.width, 0.5, 10),
                dropdown("valueAxis", "gridlineStyle", L("Gridline style"), g.style, items([["solid", "Solid"], ["dashed", "Dashed"], ["dotted", "Dotted"]])),
                color("valueAxis", "axisColor", L("Axis line color"), d && d.axisColor !== null ? d.axisColor : look.axis),
            ]),
        ]);
        const place = d && d.legendSide !== "" ? d.legendSide : d && d.legendBelow ? "Bottom" : "Top";
        const legend = card("legend", L("Legend"), [
            group("legend_place", L("Position"), [
                dropdown("legend", "position", L("Position"), place, items([["Top", "Top"], ["Bottom", "Bottom"], ["Left", "Left"], ["Right", "Right"]])),
                alignment(this.locale, ALIGNS[2 * (d && d.legendAlign !== null ? d.legendAlign : 0)], "start"),
                toggle("legend", "showTitle", L("Title"), d ? d.legendTitle.show : false),
                textInput("legend", "titleText", L("Title text"), d ? d.legendTitle.text : ""),
            ]),
        ]);
        const plot = card("plotArea", L("Plot area"), [
            group("plotArea_group", L("Plot area"), [
                color("plotArea", "color", L("Background color"), d && d.plotArea.color !== null ? d.plotArea.color : "#FFFFFF"),
                number("plotArea", "transparency", L("Background transparency (%)"), d ? d.plotArea.transparency : 0, 0, 100),
            ]),
        ]);
        const o = d ? d.outline : { show: false, color: null, width: 1 };
        const outline = card("outline", L("Outline"), [
            group("outline_group", L("Outline"), [
                toggle("outline", "show", L("Show"), o.show),
                color("outline", "color", L("Color"), o.color !== null ? o.color : look.label),
                number("outline", "width", L("Width"), o.width, 0.5, 10),
            ]),
        ]);
        const cards = withText([spec, axis, legend], this.locale, this.shown).concat([plot, outline]);
        return model(withLook(cards, this.locale, look, this.style.palette, this.style.direction, this.frame.lost)) as any;
    }

    /** Each text element's settings as drawn, for the format pane. */
    private textShown(spec: Spec, data: SpecData, look: any): { [part: string]: TextShown } {
        const r = resolve(spec, data, spec.ownPalette ? spec.palette : look.palette).spec;
        const t = r.text || {};
        const shown = (part: string, size: number, color: string, show: boolean, bold: boolean): TextShown => {
            const s = textSet(r, part, size, color);
            const o = t[part] || {};
            return { show, size: s.size, family: s.family, color: s.color, bold: s.bold !== null ? s.bold : bold, italic: s.italic, underline: s.underline, units: typeof o.units === "number" ? o.units : 1, decimals: typeof o.decimals === "number" ? o.decimals : null };
        };
        return {
            labels: shown("labels", look.value, look.label, r.marks.some((m) => m.kind !== "text" && m.label !== null), valueWeight(look) >= 600),
            x: shown("x", look.tick, look.text, r.x.axis, false),
            xTitle: shown("xTitle", look.name, look.text, r.x.title !== null, false),
            y: shown("y", look.tick, look.text, r.y.axis, false),
            yTitle: shown("yTitle", look.name, look.text, r.y.title !== null, false),
            legend: shown("legend", look.name, look.text, r.legend !== false, false),
        };
    }

    /** The plots of the lines and areas (one per small multiple), read at any height; a row that is also a bar or a point keeps its own tooltip there. */
    private near(hits: Hit[], size: [number, number], contrast: Contrast | null, ink: string, tip: (row: number) => TooltipItem[]): Near {
        const plots: { area: number[]; points: LinePoint[]; rows: number[] }[] = [];
        const through: { [row: number]: boolean } = {};
        for (const h of hits) {
            if (!h.line || typeof h.x !== "number" || typeof h.y !== "number") {
                continue;
            }
            const [left, top, right, bottom] = h.line.reach;
            const area = [h.x + left, h.y + top, right - left, bottom - top];
            let plot = plots.filter((p) => Math.abs(p.area[0] - area[0]) < 1 && Math.abs(p.area[1] - area[1]) < 1)[0];
            if (!plot) {
                plot = { area, points: [], rows: [] };
                plots.push(plot);
            }
            plot.points.push({ x: h.x, y: h.y, color: contrast ? contrast.foreground : h.line.color });
            plot.rows.push(h.row);
            through[h.row] = true;
        }
        for (const h of hits) {
            if (h.prim >= 0 && !h.label) {
                through[h.row] = false;
            }
        }
        const read = (p: number, i: number) => {
            const row = plots[p].rows[i];
            return { row, id: this.interactions.selection.id(row), head: "", lines: tip(row) };
        };
        return { size, plots, read, guide: contrast ? contrast.foreground : ink, through };
    }

    /** The data points' elements: bars, points, rules and labels as drawn, invisible circles at the vertices of lines and areas (drawn on top). */
    private targets(hits: Hit[], drawn: (Shape | null)[], svg: Shape, contrast: Contrast | null): Target[] {
        const marks: Target[] = [];
        const labels: Target[] = [];
        for (const hit of hits) {
            if (hit.prim >= 0) {
                const el = hit.prim < drawn.length ? drawn[hit.prim] : null;
                if (el) {
                    (hit.label ? labels : marks).push({ row: hit.row, el, fade: !!hit.fade });
                }
            } else if (typeof hit.x === "number" && typeof hit.y === "number") {
                const c = new Shape("circle", { cx: hit.x, cy: hit.y, r: HIT_RADIUS, fill: contrast ? contrast.background : "#FFFFFF", "fill-opacity": "0" });
                svg.appendChild(c);
                marks.push({ row: hit.row, el: c, hit: true, fade: !!hit.fade });
            }
        }
        // a row's first mark takes the keyboard focus; labels follow
        return marks.concat(labels);
    }

    /** The categorical data view as the layout reads it (`category` and `facet`: the roles' columns). */
    private data(dataView: DataView | undefined, category: any, facet: any): SpecData {
        const categorical: any = dataView ? dataView.categorical : undefined;
        const cats: Cat[] = category && Array.isArray(category.values) ? category.values.map((v: any) => catOf(v === null || v === undefined ? word(this.locale, "(Blank)") : v)) : [];
        const facets: Cat[] = facet && Array.isArray(facet.values) ? facet.values.map((v: any) => catOf(v === null || v === undefined ? word(this.locale, "(Blank)") : v)) : [];
        const values: (number | null)[][] = [];
        // a measure returning text: its cells' text, which a text mark shows
        const texts: (string | null)[][] = [];
        // another visual's selection highlighting this one: each value column's `highlights`
        const highlights: (number | null)[][] = [];
        const num = (v: any) => (typeof v === "number" && isFinite(v) ? v : null);
        const columns: any[] = categorical && categorical.values ? categorical.values : [];
        for (let k = 0; k < columns.length && k < 16; k++) {
            const col = columns[k] && columns[k].values ? columns[k].values : [];
            values.push(col.map(num));
            texts.push(col.map(textCell));
            const hl = columns[k] && Array.isArray(columns[k].highlights) ? columns[k].highlights : null;
            if (hl) {
                highlights.push(hl.map(num));
            }
        }
        // each value's own format string, for a measure whose format is dynamic
        const formats = columns.slice(0, 16).map((c: any) => (c && Array.isArray(c.objects) && Array.isArray(c.values) ? c.values.map((_: any, i: number) => rowFormat(c, i)) : []));
        const valueFormats = columns.slice(0, 16).map((c: any) => formatOf(c && c.source ? c.source.format : ""));
        const source = category && category.source ? category.source : {};
        const names = columns.slice(0, 16).map((c: any) => (c && c.source && typeof c.source.displayName === "string" ? c.source.displayName : ""));
        const catName = typeof source.displayName === "string" ? source.displayName : "";
        return { cats, values, highlights: highlights.length === values.length ? highlights : [], catFormat: formatOf(source.format), lang: langOf(this.locale), locale: this.locale, catName, names, facets, texts: someTexts(texts), formats: someTexts(formats), valueFormats, facetFormat: formatOf(facet && facet.source ? facet.source.format : "") };
    }

    private element(p: Prim): Shape | null {
        const el = (name: string, attrs: { [k: string]: any }) => new Shape(name, attrs);
        const pts = (l: number[][]) => l.map((q) => `${q[0]},${q[1]}`).join(" ");
        switch (p.t) {
            case "rect":
                return el("rect", { x: p.x, y: p.y, width: Math.max(p.w, 0), height: Math.max(p.h, 0), fill: p.fill, "fill-opacity": p.opacity });
            case "line":
                return el("line", { x1: p.x1, y1: p.y1, x2: p.x2, y2: p.y2, stroke: p.stroke, "stroke-width": p.width });
            case "path":
                return el("polyline", { points: pts(p.points), fill: "none", stroke: p.stroke, "stroke-width": p.width, "stroke-linejoin": "round", "stroke-linecap": "round" });
            case "poly": {
                const g = el("polygon", { points: pts(p.points), fill: p.fill, "fill-opacity": p.opacity });
                if (p.stroke) {
                    g.setAttribute("stroke", p.stroke);
                }
                return g;
            }
            case "icon":
                return iconElement(p);
            case "circle":
                return el("circle", { cx: p.cx, cy: p.cy, r: Math.max(p.r, 0), fill: p.fill, "fill-opacity": p.opacity });
            case "text": {
                const t = el("text", { x: p.x, y: p.y, fill: p.fill, "font-size": p.size, "text-anchor": p.anchor, "dominant-baseline": "central" });
                if (p.rotate) {
                    t.setAttribute("transform", `rotate(${p.rotate} ${p.x} ${p.y})`);
                }
                t.text = String(p.text);
                return t;
            }
            default:
                return null;
        }
    }
}
