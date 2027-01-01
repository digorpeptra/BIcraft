// BIcraft Line / Area+ (docs/formats/chart-pack.md "Line / Area+"): the `IVisual` class. The
// roles axis, series, value and value2; ./linearea lays out the lines, areas, bands, threshold
// shading, forecast stretch, labels and line-end names. A point selects its row; when a series
// has too many points for one target each, its line selects every row of the series.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { MAX_SPANS, SPAN_COLORS } from "./bands";
import { Point, PackVisual, RoleColumn, formatsOf, idOf, ownFormatsOf, lineOptions, namesOfColumns, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, cellText, optNum } from "./kit";
import { Look, color as colorOf } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { MAX_SERIES, layoutLineArea } from "./linearea";
import { MAX_ROWS } from "./runtime/cuts";
import { formatValue } from "./runtime/format";
import { modelLanguage, objectValue } from "./runtime/data";
import { Slice, card, color, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { Reading } from "./runtime/near";
import { ownElement } from "./runtime/sheet";
import { word } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const AXIS = "Axis";
const VALUE = "Value";

function choice(dv: any, object: string, prop: string, items: string[], def: string): string {
    const v = objectValue(dv, object, prop, def);
    return typeof v === "string" && items.indexOf(v) >= 0 ? v : def;
}

/** A number property as set, else null (the layout's default, which follows the look). */
function numberOrNull(dv: any, object: string, prop: string): number | null {
    const v = objectValue(dv, object, prop, NaN);
    return isFinite(v) ? v : null;
}

/** Whether the value axis starts at zero unless set: with an area or stacked series. */
function zeroByDefault(dv: any): boolean {
    return objectValue(dv, "area", "show", false) === true || objectValue(dv, "area", "stacked", false) === true;
}

/** The default colours of the first, second and third threshold or rule (the layout's). */
const RULE_COLORS = ["#E23D4F", "#BF8700", "#1C8FCC"];
const SPANS: [string, string][] = [["none", "None"], ["values", "Between two values"], ["axis", "Between two dates or axis values"]];
const THRESHOLDS = ["Threshold", "Second threshold", "Third threshold"];
const RULES = ["Color rule", "Second color rule", "Third color rule"];
const SIDES: [string, string][] = [["above", "Above"], ["below", "Below"]];
const RULE_MODES: [string, string][] = [["none", "None"], ["above", "Above a value"], ["below", "Below a value"]];

function items(list: [string, string][], locale: string): { value: string; displayName: string }[] {
    return list.map(([value, name]) => ({ value, displayName: word(locale, name) }));
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private tips: RoleColumn[] = [];
    private rows: any[][] = [];

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-linearea");
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Line / Area+";
    }

    protected required() {
        return [
            { role: "axis", label: AXIS },
            { role: "value", label: VALUE },
        ];
    }

    protected input(dv: any): any {
        this.cols = ["axis", "series", "value", "value2", "note", "events"].map((r) => roleColumn(dv, r));
        this.tips = tooltipColumns(dv);
        this.rows = rowsOf(this.cols);
        const options: any = Object.assign(lineOptions(dv), {
            modelLanguage: modelLanguage(dv),
            lineColor: objectValue(dv, "lines", "color", ""),
            lineWidth: numberOrNull(dv, "lines", "width"),
            markers: objectValue(dv, "lines", "markers", false),
            emphasize: objectValue(dv, "lines", "emphasize", ""),
            story: objectValue(dv, "lines", "story", false),
            eventTitles: objectValue(dv, "events", "titles", true),
            area: objectValue(dv, "area", "show", false),
            areaFill: objectValue(dv, "area", "fill", ""),
            areaOpacity: objectValue(dv, "area", "opacity", 25),
            stacked: objectValue(dv, "area", "stacked", false),
            percent: objectValue(dv, "area", "percent", false),
            band: objectValue(dv, "band", "show", true),
            bandUp: objectValue(dv, "band", "up", "#0E9F84"),
            bandDown: objectValue(dv, "band", "down", "#E23D4F"),
            bandOpacity: objectValue(dv, "band", "opacity", 30),
            threshold: objectValue(dv, "threshold", "show", false),
            thresholdValue: objectValue(dv, "threshold", "value", 0),
            thresholdSide: choice(dv, "threshold", "side", ["above", "below"], "above"),
            thresholdColor: objectValue(dv, "threshold", "color", "#E23D4F"),
            colorRule: choice(dv, "rule", "mode", ["none", "above", "below"], "none"),
            ruleValue: objectValue(dv, "rule", "value", 0),
            ruleColor: objectValue(dv, "rule", "color", "#E23D4F"),
            forecastFrom: objectValue(dv, "forecast", "from", ""),
            labelMode: choice(dv, "labels", "mode", ["last", "minmax", "all", "none"], "last"),
            fontSize: numberOrNull(dv, "labels", "fontSize"),
            endLabels: objectValue(dv, "labels", "endLabels", true),
            axisType: choice(dv, "axes", "type", ["auto", "category"], "auto"),
            yZero: objectValue(dv, "axes", "zero", zeroByDefault(dv)),
            showLegend: objectValue(dv, "legend", "show", true),
            legendPosition: objectValue(dv, "legend", "position", "Top"),
            legendAlign: objectValue(dv, "legend", "align", ""),
            legendTitleShow: objectValue(dv, "legend", "showTitle", false),
            legendTitle: objectValue(dv, "legend", "titleText", ""),
            yStart: objectValue(dv, "valueAxis", "start", NaN),
            yEnd: objectValue(dv, "valueAxis", "end", NaN),
            forecastColor: objectValue(dv, "forecast", "color", ""),
        });
        // the zones between two values or dates
        for (let i = 1; i <= MAX_SPANS; i++) {
            options["zoneOn" + i] = choice(dv, "zones", "on" + i, SPANS.map((x) => x[0]), "none");
            options["zoneFrom" + i] = objectValue(dv, "zones", "from" + i, "");
            options["zoneTo" + i] = objectValue(dv, "zones", "to" + i, "");
            options["zoneName" + i] = objectValue(dv, "zones", "name" + i, "");
            options["zoneColor" + i] = objectValue(dv, "zones", "color" + i, "");
            options["zoneOpacity" + i] = objectValue(dv, "zones", "opacity" + i, NaN);
        }
        // the second and third thresholds and rules, the series' own colours (none set: the palette's)
        for (const i of [2, 3]) {
            options["threshold" + i] = objectValue(dv, "threshold" + i, "show", false);
            options["thresholdValue" + i] = objectValue(dv, "threshold" + i, "value", 0);
            options["thresholdSide" + i] = choice(dv, "threshold" + i, "side", ["above", "below"], "above");
            options["thresholdColor" + i] = objectValue(dv, "threshold" + i, "color", RULE_COLORS[i - 1]);
            options["colorRule" + i] = choice(dv, "rule" + i, "mode", ["none", "above", "below"], "none");
            options["ruleValue" + i] = objectValue(dv, "rule" + i, "value", 0);
            options["ruleColor" + i] = objectValue(dv, "rule" + i, "color", RULE_COLORS[i - 1]);
        }
        for (let i = 1; i <= MAX_SERIES; i++) {
            options["seriesColor" + i] = objectValue(dv, "seriesColors", "series" + i, "");
        }
        for (const i of [1, 2, 3]) {
            options["note" + i + "At"] = objectValue(dv, "notes", "at" + i, "");
            options["note" + i + "Text"] = objectValue(dv, "notes", "text" + i, "");
        }
        const now = new Date();
        return {
            rows: this.rows,
            formats: formatsOf(this.cols),
            own: ownFormatsOf(this.cols),
            names: namesOfColumns(this.cols),
            // the reader's today, its midnight read as UTC, for a forecast from `today`
            today: Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()),
            options,
        };
    }

    /** The series' names in the order seen (at most MAX_SERIES), for their colour swatches. */
    private seriesNames(): string[] {
        const out: string[] = [];
        for (let r = 0; r < this.rows.length && r < MAX_ROWS && out.length < MAX_SERIES; r++) {
            const row = this.rows[r];
            const name = row ? cellText(row[1]) : "";
            if (row && out.indexOf(name) < 0) {
                out.push(name);
            }
        }
        return out;
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutLineArea(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        const [axis, series] = this.cols;
        let rows: number[];
        let tip: TooltipItem[] = [];
        if (Array.isArray(hit.tip)) {
            // a mark of events: nothing to select, its own words
            return { id: undefined, tip: hit.tip.map((l: string[]) => ({ displayName: l[0], value: l[1] })) };
        }
        if (hit.line === true) {
            // the whole series: every row of it
            const row = this.rows[hit.row];
            const name = row ? cellText(row[1]) : "";
            rows = [];
            for (let r = 0; r < this.rows.length && r < MAX_ROWS; r++) {
                if (this.rows[r] && cellText(this.rows[r][1]) === name) {
                    rows.push(r);
                }
            }
            tip = tipLine(series, hit.row, this.locale);
        } else if (hit.other) {
            // several series' values: no row of its own
            const value = this.cols[2];
            const name = (c: RoleColumn | null, en: string) => (c && c.name !== "" ? c.name : word(this.locale, en));
            rows = [];
            tip = tipLine(axis, hit.row, this.locale).concat([
                { displayName: name(series, "Series"), value: word(this.locale, "Other") },
                { displayName: name(value, "Value"), value: formatValue(hit.value, value ? value.format : "", this.locale) },
            ]);
        } else {
            rows = [hit.row];
            // (what happened has its own mark and tooltip)
            for (const c of this.cols.slice(0, 5)) {
                tip = tip.concat(tipLine(c, hit.row, this.locale));
            }
            tip = tip.concat(tooltipLines(this.tips, hit.row, this.locale));
        }
        const ids = rows.map((r) => idOf(this.host, [axis, series], r)).filter((id) => id !== undefined);
        const id = ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids;
        return { id, tip };
    }

    protected reading(hit: Hit): Reading {
        const pt = this.point(hit);
        const lines = pt ? pt.tip.slice() : [];
        const head = this.cols[0] && lines.length > 0 ? (lines.shift() as TooltipItem).value : "";
        if (this.cols[1] && lines.length > 1) {
            // the series' name stands for the measure's
            const name = (lines.shift() as TooltipItem).value;
            lines[0] = Object.assign({}, lines[0], { displayName: name });
        }
        return { row: hit.series * MAX_ROWS + hit.point, id: pt ? pt.id : undefined, head, lines };
    }

    /** A mark of an event with a link opens it: a click, or Enter on it (the host asks first). */
    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        for (const hit of out.hits) {
            const el = typeof hit.link === "string" ? ownElement(drawn[hit.prim]) : null;
            if (!el || typeof this.host.launchUrl !== "function") {
                continue;
            }
            const open = () => this.host.launchUrl(hit.link);
            el.addEventListener("click", open);
            el.addEventListener("keydown", (e: Event) => {
                if ((e as KeyboardEvent).key === "Enter") {
                    open();
                }
            });
        }
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label, o.labelMode !== "none"),
            x: this.shownText(text, "x", k.tick, k.text, true),
            y: this.shownText(text, "y", k.tick, k.text, true),
            xTitle: this.shownText(text, "xTitle", k.tick, k.text, false, false),
            yTitle: this.shownText(text, "yTitle", k.tick, k.text, false, false),
            legend: this.shownText(text, "legend", k.name, k.label, o.showLegend !== false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const show = L("Show");
        const lines = card("lines", L("Lines"), [
            group("lines_group", L("Lines"), [
                color("lines", "color", L("Color"), objectValue(dv, "lines", "color", "#4A5BE8")),
                number("lines", "width", L("Width"), objectValue(dv, "lines", "width", 2.5), 0.5, 8),
                toggle("lines", "markers", L("Markers"), objectValue(dv, "lines", "markers", false)),
                textInput("lines", "emphasize", L("Emphasized series"), objectValue(dv, "lines", "emphasize", "")),
                toggle("lines", "story", L("One series in color, the others in gray"), objectValue(dv, "lines", "story", false)),
            ]),
        ]);
        const notes = card("notes", L("Notes on the curve"), [
            group("notes_group", L("Notes on the curve"), [
                textInput("notes", "at1", L("First note: date or axis value"), objectValue(dv, "notes", "at1", ""), "2025-01-01"),
                textInput("notes", "text1", L("First note: text"), objectValue(dv, "notes", "text1", "")),
                textInput("notes", "at2", L("Second note: date or axis value"), objectValue(dv, "notes", "at2", ""), "2025-01-01"),
                textInput("notes", "text2", L("Second note: text"), objectValue(dv, "notes", "text2", "")),
                textInput("notes", "at3", L("Third note: date or axis value"), objectValue(dv, "notes", "at3", ""), "2025-01-01"),
                textInput("notes", "text3", L("Third note: text"), objectValue(dv, "notes", "text3", "")),
            ]),
        ]);
        const events = card("events", L("Events"), [
            group("events_group", L("Events"), [toggle("events", "titles", L("Titles beside the marks"), objectValue(dv, "events", "titles", true))]),
        ]);
        const area = card("area", L("Area"), [
            group("area_group", L("Area"), [
                toggle("area", "show", show, objectValue(dv, "area", "show", false)),
                color("area", "fill", L("Color"), objectValue(dv, "area", "fill", "#4A5BE8")),
                number("area", "opacity", L("Opacity (%)"), objectValue(dv, "area", "opacity", 25), 0, 100),
                toggle("area", "stacked", L("Stack the series"), objectValue(dv, "area", "stacked", false)),
                toggle("area", "percent", L("Stack to 100 %"), objectValue(dv, "area", "percent", false)),
            ]),
        ]);
        const band = card("band", L("Band between values"), [
            group("band_group", L("Band between values"), [
                toggle("band", "show", show, objectValue(dv, "band", "show", true)),
                color("band", "up", L("First value above"), objectValue(dv, "band", "up", "#0E9F84")),
                color("band", "down", L("First value below"), objectValue(dv, "band", "down", "#E23D4F")),
                number("band", "opacity", L("Opacity (%)"), objectValue(dv, "band", "opacity", 30), 5, 100),
            ]),
        ]);
        // the first, second and third threshold and colour rule: one card each
        const thresholds = [1, 2, 3].map((i) => {
            const o = i === 1 ? "threshold" : "threshold" + i;
            const name = L(THRESHOLDS[i - 1]);
            return card(o, name, [
                group(o + "_group", name, [
                    toggle(o, "show", show, objectValue(dv, o, "show", false)),
                    number(o, "value", L("Value"), objectValue(dv, o, "value", 0)),
                    dropdown(o, "side", L("Shade"), choice(dv, o, "side", ["above", "below"], "above"), items(SIDES, this.locale)),
                    color(o, "color", L("Color"), objectValue(dv, o, "color", RULE_COLORS[i - 1])),
                ]),
            ]);
        });
        const rules = [1, 2, 3].map((i) => {
            const o = i === 1 ? "rule" : "rule" + i;
            const name = L(RULES[i - 1]);
            return card(o, name, [
                group(o + "_group", name, [
                    dropdown(o, "mode", L("Mode"), choice(dv, o, "mode", ["none", "above", "below"], "none"), items(RULE_MODES, this.locale)),
                    number(o, "value", L("Value"), objectValue(dv, o, "value", 0)),
                    color(o, "color", L("Color"), objectValue(dv, o, "color", RULE_COLORS[i - 1])),
                ]),
            ]);
        });
        const spans: Slice[] = [];
        for (let i = 1; i <= MAX_SPANS; i++) {
            const on = choice(dv, "zones", "on" + i, SPANS.map((x) => x[0]), "none");
            const hint = on === "axis" ? "2025-01-01" : "";
            spans.push(
                dropdown("zones", "on" + i, word(this.locale, "Zone {0}", i), on, items(SPANS, this.locale)),
                textInput("zones", "from" + i, word(this.locale, "Zone {0}: from", i), objectValue(dv, "zones", "from" + i, ""), hint),
                textInput("zones", "to" + i, word(this.locale, "Zone {0}: to", i), objectValue(dv, "zones", "to" + i, ""), hint),
                textInput("zones", "name" + i, word(this.locale, "Zone {0}: name", i), objectValue(dv, "zones", "name" + i, "")),
                color("zones", "color" + i, word(this.locale, "Zone {0}: color", i), objectValue(dv, "zones", "color" + i, SPAN_COLORS[i - 1])),
                number("zones", "opacity" + i, word(this.locale, "Zone {0}: opacity (%)", i), objectValue(dv, "zones", "opacity" + i, 15), 0, 50),
            );
        }
        const zones = card("zones", L("Colored zones"), [group("zones_group", L("Colored zones"), spans)]);
        // a swatch per series, named after the series in that place of the order seen
        const k = this.look();
        const names = this.seriesNames();
        const swatches: Slice[] = [];
        for (let i = 1; i <= MAX_SERIES; i++) {
            const name = names[i - 1] ? names[i - 1] : word(this.locale, "Series {0}", i);
            swatches.push(color("seriesColors", "series" + i, name, objectValue(dv, "seriesColors", "series" + i, colorOf(k, i - 1))));
        }
        const seriesColors = card("seriesColors", L("Series colors"), [group("seriesColors_group", L("Series colors"), swatches)]);
        const forecast = card("forecast", L("Forecast"), [
            group("forecast_group", L("Forecast"), [
                textInput("forecast", "from", L("From date (yyyy-mm-dd or today)"), objectValue(dv, "forecast", "from", ""), "2025-01-01"),
                color("forecast", "color", L("Line color"), objectValue(dv, "forecast", "color", k.axis)),
            ]),
        ]);
        const labels = card("labels", L("Labels"), [
            group("labels_group", L("Labels"), [
                dropdown("labels", "mode", L("Mode"), choice(dv, "labels", "mode", ["last", "minmax", "all", "none"], "last"), items([["last", "Last point"], ["minmax", "Lowest and highest"], ["all", "All points"], ["none", "None"]], this.locale)),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", 11), 8, 20),
                toggle("labels", "endLabels", L("Series names at line ends"), objectValue(dv, "labels", "endLabels", true)),
            ]),
        ]);
        const axes = card("axes", L("Axes"), [
            group("axes_group", L("Axes"), [
                dropdown("axes", "type", L("Axis type"), choice(dv, "axes", "type", ["auto", "category"], "auto"), items([["auto", "Automatic"], ["category", "Categories"]], this.locale)),
                toggle("axes", "zero", L("Start at zero"), objectValue(dv, "axes", "zero", zeroByDefault(dv))),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [
            group("legend_group", L("Legend"), [toggle("legend", "show", show, objectValue(dv, "legend", "show", true)), ...this.legendRows()]),
        ]);
        const valueAxis = card("valueAxis", L("Y axis"), [
            group("valueAxis_range", L("Range|axis"), this.rangeRows("valueAxis")),
            group("valueAxis_grid", L("Gridlines"), this.gridRows()),
        ]);
        return this.pane([lines, seriesColors, notes, events, area, band].concat(thresholds, zones, rules, [forecast, labels, axes, legend, valueAxis]), [this.plotAreaCard()]) as any;
    }
}
