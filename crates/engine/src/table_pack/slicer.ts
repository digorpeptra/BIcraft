// BIcraft List slicer (docs/formats/table-pack.md "List slicer"): the values of a field to choose
// from, as a list of check boxes (or radio buttons when only one can be chosen) or as buttons in
// columns, with "Select all" and a search box; from the first item the reader scrolled to. The
// TypeScript twin of crates/render/src/chart_pack/slicer.rs.
"use strict";

import { MAX_ROWS } from "./runtime/cuts";
import { PAD, circle, dressed, fit, line, lookOfInput, optBool, optColor, optEnum, optNum, optionsOf, r2, rect, respelled, rowsOf, text } from "./kit";
import { Kept } from "./runtime/direction";
import { Look, color, onColor, pushCard, tile } from "./runtime/style";
import { BAR, Drawn, firstOf, heading, lineOf, optsOf, say, scrollBar, valueText, whole, zone } from "./parts";

/** Most items read, and most characters of a search. */
export const MAX_ITEMS = MAX_ROWS;
export const MAX_SEARCH = 200;
/** A check box's side, and the space between two buttons. */
const BOX = 14;
const GAP = 6;
/** The narrowest button when the columns are automatic. */
const BUTTON_W = 110;

/** A value's identity among the items: numbers by value, texts by their letters, a blank its own. */
export function itemKey(v: any): string {
    return typeof v === "number" && isFinite(v) ? "n" + (v === 0 ? 0 : v) : typeof v === "string" ? "s" + v : typeof v === "boolean" ? "b" + v : "";
}

/** The distinct values of the first column: the row each comes from, its identity and its text. */
export interface Item {
    row: number;
    key: string;
    label: string;
}

export function itemsOf(input: any): Item[] {
    const seen = new Set<string>();
    const out: Item[] = [];
    const rows = rowsOf(input, MAX_ITEMS);
    for (let i = 0; i < rows.length; i++) {
        const key = itemKey(rows[i][0]);
        if (!seen.has(key)) {
            seen.add(key);
            out.push({ row: i, key, label: valueText(input, 0, rows[i][0], null) });
        }
    }
    return out;
}

/** A list's check box (or radio button) of side BOX in `state` (0 clear, 1 chosen, 2 some chosen), ink `ink` when chosen; its mark keeps its shape from right to left. */
function box(out: Drawn, kept: Kept[], k: Look, x: number, y: number, state: number, single: boolean, ink: string): number[] {
    const at = out.prims.length;
    if (single) {
        const c = circle(x + BOX / 2, y + BOX / 2, BOX / 2 - 0.5, k.surface, 1);
        c.stroke = state === 1 ? ink : k.text;
        c.sw = 1;
        out.prims.push(c);
        if (state === 1) {
            out.prims.push(circle(x + BOX / 2, y + BOX / 2, BOX / 2 - 3.5, ink, 1));
        }
        return out.prims.map((_, i) => i).slice(at);
    }
    const b = rect(x, y, BOX, BOX, state === 1 ? ink : k.surface, 1);
    if (k.rounded) {
        b.rx = 3;
    }
    b.stroke = state === 1 ? ink : k.text;
    b.sw = 1;
    out.prims.push(b);
    if (state === 1) {
        const on = onColor(k, ink, ink);
        out.prims.push({ t: "path", points: [[r2(x + 3), r2(y + 7.5)], [r2(x + 6), r2(y + 10.5)], [r2(x + 11), r2(y + 4)]], stroke: on, width: 1.8 });
        kept.push({ from: at + 1, to: at + 2, cx: x + BOX / 2 });
    } else if (state === 2) {
        out.prims.push(line(x + 3.5, y + BOX / 2, x + BOX - 3.5, y + BOX / 2, ink, 2));
    }
    return out.prims.map((_, i) => i).slice(at);
}

/** Lays out `{rows: [[value]…], formats, options, selected, inverted, query, first}` in a `w`×`h` visual. */
export function layoutSlicer(input: any, w: number, h: number): Drawn {
    const kept: Kept[] = [];
    const out: Drawn = { prims: [], hits: [], scroll: [], kept };
    if (!(w >= 24 && h >= 24)) {
        return out;
    }
    const k = lookOfInput(input);
    const o = optionsOf(input);
    pushCard(out.prims, k, w, h);
    const single = optBool(o, "single", false);
    const buttons = optEnum(o, "slicerMode", ["list", "buttons"], "list") === "buttons";
    const it = optsOf(o, "item", k.name, k.label);
    const size = it.set.size;
    const ink = optColor(o, "itemFill", color(k, 0));
    const inkOn = optColor(o, "itemChosenText", "");
    const back = optColor(o, "itemBack", "");
    const edge = optColor(o, "itemEdge", k.text);
    // the space between two items, and above and below an item's text
    const gap = optNum(o, "itemGap", 0, 40, buttons ? GAP : 0);
    const pad = optNum(o, "itemPadding", 0, 60, buttons ? 16 : 14);
    const all = itemsOf(input);
    const named = (input && Array.isArray(input.selected) ? input.selected : []).slice(0, MAX_ITEMS).map(itemKey);
    const chosen = new Set<string>(respelled(named, all.map((i) => i.key)));
    const inverted = !!input && input.inverted === true;
    const isOn = (i: Item) => chosen.size > 0 && chosen.has(i.key) !== inverted;
    let y = Math.max(heading(out, k, o, "start", w), PAD);
    // the search box: a click on it lets the reader type (the visual lays a real text box over it)
    const query = lineOf(input ? input.query : "", MAX_SEARCH).trim();
    if (optBool(o, "searchBox", false) && h - y >= size + 14) {
        const bh = size + 12;
        const f = rect(PAD, y, w - 2 * PAD, bh, k.surface, 1);
        if (k.rounded) {
            f.rx = 4;
        }
        f.stroke = k.text;
        f.sw = 1;
        const at = out.prims.length;
        out.prims.push(f);
        const cy = y + bh / 2;
        const lens = circle(PAD + 11, cy - 1, 4, k.surface, 1);
        lens.stroke = k.text;
        lens.sw = 1.2;
        out.prims.push(lens);
        out.prims.push(line(PAD + 14, cy + 2, PAD + 17, cy + 5, k.text, 1.4));
        const s = fit(query !== "" ? query : say(input, "Search"), size, w - 2 * PAD - 32);
        const t = out.prims.length;
        if (s !== "") {
            out.prims.push(dressed(text(PAD + 24, cy, s, size, k.text, "start"), it));
        }
        out.hits.push({ row: -1, prim: at, with: s !== "" ? [t] : [], part: "search", item: -1, state: 0, label: say(input, "Search") });
        y += bh + 6;
    }
    const q = query.toLowerCase();
    const items = q === "" ? all : all.filter((i) => i.label.toLowerCase().indexOf(q) >= 0);
    // "Select all" first, over every value
    const lead = optBool(o, "selectAll", false) && !single && q === "" ? 1 : 0;
    const on = lead > 0 ? all.filter(isOn).length : 0;
    const n = items.length + lead;
    const room = h - y - 4;
    if (n === 0 || !(room >= size + 2)) {
        const s = n === 0 ? fit(say(input, "No item"), size, w - 2 * PAD) : "";
        if (s !== "" && room >= size + 2) {
            out.prims.push(dressed(text(PAD, y + size / 2 + 4, s, size, k.text, "start"), it));
        }
        return out;
    }
    const entry = (i: number): { label: string; state: number; row: number } => {
        if (i < lead) {
            return { label: say(input, "Select all"), state: on === 0 ? 0 : on === all.length ? 1 : 2, row: -1 };
        }
        const x = items[i - lead];
        return { label: x.label, state: isOn(x) ? 1 : 0, row: x.row };
    };
    let c = 1;
    const pitch = size + pad + gap;
    const inner = w - 2 * PAD;
    if (buttons) {
        c = whole(o.slicerColumns, 50, 0);
        c = Math.min(c === 0 ? Math.max(Math.floor((inner + gap) / (BUTTON_W + gap)), 1) : c, n);
    }
    const total = Math.ceil(n / c);
    const vis = Math.min(Math.max(Math.floor((room + gap) / pitch), 1), total);
    const width = vis < total ? w - PAD - BAR : inner;
    const from = firstOf(Math.floor(whole(input.first, 1e9, 0) / c), total, vis);
    for (let i = from * c; i < Math.min((from + vis) * c, n); i++) {
        const e = entry(i);
        const row = Math.floor(i / c) - from;
        const at = out.prims.length;
        if (buttons) {
            const bw = (width - gap * (c - 1)) / c;
            if (!(bw >= 6)) {
                return out;
            }
            const p = tile(k, PAD + (i % c) * (bw + gap), y + row * pitch, bw, pitch - gap, e.state === 1 ? ink : back !== "" ? back : k.surface, 6, false);
            p.stroke = e.state === 0 ? edge : ink;
            p.sw = e.state === 2 ? 2 : 1;
            out.prims.push(p);
            const s = fit(e.label, size, bw - 12);
            if (s !== "") {
                const t = dressed(text(PAD + (i % c) * (bw + gap) + bw / 2, y + row * pitch + (pitch - gap) / 2, s, size, k.label, "middle"), it);
                if (e.state === 1) {
                    t.fill = inkOn !== "" ? inkOn : onColor(k, ink, ink);
                }
                out.prims.push(t);
            }
            out.hits.push({ row: e.row, prim: at, with: s !== "" ? [at + 1] : [], part: i < lead ? "all" : "item", item: i, state: e.state, label: e.label });
            continue;
        }
        out.prims.push(zone(0, y + row * pitch, PAD + width, pitch));
        const cy = y + row * pitch + (pitch - gap) / 2;
        if (back !== "") {
            const b = rect(PAD - 4, y + row * pitch, width + 4, pitch - gap, back, 1);
            b.role = "band";
            out.prims.push(b);
        }
        const marks = box(out, kept, k, PAD + 1, cy - BOX / 2, e.state, single, ink);
        const s = fit(e.label, size, width - BOX - 10);
        const t = out.prims.length;
        if (s !== "") {
            const l = dressed(text(PAD + BOX + 9, cy, s, size, k.label, "start"), it);
            if (e.state === 1 && inkOn !== "") {
                l.fill = inkOn;
            }
            out.prims.push(l);
        }
        out.hits.push({ row: e.row, prim: at, with: s !== "" ? [t] : [], marks, part: i < lead ? "all" : "item", item: i, state: e.state, label: e.label });
    }
    if (vis < total) {
        scrollBar(out, k, { unit: "items", across: false, first: from * c, shown: vis * c, count: total * c, per: c, step: pitch / c, area: [0, y, w, room], bar: [w - BAR, y, BAR, room] });
    }
    return out;
}
