// BIcraft Waterfall+ (docs/formats/chart-pack.md "Waterfall+"): the `IVisual` class. The roles
// category, group, subtotal, target and values (up to eight measures); ./waterfall lays out the
// steps, subtotals, total and target. A step selects its row; with several measures, its measure
// (`withMeasure`), and broken down by category, its row and its measure. Subtotals, the total and
// the target show their tooltip.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, lineOptions, lineStyleItems, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, optNum } from "./kit";
import { Look, minimal, mix } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { MAX_MEASURES, MAX_ROWS, fmtNum, layoutWaterfall, pctText, signed } from "./waterfall";
import { objectValue } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Slice, card, color, colorRule, group, number, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { pick } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const VALUE = { en: "Value", fr: "Valeur" };
const STEP = { en: "Step", fr: "Étape" };
const RUNNING = { en: "Running total", fr: "Cumul" };
const CHANGE = { en: "Change", fr: "Variation" };
const SUBTOTAL = { en: "Subtotal", fr: "Sous-total" };
const TARGET = { en: "Target", fr: "Cible" };
const VARIANCE = { en: "Variance", fr: "Écart" };
const ORIENTATIONS = [
    { value: "vertical", en: "Vertical", fr: "Vertical" },
    { value: "horizontal", en: "Horizontal", fr: "Horizontal" },
];
const COLOR_BY = [
    { value: "sign", en: "By sign", fr: "Par signe" },
    { value: "category", en: "By category", fr: "Par catégorie" },
    { value: "rule", en: "By rule", fr: "Par règle" },
];
const LABELS = [
    { value: "value", en: "Value", fr: "Valeur" },
    { value: "percent", en: "Percent", fr: "Pourcentage" },
    { value: "both", en: "Value and percent", fr: "Valeur et pourcentage" },
    { value: "none", en: "None", fr: "Aucune" },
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

/** An enumeration property's value when it is one of `items`, else the first. */
function choice(dv: any, object: string, property: string, items: { value: string }[]): string {
    const v = objectValue(dv, object, property, items[0].value);
    return items.some((i) => i.value === v) ? v : items[0].value;
}

function hasRole(c: any, role: string): boolean {
    return !!(c && c.source && c.source.roles && c.source.roles[role]);
}

/** Every value column of `role`, in the data view's order (at most MAX_MEASURES). */
function roleColumns(dv: any, role: string): RoleColumn[] {
    const vals: any[] = dv && dv.categorical && dv.categorical.values && typeof dv.categorical.values.length === "number" ? dv.categorical.values : [];
    const out: RoleColumn[] = [];
    for (let k = 0; k < vals.length && k < 64 && out.length < MAX_MEASURES; k++) {
        const c = vals[k];
        if (hasRole(c, role)) {
            const src = c.source || {};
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
 * A step's identity with several measures: the categories of its row (a step broken down by
 * category, `row` >= 0) and its measure, by the measure column's query name.
 */
function measureId(host: any, cols: (RoleColumn | null)[], row: number, m: RoleColumn | undefined): any {
    const src = m && m.source ? m.source.source : null;
    const q = src && typeof src.queryName === "string" ? src.queryName : "";
    if (!host || typeof host.createSelectionIdBuilder !== "function" || q === "") {
        return undefined;
    }
    try {
        let b = host.createSelectionIdBuilder();
        if (typeof b.withMeasure !== "function") {
            return undefined;
        }
        for (const c of row >= 0 ? cols : []) {
            if (c) {
                b = b.withCategory(c.source, row);
            }
        }
        return b.withMeasure(q).createSelectionId();
    } catch (e) {
        return undefined;
    }
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private measures: RoleColumn[] = [];
    private tips: RoleColumn[] = [];

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-waterfall");
    }

    protected title(): string {
        return "BIcraft Waterfall+";
    }

    protected required() {
        return [{ role: "values", en: "Values", fr: "Valeurs" }];
    }

    protected input(dv: any): any {
        this.measures = roleColumns(dv, "values");
        this.tips = tooltipColumns(dv);
        this.cols = [roleColumn(dv, "category"), roleColumn(dv, "group"), roleColumn(dv, "subtotal"), roleColumn(dv, "target")];
        const all = this.cols.concat(this.measures);
        const input: any = {
            rows: rowsOf(all),
            formats: formatsOf(all),
            // the colours a measure sets row by row (the format pane's fx)
            fills: fillsOfView(dv, MAX_ROWS),
            names: this.measures.map((m) => m.name),
            // the category axis title
            categoryName: this.cols[0] ? this.cols[0].name : "",
            options: Object.assign(lineOptions(dv), {
                orientation: choice(dv, "waterfall", "orientation", ORIENTATIONS),
                showTotal: objectValue(dv, "waterfall", "showTotal", true),
                subtotalEvery: objectValue(dv, "waterfall", "subtotalEvery", 0),
                showConnectors: objectValue(dv, "waterfall", "connectors", true),
                breakdown: objectValue(dv, "waterfall", "breakdown", false),
                colorBy: choice(dv, "colors", "colorBy", COLOR_BY),
                increaseFill: objectValue(dv, "colors", "increase", ""),
                decreaseFill: objectValue(dv, "colors", "decrease", ""),
                totalFill: objectValue(dv, "colors", "total", ""),
                ruleValue: objectValue(dv, "colors", "ruleValue", 0),
                ruleAbove: objectValue(dv, "colors", "ruleAbove", ""),
                ruleBelow: objectValue(dv, "colors", "ruleBelow", ""),
                labelMode: choice(dv, "labels", "mode", LABELS),
                fontSize: objectValue(dv, "labels", "fontSize", NaN),
                labelBackground: objectValue(dv, "labels", "enableBackground", false),
                labelBackgroundColor: objectValue(dv, "labels", "backgroundColor", ""),
                labelBackgroundTransparency: objectValue(dv, "labels", "backgroundTransparency", 0),
                yStart: objectValue(dv, "valueAxis", "start", NaN),
                yEnd: objectValue(dv, "valueAxis", "end", NaN),
                targetFill: objectValue(dv, "target", "fill", ""),
                targetWidth: objectValue(dv, "target", "width", NaN),
                targetStyle: objectValue(dv, "target", "style", "solid"),
                varianceColor: objectValue(dv, "target", "varianceColor", ""),
                subtotalFill: objectValue(dv, "colors", "subtotal", ""),
                connectorColor: objectValue(dv, "waterfall", "connectorColor", ""),
                barWidth: objectValue(dv, "waterfall", "barWidth", NaN),
            }),
        };
        // another visual's selection highlighting this one: each row's highlighted parts of the measures
        const lit = this.measures.some((m) => m.source && Array.isArray(m.source.highlights));
        if (lit) {
            const n = input.rows.length;
            const hl: any[] = [];
            for (let i = 0; i < n; i++) {
                hl.push(this.measures.map((m) => (m.source && Array.isArray(m.source.highlights) ? cellOf(m.source.highlights[i]) : null)));
            }
            input.highlights = hl;
        }
        return input;
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutWaterfall(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        const [category, groupCol, subtotal, target] = this.cols;
        const m = typeof hit.measure === "number" && hit.measure < this.measures.length ? this.measures[hit.measure] : this.measures[0];
        const f = m ? m.format : "";
        // without a format string, as the labels write numbers (`1 490` in French; the runtime's
        // general format wrote `1490` in Desktop 2.160.1151.0, 2026-12-02)
        const lang = this.locale.toLowerCase().startsWith("fr") ? "fr" : "en";
        const value = (v: number) => (f.trim() === "" && isFinite(v) ? fmtNum(v, "", lang) : formatValue(v, f, this.locale));
        const name = m && m.name !== "" ? m.name : pick(this.locale, VALUE);
        let tip: TooltipItem[] = [];
        if (hit.kind === "step") {
            if (hit.row >= 0) {
                tip = tip.concat(tipLine(category, hit.row, this.locale), tipLine(groupCol, hit.row, this.locale));
            } else {
                tip.push({ displayName: pick(this.locale, STEP), value: String(hit.label) });
            }
            tip.push({ displayName: name, value: signed(hit.value, value(hit.value)) });
            tip.push({ displayName: pick(this.locale, RUNNING), value: value(hit.end) });
            if (hit.start !== 0) {
                tip.push({ displayName: pick(this.locale, CHANGE), value: pctText(hit.value / Math.abs(hit.start), this.locale) });
            }
            if (hit.row >= 0) {
                tip = tip.concat(tooltipLines(this.tips, hit.row, this.locale));
            }
        } else if (hit.kind === "sub" || hit.kind === "total") {
            tip.push({ displayName: hit.kind === "total" ? "Total" : pick(this.locale, SUBTOTAL), value: String(hit.label) });
            const first = this.measures[0];
            tip.push({ displayName: first && first.name !== "" ? first.name : pick(this.locale, VALUE), value: value(hit.value) });
        } else {
            const t = typeof hit.target === "number" ? hit.target : hit.value;
            const diff = hit.total - t;
            let s = signed(diff, value(diff));
            if (t !== 0) {
                s += " (" + pctText(diff / Math.abs(t), this.locale) + ")";
            }
            tip.push({ displayName: pick(this.locale, TARGET), value: value(t) });
            tip.push({ displayName: "Total", value: value(hit.total) });
            tip.push({ displayName: pick(this.locale, VARIANCE), value: s });
        }
        const keys = [category, groupCol, subtotal];
        let id: any = undefined;
        if (hit.kind === "step" && this.measures.length > 1) {
            id = measureId(this.host, keys, hit.row, m);
        } else if (hit.row >= 0) {
            id = idOf(this.host, keys, hit.row);
        }
        return { id, tip };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label, o.labelMode !== "none"),
            x: this.shownText(text, "x", k.tick, k.text, true),
            y: this.shownText(text, "y", k.tick, k.text, true),
            // the axis titles: hidden until their Title switch is on
            xTitle: this.shownText(text, "xTitle", k.tick, k.text, false, false),
            yTitle: this.shownText(text, "yTitle", k.tick, k.text, false, false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const fr = this.locale.toLowerCase().startsWith("fr");
        const items = (l: { value: string; en: string; fr: string }[]) => l.map((c) => ({ value: c.value, displayName: fr ? c.fr : c.en }));
        const waterfall = card("waterfall", fr ? "Cascade" : "Waterfall", [
            group("waterfall_group", fr ? "Cascade" : "Waterfall", [
                dropdown("waterfall", "orientation", "Orientation", choice(dv, "waterfall", "orientation", ORIENTATIONS), items(ORIENTATIONS)),
                toggle("waterfall", "showTotal", fr ? "Afficher le total" : "Show the total", objectValue(dv, "waterfall", "showTotal", true)),
                number("waterfall", "subtotalEvery", fr ? "Sous-total toutes les N étapes (0 : aucun)" : "Subtotal every N steps (0: none)", objectValue(dv, "waterfall", "subtotalEvery", 0), 0, 100),
                toggle("waterfall", "connectors", fr ? "Connecteurs" : "Connectors", objectValue(dv, "waterfall", "connectors", true)),
                toggle("waterfall", "breakdown", fr ? "Détailler chaque mesure par catégorie" : "Break each measure down by category", objectValue(dv, "waterfall", "breakdown", false)),
                color("waterfall", "connectorColor", fr ? "Couleur des connecteurs" : "Connector color", objectValue(dv, "waterfall", "connectorColor", this.look().axis)),
                number("waterfall", "barWidth", fr ? "Largeur des barres (% de l'emplacement)" : "Bar width (% of the slot)", objectValue(dv, "waterfall", "barWidth", minimal(this.look()) ? 60 : 68), 10, 100),
            ]),
        ]);
        const colors = card("colors", fr ? "Couleurs" : "Colors", [
            group("colors_group", fr ? "Couleurs" : "Colors", [
                dropdown("colors", "colorBy", fr ? "Couleur selon" : "Color by", choice(dv, "colors", "colorBy", COLOR_BY), items(COLOR_BY)),
                colorRule("colors", "increase", fr ? "Hausse" : "Increase", objectValue(dv, "colors", "increase", "#1F9D55")),
                colorRule("colors", "decrease", fr ? "Baisse" : "Decrease", objectValue(dv, "colors", "decrease", "#D64545")),
                color("colors", "total", "Total", objectValue(dv, "colors", "total", this.look().palette[0] || "#4A5BE8")),
                color("colors", "subtotal", fr ? "Sous-total" : "Subtotal", objectValue(dv, "colors", "subtotal", mix(objectValue(dv, "colors", "total", this.look().palette[0] || "#4A5BE8"), "#FFFFFF", 0.35))),
                number("colors", "ruleValue", fr ? "Seuil de la règle" : "Rule threshold", objectValue(dv, "colors", "ruleValue", 0)),
                color("colors", "ruleAbove", fr ? "Au seuil ou au-dessus" : "At or above the threshold", objectValue(dv, "colors", "ruleAbove", "#1C8FCC")),
                color("colors", "ruleBelow", fr ? "Sous le seuil" : "Below the threshold", objectValue(dv, "colors", "ruleBelow", "#BF8700")),
            ]),
        ]);
        const labels = card("labels", fr ? "Étiquettes" : "Labels", [
            group("labels_group", fr ? "Étiquettes" : "Labels", [
                dropdown("labels", "mode", fr ? "Afficher" : "Show", choice(dv, "labels", "mode", LABELS), items(LABELS)),
                number("labels", "fontSize", fr ? "Taille du texte" : "Text size", objectValue(dv, "labels", "fontSize", this.look().value), 8, 20),
                toggle("labels", "enableBackground", fr ? "Arrière-plan" : "Background", objectValue(dv, "labels", "enableBackground", false)),
                color("labels", "backgroundColor", fr ? "Couleur d'arrière-plan" : "Background color", objectValue(dv, "labels", "backgroundColor", "#FFFFFF")),
                number("labels", "backgroundTransparency", fr ? "Transparence de l'arrière-plan (%)" : "Background transparency (%)", objectValue(dv, "labels", "backgroundTransparency", 0), 0, 100),
            ]),
        ]);
        const target = card("target", fr ? "Cible" : "Target", [
            group("target_group", fr ? "Cible" : "Target", [
                color("target", "fill", fr ? "Couleur de la cible" : "Target color", objectValue(dv, "target", "fill", this.look().label)),
                number("target", "width", fr ? "Épaisseur de la cible" : "Target width", objectValue(dv, "target", "width", minimal(this.look()) ? 2 : 3), 1, 10),
                dropdown("target", "style", fr ? "Style de la cible" : "Target style", choice(dv, "target", "style", lineStyleItems(fr)), lineStyleItems(fr)),
                color("target", "varianceColor", fr ? "Couleur du texte de l'écart" : "Variance text color", objectValue(dv, "target", "varianceColor", this.look().label)),
            ]),
        ]);
        const valueAxis = card("valueAxis", fr ? "Axe Y" : "Y axis", [
            group("valueAxis_range", fr ? "Plage" : "Range", this.rangeRows("valueAxis")),
            group("valueAxis_grid", fr ? "Quadrillage" : "Gridlines", this.gridRows()),
        ]);
        return this.pane([waterfall, colors, labels, target, valueAxis], [this.plotAreaCard(), this.outlineCard()]) as any;
    }
}

