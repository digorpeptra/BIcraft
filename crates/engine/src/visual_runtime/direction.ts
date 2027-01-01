// BIcraft's visual runtime (docs/dev/community-visuals.md "Reading direction"): the setting every
// visual has (`style.direction`: left to right, right to left, or as the host's language is
// written) and the one mirror that turns a finished layout from right to left: its primitives
// and hit points move to the other side of the visual, texts change the side they are anchored
// at and are never reversed. The layouts themselves know nothing of it. This is the TypeScript
// twin of crates/render/src/direction.rs, held equal by the engine's golden tests.
"use strict";

import { r2 } from "./style";

/** The values of `style.direction`, the first the default. */
export const DIRECTIONS = ["ltr", "rtl", "auto"];

/** The scripts written from right to left a locale tag may name (ISO 15924). */
const RTL_SCRIPTS = ["adlm", "arab", "aran", "hebr", "mand", "nkoo", "rohg", "samr", "syrc", "thaa"];
/** The languages written from right to left unless their tag names another script. */
const RTL_LANGUAGES = ["ar", "ckb", "dv", "fa", "glk", "he", "iw", "ji", "ks", "lrc", "mzn", "nqo", "pnb", "prs", "ps", "sd", "sdh", "syr", "ug", "ur", "yi"];

/** Whether the language of a BCP 47 tag (`ar-SA`, `uz-Arab-AF`) is written from right to left. */
export function rtlLocale(locale: string | undefined | null): boolean {
    const parts = typeof locale === "string" ? locale.trim().toLowerCase().split(/[-_]/).slice(0, 8) : [];
    for (const p of parts.slice(1)) {
        if (p.length === 1) {
            // an extension: no script after it
            break;
        }
        if (/^[a-z]{4}$/.test(p)) {
            return RTL_SCRIPTS.indexOf(p) >= 0;
        }
    }
    return parts.length > 0 && RTL_LANGUAGES.indexOf(parts[0]) >= 0;
}

/** Whether a visual whose `style.direction` is `direction` (anything else: the default) is drawn from right to left under the host's `locale`. */
export function turned(direction: any, locale: string | undefined | null): boolean {
    return direction === "rtl" || (direction === "auto" && rtlLocale(locale));
}

/** The base direction of a text, from its first letter (UAX #9, rules P2 and P3): a number or a Latin text keeps its order. */
export function baseDirection(s: string): "ltr" | "rtl" {
    for (const c of Array.from(s)) {
        if (/[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefe\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u.test(c) && /\p{L}/u.test(c)) {
            return "rtl";
        }
        if (/\p{L}/u.test(c)) {
            return "ltr";
        }
    }
    return "ltr";
}

/**
 * A text read from right to left with the sign of each number at its left (`-1.50 ج.م.`): a browser
 * takes a sign that no digit comes before for punctuation and puts it after the digits, unless an
 * invisible mark comes first, as in CLDR's Arabic and Hebrew number patterns. The renderer does the
 * same (crates/render/src/bidi.rs `signs`).
 */
export function signsKept(s: string): string {
    return s.replace(/(^|[^\p{L}\p{N}])([-+\u2212](?=[0-9#°‰\p{Sc}]))/gu, "$1\u200e$2");
}

/** A primitive of a visual `w` pixels wide on the other side of it. */
function mirrored(p: any, w: number): any {
    const q: any = Object.assign({}, p);
    const flip = (x: number) => r2(w - x);
    switch (p.t) {
        case "rect":
            q.x = flip(p.x + p.w);
            if (p.sq === "l" || p.sq === "r") {
                q.sq = p.sq === "l" ? "r" : "l";
                // (a hard shadow stays short of the value, on its new side)
                if (p.cast && !(p.cast.b > 0)) {
                    q.cast = Object.assign({}, p.cast, { x: q.sq === "l" ? Math.min(p.cast.x, 0) : Math.max(p.cast.x, 0) });
                }
            }
            break;
        case "line":
            q.x1 = flip(p.x1);
            q.x2 = flip(p.x2);
            break;
        case "path":
        case "poly":
            q.points = p.points.map((pt: number[]) => [flip(pt[0]), pt[1]]);
            break;
        case "bands":
            return eachPoint(p, (pt) => [flip(pt[0]), pt[1]]);
        case "circle":
            q.cx = flip(p.cx);
            break;
        case "icon":
            // (its drawing is not reversed)
            q.x = r2(w - (p.x + p.side));
            if (p.cut) {
                q.cut = [p.cut[0] === "l" ? "r" : p.cut[0] === "r" ? "l" : p.cut[0], p.cut[1]];
            }
            break;
        case "text":
            q.x = flip(p.x);
            q.anchor = p.anchor === "start" ? "end" : p.anchor === "end" ? "start" : p.anchor;
            q.rotate = p.rotate ? -p.rotate : 0;
            break;
    }
    return q;
}

/** Shapes of many outlines (`t: "bands"`) with each of their points `to` another place. */
function eachPoint(p: any, to: (pt: number[]) => number[]): any {
    const rings = (l: number[][][]) => l.map((r) => r.map(to));
    return Object.assign({}, p, { bands: p.bands.map((b: any) => ({ fill: b.fill, rings: rings(b.rings) })), clip: rings(p.clip) });
}

/** A primitive moved by `dx`. */
function moved(p: any, dx: number): any {
    if (p.t === "bands") {
        return eachPoint(p, (pt) => [r2(pt[0] + dx), pt[1]]);
    }
    const q: any = Object.assign({}, p);
    for (const k of ["x", "x1", "x2", "cx"]) {
        if (typeof p[k] === "number") {
            q[k] = r2(p[k] + dx);
        }
    }
    if (Array.isArray(p.points)) {
        q.points = p.points.map((pt: number[]) => [r2(pt[0] + dx), pt[1]]);
    }
    return q;
}

/** Moves the primitives of `prims` from `from` on by `dx` (a plot beside a legend at the left). */
export function shift(prims: any[], from: number, dx: number): void {
    for (let i = from; i < prims.length; i++) {
        prims[i] = moved(prims[i], dx);
    }
}

/** `p` moved down by `dy`. */
function lowered(p: any, dy: number): any {
    if (p.t === "bands") {
        return eachPoint(p, (pt) => [pt[0], r2(pt[1] + dy)]);
    }
    const q = Object.assign({}, p);
    for (const k of ["y", "cy", "y1", "y2"]) {
        if (typeof q[k] === "number") {
            q[k] = r2(q[k] + dy);
        }
    }
    if (Array.isArray(q.points)) {
        q.points = q.points.map((c: number[]) => [c[0], r2(c[1] + dy)]);
    }
    return q;
}

/** The primitives from `from` on moved down by `dy`. */
export function lower(prims: any[], from: number, dy: number): void {
    for (let i = from; i < prims.length; i++) {
        prims[i] = lowered(prims[i], dy);
    }
}

/** Primitives `from` to `to` (not included) around the vertical `cx` go to the other side as they are: a dial, read clockwise in every language. */
export interface Kept {
    from: number;
    to: number;
    cx: number;
}

/** The primitives of a visual `w` pixels wide, laid out from left to right, drawn from right to left. */
export function mirror(prims: any[], w: number, kept?: Kept[]): any[] {
    const out = prims.map((p) => mirrored(p, w));
    for (const k of kept || []) {
        for (let i = k.from; i < k.to && i < prims.length; i++) {
            out[i] = moved(prims[i], w - 2 * k.cx);
        }
    }
    return out;
}

/** Marks a visual's root as drawn from right to left (its landing page and messages start at the right), or not. */
export function turnRoot(root: Element, rtl: boolean): void {
    root.classList.toggle("bicraft-rtl", rtl);
}
