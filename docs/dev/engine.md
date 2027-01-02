# How a question is answered

A question is a DAX query, a visual, a calculated table or column, or a role's filter. BIcraft translates it once into a **plan**: a small tree of operators. Each operator runs once for all the
rows and cells that ask, over whole columns, by blocks. The columns are read through the [**column store**](column-store.md), which adds up, groups and filters over the codes of the values.

- *The plan* (or "the plan by blocks") is `crates/engine/src/preview_eval_batch.rs` and the `preview_eval_batch_*.rs` beside it.
- *The store* is `preview_eval_storage.rs` over the kernels of `crates/scan` ([column-store.md](column-store.md)). What it keeps, and its limits: [kept-results.md](kept-results.md).
- *The judge* is a second evaluator, one row and one cell at a time, that is compiled for the tests alone ([the judge of the tests](#the-judge-of-the-tests)).

A file named here without a folder is in `crates/engine/src/`. A test named `x_tests` is in the file that ends so.

## From DAX text to rows

| Step | What happens | Where |
|---|---|---|
| 1 | The text is cut into words, parsed, and checked against the model | `crates/dax` (`validate_query_parsed`) |
| 2 | The query's own measures are added to a copy of the model; calls of user-defined functions are written out in place | `dax_query.rs` (`query_model`, `expand_query`) |
| 3 | User-defined aggregation tables answer, when they can answer all of it | `preview_user_aggs.rs` |
| 4 | The query's own tables and columns are made, each by a plan of its own; the rest is translated into one plan | `Engine::planned`, `Engine::answered`, `Planner` |
| 5 | What the plan is sure to refuse is told before any data is read | `preview_eval_batch_early.rs` |
| 6 | The operators run, and ask the store | `Run`, then `preview_eval_storage.rs` |
| 7 | The rows are ordered, cut to `max_rows` and written out | `dax_query.rs` |

A visual takes a shorter way: its fields are known, so `preview_eval.rs` (`evaluate`) lists the combinations of its groups and asks the plan for all its values in them at once. What it asks: [what a visual asks](visual-queries.md).

### Reading and checking the text

`crates/dax` reads: `lexer.rs`, `parser.rs`, `binder.rs` (names against the model), then `typecheck.rs` with the typed list of functions in `catalog/`. `query.rs` does it for a whole query. Every
stage gives diagnostics, so one call tells all the faults. A query with an error is refused with them, starting with "the query is not valid", and nothing is evaluated.

A session keeps the texts it has checked (`preview_plans.rs`), against one state of the model. It keeps neither answers nor data, and nothing at all when a server's roles decide which names the
caller may know.

### Who asks the engine

Whatever evaluates DAX in the product asks the plan. The entries are few:

| Who | Entry |
|---|---|
| A query (`dax.evaluate`, and through it the CLI, MCP, tests of measures, exports of an answer) | `Engine::by_blocks` |
| A calculated table | `table_by_plan` |
| A calculated column, the rows of the Data view, a role's filter | `rows_by_plan`, `column_by_plan`, `blank_row_by_plan` |
| The values, cards and totals of a visual; its filters by a measure and its first N; its format strings | `cells_by_plan`, `held_by_plan` |
| The levels of a matrix, asked with its cells | `levels_by_plan` (`preview_eval_level_values.rs`) |

All but the first are in `preview_eval_batch_callers.rs`. Each gives the answer or the error: nothing else evaluates DAX in the programs.
(`column_by_plan` returns `None` when the values are to be asked row by row, with `rows_by_plan`.)

Two things stand beside the plan. A visual made of columns alone holds no DAX: `row_by_row` in `preview.rs` lists its values. A visual over a DirectQuery source is first offered to
`preview_dq_agg.rs`, which asks the source for groups instead of rows; the plan evaluates what is left. A DirectQuery table that no cell and no filter needs must not be read. Tests:
`whatever_a_visual_shows_is_what_the_judge_gives`, `whatever_the_product_evaluates_answers_as_the_judge` (`preview_large_tests.rs`), and `preview_eval_dq_same_tests.rs`,
`preview_eval_dq_asked_tests.rs` for DirectQuery.

### Planning, then running

`Planner` (`preview_eval_batch_plan.rs`) reads the parsed tree once, resolves names, and writes scalars (`X`) and tables (`T`). A measure is written where it is referred to; in deep chains, or in
a model with calculation groups, it is written once and referred to. `Run` (`preview_eval_batch_run.rs`) then walks that tree: `Run::scalar` gives a column with a value for each row that asks,
`Run::table` a table for each. Before a costly part runs, `Needs` says what it depends on, and `Run::narrowed` keeps one row for each different set of those things. So a measure asked in a
million rows that differ in twelve months is computed twelve times.

What a change must respect:

- **No wording is recognised.** A rule is chosen from what an operator is given: its inputs, their sizes, the relationships. Two ways to write one question must reach the same operator.
- **A plan answers whole.** It gives the answer or the question's error, never a part.
- **Two ways out of an operator.** `refuse` (`Stop::Refused`) gives up one way so that another is tried; if none is left its reason becomes the error. `Stop::Failed` is an error the user must see.

### The judge of the tests

There is one evaluator in the programs, and no way back from it: what the plan has no operator for, for all rows at once, is asked [one row at a time](#one-row-at-a-time) by the same plan; what
nothing evaluates is an error. `BICRAFT_TIMINGS` prints "by blocks: not answered", with the reason, when a question ends in a refusal.

The tests of `bicraft-engine` have a second one, the judge, which shares none of the ways of the plan. It goes one row and one cell at a time and keeps nothing from one to the next.

- **Where.** `preview_eval_judge.rs` holds what is asked of it, `preview_eval_judge_rows.rs` the expressions, and the other `preview_eval_*_judge.rs` the functions, each beside the module whose
  parts it calls. All of it is under `#[cfg(test)]`. It reads what the plan reads too: the columns, the filter contexts, the functions of values and the types of expressions.
- **How a test asks it.** `evaluate(session, query, false)`, or `crate::preview::asked_of(false, || …)` around anything a session does: a query, a visual, an export. A whole process of tests answers
  by it with `BICRAFT_JUDGE=1`, as [the pages drawn twice](checks.md#every-page-by-the-judge-too) do.

What the evaluator that left the product did, and why each of its tests stays or went: [history](../history/evaluator-tests.md).

## The building blocks

### Frames

A `Frame` is a set of rows evaluated at once: the cells of a visual, the members of an iterator, the rows of a table. It has

- the **frame it comes from**, reached by one column of row numbers. That is how an inner row reads an outer one (`EARLIER`, variables);
- a **filter context** (`Ctx`), made of what is the same for all its rows (`FCtx`) and of what differs by row:

| Part | What it says |
|---|---|
| `By` | a column of codes: this row sees one value of the column |
| `Among` | a list for each row: it sees several values |
| `When` | a comparison of a column with a value of the row |
| `Rowed` | rows of a table without a key, held as they are |

A context transition adds columns of codes. `CALCULATE` changes the common part, or takes parts away: `ALL`, `REMOVEFILTERS` and `ALLEXCEPT` drop the columns they name, `KEEPFILTERS` drops none.
A filter argument that reads no row is made once.

Measures nest thousands deep, so frames do too. They are let go of one after the other, not by calls (`Drop for Frame`), and a recursive walk takes more stack through `roomy_in`
(`preview_eval_stack.rs`). Keep both in new code. Tests: `deep_tests` in `preview_eval_batch_run.rs`.

### Operators

| Operator | What it does | DAX that becomes it |
|---|---|---|
| read | rows of a table under the common filters, as row numbers | a table's name, `VALUES`, `ALL` |
| compute | a function of columns, once for each different value where there are few, else by row | scalar functions, `IF`, `SWITCH`, `&&` |
| look up | a column through many-to-one relationships, as a table from code to code | `RELATED`, a column of another table |
| group | an aggregation by columns of codes, one scan | `SUM` in a cell, `SUMMARIZE`, `GROUPBY` |
| narrow | one row for each different thing an expression depends on | any iterator or measure inside a cell |
| join | rows of a frame with rows of a table | a filter that no other way takes |
| order | places, first rows, runs of rows | `RANKX`, `TOPN`, windows, medians |
| choose | rows kept by a truth | `FILTER`, a visual's blank rows |

Tables are made in `preview_eval_batch_tables.rs`, aggregations in `_group.rs`, sets (`UNION`, `INTERSECT`, `EXCEPT`) and values read in their order (`CONCATENATEX`) in `_sets.rs`. (A name that
begins with `_` stands for `preview_eval_batch_` and the rest.) Rows in more cells than a sixteenth of them are dealt out by their cell first, so that each thread adds up some of the cells for itself (`_dealt.rs`).

A join is the last resort. It first says how many rows it will make: past `MOST_AT_ONCE` (16 million) its cells are taken in parts, and past `MAX_PAIRS` (134 million) for one cell the question is
refused. Where an expression is blank for a member without a row of the facts, only the pairs that rows hold are listed (`_met.rs`).

### Columns and exact sums

A `Column` (`_cols.rs`) holds its values as codes of a dictionary while it can, else as an array of one type, else as a list. Code 0 is the blank, and the row without a match, as in the store.

Sums are exact: `RealSum` for decimal numbers, 128-bit integers for amounts, integers for whole numbers past 2^53 (`crates/scan/src/exact.rs`). They do not depend on the order of the rows nor on
the number of threads, so **a sum is the same to the last bit on one thread or on twenty**. A new way of adding up must use them, or be used only where its sums are exact however they are added.

Arithmetic, comparisons and branches between decimal numbers run over arrays of doubles (`_numbers.rs`). A block that holds anything else (an error, a whole number a double does not hold) is
computed the general way, so the answer never tells which ran.

### Types

The type of an expression is told when it is translated, not from the values met. It decides whether a sum is whole, whether an average is rounded as an amount, and what `IF` gives when one side
is an amount and the other a number: every result takes the one type of the expression (`given_type`, `Planner::of_one_type`; in the store's own programs, `Op::As`). The rules are in [one type
for an expression](../formats/dax-functions.md#one-type-for-an-expression). Where calculation items could change the type of a measure, it is told while running, for the item each row is under
(`X::Under`). Tests: `preview_eval_batch_types_tests.rs`, which asks no other evaluator, for they do not have this rule.

### Errors

An error is a value of its row: `Errors` (`_errors.rs`) sits beside the column. It goes away when nobody reads that row: a branch not taken, `IFERROR`, `COALESCE`. It becomes the question's error
when it reaches the answer.

- A function reads its arguments in DAX's order, and none that DAX would not read.
- The error of a table is the error of each row that reads the table.
- Of several errors the first is told, in the order in which rows are read (`_order.rs`). That order is made only when it is asked.
- A way that makes only some of the cells must be sure that no other cell is an error (`Engine::errs_nowhere`); otherwise the error of a cell that is not made would stay unsaid.
- What the engine does not do is said in the user's words (`undone`). It is never a blank or a guess.

Tests: `an_error_is_told_where_it_is_read_and_nowhere_else`, `an_error_past_the_first_groups_is_told`.

## Filters

### A filter stays a condition

No pair of a row and a cell is written as long as a filter can be kept as what it says. The ways, from the cheapest:

1. A condition that no cell changes is a filter of the store. On one column it is judged once for each value (`kept_by_codes`, `_kept.rs`).
2. A comparison with a value of the cell, `x > w`, is a **run of places** in the order of the column: one scan by that column answers every cell, each adding the groups between two places
   (`_places.rs`).
3. Where there are more values than rows to group by, one pass deals each row to the cells whose limits take it (`_stream.rs`). Many limits are cut into stretches, so that a running total costs a
   row one addition.
4. A few different limits are each a filter of a scan of their own (`FEW_VALUES`, `_bridge.rs`).
5. A filter of rows of the facts that differs by cell is joined with them once (`_across.rs`), one number for each combination of codes.
6. Only then, a join.

Two rules spare whole scans: a condition on a column of which a cell has one value is settled by that value, and filters that do not reach the table read do not part the cells. Tests: `preview_eval_batch_conditions_tests.rs`; `conditions_of_cells_make_no_pairs` holds the point of it.

### Rows as filters

A row of a table, in a context transition, or the rows of a table given to `CALCULATE`, filter the table and each table they lead to, by the key of each (`_rows.rs`). The filter remembers which
rows it is made of. So where their own table is read, the filters on the others are left out, and when `ALL` takes the key away, the other columns of the row become filters of their own. A table
without a key has its rows held as they are.

`CALCULATE(m, FILTER(Sales, …))` lists no row when `m` reads `Sales` alone: the rows are conditions of the scan (`_filters.rs`).

- A condition is judged against the context around `CALCULATE`, never among the rows another filter keeps.
- A filter on several columns that loses one becomes the filter on those left, made for all the cells at once (`Part`).
- A blank row of a table, and rows without a match, follow the relationships in use where the filter is applied.

Tests: `rows_kept_by_conditions_are_filters_of_the_store`, `preview_eval_batch_columns_tests.rs`.

### Lists of values

When each cell sees several values of a column (the days of a period, the members a condition keeps, a table given to `CALCULATE`), the filter is a list (`_lists.rs`). Each different list is held
once, as runs of places in the order of the column; a row has the number of its list. No function is looked for by name: the argument is evaluated as a table and its rows become lists.

An aggregation under lists is one scan by the listed column, then the groups of each list are added (`_lists_store.rs`): by the difference of two running totals, by carrying the total from one
list to the next that begins alike, or one after the other. Values that no list tells apart are one group (`Lists::stretches`).
An iterator over rows goes the same way (`_lists_iterated.rs`), under one list or several: the stretches of all the lists are groups of one scan, two for each row at most, and a cell adds its own.
The groups come from the first that serves: sums of exact products; the expression once for each combination of the values it reads, counted for its rows (`preview_eval_blocks_weighed.rs`); the rows, on vectors;
for functions of texts, numbers made once for each row by the plan (`Run::numbers_in_lists`). Past that, lists of rows are made.

A column has one value or one list in a cell, never both: a second filter on the same column meets the first there. A day set beside a condition on the month is therefore never read without it.
Tests: `days_that_no_period_tells_apart_are_read_together`, `preview_eval_batch_iterated_tests.rs`.

### Rows between two limits

What a member asks of the others is often a stretch: the five before it, those up to it, those that sold more. `_between.rs` computes the number compared once for each row, sorts the rows by it
once, and finds each stretch by two searches. The run is then cut by `TOPN`, given as a filter, or folded by blocks; no pair is written.

It applies where one side of each comparison reads the row and nothing that tells the cells apart, the other nothing of the row, and all compare the same number, or texts on both sides. Two different numbers go through `_two_limits.rs`: a tree over the first, filled in the order of the second. An error among the values sends
the question to the general way, which tells it. Where what is compared depends on the cell by what many cells share (the products ahead of this one in its family), `_kinds.rs` sorts the rows once for each kind of cell, four cells a kind at least. `SUMX(…, [Sales] - me)` is the sum of the rows less so many times the cell's number, for amounts and whole numbers held exactly. A distinct count or a median goes from one stretch to the next by the groups between their ends (`held_by_runs`). Tests: `preview_eval_batch_between_tests.rs`.

### Rows that lead to several members

A many-to-many relationship, or one filtered both ways, lets a row lead to several members of a column. `_bridge.rs` applies these rules:

1. A row is seen once by a cell, however many of its members are the cell's. A total is made of its rows, never of its members' totals.
2. Two columns reached by one relationship are one member: the same rows between must have both. By two relationships they are two filters.
3. A filter on a table along the way leaves out the members of the rows it drops.
4. A condition on such a column lets a row in when one of its members meets it, and counts the row once.
5. A blank is a member only where the column has one: a blank in a row, or the blank row of unmatched keys. A blank row that a role hides lets nothing in.
6. A value that the column does not hold empties the tables its filter reaches, and no other.
7. Filters that do not reach the facts say nothing of which members the facts hold.

The store lists the members each key leads to; keys with the same list are one class (`preview_eval_fan.rs`), and scans go by class. Where the store gives no list, each different filter context
is asked by itself: right, and slow. Tests: the comparisons over such models (`…_with_several_members_…`, `…_that_reach_several_members_…`), and `bridged` in `preview_eval_batch_tests.rs`.

### What `ALLSELECTED` goes back to

In the cells of a visual it is the filters they share. In the rows of an iterator, and under a `CALCULATE`, it is those filters, with the rows iterated and what each `CALCULATE` between has set
or taken away. Frames remember both, and the filters are made when asked for (`_back.rs`). The rule is in [dax-functions](../formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29).

A way that makes only a part of the rows (a range of groups, a finer level) must not be taken where something goes back to all of them. Tests:
`what_allselected_goes_back_to_is_as_the_general_evaluator` and `allselected_goes_back_to_the_iterator_it_is_in`.

## Adding up

### One pass over the rows

Rows are filtered, given their columns, grouped and added up in one loop over blocks, not by one operator after another (`_onepass.rs`, kernel `crates/scan/src/onepass.rs`). Each column that an
expression reads gives a row a small number; the numbers together are the row's cell; the expression is computed once for each cell. For that, only which values are the same matters, not which
they are (`_classes.rs`).

`GROUPBY` and iterators over the rows of a table take it. `SUMX` over a table, when its body reads the row alone, is asked of the store whole (`_expressions.rs`), and so is a product of two columns.

Its way out: too many cells, too many values to number, a value that is an error in a row that is kept, sums whose type matters. The operators one by one then answer, and tell the errors in their
order. Memory for the cells of every thread is reserved before the pass. Tests: `rows_read_in_one_pass_answer_as_the_general_evaluator`, `preview_eval_batch_onepass_tests.rs`.

### Texts and dates made in a question

An expression of texts, dates or several operations is one tree, computed by blocks of 1,024 rows (`BLOCK`): `_text.rs` and `_blocks.rs`.

- A piece of a text (`LEFT`, `MID`, `TRIM`) is a place in the text it comes from; no new text is made.
- It is computed once for each different value, or each different set of values when a sample says that they come again, else for each row.
- Texts are numbered as they are made, so that grouping and joining compare numbers, with the case and spaces of the model's language.
- A branch is computed for its own rows alone.

Tests: `preview_eval_batch_text_tests.rs`.

### Columns in parts

A code such as `ABC-2024-0001`, or a moment, is a few parts put together. A column of more than 131,072 values can be held in parts beside its values (`preview_store_cut.rs`), and an expression
that reads one part is computed once for each value of that part (`_parts.rs`).

Nothing is translated to the parts: the expression reads a true value of the column. What has to be **proved**, from the operators, is that every other value with the same part gives the same
result, for every length the texts have. What does not follow the shape has a number of its own and is computed alone. The parts count against the memory limit and are the first to go. Tests:
`preview_eval_batch_parts_tests.rs`.

### Keys made in the question

`DEFINE COLUMN`, or `GROUPBY` over a computed column, groups by values that no load has numbered. `_defined.rs` gives each row the number of its value and makes each different value once. An
expression that only compares a number with constants (`IF`, `SWITCH` into bands) is one value between two of them: `_bands.rs` computes it once for each band, with the same functions and comparisons.

What gives no clear bands goes the usual way: not-a-number, an error in some value, more than 32 constants (`MOST_ENDS`). Tests: `preview_eval_batch_defined_tests.rs`.

### Numbers read as they were imported

Just after an import a column holds its values, not yet their codes. `_asread.rs` adds up and compares those numbers by row, `_products.rs` multiplies two such columns, and `_shown.rs` reads the
values of the few rows that a list shows, so the first answer waits for no numbering. What groups by a column, counts its different values or follows a relationship by it asks for the codes. A text or a piece of one is looked for so in every language: `Alike` and `Spellings` (`crates/collation/src/alike.rs`) tell texts apart by their letters, and say when the spelling a column keeps would change the answer.

**The answer must be the same before and after the codes are there**: `a_question_has_one_answer_before_and_after_the_codes`.

### Folds over members

`AVERAGEX(VALUES(Customer), [Sales])` makes no row for each cell and member. What a member gives is made a function of a few aggregations of its rows, and folded from the store's groups by cell
and member (`_fold.rs`, `preview_eval_percell_fold.rs`). A condition, an `IF`, a variable and a column added then read are the same function, so the wording does not matter.

| Shortcut | True only when |
|---|---|
| the sum of the members' sums is the cell's sum; the same for the largest, the least and counts | every row has one member, the cell lists it, and the sums are exact however added |
| `SUMX` of whole numbers of times such sums, added or taken away (`[Sales] - [Cost]`, `[Sales] * 2`), is the same of the cell's own sums | the same, and the sums are all of amounts or all of whole numbers; times a decimal number each member's result is rounded, so it is not |
| an average of members is that sum over a distinct count | the same, with one column of members |
| members without a row give what the function gives of blanks, folded as many times as there are such members | one column of members, whose number in the cell is known |

The groups of a scan are the members a cell lists only when no row leads to several, the facts reach the members' table from many to one, and every filter that shows a member where it is listed
still holds where its value is computed. Each of these must be checked in a new rule. Members inside members are folded level by level, up to three (`MAX_LEVELS`). Tests:
`a_fold_does_not_depend_on_its_wording`, `folds_answer_as_the_general_evaluator`.

### Every group in one reading

A grouping by several columns whose values are made of sums, counts, least and greatest numbers of the facts is read once: the aggregations are made as the groups are told apart, then the
expressions read them (`Run::every_group` in `_firsts.rs`, kernel `crates/scan/src/every.rs`). The arithmetic of a group is done on plain numbers where each is far from what a double may not hold
(`_plain.rs`); a blank, an amount or a division by zero sends that group to the general way. Tests: `every_group_is_what_the_general_evaluator_adds_up`.

### Members of a period

New, returning, lost and kept members are questions about sets: `EXCEPT` or `INTERSECT` of the members of two contexts, or a condition on a member's first or last day, or on whether it had a
value before. `_members.rs` writes the table as sets of the values of one column. `_members_store.rs` counts them for every cell from one distinct count by stretch of days, with bits
(`crates/scan/src/membersets.rs`); no list of the members of a cell is made.

A condition of another kind, a number of the member that belongs to the very cell, or more words of bits a row than `WORDS_A_ROW`, leaves it to the folds or to the rows. Tests:
`preview_eval_batch_members_tests.rs`.

### Periods beside a number

A visual often shows one aggregation several times: as it is, last year, to date, under two conditions. `_shared.rs` gathers the aggregations the values read, asks **one scan** by the cells, by
day where some value sees other days, and by at most two columns on which the conditions differ, then adds up each value from its groups.

A scan under wider filters may answer a narrower question only when every code that is asked for was kept: this is told code by code, never assumed. Nothing is shared past 65,536 groups
(`MANY_GROUPS`) or under 16 rows a group (`FEWER_THAN_ROWS`). What fails here is read in its turn, so an error is told where it was. Tests: `preview_eval_batch_shared_tests.rs`.

### Rows of a cell in order

The next stay of the same patient, the stock of a lot at a quarter's end: many cells see the rows of one place (a patient, a lot) and differ by a limit on one column. `_ordered.rs` puts the rows
in order by place and by that column; a cell's rows are then next to one another. A count, or a sum that is exact, is the difference of two running totals; the last value of a cell is one end of
its run. A sum of decimal numbers is not exact that way and is made otherwise. Tests: `preview_eval_batch_ordered_tests.rs`.

## Order, lists and pages

### One order for every question of place

Ranks, row numbers, first rows, pages, medians and percentiles ask what stands at a place, or the place of what stands there. `_standing.rs` answers them all: from the different values of each
cell with their counts, by selecting a place without sorting, or, last, by sorting the rows. Few that ask among many rows are sorted in their place, and the rows counted between them (`few_among`). Rows are dealt out for a sort by the kernel `crates/scan/src/placed.rs`.

**Ties belong to each function**: `TOPN` keeps every row that ties with the last, `TOPNSKIP` does not, `RANKX` gives equal values one rank. Tests: `preview_eval_batch_standing_tests.rs`,
`amounts_a_ten_thousandth_apart_do_not_tie`.

### First rows and pages

- **Rows before columns.** `TOPN` over columns made from a table orders the rows of the table, found by the store, and makes the columns for the rows kept (`_pages.rs`). Only where the columns cannot fail.
- **One key after the other.** The second key is read for the rows that tie on the first.
- **Few rows are read alone.** A column wanted in fewer than one row in 16 (`ROWS_PER_FEW`) is read in those rows only.
- **The first groups are the only ones made**, where groups by several columns are ordered by a sum, a count or an average (`_firsts.rs`). By a least, a greatest or a number made of several values, all are added up in one reading and those that enough others are already before are left out as they are met (`Leading`, `_plain.rs`).
- **Rows shown are chosen before the answer is written.** A query shows `max_rows` rows and counts the others; no value of the others is made (`Run::shown_of`).
- **Has it a row?** `ISBLANK`, `= 0` and `ISEMPTY` of an aggregation ask the keys the facts hold, not a value (`with_rows`, `_kept.rs`).

DAX promises no order without `ORDER BY`. An answer of 4,096 rows or fewer (`IN_ORDER`) still comes in the order it would have if made whole. Tests:
`lists_and_pages_answer_as_the_general_evaluator`, `the_rows_shown_are_the_first_ones_of_the_whole_answer`.

### The first rows of many groups

A table visual asks `TOPN(502, SUMMARIZECOLUMNS(a, b, c, …), a, b, c)`. The cells of the first values of `a` come before all others, so they are made alone, then those of more values while there
are too few (`_leading.rs`; the choice of the values, shared with the evaluator, is in `preview_eval_leading.rs`). By the largest count or average, bounds from one scan say which values of a column may still hold one.

- **What is cut is the list of cells, not their filters.** `ALL`, `ALLSELECTED` or another period in a measure see what they see in the whole grouping.
- It is taken only where no value can be an error (a text that `IF` or `SWITCH` tells is a value too), never in a model with calculation groups, nor where a few pages hold all the groups or one scan makes them for the same cost.

**From the least or the largest value, the rows tell the groups** (`preview_eval_leading_near.rs`): a group whose average, sum of numbers none negative or ratio is at most `x` has a row whose own number is at most `x`. The groups of
the rows of the least numbers are made alone, until as many as asked come before the others. A page, an export and `TOPN` use it; what it leaves to the whole grouping is said at the head of that file.
Largest sums of whole numbers or amounts are added up to the last unit; those that tie are told apart by the first values of the column that orders them, so a quantity of one to twenty is no exception.
Only the texts met are put in order (`preview_ranks_of_some.rs`). Tests: `preview_eval_batch_leading_tests.rs`.

### Windows

`OFFSET`, `INDEX`, `WINDOW`, `RANK` and `ROWNUMBER` are one operator: `_windows.rs` plans them, `_window.rs` runs them. The relation is ordered once, by part and by its keys, for all the rows
that ask. Each row finds its own place by its row context or by what its filters leave of the relation's columns, and gets a range of places. Rows that tie follow the order of the relation. The
rules of DAX, on current rows, blanks and `MATCHBY`, head `preview_eval_window.rs`. A relation that is one for every cell is opened once, though other filters tell the cells apart (`Run::opened_alike`). Tests: `places_by_every_clause_answer_as_the_general_evaluator`, and the stored answers of
`crates/engine/tests/window_functions`.

## Subtotals, dates and calculation groups

### Subtotals

`SUMMARIZECOLUMNS` is a frame for each level (`_cells.rs`). The filter context of a level lacks the columns it rolls up, and says by which columns its cells are told; that is all `ISINSCOPE`
reads. **A measure is asked for each level**, never added up from the cells shown: that would be wrong for a distinct count, an average or a ratio.

`SUMMARIZE` is in `_grouped.rs`, and with `ROLLUP` it is a grouping for each level. The filter of a group is its rows; the values of the grouping columns stand for them only where an expression
reads the table's own columns alone. Tests: `what_reports_ask_is_answered_as_the_general_evaluator_does`.

### Levels made of finer ones

The levels are made the finest first, and a coarser one is made from it only when that is proved right (`_finer.rs`):

- nothing the expression depends on is rolled up: its values are those of the finer cells; or
- only rolled-up columns differ, it adds up (a sum, a count, an average, a least, a greatest), and each row leads to one value of those columns.

The sums added are the exact ones, before rounding. The rows seen by the cell are counted beside those of its finer cells: if they differ, the level is asked. Nothing is made of another level
where the question reads what `ALLSELECTED` goes back to. Tests: `preview_eval_batch_finer_tests.rs`, `the_levels_of_a_matrix_are_made_with_its_cells`.

### Functions of dates

A function of dates is a table (`_dates.rs`): from the days its argument gives it makes a list of days, once for each different list, then it filters as any [list of values](#lists-of-values). As that filter it is kept as stretches of the calendar, a year to date being one (`dated`): its days are written only where something else reads them.
`TOTALYTD` and its like are written as the `CALCULATE` they stand for (`_refer.rs`). The arithmetic of days is shared with the evaluator (`moved_dates`, `period_from`, `period_around` in
`preview_eval.rs`). Days are found from the rows of the calendar under every filter, whatever key they have. Tests: `measures_over_other_days_answer_as_the_general_evaluator`, `preview_eval_odd_calendars_tests.rs`.

### Calculation groups

In a model that has some, a reference to a measure is a node (`_refer.rs`, run by `_items.rs`): the measure's expression, and that of each item, each written once. When a frame reaches it, the item
each row is under is read from the filter context, the rows are parted by item, and each part is evaluated with that group marked as applied. A filter set on the group's column takes the mark away.

An item that cannot be translated is an error only for a row that is under it. What deep measures give is kept by all that it depends on (`Run::deep`), or measures that each read two others would
take time without end.

Rules of what is selected: [dax-functions](../formats/dax-functions.md#calculation-items-and-what-is-selected-2026-12-29). Tests:
`what_was_refused_under_calculation_items_answers_as_the_general_evaluator`, `an_item_within_itself_ends_in_words`.

### Functions of whole tables

A function that is no operator becomes one of two things (`_functions.rs`):

- an expression of the operators there are, when one says the same: `CONTAINS`, `LOOKUPVALUE`, `HASONEFILTER`;
- an `Over`, run by `_over.rs`: its tables and arguments are made by the plan for all the rows, then the function is asked once for each different set of them. `XIRR`, `LINEST`, `PATH`, `TOCSV`,
  `CALENDAR` and `INFO` are so.

A function that makes something of its table alone (`NETWORKDAYS` of its holidays) makes it once for each table, and is then asked on every thread (`Over::each`).
Natural joins are in `_join.rs`. The columns that nothing reads are not made (`Joined::unread`), and the texts of a long side are looked for among those of a short one (`matched_numbers`). The tables are held against the query's memory, and a cancellation is looked for between two calls. `RAND` is a value of its own for each row, so nothing that
holds it may be computed once for several. Tests: `functions_of_whole_tables_answer_as_the_general_evaluator`, `preview_eval_batch_join_tests.rs`.

## Limits a question lives under

The plan keeps nothing of its own from one question to the next: columns, scans and their results are the store's, filed by all that they depend on. What was made for a frame is found again
within the question by whoever asks the same of the same frame.

### Memory

A query may have a memory cap (`preview_eval_mem.rs`); without one nothing is counted. An operator **reserves its bytes before it makes them** (`Engine::charge_bytes`, or `Run::step` for a
column). When there is no room, `Run::scalar` asks for half of the cells after the other half, down to one. What a half made is let go before the next. Halving stops after half a billion rows
read again (`MOST_READ_AGAIN`) or 64 readings of a table (`READS_AGAIN`), a short one counting for 16,384 rows, and the error names what did not fit.

The caps of size are constants: `MAX_CANDIDATES` in `dax_query.rs` (50 million groups listed at once), `MAX_HELD_CANDIDATES` in `preview_eval.rs` (16 million combinations of a visual). A cap is
told in words; an answer is never cut without saying so.

### Groups past memory

The first rows by the grouping's own order come first ([above](#the-first-rows-of-many-groups)): they need no list of the groups. For the rest there are two ways, and one never runs inside a part
of the other:

| | Ranges (`_ranges.rs`) | Regions (`_regions.rs`) |
|---|---|---|
| Asked | the first cells of one `SUMMARIZECOLUMNS`, or the rows shown and how many there are | a count, a condition, an iterator, first rows in any order |
| A part is | the cells of a range of values of one column | the groups of a range of values of one column |
| Stops early | when the order asked begins with that column | no |

The parts share no group and leave none out. **The range is a filter on what is listed, not on the cells**: `ALL` and `ALLSELECTED` in a measure see nothing of it. Subtotals, and rows that
`ALLSELECTED` goes back to, are not cut in regions. The first rows of a table (`TOPN`) are the first of those of its parts: what counts or adds them up reads the table once made. Between two parts all that the first made is let go. Tests: `preview_eval_batch_regions_tests.rs`, among them random questions under small caps.

### One row at a time

When no operator can hold the filters of all the rows at once, each different row is a frame of one row, whose filters are all common ones (`_single.rs`). Rows under the same table given as a
filter go together. It is the same plan and it is right, but it costs a scan or more for each row. What goes there, and what would avoid it:
[G923](../history/gaps-done.md#g923-what-the-plan-by-blocks-asks-a-row-at-a-time-2026-12-27-closed-2027-01-01). In a test `single_hits()` says why, and how often; `what_reports_ask_is_not_asked_row_by_row` keeps reports
out of it.

### Stopping a question

A question ends when its caller leaves (`dax.cancel`, a closed page), when its time is over (`timeout_ms` for a query, 30 s if none is given; 5 s for a visual), or past its work.
`Engine::in_time` runs it under `pool::stoppable` (`crates/scan/src/pool.rs`): every parallel loop looks for the stop, and the stack unwinds to `in_time`. (In the browser, where a panic ends the
program, nothing stops before its end.)

- A new loop on one thread over the rows of a table takes `.looking()`, or calls `pool::read` for each block.
- What the session keeps is put there whole or not at all: a stopped question must change no later answer.
- A value made once is filled with `pool::Once::once`; `clippy.toml` refuses `get_or_init`, which may wait for ever inside a loop.

Tests: `preview_eval_batch_stopped_tests.rs`, `a_question_stopped_anywhere_says_so_and_leaves_nothing_behind`.

### Roles

Rows that a role hides are taken out when a column is read (`Ctx::column` in `preview.rs`), and their values with them. The plan reads rows only through the store, so it cannot see a hidden
value, code or order. **Never read a column by another way.**

What is left to the plan is the blank row, which a role may hide while rows still lead to it (rule 5 [above](#rows-that-lead-to-several-members)). A role's own filter is evaluated by the plan,
once for each value when it reads one column (`kept_by_value` in `preview_eval_rls.rs`). Tests: every family of comparisons has models held to roles; `preview_eval_rls_tests.rs`.

## Changing the way questions are answered

### Rules of a change

- The right answer first, and the same on any number of threads, on every system, before and after the codes, with or without a memory cap.
- A rule is about operators and sizes, never about a function's name or a bench's data. A trick for one wording is not taken.
- Each shortcut has its condition written beside it in the code, and a test that fails without the condition.
- Reserve memory first, look for the stop, take no index without `get`, and end in words, not in a panic.
- A visual asks for its totals; it never adds up its rows.
- A size that cuts a loop or chooses a way is a [seam](#loop-cuts-drawn-at-random), not a bare constant.
- A gain is shown on at least three unlike sets of data, with the questions it could slow down.

### Add a function

1. Add its signature to the right file of `crates/dax/src/catalog/`, and its words to `descriptions.rs`. Validation, completion and types come from there.
2. Write what it gives **once**, for both the plan and the reference:
   - a function of values goes in `preview_eval_values.rs`, `_text.rs`, `_math.rs`, `_finance.rs` or `_stats.rs` (here after `preview_eval`), reading its arguments through `Reads`, and in the
     list `pure_function` (`preview_eval_storage.rs`). The plan then asks it value by value (`X::Asked`);
   - if it is asked of many rows, give it a kernel (`kernel` in `_fn.rs`), or an `Op` when it is of texts or dates (`_text.rs`);
   - a function of tables is a `T` in `Planner::table_call`, written with the operators there are if they can say it, else an `Over`.
3. Tell its type in `static_type` (`preview_eval_tables.rs`) if the catalogue does not.
4. Add a call for it to `preview_eval_catalog_tests.rs`: a function without one fails the test. `every_function_is_answered_by_the_plan_in_each_place` then asks it in a measure, a calculated
   column, an iterator and a filter.
5. Settle its edges by a public page or a black-box answer ([dax-oracle](dax-oracle.md)), and note the rule in `docs/formats/dax-functions.md`.

### Add a faster way

1. Find the operator whose inputs tell when it applies. Read the module's `//!` header: it says what it takes and what it leaves.
2. Try it before the general way, and return `None` when a condition fails. Decide before reading data when you can.
3. Put its sizes in seams, lower in the tests (`seam(name, real, tests)` in `preview.rs`), so that a few rows reach it.
4. Count that it was taken (a `…_hits` under `#[cfg(test)]`), and assert it: a way that nobody takes passes every comparison.
5. Draw questions that reach it at random, over models with blanks, unmatched rows, roles, several members and calculation items.
6. Read the counts of `crates/engine/tests/work_counts`: a question must not read more than before.

## Testing the answers

### Random comparisons

Models and questions are drawn at random and answered twice: by the plan and by [the judge](#the-judge-of-the-tests), which test names call the general evaluator (`compared` in `preview_eval_batch_tests.rs`; the models are in
`preview_eval_same_tests.rs`). A comparison fails on a different answer, and on a question that ends in a refusal. Each `preview_eval_batch_*_tests.rs` draws its own family;
`everything_together_answers_as_the_general_evaluator` mixes them. A fault found becomes a query of `faults_found_stay_corrected`, seen failing without its correction.

| Variable | Effect |
|---|---|
| `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED` | how many questions, from which seed. A new way needs seeds that nobody has drawn |
| `BICRAFT_FUZZ_FAILURES` | how many failures before it stops |
| `BICRAFT_FUZZ_CAP` | a memory cap, in bytes: the answer is right, or says what did not fit |
| `BICRAFT_FUZZ_WAITING=1` | columns as an import leaves them |
| `BICRAFT_FUZZ_ROWS` | large tables, past the sizes that ship |
| `BICRAFT_FUZZ_CUTS=n` | each question under `n` draws of the cuts instead |
| `BICRAFT_BESIDE=FILE` | the judge asked, beside the plan, every question of the library's other tests; what differs is written there. Not each is a fault: a limit met by one of the two, an order the question does not give, which of two errors is said |

DirectQuery is compared with the same rows imported, a kept session with a new one, an aggregation with its detail table.

### Loop cuts drawn at random

A fault at the seam between two tasks shows on large data only. So every size that cuts a loop, or chooses between two ways, is a `Seam` (`crates/env/src/seams.rs`), and tests draw it.

- In a program a seam is a constant and nothing else. The feature `drawn-seams`, turned on by tests alone, makes `Seam::get` read the draw of the thread, always the same for one seed and one
  name, so that a loop and its tasks agree.
- Its **name** is `crate::file::NAME`, its own. `.of(step)` draws multiples, `.among(sizes)` draws among some sizes only, and `.or(real)` adds the size that ships where the tests lower it.
- `preview_eval_batch_seams_tests.rs` asks each question plainly on one thread, then with every cut drawn on 1, 2, 3 and 7 threads: the answers are the same to the bit. A failure names the few
  cuts that make it.
- **To list the seams**: search `Seam::new(` and `seam("` in `crates/`; the comment over each says what it decides. `BICRAFT_FUZZ_SHOWN=1` on that test prints those read, with their sizes.
- `BICRAFT_DRAWN_SEAMS=<seed>` draws them for a whole run of a crate's tests; tests that assert which way is taken may then fail.

Not seams: the sizes of arrays, the limits past which a question is refused, and what a file holds.

`limit(real, tests)` and `seam(…)` in `preview.rs` lower sizes in the tests. **So an ordinary test does not run what ships at the sizes that ship**: `BICRAFT_REAL_LIMITS=1`, set when the crate is
built, compiles the tests with the real sizes.

### Answers from outside

The plan and the judge share the functions of values, the types and the contexts, so a fault in those is in both. Other judges see it:

| Judge | Where |
|---|---|
| Answers worked out in SQL by other engines, over our rows | `crates/engine/tests/judged`, `preview_eval_batch_judged_tests.rs` |
| Public pages of the DAX reference, and black-box answers | `crates/engine/tests/documented`, `preview_eval_batch_documented_tests.rs` |
| Answers worked out apart from the rows of the test | `preview_eval_batch_outlive_tests.rs` |
| Stored verdicts on functions, windows, calendars, roles | [dax-oracle](dax-oracle.md) |

A disagreement with one of them is settled before anything else, and never by bending the plan to the reference.

### Counts, pages and entries

- `crates/engine/tests/work_counts` counts scans, rows and bytes of some sixty questions, against `counts.txt`. More than a tenth over fails;
  `cargo xtask work-counts --accept` writes the new ones for a reviewer.
- `every_page_is_drawn_alike_by_both_engines` draws the repository's reports, with a reader's gestures, in one process for the plan and one for the judge (`testsupport/both_engines.rs`).
- `preview_eval_batch_hostile_tests.rs` asks anything of any depth: an answer, or words, never a panic.

### Run them

```sh
cargo test -p bicraft-engine --lib preview::general::batch::                   # the plan
BICRAFT_FUZZ_SEED=<new> BICRAFT_FUZZ_CASES=2400 cargo test -p bicraft-engine --lib answers_as_the_general_evaluator
cargo test -p bicraft-engine --lib seams_tests::                              # the cuts
cargo test -p bicraft-engine-tests --test work_counts                          # what is read
```

`cargo xtask heavy` runs them longer, with real sizes and large tables (`LONG_RUNS` in `xtask/src/heavy.rs`): [checks](checks.md).
