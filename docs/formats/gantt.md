# Gantt visual (core visual, preview)

Sources: Microsoft Learn, "Gantt visual in Power BI (preview)" and "Create a Gantt chart in Power
BI (preview)" (both dated 2026-10-30, read 2026-11-20); Microsoft's published report theme JSON
schema 2.159 (`reportThemeSchema-2.159.json`, powerbi-desktop-samples commit `34f78db3`,
2026-10-15, MIT, vendored in `crates/visuals/schemas/`); a black-box wells test against Power BI
Desktop 2.159.1231.0 (Store edition) on 2026-11-23 (method wells-A of
[visual-roles-bb.md](visual-roles-bb.md), log in [visual-roles-bb.sources.md](visual-roles-bb.sources.md)).

## What the public sources give

**Visual type.** The theme schema 2.159 adds one entry to `visualStyles`: `ganttChart`, with the
definition `visual-ganttChart`. Theme `visualStyles` keys are PBIR `visual.visualType` names, so
BIcraft accepts `ganttChart` as a built-in type (`visual.add`, `report.apply`, `theme.*`).

**Formatting objects** (theme schema 2.159), besides the container objects every visual has:

| Object | Properties (schema names) |
|---|---|
| `axis` | `autoScale`, `start`, `end`, `formatDay`, `formatMonth`, `formatYear`, `primaryUnit`, `secondaryUnit`, `position`, `invertAxis`, gridlines (`gridlineShow`, colour, style, thickness, transparency, auto scale), shading (`shadingShow`, `shadingDays`, colour, transparency), zoom (`zoomShow`, `zoomMin`, `zoomMax`, `zoomShowTooltips`) |
| `axisTick` | font, colour, alignment, padding, `show` |
| `bar` | `show`, `color`, `customizeColor`, `transparency`, `height`, `cornerRadius`, border |
| `milestone` | `show`, `shape`, `size`, `color`, `customizeColor`, `transparency`, border |
| `progress` | `show`, `color`, `customizeColor`, `transparency`, `relativeHeight`, `cornerRadius`, border |
| `row` | `color`, `colorByCategory`, background (`backgroundShow`, colour, `backgroundCustomizeColor`, transparency), dividers, `expandCollapseIconColor`, `expandCollapseToggleType`, `isCollapsed`, `steppedLayoutIndentation` |
| `columnHeaders`, `columnValue`, `columnWidth`, `columnPanel` | the detail columns' header and value text, widths (`customColumnWidth`, `defaultColumnWidth`, `value`), the column area's `width`, `textWrap`, `urlIcon` |

**Behaviour** (Learn): one row per task; only the row label is required; **Start** and **End**
give a duration bar, a blank **End** draws a milestone; a measure of the percentage complete
draws progress inside the bar; up to three category levels group tasks (expand and collapse);
detail columns beside the task list and extra tooltip fields; one colour cascading to category
backgrounds at 70 %, 80 % and 90 % transparency and task rows at 100 %; an axis that auto-scales
between years, months and days, or two fixed levels; shaded week days; a zoom axis; at most
1,000 rows.

## Data roles (black-box, Desktop 2.159.1231.0)

A synthetic model (text columns `T1`…`T10`, date columns `D1` start and `D2` end, a number
column, measures `M1`…`M10`, date measures `MD1` = `MIN(F[D1])` and `MD2` = `MAX(F[D2])`, a
percentage measure `MP`) and an empty `ganttChart` visual written by BIcraft. Fields were dragged
from Desktop's Data pane into each well; Desktop saved the PBIX and its `queryState` keys were
read. In this Desktop the Gantt was already in the Visualizations gallery ("Diagramme de Gantt
(préversion)" in the French UI); no preview option was changed; a `ganttChart` visual written by BIcraft opens with its seven wells,
and a `Task` field BIcraft bound shows in its well.

| Well (Desktop caption, French UI) | Role (`queryState` key) | Takes | Max | Test |
|---|---|---|---|---|
| Ligne de tâche (task row) | `Task` | a column as it is; a measure is refused | 1 (a second field replaces it) | bb:gantt-A/B/C |
| Démarrer (start) | `StartDate` | a date column, summarized as Earliest (`Min`); a date measure; a text column and a numeric measure are refused | 1 | bb:gantt-A/B/C |
| Fin (end) | `EndDate` | a date column, summarized as Latest (`Max`); a date measure; text and numeric measures refused | 1 | bb:gantt-A/B/C |
| Progression (progress) | `Progress` | a measure; a text column becomes Count (`CountNonNull`) | 1 | bb:gantt-A/B/C |
| Catégorie (category) | `Category` | columns as they are; a measure is refused | 3 (a fourth is refused); no `active` flag, so not a drill role | bb:gantt-A/B/C |
| Colonnes (detail columns) | `Columns` | measures; a text column becomes First (`Min`) | none seen (5 kept) | bb:gantt-A/C |
| Info-bulles (tooltips) | `Tooltips` | measures; a text column becomes First (`Min`) | none seen (5 kept) | bb:gantt-A/C |

**The task row first** (bb:gantt-R): with `Task` empty, every other well refuses its field (date
columns, date measures and text columns alike); once `Task` has a field they take them.
BIcraft records `Task` as the role the visual needs (`required_roles`), a warning as for other
types.

Desktop saved the visual with `sortDefinition` on the start field (ascending, `isDefaultSort`),
`drillFilterOtherVisuals: true` and one visual-level filter per field, as for other visuals.
With Task, Start, End, Progress, a category and a detail column the canvas drew the task list,
the detail column, collapsible category rows and bars against a month axis.

BIcraft encodes these roles in `crates/visuals/src/roles_bb.rs`: `Task` grouping (max 1),
`StartDate`, `EndDate`, `Progress` measure (max 1; BIcraft's kinds have no "date only", so
the date restriction is not checked), `Category` grouping (max 3), `Columns` and `Tooltips`
measure. The Build pane shows the seven wells, the gallery offers the type, and `visual.bind`
checks role names and kinds against them.

**Dates bound as plain columns.** A `ganttChart` written with `StartDate` and `EndDate` bound
as plain date columns (no aggregation) opened in Power BI Desktop 2.160.1151.0 with the start
dates in the task column and no bars; rebound as `Min` and `Max`, as Desktop binds them, the same
visual drew its task names and bars. `visual.add` and `visual.bind` therefore store a date column
dropped on `StartDate` as its `Min` and on `EndDate` as its `Max` (`roles::desktop_field`); `report.apply` does the same for a changed field list.

## Evaluation

The engine evaluates a Gantt like a table: one row per task (the `Task` field and the
categories grouped), `StartDate` and `EndDate` as bound (a date column's Earliest / Latest, or
a date measure), `Progress`, `Columns` and `Tooltips` per row, under the visual's filters.
Without a saved `sortDefinition` the rows are sorted by their categories, then by task name, A
to Z: Desktop 2.160.1151.0 drew such a file so (2026-12-04), although it saves a sort on the
start when its own Build pane binds the start (bb:gantt-A); with `sortDefinition` on the start,
both draw the tasks earliest first. Ties by the grouped fields. At most 1,000 rows are kept (Learn's limit;
`data.truncated` says when more exist). Tests: `crates/engine/tests/report/gantt_tests.rs`.

The snapshot's `format.gantt` carries the formatting objects (theme `visualStyles` for `*` and
`ganttChart`, then the visual's whole-visual entries): `bar`, `milestone`, `progress` (fill,
`customizeColor`, transparency, height, corner radius, relative height, shape, size, border),
`row` (colour, `colorByCategory`, background, dividers, icon colour and type, `isCollapsed`,
indentation), `axis` (auto-scale, start and end, day / month / year formats, units, position,
inversion, gridlines, shading and `shadingDays` as week-day numbers, 0 = Sunday), `axisTick`,
`columnHeaders`, `columnValue`, `columnPanel`. `format.gantt_rows` lists `row` entries with a
`data` selector (`[{path: [{c, v}], collapsed?, color?}]`: the category members named, their
`isCollapsed` and their `color`) and `format.gantt_widths` the `columnWidth` entries with a `metadata` selector.
How Desktop saves a per-member collapse and `shadingDays` in a PBIR file has not been observed:
BIcraft reads a data selector of `Comparison`s, and `shadingDays` as a theme list or a literal
text naming the days.

## What Desktop 2.160 draws (black box, 2026-12-04)

Source: Power BI Desktop 2.160.1151.0 (Store edition, French UI), 2026-12-04: the Gantt of
BIcraft's portfolio template (invented data) opened as written and in variants that change one
set of properties each, captured with `oracles/render-oracle/capture.ps1` (the drawn page and the
text nodes of the canvas). A second session the same day (Desktop 2.160.1151.0) opened a
synthetic model of five tasks over twelve months in two categories, with Gantts from 500 to
1240 px wide, fixed and automatic units, label sizes from 9 to 20 pt and `Columns` fields
aggregated as sum, average, minimum of a text column, a count and an `ISINSCOPE` measure.

| Property in the file | What Desktop drew |
|---|---|
| `row.colorByCategory` `true` alone | every bar and category row in the theme's first colour |
| `row` entry with a `data` selector (`Comparison` on a category member) and `color` | that member's row background and its tasks' bars in the colour, with or without `colorByCategory` |
| `row.color` (whole visual) | bars and category backgrounds in it |
| `bar.color` without `bar.customizeColor` | ignored; with `customizeColor` `true`, every bar in it |
| a bar colour bound to a measure (`dataViewWildcard`) | the visual's data error |
| progress | a veil from the bar's start, white at 70 % transparency by default; `progress.color` applied without `customizeColor` |
| category rows | no bar of their own; the row colour at 90 % transparency (one category level); the `Columns` measures evaluated for the category |
| time line | from the first start to the last end, partial first and last months, labels centred in their unit, the last one cut with an ellipsis |
| `autoScale` `false`, `primaryUnit` `'month'`, no `secondaryUnit` | two header rows, both of months ("janv.", "févr.", no year) |
| the same with `secondaryUnit` `'none'` | one row of months |
| `primaryUnit` `'year'`, `secondaryUnit` `'month'` | two rows, both of years |
| `primaryUnit` `'month'`, `secondaryUnit` `'year'` | years on the upper row, months on the lower |
| `autoScale` left on, 39 px a month | one row of years |
| `autoScale` left on (Desktop 2.160.1233.0, 2026-12-08: five tasks over one year, Gantts from 420 to 800 px wide) | one row of years up to 44.2 px a month, months from 46.0 px |
| partial first and last months (Desktop 2.160.1233.0, 2026-12-08) | labelled when a whole month is wide enough, the label cut to the part shown: "ja…" in the 29 px shown of a 46 px January, "d…" in about 26 px of a December |
| sizes | 22 px header rows and 22 px rows for 11 px bars (15 px by default); the time line from 10 px right of the list to 10 px before the edge |
| unit labels | drawn only in a unit at least about 34 px wide (months of 32.6 px left blank, of 34.9 px labelled, whatever the font size); none thinned out, so one month of 33 px stays blank among labelled ones; a label wider than its unit less about 10 px cut with an ellipsis ("ja…" at 12 pt in 36 px); the header rows kept when no label fits |
| years in month labels | never, auto-scaled or fixed (a year row only through `secondaryUnit` `'year'` or the auto-scale's years) |
| `Columns` on category rows | every field evaluated in the category's filter context, at each category level: a sum totals the tasks, an average averages them, the first of a text column is the first of the category's, `ISINSCOPE` of the task is false |
| `columnHeaders.defaultColumnWidth` 92 | every column, the task column too, 92 px |
| `columnWidth` entries with a `metadata` selector (with `customColumnWidth` or not) | not applied |
| `columnPanel.width` narrower than the columns | the columns cut at it, a horizontal scroll bar under the list |
| none of these | 200 px columns, the list as wide as all of them, headers at 12 pt |
| a summed column without a name of its own | headed by the column's ("Pct"), its numbers at the left |
| a time line by days or months over several years | a line across the rows where each year begins |
| no `sortDefinition` | categories in their order, tasks by name A to Z |
| `sortDefinition` on the start | tasks earliest first |

**For a template** that wants coloured statuses, one row of months and a readable task list,
the Gantt's `visual.json` sets: one `row` entry per status member, `"selector": {"data":
[{"scopeId": {"Comparison": {"ComparisonKind": 0, "Left": {"Column": …the status column…},
"Right": {"Literal": {"Value": "'At risk'"}}}}}]}`, with `"color"` (`colorByCategory` is not
needed); `axis.secondaryUnit` `'none'` with `autoScale` `false` and `primaryUnit` `'month'`
and a time line wide enough for at least 35 px a month, else the row of months stays blank
(the portfolio template's 19 months in about 440 px got 23 px each: a narrower `columnPanel.width`
or fewer columns gives them room; `secondaryUnit` `'year'` adds a row of years above); `columnHeaders.defaultColumnWidth` wide enough
for the task names (120 px or more) and `columnPanel.width` equal to that width times the number
of columns; `sortDefinition` on the start field to list tasks by date; no `bar.color` unless
`bar.customizeColor` is `true`.

## What BIcraft draws (`crates/render/src/gantt.rs`)

Following Learn's description, the schema's objects and the Desktop 2.160 observations above
(those marked so); the other sizes, default colours and label rules are **BIcraft's own
choices**, not compared with Desktop's drawing pixel for pixel.

- **Task list** on the left: the task column and one column per `Columns` field, each
  `columnHeaders.defaultColumnWidth` wide (200 px when unset); `columnPanel.width` sets the
  whole list and cuts the columns past it, else the list is as wide as its columns (Desktop
  2.160 applied no per-column `columnWidth`, so BIcraft reads but does not draw them); column
  headers (12 pt unless set) in the header band. The time line starts 10 px right of the list
  and ends 10 px before the visual's edge. Category rows come first in each group, in the
  order of the rows, with a chevron, plus/minus or caret icon (`expandCollapseToggleType` 0, 1, 2), indented 12 px per
  level (`steppedLayoutIndentation`); a collapsed category hides its members.
- **Row backgrounds**: category rows take the row colour at 70 %, 80 % and 90 % transparency by
  level (Learn), the deepest level at 90 % (Desktop 2.160: one category level is 90 %), task
  rows none; a `backgroundColor` (unless `backgroundCustomizeColor` is
  `false`) replaces it, at `backgroundTransparency` (default 70 %).
  The row colour is the colour of a `row` entry naming the line's category member (the most
  specific one), else `row.color`, else the theme's first data colour; `colorByCategory` alone
  changes no colour (Desktop 2.160, see below). Dividers under each row (`dividerShow`,
  on by default).
- **Time line**: from the earliest to the latest date of the tasks (collapsed ones included),
  not widened to whole units (Desktop 2.160), or `axis.start` / `axis.end` (an ISO date or a
  serial). Auto-scale (the default) picks one unit: days when a day gets at least 18 px, months
  when a month gets 45 px (Desktop 2.160.1233.0: years at 44.2 px, months at 46.0 px), else
  years; month labels never carry the year (Desktop 2.160), day
  labels the month on the first day and each 1st. With `autoScale` off, the `primaryUnit`
  (default month) on the lower row and `secondaryUnit` on the upper one: the primary again
  when it is unset or finer, nothing when it is `none` (one row; Desktop 2.160). `formatDay`,
  `formatMonth`, `formatYear` are read as DAX `FORMAT` date patterns. Labels (12 pt unless set)
  are centred in their unit's part of the time line; a unit narrower than 34 px has no label and
  a wider one cuts its label with an ellipsis 10 px short of the part shown, the partial first
  and last units judged on their whole width (Desktop 2.160);
  `position` top, bottom or both; `invertAxis` runs time right to left. Header rows are 22 px.
  Gridlines at the finest unit (on by default), shaded week days (`shadingShow`, Saturday and
  Sunday unless `shadingDays` says) where a day is at least 2 px wide.
- **Bars** from start to end (at least 2 px), 15 px high by default, corner radius 2; a task
  without an end (or with an end not after its start) is a **milestone** at its start (diamond
  by default, or the `shape` given, `size` default the bar height). **Progress** fills the bar
  from its start by the progress value, taken as a share and clamped to 0–1, as a veil in
  `progress.color` (white by default) at `progress.transparency` (default 70 %). Bars take the
  row colour, or `bar.color` when `bar.customizeColor` is `true`; milestones and progress take
  their object's `color` when it is set and `customizeColor` is not `false`. A category row has
  no bar (Desktop 2.160); its `Columns` cells show the fields evaluated for the category (the
  engine's `data.subtotals`, one level per category level; Desktop 2.160). Rows are 22 px
  unless the bars or the values need more.
- **Interaction**: a click on a task row selects the task with its categories (a category row:
  its member), so other visuals cross-filter or highlight as for any visual, and the other rows
  dim; a highlight from another visual dims tasks without highlighted values. Hovering shows
  the categories, task, start, end, progress, detail and tooltip fields.
- **Expand and collapse**: a click on a category's icon sends `view.interact`
  `gantt_toggle {page, visual, path, collapsed}`, the reader's state of that category in this
  view (the report is not changed; `reset` drops it). The snapshot lists it after the saved
  `row` entries in `format.gantt_rows`, so it wins.
- **Scrolling**: when the lines do not fit, a scroll bar (8 px) runs on the right of the time
  line and the reader's first line (`RenderOptions::gantt`, the app's view state, never in the
  file or the snapshot) says where the list starts; it is clamped so that the last line ends the
  list. A static render (`report.render`, PNG, PDF) shows the first lines; its note counts the
  lines it does not draw. A list of columns wider than its panel has a bar of its own under it, in a visual high
  enough for it, and the first column in view is kept the same way.
- **Zoom**: the reader's zoom (1 to 512 times, the window at least a day wide) shows a window of
  the time line at a position from 0 (its start) to 1 (its end); auto-scale picks the unit again
  for the window, and a bar under the rows shows the window within the whole time line. This is
  BIcraft's own control: the schema's `zoomShow`, `zoomMin` and `zoomMax` (Desktop's zoom
  slider) are read by neither the drawing nor the app, since what they hold was not observed.
- **The app's controls** (`crates/ui/src/gantt_ui.rs`, desktop and browser): each category's
  icon is a labelled button (Expand or Collapse and the member); the rows' scroll bar takes the
  arrows, Page Up / Page Down, Home and End, a click on its track and a drag; so does the columns' bar, with the
  left and right arrows; the time line band
  is a zoom slider (+ and -, the left and right arrows, Home or a double click for all of it);
  the window's bar is dragged; the mouse wheel scrolls the rows (the page once the rows are at
  their end), a horizontal scroll moves the window, Ctrl+wheel zooms. page.html does not draw the
  Gantt (its wireframe box only), so it has none of these.
- **Today line** (2026-12-02, BIcraft's own marker: neither Learn nor the 2.159 schema
  describe one, so no file property turns it on or off): in the app, where the reader's local
  date falls in the window of the time line, a dashed 2 px line in the theme's accent colour
  runs across the rows, with a small triangle at the foot of the header band whose tip says
  "Today" (the snapshot's UI phrase `today`) and the date in the model's culture. The date is
  the shell's clock in the machine's time zone (the browser's on the web); it is view state
  (`RenderOptions::today`), so files, `report.render`, PNG and PDF exports and the goldens draw
  no line.
- **Format pane choices** (2026-12-02): the schema's enumerations are offered as choices: the
  milestone shape (diamond, circle, square, triangle), the primary and secondary date units
  (days, months, years; none for the secondary), the axis position (top, bottom, both), the
  gridline and divider styles (solid, dashed, dotted; the schema's `custom` dash arrays are not
  offered, the drawing has no custom dashes), and the expand/collapse icon (chevron, plus/minus,
  caret, written as 0, 1, 2).
- A Gantt without a `Task` field is a labelled placeholder.

## Not yet done

- Desktop's zoom slider (`zoomShow`, `zoomMin`, `zoomMax`) is not read: BIcraft's
  zoom is its own view state. The reader's collapse is not saved to the file (how Desktop saves a
  per-member collapse in PBIR was not observed).
- Compared with Desktop 2.160 for the points of the table above only (G155); the meaning of
  `relativeHeight` and of a progress above 1, the auto-scale's day threshold, and the label
  formats of auto-scaled days are BIcraft's reading.
- Desktop names month labels in its UI language ("janv." in French); BIcraft uses the model's
  culture.
- Whether Desktop draws a today line, and how, was not observed (the today line above is
  BIcraft's own). The Format pane offers no custom dash arrays (`gridlineDashArray`,
  `dividerDashArray`).
- The date-only restriction of Start and End is not checked: BIcraft's role kinds have no data
  type.
