// BIcraft's table pack (docs/formats/table-pack.md): what the `IVisual` classes of the card, the
// list slicer and the matrix share. A visual reads its data view into its layout's input, draws
// the layout's primitives as SVG as the chart pack does, wires its data points to BIcraft's
// visual runtime, and scrolls: the layout draws from the first item the reader scrolled to, so
// what does not fit is never drawn. The wheel, the bar (dragged, clicked, by keyboard), Page Up
// and Page Down, and an arrow past the last item in view scroll.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import VisualUpdateOptions = powerbi.extensibility.visual.VisualUpdateOptions;
import { Point, RoleColumn, element, roleColumn, styleOptions } from "./base";
import { Hit, paneText, said, textOpts, turnedInput } from "./kit";
import { MAX_ROWS, unreadOf } from "./runtime/cuts";
import { Contrast, contrastOf, contrastPrim } from "./runtime/contrast";
import { boundRoles, flagOf, objectValue } from "./runtime/data";
import { turnRoot } from "./runtime/direction";
import { Card, Slice, card, color, group, model, withLook } from "./runtime/formatting";
import { Interactions, Target } from "./runtime/interactions";
import { keyAction } from "./runtime/keys";
import { landingText, noDataText, showLanding, showMessage } from "./runtime/landing";
import { Framed, autoTitle } from "./runtime/frame";
import { HostTheme, decorate, freshData, hostTheme, lookSvg, motionAllowed, svgOf } from "./runtime/paint";
import { Shape, Sheet } from "./runtime/sheet";
import { langOf, word } from "./runtime/strings";
import { Look, lookFlat } from "./runtime/style";
import { TextShown, textOf, withText } from "./runtime/textsettings";
import { TooltipItem, tooltipText } from "./runtime/tooltips";
import { Unchanged } from "./runtime/unchanged";
import { Drawn, Scroll, turnTable } from "./parts";

const SVG = "http://www.w3.org/2000/svg";
/** Most primitives drawn. */
const MAX_PRIMS = 20000;

/** Every column of role `role` among the data view's values, at most `max`. */
export function roleColumns(dataView: any, role: string, max: number): RoleColumn[] {
    const cat = dataView && dataView.categorical ? dataView.categorical : null;
    const vals: any[] = cat && cat.values && typeof cat.values.length === "number" ? cat.values : [];
    const out: RoleColumn[] = [];
    for (let i = 0; i < vals.length && i < 256 && out.length < max; i++) {
        const c = roleColumn({ categorical: { values: [vals[i]] } }, role);
        if (c) {
            out.push(c);
        }
    }
    return out;
}

/** A font row of `object`: family, size, and the switches bold, italic and underline. */
export function fontSlice(object: string, name: string, family: string, size: number, on: { [property: string]: boolean }): Slice {
    const d = (propertyName: string) => ({ objectName: object, propertyName });
    const properties: any = { fontFamily: { descriptor: d("fontFamily"), value: family }, fontSize: { descriptor: d("fontSize"), value: size } };
    for (const p of Object.keys(on)) {
        properties[p] = { descriptor: d(p), value: on[p] };
    }
    return { uid: `${object}_font`, displayName: name, control: { type: "FontControl", properties } };
}

export abstract class TableVisual {
    protected readonly root: HTMLElement;
    /** Holds the drawing; its listeners run before the runtime's, on the root. */
    protected readonly box: HTMLElement;
    protected readonly host: any;
    protected readonly locale: string;
    protected readonly interactions: Interactions;
    protected dataView: any = null;
    private readonly unchanged = new Unchanged();
    private readonly sheet: Sheet;
    protected w = 0;
    protected h = 0;
    private fresh = true;
    private readonly frame: Framed;
    /** The whole visual, its frame included. */
    private full = { w: 0, h: 0 };
    /** The first item in view, down and across, as the reader scrolled. */
    protected first = { down: 0, across: 0 };
    private bars: Scroll[] = [];
    /** The wheel's movement not yet worth a step. */
    private wheeled = 0;
    /** The points drawn, in order: their keys and focusable elements. */
    private points: { key: string; el: any; hit: Hit }[] = [];
    private focusKey: string | null = null;
    private stopDrag: () => void = () => undefined;

    constructor(options: VisualConstructorOptions, cls: string) {
        this.host = (options as any).host;
        this.locale = this.host && typeof this.host.locale === "string" ? this.host.locale : "";
        this.root = document.createElement("div");
        this.root.className = "bicraft-pack " + cls;
        this.box = document.createElement("div");
        this.root.appendChild(this.box);
        options.element.appendChild(this.root);
        this.box.addEventListener("wheel", (e: WheelEvent) => this.wheel(e), { passive: false } as any);
        this.box.addEventListener("mousedown", (e: MouseEvent) => this.press(e));
        this.box.addEventListener("click", (e: MouseEvent) => this.click(e));
        this.box.addEventListener("keydown", (e: KeyboardEvent) => this.key(e));
        this.box.addEventListener("focusin", (e: Event) => {
            const p = this.pointOf(e.target);
            this.focusKey = p ? p.key : null;
        });
        this.sheet = new Sheet(this.box);
        this.frame = new Framed(options.element, this.root);
        this.interactions = new Interactions(this.host, this.root);
    }

    /** The phrase `key` of the catalogue (its English) in the host's language. */
    protected say(key: string): string {
        return word(this.locale, key);
    }

    /** A drop-down's items from their values and names. */
    protected items(l: string[][]): { value: string; displayName: string }[] {
        return l.map(([value, name]) => ({ value, displayName: this.say(name) }));
    }

    /** The visual's name (the landing page's title and the points' container label). */
    protected abstract title(): string;
    /** The roles that must have a field, with their names. */
    protected abstract required(): { role: string; name: string }[];
    /** The layout's input from the data view. */
    protected abstract input(dataView: any): any;
    protected abstract layout(input: any, w: number, h: number): Drawn;
    /** A hit's selection id and tooltip. */
    protected abstract point(hit: Hit): Point;
    /** A hit's own name among the points, kept from one drawing to the next. */
    protected abstract keyOf(hit: Hit): string;
    /** Handles a click, Enter or Space on a hit that is no data point (true: handled). */
    protected act(hit: Hit, multi: boolean): boolean {
        return false;
    }
    /** Whether an empty drawing says nothing (a slicer without an item is a slicer). */
    protected bare = false;
    /** After drawing: roles and states of the elements the runtime does not know. */
    protected wired(svg: Element, points: { el: Element; hit: Hit }[], contrast: Contrast | null, rtl: boolean): void {
        // nothing by default
    }
    /** Called with each update before drawing. */
    protected changed(options: any): void {
        // nothing by default
    }
    protected abstract cards(look: Look): Card[];
    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        return {};
    }

    public update(options: VisualUpdateOptions): void {
        this.unchanged.update(options, this.host, () => this.sheet.guard(() => this.redraw(options)), () => this.same(options));
    }

    /** An update that changes nothing drawn. */
    protected same(options: any): void {
        this.interactions.refresh();
    }

    private redraw(options: VisualUpdateOptions): void {
        this.dataView = options && options.dataViews ? options.dataViews[0] : null;
        this.w = options && options.viewport ? options.viewport.width : 0;
        this.h = options && options.viewport ? options.viewport.height : 0;
        this.full = { w: this.w, h: this.h };
        this.fresh = freshData(options);
        this.changed(options);
        this.draw();
    }

    protected look(): Look {
        return lookFlat(styleOptions(this.dataView), this.theme());
    }

    /** The report's theme, and the identity the visual is drawn in. */
    private theme(): HostTheme {
        const dv = this.dataView;
        return hostTheme(this.host, dv && dv.metadata ? dv.metadata.objects : undefined);
    }

    protected text(): any {
        const dv = this.dataView;
        return textOf(dv && dv.metadata ? dv.metadata.objects : undefined);
    }

    protected value<T>(object: string, property: string, fallback: T): T {
        return objectValue(this.dataView, object, property, fallback);
    }

    /** A text element as the format pane shows it. */
    protected shownText(text: any, part: string, size: number, ink: string, bold: boolean): TextShown {
        return paneText(textOpts(text, part, size, ink), true, bold);
    }

    /** The font and colour set on `object`, as the layout's flat options of `prefix` (`optsOf`). */
    protected font(prefix: string, object: string): { [option: string]: any } {
        const out: { [option: string]: any } = {};
        const all: [string, string, any][] = [["Family", "fontFamily", ""], ["Size", "fontSize", NaN], ["Color", "color", ""], ["Bold", "bold", null], ["Italic", "italic", false], ["Underline", "underline", false]];
        for (const [key, property, none] of all) {
            out[prefix + key] = none === null ? flagOf(this.dataView, object, property) : this.value(object, property, none);
        }
        return out;
    }

    /** A card of `object`'s show switch (when `show` is not null), font (`bold` by default or not) and colour, `rows` before them. */
    protected textCard(object: string, name: string, show: boolean | null, bold: boolean, size: number, ink: string, rows: Slice[]): Card {
        const l = rows.concat([
            fontSlice(object, this.say("Font"), this.value(object, "fontFamily", "Segoe UI"), this.value(object, "fontSize", size), {
                bold: this.value(object, "bold", bold),
                italic: this.value(object, "italic", false),
                underline: this.value(object, "underline", false),
            }),
            color(object, "color", this.say("Color"), this.value(object, "color", ink)),
        ]);
        const c: any = card(object, name, [group(`${object}_group`, name, l)]);
        if (show !== null) {
            const d = { objectName: object, propertyName: "show" };
            c.topLevelToggle = { uid: `${object}_show`, suppressDisplayName: true, control: { type: "ToggleSwitch", properties: { descriptor: d, value: this.value(object, "show", show) } } };
            c.revertToDefaultDescriptors = c.revertToDefaultDescriptors.concat([d]);
        }
        return c;
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const k = this.look();
        const all = withText(this.cards(k), this.locale, this.textShown(this.text(), k));
        return model(withLook(all, this.locale, k, String(this.value("style", "palette", "theme")), this.value("style", "direction", ""), this.frame.lost)) as any;
    }

    protected draw(): void {
        const contrast = contrastOf(this.host);
        this.root.classList.toggle("bicraft-hc", contrast !== null);
        this.root.style.background = contrast ? contrast.background : "";
        this.root.style.setProperty("--bicraft-fg", contrast ? contrast.foreground : "");
        this.root.style.setProperty("--bicraft-focus", contrast ? contrast.selected : "");
        const focused = this.focusKey;
        const doc: any = document;
        const had = focused !== null && doc.activeElement && typeof this.box.contains === "function" && this.box.contains(doc.activeElement);
        this.frame.none();
        this.points = [];
        this.bars = [];
        const style = styleOptions(this.dataView);
        const rtl = turnedInput({ options: style, locale: this.locale });
        turnRoot(this.root, rtl);
        const bound = boundRoles(this.dataView);
        const missing = this.required().filter((r) => bound.indexOf(r.role) < 0);
        if (bound.length === 0 || missing.length > 0) {
            this.sheet.none();
        }
        if (bound.length === 0) {
            showLanding(this.box, this.title(), noDataText(this.locale, this.required().map((r) => this.say(r.name))));
            return;
        }
        if (missing.length > 0) {
            showMessage(this.box, landingText(this.locale, missing.map((r) => this.say(r.name))));
            return;
        }
        const input = this.input(this.dataView);
        input.lang = langOf(this.locale);
        input.locale = this.locale;
        input.options = Object.assign({}, input.options, style);
        input.theme = this.theme();
        const box = this.frame.fit(lookFlat(input.options, input.theme), autoTitle(this.dataView, this.locale), this.full.w, this.full.h, rtl);
        this.w = box.w;
        this.h = box.h;
        input.theme.area = box.area;
        input.text = this.text();
        input.first = this.first.down;
        input.firstAcross = this.first.across;
        // a data view cut by Power BI, and what the layout leaves out, are said under the drawing
        input.unread = input.unread || unreadOf(this.dataView);
        const out = turnTable(input, said(input, this.w, this.h, MAX_ROWS, (i, w, h) => this.layout(i, w, h), this.bare), this.w);
        this.frame.told(out.zones);
        this.bars = out.scroll;
        const bar = (across: boolean) => out.scroll.filter((s) => s.across === across)[0];
        this.first = { down: bar(false) ? bar(false).first : 0, across: bar(true) ? bar(true).first : 0 };
        const shape = svgOf(this.w, this.h, this.sheet.name);
        lookSvg(shape, motionAllowed(lookFlat(input.options, input.theme).motion, contrast !== null), this.fresh, out.prims.length, rtl);
        this.fresh = false;
        const hits: { [k: number]: boolean } = {};
        for (const hit of out.hits) {
            hits[hit.prim] = true;
        }
        const drawn: (Shape | null)[] = [];
        const prims = out.prims.slice(0, MAX_PRIMS);
        for (let i = 0; i < prims.length; i++) {
            const q = contrast ? this.contrasted(prims[i], contrast, i, out) : prims[i];
            const el = decorate(shape, q, element(q));
            drawn.push(el);
            if (el) {
                if (!hits[i]) {
                    // only the points take the pointer
                    el.setAttribute("pointer-events", "none");
                }
                shape.appendChild(el);
            }
        }
        const targets: Target[] = [];
        const ids: any[] = [];
        const tips: TooltipItem[][] = [];
        const names: string[] = [];
        for (const hit of out.hits) {
            const el = drawn[hit.prim];
            if (!el) {
                continue;
            }
            const row = this.points.length;
            const p = this.point(hit);
            targets.push({ row, el });
            if (!contrast) {
                // what is written on a point fades with it
                for (const i of Array.isArray(hit.with) ? hit.with : []) {
                    const x = drawn[i];
                    if (x) {
                        targets.push({ row, el: x });
                    }
                }
            }
            ids.push(p.id);
            tips.push(p.tip);
            names.push(typeof hit.label === "string" ? hit.label : tooltipText(p.tip));
            el.setAttribute("data-key", this.keyOf(hit));
            this.points.push({ key: this.keyOf(hit), el, hit });
        }
        shape.setAttribute("aria-label", this.interactions.summary(this.title(), this.points.length));
        const wiring = {
            container: shape,
            targets,
            ids: ids.some((id) => id !== undefined) ? ids : [],
            tooltip: (t: number) => tips[t] || [],
            label: (t: number) => names[t] || "",
            contrast,
            rtl,
        };
        this.interactions.wire(wiring, () => this.sheet.show(shape));
        const svg: Element = shape.el;
        this.points.forEach((p) => (p.el = p.el.el));
        this.strips(svg);
        this.wired(svg, this.points, contrast, rtl);
        if (had) {
            const same = this.points.filter((p) => p.key === focused)[0];
            this.focus(same || this.points[0]);
        }
    }

    /** A primitive in high contrast. */
    protected contrasted(p: any, c: Contrast, i: number, out: Drawn): any {
        // a place for the pointer stays unseen; a band behind a row gives way to the lines
        return p.role === "hit" ? p : p.role === "band" ? Object.assign({}, p, { opacity: 0 }) : contrastPrim(p, c);
    }

    /** The point an event's element belongs to. */
    private pointOf(target: any): { key: string; el: any; hit: Hit } | null {
        const el = target && typeof target.closest === "function" ? target.closest("[data-row]") : null;
        const row = el ? Number(el.getAttribute("data-row")) : -1;
        return this.points[row] || null;
    }

    private focus(p: { key: string; el: any } | undefined): void {
        if (p && typeof p.el.focus === "function") {
            p.el.focus();
            this.focusKey = p.key;
        }
    }

    /** The scroll bars' strips: what the pointer and the keyboard take of them. */
    private strips(svg: Element): void {
        this.bars.forEach((s, i) => {
            const [x, y, w, h] = s.bar;
            const el = document.createElementNS(SVG, "rect");
            const attrs: { [k: string]: any } = {
                x, y, width: w, height: h, fill: "#000000", "fill-opacity": 0, tabindex: 0, focusable: "true", role: "scrollbar", "data-scroll": i, class: "bicraft-point",
                "aria-orientation": s.across ? "horizontal" : "vertical", "aria-valuemin": 0, "aria-valuemax": Math.max(s.count - s.shown, 0), "aria-valuenow": s.first, "aria-label": this.say(s.across ? "Scroll sideways" : "Scroll"),
            };
            for (const k of Object.keys(attrs)) {
                el.setAttribute(k, String(attrs[k]));
            }
            svg.appendChild(el);
        });
    }

    /** Scrolls so that `first` is the first item in view; whether anything moved. */
    protected scrollTo(s: Scroll | undefined, first: number): boolean {
        if (!s) {
            return false;
        }
        const to = Math.floor(Math.min(Math.max(first, 0), Math.max(s.count - s.shown, 0)) / s.per) * s.per;
        if (to === s.first) {
            return false;
        }
        if (s.across) {
            this.first.across = to;
        } else {
            this.first.down = to;
        }
        this.draw();
        return true;
    }

    protected barOf(across: boolean): Scroll | undefined {
        return this.bars.filter((s) => s.across === across)[0];
    }

    private wheel(e: WheelEvent): void {
        const sideways = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY);
        const s = this.barOf(sideways) || (sideways ? undefined : this.barOf(true));
        if (!s) {
            return;
        }
        // lines and pages (deltaMode 1 and 2) as pixels
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? s.bar[s.across ? 2 : 3] : 1;
        const back = s.across && this.root.classList.contains && this.root.classList.contains("bicraft-rtl") && e.deltaX !== 0 ? -1 : 1;
        this.wheeled += (e.deltaX !== 0 && sideways ? e.deltaX : e.deltaY) * unit * back;
        const row = Math.max(s.step * s.per, 1);
        const steps = Math.trunc(this.wheeled / row);
        if (steps !== 0) {
            this.wheeled -= steps * row;
            if (this.scrollTo(s, s.first + steps * s.per)) {
                e.preventDefault();
            } else {
                this.wheeled = 0;
            }
        } else {
            e.preventDefault();
        }
    }

    private scrollOf(target: any): Scroll | null {
        const i = target && typeof target.getAttribute === "function" ? target.getAttribute("data-scroll") : null;
        return i !== null && i !== undefined ? this.bars[Number(i)] || null : null;
    }

    /** A press on a bar: on its thumb a drag, beside it a page. */
    private press(e: MouseEvent): void {
        const s = this.scrollOf(e.target);
        if (!s) {
            return;
        }
        e.preventDefault();
        const r = (e.target as Element).getBoundingClientRect();
        const from = s.across ? e.clientX : e.clientY;
        const at = from - (s.across ? r.left : r.top);
        const [t0, len] = s.thumb;
        if (at < t0 || at > t0 + len) {
            const flip = s.across && this.turned() ? -1 : 1;
            this.scrollTo(s, s.first + (at < t0 ? -1 : 1) * flip * Math.max(s.shown, s.per));
            return;
        }
        const doc: any = document;
        if (typeof doc.addEventListener !== "function") {
            return;
        }
        const free = Math.max((s.across ? s.bar[2] : s.bar[3]) - len, 1);
        const move = (m: MouseEvent) => {
            const by = (s.across ? m.clientX : m.clientY) - from;
            const now = this.barOf(s.across);
            this.scrollTo(now, s.first + Math.round((by / free) * (s.count - s.shown)) * (s.across && this.turned() ? -1 : 1));
        };
        const up = () => {
            doc.removeEventListener("mousemove", move);
            doc.removeEventListener("mouseup", up);
        };
        this.stopDrag();
        this.stopDrag = up;
        doc.addEventListener("mousemove", move);
        doc.addEventListener("mouseup", up);
    }

    protected turned(): boolean {
        return turnedInput({ options: styleOptions(this.dataView), locale: this.locale });
    }

    private click(e: MouseEvent): void {
        if (this.scrollOf(e.target)) {
            e.stopPropagation();
            return;
        }
        const p = this.pointOf(e.target);
        if (p && this.act(p.hit, e.ctrlKey || e.metaKey)) {
            e.stopPropagation();
        }
    }

    private key(e: KeyboardEvent): void {
        const done = () => {
            e.preventDefault();
            e.stopPropagation();
        };
        const bar = this.scrollOf(e.target);
        const action = keyAction(e.key, e.ctrlKey || e.metaKey, e.shiftKey, this.turned());
        const down = this.barOf(false);
        const page = e.key === "PageDown" ? 1 : e.key === "PageUp" ? -1 : 0;
        if (bar) {
            const to = action === "next" ? bar.first + bar.per : action === "previous" ? bar.first - bar.per : action === "first" ? 0 : action === "last" ? bar.count : page !== 0 ? bar.first + page * bar.shown : null;
            if (to !== null) {
                this.scrollTo(bar, to);
                const el: any = this.box.querySelector ? this.box.querySelector(`[role=scrollbar][aria-orientation=${bar.across ? "horizontal" : "vertical"}]`) : null;
                if (el) {
                    el.focus();
                }
                done();
            }
            return;
        }
        const p = this.pointOf(e.target);
        if (!p) {
            return;
        }
        if ((action === "select" || action === "multiSelect") && this.act(p.hit, action === "multiSelect")) {
            done();
            return;
        }
        if (this.moved(p.hit, e)) {
            done();
            return;
        }
        const at = this.points.indexOf(p);
        if (page !== 0 && down) {
            const i = Math.min(at, this.points.length - 1);
            if (this.scrollTo(down, down.first + page * Math.max(down.shown, down.per))) {
                this.focus(this.points[Math.min(i, this.points.length - 1)]);
            }
            done();
        } else if (down && ((action === "next" && at === this.points.length - 1) || (action === "previous" && at === 0))) {
            // past the last (or first) item in view: scroll to the next one
            const key = p.key;
            if (this.scrollTo(down, down.first + (action === "next" ? down.per : -down.per))) {
                const was = this.points.findIndex((q) => q.key === key);
                const to = was < 0 ? (action === "next" ? this.points.length - 1 : 0) : was + (action === "next" ? 1 : -1);
                this.focus(this.points[Math.min(Math.max(to, 0), this.points.length - 1)]);
                done();
            }
        } else if (down && (action === "first" || action === "last")) {
            this.scrollTo(down, action === "first" ? 0 : down.count);
            this.focus(this.points[action === "first" ? 0 : this.points.length - 1]);
            done();
        }
    }

    /** Handles a key of the visual's own on a focused point (true: handled). */
    protected moved(hit: Hit, e: KeyboardEvent): boolean {
        return false;
    }

    /** The hit an event's element belongs to. */
    protected hitOf(target: any): Hit | null {
        const p = this.pointOf(target);
        return p ? p.hit : null;
    }

    /** Focuses the drawn point of key `key`, when there is one. */
    protected focusOn(key: string): boolean {
        const p = this.points.filter((x) => x.key === key)[0];
        this.focus(p);
        return !!p;
    }

    /** Focuses the first drawn point `which` takes. */
    protected focusFirst(which: (hit: Hit) => boolean): void {
        this.focus(this.points.filter((p) => which(p.hit))[0]);
    }

    public destroy(): void {
        this.stopDrag();
    }
}
