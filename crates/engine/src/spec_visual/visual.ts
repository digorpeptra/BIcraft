// The BIcraft Spec visual (docs/formats/spec-visual.md): draws the declarative chart spec stored
// in its `spec.json` format property over the data of its `category`, `values` and `facet` (small
// multiples) roles, as SVG.
// BIcraft writes this file and compiles it with its own TypeScript build (visual.build, no Node);
// the layout is in ./spec.ts, the interactions (tooltips, selection, context menu, keyboard,
// high contrast, landing page) in BIcraft's visual runtime (./runtime, docs/community-visuals.md
// "Runtime"). Only the types of powerbi-visuals-api are used: the host page provides the API at
// run time.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import VisualUpdateOptions = powerbi.extensibility.visual.VisualUpdateOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import DataView = powerbi.DataView;
import { unread, unreadOf } from "./runtime/cuts";
import { Cat, Extra, Hit, MAX_ROWS, Prim, Spec, SpecData, catOf, formatOf, layout, parseText, resolve, someTexts, textCell, textSet } from "./spec";
import { Contrast, contrastOf, contrastPrim } from "./runtime/contrast";
import { Table, boundRoles, rowFormat, tableOf } from "./runtime/data";
import { turnRoot, turned } from "./runtime/direction";
import { formatValue } from "./runtime/format";
import { card, dropdown, group, model, number, textArea, toggle, withLook } from "./runtime/formatting";
import { Interactions, Target } from "./runtime/interactions";
import { clear, landingText, showLanding, showMessage } from "./runtime/landing";
import { LegendScroll } from "./runtime/legend";
import { decorate, freshData, hostTheme, lookSvg, motionAllowed } from "./runtime/paint";
import { categoryIds } from "./runtime/selection";
import { lookOf, valueWeight } from "./runtime/style";
import { TextShown, mergeText, textOf, withText } from "./runtime/textsettings";
import { langOf, word } from "./runtime/strings";
import { tooltipItems, tooltipText } from "./runtime/tooltips";
import { Unchanged } from "./runtime/unchanged";

const SVG = "http://www.w3.org/2000/svg";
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

/** The Y axis card's range and gridlines and the Legend card's position over the spec's own (as `over_spec` in spec_visual.rs). */
function overSpec(spec: Spec, objects: any): void {
    const y = objects && objects.valueAxis ? objects.valueAxis : {};
    const bound = (v: any) => typeof v === "number" && isFinite(v) && Math.abs(v) <= 1e15;
    if (bound(y.start)) {
        spec.y.min = y.start;
    }
    if (bound(y.end)) {
        spec.y.max = y.end;
    }
    if (typeof y.gridlineShow === "boolean") {
        spec.y.grid = y.gridlineShow;
    }
    const place = objects && objects.legend ? objects.legend.position : undefined;
    if (place === "Top" || place === "Bottom") {
        spec.legendBelow = place === "Bottom";
    }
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
    private specText = "";
    /** The look's settings drawn with (the spec's, under the Style card's) and the host theme. */
    private style: any = {};
    private theme: { colors: string[]; background?: string } = { colors: [] };
    /** The text elements as drawn (the format pane's Data labels, X axis, Y axis and Legend cards). */
    private shown: { [part: string]: TextShown } = {};
    /** The left axis's range and gridlines and the legend's place as drawn. */
    private axis: { start: number | null; end: number | null; grid: boolean; below: boolean } = { start: null, end: null, grid: true, below: false };

    constructor(options: VisualConstructorOptions) {
        this.host = (options as any).host;
        this.locale = this.host && typeof this.host.locale === "string" ? this.host.locale : "";
        this.root = document.createElement("div");
        this.root.className = "bicraft-spec";
        options.element.appendChild(this.root);
        this.interactions = new Interactions(this.host, this.root);
        this.legend = new LegendScroll(this.root, this.locale, () => this.draw(Object.assign({}, this.last, { type: 0 })));
    }

    public update(options: VisualUpdateOptions): void {
        this.unchanged.update(options, this.host, () => this.draw(options), () => this.interactions.refresh());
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
        clear(this.root);
        const own = objects && objects.style && typeof objects.style === "object" ? objects.style : {};
        let rtl = turned(own.direction, this.locale);
        turnRoot(this.root, rtl);
        const w = options.viewport ? options.viewport.width : 0;
        const h = options.viewport ? options.viewport.height : 0;
        if (boundRoles(dataView).length === 0) {
            const roles = [word(this.locale, "Category"), word(this.locale, "Values")];
            showLanding(this.root, "BIcraft Spec", landingText(this.locale, roles));
            return;
        }
        if (text.trim() === "") {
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
            this.axis = { start: spec.y.min, end: spec.y.max, grid: spec.y.grid, below: spec.legendBelow };
            // the text cards' settings over the spec's own `text`
            spec.text = mergeText(spec.text, textOf(objects));
            this.style = spec.style;
            const theme = hostTheme(this.host);
            this.theme = theme;
            const look = lookOf(spec.style, theme);
            motion = look.motion;
            const data = this.data(dataView, category, facet);
            this.shown = this.textShown(spec, data, look);
            data.legendFirst = this.legend.first;
            data.unread = unread({ rows: data.cats, unread: unreadOf(dataView) }, MAX_ROWS);
            prims = layout(spec, data, w, h, hits, theme, extra);
        } catch (e) {
            showMessage(this.root, word(this.locale, "The spec cannot be drawn: {0}", faultText(this.locale, e)));
            return;
        }
        const svg = document.createElementNS(SVG, "svg");
        svg.setAttribute("width", String(w));
        svg.setAttribute("height", String(h));
        lookSvg(svg, freshData(options) && motionAllowed(motion, contrast !== null), rtl);
        const drawn: (Element | null)[] = [];
        for (const p of prims.slice(0, MAX_PRIMS)) {
            const q = contrast ? contrastPrim(p, contrast) : p;
            const el = decorate(svg, q, this.element(q));
            drawn.push(el);
            if (el) {
                svg.appendChild(el);
            }
        }
        const targets = this.targets(hits, drawn, svg, contrast);
        svg.setAttribute("aria-label", this.interactions.summary("BIcraft Spec", table.rows));
        this.root.appendChild(svg);
        this.interactions.wire({
            container: svg,
            targets,
            ids: facet ? rowIds(this.host, category, facet, table.rows) : categoryIds(this.host, category, table.rows),
            tooltip: (row) => tooltipItems(table, row, this.locale).concat(facetTip(row)),
            label: (row) => tooltipText(tooltipItems(table, row, this.locale).concat(facetTip(row))),
            contrast,
            rtl,
        });
        this.legend.show(svg, extra.legend, contrast ? contrast.foreground : undefined);
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        // the reset button would erase the spec: the card has none
        const name = word(this.locale, "Spec");
        const json = word(this.locale, "Spec (JSON)");
        const spec = card("spec", name, [group("spec_group", name, [textArea("spec", "json", json, this.specText)])], false);
        const L = (text: string) => word(this.locale, text);
        const a = this.axis;
        const axis = card("valueAxis", L("Y axis"), [
            group("valueAxis_range", L("Range"), [
                number("valueAxis", "start", L("Start"), a.start === null ? (undefined as any) : a.start),
                number("valueAxis", "end", L("End"), a.end === null ? (undefined as any) : a.end),
                toggle("valueAxis", "gridlineShow", L("Gridlines"), a.grid),
            ]),
        ]);
        const places = [{ value: "Top", displayName: L("Top") }, { value: "Bottom", displayName: L("Bottom") }];
        const legend = card("legend", L("Legend"), [group("legend_place", L("Position"), [dropdown("legend", "position", L("Position"), a.below ? "Bottom" : "Top", places)])]);
        const cards = withText([spec, axis, legend], this.locale, this.shown);
        return model(withLook(cards, this.locale, lookOf(this.style, this.theme), this.style.palette, this.style.direction)) as any;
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

    /** The data points' elements: bars, points, rules and labels as drawn, invisible circles at the vertices of lines and areas (drawn on top). */
    private targets(hits: Hit[], drawn: (Element | null)[], svg: Element, contrast: Contrast | null): Target[] {
        const marks: Target[] = [];
        const labels: Target[] = [];
        for (const hit of hits) {
            if (hit.prim >= 0) {
                const el = hit.prim < drawn.length ? drawn[hit.prim] : null;
                if (el) {
                    (hit.label ? labels : marks).push({ row: hit.row, el, fade: !!hit.fade });
                }
            } else if (typeof hit.x === "number" && typeof hit.y === "number") {
                const c = document.createElementNS(SVG, "circle");
                c.setAttribute("cx", String(hit.x));
                c.setAttribute("cy", String(hit.y));
                c.setAttribute("r", String(HIT_RADIUS));
                c.setAttribute("fill", contrast ? contrast.background : "#FFFFFF");
                c.setAttribute("fill-opacity", "0");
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
        const source = category && category.source ? category.source : {};
        const names = columns.slice(0, 16).map((c: any) => (c && c.source && typeof c.source.displayName === "string" ? c.source.displayName : ""));
        const catName = typeof source.displayName === "string" ? source.displayName : "";
        return { cats, values, highlights: highlights.length === values.length ? highlights : [], catFormat: formatOf(source.format), lang: langOf(this.locale), locale: this.locale, catName, names, facets, texts: someTexts(texts), formats: someTexts(formats) };
    }

    private element(p: Prim): Element | null {
        const el = (name: string, attrs: { [k: string]: any }) => {
            const e = document.createElementNS(SVG, name);
            for (const k of Object.keys(attrs)) {
                e.setAttribute(k, String(attrs[k]));
            }
            return e;
        };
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
            case "circle":
                return el("circle", { cx: p.cx, cy: p.cy, r: Math.max(p.r, 0), fill: p.fill, "fill-opacity": p.opacity });
            case "text": {
                const t = el("text", { x: p.x, y: p.y, fill: p.fill, "font-size": p.size, "text-anchor": p.anchor, "dominant-baseline": "central" });
                if (p.rotate) {
                    t.setAttribute("transform", `rotate(${p.rotate} ${p.x} ${p.y})`);
                }
                t.textContent = p.text;
                return t;
            }
            default:
                return null;
        }
    }
}
