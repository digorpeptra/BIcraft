// The BIcraft Histogram (docs/formats/bicraft-visuals.md "Histogram"): the values of a numeric
// column, weighted by a frequency measure, counted in bins. The layout is in ./histogram.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Data, Unit, col, optColor, optFlag, optInt, optNum, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf, mix } from "./runtime/style";
import { MAX_BINS, layout } from "./histogram";
import { BVisual, Def, axisCard } from "./host";
import { formatValue } from "./runtime/format";
import { card, color, group, number, toggle } from "./runtime/formatting";
import { pick } from "./runtime/strings";
import { TooltipItem } from "./runtime/tooltips";

const L = (locale: string, en: string, fr: string) => pick(locale, { en, fr });

const DEF: Def = {
    title: "BIcraft Histogram",
    roles: [
        { name: "values", en: "Values", fr: "Valeurs" },
        { name: "frequency", en: "Frequency", fr: "Fréquence" },
    ],
    required: ["values"],
    idRole: "values",
    layout,
    tooltip(d: Data, u: Unit, locale: string): TooltipItem[] {
        const vc = col(d, "values", 0);
        const fc = col(d, "frequency", 0);
        const f = vc ? vc.format : "";
        const count = fc ? fc.name : L(locale, "Count", "Nombre");
        const cumulative = u.stats[3] === 1;
        const out: TooltipItem[] = [
            { displayName: vc ? vc.name : L(locale, "Bin", "Intervalle"), value: `${formatValue(u.stats[0], f, locale)} – ${formatValue(u.stats[1], f, locale)}` },
            { displayName: cumulative ? count + L(locale, " (cumulative)", " (cumulé)") : count, value: formatValue(u.stats[2], fc ? fc.format : "", locale) },
        ];
        if (u.stats.length > 4) {
            // the bar's height under bins.density: a density, or a share of the total when cumulative
            out.push({ displayName: cumulative ? L(locale, "Share of the total", "Part du total") : L(locale, "Density", "Densité"), value: formatValue(u.stats[4], "", locale) });
        }
        return out;
    },
    idRows: (u: Unit) => u.rows,
    shown(o: any, k: Look) {
        return {
            labels: paneText(textAt(o, "labels", k.value, k.label), optFlag(o, "labels", "show", false), false),
            x: paneText(textAt(o, "x", k.tick, k.text), true, false),
            y: paneText(textAt(o, "y", k.tick, k.text), true, false),
        };
    },
    cards(o: any, locale: string) {
        const k = lookOf(o.style, o.$theme);
        const fill = optColor(o, "colors", "fill", colorOf(k, 0));
        return [
            card("bins", L(locale, "Bins", "Intervalles"), [
                group("bins_group", L(locale, "Bins", "Intervalles"), [
                    number("bins", "count", L(locale, "Number of bins", "Nombre d'intervalles"), optInt(o, "bins", "count", 10, 1, MAX_BINS), 1, MAX_BINS),
                    number("bins", "size", L(locale, "Bin size (0: from the number of bins)", "Largeur d'un intervalle (0 : d'après leur nombre)"), optNum(o, "bins", "size", 0, 0, 1e15), 0),
                    toggle("bins", "cumulative", L(locale, "Cumulative", "Cumulé"), optFlag(o, "bins", "cumulative", false)),
                    toggle("bins", "density", L(locale, "Density", "Densité"), optFlag(o, "bins", "density", false)),
                    toggle("bins", "curve", L(locale, "Density curve", "Courbe de densité"), optFlag(o, "bins", "curve", false)),
                ]),
            ]),
            card("colors", L(locale, "Colors", "Couleurs"), [
                group("colors_group", L(locale, "Colors", "Couleurs"), [
                    color("colors", "fill", L(locale, "Bars", "Barres"), fill),
                    color("colors", "curve", L(locale, "Density curve", "Courbe de densité"), optColor(o, "colors", "curve", mix(fill, "#000000", 0.35))),
                    color("colors", "grid", L(locale, "Gridlines", "Quadrillage"), optColor(o, "colors", "grid", k.grid)),
                ]),
            ]),
            card("labels", L(locale, "Data labels", "Étiquettes de données"), [
                group("labels_group", L(locale, "Data labels", "Étiquettes de données"), [toggle("labels", "show", L(locale, "Show", "Afficher"), optFlag(o, "labels", "show", false))]),
            ]),
            axisCard(o, locale, true),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
