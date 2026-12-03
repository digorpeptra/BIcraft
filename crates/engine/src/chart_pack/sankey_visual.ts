// BIcraft Sankey (docs/formats/chart-pack.md "Sankey"): the `IVisual` class. The roles source,
// destination, weight and steps (the nodes between, up to four fields); ./sankey lays out the
// nodes in columns and the links as ribbons. A link selects the rows whose path runs through it;
// a node selects every row it is in.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, formatsOf, idOf, roleColumn, rowsOf } from "./base";
import { Hit, Out, cellText, optNum } from "./kit";
import { TextShown } from "./runtime/textsettings";
import { FIXED_LINK, MAX_NAMED_COLORS, MAX_ROWS, MAX_STEPS, NODE_COLORS, layoutSankey, namedColors, pathLinks, pathOf } from "./sankey";
import { objectValue } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Slice, card, color, group, number, toggle } from "./runtime/formatting";
import { Look, color as colorOf } from "./runtime/style";
import { pick } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const SOURCE = { en: "Source", fr: "Source" };
const DESTINATION = { en: "Destination", fr: "Destination" };
const WEIGHT = { en: "Weight", fr: "Poids" };
const NODE = { en: "Node", fr: "Nœud" };
const INFLOW = { en: "Incoming", fr: "Entrant" };
const OUTFLOW = { en: "Outgoing", fr: "Sortant" };
/** The link colour choices (`links.colorBy`). */
const COLOR_BY = [
    { value: "source", en: "Source", fr: "Source" },
    { value: "destination", en: "Destination", fr: "Destination" },
    { value: "fixed", en: "One color", fr: "Une couleur" },
];

/** A drop-down of fixed items for an `enumeration` property (the API's `ItemDropdown`). */
function dropdown(objectName: string, propertyName: string, displayName: string, value: string, items: { value: string; displayName: string }[]): Slice {
    let current = items[0];
    for (const it of items) {
        if (it.value === value) {
            current = it;
        }
    }
    return {
        uid: `${objectName}_${propertyName}`,
        displayName,
        control: { type: "Dropdown", properties: { descriptor: { objectName, propertyName }, value: current, items } },
    };
}

/** The category columns of the `steps` role, in the data view's order (at most MAX_STEPS). */
function stepColumns(dv: any): RoleColumn[] {
    const cats: any[] = dv && dv.categorical && Array.isArray(dv.categorical.categories) ? dv.categorical.categories : [];
    const out: RoleColumn[] = [];
    for (const c of cats) {
        if (out.length < MAX_STEPS && c && c.source && c.source.roles && c.source.roles.steps) {
            const src = c.source;
            out.push({
                name: typeof src.displayName === "string" ? src.displayName : "",
                format: typeof src.format === "string" ? src.format : "",
                values: Array.isArray(c.values) ? c.values.slice(0, MAX_ROWS) : [],
                source: c,
            });
        }
    }
    return out;
}

/**
 * The `colors` property of a node's own colour by its place `k` in a row (source, destination,
 * weight, step…): saved with the row's identity as its selector, it colours the node at that place.
 */
function fillOf(k: number): string {
    return k === 0 ? "sourceFill" : k === 1 ? "destinationFill" : "step" + (k - 2) + "Fill";
}

/** The `colors` object Power BI gives row `r` (on any of the row's category columns). */
function rowColors(cols: (RoleColumn | null)[], r: number): any {
    for (const c of cols) {
        const objs: any[] = c && c.source && Array.isArray(c.source.objects) ? c.source.objects : [];
        const o = objs[r];
        if (o && o.colors && typeof o.colors === "object") {
            return o.colors;
        }
    }
    return null;
}

function colorBy(dv: any): string {
    const v = objectValue(dv, "links", "colorBy", "source");
    return v === "destination" || v === "fixed" ? v : "source";
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private rows: any[][] = [];
    /** The drawn nodes (their texts and labels) by their order seen, for the format pane's node colours. */
    private drawn: { name: string; label: string }[] = [];
    /** Each node's first cell (its row and its place in the row), for its selection id. */
    private firstCell: { [name: string]: { r: number; k: number } } = Object.create(null);

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-sankey");
    }

    protected measureRole(): string | null {
        return "weight";
    }

    protected title(): string {
        return "BIcraft Sankey";
    }

    protected required() {
        return [
            { role: "source", en: SOURCE.en, fr: SOURCE.fr },
            { role: "destination", en: DESTINATION.en, fr: DESTINATION.fr },
            { role: "weight", en: WEIGHT.en, fr: WEIGHT.fr },
        ];
    }

    protected input(dv: any): any {
        // the steps' cells after the weight (the layout's input: source, destination, weight, step…)
        this.cols = [roleColumn(dv, "source"), roleColumn(dv, "destination"), roleColumn(dv, "weight")];
        for (const c of stepColumns(dv)) {
            this.cols.push(c);
        }
        this.rows = rowsOf(this.cols);
        // each node's first cell, and each node's own colour: the `colors` property of its place
        // in a row that Power BI gives that row (saved with the row's identity as its selector)
        const nodeColors: any[] = [];
        this.firstCell = Object.create(null);
        for (let r = 0; r < this.rows.length && r < MAX_ROWS; r++) {
            const colors = rowColors(this.cols, r);
            for (const p of pathOf(this.rows[r] || [])) {
                if (!(p.text in this.firstCell)) {
                    this.firstCell[p.text] = { r, k: p.cell };
                }
                const f = colors ? colors[fillOf(p.cell)] : undefined;
                const fill = f && f.solid ? f.solid.color : undefined;
                if (typeof fill === "string" && nodeColors.length < MAX_NAMED_COLORS) {
                    nodeColors.push([this.rows[r][p.cell], fill]);
                }
            }
        }
        const options: any = {
            nodeWidth: objectValue(dv, "nodes", "width", 12),
            nodePadding: objectValue(dv, "nodes", "padding", 10),
            linkColor: colorBy(dv),
            linkFill: objectValue(dv, "links", "fill", FIXED_LINK),
            linkOpacity: objectValue(dv, "links", "opacity", 40),
            showLabels: objectValue(dv, "labels", "show", true),
            // unset: the look's text size, as report.render draws it
            fontSize: objectValue(dv, "labels", "fontSize", NaN),
        };
        // no colour set: the nodes take the look's palette
        for (let i = 1; i <= NODE_COLORS; i++) {
            options["nodeColor" + i] = objectValue(dv, "colors", "node" + i, "");
        }
        if (nodeColors.length > 0) {
            options.nodeColors = nodeColors;
        }
        return { rows: this.rows, formats: formatsOf(this.cols), options };
    }

    protected layout(input: any, w: number, h: number): Out {
        const out = layoutSankey(input, w, h);
        this.drawn = [];
        for (const hit of out.hits) {
            if (typeof hit.node === "number") {
                this.drawn[hit.node] = { name: cellText(hit.name), label: String(hit.label) };
            }
        }
        return out;
    }

    /** The rows that pass `keep`. */
    private rowsWhere(keep: (row: any[]) => boolean): number[] {
        const out: number[] = [];
        for (let r = 0; r < this.rows.length && r < MAX_ROWS; r++) {
            const row = this.rows[r];
            if (row && keep(row)) {
                out.push(r);
            }
        }
        return out;
    }

    protected point(hit: Hit): Point | null {
        const [source, destination, weight] = this.cols;
        const name = (c: RoleColumn | null, text: { en: string; fr: string }) => (c && c.name !== "" ? c.name : pick(this.locale, text));
        const value = (v: any) => formatValue(v, weight ? weight.format : "", this.locale);
        let rows: number[];
        let tip: TooltipItem[];
        if (typeof hit.link === "number") {
            // the rows whose path runs through the link (through their steps)
            rows = this.rowsWhere((row) => pathLinks(row, cellText(hit.source), cellText(hit.target)));
            tip = [
                { displayName: name(source, SOURCE), value: String(hit.sourceLabel) },
                { displayName: name(destination, DESTINATION), value: String(hit.targetLabel) },
                { displayName: name(weight, WEIGHT), value: value(hit.value) },
            ];
        } else {
            const nodeName = cellText(hit.name);
            rows = this.rowsWhere((row) => pathOf(row).some((p) => p.text === nodeName));
            tip = [{ displayName: pick(this.locale, NODE), value: String(hit.label) }];
            if (hit.inflow > 0) {
                tip.push({ displayName: pick(this.locale, INFLOW), value: value(hit.inflow) });
            }
            if (hit.outflow > 0) {
                tip.push({ displayName: pick(this.locale, OUTFLOW), value: value(hit.outflow) });
            }
        }
        // the host gives one identity per row (source and destination), so a link or a node is
        // all its rows
        const idCols = [source, destination].concat(this.cols.slice(3));
        const ids = rows.map((r) => idOf(this.host, idCols, r)).filter((id) => id !== undefined);
        const id = ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids;
        return { id, tip };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 20, 11 + k.value - 10), k.label, o.showLabels !== false, false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const fr = this.locale.toLowerCase().startsWith("fr");
        const nodes = card("nodes", fr ? "Nœuds" : "Nodes", [
            group("nodes_group", fr ? "Nœuds" : "Nodes", [
                number("nodes", "width", fr ? "Largeur" : "Width", objectValue(dv, "nodes", "width", 12), 2, 60),
                number("nodes", "padding", fr ? "Espacement" : "Spacing", objectValue(dv, "nodes", "padding", 10), 0, 60),
            ]),
        ]);
        const items = COLOR_BY.map((c) => ({ value: c.value, displayName: fr ? c.fr : c.en }));
        const links = card("links", fr ? "Liens" : "Links", [
            group("links_group", fr ? "Liens" : "Links", [
                dropdown("links", "colorBy", fr ? "Couleur selon" : "Color by", colorBy(dv), items),
                color("links", "fill", fr ? "Couleur" : "Color", objectValue(dv, "links", "fill", FIXED_LINK)),
                number("links", "opacity", fr ? "Opacité (%)" : "Opacity (%)", objectValue(dv, "links", "opacity", 40), 5, 100),
            ]),
        ]);
        const labels = card("labels", fr ? "Étiquettes" : "Labels", [
            group("labels_group", fr ? "Étiquettes" : "Labels", [
                toggle("labels", "show", fr ? "Afficher" : "Show", objectValue(dv, "labels", "show", true)),
                number("labels", "fontSize", fr ? "Taille du texte" : "Text size", objectValue(dv, "labels", "fontSize", 11 + this.look().value - 10), 8, 20),
            ]),
        ]);
        // a swatch per drawn node, named after it, saved with the identity of the node's first row
        // as its selector under the property of the node's place in that row; its colour as drawn:
        // its own, else its colour by place (the first twelve, from earlier versions), else the look's
        const k = this.look();
        const input = this.input(dv);
        const named = namedColors((input && input.options) || {});
        const swatches: Slice[] = [];
        for (let i = 0; i < this.drawn.length; i++) {
            const n = this.drawn[i];
            const at = n ? this.firstCell[n.name] : undefined;
            // the category columns come in one select, so each carries the row's identity: built from
            // one, the selector names the row once. Built from every column, it held the identity
            // once per column, and Power BI Desktop 2.160.1151.0 saved it so but gave the row no
            // colour back (2026-12-02)
            const id = at ? idOf(this.host, [this.cols[0]], at.r) : undefined;
            if (!n || !id || typeof id.getSelector !== "function") {
                continue;
            }
            const byPlace = i < NODE_COLORS ? objectValue(dv, "colors", "node" + (i + 1), colorOf(k, i)) : colorOf(k, i);
            const swatch = color("colors", fillOf(at ? at.k : 0), n.label, n.name in named ? named[n.name] : byPlace);
            swatch.uid = "colors_fill_" + i;
            swatch.control.properties.descriptor.selector = id.getSelector();
            swatches.push(swatch);
        }
        const colors = card("colors", fr ? "Couleurs des nœuds" : "Node colors", [group("colors_group", fr ? "Couleurs des nœuds" : "Node colors", swatches)]);
        // the reset button clears the colours by place too
        for (let i = 1; i <= NODE_COLORS; i++) {
            colors.revertToDefaultDescriptors.push({ objectName: "colors", propertyName: "node" + i });
        }
        return this.pane([nodes, colors, links, labels]) as any;
    }
}
