// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the scroll of the items that have
// no room in the bullet, the dumbbell, the box plot and the gauge's small multiples. `Reader`, `View`
// and `thumbed` are the TypeScript twin of crates/render/src/item_scroll.rs, held equal by the
// engine's tests, and touch nothing of the browser; `ItemScroll` moves the items under the wheel, a
// finger, the bar (dragged, clicked, its keys) and the keys of the points. The place lives as long as
// the visual: nothing is written to the report.
"use strict";

import { Cut, MAX_ROWS, cut } from "./cuts";
import { keyAction } from "./keys";
import { cultureOf, word } from "./strings";
import { Look, Prim, r2 } from "./style";

/** The width a scroll bar takes, and what one down takes from the drawing's: it stands in the visual's margin for the rest. */
export const BAR = 10;
export const SIDE = 4;

const SVG = "http://www.w3.org/2000/svg";
/** The pixels a finger goes before it scrolls, not taps. */
const SLOP = 4;

/** What is said of the categories out of view, and of those in view where the reader scrolls. */
export const LEFT = "Categories not drawn: {0}";
export const SEEN = "Categories {0}–{1} of {2}";
/** The same of a gauge's small multiples. */
export const LEFT_MULTIPLES = "Small multiples not drawn: {0}";
export const SEEN_MULTIPLES = "Small multiples {0}–{1} of {2}";

/** A scroll bar: `count` items of which `shown` fit whole, from item `first`. */
export interface Bar {
    unit: string;
    /** It runs sideways. */
    across: boolean;
    first: number;
    shown: number;
    count: number;
    /** The items one step scrolls (a row of small multiples), and its length. */
    per: number;
    step: number;
    /** Where the wheel and a finger scroll, and the bar's strip (x, y, w, h). */
    area: number[];
    bar: number[];
    /** The thumb's start and length along the strip. */
    thumb: number[];
}

/** The items of a drawing in view: `shown` places of `count` items from item `first`, which moves by `per`. */
export class View {
    public readonly first: number;
    public readonly shown: number;
    /** After the last item in view. */
    public readonly end: number;
    /** The reader has a bar to move them. */
    public readonly bar: boolean;

    /** `o.$first` the first item the reader asked for (no scroll without it), `o.$still` a drawing no one scrolls. */
    constructor(o: any, public readonly count: number, shown: number, public readonly per: number) {
        const asked = o && typeof o.$first === "number" && isFinite(o.$first);
        this.shown = Math.max(shown, 1);
        const want = asked ? Math.floor(Math.min(Math.max(o.$first, 0), MAX_ROWS)) : 0;
        this.first = Math.floor(Math.min(want, lastOf(count, this.shown, per)) / per) * per;
        this.end = Math.min(this.first + this.shown, count);
        this.bar = asked && o.$still !== true && count > this.shown;
    }

    /** Counts the items out of view in the words of phrase `left`; for a reader who scrolls, says which are in view, in those of `seen`. */
    public countIn(cuts: Cut[], left: string, seen: string, lang: string): void {
        const out = this.count - (this.end - this.first);
        if (this.bar) {
            cuts.push({ key: seenText(seen, this.first, this.end, this.count, lang), counts: [out] });
        } else {
            cut(cuts, left, out);
        }
    }

    /** Draws the bar at the right of the items between `top` and `foot` of a drawing `w` wide, an item (a row of them) `step` high. */
    public down(prims: Prim[], k: Look, unit: string, step: number, w: number, top: number, foot: number, area: number[]): Bar | null {
        return this.strip(prims, k, unit, false, step, [w - BAR, top, BAR, foot - top], area);
    }

    /** Draws the bar under the items between `left` and `right`, in the margin at the foot of a drawing `h` high. */
    public across(prims: Prim[], k: Look, unit: string, step: number, left: number, right: number, h: number, area: number[]): Bar | null {
        return this.strip(prims, k, unit, true, step, [left, h - BAR, right - left, BAR], area);
    }

    private strip(prims: Prim[], k: Look, unit: string, across: boolean, step: number, bar: number[], area: number[]): Bar | null {
        if (!this.bar) {
            return null;
        }
        const track = across ? bar[2] : bar[3];
        const len = Math.min(Math.max((this.shown / Math.max(this.count, 1)) * track, Math.min(20, track)), track);
        const at = Math.min(Math.max((track - len) * (this.first / Math.max(this.count - this.shown, 1)), 0), track - len);
        const [x, y, w, h] = across ? [bar[0] + at, bar[1] + 3, len, 5] : [bar[0] + 3, bar[1] + at, 5, len];
        prims.push({ t: "rect", x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill: k.text, opacity: 1, rx: 2.5 });
        return { unit, across, first: this.first, shown: this.shown, count: this.count, per: this.per, step: r2(step), area: area.map(r2), bar: bar.map(r2), thumb: [r2(at), r2(len)] };
    }
}

/** The first item in view at the end of the scroll. */
function lastOf(count: number, shown: number, per: number): number {
    return Math.ceil(Math.max(count - shown, 0) / per) * per;
}

/** Items `first` to `end` (after the last) of `count`, in the words of phrase `key`. */
function seenText(key: string, first: number, end: number, count: number, lang: string): string {
    const c = cultureOf(lang);
    const whole = (n: number) => {
        const s = String(n);
        return s.length <= 3 || (s.length === 4 && c.minGrouping >= 2) ? s : s.replace(/\B(?=(\d{3})+$)/g, c.group);
    };
    return word(lang, key, whole(first + 1), whole(end), whole(count));
}

/** The bar `by` pixels further right. */
export function shiftBar(s: Bar, by: number): Bar {
    const to = (b: number[]) => [r2(b[0] + by), b[1], b[2], b[3]];
    return Object.assign({}, s, { area: to(s.area), bar: to(s.bar) });
}

/** The bar on the other side of a visual `w` pixels wide. */
export function mirrorBar(s: Bar, w: number): Bar {
    const flip = (b: number[]) => [r2(w - b[0] - b[2]), b[1], b[2], b[3]];
    return Object.assign({}, s, { area: flip(s.area), bar: flip(s.bar), thumb: s.across ? [r2(s.bar[2] - s.thumb[0] - s.thumb[1]), s.thumb[1]] : s.thumb });
}

/** A data point the keyboard reaches: a name kept from one drawing to the next, and the place of its item among them all (undefined: an item has several points). */
export interface ScrollPoint {
    key: string;
    el: any;
    at?: number;
}

/** The scroll of a visual's items, and the item the reader scrolled it to. */
export class ItemScroll {
    /** The first item in view: the next layout's input (`$first`). */
    public first = 0;
    private bar: Bar | null = null;
    private rtl = false;
    private strip: any = null;
    private points: ScrollPoint[] = [];
    /** The wheel's movement not yet worth a step. */
    private wheeled = 0;
    private stopDrag: () => void = () => undefined;

    constructor(private readonly root: HTMLElement, private readonly locale: string, private readonly redraw: () => void) {
        root.addEventListener("wheel", (e: WheelEvent) => this.wheel(e), { passive: false } as any);
        root.addEventListener("touchstart", (e: TouchEvent) => this.touch(e), { passive: true } as any);
        root.addEventListener("click", (e: MouseEvent) => this.beside(e));
        // before the runtime's own listener, which moves between the points drawn
        root.addEventListener("keydown", (e: KeyboardEvent) => this.key(e), true);
    }

    /** After each drawing: lays the bar's strip over it (null: every item has room), and says how many items there are and which are in view. */
    public show(svg: Element, bar: Bar | null | undefined, points: ScrollPoint[], rtl: boolean): void {
        this.bar = bar || null;
        this.first = bar ? bar.first : 0;
        this.strip = null;
        this.points = points;
        this.rtl = rtl;
        if (!bar) {
            return;
        }
        const says = seenText(bar.unit === "multiples" ? SEEN_MULTIPLES : SEEN, bar.first, Math.min(bar.first + bar.shown, bar.count), bar.count, this.locale);
        svg.setAttribute("aria-label", `${svg.getAttribute("aria-label") || ""}. ${says}`);
        for (const p of points) {
            if (p.at !== undefined) {
                p.el.setAttribute("aria-posinset", String(p.at + 1));
                p.el.setAttribute("aria-setsize", String(bar.count));
            }
        }
        const [x, y, width, height] = bar.bar;
        const attrs: { [k: string]: any } = {
            x, y, width, height, fill: "#000000", "fill-opacity": 0, tabindex: 0, focusable: "true", role: "scrollbar", class: "bicraft-point bicraft-bar", "aria-orientation": bar.across ? "horizontal" : "vertical",
            "aria-valuemin": 0, "aria-valuemax": this.last(bar), "aria-valuenow": bar.first, "aria-valuetext": says, "aria-label": word(this.locale, bar.across ? "Scroll sideways" : "Scroll"),
        };
        const strip = document.createElementNS(SVG, "rect");
        for (const k of Object.keys(attrs)) {
            strip.setAttribute(k, String(attrs[k]));
        }
        strip.addEventListener("mousedown", (e: any) => this.press(e, strip));
        strip.addEventListener("click", (e: any) => e.stopPropagation());
        svg.appendChild(strip);
        this.strip = strip;
    }

    private last(b: Bar): number {
        return lastOf(b.count, b.shown, b.per);
    }

    /** `first` as an item the view can start at. */
    private placed(b: Bar, first: number): number {
        return Math.min(Math.max(Math.round(first / b.per) * b.per, 0), this.last(b));
    }

    /** Scrolls so that `first` is the first item in view; whether anything moved. The focus stays on its item, or goes to the bar when that is out of view. */
    private scrollTo(first: number): boolean {
        const b = this.bar;
        const to = b ? this.placed(b, first) : 0;
        if (!b || to === b.first) {
            return false;
        }
        const active = (document as any).activeElement;
        const onBar = this.strip !== null && active === this.strip;
        const on = this.points.filter((p) => p.el === active)[0];
        this.first = to;
        this.redraw();
        if (onBar || on) {
            const same = on ? this.points.filter((p) => p.key === on.key)[0] : undefined;
            this.focus(same ? same.el : this.strip);
        }
        return true;
    }

    private focus(el: any): void {
        if (el && typeof el.focus === "function") {
            el.focus({ preventScroll: true });
        }
    }

    /** A click beside the points: the bar takes the keys, which a browser then gives to nothing. */
    private beside(e: MouseEvent): void {
        const on: any = e.target;
        const point = on && typeof on.getAttribute === "function" && on.getAttribute("data-row") !== null;
        if (this.strip !== null && !point && on !== this.strip) {
            this.focus(this.strip);
        }
    }

    /** Whether a place on the screen is over the items. */
    private inside(b: Bar, x: number, y: number): boolean {
        const r = this.root.getBoundingClientRect();
        const [dx, dy] = [x - r.left - b.area[0], y - r.top - b.area[1]];
        return dx >= 0 && dy >= 0 && dx <= b.area[2] && dy <= b.area[3];
    }

    private back(b: Bar): number {
        return b.across && this.rtl ? -1 : 1;
    }

    private wheel(e: WheelEvent): void {
        const b = this.bar;
        // (a legend that scrolls takes the wheel over it)
        if (!b || e.defaultPrevented || !this.inside(b, e.clientX, e.clientY)) {
            return;
        }
        const sideways = Math.abs(e.deltaX) > Math.abs(e.deltaY);
        if (sideways && !b.across) {
            return;
        }
        // lines and pages (deltaMode 1 and 2) as pixels; sideways, right to left goes back
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? b.shown * b.step : 1;
        this.wheeled += (sideways ? e.deltaX * this.back(b) : e.deltaY) * unit;
        const step = Math.max(b.step, 1);
        const steps = Math.trunc(this.wheeled / step);
        if (steps !== 0) {
            this.wheeled -= steps * step;
            if (!this.scrollTo(b.first + steps * b.per)) {
                // at its end: the page scrolls
                this.wheeled = 0;
                return;
            }
        }
        e.preventDefault();
    }

    /** Pixels the thumb goes from one end to the other. */
    private free(b: Bar): number {
        return Math.max(b.bar[b.across ? 2 : 3] - b.thumb[1], 1);
    }

    /** A press on the bar: on its thumb a drag, beside it a page. */
    private press(e: MouseEvent, strip: Element): void {
        const b = this.bar;
        if (!b) {
            return;
        }
        e.preventDefault();
        e.stopPropagation();
        this.focus(strip);
        const r = strip.getBoundingClientRect();
        const along = (m: MouseEvent) => (b.across ? m.clientX : m.clientY);
        const from = along(e);
        const at = from - (b.across ? r.left : r.top);
        const [t0, len] = b.thumb;
        if (at < t0 || at > t0 + len) {
            this.scrollTo(b.first + (at < t0 ? -1 : 1) * this.back(b) * b.shown);
            return;
        }
        const doc: any = document;
        if (typeof doc.addEventListener !== "function") {
            return;
        }
        const move = (m: MouseEvent) => {
            this.scrollTo(b.first + ((along(m) - from) / this.free(b)) * this.last(b) * this.back(b));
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

    /** One finger: on the bar it drags the thumb, elsewhere the items follow it. */
    private touch(e: TouchEvent): void {
        const b = this.bar;
        const p = e.touches && e.touches.length === 1 ? e.touches[0] : null;
        const onBar = this.strip !== null && e.target === this.strip;
        if (!b || !p || (!onBar && !this.inside(b, p.clientX, p.clientY))) {
            return;
        }
        const el: any = e.target;
        let on = false;
        const move = (m: TouchEvent) => {
            const q = m.touches[0];
            const [dx, dy] = q ? [q.clientX - p.clientX, q.clientY - p.clientY] : [0, 0];
            const by = b.across ? dx : dy;
            if (!on) {
                if (Math.max(Math.abs(dx), Math.abs(dy)) < SLOP) {
                    return;
                }
                const ahead = (by < 0 === onBar ? -1 : 1) * this.back(b);
                if (m.touches.length !== 1 || Math.abs(by) < Math.abs(b.across ? dy : dx) || this.placed(b, b.first + ahead * b.per) === b.first) {
                    // across the bar, or at its end: the page moves
                    end();
                    return;
                }
                on = true;
            }
            m.preventDefault();
            const items = onBar ? (by / this.free(b)) * this.last(b) : (-by / Math.max(b.step, 1)) * b.per;
            this.scrollTo(b.first + items * this.back(b));
        };
        // the element touched gets the finger's events even once a drawing replaced it
        const end = () => {
            el.removeEventListener("touchmove", move);
            el.removeEventListener("touchend", end);
            el.removeEventListener("touchcancel", end);
        };
        el.addEventListener("touchmove", move, { passive: false });
        el.addEventListener("touchend", end);
        el.addEventListener("touchcancel", end);
    }

    /** The bar's keys, and those of a point that go past the items in view. */
    private key(e: KeyboardEvent): void {
        const b = this.bar;
        if (!b || e.altKey) {
            return;
        }
        const action = keyAction(e.key, e.ctrlKey || e.metaKey, e.shiftKey, this.rtl);
        const page = e.key === "PageDown" ? 1 : e.key === "PageUp" ? -1 : 0;
        const way = action === "next" ? 1 : action === "previous" ? -1 : 0;
        const done = () => {
            e.preventDefault();
            e.stopImmediatePropagation();
            e.stopPropagation();
        };
        if (this.strip !== null && e.target === this.strip) {
            if (way !== 0 || page !== 0) {
                this.scrollTo(b.first + way * b.per + page * b.shown);
                done();
            } else if (action === "first" || action === "last") {
                this.scrollTo(action === "first" ? 0 : b.count);
                done();
            }
            return;
        }
        const at = this.points.findIndex((p) => p.el === e.target);
        const end = this.points.length - 1;
        if (at < 0) {
            return;
        }
        const go = (to: number) => this.focus((this.points[Math.min(Math.max(to, 0), this.points.length - 1)] || { el: this.strip }).el);
        if (page !== 0) {
            go(this.scrollTo(b.first + page * b.shown) ? at : page > 0 ? end : 0);
            done();
        } else if (action === "first" || action === "last") {
            this.scrollTo(action === "first" ? 0 : b.count);
            go(action === "first" ? 0 : this.points.length - 1);
            done();
        } else if (way !== 0 && at === (way > 0 ? end : 0)) {
            // past the last (or first) point in view: the next item comes in
            const key = this.points[at].key;
            if (this.scrollTo(b.first + way * b.per)) {
                const was = this.points.findIndex((p) => p.key === key);
                go(was >= 0 ? was + way : way > 0 ? 0 : this.points.length - 1);
                done();
            }
        }
    }
}
