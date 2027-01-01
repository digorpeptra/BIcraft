// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the words its visuals show and
// the marks and names of the culture they follow, chosen from the host's locale (`host.locale`, a
// BCP 47 tag such as "fr-FR"). A phrase is asked for by its English text; its translations are in
// the catalogue `./catalog`, which BIcraft writes from the one its own renderer reads
// (crates/render/src/visual_words/): one table by language, English for what a table lacks.
"use strict";

import { CULTURES, WORDS } from "./catalog";

/** Month and weekday names (Sunday first). */
export interface Names {
    months: string[];
    monthsAbbr: string[];
    days: string[];
    daysAbbr: string[];
}

/** How a language writes numbers and dates (BIcraft's own culture data, crates/locale). */
export interface Culture {
    /** Digit group and decimal separators, and what follows a percentage's number. */
    group: string;
    decimal: string;
    percent: string;
    /** 2: a whole part of four digits is not grouped in a label (es). */
    minGrouping: number;
    /** What follows a number in thousands, millions, billions and trillions. */
    units: string[];
    /** The names in the culture's own patterns, and those a format string's `mmm` and `dddd` write. */
    names: Names;
    tokens: Names;
    /** The months' and weekdays' short names in headings and ticks. */
    shortMonths: string[];
    shortDays: string[];
    /** A month and its year (`{m}`, `{y}`), a month and its day (`{m}`, `{d}`). */
    monthYear: string;
    monthDay: string;
    am: string;
    pm: string;
    dateSep: string;
    timeSep: string;
    shortDate: string;
    longDate: string;
    longTime: string;
    mediumDate: string;
    mediumTime: string;
    /** First day of the week (0 = Sunday) and week-1 rule of `w` and `ww`. */
    firstDay: number;
    firstWeek: number;
}

/**
 * The catalogue's language of a locale tag (`fr-CA` is `fr`, `zh-CN` is `zh`), `en` for one it
 * does not have, Chinese in traditional characters included. The twin of `lang_of` in
 * crates/render/src/visual_words.rs.
 */
export function langOf(locale: string | undefined | null): string {
    if (locale !== asked || asked === undefined) {
        asked = locale;
        answered = langIn(locale);
    }
    return answered;
}

/** The locale asked about last, and its language: a drawing asks for each of its texts. */
let asked: string | undefined | null = undefined;
let answered = "en";

function langIn(locale: string | undefined | null): string {
    const parts = (typeof locale === "string" ? locale : "").trim().toLowerCase().split(/[-_]/);
    if (parts[0] === "zh" && parts.some((p) => p === "hant" || p === "tw" || p === "hk" || p === "mo")) {
        return "en";
    }
    return Object.prototype.hasOwnProperty.call(CULTURES, parts[0]) ? parts[0] : "en";
}

/** The culture of a locale tag's language. */
export function cultureOf(locale: string | undefined | null): Culture {
    return CULTURES[langOf(locale)];
}

/** The phrase `key` (its English text, and after a `|` its context) in the locale's language, `{0}`, `{1}`… replaced by `args`. */
export function word(locale: string | undefined | null, key: string, ...args: (string | number)[]): string {
    const table = WORDS[langOf(locale)];
    const text = table && Object.prototype.hasOwnProperty.call(table, key) ? table[key] : key.split("|")[0];
    return text.replace(/\{(\d)\}/g, (m: string, d: string) => {
        const i = Number(d);
        return i < args.length ? String(args[i]) : m;
    });
}

/** Names joined as a sentence: "A", "A and B", "A, B and C". */
export function joinNames(locale: string | undefined | null, names: string[]): string {
    if (names.length <= 1) {
        return names.join("");
    }
    const first = names.slice(0, -1).reduce((a, b) => word(locale, "{0}, {1}", a, b));
    return word(locale, "{0} and {1}", first, names[names.length - 1]);
}
