// The BIcraft Dumbbell and slope chart (docs/formats/bicraft-visuals.md "Dumbbell and slope
// chart"): two measures per category, as dumbbells or as a slope chart. The layout is in
// ./dumbbell.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Unit, optColor, optFlag, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf } from "./runtime/style";
import { colorsOf, layout } from "./dumbbell";
import { BVisual, Def, axisCard, rowTooltip } from "./host";
import { card, color, colorRule, group, toggle } from "./runtime/formatting";
import { pick } from "./runtime/strings";

const L = (locale: string, en: string, fr: string) => pick(locale, { en, fr });

const DEF: Def = {
    title: "BIcraft Dumbbell",
    roles: [
        { name: "category", en: "Category", fr: "Catégorie" },
        { name: "start", en: "Start", fr: "Début" },
        { name: "end", en: "End", fr: "Fin" },
        { name: "tooltips", en: "Tooltips", fr: "Info-bulles" },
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
            legend: paneText(textAt(o, "legend", k.name, k.text), true, false),
        };
    },
    cards(o: any, locale: string) {
        return [
            card("style", L(locale, "Style", "Style"), [
                group("style_group", L(locale, "Style", "Style"), [toggle("style", "slope", L(locale, "Slope chart", "Graphique de pente"), optFlag(o, "style", "slope", false))]),
            ]),
            card("colors", L(locale, "Colors", "Couleurs"), [
                group("colors_group", L(locale, "Colors", "Couleurs"), [
                    colorRule("colors", "start", L(locale, "Start", "Début"), colorsOf(o, lookOf(o.style, o.$theme)).start),
                    colorRule("colors", "end", L(locale, "End", "Fin"), colorsOf(o, lookOf(o.style, o.$theme)).end),
                    color("colors", "line", L(locale, "Line", "Ligne"), colorsOf(o, lookOf(o.style, o.$theme)).line),
                    color("colors", "grid", L(locale, "Gridlines", "Quadrillage"), colorsOf(o, lookOf(o.style, o.$theme)).grid),
                ]),
            ]),
            card("labels", L(locale, "Data labels", "Étiquettes de données"), [
                group("labels_group", L(locale, "Data labels", "Étiquettes de données"), [toggle("labels", "show", L(locale, "Show", "Afficher"), optFlag(o, "labels", "show", true))]),
            ]),
            axisCard(o, locale, false),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
