// BIcraft's visual runtime (docs/formats/visual-identity.md): the settings of a visual identity as
// they are read, and what a layout says of its marks, which the identity dresses (./identity).
"use strict";

import { KEYS, Kind } from "./identity_keys";
import { imagesIn, knownImages } from "./pictures";

/** The settings that are set, `{section: {key: value}}`, each checked. */
export type Identity = { [section: string]: { [key: string]: any } };

function checked(v: any, kind: Kind): any {
    if (Array.isArray(kind)) {
        if (typeof kind[0] === "number") {
            return typeof v === "number" && isFinite(v) ? Math.min(Math.max(v, kind[0]), kind[1] as number) : undefined;
        }
        return (kind as string[][]).some((x) => x[0] === v) ? v : undefined;
    }
    if (kind === "color" || kind === "rule") {
        const c = v && v.solid ? v.solid.color : v;
        return typeof c === "string" && /^#[0-9A-Fa-f]{6}$/.test(c) ? c.toUpperCase() : undefined;
    }
    if (kind === "flag") {
        return typeof v === "boolean" ? v : undefined;
    }
    if (kind === "list") {
        // (its length in bytes, as BIcraft counts it)
        return typeof v === "string" && v.charAt(0) === "{" && unescape(encodeURIComponent(v)).length <= 30000 && !/[\u0000-\u001f\u007f-\u009f]/.test(v) ? v : undefined;
    }
    if (kind === "names") {
        return typeof v === "string" && unescape(encodeURIComponent(v)).length <= 30000 && !/[\u0000-\u001f\u007f-\u009f]/.test(v) && /=\s*#[0-9A-Fa-f]{6}/.test(v) ? v : undefined;
    }
    return typeof v === "string" && v.trim() !== "" && Array.from(v).length <= 200 && !/[\u0000-\u001f\u007f-\u009f]/.test(v) ? v : undefined;
}

/** The settings of `v` that can be drawn; null when none is. */
export function identityOf(v: any): Identity | null {
    if (!v || typeof v !== "object") {
        return null;
    }
    const out: Identity = {};
    for (const section of Object.keys(KEYS)) {
        const given = v[section];
        if (!given || typeof given !== "object") {
            continue;
        }
        for (const key of Object.keys(KEYS[section])) {
            const x = checked(given[key], KEYS[section][key].kind);
            if (x !== undefined) {
                out[section] = out[section] || {};
                out[section][key] = x;
            }
        }
    }
    if (Object.keys(out).length === 0) {
        return null;
    }
    // the images it names, as the report holds them
    const images = knownImages(v.images);
    if (images) {
        out.images = images;
    }
    return out;
}

/** The images that the marks or the ground of `id` ask for and its report does not hold: those of a visual copied to another report in Power BI, which leaves them behind (pictures.rs `missing`). */
export function missingImages(id: Identity | null): string[] {
    const images = (id && id.images) || {};
    const marks = setting(id, "fills", "kind", "") === "image" ? ["image1", "image2", "image3", "image4"].map((key) => setting(id, "fills", key, "")) : [];
    const names: string[] = marks.concat(setting(id, "ground", "image", ""));
    return names.filter((n, i) => n !== "" && !Object.prototype.hasOwnProperty.call(images, n) && names.indexOf(n) === i);
}

/** Whether `section` says where a part of the visual stands (./zones): high contrast keeps it. */
export function isZone(section: string): boolean {
    return /Zone$/.test(section);
}

/** The settings of `id` for its zones (`zones`), or for the drawing; the icons (./icon_list) are of neither. Null when none is set. */
export function parted(id: Identity | null, zones: boolean): Identity | null {
    const out: Identity = {};
    for (const s of id ? Object.keys(id) : []) {
        if (isZone(s) === zones && s !== "icons") {
            out[s] = (id as Identity)[s];
        }
    }
    // (images alone are those of icons)
    return Object.keys(out).some((s) => s !== "images") ? out : null;
}

/** The format object that holds the settings of `section`. */
export function objectOf(section: string): string {
    return "id" + section.charAt(0).toUpperCase() + section.slice(1);
}

/** The settings in a data view's objects (the visual's own, and the report theme's under them). */
export function identityIn(objects: any): Identity | null {
    if (!objects || typeof objects !== "object") {
        return null;
    }
    const v: any = {};
    for (const section of Object.keys(KEYS)) {
        v[section] = objects[objectOf(section)];
    }
    v.images = imagesIn(objects[objectOf("images")]);
    return identityOf(v);
}

/** Setting `key` of `section`, `def` when it is not set. */
export function setting(id: Identity | null | undefined, section: string, key: string, def: any): any {
    const s = id ? id[section] : undefined;
    const v = s ? s[key] : undefined;
    return v === undefined ? def : v;
}

/**
 * What a primitive is: `bar` grows from a baseline, `block` stands between two others, `tile` is
 * a piece of a mosaic, `step` one of a scale of colours, whose fill is its value, `under` the shadow of shapes side by side, `area` a translucent shape, `swatch` a legend's, `plate` holds texts, `dot`
 * a point; `value` and `name` the texts.
 */
export type Mark = "bar" | "block" | "tile" | "step" | "under" | "area" | "flow" | "swatch" | "plate" | "dot" | "value" | "name";

/** Where a primitive keeps what it is: symbols, which copies keep and which are no part of its JSON. */
const MARK = Symbol("mark");
const OWN = Symbol("own");
const INKED = Symbol("inked");

/** Primitive `p`, which is a `mark`. */
export function marked<T>(p: T, mark: Mark): T {
    (p as any)[MARK] = mark;
    return p;
}

/** What primitive `p` is, null for what only helps to read. */
export function markOf(p: any): Mark | null {
    return (p && p[MARK]) || null;
}

/** Primitive `p`, whose outline (a mark) or weight (a text) the visual's own settings gave: the identity leaves it. */
export function owned<T>(p: T): T {
    (p as any)[OWN] = true;
    return p;
}

/** Text `p`, whose colour the visual's own settings gave. */
export function ownInk<T>(p: T): T {
    (p as any)[INKED] = true;
    return p;
}

/** Whether the visual's own settings gave text `p` its colour. */
export function hasOwnInk(p: any): boolean {
    return !!p && p[INKED] === true;
}

/** Where a bar keeps the side of its baseline, whose corners a stack or a square look took. */
const SIDE = Symbol("side");

/** Bar `p` from a baseline at side `sq`. */
export function based<T>(p: T, sq: string): T {
    (p as any)[SIDE] = sq;
    return marked(p, "bar");
}

/** The side of bar `p`'s baseline ("" for one without). */
export function sideOf(p: any): string {
    return p.sq || p[SIDE] || "";
}

/** Whether the visual's own settings gave `p` its outline or weight. */
export function isOwned(p: any): boolean {
    return !!p && p[OWN] === true;
}

/** The end of a bar: `n` a part of the most there is room for (`round`: a half circle at 1), or pixels. */
export interface End {
    kind: "straight" | "round" | "pixels" | "slant";
    n: number;
}

/** The end identity `id` gives the bars; null when it says nothing of it. `shape` and `size` are the earlier form of `round` and `slant`. */
export function endOf(id: Identity | null | undefined): End | null {
    const slant = setting(id, "bars", "slant", 0);
    if (slant > 0) {
        return { kind: "slant", n: slant };
    }
    const round = setting(id, "bars", "round", -1);
    if (round >= 0) {
        return round > 0 ? { kind: "round", n: round / 100 } : { kind: "straight", n: 0 };
    }
    const shape = setting(id, "bars", "shape", "");
    return shape === "square" ? { kind: "straight", n: 0 } : shape === "pill" ? { kind: "round", n: 1 } : shape === "rounded" ? { kind: "pixels", n: setting(id, "bars", "size", 6) } : shape === "slanted" ? { kind: "slant", n: setting(id, "bars", "size", 16) } : null;
}
