// BIcraft Card (docs/formats/table-pack.md "Card"): the `IVisual` class. The roles category (one
// card per value) and values (up to 12 fields); ./card lays the cards out. A card selects its
// category value.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, RoleColumn, formatsOf, idOf, ownFormatsOf, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { MAX_FIELDS, layoutCard } from "./card";
import { TableVisual, roleColumns } from "./host";
import { Hit } from "./kit";
import { Drawn } from "./parts";
import { Card, card, dropdown, group, number, textInput } from "./runtime/formatting";
import { Look } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { TooltipItem } from "./runtime/tooltips";

const ALIGN = [["start", "Start"], ["center", "Center"], ["end", "End"]];
const POSITION = [["below", "Below"], ["above", "Above"]];

export class Visual extends TableVisual implements IVisual {
    private category: RoleColumn | null = null;
    private fields: RoleColumn[] = [];
    private tips: RoleColumn[] = [];

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-card");
    }

    protected title(): string {
        return this.say("BIcraft Card");
    }

    protected required() {
        return [{ role: "values", name: "Values" }];
    }

    protected input(dv: any): any {
        this.category = roleColumn(dv, "category");
        this.fields = roleColumns(dv, "values", MAX_FIELDS);
        this.tips = tooltipColumns(dv);
        const cols = [this.category as RoleColumn | null].concat(this.fields);
        return {
            rows: rowsOf(cols),
            formats: formatsOf(cols),
            own: ownFormatsOf(cols),
            names: this.fields.map((c) => c.name),
            categoryName: this.category ? this.category.name || " " : "",
            options: {
                cardColumns: this.value("layout", "columns", 0),
                cardAlign: this.value("layout", "align", ""),
                headingShow: this.value("heading", "show", true),
                headingText: this.value("heading", "text", ""),
                headingFamily: this.value("heading", "fontFamily", ""),
                headingSize: this.value("heading", "fontSize", NaN),
                headingColor: this.value("heading", "color", ""),
                cardTitleFamily: this.value("cardTitle", "fontFamily", ""),
                cardTitleSize: this.value("cardTitle", "fontSize", NaN),
                cardTitleColor: this.value("cardTitle", "color", ""),
                labelShow: this.value("categoryLabels", "show", true),
                labelPosition: this.value("categoryLabels", "position", "below"),
                labelFamily: this.value("categoryLabels", "fontFamily", ""),
                labelSize: this.value("categoryLabels", "fontSize", NaN),
                labelColor: this.value("categoryLabels", "color", ""),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Drawn {
        return layoutCard(input, w, h);
    }

    protected keyOf(hit: Hit): string {
        return String(hit.item);
    }

    protected point(hit: Hit): Point {
        let tip: TooltipItem[] = tipLine(this.category, hit.row, this.locale);
        this.fields.forEach((c, j) => {
            if (hit.field < 0 || hit.field === j) {
                tip = tip.concat(tipLine(c, hit.row, this.locale));
            }
        });
        return { id: this.category ? idOf(this.host, [this.category], hit.row) : undefined, tip: tip.concat(tooltipLines(this.tips, hit.row, this.locale)) };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        return { labels: this.shownText(text, "labels", 32, k.label, true) };
    }

    protected cards(k: Look): Card[] {
        const align = this.value("layout", "align", roleColumn(this.dataView, "category") ? "start" : "center");
        return [
            card("layout", this.say("Layout"), [
                group("layout_group", this.say("Layout"), [
                    number("layout", "columns", this.say("Cards per row (0: automatic)"), this.value("layout", "columns", 0), 0, 50),
                    dropdown("layout", "align", this.say("Alignment"), align, this.items(ALIGN)),
                ]),
            ]),
            this.textCard("heading", this.say("Title"), true, k.name + 2, k.label, [textInput("heading", "text", this.say("Text"), this.value("heading", "text", ""))]),
            this.textCard("cardTitle", this.say("Card titles"), null, k.name + 1, k.label, []),
            // the text cards' Value joins this one
            card("labels", this.say("Value"), []),
            this.textCard("categoryLabels", this.say("Labels"), true, k.name, k.text, [
                dropdown("categoryLabels", "position", this.say("Position"), this.value("categoryLabels", "position", "below"), this.items(POSITION)),
            ]),
        ];
    }
}
