// Zones coloured by thresholds (docs/formats/chart-pack.md "Threshold zones"): up to four thresholds on
// each axis of the Scatter+ cut its plot in zones, each with a colour, an opacity, a name and the points
// in it. The fills, the lines, the names in the zones or in rows of their own, and the edge that keeps a
// point readable over them. The Line / Area+ has zones between two values or two dates (`Spans`). The
// TypeScript twin of crates/render/src/chart_pack/bands.rs.
"use strict";

import { Out, Prim, cellNum, cellText, dashes, dressed, est, fit, fmtFixed, lerpColor, localNum, optBool, optColor, optEnum, optNum, optText, otherInk, pctLabel, r2, rect, text } from "./kit";
import { Clear } from "./runtime/clear";
import { inkOf, inked } from "./runtime/contrast";
import { LegendView } from "./runtime/legend";
import { nameIn } from "./runtime/room";
import { Look, color, contrast, mix, onColor, seen, textW } from "./runtime/style";
import { TextOpts } from "./spec";

/** Most thresholds on one axis, and the zones they make on two. */
export const MAX_THRESHOLDS = 4;
export const MAX_ZONES = (MAX_THRESHOLDS + 1) * (MAX_THRESHOLDS + 1);
/** The ends and the middle of the scale from bad to good. */
const SCALE = ["#D64545", "#E0A100", "#2E9E5B"];
/** The least contrast of a mark over what is under it. */
const SEEN = 3;
/** The height of a row of the zones' names over the plot, and most rows. */
const ROW = 18;
const ROWS = 3;
/** The width of a swatch and what follows it, and the gap between two names. */
const KEY = 14;
const GAP = 14;

/** What a threshold stands at, in the options and in the format pane. */
export const KINDS = ["none", "value", "average", "median", "percentile"];

/** The linear interpolation quantile `q` of sorted values. */
export function quantile(s: number[], q: number): number {
    if (s.length === 0) {
        return 0;
    }
    const pos = q * (s.length - 1);
    const lo = Math.floor(pos);
    const hi = Math.min(lo + 1, s.length - 1);
    return s[lo] + (s[hi] - s[lo]) * (pos - lo);
}

/** A zone: what is between two thresholds of each axis. */
export interface Zone {
    color: string;
    opacity: number;
    /** Its name, else its number. */
    label: string;
    named: boolean;
    /** The input's rows of its points. */
    rows: number[];
}

/** The thresholds of `axis` ("x" or "y") in order, the measures' first (the input's `limits`), over the drawn points (their `rows` and `values`), and how many are left out: a measure that is not one number, and those past the fourth. */
export function thresholds(input: any, o: any, axis: string, rows: number[], values: number[]): { at: number[]; left: number } {
    let at: number[] = [];
    let left = 0;
    const given = input && input.limits && Array.isArray(input.limits[axis]) ? input.limits[axis] : [];
    for (const list of given.slice(0, 2 * MAX_THRESHOLDS)) {
        let one: number | null = null;
        let same = true;
        for (const r of rows) {
            const v = cellNum(Array.isArray(list) ? list[r] : null);
            if (v !== null) {
                same = same && (one === null || one === v);
                one = v;
            }
        }
        if (one !== null && same && Math.abs(one) <= 1e15) {
            at.push(one);
        } else {
            left++;
        }
    }
    const sorted = values.slice().sort((a, b) => a - b);
    for (let i = 1; i <= MAX_THRESHOLDS; i++) {
        const kind = optEnum(o, `${axis}At${i}`, KINDS, "none");
        const key = `${axis}Value${i}`;
        if (kind === "value") {
            at.push(optNum(o, key, -1e15, 1e15, 0));
        } else if (kind === "average") {
            at.push(values.reduce((a, b) => a + b, 0) / Math.max(values.length, 1));
        } else if (kind === "median") {
            at.push(quantile(sorted, 0.5));
        } else if (kind === "percentile") {
            at.push(quantile(sorted, optNum(o, key, 0, 100, 50) / 100));
        }
    }
    left += Math.max(at.length - MAX_THRESHOLDS, 0);
    at = at.slice(0, MAX_THRESHOLDS).sort((a, b) => a - b);
    return { at, left };
}

/** What measures say of the zones, each of the zone of its place in the well: a name, a colour (`#RRGGBB`); "" where it says nothing. `left`: those left out, a text that is not the same for every point or that is no colour. */
export interface Told {
    names: string[];
    colors: string[];
    left: number;
}

/** What the measures of the input's `limits` say of the zones, over the drawn points (their `rows`). */
export function toldOf(input: any, rows: number[]): Told {
    let left = 0;
    const read = (key: string, ok: (s: string) => boolean): string[] => {
        const lists: any[] = input && input.limits && Array.isArray(input.limits[key]) ? input.limits[key] : [];
        return lists.slice(0, MAX_ZONES).map((list) => {
            const texts = new Set(rows.map((r) => cellText(Array.isArray(list) ? list[r] : null).trim()).filter((s) => s !== ""));
            const one: string = texts.values().next().value || "";
            if (one === "" || (texts.size === 1 && ok(one))) {
                return one;
            }
            left++;
            return "";
        });
    };
    const names = read("names", () => true);
    const colors = read("colors", (s) => /^#[0-9A-Fa-f]{6}$/.test(s));
    return { names, colors, left };
}

/** A colour of the scale from bad (0) to good (1). */
function scaled(t: number): string {
    return t < 0.5 ? lerpColor(SCALE[0], SCALE[1], 2 * t) : lerpColor(SCALE[1], SCALE[2], 2 * t - 1);
}

/** The pixels of a threshold of x (`across`) or of y. */
type At = (across: boolean, v: number) => number;

/** The thresholds of the two axes, in order, and their zones: along x first, then up y. */
export class Bands {
    public readonly zones: Zone[] = [];
    /** The points take the colour of their zone. */
    public readonly points: boolean;
    /** Where the names are: `inside`, `legend` or `none`. */
    private readonly names: string;
    private readonly figure: string;
    private readonly line: string;
    private total = 0;
    /** The axes that go from their high values to the low. */
    private readonly backX: boolean;
    private readonly backY: boolean;
    /** The colour under the zones. */
    private readonly ground: string;
    private readonly edges = new Map<string, string>();

    /** The zones between `xs` and `ys` over the points `at`; `corners` the names of the four quadrants (bottom left, bottom right, top left, top right), for zones without one; what a measure says (`told`) goes before what is set. */
    constructor(o: any, k: Look, private readonly lang: string, public readonly xs: number[], public readonly ys: number[], at: { row: number; x: number; y: number }[], corners: string[] | null, told: Told | null = null) {
        const nx = xs.length;
        const ny = ys.length;
        const across = nx + 1;
        const count = across * (ny + 1);
        const rx = optBool(o, "xLowGood", false);
        const ry = optBool(o, "yLowGood", false);
        // how good a zone is: from 0 to the thresholds' number
        const score = (i: number) => {
            const x = i % across;
            const y = Math.floor(i / across);
            return (rx ? nx - x : x) + (ry ? ny - y : y);
        };
        const how = optEnum(o, "zoneColors", ["scale", "tone", "one"], "scale");
        const base = optColor(o, "zoneColor", color(k, 0));
        const pick = Math.floor(optNum(o, "zonePick", 0, MAX_ZONES, 0));
        let best = pick - 1;
        if (pick < 1 || pick > count) {
            best = 0;
            while (best < count && score(best) !== nx + ny) {
                best++;
            }
        }
        const opacity = optNum(o, "zoneOpacity", 0, 100, 20);
        const four = nx === 1 && ny === 1 ? corners : null;
        this.backX = optBool(o, "xReversed", false);
        this.backY = optBool(o, "yReversed", false);
        for (let i = 0; i < count; i++) {
            const n = i + 1;
            const t = score(i) / Math.max(nx + ny, 1);
            const own = how === "tone" ? mix(k.surface, base, 0.25 + 0.75 * t) : how === "one" ? (i === best ? base : otherInk(k)) : seen(k, scaled(t));
            // (a corner of the plot names what is there, whichever way the axes go)
            const given = (told !== null && Array.from(told.names[i] || "").slice(0, 60).join("")) || optText(o, `zoneName${n}`, 60).trim();
            const name = given === "" && four !== null ? four[i ^ (this.backX ? 1 : 0) ^ (this.backY ? 2 : 0)] : given;
            this.zones.push({
                color: (told !== null && (told.colors[i] || "").toUpperCase()) || optColor(o, `zoneColor${n}`, own),
                opacity: r2(optNum(o, `zoneOpacity${n}`, 0, 100, opacity) / 100),
                named: name !== "",
                label: name !== "" ? name : this.whole(n),
                rows: [],
            });
        }
        const under = k.card ? k.surface : k.back;
        this.points = optBool(o, "zonePoints", false);
        this.names = optEnum(o, "zoneNames", ["inside", "legend", "none"], "inside");
        this.figure = optEnum(o, "zoneCount", ["share", "count", "none"], "share");
        this.line = optColor(o, "zoneLine", k.text);
        this.ground = mix(under, optColor(o, "plotColor", under), 1 - optNum(o, "plotTransparency", 0, 100, 0) / 100);
        for (const q of at) {
            this.total++;
            this.zones[this.zone(q.x, q.y)].rows.push(q.row);
        }
    }

    private whole(n: number): string {
        return localNum(fmtFixed(n, 0), this.lang);
    }

    /** The zone of a point: one on a threshold is in the zone after it, to the right or above. */
    public zone(x: number, y: number): number {
        const past = (l: number[], v: number) => l.filter((t) => v >= t).length;
        return past(this.ys, y) * (this.xs.length + 1) + past(this.xs, x);
    }

    /** The outline a point of zone `i` needs to be seen over it: `edge`, the one it has ("" for none), when it or the fill `c` at `opacity` stands out, else `edge` or `c` nearer to the texts' colour. */
    public edge(k: Look, i: number, c: string, opacity: number, edge: string): string {
        const key = i + c + edge;
        const known = this.edges.get(key);
        if (known !== undefined) {
            return known;
        }
        const z = this.zones[i];
        const under = mix(this.ground, z.color, z.opacity);
        const stands = (x: string) => contrast(x, under) >= SEEN;
        let found = edge;
        if (!(stands(mix(under, c, opacity)) || (edge !== "" && stands(edge)))) {
            found = onColor(k, under, under);
            for (let t = 10; t >= 0; t--) {
                const m = mix(edge === "" ? c : edge, k.label, t / 10);
                found = stands(m) ? m : found;
            }
        }
        this.edges.set(key, found);
        return found;
    }

    /** The boxes of the zones in the plot `[x0, y0, x1, y1]`; one outside the plot is empty. */
    private boxes(plot: number[], at: At): number[][] {
        const [x0, y0, x1, y1] = plot;
        const edges = (l: number[], across: boolean, from: number, to: number) => {
            const lo = Math.min(from, to);
            const hi = Math.max(from, to);
            return [from].concat(l.map((t) => Math.min(Math.max(at(across, t), lo), hi)), [to]);
        };
        const xs = this.backX ? edges(this.xs, true, x1, x0) : edges(this.xs, true, x0, x1);
        const ys = this.backY ? edges(this.ys, false, y0, y1) : edges(this.ys, false, y1, y0);
        const out: number[][] = [];
        for (let j = 1; j < ys.length; j++) {
            for (let i = 1; i < xs.length; i++) {
                out.push([Math.min(xs[i - 1], xs[i]), Math.min(ys[j - 1], ys[j]), Math.max(xs[i - 1], xs[i]), Math.max(ys[j - 1], ys[j])]);
            }
        }
        return out;
    }

    /** Fills the zones; returns their boxes. */
    public fill(p: Prim[], plot: number[], at: At): number[][] {
        const boxes = this.boxes(plot, at);
        this.zones.forEach((z, i) => {
            const [a, b, c, d] = boxes[i];
            if (c - a > 0 && d - b > 0 && z.opacity > 0) {
                const q = rect(a, b, c - a, d - b, z.color, z.opacity);
                q.role = "plot";
                p.push(q);
            }
        });
        return boxes;
    }

    /** The thresholds' dashed lines, each once, those inside the axes `x` and `y` (their two ends). */
    public lines(p: Prim[], plot: number[], at: At, x: number[], y: number[]): void {
        const [x0, y0, x1, y1] = plot;
        const once = (l: number[], ends: number[]) => l.filter((t, i) => t >= ends[0] && t <= ends[1] && (i === 0 || l[i - 1] !== t));
        for (const t of once(this.xs, x)) {
            dashes(p, [[at(true, t), y0], [at(true, t), y1]], this.line, 1, 4, 3);
        }
        for (const t of once(this.ys, y)) {
            dashes(p, [[x0, at(false, t)], [x1, at(false, t)]], this.line, 1, 4, 3);
        }
    }

    /** The share or the number of the points of `z` ("" when neither is asked). */
    private count(z: Zone): string {
        return this.figure === "share" ? pctLabel((z.rows.length / Math.max(this.total, 1)) * 100, 0, this.lang) : this.figure === "count" ? this.whole(z.rows.length) : "";
    }

    /** Whether the names are in a legend. */
    public listed(): boolean {
        return this.names === "legend";
    }

    /** Zone `i` in the legend: its number, its name and its points. */
    public entry(i: number): string {
        const z = this.zones[i];
        const count = this.count(z);
        const name = z.named ? `${this.whole(i + 1)}. ${z.label}` : this.whole(i + 1);
        return count === "" ? name : `${name} · ${count}`;
    }

    /** The zones in a legend at the left or right, each in `width` pixels: its name is cut before its count is. */
    public entries(size: number, width: number): string[] {
        return this.zones.map((z, i) => {
            const whole = this.entry(i);
            const after = ` · ${this.count(z)}`;
            return z.named && this.count(z) !== "" && est(whole, size) > width ? nameIn(whole.slice(0, -after.length), size, width - est(after, size)) + after : whole;
        });
    }

    /** The swatch of zone `z`, from `x`, its middle at `cy`. */
    private key(k: Look, z: Zone, x: number, cy: number): Prim {
        const key = rect(x, cy - 5, 10, 10, this.points ? z.color : mix(this.ground, z.color, z.opacity), 1);
        key.stroke = k.text;
        key.sw = 1;
        return inked(key, "empty");
    }

    /** Gives the zones of a column just drawn from primitive `from` on their own swatches; the primitives of each zone's. */
    public inColumn(p: Prim[], k: Look, from: number, first: number): number[][] {
        const parts: number[][] = this.zones.map(() => []);
        let n = first;
        for (let i = from; i < p.length; i++) {
            const ink = p[i].t === "rect" ? inkOf(p[i]) : undefined;
            if (ink && ink.kind === "empty" && n < parts.length) {
                parts[n] = i + 1 < p.length && p[i + 1].t === "text" ? [i, i + 1] : [i];
                p[i] = this.key(k, this.zones[n], p[i].x, p[i].y + 5);
                n++;
            }
        }
        return parts;
    }

    /** The zones' names in rows from (`x0`, `y`) to `right`, in a visual `h` high: the height they take, the primitives of each zone's, and, where they do not all fit, what the reader scrolls: the first shown is `want` (null: another legend scrolls). */
    public rows(p: Prim[], k: Look, x0: number, y: number, right: number, h: number, t: TextOpts, want: number | null): { high: number; parts: number[][]; view: LegendView | null } {
        const parts: number[][] = this.zones.map(() => []);
        const size = t.set.size;
        const high = ROW + Math.max(size - k.name, 0);
        // (the plot keeps the larger part)
        const most = Math.min(Math.max(Math.floor((h - 140) / 2 / high), 0), ROWS);
        if (this.names !== "legend" || most < 1) {
            return { high: 0, parts, view: null };
        }
        // (a name leaves room for the count of those after it)
        const widest = Math.min(right - x0 - KEY - GAP - est("+99", size), 220);
        const n = this.zones.length;
        const texts = this.zones.map((_, i) => fit(this.entry(i), size, widest));
        // the names from `from` on, each with its place and its row, and where the count of the others goes
        const lay = (from: number) => {
            let x = x0;
            let row = 0;
            const l: { i: number; x: number; row: number }[] = [];
            for (let i = from; i < n; i++) {
                const wide = KEY + est(texts[i], size);
                if (x > x0 && x + wide > right && row + 1 < most) {
                    x = x0;
                    row++;
                }
                const after = i + 1 === n && from === 0 ? 0 : GAP + est(`+${n - l.length}`, size);
                if (row + 1 >= most && x > x0 && x + wide + after > right) {
                    return { l, mark: { x, row } };
                }
                l.push({ i, x, row });
                x += wide + GAP;
            }
            return { l, mark: from > 0 ? { x, row } : null };
        };
        let laid = lay(0);
        let view: LegendView | null = null;
        if (laid.mark !== null && want !== null) {
            let last = 1;
            while (last < n && lay(last).l.slice(-1)[0].i + 1 !== n) {
                last++;
            }
            const first = Math.min(want, last);
            laid = first > 0 ? lay(first) : laid;
            const mark = laid.mark || { x: x0, row: 0 };
            const shown = laid.l.length;
            const strip = right - x0;
            const long = Math.min(Math.max((strip * shown) / n, 12), strip);
            view = {
                first,
                last,
                shown,
                count: n,
                step: r2(texts.reduce((a, s) => a + (KEY + est(s, size) + GAP), 0) / n),
                area: [x0, y, strip, high * most + 4].map(r2),
                bar: [x0, y + high * most, strip, 4].map(r2),
                thumb: [r2(((strip - long) * first) / last), r2(long)],
                ink: k.text,
                mark: [mark.x, y + high * mark.row, est(`+${n - shown}`, size), high].map(r2),
                rest: this.zones.map((_, i) => this.entry(i)).filter((_, i) => i < first || i >= first + shown),
                reversed: false,
            };
        }
        const cy = (row: number) => y + high * (row + 0.5);
        for (const e of laid.l) {
            parts[e.i].push(p.length, p.length + 1);
            p.push(this.key(k, this.zones[e.i], e.x, cy(e.row)));
            p.push(dressed(text(e.x + KEY, cy(e.row), texts[e.i], size, k.label, "start"), t));
        }
        if (laid.mark !== null) {
            p.push(dressed(text(laid.mark.x, cy(laid.mark.row), `+${n - laid.l.length}`, size, k.label, "start"), t));
        }
        // (scrolled, the plot stays where it is)
        const rows = view !== null ? most - 1 : Math.max(...laid.l.map((e) => e.row), laid.mark === null ? 0 : laid.mark.row);
        return { high: high * (rows + 1) + 4, parts, view };
    }

    /** The names in their zones (`boxes`), each in the corner away from the middle or at the nearest place of its zone that nothing (`clear`) is under, else on a plate; adds them to `parts`. Returns their boxes. */
    public written(p: Prim[], k: Look, boxes: number[][], clear: Clear, parts: number[][]): number[][] {
        const held: number[][] = [];
        const across = this.xs.length + 1;
        const told = parts.some((l) => l.length > 0);
        // (in a small plot a name on a plate would hide the points)
        const end = (k: number) => Math.max(...boxes.map((b) => b[k]));
        const start = (k: number) => Math.min(...boxes.map((b) => b[k]));
        const small = end(2) - start(0) < 160 || end(3) - start(1) < 60;
        this.zones.forEach((z, i) => {
            const b = boxes[i];
            const count = this.count(z);
            // (over the plot, a name has its zone's number)
            const said = this.names === "legend" && told ? [this.whole(i + 1)] : this.names === "none" || !z.named ? [count] : count === "" ? [z.label] : [`${z.label} · ${count}`, z.label];
            const room = b[2] - b[0] - 8;
            if (b[3] - b[1] < k.tick + 4) {
                return;
            }
            // whole, else without the count, else cut
            const whole = said.filter((s) => est(s, k.tick) <= room)[0];
            const s = whole !== undefined ? whole : nameIn(said[said.length - 1], k.tick, room);
            if (s === "") {
                return;
            }
            const ends = across > 1 && i % across === (this.backX ? 0 : across - 1);
            const low = this.ys.length > 0 && (this.backY ? i + across >= this.zones.length : i < across);
            const at = place(b, ends, low, s, k.tick, clear);
            if (!at.found && small) {
                return;
            }
            if (!at.found) {
                p.push(plateOf(k, at.box));
            }
            parts[i].push(p.length);
            p.push(textW(at.x, at.y, s, k.tick, k.text, ends ? "end" : "start", 0, 600));
            held.push(at.box);
        });
        return held;
    }

    /** A click on a zone's name selects its points. */
    public hits(out: Out, parts: number[][]): void {
        this.zones.forEach((z, i) => {
            if (parts[i].length > 0) {
                out.hits.push({ row: -1, prim: parts[i][0], zone: z.label, n: z.rows.length, rows: z.rows, more: parts[i].slice(1) });
            }
        });
    }
}

/** Most zones of a Line / Area+, and their colours until set. */
export const MAX_SPANS = 4;
export const SPAN_COLORS = ["#2E9E5B", "#E0A100", "#D64545", "#1C8FCC"];

/** A zone of a Line / Area+: between two values, or two dates or values of its axis (`across`); an end left empty is the plot's. */
interface Span {
    across: boolean;
    ends: (number | null)[];
    color: string;
    opacity: number;
    name: string;
}

/** The zones of a Line / Area+. */
export class Spans {
    private readonly list: Span[] = [];
    /** Those that are not drawn: an end that says nothing, or outside the plot. */
    public left = 0;

    /** The zones the options set; `key` a text's place on the axis. */
    constructor(o: any, key: (s: string) => number | null) {
        for (let n = 1; n <= MAX_SPANS; n++) {
            const on = optEnum(o, `zoneOn${n}`, ["none", "values", "axis"], "none");
            if (on === "none") {
                continue;
            }
            const across = on === "axis";
            const [a, b] = ["zoneFrom", "zoneTo"].map((k) => optText(o, k + n, 100).trim());
            const [from, to] = [a, b].map((s) => (s === "" ? null : across ? key(s) : typed(s)));
            if ((a !== "" && from === null) || (b !== "" && to === null)) {
                this.left++;
                continue;
            }
            this.list.push({
                across,
                ends: from !== null && to !== null && to < from ? [to, from] : [from, to],
                color: optColor(o, `zoneColor${n}`, SPAN_COLORS[n - 1]),
                opacity: r2(optNum(o, `zoneOpacity${n}`, 0, 50, 15) / 100),
                name: optText(o, `zoneName${n}`, 60).trim(),
            });
        }
    }

    /** The values the zones are between, which the value axis holds. */
    public values(): number[] {
        const out: number[] = [];
        for (const s of this.list) {
            for (const v of s.across ? [] : s.ends) {
                if (v !== null) {
                    out.push(v);
                }
            }
        }
        return out;
    }

    /** Fills the zones in the plot, `at` the pixels of a place on the axis (true) or of a value, with a dashed line at each end inside it; returns the boxes of those with a name. */
    public fill(p: Prim[], k: Look, plot: number[], at: At): { box: number[]; name: string }[] {
        const [x0, y0, x1, y1] = plot;
        const named: { box: number[]; name: string }[] = [];
        for (const s of this.list) {
            const [lo, hi] = s.across ? [x0, x1] : [y0, y1];
            // (up the plot, the first value is at the foot)
            const [from, to] = s.across ? s.ends : [s.ends[1], s.ends[0]];
            const a = from === null ? lo : at(s.across, from);
            const b = to === null ? hi : at(s.across, to);
            const c = Math.max(a, lo);
            const d = Math.min(b, hi);
            if (d - c < 0.01) {
                this.left++;
                continue;
            }
            const box = s.across ? [c, y0, d, y1] : [x0, c, x1, d];
            if (s.opacity > 0) {
                const q = rect(box[0], box[1], box[2] - box[0], box[3] - box[1], s.color, s.opacity);
                q.role = "plot";
                p.push(q);
            }
            for (const v of [a, b].filter((v) => v > lo + 0.01 && v < hi - 0.01)) {
                dashes(p, s.across ? [[v, y0], [v, y1]] : [[x0, v], [x1, v]], k.text, 1, 2, 3);
            }
            if (s.name !== "") {
                named.push({ box, name: s.name });
            }
        }
        return named;
    }
}

/** Writes the names of the zones `named` of a Line / Area+, each at the nearest place to its zone's top left that nothing is under, else on a plate; the words after them keep clear of them. How many have no room. */
export function spanNames(p: Prim[], k: Look, named: { box: number[]; name: string }[], clear: Clear): number {
    let left = 0;
    for (const { box, name } of named) {
        const s = nameIn(name, k.tick, box[2] - box[0] - 8);
        if (s === "" || box[3] - box[1] < k.tick + 4) {
            left++;
            continue;
        }
        const at = place(box, false, false, s, k.tick, clear);
        if (!at.found) {
            p.push(plateOf(k, at.box));
        }
        p.push(textW(at.x, at.y, s, k.tick, k.text, "start", 0, 600));
        clear.mark(at.box);
    }
    return left;
}

/** A number as it is typed, with a point or a comma. */
export function typed(s: string): number | null {
    const x = s === "" ? NaN : Number(s.replace(",", "."));
    return isFinite(x) && Math.abs(x) <= 1e15 ? x : null;
}

/** A plate of the surface's colour behind a text that lies over marks. */
export function plateOf(k: Look, b: number[]): Prim {
    const plate = rect(b[0] - 2, b[1] - 1, b[2] - b[0] + 4, b[3] - b[1] + 2, k.surface, 0.9);
    plate.rx = 3;
    plate.role = "pill";
    return plate;
}

/** Where text `s` goes in box `b`: from its left, or its right (`ends`), top or foot (`low`) corner along the edge, then line by line; its box, and whether nothing (`clear`) is under it. */
function place(b: number[], ends: boolean, low: boolean, s: string, size: number, clear: Clear): { x: number; y: number; box: number[]; found: boolean } {
    const wide = est(s, size);
    const half = size / 2 + 1;
    const side = Math.min((b[2] - b[0] - wide) / 2, 6);
    const edge = Math.min((b[3] - b[1]) / 2, 8);
    const x0 = ends ? b[2] - side : b[0] + side;
    const y0 = low ? b[3] - edge : b[1] + edge;
    const across = ends ? -12 : 12;
    const down = low ? -7 : 7;
    const boxed = (x: number, y: number) => {
        const a = ends ? x - wide : x;
        return [a - 2, y - half, a + wide + 2, y + half];
    };
    for (let row = 0; row < 12; row++) {
        for (let step = 0; step < 40; step++) {
            const x = x0 + across * step;
            const y = y0 + down * row;
            const at = boxed(x, y);
            if ((row > 0 && (at[1] < b[1] || at[3] > b[3])) || (step > 0 && (at[0] < b[0] || at[2] > b[2]))) {
                break;
            }
            if (clear.free(at)) {
                return { x, y, box: at, found: true };
            }
        }
    }
    return { x: x0, y: y0, box: boxed(x0, y0), found: false };
}
