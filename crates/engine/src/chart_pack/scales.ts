// How an axis of BIcraft's own visuals places its values (docs/formats/chart-pack.md "Logarithmic and reversed axes"): evenly or by
// their logarithm, from the low ones to the high or the other way. The TypeScript twin of
// crates/render/src/chart_pack/scales.rs.
"use strict";

import { FormatUnit, compact, optBool } from "./kit";
import { formatNumber } from "./runtime/format";
import { Domain, domain, tickDecimals } from "./spec";

/** A logarithmic axis of more powers of ten than this has no tick between them. */
const FEW = 3;
/** Most ticks that are powers of ten. */
const MOST = 8;
/** Of two numbers that are the same but for their last digits. */
const NEAR = 1e-9;

/** 10 to the power `k`, as it is written. */
function ten(k: number): number {
    return Number(`1e${k}`);
}

/** The scale of one axis: by the logarithm of its values (`log`: those of zero or less have no place), from the high ones to the low (`back`). */
export class Scale {
    public readonly log: boolean;
    public readonly back: boolean;

    /** That of axis `axis` ("x" or "y"). */
    constructor(o: any, axis: string) {
        this.log = optBool(o, `${axis}Log`, false);
        this.back = optBool(o, `${axis}Reversed`, false);
    }

    /** Whether `v` has a place on the axis. */
    public holds(v: number): boolean {
        return !this.log || v > 0;
    }

    /** `v` in what the axis is even in: itself, or its logarithm. */
    public even(v: number): number {
        return this.log ? Math.log10(Math.max(v, 0)) : v;
    }

    /** The value `even` gives `t` of. */
    public real(t: number): number {
        return this.log ? Math.pow(10, t) : t;
    }

    /** Where `t`, in what the axis is even in, stands between `from` and `to`, the pixels of the axis's first end and of its last. */
    public placeEven(t: number, d: Domain, from: number, to: number): number {
        const lo = this.even(d.lo);
        const part = (t - lo) / (this.even(d.hi) - lo);
        return from + (this.back ? 1 - part : part) * (to - from);
    }

    /** Where `v` stands, as `placeEven`. */
    public place(v: number, d: Domain, from: number, to: number): number {
        return this.placeEven(this.even(v), d, from, to);
    }

    /** The axis over `vals`, its ends as set when they have a place on it. */
    public domain(vals: number[], min: number | null, max: number | null, count: number): Domain {
        if (!this.log) {
            return domain(vals, false, min, max, count);
        }
        min = min !== null && min > 0 ? min : null;
        max = max !== null && max > 0 ? max : null;
        let lo = Infinity;
        let hi = 0;
        for (const v of vals) {
            if (v > 0) {
                lo = Math.min(lo, v);
                hi = Math.max(hi, v);
            }
        }
        lo = min !== null ? min : lo;
        hi = max !== null ? max : hi;
        if (!isFinite(lo) || !isFinite(hi) || hi <= 0) {
            lo = min !== null ? min : 1;
            hi = max !== null ? max : 10;
        }
        if (hi < lo) {
            [lo, hi] = [hi, lo];
        }
        const marks = Math.log10(hi / lo) <= FEW + NEAR ? [1, 2, 5] : [1];
        const all: number[][] = [];
        for (let k = Math.floor(Math.log10(lo)) - 1; k <= Math.ceil(Math.log10(hi)) + 1; k++) {
            all.push(...marks.map((m) => [k, m * ten(k)]));
        }
        const values = all.map((t) => t[1]);
        if (min === null) {
            lo = Math.max(...values.filter((t) => t <= lo * (1 + NEAR)), 2.2250738585072014e-308);
        }
        if (max === null) {
            hi = Math.min(...values.filter((t) => t >= hi * (1 - NEAR)), Number.MAX_VALUE);
        }
        if (hi <= lo) {
            hi = lo * 10;
        }
        const every = Math.max(Math.ceil(Math.log10(hi / lo) / MOST), 1);
        let ticks = all.filter((t) => t[0] % every === 0 && t[1] >= lo * (1 - NEAR) && t[1] <= hi * (1 + NEAR)).map((t) => t[1]);
        if (ticks.length < 2) {
            // (between two ends near each other)
            ticks = domain([lo, hi], false, lo, hi, count).ticks;
        }
        return { lo, hi, step: hi - lo, ticks };
    }

    /** The text of tick `t` of the axis `d`, its values in `unit`. */
    public tick(t: number, d: Domain, unit: FormatUnit, lang: string): string {
        return unit.wrap(this.figure(unit.count(t), unit.count(d.step), lang));
    }

    private figure(t: number, step: number, lang: string): string {
        if (!this.log) {
            return compact(t, tickDecimals(step), lang);
        }
        if (t >= 1 && Math.floor(t) === t) {
            return compact(t, 0, lang);
        }
        // (two decimals more when the ticks are not powers of ten)
        const part = t / ten(Math.floor(Math.log10(t) + NEAR)) - 1e-6;
        const round = part - Math.trunc(part) > 0.99;
        const decimals = Math.max(Math.ceil(-Math.log10(t) - NEAR), 0) + (round ? 0 : 2);
        return decimals > 6 ? formatNumber(t, "", lang) : compact(t, decimals, lang);
    }

    /** The least pixels between two ticks of the axis `d` drawn over `room`. */
    public apart(d: Domain, room: number): number {
        if (!this.log) {
            return d.ticks.length > 1 ? room / (d.ticks.length - 1) : room;
        }
        const at = d.ticks.map((t) => this.place(t, d, 0, room));
        return at.slice(1).reduce((a, x, i) => Math.min(a, Math.abs(x - at[i])), room);
    }
}
