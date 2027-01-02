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
import { MAX_ROWS } from "./runtime/cuts";
import { flagOf } from "./runtime/data";
import { fillsOfView } from "./runtime/fills";
import { Card, card, color, colorMeasure, colorRule, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { Look, bold, color as ink } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { TooltipItem } from "./runtime/tooltips";

const ALIGN = [["start", "Start"], ["center", "Center"], ["end", "End"]];
const FIRST = [["highest", "Highest value"], ["lowest", "Lowest value"]];
const POSITION = [["below", "Below"], ["above", "Above"]];

export class Visual extends TableVisual implements IVisual {
    private category: RoleColumn | null = null;
    private fields: RoleColumn[] = [];
    private previous: RoleColumn | null = null;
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
        this.previous = roleColumn(dv, "previous");
        this.tips = tooltipColumns(dv);
        const cols = [this.category as RoleColumn | null].concat(this.fields);
        return {
            rows: rowsOf(cols),
            formats: formatsOf(cols),
            own: ownFormatsOf(cols),
            fills: fillsOfView(dv, MAX_ROWS),
            names: this.fields.map((c) => c.name),
            // the value a ranking compares with, row by row
            previous: this.previous ? rowsOf([this.category, this.previous]).map((r) => r[1]) : undefined,
            categoryName: this.category ? this.category.name || " " : "",
            options: {
                cardColumns: this.value("layout", "columns", 0),
                cardAlign: this.value("layout", "align", ""),
                cardFill: this.value("cards", "background", ""),
                valueColor: this.value("cards", "valueColor", ""),
                accentShow: flagOf(dv, "cards", "accentShow"),
                accentColor: this.value("cards", "accentColor", ""),
                cardGap: this.value("cards", "spacing", NaN),
                cardPadding: this.value("cards", "padding", NaN),
                rankShow: this.value("ranking", "show", false),
                rankOrder: this.value("ranking", "first", "highest"),
                rankGap: this.value("ranking", "gap", true),
                rankUp: this.value("ranking", "wonColor", ""),
                rankDown: this.value("ranking", "lostColor", ""),
                outlineShow: this.value("outline", "show", false),
                outlineColor: this.value("outline", "color", ""),
                outlineWidth: this.value("outline", "width", NaN),
                headingShow: this.value("heading", "show", true),
                headingText: this.value("heading", "text", ""),
                ...this.font("heading", "heading"),
                ...this.font("cardTitle", "cardTitle"),
                labelShow: this.value("categoryLabels", "show", true),
                labelPosition: this.value("categoryLabels", "position", "below"),
                ...this.font("label", "categoryLabels"),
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
        if (typeof hit.rank === "string") {
            // a ranking's row: its rank and the one before
            tip.push({ displayName: this.say("Rank"), value: hit.rank });
            if (typeof hit.was === "number") {
                tip.push({ displayName: this.say("Previous rank"), value: String(hit.was) });
            }
        }
        this.fields.forEach((c, j) => {
            if (hit.field < 0 || hit.field === j) {
                tip = tip.concat(tipLine(c, hit.row, this.locale));
            }
        });
        tip = tip.concat(tipLine(this.previous, hit.row, this.locale));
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
            card("cards", this.say("Cards"), [
                group("cards_group", this.say("Cards"), [
                    color("cards", "background", this.say("Background color"), this.value("cards", "background", k.surface)),
                    // (a rule is evaluated card by card, or once for a single card)
                    (roleColumn(this.dataView, "category") ? colorRule : colorMeasure)("cards", "valueColor", this.say("Color of the value"), this.value("cards", "valueColor", this.shownText(this.text(), "labels", 32, k.label, true).color)),
                    toggle("cards", "accentShow", this.say("Accent bar"), this.value("cards", "accentShow", false)),
                    color("cards", "accentColor", this.say("Color of the accent bar"), this.value("cards", "accentColor", ink(k, 0))),
                    number("cards", "spacing", this.say("Spacing"), this.value("cards", "spacing", 8), 0, 40),
                    number("cards", "padding", this.say("Inner margin"), this.value("cards", "padding", 8), 0, 60),
                ]),
            ]),
            card("ranking", this.say("Ranking"), [
                group("ranking_group", this.say("Ranking"), [
                    toggle("ranking", "show", this.say("Show"), this.value("ranking", "show", false)),
                    dropdown("ranking", "first", this.say("First place"), this.value("ranking", "first", "highest"), this.items(FIRST)),
                    toggle("ranking", "gap", this.say("Gap to the first"), this.value("ranking", "gap", true)),
                    color("ranking", "wonColor", this.say("Color of places won"), this.value("ranking", "wonColor", k.night ? "#6FDCC4" : "#0B6B58")),
                    color("ranking", "lostColor", this.say("Color of places lost"), this.value("ranking", "lostColor", k.night ? "#FFA79B" : "#B0261C")),
                ]),
            ]),
            card("outline", this.say("Outline"), [
                group("outline_group", this.say("Outline"), [
                    toggle("outline", "show", this.say("Show"), this.value("outline", "show", false)),
                    color("outline", "color", this.say("Color"), this.value("outline", "color", k.label)),
                    number("outline", "width", this.say("Width"), this.value("outline", "width", 1), 0.5, 10),
                ]),
            ]),
            this.textCard("heading", this.say("Title"), true, true, k.name + 2, k.label, [textInput("heading", "text", this.say("Text"), this.value("heading", "text", ""))]),
            this.textCard("cardTitle", this.say("Card titles"), null, true, k.name + 1, k.label, []),
            // the text cards' Value joins this one
            card("labels", this.say("Value"), []),
            this.textCard("categoryLabels", this.say("Labels"), true, false, bold(k) ? k.tick : k.name, k.text, [
                dropdown("categoryLabels", "position", this.say("Position"), this.value("categoryLabels", "position", "below"), this.items(POSITION)),
            ]),
        ];
    }
}
