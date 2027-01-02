# DAX function catalog

`crates/dax/src/catalog/` holds a typed `Signature` (vocabulary in `crates/dax/src/types.rs`) for
every DAX function. `functions::signature(name)` returns it (case-insensitive, binary search over a
sorted index); `functions::lookup` (argument counts), `declares_columns` and `is_keyword_argument`
are derived from it.

Engine checked: Power BI Desktop (Store) **2.158.1304.0**, local Analysis Services instance,
2026-10-13. Public reference checked: learn.microsoft.com DAX function reference table of
contents, same day.

Sources: the public DAX reference, the engine's `MDSCHEMA_FUNCTIONS` DMV and black-box probes of
the engine of Power BI Desktop 2.158. Every verdict is an engine answer. Detailed provenance is
kept privately by the maintainers.

## Coverage

| Source | Functions |
|---|---|
| Public DAX reference (all categories, `DISTINCT` counted once) | 460 |
| Engine `$SYSTEM.MDSCHEMA_FUNCTIONS`, DAX rows (`ORIGIN` 3 and 4; `ORIGIN` 1 is MDX) | 470 |
| **Catalog (union)** | **472** |

- In the reference but not in the DMV: `TEXTCONTAINS`, `TEXTSIMILARITY`. The engine still knows
  them (argument-count probe: 2 to 3), it just does not list them.
- In the DMV but not in the reference (12): the visual-calculation functions documented with Power
  BI visual calculations (`COLLAPSE`, `COLLAPSEALL`, `EXPAND`, `EXPANDALL`, `FIRST`, `ISATLEVEL`,
  `LAST`, `NEXT`, `PREVIOUS`; category `visual calculations`) and three functions the DMV lists
  that the reference does not document and that visuals generate (`NATURALJOINUSAGE`,
  `SAMPLEAXISWITHLOCALMINMAX`, `TOPNSKIP`; the catalog files them under `undocumented`).

Per category (the reference's categories, lower-case):

| Category | Count | Category | Count |
|---|---|---|---|
| aggregation | 22 | math and trig | 49 |
| date and time | 24 | other | 6 |
| filter | 31 | parent and child | 5 |
| financial | 51 | relationship | 4 |
| info (`INFO.*`) | 72 | statistical | 44 |
| information | 45 | table manipulation | 30 |
| logical | 15 | text | 21 |
| time intelligence | 41 | visual calculations | 9 |
| undocumented | 3 | | |

No function is flagged `deprecated`: the current reference marks none (the only "deprecated"
mentions are result columns of `INFO.STORAGETABLES`/`INFO.TABLESTORAGES`, and "not recommended"
notes on time-intelligence functions apply to visual calculations only).

## Engine comparison

**Function list.** `SELECT * FROM $SYSTEM.MDSCHEMA_FUNCTIONS` over ADOMD.NET
(the ADOMD.NET client shipped with Desktop, `Locale Identifier=1033` so
parameter names come back in English instead of the UI language). Each row has a nested
`PARAMETERINFO` rowset with `NAME`, `OPTIONAL`, `REPEATABLE`, `REPEATGROUP` and `SKIPPABLE`; the
catalog's parameter names are those names in snake_case, optional/repeating flags follow them.

**Argument counts.** For each of the 472 functions, `EVALUATE {F()}` and `EVALUATE {F(1,…)}` with
40 and 41 arguments; the engine answers "Too few arguments … minimum argument count is N" and
"Too many arguments … maximum argument count is N" before any type check, so min and max can be
read off. No count error at 40 arguments means variadic. The results are the `ENGINE` table in
`catalog/tests.rs`; the test requires `functions::arity(signature)` to equal them.

- 467 of 472 match exactly.
- 5 deliberate deviations (listed in the test with reasons):
  - `TRUE`, `FALSE` (`TRUE(1)` is a syntax error) and `NOT` (operator form): probe artifacts.
  - `USERNAME`: the engine ignores extra arguments; the catalog keeps the documented 0.
  - `RANK`: resolved by shape, so the engine reports "argument unused" instead of a count; the
    catalog keeps the documented 7 parameters.
- `SUMMARIZECOLUMNS` (engine min 1), `GROUPBY` and `SUMMARIZE` (engine min 2) used to deviate:
  their sections are all optional, yet the engine wants one argument in them. `Signature::min_args`
  now carries that minimum (2026-10-13, G19).

Shape checks run the same way (`EVALUATE <expr>`): `IF`, `IF.EAGER`, `SWITCH`, `IFERROR` and
`COALESCE` cannot return tables; `EVALUATEANDLOG` and `DISTINCT` accept table expressions,
`VALUES` only a table or column reference; `TOPN` accepts `0`/`TRUE` as sort orders.

## Conventions

**Parameter layout.** `params[..repeat_from]` is a fixed prefix. `params[repeat_from..]` starts
with the *repeating unit*, the run of params with `repeating: true`, repeated as a whole; it may
be followed by a non-repeating *tail* that comes after the last repetition:

| Function | Prefix | Unit | Tail |
|---|---|---|---|
| `SWITCH` | `expression` | `value, result` | `else?` |
| `LOOKUPVALUE` | `result_column` | `search_column, search_value` | `alternate_result?` |
| `CALCULATE` | `expression` | `filter?` | |
| `TOPN` | `n, table` | `order_by?, order?` | |
| `DATATABLE` | | `name, data_type` | `data` |
| `LINEST` | `column_y` | `column_x` | `const?` |

- The unit is mandatory (one occurrence at least) iff it contains a required param. Optional
  params inside the unit may be left out of any occurrence (`TOPN`'s `order`); arguments are then
  matched by shape (a sort keyword is not an expression).
- Outside the unit, optional params are trailing. Exceptions, matched by shape: `WINDOW`
  (`from_type`/`to_type` are `ABS`/`REL` keywords before the required `to`), `COLLAPSEALL` and
  `EXPANDALL` (the engine marks `expression` optional, `axis` required), `ROLLUPADDISSUBTOTAL` and
  `ROLLUPISSUBTOTAL` (an optional grand-total filter table before the group-by columns).
- Multi-section functions keep their params in one unit of optional params, in engine order, and
  `Param::group` gives each the engine's repeat group (`REPEATGROUP` of `MDSCHEMA_FUNCTIONS`):
  `SUMMARIZECOLUMNS` (`group_by_column` 1, `filter_table` 2, `name`/`expression` 3), `SUMMARIZE`
  and `GROUPBY` (`group_by_column` 1, `name`/`expression` 2), `ADDMISSINGITEMS`
  (`show_all_column` 1, `group_by_column` 2, `filter_table` 3). Every other param has group 0.
  The type checker matches these arguments by shape, not by position.
  `SAMPLEAXISWITHLOCALMINMAX`'s second repeating section (`dynamic_series`, which the engine
  lists without a group) is kept as a single param.
- Arity: `min` = `Signature::min_args` when set (the multi-section functions), else the number of
  required params (a mandatory unit counts once); `max` = number of params, or none when the
  signature repeats.

**Kinds.**
- Numbers are `Scalar(Decimal)` (any number); `Scalar(Integer)` where a whole number is expected
  (counts, positions, `basis`, `frequency`). Implicit DAX conversions still apply.
- `RowExpression` for arguments evaluated in a row context the function creates (`SUMX`
  expression, `FILTER` condition, `ADDCOLUMNS`/`SELECTCOLUMNS` expressions, `TOPN`/`ORDERBY`
  order-by expressions, `FIRSTNONBLANK` expression). `SUMMARIZE`/`SUMMARIZECOLUMNS`/`GROUPBY`/`ROW`
  expressions are plain scalars.
- `Filter` for `CALCULATE`/`CALCULATETABLE` filters and the `filter` param of the time-intelligence
  totals and balances; `KEEPFILTERS` takes a `Filter`.
- `NewColumnName` for the string literals that name new columns; `declares_columns` is "has a
  `NewColumnName` param".
- `Keyword(set)` for bare keywords: sort order (`ASC`/`DESC`; the engine also accepts
  `0`/`FALSE`/`1`/`TRUE`), ties (`SKIP`/`DENSE`), intervals, `DATEDIFF` intervals, cross-filter
  directions, blanks (`DEFAULT`/`FIRST`/`LAST`), `WINDOW` bound types, visual axes, data types,
  `DATEADD` extension/truncation, `DATESINPERIOD` end behavior, `TEXTCONTAINS` match modes,
  `NAMEOF` component/escaping, `LOOKUP` associated-columns behavior. `is_keyword_argument` is the
  union of all sets plus the keywords of `Any` params (`ROWS`, `COLUMNS`, `NONE`, `LOWESTPARENT`,
  `HIGHESTPARENT`).
- `Dates` for time-intelligence `dates` (a date column, a one-column table of dates with a model
  lineage, or a calendar reference), `Calendar` for calendar references, `MeasureRef` for measure
  references (`DETAILROWS`, `ISSELECTEDMEASURE`), `TableOrColumn` for `DISTINCT`, `Relation` for a
  window function's relation, `OrderBy`/`PartitionBy`/`MatchBy` for the window clauses, and
  `KeywordOrScalar` for sort orders (`ASC`/`DESC` or `0`/`1`/`FALSE`/`TRUE`). These kinds were
  added on 2026-10-13 (G19; additive to `types.rs`).
- `Any` where the vocabulary still has no exact kind: visual-calculation `reset`, the first
  argument of `MIN`/`MAX` (a column, or a scalar in the two-argument form),
  `SAMPLEAXISWITHLOCALMINMAX`'s axis and measures.

**Returns.**
- `SameAsArg`/`CommonOfArgs` indices are *parameter* indices. Every argument bound to a repeating
  param counts (`SWITCH` is `CommonOfArgs([2, 3])`: every `result` plus `else`), and omitted
  arguments are ignored (`MAX` is `CommonOfArgs([0, 1])`).
- `Fixed(Unknown)` for calls that are not values: filter modifiers only valid in `CALCULATE`
  (`USERELATIONSHIP`, `CROSSFILTER`, `REMOVEFILTERS`, `ALLCROSSFILTERED`), the `ORDERBY`/
  `PARTITIONBY`/`MATCHBY` clauses, the `ROLLUP*` group-by modifiers and `NATURALJOINUSAGE`.
- `Fixed(Scalar(Variant))` when the type depends on runtime values or on a keyword argument
  (`CONVERT`, `SELECTEDMEASURE`, `PATHITEM`, `BLANK`, `ERROR`, `EXTERNALMEASURE`).

## ALL and REMOVEFILTERS over several columns

`ALL`, `ALLNOBLANKROW`, `ALLSELECTED` and `REMOVEFILTERS` given more than one column take
columns of one table only. Power BI Desktop 2.160.1151.0 refused a measure using
`REMOVEFILTERS(T1[A], T2[B])` (columns of two related tables) when a table visual evaluated it:
the visual showed an error whose details named the measure, the position in the model's DAX
script and this rule. The DAX validator reports it as the error `columns-of-one-table` on the
first column from another table (`crates/dax/src/typecheck.rs`); a measure that needs both
filters removed writes one `REMOVEFILTERS` per table.

As tables (2026-12-24, G458): `ALLSELECTED` of one or several columns is their values, or existing
combinations, that the visual's or query's outer filters leave
([ALLSELECTED](https://learn.microsoft.com/dax/allselected-function-dax)); `ALLNOBLANKROW` leaves out the
blank row that unmatched rows of another table add, and keeps the table's own blanks
([ALLNOBLANKROW](https://learn.microsoft.com/dax/allnoblankrow-function-dax)); `REMOVEFILTERS` and `ALLCROSSFILTERED`
are no tables and an error there. What is not observed is in
[G545](../history/gaps-done.md#g545-two-readings-of-the-all-functions-not-observed-2026-12-24-closed-2027-01-01).

## VALUES, ALL and ALLNOBLANKROW take a reference

Power BI Desktop 2.161.732.0 (Store), 2026-12-17: DAX queries we wrote (`cargo xtask oracle-gen
daxmore`) run on the engine of a model we generated, through the public ADOMD.NET client;
recorded in `crates/engine/tests/desktop/dax_text_more.json`. `VALUES`, `ALL` and
`ALLNOBLANKROW` took a model table's name (quoted or not), a table a query defines with `DEFINE
TABLE`, or a column, and refused, in a query as in a measure, a table expression (`FILTER`,
`ALL`, `SUMMARIZE`, `VALUES`, `DISTINCT`, `CALCULATETABLE`, `TOPN`, `SELECTCOLUMNS`, a table
constructor) and a variable, even one holding a model table (`VAR t = Pairs RETURN VALUES(t)`);
`DISTINCT` took each of these. The DAX validator reports the expression or the variable as the
error `table-ref-expected` (a constructor as `column-ref-expected`), so `dax.evaluate` refuses
the query as Desktop did; `DISTINCT` is the form that takes a table expression.

## Column variations (auto date/time)

With auto date/time on, Desktop gives every date column a TMSL `variations` entry
(`{name, relationship, defaultHierarchy: {table, hierarchy}, isDefault}`) pointing, through a
relationship from the column (`joinOnDateBehavior: datePartOnly`), to a hidden
`LocalDateTable_<guid>` (columns `Date`, `Year`, `MonthNo`, `Month`, `QuarterNo`, `Quarter`, `Day`;
hierarchy `Date Hierarchy`; `showAsVariationsOnly`). DAX reads `'Sales'[OrderDate].[Year]` as a
column of that table. Observed on the engine of Desktop 2.158.1304.0 (private instance, a model
built that way; corpus category `variations` of the DAX oracle):

| Rule | Engine behavior |
|---|---|
| Syntax | `<column reference>.[<name>]`; spaces around `.` allowed; `.Name` without brackets and a second level (`.[Date].[Year]`) are syntax errors; `[Col].[Year]` without a table works |
| Name resolution | `<name>` is a **column** of the variation's table (the relationship's other end), case-insensitive: `[MonthNo]`, `[QuarterNo]` and `[Date]` resolve although they are not hierarchy levels, and a level renamed `Yr` is not found (`[Yr]` fails, `[Year]` still works) |
| Errors | unknown name → "variation column not found"; a column without variations (a non-date column, a date column without auto date/time, the local table's own `Date`) → "cannot be used with a variation"; a measure → "variation notation cannot be used for a measure" |
| Type | the target column's type (`[Year]` int64, `[Month]` string, `[Date]` dateTime) |
| Aggregation | `MAX('Sales'[OrderDate].[Day])` aggregates the whole local date table (31), not only dates present in `Sales` |
| Row context | a row context over the variation's table **or over the base column's table** gives a value (`SUMX(Sales, Sales[OrderDate].[MonthNo])` follows the relationship, like `RELATED`); `RELATED(Sales[OrderDate].[Year])` is an error |
| Filters | a boolean filter on a variation filters the variation's table: combined with a column of the base table in one filter it is the "columns from multiple tables" error; with another column of the local table it is fine |
| Time intelligence | `DATESYTD('Sales'[OrderDate].[Date])`, `TOTALYTD`, `SAMEPERIODLASTYEAR`, `DATEADD` accept `.[Date]`; `DATESYTD(….[Year])` is accepted at definition and fails at evaluation (not a date column) |
| Queries | `SUMMARIZECOLUMNS('Sales'[OrderDate].[Year], …)` returns a column named after the local table's column |

BIcraft: the parser keeps the variation on `Expr::Column`; the binder resolves it through
`SemanticModel::variation_column` (`unknown-variation`, `column-without-variations`,
`variation-on-measure`); the type checker types it as the target column and accepts a row context
over either table; the dependency graph records both columns; the viewer evaluator reads the
target column and, in a row context of the base table only, follows the relationship. TMSL and TMDL
keep `variations` in the column's `extra`; PBIX metadata maps `Variation` rows to the same shape
(see metadata-sqlitedb.md).

### Auto date/time applied (G106)

Sources: Microsoft Learn, "Auto date/time in Power BI Desktop" (which columns get a table, the
table's columns, range and hierarchy, the option on and off); the table shape above; Power BI
Desktop 2.160.1233.0 as a black box (2026-12-10, below).

`model.set {auto_date_time}` sets the model annotation `__PBI_TimeIntelligenceEnabled` (`1` or
`0`) and applies it in the same edit (`crates/engine/src/auto_date.rs`):

| Rule | BIcraft |
|---|---|
| Columns | a `dateTime` column (not one annotated `UnderlyingDateTimeDataType = Time`) of a table whose partitions are all import (a partition without a mode takes the model's `defaultMode`), not the many side of a relationship other than one to an auto date table, without a variation yet; auto date tables and `DateTableTemplate_…` tables get none |
| Table | `LocalDateTable_<guid>`, hidden, `showAsVariationsOnly`, annotation `__PBI_LocalDateTable = true`; partition `calculated`, `Calendar(Date(Year(MIN('T'[C])), 1, 1), Date(Year(MAX('T'[C])), 12, 31))` (Desktop's text); the columns and hierarchy below |
| Columns | `Date` (`calculatedTableColumn`, `dateTime`, format `General Date`, `PaddedDateTableDates`, `isNameInferred`, source `[Date]`), `Year` (`YEAR([Date])`, `int64`, format `0`, `Years`), `MonthNo` (`MONTH([Date])`, `int64`, `0`, `MonthOfYear`), `Month` (`FORMAT([Date], "MMMM")`, `string`, no format, `Months`, sorted by `MonthNo`), `QuarterNo` (`INT(([MonthNo] + 2) / 3)`, `int64`, `0`, `QuarterOfYear`), `Quarter` (`"Qtr " & [QuarterNo]`, `string`, `Quarters`, sorted by `QuarterNo`), `Day` (`DAY([Date])`, `int64`, `0`, `DayOfMonth`); all hidden, `summarizeBy: none`, annotation `SummarizationSetBy = User`, and each calculated column `TemplateId` = `Year`, `MonthNumber`, `Month`, `QuarterNumber`, `Quarter`, `Day`; hierarchy `Date Hierarchy` (Year, Quarter, Month, Day) with annotation `TemplateId = DateHierarchy` |
| Template | once per model, with the first local table: `DateTableTemplate_<guid>`, hidden, `isPrivate`, annotations `__PBI_TemplateDateTable = true` and `DefaultItem = DateHierarchy`, the same columns and hierarchy, partition `Calendar(Date(2015,1,1), Date(2015,1,1))` in import mode, no relationship, no `showAsVariationsOnly` |
| Link | a relationship named by a GUID from the column to the table's `Date`, `joinOnDateBehavior: datePartOnly`; the column's variation `Variation`, `isDefault`, pointing to it and to `Date Hierarchy` |
| On | every column the rules pick gets its table; while the option stays on, any later model edit or `table.import` that makes a column one the rules pick (a table loaded, a column added or retyped) adds its table in the same edit, as Desktop does when data loads |
| Off | every auto date table and the template, their relationships and the variations that point to one are removed (Learn: turning the option off removes them); refused while DAX uses one unless `force`, and visuals bound to them are reported as broken |

Seen in Desktop 2.160.1233.0 (2026-12-10, `oracles/packaging-oracle`): a PBIX and a PBIP (TMDL,
with BIcraft's data snapshot) that BIcraft wrote from an Enter data table of three dates in 2023
and 2024, auto date/time turned on with `model.set`, opened, and a card over the measure
`MAX('Sales'[Order Date].[Day]) * 10 + MAX('Sales'[Order Date].[QuarterNo]) +
COUNTROWS(VALUES('Sales'[Order Date].[Year])) * 100` showed 514 in both, the value BIcraft
computes: Desktop's engine loaded the generated table and resolved the variation.

The tables' shape was read on 2026-12-13 from the TMDL and TMSL of a synthetic project Power BI
Desktop 2.160.1233.0 (Store) saved with auto date/time on (a table of order dates), and turning the
option off there removed the template and the local tables together.

A column that leaves the rules after it got its table (made the many side of a relationship, retyped, removed) gives it
back in the same edit, unless a formula or the report still reads it: the answer says which. `model.refresh
{schema: true}` follows the columns it adds, retypes and removes in the same way. What Desktop does with a
table still read was not observed. The table of a table marked as a date table is not removed.

## Currency arithmetic

Currency (`Fixed Decimal Number`, TMSL `decimal`) is a 64-bit integer of 1/10 000 units. Engine of
Desktop 2.158.1304.0, `EVALUATE ROW(…)` with the result type read from the client (Decimal =
Currency, Double = real):

| Expression | Result type | Value rule |
|---|---|---|
| `c + c`, `c - c`, `c + int`, `BLANK() + c`, `c * TRUE()` | Currency | exact |
| `c + real`, `c - real`, `c + "2.5"` | Double | no rounding |
| `c * int`, `c * real`, `real * c` | Currency | rounded (`1.2345 * 1.1111` → 1.3717) |
| `c * c` | Double | |
| `c / int`, `c / real`, `DIVIDE(c, int)`, `DIVIDE(c, real)` | Currency | rounded (`10 / 3` → 3.3333) |
| `c / c`, `int / c`, `real / c`, `DIVIDE(c, c)` | Double | |
| `c / 0`, `c / 0.0` | error (division by zero) | `DIVIDE` gives blank |
| `c ^ int` | Double | |
| `-c`, `ABS(c)`, `INT(c)`, `TRUNC(c)`, `MOD(c, 3)`, `ROUND(c, 2)` | Currency | |
| `c + date` | DateTime | |
| `MIN(c, real)`, `MAX(c, real)`, `IF(…, c, real)` | Double | value already rounded |
| `MIN(c, int)`, `MAX(c, int)` | Currency | the wider type of the two (Desktop 2.159); so `AVERAGEX(T, MAX(T[c], 0))` has four decimals (G943) |
| `IF(…, c, int)`, `SWITCH(…, c, …, int)` | Currency | the average of 2 and 3.0000, divided by 7, is 0.3571 (Desktop 2.161.851.0) |
| `SUM`, `MIN`, `MAX`, `MEDIAN`, `AVERAGE`, `STDEV.S` of a Currency column | Currency | `AVERAGE` = 982.45 / 16 = 61.403125 → 61.4031 |
| `VAR.S` of a Currency column | Double | |
| `SUMX` / `AVERAGEX` / `MAXX` over Currency values | Currency | each row rounded, then the total |
| `DIVIDE(SUM(c), COUNTROWS(t))`, `SUM(c) / SUM(real)` | Currency | rounded |
| `CURRENCY(x)` | Currency | the exact double rounded: `CURRENCY(0.00015)` → 0.0001 (the double is below the tie), `CURRENCY(0.00025)` → 0.0003 |
| `int * c` beyond ±922 337 203 685 477.5807 | Currency, wraps silently; `c * real` overflowing is an error | BIcraft gives the exact amount, [on purpose](#past-the-largest-amount) |

Rounding is half away from zero on the exact scaled result: `CURRENCY(0.0001) / 2` → 0.0001,
`CURRENCY(0.0003) / 2` → 0.0002, `CURRENCY(0.0005) / 2` → 0.0003, `CURRENCY(-0.0003) / 2` →
−0.0002, `CURRENCY(-2.5) / 10000` → −0.0003. The arithmetic is done on the scaled integer
(`3 / 2 = 1.5 → 2`), not on the double value of the Currency (which would give 0.0001 for
`CURRENCY(0.0003) / 2`).

BIcraft's viewer evaluator (`crates/engine/src/preview_currency.rs`) follows this table in the fast
path and the general evaluator. A double without a fraction, or blank, is still a Double beside a
Currency: its expression gives the type (a column, a measure, a variable; since 2026-12-24, before
which `[Sales] - [Cost]` passed for a Currency when the sales were a round number, and the margin rate
after it lost its digits past the fourth). Where the expression does not tell, such a value counts as a
whole number ([G526](../history/gaps-done.md#g526-everyday-measures-against-another-engine-2026-12-24-closed-2027-01-01)). A blank Currency plus
or minus a whole number is a Currency, by the same types.
`c * int` past the largest amount is the exact amount instead of wrapping ([below](#past-the-largest-amount)).

### Past the largest amount

A Currency holds 922 337 203 685 477.5807 at most
(<https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>, which also types `int * c` and `real * c` as Currencies; `c * c` is a
Double and has no limit that matters here). Every row of a sum may fit where the total does not. Power BI Desktop 2.161.851.0 then goes round
to another number without a word: a total of 1 000 000 000 000 000 was shown as −844 674 407 370 955, in a query and in a table visual (2026-12-28).

**BIcraft departs from Desktop here on purpose** (the maintainers' decision of 2026-12-28, [G820](../history/gaps-done.md#g820-a-product-whose-total-is-past-a-currency-2026-12-25-closed-2026-12-28)):
a number that has gone round is wrong and nothing tells the reader so, and an error hides a total that is known. BIcraft shows the true total,
with a note: *Past the largest amount Power BI can hold (922 trillion): Power BI Desktop shows another value here*.

- **What is exact.** `SUM`, `SUMX`, averages, medians, `+` and `-` between amounts and whole numbers, `*` and `/` by a number, running totals and subtotals: to the
  ten-thousandth in 128 bits, by every way a cell is computed. It stays a Currency by its type, so what comes back below the limit is the plain Currency again.
- **What comes after.** Two amounts, one of them past the limit, are compared exactly; beside a decimal number an amount is compared as a double, as below the limit. `ABS`, `INT`,
  `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `TRUNC`, `MOD`, `MIN` and `MAX` stay exact, and `CURRENCY` and `CONVERT(…, CURRENCY)` of it are itself. `ISERROR` is FALSE. `c / c`, `CONVERT(…, DOUBLE)`, the percentiles and
  `SQRT` give decimal numbers. `CONVERT(…, INTEGER)` is exact, and an error past 64 bits. A query's answer and a visual's data hold the nearest double (15 to 17 digits), and `FORMAT` and a visual write
  15 digits of it, as they do of the amounts below the limit; a text does not carry the note.
- **What is refused.** A result past 128 bits is an error, as is a decimal number past the limit given to `CURRENCY` or `CONVERT`: it is no computed amount. A column holds no such value: a calculated column or table that would is an error
  that names the column and the row, and nothing written in a file changes.
- **Where the note is.** Once under a visual, with a warning sign and the names of its measures, in the visual's description for a screen reader, in the tooltip of each point that is one, under a
  query's result and an export's. In answers: `past_currency` (the names) and `warnings` in a visual's data, `past_currency` in a query's result and `warnings` beside its `results`.

An error is the same from every evaluator (since 2026-12-24,
[G597](../gaps-open.md#g597-a-visual-shows-a-number-where-dax-gives-an-error-2026-12-24)): a
result past 128 bits, and a Currency divided by 0 or by a blank. An error in one row is the
iterator's, whatever it does of the rows (`COUNTX` too); one in a branch not taken, or under an aggregation the
branch taken does not read, is none. `+`, `-`, and `*` and `/` by a whole number are computed on the scaled integers,
so they are exact to the last unit: 922 337 203 685 477.5807 + 0 is itself, where a double took it past the range.

**Two amounts are compared by their ten-thousandths** (Desktop 2.161.851.0, 2026-12-28,
[G914](../history/gaps-done.md#g914-rank-over-amounts-that-a-double-does-not-tell-apart-2026-12-27-closed-2026-12-28)): 90 000 000 000 000.0002, .0001 and
89 999 999 999 999 have the ranks 1, 2 and 3 by `RANK` and by `RANKX`, though the first two have the same nearest double. The documentation says a
fixed decimal number is [a whole number of ten-thousandths](https://learn.microsoft.com/power-bi/connect-data/desktop-data-types). BIcraft applies it to `=`, `<` and the
like, to sorts, `TOPN` and the windows too, which were not asked; beside a number of another type an amount is compared as a double.

### One type for an expression

What a function that chooses gives has one type, told by all its results before one is computed, and each value is given that type where it is chosen (the plan by blocks and visual calculations, since 2026-12-29,
[G656](../history/gaps-done.md#g656-a-branch-of-another-number-type-than-its-expression-keeps-its-own-2026-12-24-closed-2026-12-29)). So `IF([Units] = 5, 2, [Amount]) / 7` is 0.2857 where the 2 is taken, as an amount divided is, in a row, a card, a total and an export alike.

| Function | Whole number and amount | Decimal number and one of the two | Source |
|---|---|---|---|
| `IF`, `IF.EAGER` | amount | decimal number | [its page](https://learn.microsoft.com/dax/if-function-dax): results that are numbers are converted to one type; the average of the session of 2026-12-28 (Desktop 2.161.851.0) |
| `SWITCH` | amount | decimal number | as `IF`; [its page](https://learn.microsoft.com/dax/switch-function-dax) asks for results of one type |
| `IFERROR` | amount | decimal number | Desktop: `IFERROR(CURRENCY(1) / 0, 7)` and `IFERROR(CURRENCY(1), 2.5)` (`fn-iferror-divcur`, `fn-iferror-cur-dbl` of `tests/dax_coverage`) |
| `SELECTEDVALUE` with another result | amount | decimal number | [its page](https://learn.microsoft.com/dax/selectedvalue-function-dax): an `IF` of the column's value and the other result |
| `MIN`, `MAX` of two values | amount | decimal number | Desktop (`fn-min-cur-int`, `fn-max-mixed`) |
| `COALESCE` | amount | decimal number | Desktop, 2027-01-01: `COALESCE(2, CURRENCY(3)) / 7` is 0.2857, and with a decimal number that is not taken 0.428571… |
| `DIVIDE` with an alternate result | that of the quotient | that of the quotient: an amount for `DIVIDE(CURRENCY(1), 2, 1.5)`, a decimal number for `DIVIDE(1, 0, CURRENCY(3))` | Desktop, 2027-01-01: 0.0714 and 0.428571… once divided by 7 |
| `LOOKUPVALUE` with an alternate result | amount | decimal number | Desktop, 2027-01-01, for the first: 0.2857 where no row is found and the alternate result is 2; the second by the same rule |
| `MINX`, `MAXX`, variables, measures, calculation items | that of their expression | that of their expression | |

- **An alternate result of a quotient that is an amount** is rounded to one: `DIVIDE(CURRENCY(1), 0, 1 / 3)` is 0.3333.
- **Where BIcraft departs**: `MAXX({1, 2}, IF([Value] = 1, 4611686018427387905, CURRENCY(3)))` is 3 in Desktop, for the whole number made an amount goes round to 1. Here it is the true number, [on purpose](#past-the-largest-amount).
- **Results that are not all numbers** (a text, a date, a truth beside a number) vary, as the page of `IF` says of `IF(…, TRUE(), 0)`: each keeps its own.
- `BLANK()` and `ERROR()` among the results have no type of their own; a blank stays blank.
- A decimal number is a double: an amount beside one has its nearest double, a whole number past 2^53 too.
- `ISCURRENCY`, `ISINT64` and `ISDOUBLE` answer by this type.
- Under a calculation item that changes the type of a measure, the type is told for each item, and under the one that a `CALCULATE` inside chooses (`G[Item] = "part"`).
- **A column made in the question** has one type too: a list (`{CURRENCY(3), 2}`), or what `UNION` puts one under the other ([its page](https://learn.microsoft.com/dax/union-function-dax)). Each value is given it, so `MINX({CURRENCY(3), 2}, [Value]) / 7` is 0.2857 ([G1057](../history/gaps-done.md#g1057-a-column-of-a-table-made-in-a-question-holds-values-of-two-number-types-2026-12-29-closed-2026-12-31)).
- **In the rows of an iterator** the column store gives each result that type too, on its arrays (`Op::As`, `preview_eval_blocks.rs`).
- **Over DirectQuery** the source's `GROUP BY` follows: a sum or an average of an `IF` of an amount and a decimal number is a decimal number in every group (`preview_dq_row.rs`).

## Numbers as Desktop rounds them

Seen on Desktop 2.161.851.0 on 2026-12-28 ([the session](../dev/desktop-session.md#done-on-2026-12-28)), as the general evaluator and the plan by blocks have it since.

### Moments with a fraction of a second

- **`HOUR`, `MINUTE` and `SECOND` cut**: those of 13:59:59.7 are 13, 59 and 59, of a value and of a column. `DATEDIFF` counts whole seconds the same way
  (from 0.4 s to 1.6 s past midnight, one boundary is crossed).
- **`FORMAT` rounds** to the nearest second: `FORMAT(13:59:59.7, "hh:nn:ss")` is `14:00:00`.
- A moment is read to the nearest millisecond before it is cut: a double seldom holds a second exactly, and `SECOND(TIME(14, 7, 9))` is 9. In the last half second of
  a day `FORMAT` writes the next day's midnight, and `HOUR` is 23: this follows from the two rules, and was not asked.
- Visuals write a moment that has a format string of its own without rounding, as before: what they do was not asked.

### Averages of decimal numbers

`AVERAGE` and `AVERAGEX` are the sum divided by the count, and the sum is rounded: of 30 products sold 1 to 30 times at 0.1, those of 3, 6, 12 and 24 sales average
0.10000000000000002, and `TOPN(1, …)` keeps these four with either function
([G560](../history/gaps-done.md#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24-closed-2027-01-01)).

### Sums of doubles

Desktop gives 0 for `SUMX({1E16, 1, -1E16}, [Value])`: each step is rounded. BIcraft gives 1, the exact sum, on purpose: no rule gives Desktop's figure whatever the
order of the rows ([G772](../history/gaps-done.md#g772-sums-of-doubles-what-is-left-2026-12-24-closed-2027-01-01) says what was looked at).

### `ROUND` by the digits written

`ROUND(1.005, 2)` is 1.01, though the double nearest to 1.005 is below it. A decimal number has
[15 digits of precision](https://learn.microsoft.com/power-bi/connect-data/desktop-data-types), and BIcraft takes the half by these 15 digits. `ROUNDUP(0.07, 2)` is 0.07,
`ROUNDDOWN(0.29, 2)` 0.29, `FLOOR(0.3, 0.1)` 0.3 and `QUOTIENT(0.6, 0.2)` 2 there and here.

### Deviations of one row

`STDEV.S` and `VAR.S` of one row are **not a number** (zero divided by zero), neither a blank nor an error; `STDEV.P` and `VAR.P` are 0. Of no row they are blank. `STDEV.S`
of one fixed decimal number is an **error**, "division by zero", inside `ISBLANK` too: no fixed decimal number is "not a number" (Desktop 2.161.851.0, 2026-12-29, G988).

### Not a number

Zero divided by zero, or a `#nan` loaded in a column of decimal numbers, as Power BI Desktop 2.161.851.0 answered of NaN, 0.5, 1 and 2 (2026-12-29, G942):

| Case | Rule |
|---|---|
| `=`, `==`, `<`, `<=`, `>`, `>=` with it | FALSE, `NaN = NaN` too. So it is in no list (`IN`) and matches no `SWITCH` |
| `<>` with it | TRUE, the contrary of `=` (not asked) |
| `MAX`, `MIN` | it is the greatest: `MAX` is NaN, `MIN` 0.5. `MAXX` and `MINX` go by the same order (not asked) |
| `SUM` | NaN |
| `RANKX`, from the greatest | 1 for NaN and for 2, then 3 and 4: a rank is one more than the values before, and NaN counts among those once another number is before. Upwards and with `DENSE` it is not counted (not asked) |
| A sort (`ORDER BY`, `TOPN`, `CONCATENATEX`) | before the numbers (not asked) |

### An iterator over amounts and whole numbers

`MINX(T, IF(T[Id] = 1, T[Whole], T[Amount])) / 7`, where the least value is the whole number 1, is 0.1429 and not 0.142857: an `IF` with an amount in one branch is an amount, and so
are the least and the greatest of its values, as their sum and average (Desktop 2.161.851.0, 2026-12-29, G988).

### `RATE`

[The page](https://learn.microsoft.com/dax/rate-function-dax) gives 20 steps and a precision of 10⁻⁷, not the method. From the default guess of 0.1, `RATE(360, -1000, 100000)`
is 0.009689 there. BIcraft looks for the rate that the future value agrees with, then, when 20 steps do not find it, for the one that the payment agrees with, which is
nearly a straight line for rates that are too large; an error only when neither finds one.

### `ALLNOBLANKROW` as a filter

`CALCULATE([Units], ALLNOBLANKROW(Prod))` takes the filters on `Prod` away and leaves out the sales of a product that `Prod` does not have: 23 of 28 there. So it filters as the table it
[returns](https://learn.microsoft.com/dax/allnoblankrow-function-dax), without the blank row. Of columns it does the same, but where a column has a blank of its own, which cannot be told from
that of the blank row.

## Gaps in the type vocabulary

`types.rs` only takes additive changes. Done on 2026-10-13 (G19): the per-param repeat group
(`Param::group`), the minimum argument count of multi-section functions (`Signature::min_args`),
and the kinds `Dates`, `Calendar`, `MeasureRef`, `TableOrColumn`, `Relation`, `OrderBy`,
`PartitionBy`, `MatchBy` and `KeywordOrScalar`.

Filter modifiers (2026-10-14) are typed inside the type checker, not in `types.rs`: their
`Returns` stay as above, so `signature()` and the serialized result types do not change. The type
checker marks a call to `USERELATIONSHIP`, `CROSSFILTER`, `REMOVEFILTERS`, `ALLCROSSFILTERED`,
`KEEPFILTERS`, `NONVISUAL`, or `ALL`/`ALLSELECTED` without arguments as a modifier and checks where
it stands (`crates/dax/src/typecheck_modifiers.rs`; the engine's placement rules are in
`docs/dev/dax-oracle.md`).

Still open: `SAMPLEAXISWITHLOCALMINMAX`'s two repeating sections, which the engine lists without
groups.

## Date literals

`dt"2024-02-29"`, `dt"2024-02-29T10:30:00"` and `dt"2024-02-29 10:30:00"` are dates (2026-12-24, G585; source: the
[syntax page](https://learn.microsoft.com/dax/dax-syntax-reference), "Date and time literal"). Each is the value `DATE(…)`, or `DATE(…) + TIME(…)`, gives, and a constant: it
may stand where `DATE` may not, in the rows of `DATATABLE`.

| What | BIcraft | From |
|---|---|---|
| The month and the day | one digit or two | the page's example, `2015-1-9T02:30:00` |
| The year; the hour; the minute and the second | four digits; one or two; two digits each | the page's forms, and Desktop (2027-01-01) for an hour of one digit |
| A fraction of a second | one to three digits after a point | Desktop (2027-01-01) takes `.5`, and shows it to the second; more digits were not asked |
| The range | 0100-01-01 to 9999-12-31 00:00:00 | the last from the page, the first as `DATE` |
| `DT"…"`; `dt "…"`; a `Z` at the end | the same date; refused; refused | Desktop (2027-01-01) |
| A day the calendar does not have, any other text | `invalid-date-literal`, on the literal | |

## Reserved words

Besides DAX keywords and older function names, the engine also refuses many MDX and
DMX keywords. An unquoted reserved word is a syntax error in these
places (Power BI Desktop 2.158.1304.0, Analysis Services 17.0.87.18, probed on 2026-10-14):

| Place | Example | Refused for |
|---|---|---|
| Column qualifier | `SUM(Typed[N])` | every reserved word |
| Table of a query definition | `DEFINE TABLE Status = …`, `MEASURE Date[m] = …` | every reserved word |
| Variable, function or parameter name | `VAR Value = 1`, `FUNCTION F = (Typed) => …` | every reserved word, plus `DENSIFY` and `ROWPAGES` |
| Bare table reference | `COUNTROWS(Typed)`, `EVALUATE Status`, `FILTER(Name, …)` | every reserved word except `BOOLEAN`, `CHAPTERS`, `COLUMNS`, `DATE`, `DOUBLE`, `LOG`, `LONG`, `ROWS`, `TEXT`, `VALUES` |

Quoting always works (`'Typed'[N]`, `COUNTROWS('Status')`). Column and measure names are bracketed
and never clash (`[Typed]`, `"Typed"` in `ADDCOLUMNS`). Model measures and queries behave the
same.

The list (`crates/dax/src/reserved.rs`, 568 words) holds:
- the older DAX functions (`SUM`, `FILTER`, `VALUES`, `DATE`, `RANK`, the time-intelligence
  functions…);
- the query keywords (`DEFINE`, `EVALUATE`, `ORDER`, `BY`, `START`, `AT`, `ASC`, `DESC`…);
- MDX and DMX words, many of which are common table names: `Name`, `Key`, `ID`, `Type`, `Typed`,
  `Status`, `Version`, `Description`, `Caption`, `Action`, `Address`, `Language`, `Server`,
  `Url`, `Weight`, `Children`, `Content`, `Level`, `Member`, `Cube`, `Model`, `Session`…

Not reserved: newer functions (`INDEX`, `WINDOW`, `OFFSET`, `CALENDAR`, `YEAR`, `CURRENCY`…) and the
words of the user-defined-function syntax (`FUNCTION`, `VAL`, `EXPR`, `SCALAR`, `ANYVAL`, `ANYREF`,
`INT64`, `DECIMAL`, `STRING`, `NUMERIC`, `DATETIME`, `VARIANT`, `TABLEREF`…). `TABLE` is
reserved, but as a type hint after `:` it is fine.

How it was found. The first list (147 words, 2026-10-13) probed only the function names of
`MDSCHEMA_FUNCTIONS` and the DAX keywords, and missed the MDX/DMX words (`Typed[N]` was a false
accept). The second probe took a much larger list of candidate words covering
the DAX, MDX and DMX vocabularies and asked the engine about each
with `EVALUATE ROW("x", VAR <w> = 1 RETURN <w>)` and `DEFINE TABLE '<w>' = {1} EVALUATE
ROW("x", SUM(<w>[Value]))`. The 570 words refused there were then probed in every place of the
table above, and a deployed model with a table named `Typed`, `Status`, `Name` or `Date` confirmed
the measure verdicts. Every verdict is the engine's answer; only the resulting word list is kept,
no engine text is.

## Evaluator coverage

The catalog above is what the **validator** knows. The **evaluator** (`dax.evaluate`, the viewer,
calculated tables and columns; `crates/engine/src/preview_eval*.rs`) evaluates a subset; anything
else is refused with an error naming the function (`not supported by bicraft's DAX evaluator:
F() is not supported`), never approximated. Values, blanks, errors and result types are checked
against the engine of Power BI Desktop 2.159 (`tests/dax_coverage`, see `docs/dev/dax-oracle.md`).

Added on 2026-10-23 (branch `feat/dax-coverage`):

| Module | Functions |
|---|---|
| `preview_eval_math.rs` | `PI`, `SIN`, `COS`, `TAN`, `ASIN`, `ACOS`, `ATAN`, `SINH`, `COSH`, `TANH`, `ASINH`, `ACOSH`, `ATANH`, `COT`, `COTH`, `DEGREES`, `RADIANS`, `EXP`, `LN`, `LOG`, `LOG10`, `SQRTPI`, `FACT`, `COMBIN`, `COMBINA`, `PERMUT`, `GCD`, `LCM`, `EVEN`, `ODD`, `QUOTIENT`, `CEILING`, `FLOOR`, `ISO.CEILING`, `MROUND`, `BITAND`, `BITOR`, `BITXOR`, `BITLSHIFT`, `BITRSHIFT`, `ISEVEN`, `ISODD`, `ISNUMBER`, `ISTEXT`, `ISNONTEXT`, `ISLOGICAL`, `ISERROR`, `IFERROR`, `CONVERT`, `TIME`, `TIMEVALUE`, `DATEVALUE`, `YEARFRAC`, `NETWORKDAYS`, `FIXED`, `PATHITEM`, `PATHITEMREVERSE`, `PATHLENGTH`, `PATHCONTAINS`, `COMBINEVALUES` |
| `preview_eval_more.rs` | `LOOKUPVALUE`, `CONTAINS`, `CONTAINSROW`, `HASONEFILTER`, `ISCROSSFILTERED`, `FILTERS`, `FIRSTNONBLANK`, `LASTNONBLANK`, `FIRSTNONBLANKVALUE`, `LASTNONBLANKVALUE`, `RELATEDTABLE`, `PRODUCT`, `PRODUCTX`, `GEOMEAN`, `GEOMEANX`, `MEDIANX`, `PERCENTILE.INC`, `PERCENTILE.EXC`, `PERCENTILEX.INC`, `PERCENTILEX.EXC`, `STDEVX.S`, `STDEVX.P`, `VARX.S`, `VARX.P`, `MAXA`, `MINA`, `AVERAGEA`, `RANK.EQ`, `ERROR` |
| `preview_eval_calc.rs` | calculation groups (items applied to measure references, precedence, selection expressions), `SELECTEDMEASURE`, `SELECTEDMEASURENAME`, `ISSELECTEDMEASURE`, `SELECTEDMEASUREFORMATSTRING`, dynamic format strings, `[_<measure> FormatString]` |
| general evaluator | `IGNORE` (in `SUMMARIZECOLUMNS`), `SAMPLEAXISWITHLOCALMINMAX` (a table not larger than its size), `UTCNOW`/`UTCTODAY` apart from `NOW`/`TODAY` (`utc_offset_minutes`) |

Added on 2026-11-18 (ROADMAP M11, lot 20 of `docs/history/target-app-parity.md`):

| Module | Functions |
|---|---|
| `preview_eval_window.rs` | `OFFSET`, `INDEX`, `WINDOW` (`ABS`/`REL` bounds), `RANK` (`SKIP`/`DENSE`), `ROWNUMBER`, with `ORDERBY` (`ASC`/`DESC` and a blanks keyword per expression), `PARTITIONBY`, `MATCHBY` and the `DEFAULT`/`FIRST`/`LAST` blanks argument; `GROUPBY` with `CURRENTGROUP()`; `NATURALINNERJOIN`, `NATURALLEFTOUTERJOIN`; `OPENINGBALANCEMONTH`, `OPENINGBALANCEQUARTER`, `OPENINGBALANCEYEAR`, `CLOSINGBALANCEMONTH`, `CLOSINGBALANCEQUARTER`, `CLOSINGBALANCEYEAR` |

Their semantics come from Microsoft Learn's DAX reference (the module header lists the rules
kept): a relation left out is `ALLSELECTED` of the `ORDERBY`/`PARTITIONBY` columns; the current
row comes from the outer value of each key column (the innermost row context, else the column's
one value in the filter context; a column with several values gives the union of the rows, or a
blank `RANK`/`ROWNUMBER` when they disagree); order ties are broken by the fewest relation
columns that tell the rows apart (`MATCHBY` columns when given), and rows nothing tells apart are
an error; `MATCHBY` and `PARTITIONBY` have to tell the rows apart by themselves, else it is an error (the engine's verdict on `INDEX`,
taken for the five functions since 2026-12-28); `DEFAULT` blanks sort a blank number between the negative numbers and zero and a blank
text first. `ALL(table)` brings the table's virtual blank row into the relation (the engine
counts it: `fn-rownumber`, `fn-window`). The 15 entries of `tests/dax_coverage` for these
functions agree with the engine; the other cases (`crates/engine/tests/model/dax_window_tests.rs`:
running totals, previous rows, ties and partitions, first and last rows, `GROUPBY` over related
columns, balances with a fiscal year end, joins through relationships, hostile bounds) are
**documented, not oracle-checked**. The visual-calculation forms (axes, `reset`) are an error
outside a visual calculation and the `*WEEK` balances take a calendar (both since 2026-11-25,
below). Each call sorts its relation again
(no memo across the cells of a visual), so a window over a large relation in every cell is
bounded by the evaluator's work cap.

Added on 2026-11-20 (ROADMAP M11, parity row "Every DAX function a measure uses is evaluated"):

| Module | Functions |
|---|---|
| `preview_eval_pick.rs` | `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE`, `TOPNSKIP` |

Sources: Microsoft Learn's DAX reference pages
[ADDMISSINGITEMS](https://learn.microsoft.com/en-us/dax/addmissingitems-function-dax),
[SUBSTITUTEWITHINDEX](https://learn.microsoft.com/en-us/dax/substitutewithindex-function-dax) and
[SAMPLE](https://learn.microsoft.com/en-us/dax/sample-function-dax); `TOPNSKIP` has no Learn page,
its parameters come from the engine's function list (`$SYSTEM.MDSCHEMA_FUNCTIONS`, the
`undocumented` catalog) and its behaviour from the public description on
[dax.guide](https://dax.guide/topnskip/). The rules kept:

- `ADDMISSINGITEMS(show_all…, table, group_by… [, filter_table]…)`: the rows of `table`, then one
  row per combination of the show-all columns that no row of `table` has on the group-by columns,
  with that combination in those columns and blank in the others (the measures). The combinations
  are what `SUMMARIZECOLUMNS` of the show-all columns and the filter tables returns: existing
  combinations within a table, and between tables the combinations a table related to all of
  them holds (its rows counted, as a measure would), under the filter context. Without show-all
  columns nothing is added. These two rules are the engine's (2026-12-01). The subtotal form (`ROLLUPISSUBTOTAL`, `ROLLUPGROUP`): see
  "Added on 2026-11-25" below.
- `SUBSTITUTEWITHINDEX(table, name, index_table [, order_by [, order]]…)`: a left semijoin on the
  columns both tables have (same name, same kind of data type: text, number, date, boolean); left
  rows without a match are dropped; the common columns are replaced by one `Int64` column `name`,
  the 0-based position of the matching `index_table` row sorted by the keys, **descending when the
  order is left out** (as the reference says). The index column takes the place of the first
  common column (the reference does not say where it goes, nor what happens without a common
  column: an error here).
- `SAMPLE(n, table, order_by [, order]…)`: the rows sorted by the keys, then the first, the last
  and evenly spaced rows between them (row `round(i·(len−1)/(n−1))`, `i = 0…n−1`, rounded half
  up; the dax.guide example, 3 rows of 8 at positions 1, 5 and 8, agrees); every row when `n` is
  at least the row count, the first row when `n` is 1, empty when `n` is 0 or less or blank. The
  reference gives no default order: ascending here (unconfirmed). Without an order key it is an
  error, as in the engine (2026-12-02, `smp-` entries): no random sample.
- `TOPNSKIP(n, skip, table [, order_by [, order]]…)`: the rows sorted by the keys (descending by
  default; the table's order without keys; rows that tie on a descending first key come last row
  first), the first `skip` left out, then at most `n`; rows that only tie on the keys are not
  added (unlike `TOPN`), rows identical to the last one kept are. The `ties` argument
  (`SKIP`/`DENSE`) and keys that are not columns: see "Added on 2026-11-25" below.
- Counts are truncated to whole rows; blank, negative and NaN counts are 0. Sorting is DAX's
  order (blank first ascending), stable: rows the keys do not tell apart keep the table's order.

The four `tests/dax_coverage` entries for these functions (`fn-addmissingitems`,
`fn-substitutewithindex`, `fn-sample`, `fn-topnskip`, row counts recorded on Desktop 2.159) agree
with the engine; the other cases (`crates/engine/tests/model/dax_pick_tests.rs`: positions, orders,
blanks, ties, semijoins, crossed show-all columns, filter tables, empty tables, hostile counts) are
**documented, not oracle-checked**.

Added on 2026-11-25 (gap G30's leftovers):

| Module | Functions and forms |
|---|---|
| `preview_eval_pick.rs` | `ADDMISSINGITEMS` with `ROLLUPISSUBTOTAL` (and `ROLLUPGROUP`), the `ties` argument of `TOPNSKIP` |
| `preview_eval_calendar.rs` | `OPENINGBALANCEWEEK`, `CLOSINGBALANCEWEEK`; the month, quarter and year balances over a calendar |
| `preview_eval_window.rs` | the visual-calculation forms of `OFFSET`, `INDEX`, `WINDOW`, `RANK`, `ROWNUMBER` outside a visual calculation (an error) |
| `preview_eval_text.rs` | wildcards of `SEARCH` and `CONTAINSSTRING` |
| `preview_filters.rs` | `NOW`/`TODAY` and `UTCNOW`/`UTCTODAY` without `utc_offset_minutes` |

Sources: Microsoft Learn's DAX reference pages
[ADDMISSINGITEMS](https://learn.microsoft.com/en-us/dax/addmissingitems-function-dax),
[ROLLUPISSUBTOTAL](https://learn.microsoft.com/en-us/dax/rollupissubtotal-function-dax),
[CLOSINGBALANCEWEEK](https://learn.microsoft.com/en-us/dax/closingbalanceweek-function-dax),
OPENINGBALANCEWEEK, OFFSET (its `axis` and `reset` parameters, "available in visual calculations
only"), SEARCH and CONTAINSSTRING (wildcards), the Power BI page "Implement time-based
calculations in Power BI" (calendar-based time intelligence: categories, period uniqueness,
context clearing), and for `TOPNSKIP` the public description on
[dax.guide](https://dax.guide/topnskip/). The rules kept:

- `ADDMISSINGITEMS(show_all…, table, ROLLUPISSUBTOTAL([grand_total_filter,] group, [is_subtotal]
  [, [level_filter,] group, [is_subtotal]]…), …)`: each group (a column or a `ROLLUPGROUP` of
  columns) is a subtotal level whose rows have the table's `is_subtotal` column TRUE. The levels
  nest as `ROLLUPADDISSUBTOTAL` builds them: the detail rows (every flag FALSE), then the rows
  with the last level rolled up, …, then every level rolled up. At each level, the combinations
  of the show-all columns still grouped there (from `SUMMARIZECOLUMNS` of them and the filter
  tables) that no row of the level has are added, with blank in the rolled-up columns and the
  measures and the level's flags; a level none of whose show-all columns is still grouped gets
  nothing, so a missing total row is not added (the engine, 2026-12-01). Plain group-by columns
  stay grouped at every level. The added rows come after the table's, level by level (the engine's
  order is not compared: the oracle queries sort or compare rows as multisets).
  The filter arguments of `ROLLUPISSUBTOTAL` and a second `ROLLUPISSUBTOTAL`: see "Calendar-based
  time intelligence" below (added later the same day).
- `TOPNSKIP(…, SKIP|DENSE)`, the last argument. The engine (2026-12-01) does not read it as
  ranks: with order keys that are all columns and `SKIP` (or no `ties` argument), `skip` and `n`
  count rows, exactly as without the argument. With `DENSE`, or with an order key that is not a
  column (an expression), the first `n` rows come with every following row that ties with the
  `n`-th on the keys (text without regard to case, as the sort), and a `skip` above 0 is then an
  error.
- Calendars are the model's `calendars` (TMSL, under a table; `calendar` in TMDL). A calendar
  reference is a bare or quoted name. The period is identified by the primary columns of the
  first set of categories the calendar has, in the page's "Period uniqueness" order: for a week
  Week; Week of Year and Year; Week of Quarter and Quarter; Week of Quarter, Quarter of Year and
  Year; Week of Month and Month; Week of Month, Month of Year and Year; Week of Month, Month of
  Quarter and Quarter; Week of Month, Month of Quarter, Quarter of Year and Year (then the
  semester sets); for a month, a quarter and a year the matching sets. The days are the Date
  category's primary column. `CLOSINGBALANCE*(expression, calendar [, filter])` evaluates the
  expression on the last day the calendar's table has in the period of the last day in context;
  `OPENINGBALANCE*` on the last day before the first day of the period of the first day in
  context (blank when there is none: an empty day filter). The filters on every column tagged in
  any calendar of the table (categories and time-related columns: the page's cross-calendar
  rule) are removed, the untagged columns' filters kept (also on a table related by its date
  column, as the page's example shows: the classic date-key rule does not apply), then the day and the filter argument
  applied with `CALCULATE`'s context transition. A calendar without the period's categories or
  without a Date category, and a `*WEEK` balance of something that is not a calendar, are
  errors. The tagged columns' sort-by columns are cleared too, and the other calendar-based
  functions are evaluated: see "Calendar-based time intelligence" below.
- `OFFSET`, `INDEX`, `WINDOW`, `RANK` and `ROWNUMBER` with an axis (`ROWS`, `COLUMNS`,
  `ROWPAGES`), a reset keyword (`NONE`, `HIGHESTPARENT`, `LOWESTPARENT`) or a reset after the
  relation are an error in a measure, a column or a query (no longer "not supported"); visual
  calculations evaluate them (`docs/formats/visual-calculations.md`).
- `SEARCH` and `CONTAINSSTRING`: `?` matches one character (UTF-16 unit), `*` any run of
  characters including none, `~` before `?`, `*` or `~` makes it literal (before anything else a
  `~` is itself, unconfirmed). `SEARCH` returns the first position from which the pattern
  matches (a leading `*` matches at the start position); `FIND` and `CONTAINSSTRINGEXACT` have
  no wildcards.
- Without `utc_offset_minutes`, `NOW()`/`TODAY()` are the process's local time and `UTCNOW()`/
  `UTCTODAY()` that minus its offset at the instant (`crate::clock`: the machine's time zone in
  the desktop app and the CLI, UTC or `--local-offset` in `bicraft-cli serve`), in `dax.evaluate`,
  visuals, the viewer and RLS; an `as_of` is local time, with the offset the zone has at that local
  time (G676: the night the clocks change, not the offset of the same clock time in UTC). The parameter,
  when given, still wins. Calculated tables and columns read the same clock since the
  "Calendar-based time intelligence" lot below.

Checked against the engine on 2026-12-01 (Power BI Desktop 2.160.1151.0): every query of
`crates/engine/tests/model/dax_leftovers_tests.rs` is in the `tests/dax_leftovers` corpus
([dax-oracle.md](../dev/dax-oracle.md) "Leftovers and calendars") and agrees, with the
`ADDMISSINGITEMS` and `TOPNSKIP` rules above taken from it and the wildcards (a lone `~`
included) confirmed. `crates/engine/tests/local_clock.rs` is not oracle-checked.

### Calendar-based time intelligence

Added on 2026-11-25 (gap G30's leftovers, branch `feat/dax-calendars`):

| Module | Functions and forms |
|---|---|
| `preview_eval_calendar.rs` | over a calendar: `TOTALWTD`, `TOTALMTD`, `TOTALQTD`, `TOTALYTD`; `DATESWTD`, `DATESMTD`, `DATESQTD`, `DATESYTD`; `STARTOFWEEK`, `ENDOFWEEK` and the month, quarter and year forms; `FIRSTDATE`, `LASTDATE`; `PREVIOUSDAY`, `PREVIOUSWEEK`, `PREVIOUSMONTH`, `PREVIOUSQUARTER`, `PREVIOUSYEAR` and the `NEXT*` forms; `PARALLELPERIOD`; `DATEADD` (with `extension` and `truncation`); `SAMEPERIODLASTYEAR`; `DATESINPERIOD` (with `endbehavior`); `DATESBETWEEN`; the sort-by columns of tagged columns cleared (also by the balances) |
| `preview_eval_pick.rs` | the filter arguments of `ROLLUPISSUBTOTAL`; several `ROLLUPISSUBTOTAL` in one `ADDMISSINGITEMS` |
| `preview_eval_struct.rs`, `refresh.rs` | calculated tables and columns on the local clock; `model.refresh`'s `utc_offset_minutes` |

Sources: the Power BI page
[Implement time-based calculations in Power BI](https://learn.microsoft.com/en-us/power-bi/transform-model/desktop-time-intelligence)
(section "Calendar-based time intelligence": categories, primary columns used for sorting,
period uniqueness, context clearing with sort-by columns, time-related columns, cross-calendar
behaviour, fixed and flexible functions, `DATEADD` and `DATESINPERIOD` with calendars), and
Microsoft Learn's DAX reference pages of
[DATEADD](https://learn.microsoft.com/en-us/dax/dateadd-function-dax),
[DATESINPERIOD](https://learn.microsoft.com/en-us/dax/datesinperiod-function-dax),
[DATESBETWEEN](https://learn.microsoft.com/en-us/dax/datesbetween-function-dax),
[PARALLELPERIOD](https://learn.microsoft.com/en-us/dax/parallelperiod-function-dax),
[SAMEPERIODLASTYEAR](https://learn.microsoft.com/en-us/dax/sameperiodlastyear-function-dax),
[DATESYTD](https://learn.microsoft.com/en-us/dax/datesytd-function-dax),
[STARTOFWEEK](https://learn.microsoft.com/en-us/dax/startofweek-function-dax),
[STARTOFYEAR](https://learn.microsoft.com/en-us/dax/startofyear-function-dax),
[PREVIOUSWEEK](https://learn.microsoft.com/en-us/dax/previousweek-function-dax),
[PREVIOUSDAY](https://learn.microsoft.com/en-us/dax/previousday-function-dax),
[FIRSTDATE](https://learn.microsoft.com/en-us/dax/firstdate-function-dax),
[TOTALWTD](https://learn.microsoft.com/en-us/dax/totalwtd-function-dax),
[ROLLUPISSUBTOTAL](https://learn.microsoft.com/en-us/dax/rollupissubtotal-function-dax). The
rules kept:

- **Positions and periods.** A calendar's rows are ordered by its Date category's primary
  column, else by its primary columns from the coarsest unit to the finest (Year, semesters,
  Quarter, Quarter of Year…, Month, Month of Year…, Week…, Date, Day of…); a primary column with
  a sort-by column sorts by that column. Rows that order the same are one position (a day when
  there is a Date category). A period of a unit is identified by the first category set of the
  page's "Period uniqueness" order the calendar has (for a day: Date, then Day of Year and Year,
  …); periods are ordered by their first position and a shift of `n` periods moves `n` places
  in that order, among the periods the calendar's table has (sparse dates are allowed: the day
  before a Monday can be a Friday). A calendar without the unit's categories is an error.
- **The selection** is the positions of the calendar's rows visible in the current context,
  after context transition. `DATEADD` and `SAMEPERIODLASTYEAR` read it with the filters on the
  table's time-related and untagged columns left out (they still apply afterwards: the page's
  lateral-shift example, where the shifted year keeps the same `IsWorkingDay` values).
- **The result** is the calendar's rows at the selected positions, one row per row of the
  calendar's table (not distinct: a Year–Month–Quarter calendar's year to date has a row per day
  of the table), and a row once more for each further selected position shifted onto it, as a
  table of the calendar's primary columns from the finest unit to the coarsest (Date, Week,
  Month, Quarter, Year: the engine's column order) and its time-related columns (`DATEADD` and
  `SAMEPERIODLASTYEAR`: the primary columns only), in the calendar's order; used as a filter (a `CALCULATE` or
  `CALCULATETABLE` argument, `TOTAL*TD`, the balances), the filters on the columns tagged in a
  category of any calendar of the table, on the time-related columns of any calendar of the
  table (not by `DATEADD` and `SAMEPERIODLASTYEAR`), and on the sort-by columns of those columns
  are removed first, then the rows set; filters on untagged columns and other tables are kept
  (no date-key rule). Since the result sets every primary column, every category is cleared, as
  the page's dependency lattice would clear the categories of the finest one.
- `DATESWTD`/`DATESMTD`/`DATESQTD`/`DATESYTD(calendar)`: the positions of the period holding the
  last selected position, up to it; `TOTAL*TD(expression, calendar [, filter])` evaluates the
  expression on them, the filter argument after (a year-end date is an error with a calendar,
  as the reference says, also for `DATESYTD`, `STARTOFYEAR`, `ENDOFYEAR`, `PREVIOUSYEAR`,
  `NEXTYEAR`).
- `STARTOF*(calendar)`: the first position of the period of the first selected position;
  `ENDOF*`: the last position of the period of the last one; `FIRSTDATE`/`LASTDATE`: the first
  and last selected positions; `PREVIOUS*`: the whole period before the first selected
  position's; `NEXT*`: the whole period after the last one's (`*DAY`: a day). Empty when there is
  no such period.
- `PARALLELPERIOD(calendar, n, unit)`: the whole periods from the first selected position's
  period moved by `n` to the last one's moved by `n`, clamped to the periods the calendar has.
- `DATEADD(calendar, n, unit [, extension [, truncation]])`: the selected positions are grouped
  by period of the unit and in runs of consecutive positions; each run moves to the period `n`
  places on, keeping its positions within the period (the reference's index-based approach:
  March 3–10 → April 3–10; the 60th day of 2024, February 29, → March 1, 2023; May 15, the 45th
  day of its quarter, a quarter on → August 14). A run covering its whole period moves to the
  whole target period. A run made of whole periods of a finer unit the calendar identifies
  (quarters, months, weeks for a year; months, weeks for a quarter; weeks for a month, the
  coarsest first) keeps its index among the periods of that unit starting in the period instead:
  February a year back is February (the page's "selection at a finer grain" reading of whole
  months; unconfirmed for weeks). The rules below then count those periods. A run reaching its period's end, when the
  target is longer: `EXTENDING` (the default) extends it to the target's end (February 25–28 →
  March 25–31), `PRECISE` keeps its positions (→ March 25–28), `ENDALIGNED` keeps every position
  but moves the period's last one to the target's last (→ March 25, 26, 27 and 31; February 28
  → March 31, February 27 → March 27: the engine, 2026-12-01). When the target is shorter, a
  position it lacks follows the truncation rule, and `ENDALIGNED` can then select a day twice
  (March 28–31 a month on: April 28, 29, 30 and 30 again). Positions the target lacks: `BLANKS` (the default) drops them (March 31 one month back →
  nothing), `ANCHORED` puts them on the target's last position (→ February 28). `EXTENDED` and
  `BLANK` are read as `EXTENDING` and `BLANKS`. `SAMEPERIODLASTYEAR(calendar)` is
  `DATEADD(calendar, -1, YEAR)`.
- `DATESINPERIOD(calendar, start, n, unit [, endbehavior])`: `start` is a value of the Date
  category's primary column; the boundary is `DATEADD` of that position alone by `n` units with
  `PRECISE` (the default) or `ENDALIGNED`, a position the target lacks anchored on its last one;
  the result is `(boundary, start]` for a negative `n`, `[start, boundary)` for a positive one
  (to the calendar's end when the target period is beyond it, from its start when before). A
  blank start is the calendar's first day; a start the calendar does not have (the reference:
  undefined; a date with a time part too) gives every day of the calendar; `n` = 0 is an empty
  table (the engine, 2026-12-01). The
  reference's examples agree: February 28 six months back is August 28 (`PRECISE`, seven month
  names) or August 31 (`ENDALIGNED`, six); a year back from the last day of a 366-day fiscal year
  is anchored on the previous year's last day (July 1 to June 30).
- `DATESBETWEEN(calendar, start, end)`: the positions from `start` to `end` (values of the Date
  category's primary column); a blank one, or one the calendar does not have, is its first or
  last position, as the reference says. Both need a Date category (an error otherwise).
- **Sort-by columns.** The sort-by column of a column tagged in a calendar is cleared with it,
  by the balances too ("context is set on a column or its associated sort by column").
- **`ROLLUPISSUBTOTAL` filters.** `ROLLUPISSUBTOTAL([grandTotalFilter,] group, is_subtotal
  [, [groupLevelFilter,] group, is_subtotal]…)`: each filter is a table expression added to the
  filter tables of one level's combinations: `grandTotalFilter` (before the first group) to the
  level where every group is rolled up, a `groupLevelFilter` (after a group's subtotal column) to
  the level where that group is the deepest one still grouped (the detail level for the last
  group). Several filters for one level all apply (the engine, 2026-12-01).
- **Several `ROLLUPISSUBTOTAL`** in one `ADDMISSINGITEMS` are crossed, as `SUMMARIZECOLUMNS`
  crosses several `ROLLUPADDISSUBTOTAL`: every combination of their levels (each with its own
  flags), the first one's levels outermost.
- **Nested calendar functions** (2026-11-25, branch `fix/g30-format-calendar`): a calendar
  function whose calendar argument is itself a calendar function over a calendar
  (`PREVIOUSDAY(PREVIOUSMONTH(Cal))`, `TOTALYTD([m], DATEADD(Cal, -1, YEAR))`,
  `CLOSINGBALANCEMONTH([m], PREVIOUSYEAR(Cal))`) is an error naming both functions, as table,
  as filter argument, in `TOTAL*TD` and in the balances: the page's "Considerations" say such
  nesting is not supported. Its alternative, the inner function as a `CALCULATETABLE` filter
  (`CALCULATETABLE(PREVIOUSDAY(Cal), PREVIOUSMONTH(Cal))`), is evaluated by the rules above.
  The engine gives an error too (2026-12-01).
- **Clock of calculated tables and columns.** `NOW()`/`TODAY()` in a calculated table or column
  are local time and `UTCNOW()`/`UTCTODAY()` that minus the offset, as in `dax.evaluate`: the
  process's local clock (`crate::clock`) at the evaluation's instant (a refresh's start for
  `model.refresh`), or `model.refresh`'s `utc_offset_minutes` (-1080 to 1080) when given, which
  also sets the offset `DateTime.LocalNow()` adds in its M queries.

**Calendars without a Date category** (the engine, 2026-12-01): `STARTOF*`, `ENDOF*`,
`FIRSTDATE`, `LASTDATE` and `PREVIOUSDAY`/`NEXTDAY` are errors; `DATEADD` and
`SAMEPERIODLASTYEAR` shift the finest period the calendar identifies (a month for a
Year–Month–Quarter calendar) and need its category within the unit (by `QUARTER`, a Month of
Quarter category: an error without it; by `YEAR` and `MONTH` they work); `DATES*TD`, `PREVIOUS*`
and `NEXT*` of coarser units and `PARALLELPERIOD` work. `SAMEPERIODLASTYEAR` keeps the day's
index in its year (May 3, 2024 → May 4, 2023). `TOTAL*TD` and the balances have the
expression's type (an integer measure gives an integer).

Checked against the engine on 2026-12-01 (Power BI Desktop 2.160.1151.0): every query of
`crates/engine/tests/model/dax_calendar_tests.rs` and probes of the choices below are in the
`tests/dax_leftovers` corpus ([dax-oracle.md](../dev/dax-oracle.md) "Leftovers and calendars") and
agree. The engine's results corrected the result rows and column order, `ENDALIGNED`,
`DATESINPERIOD`'s start, the calendars without a Date category, the `ROLLUPISSUBTOTAL` filters
and the types above.

Earlier unconfirmed choices, now covered by the corpus where its queries reach them: the cross-calendar clearing of time-related columns (kept from the balances:
the page's text clears them for every calendar of the table, while its hierarchical-shift
example keeps `IsWorkingDay` with the calendar that does not tag it although another calendar of
the same table does); `DATEADD`'s selection without the time-related and untagged filters;
`ENDALIGNED` for a run of several days; the anchored boundary of `DATESINPERIOD`; the order of
rows without a Date category. The first example of `DATESINPERIOD`'s page (a year back from
June 30, 2020 starts on July 1, 2019) holds here for a fiscal year ending on June 30 (the
anchored boundary above); over a Gregorian year the range starts a day later, July 2, since
June 30, 2020 is the 182nd day of its year and the 182nd day of 2019 is July 1 (the
position rule the reference gives for February 29). The clock test in
`crates/engine/src/preview_eval_tests.rs` is not oracle-checked.

Behavior changes of functions that were already evaluated, all taken from the engine: text to
number conversion reads dates and times (culture of the model), dates and booleans as text
(`3/5/2024`, `TRUE`), numbers as text with 15 significant digits, `DATE` year rules and rounded
arguments, date arithmetic result types, `ROUND`/`TRUNC` of integers stay integers, `POWER` of
blank is blank, `IF` and other conditions accept the texts `"TRUE"`, `"FALSE"` and `""`.

What is still refused, and why: "Functions refused" below.

`CUSTOMDATA()` (2026-12-22, G162) returns the text a server gives its reader (a grant's or an embed
token's `custom_data`, [auth.md](../dev/auth.md), "Model roles"), else blank, as Microsoft Learn's page of
the function says of a connection without the property
(<https://learn.microsoft.com/en-us/dax/customdata-function-dax>, read 2026-12-21).

`FORMAT` scaling commas (2026-11-25, branch `fix/g30-format-calendar`): one or more commas right
before the decimal point or the end of the number's placeholders divide by 1000 each, also when
a literal suffix follows, quoted (`"#,##0,, ""M"""` of 1234567 is `1 M`) or not (`"0,K"` of 1234
is `1K`, `"#,0,.0 k€"` of 12345 is `12,3 k€` in fr-FR); commas after the decimal point neither
group nor scale (the engine's results, `crates/locale/tests/oracle`). A letter that is none of
the reference's date, time or numeric characters (`a c d h m n p q s t w y`, `E e`) is a
literal in a number format. Source: the custom numeric format characters of Microsoft Learn's
[FORMAT](https://learn.microsoft.com/en-us/dax/format-function-dax) page. The engine
(2026-12-01, `fmt-` entries of `tests/dax_leftovers`) also reads a date or time letter after a
digit placeholder as a literal (`"#,##0,, M"` of 1234567 is `1 M`, `"0 hh:nn"` of 5 is
`5 hh:nn`, `"0 AM/PM"` is `5 AM/PM`) and drops an `E` or `e` not followed by a sign (`"0 E"` is
`5 `); the 701-probe `FORMAT` corpus still agrees as before.

`FORMAT` with a date or time token before the first digit placeholder (the engine, 2026-12-01,
`fmt-lead-` entries of `tests/dax_leftovers`): when the first section has `d`, `m`, `y`, `h`,
`n`, `s`, `q`, `w`, `c`, `ttttt`, `AM/PM`, `A/P` or `AMPM` outside quotes and escapes before any
`0`, `#` or `.`, the whole format is a date format of the value as a date serial, its digit
placeholders, commas and other letters literal (`"M 0"` of 5 is `1 0`, `"M #,##0"` of 5000 is
`9 #,##0`, `"AM/PM 0"` is `AM 0`); a lone `t`, `a`, `p` or `E` there is not such a token
(`"t 0"` is `t 5`). A date format keeps only its first section, with or without digit
placeholders (`"M;d"` of -5 is `12`, `"M 0;(0)"` of -5 is `12 0`). In a number format any letter
is literal, before the digits too (`"0;M 0"` of -5 is `M 5`, `"#;d 0"` is `d 5`). A literal
between the decimal point and the fraction placeholders stays where it is, between the fraction
digits (the engine, 2026-12-02, `fmd-` entries): `". M 0"` of 5 is `5. M 0`, `"0.0 x 0"` of
1.25 is `1.2 x 5`, `"#.# a #"` of 5 is `5. a `, `"0.%0"` of 1.256 is `125.%6`.

`SUMMARIZECOLUMNS` candidates (the engine, 2026-12-01, `sc-own-` entries): the rows a table's
group-by columns can take are narrowed only by the filters on that table's own columns, from the
filter arguments or the outer context; a filter on another table does not reach them through a
relationship (`SUMMARIZECOLUMNS(Region[Region], Sales[Product], TREATAS({"North"},
Region[Region]))` is North with every product, `Sales[Region]` and `Sales[Id]` are not narrowed
by a filter on `Region` either, a `CALCULATETABLE` filter neither). The expressions then drop the
rows where none that is not under `IGNORE` has a value, so a measure over the fact still gives
no row there while a constant keeps them (`"C", 1`). On a both-direction relationship the
engine gives the same results (2026-12-02, the `bidi-` entries on `bidi.bim`, filters on either
side, group-by columns of both tables): nothing to change. A visual asks such a query, so its groups
are found so too: under a slicer of this month, a product sold in the month before only has its row by
a measure of the month before ([what a visual asks](../dev/visual-queries.md)).

`ROLLUPADDISSUBTOTAL` in `SUMMARIZECOLUMNS` (the engine, 2026-12-01, `rus-sc-` entries): with
several (column, name) pairs, the subtotal levels roll up the last pair, then the last two, up to
all of them (a hierarchy, the grand total last); several `ROLLUPADDISSUBTOTAL` arguments cross
their levels. The flag columns follow every group-by column, in argument order. A column or a
name given twice is an error.

Checked on 2026-12-02 (the engine, `rusf-`, `iss-`, `iss2-` and `cnt-` entries):

- `ROLLUPADDISSUBTOTAL([grandFilter,] group, "name" [, levelFilter] [, group, "name" [,
  levelFilter]]…)`: the grand filter (a table before the first group) applies only at the level
  where every group of that argument is rolled up; a level filter after a pair applies only at
  the level where that group is the last one kept. A group is a column or `ROLLUPGROUP(col, …)`,
  rolled up as one unit with one flag. A `ROLLUPGROUP` straight in `SUMMARIZECOLUMNS` is an error.
- `ISSUBTOTAL(column)` is valid only where the innermost row context binding the column is a
  `SUMMARIZE` group (its `ROLLUP` levels); in a `SUMMARIZECOLUMNS`, `ADDCOLUMNS`, `ROW`, measure,
  `CALCULATE`, `GENERATE` or `FILTER` over the `SUMMARIZE` result, or an iterator over the
  column's table, it is an error. An iterator over another table inside the `SUMMARIZE`
  expression does not hide the group.
- `MINX`/`MAXX` over booleans is an error.
- Counting or iterating a `SUMMARIZE` with `ROLLUP` inside an expression gives fewer rows than
  the table it returns as a query. Checked on 2026-12-02 (`rlc-` entries): see below.

`SUMMARIZE` with `ROLLUP` (the engine, 2026-12-02, `rlc-`, `smp-`, `scr-`, `nv-` entries;
2026-12-03, `sxt-`, `nvv-`, `nlf-`, `rqo-`, `rgo-`;
`preview_eval_levels.rs`):

- Used inside an expression, the result keeps only the columns its reader uses: rows equal on
  those columns at the same level count once. `COUNTROWS`, `COUNTX`/`SUMX`/`AVERAGEX`/
  `CONCATENATEX` of a constant, `FILTER(…, TRUE())`, `ADDCOLUMNS` of constants, `TOPN` and
  `SELECTCOLUMNS` read no column, so `COUNTROWS(SUMMARIZE(T, ROLLUP(a, b)))` is the number of
  levels (3; blank over an empty table). An expression adds the columns it reads (`FILTER`,
  `ADDCOLUMNS`, `TOPN`'s order, `GENERATE`'s table); `UNION`, `CROSSJOIN` and `GENERATE` keep
  each side's rows apart. An expression that reads the filter context or the data (a measure over
  data, `SUM`, `VALUES`, `SELECTEDVALUE`, `HASONEVALUE`, `COUNTROWS` of a table) keeps every row;
  constants, `ISSUBTOTAL`, `ISFILTERED`, `ISINSCOPE`, `ISCROSSFILTERED`, `CALCULATE` of a constant
  and `COUNTROWS(ALL(…))` do not. `DISTINCT`, `EXCEPT` and a query's own output read every column.
- A measure or `CALCULATE` evaluated in the row context of such rows (a context transition) is an
  error; a measure added by `SUMMARIZE` itself on a subtotal row does not filter the rolled-up
  columns.
- Each level's rows come in the order of the values' first rows, the group-by columns taken in
  the table's column order, the last first: `ROLLUPGROUP(Sales[Product], Sales[Region])` orders
  by Product, then Region, as Region comes before Product in `Sales` (2026-12-03, `rgo-`).
- `ROLLUP` items are columns or `ROLLUPGROUP(columns)`, rolled up together; a bare `ROLLUPGROUP`
  in `SUMMARIZE` rolls up like a `ROLLUP` of its columns; group-by columns may follow the
  `ROLLUP`; a second `ROLLUP` or `ROLLUPGROUP` is an error.
- `ROLLUP` in `SUMMARIZECOLUMNS` is an error.
- `NONVISUAL(filter)` in `SUMMARIZECOLUMNS` filters the rows and the measures like any filter,
  but `ALLSELECTED` does not restore it; it may only filter plain group-by columns (not those of a
  `ROLLUPADDISSUBTOTAL`), else it is an error. `NONVISUAL(VALUES(col))` is valid when `col` is a group-by column
  and an error otherwise, like any other filter table; a column without lineage is allowed and
  filters nothing (`NONVISUAL({"East"})`); `EXCEPT` or `INTERSECT` straight inside `NONVISUAL` is
  an error, but not under `FILTER` or `CALCULATETABLE` (2026-12-03, `nvv-`).
- A filter table whose columns all lack lineage (`{"East"}`, `ROW`, `GENERATESERIES`) filters
  nothing in `CALCULATE`, `CALCULATETABLE` and `SUMMARIZECOLUMNS` (2026-12-03, `nlf-`).
- `SUMX`, `MINX` and `MAXX` over a table expression take the type of what they read in its
  columns: `SUMX(SELECTCOLUMNS(Sales, "i", Sales[Id]), [i])` is `int64`, over a Currency column
  `decimal`; the columns' types are told from `SELECTCOLUMNS`, `ADDCOLUMNS`, `SUMMARIZE`,
  `SUMMARIZECOLUMNS`, `GROUPBY`, `ROW`, table constructors, `DATATABLE`, `GENERATESERIES`,
  `FILTER`, `TOPN`, `CALCULATETABLE`, `UNION` (types widened), `EXCEPT`, `INTERSECT`, joins and
  variables (2026-12-03, `sxt-`).
- `SUMX`, `AVERAGEX` and `COUNTX` over booleans are errors, as `MINX` and `MAXX` are.

Known differences (`KNOWN` in `coverage_oracle_matches_the_engine`): BIcraft has one number
type, so a blank or a sum of integers can come out typed `double` where the engine says `int64`
(`ABS(BLANK())`, `BLANK() + 1`), `1E15 & ""` is `1000000000000000` (the engine keeps the double's
`1E+15`), `ISERROR(1 / 0)` is FALSE (TRUE in the engine), `AVERAGEX` over Currency values is
typed `double`.

## Functions evaluated since 2026-12-23 (G442)

A test calls every function of the catalogue once (`crates/engine/src/preview_eval_catalog_tests.rs`),
so the count is measured, and a function that starts or stops being evaluated fails it. On
2026-12-23: **437 of 472 evaluated**, 306 before; since 2026-12-24 438, with `USERCULTURE`; since 2027-01-01 **439**, with `AMORDEGRC`; 33 refused, listed below. The row-by-row evaluator
(`preview.rs`), a fast path over one table, computes 36 of them and none the general evaluator does
not.

| Module | Functions |
|---|---|
| `preview_eval_finance.rs` | `PMT`, `PV`, `FV`, `NPER`, `RATE`, `IPMT`, `PPMT`, `ISPMT`, `CUMIPMT`, `CUMPRINC`, `EFFECT`, `NOMINAL`, `PDURATION`, `RRI`, `SLN`, `SYD`, `DB`, `DDB`, `VDB`, `AMORLINC`, `AMORDEGRC`, `DOLLARDE`, `DOLLARFR`, `XNPV`, `XIRR` |
| `preview_eval_bonds.rs` | `COUPDAYBS`, `COUPDAYS`, `COUPDAYSNC`, `COUPNCD`, `COUPNUM`, `COUPPCD`, `PRICE`, `YIELD`, `DURATION`, `MDURATION`, `ODDFPRICE`, `ODDFYIELD`, `ODDLPRICE`, `ODDLYIELD`, `PRICEMAT`, `YIELDMAT`, `ACCRINT`, `ACCRINTM`, `DISC`, `INTRATE`, `RECEIVED`, `PRICEDISC`, `YIELDDISC`, `TBILLEQ`, `TBILLPRICE`, `TBILLYIELD` |
| `preview_eval_stats.rs` | `NORM.DIST`, `NORM.INV`, `NORM.S.DIST`, `NORM.S.INV`, `CHISQ.DIST`, `CHISQ.DIST.RT`, `CHISQ.INV`, `CHISQ.INV.RT`, `T.DIST`, `T.DIST.2T`, `T.DIST.RT`, `T.INV`, `T.INV.2T`, `BETA.DIST`, `BETA.INV`, `EXPON.DIST`, `POISSON.DIST`, `CONFIDENCE.NORM`, `CONFIDENCE.T` |
| `preview_eval_linest.rs` | `LINEST`, `LINESTX` |
| `preview_eval_outer.rs` | `EARLIER`, `EARLIEST`, `ISAFTER`, `ISONORAFTER`, `PATH` |
| `preview_eval_described.rs` | `TOCSV`, `TOJSON`, `COLUMNSTATISTICS` |
| `preview_eval_metadata.rs` | 36 `INFO.*` functions ("INFO functions" below) |
| `preview_eval_math.rs` | `ACOT`, `ACOTH`, `ISNUMERIC`, `ISSTRING`, `ISBOOLEAN`, `ISDATETIME`, `ISCURRENCY`, `ISDECIMAL`, `ISINTEGER`, `ISINT64`, `ISDOUBLE` |
| `preview_eval.rs` | `RAND`, `RANDBETWEEN`, `EVALUATEANDLOG`, `DETAILROWS`, `TABLEOF` |

Sources: each function's page of the public DAX reference
(`https://learn.microsoft.com/dax/<name>-function-dax`, read 2026-12-23), whose examples are tests
(`crates/engine/tests/model/dax_functions_tests.rs`). **Documented, not compared with the engine**,
but for one thing: the engine's verdicts in the signature corpus
(`crates/dax/tests/oracle/signatures.json`), which say of 910 calls whether they have a value,
are compared by `a_call_has_a_value_where_the_engine_gave_one`; its list `APART` names every call
where BIcraft and the engine differ, and why. Four rules of the pages gave way to them: `ACCRINTM`
takes an issue equal to the maturity (0), `ISPMT` a period past the last, `XNPV` cash flows of one
sign, and `BETA.INV` refuses a probability of 1. Where a page leaves a rule open, the call is refused
in words; [G442](../gaps-open.md#g442-dax-functions-still-refused-2026-12-23) lists each one, to be
settled in Power BI Desktop.

### Functions refused

| Functions | Why |
|---|---|
| `EXTERNALMEASURE`, `APPROXIMATEDISTINCTCOUNT` | they need a model of a service, or a DirectQuery source that has the function |
| `USEROBJECTID` | the reader's identifier in Microsoft Entra ID, which the evaluator is not given |
| `TEXTCONTAINS`, `TEXTSIMILARITY` | they read the engine's full-text index |
| `SAMPLECARTESIANPOINTSBYCOVER` | its page does not say which points it keeps (an empty table for a size of 0 or less) |
| `NATURALJOINUSAGE` | it has no page |
| `INFO.CALCDEPENDENCY`, `INFO.DEPENDENCIES`, `INFO.FUNCTIONS`, `INFO.CSDLMETADATA`, `INFO.CATALOGS`, `INFO.PROPERTIES` | what a running engine works out, or knows of its server and connection |
| the other 20 `INFO.*` functions: `ATTRIBUTEHIERARCHIES`, `ATTRIBUTEHIERARCHYSTORAGES`, `COLUMNPARTITIONSTORAGES`, `COLUMNSTORAGES`, `DELTATABLEMETADATASTORAGES`, `DICTIONARYSTORAGES`, `GENERALSEGMENTMAPSEGMENTMETADATASTORAGES`, `HIERARCHYSTORAGES`, `PARQUETFILESTORAGES`, `PARTITIONSTORAGES`, `RELATIONSHIPINDEXSTORAGES`, `RELATIONSHIPSTORAGES`, `SEGMENTMAPSTORAGES`, `SEGMENTSTORAGES`, `STORAGEFILES`, `STORAGEFOLDERS`, `STORAGETABLECOLUMNS`, `STORAGETABLECOLUMNSEGMENTS`, `STORAGETABLES`, `TABLESTORAGES` | how the engine stores a loaded model |

`USERNAME` and `USERPRINCIPALNAME` have a value under View as and a server's model roles only.

### Rows around the current one

- `EARLIER(column [, n])` is the value of the column `n` passes further out, 1 when left out. A pass
  is a row context that holds the column: that of its table, or of a table a query made with it.
  Fewer passes than asked for is an error, as the page says, and so is an `n` that is not a whole
  number from 1. `EARLIEST(column)` is the outer one of two passes; with more, the page does not say
  whether it is the first or the last, and the call is refused with the `EARLIER` to write instead.
  Where only one of several row contexts holds the column, both are refused.
- In the condition of a `FILTER` or the expression of an iterator, an `EARLIER` outside any inner row or
  filter context has one value for all the rows: it is read once and stands as a variable, so the
  condition takes the paths of a comparison with one ([engine.md](../dev/column-store.md#conditions-on-one-column)
  "Conditions of a `FILTER`").
- `ISONORAFTER(a, b [, order], …)` tells whether a row sorts after the values `b`, or at them;
  `ISAFTER` the same without the equal ones. The first pair that differs decides, as `ORDER BY a, …
  START AT b, …` would: a blank is before every other value, and `DESC` turns one pair around.
  Texts compare as `ORDER BY` sorts them. An order other than `ASC` or `DESC` is refused.
- `PATH(id, parent)`: the parents are read from the whole table. A blank identifier has a blank path;
  a parent the table does not hold, a parent on several rows with different parents, an identifier
  with a vertical bar, columns that are not both whole numbers or both texts, and parents that go
  round in a circle are errors. Refused: an identifier on several rows with one parent (the page
  tells two results), and a parent the filters or the roles hide.

### Financial functions

- Numbers: a blank is 0; the arguments the pages round are rounded to the nearest whole number, halves
  away from zero; a result that is not a finite number is an error. Annuities are computed through
  `ln(1 + rate)` and keep their digits for small rates. `RATE` stops after 20 steps, as its page says.
  A payment type other than 0 or 1 is refused.
- Days are counted as `YEARFRAC` counts them, which the engine confirmed. Coupon dates go back from the
  maturity by whole months; a maturity on the last day of a short month, where the page does not say
  whether the other coupons fall on their month's last day, is refused when it matters. So are:
  30/360 counts whose two parts do not make a coupon period, a whole coupon period by actual/360 or
  actual/365, `ODDFPRICE` and `ODDFYIELD` with a first coupon longer than the others, `PRICEMAT`
  and `YIELDMAT` by actual days over years of different lengths, `ACCRINT` with `calc_method` FALSE
  (the page's text and example disagree), and `VDB` and `DDB` of an asset worth more at the end than it cost.
- `VDB` of a part of a period is that part of its depreciation, at the start as at the end (Desktop, 2027-01-01: 3,200 from 0.5 to 1.5).
- `AMORDEGRC` gives whole amounts (Desktop, 2027-01-01: 776 for the page's example). Refused: the last periods, whose higher shares the page
  gives without saying which they are, an amount that depends on whether those before were rounded, and one that leaves less than the salvage value.
- `YIELD` and `ODDFYIELD` are solved to the last digits; the pages' results differ from them at the
  tenth.
- Neither `XIRR` nor `XNPV` depends on the order of the rows: `XNPV` discounts from the earliest date (Desktop, 2027-01-01).

### Distributions, regressions, random numbers and types

- Distributions are computed from their definitions (NIST Digital Library of Mathematical Functions) and
  agree with 378 values worked out with mpmath 1.4.1 within 2·10⁻¹³ of each (measured; two more of its
  values, about 10⁻⁵⁷, were negative by its own rounding). The
  example of `CHISQ.INV`'s page (5.318520074 for a probability of 0.93 and 1 degree of freedom) is the value for
  2 degrees; for 1, the definition gives 3.28302, and so does BIcraft. `T.DIST` rounds its degrees of freedom, and the parameters of
  the beta distribution are taken as they are (Desktop, 2027-01-01). Refused: degrees of freedom that are not whole in the other functions
  of the t distribution, `T.DIST.2T` of a negative number, more than 10¹⁵ events of `POISSON.DIST` (from 10¹⁰ on, by the expansion for large
  parameters, [DLMF 8.12](https://dlmf.nist.gov/8.12)), and an `alpha` or `beta` above 10¹⁰, whose series would need too many terms.
- The t distribution holds its digits for any degrees of freedom: from 10⁶ to 10¹⁶, 50 values agree within
  2·10⁻¹⁴ with its expansion around the normal distribution, or the integral itself where that expansion
  has fewer digits (measured 2026-12-24). The density of the
  beta distribution at a bound is its limit: 0, or the other parameter when the bound's own is 1, but for `BETA.DIST(0, 1, 1, FALSE())`, an error in Desktop (2027-01-01). An
  infinite bound is an error.
- `LINEST` and `LINESTX` give one row with the page's columns. With `const` FALSE the line goes through the origin: the two columns of the
  intercept are not there, and the sums of squares are those of the values themselves. A blank y of `LINEST` is 0 (both: Desktop, 2027-01-01).
  Refused: a blank x, a blank of `LINESTX`, an x that is constant or depends on the others, as many coefficients as rows.
- `RAND` and `RANDBETWEEN` draw another number at each call and evaluation. They are never kept nor
  shared by a fast path.
- `ISCURRENCY` and `ISDECIMAL` are true of a fixed decimal number; `ISINT64`, `ISINTEGER` and `ISDOUBLE`
  go by the type of the expression, a number without decimals whose type is not known being
  refused. `ACOT` of a negative number is past a right angle: `ACOT(-2)` is 2.678 (Desktop, 2027-01-01).
- `EVALUATEANDLOG` gives its argument, without a trace event. `DETAILROWS([Measure])` evaluates the
  measure's detail rows expression, else its table's, else gives the table's rows. `TABLEOF` takes a
  column, a measure or a calendar.

### Tables left out, the reader's language

Added on 2026-12-24 (G442), from the pages of
[COUNTROWS](https://learn.microsoft.com/dax/countrows-function-dax),
[ALLEXCEPT](https://learn.microsoft.com/dax/allexcept-function-dax),
[FIRSTNONBLANK](https://learn.microsoft.com/dax/firstnonblank-function-dax) and
[USERCULTURE](https://learn.microsoft.com/dax/userculture-function-dax); documented, not compared with the engine, which only says that
the first two and `USERCULTURE()` have a value (signature corpus).

- `COUNTROWS()` counts the home table of the expression that calls it: that of the measure (its dynamic format string and
  detail rows included) or of the calculated column, whichever measure or query calls that one. A query and a calculated
  table have none: refused there. It is a dependency on that table (`crates/dax/src/home.rs`).
- `ALLEXCEPT(table, column, …)` read as a table has the rows of the table that the filters on these columns leave, and no
  other filter: neither those on its other columns nor those of related tables, unless the column named is one of theirs.
  A row context is not a filter. The blank row for facts without a match is one of its rows where the filters kept leave it, as of `ALL` (Desktop, 2027-01-01).
- `FIRSTNONBLANK` and `LASTNONBLANK` take "a table with a single column": its values in the current context, in their order,
  the expression evaluated with each as the row context. A table of several columns is refused.
- `USERCULTURE()` is the culture whose translations are shown (`view.set_culture`, `report.render {culture}`), else the
  language of the visuals' texts (`view.set_language`, `report.render {ui_language}`, which the app sets to its own), `en-US`
  when none was chosen. One without a country (`fr`) is refused, the page giving "language code-country code". So is a call in
  a calculated table or column, whose value a refresh fixes, and in the row filter of a role. Kept answers follow the language.

### Tables as text

`TOCSV(table [, rows [, delimiter [, headers]]])` and `TOJSON(table [, rows])` write 10 rows unless told
otherwise, the columns named `'Table'[Column]`, in the layout of the pages' examples (`rowCount` is the
whole table's). Those hold whole numbers and texts. `TOCSV` writes the others as Desktop did (2027-01-01): a date `2/29/2024`, `1.5`, `TRUE`,
nothing for a blank, and a text with a quote or the delimiter between quotes, its own doubled. Not asked, so refused: a fixed
decimal number, a moment of the day, a text on several lines, a date or a decimal number in another culture than `en-US`, and all but
whole numbers and texts in `TOJSON`.

`COLUMNSTATISTICS()` gives, for each column of the model, its smallest and largest value, how many
different values it holds (a blank is one) and the length of its longest text. It is an error under a
filter and refused under the model's roles.

### Odd calendars

Added on 2026-12-24 (G570). The time functions are compared with rows a separate program makes from
the reference pages, over retail years of 52 and 53 weeks (4-5-4 and 4-4-5), ISO weeks, April years over a
date table cut inside its months with facts on both sides, working days with a month missing and a time of
day, several moments a day, and the automatic date table
(`crates/engine/tests/odd_calendars/`, `SOURCE.txt` there). Nothing in it was compared with Desktop: where
the page leaves a doubt, the reading taken is below, and [G571](../gaps-open.md#g571-time-functions-what-only-desktop-can-settle-2026-12-24)
lists what to try there.

- **`year_end_date`.** The page of `STARTOFYEAR` takes "any string that resolves to a month/day": month and day in the
  culture's order (`6/30`, `30/06`; `ja-JP` is month first; a model without a culture reads as `en-US`), a year
  first (`2023-06-30`) or a month's name in the culture's language (`Jun 30` in English, `30 juin` in French). The
  year is dropped. A day no year has (`6/31`) is refused. Desktop, 2027-01-01, in French on a model in `en-US`: `3/6` is the 3rd of June and `Jun 30` is refused. So it
  reads the text in the language of Windows, and BIcraft in that of the model, which is what a reader in the United States has.
- **February.** `2/28` is that day in every year: February 29 then opens the next one. `2/29` is no day of most years: Desktop takes it, and the year to date on
  2008-03-31 has the sales since January or the start of February (136). It is read as a month and a year, the first of February 2029: a text that is no date is
  refused there, so it was one, and this is the only one that gives that figure. `2024-02-29`, with its year, is February's last day.
- **Dates that hold a time.** A period has every value of its days, and the shifts and `DATESBETWEEN` work on days:
  a start or an end at 10:00 counts for its whole day. `FIRSTDATE`, `LASTDATE`, `STARTOF*` and `ENDOF*` give one
  value, the balances read a whole day.
- **`DATESINPERIOD` from a month's last day** ends on a month's last day: February 28 a month back starts on
  February 1.
- **Days that do not follow each other** (January and March of one year, a month of two years) are moved one by one by `DATEADD`
  and `SAMEPERIODLASTYEAR`. They are an error where the table of the dates is on the one side of a relationship in use that
  filters both ways, and only there: Desktop 2.161.851.0, 2026-12-29 (from 2026-12-28 to that day BIcraft refused them everywhere). Days that the column does not have, the Sundays of a table of
  working days, leave nothing out: that reading is ours ([G986](../history/gaps-done.md#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31)).
- **A date table that stops early.** `ENDOF*` and `CLOSINGBALANCE*` read its last day in the period. `OPENINGBALANCE*`
  reads the day before the period, and is blank when the table lacks that very day (a Sunday, in a table of
  working days).
- **Facts beyond the date table** are the blank member of its columns, whichever relationship leaves them out,
  active or not ("The blank member of a table", below).
- **Week 53.** Over a calendar, the last week of a 53-week year has no week a year before (`BLANKS`), and the last
  week of a 52-week one takes both weeks 52 and 53 of a longer year (`EXTENDING`).

### Every function at its edges

Added on 2026-12-24 (G584). Blank, empty text, 0, negative, very large and very small numbers, dates before 1900,
texts that look like numbers, True, empty tables, one row, ties, arguments left out, errors inside and
totals, each compared with what a separate program works out from the reference pages
([dax-oracle.md](../dev/dax-oracle.md#every-function-at-its-edges)). Corrected, from
the page of each function unless said otherwise:

- **A blank number.** `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `TRUNC` and `SQRT` of a blank are blank, as the engine gave for
  every other function of a number whose result for 0 is 0; `MOD` too, by its page's formula. They were 0.
- **Rounding.** A number with no more decimals than asked for stays as it is: `ROUNDUP(0.07, 2)` was 0.08,
  `ROUNDDOWN(0.29, 2)` 0.28 and `ROUNDUP(700, -2)` 800. `FLOOR(0.3, 0.1)` is 0.3, "an exact multiple"; it was 0.2.
  `ROUNDUP`, `ROUNDDOWN`, `TRUNC` and `MOD` of a fixed decimal number are one.
- **`IFERROR` and `ISERROR`** take infinity and what is not a number for errors: `IFERROR([A] / [B], 0)` gave infinity
  where `[B]` is 0 (`ISERROR(1 / 0)` is TRUE in the engine).
- **`OR`** stops at the first TRUE.
- **Dates.** `EDATE` and `EOMONTH` round their months (1.5 is 2) and refuse a result past 9999; `DATEVALUE` reads
  `20/4/2018` in a month-first culture, and a date without its year as one of this year; `MIN` and `MAX` of two
  dates are a date; `CONVERT` to a date refuses what is after 9999; `NETWORKDAYS` of two blanks is blank.
- **Texts.** `SEARCH` and `CONTAINSSTRING` take hiragana, katakana, half-width and full-width letters for the same;
  `REPT` zero times is an empty text (Desktop, 2027-01-01; its page says a blank), and past 32,767 characters an error; `UNICHAR` refuses what XML has no character for.
- **Tables.** `FIRSTNONBLANKVALUE` and `LASTNONBLANKVALUE` add the column's value to the filter context: over
  `SUM(…)`, without a measure, they gave the sum of every row. `GENERATESERIES` of fixed decimal numbers counts in
  ten thousandths: from 0 to 0.3 by 0.1 it lost 0.3. `NATURALINNERJOIN` and `NATURALLEFTOUTERJOIN` join columns made in
  the query by their name. `RANK.EQ` of a value that is not in the column is blank.
- **Bounds.** `LCM` refuses a result of 2^53 and more, `COT` angles of 2^27 and more. `GCD` takes such numbers and `PERMUT(0, 0)` is 1, whatever their pages say (Desktop, 2027-01-01).
  `PERMUT` counts past 170; `PATHITEM` of a blank path is blank, and refuses a type other than 0 and 1.
- **Digits.** `NPER` keeps its digits for a small rate or a large payment, `ACOT` for a large number.

**What the pages leave open**, and what BIcraft gives. Each is in the corpus with its reason, and only has to be the
same on every path; [G584](../gaps-open.md#g584-every-dax-function-at-its-edges-what-only-desktop-can-settle-2026-12-24)
lists those to try first in Desktop.

| Functions | What the page does not settle | BIcraft gives |
|---|---|---|
| `YEAR`, `MONTH`, `DAY`, `HOUR`, `MINUTE`, `SECOND`, `WEEKDAY`, `WEEKNUM`, `EDATE`, `EOMONTH` | a blank date | blank |
| `YEARFRAC` | a blank date | that of 1899-12-30 |
| `CALENDAR` | a blank date | an error |
| `DATEVALUE`, `TIMEVALUE` | a blank text; for the first, a time alone | blank; 1899-12-30 |
| `HOUR`, `MINUTE`, `SECOND` | a number below 0; a date before 1899-12-30 | its fraction without the sign, −0.25 is 06:00 (Desktop, 2027-01-01); the time it was made with |
| `TIME` | one negative part, the whole being positive | the time they add up to |
| `WEEKDAY`, `WEEKNUM`, `NETWORKDAYS` | a return type or a weekend number not listed; holidays of several columns | an error |
| `ACOSH`; `ACOTH` | a blank, 0 being out of their domain | an error (Desktop, 2027-01-01); not a number |
| `COT`, `COTH` | a blank | an error |
| `POWER` | 0 to a negative power | an error |
| `DIVIDE` | a blank divided by 0 | the alternate result |
| `GCD`, `LCM` | blanks only; a blank | 0 |
| `FLOOR`, `ISO.CEILING`, `MROUND` | a multiple of 0 | 0 (as the engine for `CEILING`) |
| `ROUND` | 1.005 at two decimals, whose binary value is below | 1.01, by the digits written (Desktop, [above](#round-by-the-digits-written)) |
| `MROUND` | a half whose binary value is below | by the digits written: `MROUND(0.15, 0.1)` is 0.2 (Desktop, 2027-01-01) |
| `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `TRUNC`, `FIXED` | a number of digits that is not whole | truncated |
| `QUOTIENT` | 0.6 by 0.2, whose binary quotient is below 3 | 2 |
| `FACT` | −0.5 | 1 |
| `BITAND`, `BITOR`, `BITXOR`, `BITLSHIFT`, `BITRSHIFT` | a number that is not whole: "truncated", where the engine rounds in `GCD` and `ISEVEN` | rounded |
| `BITLSHIFT`, `BITRSHIFT` | 64 bits and more; a negative number to the right | shifted by 63 at most; its sign comes in |
| `LEFT`, `RIGHT`, `MID`, `REPLACE`, `FIND`, `SEARCH`, `SUBSTITUTE`, `REPT` | negative counts, positions and instances below 1 | an error, or for the searches the value when not found |
| `LEFT`, `RIGHT`, `MID` | counts and positions that are not whole | rounded (Desktop, 2027-01-01) |
| `REPLACE`, `FIND`, `SEARCH`, `SUBSTITUTE`, `REPT` | the same | truncated |
| `REPLACE` | a position past the end; a blank by a blank | added at the end; an empty text |
| `FIND`, `SEARCH` | an empty text looked for from another start, or in an empty text | the start |
| `UNICODE` | an empty text, a blank | an error |
| `UPPER` | `ß`, whose capital is two letters | `SS` |
| `FIXED` | a blank; −0.001 at two decimals | `0.00` |
| `FORMAT` | a text or a logical value under a number's format | the text's number, or the text; −1 for TRUE |
| `VALUE` | which signs of currency, percentages, brackets and exponents are "recognized" | `$12`, `(5)`, `1e3` yes, `12%` no |
| `CONVERT` | to a date, a text that writes a number | an error |
| `AND`, `OR`, `NOT`, `IF`, `CONVERT` | an empty text as a condition | FALSE |
| `AND` | an error after a FALSE | the error |
| `IF.EAGER` | an error in the branch not taken | the other branch |
| `SWITCH` | a blank beside 0, an empty text or FALSE | they do not match |
| `MIN`, `MAX` (two values) | a date and a number; a text or a logical value | a number; an error for a text, 0 or 1 |
| `MIN`, `MINX` | a blank among positive values ("blanks are counted") | the smallest value |
| `MAXA`, `MINA` | no value: "returns 0", which would show every category without a row | blank |
| `STDEV.*`, `VAR.*` and their `X` | fewer than two values: "an error" | not a number for `.S` of one value (an error for `STDEV.S` of a fixed decimal one), 0 for `.P` (Desktop, [above](#deviations-of-one-row)); blank for none |
| `AVERAGE`, `AVERAGEX` | rows of blanks only: blank, or the 0 the page speaks of | blank |
| `AVERAGEA` | whether a blank cell counts; whether fixed decimal numbers give one | no; no |
| `MEDIANX` | a blank: "does not ignore blanks", and "equivalent" to `MEDIAN`, which does | 0 among numbers (Desktop, 2027-01-01: the median of 1, a blank and 4 is 1); blank of blanks alone, which was not asked |
| `MEDIAN`, `PRODUCT`, `GEOMEAN`, `PERCENTILE.*`, `DISTINCTCOUNTNOBLANK`, `CONCATENATEX` | no value at all | blank |
| `GEOMEAN`, `GEOMEANX` | 0 or a negative number | an error |
| `PATHITEM`, `PATHCONTAINS` | an empty item; a position that is not whole; a blank item | an empty text; rounded; found in a path with an empty item |
| `LOOKUPVALUE` | rows found whose value is a blank, with an alternate result | the blank |
| `LOOKUPVALUE`, `ALLCROSSFILTERED` | whether a relationship that `CROSSFILTER` or `USERELATIONSHIP` changes around them counts | the model's own directions do |
| `TREATAS` read as a table | whether a value the column lacks is a row; as a filter it changes nothing | it is |
| `PMT` and the other annuities | a type other than 0 or 1 | refused |
| securities | a date before 1900 | 1899-12-30 and after |
| `DOLLARDE`, `DOLLARFR` | a fraction of 1 or a power of ten | as the formula |
| time functions | no date in the filter context; `DATESINPERIOD` of no interval | an empty table |
| `NORM.*`, `T.*`, `CHISQ.INV*`, `DB`, `DDB`, `RRI` | an argument out of its range that the page does not list | an error, or refused |

## Calendar

Date serials are OLE Automation dates: days from 1899-12-30, the time of day as the fraction.
DAX, M and the VertiPaq storage share them, and the DAX and M functions accept 0100-01-01
(serial −657 434) to 9999-12-31 (2 958 465). Serials have no 1900-02-29: serial 60 is
1900-02-28 and 61 is 1900-03-01 (Excel's 1900 leap-year bug is not part of DAX or M). Days
before the epoch are negative serials, and `-1.25` is 1899-12-28 18:00 (the fraction counts
forward from the floor).

All calendar math goes through `bicraft_locale::calendar` (ROADMAP M11.9, docs/dev/method.md
decision 3), which is built on the `jiff` crate (`civil::Date`, dates only, `std` without its
time zone features; it replaced `chrono`, flagged unmaintained, in M11.43): civil date ↔ day
number, leap years, month lengths, month shifts with the day clipped (`EDATE`,
`Date.AddMonths`, `DATEADD`), month ends, ISO weeks (`WEEKNUM(…, 21)`).
DAX (`crates/engine/src/preview_eval*.rs`, `preview_filters.rs`), M (`crates/data`), the
.NET and VB patterns of `bicraft-locale`, the readers and writers (`pbix`, `metadata`,
`databricks`) and the timestamps of logs and files use it; no crate keeps its own copy of the
calendar any more. jiff's range (years −9999 to 9999) holds every day DAX and M accept; beyond
it (carries past 9999 and hostile input), the module answers with the same calendar's
400-year-cycle arithmetic (`calendar::fast`), which a test checks against jiff on every day DAX
and M accept, on the first and last thousand days of jiff's range and on every 97th day in
between. The weekday is that arithmetic too (`x mod 7`), with the same answers.

**Differential test.** `crates/engine/tests/calendar_golden.rs` runs a generated corpus
(167 values: the days around the epoch, leap days of 1900/2000/2100/2400, month starts and ends
of 2023–2024, ISO week edges, years 100 and 9999, negative and fractional serials, values out of
range, and 50 pseudo-random days) through the DAX date functions (`YEAR` … `SECOND`, `WEEKDAY`,
`WEEKNUM` with every return type, `EOMONTH`, `EDATE`, `DATEDIFF` in every unit, `YEARFRAC` in
every basis, `NETWORKDAYS`, `FORMAT`, `CALENDAR`, `DATE` argument carries, `TIME`, `DATEVALUE`),
33 time-intelligence functions over a 2019–2025 calendar under single-day and whole-month
filters, 48 M `Date.*`/`DateTime.*` functions per day, `DateTimeZone` switches across days,
months and years, culture parsing, and `bicraft-locale`'s .NET and VB patterns in three
cultures. The answers (`tests/calendar/golden.txt`) were recorded from the hand-written code
before the move to chrono, and the ported code gives the same 4 134 lines: the port changed no
answer, and neither did the move from chrono to jiff (M11.43). `BICRAFT_BLESS=1` rewrites the file for a change that is meant.

**Speed.** `crates/engine/tests/calendar_bench.rs` (ignored, `--ignored --nocapture`) times DAX
date functions over a million rows, M date functions over 300 000 values and CSV date columns;
`cargo test -p bicraft-locale calendar_speed -- --ignored --nocapture` times the conversions
alone. Measured on the maintainers' machine (test profile, 2026-11-05): the end-to-end timings
are unchanged by the move (within run-to-run noise, see the M11.9 progress-log line); per call,
chrono's conversion of a serial to a date costs about 14 ns against 12 ns for the arithmetic and
its ISO week is ×2.5 faster than the arithmetic's. After the move to jiff (2026-11-23, same
machine and profile, one run of `calendar_speed` while other builds were running): a serial to a
date 22 ns against 13 ns for the arithmetic, a date to a serial 18 ns against 11 ns, a month
shift 91 ns, an ISO week 40 ns against 37 ns; the end-to-end benches were not rerun.
## INFO functions

The `INFO.*` functions return the model's metadata as DAX tables, with the columns of the
matching `TMSCHEMA_*` schema rowsets; the four `INFO.VIEW.*` return the same objects with names
instead of IDs. BIcraft evaluates 46 of the 72: ten over the tables, columns, measures, partitions,
relationships and the model (`crates/engine/src/preview_eval_info.rs`), and 36 over the other objects
(`preview_eval_metadata.rs`, "The model's other objects" below). The others are in the catalog (the
validator knows them) and are refused by the evaluator by name ("Functions refused" above).

Source: Microsoft's DAX reference (learn.microsoft.com/dax), the overview page "INFO functions"
(updated 2026-04-13) and each function's page (column tables and the "Applies to" line, updated
2026-08-14 for `INFO.TABLES`/`PARTITIONS`/`MODEL`/`COLUMNS`/`MEASURES`, 2026-11-02 for
`INFO.VIEW.*`). **Documented, not measured** unless a cell says otherwise: the probes for
Desktop and the maintainers' checklist are in `tools/info-oracle/`.

### Where they run

| Function | Measure | Calculated column | Calculated table | Row filter | DAX query |
|---|---|---|---|---|---|
| `INFO.VIEW.TABLES`, `.COLUMNS`, `.MEASURES`, `.RELATIONSHIPS` | yes | yes | yes | not documented (allowed) | yes |
| every other `INFO.*` | no | no | no | not documented (refused) | yes |

BIcraft applies the same rule, so a measure that BIcraft accepts is one Desktop accepts:

- The validator refuses a query-only `INFO.*` call in a measure, calculated column, calculated
  table or row filter (`info-query-only`, an error: `measure.add`, `table.add`, `column.add` and
  the other edits refuse it without `force`). A `DEFINE MEASURE` or `DEFINE TABLE` of a query may
  call them (not documented; allowed).
- The evaluator refuses them inside a measure of the model (one that `force` let in, or a file
  that holds one): the call fails with "can only be used in a DAX query".

So `Last refresh = MAXX(INFO.PARTITIONS(), [RefreshedTime])` is **not** a measure Desktop
accepts: `INFO.PARTITIONS` is query-only, and no `INFO.VIEW.*` function has a refresh time. The
allowed way to show the last refresh in a visual is a table refreshed with the data:
`table.add_refresh_info` adds one (`docs/dev/mcp.md`, "Refresh info table"). `INFO.PARTITIONS` stays
the way to read the refresh state in a DAX query (`dax.evaluate`).

### Columns and values

Columns, in this order, with the types the reference gives:

- `INFO.TABLES` (20): `ID`, `ModelID`, `Name`, `DataCategory`, `Description`, `IsHidden`,
  `TableStorageID`, `ModifiedTime`, `StructureModifiedTime`, `SystemFlags`,
  `ShowAsVariationsOnly`, `IsPrivate`, `DefaultDetailRowsDefinitionID`,
  `AlternateSourcePrecedence`, `RefreshPolicyID`, `CalculationGroupID`, `ExcludeFromModelRefresh`,
  `LineageTag`, `SourceLineageTag`, `SystemManaged`.
- `INFO.PARTITIONS` (23): `ID`, `TableID`, `Name`, `Description`, `DataSourceID`,
  `QueryDefinition`, `State`, `Type`, `PartitionStorageID`, `Mode`, `DataView`, `ModifiedTime`,
  `RefreshedTime`, `SystemFlags`, `ErrorMessage`, `RetainDataTillForceCalculate`, `RangeStart`,
  `RangeEnd`, `RangeGranularity`, `RefreshBookmark`, `QueryGroupID`, `ExpressionSourceID`,
  `MAttributes`.
- `INFO.MODEL` (24): `ID`, `Name`, `Description`, `StorageLocation`, `DefaultMode`,
  `DefaultDataView`, `Culture`, `Collation`, `ModifiedTime`, `StructureModifiedTime`, `Version`,
  `DataAccessOptions`, `DefaultMeasureID`, `DefaultPowerBIDataSourceVersion`, `ForceUniqueNames`,
  `DiscourageImplicitMeasures`, `DataSourceVariablesOverrideBehavior`,
  `DataSourceDefaultMaxConnections`, `SourceQueryCulture`, `MAttributes`,
  `DiscourageCompositeModels`, `AutomaticAggregationOptions`, `DisableAutoExists`,
  `VersionMarker`.
- `INFO.COLUMNS` (41): `ID`, `TableID`, `ExplicitName`, `InferredName`, `ExplicitDataType`,
  `InferredDataType`, `DataCategory`, `Description`, `IsHidden`, `State`, `IsUnique`, `IsKey`,
  `IsNullable`, `Alignment`, `TableDetailPosition`, `IsDefaultLabel`, `IsDefaultImage`,
  `SummarizeBy`, `ColumnStorageID`, `Type`, `SourceColumn`, `ColumnOriginID`, `Expression`,
  `FormatString`, `IsAvailableInMDX`, `SortByColumnID`, `AttributeHierarchyID`, `ModifiedTime`,
  `StructureModifiedTime`, `RefreshedTime`, `SystemFlags`, `KeepUniqueRows`, `DisplayOrdinal`,
  `ErrorMessage`, `SourceProviderType`, `DisplayFolder`, `EncodingHint`,
  `RelatedColumnDetailsID`, `AlternateOfID`, `LineageTag`, `SourceLineageTag`.
- `INFO.MEASURES` (19): `ID`, `TableID`, `Name`, `Description`, `DataType`, `Expression`,
  `FormatString`, `IsHidden`, `State`, `ModifiedTime`, `StructureModifiedTime`, `KPIID`,
  `IsSimpleMeasure`, `ErrorMessage`, `DisplayFolder`, `DetailRowsDefinitionID`, `DataCategory`,
  `LineageTag`, `SourceLineageTag`. The page gives no types: IDs, `DataType` and `State` are
  int64 here (their TOM codes), the flags boolean, the times dateTime, the rest text.
- `INFO.RELATIONSHIPS` (20; the reference does not list its columns, these are the
  `TMSCHEMA_RELATIONSHIPS` rowset's): `ID`, `ModelID`, `Name`, `IsActive`, `Type`,
  `CrossFilteringBehavior`, `JoinOnDateBehavior`, `RelyOnReferentialIntegrity`, `FromTableID`,
  `FromColumnID`, `FromCardinality`, `ToTableID`, `ToColumnID`, `ToCardinality`, `State`,
  `RelationshipStorageID`, `RelationshipStorage2ID`, `ModifiedTime`, `RefreshedTime`,
  `SecurityFilteringBehavior`.
- `INFO.VIEW.TABLES` (14): `ID`, `Name`, `Model`, `DataCategory`, `Description`, `IsHidden`,
  `StorageMode`, `TableStorage`, `Expression`, `ShowAsVariationOnly` (singular, as documented),
  `IsPrivate`, `CalculationGroupPrecedence`, `LineageTag`, `ExtendedProperties`.
- `INFO.VIEW.COLUMNS` (28): `ID`, `Name`, `Table`, `DataType`, `DataCategory`, `Description`,
  `IsHidden`, `IsUnique`, `IsKey`, `IsNullable`, `Alignment`, `SummarizeBy`, `ColumnStorage`,
  `Type`, `SourceColumn`, `Expression`, `FormatString`, `IsAvailableInMDX`, `SortByColumn`,
  `GroupingBehavior`, `SourceProviderType`, `DisplayFolder`, `AlternateOf`, `LineageTag`,
  `StringIndexingBehavior`, `FullTextIndexingBehavior`, `ExtendedProperties`, `GroupByColumns`.
- `INFO.VIEW.MEASURES` (17): `ID`, `Name`, `Table`, `Description`, `DataType`, `Expression`,
  `FormatString`, `IsHidden`, `State`, `KPIID`, `IsSimpleMeasure`, `DisplayFolder`,
  `DetailRowsDefinition`, `DataCategory`, `FormatStringDefinition`, `LineageTag`,
  `ExtendedProperties`.
- `INFO.VIEW.RELATIONSHIPS` (16): `ID`, `Name`, `Relationship`, `Model`, `IsActive`,
  `CrossFilteringBehavior`, `RelyOnReferentialIntegrity` (boolean here; the page says text),
  `FromTable`, `FromColumn`, `FromCardinality`, `ToTable`, `ToColumn`, `ToCardinality`, `State`,
  `SecurityFilteringBehavior`, `ExtendedProperties`.

Values:

- **Times.** `RefreshedTime` (partitions; columns: their table's latest partition), `ModifiedTime`
  and `StructureModifiedTime` (tables, columns, measures: their table's; the model: the model's)
  come from the open file's backup (`metadata.sqlitedb` of a PBIX `DataModel` or a PBIP
  `.pbi/cache.abf`, `docs/formats/metadata-sqlitedb.md`, "Refresh state"), in UTC. When
  `model.refresh` wrote the data the session reads (`.pbi/bicraft-data.bin`), its tables have its
  `refreshed_at` as `RefreshedTime` and `ModifiedTime`, and `State` 1. Without stored data (a
  new model, a PBIT, a PBIP never refreshed) they are blank, and so is `State`.
- **Codes** (`INFO.*`) are the TOM enumeration values: `State` 1 Ready, 3 NoData,
  4 CalculationNeeded, 5 SemanticError, 6 EvaluationError, 7 DependencyError, 8 Incomplete,
  10 ForceCalculationNeeded; partition `Type` 1 Query, 2 Calculated, 3 None, 4 M, 5 Entity,
  6 PolicyRange, 7 CalculationGroup, 8 Inferred, 9 Parquet; `Mode` 0 Import, 1 DirectQuery,
  2 Default, 3 Push, 4 Dual, 5 DirectLake; data types 2 String, 6 Int64, 8 Double, 9 DateTime,
  10 Decimal, 11 Boolean, 17 Binary, 19 Unknown, 20 Variant; column `Type` 1 Data, 2 Calculated,
  3 RowNumber, 4 CalculatedTableColumn; `SummarizeBy` 1 Default … 8 DistinctCount; `Alignment`
  1 Default, 2 Left, 3 Right, 4 Center; `CrossFilteringBehavior` 1 OneDirection,
  2 BothDirections, 3 Automatic; cardinality 1 One, 2 Many.
- **Names** (`INFO.VIEW.*`) are the TOM names of the same values (`Import`, `Data`, `Default`,
  `OneDirection`, `Many`, `Ready`), and `DataType` is the DAX data type name: `Text` (the one the
  reference's example shows), `Whole Number`, `Decimal Number`, `Currency`, `Date`,
  `True/False`, `Binary`, `Variant`. Not measured; `tools/info-oracle` lists what to check.
- **IDs** are BIcraft's own numbering (1, 2, … per object kind in model order), consistent across
  the functions (`INFO.PARTITIONS()[TableID]` joins `INFO.TABLES()[ID]`); they are not the
  engine's IDs. `INFO.VIEW.*` `[Model]` is the model's name (the engine gives an ID);
  `TableStorage`/`ColumnStorage` are `Name (ID)`; `Relationship` is
  `'From'[Column] *-1 'To'[Column] (OneDirection)`. Measures report `State` Ready and data type
  Variant (BIcraft does not keep the engine's per-measure state).
- **Rows**: the objects of the model as it is. The engine's own `RowNumber` columns appear only
  when the model holds them.
- **Restrictions**: `INFO.X("Name", "Sales", …)` keeps the rows whose column of that name equals
  the value (text without regard to case, numbers by value); a name that is not a column is an error
  when the query runs. The check of a formula does not look at these names: Microsoft's pages say that others than the result's
  columns may be accepted. `INFO.VIEW.*` take no argument.

### The model's other objects

`INFO.ALTERNATEOFDEFINITIONS`, `ANNOTATIONS`, `CALCULATIONGROUPS`, `CALCULATIONITEMS`,
`CALENDARCOLUMNGROUPS`, `CALENDARCOLUMNREFERENCES`, `CALENDARS`, `CHANGEDPROPERTIES`,
`COLUMNPERMISSIONS`, `CULTURES`, `DATACOVERAGEDEFINITIONS`, `DATASOURCES`, `DETAILROWSDEFINITIONS`,
`EXCLUDEDARTIFACTS`, `EXPRESSIONS`, `EXTENDEDPROPERTIES`, `FORMATSTRINGDEFINITIONS`, `GROUPBYCOLUMNS`,
`HIERARCHIES`, `KPIS`, `LEVELS`, `LINGUISTICMETADATA`, `OBJECTTRANSLATIONS`, `PERSPECTIVECOLUMNS`,
`PERSPECTIVEHIERARCHIES`, `PERSPECTIVEMEASURES`, `PERSPECTIVES`, `PERSPECTIVETABLES`, `QUERYGROUPS`,
`REFRESHPOLICIES`, `RELATEDCOLUMNDETAILS`, `ROLEMEMBERSHIPS`, `ROLES`, `TABLEPERMISSIONS`,
`USERDEFINEDFUNCTIONS` and `VARIATIONS` (2026-12-23, G442). Documented, not measured: the columns are
those of each function's page (`crates/dax/src/info.rs`), the values these conventions:

- The rows are the objects of the model's TMSL document in its order, numbered 1, 2, … per kind, as the
  ten functions above number theirs: `INFO.LEVELS()[HierarchyID]` joins `INFO.HIERARCHIES()[ID]`.
- `ObjectType` is the TOM `ObjectType` code and `ObjectID` the identifier of the owner. Codes and names of
  properties are the public TOM reference's ([metadata-sqlitedb.md](metadata-sqlitedb.md)); a code the
  model leaves out is its default.
- Blank: times, `State`, `ErrorMessage` and storage identifiers, which only the engine knows, and the
  connection string, password and credential of a data source, on purpose.
- Refused under View as and a server's model roles, since which of these objects a role may see is not
  settled.

## RELATED, RELATEDTABLE and the relationships a CALCULATE changes (G204)

Observed 2026-12-20 in Power BI Desktop 2.161.851.0 (Store, locale 1033), on the engine of a PBIX
BIcraft wrote from `crates/engine/tests/dax_related_active/model.bim` (a `Sales` fact related to
`Dim` on `A`, active, and on `B`, inactive; `Dim` to `Reg` on `RK`, active, and `RK2`, inactive;
`Ship` to `Dim` on an inactive relationship only), 161 queries run through
`oracles/interaction-oracle/replay.ps1`. Answers in `expected.json` of that folder.

| Case | What the engine does |
|---|---|
| `RELATED` in an iterator under `CALCULATE(…, USERELATIONSHIP(…))` | follows the activated relationship (and the active ones elsewhere on the path); either order of the two columns |
| a snowflake with one step activated | that step only changes; activating both steps of one path in **one** `CALCULATE` is refused (two paths between tables), nested `CALCULATE`s activating one each are not |
| two `USERELATIONSHIP` in one `CALCULATE` | refused when the two relationships follow each other (one's one side the other's many side) and each replaces an active one; accepted otherwise (two facts to one dimension, or one replacing nothing) |
| `CROSSFILTER(…, NONE)` | `RELATED` through that relationship is an error; nested inside a `CALCULATE` activating that relationship with `USERELATIONSHIP`, it cancels the activation (the replaced relationship is back, for `RELATED` and for filters); with `USERELATIONSHIP` of the same relationship in one `CALCULATE`, refused |
| `CROSSFILTER(…, BOTH)` of an inactive relationship | does not activate it |
| `RELATED` inside `CALCULATE`, its row context outside | refused, with or without relationship arguments: `CALCULATE` hides the outer row contexts from `RELATED` (a variable read before, or `RELATED` in the filter arguments, sees them) |
| `RELATED` in a row context of the column's own table | that row context is skipped: an outer row context of a related table is used |
| a fact whose only relationship is inactive | `RELATED` is refused without `USERELATIONSHIP`, follows it with; `RELATEDTABLE` without it returns every row |
| `RELATEDTABLE` | as `CALCULATETABLE` of the table: follows the relationships of its context, inside or outside the `CALCULATE` |
| a table filter (`FILTER(Sales, …)`, a table, `CALCULATETABLE(Sales, …)`, a variable) or a context transition, used under other relationships | keeps the rows of the expanded table as they were made (under the outer relationships): a row of `Sales` stays only while it reaches the same row of `Dim` (and `Reg`) through the relationships now active; `ALL(Dim)`, or a context where `Dim` is not reached (`CROSSFILTER(…, NONE)`), drops that condition |
| `SUMMARIZE`, `GROUPBY`, `ALLEXCEPT` of a related column | group and keep through the relationships of their context |
| the blank row | a table's blank row also reaches the next table of a snowflake: `Reg` has a blank row as soon as `Dim` has one, and filters through it |
| `USERELATIONSHIP` of columns no relationship links, or outside `CALCULATE` | refused |

BIcraft follows every row (`preview_eval.rs`: `expanded_in`, `related_value`, `FKind::Link`,
`check_rel_args`, `propagate_codes`, `has_blank_row`; `preview_eval_storage.rs`: `row_deps`);
`related_active_oracle_matches_the_engine` replays the 161 answers. One answer differed for
another reason until a variable got its expression's type (G205, 2026-12-21): all 161 agree.

## The blank member of a table (G687)

A table has one more member, blank in every column, when a table related to it has rows without a match: a key it
does not hold, or a blank one. Since 2026-12-24 an inactive relationship counts as an active one does.

| Question | Answer | From |
|---|---|---|
| Rows unmatched through an inactive relationship only | the member is there: a slicer of the date table offers a blank because some ship dates are blank, table expansion taking in the inactive relationships | Microsoft Learn, "Active vs inactive relationship guidance" (<https://learn.microsoft.com/power-bi/guidance/relationships-active-inactive>), page of 2026-12-16 |
| Who lists it | `VALUES`, `ALL`, slicers, the groups of a visual where a value is not blank; `DISTINCT`, `ALLNOBLANKROW` and the rows of the table do not | Microsoft Learn, `VALUES`, `ALLNOBLANKROW`; `tests/dax_rls` |
| What falls under it | the unmatched rows of the relationship a value follows: under `USERELATIONSHIP` those of the inactive one, without it none of them | the same page |
| A snowflake, a one-to-one relationship | a table's blank member reaches the next table, and either side of a one-to-one gives it to the other | Desktop, for active relationships (G204, `tests/dax_rls`); taken alike for inactive ones |
| A many-to-many relationship | gives none | Microsoft Learn, "Model relationships in Power BI Desktop" |
| Roles | a role that filters the table hides the member unless its condition keeps a blank; one that filters the related rows leaves it | Desktop, for active relationships (`tests/dax_rls`); taken alike |
| A visual of columns alone | does not list the member, whatever a filter on a measure says of it; one that shows a measure does | Desktop 2.161.851.0, 2026-12-28 |
| Several roles that hide the member while facts of its stay | `VALUES` and `ALL` do not list it, the groups of a value do, and a condition given as a filter (`ISBLANK(Dim[Key])`) keeps its facts | Desktop (`tests/dax_rls`) |
| The same, a table given as a filter (`VALUES(Dim[Key])`) | it keeps the member's facts too, though it lists no blank; so does a variable that holds it | Desktop, `rls_several_roles_keep_a_blank_row_only_for_a_blank_key`; the variable taken alike ([G934](../history/gaps-done.md#g934-under-a-role-that-hides-a-blank-member-a-list-held-in-a-variable-filters-otherwise-than-the-same-list-written-in-place-2026-12-28-closed-2026-12-31)) |

Desktop 2.161.851.0 gave the first rows of this table on 2026-12-28, with an inactive relationship alone
([the session](../dev/desktop-session.md#done-on-2026-12-28)). `Engine::has_blank_row` (`preview_eval.rs`) decides it for the general evaluator, the storage engine and
the slicers; `preview_dq_others.rs` for the groups a DirectQuery source computes.

## What `ALLSELECTED` goes back to (2026-12-29)

One rule gives every answer of Power BI Desktop 2.161.851.0 to the questions of [G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29),
[G986](../history/gaps-done.md#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31) (3 and 4) and [G1053](../history/gaps-done.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28-closed-2027-01-01) (iterators).
**A filter is known by where it comes from**:

| It comes from | `ALLSELECTED` |
|---|---|
| outside the visual: a slicer, a filter of the visual, the page or the report, a filter argument of `SUMMARIZECOLUMNS` | leaves it |
| a group of the visual: the row, the column, the point of the axis | takes it away |
| a row of an iterator (`SUMX`, `ADDCOLUMNS`, `RANKX`, …), once it is a filter | takes it away, and puts all the rows iterated in its place |
| an argument of a `CALCULATE` or a `CALCULATETABLE` around, or of a function that is one (`TOTALYTD`) | leaves it. What that argument took away stays away |

So there are two filter contexts all along: the one the expression is read in, and the one `ALLSELECTED` goes back to. The groups and the rows iterated are in the first alone; the rows iterated,
together, are in the second; a `CALCULATE` does what it does to both, its arguments being read in the first. `ALLSELECTED()` takes the second for the first, `ALLSELECTED(T[c])` the filters of the second on that column, and as a table
it has the rows that the second leaves, by the relationships in use where it stands ([G942](../history/gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31), 12).

What follows from it, by land under a slicer of 2024, `[Total by selection]` being `CALCULATE([Total], ALLSELECTED())`:

| Written | The total is |
|---|---|
| `CALCULATE([Share], SAMEPERIODLASTYEAR(Cal[Day]))` | last year's, of every land |
| `CALCULATE([Total by selection], Town[Land] = "FR")` | that of France, in every row |
| `CALCULATE([Total by selection], ALL(Cal))` | that of every year: the slicer was taken away |
| `CALCULATE([Total by selection], KEEPFILTERS(Cal[Year] = 2023))` | none: no day is of both years |
| `SUMX(VALUES(Town[Shop]), [Total by selection])` | that of the shops of the land, once for each |
| `SUMX(VALUES(Cal[Year]), [Total by selection])` | that of every land in the years of the cell, once for each |
| `ALLSELECTED()` with neither a visual nor an iterator around, in a calculated table too | what it was: every filter was written |

Not told apart by an answer, and read so here: of iterators one in another, the rows of each are in the place of its row.

**As a table of several columns**, `ALLSELECTED(Town[Land], Town[Town])` does not keep a filter on another column of their table: under two keys of the towns it lists every town, the blank one too
(Desktop, 2027-01-01: 5). Filters on the columns named and on other tables are kept. Of one column, and of the columns a window function goes by without naming a relation, nobody asked: they keep that filter ([G1498](../gaps-open.md#g1498-what-the-answers-of-2027-01-01-leave-to-ask-2027-01-01)).

**A filter on columns named and on others** (the pairs of a land and a year that a filter on a measure keeps, in a visual by both) stays whole where it is in both contexts: `ALLSELECTED(Cal)` takes the group of the year away and leaves the pairs, of which the land of the row keeps its own years.
Read as a table (`FILTER(ALLSELECTED(Cal), …)`), it has the days of the pairs of the row, unless the model's `valueFilterBehavior` is `independent`, as in the models BIcraft makes: there it has the days of every pair (316.5 for 276.5; asked of Desktop on 2027-01-01 with each setting).
As a table, `ALLSELECTED(Cal)` has the days that the pairs leave under the filters on their other columns: in France, the years kept for France. So for two columns of one table. Power BI Desktop 2.161.851.0, 22 questions of 2027-01-01
([G1487](../history/gaps-done.md#g1487-a-filter-on-pairs-of-columns-of-two-tables-is-undone-by-allselected-of-one-of-them-where-the-query-has-groups-2027-01-01-closed-2027-01-01)); what they do not tell is in [G1489](../gaps-open.md#g1489-what-power-bi-desktop-answers-to-allselected-beside-pairs-where-the-questions-of-g1487-do-not-tell-2027-01-01).

**A table given as a filter** (`FILTER(Sales, …)`) filters its own columns and those of every table that its rows lead to, together: it is such a filter on many columns, and stays whole in the same way. As a table, `ALLSELECTED(Cal)` has the days of the sales kept
that meet the filters on the other columns: by land, those on which the land had such a sale. And a group is listed when a row kept leads to it: a land and a year without one have no row, whatever the measure gives there. Power BI Desktop 2.161.851.0, 2027-01-01, the
fifth question of [G1489](../gaps-open.md#g1489-what-power-bi-desktop-answers-to-allselected-beside-pairs-where-the-questions-of-g1487-do-not-tell-2027-01-01), whose running total by land and year is told by the section below; the land iterated, no rule explains yet.

## Filters given to a query, and the model's value filter behavior (2027-01-01)

A model may say how the filters of a query are read: `valueFilterBehavior`, *automatic* when nothing is said, *coalesced* or *independent* (Microsoft's page on
[value filter behavior](https://learn.microsoft.com/power-bi/transform-model/value-filter-behavior)). The models BIcraft makes are *independent*. Power BI Desktop 2.161.851.0, asked on 2027-01-01 with each
setting, gave the same under *automatic* and *coalesced* in every question ([G1501](../history/gaps-done.md#g1501-filters-on-columns-of-one-table-are-not-made-one-as-the-models-value-filter-behavior-says-2027-01-01-closed-2027-01-01)). With these two:

1. **Filters given to a query on several columns of one table are one filter**, of the combinations that the table has. The filters of a query are the arguments of `SUMMARIZECOLUMNS`, so the slicers, the filters
   of the visual, the page and the report, and the first N. Under the year 2024 and the colours Red and Blue, no product being Blue in 2024, `ALL('Catalog'[Year])` leaves Red alone.
2. **In a cell, a filter on several columns has the rows of the cell alone.** By year under the pairs (FR, 2007), (DE, 2008), (FR, 2009) of two tables, `CALCULATE([Total], ALL(Cal))` in 2008 is the total of DE over
   every year: what the cell's pairs had on the land stays once the year is taken away. So for what rule 1 makes one, and for the rows of a table given as a filter (`FILTER(Sales, …)`).

With *independent* neither happens: each filter says its own values, and a filter on several columns stays whole in every cell.

| Not read so, whatever the setting | |
|---|---|
| the filters of `CALCULATE` and `CALCULATETABLE`, one beside another or one in another; the click that lights up a part of a visual is one | each by itself |
| filters on two tables | each by itself |
| a filter on one column, and the group of a cell on another column of its table | the group is no part of it: by year under the colours alone, `ALL` of the year has every colour |
| `ALLSELECTED` | gives back the filter as it was given, not as the cell has it: by land, `CALCULATE([Total], ALLSELECTED(Town))` is the total of every pair |

Read by the same words, no answer telling them: three columns of one table, or more; a filter on a measure beside a slicer; the columns of a cell that are on no column of the filter cut nothing (by month under pairs of a land and a
year); two tables that lead one to the other stay two; a role is no filter of the query; a live source gives the same as its rows imported. To be asked: [G1503](../gaps-open.md#g1503-what-power-bi-desktop-was-not-asked-of-the-value-filter-behavior-2027-01-01).

**How.** `crates/engine/src/preview_eval_as_one.rs`, the one place that reads the setting. The filters given stay as they are, and one more stands beside them that says nothing until some of its columns are filtered no more: a page that
takes nothing away reads what it read. The rows of a cell are told by a list on the columns that are not grouped (`preview_eval_batch_cut.rs`), made where a value may read it. Cases: `crates/engine/tests/documented/desktop.json` (`shop`,
`catalog`, and the same `-coalesced` and `-independent`); against combinations listed by hand: `preview_eval_as_one_tests.rs`; every kind of visual: `preview_visual_query_one_tests.rs`.

## Calculation items and what is selected (2026-12-29)

What `DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), …))` and its like give as a calculation item, by the filter in place of the dots. Each row was
worked out by hand from the page named, then asked: `crates/engine/tests/documented/questions.json`, on `share.bim` there.
CG: [calculation groups](https://learn.microsoft.com/analysis-services/tabular-models/calculation-groups); AS: [`ALLSELECTED`](https://learn.microsoft.com/dax/allselected-function-dax).

| Case | Rule | From |
|---|---|---|
| `ALLSELECTED()`, the item chosen in a slicer, by a filter of the visual, the page or the report | the share of what is selected. `ALLSELECTED` keeps the filters that come from outside, the choice of the item among them, and sets none: the item is not applied within itself | AS: "keeping filters that come from outside"; CG: the item's expression with the measure in place of `SELECTEDMEASURE()` |
| The same, the item on an axis or in the columns of a matrix, with totals | the same share: the axis is no filter from outside, so no item applies to the total | AS |
| `ALLSELECTED(Table)`, `ALLSELECTED(Column)` | the share among what is selected of that table or column, the other filters staying | AS |
| `ALLSELECTED` of the group itself | the filter from outside again: 1 | AS |
| `ALL()`, `REMOVEFILTERS()` | the share of everything, slicers left out; the group has no filter any more, so no item applies to the total | [`ALL`](https://learn.microsoft.com/dax/all-function-dax), [`REMOVEFILTERS`](https://learn.microsoft.com/dax/removefilters-function-dax) |
| `ALLEXCEPT(Table, Column)` | the share among the rows of the same value of that column | [`ALLEXCEPT`](https://learn.microsoft.com/dax/allexcept-function-dax) |
| `ISFILTERED` of the group in an item | true, and true again under `ALLSELECTED()` where the item is chosen in a slicer; false there where it is on an axis | [`ISFILTERED`](https://learn.microsoft.com/dax/isfiltered-function-dax) |
| `SELECTEDVALUE` of the group in an item | the item's name; under `ALLSELECTED()`, that of the slicer | [`SELECTEDVALUE`](https://learn.microsoft.com/dax/selectedvalue-function-dax) |
| Another group of lower precedence | it is within: the share of the measure plus 100 is (m + 100) / (total + 100) | CG, "Precedence" |
| Another group of higher precedence | it is around: the share, plus 100 | CG, "Precedence" |
| The year before, of lower precedence | last year's value by last year's total | CG, "Precedence" |
| The year before, of higher precedence | last year's value by last year's total: the item's `CALCULATE` is around the share, and [`ALLSELECTED` keeps what it set](#what-allselected-goes-back-to-2026-12-29) | Desktop (`desktop.json`) |
| A change from the year before, of higher precedence, over a share, an item or a measure | this year's share less last year's | Desktop |
| An item named by the measure, `CALCULATE([m], Show[Item] = "total")`, another being chosen in a slicer | the one named takes its place, in the total too | Desktop |
| A measure that is itself a share, under any item | the item of the share: its total is not under the item again | AS, CG |
| A format string that reads `CALCULATE(SELECTEDMEASURE(), ALLSELECTED())` | told by the total selected | CG, "Dynamic format strings" |
| An item that selects an item that comes back to it | an error that names it | CG: "Other types of recursion aren't supported" |

## Filters, windows and roles as Desktop answers (2026-12-28)

Asked of Power BI Desktop 2.161.851.0 on synthetic models ([the session](../dev/desktop-session.md#done-on-2026-12-28)), then made the rule of
every way of evaluating. The questions and the answers are `crates/engine/tests/documented/desktop.json`, on `asked.bim` and three other models there.

| Case | Rule |
|---|---|
| Pairs of values as a filter of `SUMMARIZECOLUMNS`, on columns that no one table leads to (a channel, and a panel reached through a bridge) | a group is one of the pairs, and a row counts where one pair shows it with the other filters there: a respondent of two panels meets a pair by one of them, that of the cell where the panels are the rows of a visual (2026-12-29, [G986](../history/gaps-done.md#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31)) |
| The same pairs, and a group by another column of a filtered table (by day and land, under pairs of a land and a year) | a group has rows, one of each table, whose own values are a pair kept: the days of 2008 have no row for a land whose 2008 is not kept, whatever the measure gives there (2027-01-01, [G1494](../history/gaps-done.md#g1494-by-day-and-land-under-a-filter-on-pairs-of-a-land-and-a-year-the-days-of-pairs-left-out-have-a-row-2027-01-01-closed-2027-01-01)) |
| The same pairs, a group by one of their tables alone, and a filter on the other (by year, under these pairs and the land FR) | the years of the pairs of that land: 2008 has no row, whatever the measure gives there (2027-01-01, the third question of [G1489](../gaps-open.md#g1489-what-power-bi-desktop-answers-to-allselected-beside-pairs-where-the-questions-of-g1487-do-not-tell-2027-01-01)) |
| Rows of a variable as a filter where another relationship is in use (`USERELATIONSHIP`) | they filter by the relationships in use where the variable is defined (2026-12-29, [G942](../history/gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31)); rows written in place, by those in use around the `CALCULATE` |
| `ALLSELECTED()` where neither an iterator nor a visual is around | it takes nothing away: the filters there are were written ([the rule](#what-allselected-goes-back-to-2026-12-29)) |
| A window function that names no relation, inside an iterator | `ALLSELECTED` of its columns goes back to the iterator's rows |
| `KEEP` as the blanks of a window | as `DEFAULT` |
| `MATCHBY` that does not tell the rows apart | an error, in `RANK` as in `INDEX` |
| `RANK` and `ROWNUMBER` over a table none of whose columns is one of the model (`{30, 10, 20}`, `GENERATESERIES`) | an error, as `OFFSET`: nothing says which row is the current one |
| What `ALLEXCEPT` leaves of a row whose kept columns are blank | the filter that would be written on these columns: the blank row, the facts without a match, is kept with the rows that are blank there |
| A row turned into filters, without a partner across a one-to-one relationship | it leads to the blank row of the other table, and from there to the blank rows further on. A filter on a column of its own (`Info[Grade] = "C"`) does not: the products are then none |
| `GENERATE` of no row | the columns of both tables |
| A visual of columns alone under a filter on a measure | it lists what it lists without the filter, and keeps the rows the condition holds for; a blank counts as 0, and "is blank" keeps those without a value |

| `OFFSET`, `WINDOW`, `RANK`: where a cell stands whose rows the filter of another table hides (2026-12-29, G1007) | at the value of its own column: what the filters on that column alone leave is the current value. In the cell of 2, whose row a filter on a related table hides, `OFFSET(1, …)` is at 3 |
| `TRUE()` and `FALSE()` after a key of `TOPN`, `CONCATENATEX` or `ORDERBY` (2026-12-29, G1038) | an order, as the words `TRUE` and `FALSE`, 1 and 0: ascending and descending. They are not one more key |
| `GENERATESERIES(TRUE(), 3)` (2026-12-29, G1038) | an error: it takes numbers, or dates and times |
| The type of the column of `GENERATESERIES` (BIcraft's reading of [the page](https://learn.microsoft.com/dax/generateseries-function-dax), 2026-12-31, not asked of Desktop) | that of its values: dates from or to a date, amounts when one of the three arguments is one, whole numbers when all are, else decimal numbers |
| The definitions of a query, in any order ([DEFINE](https://learn.microsoft.com/dax/define-statement-dax): an expression "can use any of the defined entities") | each is evaluated after those it reads; a table named like one of the model is that of the model until its definition, its own expression included |
| `DATEDIFF(BLANK(), "x", DAY)` (2026-12-29, G1038) | an error, the text being no date; with a date on the other side, a blank |
| A column defined by a query under the name of one that a role hides (2026-12-29, G1081) | an error: the name is taken. The words do not say that it is hidden. A measure and a table of such a name were not asked: they are defined |

Under roles, and why no row that a role hides is told:

- **A security filter does not go back the way it came.** Sales that a role leaves show their products where security goes both ways. A product without a partner
  across a one-to-one relationship was then hidden again by that empty partner. It is shown: the reader sees its sale, and the key of the product in it.
- **`USERELATIONSHIP` is refused** where a role limits the rows of the one side of the relationship it names, by its own condition or through another table.
  [The page](https://learn.microsoft.com/dax/userelationship-function-dax) says so of a table that has row-level security. No figure comes out, and the words name no table.
- **A role two tables away hides the rows without a match** unless its condition keeps a blank: the blank product is of the blank family. Over many to many there is no blank member, and a role shows the rows that match those it keeps
  ([Learn](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand), "Limited relationships"). Not asked of Desktop ([G1053](../history/gaps-done.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28-closed-2027-01-01)).
- **The blank member of a far table stays**: over two relationships that apply security both ways one after the other, a sale of a product that is not listed shows the blank family (Desktop, 2027-01-01, one role).
- The blank member keeps what it had: it stands for facts that the reader sees already, by `COUNTROWS` of their table.

## Sources

- Public DAX function reference (learn.microsoft.com/dax), table of contents and syntax sections
  of each function page: function names, categories, keyword values.
- Power BI Desktop 2.158.1304.0 local engine: `$SYSTEM.MDSCHEMA_FUNCTIONS` (names, parameter
  names, optional/repeatable flags) and argument-count errors. Raw outputs are kept outside the
  repository; no description text is copied.
