// BIcraft's chart pack (docs/formats/chart-pack.md): every layout in one module, for the golden
// tests (crates/engine/tests/report/chart_pack_tests.rs), which run it under Node.
"use strict";

import { Out, turn } from "./kit";
import { layoutCalendar } from "./calendar";
import { layoutLineArea } from "./linearea";
import { layoutMekko } from "./mekko";
import { layoutOrg } from "./org";
import { turnTable } from "./parts";
import { layoutSankey } from "./sankey";
import { layoutScatter } from "./scatter";
import { layoutVenn } from "./venn";
import { layoutWaterfall } from "./waterfall";
import { layoutGauge } from "./gauge";

export { layoutCalendar, layoutGauge, layoutLineArea, layoutMekko, layoutOrg, layoutSankey, layoutScatter, layoutVenn, layoutWaterfall };

export { inkOf } from "./runtime/contrast";

/** The layout of a visual of the pack by its kind (org, venn, mekko, calendar, sankey, scatter, linearea), in its reading direction as base.ts draws it. */
export function layout(kind: string, input: any, w: number, h: number): Out {
    // a tree larger than the visual has scroll bars, which turn with it
    return kind === "org" ? turnTable(input, layoutOrg(input, w, h), w) : turn(input, laidOut(kind, input, w, h), w);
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
        default:
            return { prims: [], hits: [] };
    }
}
