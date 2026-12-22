# Value styles (`column.set_value_styles`, `model.apply_value_styles`)

Sources: TMSL/TMDL annotations (Microsoft Learn, "Tabular Model Scripting Language (TMSL)
Reference" and "TMDL overview"); the report schema's `dataPoint` selectors and conditional
expressions (`crates/pbir/schemas/`, MIT) as already recorded in [pbir.md](pbir.md)
("Conditional formatting", the `visual.series` targets); Microsoft Learn, "Apply conditional
formatting in tables and matrices" (Format style: Field value) and "Tips and tricks for color
formatting in Power BI" (per-category colours); Microsoft Learn, "Display images in a table,
matrix, or slicer in a report" (the Image URL data category); the Lucide icon set as in
[icons.md](icons.md); Microsoft's report theme schema 2.159 (`crates/visuals/schemas/`, MIT:
which charts' data colours take conditional formatting, `dataPoint.fillRule`); a black-box
observations in Power BI Desktop 2.160.1151.0 and 2.161.851.0 ("What Desktop draws" below).
BIcraft's own design. Implemented in
`crates/engine/src/value_styles.rs`, `value_styles_apply.rs` and
`crates/ui/src/value_styles_dialog.rs`.

## Why

Power BI has no colour attached to a value of a column. A theme's `dataColors` are handed out by
order, so the same value takes different colours in different visuals; the usual workaround is a
DAX measure that returns a colour, set again as "Field value" conditional formatting in every
visual. BIcraft keeps the rules once, on the column, and writes into each visual the formatting
Power BI already draws, so the report looks the same in BIcraft and in Desktop.

## Storage: the `BIcraft_ValueStyles` annotation

The rules are a column annotation named `BIcraft_ValueStyles` whose value is JSON. Annotations are
model metadata Desktop keeps (TMDL `annotation`, TMSL `annotations`, the PBIX metadata), so the
rules travel with the model. One annotation holds every style: a new style key needs no new
annotation, and keys a reader does not know are kept.

```json
{"version": 1, "auto": true,
 "rules": [
   {"when": {"equals": ["West", "East"]}, "style": {"color": "#118DFF"}},
   {"when": {"gte": 100, "lt": 200}, "style": {"background": "#E8F1FB", "font_color": "#252423"}},
   {"when": {"blank": true}, "style": {"color": {"theme": 3}}}],
 "fallback": {"color": "#C8C6C4"},
 "applied": [ { "rules": [...], "fallback": {...} } ]}
```

| Key | Meaning |
|---|---|
| `rules` | In order; the first rule whose `when` holds gives the value its style (at most 200 rules). |
| `fallback` | The style of every other value, blanks included. |
| `auto` | Apply the rules when they change and when a visual gets the column (default true). |
| `applied` | The last rule sets written to the report (at most 4), newest first: a colour one of them gave a value is BIcraft's own and may be replaced; any other colour is the author's. |

Conditions (`when`), by the column's data type:

| Type | Conditions |
|---|---|
| any | `{"blank": true}`: the blank value only |
| text | `{"equals": "x" \| ["x", "y"], "ignore_case"?}`, `{"starts_with": "x", "ignore_case"?}`, `{"contains": "x", "ignore_case"?}` |
| numbers (int64, double, decimal) | `{"equals": n \| [n…]}`; an interval `{"gt" \| "gte"?: a, "lt" \| "lte"?: b}` with open (`gt`, `lt`) or closed (`gte`, `lte`) bounds; one bound alone is a threshold |
| dates (dateTime) | as numbers, with `YYYY-MM-DD` or `YYYY-MM-DDThh:mm:ss` values |
| booleans | `{"equals": true \| false}` |

Text equality is exact unless `ignore_case`. A blank value meets only `blank` (and the fallback):
no text, number or date condition holds for it.

Styles: `color` (a chart's data colour; in tables and matrices the cell background when the style
has no `background`), `background` and `font_color` (table and matrix cells). A colour is
`"#RRGGBB"` or `{"theme": n}`, the n-th data colour of the report's theme, which the styles
follow ([Theme colours](#theme-colours)). `icon`
(a Lucide name or `{name, color?}`, drawn in table cells before the value: [Icons](#icons)) and
`image` (an image URL beside the value in tables and matrices: [Images](#images)) work too; a
matrix gets no icon (Desktop 2.160 drew none there). Labels and markers are planned (G152); a
style naming them is refused for now.

## What a visual gets

`model.apply_value_styles` (and `column.set_value_styles`, and a visual that gets a styled
column, when `auto`) writes, per visual:

| Visual and role of the column | What is written | Desktop's own form |
|---|---|---|
| Bar, column (clustered, stacked, 100 %), line, area, ribbon, combo, scatter: the legend (`Series`) | one `objects.dataPoint` entry per value: `{properties: {fill: {solid: {color: '#…'}}}, selector: {data: [{scopeId: {Comparison: {ComparisonKind: 0, Left: <column>, Right: <literal>}}}]}}` | the entry Desktop writes when a colour is picked for one legend value (Format › Columns › Colors, per series) |
| Bar and column charts with one value field and no legend; pie, donut, funnel: the category (`Category`); treemap: `Group` | the same per-value entries, by category | Desktop's per-category colours ("Show all") |
| The same bar and column charts, funnels and treemaps, a column of more than 500 values | a "Field value" data colour: `objects.dataPoint` `{properties: {fill: {solid: {color: {expr: <generated measure>}}}}, selector: {data: [{dataViewWildcard: {matchingOption: 1}}]}}`, the colour read from the generated measure `<Column> value colour` | Format › Columns › Colors › fx › Field value ([pbir.md](pbir.md#conditional-formats-of-a-charts-data-points)) |
| Table (`tableEx`), the column in `Values` | a "Field value" conditional format of the column's cells: `values.backColor` / `values.fontColor` with the `dataViewWildcard` selector, the colour read from a generated measure | Format › Cell elements › Background color / Font color › fx › Field value |
| Matrix (`pivotTable`), the column on `Rows` or `Columns` | the same on each field of `Values`: a cell takes the colour of its row's (or column's) value | as above, per value field |
| Table, the column in `Values`, a style with `icon` | Icons with Format style Field value on the column's own cells: `values.icon` `{kind: "Icon", value: {expr: <generated measure>}, layout: 'Before', verticalAlignment: 'Middle'}` with the `dataViewWildcard` selector; the measure gives each value its icon as an SVG `data:` URL | Format › Cell elements › Icons › fx › Format style Field value (drawn by Desktop 2.160, below) |
| Matrix, a style with `icon` | nothing; skipped (Desktop 2.160 drew no Field value icon in a matrix, below) | |
| Table, the column in `Values`, a style with `image` | the generated measure `<Column> value image` (hidden, data category `ImageUrl`) bound to `Values` right after the column | a measure with the Image URL category in a table (drawn by Desktop 2.160, below) |
| Matrix, the column on `Rows` or `Columns`, a style with `image` | the same measure bound last in `Values` | the same, in a matrix |
| Any other visual or role (cards, slicers, a line chart's category, a chart with a legend on its category…) | nothing; the answer's `skipped` says why | |

Per-value entries are written for at most 500 values of the column (its distinct values in the
stored data). Past that, a chart whose data colours take conditional formatting in Microsoft's
report theme schema (`dataPoint.fillRule`: bar and column charts, funnels, treemaps) gets the
"Field value" data colour above instead, and BIcraft's own per-value colours go from it; a pie
or a donut (no `fillRule`) and a chart's legend values are skipped with that reason. The
measure's size follows the rules, not the column's values, so it has no cap of its own. Each
value's literal is typed by the column (`'West'`, `12L`, `datetime'2024-01-31T00:00:00'`,
`null` for the blank).

### The generated measures

A table or matrix reads its colours from a hidden measure BIcraft adds to the column's table, one
per attribute: `<Column> value background` and `<Column> value font colour`, and a chart past
500 values from `<Column> value colour` (a number is added when the name is taken). Each
carries the annotation `BIcraft_ValueStylesOf` (`{"table", "column", "attribute",
"lineage_tag"}`, the last being the column's lineage tag when it has one) and a description saying
it is generated. BIcraft finds a measure again by the column's lineage tag, which a rename keeps,
else by the names (a measure written before the tag). When `column.rename`, `column.set` or
`table.rename` renames the column or its table, the annotation names the new one, a measure
still named `<old column> value …` takes the new column's name (as `measure.rename`, the
report's references following) and its DAX is rewritten, in the rename's undo step; a rename
made by another tool that keeps the lineage tag is caught up at the next application. Either
way no second measure is made. Its DAX:

```dax
VAR __v = SELECTEDVALUE('Sales'[Region])
RETURN
    IF(
        HASONEVALUE('Sales'[Region]),
        SWITCH(
            TRUE(),
            NOT ISBLANK(__v) && (EXACT(__v, "West") || EXACT(__v, "East")), "#118DFF",
            ISBLANK(__v), BLANK(),
            "#C8C6C4"
        )
    )
```

Text conditions use `EXACT` (exact) or `IN` / `UPPER` (ignoring case), `LEFT` for starts with and
`CONTAINSSTRINGEXACT` for contains (no wildcards); dates are `DATE(y, m, d)` (`+ TIME(h, m, s)`).
A rule that sets no colour for the attribute gives `BLANK()`, so it still stops the later rules.
The measures are rewritten whenever the rules change and removed with them.

### Theme colours

A `{"theme": n}` colour follows the report's theme. A chart's per-value colour refers to the
theme's colour: `fill: {solid: {color: {expr: {ThemeDataColor: {ColorId: n + 1, Percent: 0}}}}}`,
the form Desktop saves for a colour picked from the theme's swatches (`ColorId` 0 is the
background, 1 the foreground, 2 the first data colour), so a theme change in BIcraft or in
Desktop recolours it; BIcraft's renderer draws it in the theme's colour. A generated measure
returns a colour as text, which cannot refer to the theme: every `theme.*` command that changes
the theme rewrites the measures' colours (and an icon's default colour, the foreground) in its
own undo step, its result giving them as `value_styles.measures`. A chart colour written as
its `#RRGGBB` value by BIcraft before 2026-12-07 is still recognised as BIcraft's own and
becomes the reference at the next application.

### Icons

A style's `icon` is a Lucide name, or `{name, color?}`; its colour is the icon's own, else the
style's `color` when the style has a `background`, else `font_color`, else the theme's
foreground, resolved when applied. A style without `background` paints the cell with `color`, so
an icon in `color` would not show: `{color: "#E81123", icon: "flame"}` drew red on red in Desktop
2.160.1151.0 and in BIcraft before 0.4. The generated measure
`<Column> value icon` (hidden, data category `ImageUrl`) returns, for each styled value, the
icon's SVG as `data:image/svg+xml;utf8,<svg …>`: the Lucide SVG with its colour written in
([icons.md](icons.md), "The SVG"), its attributes in single quotes so that it sits in a DAX
string, `%` and `#` percent-encoded (`#AA0000` is `%23AA0000`), line breaks removed; at most
16 KB per icon. The table's cells of the column get the icon before their text.

### Images

A style's `image` is a URL the generated measure `<Column> value image` returns for the values
the rule styles: `https://…` (or `http://…`), which Microsoft Learn documents for the Image URL
category (an anonymously reachable web image), or a `data:` URL in a form Desktop 2.160 drew:
`data:image/png;base64,…` (checked to be a PNG) or `data:image/svg+xml;utf8,…` (no double quote:
`%22` or single-quoted attributes; `#` as `%23`). A base64 SVG is refused (Desktop drew it
blank), as are other `data:` types (not observed). One URL is at most 32 KB and a column's rules
at most 256 KB in all, since the measure holds every URL. The dialog's Choose file turns a PNG
into the base64 form and an SVG into the utf8 form (`%`, `#` and `"` percent-encoded; the `%22`
form was not part of the Desktop observation, which used single-quoted attributes). The measure
is bound to the table's or matrix's values (above) while a rule gives an image, and unbound when
none does; removing the styles unbinds it before the measure is deleted. Cards and slicers are
not given images: Desktop showed the URL's text there.

### What Desktop draws (black-box observation)

Power BI Desktop 2.160.1151.0 (Store edition), 2026-12-03, a synthetic report BIcraft wrote
(a table `Items` of three names; measures returning constant `data:` URLs, data category
`ImageUrl`; a calculated text column of the same URL, data category `ImageUrl`), opened and
captured with `oracles/render-oracle`:

| Where | `data:image/svg+xml;utf8,` (a Lucide SVG, `%23` for `#`) | `data:image/svg+xml;base64,` (the same SVG) | `data:image/png;base64,` (a 16 × 16 PNG) |
|---|---|---|---|
| Table, the measure as a column | drawn, in its colour | **blank** | drawn |
| Matrix, the measure as a value | drawn | **blank** | drawn |
| Table, the calculated column | drawn | | |
| Slicer (list) on the calculated column | the URL's text | | |
| New card (`cardVisual`), the measure | the URL's text | | the URL's text |
| Multi-row card, the measures and the column | the URL's text | | the URL's text |
| Table, Icons › Field value on a text column, the measure | **drawn, before the cell's text** | | |
| Table, Icons › Field value on a number column | | | nothing |
| Matrix, Icons › Field value on a value (`Sum`) | nothing | | |

The totals row of a table and a matrix also drew the measure's image (its value there is the
same constant); a generated measure gives no icon to a total (`HASONEVALUE`). A table row with
an image measure grew taller than a text row. Buttons take an image from a file, not from a
field, so they were not part of the test. BIcraft therefore writes SVG icons as utf8 `data:`
URLs, never base64, puts icons only in table cells, and puts images in tables and matrices as an
Image URL measure of their own.

The colours, Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a
PBIX with styles kept on two columns (hex colours, a theme colour, icons, and a column of more
than 500 values, coloured by a Field value measure), shown by column, bar, pie, funnel, treemap,
table and matrix visuals, opened and saved with `oracles/packaging-oracle/open-save.ps1`. Every
value had its colour in every visual, the theme colour included, as BIcraft draws them; the saved
file lost none of the per-value colours, formats, generated measures or `BIcraft_ValueStyles`
annotations.

BIcraft's renderer draws the icons and images as the first capture shows: an Image URL measure or column in a table or
a matrix (its value cells and totals) draws a utf8 SVG or a base64 PNG at its natural size, no
higher than 75 px, centred across the cell at its top, never the URL's text; a base64 SVG or any
other value leaves the cell blank. A row holding an image is 78 px high, as measured, and its
text stays at the row's top. An Icons › Field value URL is drawn at the text's size before a
table's text cell; a number column and a matrix value draw none. In the capture the last row
before the total was shorter (33 px); BIcraft keeps every row at 78 px.

### The author's colours

A per-value colour or a conditional format already in the visual is the author's unless BIcraft
wrote it: a colour one of the `applied` rule sets gave that value (a theme colour as its reference
or as its value under the current theme), or a "Field value" format from a generated measure. A
per-value fill that is no plain or theme colour (a rule, a measure) is the author's too. The
author's is kept, and reported in `skipped` with the reason; `override:
true` replaces it. Setting new rules replaces BIcraft's own colours; removing the rules
(`styles: null`) removes them and the generated measures, and keeps the author's.

### One undo step

`column.set_value_styles` (the annotation, the generated measures and the visuals' formatting) and
`model.apply_value_styles` are each one undo step. The automatic application after `visual.add`,
`visual.bind`, `visual.move_field`, `visual.set_type` or `visual.bind_hierarchy` is part of that
command's step, and its result carries `value_styles` when something was applied or skipped; so
are the generated measures' updates after a rename and a theme change.

## BIcraft's renderer

BIcraft draws what is written, so the result is the same by construction: the snapshot's
`series_colors` reads the per-value `dataPoint` entries (a `ThemeDataColor` in the theme's colour),
and `data.cell_styles` evaluates the
"Field value" formats with the generated measure, a chart's per data point (`crates/engine/tests/report/value_styles_tests.rs`
checks the pixels of a column chart and a table).
