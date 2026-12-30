// The BIcraft Dumbbell and slope chart (docs/formats/bicraft-visuals.md "Dumbbell and slope
// chart"): two measures per category, as dumbbells or as a slope chart. The layout is in
// ./dumbbell.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Unit, optColor, optFlag, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf } from "./runtime/style";
import { colorsOf, layout, legendAt, legendTitleText } from "./dumbbell";
import { BVisual, Def, axisCard, outlineCard, plotCard, rowTooltip, titlePane } from "./host";
import { alignment, card, color, colorRule, dropdown, group, textInput, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";

const DEF: Def = {
    title: "BIcraft Dumbbell",
    roles: [
        { name: "category", label: "Category" },
        { name: "start", label: "Start" },
        { name: "end", label: "End" },
        { name: "tooltips", label: "Tooltips" },
    ],
    required: ["category", "start", "end"],
    idRole: "category",
    layout,
    tooltip: rowTooltip,
    idRows: (u: Unit) => u.rows,
    shown(o: any, k: Look) {
        return {
            labels: paneText(textAt(o, "labels", optFlag(o, "style", "slope", false) ? k.tick : k.value, k.label), optFlag(o, "labels", "show", true), false),
            x: paneText(textAt(o, "x", k.name, k.label), true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), true, false),
            xTitle: titlePane(o, "xTitle", "x", k, false),
            yTitle: titlePane(o, "yTitle", "y", k, false),
            legend: paneText(textAt(o, "legend", k.name, k.text), true, false),
        };
    },
    cards(o: any, locale: string) {
        return [
            card("style", word(locale, "Style"), [
                group("style_group", word(locale, "Style"), [toggle("style", "slope", word(locale, "Slope chart"), optFlag(o, "style", "slope", false))]),
            ]),
            card("colors", word(locale, "Colors"), [
                group("colors_group", word(locale, "Colors"), [
                    colorRule("colors", "start", word(locale, "Start"), colorsOf(o, lookOf(o.style, o.$theme)).start),
                    colorRule("colors", "end", word(locale, "End"), colorsOf(o, lookOf(o.style, o.$theme)).end),
                    color("colors", "line", word(locale, "Line"), colorsOf(o, lookOf(o.style, o.$theme)).line),
                    color("colors", "grid", word(locale, "Gridlines"), colorsOf(o, lookOf(o.style, o.$theme)).grid),
                ]),
            ]),
            card("labels", word(locale, "Data labels"), [
                group("labels_group", word(locale, "Data labels"), [toggle("labels", "show", word(locale, "Show"), optFlag(o, "labels", "show", true))]),
            ]),
            axisCard(o, locale),
            plotCard(o, locale),
            outlineCard(o, locale),
            card("legend", word(locale, "Legend"), [
                group("legend_group", word(locale, "Legend"), [
                    dropdown("legend", "position", word(locale, "Position"), legendAt(o), [
                        { value: "Top", displayName: word(locale, "Top") },
                        { value: "Bottom", displayName: word(locale, "Bottom") },
                        { value: "Left", displayName: word(locale, "Left") },
                        { value: "Right", displayName: word(locale, "Right") },
                    ]),
                    alignment(locale, o && o.legend ? o.legend.align : "", "start"),
                    toggle("legend", "showTitle", word(locale, "Title"), optFlag(o, "legend", "showTitle", false)),
                    textInput("legend", "titleText", word(locale, "Title text"), legendTitleText(o)),
                ]),
            ]),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
