// BIcraft Ring (docs/formats/chart-pack.md "Ring"): the `IVisual` class. The roles category and
// value; ./ring lays out the parts. A part selects its category; Other, which stands for
// several, selects them all and names the largest in its tooltip.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, cellOf, formatsOf, idOf, namesOfColumns, roleColumn, rowsOf, styleOptions, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, cellText, optNum, turnedInput } from "./kit";
import { GridOut, turnGrid } from "./multiples";
import { COLORS, FIGURES, HOLE, MIDDLES, PARTS, PLACES, layoutRing, legendSide } from "./ring";
import { TextShown } from "./runtime/textsettings";
import { MAX_ROWS } from "./runtime/cuts";
import { objectValue } from "./runtime/data";
import { formatNumber, formatValue } from "./runtime/format";
import { card, color, colorRule, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { fillsOfView } from "./runtime/fills";
import { roundingOf } from "./runtime/identity";
import { ItemScroll, ScrollPoint } from "./runtime/scroll";
import { word } from "./runtime/strings";
import { Look, color as colorOf, minimal } from "./runtime/style";

/** What each choice is called, in the order of the layout's lists. */
const PLACED = ["Beside the ring", "In the parts", "In the legend"];
const FIGURED = ["Share", "Value", "Value and share", "None"];
const MIDDLED = ["Total", "Share of the largest"];
/** The categories of Other its tooltip names, the largest first. */
const NAMED = 5;

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private tips: RoleColumn[] = [];
    private readonly scroll: ItemScroll;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-ring");
        this.scroll = new ItemScroll(this.root, this.locale, () => this.draw());
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Ring";
    }

    protected required() {
        return [
            { role: "category", label: "Category" },
            { role: "value", label: "Value" },
        ];
    }

    protected input(dv: any): any {
        this.cols = ["category", "value", "around", "multiples"].map((r) => roleColumn(dv, r));
        this.tips = tooltipColumns(dv);
        const options: any = {
            innerRadius: objectValue(dv, "ring", "innerRadius", NaN),
            corner: objectValue(dv, "ring", "corner", NaN),
            gap: objectValue(dv, "ring", "gap", NaN),
            startAngle: objectValue(dv, "ring", "startAngle", NaN),
            sort: objectValue(dv, "ring", "sort", "largest"),
            maxParts: objectValue(dv, "ring", "maxParts", NaN),
            showLabels: objectValue(dv, "labels", "show", true),
            labelPlace: objectValue(dv, "labels", "place", "outside"),
            labelNames: objectValue(dv, "labels", "names", true),
            labelFigures: objectValue(dv, "labels", "figures", "share"),
            // unset: the look's text size, as report.render draws it
            fontSize: objectValue(dv, "labels", "fontSize", NaN),
            middle: objectValue(dv, "middle", "show", true),
            middleFigure: objectValue(dv, "middle", "figure", "total"),
            middleText: objectValue(dv, "middle", "text", ""),
            legendPosition: objectValue(dv, "legend", "position", ""),
            legendAlign: objectValue(dv, "legend", "align", ""),
            legendTitleShow: objectValue(dv, "legend", "showTitle", false),
            legendTitle: objectValue(dv, "legend", "titleText", ""),
            // no colour set: the parts take the look's palette
            partFill: objectValue(dv, "colors", "default", ""),
        };
        for (let i = 1; i <= COLORS; i++) {
            options["color" + i] = objectValue(dv, "colors", "part" + i, "");
        }
        // the colours a measure sets row by row (the format pane's fx)
        // (and the first small multiple in view, as the reader scrolled)
        return { rows: rowsOf(this.cols), $first: this.scroll.first, formats: formatsOf(this.cols), names: namesOfColumns(this.cols), options, fills: fillsOfView(dv, MAX_ROWS) };
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutRing(input, w, h);
    }

    protected turn(input: any, out: Out): Out {
        return turnGrid(input, out, this.w);
    }

    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        const points: ScrollPoint[] = [];
        for (const hit of out.hits) {
            const el = drawn[hit.prim];
            if (el) {
                const first = Array.isArray(hit.rows) && hit.rows.length > 0 ? hit.rows[0] : hit.row;
                points.push({ key: `${first} ${hit.around || ""}`, el });
            }
        }
        this.scroll.show(svg, (out as GridOut).scroll, points, turnedInput({ options: styleOptions(this.dataView), locale: this.locale }));
    }

    protected point(hit: Hit): Point | null {
        const [category, value, around, multiple] = this.cols;
        const grouping = [category, around, multiple].filter((c) => c !== null);
        const share = { displayName: word(this.locale, "Share of the total"), value: formatNumber(hit.share, "0.0%", this.locale) };
        const name = (c: RoleColumn | null, en: string) => (c && c.name !== "" ? c.name : word(this.locale, en));
        const of: number[] = Array.isArray(hit.rows) ? hit.rows : [];
        const sum = { displayName: name(value, "Value"), value: formatValue(hit.value, value ? value.format : "", this.locale) };
        if (around && hit.other === undefined) {
            // a part split around, or one of those around, stands for several rows
            const ids = of.map((r) => idOf(this.host, grouping, r)).filter((id) => id !== undefined);
            const own = hit.around === undefined ? tipLine(category, hit.row, this.locale) : [{ displayName: name(category, "Category"), value: hit.of }, { displayName: name(around, "Around"), value: hit.around }];
            return { id: ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids, tip: tipLine(multiple, of[0], this.locale).concat(own, [sum, share], hit.row < 0 ? [] : tooltipLines(this.tips, hit.row, this.locale)) };
        }
        if (hit.row < 0) {
            const tip = [
                { displayName: name(category, "Category"), value: hit.other },
                sum,
            ];
            const rows = of;
            const named = rows.slice(0, NAMED).map((r) => ({ displayName: tipLine(category, r, this.locale)[0].value, value: (tipLine(value, r, this.locale)[0] || { value: "" }).value }));
            const ids = rows.map((r) => idOf(this.host, grouping, r)).filter((id) => id !== undefined);
            return { id: ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids, tip: tipLine(multiple, rows.length > 0 ? rows[0] : -1, this.locale).concat(tip, [share], named) };
        }
        return {
            id: idOf(this.host, grouping, hit.row),
            tip: tipLine(multiple, hit.row, this.locale).concat(tipLine(category, hit.row, this.locale), tipLine(value, hit.row, this.locale), [share], tooltipLines(this.tips, hit.row, this.locale)),
        };
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 24, k.value), k.label, o.showLabels !== false),
            legend: this.shownText(text, "legend", k.name, k.label, true),
        };
    }

    /** The parts drawn that may have a colour of their own. */
    private parts(): number {
        const c = roleColumn(this.dataView, "category");
        return c ? Math.min(new Set(c.values.slice(0, MAX_ROWS).map((v) => cellText(cellOf(v)))).size, COLORS) : 1;
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const k = this.look();
        const items = (values: string[], names: string[]) => values.map((value, i) => ({ value, displayName: L(names[i]) }));
        const one = (object: string, key: string, values: string[]) => {
            const v = String(objectValue(dv, object, key, values[0]));
            return values.indexOf(v) >= 0 ? v : values[0];
        };
        const round = roundingOf(k);
        const ring = card("ring", L("Ring"), [
            group("ring_group", L("Ring"), [
                number("ring", "innerRadius", L("Inner radius (%)"), objectValue(dv, "ring", "innerRadius", HOLE), 0, 95),
                number("ring", "corner", L("Rounded ends (%)"), objectValue(dv, "ring", "corner", round !== null ? round * 100 : 0), 0, 100),
                number("ring", "gap", L("Gap between the parts"), objectValue(dv, "ring", "gap", minimal(k) ? 1 : 2), 0, 20),
                number("ring", "startAngle", L("Start angle"), objectValue(dv, "ring", "startAngle", 0), 0, 360),
                dropdown("ring", "sort", L("Order of the parts"), one("ring", "sort", ["largest", "data"]), items(["largest", "data"], ["Largest first", "As in the data"])),
                number("ring", "maxParts", L("Most parts"), objectValue(dv, "ring", "maxParts", PARTS), 2, 24),
            ]),
        ]);
        const swatches: any[] = [];
        for (let i = 1; i <= this.parts(); i++) {
            swatches.push(color("colors", "part" + i, word(this.locale, "Part {0}", i), objectValue(dv, "colors", "part" + i, colorOf(k, i - 1))));
        }
        swatches.push(colorRule("colors", "default", L("Default color"), objectValue(dv, "colors", "default", colorOf(k, 0))));
        const colors = card("colors", L("Colors"), [group("colors_group", L("Colors"), swatches)]);
        const labels = card("labels", L("Labels"), [
            group("labels_group", L("Labels"), [
                toggle("labels", "show", L("Show"), objectValue(dv, "labels", "show", true)),
                dropdown("labels", "place", L("Place of the labels"), one("labels", "place", PLACES), items(PLACES, PLACED)),
                toggle("labels", "names", L("Names"), objectValue(dv, "labels", "names", true)),
                dropdown("labels", "figures", L("Figures"), one("labels", "figures", FIGURES), items(FIGURES, FIGURED)),
                number("labels", "fontSize", L("Text size"), objectValue(dv, "labels", "fontSize", k.value), 8, 24),
            ]),
        ]);
        const middle = card("middle", L("Figure in the middle"), [
            group("middle_group", L("Figure in the middle"), [
                toggle("middle", "show", L("Show"), objectValue(dv, "middle", "show", true)),
                dropdown("middle", "figure", L("Figure"), one("middle", "figure", MIDDLES), items(MIDDLES, MIDDLED)),
                textInput("middle", "text", L("Text under the figure"), objectValue(dv, "middle", "text", "")),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [group("legend_group", L("Legend"), this.legendRows(legendSide(this.w, this.h), "center"))]);
        return this.pane([ring, colors, labels, middle, legend]) as any;
    }
}
