# DAX answers compared with others

How BIcraft knows that it reads and answers DAX as Microsoft's engine does. The answers of that engine, and those of programs that share no code with BIcraft, are stored in the repository as our own
data; ordinary tests replay them. This page says which corpora there are, how each is read, how an answer is added, and what differs on purpose.

What it was before, how each corpus was recorded and what each recording corrected: [the former page](../history/dax-oracle.md). How a question is answered is in [engine](engine.md), the rules of
the functions in [dax-functions.md](../formats/dax-functions.md).

## The three rules

1. **A public test never needs the engine.** Microsoft's engine is asked during development only, on the maintainers' side, with tools kept outside this repository (`BICRAFT_ORACLES_DIR`).
   The tests read the stored answers, on any platform.
2. **The engine is a black box** ([interoperability](interoperability.md#black-box-testing)): our models and our questions go in, its answers come out. Of a refusal, our own error class is kept, or the
   mark `error`; never the engine's words. No time is recorded.
3. **A stored answer is not bent.** When BIcraft differs, BIcraft is corrected. If it is not, the difference is listed in the test with its reason, and the list has to stay exact.

## The corpora

Paths are under `crates/engine/tests/` when nothing else is said; the tests named are in `crates/engine/tests/model/dax_query_tests.rs` unless another file is given.

**What the engine accepts.** Does BIcraft accept the same formulas, the same arguments?

| Corpus | Holds | Read by |
|---|---|---|
| `crates/dax/tests/oracle/corpus.json`, `verdicts.json` | 1,166 formulas and queries, and whether the engine accepts and evaluates them ([below](#is-this-dax-valid)) | `agreement_with_engine`, `crates/dax/tests/oracle.rs` |
| `crates/dax/tests/oracle/signatures.json` | the argument counts of the 472 functions, and 3,807 calls with too few, too many or wrong arguments ([below](#signature-corpus)) | `crates/dax/tests/oracle/signatures.rs`; `a_call_has_a_value_where_the_engine_gave_one`, `crates/engine/src/preview_eval_catalog_tests.rs` |
| `crates/mlang/tests/oracle/m_signatures.json` | the signatures that Desktop's M engine reports ([below](#m-signatures)) | `crates/mlang/tests/oracle.rs` |

**What the engine answers.** Rows, blanks, column names and types ([how they are compared](#comparing-rows)).

| Corpus | Holds | Read by |
|---|---|---|
| `dax_queries/` | 79 queries over a small shop: totals, filters, keys without a match, targets by `TREATAS`, time functions, `DEFINE`, `ORDER BY`, `START AT`, rows of totals | `query_oracle_matches_the_engine` |
| `dax_coverage/` | 501 queries, function by function: values, blanks, errors and types (`fn-*`), calculation groups and format strings (`cg-*`) | `coverage_oracle_matches_the_engine` |
| `dax_leftovers/` | 1,080 queries: calendars, weeks, subtotals, `SUMMARIZE` with `ROLLUP`, `NONVISUAL`, `FORMAT` ([below](#leftovers-and-calendars)) | `leftovers_oracle_matches_the_engine` |
| `dax_rls/` | 510 queries read under roles ([below](#row-level-security)) | `rls_oracle_matches_the_engine` |
| `dax_related_active/` | 161 queries under the relationships that `USERELATIONSHIP` and `CROSSFILTER` change | `related_active_oracle_matches_the_engine` |
| `visual_calculations/` | 45 queries of visuals with visual calculations ([below](#visual-calculations)) | `visual_shape_queries_match_the_engine`; `calculations_match_the_engine`, `crates/engine/src/preview_viscalc_tests.rs` |
| `table_functions/` | 119 table expressions | `table_functions_match_the_engine`, `crates/engine/src/preview_eval_tests.rs` |
| `calc_tables/` | 66 calculated tables: the columns and rows stored in a file | `calculated_tables_match_the_engine`, `crates/engine/src/pbix_struct_tests.rs` |
| `documented/desktop.json` | 92 questions on filters, windows, blank members and roles, asked in [the Desktop session](desktop-session.md) | `what_desktop_answered_is_answered_so_in_every_way`, `crates/engine/src/preview_eval_batch_documented_tests.rs` |

**What others answer.** The engine was not asked. These show the faults that BIcraft's plan and the judge of its tests share, which [the random comparisons](engine.md#random-comparisons) cannot.

| Corpus | Judge | Read by |
|---|---|---|
| `dax_edges/` | a program that follows the public reference ([below](#every-function-at-its-edges)) | `crates/engine/src/preview_eval_edges_tests.rs` |
| `documented/questions.json` | the examples and rules of the public pages, worked out on our rows ([below](#the-public-pages-on-rows-of-our-own)) | `what_is_documented_is_answered_so_in_every_way`, `crates/engine/src/preview_eval_batch_documented_tests.rs` |
| `everyday/` | DuckDB, from SQL written from the words of the question ([below](#everyday-measures)) | `crates/engine/tests/model/everyday_tests.rs` |
| `businesses/` | DuckDB, from the raw files ([below](#twelve-businesses)) | `crates/engine/tests/model/businesses_tests.rs` |
| `judged/` | DuckDB and PostgreSQL, on random rows | `crates/engine/src/preview_eval_batch_judged_tests.rs` |
| `odd_calendars/` | a program for years of weeks, tables with holes and moments of a day ([rules](../formats/dax-functions.md#odd-calendars)) | `crates/engine/src/preview_eval_odd_calendars_tests.rs` |

Answers of Desktop on the order, case and equality of texts are in `desktop/` (`dax_text_*.json`): [text order](text-order.md).

One more test uses the engine's corpora together: `no_query_the_engine_answered_is_flagged` (`crates/engine/tests/model/dax_false_alarms_tests.rs`) validates what the engine answered in the
folders of that second table (`documented/` apart). The validator must have nothing to say, not even a warning.

A folder that has a `SOURCE.txt` says how its files were made. The version of Power BI Desktop is in the corpus itself (`engine`, or `engine_version`): it goes from 2.158.1304.0 to 2.161.851.0,
always in the locale 1033. An answer is worth what its version is worth: when Desktop answers otherwise later, record the case again and say so.

## Add an answer

First look for what settles the case. Often the engine is not needed:

| What settles it | Where the case goes |
|---|---|
| The public page of a function, for one value | `oracles/dax-edges/`, then `cases.json` |
| A public page, for tables, filters, relationships or dates | `documented/questions.json`; `says` names the page |
| SQL over the same rows | `oracles/everyday-measures/`, `oracles/businesses/`, `oracles/judge-outside/` |
| Only Microsoft's engine | the corpus of the same subject, recorded by a maintainer |

`oracles/` is the maintainers' and is not in the public repository. Without it, put the question and what you read in the pull request; `documented/questions.json` can be written by hand.

**A formula of the validity corpus**

1. Add it to `xtask/src/oracles/dax_corpus_data.rs`, at the end of its category: ids are numbered in order.
2. `cargo xtask dax-corpus` writes `corpus.json`. A test of `xtask` and `cargo xtask dax-corpus --check` fail when the two differ.
3. A maintainer records its verdict in `verdicts.json`. Until then `agreement_with_engine` fails and names the entry.

**A query of a rows corpus.** Write the query in the folder's `queries.json` where it has one. The maintainers run it on the engine and write `expected.json`, which holds the query beside the
answer; the tests read `expected.json` alone. The model of the folder is opened in Desktop, and `oracles/interaction-oracle/replay.ps1 -Queries` asks a list of queries. That script marks a
refusal without its message.

**A signature.** `BICRAFT_SIGNATURE_PROBES=<file>` on the `signatures` tests writes the probes that the catalogue gives today, for a new recording. The recorded list stays the reference until then.

**After a change of a model**, every query of its folder is recorded again: an answer is only true with its rows.

## Is this DAX valid?

`crates/dax/tests/oracle.rs` places each entry in a model as the engine had it, and asks BIcraft's validator.

| Role of the entry | Object it becomes | BIcraft's call |
|---|---|---|
| `measure` | the measure `Probe` of `table` | `validate_as(…, ExprKind::Measure)` |
| `column` | the calculated column `Probe` of `table` | `validate_as(…, ExprKind::CalculatedColumn)` |
| `table` | the calculated table `Probe Table` | `validate_as(…, ExprKind::CalculatedTable)` |
| `rls` | the row filter of `table` in `Probe Role` | `validate_as(…, ExprKind::RowFilter)` |
| `query` | none: the query runs as it is | `validate_query` |

`with` adds helper objects, as the second measure of a circular pair. Circular references belong to a model, so the test also runs `deps::cycle_diagnostics` on it.

### Test model

`crates/dax/tests/oracle/model.bim` is a small star made of DAX calculated tables only, so it needs no source:

| Table | Columns | Measures |
|---|---|---|
| `Customer` | CustomerKey (int64), Name, City, Segment (string), IsActive (boolean), BirthDate (dateTime) | Customer Count |
| `Product` | ProductKey (int64), Product, Category (string), ListPrice (decimal), Weight (double) | |
| `Date` | Date (dateTime, the key), Year, Month (int64), Month Name, Quarter (string) | |
| `Sales` | SalesKey, CustomerKey, ProductKey, Quantity (int64), OrderDate (dateTime), UnitPrice (decimal), Discount (double), Channel (string), IsReturn (boolean); calculated: Line Amount | Total Sales, Order Count, Total Quantity, Average Price, Sales LY |
| `Top Products` | ProductKey, Product, ListPrice, taken from `Product` | |
| `LocalDateTable_0001` | what Desktop makes for a date column: Date, Year, MonthNo, Month, QuarterNo, Quarter, Day; hidden | |

`Sales` leads to `Customer`, `Product`, `Date` and `LocalDateTable_0001`. `Sales[OrderDate]` has a variation, so `'Sales'[OrderDate].[Year]` resolves; `Customer[BirthDate]` has none.
Because the model has calculated tables only, `CALENDARAUTO` fails on it: it looks at the date columns of data tables.

### Verdict semantics

- `valid`: the engine accepted the **definition**, which is what Desktop shows when the object is made and what a static validator can be held to. A calculated column or table that is accepted and
  fails while computing is valid.
- `evaluates`: what happened when it ran, where that was seen: the measure in the grand total, the row filter applied by a query, the column or table computed. `false` is an error at run time.
- `class` and `eval_class`: our category of the engine's message, as `syntax`, `arity`, `unknown-column`, `row-context`, `calculate-filter`, `table-as-scalar`, `circular-dependency`, `conversion`
  or `argument`.

The main figure compares `valid` with `valid`. A **false accept** lets a faulty formula through. A **false reject** refuses a good one, which is worse: it blocks an edit.

`agreement_with_engine` fails when:

- an entry has no verdict;
- fewer than 99 % of the entries agree (`AGREEMENT_FLOOR`). Raise it as the validator improves;
- there is one false reject (`MAX_FALSE_REJECTS` is 0);
- a warning `runtime-*` fires on an entry that evaluates.

`cargo test -p bicraft-dax --test oracle -- --nocapture` prints the figures by role, category and class, and every disagreement. `BICRAFT_ORACLE_REPORT=<file>` writes the disagreements as a Markdown
table.

### Errors at run time

A measure is checked loosely when it is defined: `"a" + 1` or `VALUES(T[C])` as a measure is accepted, then fails. BIcraft says so with a warning, and the formula stays valid:

| Code | When |
|---|---|
| `runtime-incompatible-comparison` | text compared with a number or a date, a boolean with a number, in a measure or a row filter. `IN`, `SWITCH` and `CONTAINS` compare too. `BLANK()` compares with anything |
| `runtime-conversion` | a text that is no number, date or boolean where one is needed: `YEAR("")`, `IF("yes", …)`; `GENERATESERIES` over text |
| `runtime-multiple-values` | a table of several rows used as one value: a constructor, a column's `VALUES`, `DISTINCT` or `ALL`, or one of these as a value of `SUMMARIZECOLUMNS` |
| `runtime-misplaced-filter-modifier` | a filter modifier that the definition accepts and evaluation refuses: `COUNTROWS(REMOVEFILTERS(T))` |
| `runtime-invalid-argument` | `MOD` by 0, `SQRT` of a negative, a negative length in `LEFT` |
| `runtime-aggregation-type` | `SUM` or `AVERAGE` (and `X`) over text or booleans |
| `runtime-dates-type` | a time function over a column that is not of dates, or over a table constructor |
| `runtime-non-boolean-filter` | a row filter that gives a number or a text |

In a calculated column or table the comparison is an error (`incompatible-comparison`), for the engine fixes types when it defines them. In an `EVALUATE`, a comparison or a misplaced modifier is an
error too. These run and are not flagged: `"1" + 1`, `"2024-01-01" + 1`, `TRUE() + 1`, `1 / 0`, `IF("TRUE", …)`, `MAX` of a text column, `SUM` of a date column.

### Rules that the engine showed

They are in no public page, or only in part. Each is in the code named, and has entries in the corpus. Reserved words are in [dax-functions.md](../formats/dax-functions.md#reserved-words).

| Subject | Rule | Code (`crates/dax/src/`) |
|---|---|---|
| `CALCULATE` conditions | a measure in a condition is refused, an aggregation as `AVERAGE(T[C])` is not. A condition without a column (`TRUE()`, `1`) and one over columns of two tables are refused | `typecheck.rs` |
| `RELATED` | many to one, from the current row only. From the one side it fails | `typecheck.rs` |
| Variables | a variable wins over a table of its name, **even quoted**, once it is defined: after `VAR Product = 3`, `COUNTROWS('Product')` counts a number. A column's qualifier is always the table: `SUM('Product'[ListPrice])` works | `typecheck.rs` |
| `GROUPBY` | exactly one aggregation over `CURRENTGROUP()`, with nothing around it, no measure and no `CALCULATE` inside. `CONCATENATEX`, `MEDIANX`, `PERCENTILEX.*`, `RANKX` and `COUNTROWS` are refused there | `typecheck_rules.rs` |
| Window functions | the relation is a table, never a column. `ORDERBY` sees the rows of the relation, not of the tables it leads to. `PARTITIONBY` and `MATCHBY` name columns of the relation | `typecheck_rules.rs` |
| `dates` arguments | a column, or a table of one column that comes from a model column. A table of several columns, `CALENDAR(…)`, `GENERATESERIES(…)` and a scalar are refused | `typecheck_rules.rs` |
| `WEEK` | `DATEADD`, `PARALLELPERIOD` and `DATESINPERIOD` take it with a calendar only; `DATEDIFF` always | `typecheck_rules.rs` |
| Natural joins | the common columns come from the same model column, or one table leads to the other. Equal names are not enough | `typecheck_rules.rs` |
| Calculated tables | two columns of one name are refused (`CROSSJOIN(Sales, Product)`), where a measure may do the same | `typecheck_rules.rs` |
| Order of arguments | `SUMMARIZE` and `GROUPBY`: columns, then names and expressions. `SUMMARIZECOLUMNS`: columns, filter tables, then names and expressions, which have no row context | `typecheck_rules.rs` |
| Circular definitions in a query | they count only when an `EVALUATE` reaches them | `query.rs` |

**Filter modifiers** (`typecheck_modifiers.rs`; `placement` decides by modifier, place and kind of object):

| Modifier | Accepted | Refused |
|---|---|---|
| `USERELATIONSHIP`, `CROSSFILTER` | as a direct filter of `CALCULATE`, `CALCULATETABLE` or a function with such a filter (`TOTALYTD`) | everywhere else, `KEEPFILTERS` and variables included |
| `REMOVEFILTERS`, `ALLCROSSFILTERED`, `ALL()`, `ALLSELECTED()` | as filters of `CALCULATE`, `TOTALYTD` and `SUMMARIZECOLUMNS`, `KEEPFILTERS` around them or not | elsewhere in calculated columns, calculated tables and row filters. In a measure it depends on the place: some are refused, some fail only when they run |
| `KEEPFILTERS` | as those filters, and as the table that `SUMX`, `FILTER`, `ADDCOLUMNS`, `SELECTCOLUMNS`, `TOPN`, `RANKX` or `CONCATENATEX` goes through | in `COUNTROWS`, `ISEMPTY`, a variable, as the table of `CALCULATETABLE`, as the whole expression |
| `NONVISUAL` | as a filter of `SUMMARIZECOLUMNS` on its group-by columns (`nonvisual-not-group-by`), which are those written bare: a column inside `ROLLUPADDISSUBTOTAL` does not count | in calculated columns and tables, in `COUNTROWS` and `ISEMPTY`. In a `CALCULATE` of a measure it fails when it runs |

**A column's values as a value of `SUMMARIZECOLUMNS`** (`"x", VALUES(T[C])`) work when a group sees one value: the column is a group-by column, a group-by column is the key of its table, or a filter
argument narrows its table. Otherwise they fail when they run (`runtime-multiple-values`).

### Known disagreements

One entry of the corpus is accepted by BIcraft and refused by the engine, on purpose: `sections-2-061`, `EVALUATE SUMMARIZECOLUMNS(Sales[Channel], "x", VALUES(Sales[Quantity]))`. It fails because of
the rows. BIcraft warns; an error would refuse good queries that group by a unique column not marked as a key.

Also left as they are, a rule being able to refuse good DAX:

- An error at run time is not told through a variable of tables: `sections-2-060`, where the same `VALUES` is in a `VAR`.
- `runtime-multiple-values` fires for nothing on a column that is unique and not marked as a key. Mark the key (`isKey`), or write `SELECTEDVALUE`.
- `VAR r = ALLSELECTED(…)` as the relation of a window function: columns are not followed through variables.
- `[Name]` without its table as a group-by column of `SUMMARIZECOLUMNS`: the engine wants the table.

## Signature corpus

Which arguments does each function take? The probes come from BIcraft's own catalogue (`probes()` in `signatures.rs`):

| Probe | Call |
|---|---|
| `F/none`, `F/many` | without an argument, and with 40: they give the least and the most the engine takes |
| `F/min`, `F/max`, `F/below`, `F/above` | the shortest and the longest good call, one argument fewer, one more |
| `F/reset` | the `reset` of a window function |
| `F/<i>-<kind>` | the longest call, with argument `i` of another kind: a number for a column, a table for a scalar |

A call stands where the function may: `INFO.*` in an `EVALUATE`, a modifier in `CALCULATE(1, …)`, `ORDERBY` in an `INDEX`, `ROLLUP` in a `SUMMARIZE`, a table in `COUNTROWS`.

| Test | Holds |
|---|---|
| `catalogue_arity_matches_the_engine` | the counts of every function, but for the five of `ARITY_DEVIATIONS` (`TRUE`, `FALSE`, `NOT`, `USERNAME`, `RANK`) |
| `binder_matches_the_engine_on_signature_probes` | every probe, but for the entries of `PROBE_DEVIATIONS`: `INFO.*` rowsets that the edition of the probed engine lacks ([G19](../gaps.md)), restriction names that the catalogue does not hold, and `USERNAME` with arguments |
| `a_call_has_a_value_where_the_engine_gave_one` | the evaluator gives a value, or an error, where the engine did, but for the calls of `APART`. The corpus holds no value: it says what a function takes, not what it gives |

Each list has a reason beside each entry, and an entry that agrees again fails the test. To see the figures: `cargo test -p bicraft-dax --test oracle -- --nocapture signatures`.

## Comparing rows

`compare` in `dax_query_tests.rs`, for the corpora of `dax.evaluate`:

- as many results, the same column names in the same order, as many rows;
- rows in order when the query has `ORDER BY` (`ordered`), else in any order;
- numbers within 1e-9 of the larger, texts, booleans and dates (ISO text) equal;
- the types of the columns: `int64`, `double`, `decimal`, `dateTime`, `string`, `boolean`. The engine's client gives none for a column of mixed types: it is then not compared;
- where the engine has an error, BIcraft has one. Its words are its own.

A refusal by BIcraft and a different value both fail the test. The lists `KNOWN` and `REFUSED` in the tests are for differences that wait, with their reason; **they are all empty**.

Three habits of the tests to know:

- `dax_queries` and `dax_coverage` are saved as a PBIX and opened again, so the store of the file answers; the other models are opened as they are.
- The clock is given (`as_of`, `utc_offset_minutes`) or checked by a relation: `INT(NOW()) = TODAY()`. What depends on the machine or on chance (`USERNAME`, `RAND`) is not in a corpus.
- The questions of `documented/` are asked of the plan by blocks and of [the judge of the tests](engine.md#the-judge-of-the-tests). A question marked `only_by_blocks` is asked of the first alone.

### Values that the engine showed

Rules of `dax_coverage` and `dax_queries` that the public pages leave open. The code says them again where they are used (`preview_eval_math.rs`, `preview_eval_calc.rs`).

| Subject | Rule |
|---|---|
| A blank in a function of a number | the result for 0, or a blank when that is 0: `SIN(BLANK())` is blank, `COS(BLANK())` is 1 |
| No finite result | an error: `LN(0)`, `EXP(1000)`, `ASIN(2)`. `LN(BLANK())` is minus infinity |
| A whole number is expected | rounded, a half away from zero: `COMBIN(8.6, 3.6)` is 126. `FACT` cuts instead |
| `DATE` | the years 0 to 49 are 2000 to 2049, 50 to 99 are 1950 to 1999, a negative one counts back from 1900. Months and days carry over; a day of exactly 0 is an error |
| Text as a number | dates and times are read too, in the model's culture: `"14:30" + 0` |
| A value as text | `3/5/2024 2:30:00 PM`, `TRUE`, `1E+20`: 15 digits, in the model's culture |
| Types | a date plus a number, or minus anything, is a date; a number minus a date is a number. `CEILING`, `FLOOR` and `MROUND` take the type of the multiple |
| `IGNORE` | the expression does not count in the test of rows without a value |
| `DEFINE TABLE` | a new table: its columns are no longer those of the model. A `DEFINE VAR` table keeps them |
| `DEFINE MEASURE` with the name of a model measure | the query reads its own; the measures of the model read the model's |
| `ALL(table)` as the relation of a window | the blank row counts, first in ascending order |

What `ALLSELECTED` goes back to is in [dax-functions.md](../formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29), and so are [the relationships that a `CALCULATE`
changes](../formats/dax-functions.md#related-relatedtable-and-the-relationships-a-calculate-changes-g204).

### Calculation groups and format strings

- An item applies to a **reference to a measure**, when a filter on the item column itself leaves one item. A filter on the ordinal column, several items or none apply nothing.
- The highest precedence goes first. A group that was applied is spent: the measures inside are not changed again, until a filter on its table is set or removed.
- `SELECTEDMEASURE()` outside an item is an error.
- `[_<measure> FormatString]`, which the queries of visuals read, and `SELECTEDMEASUREFORMATSTRING()` give the format of the first item applied, else the measure's dynamic format, else its static one.

Selection expressions, and `SELECTEDMEASURE()` over the rows of an iterator, follow the public page and were not asked of the engine ([G592](../gaps.md)).

## Leftovers and calendars

`dax_leftovers/` has four models, named by `model` in each entry: `cal` (`calendar.bim`: Gregorian, fiscal and incomplete calendars), `week` (`weekly.bim`), `win`
(`tests/window_functions/model.bim`) and `bidi` (the same, one relationship filtering both ways). The first letters of an id say the subject:

| Ids | Subject |
|---|---|
| `cal-`, `cpx-`, `dip-`, `ymq-`, `greg-`, `week-` | time functions over calendars, balances of weeks |
| `sc-`, `bidi-`, `uni-`, `nlf-` | the groups that `SUMMARIZECOLUMNS` lists under filters and relationships |
| `ami-`, `rus-`, `rusf-`, `rgo-`, `scr-`, `iss-`, `iss2-` | `ADDMISSINGITEMS`, `ROLLUPADDISSUBTOTAL`, `ROLLUPGROUP`, `ISSUBTOTAL` |
| `cnt-`, `rlc-`, `rqo-`, `sxt-` | `SUMMARIZE` with `ROLLUP`: counting its rows, `TOPN` over them, the type of `SUMX` |
| `nv-`, `nvv-`, `tns-`, `smp-`, `win-`, `fmt-`, `fmd-` | `NONVISUAL`, `TOPNSKIP`, `SAMPLE`, window functions, `FORMAT` |

The rules are in [dax-functions.md](../formats/dax-functions.md#calendar-based-time-intelligence).

## Row-level security

Each entry of `dax_rls/expected.json` has a `model` and the `roles` the engine was connected with; the test takes the same roles with `view.interact` `view_as`. There are three models because the engine
refuses some combinations in one: `rls.bim`, `rls_i2.bim` (two one-to-one tables) and `rls_sr.bim` (a dimension narrowed by its facts). The roles filter a dimension or the facts, keep or drop
blanks, read another table, or have the permission `none`.

- `rls_several_roles_keep_a_blank_row_only_for_a_blank_key` holds answers for roles taken together.
- `rls_on_the_one_side_of_a_both_direction_security_filter_is_refused`: the engine refuses a model where a role filters the one side of a relationship whose security goes both ways.

How roles are applied: [interface](interface.md#view-as) and [engine](engine.md#roles).

## Visual calculations

`visual_calculations/expected.json` holds each visual as the query Desktop sends (`TABLE … WITH VISUAL SHAPE`) with the engine's rows, or `error`. The models are `shop.bim`, `trend.bim` and
`resets.bim`; the visuals are tables, matrices, and column and line charts with a legend or small multiples.

- `visual_shape_queries_match_the_engine` runs the queries: every row, totals included, agrees.
- `calculations_match_the_engine` builds the visuals with `visual.calculation.add` and compares each cell they show. The rows that the engine returns and the visual does not show are counted. A
  refused calculation has a `reason` and no value.
- `calculations_match_what_desktop_shows` compares with what Desktop's page showed (`desktop_shown.json`, 2.160.1233.0).

The rules are in [visual-calculations.md](../formats/visual-calculations.md).

## Every function at its edges

Each function is called with what a formula seldom gives it: blanks, empty texts, 0, very large and very small numbers, dates before 1900, ties, no row. The values are worked out from the public page
of the function by `python oracles/dax-edges/make.py`. Where the page is silent on a blank, the answers of `dax_coverage` are followed.

What neither settles is **open**: the case holds the reason, and the answer only has to be the same on every path. The open ones are listed in
[dax-functions.md](../formats/dax-functions.md#every-function-at-its-edges).

- A call is asked with its arguments written in it, then with its arguments in columns: row by row, as a measure by category, in an iterator, in a filter, and in the total.
- A measure is asked over groups that are empty, of one row, blank, zero, tied, negative, very large and very small, and in their total.
- `BICRAFT_EDGES=<function>` asks one function. `BICRAFT_EDGES=all` prints what is given where the reference is silent.
- Not in it: `INFO.*`, what BIcraft refuses, what reads the clock or the reader, calendars and weeks (`odd_calendars/`), visual calculations and calculation groups.

The format of `cases.json` is in its `SOURCE.txt`.

## The public pages on rows of our own

`documented/` asks, in our words and on small models of ours, what the public pages say of tables, filters, relationships and dates. Each question of `questions.json` has `says`: the page, the stored
verdict or the gap that settles it. Rows are worked out apart from BIcraft; `error` is a part of BIcraft's own message. `BICRAFT_DOCUMENTED=<id>` asks one. `desktop.json` has the same form, and holds
what Desktop answered; `role` names the role it was read as.

## Everyday measures

230 questions that analysts ask every day, each written twice: in DAX, and in SQL from the words of the question. DuckDB answers the SQL. The models are a shop, hospital stays and machine sensors, with
what breaks measures: incomplete years, a 29 February, keys the tables do not list, blanks, alarms across midnight.

The test asks each question as a visual does (`SUMMARIZECOLUMNS` with subtotals), then row by row over the members, where blanks show. `BICRAFT_EVERYDAY=<id>` asks one.
`python oracles/everyday-measures/make.py` makes the files.

**Traps of the DAX itself.** When an answer differs here, look at these first: the question's DAX often does not ask what its words say.

- `VALUES(Customer[CustomerKey])` has the blank row when a sale names an unknown customer; `DISTINCT` has not. A date table has it too, when an inactive relationship leaves rows without a day.
- A blank comes before every day and is less than every positive number: guard with `NOT ISBLANK(…)` or `HASONEVALUE`.
- An average over `DATESINPERIOD(…)` as its table keeps the page's filter on the month. Put the period in a `CALCULATE` around the average.
- Over a marked date table, a condition on `'Date'[Date]` in `CALCULATE` replaces every filter of that table. `KEEPFILTERS`, or `FILTER(VALUES('Date'[Date]), …)`, keeps them.
- `TOPN(1, …)` over members that are all blank returns them all.
- Money divided by a whole number is money, with four decimals ([currency arithmetic](../formats/dax-functions.md#currency-arithmetic)).

SQL and DAX agree here on what a question means. None of these was opened in Power BI Desktop.

## Twelve businesses

An engine can be right on the data it was written with only. Twelve businesses that look nothing alike are drawn from fixed seeds, dirty as real files are, each with fifteen measures of its trade.
DuckDB works each out from the raw files, cleaning included.

| Business | What makes it hard |
|---|---|
| `stays` | hospital stays sent again when corrected, patients still there |
| `payroll` | posts held from one date to another, pay for an earlier month |
| `meters` | readings every ten minutes: missing, sent twice, -1 for no answer |
| `ledger` | five currencies, a rate missing, entries after the calendar |
| `parts` | a parts list of six levels, one parent unknown |
| `calls` | shifts across midnight, a day that begins at six |
| `subscriptions` | customers who leave and come back, ends before the start |
| `lots` | expiry dates, codes with zeros in front, stock below zero |
| `marks` | decimal commas, "ABS" for a mark, tests out of 10, 20 or 100 |
| `claims` | payments by year of accident and of development, recoveries |
| `sessions` | campaign tags in addresses, robots, visits across midnight |
| `building` | progress written "45%", going down or past 100 % |

The test loads the files through their Power Query, saves a PBIX, opens it, and asks each question as a visual of a page, as a query with subtotals, and row by row. The repository holds the small size,
about 600 rows a business. `python oracles/businesses/make.py [--rows N] [--out FOLDER] [NAME...]` makes another.

| Variable | Effect |
|---|---|
| `BICRAFT_BUSINESSES=FOLDER` | reads that size, prints the times, and keeps the PBIX beside the files for the next run |
| `BICRAFT_BUSINESSES_ONLY=ID,…` | asks these questions alone |
| `BICRAFT_BUSINESSES_ALONE=0` | leaves out *row by row* |

What large sizes still show: [G642 and G643](../gaps.md).

## M signatures

The M half of the signature corpus. M describes its own library, so Desktop was used as a black box: BIcraft wrote a PBIX whose queries, our own M, read the type of each function of `#shared` with
`Type.FunctionParameters`, `Type.FunctionRequiredParameters` and `Type.FunctionReturn`. Desktop 2.159.1231.0 refreshed and saved it, and BIcraft read the tables back. No text of the documentation was read.

| Key of `m_signatures.json` | Holds |
|---|---|
| `functions` | 416 functions of BIcraft's catalogue at that time: `min` and `max` arguments, `names`, `params` and `returns` types |
| `library_only` | 532 functions that Desktop had and BIcraft had not, with their counts |
| `shared` | how many functions and other values `#shared` listed |

A type is a code: the primitive kind, with `?` when it may be null. `any?` is M's `any`, `any` is `anynonnull`. Facets are not kept: `Int64.Type` is `number`.

`the_catalogue_matches_desktops_engine` fails when:

- a recorded function has another count, name or type than Desktop's, and is not in `DEVIATIONS` (empty today);
- a function added later has other counts than `library_only` gives. Its names and types come from the public page and are not checked;
- a function of the catalogue was never listed by Desktop.

So a new M function goes in the catalogue (`crates/mlang`) with the counts of `library_only`. What is left of that list, and why: [G108](../gaps.md). The functions and their rules are in
[data-sources.md](../formats/data-sources.md).
