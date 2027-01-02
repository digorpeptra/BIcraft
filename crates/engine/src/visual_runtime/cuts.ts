// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): what a visual does not draw past
// its limits, counted by its layout and said in one line under it, and why it draws nothing. The TypeScript twin of
// crates/render/src/cuts.rs, held equal by the engine's golden tests. Every limit is in
// docs/dev/render.md, "Limits of BIcraft's own visuals".
"use strict";

import { bare } from "./icon_list";
import { missingImages } from "./marks";
import { cultureOf, word } from "./strings";
import { Look, Prim, clipTo, estW, pushCard, r2, textW, widthUnits, wordParts } from "./style";
import { Notice, noticeBand } from "./zones";

/** Most rows a visual reads: the most Power BI gives it in one data view. */
export const MAX_ROWS = 30000;
/** The height the line takes from the drawing. */
export const ROW = 14;
/** The least height of a visual that has room for the line and a drawing over it. */
const LEAST = 72;
/** From the visual's edges to the line. */
const PAD = 8;
/** The smallest visual that draws its data whatever they are (docs/dev/render.md "In a small place"). */
const SMALLEST = [120, 80];
/** The smallest text the words are written in. */
const LEAST_TEXT = 7;
/** From a line of the words in the middle to the next, in text sizes. */
const LINE = 1.3;

const FIRST_ROWS = "First rows only: {0}";
const SUMS = "Sums that may not be the true total: {0}";
/** The same where its words have no room: a number alone would say nothing. */
const SUMS_SHORT = "Approximate total";
const NO_VALUE = "No values to draw.";
const NONE_ABOVE = "No value above zero to draw.";
const NO_ROOM = "Not enough room to draw.";

/** One thing left out: its phrase and how many (of the first rows, how many are read and of how many). */
export interface Cut {
    key: string;
    counts: number[];
    /** The first of the things left out by their names, written after their number. */
    names?: string[];
    /** What the phrase says in the place of a number: nothing is left out. */
    said?: string;
}

/** Most of the things left out named on the line. */
const NAMED = 3;

/** The least of a name that is shown cut, with its bracket and its ellipsis (in letters). */
const LEAST_NAME = 7;

/** A whole number with the culture's marks. */
function whole(n: number, lang: string): string {
    const c = cultureOf(lang);
    const s = String(n);
    return s.length <= 3 || (s.length === 4 && c.minGrouping >= 2) ? s : s.replace(/\B(?=(\d{3})+$)/g, c.group);
}

/** `s` on lines at most `room` wide, broken between its words, or between the letters of a language that writes no space; null when a word is wider. */
function linesOf(s: string, size: number, room: number): string[] | null {
    const spaced = s.indexOf(" ") >= 0;
    const out: string[] = [];
    let line = "";
    for (const w of spaced ? s.split(" ") : wordParts(s)) {
        if (estW(w, size) > room) {
            return null;
        }
        const next = line + (spaced && line !== "" ? " " : "") + w;
        if (estW(next, size) > room) {
            out.push(line);
            line = w;
        } else {
            line = next;
        }
    }
    out.push(line);
    return out;
}

/** `n` things are left out, in the words of phrase `key` (without a `{0}` it says what an option set lacks). */
export function cut(cuts: Cut[], key: string, n: number): void {
    if (n > 0) {
        cuts.push({ key, counts: key.indexOf("{0}") < 0 ? [] : [n] });
    }
}

/** The things named are left out, in the words of phrase `key` (its `{0}` their number). */
export function namedCut(cuts: Cut[], key: string, names: string[]): void {
    if (names.length > 0) {
        cuts.push({ key, counts: [names.length], names: names.slice(0, NAMED + 1).map((s) => clipTo(bare(s), 40)) });
    }
}

/** The visual adds rows up (`added`): the measures its input says do not add up (`notAdding`) are named. */
export function sums(cuts: Cut[], input: any, added: boolean): void {
    if (added && input && Array.isArray(input.notAdding)) {
        namedCut(cuts, SUMS, input.notAdding.slice(0, 64).filter((n: any) => typeof n === "string"));
    }
}

/** `cuts` with what is said of the images that look `k` asks for and its report does not hold. */
export function withImages(cuts: Cut[], k: Look): Cut[] {
    const out = cuts.slice();
    namedCut(out, "Images not in this report: {0}", missingImages(k.id || null));
    return out;
}

/** What `cuts` say with the marks of `prims` past the `most` a packaged visual draws (absent: no limit), its texts and its lines apart. */
export function withMarks(cuts: Cut[], prims: Prim[], most: any): Cut[] {
    const out = cuts.slice();
    cut(out, "Marks not drawn: {0}", typeof most === "number" ? marksOf(prims) - most : 0);
    return out;
}

/** How many of `prims` are marks: neither texts nor lines. */
function marksOf(prims: Prim[]): number {
    return prims.reduce((a, p) => (p.t === "text" || p.t === "line" ? a : a + 1), 0);
}

/** Leaves out (`left`) the marks of `prims` past the first `most`, which `withMarks` counts: the axes and the words drawn after them stay. */
export function leaveMarks(prims: Prim[], most: any): void {
    let n = typeof most === "number" ? marksOf(prims) - most : 0;
    for (let i = prims.length - 1; i >= 0 && n > 0; i--) {
        if (prims[i].t !== "text" && prims[i].t !== "line") {
            prims[i].left = true;
            n--;
        }
    }
}

/** What one icon of a pictogram stands for: `n`, as it is written, of measure `name`. */
export function unitCut(cuts: Cut[], n: string, name: string): void {
    const of = clipTo(name.trim(), 60);
    cuts.push({ key: "One icon for {0}", counts: [], said: of === "" ? n : `${n} (${of})` });
}

/** There is nothing to draw: no value, or (`low`) none above zero where only those are drawn. */
export function nothing(cuts: Cut[], low: boolean): void {
    cuts.push({ key: low ? NONE_ABOVE : NO_VALUE, counts: [] });
}

/** Why there is nothing to draw, when the layout found so (else null). */
export function whyEmpty(cuts: Cut[] | undefined): string | null {
    const c = (cuts || []).filter((x) => x.key === NO_VALUE || x.key === NONE_ABOVE)[0];
    return c ? c.key : null;
}

/** Whether a `w`×`h` visual has no room for its `items` rows: it is under the smallest size and none of its marks is of the data (`drawn`). */
export function unplaced(cuts: Cut[] | undefined, drawn: boolean, items: number, w: number, h: number): boolean {
    return !drawn && items > 0 && whyEmpty(cuts) === null && (w < SMALLEST[0] || h < SMALLEST[1]);
}

/** A visual that draws nothing (`prims` empty) says why in its middle: `why` (`whyEmpty`), or no room for its `items` rows. The words go on several lines, then smaller; where they have no room either, the rows not drawn are counted ("+250"). */
export function sayEmpty(why: string | null, prims: Prim[], k: Look, lang: string, w: number, h: number, items: number): void {
    if (prims.length > 0 || !isFinite(w) || !isFinite(h)) {
        return;
    }
    const words = word(lang, why !== null ? why : NO_ROOM);
    const room = w - 2 * PAD;
    let size = k.name;
    let lines = linesOf(words, size, room);
    if (lines === null || lines.length * size * LINE > h - 4) {
        size = k.tick;
        lines = linesOf(words, size, room);
    }
    if (lines === null || lines.length * size * LINE > h - 4) {
        const n = Math.floor(room / (size * 0.55));
        const count = "+" + whole(items, lang);
        lines = [why !== null ? (estW(words, size) <= room ? words : n < 2 ? "" : clipTo(words, n)) : items === 0 ? "" : estW(count, size) <= w - 4 ? count : "+"];
    }
    // (under a title of two lines there may be ten pixels: the words are as small as can be read)
    size = Math.min(size, h - 2);
    if (lines[0] === "" || size < LEAST_TEXT) {
        return;
    }
    pushCard(prims, k, w, h);
    const mid = (lines.length - 1) / 2;
    lines.forEach((s, i) => prims.push(textW(w / 2, h / 2 + (i - mid) * size * LINE, s, size, k.text, "middle", 0, 400)));
}

/** How many rows of a layout's input are read, and of how many, when some are not (null: every row is): those past `max`, or past those the data view holds (the input's `unread`: `{all}`, null when they are not counted). */
export function unread(input: any, max: number): number[] | null {
    // the matrix's layout takes the rows it shows (`body`)
    const given = input ? input.rows || input.body : null;
    const rows = Array.isArray(given) ? given.length : 0;
    const left = input && input.unread !== null && typeof input.unread === "object" ? input.unread : null;
    if (left === null && rows <= max) {
        return null;
    }
    const all = left === null ? rows : typeof left.all === "number" ? left.all : null;
    return all === null ? [Math.min(rows, max)] : [Math.min(rows, max), all];
}

/** What a layout left out (`cuts`), the rows not read (`rows`, as `unread` gives them) first. */
export function withRows(cuts: Cut[] | undefined, rows: number[] | null | undefined): Cut[] {
    return (rows ? [{ key: FIRST_ROWS, counts: rows }] : []).concat(cuts || []);
}

/** The input's `unread` for a data view that Power BI cut, undefined for a whole one: `metadata.segment` (more rows can be asked for), or `metadata.dataReduction` alone where the capabilities ask for the first rows only. */
export function unreadOf(dataView: any): any {
    const about = dataView && dataView.metadata;
    return about && (about.segment || about.dataReduction) ? { all: null } : undefined;
}

/** The height left to the drawing in a visual `h` high; `zone` its notice's, when it has one (./zones). */
export function roomOver(cuts: Cut[], h: number, zone?: Notice | null): number {
    const high = zone ? zone.area[3] : h;
    return high >= LEAST && cuts.length > 0 && whyEmpty(cuts) === null ? h - (zone ? zone.row : ROW) : h;
}

/** Says what is left out under the drawing `prims`, laid out `roomOver` high in a `w`×`h` visual, whose card it lengthens. */
export function sayCuts(cuts: Cut[], prims: Prim[], k: Look, lang: string, w: number, h: number, zone?: Notice | null): void {
    if (!zone && prims.length > 0 && prims[0].role === "card" && prims[0].w === r2(w - 2) && prims[0].h === r2(h - ROW - 2)) {
        prims[0].h += ROW;
    }
    const counts = (c: Cut) => (c.said !== undefined ? c.said : c.counts.map((n) => whole(n, lang)).join(" / "));
    const room = zone ? zone.area[2] - 2 * zone.margin : w - 2 * PAD;
    const names = (c: Cut) => (c.names ? ` (${c.names.slice(0, NAMED).join(", ")}${c.names.length > NAMED ? ", …" : ""})` : "");
    const bare = cuts.map((c) => word(lang, c.key, counts(c))).join(" · ");
    let s = cuts.map((c) => word(lang, c.key, counts(c)) + names(c)).join(" · ");
    // (names are cut before a number is)
    if (estW(s, k.tick) > room && !(cuts.some((c) => !!c.names) && estW(bare, k.tick) <= room)) {
        // too narrow for the words, which would lose the numbers (what an option lacks has none)
        s = cuts.map((c) => (c.key === SUMS ? word(lang, SUMS_SHORT) : c.counts.length === 0 ? word(lang, c.key, counts(c)) : (c.key === FIRST_ROWS ? "" : "+") + counts(c))).join(" · ");
    }
    if (estW(s, k.tick) > room) {
        const n = Math.max(Math.floor(room / (k.tick * 0.55)), 0);
        // (a name of which a letter or two is left says less than none)
        s = n < 2 ? "" : s !== bare && estW(bare, k.tick) <= room && n < widthUnits(bare) + LEAST_NAME ? bare : clipTo(s, n);
    }
    if (s === "") {
        return;
    }
    const b = zone ? noticeBand(zone) : null;
    const x = zone && b ? b[0] + zone.margin + Math.max(room - estW(s, k.tick), 0) * zone.align : PAD;
    prims.push(textW(x, b ? b[1] + b[3] / 2 : h - PAD - 1, s, k.tick, k.text, "start", 0, 400));
}

/**
 * The layout `lay` of a `w`×`h` visual with what it leaves out said under it: laid out again a
 * line lower when it leaves something out (`cuts` what one leaves out, `prims` its
 * primitives). The line is drawn by `sayCuts` once the drawing is in place.
 */
export function laidOver<T>(lay: (h: number) => T, h: number, cuts: (out: T) => Cut[], prims: (out: T) => Prim[], zone?: Notice | null): { out: T; cuts: Cut[] } {
    const whole = lay(h);
    const room = roomOver(cuts(whole), h, zone);
    if (room === h) {
        return { out: whole, cuts: [] };
    }
    const out = lay(room);
    return prims(out).length > 0 || prims(whole).length === 0 ? { out, cuts: cuts(out) } : { out: whole, cuts: [] };
}
