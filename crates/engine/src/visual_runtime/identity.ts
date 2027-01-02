// BIcraft's visual runtime (docs/formats/visual-identity.md): a visual identity, the settings by
// which a report's visuals look like nobody else's: fills, outline and shadow, the shape of the
// bars, the texts, the ground and the colour that stands out. A finished layout is dressed with it
// (`dress`), and its ground and its own title are drawn around it (`frameOf`). Without a setting
// nothing here runs. The TypeScript twin of crates/render/src/identity.rs, held equal by the
// engine's tests; the settings' table comes from there (./identity_keys).
"use strict";

import { Mark, endOf, isOwned, markOf, setting, sideOf } from "./marks";
import { Motifs, groundOf, motifGround, motifOn, motifsOf, plateOn, valueOf } from "./motifs";
import { isMotif, pictureOf, sampleOf } from "./pictures";
import { Look, Prim, clipTo, mix, r2, reads, widthUnits } from "./style";
import { alongIn, insideOf, titleZone } from "./zones";

/** Most marks drawn with a shadow of their own: past them none has one. */
const MAX_CASTS = 400;
/** Most pairs of a value and a bar looked at to write the value inside its bar. */
const MAX_PAIRS = 4000000;
/** What capitals take besides small letters: they are drawn that much smaller, in the room the layout kept. */
const CAPITALS = 0.85;
/** The patterns' numbers in the drawers' pattern code (paint.ts `pattern`, inks.rs `weave`) and their steps in pixels. */
const PATTERNS: { [kind: string]: [number, number] } = { hatched: [1, 7], dotted: [6, 8], lines: [3, 6], bricks: [8, 8] };
const GRAIN = 9;

// ---------------------------------------------------------------------------------------------
// The colour that stands out
// ---------------------------------------------------------------------------------------------

/** A row's drawn marks, its names, and its value where the marks' size does not say it. */
export interface Row {
    row: number;
    prims: number[];
    names: string[];
    value?: number | null;
    /** Its colour by the rule of a measure. */
    rule?: string | null;
    /** What is drawn with its marks in their colour (a flow's curve). */
    with?: number[];
}

/** The colour a measure's rule gives a row that stands out, among the conditional formats (./fills). */
export const ACCENT_RULE = "idAccent.color";

/** The rows of `hits` in the order they are drawn, with what `about` says of each (a hit without a row is a total or a control). */
export function rowsDrawn(hits: { row: number; prim?: number }[], about: (row: number) => { names: string[]; rule?: string | null }): Row[] {
    const at = new Map<number, Row>();
    for (const h of hits) {
        if (!(h.row >= 0) || typeof h.prim !== "number" || h.prim < 0) {
            continue;
        }
        const r = at.get(h.row);
        if (r) {
            r.prims.push(h.prim);
        } else {
            at.set(h.row, Object.assign({ row: h.row, prims: [h.prim] }, about(h.row)));
        }
    }
    return Array.from(at.values());
}

/** How large the mark `p` is, below zero for a bar that goes down or back, how high a point stands; null for one without a size. */
function sizeOf(p: Prim): number | null {
    if (p.t === "circle") {
        return markOf(p) === "dot" ? -p.cy : p.r;
    }
    if (p.t !== "rect" || markOf(p) === "plate") {
        return null;
    }
    const s = sideOf(p);
    return s === "b" ? p.h : s === "t" ? -p.h : s === "l" ? p.w : s === "r" ? -p.w : p.w * p.h;
}

/** The point of a curve without markers that its identity makes stand out, among its `values` in order; -1 among equals and for a name. */
export function spot(k: Look, values: (number | null)[]): number {
    const on = setting(k.id, "accent", "on", "none");
    const way = on === "largest" ? 1 : on === "smallest" ? -1 : 0;
    if (!way && on !== "last") {
        return -1;
    }
    let at = -1;
    let same = true;
    values.forEach((v, i) => {
        if (v === null) {
            return;
        }
        const was = at < 0 ? null : (values[at] as number);
        same = same && (was === null || was === v);
        if (was === null || !way || way * v > way * was) {
            at = i;
        }
    });
    return way && same ? -1 : at;
}

/** Gives the rows that stand out by the identity's `accent` its colour, and by a measure's rule the rule's. */
export function standOut(prims: Prim[], k: Look, rows: Row[]): void {
    const on = setting(k.id, "accent", "on", "none");
    const mark = (r: Row) => r.prims.filter((i) => i >= 0 && i < prims.length && COLORED.indexOf(markOf(prims[i]) as any) >= 0 && prims[i].opacity > 0);
    const paint = (r: Row, c: string) => {
        const all = mark(r);
        // of a pair of points the end
        for (const i of all.length > 1 && markOf(prims[all[0]]) === "dot" ? all.slice(-1) : all) {
            const p = Object.assign({}, prims[i], { fill: c });
            if (p.stroke === prims[i].fill) {
                p.stroke = c;
            }
            (p as any)[LIT] = true;
            prims[i] = p;
        }
        for (const i of r.with || []) {
            if (prims[i]) {
                prims[i] = Object.assign({}, prims[i], prims[i].t === "path" ? { stroke: c } : { fill: c, [LIT]: true });
            }
        }
    };
    if (!k.id) {
        return;
    }
    // the motif of its value
    const motifs = marksMotifs(k);
    for (const r of motifs && motifs.of.size > 0 ? rows : []) {
        const value = valueOf(motifs as Motifs, r.names);
        for (const i of value !== "" ? mark(r) : []) {
            prims[i] = Object.assign({}, prims[i]);
            (prims[i] as any)[MOTIF] = value;
        }
    }
    const chosen: Row[] = [];
    const drawn = rows.filter((r) => mark(r).length > 0);
    if (on === "last" && drawn.length > 0) {
        chosen.push(drawn[drawn.length - 1]);
    } else if (on === "named") {
        const want = setting(k.id, "accent", "name", "").trim().toLowerCase();
        chosen.push(...drawn.filter((r) => want !== "" && r.names.some((n) => n.trim().toLowerCase() === want)));
    } else if (on === "largest" || on === "smallest") {
        const way = on === "largest" ? 1 : -1;
        let best: number | null = null;
        const all = drawn.map((r) => {
            const own = typeof r.value === "number" && isFinite(r.value) ? r.value : r.value === undefined ? sizeOf(prims[mark(r)[0]]) : null;
            return own === null ? null : way * own;
        });
        for (const v of all) {
            best = v !== null && (best === null || v > best) ? v : best;
        }
        const same = drawn.filter((_, i) => best !== null && all[i] === best);
        // among equals none stands out
        chosen.push(...(same.length < drawn.length || drawn.length === 1 ? same : []));
    }
    const c = setting(k.id, "accent", "color", k.palette[1] || k.palette[0]);
    for (const r of chosen) {
        paint(r, c);
    }
    for (const r of drawn) {
        if (r.rule) {
            paint(r, r.rule);
        }
    }
}

/** The marks an item's colour is on. */
const COLORED: Mark[] = ["bar", "block", "tile", "step", "area", "flow", "dot", "plate"];
/** Where a mark says it stands out: it is drawn plain, whatever the others are filled with. */
const LIT = Symbol("lit");
/** Where a mark says whose motif it takes (./motifs): a value's key. */
const MOTIF = Symbol("motif");

/** The motifs of the marks; null for another fill. */
function marksMotifs(k: Look): Motifs | null {
    return setting(k.id, "fills", "kind", "plain") === "motif" ? motifsOf(k.id, "fills") : null;
}

/** The value whose motif all the marks of a colour take: its swatch in the legend takes it too. */
function told(prims: Prim[]): Map<string, string> {
    const out = new Map<string, string>();
    for (const p of prims) {
        const m = markOf(p);
        if ((p as any)[LIT] || m === "swatch" || (m !== "dot" && FILLED.indexOf(m as any) < 0)) {
            continue;
        }
        const value = (p as any)[MOTIF] || "";
        out.set(p.fill, out.has(p.fill) && out.get(p.fill) !== value ? "" : value);
    }
    return out;
}

/** The motif of a mark over its own colour, which stays that of its value. */
function motif(p: Prim, k: Look, m: Motifs, w: number, h: number): void {
    const mark = markOf(p);
    // (the scale of a map's colours is a few pixels a step)
    if ((p as any)[LIT] || (mark !== "dot" && FILLED.indexOf(mark as any) < 0) || (mark === "step" && p.t === "rect")) {
        return;
    }
    const s = p.t === "poly" ? leastSide(p.points) : 0;
    const at = p.t === "rect" ? [p.x, p.y, p.w, p.h] : p.t === "circle" ? [p.cx - p.r, p.cy - p.r, 2 * p.r, 2 * p.r] : [0, 0, s, s];
    const under = mix(k.surface, p.fill, Math.min(Math.max(p.opacity, 0), 1));
    const pic = motifOn(m, k, (p as any)[MOTIF] || "", Math.max(k.palette.indexOf(p.fill), 0), p.fill, under, { mark, side: sideOf(p) || "", at, t: p.t });
    if (!pic) {
        return;
    }
    if (p.t === "poly") {
        // one mosaic goes on from a part to the next
        pic.from = [0, 0, r2(w), r2(h)];
    }
    delete p.grad;
    p.pic = pic;
}

// ---------------------------------------------------------------------------------------------
// The dress
// ---------------------------------------------------------------------------------------------

/** Dresses the primitives of a finished layout `w` by `h` in the identity of `k`; without one, only seats the texts whose own font, chosen in a text card, is wider than the layout took it to be. */
export function dress(prims: Prim[], k: Look, w: number, h: number): void {
    // (a visual with its parts in their zones: its title, or its ground, takes some of its width)
    const a = k.area && insideOf(k) ? k.area : [0, 0, w];
    if (!k.id) {
        if (prims.some((p) => p.t === "text" && emOf(p.family || "", 400) > EM)) {
            for (let i = 0; i < prims.length; i++) {
                prims[i] = Object.assign({}, prims[i]);
            }
            seat(prims, a[0], a[0] + a[2]);
        }
        return;
    }
    for (let i = 0; i < prims.length; i++) {
        prims[i] = Object.assign({}, prims[i]);
        shape(prims[i], k);
    }
    if (!k.pills) {
        place(prims, k);
    }
    apart(prims);
    const shadowed = (p: Prim) => SHADOWED.indexOf(markOf(p) as any) >= 0 && (p.t === "rect" || markOf(p) === "under") && p.opacity > 0;
    const cast = setting(k.id, "edges", "shadow", "none") !== "none" && prims.filter(shadowed).length <= MAX_CASTS;
    const motifs = marksMotifs(k);
    const legend = motifs && motifs.of.size > 0 ? told(prims) : null;
    for (let i = 0; i < prims.length; i++) {
        const p = prims[i];
        if (legend && markOf(p) === "swatch") {
            (p as any)[MOTIF] = legend.get(p.fill) || "";
        }
        if (p.t === "text") {
            letters(p, k);
        } else if (p.t === "line") {
            axisLine(p, k);
        } else if (markOf(p) !== null && p.opacity > 0) {
            const least = markOf(p) === "under" ? leastSide(p.points) : Math.min(p.w, p.h);
            if (motifs) {
                motif(p, k, motifs, w, h);
            } else {
                fill(p, k, w, h);
            }
            edge(p, k);
            if (cast && shadowed(p)) {
                p.cast = castOf(k, least, markOf(p) === "bar" ? sideOf(p) : "");
                delete p.shadow;
            }
        }
    }
    seat(prims, a[0], a[0] + a[2]);
}

const SHADOWED: Mark[] = ["bar", "block", "tile", "plate", "under"];

/** An axis's line in the identity's width and style; the other lines stay. */
function axisLine(p: Prim, k: Look): void {
    if (p.stroke !== k.axis || p.width !== 1 || (p.x1 !== p.x2 && p.y1 !== p.y2)) {
        return;
    }
    p.width = r2(setting(k.id, "ground", "axisWidth", 1));
    const style = setting(k.id, "ground", "axisStyle", "solid");
    if (style !== "solid") {
        p.dash = style === "dashed" ? `${r2(4 * p.width)} ${r2(3 * p.width)}` : `${p.width} ${r2(2 * p.width)}`;
    }
}

/**
 * The free end of a bar. No point of it goes past the value: a slanted end reaches it with its
 * furthest corner and leans back by half the bar's length at most, a round one stops at it.
 */
function shape(p: Prim, k: Look): void {
    const end = endOf(k.id);
    if (markOf(p) !== "bar" || !(p.opacity > 0) || !(p.rx > 0) || !end || end.kind === "straight") {
        return;
    }
    const upright = p.sq === "b" || p.sq === "t";
    const across = upright ? p.w : p.h;
    const along = upright ? p.h : p.w;
    const most = Math.min(across, along) / 2;
    if (end.kind !== "slant" && setting(k.id, "bars", "ends", "value") === "both") {
        delete p.sq;
    }
    if (end.kind === "round") {
        p.rx = r2(most * end.n);
    } else if (end.kind === "pixels") {
        p.rx = r2(Math.min(end.n, most));
    } else if (p.sq) {
        p.slant = r2(Math.min(end.n, most));
        delete p.rx;
        if (!(p.slant > 0)) {
            delete p.slant;
            delete p.sq;
        }
    }
}

const FILLED: Mark[] = ["bar", "block", "tile", "step", "area", "swatch"];

/** A mark's fill: a gradient or a pattern in its colour; the one that stands out stays plain. */
function fill(p: Prim, k: Look, w: number, h: number): void {
    const kind = setting(k.id, "fills", "kind", "plain");
    if (kind === "plain" || kind === "motif" || (p as any)[LIT] || FILLED.indexOf(markOf(p) as any) < 0) {
        return;
    }
    const first = p.fill === k.lead;
    if (kind === "gradient") {
        // (the shade is the value)
        if (markOf(p) === "step") {
            return;
        }
        p.grad = p.fill;
        p.fill = first ? setting(k.id, "fills", "to", mix(p.grad, k.surface, 0.55)) : mix(p.grad, k.surface, 0.55);
        if (setting(k.id, "fills", "turn", "down") === "right") {
            p.turn = "r";
        }
        return;
    }
    const clear = markOf(p) === "area";
    const small = markOf(p) === "swatch" || (markOf(p) === "step" && p.t === "rect");
    if (kind === "image") {
        const name = imageOf(k, Math.max(k.palette.indexOf(p.fill), 0));
        const pic = name === null ? null : pictureOf(imagesOf(k), (k.id as any).fills, name, p.fill, clear ? "" : k.surface);
        if (!pic) {
            return;
        }
        if (markOf(p) === "step") {
            // (the shade is the value)
            pic.ink = p.fill;
        }
        if (!small && setting(k.id, "fills", "imageStart", "shape") === "visual") {
            pic.from = [0, 0, r2(w), r2(h)];
        }
        delete p.grad;
        p.pic = small ? sampleOf(pic) : pic;
        if (clear) {
            p.opacity = r2(Math.min(p.opacity * 3, 1));
        }
        return;
    }
    const [n, step] = PATTERNS[kind];
    const scale = (setting(k.id, "fills", "scale", 100) / 100) * (small ? 0.6 : 1);
    delete p.grad;
    p.pat = {
        n,
        s: r2(Math.max(step * scale, 2)),
        ink: first ? setting(k.id, "fills", "ink", p.fill) : p.fill,
        // a shape that lets others be seen keeps doing so
        back: clear ? "" : first ? setting(k.id, "fills", "paper", k.surface) : k.surface,
    };
    if (clear) {
        p.opacity = r2(Math.min(p.opacity * 3, 1));
    }
}

/** The images the report holds, among those the identity of `k` names. */
function imagesOf(k: Look): any {
    return k.id ? k.id.images : undefined;
}

/** The image of the marks in the `n`-th colour: each its own while there are several, coming round again; null for none. */
function imageOf(k: Look, n: number): string | null {
    const images = imagesOf(k) || {};
    const held = ["image1", "image2", "image3", "image4"].map((key) => setting(k.id, "fills", key, "")).filter((name) => name !== "" && Object.prototype.hasOwnProperty.call(images, name));
    return held.length > 0 ? held[n % held.length] : null;
}

/** Whether an image the report holds is the ground of the identity of `k`. */
export function pictured(k: Look): boolean {
    return Object.prototype.hasOwnProperty.call(imagesOf(k) || {}, setting(k.id, "ground", "image", ""));
}

/** The outline of a mark without one of its own: thin round a pattern and a stencil, wider round an image in its own colours, whose mark is told by it. */
function thin(k: Look): number {
    return setting(k.id, "fills", "kind", "plain") === "image" && setting(k.id, "fills", "imageInk", "own") !== "mark" ? 2 : 1;
}

/** A mark's outline, inside the mark so that its end stays at its value; a pattern without one has a thin line of its ink. */
function edge(p: Prim, k: Look): void {
    const m = markOf(p);
    if (isOwned(p) || m === "under" || m === "flow") {
        return;
    }
    const set = k.id && k.id.edges ? k.id.edges.width : undefined;
    let width = set !== undefined ? set : thin(k);
    if (set === undefined && !p.pat && (!p.pic || isMotif(p.pic))) {
        return;
    }
    const least = p.t === "circle" ? p.r : p.t === "rect" ? Math.min(p.w, p.h) : m === "step" ? leastSide(p.points) / 2 : Infinity;
    // a small country is not lost under its outline
    width = r2(Math.min(width, m === "swatch" || m === "dot" ? 1.5 : m === "step" ? 2 : width, least / 3));
    if (!(width > 0)) {
        // (two countries of one shade are told by their border)
        if (m !== "dot" && m !== "step") {
            delete p.stroke;
            delete p.sw;
        }
        return;
    }
    p.stroke = set !== undefined ? setting(k.id, "edges", "color", k.label) : p.pat ? p.pat.ink : p.fill;
    p.sw = width;
    if (p.t === "rect") {
        p.x = r2(p.x + width / 2);
        p.y = r2(p.y + width / 2);
        p.w = r2(p.w - width);
        p.h = r2(p.h - width);
    }
}

/** The shadow of a mark whose smaller side is `least`: it reaches no further than half of that. */
function castOf(k: Look, least: number, side: string): Prim {
    const hard = setting(k.id, "edges", "shadow", "none") === "hard";
    let [x, y] = [setting(k.id, "edges", "shadowX", hard ? 4 : 0), setting(k.id, "edges", "shadowY", hard ? 4 : 3)];
    // (a hard one does not go past the value at the end of a bar, where it would read as more)
    if (hard && side !== "") {
        x = side === "l" ? Math.min(x, 0) : side === "r" ? Math.max(x, 0) : x;
        y = side === "b" ? Math.max(y, 0) : side === "t" ? Math.min(y, 0) : y;
    }
    const b = hard ? 0 : setting(k.id, "edges", "shadowBlur", 8);
    const t = Math.min(least / 2 / Math.max(Math.abs(x), Math.abs(y), b, 1), 1);
    return {
        x: r2(x * t),
        y: r2(y * t),
        b: r2(b * t),
        c: setting(k.id, "edges", "shadowColor", hard ? k.label : "#101828"),
        o: hard ? 1 : 0.28,
    };
}

/**
 * Puts each value written at the end of its bar inside it, where the identity asks it or it would lie
 * across the end, and the bar has the room. One left beside its bar on a name goes to the bar's other
 * side, or is written smaller.
 */
function place(prims: Prim[], k: Look): void {
    const asked = setting(k.id, "values", "place", "outside") === "inside";
    const bars = prims.filter((p) => markOf(p) === "bar" && p.t === "rect" && sideOf(p) && p.opacity > 0);
    const texts = prims.filter((p) => p.t === "text" && markOf(p) === "value" && p.rotate === 0);
    if (bars.length * texts.length > MAX_PAIRS) {
        return;
    }
    const end = endOf(k.id);
    const round = end && end.kind === "round" ? r2(0.15 * end.n) : 0;
    const em = emOf(setting(k.id, "values", "family", ""), setting(k.id, "values", "weight", 400));
    const names = prims.filter((p) => p.t === "text" && markOf(p) !== "value").map((p) => boxOf(p, EM)).filter((b) => b !== null) as number[][];
    const named = names.length * texts.length <= MAX_PAIRS;
    prims.forEach((t, i) => {
        if (t.t !== "text" || markOf(t) !== "value" || t.rotate !== 0) {
            return;
        }
        const wide = widthUnits(t.text) * t.size * em;
        const x0 = t.anchor === "start" ? t.x : t.anchor === "end" ? t.x - wide : t.x - wide / 2;
        const mid = x0 + wide / 2;
        const [top, foot] = [t.y - t.size / 2, t.y + t.size / 2];
        for (const b of bars) {
            const side = sideOf(b);
            const gap = side === "b" ? b.y - foot : side === "t" ? top - (b.y + b.h) : side === "l" ? x0 - (b.x + b.w) : b.x - (x0 + wide);
            const upright = side === "b" || side === "t";
            const over = upright ? mid > b.x && mid < b.x + b.w : t.y > b.y && t.y < b.y + b.h;
            const deep = upright ? t.size : wide;
            // under a slanted end, one the layout wrote inside already is still across the slope
            const least = (b.slant || 0) > 0 ? -deep - 14 : -deep;
            if (!over || gap < least || gap > 14) {
                continue;
            }
            // a slanted end is as deep there as it is at the value's nearer edge
            const cut = (b.slant || 0) * Math.min(upright ? (b.w + wide) / (2 * b.w) : (b.h + t.size) / (2 * b.h), 1);
            const pad = 6 + round * Math.min(b.w, b.h) + cut;
            const small = upright ? b.h < t.size + 2 * pad - cut || b.w < wide + 4 : b.w < wide + 2 * pad - cut || b.h < t.size + 2;
            const q = Object.assign({}, t);
            if (small || !(asked || gap < -1)) {
                const on = (y: number, s: number) => names.some((n) => n[0] < x0 + wide && x0 < n[2] && n[1] < y + s / 2 + 1 && y - s / 2 - 1 < n[3]);
                if (upright && named && on(t.y, t.size)) {
                    const far = side === "t" ? b.y - Math.max(gap, 2) - t.size / 2 : b.y + b.h + Math.max(gap, 2) + t.size / 2;
                    if (far >= t.size / 2 + 1 && !on(far, t.size)) {
                        q.y = r2(far);
                    } else {
                        const nearer = (s: number) => t.y - ((t.size - s) / 2) * (side === "t" ? 1 : -1);
                        const s = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => t.size * (1 - n * 0.08)).filter((x) => !on(nearer(x), x))[0];
                        if (s >= 8) {
                            q.y = r2(nearer(s));
                            q.size = r2(s);
                        }
                    }
                }
            } else if (side === "b") {
                q.y = r2(b.y + pad + t.size / 2);
            } else if (side === "t") {
                q.y = r2(b.y + b.h - pad - t.size / 2);
            } else if (side === "l") {
                q.x = r2(b.x + b.w - pad);
                q.anchor = "end";
            } else {
                q.x = r2(b.x + pad);
                q.anchor = "start";
            }
            prims[i] = q;
            return;
        }
    });
}

/** Makes the values written in one column small enough to stand apart. */
function apart(prims: Prim[]): void {
    const columns = new Map<string, Prim[]>();
    for (const p of prims) {
        if (p.t === "text" && markOf(p) === "value" && p.rotate === 0) {
            const key = p.x + p.anchor;
            columns.set(key, (columns.get(key) || []).concat(p));
        }
    }
    columns.forEach((l) => {
        l.sort((a, b) => a.y - b.y);
        let share = 1;
        for (let i = 1; i < l.length; i++) {
            const step = l[i].y - l[i - 1].y;
            if (step > 0) {
                share = Math.min(share, step / Math.max(l[i].size, l[i - 1].size));
            }
        }
        if (share < 1) {
            for (const p of l) {
                p.size = r2(Math.max(p.size * share, Math.min(p.size, 8)));
            }
        }
    });
}

/** The family, weight, spacing, capitals and figures of a text, in the room its layout kept: what makes it wider makes it smaller. */
function letters(p: Prim, k: Look): void {
    const value = markOf(p) === "value";
    const part = value ? "values" : "names";
    const family = setting(k.id, part, "family", "");
    if (!p.family && family !== "") {
        p.family = family;
    }
    const weight = Math.floor(setting(k.id, part, "weight", 0) + 0.5);
    if (weight > 0 && !isOwned(p)) {
        // a name that is heavier than the others stays so
        const w = value ? weight : Math.max(weight, p.weight || 400);
        delete p.weight;
        if (w !== 400) {
            p.weight = w;
        }
    }
    if (!value && setting(k.id, "names", "capitals", false) && p.text.toUpperCase() !== p.text) {
        p.text = p.text.toUpperCase();
        p.size = r2(p.size * CAPITALS);
    }
    const spacing = setting(k.id, part, "spacing", 0);
    if (spacing !== 0) {
        const n = widthUnits(p.text);
        const wide = n * p.size * 0.55;
        if (spacing > 0 && wide > 0) {
            p.size = r2((p.size * wide) / (wide + n * spacing));
        }
        p.spacing = spacing;
    }
    const figures = setting(k.id, "values", "figures", "");
    if (figures !== "" && figures !== "font") {
        p.figures = figures;
    }
}

/** The smaller side of the box of `points`. */
function leastSide(points: number[][]): number {
    return Math.min(...[0, 1].map((k) => points.reduce((a, q) => Math.max(a, q[k]), -Infinity) - points.reduce((a, q) => Math.min(a, q[k]), Infinity)));
}

/** The outline the identity of `k` draws round a shape: its own, or a pattern's thin one. */
export function outlineOf(k: Look): number {
    const kind = setting(k.id, "fills", "kind", "plain");
    return setting(k.id, "edges", "width", kind === "plain" || kind === "gradient" || kind === "motif" ? 0 : thin(k));
}

/** Whether the identity of `k` gives the marks a shadow. */
export function casts(k: Look): boolean {
    return setting(k.id, "edges", "shadow", "none") !== "none";
}

/** How round the identity of `k` makes the ends, 0 to 1; null when it says nothing of it. */
export function roundingOf(k: Look): number | null {
    const r = setting(k.id, "bars", "round", null);
    return r === null ? null : r / 100;
}

/** How much wider the identity of `k` writes its `part` (`names`, `values`) than the layouts take a letter to be. */
export function wider(k: Look, part: string): number {
    return k.id ? emOf(setting(k.id, part, "family", ""), setting(k.id, part, "weight", 400)) / EM : 1;
}

/** `wider` for a text whose own font is `family` ("": none). */
export function widerIn(k: Look, part: string, family: string): number {
    return family === "" ? wider(k, part) : emOf(family, k.id ? setting(k.id, part, "weight", 400) : 400) / EM;
}

/** The width the layouts give a letter, in parts of the text's size. */
const EM = 0.55;

/**
 * The width of a letter of font `family` (its CSS list) at `weight`, in parts of the text's size:
 * monospaced, black and round fonts are wider than the layouts take a letter to be.
 */
export function emOf(family: string, weight: number): number {
    const first = family.split(",")[0].toLowerCase();
    const has = (l: string[]) => l.some((w) => first.indexOf(w) >= 0);
    if (first.trim() === "") {
        return EM;
    }
    if (has(["extended", "expanded", "ultra"])) {
        return 0.75;
    }
    if (has(["mono", "consolas", "courier", "menlo", "code", "typewriter", "lucida", "century gothic", "rockwell", "cooper", "segoe print"])) {
        return 0.61;
    }
    return has(["black", "heavy", "verdana", "stencil", "copperplate", "showcard", "algerian"]) ? 0.67 : weight >= 700 || has(["comic", "georgia", "bookman"]) ? 0.6 : EM;
}

/** The box (left, top, right, foot) of an upright text whose letters are `em` wide; null for another. */
function boxOf(p: Prim, em: number): number[] | null {
    if (p.t !== "text" || p.rotate !== 0 || p.text === "") {
        return null;
    }
    const wide = widthUnits(p.text) * Math.max(p.size * em + (p.spacing || 0), 0);
    const x0 = p.anchor === "start" ? p.x : p.anchor === "end" ? p.x - wide : p.x - wide / 2;
    return [x0, p.y - p.size / 2, x0 + wide, p.y + p.size / 2];
}

/**
 * Seats the texts in a drawing from `lo` to `hi` by the width of their own fonts, wider than the layout took
 * them to be: those of a line that would touch go back to the room it kept, and none is cut at the edge.
 */
function seat(prims: Prim[], lo: number, hi: number): void {
    const of = (p: Prim) => emOf(p.family || "", p.weight || 400);
    const lines = new Map<string, { a: number; b: number; p: Prim }[]>();
    for (const p of prims) {
        const b = boxOf(p, of(p));
        if (b) {
            const key = p.y + (markOf(p) === "value" ? "v" : "n");
            const l = lines.get(key);
            const x = { a: b[0], b: b[2], p };
            if (l) {
                l.push(x);
            } else {
                lines.set(key, [x]);
            }
        }
    }
    lines.forEach((l) => {
        l.sort((a, b) => a.a - b.a);
        if (l.some((x, i) => i > 0 && l[i - 1].b + 3 > x.a)) {
            for (const x of l) {
                const part = EM / of(x.p);
                if (part < 1) {
                    x.p.size = r2(x.p.size * part);
                }
            }
        }
    });
    for (const p of prims) {
        const em = p.t === "text" ? of(p) : EM;
        const b = em > EM ? boxOf(p, em) : null;
        if (!b || (b[0] >= lo && b[2] <= hi)) {
            continue;
        }
        const room = p.anchor === "start" ? hi - p.x : p.anchor === "end" ? p.x - lo : hi - lo;
        const wide = b[2] - b[0];
        // (one that starts past the edge is the layout's own)
        if (!(room > 0)) {
            continue;
        }
        if (wide > room) {
            p.size = r2(p.size * Math.max(room / wide, EM / em));
        }
        if (p.anchor === "middle") {
            const half = Math.min(wide, hi - lo) / 2;
            p.x = r2(Math.max(Math.min(p.x, hi - half), lo + half));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Around the drawing
// ---------------------------------------------------------------------------------------------

/** What is drawn around a visual's drawing, and the box left for it. */
export interface Frame {
    prims: Prim[];
    x: number;
    y: number;
    w: number;
    h: number;
    /** Where the title stands, when it has one (x, y, w, h); it is drawn over the drawing; it was given less room than asked, or none. */
    title: number[] | null;
    over: boolean;
    lost: boolean;
}

/** The least height left to a drawing under a title of its own. */
const LEAST = 60;

/** The least size of a title, and from one of its lines to the next, in text sizes. */
const TITLE_LEAST = 12;
const TITLE_LINE = 1.2;

/** Most lines under a title. */
const UNDER = 3;

/** `text` on lines at most `room` wide, broken between its words; null when a word is wider, which is cut instead when it is `forced`. */
function broken(text: string, wide: (s: string) => number, room: number, forced: boolean): string[] | null {
    const out: string[] = [];
    for (const w of text.split(/\s+/).filter((x) => x !== "")) {
        if (wide(w) > room && !forced) {
            return null;
        }
        const word = wide(w) > room ? cutTo(w, wide, room) : w;
        const last = out.length > 0 ? out[out.length - 1] + " " + word : "";
        if (out.length > 0 && wide(last) <= room) {
            out[out.length - 1] = last;
        } else {
            out.push(word);
        }
    }
    return out;
}

/** `s` cut with an ellipsis to `room`. */
function cutTo(s: string, wide: (s: string) => number, room: number): string {
    return clipTo(s, Math.min(Math.max(Math.floor(room / Math.max(wide("n"), 0.1) + 0.05), 1), 1000));
}

/** The first `most` of the lines `l`, the last one cut when more are left out. */
function shortened(l: string[], most: number, wide: (s: string) => number, room: number): string[] {
    return l.length > most ? l.slice(0, most - 1).concat(cutTo(l.slice(most - 1).join(" "), wide, room)) : l;
}

/** The space between the letters of a title of `asked` pixels, `spacing` then, when it is written at `size`. */
function spacingAt(spacing: number, size: number, asked: number): number {
    return size < asked ? r2((spacing * size) / asked) : spacing;
}

/** A visual's own title and what stands under it, as they are written on the ground from `a` to `b`. */
class Titled {
    private readonly text: string;
    /** The line under it and its ink. */
    private readonly under: string;
    private readonly pale: string;
    private readonly size: number;
    private readonly spacing: number;
    private readonly weight: number;
    /** A letter's width in text sizes: a title is not cut by its last letters. */
    private readonly em: number;
    /** That of the line under it. */
    private readonly plain: number;
    private readonly ink: string;
    private readonly family: string;
    private readonly align: number;

    constructor(k: Look, said: string, a: string, b: string) {
        const get = (key: string, def: any) => setting(k.id, "title", key, def);
        const capitals = get("capitals", false);
        this.weight = Math.floor(get("weight", 700) + 0.5);
        this.size = get("size", 20);
        this.text = capitals ? said.toUpperCase() : said;
        this.under = String(get("subtitle", "")).trim();
        this.pale = reads(k, k.text, a, b);
        this.spacing = get("spacing", 0);
        this.family = get("family", "");
        this.plain = emOf(this.family, 400);
        // a monospaced font's letters are wider than most: its title is measured with them
        this.em = Math.max((capitals ? 0.68 : 0.58) * (this.weight >= 800 ? 1.15 : 1), this.plain);
        this.ink = reads(k, get("color", k.label), a, b);
        this.align = alongIn(k.zones, "titleZone") || 0;
    }

    private wide(s: string, size: number): number {
        return widthUnits(s) * (size * this.em + Math.max(this.spaced(size), 0));
    }

    /** The space between the letters at `size`: a title written smaller than asked has them as much closer or wider apart. */
    private spaced(size: number): number {
        return spacingAt(this.spacing, size, this.size);
    }

    /** The text on lines at most `room` wide at `size`, broken between its words; null when a word is wider, which is cut instead when it is `forced`. */
    private lines(size: number, room: number, forced: boolean): string[] | null {
        return broken(this.text, (s) => this.wide(s, size), room, forced);
    }

    /** The title's size on one line `wide` pixels wide. */
    private alone(wide: number): number {
        const n = widthUnits(this.text);
        return r2(Math.max(Math.min(this.size, wide / (n * (this.em + Math.max(this.spacing, 0) / this.size))), TITLE_LEAST));
    }

    /** The size of the line under a title written at `size`. */
    private small(size: number): number {
        return r2(Math.min(Math.max(size * 0.6, 11), 24));
    }

    /** The lines under the title in `room` pixels, at size `small`. */
    private below(room: number, small: number): string[] {
        const wide = (s: string) => widthUnits(s) * small * this.plain;
        return shortened(broken(this.under, wide, room, true) || [], UNDER, wide, room);
    }

    /** The height they take. */
    private sub(room: number, small: number): number {
        const n = this.below(room, small).length;
        return n === 0 ? 0 : n * small * TITLE_LINE + 2;
    }

    /** The height the title takes by itself in `wide` pixels: one line at its size, smaller when it has no room for it. */
    public high(wide: number): number {
        const size = this.alone(wide);
        return size * TITLE_LINE + this.sub(wide, this.small(size));
    }

    /** Writes it in `b`, as large as its size and the box let it be, on several lines when they hold a larger one; in a `column` it is aligned along the box's height. Whether it is there whole. */
    public push(out: Prim[], b: number[], rtl: boolean, column: boolean): boolean {
        const room = b[2];
        let small = this.small(this.size);
        let [sub, high, size] = [0, 0, 0];
        let lines: string[] | null = null;
        for (;;) {
            // the line under it gets smaller with the title, and leaves it that much more room
            const under = this.sub(room, small);
            sub = under + TITLE_LEAST * TITLE_LINE > b[3] ? 0 : under;
            high = b[3] - sub;
            if (high < TITLE_LEAST || room < TITLE_LEAST) {
                return false;
            }
            size = Math.max(this.size, TITLE_LEAST);
            lines = null;
            while (size >= TITLE_LEAST) {
                const l = this.lines(size, room, false);
                if (l && l.length * size * TITLE_LINE <= high + 0.01) {
                    lines = l;
                    break;
                }
                size = size > TITLE_LEAST ? Math.max(size - 1, TITLE_LEAST) : 0;
            }
            const most = this.small(size);
            if (small <= most) {
                break;
            }
            small = Math.max(most, r2(small - 1));
        }
        const whole = lines !== null;
        size = whole ? r2(size) : TITLE_LEAST;
        const most = Math.max(Math.floor(high / (TITLE_LEAST * TITLE_LINE) + 0.01), 1);
        const shown = lines || shortened(this.lines(TITLE_LEAST, room, true) || [], most, (s) => this.wide(s, TITLE_LEAST), room);
        const step = size * TITLE_LINE;
        const used = shown.length * step + sub;
        const across = column ? 0 : this.align;
        const down = column ? this.align : 0.5;
        const [x, anchor] = across === 0.5 ? [b[0] + b[2] / 2, "middle"] : (across === 0) !== rtl ? [b[0], "start"] : [b[0] + b[2], "end"];
        let y = b[1] + (b[3] - used) * down;
        const write = (cy: number, text: string, size: number, fill: string, weight: number, spacing: number) => {
            const p: Prim = { t: "text", x: r2(x as number), y: r2(cy), text, size, fill, anchor, rotate: 0 };
            if (weight !== 400) {
                p.weight = weight;
            }
            if (this.family !== "") {
                p.family = this.family;
            }
            if (spacing !== 0) {
                p.spacing = spacing;
            }
            out.push(p);
        };
        for (const l of shown) {
            write(y + step / 2, l, size, this.ink, this.weight, this.spaced(size));
            y += step;
        }
        if (sub > 0) {
            y += 2;
            for (const l of this.below(room, small)) {
                write(y + (small * TITLE_LINE) / 2, l, small, this.pale, 400, 0);
                y += small * TITLE_LINE;
            }
        }
        return whole && (sub > 0 || this.under === "");
    }
}

/**
 * The ground, the rule and the visual's own title (`title`: the automatic one) in a visual `w` by
 * `h`, read from right to left when `rtl`; null when the identity has none of them.
 */
export function frameOf(k: Look, title: string, w: number, h: number, rtl: boolean): Frame | null {
    const get = (s: string, key: string, def: any) => setting(k.id, s, key, def);
    const ground = get("ground", "color", "");
    const grain = get("ground", "grain", false);
    const pic = k.id ? pictureOf(imagesOf(k), k.id.ground, get("ground", "image", ""), k.label, "") : null;
    const motifs = pic ? null : motifsOf(k.id, "ground");
    // a card of its own: what its shadow takes on each side is left around it
    const edge = get("ground", "edgeWidth", 0);
    const shadow = get("ground", "shadow", "none");
    const hard = shadow === "hard";
    const reach = hard || shadow === "soft" ? Math.min(get("ground", "shadowSize", 8), w / 12, h / 12) : 0;
    const off = hard ? 0 : reach;
    w = w - off - reach;
    h = h - off - reach;
    const rule = get("ground", "rule", 0);
    const margin = Math.min(get("ground", "margin", 0), w / 6, h / 6);
    const said: string = get("title", "show", false) ? String(get("title", "text", title)).trim() : "";
    if ((!k.id && !k.zones) || w < 24 || h < 24 || (ground === "" && !(edge > 0) && !pic && !motifs && !grain && !(rule > 0) && !(margin > 0) && said === "")) {
        return null;
    }
    const out: Prim[] = [];
    const to = ground === "" ? "" : get("ground", "to", ground);
    const corner = r2(Math.min(get("ground", "corner", 0), w / 2, h / 2));
    if (ground !== "" || edge > 0) {
        const p: Prim = { t: "rect", x: r2(edge / 2), y: r2(edge / 2), w: r2(w - edge), h: r2(h - edge), fill: ground === "" ? k.back : to, opacity: ground === "" ? 0 : 1 };
        if (corner > 0) {
            p.rx = corner;
        }
        if (edge > 0) {
            p.stroke = get("ground", "edgeColor", k.label);
            p.sw = edge;
        }
        if (reach > 0 && ground !== "") {
            p.cast = { x: hard ? r2(reach) : 0, y: r2(hard ? reach : reach / 3), b: hard ? 0 : r2(reach), c: get("ground", "shadowColor", hard ? k.label : "#101828"), o: hard ? 1 : 0.16 };
        }
        if (to !== ground) {
            p.grad = ground;
            if (get("ground", "turn", "down") === "right") {
                p.turn = "r";
            }
        }
        out.push(p);
    }
    if (pic) {
        pic.from = [0, 0, r2(w), r2(h)];
        const p: Prim = { t: "rect", x: r2(edge), y: r2(edge), w: r2(w - 2 * edge), h: r2(h - 2 * edge), fill: k.back, opacity: 1, pic };
        if (corner > 0) {
            p.rx = corner;
        }
        out.push(p);
    }
    // the motif is under the title and over the ground
    const below = out.length;
    if (grain) {
        const p: Prim = { t: "rect", x: 0, y: 0, w: r2(w), h: r2(h), fill: k.label, opacity: 0.16, pat: { n: GRAIN, s: 64, ink: k.label, back: "" } };
        if (corner > 0) {
            p.rx = corner;
        }
        out.push(p);
    }
    let top = margin;
    if (rule > 0) {
        out.push({ t: "rect", x: r2(margin), y: r2(top), w: r2(w - 2 * margin), h: r2(rule), fill: get("ground", "ruleColor", k.label), opacity: 1 });
        top += rule + 8;
    }
    let left = [margin, top, w - 2 * margin, h - top - margin];
    let header: number[] | null = null;
    let over = false;
    let lost = false;
    if (said !== "" && ((k.zones && k.zones.titleZone) || get("title", "subtitle", "") !== "")) {
        const t = new Titled(k, said, ground === "" ? k.back : ground, ground === "" ? k.back : to);
        const at = titleZone(k.zones || null, left, w, h, rtl, (wide) => t.high(wide));
        over = at.over;
        lost = at.lost || !t.push(out, at.zone, rtl, at.column);
        if (!lost || at.zone[3] > 0) {
            header = at.zone;
            left = at.left;
        }
    } else if (said !== "") {
        const capitals = get("title", "capitals", false);
        const s = capitals ? said.toUpperCase() : said;
        // a letter's width: a title is not cut by its last letters
        const weight = Math.floor(get("title", "weight", 700) + 0.5);
        // a monospaced font's letters are wider than most: its title is measured with them
        const em = Math.max((capitals ? 0.68 : 0.58) * (weight >= 800 ? 1.15 : 1), emOf(get("title", "family", ""), 400));
        const room = w - 2 * margin - 4;
        const n = widthUnits(s);
        const asked = get("title", "size", 20);
        const given = get("title", "spacing", 0);
        const size = r2(Math.max(Math.min(asked, room / (n * (em + Math.max(given, 0) / asked))), 12));
        // (written smaller than asked, its letters are as much closer or wider apart)
        const spacing = spacingAt(given, size, asked);
        const high = size * 1.2;
        if (h - top - high - 6 - margin >= LEAST) {
            const p: Prim = {
                t: "text",
                x: r2(rtl ? w - margin - 2 : margin + 2),
                y: r2(top + high / 2),
                text: clipTo(s, Math.max(Math.floor(room / (size * em + Math.max(spacing, 0)) + 0.05), 1)),
                size,
                fill: reads(k, get("title", "color", k.label), ground === "" ? k.back : ground, ground === "" ? k.back : to),
                anchor: rtl ? "end" : "start",
                rotate: 0,
            };
            if (weight !== 400) {
                p.weight = weight;
            }
            const family = get("title", "family", "");
            if (family !== "") {
                p.family = family;
            }
            if (spacing !== 0) {
                p.spacing = spacing;
            }
            out.push(p);
            header = [margin, top, w - 2 * margin, high];
            top += high + 6;
            left = [margin, top, w - 2 * margin, h - top - margin];
        } else {
            lost = true;
        }
    }
    for (const p of pic ? out : []) {
        if (p.t === "text") {
            p.plate = k.surface;
        }
    }
    if (motifs) {
        const g = groundOf(k);
        const chart = get("ground", "motifWhere", "visual") === "chart";
        const at = chart ? left : [edge, edge, w - 2 * edge, h - 2 * edge];
        for (const p of chart ? [] : out) {
            const plate = p.t === "text" ? plateOn(motifs, k, p.fill, g) : "";
            if (plate !== "") {
                p.plate = plate;
            }
        }
        const laid = motifGround(motifs, k, g.a, g.b, at);
        if (laid) {
            const p: Prim = { t: "rect", x: r2(at[0]), y: r2(at[1]), w: r2(at[2]), h: r2(at[3]), fill: k.back, opacity: 1, pic: laid };
            if (corner > 0 && !chart) {
                p.rx = corner;
            }
            out.splice(below, 0, p);
        }
    }
    if (off > 0) {
        for (const p of out) {
            p.x = r2(p.x + off);
            p.y = r2(p.y + off);
            if (p.pic) {
                p.pic.from = [r2(p.pic.from[0] + off), r2(p.pic.from[1] + off), p.pic.from[2], p.pic.from[3]];
            }
        }
    }
    const from = (b: number[]) => [r2(b[0] + off), r2(b[1] + off), r2(b[2]), r2(b[3])];
    const room = from(left);
    return { prims: out, x: room[0], y: room[1], w: room[2], h: room[3], title: header ? from(header) : null, over, lost };
}
