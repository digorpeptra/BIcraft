// BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko"): the `IVisual` class. The roles
// category, series and value; ./mekko lays out the variable-width 100 % stacked columns. A
// segment selects its category and series.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, lineOptions, namesOfColumns, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, cellText, optNum } from "./kit";
import { TextShown } from "./runtime/textsettings";
import { SERIES_COLORS, layoutMekko } from "./mekko";
import { MAX_ROWS } from "./runtime/cuts";
import { objectValue } from "./runtime/data";
import { formatNumber, formatValue } from "./runtime/format";
import { card, color, colorRule, group, number, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { Look, color as colorOf } from "./runtime/style";
import { word } from "./runtime/strings";

const SHARE = "Share of the category";

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private tips: RoleColumn[] = [];

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-mekko");
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Marimekko";
    }

    protected required() {
        return [
            { role: "category", label: "Category" },
            { role: "value", label: "Value" },
        ];
    }

    protected input(dv: any): any {
        this.cols = [roleColumn(dv, "category"), roleColumn(dv, "series"), roleColumn(dv, "value")];
        this.tips = tooltipColumns(dv);
        const options: any = Object.assign(lineOptions(dv), {
            showLabels: objectValue(dv, "labels", "show", true),
            // unset: the look's text size, as report.render draws it
            fontSize: objectValue(dv, "labels", "fontSize", NaN),
            showLegend: objectValue(dv, "legend", "show", true),
            legendPosition: objectValue(dv, "legend", "position", "Top"),
            legendAlign: objectValue(dv, "legend", "align", ""),
            legendTitleShow: objectValue(dv, "legend", "showTitle", false),
            legendTitle: objectValue(dv, "legend", "titleText", ""),
            sortColumns: objectValue(dv, "columns", "sort", false),
            widthAxis: objectValue(dv, "columns", "widthAxis", false),
        });
        // no colour set: the series take the look's palette
        for (let i = 1; i <= SERIES_COLORS; i++) {
            options["color" + i] = objectValue(dv, "colors", "series" + i, "");
        }
        options.segmentFill = objectValue(dv, "colors", "default", "");
        // the colours a measure sets row by row (the format pane's fx)
        return { rows: rowsOf(this.cols), formats: formatsOf(this.cols), names: namesOfColumns(this.cols), options, fills: fillsOfView(dv, MAX_ROWS) };
    }

    /** The series the chart draws, those with a colour option at most. */
    private seriesCount(): number {
        const c = roleColumn(this.dataView, "series");
        return c ? Math.min(new Set(c.values.slice(0, MAX_ROWS).map((v) => cellText(cellOf(v)))).size, SERIES_COLORS) : 1;
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutMekko(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        const [category, series, value] = this.cols;
        const share = { displayName: word(this.locale, SHARE), value: formatNumber(hit.share, "0.0%", this.locale) };
        if (hit.other) {
            // several rows' values, under a category or a series named Other
            const name = (c: RoleColumn | null, en: string) => (c && c.name !== "" ? c.name : word(this.locale, en));
            const tip = [{ displayName: name(category, "Category"), value: hit.categoryLabel }];
            if (series) {
                tip.push({ displayName: name(series, "Series"), value: hit.seriesLabel });
            }
            tip.push({ displayName: name(value, "Value"), value: formatValue(hit.value, value ? value.format : "", this.locale) });
            return { id: undefined, tip: tip.concat([share]) };
        }
        return {
            id: idOf(this.host, [category, series], hit.row),
            tip: tipLine(category, hit.row, this.locale).concat(tipLine(series, hit.row, this.locale), tipLine(value, hit.row, this.locale), [share], tooltipLines(this.tips, hit.row, this.locale)),
        };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 20, k.value), k.label, o.showLabels !== false),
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
        const labels = card("labels", L("Data labels"), [
            group("labels_group", L("Labels"), [
                toggle("labels", "show", L("Show"), objectValue(dv, "labels", "show", true)),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", this.look().value), 8, 20),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [
            group("legend_group", L("Legend"), [toggle("legend", "show", L("Show"), objectValue(dv, "legend", "show", true)), ...this.legendRows()]),
        ]);
        const columns = card("columns", L("Columns"), [
            group("columns_group", L("Columns"), [
                toggle("columns", "sort", L("Widest first"), objectValue(dv, "columns", "sort", false)),
                toggle("columns", "widthAxis", L("Width axis"), objectValue(dv, "columns", "widthAxis", false)),
            ]),
        ]);
        const k = this.look();
        const swatches: any[] = [];
        // a swatch for each series drawn, six at least
        for (let i = 1; i <= Math.max(6, this.seriesCount()); i++) {
            swatches.push(color("colors", "series" + i, word(this.locale, "Series {0}", i), objectValue(dv, "colors", "series" + i, colorOf(k, i - 1))));
        }
        swatches.push(colorRule("colors", "default", L("Default color"), objectValue(dv, "colors", "default", colorOf(k, 0))));
        const colors = card("colors", L("Colors"), [group("colors_group", L("Colors"), swatches)]);
        const valueAxis = card("valueAxis", L("Y axis"), [group("valueAxis_grid", L("Gridlines"), this.gridRows())]);
        return this.pane([colors, labels, legend, columns, valueAxis], [this.plotAreaCard(), this.outlineCard()]) as any;
    }
}
