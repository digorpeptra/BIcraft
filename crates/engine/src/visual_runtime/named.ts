// BIcraft's visual runtime: the colours an author gives by name to the series, groups or categories of
// a visual (`fills.named`, docs/formats/visual-identity.md "A colour for each name"): `North = #D9820B;
// South = #117568`. The TypeScript twin of crates/render/src/named.rs.
"use strict";

import { bare, keyOf } from "./icon_list";
import { setting } from "./marks";
import { Look } from "./style";

/** Most names read of one text. */
const MAX_NAMES = 1000;

/** The names and colours (`#RRGGBB`) of `text`, in order. A name ends at the last `=` that a colour follows, and the pair at the `;` or the end after it. */
export function pairs(text: string): [string, string][] {
    const out: [string, string][] = [];
    let rest = text;
    let from = 0;
    while (out.length < MAX_NAMES) {
        const at = rest.indexOf("=", from);
        if (at < 0) {
            break;
        }
        const m = /^\s*(#[0-9A-Fa-f]{6})\s*(?:;|$)/.exec(rest.slice(at + 1));
        if (!m) {
            from = at + 1;
            continue;
        }
        const name = rest.slice(0, at).trim();
        if (name !== "") {
            out.push([name, m[1].toUpperCase()]);
        }
        rest = rest.slice(at + 1 + m[0].length);
        from = 0;
    }
    return out;
}

/** The key of a name: as an icon's, a whole number without the marks between its thousands (a year written `2,017` is 2017). The twin of `named_key` in named.rs. */
function namedKey(name: string): string {
    const key = keyOf(name);
    return /^[0-9]{1,3}(?:[,. \u00a0\u202f\u2019'][0-9]{3})+$/.test(key) ? key.replace(/[^0-9]/g, "") : key;
}

/** The colour look `k` gives the value drawn as `label` by its name, `other` without one. */
export function namedInks(k: Look): (label: string, other: string) => string {
    const of = new Map<string, string>();
    for (const [name, color] of pairs(setting(k.id, "fills", "named", ""))) {
        const key = namedKey(name);
        if (!of.has(key)) {
            of.set(key, color);
        }
    }
    return (label, other) => (of.size > 0 && of.get(namedKey(bare(label)))) || other;
}
