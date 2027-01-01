// BIcraft Map: the outlines it is given (docs/formats/chart-pack.md "Map"), communes, sales areas, any
// areas that are not among those it carries: one text among its settings, written by BIcraft. The
// TypeScript twin of crates/render/src/chart_pack/map_own.rs.
"use strict";

import { LETTERS, Pt, fold, turnOf, world } from "./map_places";

/** The most areas, points and letters read of a text, and the most names of an area (map_own.rs). */
const MAX_AREAS = 10000;
const MAX_POINTS = 100000;
const MAX_TEXT = 2 << 20;
const MAX_KEYS = 16;
/** The unit of a longitude and a latitude: a thousandth of a degree. */
const UNIT = 1000;

/** One ring of an area: the area's number, the ring in the world's square and in hundredths of a degree. */
export interface Ring {
    area: number;
    square: Pt[];
    raw: Pt[];
}

/** The outlines given to a map. */
export interface Own {
    /** The area a folded name is of. */
    named: Map<string, number>;
    /** Where the bubble of each area goes, in degrees, and its bounds: west, south, east, north. */
    areas: { at: Pt; bounds: number[] }[];
    /** Every ring, the largest first. */
    rings: Ring[];
}

function held(v: number, most: number): number {
    return Math.min(Math.max(v, -most), most);
}

function whole(v: any, most: number): number {
    return Number.isInteger(v) ? held(v, most) : 0;
}

/** Reads the whole numbers of a text, five bits a letter; null at its end. */
function numbers(s: string): () => number | null {
    let i = 0;
    return () => {
        let z = 0;
        let shift = 1;
        // (seven letters hold more than any number written)
        for (let n = 0; n < 7; n++) {
            if (i >= s.length) {
                return null;
            }
            const d = LETTERS[s.charCodeAt(i++)] || 0;
            z += (d & 31) * shift;
            if (d < 32) {
                break;
            }
            shift *= 32;
        }
        return z % 2 === 1 ? -(z + 1) / 2 : z / 2;
    };
}

function parse(text: string): Own | null {
    if (text.length > MAX_TEXT) {
        return null;
    }
    let all: any;
    try {
        all = JSON.parse(text);
    } catch (e) {
        return null;
    }
    if (!Array.isArray(all)) {
        return null;
    }
    const own: Own = { named: new Map(), areas: [], rings: [] };
    const rings: { turn: number; ring: Ring }[] = [];
    let left = MAX_POINTS;
    all.slice(0, MAX_AREAS).forEach((given: any, area: number) => {
        const a = Array.isArray(given) ? given : [];
        const at = [whole(a[1], 180000) / UNIT, whole(a[2], 90000) / UNIT];
        const b = [at[0], at[1], at[0], at[1]];
        const next = numbers(typeof a[3] === "string" ? a[3] : "");
        for (let count = next(); count !== null; count = next()) {
            let x = 0;
            let y = 0;
            const ring: Ring = { area, square: [], raw: [] };
            for (let n = 0; n < count && left > 0; n++) {
                const [dx, dy] = [next(), next()];
                if (dx === null || dy === null) {
                    break;
                }
                left--;
                x = held(x + dx, 180000);
                y = held(y + dy, 90000);
                const p = [x / UNIT, y / UNIT];
                b[0] = Math.min(b[0], p[0]);
                b[1] = Math.min(b[1], p[1]);
                b[2] = Math.max(b[2], p[0]);
                b[3] = Math.max(b[3], p[1]);
                ring.square.push(world(p[0], p[1]));
                const q = [Math.floor(x / 10 + 0.5), Math.floor(y / 10 + 0.5)];
                const was = ring.raw[ring.raw.length - 1];
                if (!was || was[0] !== q[0] || was[1] !== q[1]) {
                    ring.raw.push(q);
                }
            }
            if (ring.square.length >= 3) {
                rings.push({ turn: Math.abs(turnOf(ring.square)), ring });
            }
        }
        for (const k of (Array.isArray(a[0]) ? a[0] : []).slice(0, MAX_KEYS)) {
            const name = typeof k === "string" ? fold(k) : "";
            if (name !== "" && !own.named.has(name)) {
                own.named.set(name, area);
            }
        }
        own.areas.push({ at, bounds: b });
    });
    // (an area inside another is seen over it)
    rings.sort((p, q) => q.turn - p.turn || p.ring.area - q.ring.area);
    own.rings = rings.map((r) => r.ring);
    return own.rings.length > 0 ? own : null;
}

let last: { text: string; own: Own | null } = { text: "", own: null };

/** The outlines of a text; null when it holds no area. */
export function ownOf(text: any): Own | null {
    if (typeof text !== "string" || text === "") {
        return null;
    }
    if (last.text !== text) {
        last = { text, own: parse(text) };
    }
    return last.own;
}
