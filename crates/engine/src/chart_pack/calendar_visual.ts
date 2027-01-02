// BIcraft Calendar Heatmap (docs/formats/chart-pack.md "Calendar heatmap"): the `IVisual`
// class. The roles date and value; ./calendar lays out one cell per day. A day selects its date.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, namesOfColumns, ownFormatsOf, roleColumn, rowsOf, tipLine } from "./base";
import { dayOf, deepOf, layoutCalendar, stripeEnds, tintOf } from "./calendar";
import { Hit, Out } from "./kit";
import { TextShown } from "./runtime/textsettings";
import { objectValue, rowFormat } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { card, color, group, number, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";
import { MAX_ROWS } from "./runtime/cuts";
import { fillsOfView } from "./runtime/fills";
import { Look, bold } from "./runtime/style";

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    /** The rows of each day of `cols`, once a day is asked for. */
    private days: Map<number, number[]> | null = null;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-calendar");
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Calendar Heatmap";
    }

    protected required() {
        return [
            { role: "date", label: "Date" },
            { role: "value", label: "Value" },
        ];
    }

    protected input(dv: any): any {
        this.cols = [roleColumn(dv, "date"), roleColumn(dv, "value")];
        this.days = null;
        return {
            rows: rowsOf(this.cols),
            formats: formatsOf(this.cols),
            fills: fillsOfView(dv, MAX_ROWS),
            own: ownFormatsOf(this.cols),
            names: namesOfColumns(this.cols),
            options: {
                // no colour set: the layout takes the look's
                low: objectValue(dv, "colors", "low", ""),
                high: objectValue(dv, "colors", "high", ""),
                empty: objectValue(dv, "colors", "empty", ""),
                monthEdge: objectValue(dv, "colors", "monthEdge", ""),
                showLegend: objectValue(dv, "legend", "show", true),
                legendPosition: objectValue(dv, "legend", "position", "Bottom"),
                legendAlign: objectValue(dv, "legend", "align", ""),
                legendTitleShow: objectValue(dv, "legend", "showTitle", false),
                legendTitle: objectValue(dv, "legend", "titleText", ""),
                limit1: objectValue(dv, "legend", "limit1", null),
                limit2: objectValue(dv, "legend", "limit2", null),
                stripes: objectValue(dv, "range", "stripes", false),
                monthsOnly: objectValue(dv, "range", "months", false),
                sundayFirst: objectValue(dv, "range", "sundayFirst", false),
                weeksOnly: objectValue(dv, "range", "weeks", false),
                fiscalStart: objectValue(dv, "range", "fiscalStart", 1),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutCalendar(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        const [date, value] = this.cols;
        // a day that one row gives keeps the format of its value
        const own = value && value.values[hit.row] === hit.value ? rowFormat(value.source, hit.row) : null;
        const v = value ? [{ displayName: value.name, value: formatValue(hit.value, own || value.format, this.locale) }] : [];
        // every row of the day: a date may have its hours
        if (!this.days) {
            this.days = new Map<number, number[]>();
            for (let r = 0; date && r < date.values.length; r++) {
                const z = dayOf(cellOf(date.values[r]));
                if (z !== null) {
                    this.days.set(z, (this.days.get(z) || []).concat(r));
                }
            }
        }
        const rows = this.days.get(hit.day) || [hit.row];
        const ids = rows.map((r) => idOf(this.host, [date], r)).filter((id) => id !== undefined);
        return { id: ids.length > 1 ? ids : ids[0], tip: tipLine(date, hit.row, this.locale).concat(v) };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", k.tick, k.label, false),
            x: this.shownText(text, "x", k.tick, k.text, true),
            legend: this.shownText(text, "legend", k.tick, k.text, o.showLegend !== false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const k = this.look();
        const striped = objectValue(dv, "range", "stripes", false) === true;
        const ends = striped ? stripeEnds(k) : { low: "", high: deepOf(k), empty: k.empty };
        const high = objectValue(dv, "colors", "high", ends.high);
        const colors = card("colors", L("Colors"), [
            group("colors_group", L("Colors"), [
                color("colors", "low", L("Lowest value"), objectValue(dv, "colors", "low", ends.low || tintOf(k, high))),
                color("colors", "high", L("Highest value"), high),
                color("colors", "empty", L("Day without data"), objectValue(dv, "colors", "empty", ends.empty)),
                color("colors", "monthEdge", L("Line between months"), objectValue(dv, "colors", "monthEdge", bold(k) ? k.label : k.axis)),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [
            group("legend_group", L("Legend"), [toggle("legend", "show", L("Show"), objectValue(dv, "legend", "show", true)), ...this.legendRows("Bottom", "end"),
                number("legend", "limit1", L("First limit marked"), objectValue(dv, "legend", "limit1", null) as any),
                number("legend", "limit2", L("Second limit marked"), objectValue(dv, "legend", "limit2", null) as any),
            ]),
        ]);
        const range = card("range", L("Dates"), [
            group("range_group", L("Dates"), [
                toggle("range", "stripes", L("One stripe per day"), striped),
                toggle("range", "months", L("Only the months with data"), objectValue(dv, "range", "months", false)),
                toggle("range", "sundayFirst", L("Weeks start on Sunday"), objectValue(dv, "range", "sundayFirst", false)),
                toggle("range", "weeks", L("Only the weeks with data"), objectValue(dv, "range", "weeks", false)),
                number("range", "fiscalStart", L("First month of the year (1 to 12)"), objectValue(dv, "range", "fiscalStart", 1), 1, 12),
            ]),
        ]);
        return this.pane([colors, legend, range]) as any;
    }
}
