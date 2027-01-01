// BIcraft's chart pack (docs/formats/chart-pack.md): every layout in one module, for the golden
// tests (crates/engine/tests/report/chart_pack_tests.rs), which run it under Node.
"use strict";

import { Out, said, turn } from "./kit";
import { layoutCalendar } from "./calendar";
import { layoutLineArea } from "./linearea";
import { layoutMap } from "./map";
import { layoutMekko } from "./mekko";
import { layoutOrg } from "./org";
import { turnTable } from "./parts";
import { layoutRing } from "./ring";
import { layoutSankey } from "./sankey";
import { MAX_POINTS, layoutScatter } from "./scatter";
import { layoutVenn } from "./venn";
import { layoutWaterfall } from "./waterfall";
import { MAX_ROWS } from "./runtime/cuts";
import { layoutGauge } from "./gauge";
import { turnGrid } from "./multiples";

export { layoutCalendar, layoutGauge, layoutLineArea, layoutMap, layoutMekko, layoutOrg, layoutRing, layoutSankey, layoutScatter, layoutVenn, layoutWaterfall };

export { inkOf } from "./runtime/contrast";

/** The layout of a visual of the pack by its kind (org, venn, mekko, calendar, sankey, scatter, linearea), in its reading direction as base.ts draws it. */
export function layout(kind: string, input: any, w: number, h: number): Out {
    // a tree larger than the visual has scroll bars, which turn with it
    if (kind === "org") {
        return turnTable(input, said(input, w, h, MAX_ROWS, (i, bw, bh) => layoutOrg(i, bw, bh)), w);
    }
    // small multiples too
    if (kind === "gauge" || kind === "ring") {
        return turnGrid(input, said(input, w, h, MAX_ROWS, (i, bw, bh) => (kind === "ring" ? layoutRing(i, bw, bh) : layoutGauge(i, bw, bh))), w);
    }
    const max = kind === "scatter" ? MAX_POINTS : MAX_ROWS;
    return turn(input, said(input, w, h, max, (i, bw, bh) => laidOut(kind, i, bw, bh)), w);
}

function laidOut(kind: string, input: any, w: number, h: number): Out {
    switch (kind) {
        case "org":
            return layoutOrg(input, w, h);
        case "venn":
            return layoutVenn(input, w, h);
        case "mekko":
            return layoutMekko(input, w, h);
        case "calendar":
            return layoutCalendar(input, w, h);
        case "sankey":
            return layoutSankey(input, w, h);
        case "scatter":
            return layoutScatter(input, w, h);
        case "linearea":
            return layoutLineArea(input, w, h);
        case "waterfall":
            return layoutWaterfall(input, w, h);
        case "gauge":
            return layoutGauge(input, w, h);
        case "map":
            return layoutMap(input, w, h);
        case "ring":
            return layoutRing(input, w, h);
        default:
            return { prims: [], hits: [] };
    }
}
