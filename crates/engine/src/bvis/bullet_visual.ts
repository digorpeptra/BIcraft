// The BIcraft Bullet chart (docs/formats/bicraft-visuals.md "Bullet chart"): a value against
// its target over qualitative bands, one bullet per category. The layout is in ./bullet.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Unit, optColor, optFlag, optNum, textAt } from "./common";
import { paneText } from "./spec";
import { Look, bold, color as colorOf, lookOf, targetWidth } from "./runtime/style";
import { layout } from "./bullet";
import { BVisual, Def, axisCard, outlineCard, plotCard, rowTooltip, titlePane } from "./host";
import { card, color, colorRule, group, number, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";

const DEF: Def = {
    title: "BIcraft Bullet",
    roles: [
        { name: "category", label: "Category" },
        { name: "value", label: "Value" },
        { name: "target", label: "Target" },
        { name: "bands", label: "Bands" },
        { name: "maximum", label: "Maximum" },
        { name: "tooltips", label: "Tooltips" },
    ],
    required: ["value"],
    idRole: "category",
    layout,
    tooltip: rowTooltip,
    idRows: (u: Unit) => u.rows,
    shown(o: any, k: Look) {
        return {
            labels: paneText(textAt(o, "labels", k.value, k.label), optFlag(o, "labels", "show", false), false),
            x: paneText(textAt(o, "x", optFlag(o, "style", "vertical", false) ? k.tick : k.name, k.label), true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), true, false),
            xTitle: titlePane(o, "xTitle", "x", k, false),
            yTitle: titlePane(o, "yTitle", "y", k, false),
        };
    },
    cards(o: any, locale: string) {
        const pct = (prop: string, name: string, def: number) => number("bands", prop, word(locale, name), optNum(o, "bands", prop, def, 0, 1000), 0, 1000);
        const k = lookOf(o.style, o.$theme);
        const value = optColor(o, "colors", "value", colorOf(k, 0));
        return [
            card("bands", word(locale, "Bands"), [
                group("bands_group", word(locale, "Bands as % of the target (without band fields)"), [
                    pct("first", "First band", 60),
                    pct("second", "Second band", 80),
                    pct("third", "Third band", 100),
                ]),
                group("bands_look", word(locale, "Band look"), [
                    color("bands", "color", word(locale, "Band color"), optColor(o, "bands", "color", bold(k) ? colorOf(k, 1) : value)),
                    number("bands", "opacity", word(locale, "Lowest band opacity (%)"), optNum(o, "bands", "opacity", 30, 0, 100), 0, 100),
                ]),
            ]),
            card("bar", word(locale, "Value bar"), [
                group("bar_group", word(locale, "Value bar"), [
                    number("bar", "thickness", word(locale, "Thickness (% of the bands' thickness)"), optNum(o, "bar", "thickness", 100 / 3, 5, 100), 5, 100),
                ]),
            ]),
            card("target", word(locale, "Target"), [
                group("target_group", word(locale, "Target tick"), [
                    number("target", "width", word(locale, "Width (px)"), optNum(o, "target", "width", targetWidth(k), 1, 12), 1, 12),
                    number("target", "length", word(locale, "Length (% of the bands' thickness)"), optNum(o, "target", "length", 70, 10, 100), 10, 100),
                ]),
            ]),
            card("colors", word(locale, "Colors"), [
                group("colors_group", word(locale, "Colors"), [
                    colorRule("colors", "value", word(locale, "Value"), value),
                    color("colors", "target", word(locale, "Target"), optColor(o, "colors", "target", k.label)),
                    color("colors", "grid", word(locale, "Gridlines"), optColor(o, "colors", "grid", k.grid)),
                ]),
            ]),
            axisCard(o, locale, false),
            plotCard(o, locale),
            outlineCard(o, locale),
            card("labels", word(locale, "Data labels"), [
                group("labels_group", word(locale, "Data labels"), [toggle("labels", "show", word(locale, "Show"), optFlag(o, "labels", "show", false))]),
            ]),
            card("style", word(locale, "Style"), [
                group("style_group", word(locale, "Style"), [toggle("style", "vertical", word(locale, "Vertical"), optFlag(o, "style", "vertical", false))]),
            ]),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
