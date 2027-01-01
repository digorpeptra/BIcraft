// BIcraft's visual runtime (docs/formats/visual-identity.md "An image of one's own"): an image as a
// fill and as a ground: its tile, how it repeats, in its own colours or as a stencil in one colour.
// The report's theme holds the images once, as `data:` texts among the properties every visual of ours
// reads; nothing is fetched. The TypeScript twin of crates/render/src/pictures.rs: a layout says how
// the image is laid (`pictureOf`), held equal by the engine's tests, and `laidPattern` draws it as an
// SVG pattern.
"use strict";

import { Shape } from "./sheet";

/** The longer side of an image at 100 %, in pixels: a smaller one keeps its own size. */
const WHOLE = 64;
/** The least and the largest side of a tile, in pixels. */
const LEAST = 4;
const MOST = 2000;
/** The longest text read as an image. */
const MAX_TEXT = 400000;

/** An image of the report: its size, whether it has no transparency, and its `data:` text. */
export interface Known {
    w: number;
    h: number;
    opaque: boolean;
    url?: string;
}

/** Where a primitive's image keeps its `data:` text: a symbol, which copies keep and which is no part of its JSON. */
const TEXT = Symbol("text");
/** Where a small motif (./motifs) keeps the drawing of its icon ("": an image). */
const ART = Symbol("art");

/** The images of the format object `idImages`, by name; a text that is no PNG of the kind the engine writes is left out. */
export function imagesIn(object: any): { [name: string]: Known } {
    const out: { [name: string]: Known } = {};
    for (const key of object && typeof object === "object" ? Object.keys(object) : []) {
        const url = object[key];
        const m = typeof url === "string" && url.length <= MAX_TEXT ? /^data:image\/png;name=([^;,]+);base64,([A-Za-z0-9+/]+=*)$/.exec(url) : null;
        if (!m) {
            continue;
        }
        try {
            // the header says the size, and whether each pixel has an opacity
            const head = atob(m[2].slice(0, 44));
            const at = (i: number) => head.charCodeAt(i) * 16777216 + head.charCodeAt(i + 1) * 65536 + head.charCodeAt(i + 2) * 256 + head.charCodeAt(i + 3);
            const k = { w: at(16), h: at(20), opaque: head.charCodeAt(25) === 2, url };
            if (head.slice(1, 4) === "PNG" && k.w > 0 && k.h > 0) {
                out[decodeURIComponent(m[1])] = k;
            }
        } catch (e) {
            // not an image: the marks stay plain
        }
    }
    return out;
}

/** The images of an identity's `images`, `{name: {w, h, opaque}}`; null for none. */
export function knownImages(v: any): { [name: string]: Known } | null {
    const out: { [name: string]: Known } = {};
    for (const name of v && typeof v === "object" ? Object.keys(v).slice(0, 16) : []) {
        const x = v[name];
        if (x && x.w >= 1 && x.w <= 20000 && x.h >= 1 && x.h <= 20000) {
            out[name] = x;
        }
    }
    return Object.keys(out).length > 0 ? out : null;
}

/** The image `name` of the report; undefined for one it does not hold. */
export function knownOf(images: any, name: string): Known | undefined {
    return images && Object.prototype.hasOwnProperty.call(images, name) ? images[name] : undefined;
}

/** The small motif laid as `pic` says, of the drawing `art` on the 24-unit grid or of an image (./motifs). */
export function artPicture(pic: any, art: string, image: Known): any {
    pic[TEXT] = image;
    pic[ART] = art;
    return pic;
}

/** Whether `pic` is a small motif over the mark's own colour. */
export function isMotif(pic: any): boolean {
    return !!pic && pic[ART] !== undefined;
}

const whole = (n: number) => Math.floor(n + 0.5);
const cents = (n: number) => Math.round(n * 100) / 100;

/** The image `name` as the settings `s` of a section lay it, over `back`, as a stencil in `ink` where they ask one; null for an image the report does not hold. */
export function pictureOf(images: any, s: any, name: string, ink: string, back: string): any {
    const image = knownOf(images, name);
    if (!image) {
        return null;
    }
    const get = (key: string, def: any) => (s && s[key] !== undefined ? s[key] : def);
    const repeat = get("imageRepeat", "side");
    const once = repeat === "whole" || repeat === "cover";
    const points = get("imageUnit", "") === "points";
    const gap = whole(get("imageGap", 0));
    let w: number;
    let h: number;
    if (once) {
        // (points say the size of a tile: an image drawn once has the shape's)
        w = h = cents(points ? 1 : get("imageSize", 100) / 100);
    } else {
        const size = get("imageSize", undefined);
        const k = points && size !== undefined ? (size * 4) / 3 / image.w : (Math.min(WHOLE / Math.max(image.w, image.h), 1) * (size === undefined ? 100 : size)) / 100;
        const side = (n: number) => whole(Math.min(Math.max(n * k, LEAST), MOST));
        [w, h] = [side(image.w), side(image.h)];
        // half a tile is a whole number of pixels
        if (repeat === "bricks" && (w + gap) % 2 !== 0) {
            w += 1;
        }
    }
    const out: any = { name, w, h, r: repeat, g: once ? 0 : gap, a: get("imageTurn", 0), ink: get("imageInk", "own") === "mark" ? ink : "", back, o: cents(get("imageOpacity", 100) / 100) };
    out[TEXT] = image;
    return out;
}

/** The image `name` whole, once and in its own colours: an icon beside a value (./value_icons); null for an image the report does not hold. */
export function iconPicture(images: any, name: string): any {
    return pictureOf(images, { imageRepeat: "whole" }, name, "", "");
}

/** The same drawn once over the whole of a small shape: a legend's swatch. */
export function sampleOf(p: any): any {
    const out = Object.assign({}, p, { w: 1, h: 1, g: 0, r: "cover" });
    delete out.from;
    return out;
}

/** The box of a primitive: left, top, width, height. */
function boxed(p: any): number[] {
    if (p.t === "circle") {
        return [p.cx - p.r, p.cy - p.r, 2 * p.r, 2 * p.r];
    }
    if (p.t !== "poly") {
        return [p.x, p.y, p.w, p.h];
    }
    const [x0, y0] = [0, 1].map((k) => p.points.reduce((a: number, q: number[]) => Math.min(a, q[k]), Infinity));
    const [x1, y1] = [0, 1].map((k) => p.points.reduce((a: number, q: number[]) => Math.max(a, q[k]), -Infinity));
    return [x0, y0, x1 - x0, y1 - y0];
}

function make(name: string, attrs: { [k: string]: any }): Shape {
    return new Shape(name, attrs);
}

/** What draws an svg's definitions: `once(key, build)` gives the id of the one of `key`, built and added the first time. */
export type Defs = (key: string, build: (id: string) => Shape) => string;

/** The colour matrix of a stencil in `ink`: what is not transparent, or, in an image without transparency, what is dark (and nothing in the room between two). */
function matrix(ink: string, opaque: boolean): string {
    const [r, g, b] = [1, 3, 5].map((i) => cents((parseInt(ink.slice(i, i + 2), 16) / 255) * 100) / 100);
    return `0 0 0 0 ${r} 0 0 0 0 ${g} 0 0 0 0 ${b} ${opaque ? "-0.2126 -0.7152 -0.0722 1 0" : "0 0 0 1 0"}`;
}

/** The id of the pattern that fills primitive `p` with its image `p.pic`; "" when its text is not at hand. */
export function laidPattern(defs: Defs, p: any): string {
    const pic = p.pic;
    const image: Known | undefined = pic[TEXT];
    const art: string = pic[ART] || "";
    if (!image || (!image.url && art === "")) {
        return "";
    }
    const url = image.url;
    const [x, y, bw, bh] = pic.from || boxed(p);
    const once = pic.r === "whole" || pic.r === "cover";
    let [w, h, cw, ch, px, py] = [pic.w, pic.h, 0, 0, x, pic.from ? y : y + bh];
    // where the image stands in the cell: its corner, and whether it is mirrored across and down
    let places: number[][];
    let corner = "";
    if (once) {
        // turned, it still fills the shape, or still holds in it
        const [sin, cos] = [Math.abs(Math.sin((pic.a * Math.PI) / 180)), Math.abs(Math.cos((pic.a * Math.PI) / 180))];
        const turned = (a: number, b: number) => [a * cos + b * sin, a * sin + b * cos];
        const [box, own] = [turned(bw, bh), turned(image.w, image.h)];
        const fit = pic.r === "cover" ? Math.max(box[0] / image.w, box[1] / image.h) * Math.max(pic.w, 1) : Math.min(bw / own[0], bh / own[1]) * pic.w;
        [w, h] = [Math.max(image.w * fit, 1), Math.max(image.h * fit, 1)];
        // the cell holds the shape however it is turned: nothing is seen twice
        const long = Math.sqrt(bw * bw + bh * bh);
        // (a pixel more, so that no edge of the next one shows)
        [cw, ch] = [Math.max(w, pic.a === 0 ? bw : long) + 2, Math.max(h, pic.a === 0 ? bh : long) + 2];
        [px, py] = [x + bw / 2, y + bh / 2];
        corner = ` translate(${-cw / 2} ${-ch / 2})`;
        places = [[(cw - w) / 2, (ch - h) / 2, 0, 0]];
    } else {
        const gy = pic.gy === undefined ? pic.g : pic.gy;
        const [sx, sy, half, low] = [w + pic.g, h + gy, whole(pic.g / 2), whole(gy / 2)];
        [cw, ch] = pic.r === "bricks" ? [sx, 2 * sy] : pic.r === "mirror" ? [2 * sx, 2 * sy] : [sx, sy];
        // (the one that leaves the cell on the right comes in again on the left)
        places = pic.r === "bricks" ? [[half, low, 0, 0], [half + sx / 2, low + sy, 0, 0], [half - sx / 2, low + sy, 0, 0]] : pic.r === "mirror" ? [[half, low, 0, 0], [half + sx, low, 1, 0], [half, low + sy, 0, 1], [half + sx, low + sy, 1, 1]] : [[half, low, 0, 0]];
    }
    const held = art !== "" ? defs(`motif ${art} ${w} ${pic.ink}`, (id) => {
        // (its lines have the ink themselves: no filter)
        const all = make("g", { id });
        all.appendChild(make("path", { d: art, fill: "none", stroke: pic.ink, "stroke-width": 2, "stroke-linecap": "round", "stroke-linejoin": "round", transform: `scale(${w / 24})` }));
        return all;
    }) : defs(`picture ${pic.name} ${w} ${h}`, (id) => make("image", { id, href: url, width: w, height: h, preserveAspectRatio: "none" }));
    const inked = pic.ink === "" || art !== "" ? "" : defs(`stencil ${pic.ink} ${image.opaque}`, (id) => {
        const f = make("filter", { id, x: 0, y: 0, width: 1, height: 1, "color-interpolation-filters": "sRGB" });
        f.appendChild(make("feColorMatrix", { type: "matrix", values: matrix(pic.ink, image.opaque) }));
        return f;
    });
    // one cell for all the shapes it fills, and for each the place it starts from
    const cell = defs(`cell ${art || pic.name} ${[w, h, cw, ch, pic.r, pic.g, pic.o].join(" ")} ${pic.ink} ${pic.back}`, (id) => {
        const g = make("pattern", { id, width: cw, height: ch, patternUnits: "userSpaceOnUse" });
        if (pic.back !== "") {
            g.appendChild(make("rect", { x: 0, y: 0, width: cw, height: ch, fill: pic.back }));
        }
        const all = make("g", { opacity: pic.o });
        if (inked !== "") {
            all.setAttribute("filter", `url(#${inked})`);
        }
        for (const [tx, ty, across, down] of places) {
            const use = make("use", { href: "#" + held });
            use.setAttribute("transform", `translate(${tx + (across ? w : 0)} ${ty + (down ? h : 0)}) scale(${across ? -1 : 1} ${down ? -1 : 1})`);
            all.appendChild(use);
        }
        g.appendChild(all);
        return g;
    });
    const place = `translate(${cents(px)} ${cents(py)})${pic.a === 0 ? "" : ` rotate(${pic.a})`}${corner}`;
    return defs(`laid ${cell} ${place}`, (id) => make("pattern", { id, href: "#" + cell, patternTransform: place }));
}
