# What a visual leaves out, and how it says so

Every limit of the renderer (`crates/render`), of the visual registry (`crates/visuals`), of the HTML viewer
(`crates/view`) and of the engine's previews that a reader can reach, its value, and how the reader learns that it
was reached (G462, G110, 2026-12-24). The rule:

- **A total or a share is of all the data.** What has no mark of its own is added up in one called Other; where a
  part of the rows is not read, no total is drawn.
- **What is not drawn is said on the visual**, on a line under the drawing, in the words the built-in charts use
  ("First rows only: 1,000 / 5,000", "Negative values not drawn: 3"). A visual too narrow for the words gets the
  numbers alone; one too low for the line keeps its drawing.
- **A visual that draws nothing says why** in its middle: "No values to draw.", "No value above zero to draw."
  (Marimekko, Sankey) or "Not enough room to draw."; a slicer without an item says nothing (G534).
- The line is part of the drawing, so the app, the exports (PNG, SVG, PDF), a page the server draws for the viewer and,
  for BIcraft's own visuals, Power BI show the same one. `report.render` repeats it in the visual's `note`, in English.

The line of BIcraft's own visuals is laid out by `crates/render/src/cuts.rs` and its TypeScript twin
`crates/engine/src/visual_runtime/cuts.ts`; the built-in charts' by `crates/render/src/parts.rs` and, in the viewer,
`page.html` (`firstRows`, `seriesLeft`). Tests: `crates/engine/tests/report/cuts_tests.rs` (both languages, every line of
the first table), `crates/render/src/cuts_tests.rs`, `own_data_tests.rs`, `the_page_says_what_its_limits_leave_out`
(`crates/view/tests/page.rs`).

## BIcraft's own visuals

"Before" is what happened until this change.

| Visual | Limit | Past it | Said | Before |
|---|---|---|---|---|
| All but the Spec visual | 30,000 rows (`cuts::MAX_ROWS`, the most asked of Power BI in one data view, and what the engine's snapshot now gives them) | the first ones are read | "First rows only: 30,000 / 45,000"; in Power BI, which only says that there are more (`metadata.segment`), "First rows only: 30,000" | silent; each visual read 100 to 30,000 rows, the renderer 5,000 of what it was given, and the snapshot gave every one of them 1,000 |
| Spec visual | 1,000 rows | the first ones are drawn | "First rows only: 1,000 / 1,200" | silent |
| Spec visual | 16 measures, 64 marks, 36 small multiples | the rest is not drawn | its notice line, now in the note too | said on the visual only |
| Waterfall+ | 200 bars | the later steps are one step, Other; the total is of them all | "Steps grouped as Other: 102" | the total was of the bars drawn |
| Waterfall+ | rows not read | no total, no target, no variance | "First rows only: …" | a total of the rows read |
| Waterfall+, Gauge / KPI+ | values beyond ±10¹⁵ | not drawn, not in the total | "Values too large to draw: 1" | silent |
| Marimekko | 50 categories, 20 series | a column, a segment of each column, Other; every share is of all the data | "Categories grouped as Other: 11", "Series grouped as Other: 6" | shares of the ones kept |
| Marimekko | negative values | no segment: a share has no negative part | "Negative values not drawn: 1" | silent |
| Line / Area+, stacked or 100 % | 12 series | the 12th is Other, the sum of the rest | "Series grouped as Other: 9" | stacks and shares of the first 12 |
| Line / Area+, lines | 12 series | the later ones are not drawn (their sum would be no line of the data) | "Series not drawn: 8" | silent |
| Line / Area+ | 2,000 points a series (2,000 axis values when stacked, the same for every series) | the later ones are not drawn | "Points not drawn: 100" | silent; stacked series could each stop elsewhere |
| Scatter+ | 10,000 points | the later rows are not drawn | "First 10,000 of 12,000 points" (its own note) | said, up to the 1,000 rows it was given |
| Scatter+ | 12 legend values | the 12th is Other, grey | "Series grouped as Other: 4" | the later ones took the 12th one's colour and name |
| Calendar | the 4 latest years, or as many as the height has room for (a day at least 3 px) | the earlier ones are not drawn | "Years not drawn: 3" | silent |
| Venn | 4 circles, or 8 sets and 40 combinations in the matrix | the largest are drawn | "3 more sets not drawn", "2 more combinations not drawn" (its own note) | said, but sets past the 50th were not counted |
| Sankey | 100 nodes, 1,000 links | the later ones are not drawn; a node's incoming and outgoing totals (its tooltip) count every link | "Nodes not drawn: 35", "Links not drawn: 35" | silent, the totals of the links drawn |
| Sankey | negative values | no link: a flow has no negative width | "Negative values not drawn: 1" | silent |
| Sankey | links that close a cycle | not drawn, counted in the nodes' totals | "2 links in cycles not drawn" (its own note) | said; not in the totals |
| Org chart | 1,000 nodes | the later ones are not drawn | "Nodes not drawn: 3" | silent |
| Gauge / KPI+ | 36 small multiples | the later ones are not drawn | "Small multiples not drawn: 4" | silent |
| Matrix | 1,000 columns | the later ones are not drawn | "Columns not drawn: 1,200" | silent |
| Matrix | 30,000 body rows | the first ones scroll | "First rows only: …" | silent |
| Histogram | 200 bins | a smaller bin size is widened over the same range; every value is counted | "Bins widened: at most 200" | silent |
| Box plot | 100 boxes, or as many as have room (14 px across, a line of text down; 6 px without names) | the later categories have none | "Categories not drawn: 4" | silent |
| Box plot | 500 outliers a box | the later ones have no dot (the tooltip counts them all) | "Outliers not drawn: 100" | silent |
| Bullet, dumbbell | 100 and 200 rows, or as many as have room (a line of text a row, 14 px a column; 3 px without names) | the first ones are drawn | "Categories not drawn: 30" | silent; with less than 3 px a row, nothing was drawn at all |

What shows by itself, without a line:

| Limit | What the reader sees |
|---|---|
| A field well's most fields (card 12, waterfall 8 measures, bullet 4 bands, Sankey 4 steps, Tooltips 10) | the visual's capabilities say it, so neither Power BI nor BIcraft lets another field in; the matrix's 8 levels a side and 32 values are not in its capabilities: [G546](gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| Legend entries out of view | "+7" and a scroll bar |
| A name or a cell of more characters than fit (200 to 400 read) | an ellipsis |
| Line / Area+ labels in the All mode past 60 a series, Gauge / KPI+ dots past 60 | no labels, no dots: the line itself is whole, and the tooltips give the values |
| Line / Area+ past 3,000 points | one tooltip a line instead of one a point |
| Scatter+ labels: 50 at most | the format pane's own bound |
| Org chart pictures past 64 million pixels together, or 500,000 characters each | the avatar's letter |
| A click on a mark of more than 1,000 rows | its tooltip: "Selected by a click: First 1,000 of 3,000 rows" (in BIcraft; in Power BI see [G547](gaps-open.md#g547-a-click-on-a-mark-of-many-rows-2026-12-24)) |

## Built-in charts

| Visual | Limit | How the reader learns it |
|---|---|---|
| Table, multi-row card, slicer, matrix with rows, bar, column, line, area and combo chart, waterfall with a breakdown | the snapshot's 1,000 rows | none is left out in the app and the exports: a window is read where the reader scrolls (`further.rs`); a window that is refused, and the HTML viewer, say "First rows only: 1,000 / 5,000" |
| KPI | 30,000 steps (1,000 before 2026-12-26, its value then the 1,000th's) | "First rows only" |
| Pie, donut, funnel, treemap, ribbon, scatter, maps, Gantt, matrix without rows, waterfall without a breakdown, any other data visual | the snapshot's 1,000 rows | "First rows only: 1,000 / 5,000" (silent before) |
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

## The engine's previews

| Limit | Past it |
|---|---|
| Rows of a snapshot's visual: 1,000, or what one of BIcraft's visuals reads | `data.truncated`, `data.total_rows` (or `total_rows_over`); the visual says it as above |
| Gantt tasks: 1,000 | the same |
| Rows of a result kept whole for windows: 5,000,000; written one by one: 1,000,000 | `data.unread` with the reason; "First rows only" |
| Groups, candidates, work and time of one evaluation (`preview_eval*.rs`, 2 M to 1 G) | the evaluation is not cut: another plan is tried, or the visual's `status` is not `ok` and it is drawn as "no data · preview" with the reason |
| Filter conditions: 200, values of one: 100,000 | the filter is not applied and the visual says "filters ignored", with the reason in the note |
| Items with no data: 100,000; levels of a visual calculation: 36 | refused with the reason |
| `query.preview`, `query.profile`, `data.preview` rows | `truncated` in the answer, "more than" in the pane |
| `visual.export_data`: 30,000 rows in CSV, 150,000 in Excel | `truncated` and a warning; a note in the workbook |
| Text box: 500 paragraphs, 2,000 runs, 20,000 characters | `truncated` on the visual; see [G546](gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| Conditional formats: 500 rules, 500 cases; colours, sorts and lines of a visual: 500 and 50 | not said: [G546](gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |

## Limits of the machinery

These bound memory, time and hostile files. None of them leaves data out of a drawing without another sign.

| Where | Limits | Past them |
|---|---|---|
| `canvas.rs`, `pdf.rs` | 200,000 vector operations, 100,000 text runs, 500,000 tagged elements | a part of the page is placed as an image, or is untagged; the drawing is the same |
| `imgs.rs`, `ttf_subset.rs`, `fonts.rs`, `fallback.rs`, `face_server.rs` | image, SVG and font sizes and counts, caches | an image is a placeholder; a character without a font is a box, listed in `missing_glyphs` |
| `hits.rs`, `hover.rs`, `own_hits.rs`, `contrast.rs` (view), `view_drawings.rs` | 50,000 hit regions a page (20,000 sent to the viewer, 5,000 for one visual), 200,000 hover dots | marks drawn without a tooltip or a click |
| `inks.rs` | 2,000 lines or 40,000 dots of a hatching, 1,000 colours told apart in high contrast | hatchings come round again |
| `geo.rs`, `maps.rs`, `places.rs` | 5,000 shapes of a map file, points and rings of a hit region, 200 characters of a place | a shape's hit region is simpler; shapes past 5,000: [G546](gaps-open.md#g546-limits-still-without-a-word-2026-12-24) |
| `timeaxis.rs`, `axes.rs`, `spec.rs` | ticks and labels of an axis | a coarser step |
| `lib.rs` (render) | 20,000 dots of the canvas grid | the grid is not drawn |
| `pdf_read.rs` | objects, streams and text of a PDF read back | an error |
| `crates/visuals` | 1,000,000 characters of a literal checked, 4 nested references | the longer literal is accepted without the check |
| `crates/view` | 64 connections, 32 listeners, 64 KiB of an interaction, 16 MiB an asset, 1,024 assets, 500 visuals a page, 300 tables and 1,500 relationships of the model view | 503 or 413; a missing image is a placeholder; the page says "drawing the top 500 by z-order", "drawing the first 300 tables" |
