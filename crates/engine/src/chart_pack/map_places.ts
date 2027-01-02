// BIcraft Map (docs/formats/chart-pack.md "Map"): the outlines and the places the packaged visual
// carries (./map_data, Natural Earth's and GeoNames', written by crates/render/src/chart_pack/map_data.rs), and
// which place a location means: the twin of crates/render/src/places.rs, over the same names.
// Nothing here asks a network.
"use strict";

import { MAP_DATA, MAP_POSTALS, MAP_TOWNS } from "./map_data";

export type Pt = number[];
/** An area: its rings (borders by number, `~n` backwards) and the bounds of its main land. */
export interface Area {
    rings: number[][];
    main: number[] | null;
}
interface Nation extends Area {
    label: Pt;
    own: number;
    iso2: string;
}
interface Region extends Area {
    nation: number;
    level: number;
    label: Pt;
    own: number;
    /** The wider regions it is in. */
    ups: number[];
}
interface City {
    nation: number;
    at: Pt;
    pop: number;
    own: number;
    regions: number[];
    /** One of GeoNames' smaller towns. */
    smaller: boolean;
}
/** The postal codes of a country, or of a land drawn with it. */
interface Codes {
    nation: number;
    /** The length of a whole code when only its start is known (0: any), and how much of it is. */
    whole: number;
    kept: number;
    /** The length of its codes, when they are figures of one length. */
    figures: number;
    own: number;
    named: Map<string, number>;
}
interface Continent {
    label: Pt;
    view: number[];
    of: number[];
    code: string;
    names: string[];
}
export interface MapData {
    world: [number, Pt[]][];
    near: [number, Pt[]][];
    arcs: Pt[][];
    /** The same outlines in hundredths of a degree, for the plans that are not drawn from the world's square. */
    worldRaw: Pt[][];
    nearRaw: Pt[][];
    arcsRaw: Pt[][];
    nations: Nation[];
    regions: Region[];
    cities: City[];
    continents: Continent[];
    nationNamed: Map<string, number>;
    named: Map<string, number[]>;
    coded: Map<string, number[]>;
    iso: Map<string, number>;
    cityNamed: Map<string, number[]>;
    /** Each postal code's country and place (read when a code is first looked for). */
    postals: { of: number; own: number; at: Pt }[];
}

/** A place: its kind (COUNTRY…) and its number. */
export interface Place {
    k: number;
    i: number;
}
export const COUNTRY = 0;
export const CITY = 1;
export const REGION = 2;
export const CONTINENT = 3;
export const POSTAL = 4;
/** An area of the outlines the map is given (./map_own). */
export const OWN = 5;

const DIGITS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
export const LETTERS: number[] = [];
for (let i = 0; i < DIGITS.length; i++) {
    LETTERS[DIGITS.charCodeAt(i)] = i;
}

/** Reads whole numbers written five bits a letter (map_data.rs `put`). */
class Letters {
    private at = 0;
    constructor(private readonly s: string) {}
    public more(): boolean {
        return this.at < this.s.length;
    }
    public next(): number {
        let z = 0;
        let shift = 1;
        for (;;) {
            const d = LETTERS[this.s.charCodeAt(this.at++)] || 0;
            z += (d & 31) * shift;
            if (d < 32) {
                return z % 2 === 1 ? -(z + 1) / 2 : z / 2;
            }
            shift *= 32;
        }
    }
    /** Goes to letter `at`. */
    public from(at: number): void {
        this.at = at;
    }
    /** The next `n` letters as they are. */
    public take(n: number): string {
        this.at += n;
        return this.s.slice(this.at - n, this.at);
    }
    public points(): Pt[] {
        const out: Pt[] = [];
        let x = 0;
        let y = 0;
        for (let n = this.next(); n > 0; n--) {
            x += this.next();
            y += this.next();
            out.push([x, y]);
        }
        return out;
    }
    public rings(): number[][] {
        const out: number[][] = [];
        let b = 0;
        for (let n = this.next(); n > 0; n--) {
            const ring: number[] = [];
            for (let m = this.next(); m > 0; m--) {
                b += this.next();
                ring.push(b);
            }
            out.push(ring);
        }
        return out;
    }
}

/** `ln`, computed alike by both drawers (map_data.rs `ln`). */
function ln(x: number): number {
    let q = x;
    let k = 0;
    while (q > 1.5) {
        q /= 2;
        k += 1;
    }
    while (q < 0.75) {
        q *= 2;
        k -= 1;
    }
    const z = (q - 1) / (q + 1);
    let term = z;
    let sum = 0;
    for (let i = 0; i < 12; i++) {
        sum += term / (2 * i + 1);
        term *= z * z;
    }
    return 2 * sum + k * 0.6931471805599453;
}

export function sin(r: number): number {
    let term = r;
    let sum = 0;
    for (let i = 0; i < 12; i++) {
        sum += term;
        const n = 2 * i + 2;
        term = (-term * r * r) / (n * (n + 1));
    }
    return sum;
}

/** The place of (`lon`, `lat`) in the world's square (Web Mercator), latitudes kept within 85°. */
export function world(lon: number, lat: number): Pt {
    const s = sin((Math.min(Math.max(lat, -85), 85) * Math.PI) / 180);
    return [(lon + 180) / 360, 0.5 - ln((1 + s) / (1 - s)) / (4 * Math.PI)];
}

/** A point in hundredths of a degree in the world's square. */
export function at(p: Pt): Pt {
    return world(p[0] / 100, p[1] / 100);
}

/** The points of a ring of borders, not closed. */
export function ringOf(arcs: Pt[][], ring: number[]): Pt[] {
    const out: Pt[] = [];
    for (const a of ring) {
        const pts = arcs[a < 0 ? ~a : a] || [];
        out.pop();
        for (let i = 0; i < pts.length; i++) {
            out.push(pts[a < 0 ? pts.length - 1 - i : i]);
        }
    }
    out.pop();
    return out;
}

/** Twice the area of a ring, its sign the way round. */
export function turnOf(ring: Pt[]): number {
    let sum = 0;
    for (let i = 0; i < ring.length; i++) {
        const b = ring[(i + 1) % ring.length];
        sum += ring[i][0] * b[1] - b[0] * ring[i][1];
    }
    return sum;
}

function boundsOf(ring: Pt[]): number[] | null {
    if (ring.length === 0) {
        return null;
    }
    const b = [ring[0][0], ring[0][1], ring[0][0], ring[0][1]];
    for (const p of ring) {
        b[0] = Math.min(b[0], p[0]);
        b[1] = Math.min(b[1], p[1]);
        b[2] = Math.max(b[2], p[0]);
        b[3] = Math.max(b[3], p[1]);
    }
    return b;
}

function add(m: Map<string, number[]>, keys: string, i: number): void {
    for (const k of keys === "" ? [] : keys.split("|")) {
        const l = m.get(k);
        if (l) {
            l.push(i);
        } else {
            m.set(k, [i]);
        }
    }
}

/** Has `key` of `d` made by `make` when it is first read: a map of the world needs no border of a country seen from nearby. */
function later<K extends keyof MapData>(d: MapData, key: K, make: () => MapData[K]): void {
    Object.defineProperty(d, key, {
        configurable: true,
        enumerable: true,
        get: () => {
            const value = make();
            Object.defineProperty(d, key, { value, enumerable: true });
            return value;
        },
    });
}

function read(text: string): MapData {
    const parts = text.split("\n\n");
    const lines = (i: number) => (parts[i] || "").split("\n").map((l) => l.split("\t"));
    const d: MapData = {
        world: [], near: [], arcs: [], worldRaw: [], nearRaw: [], arcsRaw: [], nations: [], regions: [], cities: [], continents: [],
        nationNamed: new Map(), named: new Map(), coded: new Map(), iso: new Map(), cityNamed: new Map(), postals: [],
    };
    const lands = new Letters(parts[0]);
    while (lands.more()) {
        const n = lands.next();
        const ring = lands.points();
        d.worldRaw.push(ring);
        d.world.push([n, ring.map(at)]);
    }
    const raw: Pt[][] = [];
    const borders = new Letters(parts[1]);
    while (borders.more()) {
        raw.push(borders.points());
    }
    d.arcsRaw = raw;
    later(d, "arcs", () => raw.map((a) => a.map(at)));
    lines(2).forEach((l, i) => {
        const r = new Letters(l[0]);
        const label = [r.next(), r.next()];
        const own = r.next();
        const b = [r.next(), r.next(), r.next(), r.next()];
        d.nations.push({ label, own, main: b[0] > b[2] ? null : b, rings: r.rings(), iso2: l[1] });
        l[2].split("|").forEach((k) => d.nationNamed.set(k, i));
    });
    let nation = 0;
    lines(3).forEach((l, i) => {
        const r = new Letters(l[0]);
        nation += r.next();
        const level = r.next();
        const label = [r.next(), r.next()];
        const own = r.next();
        const rings = r.rings();
        const ups: number[] = [];
        while (r.more()) {
            ups.push(i - r.next());
        }
        d.regions.push({
            nation, level, label, own, rings, ups,
            get main() {
                return rings.length > 0 ? boundsOf(ringOf(raw, rings[0])) : null;
            },
        });
        for (const k of l[1] === "" ? [] : l[1].split("|")) {
            d.iso.set(k, i);
        }
        add(d.named, l[2], i);
        add(d.coded, l[3], i);
    });
    const lived = (parts[4] || "").split("\n");
    readTowns(lived, d.cities);
    lived.forEach((l, i) => add(d.cityNamed, l.slice(l.indexOf("\t") + 1), i));
    // the most populous first
    d.cityNamed.forEach((l) => l.length > 1 && l.sort((a, b) => d.cities[b].pop - d.cities[a].pop || a - b));
    lines(5).forEach((l) => {
        const r = new Letters(l[0]);
        const label = [r.next(), r.next()];
        const view = [r.next(), r.next(), r.next(), r.next()];
        const of: number[] = [];
        while (r.more()) {
            of.push(r.next());
        }
        d.continents.push({ label, view, of, code: l[1], names: l[2].split("|") });
    });
    // the countries seen from nearby, the largest land first
    later(d, "nearRaw", () => byLand().map((n) => ringOf(raw, n.ring)));
    later(d, "near", () => byLand().map((n): [number, Pt[]] => [n.i, ringOf(d.arcs, n.ring)]));
    const byLand = () => {
        const near: { turn: number; i: number; ring: number[] }[] = [];
        d.nations.forEach((n, i) => n.rings.forEach((ring) => near.push({ turn: Math.abs(turnOf(ringOf(raw, ring))), i, ring })));
        return near.sort((a, b) => b.turn - a.turn || a.i - b.i);
    };
    return d;
}

/** The smaller towns, once one is found: where each line of their text starts, and its country and place, which a line tells from the line before. */
interface Towns {
    starts: number[];
    nation: number[];
    x: number[];
    y: number[];
    /** The number in `cities` of the first. */
    first: number;
}
let TOWNS: Towns | null = null;
/** The lines of each name, once more than a few names are looked for. */
let TOWN_NAMES: Map<string, number | number[]> | null = null;
/** The names looked for in the text so far: reading it for each costs less than to index every name, until they are this many. */
let looked = 0;
const FEW_NAMES = 24;

/** A name as the text of the smaller towns has it: a letter that takes two bytes as `~` and its code, so that the page's engine holds the text in one byte a letter (map.rs `add_sources`). */
function spelled(name: string): string {
    return name.replace(/[^\u0000-\u00ff]/g, (c) => "~" + ("000" + c.charCodeAt(0).toString(16)).slice(-4));
}

/** The lines of the smaller towns named `k` (as `spelled`). */
function townLines(k: string): number[] {
    if (TOWN_NAMES === null && looked < FEW_NAMES) {
        looked++;
        const out: number[] = [];
        for (let i = MAP_TOWNS.indexOf(k); i >= 0; i = MAP_TOWNS.indexOf(k, i + 1)) {
            const [before, after] = [MAP_TOWNS[i - 1], MAP_TOWNS[i + k.length]];
            if ((before === "\t" || before === "|") && (after === undefined || after === "|" || after === "\n")) {
                const starts = towns().starts;
                let [lo, hi] = [0, starts.length];
                while (hi - lo > 1) {
                    const mid = (lo + hi) >> 1;
                    if (starts[mid] <= i) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                out.push(lo);
            }
        }
        return out;
    }
    if (TOWN_NAMES === null) {
        const named = new Map<string, number | number[]>();
        MAP_TOWNS.split("\n").forEach((l, i) => {
            const names = l.slice(l.indexOf("\t") + 1);
            for (const n of names.indexOf("|") < 0 ? [names] : names.split("|")) {
                const was = named.get(n);
                named.set(n, was === undefined ? i : typeof was === "number" ? [was, i] : was.concat([i]));
            }
        });
        TOWN_NAMES = named;
    }
    const found = TOWN_NAMES.get(k);
    return found === undefined ? [] : typeof found === "number" ? [found] : found;
}

function towns(): Towns {
    if (TOWNS === null) {
        const cities = data().cities;
        const t: Towns = { starts: [], nation: [], x: [], y: [], first: cities.length };
        const r = new Letters(MAP_TOWNS);
        let [nation, x, y] = [0, 0, 0];
        for (let at = 0; ; ) {
            r.from(at);
            nation += r.next();
            x += r.next();
            y += r.next();
            t.starts.push(at);
            t.nation.push(nation);
            t.x.push(x);
            t.y.push(y);
            at = MAP_TOWNS.indexOf("\n", at) + 1;
            if (at === 0) {
                break;
            }
        }
        TOWNS = t;
    }
    return TOWNS;
}

/** The numbers in `cities` of the smaller towns named `k`, each put there the first time. */
function smallerNamed(k: string): number[] {
    // (what parts the names, and begins a letter spelled out, is in none of them)
    const lines = k === "" || /[|~\t\n]/.test(k) ? [] : townLines(spelled(k));
    if (lines.length === 0) {
        return [];
    }
    const cities = data().cities;
    const t = towns();
    return lines.map((i) => {
        if (!cities[t.first + i]) {
            const r = new Letters(MAP_TOWNS.slice(t.starts[i], MAP_TOWNS.indexOf("\t", t.starts[i])));
            r.next();
            r.next();
            r.next();
            cities[t.first + i] = townOf(r, [t.nation[i], t.x[i], t.y[i]], true);
        }
        return t.first + i;
    });
}

/** The town whose country and place are `at`, the rest of its line in `r`. */
function townOf(r: Letters, at: number[], smaller: boolean): City {
    const c: City = { nation: at[0], at: [at[1], at[2]], pop: r.next(), own: r.next(), regions: [], smaller };
    let last = 0;
    while (r.more()) {
        last += r.next();
        c.regions.push(last);
    }
    return c;
}

/** Adds the towns of `lines` to `cities`. */
function readTowns(lines: string[], cities: City[]): void {
    let was = [0, 0, 0];
    for (const l of lines) {
        const r = new Letters(l.slice(0, l.indexOf("\t")));
        was = [was[0] + r.next(), was[1] + r.next(), was[2] + r.next()];
        cities.push(townOf(r, was, false));
    }
}

let CODES: Codes[] | null = null;

/** The postal codes, block after block, read at the first text that may be one. */
function codes(): Codes[] {
    if (CODES === null) {
        const d = data();
        CODES = MAP_POSTALS.split("\n").map((l) => {
            const r = new Letters(l);
            const c: Codes = { nation: r.next(), whole: r.next(), kept: r.next(), figures: r.next(), own: r.next(), named: new Map() };
            let code = "";
            let at = [0, 0];
            while (r.more()) {
                const shared = r.next();
                code = code.slice(0, shared) + r.take(r.next());
                at = [at[0] + r.next(), at[1] + r.next()];
                c.named.set(code, d.postals.length);
                d.postals.push({ of: c.nation, own: c.own, at });
            }
            return c;
        });
    }
    return CODES;
}

/** A text as postal codes are matched (geonames.rs `key`): "" for none. */
function postalKey(text: string): string {
    const k = trim(text).replace(/[ \-.\u00a0\u202f\u2011]/g, "");
    return /^[A-Za-z0-9]{1,12}$/.test(k) && /[0-9]/.test(k) ? k.toUpperCase() : "";
}

function postalIn(k: string, bare: boolean): number[] {
    const out: number[] = [];
    const figures = /^[0-9]+$/.test(k);
    for (const c of k === "" ? [] : codes()) {
        const start = c.whole === 0 ? (c.kept > 0 && /^..+[0-9][A-Z][A-Z]$/.test(k) ? k.length - c.kept : -1) : k.length === c.whole ? c.kept : -1;
        let i = c.named.get(k);
        if (i === undefined && start >= 0) {
            i = c.named.get(k.slice(0, start));
        }
        if (i === undefined && bare && figures && k.length + 1 === c.figures) {
            i = c.named.get("0" + k);
        }
        if (i !== undefined) {
            out.push(i);
        }
    }
    return out;
}

/** The postal codes a text may be (geonames.rs `postals_named`). */
function postalsNamed(text: string, bare: boolean): number[] {
    const k = postalKey(text);
    if (k !== "") {
        const found = postalIn(k, bare);
        const figures = k.replace(/^[A-Z]+/, "");
        const letters = k.length - figures.length;
        if (found.length > 0) {
            return found;
        }
        const own = (letters === 1 || letters === 2) && figures.length >= 4 ? postalIn(figures, false) : [];
        if (own.length > 0) {
            return own;
        }
    }
    const t = trim(text);
    const at = t.indexOf(" ");
    return at >= 4 && !/[0-9]/.test(t.slice(at + 1)) ? postalIn(postalKey(t.slice(0, at)), false) : [];
}

let DATA: MapData | null = null;

/** The outlines and the places, read once. */
export function data(): MapData {
    if (DATA === null) {
        DATA = read(MAP_DATA);
    }
    return DATA;
}

const ACCENTS: { [letters: string]: string } = {
    "àáâãäå": "a", "ç": "c", "èéêë": "e", "ìíîï": "i", "ñ": "n", "òóôõöø": "o", "ùúûü": "u", "ýÿ": "y", "œ": "oe", "æ": "ae", "’": "'",
};
const PLAIN: { [letter: string]: string } = {};
for (const l of Object.keys(ACCENTS)) {
    for (const c of Array.from(l)) {
        PLAIN[c] = ACCENTS[l];
    }
}
const SPACE = /^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]$/;

function trim(s: string): string {
    const l = Array.from(s);
    let a = 0;
    let b = l.length;
    while (a < b && SPACE.test(l[a])) {
        a++;
    }
    while (b > a && SPACE.test(l[b - 1])) {
        b--;
    }
    return l.slice(a, b).join("");
}

/** A location's text as it is matched (geo.rs `fold`): trimmed, lower case, Latin accents dropped, runs of spaces as one. */
export function fold(s: string): string {
    let out = "";
    for (const c of Array.from(Array.from(trim(s)).map((x) => x.toLowerCase()).join(""))) {
        if (SPACE.test(c)) {
            out += out.endsWith(" ") ? "" : " ";
        } else {
            out += Object.prototype.hasOwnProperty.call(PLAIN, c) ? PLAIN[c] : c;
        }
    }
    return out;
}

/** What the texts of a column name, from its data category (places.rs `Meaning`). */
export type Meaning = "any" | "country" | "region" | "city" | "latitude" | "longitude" | "address" | "postal" | "continent";

export function meaningOf(category: any): Meaning {
    switch (typeof category === "string" ? category.trim().toLowerCase() : "") {
        case "country":
        case "countryregion":
        case "country/region":
            return "country";
        case "stateorprovince":
        case "county":
            return "region";
        case "city":
            return "city";
        case "latitude":
            return "latitude";
        case "longitude":
            return "longitude";
        case "address":
            return "address";
        case "postalcode":
            return "postal";
        case "continent":
            return "continent";
        default:
            return "any";
    }
}

export interface Beside {
    continent: number;
    nation: number;
    region: number;
    unread: boolean;
}
export const ALONE: Beside = { continent: -1, nation: -1, region: -1, unread: false };
/** The place of a location (null: none, or several with nothing to choose by), and whether another could be meant. */
export interface Answer {
    place: Place | null;
    guessed: boolean;
    /** Several places have the name, and nothing says which. */
    several?: boolean;
}
type Found = Place[][];

function nationNamed(key: string): number {
    const n = data().nationNamed.get(fold(key));
    return n === undefined ? -1 : n;
}

function regionNamed(key: string): number[] {
    const k = fold(key);
    const iso = data().iso.get(k);
    return iso !== undefined ? [iso] : (data().named.get(k) || []).slice();
}

function nationOf(p: Place): number {
    const d = data();
    return p.k === COUNTRY ? p.i : p.k === REGION ? d.regions[p.i].nation : p.k === CITY ? d.cities[p.i].nation : p.k === POSTAL ? d.postals[p.i].of : -1;
}

/** Where a place's bubble goes, in hundredths of a degree. */
export function pointOf(p: Place): Pt {
    const d = data();
    return p.k === COUNTRY ? d.nations[p.i].label : p.k === REGION ? d.regions[p.i].label : p.k === CITY ? d.cities[p.i].at : p.k === POSTAL ? d.postals[p.i].at : d.continents[p.i].label;
}

function same(p: Place, q: Place): boolean {
    return p.k === q.k && p.i === q.i;
}

function onContinent(p: Place, c: number): boolean {
    const d = data();
    if (p.k === CONTINENT) {
        return p.i === c;
    }
    const own = p.k === COUNTRY ? d.nations[p.i].own : p.k === REGION ? d.regions[p.i].own : p.k === POSTAL ? d.postals[p.i].own : d.cities[p.i].own;
    return nationOf(p) >= 0 && d.continents[c].of.indexOf(own) >= 0;
}

/** The continent named `key` (-1: none); `only`: in a column of continents, by its code too, and Australia for Oceania. */
function continentNamed(key: string, only: boolean): number {
    const k = fold(key);
    if (k === "") {
        return -1;
    }
    const l = data().continents;
    const find = (k: string, only: boolean) => l.findIndex((c) => c.names.indexOf(k) >= 0 || (only && c.code === k));
    const i = find(k, only);
    return i < 0 && only && (k === "australia" || k === "australie") ? find("oceania", false) : i;
}

function regionsOf(key: string, nation: number): number[] {
    const d = data();
    let out = regionNamed(key);
    if (key.endsWith(".") || !/\p{Lowercase}/u.test(key)) {
        out = out.concat(d.coded.get(fold(key)) || []);
    }
    if (nation >= 0) {
        const iso2 = d.nations[nation].iso2;
        const own = iso2 === "" ? undefined : d.iso.get(fold(iso2 + "-" + trim(key)));
        out = (own === undefined ? out : out.concat([own])).filter((i) => d.regions[i].nation === nation);
    }
    return Array.from(new Set(out)).sort((a, b) => a - b);
}

function within(p: Place, r: number): boolean {
    const d = data();
    if (p.k === POSTAL) {
        return d.postals[p.i].of === d.regions[r].nation;
    }
    return p.k === REGION ? p.i === r || d.regions[p.i].ups.indexOf(r) >= 0 : p.k === CITY && d.cities[p.i].regions.indexOf(r) >= 0;
}

function citiesNamed(key: string): number[] {
    const k = fold(key);
    const d = data();
    const all = (name: string) => {
        const more = name === "" ? [] : smallerNamed(name);
        const l = d.cityNamed.get(name) || [];
        return more.length === 0 ? l : l.concat(more).sort((a, b) => d.cities[b].pop - d.cities[a].pop || a - b);
    };
    const found = all(k);
    return found.length === 0 && k.endsWith("市") ? all(k.slice(0, -1)) : found;
}

function placesOf(key: string, nation: number): Found {
    const c = nationNamed(key);
    const k = continentNamed(key, false);
    return [
        c < 0 ? [] : [{ k: COUNTRY, i: c }],
        citiesNamed(key).map((i) => ({ k: CITY, i })),
        regionsOf(key, nation).map((i) => ({ k: REGION, i })),
        k < 0 ? [] : [{ k: CONTINENT, i: k }],
        postalsNamed(key, false).map((i) => ({ k: POSTAL, i })),
    ];
}

function candidates(given: string, beside: Beside): Found {
    const text = Array.from(trim(given)).slice(0, 200).join("");
    let found = placesOf(text, beside.nation);
    const comma = text.indexOf(",");
    if (found.every((l) => l.length === 0) && comma >= 0) {
        const parts = text.slice(comma + 1).split(",").map(trim).filter((p) => p !== "");
        if (parts.length === 0 || parts.length >= 4) {
            return found;
        }
        found = placesOf(text.slice(0, comma), beside.nation >= 0 ? beside.nation : nationNamed(parts[parts.length - 1]));
        for (const part of parts) {
            const country = nationNamed(part);
            const states = regionsOf(part, -1);
            found = found.map((l) => l.filter((p) => (country >= 0 && nationOf(p) === country) || states.some((r) => within(p, r))));
        }
    }
    found = found.map((l) => l.filter((p) => (beside.nation < 0 || nationOf(p) === beside.nation) && (beside.region < 0 || within(p, beside.region))));
    const c = beside.continent;
    if (c >= 0 && found.some((l) => l.some((p) => onContinent(p, c)))) {
        found = found.map((l) => l.filter((p) => onContinent(p, c)));
    }
    return found;
}

/** Adds to `out` what a text beside a location says of where it is, after the wider ones (places.rs `beside`). */
export function besideOf(text: string, meaning: Meaning, out: Beside): void {
    if (trim(text) === "") {
        return;
    }
    if (meaning === "continent") {
        out.continent = continentNamed(text, true);
        out.unread = out.unread || out.continent < 0;
        return;
    }
    const country = meaning === "region" ? -1 : nationNamed(text);
    if (country >= 0 && (out.nation < 0 || out.nation === country)) {
        out.nation = country;
        return;
    }
    const continent = continentNamed(text, false);
    if (continent >= 0) {
        out.continent = continent;
        return;
    }
    const d = data();
    const states = meaning === "country" ? [] : regionsOf(text, out.nation);
    let widest = -1;
    for (const s of states) {
        if (widest < 0 || d.regions[s].level < d.regions[widest].level) {
            widest = s;
        }
    }
    if (widest >= 0 && states.every((s) => within({ k: REGION, i: s }, widest))) {
        out.nation = out.nation < 0 ? d.regions[widest].nation : out.nation;
        out.region = widest;
    } else {
        out.unread = true;
    }
}

/** Whether every text names a country. */
export function allCountries(texts: string[]): boolean {
    return texts.length > 0 && Array.from(new Set(texts)).every((t) => nationNamed(t) >= 0);
}

function dwarfed(p: Place, places: Place[]): boolean {
    const d = data();
    return p.k === CITY && places.length > 0 && places[0].k === CITY && d.cities[p.i].pop * 20 < d.cities[places[0].i].pop;
}

/** Whether a place is one GeoNames gives. */
function ofGeoNames(p: Place): boolean {
    return p.k === POSTAL || (p.k === CITY && data().cities[p.i].smaller);
}

function near(p: Place, q: Place): boolean {
    const [a, b] = [pointOf(p), pointOf(q)];
    const [x, y] = [a[0] / 100 - b[0] / 100, a[1] / 100 - b[1] / 100];
    return nationOf(p) === nationOf(q) && Math.sqrt(x * x + y * y) < 1;
}

function levelOf(p: Place): string | null {
    const r = p.k === REGION ? data().regions[p.i] : null;
    return r ? r.nation + "/" + r.level : null;
}

function count(m: Map<any, number>, k: any): void {
    m.set(k, (m.get(k) || 0) + 1);
}

interface Votes {
    kinds: number[];
    nations: Map<number, number>[];
    levels: Map<string, number>;
}

function choose(v: Votes, found: Found, order: number[]): Answer {
    const none = { place: null, guessed: false };
    const several = { place: null, guessed: false, several: true };
    const kind = order.filter((k) => found[k].length > 0)[0];
    if (kind === undefined) {
        return none;
    }
    let places = found[kind];
    let guessed = order.some((k) => k !== kind && v.kinds[k] >= v.kinds[kind] && found[k].some((q) => !places.some((p) => near(p, q))));
    const by = Array.from(new Set(places.map(nationOf).filter((n) => n >= 0))).map((n) => [v.nations[kind].get(n) || 0, n]);
    by.sort((a, b) => b[0] - a[0] || b[1] - a[1]);
    const rivals = (of: Place[]) => of.slice(1).some((p) => !dwarfed(p, of));
    if (by.length > 1) {
        const [first, nation] = by[0];
        const second = by[1][0];
        if (first > second) {
            if (first < 3 || first <= second * 2) {
                guessed = guessed || rivals(places) || nationOf(places[0]) !== nation;
            }
            places = places.filter((p) => nationOf(p) === nation);
        } else if (kind === REGION) {
            return several;
        } else {
            guessed = guessed || rivals(places);
        }
    }
    if (kind === REGION && places.length > 1) {
        // the level most of the column's names are of, else the wider one
        let best = "";
        let most = [-1, 0];
        for (const p of places) {
            const l = levelOf(p) as string;
            const at = [v.levels.get(l) || 0, -data().regions[p.i].level];
            if (at[0] > most[0] || (at[0] === most[0] && at[1] >= most[1])) {
                most = at;
                best = l;
            }
        }
        places = places.filter((p) => levelOf(p) === best);
        if (places.length > 1) {
            return several;
        }
    }
    if (places.length === 0) {
        return none;
    }
    guessed = guessed || rivals(places);
    // GeoNames has a town for nearly every word: one that is not of the column's kind, or not of the
    // country most of its names are in, is to check (`Hillside` beside Lyon and Nice)
    if (ofGeoNames(places[0])) {
        const own = v.nations[kind].get(nationOf(places[0])) || 0;
        guessed = guessed || Array.from(v.nations[kind].values()).some((n) => n > own) || order.some((k) => v.kinds[k] > v.kinds[kind]);
    }
    return { place: places[0], guessed };
}

/** The place of each location of a column (null: a blank), with what stands beside each (places.rs `place_all`). */
export function placeAll(texts: string[], beside: Beside[], meaning: Meaning): (Answer | null)[] {
    const keys = texts.map((t, i) => (trim(t) === "" ? null : [beside[i].continent, beside[i].nation, beside[i].region, beside[i].unread, t].join("\u0001")));
    const read = new Map<string, { found: Found; by: Beside }>();
    keys.forEach((k, i) => {
        if (k === null || read.has(k)) {
            return;
        }
        let found: Found = [[], [], [], [], []];
        if (meaning === "continent") {
            const c = continentNamed(texts[i], true);
            found[CONTINENT] = c < 0 ? [] : [{ k: CONTINENT, i: c }];
        } else if (meaning !== "address" && meaning !== "latitude" && meaning !== "longitude") {
            found = candidates(texts[i], beside[i]);
            if (meaning === "postal" && found[POSTAL].length === 0) {
                const n = beside[i].nation;
                found[POSTAL] = postalsNamed(texts[i], true).map((i) => ({ k: POSTAL, i })).filter((p) => n < 0 || nationOf(p) === n);
            }
        }
        read.set(k, { found, by: beside[i] });
    });
    // how many locations each reading of the column explains
    const v: Votes = { kinds: [0, 0, 0, 0, 0], nations: [new Map(), new Map(), new Map(), new Map(), new Map()], levels: new Map() };
    read.forEach(({ found }) => {
        found.forEach((places, k) => {
            // (nor is a small town a reason to take a department for it: Mayenne, Vienne)
            const ofWider = k === CITY && found[COUNTRY].length + found[REGION].length > 0 && places.every(ofGeoNames);
            v.kinds[k] += places.length > 0 && !ofWider ? 1 : 0;
            // (nor one of GeoNames' beside a larger one's: Hamilton in Ohio, with Toronto)
            const larger = k === CITY && places.some((p) => !ofGeoNames(p));
            const nations = places.filter((p) => !dwarfed(p, places) && !(larger && ofGeoNames(p))).map(nationOf).filter((n) => n >= 0);
            new Set(nations).forEach((n) => count(v.nations[k], n));
            new Set(places.map(levelOf).filter((l) => l !== null)).forEach((l) => count(v.levels, l));
        });
    });
    // regions count as those of one country
    v.kinds[REGION] = Math.max(0, ...Array.from(v.nations[REGION].values()));
    const own: { [m: string]: number } = { country: COUNTRY, region: REGION, city: CITY, continent: CONTINENT, postal: POSTAL };
    const order = meaning in own ? [own[meaning]] : [COUNTRY, CITY, REGION, CONTINENT, POSTAL].sort((a, b) => v.kinds[b] - v.kinds[a]);
    const answers = new Map<string, Answer>();
    read.forEach(({ found, by }, k) => {
        const a = choose(v, found, order);
        const away = a.place !== null && a.place.k !== COUNTRY && by.continent >= 0 && !onContinent(a.place, by.continent);
        answers.set(k, { several: a.several, place: a.place, guessed: a.place !== null && (a.guessed || by.unread || away) });
    });
    return keys.map((k) => (k === null ? null : (answers.get(k) as Answer)));
}
