# Sparklines and the visual's Data format (as implemented in BIcraft)

Status: implemented 2026-11-23 (G106), checked against Power BI Desktop 2.159.1231.0 the same
day and changed to write what it writes. Two field options of a visual that Power BI Desktop
2.159.1231.0 offers (seen in its UI inventory, [../parity-checklist.md](../parity-checklist.md)
"Desktop UI inventory"): the Format pane's **General › Data format** card and **Add a
sparkline** in a table or matrix. What is left is in [../gaps.md](../gaps.md) G106.

**Sources.** Public documentation only: Microsoft Learn *Create sparklines in a table or matrix
in a Power BI report* (git commit c2aea2c of MicrosoftDocs/powerbi-docs, 2026-11-20: Y axis,
summarization, X axis, line or column, colour, width, markers, up to five sparklines per visual
and 52 points per sparkline, calculation groups applied to individual values or the whole
sparkline); Microsoft's published PBIR schemas vendored in `crates/pbir/schemas`
(`semanticQuery` 1.0.0–1.4.0 `QuerySparklineDataExpression`, `visualConfiguration` /
`visualContainer` `RoleProjection.format` "format string scoped to the visual"); the
`sparklines` object of Microsoft's report theme schema vendored in `crates/visuals/schemas`
(`chartType` line or column, `dataColor`, `markerColor`, `markerShape`, `markerSize`,
`markers` "Show these markers", `strokeWidth`); and black-box runs of Power BI Desktop
2.159.1231.0 (Store, French UI) on 2026-11-23: a PBIX and a PBIP BIcraft wrote (a table and a
matrix with line and column sparklines over a date and a text X axis, markers, and tables whose
fields carry visual formats) were opened, their Edit sparkline dialog, Sparklines card and Data
format card read through the accessibility tree, sparklines and formats added in Desktop's own
dialogs and cards, and the PBIR Desktop saved compared with BIcraft's ("Seen in Desktop" below).

## Data format

A visual's own format string for one field is the projection's `format`:

```json
{"field": {"Aggregation": {"Expression": {"Column": {…}}, "Function": 0}},
 "queryRef": "Sum(Sales.Amount)", "nativeQueryRef": "Sum of Amount", "format": "#,0.0"}
```

The legacy layout of a PBIX keeps it as `columnProperties[queryRef].formatString` (already read
and written by `crates/layout-bb`). The model's own format string is not changed. The engine's
preview sets the data column's `format_string` to it (flagged `visual_format`), and the renderer
draws the values with it.

`visual.set_data_format` builds the string from the card's choices, in the strings Desktop
2.159.1231.0's card writes or recognizes ("Seen in Desktop" below):

| Type | Written | Desktop's card shows it as |
|---|---|---|
| auto | no `format` (the model's applies) | — |
| general | `G` (Desktop's) | General |
| whole | `#,0` or `0` (Desktop's `0`) | Whole number |
| decimal | `#,0.00` (decimals 0–15, thousands on or off) | Decimal number |
| percentage | `0.00%`, thousands off by default as in Desktop's card | Custom (fr-FR UI, see below) |
| currency `$` | `\$#,0.00;(\$#,0.00);\$#,0.00` | Currency, "$ English (United States)" |
| currency `€` | `#,0.00 "€";-#,0.00 "€";#,0.00 "€"` (Desktop's) | Currency, "€ Euro (123 €)" |
| other currency | one sign then the number (`£#,0.00`, `₩#,0.00`); a longer symbol quoted with a space (`"CHF "#,0.00`, `"R$ "#,0.00`) | Custom (drawn right) |
| scientific | `0.00E+000` (Desktop's) | Scientific |
| date | Short Date `d`, Long Date `D`, General Date `G`, Long Time `T`, Short Time `t` (Desktop's); any other code as given (`dd/MM/yyyy`) | the named format, or the code's own entry |
| date (more) | the card's other entries, as written: `yyyy-MM-dd`, `dd/MM/yyyy`, `MM/dd/yyyy`, `dd.MM.yyyy`, `d MMMM yyyy`, `MMMM d, yyyy`, `dddd d MMMM yyyy`, `dd-MMM-yyyy`, `MMM d`, `MMMM yyyy`, `MMM yyyy`, `"Q"q yyyy`, `yyyy`, `yyyy-MM-dd HH:mm:ss`, `dd/MM/yyyy HH:mm`, `MM/dd/yyyy hh:mm AM/PM`, `HH:mm`, `HH:mm:ss`, `hh:mm AM/PM` | not compared |
| custom | the code as typed (at most 255 characters, the schema's `maxLength`) | Custom |

Scientific and General formats, and a negative value under a format with its own negative
section, are drawn with BIcraft's VB `FORMAT` rules (`bicraft_locale::vb`); the others with the
renderer's own number formatting; `d`, `D`, `G`, `T`, `t` on a date as the named formats. Desktop
draws every one of them as BIcraft does (2026-11-23, fr-FR, cell by cell: "15/01/2025",
"mercredi 15 janvier 2025", "15/01/2025 00:00:00", "195,0 €", "$10,00", "3,25E+001",
"1000,00%").

## Sparklines

A sparkline is a projection of the table's or matrix's **Values** role whose field is a
`SparklineData` expression:

```json
{"field": {"SparklineData": {
    "Measure": {"Aggregation": {"Expression": {"Column": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Amount"}}, "Function": 0}},
    "Groupings": [{"Column": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Month"}}],
    "ApplyCalculationGroupTo": "Point"}},
 "queryRef": "SparklineData(Sum(Sales.Amount)_[Sales.Month])",
 "nativeQueryRef": "Sum of Amount by Month"}
```

`Measure` is the Y axis (a measure, or a column with its summarization), `Groupings` the X axis
(a column), `ApplyCalculationGroupTo` `Point` by default, as Desktop's Add dialog writes it
(`null` leaves it out: the schema's default, the whole sparkline). `PointsPerSparkline` (the
schema's constant 52) is not written, as in Desktop, and is read when present. The `queryRef`
is Desktop's spelling; the `nativeQueryRef` follows Desktop's pattern in English ("Sum of Amount
by Month"; Desktop's French UI writes "Somme de Amount par Day").

Its look is an `objects.sparklines` entry selected by the projection's `queryRef`
(`{"selector": {"metadata": queryRef}}`), with the theme schema's properties: `chartType`
(`'line'`, `'column'`), `dataColor`, `strokeWidth`, `markers`, `markerColor`, `markerShape`,
`markerSize`. An entry without selector applies to every sparkline of the visual (the Format
pane's Sparklines card writes it). `markers` is a double literal (`136D`), a set of bits, as
Desktop writes it: 1 every point, 2 highest, 4 lowest, 8 first, 16 last, 32 negative, 128
isolated. Without `markers` Desktop marks the isolated points only (its card shows Isolated
ticked); the renderer does the same. An `L` literal (BIcraft's earlier files) reads the same.

### Evaluation

The preview evaluates the visual without its sparklines, then, per sparkline, one flat table of
the visual's grouping columns (a table's columns; a matrix's row and column fields), the X axis
and the measure, under the visual's filters. Each data row gets the points of its group:
`{"sparkline": [[x, y], …]}`, sorted by X (numbers by value, text, so ISO dates, as text). Past
53 X values in the visual (all its groups together), 53 are kept, spread evenly: the k-th of 0
to 52 is the value at round(k × (N − 1) / 52) of the N values in order, the first and the last
included, the same values for every row, total and subtotal, as Desktop draws them ("Seen in
Desktop (2.160.1233.0, 2026-12-13)" below; until then BIcraft kept each row's first 52). An X
column with a model sort-by column (`sortByColumn`: a month name
sorted by the month number) is sorted by that column instead, as the visual's own rows and axes
are: the flat table also holds the sort-by column (once, when it is already one of its fields),
which orders the points and is not shown (2026-11-28). The total row gets the points of
one more flat table without the grouping columns (the X axis and the measure under the visual's
filters: the total's filter context), as Desktop draws a sparkline in a table's and a matrix's
Total row ("Seen in Desktop" below). A matrix's subtotal levels (`data.subtotals`, one per
depth of its row and column hierarchies) each get the points of a flat table grouped by the
fields that level keeps, so a member's row or column total has its own sparkline (2026-11-24).
A total whose points cannot be evaluated stays blank. When the X axis is one of the visual's own rows, each row would have one
point: the column carries a `reason` instead (a total over that axis still has its points).

### Drawing

`bicraft_render` draws each cell as a small line (a blank point breaks it) or a column per point
from zero, in the sparkline's colour (the theme's first data colour by default), with the markers
it asks for, the Total row's and a matrix's subtotals' cells too. A sparkline column is at least
seven text heights wide and is never summed. Each cell has its own Y range. A line whose every X
in the column (rows, totals and subtotals) is a number or a date (an ISO text, as its OLE serial)
puts each point at its X on the column's range, from the smallest X to the largest, so cells
share one X scale as in Desktop ("Seen in Desktop" below; one X in the whole column: the middle).
A text X axis places each point at its value's place among the column's X values (every cell's
values in their order, the first at the left, the last at the right), so a row with only some of
them draws where those values stand. A column sparkline places its columns the same way, the
first column's left at the box's left and the last one's right at its right, each 0.8 of the
box's share of one X value and at least 1.6 px wide (2026-12-13, "Seen in Desktop (2.160.1233.0,
2026-12-13)" below; they were spread evenly over the cell before).

Each point of a cell (rows and Total row) has a tooltip in the page's hit map, so the app shows
it under the pointer: the X axis's name and the point's X, the values' name and the point's
value (the data column's `x_name`, the X columns' names, and `y_name`, the measure's default
name such as "Sum of Amount"), both written with the default formats. A point's region is a
strip of the cell's height from halfway to the point before to halfway to the next; a click
there selects the row, as a click beside the sparkline does (2026-11-28). Desktop's own point
tooltip was not reached: on 2026-12-13 the pointer moved onto a point through the DevTools
protocol (two moves, then 2.5 s) showed no tooltip text in the report page's DOM, only the
cells' accessibility hints.

**No shared Y scale.** Each cell keeps its own Y range, as Desktop draws it ("Seen in
Desktop"). The public schemas BIcraft reads have no property for a Y scale shared across rows:
the `SparklineData` expression of `semanticQuery` 1.0.0–1.4.0 holds `Measure`, `Groupings`,
`PointsPerSparkline` and `ApplyCalculationGroupTo` only, and the theme schema's `sparklines`
object `chartType`, `dataColor`, `markerColor`, `markerShape`, `markerSize`, `markers` and
`strokeWidth` only; BIcraft adds none of its own.

**`ApplyCalculationGroupTo`.** The preview evaluates the measure once per X value under the
visual's filters, a calculation group's selection included, which applies a calculation item to
each point (`Point`), as Desktop draws it. With `Sparkline`, or no `ApplyCalculationGroupTo`
written (the schema's default, the whole sparkline), Desktop draws no sparkline when a filter of
the visual selects a calculation item: the whole visual shows an error saying the sparklines
cannot be shown because of a calculation group, with a button that converts them to individual
values; with no item selected it draws them as usual ("Seen in Desktop (2.160.1233.0,
2026-12-13)"). The preview does the same: such a visual's data is the error
`{"status": "error", "error": {"kind": "sparkline_calculation_group", "name": <sparkline>}}`,
which the renderer draws as the visual's error state in BIcraft's own words (`ui.strings`
`visual_error`, `visual_error_sparkline_group`).

### Seen in Desktop (2.160.1233.0, 2026-12-13)

`cargo xtask oracle-gen charts` (pages Spark, CalcGroup and Checks) opened in Power BI Desktop
2.160.1233.0 (Store, French UI); the drawn shapes (each sparkline an SVG, its line a path, its
columns rectangles) read from the report page's DOM with `oracles/render-oracle/geometry.mjs`.

- **Past 52 points.** A table whose Long row has 60 days and Short row days 21 to 30: Desktop
  draws 53 points in Long, its first and last day included, leaving out the 5th, 14th, 22nd,
  30th, 39th, 47th and 56th days, and 8 points in Short (its 22nd and 30th days left out), on
  the X range of all 60 days; the Total row keeps the same 53 days. A table of 100 days kept 53:
  the value at round(k × 99 / 52) for k = 0 to 52, as it did round(k × 59 / 52) of 60. So the
  sample is taken over the visual's X values, not per row.
- **A text X axis.** Full has the letters a to h and Mid only c, d and e: Mid's line points
  stand exactly where Full's c, d and e stand (slots 2, 3 and 4 of 8, from 4 px to the
  sparkline's width less 4 px), not spread over the cell. The Total row has all eight.
- **Column sparklines.** On the letters, eight columns 10.2 px wide in a 102 px sparkline, the
  first starting at its left edge and the last ending at its right edge (0.8 of 102 / 8); Mid's
  three in Full's slots c, d and e. On the 60 days, 1.6 px columns at their days on the X range
  of all the days (the first at the left edge, the last ending at the right edge), Short's eight
  in the slots of days 21 to 29; columns rise from zero (Long's negative last day goes down).
  The 1.6 px width is wider than 0.8 of a day's share (1.2 px): BIcraft reads it as a floor.
- **A calculation group.** A model with a calculation group whose item multiplies the measure
  by ten after 10 January, selected by a page filter: with `ApplyCalculationGroupTo: "Point"`
  the sparkline steps up after that day and the value column is the row's total times ten; with
  `"Sparkline"` and with none written, the visual draws no data, only an error state saying the
  sparklines cannot be shown because of a calculation group, with a Convert button to individual
  values. The same `"Sparkline"` table on a page without the filter draws its sparklines.
- **Point tooltip.** Not reached by moving the pointer through the DevTools protocol (above).

### Seen in Desktop (2.159.1231.0, 2026-11-23)

- **Sparklines BIcraft wrote** open from a PBIX and from a PBIP and draw with the expected
  shapes: a line or columns per row, the chosen colour, square markers of size 5, width 2, markers
  at the expected points once the bits above are used; a date and a text X axis both work.
  Desktop also draws a sparkline in the table's and the matrix's Total row (BIcraft does since
  2026-11-24).
- **Matrix subtotals (2026-11-24).** A matrix with Dept › Name rows, Tier columns and a line
  sparkline of Total by Day (markers highest and lowest), expanded one level: Desktop draws a
  sparkline in every leaf row, each Dept subtotal row, the column subtotal (the Total column
  group) and the grand total row, as BIcraft does. Its rendered DOM (each cell an SVG path)
  gives the placement: X is the point's date on one range for the whole visual, the earliest to
  the latest Day of all cells, mapped from 4 px to the cell's width less 6 px (a 65 px cell: 4 to
  59), so a row whose days fall in May and June draws in the right part of its cell and a single
  point stands at its date; Y is the cell's own range, from its lowest value (4 px above the
  bottom) to its highest (4 px from the top), one point at mid-height. BIcraft spread each cell's
  points over the whole cell until then (fixed the same day, "Drawing" above).
- **Edit sparkline dialog** (the Values well's field menu › Edit sparkline) shows BIcraft's
  sparkline as Y axis Amount, summarization Sum, X axis Day, "Apply calculation group to" the
  whole sparkline (no `ApplyCalculationGroupTo` written). The Add dialog starts on "Individual
  values" and writes `Point`.
- **Desktop's own sparklines** (Add dialog on a new table: Sum of Amount by Day, Total by Month)
  are written as BIcraft now writes them: the same `SparklineData` fields without
  `PointsPerSparkline`, `ApplyCalculationGroupTo: "Point"`, queryRefs
  `SparklineData(Sum(Sales.Amount)_[Sales.Day])` and `SparklineData(Sales.Total_[Sales.Month])`,
  look entries selected by `metadata` = that queryRef, `chartType 'column'`.
- **Marker bits**, from the Sparklines card's checkboxes (every point, high, low, first, last,
  negative, isolated) over BIcraft's values and from what Desktop saved: 3 shows every point +
  highest; first + isolated saved `136D`; negative and isolated ticked over 3 saved `163D`; 12
  drew lowest + first, 16 the last point only.
- **Data format card** lists the visual's fields, sparklines included (a sparkline offers only
  Text), with General, Whole number, Decimal number, Currency, Percentage, Scientific, Custom
  (a date list for dates). Desktop saved: General `G`; Scientific `0.00E+000`; Short Date `d`;
  General Date `G`; Whole number `0`; Decimal number with 0 decimals `#,0`; Currency in the fr-FR
  default "€ Français (France)" `#,0.0 "€";-#,0.0 "€";#,0.0 "€"`; Percentage
  `0.00 %;-0.00 %;0.00 %` (`#,0.0 %;-#,0.0 %;#,0.0 %` with thousands). On opening it recognized
  `0.000`, `#,0.00`, `#,0`, `d`, `D`, `T`, `t`, `dd/MM/yyyy`, the two currencies of the table above
  and `0.00 %;…`, and showed as Custom `€#,0.0`, `€#,0.0;-€#,0.0;€#,0.0`, `#,0.0%`,
  `#,0.0%;-#,0.0%;#,0.0%`, `0.00%`, `General`, `0.00E+00`; `G` on a date showed an empty choice
  (yet it is what Desktop writes for General Date). A name such as `Short Date` as a visual format
  draws as a custom code ("S12or Da e"), so BIcraft no longer writes names. The space before `%`
  follows the UI's locale, so BIcraft keeps `0.00%`, drawn right everywhere (Custom in the card).

### Commands

`visual.add_sparkline {page, visual, y, summarization?, x, chart_type?, color?, width?, markers?,
marker_color?, marker_shape?, marker_size?, apply_calculation_group_to?}` adds one (tables and
matrices only, at most five, not twice the same Y and X); `visual.edit_sparkline {page, visual,
index?, …}` changes its axes or look and keeps its `queryRef`; `visual.unbind` removes it. A
sparkline is left out of `visual.export_data`.
