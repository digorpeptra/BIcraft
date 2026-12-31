// BIcraft's visual runtime (docs/formats/visual-identity.md "Around the drawing"): the ground, the
// rule and the title of its own a visual has in an identity, in an svg under the visual's root,
// which then takes the room that is left. Without them the page holds what it held. BIcraft's
// renderer draws the same (crates/render/src/identity.rs `within`).
"use strict";

import { frameOf } from "./identity";
import { decorate, lookSvg } from "./paint";
import { word } from "./strings";
import { Look } from "./style";
import { insideOf } from "./zones";

const SVG = "http://www.w3.org/2000/svg";
/** Most measures and categories an automatic title names. */
const MEASURES = 3;
const CATEGORIES = 2;

/** The automatic title of a data view: its measures by its categories. */
export function autoTitle(dataView: any, locale: string): string {
    const columns: any[] = dataView && dataView.metadata && Array.isArray(dataView.metadata.columns) ? dataView.metadata.columns : [];
    const names = (measure: boolean, most: number) => {
        const out: string[] = [];
        for (const c of columns) {
            const name = c && typeof c.displayName === "string" ? c.displayName : "";
            if (name !== "" && !!c.isMeasure === measure && !(c.roles && c.roles.tooltips) && out.indexOf(name) < 0) {
                out.push(name);
            }
        }
        return out.slice(0, most);
    };
    const and = (l: string[]) => l.reduce((a, b) => (a === "" ? b : word(locale, "{0} and {1}", a, b)), "");
    const measures = names(true, MEASURES);
    const categories = names(false, measures.length > 0 ? CATEGORIES : MEASURES);
    if (measures.length === 0) {
        return categories.join(", ");
    }
    return categories.length === 0 ? and(measures) : word(locale, "{0} by {1}", and(measures), and(categories));
}

export class Framed {
    private readonly parent: HTMLElement;
    private readonly root: HTMLElement;
    private svg: Element | null = null;

    constructor(parent: HTMLElement, root: HTMLElement) {
        this.parent = parent;
        this.root = root;
    }

    /** Takes the frame away: the root has the whole visual. */
    public none(): void {
        if (this.svg) {
            this.parent.removeChild(this.svg);
            this.svg = null;
            for (const k of ["position", "left", "top", "width", "height"]) {
                this.root.style.removeProperty(k);
            }
        }
    }

    /** Draws what look `k` has around a visual `w` by `h`; the size left to its drawing, or, for one with a zone set (./zones), the whole and the `area` left in it, read from left to right. */
    public fit(k: Look, title: string, w: number, h: number, rtl: boolean): { w: number; h: number; area?: number[] } {
        this.none();
        const f = k.id || k.zones ? frameOf(k, title, w, h, rtl) : null;
        if (!f) {
            return { w, h };
        }
        const svg = document.createElementNS(SVG, "svg");
        svg.setAttribute("width", String(w));
        svg.setAttribute("height", String(h));
        svg.setAttribute("style", "position: absolute; left: 0; top: 0; pointer-events: none");
        lookSvg(svg, false, rtl);
        for (const p of f.prims) {
            const text = p.t === "text";
            const e = document.createElementNS(SVG, p.t);
            const attrs: { [k: string]: any } = text
                ? { x: p.x, y: p.y, fill: p.fill, "font-size": p.size, "text-anchor": p.anchor, "dominant-baseline": "central" }
                : { x: p.x, y: p.y, width: p.w, height: p.h, fill: p.fill, "fill-opacity": p.opacity };
            for (const a of Object.keys(attrs)) {
                e.setAttribute(a, String(attrs[a]));
            }
            if (text) {
                e.textContent = p.text;
            }
            svg.appendChild(decorate(svg, p, e) as Element);
        }
        this.parent.insertBefore(svg, f.over ? this.root.nextSibling : this.root);
        this.svg = svg;
        if (insideOf(k)) {
            // (placed too, or the ground would be painted over the drawing)
            this.root.style.setProperty("position", "relative");
            return { w, h, area: [rtl ? w - f.x - f.w : f.x, f.y, f.w, f.h] };
        }
        const place: { [k: string]: string } = { position: "absolute", left: `${f.x}px`, top: `${f.y}px`, width: `${f.w}px`, height: `${f.h}px` };
        for (const a of Object.keys(place)) {
            this.root.style.setProperty(a, place[a]);
        }
        return { w: f.w, h: f.h };
    }
}
