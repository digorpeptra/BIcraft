// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the one-row legends of BIcraft's
// visuals. A row whose entries do not all fit shows them from the one the reader scrolled to, with
// "+7" for those out of view; on screen a scroll bar under it takes the wheel, the pointer and the
// keyboard. The layout half (`legendRowOf`, `mirrorLegend`) is the TypeScript twin of
// crates/render/src/legends.rs, held equal by the engine's golden tests; the other half
// (`LegendScroll`) stands for the app's scroll bar (crates/ui/src/visual_scroll.rs).
"use strict";

import { word } from "./strings";
import { Ink, inked } from "./contrast";
import { shift } from "./direction";
import { Look, clipTo, dot, estW, lineWidth, minimal, r2, swatch, textW } from "./style";

const SVG = "http://www.w3.org/2000/svg";
/** From an entry's swatch to its name, and from a line's. */
const SWATCH = 14;
const STROKE = 20;

/** The shape of a legend's swatch, its mark's: a bar, a disc, a line, a line with a point on it. */
export type Key = "bar" | "disc" | "line" | "dotted";

/** The shape of the mark that ink `kind` tells apart in high contrast. */
export function keyOf(kind: Ink["kind"]): Key {
    return kind === "dash" ? "dotted" : kind === "shape" || kind === "hollow" ? "disc" : "bar";
}

/** From a swatch's left to the name. */
export function reach(key: Key): number {
    return key === "line" || key === "dotted" ? STROKE : SWATCH;
}

/** Draws the swatch from `x`, its middle at `cy`; `ink` and `n` tell it from the others in high contrast ("": nothing does). */
export function pushKey(out: any[], k: Look, key: Key, x: number, cy: number, color: string, ink: Ink["kind"] | "", n: number): void {
    const mark = (p: any) => out.push(ink === "" ? p : inked(p, ink, n));
    if (key === "bar") {
        mark(swatch(k, x, cy - 5, 10, color));
    } else if (key === "disc") {
        mark({ t: "circle", cx: r2(x + 5), cy: r2(cy), r: 5, fill: color, opacity: 1 });
    } else {
        mark({ t: "path", points: [[r2(x), r2(cy)], [r2(x + STROKE - 4), r2(cy)]], stroke: color, width: r2(lineWidth(k)) });
        if (key === "dotted" && !minimal(k)) {
            out.push(dot(k, x + (STROKE - 4) / 2, cy, 3.5, color, 1));
        }
    }
}

/** Moves a legend's row, drawn from primitive `from` on and ending at `end`, along its side: where the look says, up to `right`. */
export function settleRow(out: any[], from: number, end: number, right: number, k: Look): void {
    const dx = (right - end) * (k.align || 0);
    if (dx > 0) {
        shift(out, from, dx);
    }
}

/** The scroll bar's thickness, and the shortest strip one is laid on. */
const BAR = 4;
const BAR_LEAST = 24;
/** Most entries named in the tooltip of "+7", and most characters of each. */
const TIP = 30;
const TIP_CHARS = 200;
/** The furthest entry a layout's input may ask for. */
const MAX_FIRST = 1000000;

/** Where a legend's row is: from `x0` to `right`, `top` and `height` its band (where the wheel scrolls it), its scroll bar from `bar` down; `gap` between two entries, `size` its text's, `key` from an entry's swatch to its name. */
export interface Place {
    x0: number;
    right: number;
    top: number;
    height: number;
    bar: number;
    gap: number;
    size: number;
    key: number;
}

/** A legend whose entries overflow its row: what the reader scrolls, and the entries out of view. */
export interface LegendView {
    /** The first entry shown, the first one shown at the row's end, the entries shown and all. */
    first: number;
    last: number;
    shown: number;
    count: number;
    /** An entry's mean length along the row. */
    step: number;
    /** Where the wheel scrolls, and the bar's strip (x, y, w, h). */
    area: number[];
    bar: number[];
    /** The thumb's start and length along the strip, and its colour. */
    thumb: number[];
    ink: string;
    /** The box of the "+7", and the entries it stands for (the first ones). */
    mark: number[];
    rest: string[];
    /** The visual reads from right to left: the first entry is at the right. */
    reversed: boolean;
    /** The entries stand one under the other, or on several lines: the bar runs down, and what is counted and scrolled is a line. */
    down?: boolean;
}

/** The view of a legend of `count` lines `step` apart which shows `shown` of them from `first` on: `area` the box they stand in, `bar` its scroll bar's strip, `mark` its "+7" for the entries `rest`; null when all is shown. */
export function legendLines(first: number, shown: number, count: number, step: number, area: number[], bar: number[], mark: number[], ink: string, rest: string[]): LegendView | null {
    const last = count - shown;
    if (last <= 0) {
        return null;
    }
    const len = Math.min(Math.max((bar[3] * shown) / count, BAR_LEAST / 2), bar[3]);
    return {
        first,
        last,
        shown,
        count,
        step: r2(step),
        area: area.map(r2),
        bar: bar.map(r2),
        thumb: [r2(((bar[3] - len) * first) / last), r2(len)],
        ink,
        mark: mark.map(r2),
        rest: rest.slice(0, TIP).map((s) => clip(s, TIP_CHARS)),
        reversed: false,
        down: true,
    };
}

/** The strip of a legend's bar that runs down from `top` to `foot`, its right edge at `right`. */
export function legendStrip(right: number, top: number, foot: number): number[] {
    return [right - BAR, top, BAR, Math.max(foot - top, 0)];
}

/** An entry a row draws: its index, its swatch's left and its name as it fits. */
export interface Entry { i: number; x: number; name: string; }

/** What a row draws: the entries, the "+7" and its left, the view of a row that overflows, where its last entry ends, and whether it has no room for an entry or cuts the name of the first it shows (a title before it gives way). */
export interface Row { entries: Entry[]; mark: { x: number; name: string } | null; view: LegendView | null; end: number; squeezed: boolean; }

function clip(s: string, n: number): string {
    const a = Array.from(s);
    return a.length <= n ? s : a.slice(0, Math.max(n - 1, 0)).join("") + "…";
}

/** `s` shortened so its estimated width fits `width` ("" when not 2 average letters fit). */
function fit(s: string, size: number, width: number): string {
    if (estW(s, size) <= width) {
        return s;
    }
    const n = Math.floor(width / (size * 0.55));
    return n < 2 ? "" : clipTo(s, n);
}

/** A legend's title before its items, its middle at `cy`, when it fits; where the items start. `dress` gives a text its settings. */
export function legendTitleBefore(out: any[], k: Look, title: string, x0: number, cy: number, right: number, size: number, dress: (p: any) => any): number {
    const s = title === "" ? "" : fit(title, size, 140);
    const wd = estW(s, size);
    if (s === "" || x0 + wd > right) {
        return x0;
    }
    out.push(dress(textW(x0, cy, s, size, k.label, "start", 0, 600)));
    return x0 + wd + 14;
}

/** The first entry a layout is asked for, as a whole number. */
export function legendFirst(v: any): number {
    return typeof v === "number" && isFinite(v) ? Math.floor(Math.min(Math.max(v, 0), MAX_FIRST)) : 0;
}

/** Lays the entries `names` in the row `at`, each named `short` when it has the room, from entry `want` on when they do not all fit; `ink` the scroll bar's. */
export function legendRowOf(names: string[], short: (s: string) => string, at: Place, want: number, ink: string): Row {
    const n = names.length;
    let labels = names.map(short);
    const wide = (s: string) => at.key + estW(s, at.size);
    // the entries from `from` that fit before `end`
    const fitted = (from: number, end: number): Entry[] => {
        let x = at.x0;
        const l: Entry[] = [];
        for (let i = from; i < labels.length; i++) {
            if (x + wide(labels[i]) > end) {
                break;
            }
            l.push({ i, x, name: labels[i] });
            x += wide(labels[i]) + at.gap;
        }
        return l;
    };
    const squeezed = (l: Entry[]) => l.length === 0 || l[0].name !== short(names[l[0].i]);
    const all = fitted(0, at.right);
    if (all.length === n) {
        const tail = all[n - 1];
        return { entries: all, mark: null, view: null, end: tail ? tail.x + wide(tail.name) : at.x0, squeezed: false };
    }
    const end = at.right - estW("+" + n, at.size) - at.gap;
    const cut = (to: number): boolean => {
        labels = labels.map((s) => fit(s, at.size, to - at.x0 - at.key));
        // a series without a name keeps its swatch
        return labels.every((s, i) => s !== "" || names[i] === "");
    };
    if (n === 1 || !cut(end)) {
        // one entry, or no room for one and the mark: the first, cut
        labels = names.slice(0, 1).map(short);
        const one = cut(at.right) ? fitted(0, at.right) : [];
        return { entries: one, mark: null, view: null, end: at.right, squeezed: squeezed(one) };
    }
    let last = n;
    let x = at.x0;
    // (a hair less: added up from the row's start, the same widths can come out longer)
    while (last > 0 && x + wide(labels[last - 1]) <= end - 1e-6) {
        x += wide(labels[last - 1]) + at.gap;
        last -= 1;
    }
    last = Math.min(last, n - 1);
    const first = Math.min(want, last);
    const entries = fitted(first, end);
    const shown = Math.max(entries.length, 1);
    const tail = entries[entries.length - 1];
    const mx = tail ? tail.x + wide(tail.name) + at.gap : at.x0;
    const mark = "+" + (n - shown);
    const strip = end - at.x0;
    const len = Math.min(Math.max((strip * shown) / n, BAR_LEAST / 2), strip);
    let sum = 0;
    for (const s of labels) {
        sum += wide(s) + at.gap;
    }
    const view: LegendView = {
        first,
        last,
        shown,
        count: n,
        step: r2(sum / n),
        area: [at.x0, at.top, at.right - at.x0, at.height].map(r2),
        bar: [at.x0, at.bar, strip, BAR].map(r2),
        thumb: [r2(((strip - len) * first) / Math.max(last, 1)), r2(len)],
        ink,
        mark: [mx, at.top, estW(mark, at.size), at.height].map(r2),
        rest: names.slice(0, first).concat(names.slice(first + shown)).slice(0, TIP).map((s) => clip(s, TIP_CHARS)),
        reversed: false,
    };
    return { entries, mark: { x: mx, name: mark }, view, end: at.right, squeezed: squeezed(entries) };
}

/** The legend on the other side of a visual `w` pixels wide. */
export function mirrorLegend(v: LegendView, w: number): LegendView {
    const flip = (b: number[]) => [r2(w - b[0] - b[2]), b[1], b[2], b[3]];
    const flipped = { area: flip(v.area), bar: flip(v.bar), mark: flip(v.mark) };
    return Object.assign({}, v, flipped, v.down ? {} : { thumb: [r2(v.bar[2] - v.thumb[0] - v.thumb[1]), v.thumb[1]], reversed: !v.reversed });
}

/** The scroll bar of a visual's legend, and the entry the reader scrolled it to. */
export class LegendScroll {
    /** The first entry in view: the next layout's input. */
    public first = 0;
    private view: LegendView | null = null;
    private strip: any = null;
    private wheeled = 0;
    private stopDrag: () => void = () => undefined;
    private readonly root: HTMLElement;
    private readonly locale: string;
    private readonly redraw: () => void;

    constructor(root: HTMLElement, locale: string, redraw: () => void) {
        this.root = root;
        this.locale = locale;
        this.redraw = redraw;
        root.addEventListener("wheel", (e: WheelEvent) => this.wheel(e), { passive: false } as any);
    }

    /** Lays the scroll bar of the legend just drawn (null: its entries all fit) in `svg`; `ink` the high-contrast colour. */
    public show(svg: Element, view: LegendView | null | undefined, ink?: string): void {
        this.view = view || null;
        this.first = view ? view.first : 0;
        this.strip = null;
        if (!view) {
            return;
        }
        const add = (attrs: { [k: string]: any }): Element => {
            const el = document.createElementNS(SVG, "rect");
            for (const k of Object.keys(attrs)) {
                el.setAttribute(k, String(attrs[k]));
            }
            svg.appendChild(el);
            return el;
        };
        const box = (b: number[]) => ({ x: b[0], y: b[1], width: b[2], height: b[3], fill: "#000000", "fill-opacity": 0 });
        // the entries out of view, named over the "+7"
        const names = document.createElementNS(SVG, "title");
        names.textContent = view.rest.join("\n");
        add(box(view.mark)).appendChild(names);
        const [x, y, w, h] = view.bar;
        const down = view.down === true;
        if (view.last <= 0 || (down ? h : w) < BAR_LEAST) {
            return;
        }
        const [at, len] = view.thumb;
        add({ x: down ? x : x + at, y: down ? y + at : y, width: down ? w : len, height: down ? len : h, rx: BAR / 2, fill: ink || view.ink, "pointer-events": "none" });
        const strip = add(Object.assign(box(view.bar), {
            tabindex: 0, focusable: "true", role: "scrollbar", class: "bicraft-point", "aria-orientation": down ? "vertical" : "horizontal", "aria-valuemin": 0, "aria-valuemax": view.last, "aria-valuenow": view.first,
            "aria-valuetext": `${view.first + 1}–${view.first + view.shown} / ${view.count}`, "aria-label": word(this.locale, "Scroll the legend"),
        }));
        strip.addEventListener("mousedown", (e: any) => this.press(e, strip));
        strip.addEventListener("click", (e: any) => e.stopPropagation());
        strip.addEventListener("keydown", (e: any) => this.key(e));
        this.strip = strip;
    }

    /** Scrolls so that `first` is the first entry in view; whether anything moved. */
    private scrollTo(first: number): boolean {
        const v = this.view;
        const to = v ? Math.min(Math.max(first, 0), v.last) : 0;
        if (!v || to === v.first) {
            return false;
        }
        const active = this.strip !== null && (document as any).activeElement === this.strip;
        this.first = to;
        this.redraw();
        if (active && this.strip && typeof this.strip.focus === "function") {
            this.strip.focus();
        }
        return true;
    }

    private wheel(e: WheelEvent): void {
        const v = this.view;
        if (!v || v.last <= 0) {
            return;
        }
        const r = this.root.getBoundingClientRect();
        const [x, y] = [e.clientX - r.left - v.area[0], e.clientY - r.top - v.area[1]];
        if (x < 0 || y < 0 || x > v.area[2] || y > v.area[3]) {
            return;
        }
        // lines and pages (deltaMode 1 and 2) as pixels; sideways, right to left goes back
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? v.area[v.down ? 3 : 2] : 1;
        const sideways = Math.abs(e.deltaX) > Math.abs(e.deltaY);
        this.wheeled += (sideways ? e.deltaX * (v.reversed ? -1 : 1) : e.deltaY) * unit;
        const step = Math.max(v.step, 1);
        const steps = Math.trunc(this.wheeled / step);
        if (steps !== 0) {
            this.wheeled -= steps * step;
            if (!this.scrollTo(v.first + steps)) {
                // at its end: the page scrolls
                this.wheeled = 0;
                return;
            }
        }
        e.preventDefault();
    }

    /** A press on the bar: on its thumb a drag, beside it a page. */
    private press(e: MouseEvent, strip: Element): void {
        const v = this.view;
        if (!v) {
            return;
        }
        e.preventDefault();
        e.stopPropagation();
        const back = v.reversed ? -1 : 1;
        const box = strip.getBoundingClientRect();
        const along = (m: MouseEvent) => (v.down ? m.clientY : m.clientX);
        const at = along(e) - (v.down ? box.top : box.left);
        const [t0, len] = v.thumb;
        if (at < t0 || at > t0 + len) {
            this.scrollTo(v.first + (at < t0 ? -1 : 1) * back * v.shown);
            return;
        }
        const doc: any = document;
        if (typeof doc.addEventListener !== "function") {
            return;
        }
        const free = Math.max(v.bar[v.down ? 3 : 2] - len, 1);
        const move = (m: MouseEvent) => {
            this.scrollTo(v.first + Math.round(((along(m) - along(e)) / free) * v.last) * back);
        };
        const up = () => {
            doc.removeEventListener("mousemove", move);
            doc.removeEventListener("mouseup", up);
        };
        this.stopDrag();
        this.stopDrag = up;
        doc.addEventListener("mousemove", move);
        doc.addEventListener("mouseup", up);
    }

    private key(e: KeyboardEvent): void {
        const v = this.view;
        if (!v) {
            return;
        }
        const back = v.reversed ? -1 : 1;
        const by: { [key: string]: number } = {
            ArrowLeft: -back, ArrowRight: back, ArrowUp: -1, ArrowDown: 1, PageUp: -v.shown, PageDown: v.shown, Home: -v.count, End: v.count,
        };
        const step = by[e.key];
        if (typeof step === "number") {
            this.scrollTo(v.first + step);
            e.preventDefault();
            e.stopPropagation();
        }
    }
}
