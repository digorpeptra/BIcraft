// BIcraft Map (docs/formats/chart-pack.md "Map"): the plans of the world: Mercator, true areas (Equal
// Earth: Šavrič, Patterson, Jenny, 2019, doi:10.1080/13658816.2018.1504949), a compromise (Natural
// Earth by its polynomial: Šavrič, Jenny, Patterson, Petrovič, Hurni, 2011,
// doi:10.1559/15230406384363) and a globe (orthographic: Snyder, USGS Professional Paper 1395, 1987,
// chapter 20). A view turns the world: its centre is the middle meridian, and the world is cut half a
// turn away. The TypeScript twin of crates/render/src/chart_pack/map_plan.rs, which says more.
"use strict";

import { Pt, sin, world } from "./map_places";

/** The plans (`mapPlan`), the first the default. */
export const PLANS = ["mercator", "equalEarth", "naturalEarth", "globe"];
export const GLOBE = "globe";
/** The unit of a view's centre: a ten-millionth of the world. */
export const UNIT = 1e7;
/** Rows of a plan's table: a hundredth of a degree of latitude each, from the equator to the pole. */
const ROWS = 9000;
const EDGE = 18000;
const POLE = -9000;

const TABLES: { [plan: string]: Pt[] } = {};

/** Equal Earth at the angle `t`, over the length of the equator. */
function equalEarth(t: number): Pt {
    const [a, b, c, d] = [1.340264, -0.081106, 0.000893, 0.003796];
    const q = t * t;
    const q3 = q * q * q;
    const s = sin(t);
    const long = (4 * Math.PI) / (Math.sqrt(3) * a);
    return [(Math.sqrt(1 - s * s) * a) / (a + 3 * b * q + q3 * (7 * c + 9 * d * q)), (t * (a + b * q + q3 * (c + d * q))) / long];
}

/** Natural Earth at latitude `r`, in radians, over the length of the equator. */
function naturalEarth(r: number): Pt {
    const q = r * r;
    const q2 = q * q;
    const q3 = q2 * q;
    return [(0.8707 - 0.131979 * q - 0.013791 * q2 + q2 * q3 * (0.003971 - 0.001529 * q)) / 0.8707, (r * (1.007226 + 0.015085 * q + q3 * (-0.044475 + 0.028874 * q - 0.005916 * q2))) / (2 * Math.PI * 0.8707)];
}

/** By hundredths of a degree of latitude: how long a parallel is beside the equator, and how far it is from it; for the globe, the cosine and the sine. */
function table(plan: string): Pt[] {
    if (TABLES[plan] === undefined) {
        const out: Pt[] = [];
        // the angle whose sine is √3/2 of the latitude's, found from the row before
        let turned = 0;
        for (let i = 0; i <= ROWS; i++) {
            const r = ((i / 100) * Math.PI) / 180;
            if (plan === "equalEarth") {
                const want = (Math.sqrt(3) / 2) * sin(r);
                for (let n = 0; n < 3; n++) {
                    const s = sin(turned);
                    turned -= (s - want) / Math.sqrt(1 - s * s);
                }
                out.push(equalEarth(turned));
            } else {
                out.push(plan === "naturalEarth" ? naturalEarth(r) : plan === GLOBE ? [sin(Math.PI / 2 - r), sin(r)] : [1, 0.5 - world(0, i / 100)[1]]);
            }
        }
        TABLES[plan] = out;
    }
    return TABLES[plan];
}

/** The row of the table at latitude `lat`, in degrees; its height is below 0 in the south. */
export function rowAt(plan: string, lat: number): Pt {
    const at = Math.min(Math.abs(lat) * 100, ROWS);
    const i = Math.floor(at);
    const l = table(plan);
    const a = l[i];
    const b = l[i + 1] || a;
    const y = a[1] + (b[1] - a[1]) * (at - i);
    return [a[0] + (b[0] - a[0]) * (at - i), lat < 0 ? -y : y];
}

/** The latitude at height `y`: the inverse of `rowAt`. */
export function latitude(plan: string, y: number): number {
    const l = table(plan);
    const want = Math.abs(y);
    let lo = 0;
    let hi = l.length;
    while (lo < hi) {
        const m = Math.floor((lo + hi) / 2);
        if (l[m][1] < want) {
            lo = m + 1;
        } else {
            hi = m;
        }
    }
    const i = Math.min(Math.max(lo, 1), ROWS);
    const [a, b] = [l[i - 1], l[i]];
    const t = b[1] > a[1] ? Math.min(Math.max((want - a[1]) / (b[1] - a[1]), 0), 1) : 0;
    const lat = (i - 1 + t) / 100;
    return y < 0 ? -lat : lat;
}

/** The height of the pole, in turns; on the globe its radius. */
export function topOf(plan: string): number {
    return plan === GLOBE ? 1 / (2 * Math.PI) : plan === "equalEarth" || plan === "naturalEarth" ? rowAt(plan, 90)[1] : 0.5;
}

/** The sine and the cosine of an angle in degrees, from the globe's table. */
export function turned(deg: number): Pt {
    const d = deg - Math.floor(deg / 360 + 0.5) * 360;
    if (Math.abs(d) <= 90) {
        const [c, s] = rowAt(GLOBE, d);
        return [s, c];
    }
    const [c, s] = rowAt(GLOBE, d > 0 ? 180 - d : -180 - d);
    return [s, -c];
}

/** `t` turns, on the half turn on each side of 0. */
export function wrapped(t: number): number {
    return t - Math.floor(t + 0.5);
}

interface Corner {
    p: number[];
    bare: boolean;
}

function between(a: number[], b: number[], t: number): number[] {
    return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
}

/** `ring` cut where `side` is below 0, `on` putting a corner exactly on the cut; the edges along the cut are bare. */
function cut(ring: Corner[], side: (p: number[]) => number, on: (p: number[]) => number[]): Corner[] {
    const out: Corner[] = [];
    for (let i = 0; i < ring.length; i++) {
        const [a, b] = [ring[i], ring[(i + 1) % ring.length]];
        const [from, to] = [side(a.p), side(b.p)];
        if (from >= 0) {
            out.push(a);
        }
        if (from >= 0 !== to >= 0) {
            out.push({ p: on(between(a.p, b.p, from / (from - to))), bare: from >= 0 || a.bare });
        }
    }
    return out;
}

/** The corners of `ring` in degrees, long edges in pieces of `step`; both sides of the 180th meridian go `over` degrees past it, so that no line shows where they meet. */
function corners(ring: Pt[], step: number, over: number, globe: boolean): Corner[] {
    const edge = (p: Pt) => Math.abs(p[0]) >= EDGE;
    const deg = (p: Pt) => {
        const lat = p[1] / 100;
        const lon = p[0] / 100;
        const by = !edge(p) ? 0 : (lon < 0 ? -1 : 1) * (globe ? over / Math.max(rowAt(GLOBE, lat)[0], 0.1) : over);
        return [lon + by, lat, 0];
    };
    const out: Corner[] = [];
    for (let k = 0; k < ring.length; k++) {
        const [a, b] = [ring[k], ring[(k + 1) % ring.length]];
        const both = edge(a) && edge(b);
        const bare = both || (a[1] <= POLE && b[1] <= POLE);
        const [p, q] = [deg(a), deg(b)];
        out.push({ p, bare });
        // (from one side of the 180th meridian to the other: the same place)
        if (globe && both) {
            continue;
        }
        const n = Math.min(Math.ceil(Math.max(Math.abs(q[0] - p[0]), Math.abs(q[1] - p[1])) / step), 400);
        for (let i = 1; i < n; i++) {
            out.push({ p: between(p, q, i / n), bare });
        }
    }
    return out;
}

/** The place of the globe's edge nearest to `p`. */
function edgeOf(p: number[]): number[] {
    const long = Math.sqrt(p[0] * p[0] + p[1] * p[1]);
    return long > 1e-12 ? [p[0] / long, p[1] / long, 0] : [1, 0, 0];
}

function halfWay(a: number[], b: number[]): number[] | null {
    const m = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    const long = Math.sqrt(m[0] * m[0] + m[1] * m[1] + m[2] * m[2]);
    return long > 1e-6 ? [m[0] / long, m[1] / long, m[2] / long] : null;
}

/** Gives `push` the places between `a` and `b` the short way round; `most` halvings at most, `least` at least. */
function around(a: number[], b: number[], least: number, most: number, push: (p: number[]) => void): void {
    const far = (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2]);
    const m = most === 0 || (least === 0 && far < 0.005) ? null : halfWay(a, b);
    if (m !== null) {
        around(a, m, Math.max(least - 1, 0), most - 1, push);
        push(m);
        around(m, b, Math.max(least - 1, 0), most - 1, push);
    }
}

const DEGREES = 180 / Math.PI;

/** The shortest way over the earth from a place to another, in 32 pieces. */
export function greatCircle(from: Pt, to: Pt): Pt[] {
    const dir = (p: Pt) => {
        const [s, c] = turned(p[0]);
        const [cos, sine] = rowAt(GLOBE, p[1]);
        return [cos * c, cos * s, sine];
    };
    const out = [from];
    const [a, b] = [dir(from), dir(to)];
    // (two places opposite each other: any way is the shortest, the one by the north is taken)
    if (halfWay(a, b) === null) {
        b[2] += 1e-3;
    }
    around(a, b, 5, 5, (p) => out.push([Math.atan2(p[1], p[0]) * DEGREES, latitude(GLOBE, p[2])]));
    out.push(to);
    return out;
}

/** A finished outline on the page: its corners, each with whether it has no border to the next. */
export type Shape = [Pt, boolean][];
/** A point of a line and how far along the line it is, 0 to 1. */
export type Along = [Pt, number];

/** How far from its middle a place of the globe is held, in parts of its radius: at the very edge a pixel is a wide land. */
const HELD = 0.995;

/** A plan and the view of it: `x` the middle's longitude in turns from the 180th meridian, `y` its height downwards from half a turn over the equator (on the globe, its latitude in turns), `side` the length of the equator in pixels. */
export class Pose {
    constructor(public readonly plan: string, public readonly x: number, public readonly y: number, public readonly side: number) {}

    /** The longitude and the latitude of its middle, in degrees. */
    public middle(): Pt {
        return [this.x * 360 - 180, this.plan === GLOBE ? (0.5 - this.y) * 360 : latitude(this.plan, 0.5 - this.y)];
    }

    /** The globe's radius, in pixels. */
    public radius(): number {
        return this.side * topOf(GLOBE);
    }

    /** Where a point `t` turns east of the middle is, at latitude `lat`: pixels from the middle. */
    public flat(t: number, lat: number): Pt {
        const [long, high] = rowAt(this.plan, lat);
        return [t * long * this.side, (0.5 - this.y - high) * this.side];
    }

    /** The direction of a place, seen from in front of the globe. */
    private dir(lon: number, lat: number): number[] {
        const [lon0, lat0] = this.middle();
        const [s, c] = turned(lon - lon0);
        const [cos, sine] = rowAt(GLOBE, lat);
        const [cos0, sin0] = rowAt(GLOBE, lat0);
        return [cos * s, sine * cos0 - cos * c * sin0, sine * sin0 + cos * c * cos0];
    }

    /** Where a place is, in pixels from the middle; null on the far side of the globe. */
    public put(lon: number, lat: number): Pt | null {
        if (this.plan === GLOBE) {
            const [u, v, z] = this.dir(lon, lat);
            const r = this.radius();
            return z >= 0 ? [u * r, -v * r] : null;
        }
        return this.flat(wrapped((lon + 180) / 360 - this.x), lat);
    }

    /** The longitude and the latitude of a place on the page: the inverse of `put`; null outside the world. */
    public place(dx: number, dy: number): Pt | null {
        const [lon0, lat0] = this.middle();
        if (this.plan === GLOBE) {
            const r = this.radius();
            const [u, v] = [dx / r, -dy / r];
            const q = 1 - u * u - v * v;
            if (q < 0) {
                return null;
            }
            const z = Math.sqrt(q);
            const [cos0, sin0] = rowAt(GLOBE, lat0);
            const lat = latitude(GLOBE, Math.min(Math.max(v * cos0 + z * sin0, -1), 1));
            return [wrapped((lon0 + Math.atan2(u, z * cos0 - v * sin0) * DEGREES) / 360) * 360, lat];
        }
        const high = 0.5 - this.y - dy / this.side;
        if (Math.abs(high) > rowAt(this.plan, 90)[1]) {
            return null;
        }
        const lat = latitude(this.plan, high);
        const t = dx / this.side / rowAt(this.plan, lat)[0];
        return Math.abs(t) <= 0.5 ? [wrapped((lon0 + t * 360) / 360) * 360, lat] : null;
    }

    /** The same with the equator `side` pixels long, the place at (`dx`, `dy`) from the middle where it is. */
    public zoomed(side: number, dx: number, dy: number): Pose {
        if (this.plan === GLOBE) {
            // (past its edge there is no place to keep: the middle stays)
            const to = new Pose(this.plan, this.x, this.y, side);
            const held = this.place(dx, dy);
            return held === null ? to : to.showing(held, [dx, dy]);
        }
        const long = rowAt(this.plan, latitude(this.plan, 0.5 - this.y - dy / this.side))[0];
        return new Pose(this.plan, this.x + (dx / this.side - dx / side) / long, this.y + dy / this.side - dy / side, side);
    }

    /** The same after the place `from` (pixels from the middle) was pulled by `by`: the map follows the pointer, and a globe turns. */
    public moved(from: Pt, by: Pt): Pose {
        if (this.plan === GLOBE) {
            const held = this.place(from[0], from[1]);
            return held === null ? this.rolled(by[0], by[1]) : this.showing(held, [from[0] + by[0], from[1] + by[1]]);
        }
        const long = rowAt(this.plan, latitude(this.plan, 0.5 - this.y - from[1] / this.side))[0];
        return new Pose(this.plan, this.x - Math.min(Math.max(by[0] / this.side / long, -1), 1), this.y - by[1] / this.side, this.side);
    }

    /** The globe turned, its north up, so that the place `p` (longitude, latitude) is at `at` (pixels from the middle); beyond its edge, at the edge. Where no turn brings it there, the nearest (map_plan.rs `showing`). */
    private showing(p: Pt, at: Pt): Pose {
        const r = this.radius();
        const far = Math.sqrt(at[0] * at[0] + at[1] * at[1]) / r;
        const k = far > HELD ? HELD / far : 1;
        const [u, v] = [(at[0] / r) * k, (-at[1] / r) * k];
        const z = Math.sqrt(Math.max(1 - u * u - v * v, 0));
        // the parallel of the place crosses the point at two turns of the globe at most
        const rise = Math.asin(Math.min(Math.max(Math.sin((p[1] * Math.PI) / 180) / Math.sqrt(v * v + z * z), -1), 1));
        const tilt = Math.atan2(v, z);
        const now = (this.middle()[1] * Math.PI) / 180;
        const most = Math.PI / 2;
        const near = (a: number) => Math.abs(wrapped((a - now) / (2 * Math.PI)) * 2 * Math.PI) + (Math.abs(a) > most ? 9 : 0);
        const a = rise - tilt;
        const b = Math.PI - rise - tilt > Math.PI ? -Math.PI - rise - tilt : Math.PI - rise - tilt;
        const middle = Math.min(Math.max(near(b) < near(a) ? b : a, -most), most);
        const east = (Math.atan2(u, z * Math.cos(middle) - v * Math.sin(middle)) * 180) / Math.PI;
        return new Pose(this.plan, this.x + wrapped((p[0] - east + 180) / 360 - this.x), 0.5 - (middle * 180) / Math.PI / 360, this.side);
    }

    /** The globe turned so that its middle goes by (`dx`, `dy`) pixels. */
    private rolled(dx: number, dy: number): Pose {
        // (by a pole a parallel is short: the turn stays slow enough to be followed)
        const long = Math.max(rowAt(GLOBE, this.middle()[1])[0], 0.2);
        return new Pose(this.plan, this.x - Math.min(Math.max(dx / this.side / long, -1), 1), Math.min(Math.max(this.y - dy / this.side, 0.25), 0.75), this.side);
    }

    /** The same in a map `h` pixels high: round the world, and not past its poles. */
    public held(h: number): Pose {
        const x = this.x - Math.floor(this.x);
        const half = h / 2 / this.side;
        const top = topOf(this.plan);
        const y = this.plan === GLOBE ? Math.min(Math.max(this.y, 0.25), 0.75) : half >= top ? 0.5 : Math.min(Math.max(this.y, 0.5 - top + half), 0.5 + top - half);
        return new Pose(this.plan, x, y, this.side);
    }

    /** The outline `ring` on the page, in pixels from the middle, cut at the edges of the world and closed there: one shape for each turn of the world that shows it. */
    public shapes(ring: Pt[], high: number): Shape[] {
        const step = this.side > 3000 ? 1 : 3;
        const over = (0.6 * 360) / this.side;
        if (this.plan === GLOBE) {
            const s = this.onGlobe(ring, step, over);
            return s === null ? [] : [s];
        }
        let [x0, x1, y0, y1] = [Infinity, -Infinity, Infinity, -Infinity];
        for (const p of ring) {
            x0 = Math.min(x0, p[0]);
            x1 = Math.max(x1, p[0]);
            y0 = Math.min(y0, p[1]);
            y1 = Math.max(y1, p[1]);
        }
        // over or under the map
        if (ring.length === 0 || this.flat(0, y0 / 100)[1] < -high || this.flat(0, y1 / 100)[1] > high) {
            return [];
        }
        const out: Shape[] = [];
        let all: Corner[] | null = null;
        for (const turn of [-1, 0, 1]) {
            const t = (lon: number) => lon / 360 + 0.5 + turn - this.x;
            const [from, to] = [t(x0 / 100), t(x1 / 100)];
            if (to <= -0.5 || from >= 0.5) {
                continue;
            }
            all = all || corners(ring, step, over, false);
            let l: Corner[] = all.map((c) => ({ p: [t(c.p[0]), c.p[1], 0], bare: c.bare }));
            if (from < -0.5 + over) {
                l = cut(l, (p) => p[0] + 0.5, (p) => [-0.5, p[1], 0]);
            }
            if (to > 0.5 - over) {
                l = cut(l, (p) => 0.5 - p[0], (p) => [0.5, p[1], 0]);
            }
            if (l.length < 3) {
                continue;
            }
            // (what the cut added along the edge of the world follows its curve)
            const shape: Shape = [];
            for (let k = 0; k < l.length; k++) {
                const [a, b] = [l[k], l[(k + 1) % l.length]];
                shape.push([this.flat(a.p[0], a.p[1]), a.bare]);
                if (Math.abs(a.p[0]) >= 0.5 && a.p[0] === b.p[0]) {
                    const n = Math.min(Math.ceil(Math.abs(b.p[1] - a.p[1]) / step), 400);
                    for (let i = 1; i < n; i++) {
                        shape.push([this.flat(a.p[0], a.p[1] + (b.p[1] - a.p[1]) * (i / n)), true]);
                    }
                }
            }
            out.push(shape);
        }
        return out;
    }

    private onGlobe(ring: Pt[], step: number, over: number): Shape | null {
        // (a land around the pole is cut from it to the 180th meridian: here it is whole)
        let l = corners(ring.filter((p) => p[1] > POLE), step, over, true);
        let seen = 0;
        for (const c of l) {
            c.p = this.dir(c.p[0], c.p[1]);
            seen += c.p[2] >= 0 ? 1 : 0;
        }
        if (seen === 0) {
            return null;
        }
        const r = this.radius();
        const on = (p: number[]): Pt => [p[0] * r, -p[1] * r];
        if (seen === l.length) {
            return l.map((c): [Pt, boolean] => [on(c.p), c.bare]);
        }
        // what goes over the edge follows it to where it comes back
        l = cut(l, (p) => p[2], edgeOf);
        const shape: Shape = [];
        for (let k = 0; k < l.length; k++) {
            const [a, b] = [l[k], l[(k + 1) % l.length]];
            shape.push([on(a.p), a.bare]);
            if (a.bare && a.p[2] === 0 && b.p[2] === 0) {
                around(a.p, b.p, 0, 6, (p) => shape.push([on(p), true]));
            }
        }
        return shape;
    }

    /** Whether (`dx`, `dy`), in pixels from the middle, is in the world. */
    public holds(dx: number, dy: number): boolean {
        if (this.plan === GLOBE) {
            const r = this.radius();
            return dx * dx + dy * dy <= r * r;
        }
        const high = 0.5 - this.y - dy / this.side;
        return Math.abs(high) <= topOf(this.plan) && Math.abs(dx) <= (rowAt(this.plan, latitude(this.plan, high))[0] * this.side) / 2;
    }

    /** The outline of the world itself, in pixels from the middle. */
    public world(): Pt[] {
        const out: Pt[] = [];
        if (this.plan === GLOBE) {
            const r = this.radius();
            for (let i = 0; i < 120; i++) {
                const [s, c] = turned(i * 3);
                out.push([s * r, c * r]);
            }
            return out;
        }
        for (const t of [0.5, -0.5]) {
            for (let i = -45; i <= 45; i++) {
                out.push(this.flat(t, 4 * t * i));
            }
        }
        return out;
    }

    /** The parts in sight of a line through the places `line`. A line over the edge of a plan goes on from the other edge. */
    public line(line: Pt[]): Along[][] {
        const along = (i: number) => i / (Math.max(line.length, 2) - 1);
        const out: Along[][] = [[]];
        const add = (p: Pt, at: number) => out[out.length - 1].push([p, at]);
        if (this.plan === GLOBE) {
            const r = this.radius();
            const l = line.map((p) => this.dir(p[0], p[1]));
            l.forEach((p, i) => {
                const q = l[i - 1];
                if (q && q[2] >= 0 !== p[2] >= 0) {
                    const t = q[2] / (q[2] - p[2]);
                    const e = edgeOf(between(q, p, t));
                    if (q[2] < 0) {
                        out.push([]);
                    }
                    add([e[0] * r, -e[1] * r], along(i - 1) + (along(i) - along(i - 1)) * t);
                }
                if (p[2] >= 0) {
                    add([p[0] * r, -p[1] * r], along(i));
                }
            });
            return out.filter((l) => l.length > 1);
        }
        const l = line.map((p) => [wrapped((p[0] + 180) / 360 - this.x), p[1]]);
        l.forEach((p, i) => {
            const q = l[i - 1];
            if (q && Math.abs(p[0] - q[0]) > 0.5) {
                const edge = q[0] > 0 ? 0.5 : -0.5;
                const t = (edge - q[0]) / (p[0] + 2 * edge - q[0]);
                const lat = q[1] + (p[1] - q[1]) * t;
                const at = along(i - 1) + (along(i) - along(i - 1)) * t;
                add(this.flat(edge, lat), at);
                out.push([]);
                add(this.flat(-edge, lat), at);
            }
            add(this.flat(p[0], p[1]), along(i));
        });
        return out.filter((l) => l.length > 1);
    }
}
