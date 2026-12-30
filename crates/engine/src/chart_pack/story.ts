// One series in colour and the others in grey, and notes written on the curve (docs/formats/
// chart-pack.md "One series in color", "Notes on the curve"): which series tells the story, the greys
// of the others, and where each note goes so that no line crosses it. The TypeScript twin of
// crates/render/src/chart_pack/story.rs.
"use strict";

import { Prim, circle, line, optText, rect } from "./kit";
import { Clear, wide, wrapped } from "./runtime/clear";
import { Look, textW } from "./runtime/style";

/** The notes the author types in the format pane. */
export const TYPED_NOTES = 3;
/** Most notes written: past them they are counted. */
export const MAX_NOTES = 12;
/** A note's text: its widest line and its most lines. */
const NOTE_WIDE = 150;
const NOTE_LINES = 3;
/** How far from its point a note is tried, over it and then under it. */
const AWAY = [12, 22, 34, 48, 66, 88, 116, 150];

/** The series that changed most from its first value to its last (the first of equals); -1 when none changed. */
export function changedMost(ends: (number[] | null)[]): number {
    let best = -1;
    let most = 0;
    ends.forEach((e, i) => {
        const by = e === null ? 0 : Math.abs(e[1] - e[0]);
        if (by > most) {
            best = i;
            most = by;
        }
    });
    return best;
}

/** The notes typed in the format pane (`note1At`, `note1Text`…); one without a text is none. */
export function typedNotes(o: any): { at: string; text: string }[] {
    const out: { at: string; text: string }[] = [];
    for (let i = 1; i <= TYPED_NOTES; i++) {
        const text = optText(o, "note" + i + "Text", 200).trim();
        if (text !== "") {
            out.push({ at: optText(o, "note" + i + "At", 100).trim(), text });
        }
    }
    return out;
}

/** A note at a point of a curve; `of`: the line it is on. */
export interface Note {
    x: number;
    y: number;
    of: number;
    text: string;
    color: string;
}

/** Writes `notes` inside the plot `[x0, y0, x1, y1]`, each beside its point where neither a line nor a word is, joined to it by a thin line; one with no such place stands on a plate at the plot's edge. Returns how many have no place at all. */
export function writeNotes(p: Prim[], k: Look, notes: Note[], clear: Clear, plot: number[]): number {
    const [x0, y0, x1, y1] = plot;
    const size = k.tick;
    const row = size + 3;
    let left = Math.max(notes.length - MAX_NOTES, 0);
    const shown = notes.slice(0, MAX_NOTES);
    // no note hides another's point
    for (const n of shown) {
        clear.mark([n.x - 4, n.y - 4, n.x + 4, n.y + 4]);
    }
    for (const n of shown) {
        const lines = wrapped(n.text, size, Math.min(NOTE_WIDE, (x1 - x0) * 0.45), NOTE_LINES);
        const w = wide(lines, size);
        const h = lines.length * row;
        if (lines.length === 0 || w > x1 - x0 || h > y1 - y0) {
            left++;
            continue;
        }
        // the text's box for a side, a distance and where its point is along it
        const at = (up: boolean, away: number, along: number): number[] => {
            const bx = Math.max(Math.min(n.x - w * along, x1 - w), x0);
            const by = up ? n.y - away - h : n.y + away;
            return [bx, by, bx + w, by + h];
        };
        // the thin line from the text to its point
        const stem = (b: number[]): number[] => (b[3] < n.y ? [n.x - 0.5, b[3] + 1, n.x + 0.5, n.y - 5] : [n.x - 0.5, n.y + 5, n.x + 0.5, b[1] - 1]);
        const near = (b: number[]): number[] => [b[0] - 2, b[1], b[2] + 2, b[3]];
        let b: number[] | null = null;
        for (const alone of [true, false]) {
            for (const away of AWAY) {
                for (const up of [true, false]) {
                    for (const along of [0.5, 0, 1]) {
                        const c = at(up, away, along);
                        if (b === null && c[1] >= y0 - 0.01 && c[3] <= y1 + 0.01 && clear.free(near(c)) && clear.open(stem(c)) && (!alone || clear.uncrossed(stem(c), n.of))) {
                            b = c;
                        }
                    }
                }
            }
        }
        // no place free of lines: on a plate, clear of the other words
        const plate = b === null;
        for (const y of [y0, y1 - h]) {
            for (const along of [0.5, 0, 1]) {
                const c = at(true, 0, along);
                const q = [c[0], y, c[2], y + h];
                if (b === null && clear.open(near(q)) && (q[3] < n.y - 6 || q[1] > n.y + 6)) {
                    b = q;
                }
            }
        }
        if (b === null) {
            left++;
            continue;
        }
        if (plate) {
            const back = rect(b[0] - 3, b[1], w + 6, h, k.surface, 0.9);
            back.rx = 2;
            back.role = "pill";
            p.push(back);
        }
        const s = stem(b);
        if (s[3] - s[1] > 2) {
            p.push(line(n.x, s[1], n.x, s[3], k.text, 1));
        }
        const dot = circle(n.x, n.y, 3, k.surface, 1);
        dot.stroke = n.color;
        dot.sw = 1.5;
        p.push(dot);
        const mid = (b[0] + b[2]) / 2;
        const top = b[1];
        lines.forEach((l, i) => p.push(textW(mid, top + (i + 0.5) * row, l, size, k.label, "middle", 0, 400)));
        clear.mark(near(b));
        clear.mark(s);
    }
    return left;
}
