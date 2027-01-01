// BIcraft Org Chart (docs/formats/chart-pack.md "Organization chart"): the `IVisual` class. The
// roles id and parent (and label, value) give the hierarchy; ./org lays it out. A node's
// round button collapses or expands it; the list of toggled nodes is persisted in the
// visual's `tree.toggled` property, so BIcraft's renderer draws the same tree. A tree larger than
// the visual is moved (./pan).
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, formatsOf, idOf, outlineOptions, roleColumn, rowsOf, tipLine, ownFormatsOf, styleOptions } from "./base";
import { Hit, Out, linkInk, optNum, respelled, turnedInput } from "./kit";
import { joinSpellings } from "./spellings";
import { TextShown } from "./runtime/textsettings";
import { MAX_TOGGLED, layoutOrg } from "./org";
import { Pan } from "./pan";
import { Drawn, turnTable } from "./parts";
import { modelLanguage, objectValue } from "./runtime/data";
import { card, color, group, number, toggle, dropdown } from "./runtime/formatting";
import { Look, bold, color as colorOf, minimal } from "./runtime/style";
import { ownElement } from "./runtime/sheet";
import { word } from "./runtime/strings";
import { MAX_ROWS } from "./runtime/cuts";
import { fillsOfView } from "./runtime/fills";

const EXPAND = "Expand";
const COLLAPSE = "Collapse";

/** Which way the tree grows. */
const DIRECTIONS = [
    { value: "auto", name: "Automatic" },
    { value: "down", name: "Top to bottom" },
    { value: "across", name: "Left to right" },
];

/** The Direction row's value, else what the Left to right switch before it said when it was set. */
function directionOf(dv: any): string {
    const v = objectValue(dv, "tree", "direction", "");
    if (DIRECTIONS.some((d) => d.value === v)) {
        return v;
    }
    const tree = dv && dv.metadata && dv.metadata.objects ? dv.metadata.objects.tree : null;
    return tree && typeof tree.leftToRight === "boolean" ? (tree.leftToRight ? "across" : "down") : "auto";
}

/** The toggled ids of a `tree.toggled` text (a JSON list). */
export function toggledOf(text: string): string[] {
    try {
        const v = text.length <= 65536 ? JSON.parse(text) : null;
        return Array.isArray(v) ? v.filter((x: any) => typeof x === "string").slice(0, MAX_TOGGLED) : [];
    } catch (e) {
        return [];
    }
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    private labels: { [id: string]: string } = {};
    /** The toggled list after a click, until the host hands back another one. */
    private local: string[] | null = null;
    private seen = "";
    /** Where the reader moved a tree larger than the visual. */
    private readonly pan: Pan;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-org");
        this.pan = new Pan(this.root, this.locale, () => this.draw());
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Org Chart";
    }

    protected required() {
        return [
            { role: "id", label: "Id" },
            { role: "parent", label: "Parent id" },
        ];
    }

    protected changed(): void {
        const text = objectValue(this.dataView, "tree", "toggled", "");
        if (text !== this.seen) {
            this.seen = text;
            this.local = null;
        }
    }

    private toggled(): string[] {
        return this.local !== null ? this.local : toggledOf(this.seen);
    }

    protected input(dv: any): any {
        this.cols = ["id", "parent", "label", "value", "image"].map((r) => roleColumn(dv, r));
        return {
            rows: joinSpellings(rowsOf(this.cols), [0], [1], modelLanguage(dv)),
            formats: formatsOf(this.cols),
            fills: fillsOfView(dv, MAX_ROWS),
            own: ownFormatsOf(this.cols),
            first: this.pan.at.first,
            firstAcross: this.pan.at.firstAcross,
            options: {
                modelLanguage: modelLanguage(dv),
                // no colour set: the layout takes the look's
                color: objectValue(dv, "nodes", "fill", ""),
                textColor: objectValue(dv, "nodes", "fontColor", ""),
                // unset: the look's text size, as report.render draws it
                fontSize: objectValue(dv, "nodes", "fontSize", NaN),
                showValues: objectValue(dv, "nodes", "showValues", true),
                levels: objectValue(dv, "tree", "levels", 0),
                compact: objectValue(dv, "tree", "compact", true),
                treeDirection: directionOf(dv),
                toggleColor: objectValue(dv, "tree", "buttonColor", ""),
                toggleInk: objectValue(dv, "tree", "buttonSign", ""),
                linkColor: objectValue(dv, "links", "color", ""),
                linkWidth: objectValue(dv, "links", "width", NaN),
                toggled: this.toggled(),
                ...outlineOptions(dv),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Out {
        const out = layoutOrg(input, w, h);
        this.labels = {};
        for (const hit of out.hits) {
            if (!hit.toggle && !hit.reset) {
                const label = this.cols[2] ? tipLine(this.cols[2], hit.row, this.locale) : [];
                this.labels[hit.id] = label.length > 0 ? label[0].value : String(hit.id);
            }
        }
        return out;
    }

    protected turn(input: any, out: Out): Out {
        return turnTable(input, out as Drawn, this.w);
    }

    protected point(hit: Hit): Point | null {
        if (hit.toggle || hit.reset) {
            return null;
        }
        const [id, parent, label, value] = this.cols;
        return {
            id: idOf(this.host, [id], hit.row),
            tip: tipLine(label, hit.row, this.locale).concat(tipLine(id, hit.row, this.locale), tipLine(parent, hit.row, this.locale), tipLine(value, hit.row, this.locale)),
        };
    }

    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        // each node's picture over its avatar, when its image cell holds one
        const images = this.cols[4];
        for (const hit of out.hits) {
            const av = typeof hit.avatar === "number" ? out.prims[hit.avatar] : undefined;
            const url = images && hit.picture ? images.values[hit.row] : null;
            if (typeof url !== "string" || !av) {
                continue;
            }
            const img = document.createElementNS("http://www.w3.org/2000/svg", "image");
            img.setAttribute("x", String(av.cx - av.r));
            img.setAttribute("y", String(av.cy - av.r));
            img.setAttribute("width", String(2 * av.r));
            img.setAttribute("height", String(2 * av.r));
            img.setAttribute("href", url);
            img.setAttribute("preserveAspectRatio", "xMidYMid slice");
            img.setAttribute("clip-path", "circle(50%)");
            img.setAttribute("pointer-events", "none");
            img.setAttribute("aria-hidden", "true");
            svg.appendChild(img);
        }
        for (const hit of out.hits) {
            const box = hit.toggle || hit.reset ? null : drawn[hit.prim];
            if (box) {
                box.setAttribute("data-node", String(hit.id));
            }
        }
        const rtl = turnedInput({ options: styleOptions(this.dataView), locale: this.locale });
        this.pan.drawn(svg, (out as Drawn).scroll, out.hits, out.prims, drawn, rtl);
        // the saved ids as the rows spell them: a click takes one away whatever its spelling
        const list = respelled(this.toggled(), out.hits.filter((h) => !h.reset).map((h) => String(h.id)), modelLanguage(this.dataView));
        for (const hit of out.hits) {
            const el = hit.toggle && hit.prim < drawn.length ? ownElement(drawn[hit.prim]) : null;
            if (!el) {
                continue;
            }
            const sign = hit.prim + 1 < drawn.length ? drawn[hit.prim + 1] : null;
            const open = !!sign && sign.textContent === "−";
            el.setAttribute("tabindex", "0");
            el.setAttribute("role", "button");
            el.setAttribute("aria-expanded", open ? "true" : "false");
            el.setAttribute("aria-label", `${word(this.locale, open ? COLLAPSE : EXPAND)} ${this.labels[hit.id] || hit.id}`);
            el.setAttribute("style", "cursor: pointer");
            const id = String(hit.id);
            const flip = (e: Event) => {
                e.stopPropagation();
                e.preventDefault();
                const next = list.indexOf(id) >= 0 ? list.filter((x) => x !== id) : list.concat([id]).slice(-MAX_TOGGLED);
                this.local = next;
                this.persist(next);
                this.draw();
            };
            el.addEventListener("click", flip);
            el.addEventListener("keydown", (e: Event) => {
                const k = (e as KeyboardEvent).key;
                if (k === "Enter" || k === " ") {
                    flip(e);
                }
            });
        }
    }

    private persist(list: string[]): void {
        try {
            if (this.host && typeof this.host.persistProperties === "function") {
                this.host.persistProperties({ merge: [{ objectName: "tree", selector: null, properties: { toggled: JSON.stringify(list) } }] });
            }
        } catch (e) {
            // the host keeps no state in this mode: the tree stays toggled until the next update
        }
    }

    public destroy(): void {
        this.pan.destroy();
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const input = this.input(this.dataView);
        const o = (input && input.options) || {};
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 24, k.name), k.text, o.showValues !== false),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const k = this.look();
        const nodes = card("nodes", L("Nodes"), [
            group("nodes_group", L("Nodes"), [
                color("nodes", "fill", L("Color"), objectValue(dv, "nodes", "fill", colorOf(k, 0))),
                color("nodes", "fontColor", L("Text color"), objectValue(dv, "nodes", "fontColor", minimal(k) ? "#FFFFFF" : k.label)),
                number("nodes", "fontSize", L("Text size"), objectValue(dv, "nodes", "fontSize", k.name), 8, 24),
                toggle("nodes", "showValues", L("Show values"), objectValue(dv, "nodes", "showValues", true)),
            ]),
        ]);
        // the reset button would also forget the collapsed nodes: the card resets the levels only
        const tree = card("tree", L("Tree"), [
            group("tree_group", L("Tree"), [
                number("tree", "levels", L("Open levels (0: all)"), objectValue(dv, "tree", "levels", 0), 0, 20),
                toggle("tree", "compact", L("Compact tree"), objectValue(dv, "tree", "compact", true)),
                dropdown("tree", "direction", L("Tree direction"), directionOf(dv), DIRECTIONS.map((d) => ({ value: d.value, displayName: L(d.name) }))),
                color("tree", "buttonColor", L("Button color"), objectValue(dv, "tree", "buttonColor", minimal(k) ? "#605E5C" : colorOf(k, 0))),
                color("tree", "buttonSign", L("Button sign color"), objectValue(dv, "tree", "buttonSign", "#FFFFFF")),
            ]),
        ]);
        const links = card("links", L("Connector lines"), [
            group("links_group", L("Connector lines"), [
                color("links", "color", L("Color"), objectValue(dv, "links", "color", linkInk(k))),
                number("links", "width", L("Width"), objectValue(dv, "links", "width", minimal(k) ? 1 : bold(k) ? 3 : 1.5), 0.5, 10),
            ]),
        ]);
        return this.pane([nodes, tree, links], [this.outlineCard()]) as any;
    }
}
