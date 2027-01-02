// BIcraft's visual runtime (docs/formats/visual-zones.md): where the title of a visual, its legend,
// its chart, the names of its axes and its notice stand, each by itself or as it is set. The
// layouts know nothing of it: they are run in a box chosen so that their plot falls where it is
// asked (`arrange`), and their legend, which they describe (`Described`), is drawn in a box of its
// own. Without a zone set nothing here runs. The TypeScript twin of crates/render/src/zones.rs,
// held equal by the engine's tests.
"use strict";

import { Ink } from "./contrast";
import { lower, shift } from "./direction";
import { Key, LegendView, keyOf, legendLines, legendRowOf, legendStrip, pushKey, reach, legendTitleBefore, settleRow } from "./legend";
import { Identity, setting } from "./marks";
import { nameIn } from "./room";
import { aside, placed, sideWidth } from "./side_legend";
import { LEGEND_GAP, Look, clipTo, estW, r2, textW } from "./style";

/** From a zone's edges to what is in it. */
const PAD = 8;
/** How far a chart's own margin may pass the edge of its room: its texts start after it. */
const SLACK = 1;
/** The margin of a chart a legend may stand in: nothing is drawn there. */
const MARGIN = 7;
/** The least a chart is left on each side. */
const LEAST = 60;
/** The least box a layout is run in to find its place. */
const SMALLEST = 40;
/** Most runs of a layout to bring its plot where it is asked. */
const RUNS = 6;
/** The height the notice's line takes by itself. */
const NOTICE = 14;

/** What a layout is run for: the whole visual (""), its legend's description, its chart alone, or, without a legend to place, all it draws. */
export type Pass = "" | "key" | "chart" | "alone";

export function passOf(theme: any): Pass {
    const p = theme && typeof theme === "object" ? theme.pass : "";
    return p === "key" || p === "chart" || p === "alone" ? p : "";
}

/** An item's name, its colour and what tells it apart in high contrast. */
export interface Item { name: string; color: string; ink: Ink["kind"] | ""; n: number; }

/** A layout's legend: its title, its items, the shape of their swatches, its text's size and ink, `dress` its settings, and where the visual puts it by itself. */
export interface Described {
    title: string;
    items: Item[];
    key: Key;
    size: number;
    ink: string;
    dress: (p: any) => any;
    place: string;
    /** What is written after each name and is never cut before it: a part's figure. */
    tails?: string[];
    /** It goes with a round drawing: its column stands by the middle, and may take what a square leaves it. */
    round?: boolean;
}

/** Where the parts of a visual stand (x, y, w, h), and those that could not be as they were set. */
export interface Zones {
    legend: number[] | null;
    chart: number[] | null;
    /** The chart with the names of its axes. */
    around: number[] | null;
    lost: string[];
}

/** What a layout draws, as `arrange` places it. */
export interface Drawing {
    prims: any[];
    hits?: any[];
    /** The plot area of a visual with axes (x, y, w, h). */
    chart?: number[];
    /** Its legend, for a layout run for it. */
    key?: Described;
    legend?: LegendView | null;
    zones?: Zones;
}

/** A length that is set: in pixels, or in percent of `whole`; null when it is not. */
function length(z: Identity, section: string, key: string, whole: number): number | null {
    const n = setting(z, section, key, null);
    return n === null ? null : setting(z, section, "unit", "percent") === "pixels" ? n : (n / 100) * whole;
}

/** Where along its side a zone's content stands, from 0 to 1; null when it is not set. */
export function alongIn(z: Identity | null | undefined, section: string): number | null {
    const i = ["start", "center", "end"].indexOf(setting(z, section, "align", ""));
    return i < 0 ? null : i / 2;
}

/** The box placed freely that `section` sets in a visual `w` by `h`, inside it (`def` in percent). */
function free(z: Identity, section: string, w: number, h: number, def: number[]): number[] {
    const n = (key: string, d: number) => setting(z, section, key, d) / 100;
    const bw = n("width", def[2]) * w;
    const bh = n("height", def[3]) * h;
    const x = Math.max(Math.min(n("x", def[0]) * w, w - bw), 0);
    const y = Math.max(Math.min(n("y", def[1]) * h, h - bh), 0);
    return [r2(x), r2(y), r2(bw), r2(bh)];
}

/** The largest part of `a` beside box `b`: above, below, before or after it. */
function beside(a: number[], b: number[]): number[] {
    const [ax, ay] = [a[0] + a[2], a[1] + a[3]];
    const [bx, by] = [b[0] + b[2], b[1] + b[3]];
    if (b[0] >= ax || bx <= a[0] || b[1] >= ay || by <= a[1]) {
        return a;
    }
    let best = [a[0], a[1], a[2], 0];
    for (const c of [
        [a[0], a[1], a[2], b[1] - a[1]],
        [a[0], by, a[2], ay - by],
        [a[0], a[1], b[0] - a[0], a[3]],
        [bx, a[1], ax - bx, a[3]],
    ]) {
        if (c[2] > 0 && c[3] > 0 && c[2] * c[3] > best[2] * best[3]) {
            best = c;
        }
    }
    return best;
}

/** The band `size` pixels deep at side `side` of `a`, and what is left of it. */
function cut(a: number[], side: string, size: number): number[][] {
    switch (side) {
        case "Top":
            return [[a[0], a[1], a[2], size], [a[0], a[1] + size, a[2], a[3] - size]];
        case "Bottom":
            return [[a[0], a[1] + a[3] - size, a[2], size], [a[0], a[1], a[2], a[3] - size]];
        case "Left":
            return [[a[0], a[1], size, a[3]], [a[0] + size, a[1], a[2] - size, a[3]]];
        default:
            return [[a[0] + a[2] - size, a[1], size, a[3]], [a[0], a[1], a[2] - size, a[3]]];
    }
}

/** Whether a zone inside the drawing is set (the title's is `frameOf`'s, ./identity). */
export function insideOf(k: Look): boolean {
    const z = k.zones;
    return k.pass === "" && !!z && !!(z.legendZone || z.chartZone || z.axesZone || z.noticeZone);
}

/** The band of the notice's line: at the foot or the top of the drawing's room. */
export interface Notice { area: number[]; top: boolean; row: number; align: number; margin: number; }

/** The one of a visual `w` by `h` with a zone set; null for one without. */
export function noticeOf(k: Look, w: number, h: number): Notice | null {
    const z = k.zones;
    if (!z || !insideOf(k)) {
        return null;
    }
    const area = k.area || [0, 0, w, h];
    const size = length(z, "noticeZone", "size", h);
    return {
        area,
        top: setting(z, "noticeZone", "side", "bottom") === "top",
        row: Math.max(Math.min(size !== null ? size : NOTICE, area[3] / 3), NOTICE),
        align: alongIn(z, "noticeZone") || 0,
        margin: setting(z, "noticeZone", "margin", PAD),
    };
}

export function noticeBand(n: Notice): number[] {
    return cut(n.area, n.top ? "Top" : "Bottom", n.row)[0].map(r2);
}

/** Where a title goes: its text's box, the room left to the drawing, whether it is in a column at a side, over the drawing, and whether it has less room than asked. */
export interface TitlePlace { zone: number[]; left: number[]; column: boolean; over: boolean; lost: boolean; }

/** The zone of the title in the room `a` of a visual `w` by `h`: at a side, `high` its own height in a width, or placed freely. */
export function titleZone(z: Identity | null, a: number[], w: number, h: number, rtl: boolean, high: (wide: number) => number): TitlePlace {
    const margin = setting(z, "titleZone", "margin", 2);
    const text = (b: number[], tight: number) => {
        const [x, y] = [Math.min(margin, b[2] / 4), Math.min(tight, b[3] / 4)];
        return [b[0] + x, b[1] + y, b[2] - 2 * x, b[3] - 2 * y];
    };
    const down = setting(z, "titleZone", "margin", null) !== null ? margin : 0;
    const at = setting(z, "titleZone", "side", "top");
    if (z && at === "free") {
        const b = free(z, "titleZone", w, h, [5, 5, 50, 20]);
        if (rtl) {
            b[0] = r2(w - b[0] - b[2]);
        }
        const over = setting(z, "titleZone", "over", false);
        return { zone: text(b, down), left: over ? a : beside(a, b), column: false, over, lost: false };
    }
    const side = at === "bottom" ? "Bottom" : at === "left" ? "Left" : at === "right" ? "Right" : "Top";
    const long = aside(side) ? a[2] : a[3];
    const asked = z ? length(z, "titleZone", "size", aside(side) ? w : h) : null;
    const want = asked !== null ? asked : aside(side) ? w * 0.25 : high(a[2] - 2 * Math.min(margin, a[2] / 4)) + 2 * down + 6;
    const given = Math.max(Math.min(want, long - LEAST), 0);
    const [band, left] = cut(a, side, given);
    // (the 6 px between a title and its drawing)
    const b = band.slice();
    if (!aside(side) && given > 6) {
        b[3] -= 6;
        if (side === "Bottom") {
            b[1] += 6;
        }
    }
    return { zone: text(b, down), left, column: aside(side), over: false, lost: given < want };
}

/**
 * The drawing of a visual `w` by `h` whose layout is `lay` (run for a `Pass`, in a box): as it is
 * without a zone set, else each part in its zone. `room` is the height the notice leaves, `turned`
 * whether the drawing is turned from right to left afterwards, `first` the legend's first entry
 * shown, `moveRest` moves what goes with the primitives.
 */
export function arrange<T extends Drawing>(k: Look, turned: boolean, first: number, w: number, h: number, room: number, lay: (pass: Pass, w: number, h: number) => T, moveRest: (d: T, dx: number, dy: number) => void): T {
    const z = k.zones;
    const notice = noticeOf(k, w, h);
    if (!z || !notice) {
        return lay("", w, room);
    }
    const whole = notice.area;
    let area = whole;
    const out: Zones = { legend: null, chart: null, around: null, lost: [] };
    const lose = (part: string) => {
        if (out.lost.indexOf(part) < 0) {
            out.lost.push(part);
        }
    };
    if (room < h) {
        area = cut(area, notice.top ? "Top" : "Bottom", notice.row)[1];
    }
    const key = lay("key", area[2], area[3]).key || null;
    if (!key && z.legendZone) {
        // (the names stand at the ends of the lines, or beside the parts, or it is switched off)
        lose("noLegend");
    }
    const pass: Pass = key ? "chart" : "alone";
    const num = (section: string, name: string): number | null => setting(z, section, name, null);
    const inset = Math.min(num("chartZone", "margin") || 0, area[2] / 6, area[3] / 6);
    // where the plot is asked to be: its edges, each by itself when it is not set
    const want = (a: number[]): (number | null)[] => {
        const side = (at: string, wide: string, from: number, len: number, all: number): (number | null)[] => {
            const l = num("chartZone", wide);
            const long = l === null ? null : (l / 100) * all;
            const p = num("chartZone", at);
            const start = p !== null ? (p / 100) * all : long !== null ? from + (len - long) / 2 : null;
            return [start, start !== null && long !== null ? Math.min(start + long, all) : null];
        };
        let [x0, x1] = side("x", "width", a[0], a[2], w);
        let [y0, y1] = side("y", "height", a[1], a[3], h);
        const names = length(z, "axesZone", "beside", w);
        const under = length(z, "axesZone", "under", h);
        x0 = x0 !== null ? x0 : names !== null ? a[0] + names : null;
        y1 = y1 !== null ? y1 : under !== null ? a[1] + a[3] - under : null;
        return [x0, y0, x1, y1];
    };
    const set = (side: string): boolean => {
        const has = (name: string) => num("chartZone", name) !== null;
        return side === "Left" ? has("x") || has("width") : side === "Right" ? has("width") : side === "Top" ? has("y") || has("height") : has("height");
    };
    const inner = (a: number[]) => [a[0] + inset, a[1] + inset, a[2] - 2 * inset, a[3] - 2 * inset];
    let drawn: Solved<T> | null = null;
    // the legend's box, whether its items stand one a row, and the plate under it
    let legend: { b: number[]; column: boolean; plate: boolean } | null = null;
    if (key) {
        const need = (side: string, a: number[]) => {
            if (!aside(side)) {
                return PAD + 20 + LEGEND_GAP + Math.max(key.size - k.name, 0);
            }
            const names = key.items.map((i, j) => i.name + tailOf(key, j));
            const wide = (w: number) => sideWidth(key.title, names, key.key, key.size, w);
            const n = key.round ? Math.max(wide(a[2]), Math.min(wide(1e4), Math.floor(a[2] - a[3]))) : wide(a[2]);
            // (its column has the same margin on both sides here)
            return n > 0 ? n + 5 : 0;
        };
        const at = setting(z, "legendZone", "side", "");
        const asked = at === "top" ? "Top" : at === "bottom" ? "Bottom" : at === "left" ? placed("Left", turned) : at === "right" ? placed("Right", turned) : at === "free" ? "Free" : "";
        const side = asked === "" ? key.place : asked;
        const long = aside(side) ? area[2] : area[3];
        const size = length(z, "legendZone", "size", aside(side) ? w : h);
        if (side === "Free") {
            const b = free(z, "legendZone", w, h, [65, 5, 30, 30]);
            const over = setting(z, "legendZone", "over", false);
            if (!over) {
                area = beside(area, b);
            }
            legend = { b, column: b[2] <= b[3], plate: over };
        } else if (asked !== "" || size !== null || !set(side)) {
            const wide = size !== null ? size : need(side, area);
            const given = Math.min(wide, long - LEAST);
            if (given < wide && size !== null) {
                lose("legend");
            }
            if (wide > 0 && given >= 10) {
                const [band, left] = cut(area, side, given);
                area = left;
                legend = { b: band, column: aside(side), plate: false };
            } else {
                lose("legend");
            }
        } else {
            // the chart was set at that side: the legend goes where it leaves room
            drawn = solve(inner(area), want(inner(area)), pass, lay);
            const a = area;
            const b = drawn.outer;
            const gap = (s: string) => (s === "Top" ? b[1] - a[1] : s === "Bottom" ? a[1] + a[3] - b[3] : s === "Left" ? b[0] - a[0] : a[0] + a[2] - b[2]);
            for (const s of [side, "Right", "Bottom", "Top", "Left"]) {
                const n = need(s, a);
                if (n > 0 && gap(s) + MARGIN >= n) {
                    legend = { b: cut(a, s, n)[0], column: aside(s), plate: false };
                    break;
                }
            }
            if (!legend) {
                lose("legend");
            }
        }
    }
    const a = inner(area);
    const s = drawn || solve(a, want(a), pass, lay);
    const at = [s.plot[0], s.plot[1], s.plot[0] + s.plot[2], s.plot[1] + s.plot[3]];
    want(a).forEach((e, i) => {
        if (e !== null && Math.abs(e - at[i]) > 0.5) {
            const names = i === 0 ? !set("Left") : i === 3 ? !set("Bottom") : false;
            lose(names ? "axes" : "chart");
        }
    });
    const [dx, dy] = [s.outer[0], s.outer[1]];
    const d = s.drawing;
    const prims = d.prims;
    shift(prims, 0, dx);
    lower(prims, 0, dy);
    // the card stands behind every part
    if (prims.length > 0 && prims[0].role === "card") {
        Object.assign(prims[0], { x: r2(whole[0] + 1), y: r2(whole[1] + 1), w: r2(whole[2] - 2), h: r2(whole[3] - 2) });
    }
    out.chart = s.plot.map(r2);
    out.around = [r2(s.outer[0]), r2(s.outer[1]), r2(s.outer[2] - s.outer[0]), r2(s.outer[3] - s.outer[1])];
    let view: LegendView | null = null;
    if (key && legend) {
        const b = legend.b;
        const align = alongIn(z, "legendZone");
        const margin = Math.min(setting(z, "legendZone", "margin", PAD), b[2] / 4, b[3] / 4);
        const from = prims.length;
        if (legend.plate) {
            prims.push({ t: "rect", x: r2(b[0]), y: r2(b[1]), w: r2(b[2]), h: r2(b[3]), fill: k.surface, opacity: 0.86, rx: 4, role: "plot" });
        }
        const had = prims.length;
        view = drawKey(prims, k, key, b, legend.column, align !== null ? align : k.align !== null ? k.align : key.round && legend.column ? 0.5 : 0, margin, first);
        if (prims.length === had) {
            prims.length = from;
            lose("legend");
        } else {
            out.legend = b.map(r2);
        }
    }
    moveRest(d, dx, dy);
    d.legend = view || undefined;
    d.zones = out;
    return d;
}

/** The zones of a visual `w` pixels wide read from right to left. */
export function mirrorZones(z: Zones, w: number): Zones {
    const flip = (b: number[] | null) => (b ? [r2(w - b[0] - b[2]), b[1], b[2], b[3]] : null);
    return { legend: flip(z.legend), chart: flip(z.chart), around: flip(z.around), lost: z.lost };
}

/** A layout run in the box that brings its plot where it is asked: its plot in the visual (x, y, w, h) and that box (x0, y0, x1, y1). */
interface Solved<T> { drawing: T; plot: number[]; outer: number[]; }

/** Runs `lay` in `a`, then in the box whose plot has the edges `want` (x0, y0, x1, y1), as far as `a` holds the names around it. */
function solve<T extends Drawing>(a: number[], want: (number | null)[], pass: Pass, lay: (pass: Pass, w: number, h: number) => T): Solved<T> {
    const full = [a[0], a[1], a[0] + a[2], a[1] + a[3]];
    let b = full;
    let d = lay(pass, b[2] - b[0], b[3] - b[1]);
    const plotIn = (x: T, c: number[]) => x.chart || [0, 0, c[2] - c[0], c[3] - c[1]];
    let p = plotIn(d, b);
    const slack = d.chart ? SLACK : 0;
    for (let i = 1; i < RUNS; i++) {
        const [w0, w1, w2, w3] = want;
        const next = [
            w0 !== null ? Math.max(w0 - p[0], full[0] - slack) : full[0],
            w1 !== null ? Math.max(w1 - p[1], full[1] - slack) : full[1],
            w2 !== null ? Math.min(w2 + (b[2] - b[0] - p[0] - p[2]), full[2] + slack) : full[2],
            w3 !== null ? Math.min(w3 + (b[3] - b[1] - p[1] - p[3]), full[3] + slack) : full[3],
        ];
        const was = b;
        if (next[2] - next[0] < SMALLEST || next[3] - next[1] < SMALLEST || next.every((n, j) => Math.abs(n - was[j]) < 0.01)) {
            break;
        }
        const d1 = lay(pass, next[2] - next[0], next[3] - next[1]);
        if (d1.prims.length === 0) {
            // no room for a drawing there: it stays where it has some
            break;
        }
        d = d1;
        p = plotIn(d1, next);
        b = next;
    }
    return { drawing: d, plot: [b[0] + p[0], b[1] + p[1], p[2], p[3]], outer: b };
}

/** `s` shortened to `width` ("" when not 2 characters fit). */
function fitted(s: string, size: number, width: number): string {
    if (estW(s, size) <= width) {
        return s;
    }
    const n = Math.floor(width / (size * 0.55));
    return n < 2 ? "" : clipTo(s, n);
}

/** What item `i` of `key` says after its name. */
function tailOf(key: Described, i: number): string {
    return (key.tails && key.tails[i]) || "";
}

/** Item `i` of `key` in `width` pixels: its name is cut before its figure is. */
function itemIn(key: Described, i: number, width: number): string {
    const tail = tailOf(key, i);
    const name = key.items[i].name;
    if (tail === "") {
        return fitted(name, key.size, width);
    }
    const n = nameIn(name, key.size, width - estW(tail, key.size));
    return n === "" ? fitted(tail.trim(), key.size, width) : n + tail;
}

/** A row of a legend: where its last item ends, and its items (their left and their number). */
interface Line { end: number; items: number[][]; }

/** Draws legend `key` in box `b`: one item a row in a `column`, else side by side on as many rows as the box holds, `align` along its side. What overflows scrolls (its view): a single row by its items, more by their lines, and a column under its title. */
function drawKey(out: any[], k: Look, key: Described, b: number[], column: boolean, align: number, margin: number, first: number): LegendView | null {
    const size = key.size;
    const tall = Math.max(size, 10);
    const after = reach(key.key);
    const x0 = b[0] + margin;
    const right = b[0] + b[2] - margin;
    const wide = right - x0;
    const step = tall + 6;
    const high = b[3] - 2 * Math.max(Math.min(margin, (b[3] - tall) / 2), 0);
    const rows = Math.max(Math.floor((high + 6) / step + 0.001), 0);
    if (rows === 0 || wide < after) {
        return null;
    }
    // each item's name as it fits
    const most = column ? wide - after : Math.min(wide - after, 140);
    const names = key.items.map((_, i) => itemIn(key, i, most));
    const long = (n: string) => after + estW(n, size);
    const title = fitted(key.title, size, column ? wide : Math.min(wide, 140));
    // the items of each row, the title in the first
    const wrapped = (wide: number): Line[] => {
        if (column) {
            return names.map((n, i) => ({ end: long(n), items: [[0, i]] }));
        }
        const all: Line[] = [];
        let x = title === "" ? 0 : estW(title, size) + 14;
        let line: Line = { end: title === "" ? 0 : x - 14, items: [] };
        names.forEach((n, i) => {
            if (x > 0 && x + long(n) > wide) {
                all.push(line);
                line = { end: 0, items: [] };
                x = 0;
            }
            line.end = x + long(n);
            line.items.push([x, i]);
            x += long(n) + 14;
        });
        all.push(line);
        return all;
    };
    let lines = wrapped(wide);
    // a column's title has a line of its own, which stays in place
    let pinned = column && title !== "" ? 1 : 0;
    const extra = Math.max(size - k.name, 0);
    const written = (x: number, y: number, s: string) => out.push(key.dress(textW(x, y, s, size, key.ink, "start", 0, 400)));
    if (!column && rows === 1 && lines.length > 1) {
        // one row: the reader scrolls it
        const cy = b[1] + b[3] / 2;
        const from = out.length;
        const rowed = (title: string) => {
            const x1 = legendTitleBefore(out, k, title, x0, cy, right, size, key.dress);
            const at = { x0: x1, right, top: cy - 9 - extra / 2, height: 20 + extra, bar: cy + 7 + extra / 2, gap: 14, size, key: after };
            return legendRowOf(key.items.map((_, i) => itemIn(key, i, 140)), (s) => fitted(s, size, 140), at, first, k.text);
        };
        let row = rowed(key.title);
        if (row.squeezed && !k.earlier && key.title !== "") {
            // the title left too little room for the entries: the entries alone
            out.length = from;
            row = rowed("");
        }
        for (const e of row.entries) {
            const it = key.items[e.i];
            pushKey(out, k, key.key, e.x, cy, it.color, it.ink, it.n);
            written(e.x + after, cy, e.name);
        }
        if (row.mark) {
            written(row.mark.x, cy, row.mark.name);
        }
        settleRow(out, from, row.end, right, k);
        return row.view;
    }
    let titled = title !== "";
    let left = 0;
    let whole: { first: number; shown: number; count: number; seen: Set<number> } | null = null;
    if (lines.length + pinned > rows) {
        // the last row says how many are out of view, where every row leaves it its place
        if (column) {
            if (rows < 2 + pinned) {
                pinned = 0;
                titled = false;
            }
        } else {
            lines = wrapped(wide - 14 - estW("+" + names.length, size));
        }
        const shown = Math.max(rows - (column ? 1 + pinned : 0), 0);
        const count = lines.length;
        const from = shown === 0 ? 0 : Math.min(first, Math.max(count - shown, 0));
        titled = titled && (column || from === 0);
        lines = lines.slice(from, from + shown);
        const seen = new Set<number>();
        for (const l of lines) {
            for (const x of l.items) {
                seen.add(x[1]);
            }
        }
        left = names.length - seen.size;
        whole = shown > 0 ? { first: from, shown, count, seen } : null;
    }
    const used = (pinned + lines.length + (left > 0 && column ? 1 : 0)) * step - 6;
    let cy = (column ? b[1] + (b[3] - high) / 2 + (high - used) * align : b[1] + (b[3] - used) / 2) + tall / 2;
    const named = (x: number) => out.push(key.dress(textW(x, cy, title, size, k.label, "start", 0, 600)));
    if (pinned > 0) {
        named(x0);
        cy += step;
    }
    const top = cy - tall / 2;
    const more = left > 0 ? "+" + left : "";
    let mark = [0, 0, 0, 0];
    lines.forEach((l, n) => {
        const marked = left > 0 && !column && n + 1 === lines.length;
        const gap = l.end > 0 ? 14 : 0;
        const total = marked ? l.end + gap + estW(more, size) : l.end;
        const x = column ? x0 : x0 + (wide - total) * align;
        if (n === 0 && titled && !column) {
            named(x);
        }
        for (const [dx, i] of l.items) {
            const it = key.items[i];
            const shape = key.key === "disc" || (key.key !== "bar" && it.ink === "dash") || it.ink === "" ? key.key : keyOf(it.ink);
            pushKey(out, k, shape, x + dx, cy, it.color, it.ink, it.n);
            if (names[i] !== "") {
                written(x + dx + after, cy, names[i]);
            }
        }
        if (marked) {
            mark = [x + l.end + gap, cy - tall / 2 - 3, estW(more, size), step];
        }
        cy += step;
    });
    if (left > 0 && column) {
        mark = [x0, cy - tall / 2 - 3, estW(more, size), step];
    }
    if (left > 0) {
        written(mark[0], mark[1] + tall / 2 + 3, more);
    }
    if (!whole) {
        return null;
    }
    const { first: from, shown, count, seen } = whole;
    const foot = top + shown * step - 6;
    const rest = key.items.map((it) => it.name).filter((_, i) => !seen.has(i));
    return legendLines(from, shown, count, step, b, legendStrip(b[0] + b[2] - 2, top, foot), mark, k.text, rest);
}
