// BIcraft Gauge / KPI+ (docs/formats/waterfall-gauge.md "Gauge / KPI+"): the `IVisual` class. The
// roles trend, value, target, min, max, three thresholds, previous and multiples; ./gauge lays out
// the arc, the bullet or the KPI card and the trend's sparkline, one per multiple. The value and
// the target select the latest trend point (of their multiple), a sparkline point its own.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, formatsOf, idOf, ownFormatsOf, roleColumn, rowsOf, styleOptions, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, turnedInput } from "./kit";
import { Look, targetWidth } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { BAND_BASES, fmtNum, layoutGauge, pctText, pointsText, signed, zoneText } from "./gauge";
import { GridOut, turnGrid } from "./multiples";
import { objectValue, rowFormat } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Slice, card, color, colorMeasure, colorRule, group, number, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { MAX_ROWS } from "./runtime/cuts";
import { langOf, word } from "./runtime/strings";
import { ItemScroll, ScrollPoint } from "./runtime/scroll";
import { TooltipItem } from "./runtime/tooltips";

const ROLES = ["trend", "value", "target", "min", "max", "threshold1", "threshold2", "threshold3", "previous", "multiples"];
const VALUE = "Value";
const TARGET = "Target";
const VS_TARGET = "Variance vs target";
const VS_PREVIOUS = "Variance vs previous";
const STYLES = [
    { value: "arc", name: "Radial arc" },
    { value: "bullet", name: "Linear bullet" },
    { value: "kpi", name: "KPI card" },
    { value: "zone", name: "Trend over its usual range" },
];
const COMPARE = [
    { value: "target", name: "Target" },
    { value: "previous", name: "Previous value" },
];
const BANDS = [
    "First band",
    "Second band",
    "Third band",
    "Fourth band",
];
const THRESHOLDS = [
    "First threshold",
    "Second threshold",
    "Third threshold",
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

/** A font family and size row (the API's `FontControl`) of a text card's `fontFamily` and `fontSize`. */
function font(objectName: string, displayName: string, family: string, size: number): Slice {
    return {
        uid: `${objectName}_font`,
        displayName,
        control: {
            type: "FontControl",
            properties: {
                fontFamily: { descriptor: { objectName, propertyName: "fontFamily" }, value: family },
                fontSize: { descriptor: { objectName, propertyName: "fontSize" }, value: size },
            },
        },
    } as any;
}

/** An enumeration property's value when it is one of `items`, else the first. */
function choice(dv: any, object: string, property: string, items: { value: string }[]): string {
    const v = objectValue(dv, object, property, items[0].value);
    return items.some((i) => i.value === v) ? v : items[0].value;
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private tips: RoleColumn[] = [];
    private readonly scroll: ItemScroll;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-gauge");
        this.scroll = new ItemScroll(this.root, this.locale, () => this.draw());
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Gauge / KPI+";
    }

    protected required() {
        return [{ role: "value", label: "Value" }];
    }

    protected input(dv: any): any {
        this.cols = ROLES.map((r) => roleColumn(dv, r));
        this.tips = tooltipColumns(dv);
        return {
            rows: rowsOf(this.cols),
            // the first small multiple in view, as the reader scrolled
            $first: this.scroll.first,
            formats: formatsOf(this.cols),
            own: ownFormatsOf(this.cols),
            // the colours a measure sets row by row (the format pane's fx), with a trend or multiples
            fills: fillsOfView(dv, MAX_ROWS),
            options: {
                gaugeStyle: choice(dv, "gauge", "style", STYLES),
                compareTo: choice(dv, "gauge", "compareTo", COMPARE),
                lowerIsBetter: objectValue(dv, "gauge", "lowerIsBetter", false),
                showTrend: objectValue(dv, "gauge", "showTrend", true),
                thresholdTicks: objectValue(dv, "gauge", "ticks", false),
                needle: objectValue(dv, "gauge", "needle", false),
                trendAxis: objectValue(dv, "gauge", "trendAxis", false),
                sameScale: objectValue(dv, "gauge", "sameScale", false),
                min: objectValue(dv, "range", "min", NaN),
                max: objectValue(dv, "range", "max", NaN),
                target: objectValue(dv, "range", "target", NaN),
                zoneLow: objectValue(dv, "range", "zoneLow", NaN),
                zoneHigh: objectValue(dv, "range", "zoneHigh", NaN),
                zoneColor: objectValue(dv, "colors", "zone", ""),
                threshold1: objectValue(dv, "range", "threshold1", NaN),
                threshold2: objectValue(dv, "range", "threshold2", NaN),
                threshold3: objectValue(dv, "range", "threshold3", NaN),
                valueFill: objectValue(dv, "colors", "value", ""),
                valueByBand: objectValue(dv, "colors", "valueByBand", false),
                band1: objectValue(dv, "colors", "band1", ""),
                band2: objectValue(dv, "colors", "band2", ""),
                band3: objectValue(dv, "colors", "band3", ""),
                band4: objectValue(dv, "colors", "band4", ""),
                targetFill: objectValue(dv, "colors", "target", ""),
                targetWidth: objectValue(dv, "colors", "targetWidth", NaN),
                needleColor: objectValue(dv, "colors", "needle", ""),
                tickColor: objectValue(dv, "colors", "ticks", ""),
                scaleColor: objectValue(dv, "colors", "scale", ""),
                goodColor: objectValue(dv, "colors", "good", ""),
                badColor: objectValue(dv, "colors", "bad", ""),
                trendColor: objectValue(dv, "colors", "trend", ""),
                axisColor: objectValue(dv, "colors", "axisColor", ""),
                scaleLabelFamily: objectValue(dv, "scaleLabels", "fontFamily", ""),
                scaleLabelSize: objectValue(dv, "scaleLabels", "fontSize", NaN),
                scaleLabelColor: objectValue(dv, "scaleLabels", "color", ""),
                targetLabelFamily: objectValue(dv, "targetLabel", "fontFamily", ""),
                targetLabelSize: objectValue(dv, "targetLabel", "fontSize", NaN),
                targetLabelColor: objectValue(dv, "targetLabel", "color", ""),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutGauge(input, w, h);
    }

    protected turn(input: any, out: Out): Out {
        return turnGrid(input, out, this.w);
    }

    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        const points: ScrollPoint[] = [];
        // (a gauge's value is a point twice: its mark and its number)
        const times: { [key: string]: number } = {};
        for (const hit of out.hits) {
            const el = drawn[hit.prim];
            if (el) {
                const key = `${hit.part} ${hit.row}`;
                times[key] = (times[key] || 0) + 1;
                points.push({ key: `${key} ${times[key]}`, el });
            }
        }
        this.scroll.show(svg, (out as GridOut).scroll, points, turnedInput({ options: styleOptions(this.dataView), locale: this.locale }));
    }

    protected point(hit: Hit): Point | null {
        const trend = this.cols[0];
        const multiple = this.cols[9] || null;
        const valueCol = this.cols[1];
        const field = valueCol ? valueCol.format : "";
        const f = valueCol ? rowFormat(valueCol.source, hit.row) || field : "";
        // the target with its own format, the difference with the value's field's
        const targetCol = this.cols[2];
        const targetF = (targetCol && (rowFormat(targetCol.source, hit.row) || targetCol.format)) || field;
        // without a format string, as the labels write numbers (`1 490` in French)
        const lang = langOf(this.locale);
        const write = (v: number, f: string) => (f.trim() === "" && isFinite(v) ? fmtNum(v, "", lang) : formatValue(v, f, this.locale));
        const value = (v: number) => write(v, f);
        const name = valueCol && valueCol.name !== "" ? valueCol.name : word(this.locale, VALUE);
        let tip: TooltipItem[] = [];
        if (hit.part === "value") {
            tip = tip.concat(tipLine(multiple, hit.row, this.locale), tipLine(trend, hit.row, this.locale));
            tip.push({ displayName: name, value: value(hit.value) });
            if (typeof hit.target === "number") {
                tip.push({ displayName: word(this.locale, TARGET), value: write(hit.target, targetF) });
            }
            if (typeof hit.ref === "number") {
                const diff = hit.value - hit.ref;
                const points = pointsText(diff, field, lang);
                let s = points !== null ? points : signed(diff, write(diff, field));
                if (hit.ref !== 0 && points === null) {
                    s += " (" + pctText(diff / Math.abs(hit.ref), this.locale) + ")";
                }
                tip.push({ displayName: word(this.locale, hit.refKind === "previous" ? VS_PREVIOUS : VS_TARGET), value: s });
            }
            tip = tip.concat(tooltipLines(this.tips, hit.row, this.locale));
        } else if (hit.part === "zone") {
            tip.push({ displayName: word(this.locale, "Usual range"), value: zoneText(hit.lo, hit.hi, lang, (v) => write(v, field)) });
            if (hit.found) {
                tip.push({ displayName: word(this.locale, "How it is found"), value: word(this.locale, "Average of the earlier values, two standard deviations on each side") });
            }
            return { id: undefined, tip };
        } else if (hit.part === "target") {
            tip = tip.concat(tipLine(multiple, hit.row, this.locale));
            tip.push({ displayName: word(this.locale, TARGET), value: write(hit.value, targetF) });
        } else {
            tip = tip.concat(tipLine(multiple, hit.row, this.locale), tipLine(trend, hit.row, this.locale));
            tip.push({ displayName: name, value: value(hit.value) });
            tip = tip.concat(tooltipLines(this.tips, hit.row, this.locale));
        }
        return { id: idOf(this.host, [trend, multiple], hit.row), tip };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        return {
            labels: this.shownText(text, "labels", 20, k.label, true),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const items = (l: { value: string; name: string }[]) => l.map((c) => ({ value: c.value, displayName: L(c.name) }));
        const look = this.look();
        const gauge = card("gauge", L("Gauge"), [
            group("gauge_group", L("Gauge"), [
                dropdown("gauge", "style", L("Style"), choice(dv, "gauge", "style", STYLES), items(STYLES)),
                dropdown("gauge", "compareTo", L("Compare with"), choice(dv, "gauge", "compareTo", COMPARE), items(COMPARE)),
                toggle("gauge", "lowerIsBetter", L("Lower is better"), objectValue(dv, "gauge", "lowerIsBetter", false)),
                toggle("gauge", "showTrend", L("Show the trend"), objectValue(dv, "gauge", "showTrend", true)),
                toggle("gauge", "ticks", L("Threshold ticks"), objectValue(dv, "gauge", "ticks", false)),
                toggle("gauge", "needle", L("Needle"), objectValue(dv, "gauge", "needle", false)),
                toggle("gauge", "trendAxis", L("Trend axis"), objectValue(dv, "gauge", "trendAxis", false)),
                toggle("gauge", "sameScale", L("Same scale in all small multiples"), objectValue(dv, "gauge", "sameScale", false)),
            ]),
        ]);
        const range = card("range", L("Range"), [
            group("range_group", L("Range"), [
                number("range", "min", L("Minimum"), objectValue(dv, "range", "min", 0)),
                number("range", "max", L("Maximum"), objectValue(dv, "range", "max", 0)),
                number("range", "target", L(TARGET), objectValue(dv, "range", "target", 0)),
            ].concat(THRESHOLDS.map((t, j) => number("range", "threshold" + (j + 1), L(t), objectValue(dv, "range", "threshold" + (j + 1), 0)))).concat([
                // no bound set: found from the earlier values
                number("range", "zoneLow", L("Usual range from"), objectValue(dv, "range", "zoneLow", 0)),
                number("range", "zoneHigh", L("Usual range to"), objectValue(dv, "range", "zoneHigh", 0)),
            ])),
        ]);
        // a measure sets a colour gauge by gauge where the visual has rows, else for the one gauge
        const fx = roleColumn(dv, "trend") || roleColumn(dv, "multiples") ? colorRule : colorMeasure;
        const colors = card("colors", L("Colors"), [
            group("colors_group", L("Colors"), [
                fx("colors", "value", L(VALUE), objectValue(dv, "colors", "value", look.palette[0] || "#4A5BE8")),
                toggle("colors", "valueByBand", L("Value in its band's color"), objectValue(dv, "colors", "valueByBand", false)),
            ].concat(BANDS.map((b, j) => color("colors", "band" + (j + 1), L(b), objectValue(dv, "colors", "band" + (j + 1), look.empty))), [
                color("colors", "target", L("Target color"), objectValue(dv, "colors", "target", look.label)),
                number("colors", "targetWidth", L("Target width"), objectValue(dv, "colors", "targetWidth", targetWidth(look)), 1, 10),
                color("colors", "needle", L("Needle color"), objectValue(dv, "colors", "needle", look.label)),
                color("colors", "ticks", L("Threshold tick color"), objectValue(dv, "colors", "ticks", look.text)),
                color("colors", "scale", L("Secondary text color"), objectValue(dv, "colors", "scale", look.text)),
                fx("colors", "good", L("Better than the reference"), objectValue(dv, "colors", "good", look.night ? "#5BD08A" : "#137A3F")),
                fx("colors", "bad", L("Worse than the reference"), objectValue(dv, "colors", "bad", look.night ? "#FF7B6E" : "#C0392B")),
                color("colors", "trend", L("Trend line color"), objectValue(dv, "colors", "trend", objectValue(dv, "colors", "value", look.palette[0] || "#4A5BE8"))),
                color("colors", "zone", L("Usual range color"), objectValue(dv, "colors", "zone", BAND_BASES[2])),
                color("colors", "axisColor", L("Axis line color"), objectValue(dv, "colors", "axisColor", look.axis)),
            ])),
        ]);
        // the scale's and the target's texts: by default the tick size and the secondary text colour
        const scale = objectValue(dv, "colors", "scale", look.text);
        const textCard = (object: string, name: string) =>
            card(object, L(name), [
                group(`${object}_group`, L(name), [
                    font(object, L("Font"), objectValue(dv, object, "fontFamily", "Segoe UI"), objectValue(dv, object, "fontSize", look.tick)),
                    color(object, "color", L("Color"), objectValue(dv, object, "color", scale)),
                ]),
            ]);
        const scaleLabels = textCard("scaleLabels", "Scale labels");
        const targetLabel = textCard("targetLabel", "Target label");
        return this.pane([gauge, range, colors, scaleLabels, targetLabel]) as any;
    }
}
