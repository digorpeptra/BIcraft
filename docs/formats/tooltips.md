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

## Between the points of a line chart

Seen by the maintainer in a capture of Power BI Desktop (its version was not noted; a chart of two
lines over nine months): with the pointer between two categories and well below both lines,
Desktop shows the tooltip of the nearest category (its name in bold, one row per line with its
dot), a thin grey vertical line as tall as the plot at that category, and a filled dot on each line
at its value there.

## What BIcraft draws

The hit map carries each point's rows (`hits::Hit::tip`). The app draws the box with the report
theme's `visualTooltip` style and the defaults above, the same on hover and for the keyboard's
focused point (`crates/ui/src/data_tip.rs`).

## Near a point

Since 2026-12-23 (G332, `crates/render/src/hover.rs`) what the pointer reads and what a click acts
on are two lookups. A click, a right click and a drill act on the region under the pointer only.
A tooltip, the default one or a report page, takes the first of:

1. the mark, label or button right under the pointer (a combo's column, a legend's cut name);
2. in the plot area of a line or area chart, the **category nearest in x**, at any height;
3. the nearest **small mark** at most 5 px away: one less than 12 px wide or high (a slice, at its
   rim). Both lengths are BIcraft's choice.

A visual hides what is under it from all three. For 2, the renderer records each plot area with
its categories' tooltips, and the app draws the line and the dots over the page, so moving the
pointer renders nothing. The rules:

- the head is the category as the axis writes it, then one row per line, at most 12 rows; a legend's
  line is named by its legend value; stacked areas give each series' own value, not the running total;
- a line without a value there has neither row nor dot; a category where no line has one is passed
  over; a value outside the axis' range has its row and no dot;
- a combo's plot lists its lines only, its columns keep their own tooltip;
- each small multiple has its own plot; on a scrolled axis, the categories drawn;
- a report-page tooltip is asked for the line nearest in height at that category;
- the vertical line takes the theme's muted text colour, or its text colour, black or white when
  that one is under 3:1 with what the plot is drawn on.

Every mark with a tooltip, as audited on 2026-12-23. "Observed" says whether Power BI Desktop was
seen doing it; where it says no, the behaviour is BIcraft's own.

| Mark | Region recorded | Away from the mark | Observed |
|---|---|---|---|
| Line, area, stacked and 100 % area | a 7 px disc per point | nearest category, any height | yes for lines, no for areas |
| Combo: lines | a 7 px disc per point | nearest category, off the columns | no |
| Column, bar, combo column, all stackings | the drawn rectangle | 5 px when thin or short | no |
| Waterfall step | the drawn rectangle; none for the total | 5 px when thin or short | no |
| Ribbon chart | the columns; the ribbons between have no tooltip | 5 px when thin or short | no |
| Funnel stage, treemap tile | the drawn rectangle | 5 px when thin or short | no |
| Pie and donut slice | the drawn sector | 5 px when under 12 px at the rim | no |
| Scatter and bubble point | the drawn disc | 5 px when under 12 px across | no |
| Map bubble | the drawn disc, at least 4 px in radius | 5 px when under 12 px across | no |
| Filled and shape map area | the drawn outline | 5 px when its box is under 12 px on a side | no |
| Sparkline in a table or matrix | a strip per point, the cell's height | the strips cover the cell; 5 px past a thin one | no |
| Table and matrix cell | the cell | nothing | no |
| Card, multi-row card, Gantt row | the card or the row | nothing, unless under 12 px high | no |
| BIcraft Line / Area+ | the drawn marker, at least 4 px in radius; past 3,000 points each line is one mark | nearest category, from left or right; past 3,000 points one category every half pixel | own visual |
| BIcraft Spec visual | each mark, a 5 px disc per line point, 3 px either side of a line | its lines and areas: nearest category, each row with its whole tooltip; 5 px for the other marks when small | own visual |
| BIcraft's twelve other visuals | each mark, 3 px either side of a line | 5 px when small | own visual |

The HTML viewer (`crates/view/src/page.html`) does the same with its own drawing (`ixRead`), except
that a thin slice lying askew is not caught from beside it: it measures a mark by its box.

In Power BI, the Line / Area+ and the Spec visual read their lines the same way (`visual_runtime/near.ts`): the host's
tooltip with the category as its header and a colour per line, the line down the plot and the dots drawn by the visual.
The small marks of the others are read on the mark.

In high contrast the app writes the tooltip white on black with a white edge, its dots in the colours the lines are
painted in; its size stays the theme's. In Power BI the box is the host's.

Not yet compared: a visual's own `visualTooltip` overrides, line charts split by a legend, combo
charts' line points, and the long date form of a date category (BIcraft heads with the category
text its axis uses).
