// A value that two columns of a visual share, whatever the case each writes it in (G420): used by the
// Sankey and the organization chart. BIcraft's renderer does it by the model's language
// (`join_spellings` in crates/render/src/chart_pack.rs).
"use strict";

/**
 * `rows` with a value that two columns share in one spelling: `NORD` among a Sankey's destinations is
 * the node `Nord` of its sources, a parent `NORD` the box `Nord` of an organization chart. `from`: the
 * cells that say the spelling, in the order they are read; `to`: those written so. Each column of a
 * model keeps its own spelling of what a relationship takes for one value; Power BI does not tell a
 * visual the model's language, so the case of letters is what is left aside here.
 */
export function joinSpellings(rows: any[][], from: number[], to: number[]): any[][] {
    const first = new Map<string, string>();
    for (const r of rows) {
        for (const c of from) {
            const t = r[c];
            if (typeof t === "string" && !first.has(t.toLowerCase())) {
                first.set(t.toLowerCase(), t);
            }
        }
    }
    return rows.map((r) => {
        let out = r;
        for (const c of to) {
            const t = r[c];
            const other = typeof t === "string" ? first.get(t.toLowerCase()) : undefined;
            if (other !== undefined && other !== t) {
                out = out === r ? r.slice() : out;
                out[c] = other;
            }
        }
        return out;
    });
}
