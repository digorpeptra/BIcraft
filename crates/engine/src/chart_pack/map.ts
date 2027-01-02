// BIcraft Map (docs/formats/chart-pack.md "Map"): one map in four styles: bubbles on a pale land,
// flows from an origin to a destination, areas coloured in steps, and the density of many points, as
// tiles, dots or a halo (./map_density), over the outlines the visual carries (./map_places): nothing is asked of a network. The
// plan of the world and its centre are settings (./map_plan). The
// TypeScript twin of crates/render/src/chart_pack/map.rs.
"use strict";

import { Hit, Out, PAD, Prim, cellLabel, cellNum, cellText, circle, dressed, est, fit, formatIn, highlighted, hlNum, langOf, legend, legendAside, legendFoot, legendPlace, legendRow, legendTitle, line, lookOfInput, named, optBool, optColor, optEnum, optNum, optionsOf, otherInk, placesOf, poly, r2, rect, rowsOf, shownOr, textIn } from "./kit";
import { ALONE, Area, Beside, CONTINENT, COUNTRY, MapData, Meaning, OWN, Place, Pt, REGION, allCountries, at, besideOf, data, fold, meaningOf, placeAll, pointOf, ringOf, turnOf, world } from "./map_places";
import { Own, ownOf } from "./map_own";
import { Field, Grid, LOOKS, MOST_STEPS, RAMPS, SQRT3, Scale, TILE, beside, cellSize, corners, dot, leastSize, reachOf } from "./map_density";
import { Along, GLOBE, PLANS, Pose, UNIT, greatCircle, latitude, rowAt, topOf, turned as turnedBy, wrapped } from "./map_plan";
import { Ink, inked } from "./runtime/contrast";
import { namedInks } from "./runtime/named";
import { Cut, MAX_ROWS, cut, namedCut, nothing, sums } from "./runtime/cuts";
import { Row, wider } from "./runtime/identity";
import { markOf, marked, owned } from "./runtime/marks";
import { word } from "./runtime/strings";
import { Look, color as colorOf, contrast, ledBy, mix, onColor, pushCard, textW, widthUnits } from "./runtime/style";
import { FormatUnit, TextOpts } from "./spec";

export const MAX_BUBBLES = 2000;
export const MAX_FLOWS = 500;
export const MAX_GROUPS = 12;
export const STYLES = ["light", "flows", "areas", "density"];
const STEPS = 5;
const NEAR = 70;
const LEAST_DEGREES = 8;
const LEAST_OWN = 0.4;
const MOST_SIDE = 400000;
const LANDS = [0.14, 0.695];
const SAME = 0.75;
const BEND = 0.2;
const PIECES = 14;
/** What a flow leaves free inside the outline of a round world, so that the outline shows whole. */
const CLEAR = 1;
const BUTTON = 22;
/** A country without an outline further south than this is not kept as a tile of its own. */
const FAR_SOUTH = -45;
/** The corners of a round dot cut at an edge. */
const ROUND = 24;

const LOCATION = 0;
const LATITUDE = 1;
const LONGITUDE = 2;
const DESTINATION = 3;
const LEGEND = 4;
/** The most fields that say where a location is (map.rs `MAX_WITHIN`). */
export const MAX_WITHIN = 3;
const VALUE = 5;

/** A finished map's view: its centre in the world's square (ten-millionths), the world's side in pixels, the least and the most it can be, the map's place in the visual, and whether it is the view the map opens on, and the plan it is of (none: Mercator). */
export interface View {
    x: number;
    y: number;
    side: number;
    least: number;
    most: number;
    area: number[];
    whole: boolean;
    plan?: string;
}

interface Frame {
    x: number;
    y: number;
    w: number;
    h: number;
    cx: number;
    cy: number;
    s: number;
    least: number;
    whole: boolean;
    /** The plan of the world where one, or a centre, is set; null: the world's square as it is. */
    turned: string | null;
}

interface Mark {
    rows: number[];
    value: number;
    at: Pt;
    place: Place | null;
    to: Pt;
    /** The longitude and the latitude of both. */
    geo: Pt;
    geoTo: Pt;
    group: number;
    name: string;
    dest: string;
    lit: boolean;
}

interface Spot {
    at: Pt;
    geo: Pt;
    place: Place | null;
}

/** The locations that are on no place, and those that could be another, each once. */
interface Doubts {
    /** Several places have the name, and nothing says which. */
    several: Set<string>;
    /** A number alone, which is a department only beside its country. */
    numbers: Set<string>;
    missing: Set<string>;
    guessed: Set<string>;
}

function clamp(v: number, lo: number, hi: number): number {
    return Math.min(Math.max(v, lo), hi);
}

function midOf(f: Frame): Pt {
    return [f.x + f.w / 2, f.y + f.h / 2];
}

/** Where `p` is on screen, on the turn of the world nearest to the centre. */
function toScreen(f: Frame, p: Pt): Pt {
    let dx = p[0] - f.cx;
    dx -= Math.floor(dx + 0.5);
    const m = midOf(f);
    return [m[0] + dx * f.s, m[1] + (p[1] - f.cy) * f.s];
}

function poseOf(f: Frame, plan: string): Pose {
    return new Pose(plan, f.cx, f.cy, f.s);
}

/** Where a place is on screen, `p` in the world's square and `geo` its longitude and latitude; nowhere (no number) on the far side of a globe. */
function spotOf(f: Frame, p: Pt, geo: Pt): Pt {
    if (f.turned === null) {
        return toScreen(f, p);
    }
    const m = midOf(f);
    const q = poseOf(f, f.turned).put(geo[0], geo[1]);
    return q === null ? [NaN, NaN] : [m[0] + q[0], m[1] + q[1]];
}

function holds(f: Frame, p: Pt): boolean {
    return p[0] >= f.x && p[0] <= f.x + f.w && p[1] >= f.y && p[1] <= f.y + f.h;
}

/** The box the land is cut at. */
function cutBox(f: Frame): number[] {
    const half = f.turned !== null ? Infinity : f.s / 2;
    const m = midOf(f);
    return [Math.max(f.x - 2, m[0] - half), f.y - 2, Math.min(f.x + f.w + 2, m[0] + half), f.y + f.h + 2];
}

function meaning(input: any, k: number): Meaning {
    return meaningOf(input && Array.isArray(input.meanings) ? input.meanings[k] : "");
}

/** What the fields of the Country, region role say of each row, from the widest (map.rs `within_of`). */
function withinOf(input: any): { meaning: Meaning; texts: string[] }[] {
    const l: any[] = input && Array.isArray(input.within) ? input.within.slice(0, MAX_WITHIN) : [];
    return l.map((f) => ({
        meaning: meaningOf(f ? f.meaning : ""),
        texts: f && Array.isArray(f.values) ? f.values.slice(0, MAX_ROWS).map((v: any) => cellText(v)) : [],
    }));
}

/** The place of each row's column `k`, by name or code. */
function placed(input: any, own: Own | null, rows: any[][], k: number, doubts: Doubts): (Spot | null)[] {
    const texts = rows.map((r) => cellText(r[k]));
    // (outlines of one's own: a location is one of theirs, or is not found)
    if (own !== null) {
        return texts.map((t, i) => {
            const area = own.named.get(fold(t));
            if (area === undefined) {
                if (t.trim() !== "") {
                    doubts.missing.add(cellLabel(input, k, rows[i][k]));
                }
                return null;
            }
            const geo = own.areas[area].at;
            return { at: world(geo[0], geo[1]), geo, place: { k: OWN, i: area } };
        });
    }
    const legends = rows.map((r) => cellText(r[LEGEND]));
    const m = k === LOCATION && named(input, LEGEND) ? meaning(input, LEGEND) : "city";
    const says = m === "continent" || m === "country" || m === "region" || (m === "any" && allCountries(legends));
    const read = new Map<string, Beside>();
    // (the fields above the location first, as a hierarchy's upper levels)
    const above = k === LOCATION ? withinOf(input) : [];
    const beside = legends.map((l, i) => {
        if (!says && above.length === 0) {
            return ALONE;
        }
        const said = above.map((f) => f.texts[i] || "").concat(says ? l : "");
        const key = said.join("\u0001");
        let by = read.get(key);
        if (by === undefined) {
            by = Object.assign({}, ALONE) as Beside;
            said.forEach((t, j) => besideOf(t, j < above.length ? above[j].meaning : m, by as Beside));
            read.set(key, by);
        }
        return by;
    });
    return placeAll(texts, beside, meaning(input, k)).map((a, i) => {
        const place = a ? a.place : null;
        if (place === null || (a && a.guessed)) {
            const why = place !== null ? doubts.guessed : a && a.several ? doubts.several : /^[0-9]{1,3}$/.test(texts[i].trim()) ? doubts.numbers : doubts.missing;
            why.add(cellLabel(input, k, rows[i][k]));
        }
        if (place === null) {
            return null;
        }
        const p = pointOf(place);
        return { at: at(p), geo: [p[0] / 100, p[1] / 100], place };
    });
}

/** The place of each row: its latitude and longitude, else what its location names. */
function spots(input: any, own: Own | null, rows: any[][], doubts: Doubts): (Spot | null)[] {
    if (!(named(input, LATITUDE) && named(input, LONGITUDE))) {
        return placed(input, own, rows, LOCATION, doubts);
    }
    return rows.map((r) => {
        const lat = cellNum(r[LATITUDE]);
        const lon = cellNum(r[LONGITUDE]);
        if (lat === null || lon === null || Math.abs(lat) > 90 || Math.abs(lon) > 180) {
            doubts.missing.add(named(input, LOCATION) ? cellLabel(input, LOCATION, r[LOCATION]) : `${cellLabel(input, LATITUDE, r[LATITUDE])}, ${cellLabel(input, LONGITUDE, r[LONGITUDE])}`);
            return null;
        }
        return { at: world(lon, lat), geo: [lon, lat], place: null };
    });
}

/** The bounds a place asks the view for, in the world's square. */
function boundsOf(d: MapData, own: Own | null, m: Mark): number[] {
    const p = m.place;
    if (own !== null && p !== null && p.k === OWN) {
        const b = own.areas[p.i].bounds;
        const [[x0, y1], [x1, y0]] = [world(b[0], b[1]), world(b[2], b[3])];
        return [x0, y0, x1, y1];
    }
    const area: Area | null = p === null ? null : p.k === COUNTRY ? d.nations[p.i] : p.k === REGION ? d.regions[p.i] : null;
    const main = p !== null && p.k === CONTINENT ? d.continents[p.i].view : area ? area.main : null;
    if (main === null) {
        return [m.at[0], m.at[1], m.at[0], m.at[1]];
    }
    const [x0, y1] = at([main[0], main[1]]);
    const [x1, y0] = at([main[2], main[3]]);
    return [x0, y0, x1, y1];
}

/** The shortest stretch of the world's turn that holds every box: its start and its length; `strict`: also when it is nearly all of it. */
function stretch(boxes: number[][], strict: boolean): number[] {
    const l = boxes.map((b) => [b[0] - Math.floor(b[0]), b[2] - Math.floor(b[0])]);
    l.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    if (l.length === 0) {
        return [0, 1];
    }
    const first = l[0][0];
    let reach = l[0][1];
    const over = l.some((b) => b[1] > 1);
    let gap = [0, first];
    for (const b of l) {
        if (b[0] - reach > gap[0]) {
            gap = [b[0] - reach, b[0]];
        }
        reach = Math.max(reach, b[1]);
    }
    if (first + 1 - reach >= gap[0]) {
        gap = [first + 1 - reach, first];
    }
    const long = 1 - gap[0];
    // nearly all of it: the world as it is printed
    return long > 0.8 && !over && !strict ? [0, 1] : [gap[1], long];
}

/** The view of a map at (`x`, `y`), `w`×`h`: the reader's (the input's `view`), else the one that fits `boxes` with `pad` pixels around, `narrowest` degrees wide at least. */
function frame(input: any, boxes: number[][], x: number, y: number, w: number, h: number, pad: number, narrowest: number): Frame {
    const least = Math.floor(Math.max(Math.min(w, h / (LANDS[1] - LANDS[0])), 1));
    const given: number[] = input && Array.isArray(input.view) ? input.view.filter((v: any) => cellNum(v) !== null) : [];
    let cx: number;
    let cy: number;
    let s: number;
    const whole = given.length !== 3;
    if (!whole) {
        [cx, cy, s] = [given[0] / UNIT, given[1] / UNIT, given[2]];
    } else {
        const [x0, long] = stretch(boxes, false);
        let [y0, y1] = LANDS;
        if (boxes.length > 0) {
            [y0, y1] = [1, 0];
            for (const b of boxes) {
                y0 = Math.min(y0, b[1]);
                y1 = Math.max(y1, b[3]);
            }
        }
        cx = x0 + long / 2;
        cy = (y0 + y1) / 2;
        s = Math.min((w - 2 * pad) / Math.max(long, 1e-9), (h - 2 * pad) / Math.max(y1 - y0, 1e-9), w / (narrowest / 360));
    }
    s = Math.floor(Math.min(Math.max(s, least), Math.max(MOST_SIDE, least)));
    const half = h / 2 / s;
    cy = half >= 0.5 ? 0.5 : Math.min(Math.max(cy, half), 1 - half);
    const unit = (v: number) => Math.floor(v * UNIT + 0.5) / UNIT;
    return { x, y, w, h, cx: unit(cx - Math.floor(cx)), cy: unit(cy), s, least, whole, turned: null };
}

const CENTERS = ["auto", "data", "africa", "americas", "pacific", "custom"];

/** The plan and the centre that are set: `lon` and `lat` in degrees (null: the data's); `strict`: on the data even when it is all round the world. */
interface Turned {
    plan: string;
    lon: number | null;
    lat: number | null;
    strict: boolean;
}

/** What the options set of the plan and of the centre; null: the map as it always was. */
function turnedOf(o: any, style: string): Turned | null {
    let plan = optEnum(o, "mapPlan", PLANS, PLANS[0]);
    if (plan === PLANS[0] && style === "areas" && optBool(o, "fairAreas", false)) {
        plan = "equalEarth";
    }
    const num = (k: string, most: number) => {
        const v = optNum(o, k, -most, most, NaN);
        return isNaN(v) ? null : v;
    };
    const typed = num("centerLongitude", 180);
    const center = optEnum(o, "mapCenter", CENTERS, "auto");
    // (between the first two, the world is cut in the Bering Strait, then in the Atlantic)
    const set: { [center: string]: (number | null)[] } = { africa: [11, 20], americas: [-90, 10], pacific: [150, 10], custom: [typed === null ? 0 : typed, null], data: [null, null], auto: [typed, null] };
    const [lon, lat] = set[center];
    const own = num("centerLatitude", 90);
    return plan !== PLANS[0] || center === "data" || lon !== null ? { plan, lon, lat: own === null ? lat : own, strict: center === "data" } : null;
}

/** `frame` for a plan or a centre that is set: the centre is the middle of the first view, which holds all of `boxes` and of the flows `lines`; a globe is seen whole. */
function turnedFrame(input: any, t: Turned, boxes: number[][], lines: Pt[][], x: number, y: number, w: number, h: number, pad: number, narrowest: number): Frame {
    const plan = t.plan;
    const top = topOf(plan);
    // (a round world keeps its outline off the edges)
    const room = plan === PLANS[0] ? Math.min(w, h / (LANDS[1] - LANDS[0])) : plan === GLOBE ? (Math.min(w, h) - 8) / (2 * top) : Math.min(w - 8, (h - 8) / (2 * top));
    const least = Math.floor(Math.max(room, 1));
    const f = frame(input, [], x, y, w, h, pad, narrowest);
    f.turned = plan;
    f.least = least;
    if (f.whole) {
        const [x0, long] = stretch(boxes, t.strict);
        const cx = t.lon === null ? x0 + long / 2 : t.lon / 360 + 0.5;
        // how far the data goes on each side of the centre, and up and down
        let far = 0;
        let low = Infinity;
        let high = -Infinity;
        const reach = (t: number, lat: number) => {
            const [long, up] = rowAt(plan, lat);
            far = Math.max(far, Math.abs(t) * (plan === GLOBE ? 1 : long));
            // (a globe's rows are sines: its middle is a latitude)
            low = Math.min(low, plan === GLOBE ? lat / 360 : up);
            high = Math.max(high, plan === GLOBE ? lat / 360 : up);
        };
        for (const b of boxes) {
            const south = latitude(PLANS[0], 0.5 - b[3]);
            const north = latitude(PLANS[0], 0.5 - b[1]);
            const z = wrapped(b[2] - cx);
            // (a land over the edge of the world is on both sides)
            const a = wrapped(b[0] - cx) > z || b[2] - b[0] >= 1 ? 0.5 : wrapped(b[0] - cx);
            for (const lat of [south, north, clamp(0, Math.min(south, north), north)]) {
                reach(a, lat);
                reach(z, lat);
            }
        }
        for (const l of lines) {
            for (const p of l) {
                reach(wrapped((p[0] + 180) / 360 - cx), p[1]);
            }
        }
        if (low > high) {
            [far, low, high] = [0.5, 0.5 - LANDS[1], 0.5 - LANDS[0]];
        }
        f.cx = cx;
        f.cy = 0.5 - (low + high) / 2;
        f.s = Math.min((w - 2 * pad) / Math.max(2 * far, 1e-9), (h - 2 * pad) / Math.max(high - low, 1e-9), w / (narrowest / 360));
        if (plan === GLOBE) {
            f.cy = 0.5 - (t.lat === null ? clamp((low + high) * 180, -60, 60) : t.lat) / 360;
            f.s = least;
        } else if (plan !== PLANS[0] && far > 0.4) {
            // nearly all of it: the world and its outline
            f.cy = 0.5;
            f.s = least;
        }
    }
    f.s = Math.floor(Math.min(Math.max(f.s, least), Math.max(MOST_SIDE, least)));
    const held = poseOf(f, plan).held(h);
    const unit = (v: number) => Math.floor(v * UNIT + 0.5) / UNIT;
    // (rounded to a whole turn is no turn)
    f.cx = unit(held.x) % 1;
    f.cy = unit(held.y);
    return f;
}

/** What a flow follows, in degrees: the shortest way over the earth, or on Mercator's plan the same curve as without a centre. */
function wayOf(m: Mark, plan: string): Pt[] {
    return plan !== PLANS[0] ? greatCircle(m.geo, m.geoTo) : bent(m.at, m.to).map((p) => [p[0] * 360 - 180, latitude(plan, 0.5 - p[1])]);
}

/** The curve from `a` to `b`. */
function bent(a: Pt, b: Pt): Pt[] {
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const c = [(a[0] + b[0]) / 2 + dy * BEND, (a[1] + b[1]) / 2 - dx * BEND];
    const pts: Pt[] = [];
    for (let n = 0; n <= PIECES; n++) {
        const t = n / PIECES;
        const u = 1 - t;
        pts.push([u * u * a[0] + 2 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2 * u * t * c[1] + t * t * b[1]]);
    }
    return pts;
}

/** The faint band along a curve that takes the pointer and the focus, `half` pixels on each side. */
function bandOf(pts: Pt[], half: number): Pt[] {
    const band: Pt[] = [];
    const back: Pt[] = [];
    pts.forEach((p, n) => {
        const q = pts[Math.max(n - 1, 0)];
        const r = pts[n + 1] || p;
        const [tx, ty] = [r[0] - q[0], r[1] - q[1]];
        const long = Math.sqrt(tx * tx + ty * ty);
        const [nx, ny] = long > 1e-9 ? [(-ty / long) * half, (tx / long) * half] : [0, half];
        band.push([p[0] + nx, p[1] + ny]);
        back.push([p[0] - nx, p[1] - ny]);
    });
    return band.concat(back.reverse());
}

/** `ring` cut at the four sides of `box`. */
function cutRing(ring: Pt[], box: number[]): Pt[] {
    let out = ring;
    for (const n of [0, 2, 1, 3]) {
        out = out.length > 0 ? cutSide(out, n % 2, box[n], n < 2) : out;
    }
    return out;
}

/** The part of the line from `a` to `b` in the box `c`. */
function cutLine(a: Pt, b: Pt, c: number[]): Pt[] | null {
    let from = 0;
    let to = 1;
    for (const i of [0, 1]) {
        const by = b[i] - a[i];
        if (Math.abs(by) < 1e-12) {
            if (a[i] < c[i] || a[i] > c[i + 2]) {
                return null;
            }
            continue;
        }
        const [p, q] = [(c[i] - a[i]) / by, (c[i + 2] - a[i]) / by];
        from = Math.max(from, Math.min(p, q));
        to = Math.min(to, Math.max(p, q));
    }
    const on = (t: number): Pt => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    return from < to ? [from > 0 ? on(from) : a, to < 1 ? on(to) : b] : null;
}

/** Draws the closed line through `pts` where it is in the box `c`; a point with `true` is not joined to the next. */
function strokeIn(out: Prim[], pts: [Pt, boolean][], c: number[], color: string, width: number): void {
    let run: Pt[] = [];
    const push = () => {
        if (run.length > 1) {
            out.push(pathP(run, color, width));
        }
        run = [];
    };
    for (let i = 0; i < pts.length; i++) {
        const [a, bare] = pts[i];
        const l = bare ? null : cutLine(a, pts[(i + 1) % pts.length][0], c);
        if (l === null) {
            push();
            continue;
        }
        const last = run[run.length - 1];
        if (!last || last[0] !== l[0][0] || last[1] !== l[0][1]) {
            push();
            run.push(l[0]);
        }
        run.push(l[1]);
    }
    push();
}

/** `land` on a plan that is set: `ring` in hundredths of a degree. */
function landOn(out: Prim[], f: Frame, plan: string, ring: Pt[], fill: string, border: string, width: number): number[] {
    const filled: number[] = [];
    const c = cutBox(f);
    const m = midOf(f);
    for (const shape of poseOf(f, plan).shapes(ring, f.h / 2 + 2)) {
        const pts: [Pt, boolean][] = [];
        const b = [Infinity, Infinity, -Infinity, -Infinity];
        for (const [p, bare] of shape) {
            const q = [m[0] + p[0], m[1] + p[1]];
            b[0] = Math.min(b[0], q[0]);
            b[1] = Math.min(b[1], q[1]);
            b[2] = Math.max(b[2], q[0]);
            b[3] = Math.max(b[3], q[1]);
            const l = pts[pts.length - 1];
            if (l && Math.abs(l[0][0] - q[0]) + Math.abs(l[0][1] - q[1]) < SAME) {
                l[1] = l[1] && bare;
            } else {
                pts.push([q, bare]);
            }
        }
        if ((b[2] - b[0] < 1 && b[3] - b[1] < 1) || !meet(b, c)) {
            continue;
        }
        const cut = cutRing(pts.map((p) => p[0]), c);
        if (cut.length < 3) {
            continue;
        }
        filled.push(out.length);
        out.push(poly(cut, fill, 1));
        if (border !== "") {
            strokeIn(out, pts, c, border, width);
        }
    }
    return filled;
}

/** `ring` cut at one side of a box: what is on the right side of `at` along x (`i` 0) or y (1). */
function cutSide(ring: Pt[], i: number, at: number, more: boolean): Pt[] {
    const inside = (p: Pt) => (more ? p[i] >= at : p[i] <= at);
    const out: Pt[] = [];
    let prev = ring[ring.length - 1];
    for (const p of ring) {
        if (inside(p) !== inside(prev)) {
            const t = (at - prev[i]) / (p[i] - prev[i]);
            out.push(i === 1 ? [prev[0] + (p[0] - prev[0]) * t, at] : [at, prev[1] + (p[1] - prev[1]) * t]);
        }
        if (inside(p)) {
            out.push(p);
        }
        prev = p;
    }
    return out;
}

function pathP(points: Pt[], stroke: string, width: number): Prim {
    return { t: "path", points: points.map((q) => [r2(q[0]), r2(q[1])]), stroke, width: r2(width) };
}

/** How far a land goes over the meridian it is cut at, in pixels. */
const OVER = 0.6;

/** Draws a ring of the world's square, its fill then its border, on each turn of the world in view; the primitives filled. */
function land(out: Prim[], f: Frame, ring: Pt[], fill: string, border: string, width: number): number[] {
    const filled: number[] = [];
    const first = ring[0] || [0, 0];
    let [x0, y0, x1, y1] = [first[0], first[1], first[0], first[1]];
    for (const p of ring) {
        x0 = Math.min(x0, p[0]);
        x1 = Math.max(x1, p[0]);
        y0 = Math.min(y0, p[1]);
        y1 = Math.max(y1, p[1]);
    }
    const c = cutBox(f);
    const m = midOf(f);
    if ((x1 - x0) * f.s < 1 && (y1 - y0) * f.s < 1) {
        return filled;
    }
    for (const turn of [-1, 0, 1]) {
        const sx = (x: number) => m[0] + (x + turn - f.cx) * f.s;
        const sy = (y: number) => m[1] + (y - f.cy) * f.s;
        const b = [sx(x0), sy(y0), sx(x1), sy(y1)];
        if (b[2] <= c[0] || b[0] >= c[2] || b[3] <= c[1] || b[1] >= c[3]) {
            continue;
        }
        let pts: Pt[] = [];
        for (const p of ring) {
            // (the two halves of a land cut at the 180th meridian go over it, so that no line of the sea shows between them)
            const q = [sx(p[0]) + (p[0] <= 0 ? -OVER : p[0] >= 1 ? OVER : 0), sy(p[1])];
            const l = pts[pts.length - 1];
            if (!l || Math.abs(l[0] - q[0]) + Math.abs(l[1] - q[1]) >= SAME) {
                pts.push(q);
            }
        }
        for (const i of [0, 2, 1, 3]) {
            const more = i < 2;
            if (more ? b[i] < c[i] : b[i] > c[i]) {
                pts = cutSide(pts, i % 2, c[i], more);
            }
        }
        if (pts.length < 3) {
            continue;
        }
        filled.push(out.length);
        out.push(poly(pts, fill, 1));
        if (border === "") {
            continue;
        }
        // no border where the land is cut, nor along the 180th meridian and the pole
        const by = (a: number, b: number) => Math.abs(a - b) < 0.01;
        const edges = [sx(-turn), sx(1 - turn), sx(0) - OVER, sx(1) + OVER, c[0], c[2]];
        const levels = [c[1], c[3], sy(world(0, -85)[1])];
        const hidden = (a: Pt, b: Pt) => edges.some((e) => by(a[0], e) && by(b[0], e)) || levels.some((e) => by(a[1], e) && by(b[1], e));
        let run: Pt[] = [];
        const push = () => {
            if (run.length > 1) {
                out.push(pathP(run, border, width));
            }
            run = [];
        };
        for (let i = 0; i < pts.length; i++) {
            const [a, b] = [pts[i], pts[(i + 1) % pts.length]];
            if (hidden(a, b)) {
                push();
                continue;
            }
            if (run.length === 0) {
                run.push(a);
            }
            run.push(b);
        }
        push();
    }
    return filled;
}

/** The bounds between the steps of `values`: as many values in each, equal ones together. */
function boundsOfSteps(values: number[]): number[] {
    const l = values.slice().sort((a, b) => a - b);
    const out: number[] = [];
    for (let i = 1; i < STEPS && l.length > 0; i++) {
        const v = l[Math.floor((l.length * i) / STEPS)];
        if (v > l[0] && (out.length === 0 || v > out[out.length - 1])) {
            out.push(v);
        }
    }
    return out;
}

function stepOf(bounds: number[], v: number): number {
    return bounds.filter((b) => v >= b).length;
}

/** `ring` where it is in the convex outline `rim`, `clear` pixels inside it. */
function cutTo(ring: Pt[], rim: Pt[], clear: number): Pt[] {
    const way = turnOf(rim) < 0 ? -1 : 1;
    let out = ring;
    for (let i = 0; i < rim.length; i++) {
        const [a, b] = [rim[i], rim[(i + 1) % rim.length]];
        const free = clear * Math.sqrt((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1]));
        const side = (p: Pt) => ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) * way - free;
        if (out.every((p) => side(p) >= 0)) {
            continue;
        }
        const next: Pt[] = [];
        out.forEach((p, n) => {
            const q = out[(n + 1) % out.length];
            const [from, to] = [side(p), side(q)];
            if (from >= 0) {
                next.push(p);
            }
            if (from >= 0 !== to >= 0) {
                const t = from / (from - to);
                next.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        });
        out = next;
    }
    return out;
}

/** The outline of the world on screen, on a plan that is set. */
function rimOf(f: Frame): Pt[] {
    const m = midOf(f);
    return f.turned === null ? [] : poseOf(f, f.turned).world().map((p) => [m[0] + p[0], m[1] + p[1]]);
}

/** Whether `p` is in the world drawn. */
function inWorld(f: Frame, p: Pt): boolean {
    const m = midOf(f);
    return f.turned === null || poseOf(f, f.turned).holds(p[0] - m[0], p[1] - m[1]);
}

/** `ring` cut at the outline of the world, `rim`, where it goes over it. */
function within(f: Frame, rim: Pt[], ring: Pt[]): Pt[] {
    return ring.every((p) => inWorld(f, p)) ? ring : cutTo(ring, rim, 0);
}

/** The colours of `n` steps of `c`, from the palest. */
function ramp(k: Look, c: string, n: number): string[] {
    const out: string[] = [];
    for (let i = 0; i < n; i++) {
        const at = n < 2 ? 3 : Math.floor((i * (STEPS - 1)) / (n - 1));
        out.push(at === 0 ? mix(c, k.surface, k.night ? 0.62 : 0.78) : at === 1 ? mix(c, k.surface, k.night ? 0.44 : 0.56) : at === 2 ? mix(c, k.surface, 0.32) : at === 3 ? c : mix(c, k.night ? "#FFFFFF" : "#000000", 0.35));
    }
    return out;
}

/** The names of the steps between `bounds`; `short`: where each begins, for a narrow legend. */
function stepNames(bounds: number[], short: boolean, write: (v: number) => string): string[] {
    if (bounds.length === 0) {
        return [];
    }
    const out = [`< ${write(bounds[0])}`];
    for (let i = 0; i + 1 < bounds.length; i++) {
        out.push(short ? `≥ ${write(bounds[i])}` : `${write(bounds[i])} – ${write(bounds[i + 1])}`);
    }
    out.push(`≥ ${write(bounds[bounds.length - 1])}`);
    return out;
}

function meet(a: number[], b: number[]): boolean {
    return a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
}

type Line = { s: string; weight: number; size: number };

/** The words over a map: none on another, none out of it. */
class Words {
    public readonly taken: number[][] = [];
    /** The bubbles: their middle and their radius. */
    public readonly discs: number[][] = [];
    /** The size and the ink of the names, and how much wider than usual the names and the values are. */
    private readonly name: { size: number; ink: string };
    private readonly wider: number[];
    private readonly dressed: boolean;
    /** Its texts say whether they are names or figures. */
    private readonly told: boolean;
    constructor(private readonly area: number[], private readonly tl: TextOpts, private readonly halo: string, k: Look) {
        // a text of the reader's own size or ink keeps it
        this.name = { size: k.id && tl.set.size === k.value ? k.name : tl.set.size, ink: k.id && tl.set.color === k.label ? k.text : tl.set.color };
        this.wider = [wider(k, "names"), wider(k, "values")];
        this.dressed = !!k.id;
        this.told = !!k.id || !!k.icons;
    }

    /** The height of `l`. */
    public high(l: Line[]): number {
        return l.reduce((a, x) => a + x.size * 1.2, 0);
    }

    /** The words' lines, a name and a value, and their width. */
    public lines(name: string, value: string): { l: Line[]; wide: number } {
        const [ns, vs] = [this.name.size, this.tl.set.size];
        const l = [{ s: fit(name, ns, 150), weight: 600, size: ns }, { s: fit(value, vs, 150), weight: 400, size: vs }].filter((x) => x.s !== "");
        return { l, wide: l.reduce((a, x) => Math.max(a, est(x.s, x.size) * this.wider[x.weight === 600 ? 0 : 1]), 0) };
    }

    public free(b: number[]): boolean {
        const a = this.area;
        return b[0] >= a[0] && b[1] >= a[1] && b[2] <= a[2] && b[3] <= a[3] && !this.taken.some((t) => meet(t, b));
    }

    /** How clearly box `b` is of the bubble at `p`: 2 when it is nearer to no other bubble, 1 when it is nearer to `p` than to any other middle, else less, the more so the nearer another is. */
    private clearOfOthers(p: Pt, b: number[]): number {
        const far = (x: number, y: number) => {
            const dx = Math.max(b[0] - x, x - b[2], 0);
            const dy = Math.max(b[1] - y, y - b[3], 0);
            return Math.sqrt(dx * dx + dy * dy);
        };
        const own = far(p[0], p[1]);
        const others = this.discs.filter(([x, y]) => x !== p[0] || y !== p[1]);
        if (others.every(([x, y, r]) => far(x, y) >= r + GAP)) {
            return 2;
        }
        const least = others.reduce((a, [x, y]) => Math.min(a, far(x, y)), Infinity);
        return least > own ? 1 : least / Math.max(own, 1);
    }

    /** Writes the words beside the point `p`, `gap` pixels away: on the free side that is the most clearly its own (the first of equals), or in its own bubble where that holds them and no side is nearer to no other. */
    public beside(out: Prim[], p: Pt, gap: number, name: string, value: string): void {
        const { l, wide } = this.lines(name, value);
        const high = this.high(l);
        if (l.length === 0) {
            return;
        }
        const half = wide / 2 + 1;
        const foot = 4 + high;
        const own = gap - GAP;
        const sides: [string, number, number][] = [["start", p[0] + gap, p[1]], ["end", p[0] - gap, p[1]], ["middle", p[0], p[1] - gap - high / 2], ["middle", p[0], p[1] + gap + high / 2]];
        if (this.discs.length > 0 && own > 0 && half * half + foot * foot <= own * own) {
            sides.push(["middle", p[0], p[1] + 4 + high / 2]);
        }
        let best: { clear: number; anchor: string; x: number; y: number; b: number[] } | null = null;
        sides.forEach(([anchor, x, y], i) => {
            const left = anchor === "start" ? x : anchor === "end" ? x - wide : x - wide / 2;
            const b = [left - 1, y - high / 2, left + wide + 1, y + high / 2];
            if (!this.free(b)) {
                return;
            }
            // (the words in a bubble are its own, beside them those of another would do as well)
            const clear = i === 4 ? 1.5 : this.clearOfOthers(p, b);
            if (best === null || clear > best.clear) {
                best = { clear, anchor, x, y, b };
            }
        });
        const to = best as { anchor: string; x: number; y: number; b: number[] } | null;
        if (to !== null) {
            this.write(out, l, to.x, to.y, to.anchor, [this.name.ink, this.tl.set.color], this.halo);
            this.taken.push(to.b);
        }
    }

    public write(out: Prim[], l: Line[], x: number, y: number, anchor: string, inks: string[], halo: string): void {
        let top = y - this.high(l) / 2;
        l.forEach((t, i) => {
            const named = t.weight === 600;
            const p = dressed(textW(x, this.dressed ? top + t.size * 0.6 : y + (i - (l.length - 1) / 2) * t.size * 1.2, t.s, t.size, inks[named ? 0 : 1], anchor, 0, t.weight), this.tl);
            top += t.size * 1.2;
            if (this.told) {
                marked(p, named ? "name" : "value");
            }
            if (halo !== "") {
                p.halo = halo;
            }
            out.push(p);
        });
    }
}

/** How far a name is from the edge of its bubble. */
const GAP = 3;

/** Where a name is tried in its area, from the area's own point. */
const NUDGES = [[0, 0], [0, -10], [0, 10], [-12, 0], [12, 0], [-24, 0], [24, 0], [-12, 12], [12, 12]];

/** Whether box `b` is in the polygon `ring`: its lines at the top, the middle and the foot, at nine points each, so that a bay does not cut a name. */
function insideRing(ring: Pt[], b: number[]): boolean {
    const has = (x: number, y: number) => {
        let odd = false;
        for (let i = 0; i < ring.length; i++) {
            const [a, c] = [ring[i], ring[(i + 1) % ring.length]];
            if (a[1] > y !== c[1] > y && x < ((c[0] - a[0]) * (y - a[1])) / (c[1] - a[1]) + a[0]) {
                odd = !odd;
            }
        }
        return odd;
    };
    for (let i = 0; i < 27; i++) {
        if (!has(b[0] + (b[2] - b[0]) * ((i % 9) / 8), b[1] + (b[3] - b[1]) * (Math.floor(i / 9) / 2))) {
            return false;
        }
    }
    return true;
}

/** Records the mark `m` drawn as primitive `prim`. */
function hit(out: Out, input: any, m: Mark, prim: number, extra: Hit): void {
    const h: Hit = { row: m.rows.length > 0 ? m.rows[0] : -1, prim, rows: m.rows, value: m.value };
    if (highlighted(input) && !m.lit) {
        h.fade = true;
    }
    out.hits.push(Object.assign(h, extra));
}

/** The places of `marks`, the largest value first. */
function largest(marks: Mark[]): number[] {
    return marks.map((_, i) => i).sort((a, b) => marks[b].value - marks[a].value || a - b);
}

/** A density ready to be drawn over one frame. */
interface Dense {
    frame: Frame;
    area: number[];
    /** The radius of a cell. */
    size: number;
    /** The cells that hold points, each a mark whose place is the cell's centre. */
    cells: Mark[];
    /** The tiles of land that hold none. */
    empty: Pt[];
    halo: { field: Field; clip: Pt[][] } | null;
}

/** The lands as they are on the page in and around `f`, `more` pixels past it. */
function landsOn(d: MapData, f: Frame, more: number): [number, Pt[]][] {
    // (the same middle and the same side: every place stays where it is)
    const wide: Frame = Object.assign({}, f, { x: f.x - more, y: f.y - more, w: f.w + 2 * more, h: f.h + 2 * more });
    const near = (f.w / f.s) * 360 < NEAR;
    const out: [number, Pt[]][] = [];
    (near ? d.near : d.world).forEach(([n, ring], i) => {
        const prims: Prim[] = [];
        if (f.turned === null) {
            land(prims, wide, ring, "", "", 0);
        } else {
            landOn(prims, wide, f.turned, (near ? d.nearRaw : d.worldRaw)[i], "", "", 0);
        }
        for (const p of prims) {
            out.push([n, p.points]);
        }
    });
    return out;
}

/** The point `turn` of the way round the circle of radius `r` about `p`. */
function onCircle(p: Pt, r: number, turn: number): Pt {
    const [s, c] = turnedBy(turn * 360);
    return [p[0] + s * r, p[1] - c * r];
}

function roundOf(p: Pt, r: number, n: number): Pt[] {
    const out: Pt[] = [];
    for (let i = 0; i < n; i++) {
        out.push(onCircle(p, r, i / n));
    }
    return out;
}

/** The density of `marks` over `f`, drawn as `look`. */
function denseOver(d: MapData, f: Frame, marks: Mark[], look: string, size: number, reach: number, count: boolean): Dense {
    const m = midOf(f);
    const area = [f.x, f.y, f.x + f.w, f.y + f.h];
    // (the cells go with the map: on a plan that is set, with the places in its middle)
    const long = f.turned === null ? 1 : rowAt(f.turned, poseOf(f, f.turned).middle()[1])[0];
    const origin = [m[0] - f.cx * long * f.s, m[1] - f.cy * f.s];
    const grid = new Grid(size, origin, area, look === "halo" ? reach : 0);
    const points = marks.map((p) => spotOf(f, p.at, p.geo));
    const open = (p: Pt) => inWorld(f, p);
    const value = (x: Mark) => (count ? x.rows.length : x.value);
    // the cells that are land, by the outlines alone, then with those of the small countries
    let shapes: [number, Pt[]][] = [];
    let ground: Uint8Array | null = null;
    let firm = new Uint8Array(0);
    if (look !== "dots") {
        shapes = landsOn(d, f, grid.more);
        const taken = grid.lands(shapes);
        firm = taken.land;
        const all = firm.slice();
        d.nations.forEach((n, i) => {
            // (nobody lives on the islands of the far south)
            if (taken.shown.has(i) || n.label[1] / 100 <= FAR_SOUTH) {
                return;
            }
            const c = grid.of(spotOf(f, at(n.label), [n.label[0] / 100, n.label[1] / 100]));
            // (a halo reaches the lands around: beside one a small country needs no place of its own)
            if (c >= 0 && (look === "tiles" || grid.away(c, firm))) {
                all[c] = 1;
            }
        });
        ground = all;
    }
    let held = grid.cells(points, ground, open);
    let halo: Dense["halo"] = null;
    if (look === "halo") {
        const l: [Pt, number][] = [];
        for (const c of held) {
            for (const n of c.of) {
                // (one at sea is where its cell is, on the coast)
                l.push([grid.of(points[n]) === c.i ? points[n] : grid.at(c.i), value(marks[n])]);
            }
        }
        const field = new Field(l, area, origin, reach, 1.5 * SQRT3 * size * size);
        const lands = shapes.map((s) => s[1]);
        // far from the lands drawn there is no coast to cut the halo at
        const lone = held.filter((c) => grid.away(c.i, firm) && !beside(lands, grid.at(c.i), 2 * size));
        const rim = rimOf(f);
        const clip = lands
            .concat(lone.map((c) => roundOf(grid.at(c.i), reach, 2 * ROUND)))
            .map((r) => cutRing(r, area))
            .filter((r) => r.length > 2)
            .map((r) => within(f, rim, r))
            .filter((r) => r.length > 2)
            // (all the same way round: where two lie over one another both are kept)
            .map((r) => (turnOf(r) < 0 ? r.slice().reverse() : r));
        halo = { field, clip };
    }
    held = held.filter((c) => grid.seen(c.i));
    const empty: Pt[] = [];
    if (look === "tiles" && ground !== null) {
        const full = new Set(held.map((c) => c.i));
        ground.forEach((l, i) => {
            if (l === 1 && !full.has(i) && grid.seen(i) && open(grid.at(i))) {
                empty.push(grid.at(i));
            }
        });
    }
    const cells = held.map((c): Mark => {
        const out: Mark = Object.assign({}, marks[c.of[0]], { rows: [], value: 0, lit: false, at: grid.at(c.i) });
        for (const n of c.of) {
            for (const row of marks[n].rows) {
                out.rows.push(row);
            }
            out.value += value(marks[n]);
            out.lit = out.lit || marks[n].lit;
        }
        return out;
    });
    return { frame: f, area, size, cells, empty, halo };
}

function rounded(ring: Pt[]): Pt[] {
    return ring.map((p) => [r2(p[0]), r2(p[1])]);
}

/** Draws a density in the colours of `scale`: over an empty page the tiles, over the land the dots or the halo, whose `borders` go over it. */
function drawDense(out: Out, input: any, m: Dense, look: string, scale: Scale, ground: string, borders: Prim[]): void {
    const rim = rimOf(m.frame);
    const [x0, y0, x1, y1] = m.area;
    const cutIn = (ring: Pt[]) => within(m.frame, rim, ring.every((p) => p[0] >= x0 && p[0] <= x1 && p[1] >= y0 && p[1] <= y1) ? ring : cutRing(ring, m.area));
    const tile = (p: Pt) => cutIn(corners(p, m.size * TILE));
    if (m.empty.length > 0) {
        out.prims.push({ t: "bands", bands: [{ fill: ground, rings: m.empty.map((p) => rounded(tile(p))).filter((r) => r.length > 2) }], clip: [] });
    }
    if (m.halo) {
        const levels = scale.bands(ground, m.halo.field.least);
        const lines = m.halo.field.outlines(levels.map((b) => b[0]));
        const bands = levels.map((b, i) => ({ fill: b[1], rings: lines[i].map(rounded) })).filter((b) => b.rings.length > 0);
        if (bands.length > 0 && m.halo.clip.length > 0) {
            out.prims.push({ t: "bands", bands, clip: m.halo.clip.map(rounded) });
        }
    }
    for (const p of borders) {
        out.prims.push(p);
    }
    const greatest = m.cells.reduce((a, c) => Math.max(a, c.value), 0);
    // (its shade is its value and its gap keeps it from its neighbour: no pattern, no outline)
    const bare = (p: Prim) => owned(marked(p, "dot"));
    for (const c of m.cells) {
        const n = c.rows.length;
        if (look === "tiles") {
            const ring = tile(c.at);
            if (ring.length > 2) {
                hit(out, input, c, out.prims.length, { n });
                out.prims.push(inked(bare(poly(ring, scale.color(c.value), 1)), "size", scale.place(c.value)));
            }
            continue;
        }
        // the whole cell takes the pointer and the focus; it is seen in high contrast alone
        const cell = poly(cutIn(corners(c.at, m.size)), ground, 0);
        if (look === "halo") {
            hit(out, input, c, out.prims.length, { n, ring: true });
            out.prims.push(inked(cell, "size", Math.sqrt(greatest > 0 ? clamp(c.value / greatest, 0, 1) : 0)));
            continue;
        }
        const r = dot(m.size, scale.part(c.value));
        const fill = scale.color(c.value);
        let round = roundOf(c.at, r, ROUND);
        const whole = c.at[0] - r >= x0 && c.at[0] + r <= x1 && c.at[1] - r >= y0 && c.at[1] + r <= y1 && round.every((p) => inWorld(m.frame, p));
        round = whole ? round : cutIn(round);
        // (its cell is just in sight, not the dot)
        if (round.length < 3) {
            continue;
        }
        hit(out, input, c, out.prims.length, { n, more: [out.prims.length + 1] });
        out.prims.push(cell);
        out.prims.push(bare(whole ? circle(c.at[0], c.at[1], r, fill, 1) : poly(round, fill, 1)));
    }
}

/** The look of what is drawn over a land of the reader's own colour ("": none), when it is dark in a light report or light in a dark one: inks that read on it, scales that start from it. */
function overLand(k: Look, land: string): Look {
    const night = land !== "" && contrast("#FFFFFF", land) >= contrast("#000000", land);
    if (land === "" || night === k.night) {
        return k;
    }
    const label = night ? "#F0EFEC" : "#1F1E1C";
    return Object.assign({}, k, { night, surface: land, label, text: mix(label, land, 0.2) });
}

/** The colour of the land unless it is set, a shade paler under a density. */
export function landColor(k: Look, dense: boolean): string {
    return mix(k.surface, k.text, k.night ? 0.14 : dense ? 0.11 : 0.13);
}

/** Lays out `{rows: [[location, latitude, longitude, destination, legend, value]], names, meanings, options, view, lang}` in a `w`×`h` visual, over the outlines `d`: the layer a map is drawn from, those the visual carries unless others are given. */
export function layoutMap(input: any, w: number, h: number, d: MapData = data()): Out {
    const o = optionsOf(input);
    let k = lookOfInput(input);
    const lang = langOf(input);
    const rows = rowsOf(input, MAX_ROWS);
    const cuts: Cut[] = [];
    const out: Out = { prims: [], hits: [], cuts };
    if (rows.length === 0) {
        nothing(cuts, false);
        return out;
    }
    let style = optEnum(o, "mapStyle", STYLES, "light");
    // a style without the field it is about: bubbles, and the reader is told
    if (style === "flows" && !named(input, DESTINATION)) {
        cut(cuts, "Flows need a field in Destination", 1);
        style = "light";
    } else if (style === "areas" && named(input, LATITUDE) && named(input, LONGITUDE)) {
        cut(cuts, "Colored areas need a field in Location alone", 1);
        style = "light";
    }
    const sized = named(input, VALUE);
    const doubts: Doubts = { several: new Set(), numbers: new Set(), missing: new Set(), guessed: new Set() };
    const own = ownOf(o.outlines);
    const from = spots(input, own, rows, doubts);
    const to = style === "flows" ? placed(input, own, rows, DESTINATION, doubts) : [];
    // the legend's groups
    const grouped = named(input, LEGEND) && (style === "light" || style === "flows");
    const labels = grouped ? rows.map((r) => cellLabel(input, LEGEND, r[LEGEND])) : [];
    const { at: groupOf, more } = placesOf(labels, MAX_GROUPS);
    const groups: string[] = [];
    groupOf.forEach((i, name) => {
        groups[i] = groups[i] || name;
    });
    if (more > 0) {
        groups[groups.length - 1] = word(lang, "Other");
    }
    if (grouped) {
        k = ledBy(k, groups);
    }
    // the marks: the rows of one place (and destination, and group) together
    let marks: Mark[] = [];
    const ix = new Map<string, number>();
    const key = (p: Place | null | undefined) => (p ? p.k + ":" + p.i : "");
    for (let i = 0; i < rows.length; i++) {
        const [s, t] = [from[i], to[i]];
        if (!s || (style === "flows" && !t)) {
            continue;
        }
        const group = grouped ? (groupOf.get(labels[i]) as number) : 0;
        const id = [key(s.place), s.at[0], s.at[1], key(t && t.place), group].join("/");
        let n = style === "density" ? undefined : ix.get(id);
        if (n === undefined) {
            n = marks.length;
            ix.set(id, n);
            marks.push({
                rows: [],
                value: 0,
                at: s.at,
                place: s.place,
                to: t ? [t.at[0] - Math.floor(t.at[0] - s.at[0] + 0.5), t.at[1]] : s.at,
                geo: s.geo,
                geoTo: t ? t.geo : s.geo,
                group,
                name: named(input, LOCATION) ? cellLabel(input, LOCATION, rows[i][LOCATION]) : "",
                dest: t ? cellLabel(input, DESTINATION, rows[i][DESTINATION]) : "",
                lit: false,
            });
        }
        const m = marks[n];
        m.rows.push(i);
        m.value += cellNum(rows[i][VALUE]) || 0;
        m.lit = m.lit || hlNum(input, i) !== null;
    }
    if (style === "light" || style === "flows") {
        const all = marks.length;
        marks = marks.filter((m) => m.value >= 0);
        cut(cuts, "Negative values not drawn: {0}", all - marks.length);
        if (marks.length === 0 && all > 0) {
            nothing(cuts, true);
            return out;
        }
        const most = style === "flows" ? MAX_FLOWS : MAX_BUBBLES;
        if (marks.length > most) {
            cut(cuts, style === "flows" ? "Smallest flows not drawn: {0}" : "Smallest bubbles not drawn: {0}", marks.length - most);
            const kept = new Set(largest(marks).slice(0, most));
            marks = marks.filter((_, i) => kept.has(i));
        }
    }
    const added = style === "density" && sized && optEnum(o, "densityBy", ["sum", "count"], "sum") === "sum" && marks.length > 1;
    sums(cuts, input, added || marks.some((m) => m.rows.length > 1));
    namedCut(cuts, "Several places of this name, add the country: {0}", Array.from(doubts.several));
    namedCut(cuts, "Numbers alone, add the country: {0}", Array.from(doubts.numbers));
    namedCut(cuts, "Places not found: {0}", Array.from(doubts.missing));
    namedCut(cuts, "Places to check: {0}", Array.from(doubts.guessed));
    const boxes = marks.map((m) => {
        if (style !== "flows") {
            return boundsOf(d, own, m);
        }
        const top = (m.at[1] + m.to[1]) / 2 - ((m.to[0] - m.at[0]) * BEND) / 2;
        return [Math.min(m.at[0], m.to[0]), Math.min(m.at[1], m.to[1], top), Math.max(m.at[0], m.to[0]), Math.max(m.at[1], m.to[1], top)];
    });
    const turned = turnedOf(o, style);
    // the ways of the flows on a plan of their own are longer than what is between their ends
    const lines = turned !== null && style === "flows" ? marks.map((m) => wayOf(m, turned.plan)) : [];
    const narrowest = own === null ? LEAST_DEGREES : LEAST_OWN;
    const framed = (x: number, y: number, w: number, h: number) => (turned === null ? frame(input, boxes, x, y, w, h, pad, narrowest) : turnedFrame(input, turned, boxes, lines, x, y, w, h, pad, narrowest));
    const most = marks.reduce((a, m) => Math.max(a, m.value), 0);
    const low = Math.min(w, h);
    const radius = (optNum(o, "bubbleSize", 10, 400, 100) / 100) * clamp(low * 0.07, 5, 34);
    const pad = style === "light" && sized ? Math.min(radius + 10, low * 0.18) : style === "areas" ? Math.min(10, low * 0.1) : Math.min(22, low * 0.12);
    pushCard(out.prims, k, w, h);
    const over = overLand(k, optColor(o, "landColor", ""));
    const color = optColor(o, "markColor", colorOf(k, 0));
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 24, k.value), over.label);
    const tg = textIn(input, "legend", k.name, k.label);
    // (a number of places is no amount)
    const places = !sized || (style === "density" && optEnum(o, "densityBy", ["sum", "count"], "sum") === "count");
    const unit = new FormatUnit(places ? "" : formatIn(input, VALUE), lang);
    const write = (v: number, most: number) => unit.label(tl, v, most, unit.short(v));
    const place = legendPlace(input, "Top", w, h);
    const dense = style === "density";
    // the density, over the map as it is with its legend in a row
    const look = optEnum(o, "densityLook", LOOKS, "tiles");
    const count = !sized || optEnum(o, "densityBy", ["sum", "count"], "sum") === "count";
    const size = Math.max(optNum(o, "hexSize", 3, 60, cellSize(look, w, h)), leastSize(w, h));
    const reach = optNum(o, "haloReach", 4, 200, reachOf(w, h));
    let measured: Dense | null = null;
    let scale: Scale | null = null;
    if (dense) {
        const row = shownOr(tg, true) && (place === "Top" || place === "Bottom") ? legendRow(k, tg) : 0;
        measured = denseOver(d, framed(0, place === "Bottom" ? 0 : row, w, Math.max(h - row, 1)), marks, look, size, reach, count);
        const values = measured.cells.map((m) => m.value);
        const own = ["densityLow", "densityMiddle", "densityHigh"].map((x) => optColor(o, x, ""));
        // (colours of one's own are asked for by setting one)
        const ramp = optEnum(o, "densityRamp", RAMPS, own.some((c) => c !== "") ? "custom" : "theme");
        const asked = { look, ramp, steps: optNum(o, "densitySteps", 0, MOST_STEPS, 0), color, own };
        scale = new Scale(over, asked, values, measured.halo ? measured.halo.field.most : values.reduce((a, v) => Math.max(a, v), 0));
    }
    // the steps of colour of the areas and of the density
    const values = style === "areas" && sized ? marks.map((m) => m.value) : [];
    const steps = scale ? scale.steps || [] : boundsOfSteps(values);
    const greatest = scale ? scale.greatest() : values.reduce((a, v) => Math.max(a, Math.abs(v)), 0);
    const told = scale && scale.steps === null ? scale.told(count) : [];
    const shades = scale ? [0].concat(steps).map((_, i) => (scale as Scale).step(i)) : ramp(over, color, steps.length + 1);
    // the legend: the groups' colours, or the steps'
    let names = groups;
    const byName = namedInks(k);
    let colors = groups.map((g, i) => (more > 0 && i + 1 === groups.length ? otherInk(k) : byName(g, colorOf(k, i))));
    if (!grouped) {
        names = stepNames(steps, false, (v) => write(v, greatest));
        if (names.reduce((a, n) => a + est(n, tg.set.size) + 28, 2 * PAD) > w) {
            names = stepNames(steps, true, (v) => write(v, greatest));
        }
        colors = shades;
        if (scale && told.length > 0) {
            // (a continuous scale: some values, each in its colour)
            names = told.map((x) => write(x[0], greatest));
            colors = told.map((x) => (scale as Scale).at(x[1]));
        }
    }
    const title = legendTitle(input, grouped ? LEGEND : VALUE);
    let [ax, ay, aw, ah] = [0, 0, w, h];
    if (shownOr(tg, true) && place !== "" && names.length > 0) {
        const kind: Ink["kind"] = grouped ? "shape" : style === "density" ? "size" : "hatch";
        const inks = names.map((_, i) => (grouped ? i : style === "density" ? told[i] ? told[i][1] : i / Math.max(names.length, 2) : names.length - 1 - i));
        const shape = grouped ? "disc" : "bar";
        const side = legendAside(out, input, k, place, title, names, colors, w, h, tg, kind, 0, shape, inks);
        aw -= side;
        // (the map moves itself: the views of the reader count from its place)
        ax = out.moved ? out.moved.by : 0;
        out.moved = undefined;
        if (side === 0) {
            const row = legendRow(k, tg);
            legend(out, input, k, title, names, colors, PAD, place === "Bottom" ? legendFoot(k, tg, h) : PAD + 4, w - PAD, tg, kind, 0, shape, inks);
            ah -= row;
            ay = place === "Bottom" ? 0 : row;
        }
    }
    if (!grouped) {
        // the legend's steps are drawn as the marks they name
        for (const p of out.prims) {
            if (markOf(p) === "swatch" && p.t === "rect") {
                marked(p, dense ? "dot" : "step");
                if (dense) {
                    owned(p);
                }
            }
        }
    }
    if (k.id) {
        out.rows = (l) => l.map((r) => rowOfMarks(out, r));
    }
    if (aw < 24 || ah < 24) {
        return out;
    }
    const f = framed(ax, ay, aw, ah);
    const fromPrim = out.prims.length;
    // the sea and the land
    const sea = optColor(o, "seaColor", "");
    const rim = rimOf(f);
    const edgeOfWorld = f.turned === PLANS[0] ? [] : rim;
    if (edgeOfWorld.length > 0) {
        const ring = cutRing(edgeOfWorld, cutBox(f));
        if (sea !== "" && ring.length > 2) {
            out.prims.push(inked(poly(ring, sea, 1), "empty"));
        }
    } else if (sea !== "") {
        const p = rect(ax, ay, aw, ah, sea, 1);
        p.role = "plot";
        out.prims.push(p);
    }
    const under = sea === "" ? k.surface : sea;
    const ground = optColor(o, "landColor", landColor(k, dense));
    const border = optColor(o, "borderColor", under);
    const words = new Words([ax + 2, ay + 2, ax + aw - 2, ay + ah - 2], tl, mix(over.surface, ground, 0.5), over);
    const namedOn = shownOr(tl, optBool(o, "showLabels", true));
    const valued = sized && optBool(o, "showValues", true);
    const mostLabels = Math.floor(optNum(o, "labelCount", 0, 200, Math.min(2 + Math.floor((aw * ah) / 16000), 16)));
    // the buttons keep their corner free of words
    const buttons = optBool(o, "zoomButtons", true) && !optBool(o, "still", false) && aw >= 150 && ah >= 110;
    const bx = ax + aw - BUTTON - 6;
    const by = ay + ah - 3 * BUTTON - 10;
    if (buttons) {
        words.taken.push([bx - 2, by - 2, ax + aw, ay + ah]);
    }
    // the areas by their place, in the land they colour
    const ofPlace = new Map<string, number>();
    if (style === "areas") {
        marks.forEach((m, i) => {
            if (m.place !== null) {
                ofPlace.set(key(m.place), i);
            }
        });
    }
    const shade = (m: Mark) => shades[stepOf(steps, m.value)];
    const areas: number[][] = marks.map(() => []);
    const painted = (id: string, ring: Pt[], raw: Pt[], width: number) => {
        const i = ofPlace.get(id);
        const fill = i === undefined ? ground : shade(marks[i]);
        const done = f.turned === null ? land(out.prims, f, ring, fill, border, width) : landOn(out.prims, f, f.turned, raw, fill, border, width);
        if (i !== undefined) {
            for (const p of done) {
                marked(inked(out.prims[p], "hatch", steps.length - stepOf(steps, marks[i].value)), "step");
                areas[i].push(p);
            }
        }
    };
    // a continent fills its countries
    const continent = (n: number) => d.continents.findIndex((c, i) => ofPlace.has(CONTINENT + ":" + i) && c.of.indexOf(d.nations[n].own) >= 0);
    const near = (f.w / f.s) * 360 < NEAR;
    const halo = dense && look === "halo";
    const fromLand = out.prims.length;
    // (the tiles are the land themselves)
    (dense && look === "tiles" ? [] : near ? d.near : d.world).forEach(([n, ring], i) => {
        const id = COUNTRY + ":" + n;
        painted(ofPlace.has(id) ? id : CONTINENT + ":" + continent(n), ring, (near ? d.nearRaw : d.worldRaw)[i], halo ? 0.45 : 0.7);
    });
    // (the borders are seen through the halo)
    const drawn = halo ? out.prims.splice(fromLand) : [];
    for (const p of drawn) {
        if (p.t !== "path") {
            out.prims.push(p);
        }
    }
    // the countries whose regions are coloured: all their regions of that level
    const levels: number[][] = [];
    for (const m of marks) {
        if (style === "areas" && m.place !== null && m.place.k === REGION) {
            const r = d.regions[m.place.i];
            if (!levels.some((l) => l[0] === r.nation && l[1] === r.level)) {
                levels.push([r.nation, r.level]);
            }
        }
    }
    levels.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    levels.forEach(([nation, level], at) => {
        // regions within others already drawn: those of the data alone
        const over = at > 0 && levels[at - 1][0] === nation;
        const list: { turn: number; i: number; ring: Pt[]; raw: Pt[] }[] = [];
        d.regions.forEach((r, i) => {
            if (r.nation === nation && r.level === level && (!over || ofPlace.has(REGION + ":" + i))) {
                for (const b of r.rings) {
                    const ring = ringOf(d.arcs, b);
                    list.push({ turn: Math.abs(turnOf(ring)), i, ring, raw: f.turned === null ? [] : ringOf(d.arcsRaw, b) });
                }
            }
        });
        list.sort((a, b) => b.turn - a.turn || a.i - b.i);
        for (const l of list) {
            painted(REGION + ":" + l.i, l.ring, l.raw, 0.5);
        }
    });
    // the outlines of one's own, those with data in their colour (a density covers the land)
    for (const r of own === null || dense ? [] : own.rings) {
        painted(OWN + ":" + r.area, r.square, r.raw, 0.5);
    }
    // the frame of a round world, over the lands that touch it
    if (edgeOfWorld.length > 0) {
        strokeIn(out.prims, edgeOfWorld.map((p): [Pt, boolean] => [p, false]), cutBox(f), mix(k.surface, k.text, 0.3), 1);
    }
    if (f.turned === GLOBE) {
        const away = (p: Pt, geo: Pt) => isNaN(spotOf(f, p, geo)[0]);
        const hidden = marks.filter((m, i) => away(m.at, m.geo) && (style !== "flows" || away(m.to, m.geoTo)) && areas[i].length === 0);
        if (hidden.length > 0) {
            // (names at the end of the line are cut first)
            cuts.unshift({ key: "On the far side of the globe: {0}", counts: [hidden.length] });
        }
    }
    const labelValue = (m: Mark) => (valued ? write(m.value, most) : "");
    if (style === "flows") {
        flows(out, input, over, marks, f, colors, grouped, words, namedOn, mostLabels);
    } else if (style === "areas") {
        for (const i of largest(marks)) {
            const m = marks[i];
            const p = spotOf(f, m.at, m.geo);
            const fill = shade(m);
            const l = areas[i];
            if (l.length > 0) {
                hit(out, input, m, l[0], { more: l.slice(1) });
                // the name inside, where the area holds it
                let widest: Pt[] = [];
                for (const q of l) {
                    if (out.prims[q].points.length >= widest.length) {
                        widest = out.prims[q].points;
                    }
                }
                const tries = ([] as [string, number[]][]).concat(...[labelValue(m), ""].map((v) => NUDGES.map((n): [string, number[]] => [v, n])));
                for (const [value, by] of namedOn ? tries : []) {
                    const t = words.lines(m.name, value);
                    const high = words.high(t.l);
                    const [x, y] = [p[0] + by[0], p[1] + by[1]];
                    const b = [x - t.wide / 2, y - high / 2, x + t.wide / 2, y + high / 2];
                    // (a name is not cut to fit)
                    if (t.l.length > 0 && widthUnits(t.l[0].s) === widthUnits(m.name) && insideRing(widest, b) && words.free(b)) {
                        words.taken.push(b);
                        words.write(out.prims, t.l, x, y, "middle", [onColor(k, fill, fill), onColor(k, fill, fill)], "");
                        break;
                    }
                }
            } else if (holds(f, p)) {
                // a town, or a place too small to be seen: a point of its colour
                hit(out, input, m, out.prims.length, {});
                const c = circle(p[0], p[1], 5, fill, 1);
                edge(c, under, 1);
                out.prims.push(marked(inked(c, "hatch", steps.length - stepOf(steps, m.value)), "dot"));
            }
        }
    } else if (style === "density") {
        const same = measured !== null && (Object.keys(f) as (keyof Frame)[]).every((x) => f[x] === (measured as Dense).frame[x]);
        const m = same ? (measured as Dense) : denseOver(d, f, marks, look, size, reach, count);
        drawDense(out, input, m, look, scale as Scale, ground, drawn.filter((p) => p.t === "path"));
    } else {
        const order = largest(marks);
        const opacity = optNum(o, "bubbleOpacity", 0, 100, over.night ? 45 : 30) / 100;
        const size = (m: Mark) => (!sized || most <= 0 ? 5 : Math.max(radius * Math.sqrt(m.value / most), 2.5));
        const inView = order.map((i) => marks[i]).filter((m) => holds(f, spotOf(f, m.at, m.geo)));
        for (const m of inView) {
            const p = spotOf(f, m.at, m.geo);
            const c = grouped ? colors[m.group] : color;
            hit(out, input, m, out.prims.length, {});
            const b = circle(p[0], p[1], size(m), c, r2(opacity));
            edge(b, c, 1);
            marked(b, "area");
            out.prims.push(grouped ? inked(b, "shape", m.group) : b);
            out.prims.push(circle(p[0], p[1], 1.8, c, 1));
        }
        if (namedOn) {
            // the points of the largest stay in sight
            for (const m of inView.slice(0, 4 * mostLabels)) {
                const p = spotOf(f, m.at, m.geo);
                words.taken.push([p[0] - 2.5, p[1] - 2.5, p[0] + 2.5, p[1] + 2.5]);
                words.discs.push([p[0], p[1], size(m)]);
            }
            for (const m of inView.slice(0, mostLabels)) {
                words.beside(out.prims, spotOf(f, m.at, m.geo), size(m) + GAP, m.name, labelValue(m));
            }
        }
    }
    if (buttons) {
        drawButtons(out, over, bx, by, f.whole);
    }
    out.kept = [{ from: fromPrim, to: out.prims.length, cx: midOf(f)[0] }];
    out.view = {
        x: Math.floor(f.cx * UNIT + 0.5),
        y: Math.floor(f.cy * UNIT + 0.5),
        side: f.s,
        least: f.least,
        most: Math.max(MOST_SIDE, f.least),
        area: [r2(ax), r2(ay), r2(aw), r2(ah)],
        whole: f.whole,
    };
    if (f.turned !== null && f.turned !== PLANS[0]) {
        out.view.plan = f.turned;
    }
    return out;
}

/** Row `r` with what its marks have besides the first, for the one that stands out: a country's islands, a flow's curve and ends, a bubble's centre; and its value. */
function rowOfMarks(out: Out, r: Row): Row {
    const own = Object.assign({}, r, { prims: r.prims.slice(), with: [] as number[] });
    for (const i of r.prims) {
        // (the last hit of a primitive, as the renderer reads them)
        const h = out.hits.filter((x) => x.prim === i).slice(-1)[0];
        if (!h) {
            continue;
        }
        own.value = typeof h.value === "number" ? h.value : null;
        for (const j of (h.more || []) as number[]) {
            (markOf(out.prims[j]) === "step" ? own.prims : own.with).push(j);
        }
        if (markOf(out.prims[i]) === "area") {
            own.with.push(i + 1);
        }
    }
    return own;
}

/** Gives circle or rectangle `p` an edge. */
function edge(p: Prim, color: string, width: number): void {
    p.stroke = color;
    p.sw = width;
}

/** The curves from the origins to the destinations, a colour turning into the other along each. */
function flows(out: Out, input: any, k: Look, marks: Mark[], f: Frame, colors: string[], grouped: boolean, words: Words, namedOn: boolean, mostLabels: number): void {
    const o = optionsOf(input);
    const widest = optNum(o, "flowWidth", 1, 40, 7);
    const most = marks.reduce((a, m) => Math.max(a, m.value), 0);
    const ends = (m: Mark) => (grouped ? [mix(colors[m.group], k.surface, 0.55), colors[m.group]] : [optColor(o, "originColor", colorOf(k, 0)), optColor(o, "destinationColor", colorOf(k, 1))]);
    const rim = rimOf(f);
    // where a flow starts and ends on screen
    const place = (m: Mark): Pt[] => {
        const a = spotOf(f, m.at, m.geo);
        if (f.turned !== null) {
            return [a, spotOf(f, m.to, m.geoTo)];
        }
        return [a, [a[0] + (m.to[0] - m.at[0]) * f.s, a[1] + (m.to[1] - m.at[1]) * f.s]];
    };
    const order = largest(marks);
    // the smallest first: the largest are drawn over them
    for (const i of order.slice().reverse()) {
        const m = marks[i];
        const [a, b] = place(m);
        const wide = most > 0 ? Math.max((widest * m.value) / most, 1) : 1.5;
        const [c0, c1] = ends(m);
        const half = wide / 2 + 2.5;
        const first = out.prims.length;
        const box = cutBox(f);
        // what takes the pointer and the focus, a faint band along the whole curve, then the curve
        if (f.turned !== null) {
            const mid = midOf(f);
            const runs = poseOf(f, f.turned).line(wayOf(m, f.turned)).map((l) => l.map(([p, at]): Along => [[mid[0] + p[0], mid[1] + p[1]], at]));
            for (const run of runs) {
                const band = cutRing(cutTo(bandOf(run.map((p) => p[0]), half), rim, CLEAR), box);
                if (band.length > 2) {
                    out.prims.push(marked(poly(band, c1, 0.12), "plate"));
                }
            }
            if (out.prims.length === first) {
                continue;
            }
            for (const run of runs) {
                for (let n = 0; n + 1 < run.length; n++) {
                    const l = cutLine(run[n][0], run[n + 1][0], box);
                    if (l === null) {
                        continue;
                    }
                    const ink = mix(c0, c1, (run[n][1] + run[n + 1][1]) / 2);
                    // (a round end goes over the edge of the world: there, the piece is cut at it)
                    const [p, q] = l;
                    const long = Math.max(Math.sqrt((q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1])), 1e-9);
                    const [dx, dy] = [(q[0] - p[0]) / long, (q[1] - p[1]) / long];
                    const corners = (r: number): Pt[] => {
                        const [x, y] = [dx * r, dy * r];
                        return [[p[0] - x - y, p[1] - y + x], [p[0] - x + y, p[1] - y - x], [q[0] + x + y, q[1] + y - x], [q[0] + x - y, q[1] + y + x]];
                    };
                    if (corners(wide / 2 + CLEAR).every((e) => inWorld(f, e))) {
                        out.prims.push(pathP(l, ink, wide));
                        continue;
                    }
                    const cut = cutTo(corners(wide / 2), rim, CLEAR);
                    if (cut.length > 2) {
                        out.prims.push(poly(cut, ink, 1));
                    }
                }
            }
        } else {
            const pts = bent(a, b);
            const band = cutRing(bandOf(pts, half), box);
            if (band.length < 3) {
                continue;
            }
            out.prims.push(marked(poly(band, c1, 0.12), "plate"));
            for (let n = 0; n < PIECES; n++) {
                if (holds(f, pts[n]) && holds(f, pts[n + 1])) {
                    out.prims.push(pathP([pts[n], pts[n + 1]], mix(c0, c1, (n + 0.5) / PIECES), wide));
                }
            }
        }
        [a, b].forEach((p, n) => {
            if (holds(f, p)) {
                const dot = circle(p[0], p[1], 3, n === 0 ? c0 : c1, 1);
                edge(dot, k.surface, 1);
                out.prims.push(dot);
            }
        });
        const more: number[] = [];
        for (let n = first + 1; n < out.prims.length; n++) {
            more.push(n);
        }
        hit(out, input, m, first, { more });
    }
    const said = new Set<string>();
    for (const i of namedOn ? order : []) {
        const m = marks[i];
        place(m).forEach((p, n) => {
            const name = n === 0 ? m.name : m.dest;
            if (said.size < mostLabels && holds(f, p) && name !== "" && !said.has(name)) {
                said.add(name);
                words.beside(out.prims, p, 6, name, "");
            }
        });
    }
}

/** The buttons over a map: nearer, farther, and back to the whole once it was moved. */
function drawButtons(out: Out, k: Look, x: number, top: number, whole: boolean): void {
    const c = BUTTON / 2;
    ["whole", "in", "out"].forEach((act, i) => {
        if (act === "whole" && whole) {
            return;
        }
        const y = top + i * (BUTTON + 2);
        out.hits.push({ row: -1, prim: out.prims.length, act });
        const b = rect(x, y, BUTTON, BUTTON, k.surface, 0.92);
        if (k.rounded) {
            b.rx = 4;
        }
        edge(b, mix(k.text, k.surface, 0.4), 1);
        out.prims.push(inked(b, "empty"));
        const [mx, my] = [x + c, y + c];
        const stroke = (x1: number, y1: number, x2: number, y2: number) => out.prims.push(line(mx + x1, my + y1, mx + x2, my + y2, k.label, 1.5));
        if (act === "whole") {
            // the four corners of a frame
            for (const [sx, sy] of [[-1, -1], [1, -1], [1, 1], [-1, 1]]) {
                stroke(sx * 5, sy * 5, sx * 1.5, sy * 5);
                stroke(sx * 5, sy * 5, sx * 5, sy * 1.5);
            }
            return;
        }
        stroke(-5, 0, 5, 0);
        if (act === "in") {
            stroke(0, -5, 0, 5);
        }
    });
}
