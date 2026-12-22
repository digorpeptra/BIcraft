# Default tooltips of data points: what Desktop shows

Sources: black-box observations of Power BI Desktop 2.160.1233.0 (Store edition, French UI, French
Windows) on 2026-12-10, through `oracles/render-oracle/capture.ps1`'s DevTools port: the pointer
moved over data points of reports BIcraft wrote from its own invented data (the French energy
template's "Coûts et carbone" page and a synthetic report of one line chart and one column chart
without a theme), then a screenshot and the tooltip's drawn box and text nodes (size, colour,
weight) read. Report-page tooltips are in [drill-desktop.md](drill-desktop.md); this note is the
default tooltip, drawn when the visual has no tooltip page.

## The box

- A rectangle with square corners and a soft shadow, about 16 px of padding, by the pointer.
- Its background is the report theme's `*` `visualTooltip.background`; the labels take
  `titleFontColor`, the values `valueFontColor`, both at `fontSize` (pt; 9 pt = 12 px). The energy
  template's theme sets `#FFFFFF`, `#475667`, `#0F2235` and 9: Desktop drew exactly those.
- Without a theme style (the synthetic report, no theme): white, labels and values `#333333`,
  Segoe UI 12 px.
- Each row is a label right-aligned against a value left-aligned; the label is the field's display
  name (a field renamed in the visual shows its new name; a measure whose name has no translation
  shows its model name), the value is formatted with the field's format string in the report
  locale ("168 €", "95,2 %").

## Line charts: the category, then every line

Hovering a point of a line chart of measures (the energy page's price line and carbon intensity
line, the synthetic single-line chart) showed:

- a first line in bold (700) in the value colour: the point's category value (a date category in
  its long date form, "samedi 1 mars 2025"; a text category as it is, "janv.");
- then one row per line of the visual, whichever line was under the pointer: a 10 px circle in
  the line's colour, the line's name and its value at that category.

## Bar and column charts: the hovered bar only

Hovering a column of a stacked column chart showed two rows, no head and no circle: the category
field and its value ("MonthStart | jeudi 1 janvier 2026"), then the hovered segment's series and
value ("Électricité (tCO₂e) | 520"). A clustered bar showed the same shape ("Site | Campus des
laboratoires", "Pointe / puissance souscrite | 95,2 %").

## What BIcraft draws

The hit map carries each point's rows (`hits::Hit::tip`); a line chart's point also carries its
category as a head and each row's series colour (`tip_head`, `tip_marks`, `hits::line_tip`), for a
line chart without a legend split, column series or stacking. The app draws the box with the
report theme's `visualTooltip` style and the defaults above, the same on hover and for the
keyboard's focused point (`crates/ui/src/data_tip.rs`).

Not yet compared: a visual's own `visualTooltip` overrides, line charts split by a legend, combo
charts' line points, and the long date form of a date category (BIcraft heads with the category
text its axis uses).
