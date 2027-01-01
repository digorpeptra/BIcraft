// A value that two columns of a visual share, whatever the case each writes it in (G420): used by the
// Sankey and the organization chart. BIcraft's renderer does it by the model's language
// (`join_spellings` in crates/render/src/chart_pack.rs).
"use strict";

import { spellingKey } from "./kit";

/**
 * `rows` with a value that two columns share in one spelling: `NORD` among a Sankey's destinations is
 * the node `Nord` of its sources, a parent `NORD` the box `Nord` of an organization chart. `from`: the
 * cells that say the spelling, in the order they are read; `to`: those written so. Each column of a
 * model keeps its own spelling of what a relationship takes for one value, by the model's language
 * `lang` (`modelLanguage`); where it is not known, the case of letters is what is left aside.
 */
export function joinSpellings(rows: any[][], from: number[], to: number[], lang: string): any[][] {
    const keyOf = (t: string) => (lang === "" ? t.toLowerCase() : spellingKey(t, lang));
    const first = new Map<string, string>();
    for (const r of rows) {
        for (const c of from) {
            const t = r[c];
            if (typeof t === "string" && !first.has(keyOf(t))) {
                first.set(keyOf(t), t);
            }
        }
    }
    return rows.map((r) => {
        let out = r;
        for (const c of to) {
            const t = r[c];
            const other = typeof t === "string" ? first.get(keyOf(t)) : undefined;
            if (other !== undefined && other !== t) {
                out = out === r ? r.slice() : out;
                out[c] = other;
            }
        }
        return out;
    });
}
