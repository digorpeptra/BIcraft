// BIcraft Venn (docs/formats/chart-pack.md "Venn diagram"): the `IVisual` class. The roles item
// and set give the membership table; ./venn lays out the four largest sets. A circle selects
// its set (and cross-filters the page); a region's count shows which sets it holds.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, formatsOf, idOf, outlineOptions, namesOfColumns, roleColumn, rowsOf, tipLine } from "./base";
import { Hit, Out, cellText, optNum } from "./kit";
import { TextShown } from "./runtime/textsettings";
import { Look, color as colorOf } from "./runtime/style";
import { layoutVenn } from "./venn";
import { MAX_ROWS } from "./runtime/cuts";
import { objectValue } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { card, color, dropdown, group, number, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";

const ITEMS = "Items";
const REGION = "Region";

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    /** The drawn sets' names, by drawn index. */
    private sets: string[] = [];
    /** The rows of each set name (a circle selects all of them). */
    private members: { [set: string]: number[] } = {};

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-venn");
    }

    protected title(): string {
        return "BIcraft Venn";
    }

    protected required() {
        return [
            { role: "item", label: "Item" },
            { role: "set", label: "Set" },
        ];
    }

    protected input(dv: any): any {
        this.cols = [roleColumn(dv, "item"), roleColumn(dv, "set")];
        return {
            rows: rowsOf(this.cols),
            formats: formatsOf(this.cols),
            names: namesOfColumns(this.cols),
            options: {
                // no colour set: the layout takes the look's
                color1: objectValue(dv, "sets", "color1", ""),
                color2: objectValue(dv, "sets", "color2", ""),
                color3: objectValue(dv, "sets", "color3", ""),
                color4: objectValue(dv, "sets", "color4", ""),
                proportional: objectValue(dv, "sets", "proportional", false),
                manySets: objectValue(dv, "sets", "many", "matrix"),
                comboColor: objectValue(dv, "sets", "comboColor", ""),
                emptyDotColor: objectValue(dv, "sets", "emptyDotColor", ""),
                showCounts: objectValue(dv, "labels", "show", true),
                legendPosition: objectValue(dv, "legend", "position", "Top"),
                legendAlign: objectValue(dv, "legend", "align", ""),
                legendTitleShow: objectValue(dv, "legend", "showTitle", false),
                legendTitle: objectValue(dv, "legend", "titleText", ""),
                // unset: the look's text size, as report.render draws it
                fontSize: objectValue(dv, "labels", "fontSize", NaN),
                ...outlineOptions(dv),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Out {
        const out = layoutVenn(input, w, h);
        this.sets = [];
        this.members = {};
        const rows: any[] = Array.isArray(input.rows) ? input.rows : [];
        for (let r = 0; r < rows.length && r < MAX_ROWS; r++) {
            const name = rows[r] ? cellText(rows[r][1]) : "";
            if (name !== "") {
                (this.members[name] = this.members[name] || []).push(r);
            }
        }
        for (const hit of out.hits) {
            if (typeof hit.set === "number") {
                const r = input.rows[hit.row];
                this.sets[hit.set] = r ? cellText(r[1]) : "";
            }
        }
        return out;
    }

    protected point(hit: Hit): Point | null {
        const items = { displayName: word(this.locale, ITEMS), value: formatValue(hit.n, "#,0", this.locale) };
        if (typeof hit.set === "number") {
            // the host gives one identity per row (item and set), so a set is all its rows
            // (seen in Power BI Desktop 2.159.1231.0: the first row's id selected one item)
            const name = this.sets[hit.set] || "";
            const rows = this.members[name] || [hit.row];
            const ids = rows.map((r) => idOf(this.host, [this.cols[1]], r)).filter((id) => id !== undefined);
            const id = ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids;
            return { id, tip: tipLine(this.cols[1], hit.row, this.locale).concat([items]) };
        }
        const inside: string[] = [];
        const outside: string[] = [];
        for (let j = 0; j < this.sets.length; j++) {
            (hit.region & (1 << j) ? inside : outside).push(this.sets[j]);
        }
        const name = inside.join(" ∩ ") + (outside.length > 0 ? ` (${word(this.locale, "not {0}", outside.join(", "))})` : "");
        return { id: undefined, tip: [{ displayName: word(this.locale, REGION), value: name }, items] };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 24, 12 + k.value - 10), k.label, o.showCounts !== false),
            legend: this.shownText(text, "legend", k.name, k.label, true),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const k = this.look();
        const sets = card("sets", L("Sets"), [
            group("sets_group", L("Colors"), [
                color("sets", "color1", L("First set"), objectValue(dv, "sets", "color1", colorOf(k, 0))),
                color("sets", "color2", L("Second set"), objectValue(dv, "sets", "color2", colorOf(k, 1))),
                color("sets", "color3", L("Third set"), objectValue(dv, "sets", "color3", colorOf(k, 2))),
                color("sets", "color4", L("Fourth set"), objectValue(dv, "sets", "color4", colorOf(k, 3))),
                toggle("sets", "proportional", L("Areas as the counts (two sets)"), objectValue(dv, "sets", "proportional", false)),
                dropdown("sets", "many", L("Five sets or more"), objectValue(dv, "sets", "many", "matrix") === "largest" ? "largest" : "matrix", [
                    { value: "matrix", displayName: L("Combination matrix") },
                    { value: "largest", displayName: L("Four largest sets") },
                ]),
                color("sets", "comboColor", L("Combination bars"), objectValue(dv, "sets", "comboColor", k.text)),
                color("sets", "emptyDotColor", L("Dots of the sets left out"), objectValue(dv, "sets", "emptyDotColor", k.grid)),
            ]),
        ]);
        const labels = card("labels", L("Counts"), [
            group("labels_group", L("Counts"), [
                toggle("labels", "show", L("Show"), objectValue(dv, "labels", "show", true)),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", 12 + k.value - 10), 8, 24),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [group("legend_group", L("Legend"), [...this.legendRows()])]);
        return this.pane([sets, labels, legend], [this.outlineCard()]) as any;
    }
}
