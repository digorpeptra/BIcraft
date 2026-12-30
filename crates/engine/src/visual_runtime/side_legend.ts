// BIcraft's visual runtime (docs/community-visuals.md "Runtime"): a legend at the left or right of
// a visual, its title above its items, one item a row, in a column the plot gives up. The layouts
// draw the plot as in a narrower visual and, for a legend at the left, move it over (`shift` of
// ./direction). This is the TypeScript twin of crates/render/src/side_legend.rs, held equal by the
// engine's golden tests.
"use strict";

import { Look, clipTo, estW, swatch, textW } from "./style";

/** The legend's places (`legend.position`). */
export const PLACES = ["Top", "Bottom", "Left", "Right"];
/** The visual's edge, and the gap between the column and the plot. */
const PAD = 8;
/** The widest item, its swatch included, and the most of the visual the column takes. */
const WIDEST = 154;
const SHARE = 0.4;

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

/** The width a legend of `names` under `title` takes from a visual `w` wide, its gap to the plot included (0: no room for one). */
export function sideWidth(title: string, names: string[], size: number, w: number): number {
    let inner = estW(title, size);
    for (const n of names) {
        inner = Math.max(inner, 14 + estW(n, size));
    }
    const wide = Math.min(Math.min(inner + 1, WIDEST) + PAD, Math.floor(w * SHARE));
    return wide >= PAD + 10 ? wide : 0;
}

/** Whether the column of a visual `h` tall holds the title and `below` pixels under it. */
export function sideHolds(title: string, size: number, below: number, h: number): boolean {
    return PAD + 4 + (title === "" ? 0 : Math.max(size, 10) + 6) + below <= h - PAD;
}

/** The column's left edge in a visual `w` wide, `wide` as `sideWidth` gives it. */
export function sideLeft(place: string, wide: number, w: number): number {
    return place === "Left" ? PAD : w - wide;
}

/** The column's title at the top (none when empty); the top of what is under it. `dress` gives a text its settings. */
export function sideTitle(out: any[], k: Look, title: string, x: number, wide: number, size: number, dress: (p: any) => any): number {
    const s = fitted(title, size, wide - PAD);
    if (s === "") {
        return PAD + 4;
    }
    out.push(dress(textW(x, PAD + 4 + Math.max(size, 10) / 2, s, size, k.label, "start", 0, 600)));
    return PAD + 4 + Math.max(size, 10) + 6;
}

/** Draws the legend in its column, as many rows as the height `h` holds; `mark` what tells swatch `i` apart in high contrast. */
export function sideLegend(out: any[], k: Look, place: string, wide: number, title: string, names: string[], colors: string[], size: number, ink: string, w: number, h: number, dress: (p: any) => any, mark: (p: any, i: number) => any): void {
    const x = sideLeft(place, wide, w);
    const tall = Math.max(size, 10);
    let y = sideTitle(out, k, title, x, wide, size, dress);
    // as many rows as the height holds, the last one how many are left out when some are
    const rows = Math.max(Math.floor((h - PAD - y + 6) / (tall + 6)), 0);
    const shown = names.length > rows ? Math.max(rows - 1, 0) : names.length;
    for (let i = 0; i < shown; i++) {
        out.push(mark(swatch(k, x, y + tall / 2 - 5, 10, colors[i]), i));
        const s = fitted(names[i], size, wide - PAD - 14);
        if (s !== "") {
            out.push(dress(textW(x + 14, y + tall / 2, s, size, ink, "start", 0, 400)));
        }
        y += tall + 6;
    }
    if (names.length > rows && rows > 0) {
        out.push(dress(textW(x + 14, y + tall / 2, "+" + (names.length - shown), size, ink, "start", 0, 400)));
    }
}
