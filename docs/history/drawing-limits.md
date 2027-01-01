# What a visual leaves out, and how it says so

Every limit of the renderer (`crates/render`), of the visual registry (`crates/visuals`), of the HTML viewer
(`crates/view`) and of the engine's previews that a reader can reach, its value, and how the reader learns that it
was reached (G462, G110, 2026-12-24). The rule:

- **A total or a share is of all the data.** What has no mark of its own is added up in one called Other; where a
  part of the rows is not read, no total is drawn.
- **What is not drawn is said on the visual**, on a line under the drawing, in the words the built-in charts use
  ("First rows only: 1,000 / 5,000", "Negative values not drawn: 3"). A visual too narrow for the words gets the
  numbers alone; one too low for the line keeps its drawing.
- **A visual that draws nothing says why** in its middle, BIcraft's own and the ordinary ones, in the languages of the
  catalogue ([below](#a-visual-without-anything-to-draw)).
- The line is part of the drawing, so the app, the exports (PNG, SVG, PDF), a page the server draws for the viewer and,
  for BIcraft's own visuals, Power BI show the same one. `report.render` repeats it in the visual's `note`, in English.

The line of BIcraft's own visuals is laid out by `crates/render/src/cuts.rs` and its TypeScript twin
`crates/engine/src/visual_runtime/cuts.ts`; the built-in charts' by `crates/render/src/parts.rs` and, in the viewer,
`page.html` (`firstRows`, `seriesLeft`). Tests: `crates/engine/tests/report/cuts_tests.rs` (both languages, every line of
the first table), `crates/render/src/cuts_tests.rs`, `own_data_tests.rs`, `the_page_says_what_its_limits_leave_out`
(`crates/view/tests/page.rs`).

## What was cut short

(G1102, 2026-12-29; `crates/engine/src/preview_said.rs`, `crates/render/src/lacks.rs`, `lacksOf` in `page.html`.)

A visual asks more than one question: its rows, then the order of its axis, its totals, the total of a share, the points of its
sparklines. When one of these is refused for want of time, rows or memory, the rows are still shown, and the visual says what is
missing: a warning sign and words on a line under the drawing, the reason in the line's tooltip (the sign alone where the line has no
room), the same in the visual's `note` and in `data.cut_short` (`[{what, why}]`), which `visual.rows` and an agent read. An export
gives it in its `warnings`. A question refused for the visual's own rows is a refusal of the visual, as before.

| What is refused | What is shown | Said | Before |
|---|---|---|---|
| The members of an axis, or of a matrix's levels, by their whole value (a chart with a legend, sorted by a value) | the same rows, in the order of their pieces: the first bar need not be the largest | "Not sorted as asked" | silent |
| The column that a column is sorted by (a month by its number) | the names' own order | "Not sorted as asked" | silent |
| A table's total row, a matrix's subtotals | the rows, and every level that was computed; in the place of each other total, "Not computed", unless the value is a plain sum or count of the rows of a table, over groups that share none and are all there: those add up to it and are its total ([below](#a-total-that-is-not-there)) | "Totals not computed" | the sum of the rows, of averages and distinct counts too; silent on the drawing |
| The total that "Show value as" divides by | the values, not their share | "Values, not percentages" | silent on the drawing (`show_as_reason`) |
| The items with no data, a slicer's blank item | the items that have some | "Items missing" | the badge "filters ignored"; nothing for the blank item and for a matrix's levels |
| The points of a sparkline: refused, or past the 100,000 read for the whole visual (1,000 until 2026-12-29) | the sparklines whose points were all read; "Not computed" in the place of the others | "Sparklines incomplete" | silent |
| The levels a visual calculation reads | no value for the calculations | "Calculations incomplete" | the calculation over what there is, in the note only |
| A title, a background or a border that a measure decides | the visual's own | "Conditional formatting not applied" | `visual_styles_reason` in the data alone |
| The items of a single-select slicer with nothing selected, which selects its first one | no value in the visuals it filters, which say why | the visual's message | every item's rows, as if nothing filtered them |
| An AI split of a decomposition tree over more than 1,000 members or 32 fields; a field of a key influencers estimate | the best of those compared | "Calculations incomplete" | silent |
| The part that a selection highlights: refused, or past the rows read | the categories that were not read look as if they had none | "Highlighting incomplete" | silent |
| The order of a matrix's rows or columns in an export with the current layout | the order of the rows read | a warning of the export | silent |

### A total that is not there

(G1102, G1130, 2026-12-29; `crates/engine/src/preview_untotalled.rs`, `preview_eval_adds.rs`; `untotalled` in `crates/render/src/tables.rs`, `chart_pack/pivot.rs`, `gantt.rs` and in `page.html`.)

- Each column of the data names the levels it has no total at: `total_missing: [[rows, columns], …]`, counted as `data.subtotals` are; `[0, 0]` is the grand total. An agent reads it in `visual.rows`; the renderer (the window, the browser app, pictures, PDF, print) and the page write "Not computed" there.
- The rows give the total of a column when it is a sum, a count or a count of rows of a table, implicit or a measure that is that alone; when each column of the groups is of that table or of one it leads to by many-to-one relationships; when the model has no calculation group; and when every row is there, and their sum is within what a double holds to the unit (to a ten-thousandth for decimals).
- A level that is refused no longer takes the others with it. Those the matrix shows are asked first, and once one ran out of time the later ones are not asked.
- The totals of a visual filtered by a measure are those of the groups that the filter keeps, as the query Power BI writes for a visual filters it by them. Until 2026-12-29 they were the sum of the rows, of averages too, and nothing said so. In a matrix with columns filtered by a measure it does not show, they are the groups of its rows whose cells with a value pass (G1181).

## BIcraft's own visuals

"Before" is what happened until this change.

| Visual | Limit | Past it | Said | Before |
|---|---|---|---|---|
| All but the Spec visual | 30,000 rows (`cuts::MAX_ROWS`, the most asked of Power BI in one data view, and what the engine's snapshot now gives them) | the first ones are read | "First rows only: 30,000 / 45,000"; in Power BI, which only says that there are more (`metadata.segment`), "First rows only: 30,000" | silent; each visual read 100 to 30,000 rows, the renderer 5,000 of what it was given, and the snapshot gave every one of them 1,000 |
| Spec visual | 1,000 rows | the first ones are drawn | "First rows only: 1,000 / 1,200" | silent |
| Spec visual | 16 measures, 64 marks, 36 small multiples | the rest is not drawn | its notice line, now in the note too | said on the visual only |
| Spec visual | as many small multiples as have the room for a plot (8 x 8 px beside its axes) | the later ones are not drawn; the scale is that of them all | its notice line, "28 of 30 small multiples not drawn: at most 2", and the note where the line has no room | an empty grid, in silence |
| Waterfall+ | 200 bars, or as many as have 2.5 px | the later steps are one step, Other; the total is of them all | "Steps grouped as Other: 102" | the total was of the bars drawn |
| Waterfall+ | rows not read | no total, no target, no variance | "First rows only: …" | a total of the rows read |
| Waterfall+, Gauge / KPI+ | values beyond ±10¹⁵ | not drawn, not in the total | "Values too large to draw: 1" | silent |
| Marimekko | 50 categories, 20 series | a column, a segment of each column, Other; every share is of all the data | "Categories grouped as Other: 11", "Series grouped as Other: 6" | shares of the ones kept |
| Marimekko | negative values | no segment: a share has no negative part | "Negative values not drawn: 1" | silent |
| Line / Area+, stacked or 100 % | 12 series | the 12th is Other, the sum of the rest | "Series grouped as Other: 9" | stacks and shares of the first 12 |
| Line / Area+, lines | 12 series | the later ones are not drawn (their sum would be no line of the data) | "Series not drawn: 8" | silent |
| Line / Area+ | 2,000 points a series (2,000 axis values when stacked, the same for every series) | the later ones are not drawn | "Points not drawn: 100" | silent; stacked series could each stop elsewhere |
| Line / Area+, names at the lines' ends | as many as stand one under the other | the series in colour, then the largest last values keep theirs; the tooltips name the others | "Names not written: 4" | one over another |
| Line / Area+, events over the curve | 1,000 events | the later ones are not drawn | "Events not drawn: 103"; one given at a category the lines do not have: "Events outside the data: 1" (one of another year than a date axis shows is not counted) | a crowd of lines |
| Line / Area+, events close together | one mark each 18 px or so | one mark with their number; its tooltip names the first 10 and counts the others | "and 6 more" | marks one over another |
| Line / Area+, notes on the curve | 12 notes, and the room for each | the later ones, and those without a place, are not written | "Notes not written: 3"; a date that is not in the data: "Notes outside the data: 1" | no notes |
| Scatter+ | 10,000 points one by one, or fewer by its setting | a heat map of every row ([below](#a-scatter-chart-of-many-points)) | "Heat map of 48,000 points" | the first 10,000 rows |
| Scatter+, Drawing: Points | 100,000 points | a sample of them | "48,000 points: slow to draw and hard to read"; "100,000 of 480,000 points drawn" | (new on 2026-12-31) |
| Scatter+ in Power BI | 30,000 rows, what one data view holds | the first ones are read, points or heat map | "First rows only: 30,000" beside the words above | the same, of which 10,000 were drawn |
| Scatter+ | 12 legend values | the 12th is Other, grey | "Series grouped as Other: 4" | the later ones took the 12th one's colour and name |
| Calendar | the 4 latest years, or as many as the height has room for (a day at least 3 px) | the earlier ones are not drawn | "Years not drawn: 3" | silent |
| Calendar, stripes | the 10 latest years, or as many as get 24 px each | the earlier ones are not drawn | "Years not drawn: 3" | (new on 2026-12-30) |
| Calendar | the latest weeks, of 6 px each, where the width does not hold all of those with a value | the earlier days are not drawn | "Days not drawn: 196" | no drawing, and no word under 180 px in width |
| Venn | the counts that do not lie over a larger one, in small circles | the others are not written | "2 more combinations not drawn" | one over the other |
| Venn | 4 circles, or 8 sets and 40 combinations in the matrix | the largest are drawn | "3 more sets not drawn", "2 more combinations not drawn" (its own note) | said, but sets past the 50th were not counted |
| Sankey | 100 nodes, 1,000 links | the later ones are not drawn; a node's incoming and outgoing totals (its tooltip) count every link | "Nodes not drawn: 35", "Links not drawn: 35" | silent, the totals of the links drawn |
| Sankey | negative values | no link: a flow has no negative width | "Negative values not drawn: 1" | silent |
| Sankey | links that close a cycle | not drawn, counted in the nodes' totals | "2 links in cycles not drawn" (its own note) | said; not in the totals |
| BIcraft Map | 2,000 bubbles, 500 flows | the smallest are not drawn | "Smallest bubbles not drawn: 35", "Smallest flows not drawn: 35" | new (G1263) |
| BIcraft Map | locations on no place, or that could be another | no mark (another place could be meant: the likeliest) | "Places not found: 2 (Atlantis, Utopia)", "Places to check: 1 (Georgia)" | new (G1263) |
| BIcraft Ring | 8 parts, 2 to 24 by its setting | the smallest are added up | "Other (5)" among the parts | new (G1287) |
| BIcraft Ring | negative values | not drawn, the shares are of the others | "Negative values not drawn: 1" | new (G1287) |
| BIcraft Map | places on the far side of a globe | not drawn until the globe is turned | "On the far side of the globe: 7" | new (G1279) |
| BIcraft Map | negative values, as bubbles or flows | not drawn; the coloured areas and the density take them | "Negative values not drawn: 1" | new (G1263) |
| Org chart | 1,000 nodes | the later ones are not drawn | "Nodes not drawn: 3" | silent |
| Gauge / KPI+ | 36 small multiples in view, or as many as have the room for a dial (64 x 74 px with its name) | the others scroll, by rows; where no one can scroll they are not drawn | "Small multiples 9–16 of 40"; "Small multiples not drawn: 4" | silent |
| Matrix | 1,000 columns | the later ones are not drawn | "Columns not drawn: 1,200" | silent |
| Matrix | 30,000 body rows | the first ones scroll | "First rows only: …" | silent |
| Histogram | 200 bins | a smaller bin size is widened over the same range; every value is counted | "Bins widened: at most 200" | silent |
| Box plot | 100 boxes in view, or as many as have room (14 px across, a line of text down; 6 px without names) | the others scroll; where no one can scroll they are not drawn | "Categories 5–12 of 40"; "Categories not drawn: 4" | silent |
| Box plot | 500 outliers a box | the later ones have no dot (the tooltip counts them all) | "Outliers not drawn: 100" | silent |
| Box plot, each value | 3,000 points a visual, shared between the categories in view (30 each at least) | a sample of each category's values, its lowest and highest among them; the shape and the median are of every value | "Values without a point, a sample is drawn: 1,000" | (new on 2026-12-30) |
| Bullet, dumbbell | 100 and 200 rows in view, or as many as have room (a line of text a row, 14 px a column; 3 px without names) | the others scroll; where no one can scroll they are not drawn | "Categories 5–12 of 40"; "Categories not drawn: 30" | silent; with less than 3 px a row, nothing was drawn at all |
| Slope chart | 200 rows: its lines share one room, so none scrolls | the first ones are drawn | "Categories not drawn: 100" | silent |

### In a small place

(A part whose zone is set gives way last: [formats/visual-zones.md](../formats/visual-zones.md) "When there is not enough room".)

A visual gives way in this order as its place gets smaller, the same in BIcraft and in Power BI
(`crates/render/src/room.rs`, `crates/engine/src/visual_runtime/room.ts`; G1016, 2026-12-28):

1. **Axis titles**: none under 140 px in height, nor the line that says which series is in colour (Line / Area+), nor the second line of
   a Marimekko's names. The Scatter+'s marginal strips go under 200 x 160 px, its quadrants'
   shares where the plot is under 160 x 60 px, and there the names of its zones that would hide points.
2. **The legend's row**, under 110 px: it goes to the right of the drawing when the visual is at least 300 px wide, and is
   left out under 96 px otherwise. A legend placed at a side stays there. The tooltips name the series. The calendar's
   scale goes under 96 px.
3. **The axes' values and names**: every other one (or every third, …) where they would touch. A name is cut to no less
   than three letters and its ellipsis, else it is left out.
4. **The marks' values**: one that would lie over another value, a mark of another item or the axis is left out; where a
   bullet's or a dumbbell's scale would be under 48 px, all of them. The Venn diagram writes its counts smaller, down to 8 px,
   first. A number is never cut: a gauge writes less of its variance, or none.
5. **The items**: those without room are reached by a scroll bar (card, list slicer, matrix, organization chart, and since
   2026-12-28 bullet, dumbbell, box plot and gauge, below), or counted on the line under the drawing (the table above).

A ranking of cards gives up its gap to the first, then the places won and lost, and last cuts the names; under three rows of room its
columns are not named.

The calendar of a year alone first goes on two to four rows of months (G1219). Then it gives up the room beside its days (the year then heads its row), then the years but the last, then the
weeks without a value, and last its earliest weeks. A legend at a side that is too low for its entries says how many are
left ("+3").

**Under 120 x 80 px** (what a title and the margins leave of a small visual) a visual still draws what it can. One of whose data
nothing is drawn says "Not enough room to draw." (G1065, 2026-12-29): the words whole, on as many lines as it takes, then a point
smaller; where they have no room either, the rows not drawn are counted ("+250"). Six sizes from 200 x 20 to 115 x 47 px are in the
same tests.

### The scroll of the bullet, the dumbbell, the box plot and the gauge

Since 2026-12-28 (G1017; `crates/render/src/item_scroll.rs`, `crates/engine/src/visual_runtime/scroll.ts`):

- **One scale.** The axis, the names' column and the room of the values' labels are those of every item, in view or not,
  so a bar keeps its length as one scrolls. (Before, they were those of the items drawn: a visual with items left out can
  have a longer axis than it had.) Each gauge has its own scale, from its own values, as before.
- **The place.** The line under the drawing says "Categories 6–10 of 30"; in a visual too narrow for the words, "+25", the
  items out of view; under 72 px in height there is no line, and the bar alone says it. The axis and the legend stay in place.
- **Moving.** The wheel, a finger, the bar (its thumb dragged, a press beside it for a page) and its keys: arrows, Page Up
  and Page Down, Home, End. In Power BI the keys of a data point too: an arrow past the last item in view brings the next.
  In BIcraft's app a finger scrolls in Reading view and focus mode; in the Report view it moves the visual.
- **Assistive technology** is told the first and last item in view and how many there are, by the bar, and in Power BI by
  the drawing's name and each item's place (`aria-posinset`) as well.
- **Where no one can scroll** (a picture, a PDF, a printed page, the HTML viewer's picture of the visual) there is no bar:
  the items from the reader's place, or the first ones, and "Categories not drawn: 25". The HTML viewer's pages in high
  contrast and read from right to left are drawn again as one scrolls: they have the bar.

Every one of the nineteen is drawn at twelve sizes from 120 x 80 px to 1280 x 720 px, with 1, 3, 30 and 300 items, short
and very long names, negative values and blanks, light and dark, both reading directions and its other modes:
`crates/render/src/own_sizes_tests.rs` checks that it draws its data, that no text leaves it, lies over another or has a
contrast under 4.5:1, and that no item is missing without a word; `crates/engine/tests/report/own_sizes_tests.rs` that the
TypeScript draws the same.

What shows by itself, without a line:

| Limit | What the reader sees |
|---|---|
| A field well's most fields (card 12, waterfall 8 measures, bullet 4 bands, Sankey 4 steps, Tooltips 10) | the visual's capabilities say it, so neither Power BI nor BIcraft lets another field in; the matrix's 8 levels a side and 32 values are not in its capabilities: [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| Legend entries out of view | "+7" and a scroll bar |
| A name or a cell of more characters than fit (200 to 400 read) | an ellipsis |
| Line / Area+ labels in the All mode past 60 a series, Gauge / KPI+ dots past 60 | no labels, no dots: the line itself is whole, and the tooltips give the values |
| Line / Area+ past 3,000 points | one tooltip a line instead of one a point |
| Scatter+ labels: 50 at most | the format pane's own bound |
| Org chart pictures past 64 million pixels together, or 500,000 characters each | the avatar's letter |
| Rows added up whose measure does not add up (an average, a distinct count, a ratio) | "Sums that may not be the true total: 1 (Margin %)": in BIcraft where the total was asked and is another; in Power BI, which tells a visual the name and the format of a measure alone, for an implicit average, distinct count, least or greatest value, and for a percentage (G117, G1180) |

## A visual without anything to draw

(G1086, 2026-12-29; `crates/render/src/nothing.rs`, `cuts.rs`, `whyNothing` in `page.html`.)

| What there is | What is shown |
|---|---|
| No field | the icon of a chart and "Add fields to show data in this visual", under the title when there is one; BIcraft's own visuals too (inside Power BI, their landing page) |
| A field the visual cannot do without is missing (a KPI's trend axis, a scatter's X or Y, a map's place, a chart's value) | the same words. Power BI Desktop leaves a KPI without a trend axis empty |
| No row: a filter that keeps nothing, a role that hides every row | "No values to draw.": in place of a chart's axes and of a multi-row card, under the headers of a table, a matrix or a Gantt, over the world of a map. "No item" in a slicer listed or in tiles. A card, a gauge and a KPI write "(Blank)" |
| Rows without a value (blanks) | "No values to draw." in place of a chart's axes; a table, a matrix and a map show their rows |
| An infinite value (a number divided by zero) | "Infinity" or "-Infinity", in the language of the interface, in a card, a KPI, a gauge, a cell, a label and a total, as Power BI Desktop 2.161.851.0 writes one (2026-12-29). A column, a bar, a line or a gauge goes to the end of its axis, which the other values give. A share of a whole has none: a pie, a donut, a treemap, a funnel, a ribbon chart, a waterfall and 100 % or stacked areas and bars of shares leave it out. Not a number (zero divided by zero) stays blank |
| Only zeros, or nothing above zero | "No value above zero to draw." for a pie, a donut, a treemap, a Marimekko and a Sankey, over the line that counts the negative values; for only zeros, a stacked or 100 % column or bar chart, a 100 % area and a ribbon chart too. The others draw their zeros |
| No room | "Not enough room to draw." for BIcraft's own (above) and a decomposition tree whose bars, laid out 341 px high at the least, would all be out of the visual |
| An error in the question | a crossed circle, "This visual can't show its data" and the reason; without the circle where the words need its room. The HTML viewer's page too |
| Fields a role hides from the reader | the same: "A field it uses cannot be found." |
| A field that is gone, a question refused (memory, time, a role, a source) | the same, with the reason; until 0.15.2, values made up (G1092) |
| Data not read yet, or paused | "Its data has not been read yet." and the names of its fields |
| A report without data: a template, a project never refreshed | "There is no data yet: refresh the report to load it." and the names of its fields |

## Built-in charts

| Visual | Limit | How the reader learns it |
|---|---|---|
| Table, multi-row card, slicer, matrix with rows, bar, column, line, area and combo chart, waterfall with a breakdown | the snapshot's 1,000 rows | none is left out in the app and the exports: a window is read where the reader scrolls (`further.rs`); a window that is refused, and the HTML viewer, say "First rows only: 1,000 / 5,000" |
| KPI | 30,000 steps (1,000 before 2026-12-26, its value then the 1,000th's) | "First rows only" |
| The trend of a KPI and of a Gauge / KPI+, past 3,500 points | each pixel across keeps its first, last, lowest and highest value (`sampling::in_pixels`), since 2026-12-31 | nothing: it covers what it covered |
| Scatter | the points Power BI shows (`general.dataVolume`, 3,500 when not set, 10,000 at most), then 10,000 | up to 10,000 a sample of them, "3,500 of 8,000 points drawn"; past them a heat map of every row, "Heat map of 48,000 points" ([below](#a-scatter-chart-of-many-points)); before 2026-12-31 the first 1,000 rows |
| Scatter, Drawing: Points | 100,000 points | a sample, "100,000 of 480,000 points drawn"; past 10,000 "48,000 points: slow to draw and hard to read" |
| Map, Azure map, at a latitude and a longitude | 3,500 bubbles | a sample of them, "3,500 of 8,000 points drawn"; before 2026-12-31 the first 1,000 rows |
| Pie, donut, funnel, treemap, ribbon, scatter with a play axis, maps by the names of places, shape map, Gantt, matrix without rows, waterfall without a breakdown, any other data visual | the snapshot's 1,000 rows | "First rows only: 1,000 / 5,000" (silent before) |
| Chart with a legend or many values | 60 series (`data::MAX_SERIES`) | "Series not drawn: 15" (silent before) |
| Table, matrix | 200 columns or values (`data::MAX_FIELDS`) | "Columns not drawn: 7". A table drew 24 before, and the HTML viewer 4 values of a matrix, both silent |
| Matrix | 2,000 column members in the app and the exports, 60 in the HTML viewer | "Columns not drawn: 100" (silent before) |
| Matrix in the HTML viewer | 2,000 body rows (301 before) | "First rows only: 2,000 / 2,100" (silent before) |
| Pie, donut, funnel, treemap | negative values | "Negative values not drawn: 3" |
| Chart over dates or numbers | 3,500 points (`sampling::MAX_POINTS`) | sampled: each stretch keeps its lowest and highest value, so no peak is lost ([render.md](render.md)) |
| Small multiples | 36 panels at once | a scroll bar |
| Waterfall with a breakdown | the items shown, 5 by default | a step called Other |
| Decomposition tree | the bars that fit (100 at most) and 1,000 members a level | arrows scroll a level's bars; past 1,000 members, "First rows only" (silent before 2026-12-26) |
| Forecast, anomalies, analysis lines, error bars | 100,000 points, 1,000 forecast points, 12 legend series, first rows only | the sentences of `limits.rs`: Analytics pane, `visual.analytics`, the render note |
| Key influencers | 12 Explain by fields, 20,000 rows a field, 10 influencers | the analysis' `notes` name the fields left out; the visual is badged as an estimate |
| Map | 10 places named in the note and the tooltip | "and N more" |
| Tooltip | 12 lines | the values are on the chart |

### A scatter chart of many points

(G1403, 2026-12-31; `crates/render/src/crowd.rs`, `heat.rs`, `crates/engine/src/preview_scatter.rs`.)

What both scatter charts draw is chosen by the engine, over every row of the result, and told in `data.scatter`: `mode` (`heat`, `sample`, or `points` where more than 10,000 are drawn), `points`, the ends of the axes,
the legend's values. Without it every point is drawn, and nothing changed.

- **The heat map.** Hexagons laid over the points' own extent, for the size of the visual: the same cells whatever room the plot gets. `data.scatter.cells` lists each one's place, points and ranges, with the legend value of most of its points; a million rows give some hundreds of cells.
  Points far from the others (two at most in a cell, none in the six around it) stay points, when they are at most 300 and a twentieth of all: the first `far` rows of `data.rows`. The cells and they add up to every point.
- **The colour** goes from near the background to the visual's colour, by the root of the count, with a scale from one point to the fullest cell. With several legend values a cell takes the colour of the one most of its points have, and the scale is grey.
- **A sample** keeps at least one point of each part of the plot, then each part's share, evenly taken among its rows, and those at the ends of the axes: the same points at each drawing.
- **Of more than 10,000 points drawn**, one that lies under so many others that it changes no pixel is not painted (`dots.rs`, `covered`), and the pointer is on the last one of each square of 3 pixels, unless one under it is larger (`crowd.rs`, `on_top`): the page's regions go to the points that show.
- **What is said of all the points is worked out from them all**: the axes, the averages, medians and percentiles, the trend and its R², the shares of the quadrants and of the zones, the marginal distributions (`data.scatter.figures` for the Scatter+, `data.lines` for the other).
- **A click on a cell** names the cell; the engine finds its rows again and selects each (100,000 at most). When the points changed since the drawing the click is refused.
- **A highlight** from another visual counts the points it keeps in each cell (`lit`); a cell without one is dimmed.
- **The setting** is `density.mode` in the Scatter+. For Power BI's own chart it is BIcraft's: `visual.format {drawing}`, in the annotation `BIcraft_ScatterDrawing` of the visual, which Power BI does not read. The number of points Power BI itself shows, `general.dataVolume`, is another setting and stays as it is.

## The engine's previews

| Limit | Past it |
|---|---|
| Rows of a snapshot's visual: 1,000, or what one of BIcraft's visuals or a scatter chart draws | `data.truncated`, `data.total_rows` (or `total_rows_over`); the visual says it as above |
| Gantt tasks: 1,000 | the same |
| Rows of a result kept whole for windows: 5,000,000, or 16,000,000 with the plan by blocks (a table of columns alone has no such limit); written one by one: 1,000,000 | `data.unread` with the reason; "First rows only" |
| Groups, candidates, work and time of one evaluation (`preview_eval*.rs`, 2 M to 1 G) | the evaluation is not cut: another plan is tried, or the visual's `status` is not `ok` and it says that it can't show its data, and why |
| Filter conditions: 200, values of one: 100,000 | the filter is not read: the visual says "filters ignored", with the reason in the note |
| Values a top N filter ranks one by one: 20,000; combinations a selection over unrelated tables is tested on: 1,000,000 | no figure: the visual says that it can't show its data, and why |
| Items with no data: 100,000; levels of a visual calculation: 36 | refused with the reason |
| `query.preview`, `query.profile`, `data.preview` rows | `truncated` in the answer, "more than" in the pane |
| `visual.export_data`: 30,000 rows in CSV, 150,000 in Excel | `truncated` and a warning; a note in the workbook |
| Text box: 500 paragraphs, 2,000 runs, 20,000 characters | `truncated` on the visual; see [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| Conditional formats: 500 rules, 500 cases; colours, sorts and lines of a visual: 500 and 50 | not said: [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |

## Limits of the machinery

These bound memory, time and hostile files. None of them leaves data out of a drawing without another sign.

| Where | Limits | Past them |
|---|---|---|
| `canvas.rs`, `pdf.rs` | 200,000 vector operations, 100,000 text runs, 500,000 tagged elements | a part of the page is placed as an image, or is untagged; the drawing is the same |
| `imgs.rs`, `ttf_subset.rs`, `fonts.rs`, `fallback.rs`, `face_server.rs` | image, SVG and font sizes and counts, caches | an image is a placeholder; a character without a font is a box, listed in `missing_glyphs` |
| `hits.rs`, `hover.rs`, `own_hits.rs`, `contrast.rs` (view), `view_drawings.rs` | 50,000 hit regions a page (20,000 sent to the viewer, 10,010 for one visual, 5,000 before 2026-12-31), 200,000 hover dots | marks drawn without a tooltip or a click |
| `inks.rs` | 2,000 lines or 40,000 dots of a hatching, 1,000 colours told apart in high contrast | hatchings come round again |
| `geo.rs`, `maps.rs`, `places.rs` | 5,000 shapes of a map file, points and rings of a hit region, 200 characters of a place | a shape's hit region is simpler; shapes past 5,000: [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| `timeaxis.rs`, `axes.rs`, `spec.rs` | ticks and labels of an axis | a coarser step |
| `lib.rs` (render) | 20,000 dots of the canvas grid | the grid is not drawn |
| `pdf_read.rs` | objects, streams and text of a PDF read back | an error |
| `crates/visuals` | 1,000,000 characters of a literal checked, 4 nested references | the longer literal is accepted without the check |
| `crates/view` | 64 connections, 32 listeners, 64 KiB of an interaction, 16 MiB an asset, 1,024 assets, 500 visuals a page, 300 tables and 1,500 relationships of the model view | 503 or 413; a missing image is a placeholder; the page says "drawing the top 500 by z-order", "drawing the first 300 tables" |
