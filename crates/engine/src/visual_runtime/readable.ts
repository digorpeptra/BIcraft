// BIcraft's visual runtime (docs/formats/visual-look.md "Texts and chips over marks"): what a
// finished layout owes its reader. A value's chip hides no line and no point, and a text over a fill
// keeps 4.5:1 on the colour that is really under it, the translucent fills and the gradients counted.
// The TypeScript twin of crates/render/src/readable.rs, held equal by the engine's golden tests.
"use strict";

import { dress, pictured } from "./identity";
import { hasOwnInk, setting } from "./marks";
import { groundOf, motifsOf, plateOn } from "./motifs";
import { isMotif } from "./pictures";
import { Look, contrast, estW, mix, onColor, r2 } from "./style";

/** The contrast a text keeps on what is under it. */
const READ = 4.5;
/** How far a chip moves to clear a mark, and by how much at a time. */
const FAR = 8;
const STEP = 4;
/** A circle up to this radius is a point; the outline of a larger one is a line. */
const POINT = 12;
/** Most pairs of a text and a mark looked at: a drawing of more keeps its inks. */
const MOST = 20000000;

function meet(a: number[], b: number[]): boolean {
    return a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
}

/** Dresses the drawing in its identity (./identity), moves the chips off the lines and points they cover, or leaves the chip out, then gives the texts over a fill an ink that reads there; the visual is `w` by `h`. */
export function settle(prims: any[], k: Look, w: number, h: number): void {
    dress(prims, k, w, h);
    if (k.pills) {
        chips(prims, k, h);
    }
    inks(prims, k);
}

/** The box of an upright text, else null. */
function textBox(p: any): number[] | null {
    if (p.t !== "text" || p.rotate !== 0 || p.text === "") {
        return null;
    }
    const wide = estW(p.text, p.size);
    const x0 = p.anchor === "start" ? p.x : p.anchor === "end" ? p.x - wide : p.x - wide / 2;
    return [x0, p.y - p.size / 2, x0 + wide, p.y + p.size / 2];
}

/** Whether the segment from `a` to `b` passes through `r`. */
function crosses(a: number[], b: number[], r: number[]): boolean {
    // the part of the segment inside each pair of sides
    let t0 = 0;
    let t1 = 1;
    for (const [p, d, lo, hi] of [[a[0], b[0] - a[0], r[0], r[2]], [a[1], b[1] - a[1], r[1], r[3]]]) {
        if (Math.abs(d) < 1e-9) {
            if (p < lo || p > hi) {
                return false;
            }
            continue;
        }
        const u = (lo - p) / d;
        const v = (hi - p) / d;
        t0 = Math.max(t0, Math.min(u, v));
        t1 = Math.min(t1, Math.max(u, v));
    }
    return t0 <= t1;
}

/** Whether the line or point `p` is under `r`. */
function under(p: any, r: number[]): boolean {
    if (p.t === "path") {
        const g = p.width / 2;
        const wide = [r[0] - g, r[1] - g, r[2] + g, r[3] + g];
        for (let i = 1; i < p.points.length; i++) {
            if (crosses(p.points[i - 1], p.points[i], wide)) {
                return true;
            }
        }
        return false;
    }
    if (p.t !== "circle" || !(p.opacity > 0)) {
        return false;
    }
    const dx = Math.max(r[0] - p.cx, p.cx - r[2], 0);
    const dy = Math.max(r[1] - p.cy, p.cy - r[3], 0);
    const near = dx * dx + dy * dy < p.r * p.r;
    // the outline of a large one: a corner of the box is out of it
    const fx = Math.max(Math.abs(r[0] - p.cx), Math.abs(r[2] - p.cx));
    const fy = Math.max(Math.abs(r[1] - p.cy), Math.abs(r[3] - p.cy));
    return near && (p.r <= POINT || fx * fx + fy * fy > p.r * p.r);
}

function chips(prims: any[], k: Look, h: number): void {
    const all: number[] = [];
    const marks: any[] = [];
    prims.forEach((p, i) => {
        if (p.t === "rect" && p.role === "pill" && p.fill === k.label) {
            all.push(i);
        } else if (p.t === "path" || p.t === "circle") {
            marks.push(p);
        }
    });
    if (all.length * marks.length > MOST / 100) {
        return;
    }
    // the texts that are no chip's, then the chips in their place
    const own = new Set(all.map((i) => i + 1));
    const taken: number[][] = [];
    prims.forEach((p, i) => {
        const b = own.has(i) ? null : textBox(p);
        if (b) {
            taken.push(b);
        }
    });
    for (const i of all) {
        const p = prims[i];
        const at = (dy: number) => [p.x, p.y + dy, p.x + p.w, p.y + p.h + dy];
        const free = (dy: number) => {
            const b = at(dy);
            return (dy === 0 || (b[1] >= 1 && b[3] <= h - 1 && !taken.some((t) => meet(t, b)))) && !marks.some((m) => under(m, b));
        };
        // where it is, else up or down by the least that clears the marks
        let to: number | null = null;
        for (let n = 0; n <= FAR && to === null; n++) {
            to = free(-n * STEP) ? -n * STEP : free(n * STEP) ? n * STEP : null;
        }
        const dy = to === null ? 0 : to;
        taken.push(at(dy));
        prims[i] = Object.assign({}, p, { y: r2(p.y + dy) });
        const t = prims[i + 1];
        if (t && t.t === "text") {
            prims[i + 1] = Object.assign({}, t, { y: r2(t.y + dy) });
        }
        if (to === null) {
            prims[i].opacity = 0;
            if (t && t.t === "text" && t.fill === onColor(k, k.label, k.label)) {
                prims[i + 1].fill = k.label;
            }
        }
    }
}

/** Whether (`x`, `y`) is inside the polygon `points`. */
function inside(points: number[][], x: number, y: number): boolean {
    let odd = false;
    for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
        const p = points[i];
        const q = points[j];
        if (p[1] > y !== q[1] > y && x < ((q[0] - p[0]) * (y - p[1])) / (q[1] - p[1]) + p[0]) {
            odd = !odd;
        }
    }
    return odd;
}

/** Whether (`x`, `y`) is on the shape `p`. */
function covers(p: any, x: number, y: number): boolean {
    if (p.t === "rect") {
        return x >= p.x && x <= p.x + p.w && y >= p.y && y <= p.y + p.h;
    }
    return p.t === "circle" ? (x - p.cx) * (x - p.cx) + (y - p.cy) * (y - p.cy) <= p.r * p.r : inside(p.points, x, y);
}

/** The colour of `below` at (`x`, `y`) once `p` is drawn over it. */
function over(p: any, x: number, y: number, below: string): string {
    let fill = p.fill;
    if (p.t === "rect") {
        if (!(x >= p.x && x <= p.x + p.w && y >= p.y && y <= p.y + p.h)) {
            return below;
        }
        fill = p.grad ? mix(p.grad, p.fill, p.turn ? (x - p.x) / Math.max(p.w, 1) : (y - p.y) / Math.max(p.h, 1)) : p.fill;
    } else if (p.t === "circle") {
        if (!((x - p.cx) * (x - p.cx) + (y - p.cy) * (y - p.cy) <= p.r * p.r)) {
            return below;
        }
        fill = p.grad ? mix(p.grad, p.fill, ((p.turn ? x - p.cx : y - p.cy) + p.r) / (2 * p.r)) : p.fill;
    } else if (!inside(p.points, x, y)) {
        return below;
    }
    return mix(below, fill, Math.min(Math.max(p.opacity, 0), 1));
}

function inks(prims: any[], k: Look): void {
    const fills: number[] = [];
    const texts: number[] = [];
    // an ink the options set is the reader's own choice; a text with a halo reads on it
    const mine = [k.text, k.label, k.dark, "#FFFFFF", onColor(k, k.label, k.label)];
    // on an identity's ground a meaning's own colour (a loss in red) reads too
    const grounded = setting(k.id, "ground", "color", "") !== "";
    // over an image of one's own every text stands on a plate, whatever its ink
    const image = pictured(k);
    // over a small motif on the ground a text stands on one where it would not read
    const motifs = image ? null : motifsOf(k.id, "ground");
    const ground = groundOf(k);
    const isMine = (p: any) => mine.indexOf(p.fill) >= 0 || (grounded && !hasOwnInk(p));
    prims.forEach((p, i) => {
        if (p.t === "rect" || p.t === "circle" || p.t === "poly") {
            if (p.opacity > 0) {
                fills.push(i);
            }
        } else if (p.t === "text" && !p.halo && (image || motifs || isMine(p))) {
            texts.push(i);
        }
    });
    if ((fills.length === 0 && !grounded && !image && !motifs) || fills.length * texts.length > MOST) {
        return;
    }
    for (const i of texts) {
        const b = textBox(prims[i]);
        if (!b) {
            // (one that leans: nothing is known of what is under it but the ground)
            const plate = image ? k.surface : motifs ? plateOn(motifs, k, prims[i].fill, ground) : "";
            if (plate !== "") {
                prims[i] = Object.assign({}, prims[i], { plate });
            }
            continue;
        }
        const own = !isMine(prims[i]);
        const x = (b[0] + b[2]) / 2;
        const y = (b[1] + b[3]) / 2;
        let below = k.back;
        let busy = image;
        // what lies last under it: a small motif on its mark, or that of the ground, which is still seen through a pale shape
        let last: any = null;
        let through = !!motifs;
        for (let f = 0; f < fills.length && fills[f] < i; f++) {
            const p = prims[fills[f]];
            if (k.id) {
                // no ink reads on a pattern: the text stands on a plate of the page's colour
                // (an image is still seen through a pale shape)
                if (covers(p, x, y)) {
                    busy = !!p.pat || (!!p.pic && !isMotif(p.pic)) || (image && busy && p.opacity < 0.9 && !p.pic);
                    last = p;
                    through = through && p.opacity < 0.9;
                }
            }
            below = over(p, x, y, below);
        }
        if (busy) {
            below = k.surface;
            prims[i] = Object.assign({}, prims[i], { plate: below });
        } else if (last && (isMotif(last.pic) || through)) {
            // the mark's own colour behind the letters
            prims[i] = Object.assign({}, prims[i], { plate: below });
        }
        if (!own && contrast(prims[i].fill, below) < READ) {
            // the look's own ink first
            prims[i] = Object.assign({}, prims[i], { fill: contrast(k.label, below) >= READ ? k.label : onColor(k, below, below) });
        }
        const plate = motifs && !last ? plateOn(motifs, k, prims[i].fill, ground) : "";
        if (plate !== "") {
            prims[i] = Object.assign({}, prims[i], { plate });
        }
    }
}
