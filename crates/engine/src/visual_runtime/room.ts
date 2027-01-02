// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): how a small visual gives way, first
// the axis titles, then the legend, then the axis's values and names, every other one, and last the
// items without room, which are counted (./cuts). The TypeScript twin of crates/render/src/room.rs,
// held equal by the engine's golden tests; docs/dev/render.md "In a small place" has the order.
"use strict";

import { aside } from "./side_legend";
import { clipTo, widthUnits } from "./style";

/** The least height of a visual that draws axis titles. */
const TITLES = 140;
/** Under this height a legend's row takes too much of the drawing: it goes beside one at least `WIDE` wide, and is left out of the others under `LOW`. */
const ROWED = 110;
const WIDE = 300;
const LOW = 96;
/** The letters a name on an axis is given before the names are drawn every other one. */
const LETTERS = 7;
/** The fewest letters left of a cut name, its ellipsis included: "I…" names nothing. */
const FEWEST = 4;

/** The least width of a scale beside its rows' names: under it the values' labels leave it theirs. */
export const SCALE = 48;

/** Whether a visual `h` high draws its axis titles. */
export function titled(h: number): boolean {
    return h >= TITLES;
}

/** Where the legend placed at `place` goes in a `w`×`h` visual: there, at the right, or nowhere (""). */
export function legendIn(place: string, w: number, h: number): string {
    if (aside(place) || h >= ROWED) {
        return place;
    }
    return w >= WIDE ? "Right" : h < LOW ? "" : place;
}

/** Every how many of `n` labels `step` pixels apart one is drawn, each needing `need` pixels: a number that reaches the last label too when one is near. */
export function every(n: number, step: number, need: number): number {
    const least = need / step;
    if (n < 2 || least <= 1) {
        return 1;
    }
    const last = n - 1;
    if (!(least <= last)) {
        // one label alone
        return n;
    }
    const from = Math.ceil(least);
    for (let e = from; e < 2 * from; e++) {
        if (last % e === 0) {
            return e;
        }
    }
    return from;
}

/** `every` for the ticks of an axis (a spec.ts `Domain`) drawn over `room` pixels, their texts `size` high. */
export function everyTick(d: { lo: number; hi: number; step: number; ticks: number[] }, room: number, size: number): number {
    return every(d.ticks.length, (d.step / (d.hi - d.lo)) * room, size + 1);
}

/** Whether two boxes (`[x0, y0, x1, y1]`) come within 1 px of each other. */
export function meets(a: number[], b: number[]): boolean {
    return a[0] < b[2] + 1 && b[0] < a[2] + 1 && a[1] < b[3] + 1 && b[1] < a[3] + 1;
}

/** `s` in `width` pixels, cut with an ellipsis ("" when too little of it is left to name anything). */
export function nameIn(s: string, size: number, width: number): string {
    const one = size * 0.55;
    if (widthUnits(s) * one <= width + 0.01) {
        return s;
    }
    const n = Math.floor(width / one);
    return n >= FEWEST && isFinite(n) ? clipTo(s, n) : "";
}

/** The smallest size a name is written at before it is cut. */
const LEAST_NAME = 8;

/** The size under `size`, to a tenth, at which `s` is whole in `width` pixels: `size` itself where it is, or where it would be cut at the smallest one too. */
export function nameSize(s: string, size: number, width: number): number {
    const units = widthUnits(s) * 0.55;
    if (units * size <= width + 0.01) {
        return size;
    }
    const less = Math.floor((width / units) * 10) / 10;
    return less >= LEAST_NAME && less < size ? less : size;
}

/** Most labels placed one by one: past them a drawing has no more. */
const MOST = 2000;

/** The room taken in a drawing `w` wide: its upright bars, pixel by pixel, and the labels placed. */
export class Taken {
    /** The top and the foot of the bars at each pixel across. */
    private bars: number[][] = [];
    private labels: number[][] = [];

    constructor(w: number) {
        const n = Math.min(Math.max(Math.ceil(w), 0), 20000);
        for (let i = 0; i < n; i++) {
            this.bars.push([Infinity, -Infinity]);
        }
    }

    private across(a: number, b: number): number[][] {
        return this.bars.slice(Math.max(Math.floor(a), 0), Math.max(Math.ceil(b), 0));
    }

    /** A bar from `x0` to `x1` across and `y0` to `y1` down. */
    bar(x0: number, x1: number, y0: number, y1: number): void {
        for (const b of this.across(x0, x1)) {
            b[0] = Math.min(b[0], y0);
            b[1] = Math.max(b[1], y1);
        }
    }

    /** Places the label at `b` (`[x0, y0, x1, y1]`) unless it would lie over another or, for one that is not `within` its own mark, over a bar. */
    place(b: number[], within: boolean): boolean {
        const over = (a: number[]) => a[0] < b[2] + 1 && b[0] < a[2] + 1 && a[1] + 1 < b[3] && b[1] + 1 < a[3];
        if (this.labels.length >= MOST || (!within && this.across(b[0] + 1, b[2] - 1).some((q) => b[3] > q[0] + 1 && b[1] < q[1] - 1)) || this.labels.some(over)) {
            return false;
        }
        this.labels.push(b);
        return true;
    }
}

/** The names `all` under an axis's bands `slot` wide in a visual `w` wide, each in its band, or every other one across several: band `i`'s name `s` and its middle, near the band's own, `cx`; null when it is left out. */
export function bandNames(all: string[], size: number, slot: number, w: number): (i: number, cx: number, s: string) => { x: number; s: string } | null {
    const most = all.reduce((a, s) => Math.max(a, widthUnits(s)), 0);
    const step = every(all.length, slot, Math.min(most, LETTERS) * size * 0.55 + 2);
    const lo = 2;
    const hi = w - 2;
    let end = -Infinity;
    return (i, cx, given) => {
        if (i % step !== 0) {
            return null;
        }
        const room = Math.min(slot * step - 2, hi - lo);
        // (a cut name fills its room: it keeps further from the next)
        const whole = widthUnits(given) * (size * 0.55) <= room;
        const s = nameIn(given, size, whole ? room : room - 4);
        const half = (widthUnits(s) * (size * 0.55)) / 2;
        const x = Math.max(Math.min(cx, hi - half), lo + half);
        if (s === "" || x - half < end + 1) {
            return null;
        }
        end = x + half;
        return { x, s };
    };
}
