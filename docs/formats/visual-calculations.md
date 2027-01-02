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
| Reset | `NONE`, `HIGHESTPARENT`, `LOWESTPARENT`, an integer (absolute when positive, relative when negative), a field of a walked axis; the levels are those of the walked axes as one hierarchy, the last axis outermost (`ROWS COLUMNS`: the column fields, then the row fields; "Resets and hidden fields" below); on the hierarchy's deepest level a relative reset (`LOWESTPARENT`, `-k`) never goes above the first level (on a one-level axis it restarts on every row), on a subtotal level it can reach the total (the engine, 2026-12-10); an absolute reset at or above its level restarts on every cell; a reset with `ORDERBY` or `PARTITIONBY` is refused (Learn's function pages) |
| Order | along each axis, by the grouping fields' values, or by their model sort-by column when they have one (a month name by its month number), ascending, unless the visual is sorted by one of those fields: then in the visual's order (a sort by a measure leaves the axis order; "Sort and row limit" below, seen in Desktop); `ORDERBY` of fields (by the field's own values, not its sort-by column, as Desktop) or expressions (`ASC`/`DESC`), ties broken by the axis order; `PARTITIONBY` of fields of the walked axes (another field: the calculation is refused, as the engine refuses it); `MATCHBY` is refused (the engine finds none of the visual's fields in the relation it walks, on any axis, 2026-12-10); blanks `DEFAULT`, `FIRST`, `LAST` |
| Window shortcuts | `RUNNINGSUM`, `MOVINGAVERAGE` (window size, include current), `PREVIOUS`, `NEXT` (steps), `FIRST`, `LAST` |
| Window functions | `OFFSET`, `INDEX` (1-based, negative from the end, 0 or blank: no cell), `WINDOW` (`ABS`/`REL` bounds, cut to the partition) as the table of `CALCULATE` and of the `X` functions; `RANK` (`SKIP`, `DENSE`), `ROWNUMBER` (1 on a total of the walked axes; a subtotal is ranked among the cells of its own level in its partition, as the engine does) |
| Lookups | `LOOKUP` (fields not filtered keep the current cell's values; `EXPLICIT`; with `INFERRED`, a field on the axis of a filtered field that has one value among the cells matching the filters takes that value instead of the current cell's), `LOOKUPWITHTOTALS` (fields not filtered are at their total); no matching cell: blank; several: an error |
| Navigation | `COLLAPSE`, `COLLAPSEALL`, `EXPAND`, `EXPANDALL` (scalar form, axis and levels, or fields; over several axes each one moves the levels given), along `ROWPAGES` too (the cell across the small multiples, and back to each multiple's cells), `ISATLEVEL`, `RANGE` (as the table of `CALCULATE` and of the `X` functions) |
| Aggregations over the matrix | `SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `COUNTA`, `COUNTBLANK`, `DISTINCTCOUNT`, `COUNTROWS`, `MEDIAN`, `PRODUCT`, `GEOMEAN`, `STDEV.S`, `STDEV.P`, `VAR.S`, `VAR.P`, `PERCENTILE.INC`, `PERCENTILE.EXC`, their `X` forms, `CONCATENATEX`, `RANKX` (its value left out: the expression at the current cell) |
| Scalars | arithmetic, comparison, `&`, `IF`, `SWITCH`, `DIVIDE`, `BLANK`, `ISBLANK`, `AND`, `OR`, `NOT`, `COALESCE`, two-argument `MIN`/`MAX`, `IN` a list of values, `IFERROR`, `ISERROR`, `VAR … RETURN`, and every function of values alone the evaluator has: dates and times (`DATE`, `YEAR`, `EDATE`, `DATEDIFF`, `WEEKNUM`…), texts (`FORMAT`, `LEFT`, `SEARCH`…), mathematics, conversions and type tests, finance, distributions ("Types" below) |
| Not evaluated | a model table as a window function's relation, any other function (what reads the model's columns, filters or tables: `SELECTEDVALUE`, `HASONEVALUE`…) |

A calculation that is not evaluated keeps an empty column whose `reason` says why ("ORDERBY
[Nope]"); the visual's other values stay. An error in any cell (several cells where a lookup or a
field reference needs one, `ERROR`, `MOD` by zero, a refused `MATCHBY` or `PARTITIONBY`, a reset
with `ORDERBY` or `PARTITIONBY`) fails the whole calculation the same way, with the error as its
reason, and since 2026-12-13 puts the whole visual in error, as Desktop shows it ("What Desktop
shows" below): the data also gets `error: {kind: "visual_calculation", name, reason}` (the first
such calculation), and the renderer draws the visual's error state instead of its data. The
other columns stay in the data for agents and the edit window. Division by zero is infinite, written
as a measure's is, and fails nothing. The rows past the visual's row limit are in the matrix too ("Sort and
row limit" below). Since 2026-12-13 a window function's partitions are found and ordered once
per level of the matrix and call, ranks read from the order, and sums kept running along each
partition, so `RUNNINGSUM`, `MOVINGAVERAGE`, `PREVIOUS`, `NEXT`, `FIRST`, `LAST`, `OFFSET`,
`INDEX`, `RANK`, `ROWNUMBER`, `RANGE`, `WINDOW` (with `SUM`, `AVERAGE`, `COUNT`, `COUNTA`, `SUMX`,
`AVERAGEX`, `COUNTX` and `COUNTROWS` over it) and `COLLAPSE`/`EXPAND` take time linear in the
rows, n log n with the ordering. A sum of cells is the double nearest to their exact sum, as a
measure's is ([G772](../history/gaps-done.md#g772-sums-of-doubles-what-is-left-2026-12-24-closed-2027-01-01)): a window of
more than 1,024 cells is the difference of two running sums along the walk, held without an
error, and gives the same bits as its cells added one by one. A calculation visits at most
64 million cells and positions are capped, so a huge position, or what is still visited per cell
(an `ORDERBY` expression under `VAR`), gives a reason,
never an overflow. `LOOKUP` finds its rows in an index of the level by the fields it names
(`preview_viscalc_found.rs`), for values of the kind each field holds, and `MIN` and `MAX` over a window of more than 1,024 cells are read from
the least and the greatest of each run of 2, 4, 8… cells of its partition. The semantics come from the Learn
pages of each function (`LOOKUP`, `LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`, `RANK`,
`ROWNUMBER` and the overview's Axis, Reset, OrderBy and PartitionBy sections). Checked against
Microsoft's engine on 2026-12-02 (Power BI Desktop 2.160.1151.0, `tests/visual_calculations`,
[dax-oracle.md](../dev/dax-oracle.md) "Visual calculations"): a table with 18 calculations and a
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

### Whole numbers past 2^53 (2026-12-23, G324)

A whole number of 9·10^15 or more is held by its 64 bits (`V::Whole`), as the evaluator holds it
([engine.md](../dev/column-store.md#whole-numbers-past-a-double): the choice and the rules of
the operators). Identifiers of 17 to 19 digits that share their nearest double are two members of an axis, two keys
of an order and two values of a lookup, and sums of whole numbers are exact.

- Such numbers come from the visual's data, whose JSON keeps their digits. `+`, `-`, `*`, `ABS`, `INT`, `ROUND` and
  the change of sign of one are the evaluator's own functions; `MOD` follows the same rule.
- A sum is kept twice, as doubles and in 128 bits (`Sum`), along a partition from the first cell where a double
  may not hold it (`Running`); the exact one is used when its numbers are whole. A window's sum is the
  difference of two exact ones.
- A small number does not say whether it is whole or decimal: where it matters, the types tell. Those of the
  fields come from the model (`general::whole_fields`), those of a query's table with a visual shape from its
  columns' types (`shaped_table`, `crates/engine/src/dax_query.rs`), those of an expression from its functions
  (`is_whole`), variables and earlier calculations included, in a long sum as in a short one.

Ordinary numbers keep their path and their speed. `viscalc_micro` (eight calculations over 50,000 members, whole
and decimal; Linux, a release build without link-time optimisation; the build before and this one run by
turns, eight times each, the best time of each) takes 0.96 to 1.09 times the time before, 1.02 on average, and by
the medians 0.83 to 1.25, 1.00 on average: the machine's own noise.

## Sort and row limit (2026-12-13)

Sources: Learn's pages of `RUNNINGSUM` and `PREVIOUS` (the `orderBy` parameter), of `OFFSET` and
`WINDOW` (`orderBy` omitted), and the overview's "Considerations and limitations"; then Power BI
Desktop 2.160.1233.0 (Store, French UI), 2026-12-13: the synthetic project of `cargo xtask
oracle-gen settle` (tables `Reg` of six regions in two groups and two categories, `Mon` of six
months sorted by their number, `Keys` of 1,200 keys; pages Sorted, SortBy, RowLimit and Lookup),
opened and refreshed in Desktop, each table's and matrix's cells read from the page DOM with
`oracles/render-oracle/cells.mjs`. The cells are recorded in
`crates/engine/tests/visual_calculations/desktop_shown.json` and checked by
`calculations_match_what_desktop_shows` (every recorded cell agrees).

- **A visual sorted by a measure** (a table and a matrix of Region and Total, sorted by Total,
  descending, so E, F, C, D, A, B): `RUNNINGSUM([Total])`, `PREVIOUS([Total])`, `FIRST([Total])`,
  `RANK()` and `ROWNUMBER()` without `ORDERBY` walk the regions A to F, the grouping column
  ascending, as Learn's pages say (E's running sum is 292, A's 35). BIcraft agreed.
- **A visual sorted by its grouping column** (the same table and matrix sorted by Region,
  descending): the walks follow the visual's order, F to A (F's running sum 92, A's 384; A ranks
  6). A table of Group and Region sorted by Region, descending, walks F, E, D, C, B, A across the
  groups: the sort field comes first, before the table's other grouping columns. BIcraft walked A
  to F; now a walk without `ORDERBY` orders by the visual's sort fields that are grouping fields
  of its axes: on a table they come first in their direction, on a matrix they keep their level
  and take their direction (`Matrix::walk_order`). A sort by a measure stays out of the walks.
- **`ORDERBY` of a column with a sort-by column** (Month, sorted by MonthNo):
  `RUNNINGSUM([MTotal], ORDERBY([Month]))` walks the month names alphabetically (Apr 40, Feb 60,
  Jan 70, Jun 130, Mar 160, May 210), `PREVIOUS([Month], ORDERBY([Month]))` gives Jan's
  previous as Feb, and `ROWNUMBER(ORDERBY([Month], DESC))` numbers May 1 to Apr 6: `ORDERBY` of a
  field orders by the field's own values, not its sort-by column. Without `ORDERBY` the axis
  follows the sort-by column (`RUNNINGSUM([MTotal])` Jan 10 to Jun 210). BIcraft had ordered
  `ORDERBY` by the sort-by column since earlier on 2026-12-13 (its reading); it now orders by the
  values, and keeps the sort-by order for the axis.
- **Rows past the row limit** (a table and a matrix of 1,200 keys sorted by KTotal, descending,
  so K1200 first): `RUNNINGSUM([KTotal])` at K1200 is 720,600 (every key), `FIRST([Key])` is
  K0001 and `ROWNUMBER()` 1,200: the calculations see every row of the visual, the ones Desktop
  has not loaded included. BIcraft agreed: the preview shows the first rows
  (`SnapshotLimits::data_rows_per_visual`, `truncated` and `total_rows` say what is left out),
  and the calculations of those rows see every row of the visual. Since 2026-12-23 the matrix
  holds every row of the visual's result (up to 5,000,000 of them, 1,000,000 before) and of a
  matrix's subtotal levels, read from the columns the result is held as, eight bytes a cell
  ([render.md](../dev/render.md#results-past-a-million-rows)), those that "Show value
  as" divides included, and the window functions walk them in linear time (above). A larger visual is
  refused: a calculation is never made of a part of the rows. A level that would take more than
  5,000,000 cells once densified is not densified, and the data's `visual_calculations_notes` and the
  visual's `note` say so.
- **`LOOKUP` and `LOOKUPWITHTOTALS` on a matrix with subtotals** (rows Group › Region, expanded,
  columns Category X and Y, row and column subtotals): `LOOKUP([Total], [Category], "X")` gives
  each row's X value in every column, its subtotal and total rows included (G1 100, the total
  210); `LOOKUPWITHTOTALS([Total], [Category], "X")` gives X's grand total (210) in every cell;
  `LOOKUPWITHTOTALS([Total], [Region], "A")` gives A's total over every category (35) in every
  cell, its X column included; `LOOKUP([Total], [Group], "G1")` gives G1's value on G1's rows,
  on G2's subtotal and on the total row, and blank on G2's regions (no G1 cell has them).
  BIcraft agreed in every cell.

## Resets and hidden fields (2026-12-13)

Sources: Learn's overview (Axis, Reset) and function pages; Power BI Desktop 2.160.1233.0 (Store)
as a black box on 2026-12-13: a synthetic report (`cargo xtask oracle-gen viscalc`, the model
`tests/visual_calculations/resets.bim`) opened in Desktop, each calculation's query run on its
engine (`oracles/interaction-oracle/replay.ps1 -Queries`), and the matrices Desktop drew.

The engine accepts every reset without `ORDERBY` or `PARTITIONBY`: absolute 1 and 2, -1, -2,
`HIGHESTPARENT`, `LOWESTPARENT`, a field, `NONE`, on `ROWS`, `COLUMNS`, `ROWS COLUMNS`, `COLUMNS
ROWS` and `ROWS ROWPAGES`, for `ROWNUMBER`, `RANK` (also with blanks `LAST`), `OFFSET`, `INDEX`,
`WINDOW`, `RUNNINGSUM`, `MOVINGAVERAGE`, `PREVIOUS`, `FIRST` and `LAST`. It refuses every reset
combined with `ORDERBY` or `PARTITIONBY` (as Learn says), an empty positional argument, and a
`RUNNINGSUM` argument after the reset. `COLLAPSE`, `COLLAPSEALL`, `EXPAND` and `EXPANDALL` over
`ROWS COLUMNS`, `COLUMNS ROWS`, `ROWS ROWPAGES` and `ROWPAGES ROWS`, with or without levels, are
accepted. What the engine's results show, on a matrix with two row levels (Category, Product) and
one column level (Region), and on a column chart with small multiples:

| Rule | Engine |
|---|---|
| Hierarchy of several axes | one hierarchy, the last axis outermost, as the walk: `ROWS COLUMNS` is Region, Category, Product; `COLUMNS ROWS` is Category, Product, Region; `ROWS ROWPAGES` is the small multiple, then the axis |
| Absolute reset `k`, `HIGHESTPARENT`, a field | partition by the first `k` levels of that hierarchy (a field: down to its level) that the cell's level keeps; a level the cell is at the total of does not partition |
| Relative reset `-k`, `LOWESTPARENT` | partition by the cell's kept levels but the `k` deepest; a level the cell is at the total of is not counted; on a cell that keeps every level, at least the first |
| `COLLAPSE`, `EXPAND` over several axes | each axis named moves the levels given (one by default), up or down within its own hierarchy, stopping at its total or its deepest level: `COLLAPSE` over `ROWS COLUMNS` on a product and region cell gives the category's total over all regions |
| `COLLAPSEALL`, `EXPANDALL` over several axes | every axis named to its total or its deepest level |

BIcraft followed the first axis named for resets and took the levels of a navigation off the last
axis first; it now follows the table. Recording: 20 queries on `resets.bim` (a matrix holding 64
calculations, a column chart with small multiples holding 10, and 18 calculations the engine
refuses, one query each), 2,598 cells; before the change 670 differed.

**Hidden grouping fields.** Desktop draws a matrix whose row field (Category) or column field
(Region) is hidden from the visual (`"hidden": true` on its projection, the same file) exactly as
if it were not hidden: its row headers and column headers stay. The preview now leaves a matrix's
row and column grouping fields unhidden in the data it hands the renderer (the snapshot's field
list keeps the flag); a hidden value or calculation is still dropped.

Seen, not compared: Desktop drew the calculations' values with two decimals ("1,00" in French)
under a measure formatted `0.##`.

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
the base value shows the calculation. BIcraft does the same since 2026-12-13 (below).

## Queries with a visual shape (2026-12-23)

Sources: Learn's *Virtual Table* (learn.microsoft.com/dax/virtual-table-statement-dax: the syntax,
the meaning of `GROUP`, `TOTAL` and `DENSIFY`, an example with its result) and *Virtual Column*
(learn.microsoft.com/dax/virtual-column-statement-dax: a column defined over such a table is a visual
calculation); the engine's answers recorded in `tests/visual_calculations`.

`dax.validate_query` and `dax.evaluate` take `TABLE name = table WITH VISUAL SHAPE`, then one or more
`AXIS`, then `DENSIFY "name"` or not (`crates/dax/src/parser.rs`, `visual_shape`; the names are
checked by `check_shape` in `query.rs`):

| Part | Read as |
|---|---|
| `AXIS ROWS`, `COLUMNS`, `ROWPAGES` | the axes of the visual matrix, in any case and order, each once |
| `GROUP [a], [b] TOTAL [t]` | one level of the axis, of two fields; `[t]` is true on the rows where it is rolled up. Without `TOTAL` (the page requires it, Desktop leaves it out for a chart) the level has no total |
| `ORDER BY [a] DESC, [b]` | the order the calculations walk the axis in. The columns are the axis's; a tie between two members is refused, since the page gives it no order |
| `DENSIFY "d"` | adds a row for every combination of the axes' members, totals included, the table lacks; `[d]` is true on those rows, whose other columns are blank |
| `COLUMN name[c] = …` | a visual calculation: the fields are the table's columns and the other calculations, in any order. User-defined functions are expanded first; the model and the query's variables are not seen |

The result has the calculations first, then the table's columns, then `DENSIFY`'s, each named
`name[column]`, as the engine returns them. A row that keeps a group inside a rolled-up one is on no
axis: `DENSIFY` leaves it out, as the engine did (`tr-matrix2`); without `DENSIFY` it is refused when the
table has a calculation. Without a calculation the clause only adds `DENSIFY`'s rows, so such a row, or two rows for the same
members, stay as they are. The columns are arguments of any function that takes one (`MAX(name[column])`). A calculation that fails, or that BIcraft does not evaluate, fails the query. Values keep their
types ("Types" below). A shape is densified to at most a million rows. What the page
leaves open is listed in [G318](../gaps-open.md#g318-queries-with-a-visual-shape-2026-12-23).

## The evaluator's rules (2026-12-24, G378)

An expression means in a visual calculation what it means in a measure: both are DAX
([Visual calculations overview](https://learn.microsoft.com/power-bi/transform-model/desktop-visual-calculations-overview)).
So the scalar functions, conversions and comparisons are the evaluator's own functions, whose rules were checked against
the engine ([dax-functions.md](dax-functions.md)), and two tests compare each of them with the same measure
(`preview_viscalc_whole_tests.rs`), beside the random one:

- A blank: 0 for `ROUND`, `MOD` and `SQRT`, and beside a number in two-argument `MIN` and `MAX`; 1 for `EXP`; blank for
  `ABS`, `INT`, `SIGN`; a case of its own in `SWITCH`, not 0. Two blanks joined by `&` are blank.
- A division by zero is infinite (`[a] / 0 > 1` is true), and written so since 2026-12-29, as Desktop writes that of a measure (G1086); `DIVIDE` gives its alternate result.
- `COUNT` and `COUNTX` count every value that is not blank, texts included; `SUMX`, `AVERAGEX`, `MINX`, `MAXX` and
  `COUNTX` refuse truth values.
- Errors, which put the visual in error: `SQRT` of a negative number, `LN` of what is not positive, a `POWER` that
  is no number, `MOD` by zero or blank, a truth value compared with a number.
- A text: `TRUE`/`FALSE`, 15 significant digits. One compared with a number, or one that writes no number summed, is
  an error, as in a measure.

## Types (2026-12-24, G544)

Sources: the evaluator's rules, checked against the engine ([dax-functions.md](dax-functions.md)); Learn's *Visual
calculations overview* for what a calculation is. Nothing here was observed in Desktop.

A value keeps its type in a visual calculation: it is the evaluator's own (`general::V`), held in eight bytes a cell
(`preview_viscalc_cells.rs`).

- **Dates and times** are dates: `[Date] + 1` is one, the difference of two too (an interval counted from 1899-12-30,
  as in a measure), `[Date] & ""` is written in the model's culture, a comparison with a number compares numbers. The data
  writes a time to the second; a calculation sees all of it, in the totals too.
- **Currency** is held in 1/10 000: `+`, `-`, `*`, `/`, `ROUND`, `DIVIDE` and sums round to four decimals where a
  measure does, and a sum of them is exact. The type is the field's, told from the model; "Show value as" makes a share
  a decimal number. A Currency value divided by 0 is an error, as in a measure.
- **Whole numbers** past 2^53, truth values, blanks and texts: as above.
- **Functions.** A function of values alone is the evaluator's, called with the values of its arguments
  (`preview_eval_calculated.rs`), so `FORMAT` and `DATEDIFF` mean what they mean in a measure. So are `MEDIAN`, `PRODUCT`,
  `STDEV.S` and their like, over the cells.
- **The types of expressions** (is a small number whole or decimal?) are those the evaluator tells for a measure
  (`Evaluator::types`), variables and earlier calculations included.
- **The result.** The data's column says `dateTime` for a calculation of dates (`string` before), so that every reader of
  the data formats, sorts and exports it as a date; numbers stay `double`, and are written as a
  measure's are (`5`, not `5.0`). In a calculation of dates, a number is a date too: a blank date plus 1 is 1 for the
  evaluator ([G611](../history/gaps-done.md#g611-a-measure-of-dates-mixes-dates-and-numbers-2026-12-24-closed-2026-12-31)). A sum of dates has numbers alone.
- **In a query** (`COLUMN` of a visual shape) the same: a calculation of dates joined to a text, or whose type cannot be
  told, was refused.

**Sort and conditional formats.** A saved sort that names a calculation orders the rows by its values, ties by the
grouping fields, as a sort by a measure does: a matrix's groups, and members cut in pieces by columns, a legend or small
multiples, follow their value whole (the calculation at their level). A rule of a cell's background, font, data bars, icon… may read a
calculation or format one; the rule names it by the visual's own reference (`SelectRef`, the form Desktop writes for a
matrix's rules) or by its expression. Both are read from the report; what Desktop writes for a calculation was not
seen, and no command writes them yet ([G610](../gaps-open.md#g610-sorts-and-conditional-formats-by-a-visual-calculation-2026-12-24)).

Tests (`preview_viscalc_types_tests.rs`): each scalar function and operator over dates, times, Currency, truth values and
texts beside the same measure, on rows, subtotals and total; each aggregation beside the iterator over the members;
random calculations of every type over tables, matrices and small multiples, with a reset, across the columns, over
hidden fields, in four cultures (`BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`); and
a calculation of each type sorted, coloured and exported beside the measure of the same values.

## What Desktop shows (2026-12-13)

`cargo xtask oracle-gen charts` (page Calcs: a table Region, Calc Total and one calculation VC,
four regions; column charts of the same) opened in Power BI Desktop 2.160.1233.0 (Store, French
UI), captured with `oracles/render-oracle/capture.mjs`, the error details read from Desktop's
dialog page (its DOM text). Only the kind of each message is recorded here, not its wording.

| Visual | Calculation | Desktop |
|---|---|---|
| Table | `RUNNINGSUM([Calc Total])` | drawn (control) |
| Table | `IF([Region] = "C", ERROR("x"), [Calc Total])`: an error in one cell | the whole visual in error: no rows, an error icon, a data-retrieval message and a link to the details, which name the visual calculation and pass on the error's text and position |
| Table | `ERROR("x")`: an error in every cell | the same |
| Column chart | the one-cell error above | the same |
| Column chart with a legend (Category) | `RUNNINGSUM([Calc Total])`, a second value | the whole visual in error: the Legend well has too many fields, remove some |
| Column chart without legend | `RUNNINGSUM([Calc Total])` | drawn, two series |
| Table | `DIVIDE([Calc Total], IF([Region] = "C", 0, 1))` | drawn, C's cell blank |

So one cell's error fails the whole visual, whatever the visual. BIcraft now adds `error` to
the visual's data in these cases: `{kind: "visual_calculation", name, reason}` for a calculation
with an error in a cell, `{kind: "legend_values", reason}` for a cartesian chart with a field in
its legend (`Series`) and two values or more shown in `Y` (fields or calculations, hidden ones
left out, so hiding the base value draws the chart). A measure DAX gives an error for fails the visual the
same way (G597), in a cell or in a total the visual shows: `{kind: "measure", name, reason, why, cause?}`, `why` being
DAX's error and `cause` (`too_large`, `by_zero`) the ones the UI words in its language; `kind: "value"` for an
aggregated column. The data's `status` is then `error` and it holds no rows. The renderer draws the visual's error state
(a crossed circle, "This visual can't show its data" and the kind's detail, with a measure's name and why, BIcraft's own words
through the UI strings `visual_error`, `visual_error_calculation`, `visual_error_legend`) and
reports the visual's status as `error` with the reason. Desktop draws its error panel dark; BIcraft
keeps the theme's background.

## Display

Tables, matrices and charts draw calculations as any other value. Hidden fields are dropped by
the renderer (`crates/render/src/data.rs`, `drop_hidden`) with their cells, totals, styles,
highlights and error bars; the snapshot keeps them, flagged `hidden`. A matrix's row and column
grouping fields are the exception: the preview leaves their columns unflagged, so they are drawn as
if they were not hidden, as Desktop draws them ("Resets and hidden fields" above).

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
