// The density of BIcraft Map (docs/formats/chart-pack.md "Map"): a grid of hexagons of one size on the
// page for the tiles, the dots and what the pointer finds, the smooth field of the halo with the
// outlines of its levels, and the scales of colour the three share. The TypeScript twin of
// crates/render/src/chart_pack/map_density.rs, which says more.
"use strict";

import { Pt } from "./map_places";
import { Look, color as colorOf, mix } from "./runtime/style";

export const LOOKS = ["tiles", "dots", "halo"];
export const RAMPS = ["theme", "two", "warm", "safe", "custom"];
export const MOST_STEPS = 9;
export const COAST = 3;
export const TILE = 0.88;
export const SQRT3 = 1.7320508075688772;
const MOST_CELLS = 20000;
const MOST_NODES = 250000;
const SEEN = 8;
const BANDS = 56;
const LOWEST = 0.06;
const EDGE = 6;
const PALEST = 0.16;
const RISE = 3.2;

function clamp(v: number, lo: number, hi: number): number {
    return Math.min(Math.max(v, lo), hi);
}

/** The size of a cell unless it is set, in a `w`×`h` visual. */
export function cellSize(look: string, w: number, h: number): number {
    const short = Math.min(w, h);
    return look === "tiles" ? clamp(short / 85, 3, 9) : clamp(short / 58, 4, 14);
}

/** The least size of a cell in a `w`×`h` visual. */
export function leastSize(w: number, h: number): number {
    return Math.sqrt((w * h) / (1.5 * SQRT3 * MOST_CELLS));
}

/** How far the halo of a point goes unless it is set, in pixels. */
export function reachOf(w: number, h: number): number {
    return clamp(Math.min(w, h) / 17, 10, 60);
}

/** The corners of a hexagon of radius `r` around `p`. */
export function corners(p: Pt, r: number): Pt[] {
    return [[0, -1], [0.5, -0.5], [0.5, 0.5], [0, 1], [-0.5, 0.5], [-0.5, -0.5]].map((c) => [p[0] + c[0] * SQRT3 * r, p[1] + c[1] * r]);
}

/** The radius of a dot of `part` of the greatest value in a cell of radius `r`: its area is the value, and two dots side by side keep a gap. */
export function dot(r: number, part: number): number {
    return Math.max(((SQRT3 / 2) * r - 0.6) * Math.sqrt(part), 1.1);
}

/** Whether an outline of `shapes`, one that is large enough to be seen, has a corner within `far` of `p`. */
export function beside(shapes: Pt[][], p: Pt, far: number): boolean {
    const near = (q: Pt) => (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1]) <= far * far;
    return shapes.some((r) => r.some(near) && r.some((q) => Math.max(Math.abs(q[0] - r[0][0]), Math.abs(q[1] - r[0][1])) >= SEEN));
}

/** The hexagon of the point (`x`, `y`), in hexagons of radius `r`: its column and its row. */
function hexagon(x: number, y: number, r: number): number[] {
    const q = ((SQRT3 / 3) * x - y / 3) / r;
    const t = ((2 / 3) * y) / r;
    const round = (v: number) => Math.floor(v + 0.5);
    let [a, b] = [round(q), round(t)];
    const c = round(-q - t);
    const [da, db, dc] = [Math.abs(a - q), Math.abs(b - t), Math.abs(c + q + t)];
    if (da > db && da > dc) {
        a = -b - c;
    } else if (db > dc) {
        b = -a - c;
    }
    return [a + 0, b + 0];
}

/** How many of its five points a cell has in the lands. */
function pointsIn(bits: number): number {
    let n = 0;
    for (let b = bits; b > 0; b >>= 1) {
        n += b & 1;
    }
    return n;
}

/** The hexagons of radius `r` in `area` (x0, y0, x1, y1) and around it, one of them centred on `origin`. */
export class Grid {
    public readonly more: number;
    private readonly wide: number;
    private readonly left: number;
    private readonly top: number;
    private readonly rows: number;
    private readonly cols: number;

    constructor(private readonly r: number, private readonly origin: Pt, private readonly area: number[], more: number) {
        this.wide = SQRT3 * r;
        this.more = Math.max((COAST + 2) * this.wide, more);
        this.left = area[0] - this.more;
        this.top = Math.ceil((area[1] - this.more - origin[1]) / (1.5 * r));
        const foot = Math.floor((area[3] + this.more - origin[1]) / (1.5 * r));
        this.rows = clamp(foot - this.top + 1, 0, 4000);
        this.cols = clamp(Math.floor((area[2] - area[0] + 2 * this.more) / this.wide), 0, 4000) + 2;
    }

    /** The first column of row `b`. */
    private first(b: number): number {
        return Math.ceil((this.left - this.origin[0]) / this.wide - b / 2);
    }

    /** The number of a cell, -1 for one outside. */
    private index(a: number, b: number): number {
        const row = b - this.top;
        const col = a - this.first(b);
        return row >= 0 && row < this.rows && col >= 0 && col < this.cols ? row * this.cols + col : -1;
    }

    private key(i: number): number[] {
        const b = this.top + Math.floor(i / this.cols);
        return [this.first(b) + (i % this.cols), b];
    }

    /** The centre of cell `i`. */
    public at(i: number): Pt {
        const [a, b] = this.key(i);
        return [this.origin[0] + this.wide * (a + b / 2), this.origin[1] + 1.5 * this.r * b];
    }

    /** The cell `p` is in, -1 for none. */
    public of(p: Pt): number {
        if (!isFinite(p[0]) || !isFinite(p[1])) {
            return -1;
        }
        const [a, b] = hexagon(p[0] - this.origin[0], p[1] - this.origin[1], this.r);
        return this.index(a, b);
    }

    /** Whether some of cell `i` is in sight. */
    public seen(i: number): boolean {
        const p = this.at(i);
        const [x0, y0, x1, y1] = this.area;
        const half = this.wide / 2;
        return p[0] + half > x0 && p[0] - half < x1 && p[1] + this.r > y0 && p[1] - this.r < y1;
    }

    /** The cells the lands take (1), and the countries one of whose lands takes a cell alone. */
    public lands(shapes: [number, Pt[]][]): { land: Uint8Array; shown: Set<number> } {
        const n = this.rows * this.cols;
        const points = new Uint8Array(n);
        // the points one shape alone takes, and which shape wrote them last
        const own = new Uint8Array(n);
        const whose = new Int32Array(n);
        const shown = new Set<number>();
        const half = 0.5 * this.r;
        const [low, high] = [3 * this.top - 1, 3 * (this.top + this.rows - 1) + 1];
        shapes.forEach(([nation, ring], s) => {
            // where the outline crosses each line of points
            const on: number[][] = [];
            for (let i = 0; i < ring.length; i++) {
                const [p, q] = [ring[i], ring[(i + 1) % ring.length]];
                const [from, to] = p[1] < q[1] ? [p, q] : [q, p];
                const m = (y: number) => Math.ceil((y - this.origin[1]) / half);
                const end = Math.min(m(to[1]), high + 1);
                for (let k = Math.max(m(from[1]), low); k < end; k++) {
                    const y = this.origin[1] + half * k;
                    on.push([k, from[0] + (to[0] - from[0]) * ((y - from[1]) / (to[1] - from[1]))]);
                }
            }
            on.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
            for (let i = 0; i + 1 < on.length; i += 2) {
                const [m, x0] = on[i];
                const x1 = on[i + 1][1];
                const b = Math.floor((m + 1) / 3);
                const kind = m - 3 * b;
                for (const [by, bit] of kind === 0 ? [[-half, 1], [0, 2], [half, 4]] : [[0, kind === 1 ? 8 : 16]]) {
                    const col = (x: number) => (x - by - this.origin[0]) / this.wide - b / 2;
                    const first = this.first(b);
                    const to = Math.min(Math.floor(col(x1)), first + this.cols - 1);
                    for (let a = Math.max(Math.ceil(col(x0)), first); a <= to; a++) {
                        const c = this.index(a, b);
                        if (c < 0) {
                            continue;
                        }
                        points[c] |= bit;
                        if (whose[c] !== s + 1) {
                            whose[c] = s + 1;
                            own[c] = 0;
                        }
                        own[c] |= bit;
                        if (pointsIn(own[c]) >= 2) {
                            shown.add(nation);
                        }
                    }
                }
            }
        });
        return { land: points.map((p) => (pointsIn(p) >= 2 ? 1 : 0)), shown };
    }

    /** The nearest cell to `p`, `far` cells away at most, that `ok` takes; -1 for none. */
    private nearest(p: Pt, far: number, ok: (i: number) => boolean): number {
        const own = this.of(p);
        if (own < 0) {
            return -1;
        }
        const [a, b] = this.key(own);
        let [least, best] = [Infinity, -1];
        for (let db = -far; db <= far; db++) {
            for (let da = Math.max(-far, -far - db); da <= Math.min(far, far - db); da++) {
                const i = this.index(a + da, b + db);
                if (i < 0) {
                    continue;
                }
                const c = this.at(i);
                const d = (c[0] - p[0]) * (c[0] - p[0]) + (c[1] - p[1]) * (c[1] - p[1]);
                if (d < least && ok(i)) {
                    [least, best] = [d, i];
                }
            }
        }
        return best;
    }

    /** Whether cell `i` is more than two cells from the nearest of `land`. */
    public away(i: number, land: Uint8Array): boolean {
        return this.nearest(this.at(i), 2, (n) => land[n] === 1) < 0;
    }

    /** The cells the `points` go to, in the order they come, each with its points: a point goes to its own cell when it is `land` (or when no land is given), else to the nearest one that is, else it keeps its own. None goes to a cell whose centre is out of the world (`open`). */
    public cells(points: Pt[], land: Uint8Array | null, open: (p: Pt) => boolean): { i: number; of: number[] }[] {
        const out: { i: number; of: number[] }[] = [];
        const place = new Map<number, number>();
        const good = (i: number) => (land === null || land[i] === 1) && open(this.at(i));
        points.forEach((p, n) => {
            const own = this.of(p);
            if (own < 0) {
                return;
            }
            let to = own;
            if (!good(own)) {
                to = this.nearest(p, COAST, good);
                to = to >= 0 ? to : this.nearest(p, COAST, (i) => open(this.at(i)));
                to = to >= 0 ? to : own;
            }
            let at = place.get(to);
            if (at === undefined) {
                at = out.length;
                place.set(to, at);
                out.push({ i: to, of: [] });
            }
            out[at].of.push(n);
        });
        return out;
    }
}

/** `d` averaged over `2 * rad + 1` nodes along its `lines`, `n` nodes each `by` apart, the lines `next` apart. */
function smooth(d: Float64Array, rad: number, n: number, by: number, lines: number, next: number): void {
    const size = 2 * rad + 1;
    const line = new Float64Array(n + rad);
    for (let l = 0; l < lines; l++) {
        for (let i = 0; i < n; i++) {
            line[i] = d[l * next + i * by];
        }
        let sum = 0;
        for (let i = 0; i < rad; i++) {
            sum += line[i];
        }
        for (let i = 0; i < n; i++) {
            sum += line[i + rad];
            d[l * next + i * by] = sum / size;
            if (i >= rad) {
                sum -= line[i - rad];
            }
        }
    }
}

/** The density of points spread around them: its value at the nodes of a square grid. */
export class Field {
    /** The greatest value, and that of the smallest point (above 0) alone, in its middle. */
    public readonly most: number;
    public readonly least: number;
    private readonly step: number;
    private readonly from: Pt;
    private readonly w: number;
    private readonly h: number;
    private readonly d: Float64Array;

    /** The field of `points`, each with its value, in `area`, a point's reach being `reach` pixels; it goes with `origin`, and its values are those of `cell` square pixels. */
    constructor(points: [Pt, number][], area: number[], origin: Pt, reach: number, cell: number) {
        const [wide, high] = [area[2] - area[0] + 2 * reach, area[3] - area[1] + 2 * reach];
        const step = Math.max(clamp(reach / 12, 1.5, 5), Math.sqrt((Math.max(wide, 1) * Math.max(high, 1)) / MOST_NODES));
        const rad = Math.max(Math.floor(reach / 3 / step + 0.5), 1);
        const more = (3 * rad + 2) * step;
        const start = (a: number, o: number) => o + Math.floor((a - more - o) / step) * step;
        const from = [start(area[0], origin[0]), start(area[1], origin[1])];
        const size = (a: number, b: number) => clamp(Math.ceil((b + more - a) / step), 4, 4000) + 1;
        const [w, h] = [size(from[0], area[2]), size(from[1], area[3])];
        const d = new Float64Array(w * h);
        let least = Infinity;
        for (const [p, v] of points) {
            if (v > 0) {
                least = Math.min(least, v);
            }
            const [x, y] = [(p[0] - from[0]) / step, (p[1] - from[1]) / step];
            if (!(x >= 0 && y >= 0 && x < w - 1 && y < h - 1)) {
                continue;
            }
            const [i, j] = [Math.floor(x), Math.floor(y)];
            const [s, t] = [x - i, y - j];
            const n = j * w + i;
            for (const [at, part] of [[n, (1 - s) * (1 - t)], [n + 1, s * (1 - t)], [n + w, (1 - s) * t], [n + w + 1, s * t]]) {
                d[at] += (v * part * cell) / (step * step);
            }
        }
        for (let pass = 0; pass < 3; pass++) {
            smooth(d, rad, w, 1, h, w);
            smooth(d, rad, h, w, w, 1);
        }
        // (every outline closes inside the grid, whose edge is out of sight)
        let most = 0;
        for (let n = 0; n < d.length; n++) {
            const [i, j] = [n % w, Math.floor(n / w)];
            if (i === 0 || j === 0 || i + 1 === w || j + 1 === h) {
                d[n] = 0;
            }
            most = Math.max(most, d[n]);
        }
        // (the middle of what three averages over `n` nodes make of one)
        const n = 2 * rad + 1;
        const middle = (3 * n * n + 1) / (4 * n * n * n);
        this.least = (least * middle * middle * cell) / (step * step);
        [this.most, this.step, this.from, this.w, this.h, this.d] = [most, step, from, w, h, d];
    }

    /** For each of `levels` (above 0, from the least), the outlines of where the field is that or more; the holes are outlines too. */
    public outlines(levels: number[]): Pt[][][] {
        const [w, d] = [this.w, this.d];
        // the squares of the grid each level crosses, by their first node
        const crossed: number[][] = levels.map(() => []);
        for (let n = 0; n < d.length - w; n++) {
            if ((n + 1) % w === 0) {
                continue;
            }
            const most = Math.max(d[n], d[n + 1], d[n + w + 1], d[n + w]);
            if (!(most >= levels[0])) {
                continue;
            }
            const least = Math.min(d[n], d[n + 1], d[n + w + 1], d[n + w]);
            for (let i = 0; i < levels.length && levels[i] <= most; i++) {
                if (levels[i] > least) {
                    crossed[i].push(n);
                }
            }
        }
        // the edge an outline leaves each edge of the grid for: twice its first node, one more for the edge down from it; following an outline empties it for the next level
        const next = new Int32Array(2 * d.length).fill(-1);
        let starts: number[] = [];
        const join = (from: number, to: number) => {
            next[from] = to;
            starts.push(from);
        };
        const near = 1.2 * this.step * this.step;
        return levels.map((level, k) => {
            starts = [];
            for (const n of crossed[k]) {
                const kind = (d[n] >= level ? 1 : 0) | (d[n + 1] >= level ? 2 : 0) | (d[n + w + 1] >= level ? 4 : 0) | (d[n + w] >= level ? 8 : 0);
                const [t, l, r, b] = [2 * n, 2 * n + 1, 2 * n + 3, 2 * (n + w)];
                const full = (kind === 5 || kind === 10) && d[n] + d[n + 1] + d[n + w] + d[n + w + 1] >= 4 * level;
                switch (kind) {
                    case 1: join(l, t); break;
                    case 2: join(t, r); break;
                    case 3: join(l, r); break;
                    case 4: join(r, b); break;
                    case 5:
                        join(full ? r : l, t);
                        join(full ? l : r, b);
                        break;
                    case 6: join(t, b); break;
                    case 7: join(l, b); break;
                    case 8: join(b, l); break;
                    case 9: join(b, t); break;
                    case 10:
                        join(t, full ? l : r);
                        join(b, full ? r : l);
                        break;
                    case 11: join(b, r); break;
                    case 12: join(r, l); break;
                    case 13: join(r, t); break;
                    case 14: join(t, l); break;
                }
            }
            const out: Pt[][] = [];
            for (const s of starts) {
                const ring: Pt[] = [];
                let e = s;
                while (next[e] >= 0) {
                    const to = next[e];
                    next[e] = -1;
                    const p = this.on(e, level);
                    const l = ring[ring.length - 1];
                    if (!l || (l[0] - p[0]) * (l[0] - p[0]) + (l[1] - p[1]) * (l[1] - p[1]) >= near) {
                        ring.push(p);
                    }
                    e = to;
                }
                if (ring.length > 2) {
                    out.push(ring);
                }
            }
            return out;
        });
    }

    /** Where the field is `level` on edge `e` of the grid. */
    private on(e: number, level: number): Pt {
        const [n, down] = [Math.floor(e / 2), e % 2 === 1];
        const [a, b] = [this.d[n], this.d[down ? n + this.w : n + 1]];
        const t = a === b ? 0.5 : (level - a) / (b - a);
        const [i, j] = [n % this.w, Math.floor(n / this.w)];
        return [this.from[0] + (down ? i : i + t) * this.step, this.from[1] + (down ? j + t : j) * this.step];
    }
}

/** The colours of scale `name`, from the least to the greatest; `c` is the map's colour, `own` those set. On a dark ground the greatest is the lightest. */
export function stopsOf(k: Look, name: string, c: string, own: string[]): string[] {
    const s = k.surface;
    const far = k.night ? "#FFFFFF" : "#000000";
    const [a, b, d] = k.night ? [0.6, 0.42, 0.22] : [0.74, 0.52, 0.28];
    // a colour that has nothing darker (on a dark ground, lighter) to go to is itself the greatest
    const parts = [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16));
    const ends = k.night ? Math.min(...parts) >= 176 : Math.max(...parts) < 80;
    const theme = ends ? [0.78, 0.6, 0.44, 0.28, 0.13, 0].map((t) => mix(c, s, t)) : [mix(c, s, a), mix(c, s, b), mix(c, s, d), c, mix(c, far, k.night ? 0.4 : 0.32), mix(c, far, k.night ? 0.75 : 0.55)];
    const list = (l: string[]) => (k.night ? l.reverse() : l);
    switch (name) {
        case "two": {
            const other = colorOf(k, 1);
            // (light where one turns into the other: two opposite colours mixed are a dull grey)
            const [x, y, m] = k.night ? [0.6, 0.3, 0.1] : [0.72, 0.4, 0.38];
            return [mix(other, s, x), mix(other, s, y), mix(mix(other, c, 0.6), s, m), mix(c, s, 0.1), mix(c, far, 0.4)];
        }
        case "warm":
            return list(["#FFE08A", "#FDB652", "#F4803C", "#D9402E", "#A31D2B", "#65121F"]);
        case "safe":
            return list(["#F6E59A", "#C3D39A", "#7DB59F", "#3F8CA3", "#275C8C", "#1A2F5F"]);
        case "custom":
            return [own[0] || theme[0], own[1], own[2] || theme[5]].filter((x) => x !== "");
        default:
            return theme;
    }
}

/** `v` with two digits, for a value a legend tells. */
function plain(v: number): number {
    let unit = 1;
    while (Math.abs(v) >= unit * 100 && unit < 1e300) {
        unit *= 10;
    }
    while (v !== 0 && Math.abs(v) < unit * 10 && unit > 1e-300) {
        unit /= 10;
    }
    if (unit < 1) {
        const over = Math.floor(1 / unit + 0.5);
        return Math.floor(v * over + 0.5) / over;
    }
    return Math.floor(v / unit + 0.5) * unit;
}

/** What a scale is made from. */
export interface Asked {
    look: string;
    ramp: string;
    steps: number;
    color: string;
    own: string[];
}

/** A scale of colour: what the marks and the legend take their colours from. */
export class Scale {
    /** Where each step but the first begins; null: a continuous scale. */
    public readonly steps: number[] | null;
    private readonly stops: string[];
    /** The values in order, when a colour tells the rank of a value among them. */
    private readonly ranks: number[];

    /** The scale of `values`; of the halo, whose greatest is `most`. */
    constructor(k: Look, a: Asked, values: number[], private readonly most: number) {
        const sorted = values.slice().sort((x, y) => x - y);
        const stops = stopsOf(k, a.ramp, a.color, a.own);
        // (the palest is lost in a dot of two pixels)
        this.stops = a.look === "dots" && a.ramp === "theme" ? stops.slice(1) : stops;
        const n = Math.floor(a.steps);
        const ranked = a.look === "tiles";
        this.ranks = ranked ? sorted : [];
        this.steps = n >= 2 ? [] : null;
        for (let i = 1; this.steps !== null && i < n; i++) {
            const part = i / n;
            const v = ranked ? sorted[Math.floor(sorted.length * part)] || 0 : plain(most * part * part);
            const least = ranked ? sorted[0] || 0 : 0;
            if (v > least && (this.steps.length === 0 || v > this.steps[this.steps.length - 1])) {
                this.steps.push(v);
            }
        }
    }

    /** The colour at `t`, from 0 to 1. */
    public at(t: number): string {
        const x = clamp(t, 0, 1) * (Math.max(this.stops.length, 1) - 1);
        const i = Math.floor(x);
        const from = this.stops[i];
        return mix(from, this.stops[i + 1] || from, x - i);
    }

    /** The colour of step `i` of the steps. */
    public step(i: number): string {
        const n = (this.steps || []).length;
        return this.at(n === 0 ? 0.6 : i / n);
    }

    /** The part of the greatest that `v` is: a dot's area. */
    public part(v: number): number {
        return this.most > 0 ? clamp(v / this.most, 0, 1) : 0;
    }

    /** Where `v` is on the scale, from 0 to 1. */
    public place(v: number): number {
        if (this.steps !== null) {
            return this.steps.length === 0 ? 0.6 : this.steps.filter((b) => v >= b).length / this.steps.length;
        }
        const l = this.ranks;
        if (l.length === 0) {
            return Math.sqrt(this.part(v));
        }
        if (l[0] === l[l.length - 1]) {
            return 0.6;
        }
        let [lo, hi] = [0, l.length];
        while (lo < hi) {
            const m = Math.floor((lo + hi) / 2);
            if (l[m] < v) {
                lo = m + 1;
            } else {
                hi = m;
            }
        }
        return Math.min(lo / (l.length - 1), 1);
    }

    /** The greatest value. */
    public greatest(): number {
        return this.ranks.length > 0 ? this.ranks[this.ranks.length - 1] : this.most;
    }

    public color(v: number): string {
        return this.at(this.place(v));
    }

    /** What the legend tells of a continuous scale: values, and where they are on it. */
    public told(count: boolean): number[][] {
        const l = this.ranks;
        const out: number[][] = [];
        for (const part of [0, 0.25, 0.5, 0.75, 1]) {
            let v = l.length === 0 ? plain(this.most * part * part) : l[Math.floor((l.length - 1) * part + 0.5)];
            v = count ? Math.floor(v + 0.5) : v;
            if (!(l.length === 0 && v <= 0) && (out.length === 0 || v > out[out.length - 1][0])) {
                out.push([v, this.place(v)]);
            }
        }
        // (one value alone needs no scale)
        return out.length < 2 ? [] : out;
    }

    /** The halo's bands from the lowest: where each begins and its colour, over a land coloured `ground`; `least` is the value of the smallest point where it is. */
    public bands(ground: string, least: number): [number, string][] {
        const steps = this.steps;
        if (steps !== null) {
            const first = Math.min(steps.length > 0 ? steps[0] / 4 : this.most, least / 2);
            return [first].concat(steps).map((v, i): [number, string] => [v, this.step(i)]);
        }
        // (the smallest point shows too, however small beside the greatest)
        const low = Math.max(Math.min(LOWEST / 2, 0.7 * Math.sqrt(this.part(least))), 1e-6);
        const l: number[][] = [];
        for (let i = 0; i < EDGE; i++) {
            const u = i / EDGE;
            l.push([low + (LOWEST - low) * u * u, (PALEST * (i + 1)) / (EDGE + 1)]);
        }
        for (let i = 0; i < BANDS; i++) {
            // (closer where the halo comes out of the land, whose shade changes the fastest)
            const u = i / BANDS;
            const t = LOWEST + (1 - LOWEST) * u * (0.4 + 0.6 * u);
            l.push([t, Math.min((t - LOWEST) * RISE + PALEST, 1)]);
        }
        return l.map(([t, out]): [number, string] => [this.most * t * t, mix(ground, this.at(t), out)]);
    }
}
