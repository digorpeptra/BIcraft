// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime", docs/formats/visual-look.md): the
// look every BIcraft visual shares. A look comes from the visual's Style options (a preset,
// Modern, Minimal or Bold, and switches for rounded corners, gradients, shadows and animation)
// and the report theme's colours; it gives the colour tokens and the marks (bars, tiles, cards,
// dots, value labels) as drawing primitives. This is the TypeScript twin of
// crates/render/src/look.rs: both build the same primitives, which the engine's golden tests
// compare. Nothing here touches the browser, so the tests run it under Node.
"use strict";

import { Icons, bare, iconsOf } from "./icon_list";
import { Identity, based, endOf, identityOf, marked, parted, setting } from "./marks";

export type Prim = { [key: string]: any };

/**
 * BIcraft's own categorical palette (no theme of the report's own, or `palette: bicraft`), in its
 * fixed order: indigo, vermilion, teal, amber, magenta, sky, violet, crimson.
 */
export const BICRAFT_PALETTE = ["#4A5BE8", "#EA5A28", "#0E9F84", "#BF8700", "#D6408E", "#1C8FCC", "#8A4FE0", "#E23D4F"];
/** The palette of the 1.x visuals: the Minimal preset's when the report gives no theme. */
export const LEGACY_PALETTE = ["#1F6F8B", "#E07A1F", "#5A9E3A", "#C23B5A", "#7A5BA8", "#2E9C9C", "#B08A1E", "#6B6B6B"];
/**
 * The first data colours of Power BI's stock themes (the default theme since 2020 and the classic
 * one): a report on one of them has no palette of its own, so Modern and Bold draw with BIcraft's.
 */
const STOCK_THEMES = [
    ["#118DFF", "#12239E", "#E66C37", "#6B007B", "#E044A7", "#744EC2", "#D9B300", "#D64550"],
    ["#01B8AA", "#374649", "#FD625E", "#F2C80F", "#5F6B6D", "#8AD4EB", "#FE9666", "#A66999"],
];
/** The greys of the series that are not the one in colour (Bold), neighbours far apart, each 3:1 at least on white, and on a dark surface. */
const GREYS = ["#8A9099", "#4C525B", "#6A7079", "#2E343D", "#7A8089", "#3D434C", "#5A6069"];
const NIGHT_GREYS = ["#7B7F87", "#C9CDD5", "#9FA3AB", "#E1E5ED", "#8C9098", "#B3B7BF", "#6C7078"];
/** How many colours Bold's palette holds before it repeats: more than a legend names. */
const BOLD_COLORS = 64;
export const PRESETS = ["modern", "minimal", "bold"];
export const PALETTES = ["theme", "bicraft"];
/** Most theme colours read. */
const MAX_THEME = 16;
const WHITE = "#FFFFFF";
const BLACK = "#000000";

/** The colours, sizes and switches a visual draws with. */
export interface Look {
    preset: string;
    rounded: boolean;
    gradient: boolean;
    shadow: boolean;
    motion: boolean;
    /** The categorical colours, in order (theme or BIcraft's). */
    palette: string[];
    /** Axis tick and category text (at least 4.5:1 on white). */
    text: string;
    /** Values and names. */
    label: string;
    grid: string;
    axis: string;
    /** The surface the marks sit on (gaps and rings). */
    surface: string;
    /** The report's surface under the visual. */
    back: string;
    /** The dark ink of a label inside a fill. */
    dark: string;
    /** A cell without data. */
    empty: string;
    /** Qualitative bands, darkest first. */
    shades: string[];
    /** The report's surface is dark (a dark theme): light inks on dark greys. */
    night: boolean;
    /** A rounded card behind the plot. */
    card: boolean;
    /** Value labels on a rounded chip. */
    pills: boolean;
    /** Sizes: axis ticks, names (categories, legends), value labels. */
    tick: number;
    name: number;
    value: number;
    /** Where the legend stands along its side, from its start (0) to its end (1); null: not set (`legend.align`). */
    align: number | null;
    /** The name of the series in colour among the grey ones under Bold ("": the first). */
    focus: string;
    /** Where its parts are asked to stand (./zones), none by default; what its layout is run for (`Pass`), and the room its ground and title leave it (x, y, w, h). */
    zones?: Identity | null;
    pass?: string;
    area?: number[] | null;
    /** The visual identity it is drawn in (docs/formats/visual-identity.md), none by default. */
    id?: Identity;
    /** The icons of its values (./value_icons), none by default. */
    icons?: Icons | null;
    /** What the report sets, for the format pane. */
    objects?: any;
    /** The first colour of the palette, whose marks take the identity's own ink and paper. */
    lead?: string;
}

export function r2(v: number): number {
    return Math.floor(v * 100 + 0.5) / 100;
}

export function isColor(c: any): boolean {
    return typeof c === "string" && /^#[0-9A-Fa-f]{6}$/.test(c);
}

/** The theme's data colours (`{colors: ["#RRGGBB", …]}`), upper case, at most 16. */
export function themeColors(theme: any): string[] {
    const l: any[] = theme && typeof theme === "object" && Array.isArray(theme.colors) ? theme.colors : [];
    const out: string[] = [];
    for (let i = 0; i < l.length && out.length < MAX_THEME; i++) {
        if (isColor(l[i])) {
            out.push(String(l[i]).toUpperCase());
        }
    }
    return out;
}

function flag(v: any, def: boolean): boolean {
    return typeof v === "boolean" ? v : def;
}

/** Whether `colors` start with a stock Power BI theme's data colours. */
function isStock(colors: string[]): boolean {
    return STOCK_THEMES.some((t) => colors.length >= t.length && t.every((c, i) => colors[i] === c));
}

/** The report's background (`theme.background`, `#RRGGBB`) when it is dark, else "". */
function darkBackground(theme: any): string {
    const bg = theme && typeof theme === "object" ? theme.background : undefined;
    return isColor(bg) && lum(String(bg)) < 0.07 ? String(bg).toUpperCase() : "";
}

/**
 * A look from the Style options (each may be missing or invalid: the preset's default) and the
 * theme (`{colors, background?}`).
 */
export function makeLook(preset: any, palette: any, rounded: any, gradient: any, shadow: any, motion: any, theme: any, card?: any, pills?: any, focus?: any): Look {
    const p = typeof preset === "string" && PRESETS.indexOf(preset) >= 0 ? preset : "modern";
    const minimal = p === "minimal";
    const colors = themeColors(theme);
    // Modern and Bold take BIcraft's colours over a stock theme's
    const own = palette === "bicraft" || colors.length === 0 || (!minimal && isStock(colors));
    const pal = own ? (minimal && palette !== "bicraft" ? LEGACY_PALETTE : BICRAFT_PALETTE) : colors;
    // the card, the gradients and the shadows are drawn when they are asked
    const withCard = flag(card, false);
    const bg = darkBackground(theme);
    const night = bg !== "";
    const base = night ? bg : WHITE;
    const look: Look = {
        preset: p,
        rounded: flag(rounded, !minimal),
        gradient: flag(gradient, false),
        shadow: flag(shadow, false),
        motion: flag(motion, !minimal),
        palette: p === "bold" ? oneInColor(pal[0] || BICRAFT_PALETTE[0], 0, night) : pal.slice(),
        text: night ? "#CFCEC4" : minimal ? "#555555" : "#5F5E5A",
        label: night ? "#F0EFEC" : minimal ? "#333333" : "#1F1E1C",
        grid: night ? "#3B3A37" : minimal ? "#E5E5E5" : "#E8E7E2",
        axis: night ? "#5E5D58" : minimal ? "#B3B3B3" : "#C8C7C0",
        surface: withCard ? (night ? mix(bg, WHITE, 0.06) : CARD) : base,
        back: base,
        dark: BLACK,
        empty: night ? "#34332F" : minimal ? "#EFEFEF" : "#F0EFEB",
        shades: night
            ? ["#6E6D68", "#5E5D59", "#4F4E4A", "#43423F", "#393835"]
            : minimal
              ? ["#9E9E9E", "#BDBDBD", "#D3D3D3", "#E4E4E4", "#F0F0F0"]
              : ["#C4C3BC", "#D5D4CE", "#E2E1DC", "#ECEBE7", "#F5F4F1"],
        night,
        card: withCard,
        pills: flag(pills, false),
        tick: minimal ? 10 : p === "bold" ? 12 : 11,
        name: minimal ? 11 : p === "bold" ? 13 : 12,
        value: minimal ? 10 : p === "bold" ? 15 : 11,
        align: null,
        focus: typeof focus === "string" ? Array.from(focus.trim()).slice(0, 200).join("") : "",
    };
    const all = identityOf(theme && typeof theme === "object" ? theme.identity : null);
    const id = parted(all, false);
    look.zones = parted(all, true);
    look.icons = iconsOf(all);
    look.pass = theme && typeof theme.pass === "string" ? theme.pass : "";
    look.area = theme && Array.isArray(theme.area) ? theme.area : null;
    if (theme && theme.objects) {
        look.objects = theme.objects;
    }
    return id ? wear(look, id) : look;
}

/** The contrast a text keeps on its ground. */
const READ = 4.5;

/** Ink `c` where it reads on the ground from `a` to `b`, else black or white. */
export function reads(k: Look, c: string, a: string, b: string): string {
    return Math.min(contrast(c, a), contrast(c, b)) >= READ ? c : onColor(k, a, b);
}

/** `c` on `ground`, nearer to the ink `label` while it is lost there. */
function standing(c: string, label: string, ground: string): string {
    for (let t = 0; t < 5; t++) {
        const m = mix(c, label, t * 0.2);
        if (contrast(m, ground) >= 3) {
            return m;
        }
    }
    return label;
}

/** A visual's own colour `c` (a rise, a fall) as it stands on the identity's ground. */
export function seen(k: Look, c: string): string {
    return k.id && setting(k.id, "ground", "color") ? standing(c, k.label, k.back) : c;
}

/** Look `k` in the identity `id`: its colours, its sizes and the inks that read on its ground. */
export function wear(k: Look, id: Identity): Look {
    const o = Object.assign({}, k, { id });
    const get = (s: string, key: string, def: any) => setting(id, s, key, def);
    const ground: string = get("ground", "color", "");
    const to: string = ground === "" ? "" : get("ground", "to", ground);
    if (ground !== "") {
        o.back = ground;
        o.night = contrast("#FFFFFF", ground) >= contrast("#000000", ground);
        const ink = o.night ? "#F0EFEC" : minimal(k) ? "#333333" : "#1F1E1C";
        o.label = reads(k, get("values", "color", ink), ground, to);
        o.text = reads(k, get("names", "color", mix(o.label, ground, 0.2)), ground, to);
        o.surface = k.card ? mix(ground, o.label, 0.05) : ground;
        o.grid = mix(ground, o.label, 0.16);
        o.axis = mix(ground, o.label, 0.45);
        o.empty = mix(ground, o.label, 0.08);
        o.shades = [0.34, 0.26, 0.19, 0.13, 0.07].map((t) => mix(ground, o.label, t));
        o.palette = k.palette.map((c) => standing(c, o.label, ground));
    } else {
        o.label = reads(k, get("values", "color", k.label), k.surface, k.surface);
        o.text = reads(k, get("names", "color", k.text), k.surface, k.surface);
        o.palette = k.palette.slice();
    }
    o.grid = get("ground", "gridColor", o.grid);
    o.axis = get("ground", "axisColor", o.axis);
    for (let i = 0; i < 4 && i < o.palette.length; i++) {
        o.palette[i] = get("fills", "color" + (i + 1), o.palette[i]);
    }
    o.lead = o.palette[0];
    o.value = get("values", "size", k.value);
    o.name = get("names", "size", k.name);
    o.tick = id.names && id.names.size !== undefined ? Math.max(o.name - 1, 6) : k.tick;
    const end = endOf(id);
    o.rounded = end ? end.kind !== "straight" : k.rounded;
    return o;
}

/** Whether, how wide and in which style (`solid`, `dashed`, `dotted`) the identity draws the gridlines a visual does not set. */
export function gridOf(k: Look): { show: boolean; width: number; style: string } {
    return {
        show: setting(k.id, "ground", "grid", "shown") !== "none",
        width: setting(k.id, "ground", "gridWidth", 1),
        style: setting(k.id, "ground", "gridStyle", "solid"),
    };
}

/** The light card's fill and edge behind the plot, when it is asked (6.1:1 under the axis text). */
const CARD = "#F5F7FA";
export const CARD_EDGE = "#E1E5EB";

/** The look of a visual whose Style options are an object `{preset, palette, rounded, gradient, shadow, animation, card, pills}`. */
export function lookOf(style: any, theme: any): Look {
    const s = style && typeof style === "object" ? style : {};
    return makeLook(s.preset, s.palette, s.rounded, s.gradient, s.shadow, s.animation, theme, s.card, s.pills, s.focus);
}

/** Where a legend may stand along its side (`legend.align`). */
export const ALIGNS = ["start", "center", "end"];

/** The place along its side option `v` (one of ALIGNS) gives a legend, 0 to 1. */
export function along(v: any): number | null {
    const i = ALIGNS.indexOf(v);
    return i >= 0 ? i / 2 : null;
}

/** What a legend's row takes besides its items, so that what follows stays 11 px away. */
export const LEGEND_GAP = 9;

/** The look of a chart pack visual, whose options are flat (`stylePreset`, `styleRounded`…). */
export function lookFlat(o: any, theme: any): Look {
    const s = o && typeof o === "object" ? o : {};
    return Object.assign(makeLook(s.stylePreset, s.stylePalette, s.styleRounded, s.styleGradient, s.styleShadow, s.styleAnimation, theme, s.styleCard, s.stylePills, s.styleFocus), { align: along(s.legendAlign) });
}

/** Bold's palette: colour `lead` at place `at` and greys elsewhere. */
function oneInColor(lead: string, at: number, night: boolean, apart: boolean = true): string[] {
    const greys = (night ? NIGHT_GREYS : GREYS).slice(0, apart ? undefined : 1);
    const out: string[] = [];
    for (let i = 0, g = 0; i < BOLD_COLORS; i++) {
        out.push(i === at ? lead : greys[g++ % greys.length]);
    }
    return out;
}

/** The look, whatever its preset, with the series at `at` in colour and the others in greys; `apart`: neighbours in greys far apart, else one grey for all (they are named at their marks). */
export function ledAt(k: Look, at: number, apart: boolean): Look {
    const lead = k.palette.filter((c) => (k.night ? NIGHT_GREYS : GREYS).indexOf(c) < 0)[0] || k.palette[0];
    return Object.assign({}, k, { palette: oneInColor(lead, at, k.night, apart) });
}

/** The look for the series `names`: under Bold (large figures, thick strokes, one series in colour among grey ones) the one its `focus` names is in colour, the first without one of that name. */
export function ledBy(k: Look, names: string[]): Look {
    const want = k.focus.toLowerCase();
    const at = bold(k) && want !== "" ? names.slice(0, BOLD_COLORS).findIndex((n) => bare(n).trim().toLowerCase() === want) : -1;
    return at < 0 ? k : ledAt(k, at, true);
}

export function minimal(k: Look): boolean {
    return k.preset === "minimal";
}

export function bold(k: Look): boolean {
    return k.preset === "bold";
}

/** The `i`-th categorical colour. */
export function color(k: Look, i: number): string {
    const n = Math.max(k.palette.length, 1);
    return k.palette[((i % n) + n) % n] || BICRAFT_PALETTE[0];
}

/** The corner radius of bars and boxes (0: square). */
export function radius(k: Look): number {
    return k.rounded ? 3 : 0;
}

/** The width of a target's marker. */
export function targetWidth(k: Look): number {
    return minimal(k) ? 2 : bold(k) ? 5 : 3;
}

/** The weight of value labels. */
export function valueWeight(k: Look): number {
    return minimal(k) ? 400 : bold(k) ? 700 : 600;
}

/** The width of a connecting stem (a dumbbell's) and of a data line (a slope's). */
export function stemWidth(k: Look): number {
    return minimal(k) ? 2 : bold(k) ? 6 : 4;
}

export function lineWidth(k: Look): number {
    return minimal(k) ? 2 : bold(k) ? 4 : 2.5;
}

function hexOf(c: string): number[] {
    const p = (i: number) => {
        const v = parseInt(c.slice(i, i + 2), 16);
        return isNaN(v) ? 0 : v;
    };
    return [p(1), p(3), p(5)];
}

/** `a` moved towards `b` by `t` (0..1), each channel rounded half up. */
export function mix(a: string, b: string, t: number): string {
    const x = hexOf(a);
    const y = hexOf(b);
    const ch = (p: number, q: number) => {
        const v = Math.min(Math.max(Math.floor(p + (q - p) * t + 0.5), 0), 255);
        const h = v.toString(16).toUpperCase();
        return h.length < 2 ? "0" + h : h;
    };
    return "#" + ch(x[0], y[0]) + ch(x[1], y[1]) + ch(x[2], y[2]);
}

function lum(c: string): number {
    const v = hexOf(c).map((x) => {
        const s = x / 255;
        return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
}

/** The WCAG contrast ratio of two colours. */
export function contrast(a: string, b: string): number {
    const x = lum(a);
    const y = lum(b);
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** The ink of a label inside a fill (from `a` to `b` when it is a gradient): white or the look's dark, whichever reads better on both. */
export function onColor(k: Look, a: string, b: string): string {
    const w = Math.min(contrast(WHITE, a), contrast(WHITE, b));
    const d = Math.min(contrast(k.dark, a), contrast(k.dark, b));
    return w >= d ? WHITE : k.dark;
}

/** The lighter top colour of a fill drawn as a gradient ("" when gradients are off). */
export function gradTop(k: Look, fill: string): string {
    return k.gradient ? mix(fill, WHITE, bold(k) ? 0.32 : 0.22) : "";
}

/** Adds the decorations BIcraft's renderer and the SVG drawer read; only set ones are written. */
function deco(p: Prim, rx: number, sq: string, grad: string, stroke: string, sw: number, shadow: number): Prim {
    if (rx > 0) {
        p.rx = r2(rx);
        if (sq !== "") {
            p.sq = sq;
        }
    }
    if (grad !== "") {
        p.grad = grad;
    }
    if (stroke !== "") {
        p.stroke = stroke;
        p.sw = r2(sw);
    }
    if (shadow > 0) {
        p.shadow = shadow;
    }
    return p;
}

/**
 * How much of its opacity a mark keeps behind its highlighted part, or when another visual's
 * selection highlights none of its rows (docs/formats/bicraft-visuals.md "Highlights"; the same
 * as the selection's dimming).
 */
export const HIGHLIGHT_DIM = 0.4;

/** `p` drawn as the full value behind its highlighted part: a rect, circle or poly at HIGHLIGHT_DIM of its opacity (others as they are). */
export function dim(p: Prim): Prim {
    if ((p.t === "rect" || p.t === "circle" || p.t === "poly") && typeof p.opacity === "number") {
        return Object.assign({}, p, { opacity: r2(p.opacity * HIGHLIGHT_DIM) });
    }
    return p;
}

/** The highlighted part of value `v` to draw over it (the data view's `highlights` entry `h`), kept between 0 and `v`; null without a highlight or when nothing of `v` is highlighted. */
export function part(v: number, h: number | null): number | null {
    if (typeof h !== "number" || !isFinite(h) || !isFinite(v)) {
        return null;
    }
    const p = v >= 0 ? Math.min(Math.max(h, 0), v) : Math.min(Math.max(h, v), 0);
    return p === 0 ? null : p;
}

function rectP(x: number, y: number, w: number, h: number, fill: string, opacity: number): Prim {
    return { t: "rect", x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill, opacity };
}

/**
 * A bar from a baseline: its corners rounded except on the side `sq` (`b`, `t`, `l`, `r`: the
 * baseline's; "" rounds all four), a gradient, Bold's shadow.
 */
export function bar(k: Look, x: number, y: number, w: number, h: number, fill: string, sq: string): Prim {
    const r = Math.min(radius(k), w / 2, h / 2);
    return based(deco(rectP(x, y, w, h, fill, 1), r >= 0.5 ? r : 0, sq, gradTop(k, fill), "", 0, bold(k) && k.shadow ? 3 : 0), sq);
}

/** A band behind a bar (a bullet's): square, no gradient. */
export function band(x: number, y: number, w: number, h: number, fill: string): Prim {
    return rectP(x, y, w, h, fill, 1);
}

/** A block between two others (a Sankey's node): a `bar` with square corners. */
export function block(k: Look, x: number, y: number, w: number, h: number, fill: string): Prim {
    const p = bar(k, x, y, w, h, fill, "");
    delete p.rx;
    return marked(p, "block");
}

/** A box (a box plot's quartiles): translucent; Modern and Bold round it, shade it and draw its edge in its colour (Minimal draws the edge as a separate path). */
export function boxed(k: Look, x: number, y: number, w: number, h: number, fill: string): Prim {
    if (boxPlain(k)) {
        return marked(rectP(x, y, w, h, fill, 0.3), "area");
    }
    const r = Math.min(radius(k), 2, w / 2, h / 2);
    return marked(deco(rectP(x, y, w, h, fill, 0.22), r >= 0.5 ? r : 0, "", gradTop(k, fill), fill, bold(k) ? 3 : 1.5, 0), "area");
}

/** Whether a box is drawn plain, its edge a separate path. */
export function boxPlain(k: Look): boolean {
    return minimal(k) && !k.rounded && !k.gradient;
}

/** A tile of a grid or a mosaic: all corners rounded up to `max`, a softer gradient when `soft`. */
export function tile(k: Look, x: number, y: number, w: number, h: number, fill: string, max: number, soft: boolean): Prim {
    const r = k.rounded ? Math.min(max, w / 2, h / 2) : 0;
    return deco(rectP(x, y, w, h, fill, 1), r >= 0.5 ? r : 0, "", soft && k.gradient ? mix(fill, WHITE, 0.14) : "", "", 0, 0);
}

/** A card (an organization chart's node): rounded, its hairline edge, a gentle shadow. */
export function card(k: Look, x: number, y: number, w: number, h: number, fill: string, edge: string): Prim {
    const r = k.rounded ? Math.min(6, w / 2, h / 2) : 0;
    return marked(deco(rectP(x, y, w, h, fill, 1), r >= 0.5 ? r : 0, "", "", edge, 1, k.shadow ? (bold(k) ? 8 : 6) : 0), "plate");
}

/** An accent strip down a card's left edge, its left corners rounded as the card's. */
export function accent(k: Look, x: number, y: number, w: number, h: number, fill: string): Prim {
    const r = k.rounded ? Math.min(6, w, h / 2) : 0;
    return deco(rectP(x, y, w, h, fill, 1), r >= 0.5 ? r : 0, "r", "", "", 0, 0);
}

function circleP(cx: number, cy: number, r: number, fill: string, opacity: number): Prim {
    return { t: "circle", cx: r2(cx), cy: r2(cy), r: r2(r), fill, opacity };
}

/** A dot: Modern and Bold ring it with the surface so it reads where it crosses other marks. */
export function dot(k: Look, cx: number, cy: number, r: number, fill: string, opacity: number): Prim {
    return marked(deco(circleP(cx, cy, r, fill, opacity), 0, "", "", minimal(k) ? "" : k.surface, 1.5, 0), "dot");
}

/** A large translucent disc (a Venn set): a gradient, its edge in its colour, a gentle shadow. */
export function blob(k: Look, cx: number, cy: number, r: number, fill: string, opacity: number): Prim {
    const m = minimal(k);
    return marked(deco(circleP(cx, cy, r, fill, m ? opacity : opacity * 0.8), 0, "", gradTop(k, fill), m ? "" : fill, bold(k) ? 3 : 1.5, k.shadow ? (bold(k) ? 5 : 4) : 0), "area");
}

/** A legend swatch. */
export function swatch(k: Look, x: number, y: number, s: number, fill: string): Prim {
    return marked(deco(rectP(x, y, s, s, fill, 1), k.rounded ? 2 : 0, "", "", "", 0, 0), "swatch");
}

/** A text primitive, its weight written when not regular. */
export function textW(x: number, y: number, s: string, size: number, fill: string, anchor: string, rotate: number, weight: number): Prim {
    const p: Prim = { t: "text", x: r2(x), y: r2(y), text: s, size, fill, anchor, rotate };
    if (weight !== 400) {
        p.weight = weight;
    }
    return p;
}

/** Code points East Asian fonts draw on a whole square (the Wide and Fullwidth ones of Unicode's East Asian Width, by block). The twin of crates/render/src/look.rs `WIDE`. */
const WIDE = [[0x1100, 0x115f], [0x2e80, 0x303e], [0x3041, 0xa4cf], [0xa960, 0xa97f], [0xac00, 0xd7a3], [0xf900, 0xfaff], [0xfe30, 0xfe6f], [0xff01, 0xff60], [0xffe0, 0xffe6], [0x1f300, 0x1f64f], [0x1f900, 0x1f9ff], [0x20000, 0x3fffd]];

function unitsOf(c: string): number {
    const p = c.codePointAt(0) as number;
    return p >= 0x1100 && WIDE.some((r) => p >= r[0] && p <= r[1]) ? 2 : 1;
}

/** Marks no line starts with, and marks no line ends with (breaks.rs `CLOSING`, `OPENING`). */
const CLOSING = ")]}｝）］〕〉》」』】〙〗〟’”»｠、。，．・：；！？!?,.:;‼⁇⁈⁉…‥ー々〻ヽヾゝゞ〜～‐–%％℃‰ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ";
const OPENING = "([{｛（［〔〈《「『【〘〖〝‘“«｟$€£¥￥＄￡";

function unspaced(c: string): boolean {
    const n = c.codePointAt(0) || 0;
    return (n >= 0x2e80 && n <= 0x312f) || (n >= 0x3190 && n <= 0x4dbf) || (n >= 0x4e00 && n <= 0x9fff) || (n >= 0xac00 && n <= 0xd7a3)
        || (n >= 0xf900 && n <= 0xfaff) || (n >= 0xff00 && n <= 0xffef) || (n >= 0x20000 && n <= 0x3ffff);
}

/** Whether a character stays with the one it follows: a voicing mark, a joiner, a variation selector. */
function follows(c: string): boolean {
    const n = c.codePointAt(0) || 0;
    return n === 0x3099 || n === 0x309a || n === 0x200d || (n >= 0x302a && n <= 0x302d) || (n >= 0xfe00 && n <= 0xfe0f) || (n >= 0xe0100 && n <= 0xe01ef);
}

/** The parts of a word no line is cut in: a line may be cut between two letters of Chinese, Japanese or Korean, never before a closing mark nor after an opening one (breaks.rs `parts`). */
export function wordParts(s: string): string[] {
    const out: string[] = [];
    let last = "";
    for (const c of Array.from(s)) {
        const cut = last !== "" && (unspaced(last) || unspaced(c)) && OPENING.indexOf(last) < 0 && CLOSING.indexOf(c) < 0 && !follows(last) && !follows(c);
        if (cut || out.length === 0) {
            out.push(c);
        } else {
            out[out.length - 1] += c;
        }
        last = c;
    }
    return out;
}

/** A text's length in average letters (0.55 of its size each): a Japanese or Chinese character counts two. */
export function widthUnits(s: string): number {
    // (asked of every name of the data: letters below U+0080 are one each, and nothing is made for them)
    for (let i = 0; i < s.length; i++) {
        if (s.charCodeAt(i) >= 128) {
            return Array.from(s).reduce((n, c) => n + unitsOf(c), 0);
        }
    }
    return s.length;
}

/** `s` shortened with an ellipsis to `n` average letters ([`widthUnits`]). */
export function clipTo(s: string, n: number): string {
    if (widthUnits(s) <= n) {
        return s;
    }
    let out = "";
    let left = n - 1;
    for (const c of Array.from(s)) {
        left -= unitsOf(c);
        if (left < 0) {
            break;
        }
        out += c;
    }
    return out + "…";
}

/** A text's estimated width, as the layouts estimate it. */
export function estW(s: string, size: number): number {
    return widthUnits(s) * size * 0.55;
}

/**
 * The card behind a `w`×`h` visual's plot (null without one): a rounded surface with a hairline
 * edge; high contrast draws it in the background colour (`role: card`).
 */
export function cardOf(k: Look, w: number, h: number): Prim | null {
    if (!k.card || w < 24 || h < 24) {
        return null;
    }
    const p = deco(rectP(1, 1, w - 2, h - 2, k.surface, 1), k.rounded ? 8 : 0, "", "", k.night ? mix(k.surface, WHITE, 0.08) : CARD_EDGE, 1, 0);
    p.role = "card";
    return p;
}

/** Pushes the card of a `w`×`h` visual (when the look has one) onto `out`. */
export function pushCard(out: Prim[], k: Look, w: number, h: number): void {
    const c = cardOf(k, w, h);
    if (c) {
        out.push(c);
    }
}

/**
 * Pushes a value label for the point (`x`, `y`) of a mark onto `out`, `gap` pixels away on side
 * `side` (`n` above, `s` below, `e` right, `w` left, `c` on it), at the look's value size and
 * weight; with pills, on a rounded chip of the label ink (`role: pill`) in the ink that reads on
 * it. Returns the index of the text.
 */
export function valueLabel(out: Prim[], k: Look, x: number, y: number, s: string, side: string, gap: number, size: number): number {
    const padX = k.pills ? 5 : 0;
    const v = side === "n" || side === "s" ? gap + (size - 10) / 2 + (k.pills ? 3 : 0) : 0;
    const tx = side === "e" ? x + gap + padX : side === "w" ? x - gap - padX : x;
    // Modern and Bold keep a label above its mark inside the visual
    const above = Math.max(y - v, minimal(k) ? -Infinity : size / 2 + (k.pills ? 3 : 0) + 1);
    const ty = side === "n" ? above : side === "s" ? y + v : y;
    const anchor = side === "e" ? "start" : side === "w" ? "end" : "middle";
    let ink = k.label;
    if (k.pills) {
        const wd = estW(s, size) + 2 * 5;
        const ht = size + 6;
        const px = anchor === "start" ? tx - 5 : anchor === "end" ? tx - wd + 5 : tx - wd / 2;
        const pill = deco(rectP(px, ty - ht / 2, wd, ht, k.label, 1), ht / 2, "", "", "", 0, 0);
        pill.role = "pill";
        out.push(pill);
        ink = onColor(k, k.label, k.label);
    }
    out.push(marked(textW(tx, ty, s, size, ink, anchor, 0, valueWeight(k)), "value"));
    return out.length - 1;
}
