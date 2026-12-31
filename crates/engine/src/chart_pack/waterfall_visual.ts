// BIcraft Waterfall+ (docs/formats/waterfall-gauge.md "Waterfall+"): the `IVisual` class. The roles
// category, group, subtotal, target and values (up to eight measures); ./waterfall lays out the
// steps, subtotals, total and target. A step selects its row; with several measures, its measure
// (`withMeasure`), and broken down by category, its row and its measure. Subtotals, the total and
// the target show their tooltip.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, ownFormatsOf, lineOptions, lineStyleItems, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, optNum, linkInk } from "./kit";
import { Look, bold, color as colorOf, minimal, mix, seen, targetWidth } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { DECREASE, INCREASE, MAX_MEASURES, fmtNum, layoutWaterfall, pctText, signed } from "./waterfall";
import { objectValue, rowFormat } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Slice, card, color, colorMeasure, colorRule, group, number, toggle } from "./runtime/formatting";
import { MAX_ROWS } from "./runtime/cuts";
import { fillsOfView } from "./runtime/fills";
import { langOf, word } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const VALUE = "Value";
const STEP = "Step";
const RUNNING = "Running total";
const CHANGE = "Change";
const SUBTOTAL = "Subtotal";
const TARGET = "Target";
const VARIANCE = "Variance";
const ORIENTATIONS = [
    { value: "auto", name: "Automatic" },
    { value: "vertical", name: "Vertical" },
    { value: "horizontal", name: "Horizontal" },
    { value: "statement", name: "Income statement" },
];
const COLOR_BY = [
    { value: "sign", name: "By sign" },
    { value: "category", name: "By category" },
    { value: "rule", name: "By rule" },
];
const LABELS = [
    { value: "value", name: "Value" },
    { value: "percent", name: "Percent" },
    { value: "both", name: "Value and percent" },
    { value: "none", name: "None" },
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
        return [{ role: "values", label: "Values" }];
    }

    protected input(dv: any): any {
        this.measures = roleColumns(dv, "values");
        this.tips = tooltipColumns(dv);
        this.cols = [roleColumn(dv, "category"), roleColumn(dv, "group"), roleColumn(dv, "subtotal"), roleColumn(dv, "target")];
        const all = this.cols.concat(this.measures);
        const input: any = {
            rows: rowsOf(all),
            formats: formatsOf(all),
            own: ownFormatsOf(all),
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
                legendPosition: objectValue(dv, "legend", "position", "Top"),
                legendAlign: objectValue(dv, "legend", "align", ""),
                legendTitleShow: objectValue(dv, "legend", "showTitle", false),
                legendTitle: objectValue(dv, "legend", "titleText", ""),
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
        const lang = langOf(this.locale);
        const value = (v: number) => (f.trim() === "" && isFinite(v) ? fmtNum(v, "", lang) : formatValue(v, f, this.locale));
        const name = m && m.name !== "" ? m.name : word(this.locale, VALUE);
        let tip: TooltipItem[] = [];
        if (hit.kind === "step") {
            if (hit.row >= 0) {
                tip = tip.concat(tipLine(category, hit.row, this.locale), tipLine(groupCol, hit.row, this.locale));
            } else {
                tip.push({ displayName: word(this.locale, STEP), value: String(hit.label) });
            }
            // the step's own format, when its measure's is dynamic
            const own = m && hit.row >= 0 ? rowFormat(m.source, hit.row) : null;
            tip.push({ displayName: name, value: signed(hit.value, own !== null ? formatValue(hit.value, own, this.locale) : value(hit.value)) });
            tip.push({ displayName: word(this.locale, RUNNING), value: value(hit.end) });
            if (hit.start !== 0) {
                tip.push({ displayName: word(this.locale, CHANGE), value: pctText(hit.value / Math.abs(hit.start), this.locale) });
            }
            if (hit.row >= 0) {
                tip = tip.concat(tooltipLines(this.tips, hit.row, this.locale));
            }
        } else if (hit.kind === "sub" || hit.kind === "total") {
            tip.push({ displayName: hit.kind === "total" ? word(this.locale, "Total") : word(this.locale, SUBTOTAL), value: String(hit.label) });
            const first = this.measures[0];
            tip.push({ displayName: first && first.name !== "" ? first.name : word(this.locale, VALUE), value: value(hit.value) });
        } else {
            const t = typeof hit.target === "number" ? hit.target : hit.value;
            const diff = hit.total - t;
            let s = signed(diff, value(diff));
            if (t !== 0) {
                s += " (" + pctText(diff / Math.abs(t), this.locale) + ")";
            }
            tip.push({ displayName: word(this.locale, TARGET), value: value(t) });
            tip.push({ displayName: word(this.locale, "Total"), value: value(hit.total) });
            tip.push({ displayName: word(this.locale, VARIANCE), value: s });
        }
        const keys = [category, groupCol, subtotal];
        let id: any = undefined;
        if (hit.kind === "step" && this.measures.length > 1 && !hit.other) {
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
            legend: this.shownText(text, "legend", k.name, k.label, o.orientation !== "statement", false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const k = this.look();
        const total = objectValue(dv, "colors", "total", colorOf(k, bold(k) ? 2 : 0));
        const L = (text: string) => word(this.locale, text);
        const items = (l: { value: string; name: string }[]) => l.map((c) => ({ value: c.value, displayName: L(c.name) }));
        const waterfall = card("waterfall", L("Waterfall"), [
            group("waterfall_group", L("Waterfall"), [
                dropdown("waterfall", "orientation", L("Orientation"), choice(dv, "waterfall", "orientation", ORIENTATIONS), items(ORIENTATIONS)),
                toggle("waterfall", "showTotal", L("Show the total"), objectValue(dv, "waterfall", "showTotal", true)),
                number("waterfall", "subtotalEvery", L("Subtotal every N steps (0: none)"), objectValue(dv, "waterfall", "subtotalEvery", 0), 0, 100),
                toggle("waterfall", "connectors", L("Connectors"), objectValue(dv, "waterfall", "connectors", true)),
                toggle("waterfall", "breakdown", L("Break each measure down by category"), objectValue(dv, "waterfall", "breakdown", false)),
                color("waterfall", "connectorColor", L("Connector color"), objectValue(dv, "waterfall", "connectorColor", linkInk(this.look()))),
                number("waterfall", "barWidth", L("Bar width (% of the slot)"), objectValue(dv, "waterfall", "barWidth", minimal(this.look()) ? 60 : 68), 10, 100),
            ]),
        ]);
        const colors = card("colors", L("Colors"), [
            group("colors_group", L("Colors"), [
                dropdown("colors", "colorBy", L("Color by"), choice(dv, "colors", "colorBy", COLOR_BY), items(COLOR_BY)),
                colorRule("colors", "increase", L("Increase"), objectValue(dv, "colors", "increase", bold(k) ? colorOf(k, 0) : seen(k, INCREASE))),
                colorRule("colors", "decrease", L("Decrease"), objectValue(dv, "colors", "decrease", bold(k) ? colorOf(k, 1) : seen(k, DECREASE))),
                colorMeasure("colors", "total", L("Total"), total),
                colorMeasure("colors", "subtotal", L("Subtotal"), objectValue(dv, "colors", "subtotal", mix(total, "#FFFFFF", 0.35))),
                number("colors", "ruleValue", L("Rule threshold"), objectValue(dv, "colors", "ruleValue", 0)),
                color("colors", "ruleAbove", L("At or above the threshold"), objectValue(dv, "colors", "ruleAbove", "#1C8FCC")),
                color("colors", "ruleBelow", L("Below the threshold"), objectValue(dv, "colors", "ruleBelow", "#BF8700")),
            ]),
        ]);
        const labels = card("labels", L("Labels"), [
            group("labels_group", L("Labels"), [
                dropdown("labels", "mode", L("Show"), choice(dv, "labels", "mode", LABELS), items(LABELS)),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", this.look().value), 8, 20),
                toggle("labels", "enableBackground", L("Background"), objectValue(dv, "labels", "enableBackground", false)),
                color("labels", "backgroundColor", L("Background color"), objectValue(dv, "labels", "backgroundColor", "#FFFFFF")),
                number("labels", "backgroundTransparency", L("Background transparency (%)"), objectValue(dv, "labels", "backgroundTransparency", 0), 0, 100),
            ]),
        ]);
        const target = card("target", L("Target"), [
            group("target_group", L("Target"), [
                color("target", "fill", L("Target color"), objectValue(dv, "target", "fill", this.look().label)),
                number("target", "width", L("Target width"), objectValue(dv, "target", "width", targetWidth(k)), 1, 10),
                dropdown("target", "style", L("Target style"), choice(dv, "target", "style", lineStyleItems(this.locale)), lineStyleItems(this.locale)),
                color("target", "varianceColor", L("Variance text color"), objectValue(dv, "target", "varianceColor", this.look().label)),
            ]),
        ]);
        const valueAxis = card("valueAxis", L("Y axis"), [
            group("valueAxis_range", L("Range|axis"), this.rangeRows("valueAxis")),
            group("valueAxis_grid", L("Gridlines"), this.gridRows()),
        ]);
        const legend = card("legend", L("Legend"), [group("legend_group", L("Legend"), [...this.legendRows()])]);
        return this.pane([waterfall, colors, labels, target, valueAxis, legend], [this.plotAreaCard(), this.outlineCard()]) as any;
    }
}

