// BIcraft's chart pack (docs/formats/chart-pack.md): the sine and the cosine the gauge and the ring
// turn with, the same arithmetic as the renderer's (crates/render/src/chart_pack/gauge.rs
// `sin_cos`), so that both drawers agree to the last bit.
"use strict";

/** sin and cos of `t` in [0, π] by their series. */
export function sinCos(t: number): number[] {
    let x = t;
    let flip = false;
    if (x > Math.PI / 2) {
        x = Math.PI - x;
        flip = true;
    }
    const x2 = x * x;
    const s = x * (1 - (x2 / 6) * (1 - (x2 / 20) * (1 - (x2 / 42) * (1 - (x2 / 72) * (1 - (x2 / 110) * (1 - (x2 / 156) * (1 - x2 / 210)))))));
    const c = 1 - (x2 / 2) * (1 - (x2 / 12) * (1 - (x2 / 30) * (1 - (x2 / 56) * (1 - (x2 / 90) * (1 - (x2 / 132) * (1 - x2 / 182))))));
    return [s, flip ? -c : c];
}
