// BIcraft Map (docs/formats/chart-pack.md "Map"): the reader's view of a map: the wheel and two
// fingers bring the place under them nearer or farther, a drag moves the map, and so do the keys
// (+ and -, 0 for the whole, Shift and the arrows) and the buttons. At its nearest and its farthest
// the wheel is the page's again. The view lives as long as the visual: nothing is written to the report.
"use strict";

import { Hit } from "./kit";
import { View } from "./map";
import { PLANS, Pose, UNIT } from "./map_plan";
import { word } from "./runtime/strings";

/** The pixels the pointer goes before a press is a drag, not a click. */
const SLOP = 4;
/** How much nearer a button or a key brings the map. */
const STEP = 1.6;
const ACTS: { [act: string]: string } = { in: "Zoom in", out: "Zoom out", whole: "Back to the whole map" };

/** The view `v` as its plan has it. */
function poseOf(v: View): Pose {
    return new Pose(v.plan || PLANS[0], v.x / UNIT, v.y / UNIT, v.side);
}

/** `p` as the input's `view`. */
function viewOf(p: Pose): number[] {
    return [Math.floor(p.x * UNIT + 0.5), Math.floor(p.y * UNIT + 0.5), p.side];
}

/** `v` with the world `side` pixels wide and the place at (`x`, `y`) of the visual where it is: the input's `view`. */
export function zoomed(v: View, side: number, x: number, y: number): number[] {
    const [a, b, w, h] = v.area;
    return viewOf(poseOf(v).zoomed(Math.floor(Math.min(Math.max(side, v.least), v.most)), x - a - w / 2, y - b - h / 2));
}

/** `v` after the place at (`x`, `y`) of the visual was pulled by (`dx`, `dy`) pixels, the map following the pointer: a globe turns. */
export function moved(v: View, dx: number, dy: number, x: number, y: number): number[] {
    const [a, b, w, h] = v.area;
    return viewOf(poseOf(v).moved([x - a - w / 2, y - b - h / 2], [dx, dy]));
}

export class MapMoves {
    /** The view asked for (null: the whole); the layout takes it (`input.view`). */
    public at: number[] | null = null;
    private view: View | null = null;
    /** The press just ended was a drag: its click selects nothing. */
    private dragged = false;
    private stopDrag: () => void = () => undefined;
    /** Two fingers: the view when they were laid, how far apart they were and where. */
    private pinch: { v: View; far: number; x: number; y: number } | null = null;
    private finger: { v: View; x: number; y: number } | null = null;

    constructor(private readonly root: HTMLElement, private readonly locale: string, private readonly redraw: () => void) {
        const on = (type: string, f: (e: any) => void, options?: any) => root.addEventListener(type, f, options);
        on("wheel", (e) => this.wheel(e), { passive: false });
        on("mousedown", (e) => this.press(e));
        on("touchstart", (e) => this.touch(e), { passive: false });
        on("touchmove", (e) => this.slide(e), { passive: false });
        // before the runtime's own listeners, which select and move between points
        on("click", (e) => this.click(e), true);
        on("keydown", (e) => this.key(e), true);
    }

    /** After each drawing: takes the view drawn and wires the buttons. */
    public drawn(svg: Element, view: View | undefined, hits: Hit[], drawn: (Element | null)[]): void {
        this.view = view || null;
        if (this.at !== null && view) {
            this.at = [view.x, view.y, view.side];
        }
        if (view) {
            svg.setAttribute("style", "cursor: grab");
        }
        for (const hit of hits) {
            const el = typeof hit.act === "string" ? drawn[hit.prim] : null;
            if (el) {
                const attrs: { [k: string]: string } = { tabindex: "0", focusable: "true", role: "button", "aria-label": word(this.locale, ACTS[hit.act]), "data-act": hit.act, style: "cursor: pointer" };
                for (const k of Object.keys(attrs)) {
                    el.setAttribute(k, attrs[k]);
                }
            }
        }
    }

    private go(to: number[] | null): void {
        const act = this.focused();
        this.at = to;
        this.redraw();
        if (act !== null && typeof this.root.querySelector === "function") {
            // the button pressed is drawn anew; the one that is gone leaves its focus to the next
            const el: any = this.root.querySelector(`[data-act=${act}]`) || this.root.querySelector("[data-act=in]");
            if (el) {
                el.focus();
            }
        }
    }

    /** The button that has the keyboard focus. */
    private focused(): string | null {
        const el: any = (document as any).activeElement;
        const inside = el && typeof this.root.contains === "function" && this.root.contains(el) && typeof el.getAttribute === "function";
        return inside ? el.getAttribute("data-act") : null;
    }

    private act(name: string): void {
        const v = this.view;
        if (v && name === "whole") {
            this.go(null);
        } else if (v) {
            this.go(zoomed(v, v.side * (name === "in" ? STEP : 1 / STEP), v.area[0] + v.area[2] / 2, v.area[1] + v.area[3] / 2));
        }
    }

    /** Where (`x`, `y`) of the page is in the visual. */
    private place(x: number, y: number): number[] {
        const r = typeof this.root.getBoundingClientRect === "function" ? this.root.getBoundingClientRect() : { left: 0, top: 0 };
        return [x - r.left, y - r.top];
    }

    private inside(v: View, p: number[]): boolean {
        const [x, y, w, h] = v.area;
        return p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + h;
    }

    private wheel(e: WheelEvent): void {
        const v = this.view;
        const p = this.place(e.clientX, e.clientY);
        if (!v || !this.inside(v, p) || e.deltaY === 0) {
            return;
        }
        // lines and pages (deltaMode 1 and 2) as pixels, at most a turn of a wheel at once
        const by = Math.max(Math.min(e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 100 : 1), 200), -200);
        const to = zoomed(v, v.side * Math.pow(2, -by / 200), p[0], p[1]);
        // at its end the map lets the page scroll
        if (to[2] !== v.side) {
            e.preventDefault();
            this.go(to);
        }
    }

    private actOf(e: Event): string | null {
        const t: any = e.target;
        return (t && typeof t.getAttribute === "function" && t.getAttribute("data-act")) || null;
    }

    private press(e: MouseEvent): void {
        this.dragged = false;
        const v = this.view;
        const doc: any = document;
        if (!v || (e.button !== undefined && e.button !== 0) || this.actOf(e) !== null || !this.inside(v, this.place(e.clientX, e.clientY)) || typeof doc.addEventListener !== "function") {
            return;
        }
        const from = [e.clientX, e.clientY];
        const at = this.place(e.clientX, e.clientY);
        const follow = (m: MouseEvent) => {
            const [dx, dy] = [m.clientX - from[0], m.clientY - from[1]];
            if (this.dragged || Math.abs(dx) >= SLOP || Math.abs(dy) >= SLOP) {
                this.dragged = true;
                this.go(moved(v, dx, dy, at[0], at[1]));
            }
        };
        const up = () => {
            doc.removeEventListener("mousemove", follow);
            doc.removeEventListener("mouseup", up);
        };
        this.stopDrag();
        this.stopDrag = up;
        doc.addEventListener("mousemove", follow);
        doc.addEventListener("mouseup", up);
    }

    /** Where two fingers are: between them, and how far apart. */
    private two(e: any): { far: number; x: number; y: number } {
        const [a, b] = [e.touches[0], e.touches[1]];
        const [x, y] = this.place((a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2);
        const [dx, dy] = [a.clientX - b.clientX, a.clientY - b.clientY];
        return { far: Math.max(Math.sqrt(dx * dx + dy * dy), 1), x, y };
    }

    private touch(e: any): void {
        const v = this.view;
        this.pinch = this.finger = null;
        if (v && e.touches.length === 2) {
            this.pinch = Object.assign({ v }, this.two(e));
            e.preventDefault();
        } else if (v && e.touches.length === 1 && !v.whole) {
            // (one finger on the whole map scrolls the page)
            this.finger = { v, x: e.touches[0].clientX, y: e.touches[0].clientY };
        }
    }

    private slide(e: any): void {
        if (this.pinch && e.touches.length === 2) {
            const [p, now] = [this.pinch, this.two(e)];
            const [x, y, side] = zoomed(p.v, (p.v.side * now.far) / p.far, p.x, p.y);
            this.dragged = true;
            this.go(moved(Object.assign({}, p.v, { x, y, side }), now.x - p.x, now.y - p.y, p.x, p.y));
            e.preventDefault();
        } else if (this.finger && e.touches.length === 1) {
            const [f, t] = [this.finger, e.touches[0]];
            const at = this.place(f.x, f.y);
            this.go(moved(f.v, t.clientX - f.x, t.clientY - f.y, at[0], at[1]));
            e.preventDefault();
        }
    }

    private click(e: MouseEvent): void {
        const act = this.actOf(e);
        if (!this.dragged && act === null) {
            return;
        }
        this.dragged = false;
        this.done(e);
        if (act !== null) {
            this.act(act);
        }
    }

    private done(e: Event): void {
        e.preventDefault();
        e.stopImmediatePropagation();
        e.stopPropagation();
    }

    private key(e: KeyboardEvent): void {
        const v = this.view;
        if (!v || e.ctrlKey || e.metaKey || e.altKey) {
            return;
        }
        const act = this.actOf(e);
        const named: { [k: string]: string } = { "+": "in", "=": "in", "-": "out", "0": "whole" };
        const to = act !== null && (e.key === "Enter" || e.key === " ") ? act : named[e.key];
        const arrows: { [k: string]: number[] } = { ArrowLeft: [1, 0], ArrowRight: [-1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] };
        const by = (e.shiftKey || act !== null) && Object.prototype.hasOwnProperty.call(arrows, e.key) ? arrows[e.key] : null;
        if (to !== undefined) {
            this.done(e);
            this.act(to);
        } else if (by !== null) {
            this.done(e);
            const [x, y, w, h] = v.area;
            this.go(moved(v, (by[0] * w) / 5, (by[1] * h) / 5, x + w / 2, y + h / 2));
        }
    }

    public destroy(): void {
        this.stopDrag();
    }
}
