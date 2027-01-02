// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): high contrast. When the host's
// palette says `isHighContrast` (`host.colorPalette`, the API's `ISandboxExtendedColorPalette`),
// a visual draws with its foreground and background colours only, clear strokes instead of
// transparency, and `foregroundSelected` for what is selected. With one ink, series and values are
// told apart by something else than colour: the layouts leave on a mark what it stands for
// (`inked`), which only the drawing in high contrast reads (docs/formats/visual-look.md "High
// contrast"); crates/render/src/spec.rs `Ink` is its twin in BIcraft's renderer.
"use strict";

/**
 * What tells a mark from another without colour: `hatch` a fill by series (0 is plain), `veil` the
 * same drawn see-through (areas that overlap), `hollow` a ring instead of a dot (the start of a
 * pair), `empty` the full mark behind its highlighted part, `dash` a line by series, `ruled` a
 * stretch of it that colour rule `rule` paints (thicker), `shape` a
 * point by series, `size` a value from 0 to 1 as the size of its mark in its cell, `rise` as the
 * height of its stripe from its foot.
 */
export interface Ink {
    kind: "hatch" | "veil" | "hollow" | "empty" | "dash" | "ruled" | "shape" | "size" | "rise";
    n: number;
    rule?: number;
}

/** Where a primitive keeps its ink: a symbol, which copies keep and which is no part of its JSON. */
const INK = Symbol("ink");

/** Primitive `p`, which stands for `n` of `kind` in high contrast. */
export function inked<T>(p: T, kind: Ink["kind"], n?: number, rule?: number): T {
    (p as any)[INK] = rule === undefined ? { kind, n: n || 0 } : { kind, n: n || 0, rule };
    return p;
}

/** What primitive `p` stands for in high contrast, null for a plain mark. */
export function inkOf(p: any): Ink | null {
    return (p && p[INK]) || null;
}

/** The shapes before they repeat, and the dashes. */
const SHAPES = 8;
const DASHES = ["", "7 3", "2 2", "8 2 2 2", "3 6", "1.5 5"];
/** The least share of its cell a sized mark takes. */
const LEAST = 0.3;
/** The least share of its height a stripe takes. */
const STRIPE = 0.12;

/** The colours to draw with in high contrast. */
export interface Contrast {
    foreground: string;
    background: string;
    selected: string;
}

function colorOf(info: any, fallback: string): string {
    return info && typeof info.value === "string" && info.value !== "" ? info.value : fallback;
}

/** The high-contrast colours, or null when high contrast is off (or the host has no palette). */
export function contrastOf(host: any): Contrast | null {
    const p = host ? host.colorPalette : undefined;
    if (!p || p.isHighContrast !== true) {
        return null;
    }
    const foreground = colorOf(p.foreground, "#FFFFFF");
    return {
        foreground,
        background: colorOf(p.background, "#000000"),
        selected: colorOf(p.foregroundSelected, foreground),
    };
}

/**
 * A drawn primitive (`{t: "rect" | "line" | "path" | "poly" | "circle" | "text", fill?, stroke?,
 * opacity?}`) with the high-contrast colours: lines, strokes and text take the foreground;
 * bars and points are filled with it; areas become an outline over the background. `as` says
 * otherwise for one of them: `hollow` a bar drawn as an outline (it stands for no value), `solid`
 * an area drawn filled (it stands for one). The plot area's background takes the host's.
 */
export function contrastPrim(p: { [k: string]: any }, c: Contrast, as?: "hollow" | "solid"): { [k: string]: any } {
    const q: { [k: string]: any } = {};
    for (const k of Object.keys(p)) {
        q[k] = p[k];
    }
    const ink = inkOf(p);
    if (ink && ink.kind === "empty" && p.t === "path") {
        // the edge under a line
        q.stroke = c.background;
        return q;
    }
    if (ink && ink.kind === "hollow" && p.t !== "circle") {
        as = "hollow";
    } else if (ink && ink.kind !== "hollow" && (p.t !== "circle" || p.opacity !== 0 || p.stroke)) {
        return inkPrim(q, ink, c);
    }
    if (p.role === "disc") {
        // (what an icon stands on)
        q.fill = c.background;
        return q;
    }
    if (p.role === "plot") {
        q.fill = c.background;
        q.opacity = 1;
        return q;
    }
    if (p.role === "card" || p.role === "pill" || (as === "hollow" && p.t === "rect")) {
        // BIcraft's look: the card behind the plot and a value label's chip become an outline
        // over the background, the label on it in the foreground
        q.fill = c.background;
        q.opacity = 1;
        q.stroke = c.foreground;
        q.sw = 1;
        delete q.grad;
        delete q.shadow;
        return q;
    }
    switch (p.t) {
        case "bands":
            // the tiles that hold nothing are outlines; what is cut at a coast says its values by its cells
            q.bands = p.clip.length > 0 ? [] : p.bands.map((b: any) => ({ fill: "none", rings: b.rings }));
            q.stroke = c.foreground;
            break;
        case "rect":
        case "circle":
            if (p.t === "circle" && p.opacity === 0) {
                // a line's point that only takes the pointer stays unseen, one drawn as a ring is seen
                if (p.stroke) {
                    q.stroke = c.foreground;
                }
                break;
            }
            q.fill = c.foreground;
            q.opacity = 1;
            // BIcraft's look: no gradient or shadow; an edge in the background colour parts marks
            delete q.grad;
            delete q.shadow;
            if (typeof q.stroke === "string" && q.stroke !== "") {
                q.stroke = c.background;
            } else if (p.t === "rect" && p.w > 4 && p.h > 4) {
                // touching marks (the Minimal look) would be one block
                q.stroke = c.background;
                q.sw = 1;
            }
            if (ink && ink.kind === "hollow") {
                q.fill = c.background;
                q.stroke = c.foreground;
                q.sw = 2;
            }
            break;
        case "poly":
            if (p.opacity === 0) {
                // what only takes the pointer stays unseen
                break;
            }
            q.fill = as === "solid" ? c.foreground : c.background;
            q.opacity = 1;
            q.stroke = c.foreground;
            break;
        case "icon":
            q.stroke = c.foreground;
            // it reads over a filled or hatched mark
            q.halo = c.background;
            break;
        case "line":
        case "path":
            q.stroke = c.foreground;
            break;
        case "text":
            q.fill = c.foreground;
            // it reads over a filled or hatched mark
            q.halo = c.background;
            break;
        default:
            break;
    }
    return q;
}

/** A path of `points`, closed or not, filled or a line. */
function shapeOf(points: number[][], fill: string, stroke: string, sw: number): { [k: string]: any } {
    return { t: "poly", points, fill, opacity: 1, stroke, sw };
}

/** `q` (a copy of a primitive) drawn with its ink. */
function inkPrim(q: { [k: string]: any }, ink: Ink, c: Contrast): { [k: string]: any } {
    delete q.grad;
    delete q.shadow;
    const n = Math.max(Math.floor(ink.n), 0);
    // a rectangle's centre (a legend swatch, a cell) or a dot's
    const cx = q.t === "circle" ? q.cx : q.x + q.w / 2;
    const cy = q.t === "circle" ? q.cy : q.y + q.h / 2;
    if (ink.kind === "dash" || ink.kind === "ruled") {
        const thick = ink.rule === undefined ? 1 : 2 + 0.8 * Math.min(ink.rule, 2);
        const width = (q.t === "rect" ? 2.5 : q.width) * thick * (Math.floor(n / DASHES.length) % 2 === 1 ? 1.6 : 1);
        // a legend's swatch becomes a sample of the line
        const points = q.t === "path" ? q.points : q.t === "line" ? [[q.x1, q.y1], [q.x2, q.y2]] : [[q.x - 3, cy], [q.x + q.w + 1, cy]];
        return { t: "path", points, stroke: c.foreground, width, dash: DASHES[n % DASHES.length] };
    }
    if (ink.kind === "shape") {
        const at = n % SHAPES;
        const r = q.t === "circle" ? q.r : q.w / 2;
        const solid = at % 2 === 0;
        const fill = solid ? c.foreground : c.background;
        const stroke = solid ? c.background : c.foreground;
        const sw = solid ? 1 : 1.5;
        if (at < 2) {
            return { t: "circle", cx, cy, r, fill, opacity: 1, stroke, sw };
        }
        const pts = at < 4
            ? [[-0.9, -0.9], [0.9, -0.9], [0.9, 0.9], [-0.9, 0.9]]
            : at < 6
              ? [[0, -1.2], [1.15, 0.85], [-1.15, 0.85]]
              : [[0, -1.35], [1.1, 0], [0, 1.35], [-1.1, 0]];
        return shapeOf(pts.map((p) => [cx + p[0] * r, cy + p[1] * r]), fill, stroke, sw);
    }
    if (ink.kind === "rise") {
        const high = q.h * (STRIPE + (1 - STRIPE) * Math.min(Math.max(ink.n, 0), 1));
        return Object.assign(q, { y: q.y + q.h - high, h: high, fill: c.foreground, opacity: 1 });
    }
    if (ink.kind === "size") {
        const t = LEAST + (1 - LEAST) * Math.min(Math.max(ink.n, 0), 1);
        q.fill = c.foreground;
        q.opacity = 1;
        if (q.t === "poly") {
            const mid = [0, 1].map((k) => q.points.reduce((s: number, p: number[]) => s + p[k], 0) / Math.max(q.points.length, 1));
            q.points = q.points.map((p: number[]) => [mid[0] + (p[0] - mid[0]) * t, mid[1] + (p[1] - mid[1]) * t]);
            return q;
        }
        // the edge in the background colour, under the fill, keeps the whole cell for the pointer
        const side = Math.min(q.w, q.h);
        const s = side * t;
        delete q.rx;
        delete q.sq;
        return Object.assign(q, { x: cx - s / 2, y: cy - s / 2, w: s, h: s, stroke: c.background, sw: Math.max(side - s, 0.5), under: true });
    }
    q.opacity = 1;
    q.stroke = c.foreground;
    q.sw = 1;
    q.fill = c.background;
    if (ink.kind === "hatch" && n === 0) {
        q.fill = c.foreground;
        q.stroke = c.background;
    } else if (ink.kind !== "empty") {
        q.hatch = { n, ink: c.foreground, back: ink.kind === "veil" ? "" : c.background };
    }
    return q;
}
