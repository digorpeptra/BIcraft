// BIcraft's visual runtime (docs/formats/visual-identity.md "Icons"): an icon that goes with a value. The
// label of a value with an icon starts with a tag, private characters as wide as the icon, which the layouts
// measure, cut and place like letters; once the drawing is finished `put` takes the tags out and draws the
// icons where they were, or inside the marks or over the figures. An icon is never drawn over a text, outside
// its mark or outside the visual: it goes before the text does. The TypeScript twin of
// crates/render/src/value_icons.rs, held equal by the engine's tests.
"use strict";

import { Kept } from "./direction";
import { Drawn, FILL, FIRST, Icons, TAG, bare, holdsFor, keyOf, parted } from "./icon_list";
import { Row, emOf } from "./identity";
import { markOf, setting, sideOf } from "./marks";
import { Look, Prim, clipTo, contrast, mix, onColor, r2, widthUnits } from "./style";

/** Most different values of one drawing that are looked at. */
const MAX_SEEN = 5000;
/** The width the layouts give a letter, in parts of the text's size. */
const EM = 0.55;
/** The smallest icon drawn, in pixels. */
const LEAST = 7;
/** The sizes tried where the icons are too large for their lines, in parts of the one asked. */
const SMALLER = [1, 0.85, 0.72];
/** Most pairs of an icon and a primitive looked at: a drawing of more has no icons. */
const MAX_PAIRS = 8000000;
/** Most icons of one drawing. */
const MAX_ICONS = 2000;
/** The steps of the search for a place inside a mark, along each side. */
const STEPS = 12;
/** How much is left of a bar under its icons. */
const PALE = 0.18;

/** What a row of the data has: its names, its figure and the target it is measured against. */
export interface Given {
    names: string[];
    figure: number | null;
    target: number | null;
}

interface Entry {
    name: string;
    icon: Drawn | null;
    rule: Drawn | null;
}

/** The values of one drawing with their icons. */
export interface Table {
    icons: Icons;
    entries: Entry[];
    at: Map<string, number>;
}

/** The tag of each value by its key, and whether it stands in the place of the name. */
export type Tags = Map<string, { tag: string; alone: boolean }>;

/** The icons of `k` for the `rows` of a drawing; null without one. `dated` tells a date from a name. */
export function tableOf(k: Look, rows: () => Given[], dated: (s: string) => boolean): Table | null {
    const icons = k.icons;
    if (!icons) {
        return null;
    }
    const t: Table = { icons, entries: [], at: new Map() };
    // the figure of a value drawn by several rows is none of theirs: it has no icon by a rule
    const figures: { row: Given; n: number }[] = [];
    for (const row of rows()) {
        for (const name of row.names) {
            const key = keyOf(name);
            if (key === "") {
                continue;
            }
            let i = t.at.get(key);
            if (i === undefined) {
                if (t.entries.length >= MAX_SEEN) {
                    continue;
                }
                i = t.entries.length;
                // (a date is a point of an axis, not a value with a name)
                t.entries.push({ name, icon: icons.of.get(key) || (icons.others && !dated(name) ? icons.others : null), rule: null });
                figures.push({ row, n: 0 });
                t.at.set(key, i);
            }
            figures[i].n++;
            figures[i].row = row;
        }
    }
    t.entries.forEach((e, i) => {
        const f = figures[i];
        const v = f.row.figure;
        if (f.n === 1 && v !== null) {
            const r = icons.rules.filter((x) => holdsFor(x, v, f.row.target))[0];
            e.rule = r ? r.icon : null;
        }
    });
    return t;
}

function isBeside(t: Table): boolean {
    return t.icons.place !== "figure" && t.icons.place !== "inside";
}

/** The letters an icon beside a name takes. */
function lettersOf(icons: Icons): number {
    return Math.min(Math.max(Math.ceil((icons.size + icons.gap) / EM - 1e-9), 2), 20);
}

/** What the label of value `i` starts with; "" for one without an icon beside it. */
function tagOf(t: Table, i: number): string {
    const e = t.entries[i];
    const n = (e.icon && isBeside(t) ? 1 : 0) + (e.rule ? 1 : 0);
    return n === 0 ? "" : TAG + String.fromCharCode(FIRST + i) + FILL.repeat(n * lettersOf(t.icons) - 2);
}

/** The tags of its values. */
export function tagsOf(t: Table): Tags {
    const out: Tags = new Map();
    t.at.forEach((i, key) => {
        const tag = tagOf(t, i);
        if (tag !== "") {
            out.set(key, { tag, alone: t.icons.place === "instead" && t.entries[i].icon !== null });
        }
    });
    return out;
}

/** `label`, that of the text `name`, with its tag. */
export function tagged(tags: Tags | null | undefined, name: string, label: string): string {
    const l = tags ? tags.get(keyOf(name)) : undefined;
    return l ? (l.alone ? l.tag : l.tag + label) : label;
}

/** `v`, a layout's hits or its legend, without tags. */
export function untagged(v: any): any {
    if (typeof v === "string") {
        return v.indexOf(TAG) >= 0 ? bare(v) : v;
    }
    if (Array.isArray(v)) {
        return v.map(untagged);
    }
    if (v && typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype) {
        const out: any = {};
        for (const k of Object.keys(v)) {
            out[k] = untagged(v[k]);
        }
        return out;
    }
    return v;
}

/** A name and what a legend writes after it, two spaces further (its figure). */
function tailed(s: string): [string, string] {
    const gap = s.indexOf("  ");
    return gap < 0 ? [s, ""] : [s.slice(0, gap), s.slice(gap)];
}

function isCut(s: string): boolean {
    return s.charAt(s.length - 1) === "…";
}

/** Whether the drawing `tags` were given to holds the names of the one `without`: as many, and as many whole. */
export function keepsNames(t: Table, tags: Prim[], without: Prim[]): boolean {
    const [a, b] = [namedIn(t, tags), namedIn(t, without)];
    return a[0] >= b[0] && a[1] >= b[1];
}

/** How many names of values with an icon beside them the drawing `prims` holds, and how many are whole: tagged in one, by their letters in the one laid out without a tag. */
function namedIn(t: Table, prims: Prim[]): number[] {
    const whole = (s: string): boolean | null => {
        if (s.indexOf(TAG) >= 0) {
            const p = parted(s);
            const [after, tail] = tailed(p.after);
            const e = p.value >= 0 ? t.entries[p.value] : undefined;
            // (one cut for its icon alone takes its room back)
            return !isCut(after) || widthUnits(p.before) + (e ? widthUnits(e.name) : 0) + widthUnits(tail) <= widthUnits(s);
        }
        // (a legend may write the figure after the name)
        const short = tailed(s)[0];
        for (const x of [s, short]) {
            const i = t.at.get(keyOf(x));
            if (i !== undefined) {
                return tagOf(t, i) !== "" ? true : null;
            }
        }
        const start = isCut(short) ? keyOf(short.slice(0, -1)) : "";
        return start !== "" && t.entries.some((e, i) => keyOf(e.name).indexOf(start) === 0 && tagOf(t, i) !== "") ? false : null;
    };
    const l = prims.map((p) => (p.t === "text" ? whole(p.text) : null)).filter((x) => x !== null);
    return [l.length, l.filter((x) => x === true).length];
}

// ---------------------------------------------------------------------------------------------
// The boxes
// ---------------------------------------------------------------------------------------------

/** The width of a text as fonts draw it, in parts of its size. */
function snug(s: string): number {
    let n = 0;
    for (const c of Array.from(s)) {
        n += /[ijlI.,:;'|!]/.test(c) ? 0.27 : /[ftr()[\]\-/ "]/.test(c) ? 0.36 : /[mwMW%@]/.test(c) ? 0.87 : /[0-9]/.test(c) ? 0.56 : /[A-Z]/.test(c) ? 0.66 : widthUnits(c) > 1 ? 1 : 0.54;
    }
    return n;
}

function meet(a: number[], b: number[]): boolean {
    return a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
}

/** The way a text is read, for one level or upright. */
function wayOf(rotate: number): number[] | null {
    return rotate === 0 ? [1, 0] : rotate === -90 ? [0, -1] : rotate === 90 ? [0, 1] : null;
}

/** The width of text `p` as it is drawn. */
function wideOf(p: Prim): number {
    return snug(p.text) * p.size * (emOf(p.family || "", p.weight || 400) / EM) + Math.max(widthUnits(p.text) * (p.spacing || 0), 0);
}

/** The box of a text, null for another primitive. */
function boxOf(p: Prim): number[] | null {
    if (p.t !== "text" || p.text === "") {
        return null;
    }
    const wide = wideOf(p);
    const from = p.anchor === "start" ? 0 : p.anchor === "end" ? -wide : -wide / 2;
    const half = p.size / 2;
    const u = wayOf(p.rotate);
    if (!u) {
        // (a slanted one: all it may reach)
        return [p.x - wide, p.y - wide, p.x + wide, p.y + wide];
    }
    if (u[0] > 0) {
        return [p.x + from, p.y - half, p.x + from + wide, p.y + half];
    }
    const [a, b] = [p.y + u[1] * from, p.y + u[1] * (from + wide)];
    return [p.x - half, Math.min(a, b), p.x + half, Math.max(a, b)];
}

/** An icon that waits for its place to be free: its box, the colour of its text and of its value's mark, the primitive it goes with, and that one without it. */
interface Asked {
    icon: Drawn;
    at: number[];
    ink: string;
    mark: string;
    with: number;
    back: { p: Prim; box: number[] } | null;
}

/** Takes the tags out of the drawing `prims`, `w` by `h`, of look `k` and draws the icons of `t`: `rows` the rows drawn, `kept` what stays as it is when the visual is read from right to left. */
export function put(prims: Prim[], k: Look, t: Table, w: number, h: number, rows: Row[], kept?: Kept[]): void {
    const marks = marksOf(prims, rows, t);
    let asked: Asked[] = [];
    // the names that keep no room for theirs
    let cut = 0;
    const capitals = setting(k.id, "names", "capitals", false);
    for (let i = 0; i < prims.length; i++) {
        cut += beside(prims, i, t, marks, capitals, asked) ? 1 : 0;
    }
    if (t.icons.place === "figure") {
        overFigures(prims, k, t, rows, marks, asked);
    } else if (t.icons.place === "inside") {
        insideMarks(prims, k, t, rows, marks, asked);
    }
    asked = asked.slice(0, MAX_ICONS);
    const texts: { i: number; box: number[] }[] = [];
    prims.forEach((p, i) => {
        const box = boxOf(p);
        if (box) {
            texts.push({ i, box });
        }
    });
    const few = asked.length * Math.max(prims.length, asked.length) <= MAX_PAIRS;
    // all of one size: smaller together where the lines are too close for them
    let best: { l: (number[] | null)[]; n: number } = { l: [], n: 0 };
    for (const part of SMALLER) {
        const l = placed(asked, part, texts, w, h, few);
        const n = l.filter((x) => x !== null).length;
        if (n > best.n || best.l.length === 0) {
            best = { l, n };
        }
        if (best.n === asked.length) {
            break;
        }
    }
    // a few icons among names that have none would look like a choice
    const lonely = isBeside(t) && best.n * 3 < (asked.length + cut) * 2;
    const out: { l: Prim[]; with: number }[] = [];
    asked.forEach((a, i) => {
        const at = lonely ? null : best.l[i];
        if (at) {
            out.push({ l: drawn(prims, k, t.icons, a, at), with: a.with });
        } else if (a.back) {
            // the text takes back the room of its icon
            prims[a.with] = a.back.p;
        }
    });
    for (const o of out) {
        const stays = (kept || []).filter((x) => o.with >= x.from && o.with < x.to)[0];
        for (const p of o.l) {
            if (stays && kept) {
                kept.push({ from: prims.length, to: prims.length + 1, cx: stays.cx });
            }
            prims.push(p);
        }
    }
}

/** The box of icon `a` at `part` of its size, half a pixel larger. */
function grown(a: Asked, part: number): number[] {
    const by = ((a.at[2] - a.at[0]) * (1 - part)) / 2 - 0.5;
    return [a.at[0] + by, a.at[1] + by, a.at[2] - by, a.at[3] - by];
}

/** Where each icon of `asked` stands, `part` of its size; none without a free place, nor for the other icon of its text. */
function placed(asked: Asked[], part: number, texts: { i: number; box: number[] }[], w: number, h: number, few: boolean): (number[] | null)[] {
    // a text that gets its room back may stand where another's icon was: that one goes too
    const lost = new Set<number>();
    for (;;) {
        const taken: number[][] = [];
        const before = lost.size;
        const out = asked.map((a) => {
            const b = grown(a, part);
            const at = [r2(b[0] + 0.5), r2(b[1] + 0.5), r2(b[2] - 0.5), r2(b[3] - 0.5)];
            const free = few && !lost.has(a.with) && at[2] - at[0] >= LEAST && b[0] >= 0 && b[1] >= 0 && b[2] <= w && b[3] <= h && !texts.some((x) => x.i !== a.with && meet(b, x.box)) && !taken.some((x) => meet(b, x));
            if (free) {
                taken.push(b);
            } else {
                lost.add(a.with);
            }
            return free ? at : null;
        });
        asked.forEach((a, i) => {
            if (out[i] && few && asked.some((o) => lost.has(o.with) && o.back !== null && o.with !== a.with && meet(grown(a, part), o.back.box))) {
                lost.add(a.with);
            }
        });
        if (lost.size === before) {
            return out;
        }
    }
}

/** The colour of a mark that is seen (a pattern's is its ink, a gradient's its first), null for another primitive. */
function filled(p: Prim | undefined): string | null {
    if (!p || (p.t !== "rect" && p.t !== "circle" && p.t !== "poly") || !(p.opacity > 0)) {
        return null;
    }
    const m = markOf(p);
    if (m === null || m === "under" || m === "plate" || m === "flow") {
        return null;
    }
    return p.pat ? p.pat.ink : p.grad ? p.grad : p.fill;
}

/** The colour of each value's mark. */
function marksOf(prims: Prim[], rows: Row[], t: Table): Map<number, string> {
    const out = new Map<number, string>();
    for (const r of rows) {
        const c = r.prims.map((i) => filled(prims[i])).filter((x) => x !== null)[0];
        if (c === undefined || c === null) {
            continue;
        }
        for (const n of r.names) {
            const i = t.at.get(keyOf(n));
            if (i !== undefined && !out.has(i)) {
                out.set(i, c);
            }
        }
    }
    return out;
}

/** Takes the tag out of text `i` and asks for the icons of its value beside it; whether its name had no room for them. */
function beside(prims: Prim[], i: number, t: Table, marks: Map<number, string>, capitals: boolean, asked: Asked[]): boolean {
    const was = prims[i];
    if (was.t !== "text" || was.text.indexOf(TAG) < 0) {
        return false;
    }
    const icons = t.icons;
    const units = widthUnits(was.text);
    const { value, before, after } = parted(was.text);
    const rest = (before + after).trim();
    const instead = icons.place === "instead";
    // (a copy that keeps what the primitive is)
    const p: Prim = Object.assign({}, was, { text: rest });
    prims[i] = p;
    const e = value >= 0 ? t.entries[value] : undefined;
    if (!e) {
        return false;
    }
    // the name as it is without an icon, in the room it had
    const whole = before + (capitals ? e.name.toUpperCase() : e.name);
    const [name, tail] = tailed(rest);
    const short = clipTo(whole, Math.max(units - widthUnits(tail), 0));
    const plain = short + tail;
    const cut = isCut(name);
    if (cut && (short === whole || Array.from(name).length < 4)) {
        // the whole name goes before its icon does
        p.text = plain;
        return true;
    }
    if (instead || cut) {
        p.text = plain;
    }
    const own = boxOf(p);
    const back = own ? { p: Object.assign({}, p), box: own } : null;
    const u = wayOf(p.rotate);
    if (!u) {
        return true;
    }
    p.text = rest;
    const size = p.size;
    const [side, step] = [icons.size * size, (icons.size + icons.gap) * size];
    const wide = wideOf(p);
    const first = isBeside(t) ? e.icon : null;
    const lead: Drawn[] = [];
    const last: Drawn[] = [];
    if (first) {
        (icons.place === "after" ? last : lead).push(first);
    }
    if (e.rule) {
        (icons.place === "after" ? lead : last).push(e.rule);
    }
    const n = lead.length + last.length;
    // (an icon in the place of a name has no text to stand off from)
    const alone = instead && rest === "";
    const total = alone ? n * step - icons.gap * size : wide + n * step;
    const from = p.anchor === "start" ? 0 : p.anchor === "end" ? -total : -total / 2;
    const ahead = lead.length * step;
    const then = from + ahead + (alone ? 0 : wide + icons.gap * size);
    const d = from + ahead + (p.anchor === "start" ? 0 : p.anchor === "end" ? wide : wide / 2);
    const [x0, y0] = [was.x, was.y];
    p.x = r2(x0 + u[0] * d);
    p.y = r2(y0 + u[1] * d);
    const ask = (icon: Drawn, along: number) => {
        const [cx, cy] = [x0 + u[0] * (along + side / 2), y0 + u[1] * (along + side / 2)];
        asked.push({ icon, at: [r2(cx - side / 2), r2(cy - side / 2), r2(cx + side / 2), r2(cy + side / 2)], ink: p.fill, mark: marks.get(value) || "", with: i, back });
    };
    lead.forEach((x, j) => ask(x, from + j * step));
    last.forEach((x, j) => ask(x, then + j * step));
    return false;
}

/** The value of row `r` with an icon, the first of its names that has one of its own; -1 for none. */
function valueOf(r: Row, t: Table): number {
    let any = -1;
    for (const n of r.names) {
        const i = t.at.get(keyOf(n));
        if (i === undefined) {
            continue;
        }
        if (t.icons.of.has(keyOf(n))) {
            return i;
        }
        if (any < 0 && t.entries[i].icon) {
            any = i;
        }
    }
    return any;
}

/** The box of a mark, null for another primitive. */
function spanOf(p: Prim): number[] | null {
    if (p.t === "rect") {
        return [p.x, p.y, p.x + p.w, p.y + p.h];
    }
    if (p.t === "circle") {
        return [p.cx - p.r, p.cy - p.r, p.cx + p.r, p.cy + p.r];
    }
    if (p.t !== "poly" || p.points.length === 0) {
        return null;
    }
    return p.points.reduce((b: number[], q: number[]) => [Math.min(b[0], q[0]), Math.min(b[1], q[1]), Math.max(b[2], q[0]), Math.max(b[3], q[1])], [Infinity, Infinity, -Infinity, -Infinity]);
}

/** Asks for each row's icon over its figure, or after one written beside a level bar. */
function overFigures(prims: Prim[], k: Look, t: Table, rows: Row[], marks: Map<number, string>, asked: Asked[]): void {
    const figures: { i: number; f: number[] }[] = [];
    prims.forEach((p, i) => {
        const f = markOf(p) === "value" ? boxOf(p) : null;
        if (f) {
            figures.push({ i, f });
        }
    });
    if (figures.length * rows.length > MAX_PAIRS) {
        return;
    }
    const taken = new Set<number>();
    for (const r of rows) {
        const v = valueOf(r, t);
        const icon = v >= 0 ? t.entries[v].icon : null;
        const p = r.prims.map((i) => prims[i]).filter((x) => filled(x) !== null && spanOf(x) !== null)[0];
        if (!icon || !p) {
            continue;
        }
        const b = spanOf(p) as number[];
        const level = markOf(p) === "bar" && /^[lr]$/.test(sideOf(p));
        const [mx, my] = [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2];
        // the figure in line with the mark, the nearest to it
        let near: { gap: number; i: number; f: number[] } | null = null;
        for (const { i, f } of figures) {
            if (taken.has(i) || Math.abs(level ? (f[1] + f[3]) / 2 - my : (f[0] + f[2]) / 2 - mx) > 2) {
                continue;
            }
            const gap = level ? Math.max(f[0] - b[2], b[0] - f[2], 0) : Math.max(f[1] - b[3], b[1] - f[3], 0);
            if (gap <= 16 && (near === null || gap < near.gap)) {
                near = { gap, i, f };
            }
        }
        if (near === null) {
            continue;
        }
        taken.add(near.i);
        const f = near.f;
        const text = prims[near.i];
        const [side, gap] = [t.icons.size * text.size, t.icons.gap * text.size];
        const x = level ? f[2] + gap : (f[0] + f[2] - side) / 2;
        const y = level ? (f[1] + f[3] - side) / 2 : f[1] - gap / 2 - side;
        asked.push({ icon, at: [r2(x), r2(y), r2(x + side), r2(y + side)], ink: text.fill || k.label, mark: marks.get(v) || "", with: near.i, back: null });
    }
}

/** Whether (`x`, `y`) is inside the outline `points`. */
function within(points: number[][], x: number, y: number): boolean {
    let on = false;
    for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
        const [a, b] = [points[j], points[i]];
        if (a[1] > y !== b[1] > y && x < ((b[0] - a[0]) * (y - a[1])) / (b[1] - a[1]) + a[0]) {
            on = !on;
        }
    }
    return on;
}

/** The box of a mark without its slanted end. */
function straight(p: Prim): number[] | null {
    const s = spanOf(p);
    if (s === null || !(p.slant > 0)) {
        return s;
    }
    const [x, y, r, b] = s;
    return p.sq === "b" ? [x, y + p.slant, r, b] : p.sq === "t" ? [x, y, r, b - p.slant] : p.sq === "l" ? [x, y, r - p.slant, b] : [x + p.slant, y, r, b];
}

/** Whether the mark `p` holds the box `b`. */
function holds(p: Prim, b: number[]): boolean {
    if (p.t === "circle") {
        const dx = Math.max(Math.abs(b[0] - p.cx), Math.abs(b[2] - p.cx));
        const dy = Math.max(Math.abs(b[1] - p.cy), Math.abs(b[3] - p.cy));
        return dx * dx + dy * dy <= p.r * p.r;
    }
    if (p.t === "poly") {
        const [mx, my] = [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2];
        const at = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]], [mx, b[1]], [mx, b[3]], [b[0], my], [b[2], my]];
        return at.every((q) => within(p.points, q[0], q[1])) && !p.points.some((q: number[]) => q[0] > b[0] && q[0] < b[2] && q[1] > b[1] && q[1] < b[3]);
    }
    const s = straight(p);
    return s !== null && b[0] >= s[0] && b[1] >= s[1] && b[2] <= s[2] && b[3] <= s[3];
}

/** Asks for each row's icon inside its mark, nearest to its middle where no text is. */
function insideMarks(prims: Prim[], k: Look, t: Table, rows: Row[], marks: Map<number, string>, asked: Asked[]): void {
    const side = r2(t.icons.size * k.name);
    const texts = prims.map(boxOf).filter((b) => b !== null) as number[][];
    if (texts.length * rows.length > MAX_PAIRS / 100 || side < LEAST) {
        return;
    }
    for (const r of rows) {
        const v = valueOf(r, t);
        const icon = v >= 0 ? t.entries[v].icon : null;
        // (not a pale one, whose icons are drawn already)
        const i = r.prims.filter((n) => filled(prims[n]) !== null && prims[n].opacity >= 0.3 && spanOf(prims[n]) !== null)[0];
        if (!icon || i === undefined) {
            continue;
        }
        const p = prims[i];
        const b = spanOf(p) as number[];
        const mid = p.t === "poly" ? [0, 1].map((n) => p.points.reduce((s: number, q: number[]) => s + q[n], 0) / p.points.length) : [(b[0] + b[2]) / 2, (b[1] + b[3]) / 2];
        const at = (cx: number, cy: number) => {
            const [x, y] = [r2(cx - side / 2), r2(cy - side / 2)];
            return [x, y, r2(x + side), r2(y + side)];
        };
        // (two pixels of the mark round the icon)
        const fits = (a: number[]) => {
            const round = [a[0] - 2, a[1] - 2, a[2] + 2, a[3] + 2];
            return holds(p, round) && !texts.some((x) => meet(round, x));
        };
        let best: { far: number; at: number[] } | null = null;
        const first = at(mid[0], mid[1]);
        if (fits(first)) {
            best = { far: 0, at: first };
        } else if (b[2] - b[0] > side && b[3] - b[1] > side) {
            for (let ix = 0; ix <= STEPS; ix++) {
                for (let iy = 0; iy <= STEPS; iy++) {
                    const cx = b[0] + side / 2 + (b[2] - b[0] - side) * (ix / STEPS);
                    const cy = b[1] + side / 2 + (b[3] - b[1] - side) * (iy / STEPS);
                    const far = r2((cx - mid[0]) * (cx - mid[0]) + (cy - mid[1]) * (cy - mid[1]));
                    if (best !== null && best.far <= far) {
                        continue;
                    }
                    const a = at(cx, cy);
                    if (fits(a)) {
                        best = { far, at: a };
                    }
                }
            }
        }
        if (best !== null) {
            asked.push({ icon, at: best.at, ink: "", mark: marks.get(v) || "", with: i, back: null });
        }
    }
}

/** The colours under the point (`x`, `y`): one, or the two of a pattern. */
function groundAt(prims: Prim[], k: Look, x: number, y: number): string[] {
    for (let i = prims.length - 1; i >= 0; i--) {
        const p = prims[i];
        if ((p.t !== "rect" && p.t !== "circle" && p.t !== "poly") || p.opacity < 0.5 || markOf(p) === "under" || !holds(p, [x, y, x, y])) {
            continue;
        }
        return p.pat ? [p.pat.ink, p.pat.back || k.surface] : p.grad ? [p.fill, p.grad] : [p.fill];
    }
    return [k.surface];
}

/** The icon `a` at `at`, after the disc it stands on. */
function drawn(prims: Prim[], k: Look, icons: Icons, a: Asked, at: number[]): Prim[] {
    const [cx, cy] = [(at[0] + at[2]) / 2, (at[1] + at[3]) / 2];
    const side = r2(at[2] - at[0]);
    const ground = groundAt(prims, k, cx, cy);
    // (the colour chosen for a value is its own)
    // (inside a mark, the ink that reads best on it, as a text there)
    const wanted = a.icon.color || (icons.ink === "mark" && a.mark) || (icons.ink === "own" && icons.color) || a.ink || onColor(k, ground[0], ground[ground.length - 1]);
    // over a pattern or on demand it has a disc: its own colour, or a pale one of the icon's
    const patterned = ground.length > 1 && contrast(ground[0], ground[1]) > 1.5;
    const disc = !icons.disc && !patterned ? "" : icons.discColor || (patterned || ground[0] !== k.surface ? k.surface : mix(k.surface, wanted, 0.16));
    const on = disc !== "" ? [disc] : ground;
    const fits = (c: string) => on.every((g) => contrast(c, g) >= 3);
    const stroke = fits(wanted) ? wanted : a.ink !== "" && fits(a.ink) ? a.ink : onColor(k, on[0], on[on.length - 1]);
    const inner = disc !== "" ? r2(side * 0.64) : side;
    const [x, y] = [r2(cx - inner / 2), r2(cy - inner / 2)];
    // an image of one's own, in its own colours
    const icon: Prim = a.icon.pic ? { t: "rect", x, y, w: inner, h: inner, fill: k.surface, opacity: 1, role: "icon", pic: a.icon.pic } : { t: "icon", x: r2(cx - inner / 2), y: r2(cy - inner / 2), side: inner, art: a.icon.art, stroke };
    return disc === "" ? [icon] : [{ t: "circle", cx: r2(cx), cy: r2(cy), r: r2(side / 2), fill: disc, opacity: 1, role: "disc" }, icon];
}

/**
 * Draws bars as rows of their value's icon, one for so many: each bar grows pale and its icons fill it up to
 * its value, the last one cut there. Whether it did: only where every bar is as long as its figure says, from
 * one baseline, and an icon has the room to be seen. `under`: how dark what shows through the bar may be.
 */
export function repeatIcons(prims: Prim[], k: Look, t: Table, rows: Row[], under: number, figure: (row: number) => number | null): boolean {
    const each = t.icons.repeat;
    if (!(each > 0)) {
        return false;
    }
    const bars: { icon: Drawn; i: number; long: number; v: number }[] = [];
    for (const r of rows) {
        const seen = r.prims.filter((i) => markOf(prims[i]) === "bar" && filled(prims[i]) !== null);
        if (seen.length === 0) {
            continue;
        }
        const p = prims[seen[0]];
        const side = p.t === "rect" ? sideOf(p) : "";
        const v = figure(r.row);
        const at = valueOf(r, t);
        const icon = at >= 0 ? t.entries[at].icon : null;
        // (an image is not cut at a value: its bars stay bars)
        if (side === "" || v === null || seen.length > 1 || !icon || icon.pic) {
            return false;
        }
        bars.push({ icon, i: seen[0], long: side === "b" || side === "t" ? p.h : p.w, v: Math.abs(v) });
    }
    let longest: { long: number; v: number } = { long: 0, v: 0 };
    for (const b of bars) {
        if (b.v > 0 && b.v >= longest.v) {
            longest = b;
        }
    }
    if (!(longest.v > 0)) {
        return false;
    }
    const one = longest.long / longest.v;
    const step = one * each;
    const across = bars.reduce((a, b) => Math.min(a, /^[bt]$/.test(sideOf(prims[b.i])) ? prims[b.i].w : prims[b.i].h), Infinity);
    const side = r2(Math.min(step * 0.92, across));
    const count = bars.reduce((a, b) => a + Math.ceil(b.v / each), 0);
    if (side < LEAST || count > MAX_ICONS || !bars.every((b) => Math.abs(b.long - b.v * one) <= 1)) {
        return false;
    }
    const out: Prim[] = [];
    for (const { icon, i, long, v } of bars) {
        const color = filled(prims[i]) as string;
        const p: Prim = Object.assign({}, prims[i], { fill: color, opacity: PALE });
        for (const x of ["pat", "cast", "grad", "stroke", "sw", "shadow", "slant"]) {
            delete p[x];
        }
        prims[i] = p;
        const ground = mix(k.surface, color, Math.max(PALE, under));
        const stroke = contrast(color, ground) >= 3 ? color : k.label;
        const way = sideOf(p);
        const pad = (step - side) / 2;
        for (let n = 0; n * each < v - 1e-9 * v; n++) {
            const from = n * step + pad;
            // the part of the icon before the end of the bar
            const cut = Math.min(Math.max((long - from) / side, 0), 1);
            if (cut < 0.05) {
                break;
            }
            const [cx, cy] = [(p.x + p.x + p.w - side) / 2, (p.y + p.y + p.h - side) / 2];
            const [x, y] = way === "b" ? [cx, p.y + p.h - from - side] : way === "t" ? [cx, p.y + from] : way === "l" ? [p.x + from, cy] : [p.x + p.w - from - side, cy];
            const q: Prim = { t: "icon", x: r2(x), y: r2(y), side, art: icon.art, stroke };
            if (cut < 1) {
                q.cut = [way, r2(cut)];
            }
            out.push(q);
        }
    }
    prims.push(...out);
    return true;
}
