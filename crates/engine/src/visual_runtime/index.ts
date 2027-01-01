// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): its exports in one module.
// Nothing here touches the browser when loaded (only `showLanding` and `showMessage` need a
// `document`), so BIcraft's tests run it under Node with a stand-in host and elements.
"use strict";

export { Interactions } from "./interactions";
export { contrastOf, contrastPrim, inked } from "./contrast";
export { MAX_ROWS, cut, laidOver, roomOver, sayCuts, unread, unreadOf, withRows } from "./cuts";
export { Clear, snug, wholeOrCut, wide, wrapped } from "./clear";
export { boundRoles, missingRoles, modelLanguage, objectValue, ownFormat, rowFormat, tableOf } from "./data";
export { DIRECTIONS, baseDirection, mirror, rtlLocale, signsKept, turned } from "./direction";
export { MAX_FILLS, fillsFromJson, fillsOf, fillsOfView, rowColorIn } from "./fills";
export { dateLabel, formatDate, formatNumber, formatValue, isDateFormat, roundDigits, sections } from "./format";
export { card, color, group, model, number, textArea, textInput, toggle } from "./formatting";
export { Framed, autoTitle } from "./frame";
export { dress, frameOf, rowsDrawn, standOut } from "./identity";
export { identityIn, identityOf, marked, markOf } from "./marks";
export { namedInks } from "./named";
export { landingText, noDataText } from "./landing";
export { LegendScroll, legendFirst, legendRowOf, mirrorLegend } from "./legend";
export { keyAction, moveFocus } from "./keys";
export { settle } from "./readable";
export { PLACES, aside, placed, sideWidth } from "./side_legend";
export { categoryIds, clickPlan, dimmed, multiIds, rowsOf } from "./selection";
export { cultureOf, joinNames, langOf, word } from "./strings";
export { SCALE, Taken, bandNames, every, everyTick, legendIn, meets, nameIn, titled } from "./room";
export { cornerPath, decorate, freshData, motionAllowed, slantPath } from "./paint";
export { BICRAFT_PALETTE, PALETTES, PRESETS, lookFlat, lookOf } from "./style";
export { TEXT_PROPS, mergeText, textCards, textOf } from "./textsettings";
export { tooltipItems, tooltipText } from "./tooltips";
export { Unchanged } from "./unchanged";
export { keepsNames, repeatIcons, tagged, tagsOf, untagged } from "./value_icons";
export { insideOf } from "./zones";
