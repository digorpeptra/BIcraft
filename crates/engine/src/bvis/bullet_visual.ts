// The BIcraft Bullet chart (docs/formats/bicraft-visuals.md "Bullet chart"): a value against
// its target over qualitative bands, one bullet per category. The layout is in ./bullet.ts.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { Unit, optColor, optFlag, optNum, textAt } from "./common";
import { paneText } from "./spec";
import { Look, color as colorOf, lookOf, minimal } from "./runtime/style";
import { layout } from "./bullet";
import { BVisual, Def, rowTooltip } from "./host";
import { card, color, colorRule, group, number, toggle } from "./runtime/formatting";
import { pick } from "./runtime/strings";

const L = (locale: string, en: string, fr: string) => pick(locale, { en, fr });

const DEF: Def = {
    title: "BIcraft Bullet",
    roles: [
        { name: "category", en: "Category", fr: "Catégorie" },
        { name: "value", en: "Value", fr: "Valeur" },
        { name: "target", en: "Target", fr: "Cible" },
        { name: "bands", en: "Bands", fr: "Plages" },
        { name: "maximum", en: "Maximum", fr: "Maximum" },
        { name: "tooltips", en: "Tooltips", fr: "Info-bulles" },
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
        };
    },
    cards(o: any, locale: string) {
        const pct = (prop: string, en: string, fr: string, def: number) => number("bands", prop, L(locale, en, fr), optNum(o, "bands", prop, def, 0, 1000), 0, 1000);
        const k = lookOf(o.style, o.$theme);
        const value = optColor(o, "colors", "value", colorOf(k, 0));
        return [
            card("bands", L(locale, "Bands", "Plages"), [
                group("bands_group", L(locale, "Bands as % of the target (without band fields)", "Plages en % de la cible (sans champ de plage)"), [
                    pct("first", "First band", "Première plage", 60),
                    pct("second", "Second band", "Deuxième plage", 80),
                    pct("third", "Third band", "Troisième plage", 100),
                ]),
                group("bands_look", L(locale, "Band look", "Apparence des plages"), [
                    color("bands", "color", L(locale, "Band color", "Couleur des plages"), optColor(o, "bands", "color", value)),
                    number("bands", "opacity", L(locale, "Lowest band opacity (%)", "Opacité de la plage la plus basse (%)"), optNum(o, "bands", "opacity", 30, 0, 100), 0, 100),
                ]),
            ]),
            card("bar", L(locale, "Value bar", "Barre de valeur"), [
                group("bar_group", L(locale, "Value bar", "Barre de valeur"), [
                    number("bar", "thickness", L(locale, "Thickness (% of the bands' thickness)", "Épaisseur (% de l'épaisseur des plages)"), optNum(o, "bar", "thickness", 100 / 3, 5, 100), 5, 100),
                ]),
            ]),
            card("target", L(locale, "Target", "Cible"), [
                group("target_group", L(locale, "Target tick", "Repère de cible"), [
                    number("target", "width", L(locale, "Width (px)", "Largeur (px)"), optNum(o, "target", "width", minimal(k) ? 2 : 3, 1, 12), 1, 12),
                    number("target", "length", L(locale, "Length (% of the bands' thickness)", "Longueur (% de l'épaisseur des plages)"), optNum(o, "target", "length", 70, 10, 100), 10, 100),
                ]),
            ]),
            card("colors", L(locale, "Colors", "Couleurs"), [
                group("colors_group", L(locale, "Colors", "Couleurs"), [
                    colorRule("colors", "value", L(locale, "Value", "Valeur"), value),
                    color("colors", "target", L(locale, "Target", "Cible"), optColor(o, "colors", "target", k.label)),
                ]),
            ]),
            card("labels", L(locale, "Data labels", "Étiquettes de données"), [
                group("labels_group", L(locale, "Data labels", "Étiquettes de données"), [toggle("labels", "show", L(locale, "Show", "Afficher"), optFlag(o, "labels", "show", false))]),
            ]),
            card("style", L(locale, "Style", "Style"), [
                group("style_group", L(locale, "Style", "Style"), [toggle("style", "vertical", L(locale, "Vertical", "Vertical"), optFlag(o, "style", "vertical", false))]),
            ]),
        ];
    },
};

export class Visual extends BVisual {
    constructor(options: VisualConstructorOptions) {
        super(options, DEF);
    }
}
