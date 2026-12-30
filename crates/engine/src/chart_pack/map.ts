// BIcraft Map (docs/formats/chart-pack.md "Map"): one map in four styles: bubbles on a pale land,
// flows from an origin to a destination, areas coloured in steps, and the density of many points in
// hexagons, over the outlines the visual carries (./map_places): nothing is asked of a network. The
// TypeScript twin of crates/render/src/chart_pack/map.rs.
"use strict";

import { Hit, Out, PAD, Prim, cellLabel, cellNum, cellText, circle, compact, dressed, est, fit, highlighted, hlNum, langOf, legend, legendAside, legendFoot, legendPlace, legendRow, legendTitle, line, lookOfInput, named, optBool, optColor, optEnum, optNum, optionsOf, otherInk, placesOf, poly, r2, rect, rowsOf, shownOr, textIn, unitText } from "./kit";
import { ALONE, Area, Beside, CONTINENT, COUNTRY, MapData, Meaning, Place, Pt, REGION, allCountries, at, besideOf, data, meaningOf, placeAll, pointOf, ringOf, turnOf, world } from "./map_places";
import { Ink, inked } from "./runtime/contrast";
import { Cut, MAX_ROWS, cut, namedCut, nothing } from "./runtime/cuts";
import { word } from "./runtime/strings";
import { Look, color as colorOf, ledBy, mix, onColor, pushCard, textW, widthUnits } from "./runtime/style";
import { TextOpts } from "./spec";

export const MAX_BUBBLES = 2000;
export const MAX_FLOWS = 500;
export const MAX_GROUPS = 12;
export const STYLES = ["light", "flows", "areas", "density"];
const STEPS = 5;
const NEAR = 70;
const LEAST_DEGREES = 8;
const MOST_SIDE = 400000;
const LANDS = [0.14, 0.695];
const SAME = 0.75;
/** The unit of a view's centre: a ten-millionth of the world. */
export const UNIT = 1e7;
const BEND = 0.2;
const PIECES = 14;
const BUTTON = 22;
const SQRT3 = 1.7320508075688772;

const LOCATION = 0;
const LATITUDE = 1;
const LONGITUDE = 2;
const DESTINATION = 3;
const LEGEND = 4;
const VALUE = 5;

/** A finished map's view: its centre in the world's square (ten-millionths), the world's side in pixels, the least and the most it can be, the map's place in the visual, and whether it is the view the map opens on. */
export interface View {
    x: number;
    y: number;
    side: number;
    least: number;
    most: number;
    area: number[];
    whole: boolean;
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
}

interface Mark {
    rows: number[];
    value: number;
    at: Pt;
    place: Place | null;
    to: Pt;
    group: number;
    name: string;
    dest: string;
    lit: boolean;
}

interface Spot {
    at: Pt;
    place: Place | null;
}

/** The locations that are on no place, and those that could be another, each once. */
interface Doubts {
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

function holds(f: Frame, p: Pt): boolean {
    return p[0] >= f.x && p[0] <= f.x + f.w && p[1] >= f.y && p[1] <= f.y + f.h;
}

/** The box the land is cut at. */
function cutBox(f: Frame): number[] {
    const half = f.s / 2;
    const m = midOf(f);
    return [Math.max(f.x - 2, m[0] - half), f.y - 2, Math.min(f.x + f.w + 2, m[0] + half), f.y + f.h + 2];
}

function meaning(input: any, k: number): Meaning {
    return meaningOf(input && Array.isArray(input.meanings) ? input.meanings[k] : "");
}

/** The place of each row's column `k`, by name or code. */
function placed(input: any, rows: any[][], k: number, doubts: Doubts): (Spot | null)[] {
    const texts = rows.map((r) => cellText(r[k]));
    const legends = rows.map((r) => cellText(r[LEGEND]));
    const m = k === LOCATION && named(input, LEGEND) ? meaning(input, LEGEND) : "city";
    const says = m === "continent" || m === "country" || m === "region" || (m === "any" && allCountries(legends));
    const read = new Map<string, Beside>();
    const beside = legends.map((l) => {
        if (!says) {
            return ALONE;
        }
        let by = read.get(l);
        if (by === undefined) {
            by = besideOf(l, m);
            read.set(l, by);
        }
        return by;
    });
    return placeAll(texts, beside, meaning(input, k)).map((a, i) => {
        const place = a ? a.place : null;
        if (place === null || (a && a.guessed)) {
            (place === null ? doubts.missing : doubts.guessed).add(cellLabel(input, k, rows[i][k]));
        }
        return place === null ? null : { at: at(pointOf(place)), place };
    });
}

/** The place of each row: its latitude and longitude, else what its location names. */
function spots(input: any, rows: any[][], doubts: Doubts): (Spot | null)[] {
    if (!(named(input, LATITUDE) && named(input, LONGITUDE))) {
        return placed(input, rows, LOCATION, doubts);
    }
    return rows.map((r) => {
        const lat = cellNum(r[LATITUDE]);
        const lon = cellNum(r[LONGITUDE]);
        if (lat === null || lon === null || Math.abs(lat) > 90 || Math.abs(lon) > 180) {
            doubts.missing.add(named(input, LOCATION) ? cellLabel(input, LOCATION, r[LOCATION]) : `${cellLabel(input, LATITUDE, r[LATITUDE])}, ${cellLabel(input, LONGITUDE, r[LONGITUDE])}`);
            return null;
        }
        return { at: world(lon, lat), place: null };
    });
}

/** The bounds a place asks the view for, in the world's square. */
function boundsOf(d: MapData, m: Mark): number[] {
    const p = m.place;
    const area: Area | null = p === null ? null : p.k === COUNTRY ? d.nations[p.i] : p.k === REGION ? d.regions[p.i] : null;
    const main = p !== null && p.k === CONTINENT ? d.continents[p.i].view : area ? area.main : null;
    if (main === null) {
        return [m.at[0], m.at[1], m.at[0], m.at[1]];
    }
    const [x0, y1] = at([main[0], main[1]]);
    const [x1, y0] = at([main[2], main[3]]);
    return [x0, y0, x1, y1];
}

/** The shortest stretch of the world's turn that holds every box: its start and its length. */
function stretch(boxes: number[][]): number[] {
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
    return long > 0.8 && !over ? [0, 1] : [gap[1], long];
}

/** The view of a map at (`x`, `y`), `w`×`h`: the reader's (the input's `view`), else the one that fits `boxes` with `pad` pixels around. */
function frame(input: any, boxes: number[][], x: number, y: number, w: number, h: number, pad: number): Frame {
    const least = Math.floor(Math.max(Math.min(w, h / (LANDS[1] - LANDS[0])), 1));
    const given: number[] = input && Array.isArray(input.view) ? input.view.filter((v: any) => cellNum(v) !== null) : [];
    let cx: number;
    let cy: number;
    let s: number;
    const whole = given.length !== 3;
    if (!whole) {
        [cx, cy, s] = [given[0] / UNIT, given[1] / UNIT, given[2]];
    } else {
        const [x0, long] = stretch(boxes);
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
        s = Math.min((w - 2 * pad) / Math.max(long, 1e-9), (h - 2 * pad) / Math.max(y1 - y0, 1e-9), w / (LEAST_DEGREES / 360));
    }
    s = Math.floor(Math.min(Math.max(s, least), Math.max(MOST_SIDE, least)));
    const half = h / 2 / s;
    cy = half >= 0.5 ? 0.5 : Math.min(Math.max(cy, half), 1 - half);
    const unit = (v: number) => Math.floor(v * UNIT + 0.5) / UNIT;
    return { x, y, w, h, cx: unit(cx - Math.floor(cx)), cy: unit(cy), s, least, whole };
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
            const q = [sx(p[0]), sy(p[1])];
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
        const edges = [sx(-turn), sx(1 - turn), sx(0), sx(1), c[0], c[2]];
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

type Line = { s: string; weight: number };

/** The words over a map: none on another, none out of it. */
class Words {
    public readonly taken: number[][] = [];
    public readonly size: number;
    constructor(private readonly area: number[], private readonly tl: TextOpts, private readonly halo: string) {
        this.size = tl.set.size;
    }

    /** The words' lines, a name and a value, and their width. */
    public lines(name: string, value: string): { l: Line[]; wide: number } {
        const l = [{ s: fit(name, this.size, 150), weight: 600 }, { s: fit(value, this.size, 150), weight: 400 }].filter((x) => x.s !== "");
        return { l, wide: l.reduce((a, x) => Math.max(a, est(x.s, this.size)), 0) };
    }

    public free(b: number[]): boolean {
        const a = this.area;
        return b[0] >= a[0] && b[1] >= a[1] && b[2] <= a[2] && b[3] <= a[3] && !this.taken.some((t) => meet(t, b));
    }

    /** Writes the words beside the point `p`, `gap` pixels away, on the first side that is free. */
    public beside(out: Prim[], p: Pt, gap: number, name: string, value: string): void {
        const { l, wide } = this.lines(name, value);
        const high = l.length * this.size * 1.2;
        if (l.length === 0) {
            return;
        }
        const sides: [string, number, number][] = [["start", p[0] + gap, p[1]], ["end", p[0] - gap, p[1]], ["middle", p[0], p[1] - gap - high / 2], ["middle", p[0], p[1] + gap + high / 2]];
        for (const [anchor, x, y] of sides) {
            const left = anchor === "start" ? x : anchor === "end" ? x - wide : x - wide / 2;
            const b = [left - 1, y - high / 2, left + wide + 1, y + high / 2];
            if (this.free(b)) {
                this.write(out, l, x, y, anchor, this.tl.set.color, this.halo);
                this.taken.push(b);
                return;
            }
        }
    }

    public write(out: Prim[], l: Line[], x: number, y: number, anchor: string, ink: string, halo: string): void {
        l.forEach((t, i) => {
            const p = dressed(textW(x, y + (i - (l.length - 1) / 2) * this.size * 1.2, t.s, this.size, ink, anchor, 0, t.weight), this.tl);
            if (halo !== "") {
                p.halo = halo;
            }
            out.push(p);
        });
    }
}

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

/** The points of density in hexagons of radius `r`. */
function hexagons(marks: Mark[], f: Frame, r: number, count: boolean): Mark[] {
    const out: Mark[] = [];
    const ix = new Map<string, number>();
    const m = midOf(f);
    const origin = [f.cx * f.s, f.cy * f.s];
    for (const p of marks) {
        const q = toScreen(f, p.at);
        if (!holds(f, q)) {
            continue;
        }
        const [a, b] = hexagon(q[0] - m[0] + origin[0], q[1] - m[1] + origin[1], r);
        const key = a + "/" + b;
        let i = ix.get(key);
        if (i === undefined) {
            i = out.length;
            ix.set(key, i);
            out.push(Object.assign({}, p, { rows: [], value: 0, lit: false, at: [SQRT3 * r * (a + b / 2) - origin[0] + m[0], 1.5 * r * b - origin[1] + m[1]] }));
        }
        const h = out[i];
        for (const row of p.rows) {
            h.rows.push(row);
        }
        h.value += count ? p.rows.length : p.value;
        h.lit = h.lit || p.lit;
    }
    return out;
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
    const doubts: Doubts = { missing: new Set(), guessed: new Set() };
    const from = spots(input, rows, doubts);
    const to = style === "flows" ? placed(input, rows, DESTINATION, doubts) : [];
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
    namedCut(cuts, "Places not found: {0}", Array.from(doubts.missing));
    namedCut(cuts, "Places to check: {0}", Array.from(doubts.guessed));
    const boxes = marks.map((m) => {
        if (style !== "flows") {
            return boundsOf(d, m);
        }
        const top = (m.at[1] + m.to[1]) / 2 - ((m.to[0] - m.at[0]) * BEND) / 2;
        return [Math.min(m.at[0], m.to[0]), Math.min(m.at[1], m.to[1], top), Math.max(m.at[0], m.to[0]), Math.max(m.at[1], m.to[1], top)];
    });
    const most = marks.reduce((a, m) => Math.max(a, m.value), 0);
    const low = Math.min(w, h);
    const radius = (optNum(o, "bubbleSize", 10, 400, 100) / 100) * clamp(low * 0.07, 5, 34);
    const pad = style === "light" && sized ? Math.min(radius + 10, low * 0.18) : style === "areas" ? Math.min(10, low * 0.1) : Math.min(22, low * 0.12);
    pushCard(out.prims, k, w, h);
    const color = optColor(o, "markColor", colorOf(k, 0));
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 24, k.value), k.label);
    const tg = textIn(input, "legend", k.name, k.label);
    const write = (v: number, most: number) => unitText(tl, v, most, lang, compact(v, null, lang));
    // the steps of colour of the areas and of the density
    const hex = optNum(o, "hexSize", 4, 60, 12);
    const count = !sized || optEnum(o, "densityBy", ["sum", "count"], "sum") === "count";
    let values: number[] = [];
    if (style === "areas" && sized) {
        values = marks.map((m) => m.value);
    } else if (style === "density") {
        values = hexagons(marks, frame(input, boxes, 0, 0, w, h, pad), hex, count).map((m) => m.value);
    }
    const steps = boundsOfSteps(values);
    const greatest = values.reduce((a, v) => Math.max(a, Math.abs(v)), 0);
    const shades = ramp(k, color, steps.length + 1);
    // the legend: the groups' colours, or the steps'
    let names = groups;
    let colors = groups.map((_, i) => (more > 0 && i + 1 === groups.length ? otherInk(k) : colorOf(k, i)));
    if (!grouped) {
        names = stepNames(steps, false, (v) => write(v, greatest));
        if (names.reduce((a, n) => a + est(n, tg.set.size) + 28, 2 * PAD) > w) {
            names = stepNames(steps, true, (v) => write(v, greatest));
        }
        colors = shades;
    }
    const place = legendPlace(input, "Top", w, h);
    const title = legendTitle(input, grouped ? LEGEND : VALUE);
    let [ax, ay, aw, ah] = [0, 0, w, h];
    if (shownOr(tg, true) && place !== "" && names.length > 0) {
        const kind: Ink["kind"] = grouped ? "shape" : style === "density" ? "size" : "hatch";
        const inks = names.map((_, i) => (grouped ? i : style === "density" ? (i + 1) / names.length : names.length - 1 - i));
        const shape = grouped ? "disc" : "bar";
        const side = legendAside(out, k, place, title, names, colors, w, h, tg, kind, 0, shape, inks);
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
    if (aw < 24 || ah < 24) {
        return out;
    }
    const f = frame(input, boxes, ax, ay, aw, ah, pad);
    const fromPrim = out.prims.length;
    // the sea and the land
    const sea = optColor(o, "seaColor", "");
    if (sea !== "") {
        const p = rect(ax, ay, aw, ah, sea, 1);
        p.role = "plot";
        out.prims.push(p);
    }
    const under = sea === "" ? k.surface : sea;
    const ground = optColor(o, "landColor", mix(k.surface, k.text, k.night ? 0.14 : 0.13));
    const border = optColor(o, "borderColor", under);
    const words = new Words([ax + 2, ay + 2, ax + aw - 2, ay + ah - 2], tl, mix(k.surface, ground, 0.5));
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
    const painted = (id: string, ring: Pt[], width: number) => {
        const i = ofPlace.get(id);
        const done = land(out.prims, f, ring, i === undefined ? ground : shade(marks[i]), border, width);
        if (i !== undefined) {
            for (const p of done) {
                inked(out.prims[p], "hatch", steps.length - stepOf(steps, marks[i].value));
                areas[i].push(p);
            }
        }
    };
    // a continent fills its countries
    const continent = (n: number) => d.continents.findIndex((c, i) => ofPlace.has(CONTINENT + ":" + i) && c.of.indexOf(d.nations[n].own) >= 0);
    for (const [n, ring] of (f.w / f.s) * 360 < NEAR ? d.near : d.world) {
        const id = COUNTRY + ":" + n;
        painted(ofPlace.has(id) ? id : CONTINENT + ":" + continent(n), ring, 0.7);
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
        const list: { turn: number; i: number; ring: Pt[] }[] = [];
        d.regions.forEach((r, i) => {
            if (r.nation === nation && r.level === level && (!over || ofPlace.has(REGION + ":" + i))) {
                for (const b of r.rings) {
                    const ring = ringOf(d.arcs, b);
                    list.push({ turn: Math.abs(turnOf(ring)), i, ring });
                }
            }
        });
        list.sort((a, b) => b.turn - a.turn || a.i - b.i);
        for (const l of list) {
            painted(REGION + ":" + l.i, l.ring, 0.5);
        }
    });
    const labelValue = (m: Mark) => (valued ? write(m.value, most) : "");
    if (style === "flows") {
        flows(out, input, k, marks, f, colors, grouped, words, namedOn, mostLabels);
    } else if (style === "areas") {
        for (const i of largest(marks)) {
            const m = marks[i];
            const p = toScreen(f, m.at);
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
                    const high = t.l.length * words.size * 1.2;
                    const [x, y] = [p[0] + by[0], p[1] + by[1]];
                    const b = [x - t.wide / 2, y - high / 2, x + t.wide / 2, y + high / 2];
                    // (a name is not cut to fit)
                    if (t.l.length > 0 && widthUnits(t.l[0].s) === widthUnits(m.name) && insideRing(widest, b) && words.free(b)) {
                        words.taken.push(b);
                        words.write(out.prims, t.l, x, y, "middle", onColor(k, fill, fill), "");
                        break;
                    }
                }
            } else if (holds(f, p)) {
                // a town, or a place too small to be seen: a point of its colour
                hit(out, input, m, out.prims.length, {});
                const c = circle(p[0], p[1], 5, fill, 1);
                edge(c, under, 1);
                out.prims.push(inked(c, "hatch", steps.length - stepOf(steps, m.value)));
            }
        }
    } else if (style === "density") {
        for (const m of hexagons(marks, f, hex, count)) {
            const step = stepOf(steps, m.value);
            const r = hex * 0.95;
            const pts = [[0, -1], [0.5, -0.5], [0.5, 0.5], [0, 1], [-0.5, 0.5], [-0.5, -0.5]].map((c) => [m.at[0] + c[0] * SQRT3 * r, m.at[1] + c[1] * r]);
            hit(out, input, m, out.prims.length, { n: m.rows.length });
            out.prims.push(inked(poly(pts, shades[step], 0.92), "size", (step + 1) / (steps.length + 1)));
        }
    } else {
        const order = largest(marks);
        const opacity = optNum(o, "bubbleOpacity", 0, 100, k.night ? 45 : 30) / 100;
        const size = (m: Mark) => (!sized || most <= 0 ? 5 : Math.max(radius * Math.sqrt(m.value / most), 2.5));
        const inView = order.map((i) => marks[i]).filter((m) => holds(f, toScreen(f, m.at)));
        for (const m of inView) {
            const p = toScreen(f, m.at);
            const c = grouped ? colors[m.group] : color;
            hit(out, input, m, out.prims.length, {});
            const b = circle(p[0], p[1], size(m), c, r2(opacity));
            edge(b, c, 1);
            out.prims.push(grouped ? inked(b, "shape", m.group) : b);
            out.prims.push(circle(p[0], p[1], 1.8, c, 1));
        }
        if (namedOn) {
            // the points of the largest stay in sight
            for (const m of inView.slice(0, 4 * mostLabels)) {
                const p = toScreen(f, m.at);
                words.taken.push([p[0] - 2.5, p[1] - 2.5, p[0] + 2.5, p[1] + 2.5]);
            }
            for (const m of inView.slice(0, mostLabels)) {
                words.beside(out.prims, toScreen(f, m.at), size(m) + 3, m.name, labelValue(m));
            }
        }
    }
    if (buttons) {
        drawButtons(out, k, bx, by, f.whole);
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
    return out;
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
    // where a flow starts and ends on screen
    const place = (m: Mark): Pt[] => {
        const a = toScreen(f, m.at);
        return [a, [a[0] + (m.to[0] - m.at[0]) * f.s, a[1] + (m.to[1] - m.at[1]) * f.s]];
    };
    const order = largest(marks);
    // the smallest first: the largest are drawn over them
    for (const i of order.slice().reverse()) {
        const m = marks[i];
        const [a, b] = place(m);
        const wide = most > 0 ? Math.max((widest * m.value) / most, 1) : 1.5;
        const [c0, c1] = ends(m);
        const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        const c = [(a[0] + b[0]) / 2 + dy * BEND, (a[1] + b[1]) / 2 - dx * BEND];
        const pts: Pt[] = [];
        for (let n = 0; n <= PIECES; n++) {
            const t = n / PIECES;
            const u = 1 - t;
            pts.push([u * u * a[0] + 2 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2 * u * t * c[1] + t * t * b[1]]);
        }
        // what takes the pointer and the focus: a faint band along the whole curve
        const half = wide / 2 + 2.5;
        let band: Pt[] = [];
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
        band = band.concat(back.reverse());
        const box = cutBox(f);
        for (const n of [0, 2, 1, 3]) {
            band = band.length > 0 ? cutSide(band, n % 2, box[n], n < 2) : band;
        }
        if (band.length < 3) {
            continue;
        }
        const first = out.prims.length;
        out.prims.push(poly(band, c1, 0.12));
        for (let n = 0; n < PIECES; n++) {
            if (holds(f, pts[n]) && holds(f, pts[n + 1])) {
                out.prims.push(pathP([pts[n], pts[n + 1]], mix(c0, c1, (n + 0.5) / PIECES), wide));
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
