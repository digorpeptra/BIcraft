// BIcraft Org Chart (docs/formats/chart-pack.md "Organization chart"): a hierarchy from id and
// parent id columns drawn as a compact tidy tree, top-down or left to right, by itself where more
// names stand whole (or with the leaves in equal slots), each node a box with its label (and value), collapsible; a tree larger than the visual is moved. The TypeScript twin of crates/render/src/chart_pack/org.rs.
"use strict";

import { Hit, Out, PAD, Prim, cellLabel, cellNum, cellText, circle, dressed, fit, fmtAuto, formatIn, highlighted, hlNum, line, linkInk, localNum, langOf, lookOfInput, optBool, optColor, optEnum, optNum, optText, optTexts, optionsOf, outlined, rect, respelled, rowsOf, shownOr, text, textIn, twoLines, unitIn, ownText, est } from "./kit";
import { styled } from "./spec";
import { accent, bold, card, color as colorOf, dot, gradTop, minimal, mix, onColor, pushCard, textW, valueWeight, ledBy } from "./runtime/style";
import { numberText } from "./runtime/format";
import { namedInks } from "./runtime/named";
import { marked } from "./runtime/marks";
import { inked } from "./runtime/contrast";
import { Cut, MAX_ROWS, cut, nothing } from "./runtime/cuts";
import { word } from "./runtime/strings";
import { BAR, Drawn, firstOf, scrollBar } from "./parts";

/** Most nodes drawn. */
export const MAX_NODES = 1000;
/** Most ids kept in the toggled list. */
export const MAX_TOGGLED = 500;

/** The smallest box a tree is shrunk to so that all of it fits (a box is also high enough for its label): a larger tree is moved instead. */
const MIN_BOX = [32, 16];
/** The part of a box under its button. */
const BUTTON = 7;
/** The smallest box of a tree that is moved: it has the room to be read (its value too). */
const ROOMY_BOX = [72, 30];
/** The widest box, wider for a name that needs it, and the highest, higher for one on two lines. */
const WIDE = [160, 220];
const HIGH = 44;
/** Which way the tree grows (`auto`: down, unless more names are whole from left to right). */
const DIRECTIONS = ["auto", "down", "across"];
/** The pixels one step of a tree's scroll bars moves it. */
export const STEP = 8;
/** Longest image URL drawn (about 370 KB of picture). */
export const MAX_IMAGE_URL = 500000;
/** An image the visual draws: a PNG, JPEG, GIF or WebP picture inside the URL (Base64). */
const DATA_IMAGE = /^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+\/]+={0,2}$/;

/**
 * Whether an image cell holds a picture the visual draws: a `data:` URL of a PNG, JPEG, GIF or
 * WebP picture in Base64, which needs no web access; anything else (a web address, an SVG, a
 * name) keeps the node's placeholder.
 */
export function isPicture(v: any): boolean {
    return typeof v === "string" && v.length <= MAX_IMAGE_URL && DATA_IMAGE.test(v);
}

interface OrgNode {
    id: string;
    label: string;
    value: number | null;
    row: number;
    parent: number;
    kids: number[];
    tree: number[];
    depth: number;
    shown: number[];
    x: number;
    /** Its image cell is a non-empty text (the `image` role). */
    image: boolean;
    /** That text is a picture the visual draws (`isPicture`). */
    picture: boolean;
}

/**
 * The avatar of a node with an image in a box `bw` × `bh` whose left edge is `left`: its circle's
 * centre and radius, or null when the box is too small (less than 20 px high, or less than 24 px
 * left for the text beside it).
 */
export function avatarOf(left: number, top: number, bw: number, bh: number, strip: number): { cx: number; cy: number; r: number } | null {
    const r = Math.min(16, (bh - 8) / 2);
    if (bh < 20 || bw - 8 - strip - (2 * r + 6) < 24) {
        return null;
    }
    return { cx: left + strip + 6 + r, cy: top + bh / 2, r };
}

/** The least place of a subtree of left contour `l` right of the contour `right`. */
function after(right: number[], l: number[]): number {
    let s = 0;
    for (let d = 0; d < right.length && d < l.length; d++) {
        const need = right[d] + 1 - l[d];
        s = d === 0 ? need : Math.max(s, need);
    }
    return s;
}

/** A subtree at `s` joins a contour: its levels replace the contour's. */
function join(side: number[], own: number[], s: number): void {
    for (let d = 0; d < own.length; d++) {
        side[d] = s + own[d];
    }
}

/**
 * Places the subtrees of `list` left to right, one unit at least between any two nodes of a
 * level, in the least width. `lc` and `rc` are each subtree's left and right contours (by depth
 * below its root, relative to the root); `off` gets each root's place, relative to the first.
 * Returns the merged contours.
 *
 * Each subtree is packed as far left as those before it allow, then as far right as those after
 * it allow without widening the row. One with no play between the two holds its place; the ones
 * between two of those share the room evenly, and never closer than the contours allow.
 */
function place(list: number[], lc: number[][], rc: number[][], off: number[]): number[][] {
    const packed: number[] = [];
    const lo: number[] = [];
    for (const k of list) {
        const s = after(packed, lc[k]);
        join(packed, rc[k], s);
        lo.push(s);
    }
    const back: number[] = [];
    const hi = lo.slice();
    for (let i = list.length - 1; i >= 0; i--) {
        const r = rc[list[i]];
        let s = lo[i];
        for (let d = 0; d < back.length && d < r.length; d++) {
            const most = back[d] - 1 - r[d];
            s = d === 0 ? most : Math.min(s, most);
        }
        join(back, lc[list[i]], s);
        hi[i] = s;
    }
    const last = list.length - 1;
    const holds = (i: number) => i === 0 || i >= last || hi[i] - lo[i] < 1e-6;
    const left: number[] = [];
    const right: number[] = [];
    // the held subtrees around the one being placed
    let from = 0;
    let to = 0;
    for (let i = 0; i < list.length; i++) {
        if (holds(i)) {
            from = i;
            to = i + 1;
            while (to < last && !holds(to)) {
                to += 1;
            }
        }
        let s = lo[i];
        if (!holds(i)) {
            const share = (i - from) / Math.max(to - from, 1);
            const want = s + (hi[i] - s) * share;
            s = Math.min(hi[i], Math.max(after(right, lc[list[i]]), want));
        }
        off[list[i]] = s;
        join(right, rc[list[i]], s);
        for (let d = left.length; d < lc[list[i]].length; d++) {
            left.push(s + lc[list[i]][d]);
        }
    }
    return [left, right];
}

/**
 * The compact tidy tree: children before parents, each node's children placed by `place` and
 * the node at the middle of its first and last child, then the roots placed the same way. Sets
 * every shown node's `x` (the leftmost 0) and returns the width in units.
 */
function tidy(nodes: OrgNode[], vis: number[], roots: number[]): number {
    const lc: number[][] = nodes.map(() => []);
    const rc: number[][] = nodes.map(() => []);
    const off: number[] = nodes.map(() => 0);
    for (let j = vis.length - 1; j >= 0; j--) {
        const n = vis[j];
        const kids = nodes[n].shown;
        if (kids.length === 0) {
            lc[n] = [0];
            rc[n] = [0];
            continue;
        }
        const [l, r] = place(kids, lc, rc, off);
        const mid = (off[kids[0]] + off[kids[kids.length - 1]]) / 2;
        for (const k of kids) {
            off[k] -= mid;
        }
        lc[n] = [0].concat(l.map((v) => v - mid));
        rc[n] = [0].concat(r.map((v) => v - mid));
    }
    place(roots, lc, rc, off);
    for (const n of roots) {
        nodes[n].x = off[n];
    }
    for (const n of vis) {
        for (const k of nodes[n].shown) {
            nodes[k].x = nodes[n].x + off[k];
        }
    }
    let lo = Infinity;
    let hi = -Infinity;
    for (const n of vis) {
        lo = Math.min(lo, nodes[n].x);
        hi = Math.max(hi, nodes[n].x);
    }
    for (const n of vis) {
        nodes[n].x -= lo;
    }
    return hi - lo + 1;
}

/**
 * The rows of the nodes drawn when there are more than MAX_NODES: level by level from the roots, in the
 * order of the rows, so that no node is drawn without the parent it has; then those of a cycle. null: all
 * of them.
 */
function topOf(rows: any[][]): Set<number> | null {
    const place = new Map<string, number>();
    const nodes: { row: number; parent: string }[] = [];
    for (let i = 0; i < rows.length; i++) {
        const id = cellText(rows[i][0]);
        if (id !== "" && !place.has(id)) {
            place.set(id, nodes.length);
            nodes.push({ row: i, parent: cellText(rows[i][1]) });
        }
    }
    if (nodes.length <= MAX_NODES) {
        return null;
    }
    const kids: number[][] = nodes.map(() => []);
    const order: number[] = [];
    for (let n = 0; n < nodes.length; n++) {
        const p = place.get(nodes[n].parent);
        if (p !== undefined && p !== n) {
            kids[p].push(n);
        } else {
            order.push(n);
        }
    }
    for (let at = 0; at < order.length && order.length < MAX_NODES; at++) {
        for (const k of kids[order[at]]) {
            order.push(k);
        }
    }
    const out = new Set<number>();
    for (let i = 0; i < order.length && i < MAX_NODES; i++) {
        out.add(nodes[order[i]].row);
    }
    for (let i = 0; i < nodes.length && out.size < MAX_NODES; i++) {
        out.add(nodes[i].row);
    }
    return out;
}

/** Lays out `{rows: [[id, parent, label, value]], options}` in a `w`×`h` visual. */
export function layoutOrg(input: any, w: number, h: number): Drawn {
    const o = optionsOf(input);
    const lk = lookOfInput(input);
    const own = optColor(o, "color", "");
    const color0 = own !== "" ? own : colorOf(lk, 0);
    // Modern and Bold give each branch under a root its own colour, unless one colour is set
    const byBranch = own === "" && !minimal(lk);
    // Minimal: a solid box with white text; Modern: a tinted card with an accent strip and the
    // look's inks; Bold: a solid shaded card, its ink white or dark as reads best
    const modern = !minimal(lk) && !bold(lk);
    const tint = lk.night ? lk.surface : "#FFFFFF";
    const paint = (color: string) => {
        const grad = bold(lk) ? gradTop(lk, color) : "";
        const autoInk = modern ? lk.label : onColor(lk, grad === "" ? color : grad, color);
        const ink = optColor(o, "textColor", autoInk);
        return {
            color,
            fill: modern ? mix(color, tint, 0.88) : color,
            edge: modern ? mix(color, tint, 0.6) : mix(color, "#000000", 0.2),
            grad,
            ink,
            valueInk: modern && optColor(o, "textColor", "") === "" ? lk.text : ink,
        };
    };
    const labelWeight = minimal(lk) ? 400 : valueWeight(lk);
    const link = optNum(o, "linkWidth", 0.5, 10, minimal(lk) ? 1 : bold(lk) ? 3 : 1.5);
    const wireInk = optColor(o, "linkColor", linkInk(lk));
    // the Data labels card: the values (show, colour, units, decimals) and the font of names and values
    const tl = textIn(input, "labels", optNum(o, "fontSize", 8, 24, Math.min(lk.name, 12)), lk.text);
    const size = tl.set.size;
    const showValues = shownOr(tl, optBool(o, "showValues", true));
    const levels = Math.floor(optNum(o, "levels", 0, 20, 0));
    const toggled = optTexts(o, "toggled", MAX_TOGGLED);
    const compact = optBool(o, "compact", true);
    const cuts: Cut[] = [];
    const out: Drawn = { prims: [], hits: [], scroll: [], cuts };
    const nodes: OrgNode[] = [];
    const index = new Map<string, number>();
    const parents: string[] = [];
    const rows = rowsOf(input, MAX_ROWS);
    const left = new Set<string>();
    const kept = topOf(rows);
    for (let i = 0; i < rows.length; i++) {
        const r = rows[i];
        const id = cellText(r[0]);
        if (id === "" || index.has(id)) {
            continue;
        }
        if (kept !== null && !kept.has(i)) {
            left.add(id);
            continue;
        }
        const label = cellText(r[2]) === "" ? "" : cellLabel(input, 2, r[2]);
        index.set(id, nodes.length);
        parents.push(cellText(r[1]));
        nodes.push({ id, label: label === "" ? cellLabel(input, 0, r[0]) : label, value: cellNum(r[3]), row: i, parent: -1, kids: [], tree: [], depth: 0, shown: [], x: 0, image: cellText(r[4]) !== "", picture: isPicture(r[4]) });
    }
    cut(cuts, "Nodes not drawn: {0}", left.size);
    if (nodes.length === 0) {
        nothing(cuts, false);
        return out;
    }
    for (let i = 0; i < nodes.length; i++) {
        const p = index.get(parents[i]);
        if (p !== undefined && p !== i) {
            nodes[i].parent = p;
            nodes[p].kids.push(i);
        }
    }
    // the tree: from each root (no known parent) in order, then from each node a cycle kept
    // unreached; a node's tree children are its children not reached yet
    const seen: boolean[] = nodes.map(() => false);
    const roots: number[] = [];
    const order: number[] = [];
    for (let pass = 0; pass < 2; pass++) {
        for (let i = 0; i < nodes.length; i++) {
            if (seen[i] || (pass === 0 && nodes[i].parent >= 0)) {
                continue;
            }
            roots.push(i);
            seen[i] = true;
            const stack = [i];
            while (stack.length > 0) {
                const n = stack.pop() as number;
                order.push(n);
                const fresh: number[] = [];
                for (const k of nodes[n].kids) {
                    if (!seen[k]) {
                        seen[k] = true;
                        nodes[k].depth = nodes[n].depth + 1;
                        fresh.push(k);
                    }
                }
                nodes[n].tree = fresh;
                for (let j = fresh.length - 1; j >= 0; j--) {
                    stack.push(fresh[j]);
                }
            }
        }
    }
    // what is shown: a node is open when its depth is within `levels` (0: all), toggled otherwise
    const toggledSet = new Set<string>(respelled(toggled, nodes.map((n) => n.id), optText(o, "modelLanguage", 35)));
    const vis: number[] = [];
    const stack: number[] = [];
    for (let j = roots.length - 1; j >= 0; j--) {
        stack.push(roots[j]);
    }
    let depths = 0;
    while (stack.length > 0) {
        const n = stack.pop() as number;
        const node = nodes[n];
        vis.push(n);
        depths = Math.max(depths, node.depth + 1);
        const byDefault = levels === 0 || node.depth < levels - 1;
        const open = toggledSet.has(node.id) ? !byDefault : byDefault;
        node.shown = open ? node.tree : [];
        for (let j = node.shown.length - 1; j >= 0; j--) {
            stack.push(node.shown[j]);
        }
    }
    let units = 0;
    if (compact) {
        units = tidy(nodes, vis, roots);
    } else {
        // the visible leaves in equal slots, left to right
        for (const n of vis) {
            if (nodes[n].shown.length === 0) {
                nodes[n].x = units;
                units += 1;
            }
        }
        for (let j = vis.length - 1; j >= 0; j--) {
            const node = nodes[vis[j]];
            if (node.shown.length > 0) {
                node.x = (nodes[node.shown[0]].x + nodes[node.shown[node.shown.length - 1]].x) / 2;
            }
        }
    }
    const aw = w - 2 * PAD;
    const ah = h - 2 * PAD;
    if (aw < 8 || ah < 8) {
        return out;
    }
    // the slots and levels of a tree in a room `rw` × `rh`, at least `min` boxes large: a slot's
    // and a level's length, and the tree's width and height. Top-down: the leaves' slots across,
    // the levels down; left to right: the slots down, the levels across
    const sized = (ltr: boolean, rw: number, rh: number, min: number[]) => {
        const s = ltr ? Math.max(rh / units, min[1] / 0.85) : Math.max(rw / units, min[0] / 0.85);
        const l = ltr ? Math.max(rw / depths, min[0] / 0.75) : Math.max(rh / depths, min[1] / 0.6);
        return { slot: s, lh: l, tw: ltr ? l * depths : s * units, th: ltr ? s * units : l * depths };
    };
    // top-down, a node's button takes the foot of its box
    const footOf = (ltr: boolean) => (ltr ? 0 : BUTTON);
    const minOf = (ltr: boolean) => [MIN_BOX[0], Math.max(MIN_BOX[1], size + (ltr ? 4 : footOf(ltr)))];
    // what a box has besides its name: its margins, its strip and its avatar
    const stripOf = (bw: number) => (modern && bw >= 16 ? 4 : 0);
    const beside = (n: OrgNode, bw: number, bh: number) => {
        const av = n.image ? avatarOf(0, 0, bw, bh, stripOf(bw)) : null;
        return 8 + (av === null ? 0 : av.cx + av.r + 2);
    };
    const longest = vis.reduce((a, n) => Math.max(a, est(nodes[n].label, size) + (nodes[n].image ? 48 : 8)), 0);
    const valued = showValues && vis.some((n) => nodes[n].value !== null);
    // a box of a tree's slots and levels
    const boxOf = (ltr: boolean, slot: number, lh: number) => {
        const bw = Math.min(ltr ? lh * 0.75 : slot * 0.85, Math.min(Math.max(longest, WIDE[0]), WIDE[1]));
        const texts = size * (valued ? 3.3 : 2.2) + footOf(ltr) + 4;
        return [bw, Math.min(ltr ? slot * 0.85 : lh * 0.6, longest > bw ? Math.max(texts, HIGH) : HIGH)];
    };
    // the height a node's name may take, over its value (`valued`) and its button (`foot`)
    const nameHigh = (bh: number, foot: number, valued: boolean) => bh - foot - (valued ? size * 1.1 : 0);
    const valuedIn = (n: OrgNode, bh: number, foot: number) => showValues && n.value !== null && bh >= 2 * size + 6 && (foot === 0 || bh >= 2.15 * size + foot);
    // whether the tree is larger than the visual, and how many of its names are not whole
    const judged = (ltr: boolean) => {
        const j = sized(ltr, aw, ah, minOf(ltr));
        const [bw, bh] = boxOf(ltr, j.slot, j.lh);
        let cut = 0;
        for (const i of vis) {
            const n = nodes[i];
            const foot = n.tree.length > 0 ? footOf(ltr) : 0;
            const high = nameHigh(bh, foot, valuedIn(n, bh, foot));
            cut += bh < size + 2 || twoLines(n.label, size, bw - beside(n, bw, bh), high).join(" ") !== n.label ? 1 : 0;
        }
        return { moves: j.tw > aw + 0.01 || j.th > ah + 0.01, cut };
    };
    const growsAcross = () => {
        const d = judged(false);
        if (!d.moves && d.cut === 0) {
            return false;
        }
        const a = judged(true);
        return !a.moves && (d.moves || a.cut < d.cut);
    };
    const direction = optEnum(o, "treeDirection", DIRECTIONS, "auto");
    const ltr = direction !== "auto" ? direction === "across" : typeof o.leftToRight === "boolean" ? o.leftToRight : growsAcross();
    const foot = footOf(ltr);
    let min = minOf(ltr);
    // the room left by the scroll bars: one along each side the tree is larger than
    let down = false;
    let sideways = false;
    let vw = aw;
    let vh = ah;
    let z = sized(ltr, aw, ah, min);
    for (let pass = 0; pass < 4; pass++) {
        const d: boolean = down || z.th > vh + 0.01;
        const s: boolean = sideways || z.tw > vw + 0.01;
        if (d === down && s === sideways) {
            break;
        }
        down = d;
        sideways = s;
        min = [ROOMY_BOX[0], Math.min(Math.max(showValues && !ltr ? 2.15 * size + foot + 1 : 2 * size + 6, ROOMY_BOX[1]), 44)];
        vw = down ? aw - BAR : aw;
        vh = sideways ? ah - BAR : ah;
        z = sized(ltr, vw, vh, min);
    }
    // a front end that cannot move the tree, or a room smaller than a box: the whole tree
    if (optBool(o, "whole", false) || vw < min[0] || vh < min[1]) {
        down = false;
        sideways = false;
        vw = aw;
        vh = ah;
        z = sized(ltr, aw, ah, [0, 0]);
    }
    const moves = down || sideways;
    const { slot, lh, tw: treeW, th: treeH } = z;
    const [bw, bh] = boxOf(ltr, slot, lh);
    if (bw < 2 || bh < 2) {
        return out;
    }
    // where the tree is moved to, along a side it is larger than: the steps past its start, and
    // the pixels. It starts with its first root in the middle
    const rootAt = slot * (nodes[roots[0]].x + 0.5);
    const along = (on: boolean, tree: number, room: number, slots: boolean, want: any) => {
        if (!on) {
            return { count: 0, shown: 0, start: 0, first: 0, by: 0 };
        }
        const count = Math.ceil(tree / STEP);
        const shown = Math.floor(room / STEP);
        const start = firstOf(slots ? Math.max(Math.floor((rootAt - room / 2) / STEP + 0.5), 0) : 0, count, shown);
        const first = typeof want === "number" && isFinite(want) ? firstOf(Math.floor(Math.min(Math.max(want, 0), 1e9)), count, shown) : start;
        return { count, shown, start, first, by: Math.min(first * STEP, tree - room) };
    };
    const across = along(sideways, treeW, vw, !ltr, input ? input.firstAcross : null);
    const downward = along(down, treeH, vh, ltr, input ? input.first : null);
    // a node's box: its centre's x and its top
    const cx = (n: OrgNode) => (ltr ? PAD + lh * n.depth + bw / 2 : PAD + slot * (n.x + 0.5)) - across.by;
    const top = (n: OrgNode) => (ltr ? PAD + slot * (n.x + 0.5) - bh / 2 : PAD + lh * n.depth) - downward.by;
    // the part of the visual a tree that moves is seen through
    const [x0, y0, x1, y1] = [PAD, PAD, PAD + vw, PAD + vh];
    const inside = (l: number, t: number, r: number, b: number) => !moves || (l >= x0 - 0.01 && t >= y0 - 0.01 && r <= x1 + 0.01 && b <= y1 + 0.01);
    // a connector (level or upright), cut to that part
    const wire = (xa: number, ya: number, xb: number, yb: number) => {
        if (!moves) {
            out.prims.push(line(xa, ya, xb, yb, wireInk, link));
            return;
        }
        const l = Math.max(Math.min(xa, xb), x0);
        const r = Math.min(Math.max(xa, xb), x1);
        const t = Math.max(Math.min(ya, yb), y0);
        const b = Math.min(Math.max(ya, yb), y1);
        if (l <= r && t <= b && (r > l || b > t)) {
            out.prims.push(line(l, t, r, b, wireInk, link));
        }
    };
    const p: Prim[] = out.prims;
    pushCard(p, lk, w, h);
    // each node's branch: the rank of its ancestor one level under a root (vis is in preorder; -1 for a root)
    const branch = new Map<number, number>();
    let cur = -1;
    let branches = 0;
    for (const n of vis) {
        if (nodes[n].depth === 0) {
            cur = -1;
        } else if (nodes[n].depth === 1) {
            cur = branches;
            branches += 1;
        }
        branch.set(n, cur);
    }
    // under Bold the root or the branch named is the one in colour
    const hued = ledBy(lk, vis.filter((n) => nodes[n].depth <= 1).map((n) => nodes[n].label));
    // (a branch takes the colour given to the name of its head)
    const byName = namedInks(hued);
    const branchNames = vis.filter((n) => nodes[n].depth === 1).map((n) => nodes[n].label);
    // connectors: the parent's stem, the bar over its children, each child's stem (left to
    // right: from the parent's right edge, the bar left of the children)
    for (const n of vis) {
        const node = nodes[n];
        if (node.shown.length === 0) {
            continue;
        }
        if (ltr) {
            const right = cx(node) + bw / 2;
            const mx = right + (lh - bw) / 2;
            const my = (m: OrgNode) => top(m) + bh / 2;
            wire(right, my(node), mx, my(node));
            if (node.shown.length > 1) {
                wire(mx, my(nodes[node.shown[0]]), mx, my(nodes[node.shown[node.shown.length - 1]]));
            }
            for (const k of node.shown) {
                wire(mx, my(nodes[k]), cx(nodes[k]) - bw / 2, my(nodes[k]));
            }
            continue;
        }
        const mid = top(node) + bh + (lh - bh) / 2;
        wire(cx(node), top(node) + bh, cx(node), mid);
        if (node.shown.length > 1) {
            wire(cx(nodes[node.shown[0]]), mid, cx(nodes[node.shown[node.shown.length - 1]]), mid);
        }
        for (const k of node.shown) {
            wire(cx(nodes[k]), mid, cx(nodes[k]), top(nodes[k]));
        }
    }
    // the values' largest size, for automatic display units
    const lang = langOf(input);
    const format = formatIn(input, 3);
    const unit = unitIn(input, 3);
    let most = 0;
    for (const nd of nodes) {
        if (nd.value !== null) {
            most = Math.max(most, Math.abs(nd.value));
        }
    }
    const toggles = bw >= 16 && bh >= 12;
    for (const n of vis) {
        const node = nodes[n];
        const x = cx(node);
        const y = top(node);
        // its box, cut to the part seen; what is written on it is drawn when all of it is seen
        const whole = inside(x - bw / 2, y, x + bw / 2, y + bh);
        const l = whole ? x - bw / 2 : Math.max(x - bw / 2, x0);
        const t = whole ? y : Math.max(y, y0);
        const seenW = whole ? bw : Math.min(x + bw / 2, x1) - l;
        const seenH = whole ? bh : Math.min(y + bh, y1) - t;
        if (seenW < 2 || seenH < 2) {
            continue;
        }
        const b = branch.get(n);
        const pc = paint(byName((b !== undefined && b >= 0 ? branchNames[b] : node.label) || "", byBranch && b !== undefined ? colorOf(hued, b + 1) : color0));
        // a node with an image: a round avatar at the box's left (the picture drawn over it by the
        // visual in Power BI), the texts centred in the rest of the box
        const strip = stripOf(bw);
        const av = node.image && whole ? avatarOf(x - bw / 2, y, bw, bh, strip) : null;
        // highlighted: a node whose row is not is dimmed (docs/formats/bicraft-visuals.md "Highlights")
        const hit: Hit = { row: node.row, prim: p.length, id: node.id };
        if (highlighted(input) && hlNum(input, node.row) === null) {
            hit.fade = true;
        }
        out.hits.push(hit);
        if (minimal(lk) && !lk.rounded && !lk.shadow) {
            // high contrast: an outline, which its texts read on
            p.push(marked(inked(outlined(rect(l, t, seenW, seenH, pc.color, 1), o, lk), "empty"), "plate"));
        } else {
            const box = inked(outlined(card(lk, l, t, seenW, seenH, pc.fill, pc.edge), o, lk), "empty");
            if (pc.grad !== "") {
                box.grad = pc.grad;
            }
            p.push(box);
            if (modern && bw >= 16 && (whole || (l === x - bw / 2 && seenW > 4))) {
                p.push(accent(lk, l, t, 4, seenH, pc.color));
            }
        }
        let tx0 = x;
        let tw = bw - 8;
        if (av !== null) {
            // the avatar: a tint of the node's colour with the label's first letter, the picture's
            // place (its circle's primitive in the hit)
            hit.avatar = p.length;
            if (node.picture) {
                hit.picture = true;
            }
            const avFill = mix(pc.color, tint, 0.55);
            p.push(circle(av.cx, av.cy, av.r, avFill, 1));
            const first = Array.from(node.label)[0];
            p.push(text(av.cx, av.cy, first === undefined ? "" : first.toUpperCase(), Math.round(av.r), onColor(lk, avFill, avFill), "middle"));
            const used = av.cx + av.r + 2 - (x - bw / 2);
            tx0 = x + used / 2;
            tw = bw - 8 - used;
        }
        if (whole && bh >= size + 2) {
            const own = node.value !== null ? ownText(input, 3, node.row, node.value) : null;
            const under = toggles && node.tree.length > 0 ? foot : 0;
            // the texts' middle, raised for texts `up` over it and `down` under it to end over the button
            const mid = (up: number, down: number) => {
                const over = under > 0 ? bh / 2 + down - (bh - under) : 0;
                return y + bh / 2 - Math.min(Math.max(over, 0), Math.max(bh / 2 - up, 0));
            };
            const value = node.value !== null && valuedIn(node, bh, under) ? unit.label(tl, node.value, most, own !== null ? own : numberText(node.value, format, lang) || localNum(fmtAuto(node.value), lang)) : "";
            const names = twoLines(node.label, size, tw, nameHigh(bh, under, value !== ""));
            // the rows' middles, in heights of the text, and how far they reach over and under theirs
            const two = names.length > 1;
            const [rows, vy, up, down]: [number[], number, number, number] = two ? (value === "" ? [[-0.55, 0.55], 0, 1.05, 1.05] : [[-1.1, 0], 1.1, 1.6, 1.6]) : value === "" ? [[0], 0, 0.5, 0.5] : [[-0.55], 0.6, 1.05, 1.1];
            const middle = mid(size * up, size * down);
            names.forEach((label, j) => p.push(styled(textW(tx0, middle + size * rows[j], label, size, pc.ink, "middle", 0, labelWeight), tl.set)));
            const vt = fit(value, size - 1, tw);
            if (vt !== "") {
                p.push(dressed(text(tx0, middle + size * vy, vt, size - 1, pc.valueInk, "middle"), tl));
            }
        }
        // its bar, its avatar and its texts fade with its box
        if (!lk.earlier && p.length > hit.prim + 1) {
            hit.more = p.slice(hit.prim + 1).map((_, j) => hit.prim + 1 + j);
        }
        // on the box's bottom edge (left to right: its right edge)
        const tx = ltr ? x + bw / 2 : x;
        const ty = ltr ? y + bh / 2 : y + bh;
        if (toggles && node.tree.length > 0 && inside(tx - 6.5, ty - 6.5, tx + 6.5, ty + 6.5)) {
            out.hits.push({ row: node.row, prim: p.length, id: node.id, toggle: true });
            const sign = node.shown.length > 0 ? "−" : "+";
            if (minimal(lk)) {
                p.push(circle(tx, ty, 6, optColor(o, "toggleColor", "#605E5C"), 1));
                p.push(text(tx, ty, sign, 10, optColor(o, "toggleInk", "#FFFFFF"), "middle"));
            } else {
                const fill = optColor(o, "toggleColor", pc.color);
                p.push(dot(lk, tx, ty, 6.5, fill, 1));
                p.push(textW(tx, ty, sign, 11, optColor(o, "toggleInk", onColor(lk, fill, fill)), "middle", 0, 700));
            }
        }
    }
    // the scroll bars of a tree that moves, and the button that takes it back once moved
    const area = [x0, y0, vw, vh];
    if (down) {
        scrollBar(out, lk, { unit: "tree", across: false, first: downward.first, shown: downward.shown, count: downward.count, per: 1, step: STEP, area, bar: [x1, y0, BAR, vh], start: downward.start });
    }
    if (sideways) {
        scrollBar(out, lk, { unit: "tree", across: true, first: across.first, shown: across.shown, count: across.count, per: 1, step: STEP, area, bar: [x0, y1, vw, BAR], start: across.start });
    }
    if ((across.first !== across.start || downward.first !== downward.start) && !optBool(o, "still", false)) {
        const label = word(lang, "Back to the start");
        const rw = est(label, lk.name) + 16;
        const rh = lk.name + 10;
        if (rw <= vw && rh <= vh) {
            out.hits.push({ row: -1, prim: p.length, reset: true });
            p.push(inked(card(lk, x1 - rw, y0, rw, rh, lk.surface, lk.axis), "empty"));
            p.push(text(x1 - rw / 2, y0 + rh / 2, label, lk.name, lk.label, "middle"));
        }
    }
    return out;
}
