// BIcraft's visual runtime (docs/dev/community-visuals.md "Updates that change the drawing"): a
// drawing is first made of light shapes, then put in the page. The next one is compared with it
// shape by shape, and only what differs is written: a filter, a new size or a setting keeps the
// elements that stand, where making thousands of them again is most of an update's time.
"use strict";

const SVG = "http://www.w3.org/2000/svg";

/** An element to come: what the drawing code sets of it, as on an element. */
export class Shape {
    public text: string | null = null;
    public readonly kids: Shape[] = [];
    /** An svg's gradients, patterns and shadows, before its marks. */
    public defs: Shape | null = null;
    /** Its element in the page, once shown. */
    public el: any = null;

    constructor(public readonly name: string, public readonly attrs: { [k: string]: any }) {}

    public setAttribute(k: string, v: any): void {
        this.attrs[k] = v;
    }

    public getAttribute(k: string): string | null {
        const v = this.attrs[k];
        return v === undefined ? null : String(v);
    }

    public removeAttribute(k: string): void {
        delete this.attrs[k];
    }

    public appendChild(s: Shape): void {
        this.kids.push(s);
    }
}

/** The elements with listeners of their own: the next drawing makes others. */
const OWN = new WeakSet<any>();

/** `el`, which is about to take listeners that hold for this drawing alone. */
export function ownElement(el: Element | null | undefined): Element | null {
    if (el) {
        OWN.add(el);
    }
    return el || null;
}

/** What stands before a shape's own children, then these. */
function childrenOf(s: Shape): Shape[] {
    return s.defs ? [s.defs].concat(s.kids) : s.kids;
}

/** The element of shape `s`. */
export function made(s: Shape): Element {
    const e: any = document.createElementNS(SVG, s.name);
    for (const k of Object.keys(s.attrs)) {
        e.setAttribute(k, String(s.attrs[k]));
    }
    if (s.text !== null) {
        e.textContent = s.text;
    }
    for (const c of childrenOf(s)) {
        e.appendChild(made(c));
    }
    s.el = e;
    return e;
}

/** Makes the element of `old` that of `s`. `touched`: those something else wrote on since, whose own attributes are read. */
function amend(old: Shape, s: Shape, touched: Set<any>): void {
    const e = old.el;
    s.el = e;
    const now = s.attrs;
    if (touched.has(e)) {
        for (const k of e.getAttributeNames()) {
            if (now[k] === undefined) {
                e.removeAttribute(k);
            }
        }
        for (const k in now) {
            const v = String(now[k]);
            if (e.getAttribute(k) !== v) {
                e.setAttribute(k, v);
            }
        }
    } else {
        const was = old.attrs;
        for (const k in now) {
            if (now[k] !== was[k]) {
                e.setAttribute(k, String(now[k]));
            }
        }
        for (const k in was) {
            if (now[k] === undefined) {
                e.removeAttribute(k);
            }
        }
    }
    if (s.text !== old.text) {
        e.textContent = s.text === null ? "" : s.text;
    }
    amendAll(e, old.kids, s.kids, touched);
}

function amendAll(parent: any, was: Shape[], now: Shape[], touched: Set<any>): void {
    for (let i = was.length - 1; i >= now.length; i--) {
        parent.removeChild(was[i].el);
    }
    for (let i = 0; i < now.length; i++) {
        const [a, b] = [was[i], now[i]];
        if (!a) {
            parent.appendChild(made(b));
        } else if (a.name !== b.name || OWN.has(a.el)) {
            parent.replaceChild(made(b), a.el);
        } else {
            amend(a, b, touched);
        }
    }
}

/** Whether the marks of `svg` enter one by one (./paint `lookSvg`). */
function enters(svg: Shape): boolean {
    return / bicraft-anim/.test(String(svg.attrs.class));
}

/** The drawings of the page so far: each has its own names. */
let sheets = 0;

/** The drawing of one visual in the page. */
export class Sheet {
    /** What its gradients are named after. */
    public readonly name = "s" + sheets++;
    private last: Shape | null = null;
    /** The elements something else wrote on since they were shown (a selection, a hover, a role). */
    private readonly touched = new Set<any>();
    private readonly watch: any;

    constructor(private readonly root: any) {
        const w: any = typeof window !== "undefined" ? window : null;
        const note = (l: any[]) => l.forEach((r) => this.touched.add(r.target));
        this.watch = w && typeof w.MutationObserver === "function" ? new w.MutationObserver(note) : null;
    }

    /** Puts `svg` in the root in the place of what it holds; its shapes then have their elements. */
    public show(svg: Shape): Element {
        const old = this.last;
        const at = old ? old.el : null;
        this.last = svg;
        // (without a way to know what else was written, every drawing is made anew)
        if (old === null || this.watch === null || this.root.firstChild !== at || at.nextSibling) {
            this.empty();
            this.root.appendChild(made(svg));
        } else {
            for (const r of this.watch.takeRecords()) {
                this.touched.add(r.target);
            }
            this.watch.disconnect();
            // what was laid over the marks: scroll bars, pictures
            for (let n = at.childNodes.length - old.kids.length - (old.defs ? 1 : 0); n > 0; n--) {
                at.removeChild(at.lastChild);
            }
            if (old.defs && svg.defs) {
                amend(old.defs, svg.defs, this.touched);
            } else if (old.defs) {
                at.removeChild(old.defs.el);
            } else if (svg.defs) {
                at.insertBefore(made(svg.defs), at.firstChild);
            }
            // marks that entered with the last data enter again with these: the same animation under its other name
            if (enters(svg) && enters(old) && !/ bicraft-again/.test(String(old.attrs.class))) {
                svg.attrs.class += " bicraft-again";
            }
            amend(old, svg, this.touched);
        }
        this.touched.clear();
        if (this.watch !== null) {
            this.watch.observe(svg.el, { attributes: true, subtree: true });
        }
        return svg.el;
    }

    /** Runs `draw`: one that fails leaves no drawing of the data before. */
    public guard(draw: () => void): void {
        try {
            draw();
        } catch (e) {
            this.none();
            throw e;
        }
    }

    private empty(): void {
        while (this.root.firstChild) {
            this.root.removeChild(this.root.firstChild);
        }
    }

    /** Takes the drawing away, for a message in its place. */
    public none(): void {
        this.last = null;
        this.empty();
    }
}
