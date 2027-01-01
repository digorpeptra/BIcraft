// The small multiples of BIcraft Gauge / KPI+ and BIcraft Ring (docs/formats/waterfall-gauge.md "Small multiples"):
// the rows of each value of the field, the grid of their cells, and a drawing put in its cell. The TypeScript twin of
// crates/render/src/chart_pack/multiples.rs.
"use strict";

import { Out, Prim, cellLabel, langOf, r2, turn, turnedInput } from "./kit";
import { Kept } from "./runtime/direction";
import { BAR, Bar, View, mirrorBar } from "./runtime/scroll";
import { word } from "./runtime/strings";

/** Most small multiples in view at once; the others scroll. */
export const MAX_CELLS = 36;
/** The space between two small multiples. */
export const GAP = 8;
/** The least width of a small multiple. */
const LEAST_W = 64;

/** What a layout with small multiples gives besides: their scroll bar. */
export interface GridOut extends Out {
    scroll?: Bar | null;
}

/** The rows of each small multiple, by the text of cell `cell` in the order first seen, a blank one named (Blank); null when no row has a value there. */
export function groups(input: any, rows: any[][], cell: number): [string, number[]][] | null {
    if (!rows.some((r) => r.length > cell && r[cell] !== null && r[cell] !== undefined)) {
        return null;
    }
    const all = new Map<string, number[]>();
    for (let i = 0; i < rows.length; i++) {
        let name = cellLabel(input, cell, rows[i][cell]);
        if (name === "") {
            name = word(langOf(input), "(Blank)");
        }
        const g = all.get(name);
        if (g) {
            g.push(i);
        } else {
            all.set(name, [i]);
        }
    }
    return Array.from(all.entries());
}

/** The cells of a grid: those in view, its columns, and each cell's width and height. */
export class Cells {
    public view: View;
    public cols: number;
    public wide: number;
    public high: number;

    /** The grid of `all` small multiples in `w`×`h` pixels, each at least `least` high; what has no room scrolls. */
    constructor(input: any, all: number, w: number, h: number, least: number) {
        // the largest grid that has that room in `wide` pixels: its cells, columns, and a cell's sides
        const fitting = (wide: number): number[] => {
            for (let n = Math.min(all, MAX_CELLS); ; n--) {
                const cell = grid(n, wide, h);
                if (n <= 1 || (cell[1] >= LEAST_W && cell[2] >= least)) {
                    return [n].concat(cell);
                }
            }
        };
        let n: number;
        [n, this.cols, this.wide, this.high] = fitting(w);
        // with a scroll bar at its right, whole rows of cells
        this.view = new View(input, all, n, 1);
        if (this.view.bar) {
            [n, this.cols, this.wide, this.high] = fitting(w - BAR);
            this.view = new View(input, all, Math.ceil(n / this.cols) * this.cols, this.cols);
        }
    }

    /** Where cell `j` of those in view stands. */
    public at(j: number): number[] {
        return [(j % this.cols) * (this.wide + GAP), Math.floor(j / this.cols) * (this.high + GAP)];
    }
}

/** The grid of `n` cells in a `w`×`h` visual: its columns, and each cell's width and height. The columns give the largest of a cell's width and 1.5 times its height, whichever is the smaller (the fewest columns on a tie). */
function grid(n: number, w: number, h: number): number[] {
    const size = (c: number) => {
        const r = Math.ceil(n / Math.max(c, 1));
        return [(w - GAP * (c - 1)) / c, (h - GAP * (r - 1)) / r];
    };
    let best = 1;
    let score = -Infinity;
    for (let c = 1; c <= Math.max(n, 1); c++) {
        const s = size(c);
        const v = Math.min(s[0], s[1] * 1.5);
        if (v > score) {
            best = c;
            score = v;
        }
    }
    const s = size(best);
    return [best, s[0], s[1]];
}

/** Adds the drawing `one` to `out` at (`dx`, `dy`), with its hits and what it keeps as it is. */
export function put(out: Out, one: Out, dx: number, dy: number): void {
    const base = out.prims.length;
    const kept: Kept[] = one.kept || [];
    out.kept = (out.kept || []).concat(kept.map((x) => ({ from: x.from + base, to: x.to + base, cx: x.cx + dx })));
    out.hollow = (out.hollow || []).concat((one.hollow || []).map((i) => i + base));
    out.solid = (out.solid || []).concat((one.solid || []).map((i) => i + base));
    for (const p of one.prims) {
        out.prims.push(shifted(p, dx, dy));
    }
    for (const hit of one.hits) {
        out.hits.push(Object.assign({}, hit, { prim: hit.prim + base }));
    }
}

/** Primitive `p` moved by (`dx`, `dy`). */
function shifted(p: Prim, dx: number, dy: number): Prim {
    const q: Prim = Object.assign({}, p);
    const mv = (key: string, d: number) => {
        if (typeof q[key] === "number") {
            q[key] = r2(q[key] + d);
        }
    };
    if (q.t === "line") {
        mv("x1", dx);
        mv("y1", dy);
        mv("x2", dx);
        mv("y2", dy);
    } else if (q.t === "circle") {
        mv("cx", dx);
        mv("cy", dy);
    } else if (Array.isArray(q.points)) {
        q.points = q.points.map((pt: number[]) => [r2(pt[0] + dx), r2(pt[1] + dy)]);
    } else {
        mv("x", dx);
        mv("y", dy);
    }
    return q;
}

/** A finished drawing in its input's reading direction (kit.ts `turn`), its scroll bar with it. */
export function turnGrid(input: any, given: GridOut, w: number): GridOut {
    const out: GridOut = turn(input, given, w);
    const bar = out.prims.length > 0 ? given.scroll : null;
    out.scroll = bar && turnedInput(input) ? mirrorBar(bar, w) : bar;
    return out;
}
