// BIcraft's visual runtime (docs/formats/visual-identity.md "A small motif on a colour"): the mark keeps
// its colour, and an icon or a logo of one's own is repeated over it in one ink, by default the one that
// reads best there, just strong enough to be seen. The TypeScript twin of crates/render/src/motif.rs, held
// equal by the engine's tests; ./pictures lays it as an image.
"use strict";

import { isArt, keyOf } from "./icon_list";
import { Identity, Mark, setting } from "./marks";
import { artPicture, knownOf } from "./pictures";
import { Look, contrast, mix, onColor, r2 } from "./style";

/** Most motifs for the colours in order, and for values. */
const MAX_MARKS = 4;
const MAX_VALUES = 200;
/** The side of a motif and what is left between two, in pixels. */
const SIZE = 14;
const GAP = 14;
/** The least side a motif is drawn at, and the narrowest bar that takes one. */
const LEAST = 7;
const NARROW = 10;
/** The contrast a motif without a strength of its own has with the colour under it: on a mark, on a ground. */
const SEEN = 1.5;
const FAINT = 1.14;
/** The contrast a text keeps. */
const READ = 4.5;
/** The motif of a mark in a legend: the part of the swatch it takes. */
const SWATCH = 0.86;
/** The part of a point too small for a mosaic that its one motif takes. */
const ALONE = 0.52;

interface Drawn {
    name: string;
    art: string;
    image: any;
}

/** The motifs of a section, as its settings give them. */
export interface Motifs {
    marks: Drawn[];
    of: Map<string, Drawn>;
    size: number;
    gap: number;
    turn: number;
    bricks: boolean;
    ink: string;
    color: string;
    strength: number | null;
    seen: number;
}

/** The shape a motif is laid on: its mark, the side it grows from, its box, and what it is. */
export interface Shape {
    mark: Mark | null;
    side: string;
    at: number[];
    t: string;
}

const isObject = (v: any) => !!v && typeof v === "object" && !Array.isArray(v);

/** The motifs `section` of `id` holds; null without one that can be drawn. */
export function motifsOf(id: Identity | null, section: string): Motifs | null {
    const text = setting(id, section, "motifs", "");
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
    const own = (o: any, k: string) => (isObject(o) && Object.prototype.hasOwnProperty.call(o, k) ? o[k] : undefined);
    const drawn = (v: any): Drawn | null => {
        if (!isObject(v)) {
            return null;
        }
        if (typeof v.image === "string") {
            const image = knownOf((id as any).images, v.image);
            return image ? { name: v.image, art: "", image } : null;
        }
        const art = typeof v.icon === "string" ? own(list.art, v.icon) : undefined;
        return isArt(art) ? { name: v.icon, art, image: { w: 24, h: 24, opaque: false } } : null;
    };
    const marks = (Array.isArray(list.marks) ? list.marks.slice(0, MAX_MARKS) : []).map(drawn).filter((d: Drawn | null) => d !== null) as Drawn[];
    const of = new Map<string, Drawn>();
    for (const name of isObject(list.of) ? Object.keys(list.of).slice(0, MAX_VALUES) : []) {
        const d = drawn(list.of[name]);
        if (d) {
            of.set(keyOf(name), d);
        }
    }
    if (marks.length === 0 && of.size === 0) {
        return null;
    }
    const strength = setting(id, section, "motifStrength", null);
    return {
        marks,
        of,
        size: setting(id, section, "motifSize", SIZE),
        gap: setting(id, section, "motifGap", GAP),
        turn: setting(id, section, "motifTurn", 0),
        bricks: setting(id, section, "motifRows", "") !== "straight",
        ink: setting(id, section, "motifInk", ""),
        color: setting(id, section, "motifColor", ""),
        strength: strength === null ? null : strength / 100,
        seen: section === "ground" ? FAINT : SEEN,
    };
}

/** The first of `names` that has a motif of its own; "" for none. */
export function valueOf(m: Motifs, names: string[]): string {
    return names.map(keyOf).filter((k) => m.of.has(k))[0] || "";
}

/** The ink over `fill` and how strong it is. */
function inked(m: Motifs, k: Look, fill: string): { ink: string; part: number } {
    const inks: { [kind: string]: string } = { white: "#FFFFFF", dark: k.dark, lighter: mix(fill, "#FFFFFF", 0.6), darker: mix(fill, "#000000", 0.6), own: m.color };
    const ink = inks[m.ink] || onColor(k, fill, fill);
    if (m.strength !== null) {
        return { ink, part: r2(m.strength) };
    }
    // as strong on a pale colour as on a deep one
    for (let n = 1; n < 20; n++) {
        const part = r2(n * 0.05);
        if (contrast(mix(fill, ink, part), fill) >= m.seen) {
            return { ink, part };
        }
    }
    return { ink, part: 1 };
}

/** The motif of a mark whose colour is the `n`-th (`value`: that of its value), over `fill`, which is seen as `under`; null for one without a motif, or too small for it. */
export function motifOn(m: Motifs, k: Look, value: string, n: number, fill: string, under: string, s: Shape): any {
    const d = (value !== "" && m.of.get(value)) || (m.marks.length > 0 ? m.marks[n % m.marks.length] : null);
    if (!d) {
        return null;
    }
    const { ink, part } = inked(m, k, under);
    const [iw, ih] = [Math.max(d.image.w, 1), Math.max(d.image.h, 1)];
    const [x, y, w, h] = s.at;
    const least = Math.min(w, h);
    const pic: any = { name: d.name, w: 0, h: 0, r: "whole", g: 0, a: 0, ink, back: fill, o: part };
    const out = () => artPicture(pic, d.art, d.image);
    if (s.mark === "swatch") {
        // (a few pixels: whole and as strong as it can be)
        pic.w = pic.h = SWATCH;
        pic.o = 1;
        return least >= LEAST ? out() : null;
    }
    if (s.t === "circle" && least < m.size * 2.6) {
        pic.w = pic.h = ALONE;
        return least * ALONE >= LEAST ? out() : null;
    }
    const upright = s.side === "b" || s.side === "t";
    let side = m.size;
    if (s.mark === "bar" && s.side !== "") {
        // a thin bar has smaller ones, all along it
        const across = upright ? w : h;
        if (across < NARROW) {
            return null;
        }
        side = Math.min(side, Math.max(across * 0.62, LEAST));
    } else if (least < side * 1.1) {
        return null;
    }
    const px = (v: number) => Math.max(Math.floor((v * side) / Math.max(iw, ih) + 0.5), 1);
    [pic.w, pic.h] = [px(iw), px(ih)];
    let [gap, gapY] = [m.gap, m.gap];
    pic.a = m.turn;
    let few = false;
    // the motifs are whole from side to side: the space between them gives way
    const fitted = (long: number, of: number) => {
        const c = Math.max(Math.round(long / (of + m.gap)), 1);
        few = few || c < 3;
        return r2(Math.max(long / c - of, 0));
    };
    if (s.t === "rect" && m.turn === 0 && s.mark !== null) {
        const bar = s.mark === "bar" && s.side !== "";
        gap = bar && !upright ? gap : fitted(w, pic.w);
        gapY = bar && upright ? gapY : fitted(h, pic.h);
    }
    pic.g = gap;
    if (gapY !== gap) {
        pic.gy = gapY;
    }
    pic.r = m.bricks && !few ? "bricks" : "side";
    if (s.mark === "bar" && (s.side === "t" || s.side === "l")) {
        // from the baseline, as those that grow the other way
        pic.from = [x, y, w, h].map(r2);
    }
    return out();
}

/** The motif laid over a ground from `a` to `b`, in the box `at`. */
export function motifGround(m: Motifs, k: Look, a: string, b: string, at: number[]): any {
    const pic = motifOn(m, k, "", 0, "", mix(a, b, 0.5), { mark: null, side: "", at, t: "rect" });
    if (pic) {
        pic.from = at.map(r2);
    }
    return pic;
}

/** The plate a text in `ink` needs over the ground `g` that `m` is laid on: the ground's colour where the ink would not read on the motif, "" else. */
export function plateOn(m: Motifs, k: Look, ink: string, g: Ground): string {
    const over = inked(m, k, mix(g.a, g.b, 0.5));
    const reads = [g.a, g.b].every((c) => Math.min(contrast(ink, c), contrast(ink, mix(c, over.ink, over.part))) >= READ);
    return !reads ? g.a : "";
}

/** The colours of a ground, from one end to the other. */
export interface Ground {
    a: string;
    b: string;
}

export function groundOf(k: Look): Ground {
    const set = setting(k.id, "ground", "color", "");
    const a = set || k.back;
    const b = set ? setting(k.id, "ground", "to", a) : a;
    return { a, b };
}
