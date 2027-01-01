// BIcraft Ring (docs/formats/chart-pack.md "Ring"): each category's share of a total as a part of
// a ring, or of a pie when the ring has no hole. The largest part first, from the top and
// clockwise; the smallest past a number of parts are added up under Other. The TypeScript twin of
// crates/render/src/chart_pack/ring.rs.
"use strict";

import { Out, PAD, Prim, beside, cellLabel, cellNum, cellText, compact, describe, dressed, est, highlighted, hlNum, langOf, legend, legendFoot, legendPlace, legendRow, legendTitle, line, lookOfInput, namesOf, optBool, optColor, optEnum, optNum, optText, optionsOf, otherInk, pctLabel, placesOf, poly, rowsOf, shownOr, textIn, unitText } from "./kit";
import { sinCos } from "./arcs";
import { TextOpts } from "./spec";
import { inkOf, inked } from "./runtime/contrast";
import { namedInks } from "./runtime/named";
import { MAX_ROWS, cut, nothing, sums } from "./runtime/cuts";
import { rowColorIn } from "./runtime/fills";
import { formatNumber } from "./runtime/format";
import { casts, outlineOf, roundingOf, wider } from "./runtime/identity";
import { legendFirst, reach } from "./runtime/legend";
import { markOf, marked } from "./runtime/marks";
import { nameIn } from "./runtime/room";
import { aside, sideLegend, sideWidth } from "./runtime/side_legend";
import { word } from "./runtime/strings";
import { Look, color as colorOf, dim, ledBy, minimal, mix, onColor, part, pushCard, textW, valueWeight } from "./runtime/style";

/** Most parts drawn, Other among them, and how many without the setting. */
const MAX_PARTS = 24;
export const PARTS = 8;
/** The parts with a colour setting of their own (`color1` … `color8`). */
export const COLORS = 8;
/** Where the names and the figures are written, and which figures. */
export const PLACES = ["outside", "inside", "legend"];
export const FIGURES = ["share", "value", "both", "none"];
export const MIDDLES = ["total", "largest"];
/** The hole, in percent of the ring's radius. */
export const HOLE = 62;
/** The least radius of a ring. */
const LEAST = 9;
/** What a line from a part to its name takes beside the ring. */
const LEAD = 18;
/** Points of a rounded corner. */
const CORNER = 6;

type Pt = number[];

/** sin and cos of any angle from 0 to 4π, the same in both drawers to the last bit. */
function turnOf(t: number): Pt {
    // (no angle of a ring is as large: what is not one is the top)
    t = t >= 0 && t <= 100 ? t : 0;
    while (t >= 2 * Math.PI) {
        t -= 2 * Math.PI;
    }
    if (t > Math.PI) {
        const [s, c] = sinCos(2 * Math.PI - t);
        return [-s, c];
    }
    return sinCos(Math.max(t, 0));
}

/** The angle whose sine is `x`, for a small one. */
function smallAsin(x: number): number {
    const x2 = x * x;
    return x * (1 + (x2 / 6) * (1 + ((x2 * 9) / 20) * (1 + ((x2 * 25) / 42) * (1 + (x2 * 49) / 72))));
}

/** A part of the ring: from angle `a0` to `a1` (0 at the top, clockwise), between radii `r0` and `r1`, `half` pixels in from both its sides, its corners rounded by `round` pixels. */
class Sector {
    constructor(readonly c: Pt, readonly a0: number, readonly a1: number, readonly r0: number, readonly r1: number, readonly half: number, readonly round: number) {}

    public at(r: number, a: number): Pt {
        const [s, c] = turnOf(a);
        return [this.c[0] + r * s, this.c[1] - r * c];
    }

    /** The whole ring: one part alone. */
    private whole(): boolean {
        return this.a1 - this.a0 >= 2 * Math.PI - 1e-9;
    }

    /** What the gap takes of the angle at radius `r`, on each side: a third of it at most. */
    private side(r: number): number {
        return this.whole() || r <= 0 ? 0 : Math.min(smallAsin(Math.min(this.half / r, 0.5)), (this.a1 - this.a0) / 3);
    }

    /** The point `along` pixels from the start (or, `back`, from the end) at radius `r`. */
    private from(r: number, along: number, back: boolean): Pt {
        const d = this.side(r) + along / Math.max(r, 0.01);
        return this.at(r, back ? this.a1 - d : this.a0 + d);
    }

    /** The points of the arc at radius `r`, `inBy` pixels in from both sides. */
    private arc(r: number, inBy: number, back: boolean): Pt[] {
        const d = this.side(r) + inBy / Math.max(r, 0.01);
        const [a, b] = [this.a0 + d, this.a1 - d];
        const n = Math.min(Math.max(Math.ceil(((b - a) / (2 * Math.PI)) * 96), 1), 96);
        const out: Pt[] = [];
        for (let i = 0; i <= n; i++) {
            out.push(this.at(r, a + ((b - a) * (back ? n - i : i)) / n));
        }
        return out;
    }

    /** The rounding there is room for. */
    private rounding(): number {
        if (this.whole()) {
            return 0;
        }
        const long = (r: number) => ((this.a1 - this.a0 - 2 * this.side(r)) * r) / 2;
        let r = Math.min(this.round, (this.r1 - this.r0) / 2, long(this.r1) * 0.9);
        if (this.r0 > 0) {
            r = Math.min(r, long(this.r0) * 0.95);
        }
        return Math.max(r, 0);
    }

    public points(): Pt[] {
        const q = this.rounding();
        const out: Pt[] = [];
        // a corner: from the side to the arc at the outside, from the arc to the side inside
        const corner = (outer: boolean, back: boolean) => {
            for (let i = 0; i <= CORNER; i++) {
                // 0 on the arc, a quarter turn on the side
                const [s, c] = turnOf(((Math.PI / 2) * (back === outer ? i : CORNER - i)) / CORNER);
                out.push(this.from(outer ? this.r1 - q + q * c : this.r0 + q - q * c, q - q * s, back));
            }
        };
        if (q > 0.4) {
            corner(true, false);
            out.push(...this.arc(this.r1, q, false).slice(1, -1));
            corner(true, true);
        } else {
            out.push(...this.arc(this.r1, 0, false));
        }
        if (this.r0 <= 0) {
            // a pie's part: its point is where its two sides meet
            if (!this.whole()) {
                const span = (this.a1 - this.a0) / 2;
                out.push(this.at(Math.min(this.half / Math.max(turnOf(span)[0], 0.05), this.r1 * 0.3), this.a0 + span));
            }
        } else if (q > 0.4) {
            corner(false, true);
            out.push(...this.arc(this.r0, q, true).slice(1, -1));
            corner(false, false);
        } else {
            out.push(...this.arc(this.r0, 0, true));
        }
        return out;
    }

    /** Whether the box `b` is inside the part, `by` pixels in from its arcs. */
    public holds(b: number[], by: number): boolean {
        const of = (a: number) => {
            const [s, c] = turnOf(a);
            return [s, -c];
        };
        const [u, v] = [of(this.a0), of(this.a1)];
        const wide = this.a1 - this.a0 > Math.PI;
        return [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]].every((p) => {
            const [x, y] = [p[0] - this.c[0], p[1] - this.c[1]];
            const far = Math.sqrt(x * x + y * y);
            const [after, before] = [u[0] * y - u[1] * x >= 0, x * v[1] - y * v[0] >= 0];
            const between = this.whole() || (wide ? after || before : after && before);
            return between && far <= this.r1 - by && far >= this.r0 + by;
        });
    }
}

/** A part: its name, its value, its first row (−1: Other) and its highlighted part. */
interface Part {
    name: string;
    value: number;
    row: number;
    lit: number | null;
}

/** Lays out `{rows: [[category, value]], options}` in a `w`×`h` visual. */
export function layoutRing(input: any, w: number, h: number): Out {
    const o = optionsOf(input);
    const lang = langOf(input);
    let k = lookOfInput(input);
    const out: Out = { prims: [], hits: [], cuts: [] };
    const rows = rowsOf(input, MAX_ROWS);
    const shown = highlighted(input);
    // the values of each category
    const { at: places } = placesOf(rows.map((r) => cellText(r[0])), Infinity);
    let parts: Part[] = [];
    let negative = 0;
    let any = false;
    rows.forEach((r, i) => {
        const n = places.get(cellText(r[0])) as number;
        if (n === parts.length) {
            parts.push({ name: cellLabel(input, 0, r[0]), value: 0, row: i, lit: null });
        }
        const v = cellNum(r[1]);
        if (v !== null) {
            any = true;
            parts[n].value += Math.max(v, 0);
            negative += v < 0 ? 1 : 0;
        }
        const l = hlNum(input, i);
        if (l !== null && l > 0) {
            parts[n].lit = (parts[n].lit || 0) + l;
        }
    });
    cut(out.cuts as any[], "Negative values not drawn: {0}", negative);
    sums(out.cuts as any[], input, rows.length > 1);
    parts = parts.filter((p) => p.value > 0 && isFinite(p.value));
    const total = parts.reduce((a, p) => a + p.value, 0);
    if (parts.length === 0 || !isFinite(total)) {
        nothing(out.cuts as any[], any);
        return out;
    }
    // the largest first; those past the number of parts are one, Other
    const most = Math.floor(optNum(o, "maxParts", 2, MAX_PARTS, PARTS));
    let other: Part[] = [];
    if (parts.length > most) {
        const rest = parts.map((_, i) => i).sort((a, b) => parts[b].value - parts[a].value || a - b).slice(most - 1);
        const sum: Part = { name: `${word(lang, "Other")} (${rest.length})`, value: 0, row: -1, lit: null };
        for (const i of rest) {
            const l = parts[i].lit;
            sum.value += parts[i].value;
            sum.lit = l === null ? sum.lit : (sum.lit || 0) + l;
        }
        const gone = new Set(rest);
        parts = parts.filter((_, i) => !gone.has(i));
        other = [sum];
    }
    if (optEnum(o, "sort", ["largest", "data"], "largest") === "largest") {
        // (a stable sort: ties stay in the data's order)
        parts.sort((a, b) => b.value - a.value);
    }
    parts = parts.concat(other);
    k = ledBy(k, parts.map((p) => p.name));
    const byName = namedInks(k);
    const base = optColor(o, "partFill", "");
    const colors = parts.map((p, i) => {
        if (p.row < 0) {
            return otherInk(k);
        }
        const own = base === "" ? colorOf(k, i) : base;
        return rowColorIn(input.fills, "colors.default", p.row) || byName(p.name, i < COLORS ? optColor(o, "color" + (i + 1), own) : own);
    });
    pushCard(out.prims, k, w, h);
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 24, k.value), k.label);
    const tg = textIn(input, "legend", k.name, k.label);
    // the figure of a part
    const format = input && Array.isArray(input.formats) && typeof input.formats[1] === "string" ? Array.from(input.formats[1] as string).slice(0, 200).join("") : "";
    const greatest = parts.reduce((a, p) => Math.max(a, p.value), 0);
    const write = (v: number, most: number) => {
        const plain = format.trim() === "" ? compact(v, null, lang) : formatNumber(v, format, lang);
        // (the decimals of the labels are the shares': those of the values are their format's)
        return tl.units === null ? plain : unitText(tl, v, most, lang, plain);
    };
    const share = (v: number) => {
        v = 100 * (v / total);
        // (a small part is no zero)
        return pctLabel(v, tl.decimals !== null ? tl.decimals : v < 1 ? 1 : 0, lang);
    };
    const figures = optEnum(o, "labelFigures", FIGURES, "share");
    const figure = (p: Part) => (figures === "none" ? "" : figures === "value" ? write(p.value, greatest) : figures === "both" ? `${write(p.value, greatest)} (${share(p.value)})` : share(p.value));
    const named = optBool(o, "labelNames", true);
    const on = shownOr(tl, optBool(o, "showLabels", true)) && (named || figures !== "none");
    let place = optEnum(o, "labelPlace", PLACES, "outside");
    // the ring among its names, or the names in a legend when they leave it no room
    const [wn, wv] = [wider(k, "names"), wider(k, "values")];
    const [ns, vs] = nameAndValue(k, tl);
    const high = Math.max(ns, vs) * 1.3;
    const lines = parts.map((p) => [named ? p.name : "", figure(p)]);
    const widest = lines.reduce((a, l) => Math.max(a, est(l[0], ns) * wn), 0) + lines.reduce((a, l) => Math.max(a, figureWide(l[1], vs) * wv), 0) + 6;
    const room = Math.min(widest, w * 0.3) + LEAD;
    if (k.pass === "chart" && place === "outside") {
        // (its names are in a legend, in its own zone)
        place = "legend";
    }
    if (on && place === "outside") {
        const r = Math.min((w - 2 * PAD) / 2 - room, (h - 2 * PAD) / 2 - high / 2);
        // half of what the ring would have alone, and a line for each part at a side
        if (r < 0.5 * ((Math.min(w, h) - 2 * PAD) / 2) || Math.ceil(parts.length / 2) * high > h - PAD) {
            place = "legend";
        }
    }
    let [ax, ay, aw, ah] = [0, 0, w, h];
    if (shownOr(tg, true) && on && place !== "outside") {
        const at = legendPlace(input, legendSide(w, h), w, h);
        // a name is cut before its figure is
        const written = (room: number) =>
            parts.map((p, i) => {
                const [name, figure] = lines[i];
                if (place !== "legend" || figure === "") {
                    return p.name;
                }
                const n = name === "" ? "" : nameIn(name, tg.set.size, room - est("  " + figure, tg.set.size));
                return n === "" ? figure : `${n}  ${figure}`;
            });
        if (at !== "") {
            const title = legendTitle(input, 0);
            // a column stands beside the ring's middle, and may take what the ring leaves it
            const all = written(Infinity);
            if (k.pass === "key") {
                const figures = (i: number) => place === "legend" && lines[i][1] !== "";
                describe(out, k, at, title, all.map((s, i) => (figures(i) ? lines[i][0] : s)), colors, tg, "bar", (i) => ({ kind: "hatch", n: i }));
                if (out.key) {
                    out.key.round = true;
                    out.key.tails = lines.map((l, i) => (!figures(i) ? "" : l[0] === "" ? l[1] : "  " + l[1]));
                }
            }
            const wide = (w: number) => sideWidth(title, all, "bar", tg.set.size, w);
            const side = aside(at) ? Math.max(wide(w), Math.min(wide(1e4), Math.floor(w - h))) : 0;
            if (side > 0) {
                const look = Object.assign({}, k, { align: k.align === null ? 0.5 : k.align });
                const view = sideLegend(out.prims, look, at, side, title, written(side - PAD - 3 - reach("bar")), colors, "bar", tg.set.size, k.label, w, h, (p) => dressed(p, tg), (i) => ({ kind: "hatch", n: i }), legendFirst(input ? input.legendFirst : 0));
                out.legend = view === null ? undefined : view;
                beside(out, at, side);
            }
            aw -= side;
            // (the ring moves itself: what is read from right to left counts from its place)
            ax = out.moved ? out.moved.by : 0;
            out.moved = undefined;
            if (side === 0) {
                const row = legendRow(k, tg);
                legend(out, input, k, title, written(140), colors, PAD, at === "Bottom" ? legendFoot(k, tg, h) : PAD + 4, w - PAD, tg, "hatch", 0, "bar");
                ah -= row;
                ay = at === "Bottom" ? 0 : row;
            }
        }
    }
    if (place === "outside" && on) {
        ax += room;
        aw -= 2 * room;
        ay += high / 2;
        ah -= high;
    }
    const r1 = (Math.min(aw, ah) - 2 * PAD) / 2;
    if (!(r1 >= LEAST)) {
        return out;
    }
    const c = [ax + aw / 2, ay + ah / 2];
    const from = out.prims.length;
    // an outline is drawn over the part's edge: the part is smaller by half of it
    const hole = optNum(o, "innerRadius", 0, 95, HOLE) / 100;
    const r0 = r1 * hole < 3 ? 0 : r1 * hole;
    const edge = Math.min(outlineOf(k), (r1 - r0) / 3) / 2;
    const gap = parts.length > 1 ? Math.min(optNum(o, "gap", 0, 20, minimal(k) ? 1 : 2), r1 / 6) : 0;
    const start = (optNum(o, "startAngle", 0, 360, 0) / 180) * Math.PI;
    const thick = r1 - r0;
    const own = optNum(o, "corner", 0, 100, -100) / 100;
    const corner = own >= 0 ? own : roundingOf(k);
    const round = corner !== null ? (corner * thick) / 2 : k.rounded ? 3 : 0;
    let before = 0;
    const sectors = parts.map((p) => {
        const a0 = start + 2 * Math.PI * (before / total);
        before += p.value;
        return new Sector(c, a0, start + 2 * Math.PI * (before / total), r0 > 0 ? r0 + edge : 0, r1 - edge, gap / 2 + edge, round);
    });
    // the shadows lie under every part, not on the one before
    if (casts(k)) {
        sectors.forEach((s, i) => out.prims.push(marked(poly(s.points(), colors[i], 1), "under")));
    }
    parts.forEach((p, i) => {
        const s = sectors[i];
        const extra: any = { part: i, share: p.value / total, value: p.value };
        if (p.row < 0) {
            extra.other = p.name;
        }
        out.hits.push(Object.assign({ row: p.row, prim: out.prims.length }, extra));
        const drawn = marked(poly(s.points(), colors[i], 1), "tile");
        if (!shown) {
            out.prims.push(inked(drawn, "hatch", i));
            return;
        }
        out.prims.push(inked(dim(drawn), "empty"));
        // the highlighted part from its start, over the dimmed one
        const v = part(p.value, p.lit);
        if (v !== null) {
            const lit = new Sector(s.c, s.a0, s.a0 + (s.a1 - s.a0) * (v / p.value), s.r0, s.r1, s.half, s.round);
            out.hits.push(Object.assign({ row: p.row, prim: out.prims.length }, extra));
            out.prims.push(inked(marked(poly(lit.points(), colors[i], 1), "tile"), "hatch", i));
        }
    });
    middle(out, input, k, tl, parts, c, r0, shown, total, write);
    if (on && place === "outside") {
        outside(out, k, tl, lines, sectors, w, h, r1, high);
    } else if (on && place === "inside") {
        sectors.forEach((s, i) => {
            // the figure where the part is wide enough for it
            const t = lines[i][1] === "" ? lines[i][0] : lines[i][1];
            const wide = figureWide(t, vs) * wv;
            const p = s.at(s.r0 > 0 ? (s.r0 + s.r1) / 2 : s.r1 * 0.66, (s.a0 + s.a1) / 2);
            if (t !== "" && s.holds([p[0] - wide / 2, p[1] - vs / 2, p[0] + wide / 2, p[1] + vs / 2], 2)) {
                out.prims.push(valueText(k, tl, p, t, vs, onColor(k, colors[i], colors[i]), "middle"));
            }
        });
    }
    // read from right to left, the parts still go clockwise
    out.kept = [{ from, to: out.prims.length, cx: c[0] }];
    if (k.id) {
        // the value of the part that stands out, and its colour in the legend
        out.rows = (l) =>
            l.map((r) => {
                const h = out.hits.filter((x) => x.row === r.row)[0];
                const mine = (p: Prim) => markOf(p) === "swatch" && (inkOf(p) || { n: -1 }).n === h.part;
                return Object.assign({}, r, { value: h.value, with: out.prims.map((p, i) => (mine(p) ? i : -1)).filter((i) => i >= 0) });
            });
    }
    return out;
}

/** Where the legend stands without the setting: beside the ring where its names are read there. */
export function legendSide(w: number, h: number): string {
    return w > h && w >= 240 ? "Right" : "Bottom";
}

/** The width of a figure: a percent sign is wider than a letter is taken to be. */
function figureWide(s: string, size: number): number {
    return est(s, size) + (s.split("%").length - 1) * size * 0.31;
}

/** The sizes of a part's name and of its figure: the reader's own size is that of both. */
function nameAndValue(k: Look, tl: TextOpts): number[] {
    return tl.set.size === k.value ? [k.name, k.value] : [tl.set.size, tl.set.size];
}

/** A figure, in the weight of the look's values. */
function valueText(k: Look, tl: TextOpts, p: Pt, s: string, size: number, ink: string, anchor: string): Prim {
    return marked(dressed(textW(p[0], p[1], s, size, ink, anchor, 0, valueWeight(k)), tl), "value");
}

/** A name, in the labels' font. */
function nameText(k: Look, tl: TextOpts, p: Pt, s: string, size: number, anchor: string): Prim {
    return marked(dressed(textW(p[0], p[1], s, size, k.text, anchor, 0, 400), tl), "name");
}

/** The figure in the middle and what it is, where the hole has the room. */
function middle(out: Out, input: any, k: Look, tl: TextOpts, parts: Part[], c: Pt, r0: number, shown: boolean, total: number, write: (v: number, most: number) => string): void {
    const o = optionsOf(input);
    if (!optBool(o, "middle", true) || r0 <= 0) {
        return;
    }
    let [figure, name] = ["", ""];
    if (optEnum(o, "middleFigure", MIDDLES, "total") === "largest") {
        const p = parts.reduce((a, b) => (b.value > a.value ? b : a));
        figure = pctLabel(100 * (p.value / total), tl.decimals || 0, langOf(input));
        name = p.name;
    } else {
        // under another visual's selection, what is highlighted
        figure = write(shown ? parts.reduce((a, p) => a + Math.min(p.lit || 0, p.value), 0) : total, total);
        name = namesOf(input, [1]);
    }
    name = optText(o, "middleText", 200).trim() || name;
    // the width of the hole where the figure stands
    const size = Math.floor(Math.min((2 * r0 * 0.82) / Math.max(figureWide(figure, 1) * wider(k, "values"), 0.1), r0 * 0.56, 72));
    if (size < 9) {
        return;
    }
    const ns = Math.min(k.name, size);
    const below = nameIn(name, ns, (2 * r0 * 0.66) / wider(k, "names"));
    const two = below !== "" && size / 2 + ns * 1.5 <= r0 * 0.7;
    const y = c[1] - (two ? ns * 0.62 : 0);
    out.prims.push(valueText(k, tl, [c[0], y], figure, size, tl.set.color, "middle"));
    if (two) {
        out.prims.push(nameText(k, tl, [c[0], y + size * 0.5 + ns * 0.75], below, ns, "middle"));
    }
}

/** The names and figures beside the ring, each at the end of a line from its part: those of a side one under the other, the smallest left out where they have no room. */
function outside(out: Out, k: Look, tl: TextOpts, lines: string[][], sectors: Sector[], w: number, h: number, r1: number, high: number): void {
    const [ns, vs] = nameAndValue(k, tl);
    const [wn, wv] = [wider(k, "names"), wider(k, "values")];
    const ink = mix(k.text, k.surface, 0.35);
    const span = (i: number) => sectors[i].a1 - sectors[i].a0;
    for (const right of [true, false]) {
        const l: { i: number; p: Pt; y: number }[] = [];
        sectors.forEach((s, i) => {
            const m = (s.a0 + s.a1) / 2;
            const p = s.at(r1 + 2, m);
            if (p[0] >= s.c[0] === right) {
                l.push({ i, p, y: s.at(r1 + 10, m)[1] });
            }
        });
        const most = Math.max(Math.floor((h - 2) / high), 0);
        while (l.length > most) {
            let small = 0;
            l.forEach((x, n) => {
                small = span(x.i) <= span(l[small].i) ? n : small;
            });
            l.splice(small, 1);
        }
        l.sort((a, b) => a.y - b.y || a.i - b.i);
        // each at least a line under the one before, then up from the foot
        let top = 1 + high / 2;
        for (const x of l) {
            x.y = Math.max(x.y, top);
            top = x.y + high;
        }
        let foot = h - 1 - high / 2;
        for (const x of l.slice().reverse()) {
            x.y = Math.min(x.y, foot);
            foot = x.y - high;
        }
        const way = right ? 1 : -1;
        // the figures of a side stand in one column, the names beside it
        const column = l.reduce((a, x) => Math.max(a, figureWide(lines[x.i][1], vs) * wv), 0);
        for (const { i, p, y } of l) {
            const elbow = sectors[i].c[0] + way * (r1 + LEAD - 8);
            const x = elbow + way * 6;
            const room = right ? w - 2 - x : x - 2;
            const after = column > 0 ? column + 6 : 0;
            const figure = lines[i][1];
            const name = nameIn(lines[i][0], ns, Math.max(room - after, 0) / wn);
            if (name === "" && (figure === "" || column > room)) {
                continue;
            }
            out.prims.push(line(p[0], p[1], elbow, y, ink, 1));
            out.prims.push(line(elbow, y, elbow + way * 3, y, ink, 1));
            const anchor = right ? "start" : "end";
            if (name !== "") {
                out.prims.push(nameText(k, tl, [x + way * after, y], name, ns, anchor));
            }
            if (figure !== "") {
                out.prims.push(valueText(k, tl, [x, y], figure, vs, tl.set.color, anchor));
            }
        }
    }
}
