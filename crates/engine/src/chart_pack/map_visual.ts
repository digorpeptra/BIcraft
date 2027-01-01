// BIcraft Map (docs/formats/chart-pack.md "Map"): the `IVisual` class. A location, or a latitude and
// a longitude, a destination, a legend and a value give the marks ./map lays out in the style set;
// ./map_moves moves the map. A mark selects its rows. The outlines and the places are inside the
// visual: it asks for no web access.
"use strict";

import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import IVisual = powerbi.extensibility.visual.IVisual;
import { Point, PackVisual, RoleColumn, categoriesOf, formatsOf, idOf, namesOfColumns, roleColumn, rowsOf, tipLine, tooltipColumns, tooltipLines } from "./base";
import { Hit, Out, optNum } from "./kit";
import { MAX_WITHIN, STYLES, landColor, layoutMap } from "./map";
import { LOOKS, MOST_STEPS, RAMPS, cellSize, reachOf, stopsOf } from "./map_density";
import { MapMoves } from "./map_moves";
import { GLOBE, PLANS } from "./map_plan";
import { boundRoles, objectValue } from "./runtime/data";
import { formatValue } from "./runtime/format";
import { Slice, card, color, dropdown, group, number, toggle } from "./runtime/formatting";
import { word } from "./runtime/strings";
import { MAX_ROWS } from "./runtime/cuts";
import { fillsOfView } from "./runtime/fills";
import { Look, color as colorOf, mix } from "./runtime/style";
import { TextShown } from "./runtime/textsettings";
import { TooltipItem } from "./runtime/tooltips";

const ROLES = ["location", "latitude", "longitude", "destination", "legend", "value"];
const PLAN_NAMES = ["Familiar, as on the web", "Areas compared fairly", "Balanced shapes and areas", "Globe"];
/** The plans by their technical names. */
const PLAN_TIP = "Familiar: Mercator. Areas compared fairly: Equal Earth. Balanced: Natural Earth. Globe: orthographic.";
const CENTERS = [["auto", "Automatic"], ["data", "On the data"], ["africa", "Europe and Africa"], ["americas", "Americas"], ["pacific", "Asia and Pacific"], ["custom", "At a longitude"]];
const LOOK_NAMES = ["World in tiles", "Separate dots", "Smooth halo"];
const RAMP_NAMES = ["Map color, pale to dark", "Two theme colors", "Yellow to red", "Safe for color blindness", "My own colors"];
const STYLE_NAMES = ["Light", "Flows", "Colored areas", "Density"];

/** What a column's texts name, from its data category (the API's `ValueTypeDescriptor.geography`). */
function categoryOf(c: RoleColumn | null): string {
    const src = c && c.source ? c.source.source : null;
    const g = src && src.type ? src.type.geography : null;
    const l = [["country", "Country"], ["stateOrProvince", "StateOrProvince"], ["county", "County"], ["region", "Country"], ["city", "City"], ["continent", "Continent"], ["address", "Address"], ["postalCode", "PostalCode"]];
    const found = g ? l.filter((x) => g[x[0]] === true)[0] : undefined;
    return found ? found[1] : "";
}

export class Visual extends PackVisual implements IVisual {
    private cols: (RoleColumn | null)[] = [];
    /** The fields that say where a location is, from the widest. */
    private within: RoleColumn[] = [];
    private tips: RoleColumn[] = [];
    private readonly moves: MapMoves;

    constructor(options: VisualConstructorOptions) {
        super(options, "bicraft-map");
        this.moves = new MapMoves(this.root, this.locale, () => this.draw());
    }

    protected measureRole(): string | null {
        return "value";
    }

    protected title(): string {
        return "BIcraft Map";
    }

    protected required() {
        const bound = boundRoles(this.dataView);
        const has = (r: string) => bound.indexOf(r) >= 0;
        const place = { role: "location", label: "Location" };
        if (has("latitude") !== has("longitude") && !has("location")) {
            return has("latitude") ? [{ role: "longitude", label: "Longitude" }] : [{ role: "latitude", label: "Latitude" }];
        }
        return has("latitude") && has("longitude") ? [] : [place];
    }

    private styleNow(): string {
        const v = String(objectValue(this.dataView, "map", "style", STYLES[0]));
        return STYLES.indexOf(v) >= 0 ? v : STYLES[0];
    }

    /** The plan set in the pane. */
    private planNow(): string {
        const v = String(objectValue(this.dataView, "map", "plan", PLANS[0]));
        const plan = PLANS.indexOf(v) >= 0 ? v : PLANS[0];
        return plan === PLANS[0] && this.styleNow() === "areas" && objectValue(this.dataView, "map", "fairAreas", false) ? "equalEarth" : plan;
    }

    /** The switch that compares areas fairly becomes the plan it stands for, so that the pane's list says it and another plan can be chosen. */
    protected changed(): void {
        if (objectValue(this.dataView, "map", "fairAreas", false) && this.host && typeof this.host.persistProperties === "function") {
            this.host.persistProperties({ merge: [{ objectName: "map", selector: null, properties: { plan: this.planNow(), fairAreas: false } }] });
        }
    }

    /** The rows of the plan of the world and of its centre. */
    private planRows(): Slice[] {
        const L = (text: string) => word(this.locale, text);
        const O = (property: string, def: any) => objectValue(this.dataView, "map", property, def);
        const plan = this.planNow();
        const long = O("centerLongitude", NaN);
        const set = String(O("center", isFinite(long) ? "custom" : "auto"));
        const center = CENTERS.some((c) => c[0] === set) ? set : "auto";
        const list = dropdown("map", "plan", L("World map"), plan, PLANS.map((p, i) => ({ value: p, displayName: L(PLAN_NAMES[i]) })));
        list.description = L(PLAN_TIP);
        const rows = [list];
        // Mercator makes the lands of the north look larger than they are: one click compares them fairly
        if (this.styleNow() === "areas" && plan === PLANS[0]) {
            const fair = toggle("map", "fairAreas", L("Compare areas fairly"), false);
            fair.description = L("On the familiar map, countries far from the equator look larger than they are.");
            rows.push(fair);
        }
        rows.push(dropdown("map", "center", L("Center of the map"), center, CENTERS.map((c) => ({ value: c[0], displayName: L(c[1]) }))));
        if (center === "custom") {
            rows.push(number("map", "centerLongitude", L("Center longitude"), isFinite(long) ? long : 0, -180, 180));
        }
        if (plan === GLOBE) {
            rows.push(number("map", "centerLatitude", L("Center latitude (globe)"), O("centerLatitude", 10), -90, 90));
        }
        return rows;
    }

    /** The rows of the density's drawing, of its colours and of its size. */
    private densityRows(k: Look): Slice[] {
        const L = (text: string) => word(this.locale, text);
        const O = (property: string, def: any) => objectValue(this.dataView, "density", property, def);
        const one = (list: string[], v: any, def: string) => (list.indexOf(String(v)) >= 0 ? String(v) : def);
        const look = one(LOOKS, O("look", LOOKS[0]), LOOKS[0]);
        const own = ["low", "middle", "high"].map((p) => String(O(p, "")));
        const ramp = one(RAMPS, O("ramp", ""), own.some((c) => c !== "") ? "custom" : RAMPS[0]);
        const items = (l: string[], names: string[]) => l.map((v, i) => ({ value: v, displayName: L(names[i]) }));
        const rows = [dropdown("density", "look", L("Density style"), look, items(LOOKS, LOOK_NAMES)), dropdown("density", "ramp", L("Color scale"), ramp, items(RAMPS, RAMP_NAMES))];
        if (ramp === "custom") {
            const ends = stopsOf(k, "theme", String(objectValue(this.dataView, "map", "color", colorOf(k, 0))), []);
            rows.push(color("density", "low", L("Lowest value"), own[0] || ends[0]));
            rows.push(color("density", "middle", L("Middle value (optional)"), own[1]));
            rows.push(color("density", "high", L("Highest value"), own[2] || ends[ends.length - 1]));
        }
        rows.push(number("density", "steps", L("Color steps (0: continuous)"), O("steps", 0), 0, MOST_STEPS));
        rows.push(number("density", "size", L("Cell size"), O("size", Math.round(cellSize(look, this.w, this.h))), 3, 60));
        if (look === "halo") {
            rows.push(number("density", "reach", L("Reach of the halo (px)"), O("reach", Math.round(reachOf(this.w, this.h))), 4, 200));
        }
        return rows;
    }

    protected input(dv: any): any {
        this.cols = ROLES.map((r) => roleColumn(dv, r));
        this.within = categoriesOf(dv, "within", MAX_WITHIN);
        this.tips = tooltipColumns(dv);
        const O = (object: string, property: string, def: any) => objectValue(dv, object, property, def);
        return {
            rows: rowsOf(this.cols),
            formats: formatsOf(this.cols),
            fills: fillsOfView(dv, MAX_ROWS),
            names: namesOfColumns(this.cols).map((n, i) => (this.cols[i] && n === "" ? " " : n)),
            meanings: this.cols.map(categoryOf),
            within: this.within.map((c) => ({ meaning: categoryOf(c), values: rowsOf([c]).map((r) => r[0]) })),
            view: this.moves.at,
            options: {
                mapStyle: this.styleNow(),
                outlines: O("map", "outlines", ""),
                mapPlan: O("map", "plan", PLANS[0]),
                fairAreas: O("map", "fairAreas", false),
                mapCenter: O("map", "center", "auto"),
                centerLongitude: O("map", "centerLongitude", NaN),
                centerLatitude: O("map", "centerLatitude", NaN),
                // no colour set: the layout takes the look's
                markColor: O("map", "color", ""),
                landColor: O("map", "landColor", ""),
                borderColor: O("map", "borderColor", ""),
                seaColor: O("map", "seaColor", ""),
                zoomButtons: O("map", "buttons", true),
                bubbleSize: O("bubbles", "size", NaN),
                bubbleOpacity: O("bubbles", "opacity", NaN),
                originColor: O("flows", "origin", ""),
                destinationColor: O("flows", "destination", ""),
                flowWidth: O("flows", "width", NaN),
                hexSize: O("density", "size", NaN),
                haloReach: O("density", "reach", NaN),
                densityLook: O("density", "look", LOOKS[0]),
                densityRamp: O("density", "ramp", ""),
                densityLow: O("density", "low", ""),
                densityMiddle: O("density", "middle", ""),
                densityHigh: O("density", "high", ""),
                densitySteps: O("density", "steps", 0),
                densityBy: O("density", "by", "sum"),
                showLabels: O("labels", "show", true),
                fontSize: O("labels", "fontSize", NaN),
                showValues: O("labels", "values", true),
                labelCount: O("labels", "count", NaN),
                legendPosition: O("legend", "position", "Top"),
                legendAlign: O("legend", "align", ""),
                legendTitleShow: O("legend", "showTitle", false),
                legendTitle: O("legend", "titleText", ""),
            },
        };
    }

    protected layout(input: any, w: number, h: number): Out {
        return layoutMap(input, w, h);
    }

    protected point(hit: Hit): Point | null {
        if (!Array.isArray(hit.rows) || hit.rows.length === 0) {
            return null;
        }
        const [location, latitude, longitude, destination, legend, value] = this.cols;
        const row = hit.rows[0];
        let tip: TooltipItem[] = [];
        if (typeof hit.n === "number") {
            tip.push({ displayName: word(this.locale, "Points"), value: formatValue(hit.n, "#,0", this.locale) });
        } else {
            // (the nearest first, as an address is read)
            for (const c of [location, ...this.within.slice().reverse(), destination, legend]) {
                tip = tip.concat(tipLine(c, row, this.locale));
            }
            // (a position is said where nothing names it)
            for (const c of tip.length === 0 ? [latitude, longitude] : []) {
                tip = tip.concat(tipLine(c, row, this.locale));
            }
        }
        if (value) {
            tip = tip.concat(hit.rows.length === 1 ? tipLine(value, row, this.locale) : [{ displayName: value.name, value: formatValue(hit.value, value.format, this.locale) }]);
        }
        if (hit.rows.length === 1) {
            tip = tip.concat(tooltipLines(this.tips, row, this.locale));
        }
        const cols = this.cols.slice(0, 5).concat(this.within);
        const ids = hit.rows.map((r: number) => idOf(this.host, cols, r)).filter((id: any) => id !== undefined);
        return { id: ids.length === 0 ? undefined : ids.length === 1 ? ids[0] : ids, tip };
    }

    protected wired(svg: Element, out: Out, drawn: (Element | null)[]): void {
        this.moves.drawn(svg, out.view, out.hits, drawn);
    }

    public destroy(): void {
        this.moves.destroy();
    }

    protected textShown(text: any, k: Look): { [part: string]: TextShown } {
        const o = this.input(this.dataView).options;
        return {
            labels: this.shownText(text, "labels", optNum(o, "fontSize", 8, 24, k.value), k.label, o.showLabels !== false),
            legend: this.shownText(text, "legend", k.name, k.label, true),
        };
    }

    public getFormattingModel(): powerbi.visuals.FormattingModel {
        const dv = this.dataView;
        const L = (text: string) => word(this.locale, text);
        const O = (object: string, property: string, def: any) => objectValue(dv, object, property, def);
        const k = this.look();
        const style = this.styleNow();
        const map = card("map", L("Map"), [
            group("map_group", L("Map"), [
                dropdown("map", "style", L("Map style"), style, STYLES.map((s, i) => ({ value: s, displayName: L(STYLE_NAMES[i]) }))),
                ...this.planRows(),
                color("map", "color", L("Color"), O("map", "color", colorOf(k, 0))),
                color("map", "landColor", L("Land color"), O("map", "landColor", landColor(k, style === "density"))),
                color("map", "borderColor", L("Border color"), O("map", "borderColor", k.surface)),
                color("map", "seaColor", L("Sea color"), O("map", "seaColor", k.surface)),
                toggle("map", "buttons", L("Zoom buttons"), O("map", "buttons", true)),
            ]),
        ]);
        const bubbles = card("bubbles", L("Bubbles"), [
            group("bubbles_group", L("Bubbles"), [
                number("bubbles", "size", L("Size (%)"), O("bubbles", "size", 100), 10, 400),
                number("bubbles", "opacity", L("Opacity (%)"), O("bubbles", "opacity", k.night ? 45 : 30), 0, 100),
            ]),
        ]);
        const flows = card("flows", L("Flows"), [
            group("flows_group", L("Flows"), [
                color("flows", "origin", L("Origin color"), O("flows", "origin", colorOf(k, 0))),
                color("flows", "destination", L("Destination color"), O("flows", "destination", colorOf(k, 1))),
                number("flows", "width", L("Largest width"), O("flows", "width", 7), 1, 40),
            ]),
        ]);
        const density = card("density", L("Density"), [
            group("density_group", L("Density"), [
                ...this.densityRows(k),
                dropdown("density", "by", L("Color by"), O("density", "by", "sum") === "count" ? "count" : "sum", [
                    { value: "sum", displayName: L("Sum of the values") },
                    { value: "count", displayName: L("Number of points") },
                ]),
            ]),
        ]);
        const labels = card("labels", L("Labels"), [
            group("labels_group", L("Labels"), [
                toggle("labels", "show", L("Show"), O("labels", "show", true)),
                number("labels", "fontSize", L("Text size"), O("labels", "fontSize", k.value), 8, 24),
                toggle("labels", "values", L("Show values"), O("labels", "values", true)),
                number("labels", "count", L("Most labels"), O("labels", "count", 16), 0, 200),
            ]),
        ]);
        const legend = card("legend", L("Legend"), [group("legend_group", L("Legend"), [...this.legendRows()])]);
        // the cards of the style shown
        const own = style === "light" ? [bubbles] : style === "flows" ? [flows] : style === "density" ? [density] : [];
        return this.pane([map, ...own, labels, legend]) as any;
    }
}
