// The Card's cards as a ranking (docs/formats/table-pack.md "Ranking"): one row per value of the
// category from the first to the last, with its rank, the places won or lost since the previous value,
// its value and its gap to the first. The TypeScript twin of
// crates/render/src/chart_pack/ranking.rs.
"use strict";

import { rowColorIn } from "./runtime/fills";
import { PAD, Prim, cellNum, dressed, est, langOf, optBool, optColor, optEnum, optNum, outlined, ownFormat, poly, rect } from "./kit";
import { TextOpts } from "./spec";
import { wrapped } from "./runtime/clear";
import { widerIn } from "./runtime/identity";
import { nameIn } from "./runtime/room";
import { word } from "./runtime/strings";
import { Look, color, mix, onColor, radius, textW } from "./runtime/style";
import { BAR, Drawn, scrollBar, valueText, whole } from "./parts";

/** The lowest and the highest row, and the space between two by default. */
const ROW = 26;
const TALL = 52;
const GAP = 4;
/** The space between two columns, and the side of the triangle of a move. */
const COL = 14;
const MARK = 9;

/** The rank of each value: 1 for the first, equals share theirs and the next one counts them; null for a value that is not there. `low`: the lowest is first. */
export function ranks(values: (number | null)[], low: boolean): (number | null)[] {
    const order = values.map((v, i) => ({ v, i })).filter((x) => x.v !== null) as { v: number; i: number }[];
    order.sort((a, b) => (low ? a.v - b.v : b.v - a.v) || a.i - b.i);
    const out: (number | null)[] = values.map(() => null);
    order.forEach((x, n) => {
        const p = n > 0 ? order[n - 1] : null;
        out[x.i] = p !== null && p.v === x.v ? out[p.i] : n + 1;
    });
    return out;
}

/** Writes `s` at the foot of a `w`×`h` visual on at most two lines; the height they take. */
function say(out: Drawn, k: Look, s: string, w: number, h: number): number {
    const lines = wrapped(s, k.tick, w - 2 * PAD, 2);
    const row = k.tick + 3;
    const high = lines.length * row + 4;
    if (lines.length === 0 || h < 72) {
        return 0;
    }
    lines.forEach((l, i) => out.prims.push(textW(PAD, h - high + (i + 0.5) * row, l, k.tick, k.text, "start", 0, 400)));
    return high;
}

/** Says that a ranking without a category is none; the height it takes at the foot. */
export function noCategory(out: Drawn, k: Look, input: any, w: number, h: number): number {
    return say(out, k, word(langOf(input), "A ranking needs a category: one row for each of its values."), w, h);
}

/** The value's text `p` of row `row` in the colour a measure gives that row, or the one set for the values (`valueColor`), over its text's own. */
export function valued(input: any, o: any, row: number, p: Prim): Prim {
    p.fill = rowColorIn(input ? input.fills : undefined, "cards.valueColor", row) || optColor(o, "valueColor", p.fill);
    return p;
}

/** The texts of the card the rows take: its values', its names' and its labels'. */
export interface Texts {
    values: TextOpts;
    names: TextOpts;
    labels: TextOpts;
    labelled: boolean;
}

interface Row {
    row: number;
    item: number;
    rank: string;
    first: boolean;
    name: string;
    value: string;
    gap: string;
    /** The places won (above 0) or lost, and their text. */
    won: number;
    moved: string;
}

/** Lays the ranking out under `top` in a `w`×`h` visual: `rows` are the input's (`[category, value…]`), `field` the name of the value ranked. */
export function layoutRanking(out: Drawn, k: Look, input: any, o: any, rows: any[][], field: string, t: Texts, w: number, h: number, top: number): void {
    const lang = langOf(input);
    const low = optEnum(o, "rankOrder", ["highest", "lowest"], "highest") === "lowest";
    const now = rows.map((r) => cellNum(r[1]));
    const given: any[] | null = Array.isArray(input.previous) ? input.previous : null;
    const before = rows.map((_, i) => (given === null ? null : cellNum(given[i])));
    const rank = ranks(now, low);
    const was = ranks(before, low);
    const missing = input.previous === undefined || input.previous === null || before.every((v) => v === null);
    const foot = !missing ? 0 : say(out, k, input.previous === undefined || input.previous === null ? word(lang, "Add a field to Previous value to show the places won and lost.") : word(lang, "No previous value to compare with."), w, h);
    const n = rows.length;
    const gap = optNum(o, "cardGap", 0, 40, GAP);
    const ns = t.names.set.size;
    const ls = t.labels.set.size;
    const own = Math.max(t.values.set.size, 0);
    const least = Math.max(ROW, own + 10, ns + 10);
    // the columns' names, where three rows keep theirs
    let room = h - top - foot;
    const head = t.labelled && room >= 3 * least + ls + 6 ? ls + 6 : 0;
    const y0 = top + head;
    room -= head;
    if (n === 0 || !(room >= 12)) {
        return;
    }
    let vis = n;
    let rw = w;
    if ((room - gap * (n - 1)) / n < least) {
        vis = Math.min(Math.max(Math.floor((room + gap) / (least + gap)), 1), n);
        rw = vis === n ? w : w - BAR;
    }
    const rh = Math.max(Math.min((room - gap * (vis - 1)) / vis, TALL), 8);
    if (!(rw >= 24)) {
        return;
    }
    const order = rows.map((_, i) => i);
    order.sort((a, b) => (rank[a] === null ? Infinity : (rank[a] as number)) - (rank[b] === null ? Infinity : (rank[b] as number)) || a - b);
    const best = now[order[0]];
    const shared = new Map<number, number>();
    for (const r of rank) {
        if (r !== null) {
            shared.set(r, (shared.get(r) || 0) + 1);
        }
    }
    const from = Math.min(whole(input.first, 1e9, 0), Math.max(n - vis, 0));
    const write = (i: number, v: any) => valueText(input, 1, v, t.values, ownFormat(input, 1, i));
    const list: Row[] = order.slice(from, from + vis).map((i, j) => {
        const place = rank[i];
        const prior = was[i];
        const won = place !== null && prior !== null ? prior - place : 0;
        const v = now[i];
        const d = v !== null && best !== null ? v - best : null;
        return {
            row: i,
            item: from + j,
            // equals share their rank, and say so
            rank: place === null ? "–" : (shared.get(place) as number) > 1 ? place + "=" : String(place),
            first: place === 1,
            name: valueText(input, 0, rows[i][0], null),
            value: write(i, rows[i][1]),
            gap: d === null ? "" : d === 0 ? word(lang, "in the lead") : (d < 0 ? "−" : "+") + write(i, Math.abs(d)),
            won,
            moved: missing || place === null ? "" : prior === null ? word(lang, "new|rank") : won === 0 ? "=" : String(Math.abs(won)),
        };
    });
    // the columns: the rank, the name, the places, the value, the gap; in a narrow visual the gap
    // gives way first, then the places
    let vs = own > 0 ? own : Math.min(Math.max(rh * 0.42, 12), 22);
    const small = Math.min(k.name, vs);
    // (the letters of an identity's font are wider than the layouts take one to be)
    const fv = widerIn(k, "values", t.values.set.family);
    const fl = widerIn(k, "names", t.labels.set.family);
    const fnm = widerIn(k, "names", t.names.set.family);
    const fk = widerIn(k, "names", "");
    const widest = (f: (r: Row) => string, size: number) => list.reduce((a, r) => Math.max(a, est(f(r), size)), 0);
    const chip = Math.max(widest((r) => r.rank, k.name) * fk + 12, Math.min(ROW, rh));
    const named = (s: string) => (head > 0 ? Math.min(est(s, ls) * fl, 110) : 0);
    const places = word(lang, "Places");
    const toFirst = word(lang, "Gap to the first");
    let wv = Math.max(widest((r) => r.value, vs) * fv, named(field));
    let wg = optBool(o, "rankGap", true) ? Math.max(widest((r) => r.gap, small) * fk, named(toFirst)) : 0;
    const moves = widest((r) => r.moved, small) * fk;
    let wm = moves > 0 ? Math.max(moves + MARK + 4, named(places)) : 0;
    const leastName = Math.min(widest((r) => r.name, ns), ns * 0.55 * 8) * fnm;
    const left = rw - chip - 2 * 10;
    const takes = (c: number) => (c > 0 ? c + COL : 0);
    if (leastName + takes(wm) + takes(wv) + takes(wg) > left) {
        wg = 0;
    }
    if (leastName + takes(wm) + takes(wv) > left) {
        wm = 0;
    }
    // its title is written whole where the names leave it the room
    if (wg > 0 && head > 0) {
        wg = Math.max(wg, Math.min(est(toFirst, ls) * fl, left - leastName - takes(wm) - takes(wv) - COL));
    }
    // (figures of a size set larger than their column leave the names as much as the others do)
    const kept = own > 0 ? leastName : ns * 0.55 * 4 * fnm;
    wv = Math.max(Math.min(wv, Math.max(left - kept - COL, left * 0.4)), 0);
    // a value too wide for its column is written smaller, before it is cut
    vs = Math.min(vs, Math.max(wv / (Math.max(widest((r) => r.value, 1), 0.55) * fv) - 0.01, 8));
    const end = rw - 10;
    const xValue = end - takes(wg);
    const xMoves = xValue - wv - takes(wm);
    const xName = chip + 10;
    const wn = xMoves - COL - xName + (wm > 0 ? COL - 6 : 0);
    if (head > 0) {
        const y = top + ls / 2 + 1;
        const title = (x: number, s: string, wide: number, a: string) => {
            const l = nameIn(s, ls, wide / fl);
            if (l !== "") {
                out.prims.push(dressed(textW(x, y, l, ls, k.text, a, 0, 400), t.labels));
            }
        };
        if (wm > 0) {
            title(xMoves, places, wm, "start");
        }
        title(xValue, field, wv, "end");
        if (wg > 0) {
            title(end, toFirst, wg, "end");
        }
    }
    const ground = optColor(o, "cardFill", mix(k.surface, k.text, 0.07));
    const up = optColor(o, "rankUp", k.night ? "#6FDCC4" : "#0B6B58");
    const down = optColor(o, "rankDown", k.night ? "#FFA79B" : "#B0261C");
    const round = (p: Prim): Prim => {
        if (radius(k) > 0) {
            p.rx = 3;
        }
        return p;
    };
    list.forEach((r, j) => {
        const oy = y0 + j * (rh + gap);
        const y = oy + rh / 2;
        const mark = out.prims.length;
        const back = round(rect(0, oy, rw, rh, ground, 1));
        back.role = "card";
        out.prims.push(outlined(back, o, k));
        const fill = r.first ? color(k, 0) : mix(k.text, k.surface, 0.1);
        // (a chip: high contrast draws it as one, the rank readable on it)
        const under = round(rect(0, oy, chip, rh, fill, 1));
        under.role = "pill";
        out.prims.push(under);
        out.prims.push(textW(chip / 2, y, r.rank, k.name, onColor(k, fill, fill), "middle", 0, 700));
        const name = nameIn(r.name, ns, wn / fnm);
        if (name !== "") {
            out.prims.push(dressed(textW(xName, y, name, ns, k.label, "start", 0, 600), t.names));
        }
        if (wm > 0 && r.moved !== "") {
            const ink = r.won > 0 ? up : r.won < 0 ? down : k.text;
            if (r.won !== 0) {
                const tip = r.won > 0 ? -1 : 1;
                out.prims.push(poly([[xMoves, y - tip * 3.5], [xMoves + MARK, y - tip * 3.5], [xMoves + MARK / 2, y + tip * 4]], ink, 1));
            }
            out.prims.push(textW(xMoves + MARK + 4, y, r.moved, small, ink, "start", 0, 600));
        }
        const value = nameIn(r.value, vs, wv / fv);
        if (value !== "") {
            out.prims.push(valued(input, o, r.row, dressed(textW(xValue, y, value, vs, k.label, "end", 0, 700), t.values)));
        }
        if (wg > 0 && r.gap !== "") {
            out.prims.push(textW(end, y, r.gap, small, k.text, "end", 0, 400));
        }
        const more: number[] = [];
        for (let i = mark + 1; i < out.prims.length; i++) {
            more.push(i);
        }
        const hit: any = { row: r.row, prim: mark, with: more, part: "card", field: -1, item: r.item, rank: r.rank };
        if (was[r.row] !== null) {
            hit.was = was[r.row];
        }
        out.hits.push(hit);
    });
    if (vis < n) {
        scrollBar(out, k, { unit: "cards", across: false, first: from, shown: vis, count: n, per: 1, step: rh + gap, area: [0, y0, w, room], bar: [w - BAR, y0, BAR, room] });
    }
}
