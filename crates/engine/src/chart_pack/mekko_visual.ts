// BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko"): the `IVisual` class. The roles
// category, series and value; ./mekko lays out the variable-width 100 % stacked columns. A
// segment selects its category and series.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, formatsOf, idOf, lineOptions, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, optNum } from "./kit";
import { TextShown } from "./runtime/textsettings";
import { MAX_ROWS, SERIES_COLORS, layoutMekko } from "./mekko";
import { objectValue } from "./runtime/data";
import { formatNumber } from "./runtime/format";
import { card, color, colorRule, group, number, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { Look, color as colorOf } from "./runtime/style";
import { pick } from "./runtime/strings";

const SHARE = { en: "Share of the category", fr: "Part de la catégorie" };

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
            { role: "category", en: "Category", fr: "Catégorie" },
            { role: "value", en: "Value", fr: "Valeur" },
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
            sortColumns: objectValue(dv, "columns", "sort", false),
            widthAxis: objectValue(dv, "columns", "widthAxis", false),
        });
        // no colour set: the series take the look's palette
        for (let i = 1; i <= SERIES_COLORS; i++) {
            options["color" + i] = objectValue(dv, "colors", "series" + i, "");
        }
        options.segmentFill = objectValue(dv, "colors", "default", "");
        // the colours a measure sets row by row (the format pane's fx)
        return { rows: rowsOf(this.cols), formats: formatsOf(this.cols), options, fills: fillsOfView(dv, MAX_ROWS) };
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutMekko(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        const [category, series, value] = this.cols;
        const share = { displayName: pick(this.locale, SHARE), value: formatNumber(hit.share, "0.0%", this.locale) };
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
            legend: this.shownText(text, "legend", k.name, k.label, o.showLegend !== false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const fr = this.locale.toLowerCase().startsWith("fr");
        const labels = card("labels", fr ? "Étiquettes de données" : "Data labels", [
            group("labels_group", fr ? "Étiquettes" : "Labels", [
                toggle("labels", "show", fr ? "Afficher" : "Show", objectValue(dv, "labels", "show", true)),
                number("labels", "fontSize", fr ? "Taille du texte" : "Text size", objectValue(dv, "labels", "fontSize", this.look().value), 8, 20),
            ]),
        ]);
        const legend = card("legend", fr ? "Légende" : "Legend", [
            group("legend_group", fr ? "Légende" : "Legend", [toggle("legend", "show", fr ? "Afficher" : "Show", objectValue(dv, "legend", "show", true)), this.legendPositionRow()]),
        ]);
        const columns = card("columns", fr ? "Colonnes" : "Columns", [
            group("columns_group", fr ? "Colonnes" : "Columns", [
                toggle("columns", "sort", fr ? "Les plus larges d'abord" : "Widest first", objectValue(dv, "columns", "sort", false)),
                toggle("columns", "widthAxis", fr ? "Axe des largeurs" : "Width axis", objectValue(dv, "columns", "widthAxis", false)),
            ]),
        ]);
        const k = this.look();
        const swatches: any[] = [];
        for (let i = 1; i <= SERIES_COLORS; i++) {
            swatches.push(color("colors", "series" + i, (fr ? "Série " : "Series ") + i, objectValue(dv, "colors", "series" + i, colorOf(k, i - 1))));
        }
        swatches.push(colorRule("colors", "default", fr ? "Couleur par défaut" : "Default color", objectValue(dv, "colors", "default", colorOf(k, 0))));
        const colors = card("colors", fr ? "Couleurs" : "Colors", [group("colors_group", fr ? "Couleurs" : "Colors", swatches)]);
        const valueAxis = card("valueAxis", fr ? "Axe Y" : "Y axis", [group("valueAxis_grid", fr ? "Quadrillage" : "Gridlines", this.gridRows())]);
        return this.pane([colors, labels, legend, columns, valueAxis], [this.plotAreaCard(), this.outlineCard()]) as any;
    }
}
