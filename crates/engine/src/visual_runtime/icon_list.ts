// BIcraft's visual runtime (docs/formats/visual-identity.md "Icons"): the icons of a visual's values as its
// settings give them: which value has which, the rules by the figures, where they stand and in what colour.
// The TypeScript twin of `Icons` in crates/render/src/value_icons.rs. ./value_icons draws them.
"use strict";

import { Identity, setting } from "./marks";
import { iconPicture } from "./pictures";

/** Longest list read, most values with an icon of their own and most rules. */
const MAX_LIST = 30000;
const MAX_VALUES = 200;
const MAX_RULES = 20;

/** An icon as it is drawn: its path on the 24-unit grid, or an image of one's own (./pictures), and its own colour ("": none). */
export interface Drawn {
    art: string;
    pic: any;
    color: string;
}

export interface Rule {
    test: string;
    n: number;
    to: number;
    icon: Drawn;
}

/** The icons of a visual, as its settings give them; `size` and `gap` in parts of the text's size. */
export interface Icons {
    of: Map<string, Drawn>;
    others: Drawn | null;
    rules: Rule[];
    place: string;
    size: number;
    gap: number;
    ink: string;
    color: string;
    disc: boolean;
    discColor: string;
    repeat: number;
}

/** The first letter of a tag (./value_icons), and what fills it; between them the value's place in the table. */
export const TAG = "\uF8FE";
export const FILL = "\uF8FF";
export const FIRST = 0xe000;

/** The value a tagged text names (-1: none), what is written before its tag (a figure), and after it. */
export function parted(s: string): { value: number; before: string; after: string } {
    const at = s.indexOf(TAG);
    if (at < 0) {
        return { value: -1, before: "", after: s };
    }
    let from = at + 2;
    while (s.charAt(from) === FILL) {
        from++;
    }
    const value = s.charCodeAt(at + 1) - FIRST;
    return { value: value >= 0 ? value : -1, before: s.slice(0, at), after: s.slice(from) };
}

/** `s` without its tag. */
export function bare(s: string): string {
    const p = parted(s);
    return p.before + p.after;
}

/** A value as the list knows it: the case and the spaces around it are not told apart, as in DAX. */
export function keyOf(s: string): string {
    return s.trim().toLowerCase();
}

/** Whether `d` is a drawing of absolute moves, lines, curves and closings inside the grid, and nothing else. */
export function isArt(d: any): boolean {
    if (typeof d !== "string" || d.length > MAX_LIST || !/^M( |$)/.test(d)) {
        return false;
    }
    const takes: { [letter: string]: number } = { M: 2, L: 2, C: 6, Z: 0 };
    const words = d.split(" ");
    let i = 0;
    while (i < words.length) {
        const n = Object.prototype.hasOwnProperty.call(takes, words[i]) ? takes[words[i]] : -1;
        if (n < 0) {
            return false;
        }
        for (let k = 1; k <= n; k++) {
            const w = words[i + k];
            if (w === undefined || !/^-?\d+(\.\d+)?$/.test(w) || !(Number(w) >= -2 && Number(w) <= 26)) {
                return false;
            }
        }
        i += n + 1;
    }
    return words.length > 3;
}

function isObject(v: any): boolean {
    return !!v && typeof v === "object" && !Array.isArray(v);
}

const known = (v: any) => typeof v === "number" && isFinite(v);

/** The icons identity `id` holds; null without one that can be drawn. */
export function iconsOf(id: Identity | null): Icons | null {
    const text = setting(id, "icons", "list", "");
    if (text === "") {
        return null;
    }
    let list: any;
    try {
        list = JSON.parse(text);
    } catch (e) {
        return null;
    }
    if (!isObject(list)) {
        return null;
    }
    const arts = new Map<string, string>();
    for (const n of (isObject(list.art) ? Object.keys(list.art) : []).slice(0, MAX_VALUES + MAX_RULES + 1)) {
        if (isArt(list.art[n])) {
            arts.set(n, list.art[n]);
        }
    }
    const drawn = (v: any): Drawn | null => {
        const pic = isObject(v) && typeof v.image === "string" ? iconPicture((id as any).images, v.image) : undefined;
        const art = pic ? "" : pic === undefined && isObject(v) && typeof v.icon === "string" ? arts.get(v.icon) : undefined;
        if (art === undefined) {
            return null;
        }
        return { art, pic: pic || null, color: typeof v.color === "string" && /^#[0-9A-Fa-f]{6}$/.test(v.color) ? v.color.toUpperCase() : "" };
    };
    const of = new Map<string, Drawn>();
    for (const name of isObject(list.of) ? Object.keys(list.of).slice(0, MAX_VALUES) : []) {
        const d = drawn(list.of[name]);
        if (d) {
            of.set(keyOf(name), d);
        }
    }
    const rules: Rule[] = [];
    for (const r of Array.isArray(list.rules) ? list.rules.slice(0, MAX_RULES) : []) {
        const icon = drawn(r);
        const test = isObject(r) ? r.if : "";
        const needs = test === "between" ? known(r.n) && known(r.to) : test === "under" || test === "over" ? known(r.n) : test === "under_target" || test === "over_target";
        if (icon && needs) {
            const both = test === "between";
            rules.push({ test, n: both ? Math.min(r.n, r.to) : r.n, to: both ? Math.max(r.n, r.to) : 0, icon });
        }
    }
    const others = drawn(list.others);
    if (of.size === 0 && !others && rules.length === 0) {
        return null;
    }
    const get = (key: string, def: any) => setting(id, "icons", key, def);
    return {
        of,
        others,
        rules,
        place: get("place", "before"),
        size: get("size", 135) / 100,
        gap: get("gap", 40) / 100,
        ink: get("ink", "text"),
        color: get("color", ""),
        disc: get("disc", false),
        discColor: get("discColor", ""),
        repeat: get("repeat", 0),
    };
}

/** Whether rule `r` is true of figure `v` measured against `target`. */
export function holdsFor(r: Rule, v: number, target: number | null): boolean {
    switch (r.test) {
        case "under":
            return v < r.n;
        case "over":
            return v > r.n;
        case "between":
            return v >= r.n && v <= r.to;
        case "under_target":
            return target !== null && v < target;
        default:
            return target !== null && v > target;
    }
}
