# Visual calculations (as implemented in BIcraft)

Status: implemented 2026-11-19 (M11). A visual calculation is a DAX expression stored on one
visual and evaluated over the visual's own data (its *visual matrix*), not over the model.
BIcraft stores, checks, evaluates, shows and round-trips them; the parts it does not evaluate
are listed below and in [../gaps.md](../gaps.md) G71.

**Sources.** Public documentation only: Microsoft Learn *Using visual calculations in Power BI
Desktop* (the visual matrix, axes, `RESET`, the templates, hiding fields, the edit mode and its
limitations) and the DAX reference pages of the visual calculation functions (`RUNNINGSUM`,
`MOVINGAVERAGE`, `PREVIOUS`, `NEXT`, `FIRST`, `LAST`, `COLLAPSE`, `COLLAPSEALL`, `EXPAND`,
`EXPANDALL`, `ISATLEVEL`, `RANGE`, `LOOKUP`, `LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`,
`RANK`, `ROWNUMBER`); Microsoft's published PBIR
schemas vendored in `crates/pbir/schemas` (semanticQuery 1.0.0–1.4.0 `QueryNativeVisualCalc`,
visualContainer `hidden` and `nativeQueryRef` on a projection). Black-box observations: the
engine's results for visual-shape queries over our synthetic models (2026-12-02, Power BI Desktop
2.160.1151.0; 2026-12-10, 2.160.1233.0), and on 2026-12-10 the query texts Power BI Desktop
2.160.1233.0 sent its engine when it opened reports BIcraft wrote (a table, a matrix, column and
line charts with a legend and with small multiples; read from the engine's query trace, not from
Desktop's files). The test values not recorded are computed by hand from the Learn pages.

## Storage

A calculation is a projection of the visual's query whose field is a native visual calculation:

```json
{"field": {"NativeVisualCalculation": {"Language": "dax", "Expression": "RUNNINGSUM([Total])",
                                       "Name": "Running sum"}},
 "queryRef": "Running sum", "nativeQueryRef": "Running sum"}
```

It sits in the well (role) of the visual's values, after that role's last field unless a role is
given. A field hidden from the visual (any field, calculation or not) keeps its projection with
`"hidden": true`; it stays in the query and in the visual matrix, so calculations can use it.
The model sees neither: `FieldRef::Other` keeps the projection's JSON, so a PBIR folder and a
PBIX (whose legacy layout carries the same projection) reopen with the calculations and the
flags unchanged. The `queryRef` BIcraft writes is the calculation's name; Desktop's own choice is
not documented (G71).

## Binding (`crates/dax/src/visual_calc.rs`)

The expression is parsed by the DAX parser, with the axis keywords merged first (`ROWS COLUMNS`
is one argument). Names in brackets refer to the visual's fields: by `nativeQueryRef`, else the
field's display name, else its default name (`Sum of Amount`, the measure's or column's name).
Diagnostics: a model reference (`Sales[Amount]`, a table), a name not on the visual, the
calculation itself or a cycle through others, an unknown function, a wrong number of arguments,
a function the documentation lists as unavailable in visual calculations. The engine evaluates
calculations in their dependency order.

## Evaluation (`crates/engine/src/preview_viscalc.rs`)

The visual is evaluated without its calculations; its rows, total and subtotals give the visual
matrix: one level per number of row-axis and column-axis grouping fields kept, the leaves being
the visual's rows. A table's columns are one level, not a hierarchy (Desktop sends them as one
group of the row axis): below its total, a table has one level, so `COLLAPSE(…, ROWS)` is the
total and a reset by any of its fields restarts on every row. Missing levels (the total and subtotals a table or chart does not show) are
evaluated too when an expression navigates. A matrix is densified first: every row member
meets every column member at each level, the missing combinations being blank cells that the
walks, ranks and lookups see but the visual does not show (at most a million cells, else a
note and no densification). The calculation's values are then inserted in the
data as columns of kind `visual_calculation`, at their place among the fields.

| Part | Evaluated |
|---|---|
| Axes | `ROWS`, `COLUMNS`, `ROWPAGES` (the small multiples) and their combinations (`ROWS COLUMNS`, `ROWS ROWPAGES`…: one sequence, the last axis outermost); an axis the visual lacks is ignored; small multiples partition unless `ROWPAGES` is named |
| Reset | `NONE`, `HIGHESTPARENT`, `LOWESTPARENT`, an integer (absolute when positive, relative when negative), a field of the axis; on the axis's deepest level a relative reset (`LOWESTPARENT`, `-k`) never goes above the first level (on a one-level axis it restarts on every row), on a subtotal level it can reach the total (the engine, 2026-12-10); an absolute reset at or above its level restarts on every cell; a reset with `ORDERBY` or `PARTITIONBY` is refused (Learn's function pages) |
| Order | along each axis, by the grouping fields' values, or by their model sort-by column when they have one (a month name by its month number); `ORDERBY` of fields or expressions (`ASC`/`DESC`), ties broken by the axis order; `PARTITIONBY` of fields of the walked axes (another field: the calculation is refused, as the engine refuses it); `MATCHBY` is refused (the engine finds none of the visual's fields in the relation it walks, on any axis, 2026-12-10); blanks `DEFAULT`, `FIRST`, `LAST` |
| Window shortcuts | `RUNNINGSUM`, `MOVINGAVERAGE` (window size, include current), `PREVIOUS`, `NEXT` (steps), `FIRST`, `LAST` |
| Window functions | `OFFSET`, `INDEX` (1-based, negative from the end, 0 or blank: no cell), `WINDOW` (`ABS`/`REL` bounds, cut to the partition) as the table of `CALCULATE` and of the `X` functions; `RANK` (`SKIP`, `DENSE`), `ROWNUMBER` (1 on a total of the walked axes; a subtotal is ranked among the cells of its own level in its partition, as the engine does) |
| Lookups | `LOOKUP` (fields not filtered keep the current cell's values; `EXPLICIT`; with `INFERRED`, a field on the axis of a filtered field that has one value among the cells matching the filters takes that value instead of the current cell's), `LOOKUPWITHTOTALS` (fields not filtered are at their total); no matching cell: blank; several: an error |
| Navigation | `COLLAPSE`, `COLLAPSEALL`, `EXPAND`, `EXPANDALL` (scalar form, axis and levels, or fields), along `ROWPAGES` too (the cell across the small multiples, and back to each multiple's cells), `ISATLEVEL`, `RANGE` (as the table of `CALCULATE` and of the `X` functions) |
| Aggregations over the matrix | `SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `COUNTA`, `COUNTBLANK`, `DISTINCTCOUNT`, `COUNTROWS`, `SUMX`, `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`, `COUNTAX` |
| Scalars | arithmetic, comparison, `&`, `IF`, `SWITCH`, `DIVIDE`, `BLANK`, `ISBLANK`, `AND`, `OR`, `NOT`, `COALESCE`, two-argument `MIN`/`MAX`, `ABS`, `SQRT`, `INT`, `SIGN`, `EXP`, `LN`, `ROUND`, `POWER`, `MOD`, `VAR … RETURN` |
| Not evaluated | a model table as a window function's relation, any other function |

A calculation that is not evaluated keeps an empty column whose `reason` says why ("ORDERBY
[Nope]"); the visual's other values stay. An error in any cell (several cells where a lookup or a
field reference needs one, `MOD` by zero, a refused `MATCHBY` or `PARTITIONBY`, a reset with
`ORDERBY` or `PARTITIONBY`) fails the whole
calculation the same way, with the error as its reason: the engine fails the visual's query then,
and Desktop shows the visual in error, where BIcraft keeps the other columns. Division by
zero is blank, as in DAX. Rows beyond the visual's row limit are not in the matrix. Window
functions visit at most 20 million cells per calculation and positions are capped, so a long
axis or a huge position gives a reason, never an overflow. The semantics come from the Learn
pages of each function (`LOOKUP`, `LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`, `RANK`,
`ROWNUMBER` and the overview's Axis, Reset, OrderBy and PartitionBy sections). Checked against
Microsoft's engine on 2026-12-02 (Power BI Desktop 2.160.1151.0, `tests/visual_calculations`,
[dax-oracle.md](../dax-oracle.md) "Visual calculations"): a table with 18 calculations and a
matrix with 14 (running sums, previous and next, first and last, moving averages, `RANGE`,
`COLLAPSE`/`COLLAPSEALL`/`EXPAND`, `ISATLEVEL`, `RANK`, `ROWNUMBER`, `LOOKUP`,
`LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`, resets and the `COLUMNS` and `ROWS COLUMNS`
axes): every cell the visual shows agrees (240). The recording changed two rules: `RANK` and
`ROWNUMBER` are 1 on a total (Learn says blank), and the matrix is densified.

Checked again on 2026-12-10 (Power BI Desktop 2.160.1233.0, the model `trend.bim`): a two-column
table, two matrices, a column chart, a line chart with a legend, a column chart with small
multiples and one with a legend and small multiples, 94 calculations (`LOOKUP` with one or two
fields, `INFERRED`, no match; `LOOKUPWITHTOTALS`; `PARTITIONBY` on the walked axis and across
`ROWS COLUMNS`; `ORDERBY` of two fields, ascending and descending, and of a field of the other
axis; blanks `FIRST`, `LAST`, `DEFAULT` over densified cells; every reset form; `ROWPAGES`,
`ROWS ROWPAGES`, `COLLAPSE` along `ROWPAGES`), plus 16 calculations the engine refuses: every cell
agrees and each refused calculation has a reason. The recording changed four rules: a table's
columns are one level; relative resets on the deepest level; an error fails the calculation, a
lookup without a match is blank; `MATCHBY` is refused and `PARTITIONBY` takes only the walked
axes' fields.

`LOOKUP … INFERRED` (2026-11-24): Learn says the engine fills in the axis columns that the
supplied coordinates determine functionally (a day from a year, quarter and month). BIcraft reads
"determined" from the visual matrix itself: a field on the axis of a supplied field that holds a
single value among the cells matching the supplied values; a field on another axis, or one with
several values there, keeps the current cell's value as with `EXPLICIT`. A supplied value that
conflicts with the inferred one matches no cell (blank). `MATCHBY`: evaluated from 2026-11-24 to
2026-12-10 as a check that its fields single out the current cell; the engine refuses it instead
(above), so BIcraft refuses it too.

The small multiples (2026-11-27). Learn's reference treats `ROWPAGES` as one more axis: when a
visual has small multiples, the cells of each multiple form a page, and a function that walks
`ROWS` (the default) or `COLUMNS` stays inside the page, so a running sum starts again on each
multiple and `PREVIOUS` is blank on a multiple's first row. Naming `ROWPAGES` walks across the
multiples. The visual matrix also has levels without the small-multiple fields (evaluated like the
other missing levels when an expression navigates): `COLLAPSE(…, ROWPAGES)`, `COLLAPSEALL` and
`COLLAPSE` to a small-multiple field go up to the cell of the same row and column across every
multiple, `EXPAND` along `ROWPAGES` comes back down to the multiples' cells, `ISATLEVEL` of a
small-multiple field is false there, and `LOOKUPWITHTOTALS` puts a small-multiple field it is not
given at its total, as it does the other axes' fields.

## What Desktop sends (2026-12-10)

Read from the engine's query trace while Power BI Desktop 2.160.1233.0 opened reports BIcraft
wrote. Each visual with calculations is one query: the visual's grouped data, then a table with a
visual shape, one axis per visual axis (`rows`, then `columns`, then `rowpages` for the small
multiples), each with its groups, their sort order and `DENSIFY`; the calculations are columns of
that table. A table's columns are one group; a matrix has one group per field. A chart's groups
have a total only when a calculation needs one (a lookup, `COLLAPSE`), so a chart's own cells
are its leaves; the values of the cells a visual shows do not depend on the totals sent. The
recorded queries in `tests/visual_calculations` are BIcraft's simpler form of the same shape
(every group with its total). A chart with a legend and a value besides the calculation (the
calculation adds a second value) shows Desktop's error that the legend allows one value; hiding
the base value shows the calculation. BIcraft draws both (not compared further).

## Display

Tables, matrices and charts draw calculations as any other value. Hidden fields are dropped by
the renderer (`crates/render/src/data.rs`, `drop_hidden`) with their cells, totals, styles,
highlights and error bars; the snapshot keeps them, flagged `hidden`.

## Commands and UI

`visual.calculation.add {page, visual, expression, name?, role?, hidden?, force?, preview?}`,
`visual.calculation.set {page, visual, name, expression?, new_name?, hidden?, force?, preview?}` (the
`hidden` switch works on any field; a rename is refused while another calculation refers to
it) and `visual.calculation.remove {page, visual, name, force?}` (refused while referred to,
unless `force`). Slicers, text boxes, Q&A, key influencers, decomposition trees and script
visuals refuse calculations, as the Learn page lists. In the app, a visual's More options ›
New calculation opens the edit window (`crates/ui/src/viscalc_dialog.rs`): the visual's fields
with a switch to hide each, a name, the templates, the formula bar, and the visual matrix as
evaluated; Apply runs add or set, the bin runs remove. A field of the window's list dragged onto
the formula bar is inserted in brackets where it is dropped (a caret shows where); a field that
is not a calculation, clicked or Enter, is inserted at the formula's cursor (2026-12-10; text
only, no command).

`preview: true` (2026-11-27) checks and evaluates as the command would, then returns the result
with `data`, the data the visual would show, and changes nothing: no undo step, no journal line,
no new revision. The edit window uses it as a live preview: once the name and expression have
not changed for 400 ms it sends Apply's command with `preview`, shows the answer's data in the
visual matrix and its error under the formula bar ("Not applied"), in a polite live region; only
Apply changes the report.
