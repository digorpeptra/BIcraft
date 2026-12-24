// The BIcraft Box plot (docs/formats/bicraft-visuals.md "Box plot"): the distribution of a
// measure over the items of a column, one box per category. The layout is in ./box_plot.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { layout } from "./box_plot";
import { Data, Unit, col, labelOf, optColor, optFlag, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf, minimal, mix } from "./runtime/style";
import { BVisual, Def, axisCard, plotCard, titlePane } from "./host";
import { formatValue } from "./runtime/format";
import { card, color, group, toggle } from "./runtime/formatting";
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
        return {
            labels: paneText(textAt(o, "labels", k.value, k.label), false, false),
            x: paneText(textAt(o, "x", k.tick, k.text), true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), true, false),
            xTitle: titlePane(o, "xTitle", "x", k, false),
            yTitle: titlePane(o, "yTitle", "y", k, optFlag(o, "axis", "title", false)),
        };
    },
    cards(o: any, locale: string) {
        const k = lookOf(o.style, o.$theme);
        const fill = optColor(o, "colors", "fill", colorOf(k, 0));
        return [
            card("box", word(locale, "Boxes"), [
                group("box_group", word(locale, "Boxes"), [
                    toggle("box", "mean", word(locale, "Show the mean"), optFlag(o, "box", "mean", true)),
                    toggle("box", "outliers", word(locale, "Show outliers"), optFlag(o, "box", "outliers", true)),
                    toggle("box", "horizontal", word(locale, "Horizontal"), optFlag(o, "box", "horizontal", false)),
                    toggle("box", "notch", word(locale, "Notches"), optFlag(o, "box", "notch", false)),
                    toggle("box", "violin", word(locale, "Violins"), optFlag(o, "box", "violin", false)),
                ]),
            ]),
            card("colors", word(locale, "Colors"), [
                group("colors_group", word(locale, "Colors"), [
                    color("colors", "fill", word(locale, "Boxes"), fill),
                    color("colors", "median", word(locale, "Median"), optColor(o, "colors", "median", minimal(k) ? fill : mix(fill, "#000000", 0.25))),
                    color("colors", "mean", word(locale, "Mean"), optColor(o, "colors", "mean", k.label)),
                    color("colors", "outliers", word(locale, "Outliers"), optColor(o, "colors", "outliers", fill)),
                    color("colors", "grid", word(locale, "Gridlines"), optColor(o, "colors", "grid", k.grid)),
                ]),
            ]),
            axisCard(o, locale),
            plotCard(o, locale),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
