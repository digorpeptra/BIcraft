// BIcraft's chart pack (docs/formats/chart-pack.md "Organization chart"): moves a drawing larger
// than its visual. The layout draws from the place it is given and returns its scroll bars; the
// reader moves it by dragging it, with the wheel (Shift: sideways), with a bar (dragged, clicked,
// or its keys) or with Page Up and Page Down on a point, and a labelled button takes it back.
// The place lives as long as the visual: nothing is written to the report.
"use strict";

import { Hit, Prim } from "./kit";
import { Scroll } from "./parts";
import { word } from "./runtime/strings";

const SVG = "http://www.w3.org/2000/svg";
/** The pixels the pointer goes before a press is a drag, not a click. */
const SLOP = 4;

/** Where the drawing is moved to, in steps (null: its start). */
export interface Place {
    first: number | null;
    firstAcross: number | null;
}

export class Pan {
    /** The place asked for; the layout takes it (`input.first`, `input.firstAcross`). */
    public readonly at: Place = { first: null, firstAcross: null };
    private bars: Scroll[] = [];
    private rtl = false;
    /** The wheel's movement not yet worth a step, down and across. */
    private wheeled = [0, 0];
    /** The press just ended was a drag: its click selects nothing. */
    private dragged = false;
    private stopDrag: () => void = () => undefined;

    constructor(private readonly root: HTMLElement, private readonly locale: string, private readonly redraw: () => void) {
        root.addEventListener("wheel", (e: WheelEvent) => this.wheel(e), { passive: false } as any);
        root.addEventListener("mousedown", (e: MouseEvent) => this.press(e));
        // before the runtime's own listeners, which select and move between points
        root.addEventListener("click", (e: MouseEvent) => this.click(e), true);
        root.addEventListener("keydown", (e: KeyboardEvent) => this.key(e), true);
    }

    /** After each drawing: lays the bars' strips over them and wires the button back. */
    public drawn(svg: Element, scroll: Scroll[], hits: Hit[], prims: Prim[], drawn: (Element | null)[], rtl: boolean): void {
        this.bars = scroll;
        this.rtl = rtl;
        const bar = (across: boolean) => scroll.filter((s) => s.across === across)[0];
        // the place held is the one drawn, so that the next move counts from it
        this.at.first = this.held(bar(false), this.at.first);
        this.at.firstAcross = this.held(bar(true), this.at.firstAcross);
        scroll.forEach((s, i) => {
            const [x, y, width, height] = s.bar;
            const attrs: { [k: string]: any } = {
                x, y, width, height, fill: "#000000", "fill-opacity": 0, tabindex: 0, focusable: "true", role: "scrollbar", "data-scroll": i, class: "bicraft-point",
                "aria-orientation": s.across ? "horizontal" : "vertical", "aria-valuemin": 0, "aria-valuemax": Math.max(s.count - s.shown, 0), "aria-valuenow": s.first,
                "aria-label": word(this.locale, s.across ? "Move the tree sideways" : "Move the tree up or down"),
            };
            const el = document.createElementNS(SVG, "rect");
            for (const k of Object.keys(attrs)) {
                el.setAttribute(k, String(attrs[k]));
            }
            svg.appendChild(el);
        });
        if (scroll.length > 0) {
            svg.setAttribute("style", "cursor: grab");
        }
        for (const hit of hits) {
            const el = hit.reset ? drawn[hit.prim] : null;
            if (!el) {
                continue;
            }
            const text = prims[hit.prim + 1];
            el.setAttribute("tabindex", "0");
            el.setAttribute("focusable", "true");
            el.setAttribute("role", "button");
            el.setAttribute("aria-label", text ? String(text.text) : "");
            el.setAttribute("data-reset", "true");
            el.setAttribute("style", "cursor: pointer");
        }
    }

    private held(s: Scroll | undefined, was: number | null): number | null {
        return s && was !== null ? s.first : null;
    }

    private bar(across: boolean): Scroll | undefined {
        return this.bars.filter((s) => s.across === across)[0];
    }

    /** Takes both sides to `down` and `across` steps (null: as they are); whether anything moved. */
    private move(down: number | null, across: number | null): boolean {
        let moved = false;
        for (const s of this.bars) {
            const want = s.across ? across : down;
            const to = want === null ? s.first : Math.min(Math.max(Math.round(want), 0), Math.max(s.count - s.shown, 0));
            if (to !== s.first) {
                moved = true;
                if (s.across) {
                    this.at.firstAcross = to;
                } else {
                    this.at.first = to;
                }
            }
        }
        if (moved) {
            const node = this.focusedNode();
            this.redraw();
            if (node !== null) {
                this.focusNode(node);
            }
        }
        return moved;
    }

    /** The point that has the keyboard focus, by its name (`data-node`): its place among the points drawn changes. */
    private focusedNode(): string | null {
        const el: any = (document as any).activeElement;
        const inside = el && typeof this.root.contains === "function" && this.root.contains(el);
        return inside && typeof el.getAttribute === "function" ? el.getAttribute("data-node") : null;
    }

    /** Gives point `node` the focus back, or a bar when it is out of view. */
    private focusNode(node: string): void {
        const all: any[] = typeof this.root.querySelectorAll === "function" ? Array.from(this.root.querySelectorAll("[data-node]")) : [];
        const same = all.filter((el) => el.getAttribute("data-node") === node)[0];
        if (same) {
            same.focus();
        } else {
            this.focusBar(this.bars[0]);
        }
    }

    private back(): void {
        this.at.first = null;
        this.at.firstAcross = null;
        this.redraw();
        // the button is gone: the keyboard goes on from a bar
        this.focusBar(this.bars[0]);
    }

    private focusBar(s: Scroll | undefined): void {
        const el: any = s && typeof this.root.querySelector === "function" ? this.root.querySelector(`[role=scrollbar][aria-orientation=${s.across ? "horizontal" : "vertical"}]`) : null;
        if (el) {
            el.focus();
        }
    }

    private attr(e: Event, name: string): string | null {
        const t: any = e.target;
        const v = t && typeof t.getAttribute === "function" ? t.getAttribute(name) : null;
        return v === undefined ? null : v;
    }

    private barAt(e: Event): Scroll | null {
        const i = this.attr(e, "data-scroll");
        return i === null ? null : this.bars[Number(i)] || null;
    }

    private wheel(e: WheelEvent): void {
        const sideways = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY);
        const s = this.bar(sideways) || (sideways ? undefined : this.bar(true));
        if (!s) {
            return;
        }
        // lines and pages (deltaMode 1 and 2) as pixels
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? s.bar[s.across ? 2 : 3] : 1;
        const by = sideways && e.deltaX !== 0 ? e.deltaX * (this.rtl ? -1 : 1) : e.deltaY;
        const k = s.across ? 1 : 0;
        this.wheeled[k] += by * unit;
        const steps = Math.trunc(this.wheeled[k] / s.step);
        this.wheeled[k] -= steps * s.step;
        const to = s.first + steps;
        // at its end the visual lets the page scroll
        if (steps === 0 || this.move(s.across ? null : to, s.across ? to : null)) {
            e.preventDefault();
        } else {
            this.wheeled[k] = 0;
        }
    }

    private press(e: MouseEvent): void {
        this.dragged = false;
        if (this.bars.length === 0 || (e.button !== undefined && e.button !== 0) || this.attr(e, "data-reset") !== null) {
            return;
        }
        const s = this.barAt(e);
        const from = [e.clientX, e.clientY];
        let follow: (m: MouseEvent) => void;
        if (s) {
            e.preventDefault();
            const r = (e.target as Element).getBoundingClientRect();
            const at = s.across ? e.clientX - r.left : e.clientY - r.top;
            const flip = s.across && this.rtl ? -1 : 1;
            const [t0, len] = s.thumb;
            const go = (to: number) => this.move(s.across ? null : to, s.across ? to : null);
            if (at < t0 || at > t0 + len) {
                // beside the thumb: a page towards the press
                go(s.first + (at < t0 ? -1 : 1) * flip * Math.max(s.shown, 1));
                this.focusBar(s);
                return;
            }
            const free = Math.max(s.bar[s.across ? 2 : 3] - len, 1);
            follow = (m) => go(s.first + (((s.across ? m.clientX : m.clientY) - from[s.across ? 0 : 1]) / free) * (s.count - s.shown) * flip);
        } else {
            // the drawing follows the pointer
            const [down, across] = [this.bar(false), this.bar(true)];
            follow = (m) => {
                const [dx, dy] = [m.clientX - from[0], m.clientY - from[1]];
                if (!this.dragged && Math.abs(dx) < SLOP && Math.abs(dy) < SLOP) {
                    return;
                }
                this.dragged = true;
                this.move(down ? down.first - dy / down.step : null, across ? across.first - ((this.rtl ? -1 : 1) * dx) / across.step : null);
            };
        }
        const doc: any = document;
        if (typeof doc.addEventListener !== "function") {
            return;
        }
        const up = () => {
            doc.removeEventListener("mousemove", follow);
            doc.removeEventListener("mouseup", up);
        };
        this.stopDrag();
        this.stopDrag = up;
        doc.addEventListener("mousemove", follow);
        doc.addEventListener("mouseup", up);
    }

    private click(e: MouseEvent): void {
        const back = this.attr(e, "data-reset") !== null;
        if (!this.dragged && !back && !this.barAt(e)) {
            return;
        }
        this.dragged = false;
        e.stopImmediatePropagation();
        e.stopPropagation();
        if (back) {
            this.back();
        }
    }

    private key(e: KeyboardEvent): void {
        const done = () => {
            e.preventDefault();
            e.stopImmediatePropagation();
            e.stopPropagation();
        };
        if (this.attr(e, "data-reset") !== null && (e.key === "Enter" || e.key === " ")) {
            done();
            this.back();
            return;
        }
        const own = this.barAt(e);
        const s = own || (e.shiftKey ? this.bar(true) : undefined) || this.bar(false) || this.bar(true);
        if (!s || e.ctrlKey || e.metaKey || e.altKey) {
            return;
        }
        const [less, more] = s.across ? (this.rtl ? ["ArrowRight", "ArrowLeft"] : ["ArrowLeft", "ArrowRight"]) : ["ArrowUp", "ArrowDown"];
        const page = Math.max(s.shown, 1);
        const to: { [k: string]: number } = { PageUp: s.first - page, PageDown: s.first + page };
        if (own) {
            Object.assign(to, { [less]: s.first - 1, [more]: s.first + 1, Home: 0, End: s.count });
        }
        if (!Object.prototype.hasOwnProperty.call(to, e.key)) {
            return;
        }
        done();
        // a point's element is drawn anew: the bar moved takes the focus
        if (this.move(s.across ? null : to[e.key], s.across ? to[e.key] : null)) {
            this.focusBar(s);
        }
    }

    public destroy(): void {
        this.stopDrag();
    }
}
