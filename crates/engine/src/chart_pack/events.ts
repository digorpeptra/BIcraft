// Events on a curve (docs/formats/chart-pack.md "Events"): what happened that day, on the chart. A text
// measure gives them, one to a line, its fields apart by tabs (title, start, end, kind, detail, link; a
// plain text is the title of an event at its row's own axis value), so that the filters and the roles of
// the model decide which there are. Each is a thin vertical line under a small mark over the plot, one
// with an end a band too; marks that would touch are one with their number. The TypeScript twin of
// crates/render/src/chart_pack/events.rs.
"use strict";

import { Hit, MS_PER_DAY, Prim, cellText, dateText, est, fit, line, optBool, optionsOf, parseIso, poly, rect } from "./kit";
import { Clear } from "./runtime/clear";
import { dateLabel } from "./runtime/format";
import { word } from "./runtime/strings";
import { Look, mix, textW } from "./runtime/style";

/** The cell of the row that holds the events. */
const CELL = 5;
/** Most events read; past them they are counted. */
export const MAX_EVENTS = 1000;
/** Most events a mark's tooltip names. */
const MAX_NAMED = 10;
/** The height the marks take over the plot. */
export const STRIP = 20;
/** The size of a mark's number. */
const COUNT = 10;

/** An event as a row gives it, and where the row stands: its key on a date or number axis, else its category. */
interface Read {
    record: string;
    place: number | string;
}

interface Event {
    from: number;
    to: number | null;
    title: string;
    /** When, as its tooltip says it. */
    when: string;
    kind: string;
    detail: string;
    link: string;
}

function field(record: string, i: number, most: number): string {
    return Array.from((record.split("\t")[i] || "").trim()).slice(0, most).join("");
}

/** A day, or a moment, as a tooltip writes it: in the axis's format when it has the day, else ISO. */
function moment(ms: number, fmt: string, lang: string): string {
    const day = Math.floor(ms / MS_PER_DAY) * MS_PER_DAY;
    const own = /d/i.test(fmt) ? dateLabel(day, fmt, lang) : null;
    return (own !== null ? own : dateText(day, false)) + (ms - day >= 60000 ? " " + dateText(ms, true).slice(11) : "");
}

export class Events {
    private reads: Read[] = [];
    private readonly seen = new Set<string>();
    /** Those past MAX_EVENTS. */
    private more = 0;
    private list: Event[] = [];

    /** Reads the events of a row. Whether the row holds nothing else: it is no point of a line. */
    public read(row: any[], place: number | string): boolean {
        // (a number put in the role is no event)
        const text: string = typeof row[CELL] === "string" ? row[CELL] : "";
        if (text.trim() === "") {
            return false;
        }
        for (const l of text.split("\n")) {
            const record = l.trimEnd();
            if (record === "") {
                continue;
            }
            // (each series repeats the events of its axis value; one that has its date is the same on every row)
            const dated = typeof place === "number" && parseIso(field(record, 1, 40)) !== null;
            const id = record + "\u0001" + (dated ? "" : place);
            if (this.seen.has(id)) {
                continue;
            }
            if (this.reads.length >= MAX_EVENTS) {
                this.more++;
                continue;
            }
            this.seen.add(id);
            this.reads.push({ record, place });
        }
        return row.slice(2, CELL).every((c) => cellText(c) === "");
    }

    /**
     * Places the events on the axis: `keys` its values in order, `cats` the place of each category
     * (null: a date or number axis), `time`: dates. Returns how many are past the limit, and how many
     * stand at a value the lines do not have (none on an axis of dates).
     */
    public settle(keys: number[], cats: Map<string, number> | null, time: boolean, fmt: string, lang: string): number[] {
        if (keys.length === 0) {
            return [0, 0];
        }
        const lo = keys[0];
        const hi = keys[keys.length - 1];
        // the last date stands for the time up to where the next would be
        let gap = Infinity;
        for (let i = 1; i < keys.length; i++) {
            gap = Math.min(gap, keys[i] - keys[i - 1]);
        }
        if (!isFinite(gap)) {
            gap = MS_PER_DAY;
        }
        let outside = 0;
        // on an axis of names or numbers an event with an end is given at each value it lasts over
        const lasting = new Map<string, { e: Event; at: number[] }>();
        for (const r of this.reads) {
            const start = parseIso(field(r.record, 1, 40));
            let end = parseIso(field(r.record, 2, 40));
            if (end !== null && !(start !== null && end > start)) {
                end = null;
            }
            const at = typeof r.place === "number" ? r.place : cats ? cats.get(r.place) : undefined;
            const kind = field(r.record, 3, 100);
            const when = start !== null ? start : time && at !== undefined ? at : null;
            const e: Event = {
                from: 0,
                to: null,
                title: field(r.record, 0, 200) || kind || word(lang, "Event"),
                when: when === null ? "" : moment(when, fmt, lang) + (end !== null ? " – " + moment(end, fmt, lang) : ""),
                kind,
                detail: field(r.record, 4, 500),
                link: field(r.record, 5, 1000),
            };
            if (time) {
                const from = when !== null ? when : lo;
                // (one of another year than the lines show is not missing from them)
                if (from >= hi + gap || (end !== null ? end : from) < lo) {
                    continue;
                }
                e.from = Math.min(Math.max(from, lo), hi);
                const to = end !== null ? Math.min(end, hi) : null;
                e.to = to !== null && to > e.from ? to : null;
                this.list.push(e);
                continue;
            }
            const key = at !== undefined && at >= lo && at <= hi ? at : null;
            if (end === null) {
                if (key === null) {
                    outside++;
                } else {
                    e.from = key;
                    this.list.push(e);
                }
                continue;
            }
            const l = lasting.get(r.record) || { e, at: [] };
            lasting.set(r.record, l);
            if (key !== null) {
                l.at.push(key);
            }
        }
        this.reads = [];
        // each run of neighbouring values is one band
        const rank = new Map<number, number>();
        keys.forEach((k, i) => rank.set(k, i));
        const place = (k: number): number => rank.get(k) || 0;
        lasting.forEach((l) => {
            if (l.at.length === 0) {
                outside++;
            }
            const runs: number[][] = [];
            for (const k of l.at.sort((a, b) => a - b)) {
                const r = runs[runs.length - 1];
                if (r && place(k) <= place(r[1]) + 1) {
                    r[1] = k;
                } else {
                    runs.push([k, k]);
                }
            }
            for (const r of runs) {
                this.list.push(Object.assign({}, l.e, { from: r[0], to: r[1] > r[0] ? r[1] : null }));
            }
        });
        this.list.sort((a, b) => a.from - b.from);
        return [this.more, outside];
    }

    public any(): boolean {
        return this.list.length > 0;
    }

    /**
     * Draws them, behind the lines of the plot `[x0, y0, x1, y1]`: the bands, then for each mark its line
     * down to `y1` and the mark at the height `mid`, in the STRIP over the plot, its title beside it where
     * there is room. Each mark becomes a hit in `hits` that says its tooltip; `clear` learns its line, as
     * line `of`.
     */
    public draw(p: Prim[], hits: Hit[], clear: Clear, of: number, k: Look, input: any, lang: string, sx: (key: number) => number, plot: number[], mid: number): void {
        const [x0, y0, x1, y1] = plot;
        // bands that meet are one shade: a second over the first would darken it
        const shades: number[][] = [];
        for (const e of this.list) {
            if (e.to === null) {
                continue;
            }
            const a = sx(e.from);
            const b = sx(e.to);
            const s = shades[shades.length - 1];
            if (s && a <= s[1]) {
                s[1] = Math.max(s[1], b);
            } else {
                shades.push([a, b]);
            }
        }
        for (const [a, b] of shades) {
            p.push(rect(a, y0, b - a, y1 - y0, k.text, 0.1));
            p.push(line(b, y0, b, y1, k.text, 0.75));
        }
        // (lighter than the marks, 3:1 or more)
        const thin = mix(k.text, k.surface, 0.3);
        // marks nearer than this are one
        const near = Math.max(est(String(this.list.length), COUNT) + 10, 18);
        const marks: { x: number; l: Event[] }[] = [];
        for (const e of this.list) {
            const x = sx(e.from);
            const m = marks[marks.length - 1];
            if (m && x - m.x < near) {
                m.l.push(e);
                m.x += (x - m.x) / m.l.length;
            } else {
                marks.push({ x, l: [e] });
            }
        }
        const titles = optBool(optionsOf(input), "eventTitles", true);
        // the end of the last mark or title written
        let used = x0 - 4;
        marks.forEach((m, i) => {
            const x = m.x;
            const n = m.l.length;
            const half = n > 1 ? Math.max(est(String(n), COUNT) / 2 + 4, 7) : 5;
            p.push(line(x, mid + 6, x, y1, thin, 1));
            clear.line(of, [[x, mid], [x, y1]]);
            clear.mark([x - half, mid - 7, x + half, mid + 7]);
            const said = tip(m.l, lang);
            const hit: Hit = { row: -1, prim: p.length, events: n, tip: said };
            if (n === 1 && isWeb(m.l[0].link)) {
                hit.link = m.l[0].link;
            }
            hits.push(hit);
            if (n > 1) {
                const pill = rect(x - half, mid - 7, 2 * half, 14, k.text, 1);
                pill.rx = 7;
                pill.role = "pill";
                p.push(pill);
                p.push(textW(x, mid, String(n), COUNT, k.surface, "middle", 0, 600));
                used = x + half;
                return;
            }
            p.push(poly([[x, mid - 6], [x + 5, mid], [x, mid + 6], [x - 5, mid]], k.text, 1));
            if (!titles) {
                used = x + half;
                return;
            }
            // whole at its right, else whole at its left, else cut at its right
            const title = m.l[0].title;
            const next = i + 1 < marks.length ? marks[i + 1].x - near / 2 - 2 : x1;
            const right = next - x - 9;
            const left = x - 9 - used - 4;
            const wide = est(title, k.tick);
            const atLeft = wide > right && wide <= left;
            const s = atLeft ? title : wide <= right || right >= 4 * k.tick ? fit(title, k.tick, right) : "";
            used = atLeft || s === "" ? x + half : x + 9 + est(s, k.tick);
            if (s !== "") {
                p.push(textW(atLeft ? x - 9 : x + 9, mid, s, k.tick, k.label, atLeft ? "end" : "start", 0, 400));
            }
        });
    }
}

/** Whether an event's link is a web address, which a click on its mark opens. */
function isWeb(link: string): boolean {
    return /^https?:\/\//i.test(link);
}

/** A mark's tooltip: an event's title, date, kind, detail and link; for several, their number, then the date and the title of each. */
function tip(l: Event[], lang: string): string[][] {
    if (l.length === 1) {
        const e = l[0];
        const lines: string[][] = [["Event", e.title], ["Date", e.when], ["Kind", e.kind], ["Detail", e.detail], ["Link", e.link]];
        return lines.filter((q) => q[1] !== "").map((q) => [word(lang, q[0]), q[1]]);
    }
    const out = [[word(lang, "Events"), String(l.length)]].concat(l.slice(0, MAX_NAMED).map((e) => [e.when, e.title]));
    if (l.length > MAX_NAMED) {
        out.push(["", word(lang, "and {0} more", l.length - MAX_NAMED)]);
    }
    return out;
}
