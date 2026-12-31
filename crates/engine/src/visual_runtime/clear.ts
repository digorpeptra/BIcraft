// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): where a word of a chart goes so that
// nothing crosses it (the lines and the words drawn before it, the places it may take one after the
// other) and names written on two lines. The TypeScript twin of crates/render/src/clear.rs, held equal
// by the engine's golden tests.
"use strict";

import { nameIn } from "./room";
import { widthUnits } from "./style";

/** Most stretches of line and most points looked at for one drawing. */
const MOST = 60000;

/** What a word has to keep clear of. */
export class Clear {
    /** The stretches of line: x0, y0, x1, y1 and the line each is of. */
    private lines: number[][] = [];
    /** The words and the marks, `[x0, y0, x1, y1]`. */
    private boxes: number[][] = [];

    /** Line `of` runs through `points`. */
    line(of: number, points: number[][]): void {
        for (let i = 1; i < points.length && this.lines.length < MOST; i++) {
            this.lines.push([points[i - 1][0], points[i - 1][1], points[i][0], points[i][1], of]);
        }
    }

    mark(b: number[]): void {
        if (this.boxes.length < MOST) {
            this.boxes.push(b);
        }
    }

    /** Whether no word or mark lies under `b`. */
    open(b: number[]): boolean {
        return !this.boxes.some((q) => q[0] < b[2] && b[0] < q[2] && q[1] < b[3] && b[1] < q[3]);
    }

    /** Whether no line but line `but` (-1: none) crosses `b`. */
    uncrossed(b: number[], but: number): boolean {
        return !this.lines.some((s) => s[4] !== but && crosses(s, b));
    }

    /** Whether nothing lies under `b`. */
    free(b: number[]): boolean {
        return this.open(b) && this.uncrossed(b, -1);
    }
}

/** Whether the stretch from (`s[0]`, `s[1]`) to (`s[2]`, `s[3]`) goes through box `b`. */
function crosses(s: number[], b: number[]): boolean {
    if (Math.max(s[0], s[2]) < b[0] || Math.min(s[0], s[2]) > b[2] || Math.max(s[1], s[3]) < b[1] || Math.min(s[1], s[3]) > b[3]) {
        return false;
    }
    // the box's corners are not all on one side of the stretch
    const side = (x: number, y: number) => (s[2] - s[0]) * (y - s[1]) - (s[3] - s[1]) * (x - s[0]);
    const at = [side(b[0], b[1]), side(b[2], b[1]), side(b[0], b[3]), side(b[2], b[3])];
    return !(at.every((v) => v > 0) || at.every((v) => v < 0));
}

/** `s` on at most `most` lines of `width` pixels, broken between its words (between any two letters of a language that writes no space); what is past the last line is cut with an ellipsis. Empty when too little of it is left to name anything. */
export function wrapped(s: string, size: number, width: number, most: number): string[] {
    const one = size * 0.55;
    const fits = (t: string) => widthUnits(t) * one <= width + 0.01;
    const whole = (): string[] => {
        const l = nameIn(s, size, width);
        return l === "" ? [] : [l];
    };
    if (fits(s) || most < 2) {
        return whole();
    }
    const spaced = s.indexOf(" ") >= 0;
    const letters = Array.from(s);
    const words = spaced ? s.split(" ").filter((w) => w !== "") : widthUnits(s) > letters.length ? letters : [s];
    const gap = spaced ? " " : "";
    const out: string[] = [];
    let line = "";
    let i = 0;
    while (i < words.length) {
        const next = line === "" ? words[i] : line + gap + words[i];
        if (line === "" || fits(next)) {
            line = next;
            i++;
            continue;
        }
        if (out.length + 1 === most) {
            break;
        }
        out.push(line);
        line = "";
    }
    // the last line has the rest, cut
    if (i < words.length) {
        line = line + gap + words.slice(i).join(gap);
    }
    out.push(line);
    const cut = out.map((l) => nameIn(l, size, width));
    // a word that has no room cut: the whole on one line
    return cut.some((l) => l === "") ? whole() : cut;
}

/** The width `s` really takes in the sans serif fonts a visual is drawn with, near enough for the ground behind it: the other widths, made to be safe, leave a gap at its end. */
function drawnWide(s: string, size: number): number {
    let n = 0;
    for (const c of Array.from(s)) {
        if ("ijlI|!.,:;' ".indexOf(c) >= 0) {
            n += 0.28;
        } else if ("ftr()[]/-".indexOf(c) >= 0) {
            n += 0.38;
        } else if ("mwMW%@…".indexOf(c) >= 0) {
            n += 0.9;
        } else {
            n += c >= "A" && c <= "Z" ? 0.7 : (c >= "a" && c <= "z") || (c >= "0" && c <= "9") ? 0.53 : widthUnits(c) * 0.58;
        }
    }
    return n * size;
}

/** The widest of `lines` as `drawnWide` measures them. */
export function snug(lines: string[], size: number): number {
    return lines.reduce((a, l) => Math.max(a, drawnWide(l, size)), 0);
}

/** `wrapped`, but a name that the safe widths would cut is whole when it really has the room. */
export function wholeOrCut(s: string, size: number, width: number, most: number): string[] {
    const cut = (l: string[]) => l.some((x) => x.charAt(x.length - 1) === "…");
    const safe = wrapped(s, size, width, most);
    if (safe.length === 0 || cut(safe)) {
        const near = wrapped(s, size, width * 1.25, most);
        if (near.length > 0 && !cut(near) && snug(near, size) <= width) {
            return near;
        }
    }
    return safe;
}

/** The widest of `lines`, as every width here is estimated. */
export function wide(lines: string[], size: number): number {
    return lines.reduce((a, l) => Math.max(a, widthUnits(l) * size * 0.55), 0);
}
