// BIcraft Card (docs/formats/table-pack.md "Card"): a value with its label, and the same card
// repeated: one per field, or with a category one per value of it, named after the value, its
// fields side by side. The cards share the visual in the grid that gives them the most room, and
// scroll by rows when they would be too small. The TypeScript twin of
// crates/render/src/chart_pack/card.rs.
"use strict";

import { Cut, MAX_ROWS, nothing } from "./runtime/cuts";
import { PAD, dressed, fit, line, lookOfInput, optBool, optColor, optEnum, optNum, optionsOf, outlined, ownFormat, rect, rowsOf, shownOr, text, textIn } from "./kit";
import { CARD_EDGE, accent, bold, card, cardOf, color, minimal, mix, onColor, textW, widthUnits } from "./runtime/style";
import { widerIn } from "./runtime/identity";
import { nameSize } from "./runtime/room";
import { layoutRanking, noCategory, valued } from "./ranking";
import { BAR, Drawn, anchored, clear, firstOf, heading, namesIn, optsOf, scrollBar, valueText, whole } from "./parts";

/** Most cards and most fields read. */
export const MAX_FIELDS = 12;
/** The space between two fields of a card, and between two cards by default. */
const GAP = 8;
/** An accent bar's width. */
const BAR_W = 4;
/** The narrowest card and field drawn, and a card's width once they scroll. */
const CARD_W = 96;
const FIELD_W = 72;
const SCROLLED_W = 160;

/** Lays out `{rows: [[category, value…]…], names, categoryName, formats, options, text, first}` in a `w`×`h` visual. */
export function layoutCard(input: any, w: number, h: number): Drawn {
    const cuts: Cut[] = [];
    const out: Drawn = { prims: [], hits: [], scroll: [], cuts };
    const k = lookOfInput(input);
    const o = optionsOf(input);
    const names = namesIn(input, MAX_FIELDS);
    const all = rowsOf(input, MAX_ROWS);
    if (!(w >= 24 && h >= 24)) {
        return out;
    }
    const cats = !!input && typeof input.categoryName === "string" && input.categoryName !== "";
    const rows = cats ? all : all.slice(0, 1);
    if (rows.length === 0 || names.length === 0) {
        nothing(cuts, false);
        return out;
    }
    const n = cats ? rows.length : rows.length * names.length;
    const nf = cats ? names.length : 1;
    const align = optEnum(o, "cardAlign", ["start", "center", "end"], cats ? "start" : "center");
    // the texts: the value's card (its size -1 when not set), the labels, the cards' names
    const tl = textIn(input, "labels", -1, k.label);
    const values = shownOr(tl, true);
    const lt = optsOf(o, "label", bold(k) ? k.tick : k.name, k.text);
    let labels = optBool(o, "labelShow", true);
    const above = optEnum(o, "labelPosition", ["below", "above"], "below") === "above";
    const ct = optsOf(o, "cardTitle", k.name + 1, k.label);
    // the cards: their colour when set, the space between them and inside them, their accent bar
    const tint = optColor(o, "cardFill", "");
    const gap = optNum(o, "cardGap", 0, 40, GAP);
    const margin = optNum(o, "cardPadding", 0, 60, PAD);
    // for a presentation: a card's name on a band of the colour, a bar of it beside one without a name
    const banded = bold(k) && cats && !optBool(o, "accentShow", false);
    const strip = optBool(o, "accentShow", bold(k) && !cats) ? optColor(o, "accentColor", color(k, 0)) : "";
    const back = n <= 1 ? cardOf(k, w, h) : null;
    if (back) {
        back.fill = tint !== "" ? tint : back.fill;
        out.prims.push(outlined(back, o, k));
    }
    const top = heading(out, k, o, align, w);
    // the cards as a ranking: a row each, from the first to the last
    const ranked = optBool(o, "rankShow", false);
    if (ranked && cats) {
        layoutRanking(out, k, input, o, rows, names[0], { values: tl, names: ct, labels: lt, labelled: labels }, w, h, top);
        return out;
    }
    // the cards' shadow stays inside the visual
    const room = h - (ranked ? noCategory(out, k, input, w, h) : 0) - top - (n > 1 && k.card && k.shadow ? 4 : 0);
    if (n === 0 || !(room >= 12)) {
        return out;
    }
    let ls = lt.set.size;
    const own = tl.set.size > 0 ? tl.set.size : 0;
    const titleH = cats ? ct.set.size + (banded ? 8 : 6) : 0;
    const perLine = (cw: number) => Math.min(Math.max(Math.floor((cw - 2 * margin + GAP) / (FIELD_W + GAP)), 1), nf);
    // the least height of a card `cw` wide
    const need = (cw: number) => {
        const lines = Math.ceil(nf / perLine(cw));
        return 2 * margin + titleH + lines * ((values ? own || 16 : 0) + (labels ? ls + 4 : 0)) + (lines - 1) * GAP;
    };
    const wide = (c: number, width: number) => (width - gap * (c - 1)) / c;
    const most = Math.min(n, Math.max(Math.floor((w + gap) / (CARD_W + gap)), 1));
    let c = Math.min(whole(o.cardColumns, 50, 0), n);
    if (c === 0) {
        let score = -Infinity;
        for (let i = 1; i <= most; i++) {
            const r = Math.ceil(n / i);
            const cw = wide(i, w);
            const ch = (room - gap * (r - 1)) / r;
            const v = Math.min(cw, ch * 2);
            if (ch >= need(cw) && v > score) {
                c = i;
                score = v;
            }
        }
        if (c === 0) {
            c = n === 1 ? 1 : Math.min(Math.max(Math.floor((w - BAR + gap) / (SCROLLED_W + gap)), 1), most);
        }
    }
    const total = Math.ceil(n / c);
    let cw = wide(c, w);
    let vis = total;
    if (total > 1 && (room - gap * (total - 1)) / total < need(cw)) {
        cw = wide(c, w - BAR);
        vis = Math.min(Math.max(Math.floor((room + gap) / (need(cw) + gap)), 1), total - 1);
    }
    const ch = (room - gap * (vis - 1)) / vis;
    if (!(cw >= 8 && ch >= 8)) {
        return out;
    }
    const from = firstOf(Math.floor(whole(input.first, 1e9, 0) / c), total, vis);
    const drawn: { row: number; title: string; fields: number[]; texts: string[] }[] = [];
    for (let i = from * c; i < Math.min((from + vis) * c, n); i++) {
        const row = cats ? i : 0;
        const fields = cats ? names.map((_, j) => j) : [i];
        drawn.push({
            row,
            title: cats ? valueText(input, 0, rows[row][0], null) : "",
            fields,
            texts: fields.map((j) => valueText(input, 1 + j, rows[row][1 + j], tl, ownFormat(input, 1 + j, row))),
        });
    }
    // one size for every value: what the cards' height and the longest text leave
    const per = perLine(cw);
    const lines = Math.ceil(nf / per);
    const pad = ch < 48 ? Math.min(margin, 3) : margin;
    // the texts keep clear of the accent bar
    const side = strip !== "" ? Math.max(pad, BAR_W + 4) : pad;
    const fw = (cw - side - pad - GAP * (per - 1)) / per;
    // (a name's band stands at the card's edge)
    const lineH = (ch - pad * (banded ? 1.5 : 2) - titleH - GAP * (lines - 1)) / lines;
    labels = labels && (!values || lineH >= (own || 10) + ls + 4);
    let vs = own;
    // (the letters of an identity's font are wider than the layouts take one to be)
    const wv = widerIn(k, "values", tl.set.family);
    const wn = widerIn(k, "names", lt.set.family);
    if (own > 0) {
        // a figure cut short is another figure: it is written smaller than the size asked
        const long = drawn.reduce((a, d) => d.texts.reduce((b, s, i) => (typeof rows[d.row][1 + d.fields[i]] === "number" ? Math.max(b, widthUnits(s)) : b), a), 1);
        vs = Math.min(vs, Math.max(fw / (long * 0.55 * wv) - 0.01, 8));
    } else {
        const long = drawn.reduce((a, d) => d.texts.reduce((b, s) => Math.max(b, widthUnits(s)), a), 1);
        vs = Math.min((lineH - (labels ? ls + 4 : 0)) * (bold(k) ? 0.95 : 0.8), fw * (bold(k) ? 0.36 : 0.3), n === 1 ? (bold(k) ? 84 : 60) : bold(k) ? 44 : 32);
        vs = Math.max(Math.min(vs, Math.max(fw / (long * 0.55 * wv) - 0.01, 9)), 8);
    }
    // the labels at one size, smaller before one is cut
    ls = drawn.reduce((a, d) => d.fields.reduce((b, j) => Math.min(b, nameSize(names[j], ls, fw / wn)), a), ls);
    const one = (values ? vs : 0) + (labels ? ls + (values ? 4 : 0) : 0);
    const block = titleH + lines * one + (lines - 1) * GAP;
    const edge = k.night ? mix(k.surface, "#FFFFFF", 0.08) : CARD_EDGE;
    // cards without a card behind them: a light line between two of them
    const parted = !minimal(k) && !k.card && !banded && tint === "" && !optBool(o, "outlineShow", false);
    for (let i = 0; i < drawn.length && parted; i++) {
        const col = i % c;
        const ox = col * (cw + gap);
        const oy = top + Math.floor(i / c) * (ch + gap);
        if (i >= c) {
            const y = oy - gap / 2;
            out.prims.push(line(col > 0 ? ox - gap : pad, y, col + 1 === c ? ox + cw - pad : ox + cw, y, k.grid, 1));
        }
        if (col > 0) {
            const x = ox - gap / 2;
            out.prims.push(line(x, oy + pad, x, oy + ch - pad, k.grid, 1));
        }
    }
    for (let i = 0; i < drawn.length; i++) {
        const d = drawn[i];
        const ox = (i % c) * (cw + gap);
        const oy = top + Math.floor(i / c) * (ch + gap);
        const mark = out.prims.length;
        const more: number[] = [];
        // a line that would leave a card too small for it is not drawn
        const inside = (y: number, size: number) => y + size <= oy + ch + 0.5;
        if (n > 1 && k.card && cw >= 4) {
            const p = card(k, ox + 1, oy + 1, cw - 2, ch - 2, tint !== "" ? tint : k.surface, edge);
            p.role = "card";
            out.prims.push(outlined(p, o, k));
        } else {
            const p = clear(k, ox, oy, cw, ch);
            if (!back && tint !== "") {
                p.fill = tint;
                p.opacity = 1;
            }
            out.prims.push(back ? p : outlined(p, o, k));
        }
        if (strip !== "") {
            more.push(out.prims.length);
            out.prims.push(accent(k, ox + 1, oy + 1, BAR_W, ch - 2, strip));
        }
        let y = banded ? oy : oy + Math.max((ch - block) / 2, pad);
        let titleInk = k.label;
        if (banded) {
            const ink = optColor(o, "accentColor", color(k, 0));
            const b = rect(ox, oy, cw, titleH - 2, ink, 1);
            b.role = "band";
            more.push(out.prims.length);
            out.prims.push(b);
            titleInk = onColor(k, ink, ink);
        }
        const name = fit(d.title, ct.set.size, cw - side - pad);
        if (name !== "" && inside(y, ct.set.size)) {
            const [x, a] = anchored(align, ox + side, ox + cw - pad);
            more.push(out.prims.length);
            out.prims.push(dressed(textW(x, y + (banded ? (titleH - 2) / 2 : ct.set.size / 2), name, ct.set.size, titleInk, a, 0, 600), ct));
        }
        y += titleH;
        if (banded) {
            y += Math.max((oy + ch - y - (block - titleH)) / 2, 0);
        }
        for (let f = 0; f < d.fields.length; f++) {
            const x0 = ox + side + (f % per) * (fw + GAP);
            const y0 = y + Math.floor(f / per) * (one + GAP);
            const [x, a] = anchored(align, x0, x0 + fw);
            const v = values ? fit(d.texts[f], vs, fw / wv) : "";
            const l = labels ? fit(names[d.fields[f]], ls, fw / wn) : "";
            const yv = y0 + (above && labels ? ls + 4 : 0);
            const yl = y0 + (above || !values ? 0 : vs + 4);
            if (v !== "" && inside(yv, vs)) {
                more.push(out.prims.length);
                out.prims.push(valued(input, o, d.row, dressed(textW(x, yv + vs / 2, v, vs, k.label, a, 0, 700), tl)));
            }
            if (l !== "" && inside(yl, ls)) {
                more.push(out.prims.length);
                out.prims.push(dressed(text(x, yl + ls / 2, l, ls, k.text, a), lt));
            }
        }
        out.hits.push({ row: d.row, prim: mark, with: more, part: "card", field: cats ? -1 : d.fields[0], item: from * c + i });
    }
    if (vis < total) {
        scrollBar(out, k, { unit: "cards", across: false, first: from * c, shown: vis * c, count: total * c, per: c, step: (ch + gap) / c, area: [0, top, w, room], bar: [w - BAR, top, BAR, room] });
    }
    return out;
}

