// The BIcraft Box plot (docs/formats/bicraft-visuals.md "Box plot"): the distribution of a
// measure over the items of a column, one box per category. The layout is in ./box_plot.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { ORDERS, SHAPES, layout, medianInk } from "./box_plot";
import { rampAt, rampOf } from "./box_spread";
import { Data, Unit, col, labelOf, optChoice, optColor, optFlag, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf } from "./runtime/style";
import { BVisual, Def, axisCard, plotCard, titlePane } from "./host";
import { formatValue } from "./runtime/format";
import { card, color, dropdown, group, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const DEF: Def = {
    title: "BIcraft Box Plot",
    roles: [
        { name: "category", label: "Category" },
        { name: "sample", label: "Sample" },
        { name: "value", label: "Value" },
    ],
    required: ["sample", "value"],
    idRole: "category",
    layout,
    tooltip(d: Data, u: Unit, locale: string): TooltipItem[] {
        const cat = col(d, "category", 0);
        const vc = col(d, "value", 0);
        const f = vc ? vc.format : "";
        const v = (name: string, x: number) => ({ displayName: word(locale, name), value: formatValue(x, f, locale) });
        const s = u.stats;
        const out: TooltipItem[] = [];
        if (cat && u.rows.length > 0) {
            out.push({ displayName: cat.name, value: labelOf(cat, u.rows[0]) });
        }
        out.push({ displayName: word(locale, "Count"), value: formatValue(s[0], "", locale) });
        out.push(v("Maximum", s[5]), v("Third quartile", s[4]), v("Median", s[3]));
        out.push(v("First quartile", s[2]), v("Minimum", s[1]), v("Mean", s[6]));
        out.push({ displayName: word(locale, "Outliers"), value: formatValue(s[7], "", locale) });
        return out;
    },
    // a box is one category value: the host gives one identity per row (category and sample),
    // so the box selects all its rows (seen in Power BI Desktop 2.159.1231.0: the first row's id
    // selected one sample)
    idRows: (u: Unit) => u.rows,
    shown(o: any, k: Look) {
        // the figures and the scale the ranges and the values draw when no option says so
        const shape = optChoice(o, "box", "shape", SHAPES);
        const names = shape === "boxes" ? textAt(o, "x", k.tick, k.text) : textAt(o, "x", k.name, k.label);
        return {
            labels: paneText(textAt(o, "labels", k.value, k.label), shape !== "boxes", false),
            x: paneText(names, true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), shape !== "ranges", false),
            xTitle: titlePane(o, "xTitle", "x", k, false),
            yTitle: titlePane(o, "yTitle", "y", k, optFlag(o, "axis", "title", false)),
        };
    },
    cards(o: any, locale: string) {
        const k = lookOf(o.style, o.$theme);
        const fill = optColor(o, "colors", "fill", colorOf(k, 0));
        const ramp = rampOf(o, k, fill);
        const shape = optChoice(o, "box", "shape", SHAPES);
        const shapes = [
            { value: "boxes", displayName: word(locale, "Boxes") },
            { value: "ranges", displayName: word(locale, "Lowest and highest") },
            { value: "values", displayName: word(locale, "Each value") },
        ];
        const orders = [
            { value: "data", displayName: word(locale, "As in the data") },
            { value: "highest", displayName: word(locale, "Highest value") },
            { value: "lowest", displayName: word(locale, "Lowest value") },
        ];
        const centers = [
            { value: "median", displayName: word(locale, "Median") },
            { value: "mean", displayName: word(locale, "Mean") },
        ];
        return [
            card("box", word(locale, "Boxes"), [
                group("box_group", word(locale, "Boxes"), [
                    dropdown("box", "shape", word(locale, "Shape"), shape, shapes),
                    dropdown("box", "order", word(locale, "Order of the boxes"), optChoice(o, "box", "order", ORDERS), orders),
                    toggle("box", "mean", word(locale, "Show the mean"), optFlag(o, "box", "mean", true)),
                    toggle("box", "outliers", word(locale, "Show outliers"), optFlag(o, "box", "outliers", true)),
                    toggle("box", "horizontal", word(locale, "Horizontal"), optFlag(o, "box", "horizontal", false)),
                    toggle("box", "notch", word(locale, "Notches"), optFlag(o, "box", "notch", false)),
                    toggle("box", "violin", word(locale, "Violins"), optFlag(o, "box", "violin", false)),
                    dropdown("box", "center", word(locale, "Value marked in the middle"), optChoice(o, "box", "center", ["median", "mean"]), centers),
                    toggle("box", "key", word(locale, "Explain the marks"), optFlag(o, "box", "key", true)),
                ]),
            ]),
            card("colors", word(locale, "Colors"), [
                group("colors_group", word(locale, "Colors"), [
                    color("colors", "fill", word(locale, "Boxes"), fill),
                    color("colors", "median", word(locale, "Median"), optColor(o, "colors", "median", medianInk(k, fill))),
                    color("colors", "mean", word(locale, "Mean"), optColor(o, "colors", "mean", k.label)),
                    color("colors", "outliers", word(locale, "Outliers"), optColor(o, "colors", "outliers", fill)),
                    color("colors", "low", word(locale, "Lowest value"), ramp.low),
                    color("colors", "middle", word(locale, "Middle of the scale"), rampAt(ramp, 0.5)),
                    color("colors", "high", word(locale, "Highest value"), ramp.high),
                    color("colors", "grid", word(locale, "Gridlines"), optColor(o, "colors", "grid", k.grid)),
                ]),
            ]),
            axisCard(o, locale, shape !== "ranges"),
            plotCard(o, locale),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
