// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the format pane's model
// (`IVisual.getFormattingModel`), built from cards, groups and slices with the shapes of the
// public `powerbi-visuals-api` formatting model types (`FormattingModel`, `FormattingCard`,
// `FormattingGroup`, `SimpleVisualFormattingSlice` and the `FormattingComponent` names).
"use strict";

import { DIRECTIONS } from "./direction";
import { KEYS, SECTIONS } from "./identity_keys";
import { isZone, objectOf, setting } from "./marks";
import { word } from "./strings";
import { ALIGNS, Look, PALETTES, PRESETS } from "./style";

export type Slice = { [k: string]: any };
export type Group = { uid: string; displayName: string; slices: Slice[] };
export type Card = { uid: string; displayName: string; groups: Group[]; revertToDefaultDescriptors: any[] };

function descriptor(objectName: string, propertyName: string): { objectName: string; propertyName: string } {
    return { objectName, propertyName };
}

function slice(type: string, objectName: string, propertyName: string, displayName: string, value: any, extra?: { [k: string]: any }): Slice {
    const properties: { [k: string]: any } = { descriptor: descriptor(objectName, propertyName), value };
    if (extra) {
        for (const k of Object.keys(extra)) {
            properties[k] = extra[k];
        }
    }
    return { uid: `${objectName}_${propertyName}`, displayName, control: { type, properties } };
}

/** An on/off switch for a `bool` property. */
export function toggle(objectName: string, propertyName: string, displayName: string, value: boolean): Slice {
    return slice("ToggleSwitch", objectName, propertyName, displayName, !!value);
}

/** A colour picker for a `fill` property (`value` a `#RRGGBB` text). */
export function color(objectName: string, propertyName: string, displayName: string, value: string): Slice {
    return slice("ColorPicker", objectName, propertyName, displayName, { value });
}

/**
 * A colour picker for a `fill` property that also takes a conditional format (the public API's
 * `instanceKind` ConstantOrRule, 3): the rule applies to every data point (a data view wildcard
 * selector, InstancesAndTotals, 0), a constant colour stays on the whole visual.
 */
export function colorRule(objectName: string, propertyName: string, displayName: string, value: string): Slice {
    const s = color(objectName, propertyName, displayName, value);
    const d = s.control.properties.descriptor;
    d.selector = { data: [{ dataViewWildcard: { matchingOption: 0 } }] };
    d.altConstantValueSelector = null;
    d.instanceKind = 3;
    return s;
}

/**
 * A colour picker for a `fill` property of the whole visual that also takes a conditional format:
 * the rule has no selector, so its colour is evaluated once, without the visual's grouping, and
 * comes with the constants in the data view's `metadata.objects`.
 */
export function colorMeasure(objectName: string, propertyName: string, displayName: string, value: string): Slice {
    const s = color(objectName, propertyName, displayName, value);
    const d = s.control.properties.descriptor;
    d.selector = null;
    d.instanceKind = 3;
    return s;
}

/** A number box for a `numeric` property, optionally bounded. */
export function number(objectName: string, propertyName: string, displayName: string, value: number, min?: number, max?: number): Slice {
    const options: { [k: string]: any } = {};
    // ValidatorType: Min = 0, Max = 1 (the API's const enum, written as numbers)
    if (typeof min === "number") {
        options.minValue = { type: 0, value: min };
    }
    if (typeof max === "number") {
        options.maxValue = { type: 1, value: max };
    }
    return slice("NumUpDown", objectName, propertyName, displayName, value, Object.keys(options).length > 0 ? { options } : undefined);
}

/** A one-line text box for a `text` property. */
export function textInput(objectName: string, propertyName: string, displayName: string, value: string, placeholder?: string): Slice {
    return slice("TextInput", objectName, propertyName, displayName, value, { placeholder: placeholder || "" });
}

/** A text area for a long `text` property. */
export function textArea(objectName: string, propertyName: string, displayName: string, value: string, placeholder?: string): Slice {
    return slice("TextArea", objectName, propertyName, displayName, value, placeholder ? { placeholder } : undefined);
}

/** A drop-down list for an `enumeration` property: `items` its values and names, `value` the current one. */
export function dropdown(objectName: string, propertyName: string, displayName: string, value: string, items: { value: string; displayName: string }[]): Slice {
    const cur = items.filter((i) => i.value === value)[0] || items[0];
    return slice("Dropdown", objectName, propertyName, displayName, cur, { items });
}

const PRESET_NAMES: { [k: string]: string } = {
    modern: "Modern",
    minimal: "Minimal",
    bold: "Bold",
};
const PALETTE_NAMES: { [k: string]: string } = {
    theme: "Report theme",
    bicraft: "BIcraft colors",
};
const DIRECTION_NAMES: { [k: string]: string } = {
    ltr: "Left to right",
    rtl: "Right to left",
    auto: "Follow the language",
};

/** Where a legend stands along its side (`legend.align`), `value` when it is one of ALIGNS, else `unset`. */
export function alignment(locale: string, value: any, unset: string): Slice {
    const names = ["Start", "Center", "End"];
    return dropdown("legend", "align", word(locale, "Alignment"), ALIGNS.indexOf(value) >= 0 ? value : unset, ALIGNS.map((v, i) => ({ value: v, displayName: word(locale, names[i]) })));
}

/**
 * The Style card's look settings (docs/formats/visual-look.md), in the format object `style`:
 * the preset, the palette, the switches and the reading direction, showing the look `k` drawn
 * with (`palette` and `direction` the options as set: `theme` or `bicraft`, DIRECTIONS).
 */
export function lookGroup(locale: string, k: Look, palette: string, direction: any): Group {
    const L = (text: string) => word(locale, text);
    return group("look_group", L("Look"), [
        dropdown("style", "preset", L("Preset"), k.preset, PRESETS.map((v) => ({ value: v, displayName: word(locale, PRESET_NAMES[v]) }))),
        dropdown("style", "palette", L("Colors"), palette === "bicraft" ? "bicraft" : "theme", PALETTES.map((v) => ({ value: v, displayName: word(locale, PALETTE_NAMES[v]) }))),
        toggle("style", "rounded", L("Rounded corners"), k.rounded),
        toggle("style", "gradient", L("Gradient"), k.gradient),
        toggle("style", "shadow", L("Shadow"), k.shadow),
        toggle("style", "animation", L("Animation"), k.motion),
        toggle("style", "card", L("Card background"), k.card),
        toggle("style", "pills", L("Value chips"), k.pills),
        dropdown("style", "direction", L("Reading direction"), direction, DIRECTIONS.map((v) => ({ value: v, displayName: word(locale, DIRECTION_NAMES[v]) }))),
        textInput("style", "focus", L("Series in color (Bold)"), k.focus),
    ]);
}

/** The settings of before that one of the drawing's says too, and the section and key of that one: they show only where the report sets them. */
const SAID: { [property: string]: [string, string] } = {
    "style.rounded": ["bars", "round"],
    "style.gradient": ["fills", "kind"],
    "style.shadow": ["edges", "shadow"],
    "style.card": ["ground", "corner"],
    "valueAxis.gridlineColor": ["ground", "gridColor"],
    "valueAxis.gridlineThickness": ["ground", "gridWidth"],
    "valueAxis.gridlineStyle": ["ground", "gridStyle"],
    "valueAxis.axisColor": ["ground", "axisColor"],
};

/** Whether the report sets `property` of `object` (the visual or its theme). */
function isSet(k: Look, object: string, property: string): boolean {
    const o = k.objects ? k.objects[object] : undefined;
    return !!o && o[property] !== undefined;
}

/** `cards` without the settings another says, and the empty cards that leaves. */
function once(cards: Card[], k: Look): Card[] {
    const kept = (s: Slice) => {
        const d = s.control && s.control.properties ? s.control.properties.descriptor : undefined;
        const by = d ? SAID[`${d.objectName}.${d.propertyName}`] : undefined;
        return !by || !KEYS[by[0]] || !KEYS[by[0]][by[1]] || isSet(k, d.objectName, d.propertyName);
    };
    for (const c of cards) {
        for (const g of c.groups) {
            g.slices = g.slices.filter(kept);
        }
        c.groups = c.groups.filter((g) => g.slices.length > 0);
    }
    return cards.filter((c) => c.groups.length > 0);
}

/**
 * `cards` with the settings of the drawing (docs/formats/visual-identity.md) after the visual's first,
 * then the others and the look settings, in the visual's own `style` card when it has one, else in a new one.
 */
export function withLook(cards: Card[], locale: string, k: Look, palette: string, direction: any, lost: string[] = []): Card[] {
    const g = lookGroup(locale, k, palette, direction);
    const own = cards.filter((c) => c.uid === "style")[0];
    const style = own ? card(own.uid, own.displayName, own.groups.concat([g])) : card("style", word(locale, "Style"), [g]);
    // a visual that draws its title itself shows the one that is drawn
    const titled = setting(k.id, "title", "show", false) === true;
    const heads = cards.some((c) => c.uid === "heading");
    const mine = cards.filter((c) => c !== own && !(titled && c.uid === "heading"));
    const drawing = drawingCards(locale, k, lost).filter((c) => !(heads && !titled && c.uid === objectOf("title")));
    return once(mine.slice(0, 1).concat(drawing, mine.slice(1), [style]), k);
}

/** What the icons are drawn with for setting `key`, theirs or by default. */
function iconSetting(k: Look, key: string): any {
    const o = k.objects ? k.objects.idIcons : undefined;
    const def: { [key: string]: any } = { place: "before", size: 135, gap: 40, ink: "text", disc: false, repeat: 0 };
    return o && o[key] !== undefined && !(o[key] && o[key].solid) ? o[key] : def[key];
}

/** Whether setting `key` shows: those of an image of one's own, or of a small motif, only once one is chosen. */
function ofImage(k: Look, section: string, key: string): boolean {
    if (key.indexOf("motif") === 0) {
        return section === "ground" ? setting(k.id, section, "motifs", "") !== "" : setting(k.id, section, "kind", "plain") === "motif";
    }
    if (key.indexOf("image") !== 0 || key === "image") {
        return true;
    }
    return section === "ground" ? setting(k.id, section, "image", "") !== "" : setting(k.id, section, "kind", "plain") === "image";
}

/** The cards of the drawing's settings: those with a meaning in this visual, as look `k` draws with them; `lost` the zones that had no room, which their cards say. */
function drawingCards(locale: string, k: Look, lost: string[]): Card[] {
    const L = (text: string) => word(locale, text);
    return Object.keys(KEYS).map((section) => {
        const object = objectOf(section);
        const shown = (key: string) => KEYS[section][key].kind !== "list" && (!KEYS[section][key].earlier || isSet(k, object, key)) && ofImage(k, section, key);
        const keys = Object.keys(KEYS[section]).filter(shown);
        const rows = keys.map((key) => {
            const { name, kind } = KEYS[section][key];
            // (BIcraft chooses the icons, value by value: here is how they look)
            const icon = section === "icons" ? iconSetting(k, key) : undefined;
            const v = icon !== undefined ? icon : setting(isZone(section) ? k.zones : k.id, section, key, undefined);
            if (section === "bars" && key === "round") {
                // (Power BI writes the unit of a slider after its name)
                return slice("Slider", object, key, L(name).replace(/\s*[(（]\s*%\s*[)）]$/, ""), v === undefined ? 0 : v, { options: { minValue: { type: 0, value: 0 }, maxValue: { type: 1, value: 100 }, unitSymbol: "%" } });
            }
            if (Array.isArray(kind)) {
                return typeof kind[0] === "number"
                    ? number(object, key, L(name), v, kind[0], kind[1] as number)
                    : dropdown(object, key, L(name), v, (kind as string[][]).map((x) => ({ value: x[0], displayName: L(x[1]) })));
            }
            if (kind === "color" || kind === "rule") {
                const own = /^color[1-4]$/.test(key) ? k.palette[Number(key.charAt(5)) - 1] : section === "ground" ? k.back : k.label;
                return (kind === "rule" ? colorRule : color)(object, key, L(name), v || own);
            }
            return kind === "flag" ? toggle(object, key, L(name), v === true) : kind === "family" ? slice("FontPicker", object, key, L(name), v || "") : textInput(object, key, L(name), v || "");
        });
        const name = L(SECTIONS[section]);
        const title = lost.some((part) => section === part + "Zone") ? word(locale, "{0} (not enough room)", name) : section === "legendZone" && lost.indexOf("noLegend") >= 0 ? word(locale, "{0} (no legend is drawn)", name) : name;
        return card(object, title, [group(`${object}_group`, title, rows)]);
    });
}

export function group(uid: string, displayName: string, slices: Slice[]): Group {
    return { uid, displayName, slices };
}

/** A card; with `resettable` (the default), its reset button restores every property its slices write. */
export function card(uid: string, displayName: string, groups: Group[], resettable?: boolean): Card {
    const revert: any[] = [];
    for (const g of resettable === false ? [] : groups) {
        for (const s of g.slices) {
            const props = s.control && s.control.properties ? s.control.properties : undefined;
            if (props && props.descriptor) {
                revert.push(props.descriptor);
            } else if (props) {
                // a composite slice (the font row): each of its parts
                for (const k of Object.keys(props)) {
                    if (props[k] && props[k].descriptor) {
                        revert.push(props[k].descriptor);
                    }
                }
            }
        }
    }
    return { uid, displayName, groups, revertToDefaultDescriptors: revert };
}

/** The model the format pane reads. */
export function model(cards: Card[]): { cards: Card[] } {
    return { cards };
}
