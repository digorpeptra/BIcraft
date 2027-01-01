// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): one object per visual that
// wires its drawn data points to the host. Hover shows the point's tooltip; a click selects its
// category value (Ctrl or ⌘ adds or removes it) and the host cross-filters the page's other
// visuals; a click on the background clears; the context menu is the host's; Tab reaches each
// point and Enter or Space selects it, arrows move between points, Escape clears; points that are
// not selected are dimmed, and so are points the layout faded because another visual's selection
// highlights none of their rows (`fade`, docs/formats/bicraft-visuals.md "Highlights"). The
// listeners sit on the visual's root once, so redraws keep them.
"use strict";

import { Contrast } from "./contrast";
import { KeyAction, keyAction, moveFocus } from "./keys";
import { Near, NearReader } from "./near";
import { Selection } from "./selection";
import { word } from "./strings";
import { TooltipItem, Tooltips } from "./tooltips";

/** A drawn element of a data point (`row`: its category value's index). */
export interface Target {
    row: number;
    el: any;
    /** An invisible hit area (a line's vertex): drawn as a ring when selected. */
    hit?: boolean;
    /** Drawn dimmed: another visual's selection highlights none of its rows. */
    fade?: boolean;
}

/** What a visual hands over after drawing. */
export interface Wiring {
    /** What holds the points (an `svg`). */
    container: any;
    targets: Target[];
    /** One selection id per row (empty: no selection). */
    ids: any[];
    tooltip: (row: number) => TooltipItem[];
    /** The accessible name of a point. */
    label: (row: number) => string;
    /** High-contrast colours, or null. */
    contrast: Contrast | null;
    /** The visual is drawn from right to left (the Left and Right keys follow). */
    rtl?: boolean;
    /** The plots read at any height (lines and areas). */
    near?: Near;
}

/** Opacity of points that are not selected while others are. */
export const DIM_OPACITY = 0.4;
/** The ring of a selected point and the focus ring, outside high contrast. */
const RING = "#252423";

function rowOf(target: any): number {
    const el = target && typeof target.closest === "function" ? target.closest("[data-row]") : null;
    if (!el) {
        return -1;
    }
    const n = Number(el.getAttribute("data-row"));
    return Number.isInteger(n) && n >= 0 ? n : -1;
}

/** The ends of a piece of a curve (a flow of a map): flat while it is dimmed, since two round ends one over the other show as a dark bead. */
function ends(el: Element, cap: string): void {
    if (el.tagName === "polyline" && (el.getAttribute("points") || "").split(" ").length === 2) {
        el.setAttribute("stroke-linecap", cap);
    }
}

/** Sets attribute `name`, or removes it when it had no value. */
function edge(el: Element, name: string, value: string | null): void {
    if (value === null) {
        el.removeAttribute(name);
    } else {
        el.setAttribute(name, value);
    }
}

export class Interactions {
    public readonly selection: Selection;
    private readonly tooltips: Tooltips;
    private readonly locale: string;
    private wiring: Wiring | null = null;
    private near: NearReader | null = null;
    /** The focusable element of each row, in row order. */
    private focusable: Element[] = [];
    private focusRows: number[] = [];
    /** Each row's marks, and how each mark is shown now (`shown`, by its place in the wiring). */
    private marks = new Map<number, Element[]>();
    private shown: string[] = [];
    /** Each mark's own edge (high contrast outlines what it does not fill): selection draws over it. */
    private edges: (string | null)[][] = [];
    /** The point that last had the keyboard focus, and its row. */
    private focused: Element | null = null;
    /** The row under the pointer (-1: none): its marks stay, the others are dimmed. */
    private hot = -1;
    private focusedRow = -1;
    private readonly root: HTMLElement;

    constructor(host: any, root: HTMLElement) {
        this.root = root;
        this.selection = new Selection(host);
        this.tooltips = new Tooltips(host);
        this.locale = host && typeof host.locale === "string" ? host.locale : "";
        this.selection.onChange = (rows) => this.restyle(rows);
        root.addEventListener("mousemove", (e: MouseEvent) => this.hover(e));
        root.addEventListener("mouseleave", () => {
            this.tooltips.hide(false);
            this.emphasize(-1);
            if (this.near) {
                this.near.clear();
            }
        });
        root.addEventListener("click", (e: MouseEvent) => this.click(e));
        root.addEventListener("contextmenu", (e: MouseEvent) => this.contextMenu(e));
        root.addEventListener("keydown", (e: KeyboardEvent) => this.key(e));
        root.addEventListener("focusin", (e: Event) => {
            const row = rowOf(e.target);
            this.focused = row >= 0 ? (e.target as Element) : null;
            this.focusedRow = row;
        });
    }

    /**
     * After a redraw: when the focused point was replaced (the host redraws the visual after a
     * selection, seen in Power BI Desktop 2.159.1231.0) and the focus fell to the document, the
     * new element of the same row takes it back, so arrows and Escape keep working.
     */
    private refocus(): void {
        const prev: any = this.focused;
        if (!prev) {
            return;
        }
        // the element that had it may stand for another row now
        const at = this.focusRows.indexOf(this.focusedRow);
        const el: any = at >= 0 ? this.focusable[at] : null;
        if (prev.isConnected !== false && (el === prev || rowOf(prev) === this.focusedRow)) {
            return;
        }
        try {
            const doc: any = (this.root as any).ownerDocument;
            const active = doc ? doc.activeElement : null;
            const lost = !active || active === doc.body || active === prev;
            const has = doc && typeof doc.hasFocus === "function" ? doc.hasFocus() : false;
            if (lost && has && el && typeof el.focus === "function") {
                el.focus();
                this.focused = el;
            } else if (active === prev && typeof prev.blur === "function") {
                prev.blur();
            }
        } catch (e) {
            // no document to focus in
        }
    }

    /**
     * Takes the points just drawn; the host's current selection is shown on them. With `show`, the
     * container and the targets are shapes (./sheet), which `show` then puts in the page.
     */
    public wire(w: Wiring, show?: () => void): void {
        this.wiring = w;
        this.hot = -1;
        this.focusable = [];
        this.focusRows = [];
        this.marks = new Map();
        this.shown = [];
        this.edges = w.contrast ? w.targets.map((tg) => [tg.el.getAttribute("stroke"), tg.el.getAttribute("stroke-width"), tg.el.getAttribute("stroke-dasharray")]) : [];
        const seen = new Set<number>();
        const selectable = w.ids.length > 0;
        w.container.setAttribute("role", selectable ? "listbox" : "list");
        if (selectable) {
            w.container.setAttribute("aria-multiselectable", "true");
        }
        for (const tg of w.targets) {
            tg.el.setAttribute("data-row", String(tg.row));
            const fo = tg.el.getAttribute("fill-opacity");
            if (fo !== null) {
                tg.el.setAttribute("data-fo", fo);
            }
            if (!seen.has(tg.row)) {
                seen.add(tg.row);
                tg.el.setAttribute("tabindex", "0");
                tg.el.setAttribute("focusable", "true");
                tg.el.setAttribute("role", selectable ? "option" : "listitem");
                tg.el.setAttribute("aria-label", w.label(tg.row));
                tg.el.setAttribute("class", ((tg.el.getAttribute("class") || "") + " bicraft-point").trim());
                this.focusable.push(tg.el);
                this.focusRows.push(tg.row);
            }
        }
        if (show) {
            // the marks are made as nothing selected shows them, so that only those chosen are written on again
            w.targets.forEach((tg, i) => {
                if (!tg.fade) {
                    this.shown[i] = "plain";
                    if (selectable && tg.el.getAttribute("tabindex") !== null) {
                        tg.el.setAttribute("aria-selected", "false");
                    }
                }
            });
            // from here on, the elements the shapes became
            show();
            w.container = w.container.el;
            w.targets.forEach((tg) => (tg.el = tg.el.el));
            this.focusable = this.focusable.map((x: any) => x.el);
        }
        this.near = w.near && w.near.plots.length > 0 ? new NearReader(w.near, w.container) : null;
        for (const tg of w.targets) {
            const own = this.marks.get(tg.row);
            if (own) {
                own.push(tg.el);
            } else {
                this.marks.set(tg.row, [tg.el]);
            }
        }
        this.selection.setIds(w.ids);
        this.refocus();
    }

    /** Shows the host's current selection on the points already drawn. */
    public refresh(): void {
        this.selection.refresh();
    }

    private restyle(rows: number[]): void {
        const w = this.wiring;
        if (!w) {
            return;
        }
        const c = w.contrast;
        const any = rows.length > 0;
        const chosen = new Set(rows);
        for (let i = 0; i < w.targets.length; i++) {
            const tg = w.targets[i];
            const el = tg.el;
            const on = chosen.has(tg.row);
            const dim = !on && (any || !!tg.fade);
            // a mark shown as it already is keeps its attributes: thousands of them cost a frame
            const as = on ? "on" : dim ? "dim" : "plain";
            if (this.shown[i] === as) {
                continue;
            }
            this.shown[i] = as;
            if (tg.hit) {
                if (on) {
                    el.setAttribute("stroke", c ? c.selected : RING);
                    el.setAttribute("stroke-width", "2");
                } else {
                    el.removeAttribute("stroke");
                    el.removeAttribute("stroke-width");
                }
            } else if (c) {
                // high contrast: no transparency; dimmed points become outlines
                const fo = el.getAttribute("data-fo");
                if (dim) {
                    el.setAttribute("fill-opacity", "0");
                    el.setAttribute("stroke", c.foreground);
                    el.setAttribute("stroke-width", "1");
                    // (a whole ring is the start of a pair)
                    el.setAttribute("stroke-dasharray", "2 2");
                } else {
                    if (fo !== null) {
                        el.setAttribute("fill-opacity", fo);
                    }
                    edge(el, "stroke-dasharray", (this.edges[i] || [null, null, null])[2]);
                    if (on) {
                        el.setAttribute("stroke", c.selected);
                        el.setAttribute("stroke-width", "2");
                    } else {
                        const [stroke, width] = this.edges[i] || [null, null];
                        edge(el, "stroke", stroke);
                        edge(el, "stroke-width", width);
                    }
                }
            } else if (dim) {
                el.setAttribute("opacity", String(DIM_OPACITY));
                ends(el, "butt");
            } else {
                el.removeAttribute("opacity");
                ends(el, "round");
            }
            if (el.getAttribute("tabindex") !== null && w.ids.length > 0) {
                el.setAttribute("aria-selected", on ? "true" : "false");
            }
        }
    }

    private hover(e: MouseEvent): void {
        const w = this.wiring;
        const row = rowOf(e.target);
        if (this.near) {
            const read = this.near.through(row) ? this.near.at(e.clientX, e.clientY, row >= 0) : null;
            if (read) {
                this.emphasize(-1);
                this.tooltips.show(read.items, read.id, e.clientX, e.clientY, false);
                return;
            }
            this.near.clear();
        }
        this.emphasize(row);
        if (!w || row < 0) {
            this.tooltips.hide(false);
            return;
        }
        this.tooltips.show(w.tooltip(row), this.selection.id(row), e.clientX, e.clientY, false);
    }

    /**
     * The hover emphasis of BIcraft's look (docs/formats/visual-look.md): the marks of `row`
     * marked hot and the container marked hovering, so the stylesheet dims the other points; none
     * in high contrast, where the selection alone outlines points.
     */
    private emphasize(row: number): void {
        const w = this.wiring;
        const r = w && !w.contrast ? row : -1;
        if (!w || r === this.hot) {
            return;
        }
        const before = this.hot;
        this.hot = r;
        const cls = (el: Element, name: string, on: boolean) => {
            const list = (el.getAttribute("class") || "").split(" ").filter((c) => c !== "" && c !== name);
            if (on) {
                list.push(name);
            }
            el.setAttribute("class", list.join(" "));
        };
        cls(w.container, "bicraft-hovering", r >= 0);
        for (const el of this.marks.get(before) || []) {
            cls(el, "bicraft-hot", false);
        }
        for (const el of this.marks.get(r) || []) {
            cls(el, "bicraft-hot", true);
        }
    }

    private click(e: MouseEvent): void {
        const row = rowOf(e.target);
        if (row < 0) {
            this.selection.clear();
            return;
        }
        this.focusOn(row, e.target);
        this.selection.click(row, e.ctrlKey || e.metaKey);
        e.stopPropagation();
    }

    /** The keyboard goes on from the point clicked: a browser gives it to the mark under the pointer only when that is the one of the point's marks that takes it. */
    private focusOn(row: number, on: any): void {
        const el: any = this.focusable[this.focusRows.indexOf(row)];
        if (el && el !== on && typeof el.focus === "function") {
            el.focus({ preventScroll: true });
        }
    }

    private contextMenu(e: MouseEvent): void {
        if (this.selection.menu(rowOf(e.target), e.clientX, e.clientY)) {
            e.preventDefault();
        }
    }

    private key(e: KeyboardEvent): void {
        const row = rowOf(e.target);
        const action: KeyAction = keyAction(e.key, e.ctrlKey || e.metaKey, e.shiftKey, !!this.wiring && !!this.wiring.rtl);
        if (action === null || row < 0) {
            return;
        }
        switch (action) {
            case "select":
                this.selection.click(row, false);
                break;
            case "multiSelect":
                this.selection.click(row, true);
                break;
            case "clear":
                this.selection.clear();
                break;
            case "menu": {
                const r = (e.target as Element).getBoundingClientRect();
                this.selection.menu(row, r.left + r.width / 2, r.top + r.height / 2);
                break;
            }
            default: {
                const at = this.focusRows.indexOf(row);
                const next = moveFocus(at, action, this.focusable.length);
                const el: any = next >= 0 ? this.focusable[next] : null;
                if (el && typeof el.focus === "function") {
                    el.focus();
                }
            }
        }
        e.preventDefault();
    }

    /** The accessible name of the points' container ("Sales: 12 data points"). */
    public summary(name: string, rows: number): string {
        return word(this.locale, "{0}: {1} data points", name, rows);
    }
}
