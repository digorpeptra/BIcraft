// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): values written with the format
// strings of the data view's columns (`source.format`), for tooltips and labels. Our own code for
// the common custom number and date formats of Power BI's format strings (Microsoft Learn's
// "Custom format strings" page): digit placeholders `0` and `#`, `.`, `,` (grouping, or ÷1000
// before the decimal point, at the end of the digits or right after the last decimal), `%`, exponents `E+0`/`E-0`, sections `positive;negative;zero`,
// quoted and escaped literals, as the DAX `FORMAT` rules of crates/locale/src/vb.rs read them; the date and time format strings of DAX `FORMAT` (`dd/mm/yyyy`,
// `mmmm yyyy`, `hh:nn`, `AM/PM`, …) and the named formats General Number, Fixed, Standard,
// Percent, Short Date, Long Date, General Date… The separators and names of each language's culture (`cultureOf`).
"use strict";

import { Culture, cultureOf, word } from "./strings";

/** Most characters of a format string read. */
const MAX_FORMAT = 200;
/** Most decimals written. */
const MAX_DECIMALS = 30;

/** Writes `v` with `format` (a column's format string) in `locale`'s language. */
export function formatValue(v: any, format?: string | null, locale?: string | null): string {
    if (v === null || v === undefined || v === "") {
        return word(locale, "(Blank)");
    }
    const f = typeof format === "string" ? format.slice(0, MAX_FORMAT) : "";
    if (typeof v === "boolean") {
        return word(locale, v ? "True" : "False");
    }
    if (v instanceof Date) {
        return isFinite(v.getTime()) ? formatDate(v, f, locale) : "";
    }
    if (typeof v === "number") {
        return formatNumber(v, f, locale);
    }
    return String(v);
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

const NAMED_NUMBERS: { [name: string]: string } = {
    "fixed": "0.00",
    "f": "0.00",
    "standard": "#,0.00",
    "n": "#,0.00",
    "percent": "0.00%",
    "p": "0.00%",
    "scientific": "0.00E+00",
};
/** The names of a format written with at most 15 digits, as Power BI Desktop writes them (`G`) and as `FORMAT` does. */
const GENERAL = ["", "g", "general", "general number"];
/** Where the words of the `Yes/No` formats are in the culture's. */
const WORDED: { [name: string]: number } = { "yes/no": 0, "true/false": 2, "on/off": 4 };

/** Splits a format at its `;` section separators (not inside quotes or after `\`). */
export function sections(f: string): string[] {
    const out: string[] = [];
    let cur = "";
    let quoted = false;
    for (let i = 0; i < f.length; i++) {
        const c = f[i];
        if (c === "\\" && !quoted && i + 1 < f.length) {
            cur += c + f[i + 1];
            i++;
        } else if (c === "\"") {
            quoted = !quoted;
            cur += c;
        } else if (c === ";" && !quoted) {
            out.push(cur);
            cur = "";
        } else {
            cur += c;
        }
    }
    out.push(cur);
    return out;
}

/** Where the integer digits, the decimal point with its digits and the exponent go in a section. */
const INT = 0;
const FRAC = 1;
const EXP = 2;

/** A number section read (`Section` of crates/locale/src/vb.rs). */
interface Section {
    /** Literal texts, and INT, FRAC and EXP. */
    tokens: (string | number)[];
    /** The literals between two integer placeholders (`# ##0`), each with the placeholders to its right. */
    between: [string, number][];
    /** Those between the decimal point and a decimal placeholder, each with the decimal placeholders to its left. */
    within: [string, number][];
    minInt: number;
    minDec: number;
    maxDec: number;
    group: boolean;
    percent: boolean;
    /** Scaling commas: ÷1000 each. */
    scale: number;
    /** Exponent: its minimum digits and whether `+` is always written; null without one. */
    exp: { digits: number; plus: boolean; upper: boolean } | null;
}

function readSection(text: string): Section {
    const s = Array.from(text);
    const out: Section = { tokens: [], between: [], within: [], minInt: 0, minDec: 0, maxDec: 0, group: false, percent: false, scale: 0, exp: null };
    let lit = "";
    let places = 0;
    let [placed, inDec] = [false, false];
    const flush = () => {
        if (lit !== "") {
            out.tokens.push(lit);
            lit = "";
        }
    };
    for (let i = 0; i < s.length; i++) {
        const c = s[i];
        if ((c === "0" || c === "#") && !out.exp) {
            if (inDec) {
                if (lit !== "") {
                    out.within.push([lit, out.maxDec]);
                    lit = "";
                }
                out.maxDec++;
                out.minDec = c === "0" ? out.maxDec : out.minDec;
                continue;
            }
            if (!placed) {
                flush();
                out.tokens.push(INT);
                placed = true;
            } else if (lit !== "") {
                out.between.push([lit, places]);
                lit = "";
            }
            places++;
            out.group = out.group || out.scale > 0;
            out.scale = 0;
            out.minInt += c === "0" ? 1 : 0;
        } else if (c === "." && !inDec && !out.exp) {
            flush();
            if (!placed) {
                out.tokens.push(INT);
                placed = true;
            }
            out.tokens.push(FRAC);
            inDec = true;
        } else if (c === "," && placed && !inDec && !out.exp) {
            out.scale++;
        } else if (c === "," && inDec) {
            // commas after the decimal point neither group nor scale
        } else if ((c === "E" || c === "e") && placed && !out.exp) {
            // without a sign the letter is dropped
            if (s[i + 1] !== "+" && s[i + 1] !== "-") {
                continue;
            }
            let digits = 0;
            while (s[i + 2 + digits] === "0" || s[i + 2 + digits] === "#") {
                digits++;
            }
            flush();
            if (!inDec) {
                out.tokens.push(FRAC);
                inDec = true;
            }
            out.tokens.push(EXP);
            out.exp = { digits, plus: s[i + 1] === "+", upper: c === "E" };
            i += 1 + digits;
        } else if (c === "\"") {
            for (i++; i < s.length && s[i] !== "\""; i++) {
                lit += s[i];
            }
        } else if (c === "\\") {
            i++;
            lit += i < s.length ? s[i] : "";
        } else {
            out.percent = out.percent || c === "%";
            lit += c;
        }
    }
    flush();
    out.between = out.between.map(([l, before]) => [l, places - before] as [string, number]);
    return out;
}

/** What a number format writes around the digits of a number that is not negative: a currency, a unit, a percent sign; whether the number is multiplied by 100, and how many times it is divided by 1,000 (`Shape` of crates/locale/src/vb.rs). */
export interface Shape {
    before: string;
    after: string;
    percent: boolean;
    thousands: number;
}

/** The shape of format string `f`, its first section's; null for a date format, a general or a scientific one, one that writes something between the digits or no digit. */
export function shapeOf(f: string, locale?: string | null): Shape | null {
    const name = f.trim().toLowerCase();
    if (GENERAL.indexOf(name) >= 0 || name === "scientific") {
        return null;
    }
    if (name === "currency") {
        const [before, after] = cultureOf(locale).currency.positive;
        return { before, after, percent: false, thousands: 0 };
    }
    const whole = name === "percent" || name === "p" ? "0%" : mended(f.trim());
    if (isDateFormat(whole)) {
        return null;
    }
    const s = readSection(sections(scaleCommas(whole))[0]);
    const digits = s.tokens.findIndex((t) => typeof t === "number");
    if (s.exp !== null || s.between.length + s.within.length > 0 || digits < 0) {
        return null;
    }
    const text = (l: (string | number)[]) => l.filter((t) => typeof t === "string").join("");
    return { before: text(s.tokens.slice(0, digits)), after: text(s.tokens.slice(digits)), percent: s.percent, thousands: s.scale };
}

/** The first 15 digits of `|x|`, a finite number but 0, or fewer when the others are zeros, and how many of them stand before the decimal point (-1: a zero stands after it, before them). */
function digitsOf(x: number): [string, number] {
    // (the shortest text that reads as a number has at most 15 digits only when they are those)
    const s = String(Math.abs(x));
    if (s.length <= 16 && s.indexOf("e") < 0) {
        const dot = s.indexOf(".");
        if (dot < 0 && s.length <= 15) {
            return [s, s.length];
        }
        if (dot > 0 && s[0] !== "0") {
            return [s.slice(0, dot) + s.slice(dot + 1), dot];
        }
        if (dot === 1) {
            let from = 2;
            while (s[from] === "0") {
                from++;
            }
            return [s.slice(from), 2 - from];
        }
    }
    const [mant, exp] = Math.abs(x).toExponential(14).split("e");
    return [mant.replace(".", ""), Number(exp) + 1];
}

/** The decimal digits of `|x|` from its first 15 (1.005 is 1.00499… in binary), rounded half away from zero to `d` decimals: [integer without leading zeros, fraction]. The twin of crates/locale/src/number.rs `fixed_digits`. */
function fixedDigits(x: number, d: number): [string, string] {
    const places = Math.max(0, Math.min(MAX_DECIMALS, Math.floor(d)));
    if (x === 0 || !isFinite(x)) {
        return ["", "0".repeat(places)];
    }
    let [digits, point] = digitsOf(x);
    const keep = point + places;
    if (keep < 0) {
        return ["", "0".repeat(places)];
    }
    if (keep < digits.length) {
        const up = digits[keep] >= "5";
        digits = digits.slice(0, keep);
        if (up) {
            let i = keep - 1;
            while (i >= 0 && digits[i] === "9") {
                i--;
            }
            digits = (i < 0 ? "1" : digits.slice(0, i) + String(Number(digits[i]) + 1)) + "0".repeat(keep - 1 - i);
            point += i < 0 ? 1 : 0;
        }
    }
    digits = "0".repeat(Math.max(-point, 0)) + digits;
    point = Math.max(point, 0);
    digits += "0".repeat(Math.max(point + places - digits.length, 0));
    return [digits.slice(0, point), digits.slice(point, point + places)];
}

/** The decimal digits of `x ≥ 0` rounded half away from zero to `d` decimals: [integer, fraction]. */
export function roundDigits(x: number, d: number): [string, string] {
    const [int, frac] = fixedDigits(Math.max(x, 0), d);
    return [int || "0", frac];
}

function groupDigits(int: string, sep: string): string {
    let out = "";
    for (let i = 0; i < int.length; i++) {
        if (i > 0 && (int.length - i) % 3 === 0) {
            out += sep;
        }
        out += int[i];
    }
    return out;
}

/** The integer digits with their group separators and the literals of the format between them. */
function placeDigits(int: string, p: Section, c: Culture): string {
    if (p.between.length === 0) {
        return p.group ? groupDigits(int, c.group) : int;
    }
    const n = int.length;
    // literals further left than the first digit come first
    let out = p.between.map(([text, k]) => (k >= n ? text : "")).join("");
    for (let i = 0; i < n; i++) {
        const left = n - i;
        if (p.group && i > 0 && left % 3 === 0) {
            out += c.group;
        }
        out += p.between.map(([text, k]) => (k === left && k < n ? text : "")).join("") + int[i];
    }
    return out;
}

/** The decimals with the literals of the format between them. */
function placeDecimals(frac: string, p: Section): string {
    if (p.within.length === 0) {
        return frac;
    }
    const at = (test: (k: number) => boolean) => p.within.map(([text, k]) => (test(k) ? text : "")).join("");
    return Array.from(frac).map((d, i) => at((k) => k === i) + d).join("") + at((k) => k >= frac.length);
}

/** `x ≥ 0` as section `p` shows it: a percentage, scaled. */
function scaled(x: number, p: Section): number {
    let v = p.percent ? x * 100 : x;
    for (let i = 0; i < p.scale; i++) {
        v /= 1000;
    }
    return v;
}

/** Whether `x ≥ 0` shows as zero in section `p`. */
function showsZero(x: number, p: Section): boolean {
    return p.exp ? x === 0 : /^0*$/.test(fixedDigits(scaled(x, p), p.maxDec).join(""));
}

/** `x` in section `p`, with the sign of a negative one when `sign`. */
function writeIn(x: number, p: Section, sign: boolean, c: Culture): string {
    let v = scaled(Math.abs(x), p);
    let expText = "";
    if (p.exp) {
        const int = Math.max(p.minInt, 1);
        let e = 0;
        if (v !== 0) {
            e = Math.floor(Math.log10(v)) - (int - 1);
            // rounding may carry into another digit (9.995 is 10.0)
            if (fixedDigits(v / Math.pow(10, e), p.maxDec)[0].length > int) {
                e += 1;
            }
            v /= Math.pow(10, e);
        }
        expText = (p.exp.upper ? "E" : "e") + (e < 0 ? "-" : p.exp.plus ? "+" : "") + pad2(Math.abs(e), p.exp.digits);
    }
    let [int, frac] = fixedDigits(v, p.maxDec);
    while (frac.length > p.minDec && frac.endsWith("0")) {
        frac = frac.slice(0, -1);
    }
    while (int.length < p.minInt) {
        int = "0" + int;
    }
    const minus = sign && x < 0 && !/^0*$/.test(int + frac) ? "-" : "";
    const whole = placeDigits(int, p, c);
    return minus + p.tokens.map((t) => (t === INT ? whole : t === FRAC ? c.decimal + placeDecimals(frac, p) : t === EXP ? expText : t)).join("");
}

/** The general form: at most 15 digits, no grouping, an exponent from 1E+15 on and under 0.0001. */
function general(v: number, c: Culture): string {
    if (v === 0) {
        return "0";
    }
    const sign = v < 0 ? "-" : "";
    const [digits, point] = digitsOf(v);
    let last = digits.length;
    while (last > 1 && digits[last - 1] === "0") {
        last--;
    }
    const e = point - 1;
    if (e < -4 || e >= 15) {
        return sign + digits[0] + (last > 1 ? c.decimal + digits.slice(1, last) : "") + "E" + (e < 0 ? "-" : "+") + pad2(Math.abs(e), 2);
    }
    if (point <= 0) {
        return sign + "0" + c.decimal + "0".repeat(-point) + digits.slice(0, last);
    }
    return sign + digits.slice(0, point) + "0".repeat(Math.max(point - digits.length, 0)) + (last > point ? c.decimal + digits.slice(point, last) : "");
}

/** A section's text with the commas right after its last decimal placeholder moved before its decimal point. */
function scaleSection(sec: [string, boolean][]): string {
    const text = (r: [string, boolean][]) => r.map((x) => x[0]).join("");
    let d = -1;
    let l = -1;
    let sci = false;
    for (let i = 0; i < sec.length; i++) {
        const c = sec[i][0];
        if (!sec[i][1]) {
            continue;
        }
        if (c === "." && d < 0) {
            d = i;
        }
        if (c === "0" || c === "#") {
            l = i;
        }
        if (c === "E" || c === "e") {
            sci = true;
        }
    }
    let n = 0;
    while (l >= 0 && l + 1 + n < sec.length && sec[l + 1 + n][1] && sec[l + 1 + n][0] === ",") {
        n++;
    }
    if (d < 0 || l < 0 || sci || l < d || n === 0) {
        return text(sec);
    }
    return text(sec.slice(0, d)) + ",".repeat(n) + text(sec.slice(d, l + 1)) + text(sec.slice(l + 1 + n));
}

/**
 * Format string `f` with the commas right after a section's last decimal placeholder moved before its decimal point
 * (`$#,0.00,,"M"` → `$#,0,,.00"M"`): read as scaling commas, ÷1000 each, as before the point. Quoted and escaped text
 * and scientific sections stay as they are. The twin of crates/render/src/chart_pack/gauge.rs `scale_commas`;
 * [`formatNumber`] applies it, so every visual reads them alike.
 */
function scaleCommas(f: string): string {
    let sec: [string, boolean][] = [];
    let out = "";
    let quoted = false;
    let esc = false;
    for (const c of Array.from(f)) {
        if (esc || quoted) {
            quoted = quoted && c !== "\"";
            esc = false;
            sec.push([c, false]);
            continue;
        }
        if (c === "\"") {
            quoted = true;
        } else if (c === "\\") {
            esc = true;
        } else if (c === ";") {
            out += scaleSection(sec) + ";";
            sec = [];
            continue;
        }
        sec.push([c, c !== "\"" && c !== "\\"]);
    }
    return out + scaleSection(sec);
}

/** Format string `f` without what `FORMAT` refuses: a quote is closed, a last `\` left out, an exponent without digits is text, and what comes after the third section is left out. The twin of crates/render/src/fmt.rs `mended`. */
function mended(f: string): string {
    const s = Array.from(f);
    let [out, quoted, digit, parts] = ["", false, false, 1];
    for (let i = 0; i < s.length; i++) {
        const c = s[i];
        if (c === "\"") {
            quoted = !quoted;
        } else if (!quoted && c === "\\") {
            if (i + 1 < s.length) {
                out += c + s[i + 1];
            }
            i++;
            continue;
        } else if (!quoted && c === ";") {
            parts++;
            digit = false;
            if (parts > 3) {
                break;
            }
        } else if (!quoted && (c === "0" || c === "#" || c === ".")) {
            digit = true;
        } else if (!quoted && digit && (c === "E" || c === "e") && (s[i + 1] === "+" || s[i + 1] === "-") && s[i + 2] !== "0" && s[i + 2] !== "#") {
            out += "\\";
        }
        out += c;
    }
    return out + (quoted ? "\"" : "");
}

/** `s`, written under format `f`, without a decimal point no decimal follows: `FORMAT` gives `18.` for 18 under `#,0.###`, a visual shows `18`. The twin of crates/locale/src/cellformat.rs `without_bare_point`. */
function withoutBarePoint(s: string, f: string, c: Culture): string {
    const digit = (x: string | undefined) => x !== undefined && x >= "0" && x <= "9";
    for (let i = 1; i < s.length && f.indexOf(".#") >= 0; i++) {
        if (s[i] === c.decimal && digit(s[i - 1]) && !digit(s[i + 1])) {
            return s.slice(0, i) + s.slice(i + 1);
        }
    }
    return s;
}

/** The culture's currency format. */
function currency(v: number, c: Culture): string {
    const m = c.currency;
    const [int, frac] = fixedDigits(v, m.digits);
    const [before, after] = v < 0 && !/^0*$/.test(int + frac) ? m.negative : m.positive;
    return before + groupDigits(int || "0", c.group) + (frac !== "" ? m.decimal + frac : "") + after;
}

/** A number read as a date under a date or time format (`h:mm` of 0.5 is 12:00), null when it is none. */
function numberAsDate(v: number, f: string, c: Culture): string | null {
    const p = datePartsOfMs(Math.round((v - OLE_1970) * MS_PER_DAY));
    if (!p) {
        return null;
    }
    switch (f.toLowerCase()) {
        case "general date":
            return generalDate(p, c);
        case "long date":
            return vbDate(p, "dddddd", c);
        case "medium date":
            return datePattern(p, c.mediumDate, c);
        case "short date":
            return vbDate(p, "ddddd", c);
        case "long time":
            return vbDate(p, "ttttt", c);
        case "medium time":
            return datePattern(p, c.mediumTime, c);
        case "short time":
            return datePattern(p, "HH:mm", c);
        default:
            return vbDate(p, sections(f)[0], c);
    }
}

/** What a number format says, read once for every number written with it. */
interface Plan {
    /** The format, mended; the other parts are of one that writes digits. */
    f: string;
    kind: "general" | "currency" | "word" | "date" | "digits";
    /** The first of the two words of a format in words. */
    word: number;
    sections: Section[];
}

/** The plans of the formats met: a visual writes thousands of numbers with a few formats. */
const PLANS = new Map<string, Plan>();
const MAX_PLANS = 200;

function planOf(format: string): Plan {
    let p = PLANS.get(format);
    if (!p) {
        p = planned(format.trim());
        if (PLANS.size >= MAX_PLANS) {
            PLANS.clear();
        }
        PLANS.set(format, p);
    }
    return p;
}

function planned(format: string): Plan {
    const name = format.toLowerCase();
    const plan = (kind: Plan["kind"], f: string = format): Plan => ({ f, kind, word: 0, sections: [] });
    if (GENERAL.indexOf(name) >= 0) {
        return plan("general");
    }
    if (name === "currency") {
        return plan("currency");
    }
    if (Object.prototype.hasOwnProperty.call(WORDED, name)) {
        return Object.assign(plan("word"), { word: WORDED[name] });
    }
    const f = mended(Object.prototype.hasOwnProperty.call(NAMED_NUMBERS, name) ? NAMED_NUMBERS[name] : format);
    if (f === "") {
        return plan("general");
    }
    if (isDateFormat(f)) {
        return plan("date", f);
    }
    return Object.assign(plan("digits", f), { sections: sections(scaleCommas(f)).map(readSection) });
}

/** Writes a number with a custom or named number format. */
export function formatNumber(v: number, format: string, locale?: string | null): string {
    const c = cultureOf(locale);
    if (!isFinite(v)) {
        return isNaN(v) ? "NaN" : (v > 0 ? "∞" : "-∞");
    }
    const p = planOf(format);
    if (p.kind === "general") {
        return general(v, c);
    }
    if (p.kind === "currency") {
        return currency(v, c);
    }
    if (p.kind === "word") {
        return c.words[p.word + (v !== 0 ? 0 : 1)];
    }
    if (p.kind === "date") {
        const s = numberAsDate(v, p.f, c);
        return s !== null ? s : general(v, c);
    }
    const [pos, neg, zero] = p.sections;
    let s: string;
    if (neg === undefined) {
        s = writeIn(v, pos, true, c);
    } else {
        // (one that shows as zero takes the zero section, or the positive one unsigned)
        const own = v < 0 ? neg : pos;
        s = showsZero(Math.abs(v), own) ? writeIn(0, zero || pos, true, c) : writeIn(Math.abs(v), own, false, c);
    }
    return withoutBarePoint(s, p.f, c);
}


// ---------------------------------------------------------------------------------------------
// Dates: the twin of BIcraft's Rust date formatting (the DAX `FORMAT` date rules of
// crates/locale/src/vb.rs and the named formats of crates/render/src/fmt.rs `date_label`) for
// the culture of each language, so a visual's labels read the same in Power BI and in
// BIcraft's renderer; the engine's tests hold both equal on a corpus of formats.
// ---------------------------------------------------------------------------------------------

/** A date and time's fields on its own clock: month 1–12, weekday 0 = Sunday. */
export interface DateParts {
    y: number;
    M: number;
    d: number;
    w: number;
    H: number;
    m: number;
    s: number;
    /** The date is day 0 of the OLE calendar (1899-12-30): a time alone. */
    timeOnly: boolean;
}

/** Longest date format read, and most characters written. */
const MAX_DATE_FORMAT = 1024;
const MAX_DATE_OUT = 8192;
const MS_PER_DAY = 86400000;
/** 1970-01-01 as an OLE date serial. */
const OLE_1970 = 25569;

function pad2(n: number, w: number): string {
    let s = String(Math.abs(n));
    while (s.length < w) {
        s = "0" + s;
    }
    return n < 0 ? "-" + s : s;
}

function lowerAscii(s: string): string {
    return s.replace(/[A-Z]/g, (x) => x.toLowerCase());
}

/** Days since 1970-01-01 of a proleptic Gregorian date. */
function daysFromCivil(y: number, m: number, d: number): number {
    const yy = m <= 2 ? y - 1 : y;
    const era = Math.floor(yy / 400);
    const yoe = yy - era * 400;
    const mp = (m + 9) % 12;
    const doy = Math.floor((153 * mp + 2) / 5) + d - 1;
    const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
    return era * 146097 + doe - 719468;
}

/** The date of a day count from 1970-01-01: [year, month 1–12, day]. */
function civilFromDays(z: number): number[] {
    const zz = z + 719468;
    const era = Math.floor(zz / 146097);
    const doe = zz - era * 146097;
    const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36524) - Math.floor(doe / 146096)) / 365);
    const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
    const mp = Math.floor((5 * doy + 2) / 153);
    const d = doy - Math.floor((153 * mp + 2) / 5) + 1;
    const m = mp < 10 ? mp + 3 : mp - 9;
    return [yoe + era * 400 + (m <= 2 ? 1 : 0), m, d];
}

/** Sunday 0 … Saturday 6 of a day count from 1970-01-01 (a Thursday). */
function weekdayOf(z: number): number {
    return (((z + 4) % 7) + 7) % 7;
}

/** The fields of milliseconds since 1970-01-01 on the value's own clock, as an OLE serial reads (years 100–9999, rounded to the millisecond); null outside. */
export function datePartsOfMs(ms: number): DateParts | null {
    const x = ms / MS_PER_DAY + OLE_1970;
    if (!isFinite(x) || !(x >= -657435 && x < 2958466)) {
        return null;
    }
    const r = x * MS_PER_DAY;
    const total = r < 0 ? -Math.round(-r) : Math.round(r);
    const day = Math.floor(total / MS_PER_DAY);
    const rem = total - day * MS_PER_DAY;
    const z = day - OLE_1970;
    const ymd = civilFromDays(z);
    return {
        y: ymd[0],
        M: ymd[1],
        d: ymd[2],
        w: weekdayOf(z),
        H: Math.floor(rem / 3600000),
        m: Math.floor(rem / 60000) % 60,
        s: Math.floor(rem / 1000) % 60,
        timeOnly: Math.floor(x) === 0,
    };
}

/** A .NET custom pattern of the culture's own (`dddd d MMMM yyyy`, `h:mm:ss tt`). */
function datePattern(p: DateParts, pat: string, c: Culture): string {
    const ch = Array.from(pat);
    let out = "";
    let i = 0;
    while (i < ch.length) {
        const x = ch[i];
        let n = 1;
        while (i + n < ch.length && ch[i + n] === x) {
            n++;
        }
        const h12 = p.H % 12 === 0 ? 12 : p.H % 12;
        switch (x) {
            case "d":
                out += n <= 2 ? pad2(p.d, n) : n === 3 ? c.names.daysAbbr[p.w] : c.names.days[p.w];
                break;
            case "M":
                out += n <= 2 ? pad2(p.M, n) : n === 3 ? c.names.monthsAbbr[p.M - 1] : c.names.months[p.M - 1];
                break;
            case "y":
                out += n <= 2 ? pad2(((p.y % 100) + 100) % 100, n) : pad2(p.y, Math.min(n, 9));
                break;
            case "h":
                out += pad2(h12, Math.min(n, 2));
                break;
            case "H":
                out += pad2(p.H, Math.min(n, 2));
                break;
            case "m":
                out += pad2(p.m, Math.min(n, 2));
                break;
            case "s":
                out += pad2(p.s, Math.min(n, 2));
                break;
            case "t": {
                const t = p.H < 12 ? c.am : c.pm;
                out += n === 1 ? Array.from(t).slice(0, 1).join("") : t;
                break;
            }
            case "'":
            case "\"": {
                let j = i + 1;
                while (j < ch.length && ch[j] !== x) {
                    if (ch[j] === "\\") {
                        j++;
                        if (j < ch.length) {
                            out += ch[j];
                        }
                    } else {
                        out += ch[j];
                    }
                    j++;
                }
                i = j + 1;
                continue;
            }
            case "\\":
                if (i + 1 < ch.length) {
                    out += ch[i + 1];
                }
                i += 2;
                continue;
            case "%":
                i += 1;
                continue;
            case "/":
                out += c.dateSep.repeat(n);
                break;
            case ":":
                out += c.timeSep.repeat(n);
                break;
            default:
                for (let k = 0; k < n; k++) {
                    out += x;
                }
        }
        i += n;
    }
    return out;
}

/** Week of the year with weeks from `first` (0 = Sunday): week 1 holds 1 January (rule 0), is the first full week (1) or the first with four days (2). */
function weekOfYear(p: DateParts, first: number, rule: number): number {
    const day = daysFromCivil(p.y, p.M, p.d);
    const week1 = (y: number): number => {
        const jan1 = daysFromCivil(y, 1, 1);
        const back = (((weekdayOf(jan1) - first) % 7) + 7) % 7;
        if (rule === 1) {
            return back === 0 ? jan1 : jan1 + 7 - back;
        }
        if (rule === 2) {
            return back <= 3 ? jan1 - back : jan1 + 7 - back;
        }
        return jan1 - back;
    };
    let start = week1(p.y);
    if (day < start) {
        start = week1(p.y - 1);
    } else if (rule === 2 && day >= week1(p.y + 1)) {
        return 1;
    }
    return Math.floor((day - start) / 7) + 1;
}

/** `General Date` (`c`): the short date, the long time, or both. */
function generalDate(p: DateParts, c: Culture): string {
    if (p.timeOnly) {
        return datePattern(p, c.longTime, c);
    }
    const date = datePattern(p, c.shortDate, c);
    return p.H !== 0 || p.m !== 0 || p.s !== 0 ? date + " " + datePattern(p, c.longTime, c) : date;
}

/** A DAX `FORMAT` date/time format string (tokens in any case: `dd/mm/yyyy`, `hh:nn`, `mmm yy`, `AM/PM`); null for a broken one. */
function vbDate(p: DateParts, f: string, c: Culture): string | null {
    if (f.length > MAX_DATE_FORMAT) {
        return null;
    }
    const ch = Array.from(f);
    const lower = lowerAscii(f);
    const hasAmPm = lower.indexOf("am/pm") >= 0 || lower.indexOf("a/p") >= 0 || lower.indexOf("ampm") >= 0;
    const run = (i: number, x: string): number => {
        let n = 0;
        while (i + n < ch.length && lowerAscii(ch[i + n]) === x) {
            n++;
        }
        return n;
    };
    let out = "";
    let i = 0;
    // the last time token was an hour: an `m` right after it is minutes
    let afterHour = false;
    while (i < ch.length) {
        if (out.length > MAX_DATE_OUT) {
            return null;
        }
        const x = ch[i];
        switch (lowerAscii(x)) {
            case "\"": {
                const end = ch.indexOf("\"", i + 1);
                if (end < 0) {
                    return null;
                }
                out += ch.slice(i + 1, end).join("");
                i = end + 1;
                continue;
            }
            case "\\":
                if (i + 1 >= ch.length) {
                    return null;
                }
                out += ch[i + 1];
                i += 2;
                continue;
            case "c":
                out += generalDate(p, c);
                i += 1;
                continue;
            case "y": {
                const n = run(i, "y");
                out += n === 1 ? String(daysFromCivil(p.y, p.M, p.d) - daysFromCivil(p.y, 1, 1) + 1) : n <= 3 ? pad2(((p.y % 100) + 100) % 100, 2) : pad2(p.y, 4);
                i += n >= 4 ? 4 : n;
                afterHour = false;
                continue;
            }
            case "d": {
                const n = Math.min(run(i, "d"), 6);
                out += n === 1 ? String(p.d) : n === 2 ? pad2(p.d, 2) : n === 3 ? c.tokens.daysAbbr[p.w] : n === 4 ? c.tokens.days[p.w] : datePattern(p, n === 5 ? c.shortDate : c.longDate, c);
                i += n;
                afterHour = false;
                continue;
            }
            case "m": {
                const n = Math.min(run(i, "m"), 4);
                // minutes after an hour token (or before seconds), months otherwise
                let nextIsS = false;
                for (let k = i + n; k < ch.length; k++) {
                    if (/[A-Za-z]/.test(ch[k])) {
                        nextIsS = ch[k] === "s" || ch[k] === "S";
                        break;
                    }
                }
                if ((afterHour || nextIsS) && n <= 2) {
                    out += n === 1 ? String(p.m) : pad2(p.m, 2);
                } else {
                    out += n === 1 ? String(p.M) : n === 2 ? pad2(p.M, 2) : n === 3 ? c.tokens.monthsAbbr[p.M - 1] : c.tokens.months[p.M - 1];
                }
                i += n;
                afterHour = false;
                continue;
            }
            case "n": {
                const n = Math.min(run(i, "n"), 2);
                out += n === 1 ? String(p.m) : pad2(p.m, 2);
                i += n;
                afterHour = false;
                continue;
            }
            case "h": {
                const n = Math.min(run(i, "h"), 2);
                const h = hasAmPm ? (p.H % 12 === 0 ? 12 : p.H % 12) : p.H;
                out += n === 1 ? String(h) : pad2(h, 2);
                i += n;
                afterHour = true;
                continue;
            }
            case "s": {
                const n = Math.min(run(i, "s"), 2);
                out += n === 1 ? String(p.s) : pad2(p.s, 2);
                i += n;
                afterHour = false;
                continue;
            }
            case "t":
                if (run(i, "t") >= 5) {
                    out += datePattern(p, c.longTime, c);
                    i += 5;
                    continue;
                }
                out += x;
                break;
            case "q":
                out += String(Math.floor((p.M - 1) / 3) + 1);
                i += 1;
                continue;
            case "w":
                if (run(i, "w") >= 2) {
                    out += String(weekOfYear(p, c.firstDay, c.firstWeek));
                    i += 2;
                } else {
                    out += String((((p.w - c.firstDay) % 7) + 7) % 7 + 1);
                    i += 1;
                }
                continue;
            case "a": {
                const pm = p.H >= 12;
                const rest5 = ch.slice(i, i + 5).join("");
                if (lowerAscii(rest5) === "am/pm") {
                    // lower case only for a PM time of a value with a date part, as the engine writes it
                    const lc = rest5[0] === "a" && pm && !p.timeOnly;
                    out += pm ? (lc ? "pm" : "PM") : "AM";
                    i += 5;
                    continue;
                }
                if (lowerAscii(ch.slice(i, i + 4).join("")) === "ampm") {
                    out += pm ? c.pm : c.am;
                    i += 4;
                    continue;
                }
                const rest3 = ch.slice(i, i + 3).join("");
                if (lowerAscii(rest3) === "a/p") {
                    const upper = rest3[0] === "A";
                    out += pm ? (upper ? "P" : "p") : (upper ? "A" : "a");
                    i += 3;
                    continue;
                }
                out += x;
                break;
            }
            case "/":
                out += c.dateSep;
                break;
            case ":":
                out += c.timeSep;
                break;
            default:
                out += x;
        }
        i += 1;
    }
    return out;
}

/** Whether a format string is a date/time one: date or time tokens outside quotes and escapes and no digit placeholders, or one before any digit placeholder or decimal point of its first section (`M 0` of 5 is `1 0`). */
export function isDateFormat(f: string): boolean {
    const ch = Array.from(lowerAscii(f));
    const at = (i: number, w: string) => ch.slice(i, i + w.length).join("") === w;
    let [quoted, date, digits] = [false, false, false];
    // in the first section: a digit placeholder or decimal point seen, a date token before one
    let [first, numeric, leading] = [true, false, false];
    for (let i = 0; i < ch.length; i++) {
        const x = ch[i];
        if (x === "\"") {
            quoted = !quoted;
        } else if (quoted) {
            continue;
        } else if (x === "\\") {
            i++;
        } else if (x === ";") {
            first = false;
        } else if (at(i, "am/pm") || at(i, "a/p") || at(i, "ampm")) {
            date = true;
            leading = leading || (first && !numeric);
        } else if ("dmyhnsqwct".indexOf(x) >= 0) {
            date = true;
            // (a lone `t` is text, `ttttt` the long time)
            leading = leading || (first && !numeric && (x !== "t" || at(i, "ttttt")));
        } else if (x === "0" || x === "#" || x === ".") {
            digits = digits || x !== ".";
            numeric = numeric || first;
        }
    }
    return digits ? leading : date;
}

/** A named date format as Power BI's visuals draw it (`General Date` with its time, midnight included; Desktop's `d`, `D`, `G`, `T`, `t`); undefined for another format. */
function namedDate(f: string, c: Culture, p: DateParts): string | null | undefined {
    const letters: { [k: string]: string } = { d: "Short Date", D: "Long Date", G: "General Date", T: "Long Time", t: "Short Time" };
    const name = Object.prototype.hasOwnProperty.call(letters, f) ? letters[f] : f;
    switch (lowerAscii(name)) {
        case "general date":
            return vbDate(p, "ddddd ttttt", c);
        case "long date":
            return vbDate(p, "dddddd", c);
        case "medium date":
            return datePattern(p, c.mediumDate, c);
        case "short date":
            return vbDate(p, "ddddd", c);
        case "long time":
            return vbDate(p, "ttttt", c);
        case "medium time":
            return datePattern(p, c.mediumTime, c);
        case "short time":
            return datePattern(p, "HH:mm", c);
        default:
            return undefined;
    }
}

/** A date written with a column's format string in `locale`'s language; null when the format is empty or not a date one (the caller keeps its own text). */
export function formatDateParts(p: DateParts, format: string, locale?: string | null): string | null {
    const f = typeof format === "string" ? format.trim() : "";
    if (f === "") {
        return null;
    }
    const c = cultureOf(locale);
    const named = namedDate(f, c, p);
    if (typeof named === "string") {
        return named;
    }
    return isDateFormat(f) ? vbDate(p, f, c) : null;
}

/** A label of milliseconds since 1970-01-01 (the value's own clock) with a column's format string, as BIcraft's renderer writes it (`bicraft_render::fmt::date_label`); null: keep the layout's own text. */
export function dateLabel(ms: number, format: string, locale?: string | null): string | null {
    const p = datePartsOfMs(ms);
    return p ? formatDateParts(p, format, locale) : null;
}

/** Writes a date (read on its own clock) with a date format string; without one, or with another kind of format, `yyyy-MM-dd` and the time when it is set. */
export function formatDate(d: Date, format: string, locale?: string | null): string {
    const p: DateParts = {
        y: d.getFullYear(),
        M: d.getMonth() + 1,
        d: d.getDate(),
        w: d.getDay(),
        H: d.getHours(),
        m: d.getMinutes(),
        s: d.getSeconds(),
        timeOnly: d.getFullYear() === 1899 && d.getMonth() === 11 && d.getDate() === 30,
    };
    const text = p.y >= 100 && p.y <= 9999 ? formatDateParts(p, format, locale) : null;
    if (text !== null) {
        return text;
    }
    const date = `${pad2(p.y, 4)}-${pad2(p.M, 2)}-${pad2(p.d, 2)}`;
    return p.H !== 0 || p.m !== 0 || p.s !== 0 ? `${date} ${pad2(p.H, 2)}:${pad2(p.m, 2)}:${pad2(p.s, 2)}` : date;
}

/** `v` written with format string `f`; null without one, for a date's or for one that writes nothing. The twin of `number_text` in crates/render/src/bvis.rs. */
export function numberText(v: number, f: string, lang: string): string | null {
    if (f.trim() === "" || isDateFormat(f)) {
        return null;
    }
    const s = formatNumber(v, f, lang);
    return s !== "" ? s : null;
}

/** The label of tick `v` of an axis of numbers that are names (a year, a rank), as their format `f` writes it: "" for a part of a whole number the format does not write (2017.5 in `0`), null without a format. The twin of `tick_as` in crates/render/src/chart_pack.rs. */
export function tickText(v: number, f: string, lang: string): string | null {
    const s = numberText(v, f, lang);
    // (half away from zero, as the renderer rounds)
    const whole = v < 0 ? -Math.round(-v) : Math.round(v);
    return s !== null && Math.abs(v - whole) >= 1e-9 && numberText(whole, f, lang) === s ? "" : s;
}
