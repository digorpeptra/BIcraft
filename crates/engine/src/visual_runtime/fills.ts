// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the colours a conditional
// format sets row by row (the format pane's fx: a rule on a data view wildcard selector, the
// public API's ConstantOrRule). Power BI evaluates the rule for every category and gives each its
// colour in the first category's `objects`; read here as `{"object.property": ["#RRGGBB" | null,
// …]}`, the form BIcraft's engine writes (`data.row_colors`) and the golden tests take.
"use strict";

/** Most row-by-row colour properties read. */
export const MAX_FILLS = 16;

/** Colours by `object.property`, one `#RRGGBB` or null per row. */
export type Fills = { [key: string]: (string | null)[] };

function isHex(c: any): boolean {
    return typeof c === "string" && /^#[0-9A-Fa-f]{6}$/.test(c);
}

/** The golden tests' row colours: `{"object.property": ["#RRGGBB" | null, …]}`, at most `max` rows. */
export function fillsFromJson(f: any, max: number): Fills {
    const out: Fills = {};
    if (!f || typeof f !== "object" || Array.isArray(f)) {
        return out;
    }
    for (const k of Object.keys(f).slice(0, MAX_FILLS)) {
        if (Array.isArray(f[k])) {
            out[k] = f[k].slice(0, max).map((c: any) => (isHex(c) ? String(c).toUpperCase() : null));
        }
    }
    return out;
}

/** The colours a conditional format sets row by row: the first category's `objects`, one entry per row (`{object: {property: {solid: {color}}}}`), at most `max` rows. */
export function fillsOf(cats: any[], max: number): Fills {
    const out: Fills = {};
    const objs: any[] = cats.length > 0 && cats[0] && Array.isArray(cats[0].objects) ? cats[0].objects.slice(0, max) : [];
    for (let i = 0; i < objs.length; i++) {
        const row = objs[i];
        if (!row || typeof row !== "object") {
            continue;
        }
        for (const o of Object.keys(row).slice(0, 64)) {
            const props = row[o];
            if (!props || typeof props !== "object") {
                continue;
            }
            for (const p of Object.keys(props).slice(0, 64)) {
                const v = props[p];
                const c = v && typeof v === "object" && v.solid ? v.solid.color : null;
                const key = `${o}.${p}`;
                if (!isHex(c) || (!out[key] && Object.keys(out).length >= MAX_FILLS)) {
                    continue;
                }
                if (!out[key]) {
                    out[key] = objs.map(() => null);
                }
                out[key][i] = String(c).toUpperCase();
            }
        }
    }
    return out;
}

/** [`fillsOf`] of a data view's categories (none without a category: Power BI gives no row its own colour then). */
export function fillsOfView(dataView: any, max: number): Fills {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    return fillsOf(cat && Array.isArray(cat.categories) ? cat.categories : [], max);
}

/** Row `i`'s colour of property `key` (`object.property`) in `fills` when a conditional format set one, else null. */
export function rowColorIn(fills: any, key: string, i: number): string | null {
    const l = fills && typeof fills === "object" && !Array.isArray(fills) && Object.prototype.hasOwnProperty.call(fills, key) ? fills[key] : undefined;
    const c = Array.isArray(l) && i >= 0 && i < l.length ? l[i] : null;
    return isHex(c) ? String(c).toUpperCase() : null;
}
