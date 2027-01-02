// BIcraft's table pack (docs/formats/table-pack.md): what the layouts of the card, the list slicer
// and the matrix share: a layout's result with its scroll bars, the bar's drawing, the text
// settings kept in flat options, and the turn from right to left. The TypeScript twin of
// crates/render/src/chart_pack/table.rs, held equal by the engine's golden tests
// (crates/engine/tests/report/table_pack_tests.rs). Nothing here touches the browser.
"use strict";

import { FormatUnit, Hit, Out, PAD, Prim, cellLabel, dressed, drawSaid, fit, fmtAuto, langOf, localNum, optBool, r2, rect, textOpts, turnedInput } from "./kit";
import { TextOpts } from "./spec";
import { mirror } from "./runtime/direction";
import { mirrorZones } from "./runtime/zones";
import { formatNumber } from "./runtime/format";
import { Look, textW, widthUnits } from "./runtime/style";
import { word } from "./runtime/strings";

/** The width a scroll bar takes. */
export const BAR = 10;
/** Most characters read of a cell's or a name's text. */
export const MAX_CHARS = 400;
/** Numbers of this size and beyond take no format string. */
const MAX_FORMATTED = 1e15;

/** A scroll bar of a layout: `count` items of which `shown` fit whole, from item `first`. */
export interface Scroll {
    unit: string;
    /** It runs sideways. */
    across: boolean;
    first: number;
    shown: number;
    count: number;
    /** The items one step scrolls (a row of cards). */
    per: number;
    /** An item's length along the bar. */
    step: number;
    /** Where the wheel scrolls, and the bar's strip (x, y, w, h). */
    area: number[];
    bar: number[];
    /** The thumb's start and length along the strip. */
    thumb: number[];
    /** The first item in view before the reader scrolled, when it is not 0 (a tree). */
    start?: number;
}

/** A layout's result: a hit's `with` names more primitives that show its state. */
export interface Drawn extends Out {
    prims: Prim[];
    hits: Hit[];
    scroll: Scroll[];
}

/** An option number as a whole count from 0 to `max` (`def` when it is not one). */
export function whole(v: any, max: number, def: number): number {
    return typeof v === "number" && isFinite(v) ? Math.floor(Math.min(Math.max(v, 0), max)) : def;
}

/** The first item to draw when the reader asked for `want`: the last items end the view. */
export function firstOf(want: number, count: number, shown: number): number {
    return Math.min(want, Math.max(count - shown, 0));
}

/** Draws a scroll bar's thumb and records the bar. */
export function scrollBar(out: Drawn, k: Look, s: { unit: string; across: boolean; first: number; shown: number; count: number; per: number; step: number; area: number[]; bar: number[]; start?: number }): void {
    const track = s.across ? s.bar[2] : s.bar[3];
    const len = Math.min(Math.max((s.shown / Math.max(s.count, 1)) * track, Math.min(20, track)), track);
    const at = Math.min(Math.max((track - len) * (s.first / Math.max(s.count - s.shown, 1)), 0), track - len);
    const p = s.across ? rect(s.bar[0] + at, s.bar[1] + 3, len, 5, k.text, 1) : rect(s.bar[0] + 3, s.bar[1] + at, 5, len, k.text, 1);
    p.rx = 2.5;
    out.prims.push(p);
    const bar: Scroll = {
        unit: s.unit,
        across: s.across,
        first: s.first,
        shown: s.shown,
        count: s.count,
        per: s.per,
        step: r2(s.step),
        area: s.area.map(r2),
        bar: s.bar.map(r2),
        thumb: [r2(at), r2(len)],
    };
    if (s.start) {
        bar.start = s.start;
    }
    out.scroll.push(bar);
}

/** A text's settings in the flat options `<prefix>Family`, `<prefix>Size`, `<prefix>Color`, `<prefix>Bold`, `<prefix>Italic` and `<prefix>Underline`, `size` and `ink` by default. */
export function optsOf(o: any, prefix: string, size: number, ink: string): TextOpts {
    return textOpts({ t: { family: o[prefix + "Family"], size: o[prefix + "Size"], color: o[prefix + "Color"], bold: o[prefix + "Bold"], italic: o[prefix + "Italic"], underline: o[prefix + "Underline"] } }, "t", size, ink);
}

/** A text option as set, on one line. */
export function lineOf(s: any, max: number): string {
    if (typeof s !== "string") {
        return "";
    }
    // (cut between two letters, never in one: a short text is not cut)
    const cut = s.length <= max ? s : Array.from(s.slice(0, 2 * max)).slice(0, max).join("");
    return cut.replace(/[\u0000-\u001f\u007f-\u009f]+/g, " ");
}

/** The input's names (of the fields of its last role), at most `max`. */
export function namesIn(input: any, max: number): string[] {
    const l: any[] = input && Array.isArray(input.names) ? input.names : [];
    return l.slice(0, max).map((n) => lineOf(n, 80));
}

/** A number written with its field's format string (as `1.00E+300` from MAX_FORMATTED on); without one, as BIcraft's visuals write numbers. */
export function numberText(v: number, f: string, lang: string): string {
    const g = Array.from(f).slice(0, 200).join("").trim();
    if (Math.abs(v) >= MAX_FORMATTED) {
        return localNum(v.toExponential(2).replace("e", "E"), lang);
    }
    return g === "" ? localNum(fmtAuto(v), lang) : formatNumber(v, g, lang);
}

/** Cell `v` of the input's column `c` as text: `(Blank)` without a value, a number with its format (`own` when the cell has one), or with the units and decimals of `t`; a name (`t` null) that is a whole number without a format has no separators (a year). */
export function valueText(input: any, c: number, v: any, t: TextOpts | null, own?: any): string {
    const lang = langOf(input);
    if (typeof v === "number" && isFinite(v)) {
        const f = typeof own === "string" ? own : Array.isArray(input.formats) && typeof input.formats[c] === "string" ? input.formats[c] : "";
        if (t === null && f.trim() === "" && Number.isSafeInteger(v)) {
            return String(v === 0 ? 0 : v);
        }
        const s = numberText(v, f, lang);
        return t ? new FormatUnit(f, lang).label(t, v, Math.abs(v), s) : s;
    }
    const s = lineOf(typeof v === "string" && v.length > MAX_CHARS ? v : cellLabel(input, c, v), MAX_CHARS);
    return s === "" ? say(input, "(Blank)") : s;
}

/** The phrase `key` of the catalogue (its English) in the input's language. */
export function say(input: any, key: string): string {
    return word(langOf(input), key);
}

/** Where a text of alignment `align` (start, center, end) is anchored between `x0` and `x1`, and its anchor. */
export function anchored(align: string, x0: number, x1: number): [number, string] {
    return align === "start" ? [x0, "start"] : align === "end" ? [x1, "end"] : [(x0 + x1) / 2, "middle"];
}

/** Draws the title the options give (`headingShow`, `headingText` and its font) at the top; the height it takes (0 without one). */
export function heading(out: Drawn, k: Look, o: any, align: string, w: number): number {
    const t = optsOf(o, "heading", k.name + 2, k.label);
    const size = t.set.size;
    const s = optBool(o, "headingShow", true) ? fit(lineOf(o.headingText, 200), size, w - 2 * PAD) : "";
    if (s === "") {
        return 0;
    }
    const [x, a] = anchored(align, PAD, w - PAD);
    out.prims.push(dressed(textW(x, PAD + size / 2, s, size, k.label, a, 0, 600), t));
    return PAD + size + 4;
}

/** A place that takes the pointer and is never seen (`role: hit`). */
export function zone(x: number, y: number, w: number, h: number): Prim {
    const p = rect(x, y, w, h, "#FFFFFF", 0);
    p.role = "hit";
    return p;
}

/** A surface a data point stands on, not seen itself (`role: card`: an outline in high contrast). */
export function clear(k: Look, x: number, y: number, w: number, h: number): Prim {
    const p = rect(x, y, w, h, k.surface, 0);
    p.role = "card";
    return p;
}

/** The widest of the texts in average letters (at least 1). */
export function widest(l: string[]): number {
    return l.reduce((a, s) => Math.max(a, widthUnits(s)), 1);
}

/** A finished layout in its input's reading direction: its scroll bars move with its primitives. */
export function turnTable(input: any, out: Drawn, w: number): Drawn {
    drawSaid(input, out, w);
    if (!turnedInput(input)) {
        return out;
    }
    const flip = (b: number[]) => [r2(w - b[0] - b[2]), b[1], b[2], b[3]];
    return {
        prims: mirror(out.prims, w, out.kept),
        hits: out.hits,
        zones: out.zones ? mirrorZones(out.zones, w) : undefined,
        scroll: out.scroll.map((s) => Object.assign({}, s, { area: flip(s.area), bar: flip(s.bar), thumb: s.across ? [r2(s.bar[2] - s.thumb[0] - s.thumb[1]), s.thumb[1]] : s.thumb })),
    };
}


