// BIcraft's visual runtime (docs/community-visuals.md "Runtime"): telling an update that draws the
// same picture. Power BI updates a visual after a selection too (seen in Power BI Desktop
// 2.159.1231.0), with the same data, size, options and colours: its marks then only have to be
// shown selected or dimmed, not laid out and drawn again.
"use strict";

import { contrastOf } from "./contrast";
import { hostTheme } from "./paint";

/** Most values compared: past them an update always draws. */
const MAX_VALUES = 2000000;
const MAX_DEPTH = 16;

/**
 * Every value of `v` in order, onto `out`: false when there are too many or they are too deep. An
 * object of a class (a selection identity) stands for itself, so a new one is a change.
 */
function flatten(v: any, out: any[], depth: number): boolean {
    if (out.length > MAX_VALUES || depth > MAX_DEPTH) {
        return false;
    }
    if (v === null || typeof v !== "object") {
        if (typeof v !== "function") {
            out.push(v);
        }
        return true;
    }
    if (v instanceof Date) {
        out.push("date", v.getTime());
        return true;
    }
    if (Array.isArray(v)) {
        out.push("list", v.length);
        for (let i = 0; i < v.length; i++) {
            if (!flatten(v[i], out, depth + 1)) {
                return false;
            }
        }
        // the data view's value columns are a list that also names their grouping
        return flatten((v as any).source, out, depth + 1);
    }
    const proto = Object.getPrototypeOf(v);
    if (proto !== null && Object.getPrototypeOf(proto) !== null) {
        out.push(v);
        return true;
    }
    const keys = Object.keys(v);
    out.push("object", keys.length);
    for (const k of keys) {
        out.push(k);
        if (!flatten(v[k], out, depth + 1)) {
            return false;
        }
    }
    return true;
}

/** The last update a visual drew, to tell whether the next one would draw the same. */
export class Unchanged {
    private last: any[] | null = null;

    /** Whether `parts` (everything the drawing reads) hold the values of the call before; they are copied, so a host may reuse its objects. */
    public same(parts: any[]): boolean {
        const now: any[] = [];
        const before = this.last;
        this.last = flatten(parts, now, 0) ? now : null;
        if (before === null || this.last === null || before.length !== now.length) {
            return false;
        }
        for (let i = 0; i < now.length; i++) {
            if (!Object.is(now[i], before[i])) {
                return false;
            }
        }
        return true;
    }

    /**
     * Runs `draw` for an update that changes something the drawing reads (its data view, its
     * size, the host's colours, the day), else `shown`. A drawing that fails is not kept.
     */
    public update(options: any, host: any, draw: () => void, shown: () => void): void {
        const view = options && options.viewport ? options.viewport : {};
        const data = options && options.dataViews ? options.dataViews[0] : null;
        if (this.same([view.width, view.height, data, hostTheme(host), contrastOf(host), Math.floor(Date.now() / 86400000)])) {
            shown();
            return;
        }
        try {
            draw();
        } catch (e) {
            this.last = null;
            throw e;
        }
    }
}
