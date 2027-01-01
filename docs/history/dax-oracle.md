# DAX engine oracle (M6.3)

How often does BIcraft's DAX validator agree with the real Analysis Services engine? The oracle
suite answers that with a corpus of DAX expressions, the verdicts the engine of Power BI Desktop
gave on them, and a test that replays those verdicts against `bicraft_dax` on any platform.

The verdicts are recorded during development against Microsoft's Analysis Services engine, with
the maintainers' development oracles. They are kept outside this repository
(`BICRAFT_ORACLES_DIR` points to them). The recorded verdicts are stored here as our own data, and
the public tests need neither Windows nor the engine.

| File | What it is |
|---|---|
| `crates/dax/tests/oracle/model.bim` | The synthetic test model (TMSL), ours |
| `crates/dax/tests/oracle/corpus.json` | 1166 expressions, each with its role and category (generated) |
| `crates/dax/tests/oracle/verdicts.json` | The engine's recorded verdicts, normalized to our error classes |
| `crates/dax/tests/oracle.rs` | The test: agreement statistics, disagreement list, floors |
| `crates/dax/tests/oracle/signatures.json`, `crates/dax/tests/oracle/signatures.rs` | The signature corpus (M11.40): argument counts of every catalogued function and 3807 signature probes with the engine's verdicts, and the tests that hold the catalogue and the binder to them (see *Signature corpus* below) |
| `crates/mlang/tests/oracle/m_signatures.json`, `crates/mlang/tests/oracle.rs` | The M half of the signature corpus: the counts, parameter names and types and return type Power BI Desktop's M engine reports for each function of BIcraft's M catalogue (see *M signatures* below) |
| `xtask/src/oracles/dax_corpus_data.rs` | Authoring source of the corpus; `cargo xtask dax-corpus` regenerates `corpus.json` |
| `crates/engine/tests/calc_tables/expected.json` | The columns and rows the engine stores for the calculated tables of `probes.json` (G21) |
| `crates/engine/tests/dax_queries/expected.json`, `crates/engine/tests/dax_coverage/expected.json` | The engine's results for the `dax.evaluate` query corpora (M9.4; see *Query results* below) |
| `crates/engine/tests/dax_leftovers/` | The engine's results for the 2026-11-25 evaluator cases: calendars, `ADDMISSINGITEMS` subtotals, `TOPNSKIP`, `FORMAT` letters (G30; see *Leftovers and calendars* below) |
| `crates/engine/tests/dax_rls/` | The engine's results under row-level security roles (G65; see *Row-level security* below) |
| `crates/engine/tests/visual_calculations/` | The engine's results for visual calculations (G71; see *Visual calculations* below) |
| `crates/engine/tests/dax_related_active/` | The engine's results for `RELATED`, `RELATEDTABLE` and table filters under the relationships `USERELATIONSHIP` and `CROSSFILTER` change (G204; see *Relationships a CALCULATE changes* below) |

`cargo test -p bicraft-dax --test oracle -- --nocapture` prints the figures and the
disagreements. With `BICRAFT_ORACLE_REPORT=<file>` it also writes them as a Markdown table (the one
at the end of this page).

## Test model

`model.bim` is a small star schema made only of DAX calculated tables, so it deploys and computes
without any data source:

| Table | Columns (type) | Measures |
|---|---|---|
| `Customer` | CustomerKey (int64), Name, City, Segment (string), IsActive (boolean), BirthDate (dateTime) | Customer Count |
| `Product` | ProductKey (int64), Product, Category (string), ListPrice (decimal), Weight (double) | |
| `Date` | Date (dateTime, key; date table), Year, Month (int64), Month Name, Quarter (string) | |
| `Sales` | SalesKey, CustomerKey, ProductKey, Quantity (int64), OrderDate (dateTime), UnitPrice (decimal), Discount (double), Channel (string), IsReturn (boolean); calculated column Line Amount | Total Sales, Order Count, Total Quantity, Average Price, Sales LY |
| `Top Products` | ProductKey, Product, ListPrice (calculated table derived from `Product`) | |
| `LocalDateTable_0001` | Date (dateTime), Year, MonthNo (int64), Month (string), QuarterNo (int64), Quarter (string), Day (int64); hierarchy Date Hierarchy; hidden, `showAsVariationsOnly` | |

Relationships (many to one): `Sales[CustomerKey]` → `Customer`, `Sales[ProductKey]` → `Product`,
`Sales[OrderDate]` → `Date[Date]`, `Sales[OrderDate]` → `LocalDateTable_0001[Date]`.

`LocalDateTable_0001` and the `variations` entry of `Sales[OrderDate]` reproduce what Power BI
Desktop's auto date/time creates for a date column, so `'Sales'[OrderDate].[Year]` resolves;
`Customer[BirthDate]` has no variation. Adding them changed no verdict of the earlier entries
(the whole corpus was recorded again with them and compared).

## Corpus

Each entry is placed in the model as a **probe** object, the same way by the harness and by the
test:

| Role | Probe | BIcraft call |
|---|---|---|
| `measure` | measure `Probe` on `table` | `validate_as(.., ExprKind::Measure)` |
| `column` | calculated column `Probe` of `table` | `validate_as(.., ExprKind::CalculatedColumn)` |
| `table` | calculated table `Probe Table` | `validate_as(.., ExprKind::CalculatedTable)` |
| `rls` | role `Probe Role` with this row filter on `table` | `validate_as(.., ExprKind::RowFilter)` |
| `query` | none: the query runs against the base model | `validate_query` |

An entry may add helper objects (`with`), e.g. the second measure of a circular pair. The test also
runs `deps::cycle_diagnostics` on the model with the probe in it, because circular references are a
model-level property for the engine too.

Categories (entries): syntax (32), unknown objects (25), arity (25), types (41), row context (45),
RELATED/EARLIER (25), CALCULATE filter rules (35), iterators (25), time intelligence (30), table
constructors (21), variables (25), coercion (25), blanks (15), operators (27), `IN` (11), deprecated
and unusual functions (12), window functions (13), circular references (11), calculated tables (35),
row-level security (18), queries (28), realistic valid measures and columns (59), column variations
(48).

Added on 2026-10-13 for G4, G19 and G20 (286 entries, with valid counterparts for each rule):
reserved words (21), `GROUPBY`/`CURRENTGROUP` (17), window relations and clauses (28),
time-intelligence `dates` arguments (31), natural joins and calculated-table column names (31),
query cycles (16), comparisons of incompatible types (36), run-time errors (56), and the
multi-section functions `SUMMARIZE`/`GROUPBY`/`SUMMARIZECOLUMNS` (50).

Added on 2026-10-14 (26 entries, `var-shadowing`): a variable named like a table, referenced
quoted or not, as a table argument, a CALCULATE filter, a column qualifier, in each role.

Added on 2026-10-14 for `sections-024`, `sections-031` and G19 (199 entries, in three rounds,
each probing the edges the previous one showed):
- `sections-2` (99): `NONVISUAL` filters of `SUMMARIZECOLUMNS` on various columns and in other
  places, and a column's `VALUES`/`DISTINCT`/`ALL` used as a `SUMMARIZECOLUMNS` or `SUMMARIZE`
  value under different group-by columns, keys and filters.
- `modifiers` (100): `USERELATIONSHIP`, `CROSSFILTER`, `REMOVEFILTERS`, `ALLCROSSFILTERED`,
  `KEEPFILTERS`, and `ALL()`/`ALLSELECTED()` without arguments, inside and outside `CALCULATE`
  filters, in each role.

Added on 2026-10-14 (24 entries, `keyword-names`): engine keywords shared with MDX/DMX (`Typed`,
`Status`, `Name`, `Type`…) as unquoted column qualifiers, bare table references, query table
names, variable, function and parameter names, with quoted counterparts and the non-reserved
user-defined-function type words (`VAL`, `SCALAR`, `ANYVAL`, `INT64`, `FUNCTION`).

All expressions were written for this suite. To add some, edit `xtask/src/oracles/dax_corpus_data.rs`,
run `cargo xtask dax-corpus`, then record the new entries with the maintainers' development
oracles (not in this repository; `BICRAFT_ORACLES_DIR` points to them): the test fails while an
entry has no recorded verdict. `cargo test -p xtask dax_corpus` fails while `corpus.json` is out
of date.

## Recorded verdicts

For each entry, the model with its probe is deployed on the engine and computed. The probe's
state and error come from the engine's schema views. Measures the engine accepts are then
evaluated at the grand total, and row filters are exercised by a query under the probe role.
Queries are executed as written.

Engine messages are Microsoft text and are **never committed**. `verdicts.json` keeps only our
normalized error class.

Recorded with the Analysis Services engine (version 17.0.87.18, as reported by the server), locale
1033, on 2026-10-13. A spot re-run of a subset reproduced the recorded verdicts exactly. Later that day the
whole corpus was recorded again on a fresh engine instance, and the 631 earlier verdicts came back
unchanged. The last 60 additions were recorded on their own and merged into `verdicts.json` in
corpus order. The 26 `var-shadowing` entries were recorded the same way on 2026-10-14 (same
engine version), and so were the 199 `sections-2` and `modifiers` entries. Then the whole corpus
(1142 entries) was recorded again on a fresh engine instance on 2026-10-14. Every verdict came
back unchanged. The 24 `keyword-names` entries were recorded later that day on their own and
appended.

### Verdict semantics

- `valid`: the engine accepted the **definition**. That is the state Desktop shows when the object
  is created, and what a static validator can be held to. A deployment refused outright (circular
  dependency, duplicate column name in a calculated table) and the `SemanticError` state are
  invalid. A calculated column or table whose definition is accepted but which fails while
  computing (`EvaluationError`) counts as valid.
- `evaluates`: the runtime outcome where one was observed (measure evaluated at the grand total,
  row filter applied, column or table computed). `false` means a runtime error such as a failed
  text-to-number conversion.
- `class` / `eval_class`: our category for the engine's message: `syntax`, `arity`,
  `unknown-column`, `unknown-table`, `unknown-name`, `unknown-reference`, `row-context`,
  `earlier-context`, `related-no-relationship`, `calculate-filter`, `table-as-scalar`,
  `scalar-as-table`, `column-ref-expected`, `table-shape`, `duplicate-name`,
  `circular-dependency`, `conversion`, `type`, `argument`, `relationship`, `window`,
  `visual-calc-only`, `groupby`, `parameter`, `variation`, `other`.

The test's main figure compares BIcraft's `valid` with the engine's `valid`. It also prints, for
information, the agreement with "valid and evaluates".

## Results (2026-10-14)

| | Entries | Agreement | False accepts | False rejects |
|---|---|---|---|---|
| Definitions | 1166 | **99.9%** (1165) | 1 | 0 |
| Including evaluation | 1166 | 90.5% | 111 | 0 |
| measure | 879 | 100% | 0 | 0 |
| calculated column | 96 | 100% | 0 | 0 |
| calculated table | 71 | 100% | 0 | 0 |
| row filter | 27 | 100% | 0 | 0 |
| query | 93 | 98.9% | 1 | 0 |

2026-10-14, `sections-2` and `modifiers` (199 entries). Before the new rules, BIcraft was
measured on the first two rounds (170 entries): 58 false accepts, no false reject, and none of
their 35 run-time errors flagged. Now one false accept is left, and it is deliberate
(`sections-2-061`, see the work list). `sections-024` is fixed, and `sections-031` is flagged.

Before this round (same date, 631 entries): 617 agreeing (97.8%), 14 false accepts, 0 false
rejects. All 14 are fixed. The corpus grew to 917 entries and still has no false reject.

2026-10-14, `var-shadowing` (26 entries): before the fix BIcraft resolved a quoted name to the
table even with a variable of that name in scope (false accepts such as
`VAR Product = 3 RETURN COUNTROWS('Product')`), and refused a column qualifier named like a
variable and `DEFINE VAR Product = FILTER(Product, …)` (false rejects). All 26 agree now.

**Run-time errors (G20).** In 110 entries the engine accepts the definition but evaluation fails.
BIcraft flags 109 of them, with a `runtime-*` warning or, for queries and calculated columns, the
matching error. No `runtime-*` warning fires on an entry the engine evaluates without error. The
test prints both figures and fails if such a false warning appears. The "including evaluation" row
still counts these 110 entries as disagreements, because warnings do not change the `valid`
verdict.

Column variations: 48 of 48 agree (26 valid measures, 2 valid calculated columns, 2 valid queries;
20 rejections: unknown variation name, column without variations, measure with a variation, `.Name`
without brackets, two levels, missing row context, `RELATED` of a variation, a boolean filter mixing
the variation's table with the base table).

The test asserts:
- agreement ≥ 99% (`AGREEMENT_FLOOR`)
- no false reject (`MAX_FALSE_REJECTS = 0`)
- no run-time warning on an entry that evaluates

Raise the floors as the validator improves, and re-measure whenever the validator or the corpus
changes.

What the engine showed, in our words:

- Measure definitions are checked statically for names, arity, column/scalar/table argument kinds,
  row context, `EARLIER` depth, `RELATED` reachability, the CALCULATE boolean filter rules, window
  function placement and cycles. Implicit conversions (`"a" + 1`, `1 = "1"`, `YEAR("abc")`) and a
  multi-value table used as a scalar (`VALUES(...)` as a measure) are only runtime errors: the
  definition is accepted.
- In a CALCULATE boolean filter, a measure reference is rejected but an aggregation such as
  `AVERAGE(Sales[Quantity])` is accepted. A filter without any column (`TRUE()`, `1`, a string) is
  rejected. Columns from two tables in one boolean filter are rejected.
- `RELATED` must follow a many-to-one path from the current row context: from `Product` to `Sales`
  it fails, and so does `RELATED` to an unrelated table.
- A variable can shadow a table name (`VAR Sales = 1` is accepted). Redefining a variable in the
  same block is an error. `t[col]` on a table variable is an unknown-table error.
- A variable wins over a table of the same name **even quoted**: with `VAR Product = 3` in scope,
  `COUNTROWS('Product')` and `COUNTROWS(Product)` count a scalar (rejected), `CALCULATE(…,
  'Customer')` under `VAR Customer = 2` is a filter without a column, and a calculated table
  `VAR Product = 1 RETURN 'Product'` is a scalar. A table variable of that name works as the table
  (`VAR Product = FILTER(Product, …) RETURN COUNTROWS('Product')`). The variable is visible only
  after its definition, also for query variables (`DEFINE VAR Product = FILTER(Product, …)` is
  not circular). A column qualifier always names the table, never the variable:
  `SUM('Product'[ListPrice])` and `VALUES(Product[Category])` work with `VAR Product = 1` in
  scope.
- `ROW`, `SELECTCOLUMNS`, `CROSSJOIN`, `GENERATE` and calculated tables reject duplicate column
  names. Table constructors and `UNION` require equal column counts. `x IN table` requires the
  table to have as many columns as the left side has values.
- A row filter that returns a non-boolean value is accepted at definition and fails when applied.
- `MOVINGAVERAGE` and `RUNNINGSUM` are rejected outside visual calculations.

Found on 2026-10-13. Each rule lives in `crates/dax/src/typecheck_rules.rs` or
`typecheck_runtime.rs` and has corpus entries:

- **Unknown functions are errors.** The catalog holds every DAX function of the engine's
  `MDSCHEMA_FUNCTIONS`; this was re-checked and no engine function is missing. So an unknown name
  fails, like the engine's "failed to resolve name". A user-defined function of the model
  (`functions` in the model's TMSL/TMDL) is not unknown. Without a model it stays a warning.
- **Reserved words.** 568 names cannot be variables, function or parameter names, query table
  names or unquoted table qualifiers, and all but ten cannot be bare table references either.
  - Syntax errors: `VAR Value`, `VAR SUM`, `VAR Rank`, `VAR Filter`, `Date[Year]`, `date[Year]`,
    `SUM(Typed[N])`, `COUNTROWS(Status)`, `EVALUATE Name`.
  - Fine: `VAR Year`, `VAR Index`, `VAR Calendar`, `VAR Scalar`, `COUNTROWS(Date)`,
    `EVALUATE Date`, `SUM('Typed'[N])`.
  - The list comes from a broad list of candidate words, the engine's MDX/DMX keywords among
    them (`Typed[N]` is refused in Desktop too); every verdict is the engine's answer.
  - See `docs/formats/dax-functions.md` §"Reserved words".
- **`WEEK` intervals** (`DATEADD`, `PARALLELPERIOD`, `DATESINPERIOD`) need a calendar reference.
  With a date column or any table they are rejected. `DATEDIFF` accepts `WEEK`. Other intervals
  are only `DAY`, `MONTH`, `QUARTER` and `YEAR` (not `DECADE` or a string).
- **`dates` arguments** of time intelligence.
  - Accepted:
    - a column, of any type (a non-date column fails only when evaluated)
    - a one-column table with model lineage (`VALUES`, `DISTINCT`, `CALCULATETABLE(VALUES(…))`)
    - an expression that is a column (`VAR d = 1 RETURN 'Date'[Date]`)
  - Rejected:
    - a table of several columns (`'Date'`, `ALL('Date')`, `FILTER('Date', …)`)
    - a table whose columns have no lineage (`ROW`, `SELECTCOLUMNS` with a new name,
      `GENERATESERIES`, `CALENDAR`)
    - a scalar (`TODAY()`, a string, a measure)
    - a year-end date without a digit (`"x"`)
  - A table constructor fails only when evaluated.
- **`GROUPBY` expressions** must be exactly one aggregation over `CURRENTGROUP()`.
  - Accepted aggregations: `SUMX`, `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`, `COUNTAX`, `PRODUCTX`,
    `STDEVX.P`, `VARX.S`.
  - Rejected aggregations: `CONCATENATEX`, `MEDIANX`, `PERCENTILEX.INC`, `RANKX`, `COUNTROWS`.
  - Also rejected: anything around the aggregation (`SUMX(…) + 1`), a constant, a measure, and a
    measure or `CALCULATE` inside the aggregation.
  - `CURRENTGROUP()` anywhere else is rejected.
- **Window functions.**
  - A relation that is a column is rejected: `OFFSET(-1, 'Date'[Year], …)`,
    `RANK(DENSE, 'Date'[Year])`, `ROWNUMBER('Date'[Year])`.
  - `ORDERBY` expressions are evaluated in a row context over the relation only, not its expanded
    table. So `ORDERBY(Product[Category])` over `ALLSELECTED(Sales)` is rejected. An outer row
    context still counts.
  - `PARTITIONBY` and `MATCHBY` columns must be columns of the relation.
  - `ORDERBY`, `PARTITIONBY` and `MATCHBY` are rejected anywhere else.
- **Natural joins** need common join columns by lineage.
  - Two model tables join when one expands to the other through many-to-one relationships
    (`NATURALINNERJOIN(Customer, Sales)`).
  - Equal names are not enough: `'Date'` and `LocalDateTable_0001` share column names but fail.
    Unrelated tables fail too.
- **Calculated tables** reject two result columns with one name from different tables:
  `CROSSJOIN(Sales, Product)`, `NATURALINNERJOIN(Sales, Product)`,
  `SUMMARIZE(Sales, Sales[ProductKey], Product[ProductKey])`. The same expressions are fine inside
  a measure.
- **`CALENDARAUTO`** needs a date column in a data table. It does not scan the columns of
  calculated tables or calculated columns. The test model has only calculated tables, so it fails.
- **Query cycles** count only when the query uses them: an `EVALUATE`, its `ORDER BY`, or a query
  variable or table it uses reaches the cycle. Unused cyclic `DEFINE MEASURE`/`COLUMN`
  definitions run. A query measure overrides a model measure for the query's own references only:
  model measures keep the model's definitions.
- **Comparisons of incompatible types**: text with a number or a date, a boolean with a number.
  - Definition errors in calculated columns, calculated tables and `EVALUATE` statements (even in a
    branch never taken).
  - Run-time errors in measures and row filters.
  - Numbers and dates compare freely, and `BLANK()` compares with anything. The same holds for
    `IN`, `SWITCH` and `CONTAINS`.
- **Multi-section functions.**
  - `SUMMARIZE` and `GROUPBY` take group-by columns, then name/expression pairs.
    `SUMMARIZECOLUMNS` takes group-by columns, filter tables, then pairs.
  - Rejected:
    - a non-column or a measure where a group-by column is expected
    - anything after the pairs
    - a name without an expression
    - a group-by column given twice
    - the subtotal modifiers in `SUMMARIZE`
  - `SUMMARIZE` expressions have a row context over the group-by columns. `SUMMARIZECOLUMNS`
    expressions have none.

Found on 2026-10-14 (categories `sections-2` and `modifiers`; rules in
`crates/dax/src/typecheck_modifiers.rs`):

- **`NONVISUAL`** filters of `SUMMARIZECOLUMNS` may only filter its group-by columns (code
  `nonvisual-not-group-by`).
  - The group-by columns are the bare column arguments. A column inside `ROLLUPADDISSUBTOTAL` does
    not count, and with no group-by column every `NONVISUAL` filter is refused.
  - A filter's columns are found by lineage, through `FILTER`, `KEEPFILTERS`, `CALCULATETABLE`,
    `TOPN`, `TREATAS`, `CROSSJOIN` and a whole table (`NONVISUAL(Product)` covers every column of
    `Product`).
  - Not checked, because the engine accepts them all:
    - filter removers (`NONVISUAL(ALL(Sales))`, `NONVISUAL(ALL(Product[Category]))`)
    - tables without lineage (`DATATABLE`, `SELECTCOLUMNS` with a new name)
    - variables
  - `KEEPFILTERS` may wrap `NONVISUAL` or be wrapped by it.
- **`NONVISUAL` elsewhere.** Rejected at definition:
  - in calculated columns and tables
  - as a measure itself
  - as the argument of `COUNTROWS` or `ISEMPTY`

  In a measure's `CALCULATE` filter or an iterator's table it is accepted, then fails when
  evaluated.
- **`USERELATIONSHIP` and `CROSSFILTER`** must be a direct filter argument of `CALCULATE`,
  `CALCULATETABLE` or a function with a `CALCULATE`-like filter (`TOTALYTD`). They are rejected
  everywhere else at definition:
  - inside `KEEPFILTERS`
  - in a variable
  - as a `SUMMARIZECOLUMNS` filter
  - as an operand
  - as a measure
- **`REMOVEFILTERS`, `ALLCROSSFILTERED`, and `ALL()`/`ALLSELECTED()` without arguments** are
  accepted:
  - as `CALCULATE` filters, possibly inside `KEEPFILTERS`
  - as `TOTALYTD` filters
  - as `SUMMARIZECOLUMNS` filters

  Calculated columns, calculated tables and row filters reject them anywhere else. Measures are
  more lenient, and the verdict depends on the function:
  - Rejected: `REMOVEFILTERS` as an iterator's table (`SUMX`, `FILTER`, `TOPN`, `CONCATENATEX`),
    in `DISTINCT`, as `CALCULATETABLE`'s table, in a variable, inside `IF`, or as the measure.
    `ALL()` and `ALLSELECTED()` in `FILTER`, in a variable, or as the measure.
  - Accepted, then failing when evaluated: any of them as the argument of `COUNTROWS` or
    `ISEMPTY`. `ALL()` and `ALLSELECTED()` as the table of `SUMX` or `MAXX`.
    `ALLCROSSFILTERED` as the table of `SUMX` or `FILTER`.
  - `ALL(…)` and `ALLSELECTED(…)` with arguments are ordinary table functions.
- **`KEEPFILTERS`** is accepted:
  - as a top-level `CALCULATE`/`CALCULATETABLE` filter or `TOTALYTD` filter
  - as a `SUMMARIZECOLUMNS` filter
  - as the table of a function that scans it: `SUMX`, `MAXX`, `FILTER`, `ADDCOLUMNS`,
    `SELECTCOLUMNS`, `TOPN`, `RANKX`, `CONCATENATEX`, `GENERATE`'s first table

  It is rejected at definition, in every role:
  - in `COUNTROWS` or `ISEMPTY`
  - as a `FILTER` condition
  - as `CALCULATETABLE`'s table
  - as `GENERATE`'s second table
  - in a variable
  - as the whole expression
- **A table as a `SUMMARIZECOLUMNS` value.** A column's `VALUES`, `DISTINCT` or `ALL` used as a
  value fails when evaluated for any group that sees several values of the column. The
  definition is accepted. The column has one value per group when:
  - it is a group-by column itself
  - or a group-by column is a key of its table (marked `isKey`, or the one side of a relationship)
  - or a filter argument narrows its table

  It does not have one value per group when:
  - the group-by column is another column of the same table (`Sales[Channel]` → `Sales[Quantity]`)
  - or the group-by column is a column of a related table, on either side
    (`Sales[ProductKey]` → `Product[Category]`)

  `ALL` ignores the group's filters, so `ALL` of a group-by column fails too. The same column in
  `SUMMARIZE` or `ADDCOLUMNS` was not evaluated by `COUNTROWS` and did not fail.

Run-time errors BIcraft reports as warnings (`runtime-*` codes, G20):

| Code | When |
|---|---|
| `runtime-incompatible-comparison` | comparison of incompatible types in a measure or row filter |
| `runtime-conversion` | a text literal that is not a number, date or boolean where one is needed (`"a" + 1`, `"" + 1`, `IF("yes", …)`, `YEAR("")`, `VALUE("twelve")`, `CONVERT("x", INTEGER)`); text columns in arithmetic or logic; `GENERATESERIES` over text |
| `runtime-multiple-values` | a table constructor of several rows used as a value; a measure that is `VALUES`/`DISTINCT`/`ALL` of a column; the same as a `SUMMARIZECOLUMNS` value when the group-by columns do not determine the column (directly or through operators) |
| `runtime-misplaced-filter-modifier` | a filter modifier a measure's definition accepts but evaluation refuses (`COUNTROWS(REMOVEFILTERS(T))`, `SUMX(ALL(), …)`, `NONVISUAL` in a `CALCULATE` filter); an error in `EVALUATE` statements |
| `runtime-invalid-argument` | `MOD`/`QUOTIENT` by 0, `SQRT` of a negative, `LN`/`LOG` of a non-positive number, a negative length in `LEFT`/`RIGHT`/`REPT`, `MID` before the first character |
| `runtime-aggregation-type` | `SUM`/`AVERAGE`(`X`) over text or booleans |
| `runtime-dates-type` | a time-intelligence column that is not of type date; dates from a table constructor |
| `runtime-non-boolean-filter` | a row filter returning a number or text |

These run fine and are not flagged: `"1" + 1`, `"2024-01-01" + 1`, `TRUE() + 1`, `1 / 0`
(infinity), `IF("", …)`, `IF("TRUE", …)`, `DIVIDE(1, 0, "n/a")`, `MAX` of a text column, `SUM` of a
date column, `COUNTX` over text.

## Work list: current disagreements

One false accept, no false reject:

| Id | Role | Kind | Engine class | BIcraft errors | Expression |
|---|---|---|---|---|---|
| sections-2-061 | query | false accept | table-as-scalar | - | `EVALUATE SUMMARIZECOLUMNS(Sales[Channel], "x", VALUES(Sales[Quantity]))` |

The false accept is deliberate. The query fails because of the data: a channel has several
quantities. BIcraft reports `runtime-multiple-values` as a warning. Making it an error in queries
would reject valid queries that group by a unique column the model does not mark as a key.

One run-time error is not flagged: sections-2-060, `VAR v = VALUES(Sales[Quantity]) RETURN
COUNTROWS(SUMMARIZECOLUMNS(Sales[Channel], "x", v))`. The variable is evaluated outside the
`SUMMARIZECOLUMNS`, and table variables are not followed to their definition there.

Known false warning outside the corpus: grouping by a column whose values are unique but which is
not marked as a key, and taking another column of the same table. Examples: a fact table's
surrogate key without `isKey`, or a unique name column. BIcraft cannot tell such a column from an
ordinary one, so `runtime-multiple-values` fires although every group has one value. Marking the
key column (`isKey`) or using `SELECTEDVALUE` silences it.

Known false accepts outside the corpus figures, left alone because a rule would risk false
rejects:
- `VAR r = ALLSELECTED(…)` as a window relation: columns are not tracked through variables.
- Unqualified `[Name]` group-by columns in `SUMMARIZECOLUMNS`: the engine wants fully qualified
  references.

## Query results: `dax.evaluate` (M9.4)

The suite above checks verdicts (is this DAX valid?). A second corpus checks **values**: DAX
queries run by `dax.evaluate` on BIcraft's evaluator, compared cell by cell with what the engine
returns for the same queries on the same data.

| File | What it is |
|---|---|
| `crates/engine/tests/dax_queries/model.bim` | Synthetic model, ours: `Product` (6 rows), `Customer` (5), `Date` (2023–2024, marked as date table), `Sales` (600 rows from `GENERATESERIES`, with product key 7 and customer key 6 that match nothing), `Targets` (KPI targets by year and category, no relationship); 12 measures (totals, `SAMEPERIODLASTYEAR`, `TOTALYTD`, YoY, `TREATAS` targets, `SUMX`/`RELATED`) |
| `crates/engine/tests/dax_queries/queries.json` | 65 queries, ours |
| `crates/engine/tests/dax_queries/expected.json` | The engine's columns (name, client type) and rows per `EVALUATE`, or `error` |
| `query_oracle_matches_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Saves the model as a PBIX (data built by BIcraft), runs each query with `dax.evaluate` and compares (runs on Linux) |

Comparison: same result count, column names and order, row count; rows compared in order when the
query has `ORDER BY`, else as multisets; numbers within 1e-9 relative; dates as ISO text; column
types (`int64`, `double`, `decimal`, `dateTime`, `string`, `boolean`) must match too. An engine
error must be an error in BIcraft. A query BIcraft refuses (unsupported) is not a disagreement
but is counted; a different value is a failure of the test.

Categories: control totals (by year, category, channel, sums of parts equal the total), base data
(`EVALUATE Sales`), `CALCULATE`/`CALCULATETABLE`/`KEEPFILTERS`/`REMOVEFILTERS`/`ALLEXCEPT`,
`ALLSELECTED` (under `SUMMARIZECOLUMNS` filters, `CALCULATETABLE`, iterators), `SUMMARIZECOLUMNS`
with `FILTER` and `TREATAS` filter tables, orphan keys (`EXCEPT` of key values, `FILTER` +
`ISBLANK(RELATED(…))`, the blank row in groups), KPI targets through `TREATAS`, time intelligence
(LY, YTD, QTD, MTD, `DATEADD`, `DATESINPERIOD`, `DATESBETWEEN`, `PREVIOUSMONTH`, `PREVIOUSYEAR`,
`PARALLELPERIOD`), `DEFINE` `MEASURE`/`VAR`/`TABLE`/`COLUMN`, several `EVALUATE`s, `ORDER BY` on
columns and measures, `START AT`, `TOPN`, `RANKX`, `GENERATE`, `UNION`/`INTERSECT`, iterators,
`HASONEVALUE`/`SELECTEDVALUE`, text functions and `FORMAT`, two run-time errors, the clock
(`TODAY`, `NOW`, `UTCTODAY`, `UTCNOW`: checked through clock-independent relations such as
`INT(NOW()) = TODAY()`), `DATEDIFF` units, `CONCATENATEX` (order keys, `TOPN`/`VALUES` inputs,
blanks: an empty string sorted first, blank for an empty table) and table total rows
(`ROLLUPADDISSUBTOTAL` grand totals of share, dense `RANKX` over `ALLSELECTED` and
year-on-year measures, as Desktop's table visuals query them).

### Results (2026-10-14, Power BI Desktop 2.158.1304.0, locale 1033)

| | Queries |
|---|---|
| Agree (values and types) | **78 / 79 (98.7%)** |
| Refused by BIcraft (error naming the construct) | 1 |
| Different values | **0** |

The first recording showed three behaviors BIcraft then adopted:
- **`ALLSELECTED` in a query** restores the *shadow* filter context: the filter arguments of the
  enclosing `SUMMARIZECOLUMNS`, or the context of the innermost iterator with its iterated rows
  (`ADDCOLUMNS` inside `CALCULATETABLE(…, Category = "Toys")` gives shares of Toys, not of all
  products). The viewer keeps the visual's outer filters, as before.
- **`DEFINE TABLE`** is a new table: its columns lose the lineage of the model columns, so
  `SUMX(T, Sales[Amount])` over it is the engine's "a single value for column … cannot be
  determined" error, while a `DEFINE VAR` table keeps the lineage. Since 2026-12-23 its columns are
  `T[c]`, of a table of the query's own (G347).
- **`DEFINE MEASURE` with a model measure's name** replaces it for the query's own references
  only: model measures that use it keep the model's definition. BIcraft answers so since 2026-12-28
  (G956); it refused such a query before.

After a change of the model or the queries, `expected.json` is regenerated with the maintainers'
development oracles (not in this repository; `BICRAFT_ORACLES_DIR` points to them). Engine
messages are never committed.

## Function coverage: `tests/dax_coverage` (2026-10-23)

A third corpus checks the evaluator **function by function**: values, blanks, errors and result
types of single expressions (`EVALUATE ROW("v", …)`), plus calculation groups and format strings.

| File | What it is |
|---|---|
| `crates/engine/tests/dax_coverage/model.bim` | The `dax_queries` model at compatibility level 1606, with two measures with format strings (one dynamic, `SELECTEDMEASURE()` inside), a calculation group `Time Calc` (precedence 10: `Current`, `YTD`, `PY`, `YoY %` with a format string, `Name`, `IsSel`, `Fmt`, `Double`, `PlusUnits`, `Ref Self`) and a second group `Scale` (precedence 20) |
| `crates/engine/tests/dax_coverage/queries.json` | 501 queries, ours (`cg-*`: calculation groups and format strings; `fn-*`: functions, blanks, errors, types, implicit conversions) |
| `crates/engine/tests/dax_coverage/expected.json` | The engine's results, recorded with the maintainers' development oracles |
| `coverage_oracle_matches_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Runs every query with `dax.evaluate` (`as_of` fixed, `utc_offset_minutes` 120) and compares like the query oracle; unsupported functions are counted, a different value fails the test except the listed known differences |

Recorded against the Analysis Services engine (version as reported by the server), locale 1033,
on 2026-10-23. Clock-dependent and environment-dependent
probes (`RAND`, `USERNAME`, `USERPRINCIPALNAME`, `USERCULTURE`, `CUSTOMDATA`) are not in the corpus;
the clock is checked through relations (`INT(NOW()) = TODAY()`).

What the engine showed (each rule is implemented and has entries):

- **Calculation groups** (`crates/engine/src/preview_eval_calc.rs`): an item applies to a measure
  reference when the item column (TMSL `sourceColumn` `Name`) is filtered directly to one item; a
  filter on the ordinal column, several items or none apply nothing; expressions that are not
  measure references are not transformed. Higher precedence applies first. Once applied, a group
  is consumed: measure references inside the measure or the item are not transformed again,
  until a `CALCULATE` filter or a context transition sets or removes a filter on its table.
  `SELECTEDMEASURE()` outside an item is an error. Selection expressions, and `SELECTEDMEASURE()` over
  the rows of an iterator, follow Microsoft's page and are not recorded here (G592). Result columns of measures are untyped
  (variant) in a model with calculation groups.
- **Format strings**: `[_<measure> FormatString]` (what Power BI's visual queries read) and
  `SELECTEDMEASUREFORMATSTRING()` give the first applied item's format string expression, else
  the measure's dynamic format string (its `SELECTEDMEASURE()` sees the items applied), else the
  static one, else blank.
- **Clock**: `NOW()`/`TODAY()` are the machine's local time, `UTCNOW()`/`UTCTODAY()` UTC (Desktop
  on a CEST machine: 16:43 and 14:43). `dax.evaluate` takes `utc_offset_minutes`; without it
  (since 2026-11-25) the offset is the process's local clock at the instant (the machine's time
  zone in the desktop app and the CLI, UTC or `--local-offset` on a server, UTC in tests);
  `as_of` is the local time.
- **Blanks in math functions**: the result for 0, or blank when that is 0 (`SIN(BLANK())`,
  `CEILING(BLANK(), 1)` blank; `COS`, `EXP`, `FACT`, `ODD` of blank 1; `LN(BLANK())` -Infinity,
  while `LN(0)` is an error). Non-finite results are errors (`EXP(1000)`, `ASIN(2)`).
- **Whole-number arguments are rounded** half away from zero (`GCD(24.9, 36.2)` = 1,
  `ISEVEN(3.9)`, `COMBIN(8.6, 3.6)` = 126, `TIME(1.9, 30.9, 0)` = 02:31, `DATE(2024.7, 2.9, 3.9)`
  = 2025-03-04); `FACT` truncates.
- **`DATE`**: years 0–49 are 2000–2049, 50–99 1950–1999, negative years count back from 1900,
  100–9999 as given; months and days carry, but a day of exactly 0 is an error.
- **Implicit conversions**: text to number also reads dates and times in the model's culture
  (`"2024-01-15" + 0`, `"March 5, 2024" + 0`, `"14:30" + 0`, `VALUE("2024-03-05")`); dates as text
  are the culture's general date (`3/5/2024`, `3/5/2024 2:30:00 PM`, `2:30:00 PM`), booleans
  `TRUE`/`FALSE`, numbers with 15 significant digits (`1E+20`, `0.00001`, infinity `inf`);
  `IF("TRUE", …)` reads the text.
- **Types**: date + number and date − anything are dates (`DATE − DATE` is a date counted from
  1899-12-30), number − date and −date are numbers; `ROUND`, `TRUNC`, `ROUNDUP` of an integer
  stay integers; `CEILING`/`FLOOR`/`MROUND` take the significance's type (Currency wins);
  two-argument `MIN`/`MAX` and `IFERROR` the wider type.
- **`LOOKUPVALUE`** ignores the filters on the table it searches and on those this one leads to; a filter that reaches it by a
  relationship that filters both ways stays (its page, [below](#the-public-pages-asked-on-data-of-our-own-testsdocumented-2026-12-28)).
- **`IGNORE`** in `SUMMARIZECOLUMNS` keeps the expression out of the non-blank test (a row with
  only ignored expressions is kept); `SAMPLEAXISWITHLOCALMINMAX` returns a table that is not
  larger than its size unchanged (both seen in Desktop's own visual queries: the
  interaction oracle, recorded with Desktop 2.160.1151.0, where 438 of 438 queries agree).

- **Window functions** (recorded 2026-10-23, evaluated since 2026-11-18): `ALL(table)` as a
  window relation keeps the table's virtual blank row, which sorts first ascending and last
  descending (`fn-rownumber` is 5 for the fourth price, `fn-window` sums the blank row and the
  first two products); `OFFSET` and `WINDOW` with a relative bound find the current row from a
  filter on the relation's key (`fn-offset`, `fn-window-rel`). The balances, `GROUPBY` and the
  natural joins (which join `Sales` and `Product` through their relationship) agree too. Since
  then the test also fails when more than six queries are refused. Since 2026-11-20
  `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE` and `TOPNSKIP` are evaluated and agree
  (`fn-addmissingitems` 4, `fn-substitutewithindex` 6, `fn-sample` 3, `fn-topnskip` 2 rows); the
  cap is two refusals (`fn-search-wild`, `fn-format-fr-scale`), none since 2026-12-28.

### Results (2026-10-23)

See the test output; the figures are in `docs/formats/dax-functions.md` §"Evaluator coverage".

## Everyday measures: `tests/everyday` (G526, 2026-12-24)

The recorded verdicts above come from Microsoft's engine, and the random comparisons of
[G285](../gaps-open.md#g285-every-fast-path-gives-the-general-evaluators-answer-2026-12-23) hold BIcraft's fast
paths to BIcraft's own evaluator: a mistake in both is not seen. Here 230 measures analysts write every day
are asked a second time in SQL, written from the words of the question, and answered by DuckDB 2.0.1.

| File | What it is |
|---|---|
| `crates/engine/tests/everyday/{sales,hospital,sensors}.bim` | Three synthetic models: a shop (95 questions), hospital stays (67), machine sensors (68) |
| `crates/engine/tests/everyday/{sales,hospital,sensors}.json` | Each question's words, DAX, SQL and DuckDB's value for every cell, subtotals, totals and blanks included (8,014 cells) |
| `oracles/everyday-measures/` | Makes both (`python oracles/everyday-measures/make.py`); a development check, neither built nor shipped |
| `crates/engine/tests/model/everyday_tests.rs` | Saves each model as a PBIX, opens it and asks each question twice: as a visual does (`SUMMARIZECOLUMNS` with subtotals), and row by row over the members, where blanks show. `BICRAFT_EVERYDAY=<id>` runs one |

The data has what breaks measures: incomplete first and last years, a February 29, a month without sales,
products and customers the tables do not list, blank countries, unshipped orders and patients still there,
products never sold, a silent machine, readings without a value, alarms that pass midnight. The questions
cover the calendar (to date, last year, fiscal years, moving averages, running totals), shares, ranks with
ties, ABC classes, baskets, new, returning and lost customers, stock at the last count, budgets at another
grain, weighted averages, percentiles, bridges, two dates of one table, settings chosen on the page and
joined texts.

**What differed.** Two faults of BIcraft, corrected ([G526](gaps-done.md#g526-everyday-measures-against-another-engine-2026-12-24-closed-2027-01-01)).
Every other difference was the question's DAX not asking what its words say, and BIcraft's answer is the one
the reference describes; the usual traps, kept here for whoever writes measures:

- `VALUES(Customer[CustomerKey])` has the blank row when a sale names an unknown customer; `DISTINCT` has not
  ([VALUES](https://learn.microsoft.com/dax/values-function-dax)).
- The date table has it too when an inactive relationship leaves rows without a day (stays not ended, orders not sent;
  G687, 2026-12-24): under `USERELATIONSHIP`, `Calendar[Day] <= Last` keeps those rows, a blank being before every
  day, and `NOT ISBLANK(Calendar[Day])` leaves them out; days are counted with `DISTINCT`.
- An average over `DATESINPERIOD(…)` as its table keeps the page's filter on the month: days outside it are
  blank. The period goes in a `CALCULATE` around the average.
- `CALCULATETABLE(VALUES('Date'[Date]), 'Date'[Date] <= …)` over a marked date table replaces the filters of the
  whole table; `FILTER(VALUES('Date'[Date]), …)` keeps them.
- `TOPN(1, …)` over members that are all blank returns them all.
- A blank is less than any positive number: the total of a class by share is "A" unless `HASONEVALUE` guards it.
- Money divided by a whole number is money, with four decimals
  ([currency arithmetic](../formats/dax-functions.md#currency-arithmetic)).

SQL and DAX agree here on what a question means, not on what Power BI Desktop shows: none of the 230 was opened
there.

## Twelve businesses: `tests/businesses` (G642, 2026-12-24)

An engine can be right on the data it was written with only. Here twelve businesses that look nothing alike are
drawn from fixed seeds, each with the fifteen measures people of its trade ask for, and each question is
worked out a second time by DuckDB 2.0.1 from the same raw files, cleaning included.

| Business | What makes it hard |
|---|---|
| `stays`: a hospital's stays | stays sent again when corrected (the last sending counts), patients still there, wards not on the list |
| `payroll` | posts held from one date to another, pay for an earlier month, a person listed twice |
| `meters`: electricity every ten minutes | readings missing, sent twice or corrected later, -1 for no answer |
| `ledger` | five currencies at the month's rate, one rate missing, currencies in two cases, entries after the calendar |
| `parts`: a parts list | six levels under parents, one parent unknown, parts nobody uses |
| `calls`: a call centre | shifts and calls across midnight, a day of work that begins at six |
| `subscriptions` | customers who change plan, leave and come back, ends before the start |
| `lots`: stock by lot | expiry dates, some missing, codes with zeros in front, lots below zero |
| `marks`: a school | decimal commas, "ABS" for a mark, tests out of 10, 20 or 100, ties |
| `claims`: insurance | payments by year of accident and of development, recoveries, reserves estimated again |
| `sessions`: a web site | campaign tags in addresses, robots, unknown visitors, visits across midnight |
| `building`: a site's progress | progress written "45%", going down or past 100 %, weeks without a report |

- `oracles/businesses/` makes the files, the models (Power Query over the CSV files, as an author writes it) and the
  answers: `python oracles/businesses/make.py [--rows N] [--out FOLDER] [NAME...]`. A development check,
  neither built nor shipped.
- `crates/engine/tests/businesses/` holds the small size (about 600 rows a business, 180 questions, 6,649 cells).
- `crates/engine/tests/model/businesses_tests.rs` loads the files, saves the PBIX and opens it, then asks each question three
  ways: as a visual of a page (chart, matrix or table), as a query with its subtotals, and row by row.
  `BICRAFT_BUSINESSES=FOLDER` reads another size and prints the times, and `BICRAFT_BUSINESSES_ONLY=NAME,…` asks some of them.
  `BICRAFT_BUSINESSES_ALONE=0` leaves out *row by row*; the files of a folder are loaded once, the PBIX made of them stays beside them; `BICRAFT_BATCH=1` asks the plan by blocks.

**Three sizes.** At about 600, 100,000 and 1,000,000 rows (the largest file of each), every answer given is DuckDB's.
On a page, all are answered at the first two sizes and all but one at the third.
What is not answered in time is listed in [G643](gaps-done.md#g643-a-measure-for-each-row-of-a-large-table-2026-12-24-closed-2026-12-31).
Two faults of BIcraft were found and corrected ([G642](gaps-done.md#g642-twelve-businesses-against-another-engine-2026-12-24-closed-2027-01-01)).
Every other difference was a mistake of the question's DAX or SQL; those worth knowing:

- `CALCULATE(…, USERELATIONSHIP(…), 'Date'[Date] >= d)` over a marked date table forgets the page's month: the
  condition goes in `KEEPFILTERS`.
- `VALUES` and `SUMMARIZE` count the blank member of unmatched rows as a pupil: `NOT ISBLANK` leaves it out.
- `Before`, `After`, `Call`, `Post`, `Move`, `Use` and `Work` are [reserved words](../formats/dax-functions.md#reserved-words).
- `SAMEPERIODLASTYEAR` of the whole of February 2025 is the whole of February 2024, the 29th included.
- Money times a rate is rounded line by line, on ten-thousandths ([currency arithmetic](../formats/dax-functions.md#currency-arithmetic)).

None of these was opened in Power BI Desktop.

## Every function at its edges: `tests/dax_edges` (G584, 2026-12-24)

Each function called with what a formula seldom gets, and compared with what its page of the public reference says.
A Python program works the values out, with exact fractions and 60 digits, and shares no code with BIcraft; where the
page is silent on a blank argument, it follows the answers of the engine recorded above. What neither settles is
not guessed: the case says why, and only has to be the same on every path.

| File | What it is |
|---|---|
| `oracles/dax-edges/` | Makes the cases (`python oracles/dax-edges/make.py`): `values.py` (conversions, blanks, errors), `scalars.py`, `money.py`, `tables.py`, `context.py`. A development check, neither built nor shipped |
| `crates/engine/tests/dax_edges/cases.json` (format in `SOURCE.txt`) | 13,325 cases of 343 functions, 840 of them open: calls with their arguments, questions over tables, measures by group and in total |
| `crates/engine/src/preview_eval_edges_tests.rs` | Asks them all, in about a second |

A call is asked with its arguments written in it, by the reference evaluator and with the storage engine; then with
its arguments in the columns of a table, by the paths a report takes: row by row, a measure by category, an
iterator, a filter, and the total. A measure is asked in groups that are empty, of one row, of blanks only, of zeros,
of ties, negative, very large and very small, and in their total. `BICRAFT_EDGES=all` prints what is given where the
reference is silent.

**Not in it**, of the 472 functions: the 72 `INFO.*`, which take no value; the 34 refused; `USERCULTURE`; the time functions over calendars and
weeks, compared elsewhere (G570); visual calculations and calculation groups, whose values are those of the
functions inside; what reads the clock, the reader or chance beyond a relation (`TODAY() = INT(NOW())`).

What differed, and the readings taken where the pages are open:
[dax-functions.md](../formats/dax-functions.md#every-function-at-its-edges).

## The public pages, asked on data of our own: `tests/documented` (2026-12-28)

The examples of the reference's pages whose data fits in a few rows, asked in our own words on four small synthetic models, with the answers worked out from the
data by a program that shares no code with BIcraft; beside them, questions that a stored verdict settles.

| File | What it is |
|---|---|
| `crates/engine/tests/documented/{shop,both,panel,money}.bim` | The models (their `SOURCE.txt` describes them) |
| `crates/engine/tests/documented/questions.json` | The questions, what settles each, and its rows or error |
| `crates/engine/src/preview_eval_batch_documented_tests.rs` | Asks each of the plan by blocks, of the engine as it is and of the general evaluator |

The functions of one value are in `tests/dax_edges` and `dax_functions_tests.rs` already; here are those of tables, filters, relationships and dates.

**What differed**, corrected in every way of evaluating:

- `ALLSELECTED` in an expression of `SUMMARIZE`: the plan by blocks refused it, and `ALLSELECTED()` gave the total of the whole model where
  [its page](https://learn.microsoft.com/dax/allselected-function-dax) shows that of the filters around. `SUMMARIZE` goes through its rows as an iterator does.
- `LOOKUPVALUE` where a relationship filters both ways: [its page](https://learn.microsoft.com/dax/lookupvalue-function-dax) turns the rows around into filters and takes away those of the table searched alone, so a sale finds its own product or nothing.
- `ALLCROSSFILTERED(Fact)` across a many-to-many relationship left the filter that comes through it; [its page](https://learn.microsoft.com/dax/allcrossfiltered-function-dax) shows one total in every row.
- `MATCHBY` over rows that it and `PARTITIONBY` do not tell apart is an error, as the engine's verdict says (`MATCHBY/max` of the signature corpus), even where `ORDERBY` tells them apart.
- `NAMEOF(T[c], TABLE)`, `COLUMN` and `MEASURE`, which the engine accepts, were a syntax error in a query; `MINIMALLYESCAPED`, of [the page](https://learn.microsoft.com/dax/nameof-function-dax), was not known.
- `PATHITEM(path, 2, INTEGER)`, answered by the engine as it is, was refused by the plan by blocks; the test of `tests/dax_coverage` allowed two refusals and said nothing. It allows none now.
- The type of an `AVERAGEX` of amounts, and of `ABS` or `COALESCE` of blanks alone, is that of the recorded results: `tests/dax_coverage` has no known difference left.

An `IF` whose results are a Currency and a whole number has one type, by [its page](https://learn.microsoft.com/dax/if-function-dax) and by Power BI Desktop, since ([G656](gaps-done.md#g656-a-branch-of-another-number-type-than-its-expression-keeps-its-own-2026-12-24-closed-2026-12-29)). Not corrected: the page of `WINDOW` writes `KEEP` in an example and does not list it among the values of that argument: refused, and in the
[questions for Desktop](gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31).

## Leftovers and calendars: `tests/dax_leftovers` (G30, 2026-12-01)

A fourth `dax.evaluate` corpus holds the engine's results for the cases added on 2026-11-25
(gap G30): calendar-based time intelligence, `ADDMISSINGITEMS` with `ROLLUPISSUBTOTAL`,
`TOPNSKIP` and its ties, wildcards, visual-calculation forms outside a visual calculation, week
balances and unquoted letters in `FORMAT` number formats.

| File | What it is |
|---|---|
| `crates/engine/tests/dax_leftovers/calendar.bim` | Synthetic model, ours: the calendars model of `dax_calendar_tests.rs` (a `Cal` table with Gregorian calendars with and without time-related columns, a fiscal one and a Year–Month–Quarter one without a Date category; a `Biz` table with its own calendar; a `Stock` fact) |
| `crates/engine/tests/dax_leftovers/weekly.bim` | Synthetic model, ours: the week-balance model of `dax_leftovers_tests.rs` |
| `crates/engine/tests/dax_leftovers/bidi.bim` | Synthetic model, ours: `tests/window_functions/model.bim` with its `Sales`–`Region` relationship filtering both ways |
| `crates/engine/tests/dax_leftovers/queries.json` | 1080 queries, ours: every query of `dax_calendar_tests.rs` and `dax_leftovers_tests.rs` (`cal-`, `week-`, `win-`; `win` runs on `tests/window_functions/model.bim`) and probes of the rules left open (`cpx-`, `dip-`, `ymq-`, `greg-`, `ami-`, `rus-`, `tns-`, `sc-`, `fmt-`; on 2026-12-01 `sc-own-`, `rus-sc-`, `fmt-lead-`; on 2026-12-02 `iss-`, `iss2-`, `cnt-`, `fmd-`, `rusf-`, `bidi-`, `uni-`; later on 2026-12-02 `rlc-`, `smp-`, `scr-`, `nv-`; on 2026-12-03 `sxt-`, `nvv-`, `nlf-`, `rqo-`, `rgo-`) |
| `crates/engine/tests/dax_leftovers/expected.json` | The engine's columns and rows per query, or `error` (Power BI Desktop 2.160.1151.0, locale 1033) |
| `leftovers_oracle_matches_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Opens each model with `file.open`, runs each query with `dax.evaluate` and compares as above (runs on Linux) |

Result on 2026-12-01: **414 / 417 agree**; 2 refused and listed (`fmt-lead-m`, `rus-two-cols`)
and 1 known difference (`sc-cross-treatas`). The same day 93 more queries were recorded on the
same engine (`sc-own-`, `rus-sc-`, `fmt-lead-` entries: `SUMMARIZECOLUMNS` candidates under a
filter on another table, `ROLLUPADDISSUBTOTAL` of several columns, `FORMAT` with a date token
before the digits) and BIcraft was changed to follow them: **508 / 510 agree**, none refused, 2
known differences (`rus-sc-r10`: `ISSUBTOTAL` in `SUMMARIZECOLUMNS` is an engine error;
`fmt-lead-g06`: a literal after the decimal point of `FORMAT`). The test fails on any other
refusal or different value. The recording changed BIcraft where it disagreed; the
rules are in [formats/dax-functions.md](../formats/dax-functions.md) ("Checked against the engine
on 2026-12-01"). Engine messages are never committed.

On 2026-12-02 248 more queries were recorded on the same engine: where `ISSUBTOTAL` is valid
(`iss-`, `iss2-`), `FORMAT` literals among the fraction digits (`fmd-`), `ROLLUPADDISSUBTOTAL`
with filter tables and `ROLLUPGROUP` in `SUMMARIZECOLUMNS` (`rusf-`), row counts over
`SUMMARIZE` (`cnt-`) and `SUMMARIZECOLUMNS` over a both-direction relationship and the
one-direction controls (`bidi-`, `uni-`). BIcraft was changed to follow them (both earlier known
differences are fixed): **748 / 758 agree**, none refused, 10 known differences, all one engine
behaviour not understood (counting the rows of a `SUMMARIZE` with `ROLLUP` inside an expression,
`ROLLUP_COUNT` in the test).

On 2026-12-02 199 more queries were recorded (`rlc-`: counting and iterating `SUMMARIZE` with
`ROLLUP` and `ROLLUPGROUP` under every reader; `smp-`: `SAMPLE` without an order key; `scr-`:
`ROLLUP` in `SUMMARIZECOLUMNS`; `nv-`: `NONVISUAL`). BIcraft was changed to follow them:
**957 / 957 agree**, none refused, no known difference.

On 2026-12-03 123 more queries were recorded on the same engine (`sxt-`: the type of `SUMX`,
`MINX` and `MAXX` over table expressions; `nvv-`: what `NONVISUAL` accepts; `nlf-`: filter tables
without lineage; `rqo-`: `TOPN` and `CROSSJOIN` over subtotal rows as a query's output; `rgo-`:
the row order within `ROLLUPGROUP` levels). BIcraft was changed to follow them (the `rqo-` entries
agreed already): **1080 / 1080 agree**, none refused, no known difference.

## Row-level security: `tests/dax_rls` (G65, 2026-12-02)

The engine's results under View as roles: each query runs on a connection with the roles named
in the entry (`roles`), so the role filters, their spread through relationships, one-to-one
relationships and the blank row are compared.

| File | What it is |
|---|---|
| `crates/engine/tests/dax_rls/rls.bim`, `rls_i2.bim`, `rls_sr.bim` | Synthetic models, ours: `Region`, `Product`, `Sales` (with a region and a product that match no row), `Info` and `Info2` one-to-one with `Region`, and about twenty roles (filters on a dimension, on the facts, keeping or dropping blanks, reading another table, `none` permission); three variants because the engine refuses some combinations in one model |
| `crates/engine/tests/dax_rls/expected.json` | 510 queries, ours, each with its model, roles and the engine's columns and rows, or `error` (Power BI Desktop 2.160.1151.0, locale 1033) |
| `rls_oracle_matches_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Opens each model, applies the roles with `view.interact` `view_as` and runs each query with `dax.evaluate` (runs on Linux) |

Result on 2026-12-02: **443 / 510 agree** at first; after the one-to-one blank row was fixed
(branch `fix/g65-g30-rest`), **501 / 510 agree**, 9 known differences (two roles narrowing a
dimension from their facts both ways, `rlssr-SalesBig+CatX`); after the several-roles blank row
was followed (branch `fix/g65-two-roles`), **510 / 510 agree**, no known difference. Further
probes of role combinations on `rls_sr.bim` with three roles of ours added (the same filter
twice, a `none` role) are checked by `rls_several_roles_keep_a_blank_row_only_for_a_blank_key`
with the engine's values. What the recording changed is in
[interface.md](../dev/interface.md#view-as) ("View as").

## Relationships a CALCULATE changes: `tests/dax_related_active` (G204, 2026-12-20)

| File | What it is |
|---|---|
| `crates/engine/tests/dax_related_active/model.bim` | Synthetic model, ours: `Sales` related to `Dim` on two keys (one inactive), `Dim` to `Reg` on two keys (one inactive), `Ship` related to `Dim` by an inactive relationship only, and five measures |
| `crates/engine/tests/dax_related_active/expected.json` | 161 queries, ours, and the engine's columns and rows, or `error` (Power BI Desktop 2.161.851.0, locale 1033): `RELATED` and `RELATEDTABLE` under `USERELATIONSHIP` in iterators, `FILTER`, `SUMMARIZECOLUMNS`, calculated columns (`DEFINE COLUMN`) and nested `CALCULATE`s, `CROSSFILTER` both ways and `NONE`, snowflakes with one or both steps activated, table filters and context transitions under another relationship, and the refused forms |
| `crates/engine/tests/dax_related_active/SOURCE.txt` | How the model and the answers were made |
| `related_active_oracle_matches_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Opens the model with `file.open`, runs each query with `dax.evaluate` and compares as above (runs on Linux) |

Result on 2026-12-20: before the recording changed BIcraft, **87 / 161 agreed**: `RELATED` and
the iterators' fast paths read the model's active relationships, table filters and context
transitions did not keep the rows they were made with, `CROSSFILTER(…, NONE)` did not cancel an
outer `USERELATIONSHIP`, the refused combinations of relationship arguments were evaluated, and
a snowflake's blank row did not reach the next table. Then **160 / 161 agreed**, 1 known
difference (`rd-related-in-var-in-calc`: a variable holding a whole number was typed as a decimal
number, G205); since 2026-12-21, when a variable got its expression's type, **161 / 161 agree**. The rules are in [formats/dax-functions.md](../formats/dax-functions.md#related-relatedtable-and-the-relationships-a-calculate-changes-g204).

## Visual calculations: `tests/visual_calculations` (G71, 2026-12-02, 2026-12-10 and 2026-12-13)

| File | What it is |
|---|---|
| `crates/engine/tests/visual_calculations/shop.bim` | Synthetic model, ours: `Sales` (product, region, amount) and `Product` (category) |
| `crates/engine/tests/visual_calculations/trend.bim` | Synthetic model, ours: `Sales` (year, region, category, amount; 13 rows, sparse) |
| `crates/engine/tests/visual_calculations/resets.bim` | Synthetic model, ours: `Sales` (category, product, region, amount; 16 rows, one product with no sale in one region) |
| `crates/engine/tests/visual_calculations/expected.json` | Each visual as the engine's visual-calculation query (`TABLE … WITH VISUAL SHAPE`, its axes, totals and densified cells) and the rows it returned, or `error` when the engine refused it. On `shop.bim`: a table (18 calculations) and a matrix (14), Power BI Desktop 2.160.1151.0. On `trend.bim` (`engine_version` 2.160.1233.0, recorded 2026-12-10): a two-column table, two matrices, a column chart, a line chart with a legend, a column chart with small multiples and one with a legend and small multiples (94 calculations), and 16 calculations the engine refuses, one query each. On `resets.bim` (2.160.1233.0, recorded 2026-12-13): a matrix with two row levels and one column level (64 calculations: ranks and row numbers under every reset, running sums and moving averages with relative resets over `ROWS COLUMNS` and `COLUMNS ROWS`, `COLLAPSE` and `EXPAND` over both axes) and a column chart with small multiples (10, over `ROWS ROWPAGES`), and 18 calculations the engine refuses |
| `calculations_match_the_engine` in `crates/engine/src/preview_viscalc_tests.rs` | Builds the same visuals with `visual.calculation.add` (and the hidden flags a query lists), evaluates them and compares every data, subtotal and total cell with the engine's row of the same keys; engine rows the visual does not show (densified cells, collapsed levels, a chart's totals) are counted, not compared; a refused calculation must have a `reason` |
| `visual_shape_queries_match_the_engine` in `crates/engine/tests/model/dax_query_tests.rs` | Runs the recorded queries themselves with `dax.evaluate` (since 2026-12-23): every row, the totals and densified ones included, every column in its order and its type agree; the refused ones are refused |

The query form follows SQLBI's public description of the queries Desktop sends for visual
calculations. Result on 2026-12-02: **240 cells agree**, none differ; 6 engine cells are not
shown by the visuals (densified or collapsed-level cells). Before the recording changed BIcraft,
232 agreed and 11 differed (`RANK` and `ROWNUMBER` on totals, densified cells in a walk, cells of
collapsed levels).

The 2026-12-10 recording takes its query form from what Power BI Desktop 2.160.1233.0 sent its
engine for reports BIcraft wrote (read from the engine's query trace; the observations are in
[formats/visual-calculations.md](../formats/visual-calculations.md), "What Desktop sends"): a
table's columns as one group, the chart axes as `rows`, `columns`, `rowpages`. Result: **1,050
cells agree** (1,290 with the 2026-12-02 recording), none differ, the 16 refused calculations have a
reason. Before the recording changed
BIcraft, 72 differed: a table's columns taken as a hierarchy (`COLLAPSE` and the resets of the
two-column table), relative resets on the deepest level, and 16 calculations the engine refuses
(`MATCHBY` on any axis, `PARTITIONBY` of a field off the walked axis or of a value, a lookup or a
field reference with several cells, `MOD` by zero) that BIcraft evaluated, leaving a blank in the
failing cells.

The 2026-12-13 recording (`resets.bim`, its report from `cargo xtask oracle-gen viscalc`, each
query run on the engine of Power BI Desktop 2.160.1233.0 with `replay.ps1 -Queries`): **3,888
cells agree** with the earlier recordings, none differ, the 18 refused calculations have a reason.
Before it changed BIcraft, 670 cells differed: resets over several axes counted on the first axis
named instead of the axes' one hierarchy (the last axis outermost), relative resets counting a
total level, and `COLLAPSE` / `EXPAND` over several axes taking the levels off one axis instead
of moving each axis ([formats/visual-calculations.md](../formats/visual-calculations.md),
"Resets and hidden fields").

## Signature corpus (M11.40, 2026-11-23)

A fourth corpus checks the **signatures** of the binder's catalogue: how many arguments each
function takes and which kind each parameter accepts. The idea comes from DashCraft's arity
recordings; none of its recorded data is used. The probes are generated from BIcraft's own
catalogue (`probes()` in `crates/dax/tests/oracle/signatures.rs`), so a new catalogue entry gets
probes the next time the corpus is recorded.

For each of the 472 functions of the catalogue:

- `/none` and `/many`: the call with no arguments and with 40, which give the engine's minimum
  and maximum argument counts (`functions` in `signatures.json`, `max` null when 40 arguments
  raise no count error);
- `/min`, `/max`, `/below`, `/above`: the shortest and longest valid calls of the catalogue, and
  one argument fewer or more;
- `/reset`: the `reset` parameter of the window functions;
- `/{i}-{kind}`: the full call with parameter `i` replaced by a value of another kind (a number
  for a column, a table for a scalar, a constant for a keyword, …).

Each call stands where its function may stand: query-only `INFO.*` functions in an `EVALUATE`,
filter modifiers in `CALCULATE(1, …)`, `ORDERBY`/`PARTITIONBY`/`MATCHBY` in an `INDEX`,
`ROLLUP`/`ROLLUPGROUP` in a `SUMMARIZE`, table functions in a `COUNTROWS`. The verdict is
accepted or refused with BIcraft's error class; accepted measures are also evaluated, and an
evaluation error is recorded as its class (`eval_class`). Recorded on the Analysis Services
engine (version 17.0.93.23, as reported by the server), locale 1033 (`SOURCE.txt` in the folder).

Tests (`cargo test -p bicraft-dax --test oracle -- --nocapture signatures`):

- `catalogue_arity_matches_the_engine`: measured 467 of 472 functions have the engine's minimum
  and maximum; the 5 others are the justified deviations of G19 (`TRUE`, `FALSE`, `NOT`,
  `USERNAME`, `RANK`), listed in `ARITY_DEVIATIONS` with their reasons.
- `binder_matches_the_engine_on_signature_probes`: measured 3784 of 3807 probes agree (99.4 %),
  455 of 472 functions on every probe (2026-12-23; 3750 and 442 on 2026-11-23). The 23 disagreements
  (22 accepted by BIcraft and refused by the engine, 1 the reverse) are all covered by the 17 entries of `PROBE_DEVIATIONS`, each with
  its reason; the test fails on any other disagreement and on an entry that no longer matches.
  A `runtime-*` warning of BIcraft on a probe the engine evaluates counts as a disagreement.

Before the fixes of 2026-11-23 between 478 and 536 probes disagreed. What the engine showed, now
implemented (regression tests in `crates/dax/src/tests_rules.rs`):

- Keyword parameters refuse constants other than text (`TOPN(1, T, [x], 1)` is accepted,
  `PARALLELPERIOD(…, 1, DAY)` refused: `PARALLELPERIOD` takes `WEEK`, `MONTH`, `QUARTER`, `YEAR`).
- Visual-calculation functions (`RUNNINGSUM`, `MOVINGAVERAGE`, `COLLAPSE`, `EXPAND`, `FIRST`,
  `LAST`, `NEXT`, `PREVIOUS`, `LOOKUP`, `RANGE`, `ISATLEVEL`, …) are refused outside a visual
  calculation; `IGNORE`, `NATURALJOINUSAGE` and `ROLLUPADDISSUBTOTAL` need an enclosing
  `SUMMARIZECOLUMNS`, `ROLLUPISSUBTOTAL` an enclosing `ADDMISSINGITEMS`.
- Table-reference parameters refuse table expressions; measure-reference parameters refuse
  anything but a reference; window relations, `ORDERBY`, `PARTITIONBY` and `MATCHBY` refuse
  constants, and a window function without a relation is refused outside visual calculations.
- A constant filter (`CALCULATE(1, 1)`) is refused; a text year-end date stays allowed.
- `AVERAGEA`, `MAXA`, `MINA`, `MEDIAN`, `PERCENTILE.INC`/`.EXC` accept a measure where a column
  is expected.
- Calendar-only arguments (the extension and truncation of `DATEADD`, the end behaviour of
  `DATESINPERIOD`) need a calendar.
- `CONTAINSROW` and `TREATAS` take as many values as the table has columns; `DATATABLE` takes
  pairs then one row list; `SELECTCOLUMNS` needs a name before an expression that is not a
  column; `INFO.*` restriction names are text; `CROSSFILTER` needs a model relationship like
  `USERELATIONSHIP`.

The development engine does not evaluate Power Query: the M functions are recorded with Power BI
Desktop instead (*M signatures* below).

The evaluator is held to the same verdicts since 2026-12-23 (G442): 910 of the probes are measures the
engine then evaluated, with or without a value, and
`a_call_has_a_value_where_the_engine_gave_one` (`crates/engine/src/preview_eval_catalog_tests.rs`)
gives a value and an error in the same places, but for the calls of its list `APART`, each with its
reason. The corpus holds no values, so this checks which arguments a function takes, not what it
computes.

## M signatures (M11.40, 2026-11-23)

The M half of the signature corpus holds BIcraft's M catalogue (`bicraft-mlang`, the 409
functions the evaluator runs) to the signatures Power BI Desktop's own M engine reports.

M describes its own library through public functions, so Desktop is used as a black box: BIcraft
wrote a PBIX (`bicraft-cli run`, `table.add` with an M partition, `file.save_as {empty_tables}`) whose
queries, our own M, read for each catalogue name its function type from `#shared` (and
`#binary`, `#date`, `#datetime`, `#datetimezone`, `#duration`, `#table`, `#time` by name, since
`#shared` does not list them): `Type.FunctionRequiredParameters`, `Type.FunctionParameters`
(names and types), `Type.FunctionReturn`, and each type's kind (`Type.Is` against the primitive
types) and nullability (`Type.IsNullable`). A second query listed every name of `#shared` with
its kind and counts. Power BI Desktop 2.159.1231.0 (Store) opened the file, Home › Refresh ran
the queries, Desktop saved it, and `bicraft-cli dax-query FILE "EVALUATE MSig"` read the loaded
tables back. No documentation text is read or kept (`Value.Metadata` is not used).

| File | What it is |
|---|---|
| `crates/mlang/tests/oracle/m_signatures.json` | Per catalogue function: `min` (required), `max` (total), parameter `names` and `params` types, `returns`; `library_only`: the library functions Desktop has and BIcraft lacks, with their counts; `shared`: how many functions and other values `#shared` holds |
| `crates/mlang/tests/oracle/SOURCE.txt` | Desktop version, date and method |
| `crates/mlang/tests/oracle.rs` | The tests (`cargo test -p bicraft-mlang --test oracle -- --nocapture`) |

Types are BIcraft's codes: the primitive kind (`number`, `text`, `list`, `function`, `type`, …)
with `?` when nullable; `any?` is M's `any`, `any` is `anynonnull`. Facets are not kept
(`Int64.Type` reads as `number`). The catalogue now writes each parameter's type and the return
type the way M does (`Text.PadStart(text as nullable text, count as number, optional character as
nullable text) as nullable text`), available as `Param::ty` and `Function::returns`.

Measured on the recording:

- `#shared` holds 941 functions and 201 other values (constants, types); 402 of the 941 are in
  BIcraft's catalogue, which also has the 7 `#` constructors; 539 library functions (connectors
  included) are listed in `library_only` as the coverage left.
- Of the 900 parameters of the catalogue's functions, 682 have a primitive type other than `any`;
  215 are `any`, 3 `anynonnull`. 65 functions return `any`.
- Before the fixes, 10 of 409 functions had other counts than Desktop's and 4 more other parameter
  names; the catalogue had no types. Fixed (evaluator and catalogue, regression test
  `argument_counts_follow_the_signature_corpus` in `crates/data/src/m/tests_library.rs`):
  `Date.FromText`, `DateTime.FromText`, `DateTimeZone.FromText` and `Time.FromText` take
  `(text, optional options)` (no third culture argument); `List.LastN`'s count or condition is
  optional; `Comparer.FromCulture` needs its culture; `Lines.FromText` takes no encoding;
  `Table.NestedJoin` has no join algorithm (seven parameters); the names of `Date.DayOfYear`,
  `Date.DaysInMonth` (`dateTime`), `Logical.ToText` (`logicalValue`) and `List.Times` (`start`).
- Now 407 of 409 functions have Desktop's counts, names and types; the 2 deviations
  (`DEVIATIONS` in the test, G108) lack trailing optional parameters the evaluator does not run:
  `Error.Record`'s `parameters` and `errorCode`, `Splitter.SplitTextByDelimiter`'s `csvStyle`.
- The same day the Power Query editor's Scientific and Trigonometry menus added seven functions
  to the catalogue (`Number.Acos`, `Asin`, `Atan`, `Cos`, `Factorial`, `Sin`, `Tan`); a second
  probe of those names in the same Desktop recorded their signatures (one nullable number in, a
  nullable number out), so they moved from `library_only` to `functions`: 414 of 416 agree.

- 2026-11-28 (G108): the two deviations are gone: `Error.Record` takes `parameters` and
  `errorCode`, `Splitter.SplitTextByDelimiter` its `csvStyle`, so all 416 recorded functions agree
  (none listed). 55 functions were added from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"); the test checks their
  required and total counts against those `#shared` gave, their names and types (from the
  reference pages) are not recorded. Measured on the corpus: of the 532 `library_only` functions,
  477 are still missing, 113 of them outside the connectors. The evaluator now checks every
  library call's arguments against these parameter types, and typed parameters of functions
  written in M.
- 2026-11-30 (G108, second lot): 46 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"): 18 `Type.*` functions,
  20 `BinaryFormat.*` readers and combinators, `Uri.Parts`, `Uri.Combine`, `Function.From`,
  `Expression.Constant`, `Expression.Identifier`, `Value.Optimize`, `Binary.Compress` and
  `Lines.ToBinary`. The test now finds 101 later functions with the counts `#shared` gave (was 55)
  and still 416 of 416 recorded functions in agreement. Measured on the corpus: 431 of the 532
  `library_only` functions are still missing (477 before). Outside connectors, 67 are left by the
  2026-11-28 count of 113 (the 46 are all library functions); counted reproducibly as the missing
  names of the namespaces `bicraft-data`'s catalogue documents, less those its `files::external`
  treats as connectors, 79 are left (123 before), among them `Cube.*` (16), `Table.View` and the
  other view handlers, the fuzzy joins, `Type.Facets`, `Type.ReplaceFacets`,
  `BinaryFormat.Decimal`, `BinaryFormat.Group`, `List.Random` and `Table.Keys`.
- 2026-11-30 (G108, third lot): 13 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"): `Xml.Tables`,
  `Xml.Document`, `Table.Keys`, `Type.Facets`, `Type.ReplaceFacets`, `BinaryFormat.Decimal`,
  `BinaryFormat.Group`, `List.Random`, `Table.View`, `Table.ViewFunction`, `Table.FuzzyJoin`,
  `Table.FuzzyNestedJoin`, `Table.FuzzyGroup` (`Table.AddKey` and `Table.ReplaceKeys`, already in
  the catalogue, now keep keys). The test now finds 114 later functions with the counts `#shared`
  gave (was 101) and still 416 of 416 recorded functions in agreement. Measured on the corpus:
  418 of the 532 `library_only` functions are still missing (431 before), 326 of them outside
  the namespaces `files::external` treats as connectors. By the previous lots' counts, 54 are left
  outside connectors (67 less 13) and 66 by the documented-namespace count (79 less 13); a script
  of ours that applies the documented-namespace rule as written finds 73 (86 on `main` before
  this lot, 7 more than the 79 the previous lot reported for the same state; which 7 it
  left out is not recorded). Left among them: `Cube.*` (16), `Table.ViewError`, `Binary.View*`,
  `Value.View*`,
  `Table.AddFuzzyClusterColumn`, `Table.Profile`, the partition functions, `Value.Lineage` and
  the other `Value.*` traits, `Variable.*`, `RowExpression.*`, `ItemExpression.From`.
- 2026-12-01 (G108, fourth lot): 34 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"): the 16 `Cube.*` functions
  (over BIcraft's own cube view of a table), `Table.Profile`, `Table.PartitionKey`,
  `Table.ReplacePartitionKey`, `Table.PartitionValues`, `Table.FromPartitions`, `Table.ViewError`,
  `Value.ViewError`, `Value.ViewFunction`, `Binary.View`, `Binary.ViewError`,
  `Binary.ViewFunction`, `Value.Lineage`, `Value.Traits`, `Value.VersionIdentity`,
  `Variable.Value`, `Variable.ValueOrDefault`, `Table.AddFuzzyClusterColumn` and
  `Function.InvokeAfter`. The test now finds 148 later functions with the counts `#shared` gave
  (was 114) and still 416 of 416 recorded functions in agreement. Measured on the corpus: 384 of
  the 532 `library_only` functions are still missing (418 before), 292 of them outside the
  namespaces `files::external` treats as connectors (326 before). By the previous lots' counts,
  20 are left outside connectors (54 less 34) and 32 by the documented-namespace count (66 less
  34); the same script as the third lot's finds 39 (73 before), two of them `Comparer.Ordinal`
  and `Comparer.OrdinalIgnoreCase`, which run as library values but are not catalogue functions.
  Left among them:
  `Binary.InferContentType`, `Text.InferNumberType`, `Function.ScalarVector`,
  `Function.InvokeWithErrorContext`, `Function.IsDataSource`, `RowExpression.*`,
  `ItemExpression.From`, `Value.Expression`, `Value.Versions`, `Value.Alternates`,
  `Value.Firewall`, `Value.NativeQuery`, `Diagnostics.*`, `Table.FilterWithDataTable`,
  `Table.WithErrorContext`, and file readers (`Html.Table`, `Pdf.Tables`, `Parquet.*`,
  `Access.Database`, `Excel.CurrentWorkbook`, `RData.FromBinary`).

- 2026-12-02 (G108, fifth lot): 24 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"): `RowExpression.From`,
  `RowExpression.Column`, `ItemExpression.From`, `Value.Expression` (with the constants
  `RowExpression.Row` and `ItemExpression.Item`), `Geography.FromWellKnownText`,
  `Geography.ToWellKnownText`, `GeographyPoint.From`, the three `Geometry` twins,
  `Text.InferNumberType`, `Binary.InferContentType`, `Function.ScalarVector`,
  `Function.IsDataSource`, `Function.InvokeWithErrorContext`, `Action.WithErrorContext`,
  `Table.WithErrorContext`, `Table.ReplaceRelationshipIdentity`, `Value.Versions`,
  `Module.Versions`, `Diagnostics.ActivityId`, `Diagnostics.CorrelationId`, and
  `Comparer.Ordinal` and `Comparer.OrdinalIgnoreCase`, which move from the catalogue's constants
  to its functions with the counts `#shared` gave. The test now finds 174 later functions with
  those counts (150 on `main` before this lot; the fourth lot reported 148) and still 416 of 416 recorded functions in agreement. Measured on the
  corpus by name (the `library_only` names without a catalogue function): 358 still missing,
  382 before by the same count (the fourth lot reported 384). Outside the connectors, a script
  of ours that keeps the missing names whose namespace `bicraft-data`'s catalogue documents and
  that `files::external` does not treat as connectors finds 22 (38 on `main` before this lot by
  the same script; the fourth lot's script found 39): `Access.Database`, `AdobeAnalytics.Cubes`,
  `Embedded.Value`, `Excel.CurrentWorkbook`, `Excel.ShapeTable`, `Identity.From`,
  `Identity.IsMemberOf`, `IdentityProvider.Default`, `List.ConformToPageReader`,
  `Parquet.Document`, `Parquet.Metadata`, `Pdf.Tables`, `Progress.DataSourceProgress`,
  `RData.FromBinary`, `Table.ClearDown`, `Table.ConformToPageReader`,
  `Table.FilterWithDataTable`, `Tables.GetRelationships`, `Value.Alternates`, `Value.Firewall`,
  `Value.NativeQuery`, `Value.ResourceExpression`. Outside that rule and the connectors are
  also left `Arrow.*`, `SqlExpression.*`, `AccessControlEntry.ConditionToIdentities`,
  `DirectQueryCapabilities.From`, `Python.Execute` and `R.Execute`.

- 2026-12-11 (G108, sixth lot): 5 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108" and *Native queries*,
  [formats/arrow.md](../formats/arrow.md)): `Value.NativeQuery` (through the SQL Server,
  PostgreSQL, MySQL, Snowflake and Databricks connectors), `Arrow.Document`, `Arrow.FromBinary`,
  `Arrow.ToBinary`, and `Excel.CurrentWorkbook` as a refusal with its reason. Their counts are the
  ones `#shared` gave; the signature test still finds 416 of 416 recorded functions in
  agreement. Measured on the corpus with a script of ours that re-creates the fifth lot's two
  counts (on the commit before this lot it gives 357 missing by name and 21 outside connectors:
  the fifth lot's 358 and 22 less `Parquet.Document`, which landed in between): 352 missing by
  name, 19 outside connectors: `Access.Database`, `AdobeAnalytics.Cubes`, `Embedded.Value`,
  `Excel.ShapeTable`, `Identity.From`, `Identity.IsMemberOf`, `IdentityProvider.Default`,
  `List.ConformToPageReader`, `Parquet.Metadata`, `Pdf.Tables`, `Progress.DataSourceProgress`,
  `RData.FromBinary`, `Table.ClearDown`, `Table.ConformToPageReader`,
  `Table.FilterWithDataTable`, `Tables.GetRelationships`, `Value.Alternates`, `Value.Firewall`,
  `Value.ResourceExpression`; outside that rule `SqlExpression.*`, `Python.Execute`, `R.Execute`
  are left.

- 2026-12-11 (G108, seventh lot): 2 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108"): `Tables.GetRelationships`
  (the relationships BIcraft's tables carry, none; a connector's tables refused) and
  `Table.FilterWithDataTable` (refused: internal, no described behaviour), with the counts
  `#shared` gave; the signature test finds 182 later functions with those counts and still
  416 of 416 recorded functions in agreement. Measured with the sixth lot's two counts (the same
  script gives 352 and 19 on the commit before this lot): 350 missing by name, 17 outside
  connectors (the sixth lot's list less these two).

- 2026-12-12 (G108, eighth lot): 3 more functions from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Added in G108", [formats/parquet.md](../formats/parquet.md)
  *Metadata*): `Parquet.Metadata` (the footer as the Parquet specification names it) and
  `SqlExpression.SchemaFrom` and `SqlExpression.ToExpression` (refused: internal, no described
  behaviour), with the counts `#shared` gave; the signature test finds 185 later functions with
  those counts and still 416 of 416 recorded functions in agreement. Measured with the sixth
  lot's two counts (the same script gives 350 and 17 on the commit before this lot): 347
  missing by name, 16 outside connectors (the seventh lot's list less `Parquet.Metadata`);
  outside that rule `Python.Execute` and `R.Execute` are left.
- 2026-12-12 (G108): `Tables.GetRelationships` gives the foreign keys among a connector's tables
  as navigated, read from the catalog of the SQL Server (`sys.foreign_keys`,
  `sys.foreign_key_columns`), PostgreSQL (`pg_constraint`) and MySQL
  (`information_schema.KEY_COLUMN_USAGE`) connectors ([formats/data-sources.md](../formats/data-sources.md)
  "Added in G108"); other connectors' tables, a table a step changed and a native query's table
  stay refused with their reason. No count changes (the function was already in the catalogue);
  tried on each connector's fake server only.
- 2026-12-12 (G108, ninth lot): `Pdf.Tables` from `library_only` ([formats/pdf.md](../formats/pdf.md),
  [formats/data-sources.md](../formats/data-sources.md) "Added in G108"): each page of an unencrypted
  PDF file as a navigation row, the page's text in rows and columns; tables found inside pages are
  not detected yet. Its counts are the ones `#shared` gave; the signature test finds 186 later
  functions with those counts and still 416 of 416 recorded functions in agreement. Measured with
  the sixth lot's two counts (the same script gives 347 and 16 on the commit before this lot): 346
  missing by name, 15 outside connectors (the eighth lot's list less `Pdf.Tables`); outside that
  rule `Python.Execute` and `R.Execute` are left.
- 2026-12-12 (G108, `Pdf.Tables` second lot): rows `Table001`…, `Kind` "Table", after the pages:
  ruled grids and aligned text, joined across pages by `MultiPageTables`
  ([formats/pdf.md](../formats/pdf.md) "Tables in pages"). No count changes.
- 2026-12-13 (G108, tenth lot): `Access.Database` from `library_only` ([formats/access.md](../formats/access.md),
  [formats/data-sources.md](../formats/data-sources.md) "Added in G108"): the user tables of a Jet 4 or ACE
  file as a navigation table, saved queries listed and refused when opened. Its counts are the ones
  `#shared` gave; the signature test finds 187 later functions with those counts (186 before) and
  still 416 of 416 recorded functions in agreement. Measured with the sixth lot's two counts (the
  same script gives 346 and 15 on the commit before this lot): 345 missing by name, 14 outside
  connectors (the ninth lot's list less `Access.Database`); outside that rule `Python.Execute` and
  `R.Execute` are left.
- 2026-12-13 (G108, `Access.Database` second lot): each table is read when its `Data` is first
  used (a lazy table value of the evaluator), so a table that does not read fails only there; Get
  data's *Access database* entry and `source.navigate {kind: access}` list the tables and saved
  queries with their queries, which load and refresh ([formats/access.md](../formats/access.md) "Get
  data"). Left: rebuilding saved queries' SQL from `MSysQueries` and running the simple ones (what
  Jackcess documents is in access.md "Left"), navigation properties. No count changes.
- 2026-12-13 (G108, `Access.Database` third lot): saved queries' SQL rebuilt from `MSysQueries`
  and the simple select queries run (one table or one join on equal columns, columns, `WHERE`,
  `LIKE`, `ORDER BY`, `DISTINCT`, `TOP`), their rows compared with the Access engine's on the
  fixtures; other queries are errors with why and their SQL ([formats/access.md](../formats/access.md)
  "Saved queries"). Left: grouping, expressions, parameters, unions, action queries, several
  joins, navigation properties. No count changes.
- 2026-12-13 (G108, eleventh lot): `RData.FromBinary` from `library_only`
  ([formats/rdata.md](../formats/rdata.md), [formats/data-sources.md](../formats/data-sources.md) "Added
  in G108"): the data frames of an R workspace or `.rds` file (XDR, versions 2 and 3, plain or
  gzip) as a record of typed tables. Its counts are the ones `#shared` gave (1 and 1); the
  signature test finds 188 later functions with those counts (187 before) and still 416 of 416
  recorded functions in agreement. Not
  re-measured with the sixth lot's script: 344 missing by name and 13 outside connectors are the
  tenth lot's 345 and 14 less this function; outside that rule `Python.Execute` and `R.Execute`
  are left.
- 2026-12-23 (G108, twelfth lot): `DeltaLake.Table` from `library_only`
  ([formats/data-sources.md](../formats/data-sources.md) "Delta Lake tables"), with the counts
  `#shared` gave (1 and 2). `DeltaLake.Metadata` stays there: its page names no column.
- 2026-12-13 (G108, scripts): `Python.Execute` and `R.Execute` run with the user's own Python
  (pandas) or R when the caller names `python` or `r` in `allow_connectors`, never in server mode
  ([formats/scripts.md](../formats/scripts.md)): tables in as data frames named by their field, a
  `Name`/`Value` navigation table of the data frames left out, typed. They run as connectors
  (`bicraft-scripts`), outside the library table, so the counts above do not change; they are
  no longer left outside the connector rule. Python tested with pandas 3.0.6 on Python 3.12; R not run; nothing
  compared with Desktop.
- 2026-12-23 (G108, the names left, sorted): no function added. Measured by name, 340 of the 941
  functions `#shared` listed have no line in BIcraft's M catalogue (the `library_only` names of
  the corpus less the catalogue's 608 functions; the signature test finds 192 later functions
  with the counts `#shared` gave and still 416 of 416 in agreement).

  | Group | Names |
  |---|---|
  | Connectors that run when the caller allows them, so outside the catalogue (`family_of` in `crates/engine/src/refresh.rs`, `Python.Execute`, `R.Execute`) | 86 |
  | Functions of a named product or service, or of a database driver, that BIcraft does not run | 233 |
  | Functions not named after an outside service, listed below | 21 |
  | `Text`, `Number`, `Date*`, `Time`, `Duration`, `Record`, `Binary`, `BinaryFormat`, `Type`, `Function`, `Splitter`, `Combiner`, `Replacer`, `Comparer`, `Logical`, `Lines` | 0 |

  The 21, sorted by their names and earlier lots' notes, not by their reference pages
  (learn.microsoft.com was not reachable from the session that counted):
  - `List` (1), `Table` (2) and `Value` (3): `List.ConformToPageReader`,
    `Table.ConformToPageReader`, `Table.ClearDown`, `Value.Alternates`, `Value.Firewall`,
    `Value.ResourceExpression`;
  - identity and access: `Identity.From`, `Identity.IsMemberOf`, `IdentityProvider.Default`,
    `AccessControlEntry.ConditionToIdentities`, `Resource.Access`;
  - the host or a driver: `Embedded.Value`, `Progress.DataSourceProgress`,
    `DirectQueryCapabilities.From`, `Odbc.InferOptions`, `WebAction.Request`;
  - data read from a value or a file: `DeltaLake.Table`, `DeltaLake.Metadata`,
    `Cdm.MapToEntity`, `Excel.ShapeTable`, `Graph.Nodes`.

  Left: read the reference pages of the last group and implement those that describe a behaviour.
- 2026-12-23 (G108, second pass): `Table.ClearDown` from `library_only`, with the counts `#shared`
  gave (2 and 2). 338 names left: 86 connectors, 233 of services or drivers, 19 others. The pages of
  the 19 were read: internal use only (`List.ConformToPageReader`, `Table.ConformToPageReader`,
  `Value.Firewall`, `Value.Alternates`, `Embedded.Value`, `Progress.DataSourceProgress`,
  `DirectQueryCapabilities.From`, `Excel.ShapeTable`, `Graph.Nodes`), no page
  (`Value.ResourceExpression`, `Resource.Access`, `Cdm.MapToEntity`), a host's identities or a
  driver (`Identity.*`, `IdentityProvider.Default`, `AccessControlEntry.ConditionToIdentities`,
  `Odbc.InferOptions`), a web action disabled in most hosts (`WebAction.Request`), and
  `DeltaLake.Metadata`, whose page names no column. `BinaryFormat.Choice`'s last parameter is a
  function (`combineFunction`), as its page now says; `#shared` gave its count only.

The probe query also showed that BIcraft's M parser refused `type type` (the primitive type of
types); fixed, with the regression test `type_type_is_the_primitive_type_of_types`.
