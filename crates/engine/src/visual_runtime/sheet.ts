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

/** A copy of the element of `like`, just made for a shape of the same name, with what differs in `s` written on it: thousands of marks have most attributes alike, and a copy costs less than writing them. */
function copied(like: Shape, s: Shape): any {
    const e = like.el.cloneNode(false);
    const [was, now] = [like.attrs, s.attrs];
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
    return e;
}

/** The last shape made of each fill, whose element no one else wrote on yet: what the next ones are copied from. */
type Alike = { [fill: string]: Shape };

/** The element of shape `s`, kept in `alike` for the next ones. */
function madeLike(s: Shape, alike: Alike): Element {
    const fill = String(s.attrs.fill);
    const e = made(s, alike[fill]);
    alike[fill] = s;
    return e;
}

/** The element of shape `s`; `like`: another one, whose element was just made. */
export function made(s: Shape, like?: Shape): Element {
    let e: any;
    if (like && like.name === s.name && typeof like.el.cloneNode === "function") {
        e = copied(like, s);
    } else {
        e = document.createElementNS(SVG, s.name);
        for (const k of Object.keys(s.attrs)) {
            e.setAttribute(k, String(s.attrs[k]));
        }
    }
    if (s.text !== null) {
        e.textContent = s.text;
    }
    const alike: Alike = {};
    for (const c of childrenOf(s)) {
        e.appendChild(madeLike(c, alike));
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

/** What a mark is of: its name for a screen reader. */
function nameOf(s: Shape): any {
    return s.attrs["aria-label"];
}

/** The place in `was` of each shape of `now` that is named as one of them, in their order (-1: none, or not a named mark); null when most are not found: what stands at the same place is then amended. */
function kept(was: Shape[], now: Shape[]): number[] | null {
    const at = new Map<any, number>();
    for (let i = was.length - 1; i >= 0; i--) {
        const n = nameOf(was[i]);
        if (n !== undefined) {
            at.set(n, i);
        }
    }
    let [from, found] = [0, 0];
    const out = now.map((s) => {
        const n = nameOf(s);
        const i = n === undefined ? undefined : at.get(n);
        if (i === undefined || i < from || was[i].name !== s.name || OWN.has(was[i].el)) {
            return -1;
        }
        from = i + 1;
        found++;
        return i;
    });
    return found * 2 > Math.min(was.length, now.length) ? out : null;
}

/** Makes the elements of `was` those of `now`, of which `places` are kept (`kept`): a filter takes marks out, or puts some back, and the others stand as they are. */
function follow(parent: any, was: Shape[], now: Shape[], places: number[], touched: Set<any>): void {
    let at = 0;
    const alike: Alike = {};
    now.forEach((b, i) => {
        let to = places[i];
        const old = was[at];
        if (to < 0 && nameOf(b) === undefined && old && nameOf(old) === undefined && old.name === b.name && !OWN.has(old.el)) {
            to = at;
        }
        if (to < 0) {
            parent.insertBefore(madeLike(b, alike), old ? old.el : null);
            return;
        }
        for (; at < to; at++) {
            parent.removeChild(was[at].el);
        }
        amend(was[at], b, touched);
        at++;
    });
    for (; at < was.length; at++) {
        parent.removeChild(was[at].el);
    }
}

function amendAll(parent: any, was: Shape[], now: Shape[], touched: Set<any>): void {
    const places = was.length !== now.length ? kept(was, now) : null;
    if (places !== null) {
        follow(parent, was, now, places, touched);
        return;
    }
    const alike: Alike = {};
    for (let i = was.length - 1; i >= now.length; i--) {
        parent.removeChild(was[i].el);
    }
    for (let i = 0; i < now.length; i++) {
        const [a, b] = [was[i], now[i]];
        if (!a) {
            parent.appendChild(madeLike(b, alike));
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
