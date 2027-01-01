// BIcraft List slicer (docs/formats/table-pack.md "List slicer"): the `IVisual` class. Its one
// role, field, gives the items; ./slicer lays them out. A choice is a filter on the field, set
// and cleared through the host's filter API (`applyJsonFilter`, the "Visual Filters API" page of
// Microsoft Learn) under `general.filter`, and read back from each update's `jsonFilters`, so a
// bookmark or a reopened report shows it. The search box is a real text box over the drawn one.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, RoleColumn, cellOf, formatsOf, roleColumn, rowsOf } from "./base";
import { TableVisual } from "./host";
import { Hit, respelled } from "./kit";
import { modelLanguage } from "./runtime/data";
import { Drawn } from "./parts";
import { MAX_SEARCH, itemKey, layoutSlicer } from "./slicer";
import { Contrast } from "./runtime/contrast";
import { Card, card, color, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { Look, bold } from "./runtime/style";
import { color as ink } from "./runtime/style";

/** The filter API's `FilterAction.merge`, and its basic filter's schema and type. */
const MERGE = 0;
const SCHEMA = "https://powerbi.com/product/schema#basic";
const BASIC = 1;
/** Most values one filter holds. */
const MAX_CHOSEN = 10000;

/** The table and column a data view column comes from: its expression when the host gives one, else its query name. */
export function targetOf(source: any): { table: string; column: string } | null {
    const e = source ? source.expr : null;
    if (e && typeof e.ref === "string" && e.source && typeof e.source.entity === "string") {
        return { table: e.source.entity, column: e.ref };
    }
    const q = source && typeof source.queryName === "string" ? source.queryName : "";
    const dot = q.indexOf(".");
    return dot > 0 && dot < q.length - 1 ? { table: q.slice(0, dot), column: q.slice(dot + 1) } : null;
}

export class Visual extends TableVisual implements IVisual {
    protected bare = true;
    private column: RoleColumn | null = null;
    /** The chosen values as the host takes them, or the left out ones (`inverted`). */
    private chosen: any[] = [];
    private inverted = false;
    private query = "";
    private readonly typing: HTMLInputElement;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-slicer");
        const t = document.createElement("input");
        this.typing = t;
        t.className = "bicraft-search";
        t.setAttribute("type", "text");
        t.setAttribute("dir", "auto");
        t.setAttribute("maxlength", String(MAX_SEARCH));
        t.setAttribute("aria-label", this.say("Search"));
        t.style.display = "none";
        const typed = () => {
            this.query = typeof t.value === "string" ? t.value : "";
            this.first.down = 0;
            this.draw();
        };
        t.addEventListener("input", typed);
        t.addEventListener("keydown", (e: KeyboardEvent) => {
            if (e.key === "Escape" && t.value !== "") {
                t.value = "";
                typed();
                e.preventDefault();
            } else if (e.key === "ArrowDown") {
                this.enter();
                e.preventDefault();
            }
            e.stopPropagation();
        });
        for (const k of ["click", "mousemove", "focusin"]) {
            t.addEventListener(k, (e: Event) => e.stopPropagation());
        }
        this.root.appendChild(t);
    }

    protected title(): string {
        return this.say("BIcraft List slicer");
    }

    protected required() {
        return [{ role: "field", name: "Field" }];
    }

    /** The filter an update carries: the choice as the host keeps it. */
    private read(options: any): boolean {
        const l = options ? options.jsonFilters : undefined;
        if (!Array.isArray(l)) {
            return false;
        }
        const f = l.filter((x: any) => x && Array.isArray(x.values) && (x.operator === "In" || x.operator === "NotIn"))[0];
        const chosen = f ? f.values.slice(0, MAX_CHOSEN) : [];
        const inverted = !!f && f.operator === "NotIn";
        const same = inverted === this.inverted && chosen.length === this.chosen.length && chosen.every((v: any, i: number) => this.identity(v) === this.identity(this.chosen[i]));
        this.chosen = chosen;
        this.inverted = inverted;
        return !same;
    }

    protected changed(options: any): void {
        this.read(options);
    }

    protected same(options: any): void {
        if (this.read(options)) {
            this.draw();
        }
    }

    private identity(v: any): string {
        return itemKey(cellOf(v));
    }

    protected input(dv: any): any {
        this.column = roleColumn(dv, "field");
        return {
            rows: rowsOf([this.column]),
            formats: formatsOf([this.column]),
            selected: this.chosen.map(cellOf),
            inverted: this.inverted,
            query: this.value("search", "show", false) ? this.query : "",
            options: {
                modelLanguage: modelLanguage(dv),
                slicerMode: this.value("items", "mode", "list"),
                slicerColumns: this.value("items", "columns", 0),
                ...this.font("item", "items"),
                itemFill: this.value("items", "chosen", ""),
                itemChosenText: this.value("items", "chosenText", ""),
                itemBack: this.value("items", "background", ""),
                itemEdge: this.value("items", "borderColor", ""),
                itemGap: this.value("items", "spacing", NaN),
                itemPadding: this.value("items", "rowPadding", NaN),
                single: this.single(),
                selectAll: this.value("selection", "selectAllCheckboxEnabled", false),
                searchBox: this.value("search", "show", false),
                headingShow: this.value("heading", "show", true),
                headingText: this.value("heading", "text", ""),
                ...this.font("heading", "heading"),
            },
        };
    }

    private single(): boolean {
        return this.value("selection", "strictSingleSelect", false);
    }

    protected layout(input: any, w: number, h: number): Drawn {
        const out = layoutSlicer(input, w, h);
        // the real text box shows the search and its placeholder
        for (const i of out.hits.filter((x) => x.part === "search").reduce((a: number[], x) => a.concat(x.with), [])) {
            out.prims[i].text = "";
        }
        return out;
    }

    protected keyOf(hit: Hit): string {
        return hit.part + (hit.row >= 0 && this.column ? this.identity(this.column.values[hit.row]) : "");
    }

    protected point(hit: Hit): Point {
        return { id: undefined, tip: hit.part === "item" ? [{ displayName: this.column ? this.column.name : "", value: String(hit.label) }] : [] };
    }

    /** A click, Enter or Space on an item: that item alone, with Ctrl (or without, as the option says) added to the others or taken away; on the only one chosen, or on Select all, everything. */
    protected act(hit: Hit, multi: boolean): boolean {
        if (hit.part === "search") {
            this.typing.focus();
            return true;
        }
        const caps = this.host ? this.host.hostCapabilities : undefined;
        if (caps && caps.allowInteractions === false) {
            return true;
        }
        if (hit.part === "all") {
            this.apply([], false);
            return true;
        }
        const v = this.column ? this.column.values[hit.row] : undefined;
        // the choice as the items spell it: a click takes a value away whatever its spelling
        const items = this.column ? Array.from(this.column.values).map((x) => this.identity(x)) : [];
        const at = respelled(this.chosen.map((x) => this.identity(x)), items, modelLanguage(this.dataView)).indexOf(this.identity(v));
        if (this.single()) {
            this.apply([v], false);
        } else if (multi || !this.value("selection", "singleSelect", true)) {
            const l = this.chosen.slice();
            if (at >= 0) {
                l.splice(at, 1);
            } else if (l.length < MAX_CHOSEN) {
                l.push(v);
            }
            this.apply(l, l.length > 0 && this.inverted);
        } else if (!this.inverted && this.chosen.length === 1 && at === 0) {
            this.apply([], false);
        } else {
            this.apply([v], false);
        }
        return true;
    }

    private apply(values: any[], inverted: boolean): void {
        const target = targetOf(this.column && this.column.source ? this.column.source.source : null);
        if (!target || !this.host || typeof this.host.applyJsonFilter !== "function") {
            return;
        }
        const filter = values.length === 0 ? null : { $schema: SCHEMA, target, filterType: BASIC, operator: inverted ? "NotIn" : "In", values: values.map((v) => (v === undefined ? null : v)) };
        try {
            this.host.applyJsonFilter(filter, "general", "filter", MERGE);
        } catch (e) {
            // the host refused the filter: the choice stays as it was
            return;
        }
        this.chosen = values;
        this.inverted = inverted;
        this.draw();
    }

    protected wired(svg: Element, points: { el: Element; hit: Hit }[], contrast: Contrast | null, rtl: boolean): void {
        const single = this.single();
        svg.setAttribute("role", single ? "radiogroup" : "group");
        svg.setAttribute("aria-label", this.column && this.column.name !== "" ? this.column.name : this.title());
        let frame: Element | null = null;
        for (const p of points) {
            if (p.hit.part === "search") {
                // the text box itself takes the focus, over the drawn frame
                frame = p.el;
                p.el.removeAttribute("tabindex");
                p.el.setAttribute("aria-hidden", "true");
                continue;
            }
            p.el.setAttribute("role", single ? "radio" : "checkbox");
            p.el.setAttribute("aria-checked", p.hit.state === 2 ? "mixed" : p.hit.state === 1 ? "true" : "false");
        }
        const s = this.typing.style;
        s.display = frame ? "block" : "none";
        if (frame) {
            const at = (k: string) => Number((frame as Element).getAttribute(k)) || 0;
            const size = this.value("items", "fontSize", NaN) || this.look().name;
            s.left = at("x") + (rtl ? 6 : 24) + "px";
            s.top = at("y") + 1 + "px";
            s.width = Math.max(at("width") - 30, 0) + "px";
            s.height = Math.max(at("height") - 2, 0) + "px";
            s.fontSize = size + "px";
            s.textAlign = rtl ? "right" : "left";
            s.color = contrast ? contrast.foreground : this.look().label;
            this.typing.setAttribute("placeholder", this.say("Search"));
        }
    }

    /** Focuses the first item in view. */
    private enter(): void {
        this.focusFirst((h) => h.part !== "search");
    }

    /** In high contrast: a chosen button filled with the selection's colour, its text in the background's; check boxes outlined with their mark. */
    protected contrasted(p: any, c: Contrast, i: number, out: Drawn): any {
        const hit = out.hits.filter((h) => h.prim === i || (Array.isArray(h.with) && h.with.indexOf(i) >= 0) || (Array.isArray(h.marks) && h.marks.indexOf(i) >= 0))[0];
        if (p.role === "hit") {
            return p;
        }
        if (!hit || hit.part === "search") {
            const q = super.contrasted(p, c, i, out);
            if (hit && hit.prim === i) {
                return Object.assign(q, { fill: c.background, stroke: c.foreground, sw: 1 });
            }
            return p.t === "circle" ? Object.assign(q, { fill: c.background, stroke: c.foreground }) : q;
        }
        const button = hit.prim === i;
        if (p.t === "text") {
            return Object.assign({}, p, { fill: hit.state === 1 && !hit.marks ? c.background : c.foreground });
        }
        if (p.t === "path" || p.t === "line") {
            return Object.assign({}, p, { stroke: c.foreground });
        }
        const inner = p.t === "circle" && !p.stroke;
        const filled = inner || (button && hit.state === 1);
        const q: any = Object.assign({}, p, { fill: filled ? c.selected : c.background, opacity: 1 });
        delete q.grad;
        delete q.shadow;
        if (!inner) {
            q.stroke = button && hit.state !== 0 ? c.selected : c.foreground;
        }
        return q;
    }

    protected cards(k: Look): Card[] {
        const buttons = String(this.value("items", "mode", "list")) === "buttons";
        const items = this.textCard("items", this.say("Items"), null, false, k.name, k.label, [
            dropdown("items", "mode", this.say("Shown as"), this.value("items", "mode", "list"), this.items([["list", "List"], ["buttons", "Buttons"]])),
            number("items", "columns", this.say("Buttons per row (0: automatic)"), this.value("items", "columns", 0), 0, 50),
            color("items", "chosen", this.say("Color of the chosen items"), this.value("items", "chosen", ink(k, 0))),
            color("items", "chosenText", this.say("Text color of the chosen items"), this.value("items", "chosenText", k.label)),
            color("items", "background", this.say("Background color"), this.value("items", "background", k.surface)),
            color("items", "borderColor", this.say("Border color"), this.value("items", "borderColor", k.text)),
            number("items", "spacing", this.say("Spacing"), this.value("items", "spacing", buttons ? 6 : 0), 0, 40),
            number("items", "rowPadding", this.say("Row padding"), this.value("items", "rowPadding", bold(k) ? 20 : buttons ? 16 : 14), 0, 60),
        ]);
        return [
            card("selection", this.say("Selection"), [
                group("selection_group", this.say("Selection"), [
                    toggle("selection", "strictSingleSelect", this.say("One item only"), this.single()),
                    toggle("selection", "singleSelect", this.say("Several items with Ctrl"), this.value("selection", "singleSelect", true)),
                    toggle("selection", "selectAllCheckboxEnabled", this.say("Select all"), this.value("selection", "selectAllCheckboxEnabled", false)),
                ]),
            ]),
            items,
            card("search", this.say("Search box"), [group("search_group", this.say("Search box"), [toggle("search", "show", this.say("Show"), this.value("search", "show", false))])]),
            this.textCard("heading", this.say("Title"), true, true, k.name + 2, k.label, [textInput("heading", "text", this.say("Text"), this.value("heading", "text", ""))]),
        ];
    }
}
