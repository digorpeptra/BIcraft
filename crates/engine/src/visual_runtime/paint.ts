// BIcraft's look in SVG (docs/formats/visual-look.md): what a layout's primitives add to their
// plain drawing (rounded corners with one side square, a vertical gradient, an edge, a soft
// shadow, a text weight) and the entry animation. BIcraft's renderer draws the same decorations
// (crates/render/src/spec.rs `decorated`) as the animation's final frame.
"use strict";

import { baseDirection, signsKept } from "./direction";
import { Identity, identityIn, parted } from "./marks";
import { laidPattern } from "./pictures";
import { Shape } from "./sheet";
import { r2 } from "./style";

/** A prefix unique to this copy of the runtime, so two visuals' gradient ids never meet. */
const PREFIX = "bc" + Math.floor(Math.random() * 1e9).toString(36);
let counter = 0;
/** Most marks that enter one by one (a year of days does): more of them, each with its own animation, would hold the page, for seconds when they are thousands. */
export const MAX_MOVING = 600;
/** Past this many marks a hover shows at once, without a transition for each. */
const MANY = 400;

type Prim = { [key: string]: any };

interface State {
    ids: { [key: string]: string };
    /** What its gradients, patterns and shadows are named after, and how many it has: one drawing gives the names of the last. */
    name: string;
    count: number;
    /** Its marks may enter with new data. */
    moves: boolean;
    /** The visual is drawn from right to left. */
    rtl: boolean;
}

const STATES = new WeakMap<Shape, State>();

function stateOf(svg: Shape): State {
    let s = STATES.get(svg);
    if (!s) {
        s = { ids: {}, name: `${PREFIX}-${counter++}`, count: 0, moves: true, rtl: false };
        STATES.set(svg, s);
    }
    return s;
}

function defsOf(svg: Shape): Shape {
    if (!svg.defs) {
        svg.defs = new Shape("defs", {});
    }
    return svg.defs;
}

function make(name: string, attrs: { [k: string]: any }): Shape {
    return new Shape(name, attrs);
}

/** The id of a gradient from `top` down to `bottom` in the svg's defs, or from left to right when `turned`. */
function gradient(svg: Shape, top: string, bottom: string, turned: boolean): string {
    const s = stateOf(svg);
    const key = "g" + top + bottom + (turned ? "r" : "");
    if (!s.ids[key]) {
        const id = `${s.name}-${s.count++}`;
        const g = make("linearGradient", { id, x1: 0, y1: 0, x2: turned ? 1 : 0, y2: turned ? 0 : 1 });
        g.appendChild(make("stop", { offset: 0, "stop-color": top }));
        g.appendChild(make("stop", { offset: 1, "stop-color": bottom }));
        defsOf(svg).appendChild(g);
        s.ids[key] = id;
    }
    return s.ids[key];
}

/** The id of a soft shadow filter of size `size`. */
function shadow(svg: Shape, size: number): string {
    const s = stateOf(svg);
    const key = "s" + size;
    if (!s.ids[key]) {
        const id = `${s.name}-${s.count++}`;
        const f = make("filter", { id, x: "-30%", y: "-30%", width: "160%", height: "180%" });
        f.appendChild(make("feDropShadow", { dx: 0, dy: size / 3, stdDeviation: size / 2, "flood-color": "#101828", "flood-opacity": 0.14 }));
        defsOf(svg).appendChild(f);
        s.ids[key] = id;
    }
    return s.ids[key];
}

/** The id of the shadow `c` of an identity (`x`, `y`, blur `b`, colour `c`, opacity `o`) under a mark `w` by `h`. */
function cast(svg: Shape, c: Prim, w: number, h: number): string {
    const s = stateOf(svg);
    // the room it takes round the mark, in shares of the mark that few filters serve
    const reach = (by: number, side: number) => {
        let share = 0.5;
        while (share < 64 && share * side < Math.abs(by) + 1.5 * c.b) {
            share *= 2;
        }
        return share;
    };
    const [rx, ry] = [reach(c.x, w), reach(c.y, h)];
    const key = "c" + [c.x, c.y, c.b, c.c, c.o, rx, ry].join(" ");
    if (!s.ids[key]) {
        const id = `${s.name}-${s.count++}`;
        const f = make("filter", { id, x: -rx, y: -ry, width: 1 + 2 * rx, height: 1 + 2 * ry });
        f.appendChild(make("feDropShadow", { dx: c.x, dy: c.y, stdDeviation: c.b / 2, "flood-color": c.c, "flood-opacity": c.o }));
        defsOf(svg).appendChild(f);
        s.ids[key] = id;
    }
    return s.ids[key];
}

/**
 * The id of a hatching (contrast.ts `Ink`): diagonals one way and the other, level lines, upright
 * lines, crossed diagonals, dots, a grid; wider from the ninth on, where they start again with
 * the empty fill. `back` empty: see-through.
 */
function hatching(svg: Shape, n: number, ink: string, back: string): string {
    return pattern(svg, n % 8, Math.floor(n / 8) % 2 === 1 ? 10 : 6, 1.6, 1.4, ink, back);
}

/** Specks of the paper grain in a tile of 64 px (inks.rs `SPECKS`). */
const SPECKS = 44;

/**
 * The id of the pattern `kind` every `step` pixels in lines `thick` wide or dots of radius `dot`:
 * those of `hatching`, bricks (8) and a paper's grain (9). High contrast and the identities
 * (./identity) draw with it.
 */
function pattern(svg: Shape, kind: number, step: number, thick: number, dot: number, ink: string, back: string): string {
    const s = stateOf(svg);
    const key = "h" + [kind, step, thick, dot].join(" ") + ink + back;
    if (!s.ids[key]) {
        const id = `${s.name}-${s.count++}`;
        const side = kind === 8 ? 2 * step : step;
        const turn = kind === 1 || kind === 2 || kind === 5 ? 45 : 0;
        const g = make("pattern", { id, width: side, height: side, patternUnits: "userSpaceOnUse", patternTransform: `rotate(${turn})` });
        if (back !== "") {
            g.appendChild(make("rect", { x: 0, y: 0, width: side, height: side, fill: back }));
        }
        const level = () => g.appendChild(make("rect", { x: 0, y: 0, width: step, height: thick, fill: ink }));
        const upright = () => g.appendChild(make("rect", { x: 0, y: 0, width: thick, height: step, fill: ink }));
        if (kind === 6) {
            g.appendChild(make("circle", { cx: step / 2, cy: step / 2, r: dot, fill: ink }));
        }
        if (kind === 8) {
            for (const [x, y, w, h] of [[0, 0, side, thick], [0, step, side, thick], [0, 0, thick, step], [step, step, thick, step]]) {
                g.appendChild(make("rect", { x, y, width: w, height: h, fill: ink }));
            }
        }
        if (kind === 9) {
            for (let i = 0; i < SPECKS; i++) {
                g.appendChild(make("circle", { cx: (i * 37 + 11) % 64, cy: (i * i * 7 + i * 23 + 5) % 64, r: 0.4 + (i % 4) * 0.12, fill: ink }));
            }
        }
        if (kind === 2 || kind === 3 || kind === 5 || kind === 7) {
            level();
        }
        if (kind === 1 || kind === 4 || kind === 5 || kind === 7) {
            upright();
        }
        defsOf(svg).appendChild(g);
        s.ids[key] = id;
    }
    return s.ids[key];
}

/** The id of the definition `key` of the svg, built the first time. */
function defined(svg: Shape, key: string, build: (id: string) => Shape): string {
    const s = stateOf(svg);
    if (!s.ids[key]) {
        const id = `${s.name}-${s.count++}`;
        s.ids[key] = id;
        defsOf(svg).appendChild(build(id));
    }
    return s.ids[key];
}

/** A rectangle's outline with its corners rounded by `r` except the two on side `sq`. */
export function cornerPath(x: number, y: number, w: number, h: number, r: number, sq: string): string {
    const k = Math.max(Math.min(r, w / 2, h / 2), 0);
    const tl = sq === "t" || sq === "l" ? 0 : k;
    const tr = sq === "t" || sq === "r" ? 0 : k;
    const br = sq === "b" || sq === "r" ? 0 : k;
    const bl = sq === "b" || sq === "l" ? 0 : k;
    return [
        `M${x + tl},${y}`,
        `H${x + w - tr}`,
        tr ? `A${tr},${tr} 0 0 1 ${x + w},${y + tr}` : "",
        `V${y + h - br}`,
        br ? `A${br},${br} 0 0 1 ${x + w - br},${y + h}` : "",
        `H${x + bl}`,
        bl ? `A${bl},${bl} 0 0 1 ${x},${y + h - bl}` : "",
        `V${y + tl}`,
        tl ? `A${tl},${tl} 0 0 1 ${x + tl},${y}` : "",
        "Z",
    ].join("");
}

/** The outline of a bar whose free end leans by `s` pixels, all of them before the value: its furthest point is at the value. */
export function slantPath(x: number, y: number, w: number, h: number, s: number, sq: string): string {
    const [r, b] = [x + w, y + h];
    const pts = sq === "b" ? [[x, y + s], [r, y], [r, b], [x, b]] : sq === "t" ? [[x, y], [r, y], [r, b], [x, b - s]] : sq === "l" ? [[x, y], [r, y], [r - s, b], [x, b]] : [[x, y], [r, y], [r, b], [x + s, b]];
    return "M" + pts.map((q) => q[0] + "," + q[1]).join("L") + "Z";
}

/** The size of a mark's box. */
function boxOf(p: Prim): number[] {
    if (p.t !== "poly") {
        return p.t === "circle" ? [2 * p.r, 2 * p.r] : [p.w, p.h];
    }
    return [0, 1].map((k) => Math.max(...p.points.map((q: number[]) => q[k])) - Math.min(...p.points.map((q: number[]) => q[k])));
}

/**
 * The element of `p` drawn with its decorations: `el` (the plain element the visual made) with
 * them added, or a path in its place for a rectangle with a square side. `svg` takes the
 * gradients and shadows. Without decorations `el` is returned as it is.
 */
export function decorate(svg: Shape, p: Prim, el: Shape | null): Shape | null {
    if (!el) {
        return el;
    }
    let out = el;
    if (p.t === "rect" && (p.rx > 0 || p.slant > 0)) {
        if (p.sq) {
            const [w, h] = [Math.max(p.w, 0), Math.max(p.h, 0)];
            out = make("path", { d: p.slant > 0 ? slantPath(p.x, p.y, w, h, p.slant, p.sq) : cornerPath(p.x, p.y, w, h, p.rx, p.sq) });
            for (const a of ["fill", "fill-opacity", "stroke", "stroke-width"]) {
                const v = el.getAttribute(a);
                if (v !== null) {
                    out.setAttribute(a, v);
                }
            }
            if (p.slant > 0) {
                // (a sharp corner's outline would go past the value)
                out.setAttribute("stroke-linejoin", "round");
            }
        } else {
            out.setAttribute("rx", String(p.rx));
            out.setAttribute("ry", String(p.rx));
        }
    }
    if ((p.t === "rect" || p.t === "circle" || p.t === "poly") && typeof p.grad === "string" && p.grad !== "") {
        out.setAttribute("fill", `url(#${gradient(svg, p.grad, p.fill, p.turn === "r")})`);
    }
    if ((p.t === "rect" || p.t === "circle" || (p.t === "poly" && p.sw > 0)) && typeof p.stroke === "string" && p.stroke !== "") {
        out.setAttribute("stroke", p.stroke);
        out.setAttribute("stroke-width", String(p.sw > 0 ? p.sw : 1));
    }
    // an identity's pattern and shadow (./identity)
    if (p.pat) {
        const s = p.pat.s;
        out.setAttribute("fill", `url(#${pattern(svg, p.pat.n, s, r2(s * (p.pat.n === 8 ? 0.16 : 0.32)), r2(s * 0.22), p.pat.ink, p.pat.back)})`);
    }
    if (p.pic) {
        const id = laidPattern((key, build) => defined(svg, key, build), p);
        if (id !== "") {
            out.setAttribute("fill", `url(#${id})`);
        }
    }
    if (p.cast) {
        const [w, h] = boxOf(p);
        out.setAttribute("filter", `url(#${cast(svg, p.cast, Math.max(w, 1), Math.max(h, 1))})`);
    }
    // high contrast (contrast.ts): a hatching, a line's dashes, an edge under the fill, a text's halo
    if (p.hatch) {
        out.setAttribute("fill", `url(#${hatching(svg, p.hatch.n, p.hatch.ink, p.hatch.back)})`);
    }
    if ((p.t === "path" || p.t === "line") && p.dash) {
        out.setAttribute("stroke-dasharray", p.dash);
        out.setAttribute("stroke-linecap", "butt");
    }
    if (p.under || (p.halo && p.t !== "icon")) {
        out.setAttribute("paint-order", "stroke");
    }
    if (p.halo && p.t !== "icon") {
        out.setAttribute("stroke", p.halo);
        out.setAttribute("stroke-width", "3");
        out.setAttribute("stroke-linejoin", "round");
    }
    if ((p.t === "rect" || p.t === "circle") && p.shadow > 0) {
        out.setAttribute("filter", `url(#${shadow(svg, p.shadow)})`);
    }
    if (p.t === "text" && p.weight && p.weight !== 400) {
        out.setAttribute("font-weight", String(p.weight));
    }
    // the text cards' font (docs/formats/spec-visual.md "Text")
    if (p.t === "text" && typeof p.family === "string" && p.family !== "") {
        out.setAttribute("font-family", p.family);
    }
    if (p.t === "text" && p.italic) {
        out.setAttribute("font-style", "italic");
    }
    if (p.t === "text" && p.underline) {
        out.setAttribute("text-decoration", "underline");
    }
    if (p.t === "text" && p.spacing) {
        out.setAttribute("letter-spacing", String(p.spacing));
    }
    if (p.t === "text" && p.figures) {
        out.setAttribute("style", `font-variant-numeric: ${p.figures === "old" ? "oldstyle-nums" : "lining-nums"}`);
    }
    if (p.t === "text" && p.plate && p.text !== "") {
        // a text over a pattern: the page's colour round its letters
        out.setAttribute("paint-order", "stroke");
        out.setAttribute("stroke", p.plate);
        out.setAttribute("stroke-width", "6");
        out.setAttribute("stroke-linejoin", "round");
    }
    if (p.t === "text" && stateOf(svg).rtl) {
        // each text its own base direction; from right to left, SVG's `start` is the right end
        const dir = baseDirection(String(p.text));
        out.setAttribute("direction", dir);
        if (dir === "rtl") {
            out.text = signsKept(String(p.text));
        }
        if (dir === "rtl" && p.anchor !== "middle") {
            out.setAttribute("text-anchor", p.anchor === "end" ? "start" : "end");
        }
    }
    if (!stateOf(svg).moves) {
        return out;
    }
    if (p.t === "rect" || p.t === "circle" || p.t === "poly") {
        // the entry animation: marks grow from their baseline (a dot from its centre)
        const side = p.sq || "";
        out.setAttribute("class", "bicraft-grow" + (side === "" ? "" : " bicraft-from-" + side));
    } else if (p.t === "line" || p.t === "path" || p.t === "text" || p.t === "icon") {
        out.setAttribute("class", "bicraft-fade");
    }
    return out;
}

/** The shape of an icon beside a value (./value_icons): its path stroked with round ends, a part of it alone when it is cut, over a wider line of `halo` in high contrast. A screen reader hears the value's name, not the icon. */
export function iconElement(p: Prim): Shape {
    const [from, part] = p.cut || ["b", 1];
    const upright = from === "b" || from === "t";
    const [w, h] = upright ? [24, 24 * part] : [24 * part, 24];
    const [x, y] = [from === "r" ? 24 - w : 0, from === "b" ? 24 - h : 0];
    const one = p.side / 24;
    const box = make("svg", { x: r2(p.x + x * one), y: r2(p.y + y * one), width: r2(w * one), height: r2(h * one), viewBox: [x, y, w, h].map(r2).join(" "), "aria-hidden": "true", "pointer-events": "none" });
    const line = (stroke: string, width: number) => box.appendChild(make("path", { d: p.art, fill: "none", stroke, "stroke-width": width, "stroke-linecap": "round", "stroke-linejoin": "round" }));
    if (p.halo) {
        line(p.halo, 6);
    }
    line(p.stroke, 2);
    return box;
}

/** Lines one after the other that become one element, at least: a trend of thousands of points is as many lines. (Where they lie over one another their edges are then a little lighter, so shorter ones stay apart.) */
const RUN = 2000;

/** Where the run of lines of one ink that starts at `from` ends (after it), when it is long enough to be one element, else `from`; `alone`: a primitive something points at. */
export function runOf(prims: Prim[], from: number, alone: { [prim: number]: boolean }): number {
    const a = prims[from];
    const bare = (p: Prim) => p.t === "line" && Object.keys(p).length === 7;
    if (!bare(a)) {
        return from;
    }
    let to = from;
    while (to < prims.length && bare(prims[to]) && prims[to].stroke === a.stroke && prims[to].width === a.width && !alone[to]) {
        to++;
    }
    return to - from >= RUN ? to : from;
}

/** The lines `prims` of one ink as one shape. */
export function runShape(prims: Prim[]): Shape {
    const d = prims.map((p) => `M${p.x1},${p.y1}L${p.x2},${p.y2}`).join("");
    return new Shape("path", { d, fill: "none", stroke: prims[0].stroke, "stroke-width": prims[0].width });
}

/** Whether the entry animation may play: the look asks for it, no high contrast, no reduced motion. */
export function motionAllowed(motion: boolean, highContrast: boolean): boolean {
    if (!motion || highContrast) {
        return false;
    }
    try {
        const w: any = typeof window !== "undefined" ? window : null;
        return !(w && typeof w.matchMedia === "function" && w.matchMedia("(prefers-reduced-motion: reduce)").matches);
    } catch (e) {
        return true;
    }
}

/** What a layout takes from the report. */
export interface HostTheme {
    /** The room the ground and the title leave a visual with a zone set (./zones). */
    area?: number[];
    colors: string[];
    background?: string;
    identity?: Identity;
    /** The data view's own objects, which say what the report sets. */
    objects?: any;
}

/**
 * The report theme's data colours as the host gives them (`host.colorPalette`, keys "0" to "7"
 * in order) and its background (`colorPalette.background`, outside high contrast), as the
 * layouts' `theme` (`{colors, background?}`); empty without a palette. With it the visual identity
 * `objects` (the data view's) hold: high contrast wins over it.
 */
export function hostTheme(host: any, objects?: any): HostTheme {
    const colors: string[] = [];
    const out: HostTheme = { colors };
    const all = identityIn(objects);
    const plain = host && host.colorPalette && host.colorPalette.isHighContrast === true;
    // (high contrast keeps where the parts stand, and the icons)
    const kept = plain && all && all.icons ? Object.assign({}, parted(all, true), { icons: all.icons }) : parted(all, true);
    const id = plain ? kept : all;
    if (id) {
        out.identity = id;
    }
    if (objects) {
        out.objects = objects;
    }
    try {
        const p = host ? host.colorPalette : null;
        if (p && typeof p.getColor === "function") {
            for (let i = 0; i < 8; i++) {
                const c = p.getColor(String(i));
                const v = c && typeof c.value === "string" ? c.value : "";
                if (/^#[0-9A-Fa-f]{6}$/.test(v)) {
                    colors.push(v.toUpperCase());
                }
            }
        }
        const bg = p && p.isHighContrast !== true && p.background ? p.background.value : undefined;
        if (typeof bg === "string" && /^#[0-9A-Fa-f]{6}$/.test(bg)) {
            out.background = bg.toUpperCase();
        }
    } catch (e) {
        // no palette: BIcraft's own colours
    }
    return out;
}

/** Marks `svg` as drawn with BIcraft's look, its `marks` those that may enter with new data (`moves`) and do now (`enter`), its texts those of a visual read from right to left when `rtl`. */
export function lookSvg(svg: Shape, moves: boolean, enter: boolean, marks: number, rtl: boolean): void {
    const s = stateOf(svg);
    s.rtl = rtl;
    s.moves = moves && marks <= MAX_MOVING;
    svg.setAttribute("class", "bicraft-look" + (enter && s.moves ? " bicraft-anim" : "") + (marks > MANY ? " bicraft-many" : ""));
}

/** The svg of a drawing `w` by `h`; `name` keeps the names of its gradients from one drawing to the next. */
export function svgOf(w: number, h: number, name?: string): Shape {
    const svg = new Shape("svg", { width: w, height: h });
    if (name) {
        STATES.set(svg, { ids: {}, name: `${PREFIX}-${name}`, count: 0, moves: true, rtl: false });
    }
    return svg;
}

/** Whether an update brings new data (the first update, or one of type Data), so the marks enter again. */
export function freshData(options: any): boolean {
    const t = options ? options.type : undefined;
    return typeof t !== "number" || (t & 2) !== 0;
}
