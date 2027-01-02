// The BIcraft Histogram (docs/formats/bicraft-visuals.md "Histogram"): the values of a numeric
// column, weighted by a frequency measure, counted in bins. The layout is in ./histogram.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Data, Unit, col, optChoice, optColor, optFlag, optInt, optNum, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf } from "./runtime/style";
import { MAX_BINS, TIMES, curveInk, durationText, layout, notWhole, secondsOf } from "./histogram";
import { BVisual, Def, axisCard, outlineCard, plotCard, titlePane } from "./host";
import { formatValue } from "./runtime/format";
import { card, color, dropdown, group, number, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const DEF: Def = {
    title: "BIcraft Histogram",
    roles: [
        { name: "values", label: "Values" },
        { name: "frequency", label: "Frequency" },
    ],
    required: ["values"],
    idRole: "values",
    layout,
    tooltip(d: Data, u: Unit, locale: string, o?: any): TooltipItem[] {
        const vc = col(d, "values", 0);
        const fc = col(d, "frequency", 0);
        const f = vc ? vc.format : "";
        const time = secondsOf(optChoice(o, "bins", "time", TIMES));
        const fine = time > 0 && (notWhole((u.stats[0] * time) / 60) || notWhole((u.stats[1] * time) / 60));
        const end = (v: number) => (time > 0 ? durationText(v * time, fine) : formatValue(v, f, locale));
        const count = fc ? fc.name : word(locale, "Count");
        const cumulative = u.stats[3] === 1;
        const out: TooltipItem[] = [
            { displayName: vc ? vc.name : word(locale, "Bin"), value: `${end(u.stats[0])} – ${end(u.stats[1])}` },
            { displayName: cumulative ? word(locale, "{0} (cumulative)", count) : count, value: formatValue(u.stats[2], fc ? fc.format : "", locale) },
        ];
        if (u.stats.length > 4) {
            // the bar's height under bins.density: a density, or a share of the total when cumulative
            out.push({ displayName: cumulative ? word(locale, "Share of the total") : word(locale, "Density"), value: formatValue(u.stats[4], "", locale) });
        }
        return out;
    },
    idRows: (u: Unit) => u.rows,
    shown(o: any, k: Look) {
        return {
            labels: paneText(textAt(o, "labels", k.value, k.label), optFlag(o, "labels", "show", false), false),
            x: paneText(textAt(o, "x", k.tick, k.text), true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), true, false),
            xTitle: titlePane(o, "xTitle", "x", k, optFlag(o, "axis", "title", false)),
            yTitle: titlePane(o, "yTitle", "y", k, false),
        };
    },
    cards(o: any, locale: string) {
        const k = lookOf(o.style, o.$theme);
        const fill = optColor(o, "colors", "fill", colorOf(k, 0));
        return [
            card("bins", word(locale, "Bins"), [
                group("bins_group", word(locale, "Bins"), [
                    number("bins", "count", word(locale, "Number of bins"), optInt(o, "bins", "count", 10, 1, MAX_BINS), 1, MAX_BINS),
                    number("bins", "size", word(locale, "Bin size (0: from the number of bins)"), optNum(o, "bins", "size", 0, 0, 1e15), 0),
                    dropdown("bins", "time", word(locale, "Durations in"), optChoice(o, "bins", "time", TIMES), [
                        { value: "none", displayName: word(locale, "None") },
                        { value: "days", displayName: word(locale, "Days") },
                        { value: "hours", displayName: word(locale, "Hours") },
                        { value: "minutes", displayName: word(locale, "Minutes") },
                        { value: "seconds", displayName: word(locale, "Seconds") },
                    ]),
                    toggle("bins", "cumulative", word(locale, "Cumulative"), optFlag(o, "bins", "cumulative", false)),
                    toggle("bins", "density", word(locale, "Density"), optFlag(o, "bins", "density", false)),
                    toggle("bins", "curve", word(locale, "Density curve"), optFlag(o, "bins", "curve", false)),
                ]),
            ]),
            card("colors", word(locale, "Colors"), [
                group("colors_group", word(locale, "Colors"), [
                    color("colors", "fill", word(locale, "Bars"), fill),
                    color("colors", "curve", word(locale, "Density curve"), optColor(o, "colors", "curve", curveInk(k, fill))),
                    color("colors", "grid", word(locale, "Gridlines"), optColor(o, "colors", "grid", k.grid)),
                ]),
            ]),
            card("labels", word(locale, "Data labels"), [
                group("labels_group", word(locale, "Data labels"), [toggle("labels", "show", word(locale, "Show"), optFlag(o, "labels", "show", false))]),
            ]),
            axisCard(o, locale),
            plotCard(o, locale),
            outlineCard(o, locale),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
