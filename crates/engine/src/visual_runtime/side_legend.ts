// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): a legend at the left or right of
// a visual, its title above its items, one item a row, in a column the plot gives up. The layouts
// draw the plot as in a narrower visual and, for a legend at the left, move it over (`shift` of
// ./direction). This is the TypeScript twin of crates/render/src/side_legend.rs, held equal by the
// engine's golden tests.
"use strict";

import { Ink } from "./contrast";
import { lower } from "./direction";
import { Key, LegendView, keyOf, legendLines, legendStrip, pushKey, reach } from "./legend";
import { Look, clipTo, estW, textW } from "./style";

/** The legend's places (`legend.position`). */
export const PLACES = ["Top", "Bottom", "Left", "Right"];
/** The visual's edge, and the gap between the column and the plot. */
const PAD = 8;
/** The room between the column and the plot beyond the plot's own margin: 11 px in all. */
const GAP = 3;
/** The widest item, its swatch included, and the most of the visual the column takes. */
const WIDEST = 154;
const SHARE = 0.4;

/** The width of a column whose widest item is cut, in a visual wide enough for any. */
export function sideMost(): number {
    return WIDEST + PAD + GAP;
}

/** Whether `place` is one of the visual's sides. */
export function aside(place: string): boolean {
    return place === "Left" || place === "Right";
}

/** The place named, for a layout turned after it is drawn (`turned`): the left stays the left. */
export function placed(place: string, turned: boolean): string {
    return !turned || !aside(place) ? place : place === "Left" ? "Right" : "Left";
}

/** `s` shortened to `width` ("" when not 2 characters fit). */
function fitted(s: string, size: number, width: number): string {
    if (estW(s, size) <= width) {
        return s;
    }
    const n = Math.floor(width / (size * 0.55));
    return n < 2 ? "" : clipTo(s, n);
}

/** The width a legend of `names` under `title`, their swatches `key`, takes from a visual `w` wide, its gap to the plot included (0: no room for one). */
export function sideWidth(title: string, names: string[], key: Key, size: number, w: number): number {
    let inner = estW(title, size);
    for (const n of names) {
        inner = Math.max(inner, reach(key) + estW(n, size));
    }
    const wide = Math.min(Math.min(inner + 1, WIDEST) + PAD + GAP, Math.floor(w * SHARE));
    return wide >= PAD + 10 ? wide : 0;
}

/** Whether the column of a visual `h` tall holds the title and `below` pixels under it. */
export function sideHolds(title: string, size: number, below: number, h: number): boolean {
    return PAD + 4 + (title === "" ? 0 : Math.max(size, 10) + 6) + below <= h - PAD;
}

/** The column's left edge in a visual `w` wide, `wide` as `sideWidth` gives it. */
export function sideLeft(place: string, wide: number, w: number): number {
    return place === "Left" ? PAD : w - wide + GAP;
}

/** The widest text in a column `wide` pixels wide, `from` pixels after its left edge. */
export function sideRoom(wide: number, from: number): number {
    return wide - PAD - GAP - from;
}

/** Moves a column drawn from primitive `from` on and ending at `end` along its side: where the look says, down to the foot of a visual `h` tall. */
export function settleSide(out: any[], from: number, end: number, h: number, k: Look): void {
    const dy = (h - PAD - end) * (k.align || 0);
    if (dy > 0) {
        lower(out, from, dy);
    }
}

/** The column's title at the top (none when empty); the top of what is under it. `dress` gives a text its settings. */
export function sideTitle(out: any[], k: Look, title: string, x: number, wide: number, size: number, dress: (p: any) => any): number {
    const s = fitted(title, size, sideRoom(wide, 0));
    if (s === "") {
        return PAD + 4;
    }
    out.push(dress(textW(x, PAD + 4 + Math.max(size, 10) / 2, s, size, k.label, "start", 0, 600)));
    return PAD + 4 + Math.max(size, 10) + 6;
}

/** Draws the legend in its column, as many rows as the height `h` holds, from item `want` on when they do not all fit; `inkAt` what tells swatch `i` apart in high contrast. The view of a column that overflows, which the reader scrolls. */
export function sideLegend(out: any[], k: Look, place: string, wide: number, title: string, names: string[], colors: string[], key: Key, size: number, ink: string, w: number, h: number, dress: (p: any) => any, inkAt: (i: number) => { kind: Ink["kind"] | ""; n: number }, want: number): LegendView | null {
    const x = sideLeft(place, wide, w);
    const from = out.length;
    const after = reach(key);
    const tall = Math.max(size, 10);
    let y = sideTitle(out, k, title, x, wide, size, dress);
    // as many rows as the height holds, the last one how many are left out when some are
    const rows = Math.max(Math.floor((h - PAD - y + 6) / (tall + 6)), 0);
    const shown = names.length > rows ? Math.max(rows - 1, 0) : names.length;
    const head = y;
    const first = shown > 0 && !k.earlier ? Math.min(want, names.length - shown) : 0;
    for (let i = first; i < first + shown; i++) {
        const mark = inkAt(i);
        // each its mark's shape, in the room of the widest
        const shape = key === "disc" || (key !== "bar" && mark.kind === "dash") || mark.kind === "" ? key : keyOf(mark.kind);
        pushKey(out, k, shape, x, y + tall / 2, colors[i], mark.kind, mark.n);
        const s = fitted(names[i], size, sideRoom(wide, after));
        if (s !== "") {
            out.push(dress(textW(x + after, y + tall / 2, s, size, ink, "start", 0, 400)));
        }
        y += tall + 6;
    }
    if (names.length > rows && rows > 0) {
        const more = "+" + (names.length - shown);
        out.push(dress(textW(x + after, y + tall / 2, more, size, ink, "start", 0, 400)));
        if (shown === 0 || k.earlier) {
            return null;
        }
        // the bar in the visual's margin, beside the column
        const bar = legendStrip(place === "Left" ? PAD - 2 : w - 2, head, h - PAD);
        const rest = names.slice(0, first).concat(names.slice(first + shown));
        return legendLines(first, shown, names.length, tall + 6, [x, head, sideRoom(wide, 0), h - PAD - head], bar, [x + after, y - 3, estW(more, size), tall + 6], k.text, rest);
    }
    settleSide(out, from, y - 6, h, k);
    return null;
}
