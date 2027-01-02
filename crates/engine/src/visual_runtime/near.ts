// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): what the pointer reads of lines anywhere in
// their plot, the category nearest in x at any height (docs/formats/tooltips.md "Near a point"): its tooltip, with
// every line's value there, a line down the plot and a dot on each line. The twin of crates/render/src/hover.rs
// (`Plot`). A click keeps to the marks.
"use strict";

import { TooltipItem } from "./tooltips";

/** A value of a line: its place in the drawing and its line's colour, as painted. */
export interface LinePoint {
    x: number;
    y: number;
    color: string;
}

/** What a point says: the selection id of its rows (`row` tells two points of the same ones), the head of its tooltip and its lines. */
export interface Reading {
    row: number;
    id: any;
    head: string;
    lines: TooltipItem[];
}

/** The plots of a drawing (one per small multiple). */
export interface Near {
    /** The drawing's width and height. */
    size: [number, number];
    /** Each plot's x, y, width and height, and its lines' points. */
    plots: { area: number[]; points: LinePoint[] }[];
    read: (plot: number, point: number) => Reading;
    /** The colour of the line down the plot. */
    guide: string;
    /** The targets the plot is read through, by their row: its lines and their points. */
    through: { [row: number]: boolean };
}

/** Most lines of a tooltip. */
const MAX_LINES = 12;
/** Two points at most this far apart in x are of one category. */
const SAME = 0.05;
/** How far out of the plot the disc of a point at its edge reaches. */
const EDGE = 8;
const SVG = "http://www.w3.org/2000/svg";

/** A category: its x, its points and, once read, its tooltip. */
interface Stop {
    x: number;
    of: number[];
    items?: TooltipItem[];
}

export class NearReader {
    /** Each plot's categories, in the order of x, found once. */
    private readonly stops: (Stop[] | undefined)[] = [];
    private shown: Stop | null = null;
    /** The drawing of the marks, over the visual's own: one laid in it would have the lines of thousands of points painted again at each move. */
    private layer: Element | null = null;

    constructor(private readonly near: Near, private readonly container: Element) {}

    /** Whether the plot is read through target row `row` (-1: no target). */
    public through(row: number): boolean {
        return row < 0 || this.near.through[row] === true;
    }

    /** What the pointer at (`x`, `y`) of the window reads, its marks drawn; null out of the plots. `on`: over a point. */
    public at(x: number, y: number, on: boolean): { items: TooltipItem[]; id: any } | null {
        const r = this.container.getBoundingClientRect();
        const px = ((x - r.left) * this.near.size[0]) / (r.width || 1);
        const py = ((y - r.top) * this.near.size[1]) / (r.height || 1);
        const pad = on ? EDGE : 0;
        for (let p = this.near.plots.length - 1; p >= 0; p--) {
            const { area, points } = this.near.plots[p];
            if (!(px >= area[0] - pad && px <= area[0] + area[2] + pad && py >= area[1] - pad && py <= area[1] + area[3] + pad)) {
                continue;
            }
            const stop = this.nearest(p, px);
            if (stop) {
                const close = stop.of.reduce((a, b) => (Math.abs(points[b].y - py) < Math.abs(points[a].y - py) ? b : a));
                this.draw(p, stop);
                return { items: this.items(p, stop), id: this.near.read(p, close).id };
            }
        }
        this.clear();
        return null;
    }

    /** Takes the marks away. */
    public clear(): void {
        if (this.layer && this.layer.parentNode) {
            this.layer.parentNode.removeChild(this.layer);
        }
        this.layer = this.shown = null;
    }

    private nearest(p: number, x: number): Stop | null {
        let stops = this.stops[p];
        if (!stops) {
            const points = this.near.plots[p].points;
            stops = [];
            for (const i of points.map((_, i) => i).sort((a, b) => points[a].x - points[b].x || a - b)) {
                const last = stops[stops.length - 1];
                if (last && points[i].x - last.x <= SAME) {
                    last.of.push(i);
                } else {
                    stops.push({ x: points[i].x, of: [i] });
                }
            }
            this.stops[p] = stops;
        }
        // the first at or after x, or the one before it
        let [lo, hi] = [0, stops.length];
        while (lo < hi) {
            const mid = (lo + hi) >> 1;
            if (stops[mid].x < x) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        const [a, b] = [stops[lo - 1], stops[lo]];
        return a && b ? (x - a.x <= b.x - x ? a : b) : a || b || null;
    }

    private items(p: number, stop: Stop): TooltipItem[] {
        if (!stop.items) {
            const out: TooltipItem[] = [];
            const read: { [row: number]: boolean } = {};
            for (const i of stop.of) {
                const r = this.near.read(p, i);
                if (!read[r.row]) {
                    read[r.row] = true;
                    r.lines.forEach((l, n) => out.push(n === 0 ? Object.assign({}, l, { color: this.near.plots[p].points[i].color }) : l));
                    if (out.length > 0 && r.head !== "" && out[0].header === undefined) {
                        out[0].header = r.head;
                    }
                }
            }
            stop.items = out.slice(0, MAX_LINES);
        }
        return stop.items;
    }

    private draw(p: number, stop: Stop): void {
        if (this.shown === stop) {
            return;
        }
        const { area, points } = this.near.plots[p];
        const el = (name: string, attrs: { [k: string]: any }) => {
            const e = document.createElementNS(SVG, name);
            Object.keys(attrs).forEach((k) => e.setAttribute(k, String(attrs[k])));
            return e;
        };
        const g = el("g", {});
        g.appendChild(el("line", { x1: stop.x, x2: stop.x, y1: area[1], y2: area[1] + area[3], stroke: this.near.guide, "stroke-width": 1 }));
        for (const i of stop.of) {
            if (points[i].y >= area[1] - 0.5 && points[i].y <= area[1] + area[3] + 0.5) {
                g.appendChild(el("circle", { cx: stop.x, cy: points[i].y, r: 4.5, fill: points[i].color }));
            }
        }
        if (!this.layer || !this.layer.parentNode) {
            const [w, h] = this.near.size;
            // (it follows the visual's drawing, and is drawn up over it, whatever places the two)
            this.layer = el("svg", { width: w, height: h, "pointer-events": "none", "aria-hidden": "true", style: `display: block; position: relative; margin-top: -${h}px; pointer-events: none; will-change: transform` });
            const parent = this.container.parentNode;
            if (parent) {
                parent.insertBefore(this.layer, this.container.nextSibling);
            }
        }
        while (this.layer.firstChild) {
            this.layer.removeChild(this.layer.firstChild);
        }
        this.layer.appendChild(g);
        this.shown = stop;
    }
}
