// BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+"): the `IVisual` class. The roles
// details, legend, x, y, size, the measures of thresholds and those of the zones' names and colours; ./scatter lays out the points (or
// the density cells), the marginal strips, the trend line, the quadrants, the zones and the labels. A point selects its row, a
// density cell every row in it. With labels on the selected points, a selection redraws the
// visual with their labels.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Bands, KINDS, MAX_THRESHOLDS, MAX_ZONES } from "./bands";
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, idsOf, lineOptions, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, optNum } from "./kit";
import { ownElement } from "./runtime/sheet";
import { Look, bold, color as colorOf, mix } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { MANY, MAX_LABELS, MAX_POINTS, layoutScatter } from "./scatter";
import { objectValue } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Card, Slice, card, color, colorRule, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { word } from "./runtime/strings";
import { TooltipItem, tooltipText } from "./runtime/tooltips";

const DETAILS = "Details";
const X = "X axis";
const Y = "Y axis";
const POINTS = "Points";
const MOST = "Most of them";
/** The Drawing setting's choices. */
const DRAWINGS: [string, string][] = [["auto", "Automatic"], ["off", "Points"], ["on", "Heat map"]];
const ZONE = "Zone";
/** The threshold a point on it does not cross: said in the format pane. */
const RULE = "A point on a threshold belongs to the zone to its right, or above it.";
const ZONE_COLORS: [string, string][] = [["scale", "From bad to good"], ["tone", "From pale to strong"], ["one", "One zone stands out"]];
const ZONE_NAMES: [string, string][] = [["inside", "In the zones"], ["legend", "In a legend"], ["none", "None"]];
const ZONE_COUNTS: [string, string][] = [["share", "Share"], ["count", "Count"], ["none", "None"]];
const THRESHOLDS: [string, string][] = [["none", "None"], ["value", "Given value"], ["average", "Average of the points"], ["median", "Median of the points"], ["percentile", "Percentile of the points"]];
/** The format objects of the thresholds, and the letter of their options. */
const AXES: [string, string][] = [["zonesX", "x"], ["zonesY", "y"]];

function choice(dv: any, object: string, prop: string, items: string[], def: string): string {
    const v = objectValue(dv, object, prop, def);
    return typeof v === "string" && items.indexOf(v) >= 0 ? v : def;
}

/** A number property as set, else null (the layout's default, which follows the look). */
function numberOrNull(dv: any, object: string, prop: string): number | null {
    const v = objectValue(dv, object, prop, NaN);
    return isFinite(v) ? v : null;
}

function items(list: [string, string][], locale: string): { value: string; displayName: string }[] {
    return list.map(([value, name]) => ({ value, displayName: word(locale, name) }));
}

/** The values, row by row, of each measure of `role`. */
function measuresOf(dv: any, role: string, most: number = MAX_THRESHOLDS): any[][] {
    const cat = dv && dv.categorical ? dv.categorical : null;
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    const out: any[][] = [];
    for (let i = 0; i < vals.length && i < 128 && out.length < most; i++) {
        const c = vals[i];
        if (c && c.source && c.source.roles && c.source.roles[role] && Array.isArray(c.values)) {
            out.push(c.values.slice(0, MAX_POINTS).map(cellOf));
        }
    }
    return out;
}

/** The settings of the zones as the layout's options. */
function zoneOptions(dv: any): { [k: string]: any } {
    const values = (l: [string, string][]) => l.map((x) => x[0]);
    const out: { [k: string]: any } = {
        zones: objectValue(dv, "zones", "show", false),
        zoneColors: choice(dv, "zones", "colors", values(ZONE_COLORS), "scale"),
        zoneColor: objectValue(dv, "zones", "color", ""),
        zonePick: objectValue(dv, "zones", "pick", 0),
        zoneOpacity: objectValue(dv, "zones", "opacity", 20),
        zoneNames: choice(dv, "zones", "names", values(ZONE_NAMES), "inside"),
        zoneCount: choice(dv, "zones", "count", values(ZONE_COUNTS), "share"),
        zonePoints: objectValue(dv, "zones", "points", false),
        zoneLine: objectValue(dv, "zones", "lineColor", ""),
    };
    for (const [object, axis] of AXES) {
        out[`${axis}LowGood`] = objectValue(dv, object, "lowGood", false);
        for (let i = 1; i <= MAX_THRESHOLDS; i++) {
            out[`${axis}At${i}`] = choice(dv, object, `at${i}`, KINDS, "none");
            out[`${axis}Value${i}`] = objectValue(dv, object, `value${i}`, NaN);
        }
    }
    for (let i = 1; i <= MAX_ZONES; i++) {
        out[`zoneName${i}`] = objectValue(dv, "zoneList", `name${i}`, "");
        out[`zoneColor${i}`] = objectValue(dv, "zoneList", `color${i}`, "");
        out[`zoneOpacity${i}`] = objectValue(dv, "zoneList", `opacity${i}`, NaN);
    }
    return out;
}

/** A point's name for a screen reader, and what it says. */
interface Named {
    cells: any[];
    zone: any;
    label: string;
}

/** A point whose tooltip's lines are made when they are first read. */
class OnePoint implements Point {
    public label = "";
    private made: TooltipItem[] | null = null;

    constructor(public readonly id: any, private readonly lines: () => TooltipItem[]) {}

    public get tip(): TooltipItem[] {
        return this.made || (this.made = this.lines());
    }
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private tips: RoleColumn[] = [];
    private rows: any[][] = [];
    /** The row of each target of the drawing being made, and of the last one. */
    private targetRows: number[] = [];
    private prevRows: number[] = [];
    /** The selection the labels were drawn for. */
    private labelled = "";
    private drawing = false;
    /** The name of each row's point in the last drawing and in the one being made, the cells and the zone it says, and what else it follows (`naming`). */
    private named: Named[] = [];
    private names: Named[] = [];
    private naming = "";
    /** How the reader had the points drawn by a click, until the visual is closed. */
    private asked: string | null = null;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-scatter");
        const restyle = this.interactions.selection.onChange;
        this.interactions.selection.onChange = (rows: number[]) => {
            restyle(rows);
            if (!this.drawing && this.labelsFollow() && rows.join(",") !== this.labelled) {
                this.draw();
            }
        };
    }

    private labelsFollow(): boolean {
        return choice(this.dataView, "labels", "mode", ["none", "top", "selected"], "none") === "selected";
    }

    protected draw(): void {
        // a second pass when the host's selection, shown once the points are wired, asks for other labels
        for (let pass = 0; pass < 2; pass++) {
            this.prevRows = this.targetRows;
            this.targetRows = [];
            this.drawing = true;
            try {
                super.draw();
            } finally {
                this.drawing = false;
            }
            if (!(this.labelsFollow() && this.interactions.selection.selected.join(",") !== this.labelled)) {
                break;
            }
        }
    }

    protected measureRole(): string | null {
        return "y";
    }

    protected title(): string {
        return "BIcraft Scatter+";
    }

    protected required() {
        return [
            { role: "details", label: DETAILS },
            { role: "x", label: X },
            { role: "y", label: Y },
        ];
    }

    protected input(dv: any): any {
        this.cols = ["details", "legend", "x", "y", "size", "cellColors"].map((r) => roleColumn(dv, r));
        this.tips = tooltipColumns(dv);
        this.rows = rowsOf(this.cols);
        // (the same names and formats too, or none of the last names holds)
        const naming = JSON.stringify(this.cols.map((c) => c && [c.name, c.format]));
        const own = this.cols.some((c) => c !== null && Array.isArray(c.source.objects));
        this.named = naming === this.naming && !own ? this.names : [];
        this.names = [];
        this.naming = naming;
        const sel = this.interactions.selection.selected;
        this.labelled = sel.join(",");
        const selected: number[] = [];
        for (const t of sel) {
            if (t >= 0 && t < this.prevRows.length && selected.length < MAX_LABELS) {
                selected.push(this.prevRows[t]);
            }
        }
        return {
            rows: this.rows,
            formats: formatsOf(this.cols),
            names: this.cols.map((c) => (c ? c.name : "")),
            selected,
            asks: true,
            limits: { x: measuresOf(dv, "xThresholds"), y: measuresOf(dv, "yThresholds"), names: measuresOf(dv, "zoneNames", MAX_ZONES), colors: measuresOf(dv, "zoneColors", MAX_ZONES) },
            options: Object.assign(lineOptions(dv), zoneOptions(dv), {
                markerSize: objectValue(dv, "markers", "size", NaN),
                markerFill: objectValue(dv, "markers", "fill", true),
                markerBorder: objectValue(dv, "markers", "border", true),
                fillOpacity: objectValue(dv, "markers", "opacity", 70),
                density: this.asked || choice(dv, "density", "mode", ["auto", "on", "off"], "auto"),
                densityThreshold: objectValue(dv, "density", "threshold", MANY),
                hexSize: objectValue(dv, "density", "cellSize", 10),
                marginals: choice(dv, "marginals", "kind", ["none", "histogram", "box"], "none"),
                trendLine: objectValue(dv, "trend", "show", false),
                quadrants: objectValue(dv, "quadrants", "show", false),
                quadrantAt: choice(dv, "quadrants", "at", ["average", "value"], "average"),
                quadrantX: objectValue(dv, "quadrants", "x", 0),
                quadrantY: objectValue(dv, "quadrants", "y", 0),
                labelTopRight: objectValue(dv, "quadrants", "topRight", ""),
                labelTopLeft: objectValue(dv, "quadrants", "topLeft", ""),
                labelBottomLeft: objectValue(dv, "quadrants", "bottomLeft", ""),
                labelBottomRight: objectValue(dv, "quadrants", "bottomRight", ""),
                labelMode: choice(dv, "labels", "mode", ["none", "top", "selected"], "none"),
                labelCount: objectValue(dv, "labels", "count", 5),
                // unset: the look's size
                fontSize: numberOrNull(dv, "labels", "fontSize"),
                showLegend: objectValue(dv, "legend", "show", true),
                legendPosition: objectValue(dv, "legend", "position", "Top"),
                legendAlign: objectValue(dv, "legend", "align", ""),
                legendTitleShow: objectValue(dv, "legend", "showTitle", false),
                legendTitle: objectValue(dv, "legend", "titleText", ""),
                xStart: objectValue(dv, "categoryAxis", "start", NaN),
                xEnd: objectValue(dv, "categoryAxis", "end", NaN),
                yStart: objectValue(dv, "valueAxis", "start", NaN),
                yEnd: objectValue(dv, "valueAxis", "end", NaN),
                xLog: objectValue(dv, "categoryAxis", "log", false),
                xReversed: objectValue(dv, "categoryAxis", "reversed", false),
                yLog: objectValue(dv, "valueAxis", "log", false),
                yReversed: objectValue(dv, "valueAxis", "reversed", false),
                markerBorderColor: objectValue(dv, "markers", "borderColor", ""),
                markerColor: objectValue(dv, "markers", "color", ""),
                densityColor: objectValue(dv, "density", "color", ""),
                marginalColor: objectValue(dv, "marginals", "color", ""),
                trendColor: objectValue(dv, "trend", "color", ""),
                trendGroups: objectValue(dv, "trend", "groups", false),
                quadrantColor: objectValue(dv, "quadrants", "lineColor", ""),
            }),
        };
    }

    protected maxRows(): number {
        return MAX_POINTS;
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutScatter(input, w, h);
    }

    /** The words under the drawing that have the points drawn the other way. */
    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        for (const hit of out.hits) {
            const el = typeof hit.drawing === "string" && hit.prim < drawn.length ? ownElement(drawn[hit.prim]) : null;
            if (!el) {
                continue;
            }
            const turn = (e: Event) => {
                e.stopPropagation();
                e.preventDefault();
                this.asked = hit.drawing === "points" ? "off" : "on";
                this.draw();
            };
            el.setAttribute("tabindex", "0");
            el.setAttribute("role", "button");
            el.setAttribute("aria-label", word(this.locale, hit.say));
            el.setAttribute("style", "cursor: pointer; text-decoration: underline");
            el.addEventListener("click", turn);
            el.addEventListener("keydown", (e: Event) => {
                const k = (e as KeyboardEvent).key;
                if (k === "Enter" || k === " ") {
                    turn(e);
                }
            });
        }
    }

    protected point(hit: Hit): Point | null {
        if (typeof hit.drawing === "string") {
            return null;
        }
        const [details, legend] = this.cols;
        let tip: TooltipItem[];
        let rows: number[];
        if (Array.isArray(hit.rows)) {
            rows = hit.rows.filter((r: any) => typeof r === "number" && r >= 0 && r < MAX_POINTS);
            tip = this.zoneLine(hit).concat({ displayName: word(this.locale, POINTS), value: formatValue(hit.n, "", this.locale) });
            if (Array.isArray(hit.lead)) {
                tip.push({ displayName: word(this.locale, MOST), value: `${hit.lead[0]} (${formatValue(hit.lead[1], "", this.locale)})` });
            }
            const colors = this.cols[5];
            if (colors && typeof hit.value === "number") {
                tip.push({ displayName: word(this.locale, "Average of {0}", colors.name), value: formatValue(hit.value, colors.format, this.locale) });
            }
            for (const [c, ends] of [[this.cols[2], hit.x], [this.cols[3], hit.y]] as [RoleColumn | null, number[]][]) {
                if (c && Array.isArray(ends)) {
                    const [a, b] = ends.map((v) => formatValue(v, c.format, this.locale));
                    tip.push({ displayName: c.name, value: a === b ? a : `${a} – ${b}` });
                }
            }
        } else {
            this.targetRows.push(hit.row);
            return this.pointAt(hit, idOf(this.host, [details, legend], hit.row));
        }
        this.targetRows.push(typeof hit.row === "number" ? hit.row : -1);
        return { id: idsOf(this.host, [details, legend], rows), tip };
    }

    /** A point drawn alone: thousands of them have a name each time, and a tooltip under the pointer alone. */
    private pointAt(hit: Hit, id: any): Point {
        const row: number = hit.row;
        // (the same cells as in the last drawing, at another size or with another setting: the same name)
        const was = this.named[row];
        const cells = this.rows[row];
        let same = was !== undefined && this.tips.length === 0 && was.zone === hit.zone;
        for (let i = 0; same && i < cells.length; i++) {
            same = was.cells[i] === cells[i];
        }
        const [cols, tips] = [this.cols, this.tips];
        const one = new OnePoint(id, () => this.linesAt(cols, tips, hit));
        one.label = same ? was.label : tooltipText(one.tip);
        this.names[row] = same ? was : { cells, zone: hit.zone, label: one.label };
        return one;
    }

    private linesAt(cols: (RoleColumn | null)[], tips: RoleColumn[], hit: Hit): TooltipItem[] {
        const out: TooltipItem[] = [];
        for (const c of cols) {
            if (c) {
                out.push(...tipLine(c, hit.row, this.locale));
            }
        }
        if (hit.zone !== undefined) {
            out.push(...this.zoneLine(hit));
        }
        return tips.length > 0 ? out.concat(tooltipLines(tips, hit.row, this.locale)) : out;
    }

    /** The tooltip's line that says the zone of a point, of a cell or of a name. */
    private zoneLine(hit: Hit): TooltipItem[] {
        return typeof hit.zone === "string" ? [{ displayName: word(this.locale, ZONE), value: hit.zone }] : [];
    }

    /** The cards of the zones: what colours them, the thresholds of each axis and, for each zone there is, its name, colour and opacity. */
    private zoneCards(k: Look): Card[] {
        const dv = this.dataView;
        const L = (text: string, ...args: number[]) => word(this.locale, text, ...args);
        const o = zoneOptions(dv);
        const set = AXES.map(([, axis]) => {
            const kinds = [1, 2, 3, 4].map((i) => o[`${axis}At${i}`]).filter((v) => v !== "none");
            return Math.min(kinds.length + measuresOf(dv, `${axis}Thresholds`).length, MAX_THRESHOLDS);
        });
        const [nx, ny] = set[0] + set[1] === 0 && objectValue(dv, "quadrants", "show", false) ? [1, 1] : set;
        const list = (n: number) => Array.from({ length: n }, () => 0);
        const zones = new Bands(o, k, this.locale, list(nx), list(ny), [], null).zones;
        const show: any = toggle("zones", "show", L("Show"), o.zones);
        show.description = L(RULE);
        const cards = [
            card("zones", L("Threshold zones"), [
                group("zones_group", L("Threshold zones"), [
                    show,
                    dropdown("zones", "colors", L("Zone colors"), o.zoneColors, items(ZONE_COLORS, this.locale)),
                    color("zones", "color", L("Color"), o.zoneColor || colorOf(k, 0)),
                    number("zones", "pick", L("Zone that stands out"), o.zonePick, 0, MAX_ZONES),
                    number("zones", "opacity", L("Opacity (%)"), o.zoneOpacity, 0, 100),
                    dropdown("zones", "names", L("Zone names"), o.zoneNames, items(ZONE_NAMES, this.locale)),
                    dropdown("zones", "count", L("Points of each zone"), o.zoneCount, items(ZONE_COUNTS, this.locale)),
                    toggle("zones", "points", L("Points take the color of their zone"), o.zonePoints),
                    color("zones", "lineColor", L("Line color"), o.zoneLine || k.text),
                ]),
            ]),
        ];
        for (const [object, axis] of AXES) {
            const rows: Slice[] = [];
            for (let i = 1; i <= MAX_THRESHOLDS; i++) {
                const v = o[`${axis}Value${i}`];
                const kind = o[`${axis}At${i}`];
                rows.push(dropdown(object, `at${i}`, L("Threshold {0}", i), kind, items(THRESHOLDS, this.locale)));
                rows.push(number(object, `value${i}`, L("Threshold {0}: value or percentile", i), isFinite(v) ? v : kind === "percentile" ? 50 : 0));
            }
            rows.push(toggle(object, "lowGood", L("Low values are good"), o[`${axis}LowGood`]));
            const title = L(axis === "x" ? "X thresholds" : "Y thresholds");
            cards.push(card(object, title, [group(`${object}_group`, title, rows)]));
        }
        if (zones.length > 1) {
            const rows: Slice[] = [];
            zones.forEach((z, i) => {
                const n = i + 1;
                rows.push(textInput("zoneList", `name${n}`, L("Zone {0}: name", n), o[`zoneName${n}`]));
                rows.push(color("zoneList", `color${n}`, L("Zone {0}: color", n), z.color));
                rows.push(number("zoneList", `opacity${n}`, L("Zone {0}: opacity (%)", n), Math.round(z.opacity * 100), 0, 100));
            });
            cards.push(card("zoneList", L("Each zone"), [group("zoneList_group", L("Each zone"), rows)]));
        }
        return cards;
    }

    /** An axis's range, and its scale. */
    private scaleRows(object: string): Slice[] {
        const on = (prop: string, name: string) => toggle(object, prop, word(this.locale, name), objectValue(this.dataView, object, prop, false));
        return this.rangeRows(object).concat(on("log", "Logarithmic scale"), on("reversed", "Reverse the axis"));
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 20, k.tick), k.label, o.labelMode !== "none", false),
            x: this.shownText(text, "x", k.tick, k.text, true),
            xTitle: this.shownText(text, "xTitle", k.tick, k.text, true),
            y: this.shownText(text, "y", k.tick, k.text, true),
            yTitle: this.shownText(text, "yTitle", k.tick, k.text, true),
            legend: this.shownText(text, "legend", k.name, k.label, o.showLegend !== false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const k = this.look();
        const markers = card("markers", L("Markers"), [
            group("markers_group", L("Markers"), [
                number("markers", "size", L("Size"), objectValue(dv, "markers", "size", bold(this.look()) ? 7 : 5), 2, 20),
                toggle("markers", "fill", L("Fill"), objectValue(dv, "markers", "fill", true)),
                toggle("markers", "border", L("Border"), objectValue(dv, "markers", "border", true)),
                number("markers", "opacity", L("Fill opacity (%)"), objectValue(dv, "markers", "opacity", 70), 10, 100),
                colorRule("markers", "color", L("Marker color"), objectValue(dv, "markers", "color", colorOf(k, 0))),
                color("markers", "borderColor", L("Border color"), objectValue(dv, "markers", "borderColor", mix(colorOf(k, 0), "#000000", 0.3))),
            ]),
        ]);
        const mode: any = dropdown("density", "mode", L("Drawing"), choice(dv, "density", "mode", ["auto", "on", "off"], "auto"), items(DRAWINGS, this.locale));
        if (this.rows.length > MANY) {
            mode.description = word(this.locale, "{0} points: slow to draw and hard to read", formatValue(this.rows.length, "#,0", this.locale));
        }
        const density = card("density", L("Drawing"), [
            group("density_group", L("Drawing"), [
                mode,
                number("density", "threshold", L("Points before the heat map"), objectValue(dv, "density", "threshold", MANY), 100, MANY),
                number("density", "cellSize", L("Cell size"), objectValue(dv, "density", "cellSize", 10), 4, 40),
                color("density", "color", L("Color"), objectValue(dv, "density", "color", colorOf(k, 0))),
            ]),
        ]);
        const marginals = card("marginals", L("Marginal distributions"), [
            group("marginals_group", L("Marginal distributions"), [
                dropdown("marginals", "kind", L("Kind"), choice(dv, "marginals", "kind", ["none", "histogram", "box"], "none"), items([["none", "None"], ["histogram", "Histograms"], ["box", "Box strips"]], this.locale)),
                color("marginals", "color", L("Color"), objectValue(dv, "marginals", "color", colorOf(k, 0))),
            ]),
        ]);
        const trend = card("trend", L("Trend line"), [
            group("trend_group", L("Trend line"), [
                toggle("trend", "show", L("Show"), objectValue(dv, "trend", "show", false)),
                toggle("trend", "groups", L("One line per group"), objectValue(dv, "trend", "groups", false)),
                color("trend", "color", L("Color"), objectValue(dv, "trend", "color", k.label)),
            ]),
        ]);
        const quadrants = card("quadrants", L("Quadrants"), [
            group("quadrants_group", L("Quadrants"), [
                toggle("quadrants", "show", L("Show"), objectValue(dv, "quadrants", "show", false)),
                dropdown("quadrants", "at", L("Lines at"), choice(dv, "quadrants", "at", ["average", "value"], "average"), items([["average", "Averages"], ["value", "Given values"]], this.locale)),
                number("quadrants", "x", L("X value"), objectValue(dv, "quadrants", "x", 0)),
                number("quadrants", "y", L("Y value"), objectValue(dv, "quadrants", "y", 0)),
                color("quadrants", "lineColor", L("Line color"), objectValue(dv, "quadrants", "lineColor", k.axis)),
                textInput("quadrants", "topRight", L("Top right label"), objectValue(dv, "quadrants", "topRight", "")),
                textInput("quadrants", "topLeft", L("Top left label"), objectValue(dv, "quadrants", "topLeft", "")),
                textInput("quadrants", "bottomLeft", L("Bottom left label"), objectValue(dv, "quadrants", "bottomLeft", "")),
                textInput("quadrants", "bottomRight", L("Bottom right label"), objectValue(dv, "quadrants", "bottomRight", "")),
            ]),
        ]);
        const labels = card("labels", L("Labels"), [
            group("labels_group", L("Labels"), [
                dropdown("labels", "mode", L("Points labelled"), choice(dv, "labels", "mode", ["none", "top", "selected"], "none"), items([["none", "None"], ["top", "Top points"], ["selected", "Selected points"]], this.locale)),
                number("labels", "count", L("How many"), objectValue(dv, "labels", "count", 5), 1, MAX_LABELS),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", 11), 8, 20),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [
            group("legend_group", L("Legend"), [toggle("legend", "show", L("Show"), objectValue(dv, "legend", "show", true)), ...this.legendRows()]),
        ]);
        const valueAxis = card("valueAxis", L("Y axis"), [
            group("valueAxis_range", L("Range|axis"), this.scaleRows("valueAxis")),
            group("valueAxis_grid", L("Gridlines"), this.gridRows()),
        ]);
        const categoryAxis = card("categoryAxis", L("X axis"), [group("categoryAxis_range", L("Range|axis"), this.scaleRows("categoryAxis"))]);
        return this.pane([markers, density, marginals, trend, quadrants, ...this.zoneCards(k), labels, legend, valueAxis, categoryAxis], [this.plotAreaCard()]) as any;
    }
}
