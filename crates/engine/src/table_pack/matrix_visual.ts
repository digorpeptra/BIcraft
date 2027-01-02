// BIcraft Matrix (docs/formats/table-pack.md "Matrix"): the `IVisual` class. It reads the matrix
// data view (Microsoft Learn's "Understand data view mapping"): a tree of row members, a tree of
// column members, and each row's values by the columns' order; subtotals are the tree's
// `isSubtotal` members ("total and subtotal API"). A row's button asks the host to expand or
// collapse it (`toggleExpandCollapse`), which keeps the state in the report and its bookmarks. A
// member or a cell selects its row and column members. The headers' edges drag to widen them.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, cellOf } from "./base";
import { TableVisual } from "./host";
import { Hit } from "./kit";
import { MAX_ROWS } from "./runtime/cuts";
import { MAX_COLS, MAX_LEVELS, MAX_VALUES, NEGATIVE, RULED, TOTAL, layoutMatrix } from "./matrix";
import { Drawn, lineOf, valueText } from "./parts";
import { Contrast } from "./runtime/contrast";
import { Card, card, color, dropdown, group, number, textInput, toggle } from "./runtime/formatting";
import { flagOf, ownFormat } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { langOf } from "./runtime/strings";
import { Look, bold, color as colorOf, mix } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { TooltipItem } from "./runtime/tooltips";

/** A row or column of the data view: the members it stands under from the top one, and what the layout draws. */
interface Line {
    nodes: any[];
    texts: string[];
    drawn: any;
    /** With the values on rows, the value this row is of (undefined: a member's own row). */
    v?: number;
}

function childrenOf(node: any): any[] {
    return node && Array.isArray(node.children) ? node.children : [];
}

/** The columns a level's members come from (one, but the values' names' level). */
function sourcesOf(levels: any, level: number): any[] {
    const l = Array.isArray(levels) ? levels[level] : null;
    return l && Array.isArray(l.sources) ? l.sources : [];
}

/** The matrix's values by name, for a drop-down; the one written when none has its name. */
function valueNames(values: any[], written: string): { value: string; displayName: string }[] {
    const names = values.map((s) => String(s.displayName || "")).filter((n) => n !== "");
    if (names.length === 0 || (written !== "" && names.indexOf(written) < 0)) {
        names.push(written);
    }
    return names.map((n) => ({ value: n, displayName: n }));
}

const ALIGN = [["auto", "Automatic"], ["start", "Start"], ["center", "Center"], ["end", "End"]];
/** What the rule of the cells colours. */
const PAINT = [["ground", "Background"], ["text", "Text"], ["icon", "An icon"]];

export class Visual extends TableVisual implements IVisual {
    private rows: Line[] = [];
    private cols: Line[] = [];
    /** The columns past MAX_COLS, and whether rows are left past MAX_ROWS. */
    private colsLeft = 0;
    private more = false;
    /** The values stand on rows, one under the other, in the place of columns. */
    private onRows = false;
    private values: any[] = [];
    private rowSources: any[] = [];
    private columnSources: any[] = [];
    /** The host's selection manager, for expanding and for a row's own menu. */
    private readonly manager: any;
    /** The widths being dragged, until the host keeps them. */
    private widths: { rowHead?: number; column?: number } = {};
    private view = 0;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-matrix");
        let m: any = null;
        try {
            m = this.host && typeof this.host.createSelectionManager === "function" ? this.host.createSelectionManager() : null;
        } catch (e) {
            m = null;
        }
        this.manager = m;
        this.box.addEventListener("contextmenu", (e: MouseEvent) => this.menu(e));
        this.box.addEventListener("mousedown", (e: MouseEvent) => this.grab(e));
    }

    protected title(): string {
        return this.say("BIcraft Matrix");
    }

    protected required() {
        return [{ role: "Values", name: "Values" }];
    }

    /** What the totals are called: the reader's own word, else Total. */
    private totalName(): string {
        return lineOf(this.value("subTotals", "label", ""), 200).trim() || this.say("Total");
    }

    /** A member's name, written with its column's format. */
    private name(node: any, sources: any[]): string {
        const src = sources[typeof node.levelSourceIndex === "number" ? node.levelSourceIndex : 0] || {};
        const f = typeof src.format === "string" ? src.format : "";
        return valueText({ formats: [f], lang: langOf(this.locale) }, 0, cellOf(node.value), null);
    }

    protected changed(options: any): void {
        this.widths = {};
        const m = this.dataView && this.dataView.matrix ? this.dataView.matrix : {};
        const at = m.columns && Array.isArray(m.columns.levels) ? m.columns.levels : [];
        const levels = m.rows && Array.isArray(m.rows.levels) ? m.rows.levels : [];
        this.values = (Array.isArray(m.valueSources) ? m.valueSources : []).slice(0, MAX_VALUES).map((s: any) => s || {});
        this.rowSources = levels.map((l: any, i: number) => sourcesOf(levels, i)[0] || {});
        // the values' names are the columns' last level when there are several, or when no field is in Columns (G984)
        const named = at.length > 0 && sourcesOf(at, at.length - 1).some((s: any) => !!s && s.isMeasure === true);
        const deep = at.length - (this.values.length > 1 || named ? 1 : 0);
        this.columnSources = at.slice(0, Math.max(deep, 0)).map((l: any, i: number) => sourcesOf(at, i)[0] || {});
        this.cols = this.columnsOf(m.columns ? m.columns.root : null, at, Math.max(deep, 0));
        this.rows = this.rowsOf(m.rows ? m.rows.root : null, levels);
        this.onRows = this.values.length > 1 && this.value("labels", "onRows", false);
        if (this.onRows) {
            this.turnValues();
        }
    }

    /** The values on rows: each member's row, then one for each value under it, and one column for each column member. */
    private turnValues(): void {
        const groups: { first: Line; at: number[] }[] = [];
        const ix = new Map<string, number>();
        this.cols.forEach((c, i) => {
            const key = c.drawn.ids.join() + "|" + c.drawn.path.length;
            let g = ix.get(key);
            if (g === undefined) {
                g = groups.length;
                ix.set(key, g);
                groups.push({ first: c, at: [] });
            }
            groups[g].at[c.drawn.v] = i;
        });
        const out: Line[] = [];
        for (const r of this.rows) {
            const d = r.drawn;
            const lead = d.label !== "" || d.state !== "";
            if (out.length + this.values.length + 1 > MAX_ROWS) {
                this.more = true;
                break;
            }
            if (lead) {
                out.push({ nodes: r.nodes, texts: r.texts, drawn: Object.assign({}, d, { cells: [], formats: [] }) });
            }
            this.values.forEach((s, v) => {
                const own = groups.map((g) => (g.at[v] === undefined ? null : d.formats[g.at[v]]) || (typeof s.format === "string" ? s.format : ""));
                const cells = groups.map((g) => (g.at[v] === undefined ? null : d.cells[g.at[v]]));
                out.push({ nodes: r.nodes, texts: r.texts, v, drawn: { depth: d.depth + (lead ? 1 : 0), label: s.displayName, state: "", total: d.total, cells, formats: own } });
            });
        }
        this.rows = out;
        this.cols = groups.map((g) => ({ nodes: g.first.nodes, texts: g.first.texts, drawn: Object.assign({}, g.first.drawn, { v: 0 }) }));
    }

    /** The value a cell is of. */
    private valueOf(r: Line, c: Line): any {
        return this.values[r.v !== undefined ? r.v : c.drawn.v] || {};
    }

    /** The columns, in the order of the rows' values: the leaves of the column members' tree. */
    private columnsOf(root: any, levels: any[], deep: number): Line[] {
        const out: Line[] = [];
        let count = 0;
        const stack: { node: any; nodes: any[]; texts: string[]; ids: number[] }[] = [];
        const push = (node: any, nodes: any[], texts: string[], ids: number[]) => {
            const l = childrenOf(node);
            for (let i = l.length - 1; i >= 0; i--) {
                stack.push({ node: l[i] || {}, nodes, texts, ids });
            }
        };
        push(root, [], [], []);
        this.colsLeft = 0;
        while (stack.length > 0) {
            const { node, nodes, texts, ids } = stack.pop() as any;
            const depth = nodes.length;
            const measure = depth >= deep || depth >= MAX_LEVELS;
            const here = nodes.concat([node]);
            // under a subtotal the members below have no name: one name for all of them
            const totalled = ids.indexOf(TOTAL) >= 0;
            const t = measure || totalled ? texts : texts.concat([node.isSubtotal ? this.totalName() : this.name(node, sourcesOf(levels, depth))]);
            const d = measure || totalled ? ids : ids.concat([node.isSubtotal ? TOTAL : count++]);
            if (childrenOf(node).length > 0 && depth < MAX_LEVELS) {
                push(node, here, t, d);
                continue;
            }
            if (out.length >= MAX_COLS) {
                this.colsLeft += 1;
                continue;
            }
            // a date: a line for each row goes over them
            const date = ids.length + (measure || totalled ? 0 : 1) === deep && d.indexOf(TOTAL) < 0 ? here[deep - 1] : null;
            const at = date && date.value instanceof Date ? cellOf(date.value) : undefined;
            const v = this.values.length > 1 && typeof node.levelSourceIndex === "number" ? node.levelSourceIndex : 0;
            out.push({ nodes: here, texts: t, drawn: { path: t, ids: d, v, at } });
        }
        if (out.length === 0 && this.values.length > 0) {
            out.push({ nodes: [], texts: [], drawn: { path: [], ids: [], v: 0 } });
        }
        return out;
    }

    /** A row's values and the format strings of those that have their own. */
    private cells(node: any): { cells: any[]; formats: any[] } {
        const v = node && node.values && typeof node.values === "object" ? node.values : {};
        return { cells: this.cols.map((_, i) => (v[i] ? cellOf(v[i].value) : null)), formats: this.cols.map((_, i) => ownFormat(v[i] && v[i].objects)) };
    }

    /** The rows from the top, a member before its own members, its subtotal on its row; the grand total last. */
    private rowsOf(root: any, levels: any[]): Line[] {
        const out: Line[] = [];
        const stack: { node: any; nodes: any[]; texts: string[] }[] = [];
        const push = (node: any, nodes: any[], texts: string[]) => {
            const l = childrenOf(node).filter((c) => c && !c.isSubtotal);
            for (let i = l.length - 1; i >= 0; i--) {
                stack.push({ node: l[i], nodes, texts });
            }
        };
        push(root, [], []);
        while (stack.length > 0 && out.length < MAX_ROWS - 1) {
            const { node, nodes, texts } = stack.pop() as any;
            const depth = nodes.length;
            const label = this.name(node, sourcesOf(levels, depth));
            const below = childrenOf(node).filter((c) => c && !c.isSubtotal);
            const total = childrenOf(node).filter((c) => c && c.isSubtotal)[0];
            const can = levels[depth] && levels[depth].canBeExpanded === true;
            const state = below.length > 0 ? "open" : node.isCollapsed === true || (can && node.isCollapsed !== false) ? "closed" : "";
            const line = { nodes: nodes.concat([node]), texts: texts.concat([label]), drawn: Object.assign({ depth, label, state, total: false }, this.cells(node.values ? node : total)) };
            out.push(line);
            if (depth + 1 < MAX_LEVELS) {
                push(node, line.nodes, line.texts);
            }
        }
        this.more = stack.length > 0;
        const all = childrenOf(root).filter((c) => c && c.isSubtotal)[0];
        // without row fields the values stand on the root itself
        const alone = out.length === 0 && root ? (root.values ? root : childrenOf(root)[0]) : null;
        if (all && this.value("subTotals", "rowSubtotals", true)) {
            out.push({ nodes: [], texts: [], drawn: Object.assign({ depth: 0, label: this.totalName(), state: "", total: true }, this.cells(all)) });
        } else if (alone) {
            out.push({ nodes: [], texts: [], drawn: Object.assign({ depth: 0, label: "", state: "", total: false }, this.cells(alone)) });
        }
        return out;
    }

    protected input(dv: any): any {
        return {
            body: this.rows.map((r) => r.drawn),
            cols: this.cols.map((c) => c.drawn),
            colsLeft: this.colsLeft,
            sort: this.sorts() ? this.sorted() : undefined,
            unread: this.more ? { all: null } : undefined,
            // (on rows, the values' names are the rows')
            names: this.onRows ? [""] : this.values.map((s) => s.displayName),
            formats: this.values.map((s) => (typeof s.format === "string" ? s.format : "")),
            rowName: this.rowSources.length > 0 ? this.rowSources[0].displayName : "",
            options: {
                rowHeadWidth: this.widths.rowHead || this.value("widths", "rowHead", 0),
                columnWidth: this.widths.column || this.value("widths", "column", 0),
                fillWidth: this.value("widths", "fill", true),
                columnWidths: this.value("widths", "byValue", ""),
                barsShow: !this.onRows && this.value("bars", "show", false),
                barsValue: this.value("bars", "value", ""),
                barsColor: this.value("bars", "color", ""),
                barsNegative: this.value("bars", "negative", ""),
                rulesShow: !this.onRows && this.value("rules", "show", false),
                rulesValue: this.value("rules", "value", ""),
                rulesPaint: this.value("rules", "paint", "ground"),
                rulesLimit1: this.value("rules", "limit1", null),
                rulesLimit2: this.value("rules", "limit2", null),
                rulesLow: this.value("rules", "low", ""),
                rulesMiddle: this.value("rules", "middle", ""),
                rulesHigh: this.value("rules", "high", ""),
                lineShow: this.value("rowLine", "show", false),
                lineColor: this.value("rowLine", "color", ""),
                rowPadding: this.value("grid", "rowPadding", NaN),
                bands: this.value("grid", "bands", false),
                bandColor: this.value("grid", "bandColor", ""),
                verticalShow: this.value("grid", "verticalShow", false),
                valueFill: this.value("labels", "background", ""),
                valueAlign: this.value("labels", "align", "auto"),
                colHeadAlign: this.value("columnHeaders", "align", "auto"),
                rowHeadFill: this.value("rowHeaders", "background", ""),
                rowIndent: this.value("rowHeaders", "indent", NaN),
                totalColor: this.value("subTotals", "color", ""),
                gridShow: flagOf(this.dataView, "grid", "gridlineShow"),
                gridColor: this.value("grid", "gridlineColor", ""),
                gridWidth: this.value("grid", "gridlineThickness", NaN),
                gridStyle: this.value("grid", "gridlineStyle", ""),
                axisColor: this.value("grid", "axisColor", ""),
                ...this.font("colHead", "columnHeaders"),
                colHeadFill: this.value("columnHeaders", "background", ""),
                ...this.font("rowHead", "rowHeaders"),
                totalFill: this.value("subTotals", "background", ""),
                headingShow: this.value("heading", "show", true),
                headingText: this.value("heading", "text", ""),
                ...this.font("heading", "heading"),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Drawn {
        return layoutMatrix(input, w, h);
    }

    /** The members a hit stands for: a header's own, up to its level; a cell's row's and column's. */
    private members(hit: Hit): { rows: any[]; cols: any[] } {
        const r = this.rows[hit.r];
        const c = this.cols[hit.c];
        const whole = (nodes: any[]) => {
            // a subtotal stands for the member above it
            const at = nodes.findIndex((n) => n && n.isSubtotal);
            return at < 0 ? nodes : nodes.slice(0, at);
        };
        return { rows: r ? whole(r.nodes) : [], cols: c ? whole(c.nodes.slice(0, hit.part === "col" ? hit.level + 1 : hit.part === "line" ? this.columnSources.length - 1 : this.columnSources.length)) : [] };
    }

    private id(hit: Hit): any {
        const m = this.dataView && this.dataView.matrix ? this.dataView.matrix : {};
        const { rows, cols } = this.members(hit);
        if (!this.host || typeof this.host.createSelectionIdBuilder !== "function" || rows.length + cols.length === 0) {
            return undefined;
        }
        try {
            let b = this.host.createSelectionIdBuilder();
            for (const n of rows) {
                b = b.withMatrixNode(n, m.rows.levels);
            }
            for (const n of cols) {
                b = b.withMatrixNode(n, m.columns.levels);
            }
            return b.createSelectionId();
        } catch (e) {
            return undefined;
        }
    }

    protected keyOf(hit: Hit): string {
        const r = this.rows[hit.r];
        const of = r && r.v !== undefined ? [r.v] : [];
        return [hit.part, hit.c, ...of, hit.part === "col" ? hit.level : r && !r.drawn.total ? r.texts.join("\u001f") : "=" + (r ? "total" : "")].join("|");
    }

    protected point(hit: Hit): Point {
        const tip: TooltipItem[] = [];
        const r = this.rows[hit.r];
        const c = this.cols[hit.c];
        const line = (name: any, value: string) => tip.push({ displayName: typeof name === "string" ? name : "", value });
        if (r) {
            r.texts.forEach((t, i) => line((this.rowSources[i] || {}).displayName, t));
            if (r.drawn.total) {
                line("", this.totalName());
            }
        }
        if (c) {
            const n = hit.part === "col" ? hit.level + 1 : hit.part === "line" ? c.texts.length - 1 : c.texts.length;
            c.texts.slice(0, n).forEach((t, i) => line(c.drawn.ids[i] === TOTAL ? "" : (this.columnSources[i] || {}).displayName, t));
        }
        if (hit.part === "line" && r && c) {
            // a line's cell: its first and its last value, each under its date
            const s = this.valueOf(r, c);
            const f = typeof s.format === "string" ? s.format : "";
            tip.push({ displayName: "", value: typeof s.displayName === "string" ? s.displayName : "" });
            for (const at of hit.from === hit.to ? [hit.to] : [hit.from, hit.to]) {
                const texts = this.cols[at] ? this.cols[at].texts : [];
                line(texts[texts.length - 1], formatValue(r.drawn.cells[at], r.drawn.formats[at] || f, this.locale));
            }
        } else if (hit.part === "cell" && r && c) {
            const s = this.valueOf(r, c);
            line(s.displayName, formatValue(r.drawn.cells[hit.c], r.drawn.formats[hit.c] || (typeof s.format === "string" ? s.format : ""), this.locale));
        } else if ((hit.part === "corner" || (hit.part === "col" && c)) && tip.length === 0) {
            line("", String(hit.label));
        }
        return { id: hit.part === "toggle" || typeof hit.sort === "number" ? undefined : this.id(hit), tip: hit.part === "toggle" ? [] : tip };
    }

    /** Whether the host sorts by what a header asks (Learn's "Sorting options for Power BI visuals", `applyCustomSort`). */
    private sorts(): boolean {
        return !!this.host && typeof this.host.applyCustomSort === "function";
    }

    /** The field a header sorts by: a value, or the rows' first field (-1). */
    private sortSource(v: number): any {
        return (v < 0 ? this.rowSources[0] : this.values[v]) || {};
    }

    /** The header that has the arrow, as the layout reads it: the data view says what the rows are sorted by. */
    private sorted(): any {
        for (let v = -1; v < this.values.length; v++) {
            const d = this.sortSource(v).sort;
            if (d === 1 || d === 2) {
                return { v, desc: d === 2 };
            }
        }
        return {};
    }

    /** Sorts by a header: a value first from its highest, a field from its first, the other way round when it is sorted so. */
    private sortBy(v: number): void {
        const src = this.sortSource(v);
        if (typeof src.queryName !== "string") {
            return;
        }
        const now = this.sorted();
        const desc = now.v === v ? !now.desc : v >= 0;
        try {
            this.host.applyCustomSort({ sortDescriptors: [{ queryName: src.queryName, sortDirection: desc ? 2 : 1 }] });
        } catch (e) {
            // the host refused: the rows stay as they are
        }
    }

    /** A header that sorts, or a row's button: the host expands or collapses it and updates the visual. */
    protected act(hit: Hit, multi: boolean): boolean {
        if (typeof hit.sort === "number") {
            this.sortBy(hit.sort);
            return true;
        }
        if (hit.part !== "toggle") {
            return false;
        }
        const id = this.id(hit);
        if (id !== undefined && this.manager && typeof this.manager.toggleExpandCollapse === "function") {
            try {
                const p = this.manager.toggleExpandCollapse(id);
                if (p && typeof p.then === "function") {
                    p.then(() => undefined, () => undefined);
                }
            } catch (e) {
                // the host refused: the row stays as it is
            }
        }
        return true;
    }

    /** The arrows go from cell to cell, scrolling to one out of view; on a row's name they expand and collapse it first. */
    protected moved(hit: Hit, e: KeyboardEvent): boolean {
        const m = /^(?:Arrow)?(Left|Right|Up|Down)$/.exec(e.key);
        if (!m || hit.part === "col" || hit.part === "corner") {
            return false;
        }
        const ahead = (m[1] === "Right") !== this.turned();
        if (m[1] === "Left" || m[1] === "Right") {
            if (hit.c < 0 && ((ahead && hit.state === "closed") || (!ahead && hit.state === "open"))) {
                this.act(Object.assign({}, hit, { part: "toggle" }), false);
                return true;
            }
            this.go(hit.r, hit.c, 0, ahead ? 1 : -1);
        } else {
            this.go(hit.r, hit.c, m[1] === "Down" ? 1 : -1, 0);
        }
        return true;
    }

    /** The columns drawn: the first of the dates of a line stands for them all. */
    private places(): number[] {
        const lines = this.value("rowLine", "show", false);
        const seen = new Set<string>();
        const out: number[] = [];
        this.cols.forEach((c, i) => {
            const key = lines && c.drawn.at !== undefined ? c.drawn.ids.slice(0, -1).concat([c.drawn.v]).join() : "";
            if (key === "" || !seen.has(key)) {
                seen.add(key);
                out.push(i);
            }
        });
        return out;
    }

    /** Focuses the next cell with a value from row `r`, column `c` (−1: the row's name) that way, scrolling to it. */
    private go(r: number, c: number, dr: number, dc: number): void {
        const places = this.places();
        let p = c < 0 ? -1 : places.indexOf(c);
        for (let i = 0; i < 200; i++) {
            r += dr;
            p += dc;
            const row = this.rows[r];
            if (!row || p < -1 || p >= places.length) {
                return;
            }
            const at = p < 0 ? -1 : places[p];
            const line = p >= 0 && this.cols[at].drawn.at !== undefined && this.value("rowLine", "show", false);
            const key = this.keyOf({ part: p < 0 ? "row" : line ? "line" : "cell", r, c: at });
            const seen = this.focusOn(key);
            if (seen) {
                return;
            }
            const down = this.barOf(false);
            if (down && !row.drawn.total && (r < down.first || r >= down.first + down.shown)) {
                this.scrollTo(down, r < down.first ? r : r - down.shown + 1);
            }
            for (let a = this.barOf(true); a && p >= 0 && !this.inView(at) && this.scrollTo(a, p < a.first ? p : a.first + 1); a = this.barOf(true)) {
                // one column at a time: their widths differ
            }
            if (this.focusOn(key)) {
                return;
            }
        }
    }

    private inView(c: number): boolean {
        return this.heads.some((x) => x === c);
    }

    /** The columns in view, by the headers and cells drawn. */
    private heads: number[] = [];

    protected wired(svg: Element, points: { el: Element; hit: Hit }[], contrast: Contrast | null, rtl: boolean): void {
        const num = (el: Element, k: string) => Number(el.getAttribute(k)) || 0;
        const edges: { x: number; y: number; h: number; kind: "rowHead" | "column"; w: number }[] = [];
        const deepest = points.reduce((a, p) => (p.hit.part === "col" ? Math.max(a, p.hit.level) : a), 0);
        this.heads = [];
        for (const p of points) {
            const { part, state, label, c, level } = p.hit;
            if (part === "toggle") {
                p.el.setAttribute("role", "button");
                p.el.removeAttribute("aria-selected");
                p.el.setAttribute("aria-label", this.say(state === "open" ? "Collapse" : "Expand") + " " + label);
                p.el.setAttribute("aria-expanded", state === "open" ? "true" : "false");
            }
            if (part === "cell" || part === "line" || part === "col") {
                this.heads.push(c);
            }
            const [x, y, w, h] = [num(p.el, "x"), num(p.el, "y"), num(p.el, "width"), num(p.el, "height")];
            if (part === "row" && edges.every((g) => g.kind !== "rowHead")) {
                edges.push({ x: rtl ? x : x + w, y: 0, h: y + h, kind: "rowHead", w });
            } else if (part === "col" && level === deepest) {
                edges.push({ x: rtl ? x : x + w, y, h, kind: "column", w });
            }
        }
        for (const g of edges) {
            const el = document.createElementNS("http://www.w3.org/2000/svg", "rect");
            const attrs: { [k: string]: any } = { x: g.x - 3, y: g.y, width: 6, height: g.h, fill: "#000000", "fill-opacity": 0, "data-widen": g.kind, "data-w": g.w, "aria-hidden": "true", style: "cursor: col-resize" };
            for (const k of Object.keys(attrs)) {
                el.setAttribute(k, String(attrs[k]));
            }
            svg.appendChild(el);
        }
        this.view = this.w;
    }

    /** A press on a header's edge: the row names' column, or every value column, follows the pointer and the host keeps the width. */
    private grab(e: MouseEvent): void {
        const t: any = e.target;
        const kind = t && typeof t.getAttribute === "function" ? t.getAttribute("data-widen") : null;
        const doc: any = document;
        if ((kind !== "rowHead" && kind !== "column") || typeof doc.addEventListener !== "function") {
            return;
        }
        e.preventDefault();
        const w = Number(t.getAttribute("data-w")) || 0;
        const from = e.clientX;
        const sign = this.turned() ? -1 : 1;
        const now = (m: MouseEvent) => Math.round(Math.min(Math.max(w + (m.clientX - from) * sign, 24), Math.max(this.view, 24)));
        const move = (m: MouseEvent) => {
            this.widths = Object.assign({}, this.widths, { [kind]: now(m) });
            this.draw();
        };
        const up = (m: MouseEvent) => {
            doc.removeEventListener("mousemove", move);
            doc.removeEventListener("mouseup", up);
            if (m.clientX !== from && this.host && typeof this.host.persistProperties === "function") {
                this.host.persistProperties({ merge: [{ objectName: "widths", selector: null, properties: { [kind]: now(m) } }] });
            }
        };
        doc.addEventListener("mousemove", move);
        doc.addEventListener("mouseup", up);
    }

    /** A row's own menu, with the host's expand and collapse commands (they need the role's name). */
    private menu(e: MouseEvent): void {
        const p = this.hitOf(e.target);
        if (!p || p.r < 0 || !this.manager || typeof this.manager.showContextMenu !== "function") {
            return;
        }
        const id = this.id(p);
        try {
            this.manager.showContextMenu(id === undefined ? {} : id, { x: e.clientX, y: e.clientY }, "Rows");
            e.preventDefault();
            e.stopPropagation();
        } catch (err) {
            // the runtime's own menu
        }
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        return { labels: this.shownText(text, "labels", k.name + (bold(k) ? 2 : 0), k.label, false) };
    }

    protected cards(k: Look): Card[] {
        const soft = mix(k.surface, k.label, 0.06);
        const g = (p: string) => this.value("grid", p, true);
        const barred = String(this.value("bars", "value", ""));
        const ruled = String(this.value("rules", "value", ""));
        return [
            this.textCard("heading", this.say("Title"), true, true, k.name + 2, k.label, [textInput("heading", "text", this.say("Text"), this.value("heading", "text", ""))]),
            this.textCard("columnHeaders", this.say("Column headers"), null, true, k.name, k.label, [color("columnHeaders", "background", this.say("Background color"), this.value("columnHeaders", "background", bold(k) ? colorOf(k, 0) : soft)), dropdown("columnHeaders", "align", this.say("Alignment"), this.value("columnHeaders", "align", "auto"), this.items(ALIGN))]),
            this.textCard("rowHeaders", this.say("Row headers"), null, false, k.name, k.label, [
                color("rowHeaders", "background", this.say("Background color"), this.value("rowHeaders", "background", k.surface)),
                number("rowHeaders", "indent", this.say("Indent of each level"), this.value("rowHeaders", "indent", 14), 0, 60),
            ]),
            // the text cards' Values joins this one
            card("labels", this.say("Values"), [
                group("labels_cells", this.say("Values"), [
                    color("labels", "background", this.say("Background color"), this.value("labels", "background", k.surface)),
                    dropdown("labels", "align", this.say("Alignment"), this.value("labels", "align", "auto"), this.items(ALIGN)),
                    toggle("labels", "onRows", this.say("Values on rows"), this.value("labels", "onRows", false)),
                ]),
            ]),
            card("subTotals", this.say("Subtotals and totals"), [
                group("subTotals_group", this.say("Subtotals and totals"), [
                    toggle("subTotals", "rowSubtotals", this.say("Row totals"), this.value("subTotals", "rowSubtotals", true)),
                    toggle("subTotals", "columnSubtotals", this.say("Column totals"), this.value("subTotals", "columnSubtotals", true)),
                    textInput("subTotals", "label", this.say("Name of the totals"), this.value("subTotals", "label", ""), this.say("Total")),
                    color("subTotals", "background", this.say("Background color"), this.value("subTotals", "background", k.surface)),
                    color("subTotals", "color", this.say("Text color"), this.value("subTotals", "color", k.label)),
                ]),
            ]),
            card("widths", this.say("Column widths"), [
                group("widths_group", this.say("Column widths"), [
                    toggle("widths", "fill", this.say("Fill the width"), this.value("widths", "fill", true)),
                    number("widths", "rowHead", this.say("Row headers (0: automatic)"), this.value("widths", "rowHead", 0), 0, 2000),
                    number("widths", "column", this.say("Value columns (0: automatic)"), this.value("widths", "column", 0), 0, 2000),
                    textInput("widths", "byValue", this.say("Width of the columns of a value"), this.value("widths", "byValue", ""), "Sales = 120; Margin = 80"),
                ]),
            ]),
            card("bars", this.say("Bars in the cells"), [
                group("bars_group", this.say("Bars in the cells"), [
                    toggle("bars", "show", this.say("Show"), this.value("bars", "show", false)),
                    dropdown("bars", "value", this.say("Value"), barred, valueNames(this.values, barred)),
                    color("bars", "color", this.say("Color"), this.value("bars", "color", colorOf(k, 0))),
                    color("bars", "negative", this.say("Color under zero"), this.value("bars", "negative", NEGATIVE)),
                ]),
            ]),
            card("rules", this.say("Colors and icons by rule"), [
                group("rules_group", this.say("Colors and icons by rule"), [
                    toggle("rules", "show", this.say("Show"), this.value("rules", "show", false)),
                    dropdown("rules", "value", this.say("Value"), ruled, valueNames(this.values, ruled)),
                    dropdown("rules", "paint", this.say("What is colored"), this.value("rules", "paint", "ground"), this.items(PAINT)),
                    number("rules", "limit1", this.say("First limit"), this.value("rules", "limit1", null) as any),
                    number("rules", "limit2", this.say("Second limit"), this.value("rules", "limit2", null) as any),
                    color("rules", "low", this.say("Lowest color"), this.value("rules", "low", RULED[0])),
                    color("rules", "middle", this.say("Middle color"), this.value("rules", "middle", RULED[1])),
                    color("rules", "high", this.say("Highest color"), this.value("rules", "high", RULED[2])),
                ]),
            ]),
            card("rowLine", this.say("Line for each row"), [
                group("rowLine_group", this.say("Line for each row"), [
                    toggle("rowLine", "show", this.say("In place of the dates in Columns"), this.value("rowLine", "show", false)),
                    color("rowLine", "color", this.say("Color"), this.value("rowLine", "color", colorOf(k, 0))),
                ]),
            ]),
            card("grid", this.say("Grid"), [
                group("grid_group", this.say("Grid"), [
                    toggle("grid", "gridlineShow", this.say("Gridlines"), g("gridlineShow")),
                    color("grid", "gridlineColor", this.say("Gridline color"), this.value("grid", "gridlineColor", k.grid)),
                    number("grid", "gridlineThickness", this.say("Gridline width"), this.value("grid", "gridlineThickness", 1), 0.5, 10),
                    dropdown("grid", "gridlineStyle", this.say("Gridline style"), this.value("grid", "gridlineStyle", "solid"), this.items([["solid", "Solid"], ["dashed", "Dashed"], ["dotted", "Dotted"]])),
                    color("grid", "axisColor", this.say("Line under the headers"), this.value("grid", "axisColor", k.axis)),
                    toggle("grid", "bands", this.say("Shade every other row"), this.value("grid", "bands", false)),
                    color("grid", "bandColor", this.say("Color of the shaded rows"), this.value("grid", "bandColor", soft)),
                    toggle("grid", "verticalShow", this.say("Vertical gridlines"), this.value("grid", "verticalShow", false)),
                    number("grid", "rowPadding", this.say("Row padding"), this.value("grid", "rowPadding", bold(k) ? 14 : 10), 0, 40),
                ]),
            ]),
        ];
    }
}
