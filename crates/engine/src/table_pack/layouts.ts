// BIcraft's table pack (docs/formats/table-pack.md): every layout in one module, for the golden
// tests (crates/engine/tests/report/table_pack_tests.rs), which run it under Node.
"use strict";

import { layoutCard } from "./card";
import { layoutMatrix } from "./matrix";
import { Drawn, turnTable } from "./parts";
import { layoutSlicer } from "./slicer";
import { said } from "./kit";
import { MAX_ROWS } from "./runtime/cuts";

/** The layout of a visual of the pack by its kind, in its reading direction. */
export function layout(kind: string, input: any, w: number, h: number): Drawn {
    switch (kind) {
        case "card":
            return turnTable(input, said(input, h, MAX_ROWS, (room) => layoutCard(input, w, room)), w);
        case "slicer":
            return turnTable(input, said(input, h, MAX_ROWS, (room) => layoutSlicer(input, w, room), true), w);
        case "matrix":
            return turnTable(input, said(input, h, MAX_ROWS, (room) => layoutMatrix(input, w, room)), w);
        default:
            return { prims: [], hits: [], scroll: [] };
    }
}
