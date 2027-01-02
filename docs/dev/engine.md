# How a question is answered

A question is a DAX query, a visual, a calculated table or column, or a role's filter. BIcraft translates it once into a **plan**: a small tree of operators. Each operator runs once for all the
rows and cells that ask, over whole columns, by blocks. The columns are read through the **column store**, which adds up, groups and filters over the codes of the values.

- *The plan* (or "the plan by blocks") is `crates/engine/src/preview_eval_batch.rs` and the `preview_eval_batch_*.rs` beside it.
- *The store* is `preview_eval_storage.rs` over the kernels of `crates/scan`.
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

## The column store

The plan by blocks asks one column store. It never works on values: it works on the numbers that stand for them, and goes back to the values at the end.

- A **code** is the place of a value in its column's dictionary. Code 0 is the blank.
- A **data id** is what the compressed segment holds for a row. A table leads from the id to the code. In a *value-encoded* column the ids follow the numbers themselves, so no table is needed.
- A **group** is a number made of the codes of the grouping columns.

The scan kernels are the crate `crates/scan` (`bicraft-scan`). It is the lowest layer: it knows neither DAX nor the model. What asks them is `crates/engine/src/preview_eval_storage.rs`. How a
column is held is in [Columns kept compressed](memory-and-files.md#columns-kept-compressed).

### What a scan does

A scan filters rows, groups them and adds something up. It is described by four things (`crates/scan/src/lib.rs`):

| Piece | What it says |
|---|---|
| `Col` | a column: one code a row in memory, or `Packed` segments |
| `Selection` | the rows kept: allowed codes of columns (`Pred`), ranges of ids (`Span`), masks by row, or rows known already |
| `Key` | the group of a row, from the codes of its columns, through a table where the column is on a dimension |
| `Sink` | what each group holds: rows, blanks, the first row, ranks, a histogram |

`scan` runs over a selection, `scan_groups` over many groups, `scan_list` over a list of rows. `mask` and `rows` give the rows themselves. Sums, distinct values, ends, medians and deviations have
kernels of their own, described below.

Before the first row, a `Plan` composes the tables: allowed codes and groups are written by data id, so the loop reads an id and looks once. The rows are then cut into **morsels** of 65,536
(`MORSEL_ROWS`), which the workers take from a counter. A worker filters 2,048 rows at a time (`BLOCK`), feeds its own sink, and the sinks are merged in order.

What a change must respect:

- **The answer never depends on the number of threads**, on the size of a cut or on the vectors. Whatever is merged is exact, or merged in the order of the rows.
- **A worker that panics makes the scan return `None`.** Never answer with a part missing.
- **Allocations are bounded.** The workers' sinks hold 1 GiB together at most (`SINK_BUDGET`). Past 8 MiB a worker (`RANGED_MIN_BYTES`) the rows are dealt to parts of 256 KiB of groups first, a
  window of rows at a time, and each part is added by one worker.
- **Safe Rust only.** `rayon-core` and `fearless_simd` keep their own `unsafe`.

Tests: `crates/scan/src/tests.rs` and `kernel_tests.rs` compare every kernel with plain loops.

### Blocks, runs and vectors

Most rows are never looked at one by one. In the order they are tried:

1. **Segments and zones.** Each segment, and each zone of 65,536 rows in it (`ZONE_ROWS`), knows its least and greatest id. One that holds no allowed id is not unpacked. A segment read on demand
   has no zones.
2. **Runs.** A block that lies in one run of a filter column is kept or dropped whole. A block in one run of each grouping column has one group, and is added as a total is (`Packed::run_through`).
3. **The rarest filter first.** Filters are ordered by the share of codes they allow (`Plan::new`), sampled when a column has many (`SAMPLES`, `SAMPLE_ROWS`). A block stops at the first filter
   that leaves nothing.
4. **Few rows wanted.** They are looked for in the packed words (`Packed::few_within`), and the other columns are read at those rows alone (`Packed::gather_ids`).
5. **A filter on the grouping's own column** is folded into the group's table (`Plan::fold_pred`), so the column is read once.

The loops over a block are functions of their own, `#[inline(never)]` on purpose: inlined in one large function, each new path slows the others. `wide` (`crates/scan/src/wide.rs`) compiles them
for several widths of vectors, and the processor's own is chosen at run time. Three rules keep them vectors, and nothing says so when they stop being it:

- a loop that writes is a function of its own, not written in the closure given to `wide`;
- a loop hidden in `extend` is compiled for the oldest processor: write to a slice;
- a value read through a reference while bytes are written is read again for each row: copy it first.

Ids that lie far apart (order numbers thousands apart) would need tables as long as their range. An `IdTable` (`crates/scan/src/idtable.rs`) numbers the ids held, and every table has an entry for
each of those. Never allocate by the largest id of a column: ask `IdTable`, or `IdSet` for the ids met.

Tests: `zone_maps_skip_exactly_whatever_the_id_range`, `predicates_in_any_order_select_the_same_rows`, `widths_tests.rs` (each loop at 128, 256 and 512 bits), `idtable_tests.rs`.
`BICRAFT_SCAN_VECTOR_BITS` holds a measure to narrower vectors.

### The worker pool

Every parallel loop of the engine goes through `crates/scan/src/pool.rs`: `pool::run`, `map`, `each`, `filled`, `sort`. Nothing else names `rayon-core`, so the pool can be changed without touching
a kernel.

- **A team for each loop.** A question's loop has workers of its own, so a short question never waits behind a long scan. There are eight teams at most (`TEAMS`), and each new loop takes fewer
  workers when others run (`helpers`).
- **Tasks by turns.** A nested loop stays in the team it is in. Threads take tasks from a counter. Cut the work in a few pieces for each thread (`pieces`), since equal pieces do not cost the same.
- **The background job** has a small pool of its own (`set_background`), so that building aggregations never delays a question.
- **How many threads.** `BICRAFT_SCAN_THREADS`, else the machine's. Under 131,072 rows (`PARALLEL_MIN_ROWS`) a scan stays on its thread. Beyond, a worker gets between 65,536 and 524,288 rows,
  after how long this machine takes to wake one (`wake_round_trip_ns`).

Three rules for whoever writes a loop:

- **Never start a loop under a lock that a task may wait for.** The question would never end. Fill a `OnceLock` through `pool::Once::once` only: inside a loop, what makes the value then runs on
  its own thread. The `clippy.toml` of `scan` and `engine` refuse `get_or_init`.
- **A loop can be stopped anywhere.** Under `pool::stoppable`, a stop unwinds the stack without a message. What others will read is put in its place whole, after its last loop. A value is never
  taken out while a loop runs. `pool::unstopped` is for what cannot be left half done. In the browser a panic ends the program, so nothing stops inside a loop there.
- **A long loop on one thread has to look** whether it is to stop: `pool::read` for rows, `.looking()` on an iterator.

Tests: `pool_tests.rs`, among them `pool_a_short_loop_does_not_wait_for_a_long_one` and `pool_task_panic_is_a_failure_not_a_crash`.

### Grouped sums

`SumScan` (`crates/scan/src/sums.rs`) adds whole numbers and Currency by group, several columns in one pass. It gives `Sums`.

A group is one word of 64 bits: the sum in the low bits, the number of values above. A row costs one addition. The kernel knows how many rows a word may take, and empties it into 128 bits before
it could overflow. Values too far apart to be counted beside take two words.

- **Few groups.** Each worker holds every group. Under 64 groups there are four copies of the words, so that rows of one group in a row do not wait for each other. A grouping column of at most
  4,096 ids (`BY_ID_MAX`) numbers the words by its ids, and the groups are found at the end.
- **Many groups** (over 512 KiB of words, `EVERY_GROUP_BYTES`). The workers sort the rows of a few morsels by ranges of groups, then add each range in cache.
- **A column with nearly as many values as rows.** Its numbers are written once in the order of the rows, in as few bits as hold them (`ByValue`, `crates/scan/src/keep.rs`), when there is room.
  They are kept with the column.

Tests: `kernel_matches_a_naive_loop_on_random_shapes`, `sums_by_ranges_of_groups_match_a_naive_loop`, `words_are_emptied_before_they_overflow`.

### Least and greatest values

`MIN` and `MAX` by group need the rank of each value. In a value-encoded column the ids are in the order of the values, so the least and greatest id of a group are the answer
(`crates/scan/src/ends.rs`). Another column writes its ranks by data id first, one table instead of two. A blank ranks below every value. Texts that nobody ranked yet are compared with the ends their group has met so far (`Compared`). Decimal numbers that their sums read one a row are compared in the order of the rows (`row_ends`): nothing is ranked. They are made so for a first question too, when the column has nearly as many values as rows.

Tests: `ends_by_id_are_those_of_the_values`, `ends_of_numbers_by_row_are_those_of_the_values`.

### Distinct counts

`crates/scan/src/distinct.rs` has three ways, chosen by what each would write:

- **Bitmaps** (`distinct_bits`): a bit for each value of each group. A worker marks bitmaps of its own up to 5 MiB (`OWN_BYTES`). Past that, rows are written to pieces of the bitmaps, and one task
  marks each piece.
- **Lists** (`distinct_lists`): the values each group holds, sorted. They are taken when the bitmaps would pass 64 MiB (`MAX_DENSE_DISTINCT_BYTES` in the engine).
- **Groups that are attributes of the counted values** (`distinct_own`): the customers of each city, counted on the customer's key. The rows are scanned without the groups, and the values found
  are dealt out.

A compressed column is read by data id, without its codes, when no two ids hold one value. The bitmaps and lists then hold ids: ask for codes only when they are needed.

How many **combinations** of several columns a group holds is `crates/scan/src/tuples.rs`: a bitmap of the combinations (`combination_bits`), or the rows' own combinations counted in parts
(`combination_counts`). The engine side is `preview_eval_combined.rs`. `COUNTROWS(VALUES(T[c]))` is the distinct count, and one more when the table's virtual blank row is visible and no row of the
cell is blank there. Counts of members in several sets at once are `crates/scan/src/membersets.rs`.

`CALCULATE(DISTINCTCOUNT(Product[Color]), Sales)` is counted among the rows of the sales, as `COUNTROWS(SUMMARIZE(Sales, Product[Color]))`, where every row has a product and nothing else filters the products (`met_by_rows`). Tests: `distinct_tests.rs`, `tuples_tests.rs`, `counted_combinations_are_those_the_general_evaluator_lists`.

### Rows per value, medians and percentiles

A median needs to know how many rows hold each value, not a total. Three forms, chosen in `crates/engine/src/preview_eval_found.rs`:

- **A histogram**: a place for every (group, value) pair, up to 4 Mi places (`MAX_HISTOGRAM`).
- **Lists** (`scan::value_counts`, `crates/scan/src/counts.rs`): only the pairs the rows hold, when most places would be empty or no cache would hold them (`lists_cost_less`).
- **The numbers of each group side by side** (`scan::grouped_values`, `crates/scan/src/grouped.rs`): no list at all. The number at one place is selected (`scan::nth`): a sample gives two numbers
  it lies between, and only those between them are ordered. A column with a NaN, a negative zero or whole numbers past 2^52 goes by the lists. Every thread looks for the numbers between the two when they are many, of one group or of several together (`nth_of`), and among the rows counted for each value of a large column (`nth_counted`): a median without a grouping is found so.

One scan serves the median and every percentile of a visual. The first cell that reads it computes the result of every group, and they stay with the scan (`Found`).

`PERCENTILE.INC`, `PERCENTILE.EXC` and their iterators over a column are such aggregations (`preview_eval_percentiles.rs`). The place of a percentile, and the number between two rows, come from
`Nth`, which every way shares: change it there only.

Tests: `counts_tests.rs`, `grouped_tests.rs`, `preview_eval_percentiles_tests.rs`.

### Sums of doubles

**The rule: a sum of doubles is the double nearest to the exact sum.** It holds for `SUM`, `AVERAGE`, `SUMX`, `AVERAGEX`, variances and the visuals' own aggregations, in both evaluators. So any
order, grouping and number of threads give the same bits, and a kept sum can be folded into a coarser one.

The code is `crates/scan/src/exact.rs` and `reals.rs`:

- `RealSum` adds any doubles: in 128 bits while they fit, else in as many bits as doubles span.
- `Grid` is the power of two that every value of a column is a multiple of. When the sum of all rows fits 128 bits, the scan adds whole numbers (`Acc::Real` in the engine).
- `CellSums` adds the values of many cells, a block at a time.
- `RealValues` reads the numbers by code, or one a row when a table by code fits no cache. In four bytes a row where every value is a whole number of tenths, hundredths or smaller parts: conditions and expressions of a row read them through `read_rows`.

Values too far apart (1e300 beside 1e-300), an infinity or a NaN go through the rows of each value.

What a change must respect: round once, at the end. A new path never adds doubles with `+`. An amount beside whole numbers is added in ten-thousandths and divided once. `SUMX({1E16, 1, -1E16},
[Value])` is 1, and adding in the order of the rows would give 0.

Tests: `exact_tests.rs`, `reals_tests.rs`, `storage_results_are_the_same_bits_on_any_number_of_threads`.

### Variances and deviations

`STDEV.P`, `STDEV.S`, `VAR.P` and `VAR.S` are made of three exact numbers for each group: how many values, their sum, the sum of their squares (`Moments`, `crates/scan/src/moments.rs`). `n Σx² −
(Σx)²` is rounded once, then divided. A running sum of squares in doubles would lose the leading digits.

The three numbers add up, so totals, coarser groupings and members read through a bridge fold them. Values within 92 bits of each other are added in 128 bits (`real_moments`); others go through
`variance_of`, the same formula in as many bits as needed. An iterator (`STDEVX.P(Sales, Sales[Amount] * 1.1)`) whose numbers nobody knows before adds each number, its square and what the
square's rounding left, in one pass on vectors (`CellSquares`). Iterators and visuals use the same function. `STDEV.S` of a single value is an error.

Tests: `moments_tests.rs`.

### Groups told apart by their hash

When the columns could make more groups than there are rows, a place for each is waste. The rows are dealt once, by a hash of what they hold, to parts whose groups fit in a core's cache.

- `crates/scan/src/combined.rs` (`Combined`) numbers the combinations the rows hold. The numbers follow the first rows, or the codes when the columns make few combinations.
- `crates/scan/src/firsts.rs` (`firsts`) gives only the first groups by a count or a sum: each part drops what is past the last one wanted so far. A column that takes long to put in order tells ties apart only where many groups of the first part tie (`Then`).
- `crates/scan/src/every.rs` (`every`) gives every group with all its sums in one reading, or folds them without writing a list. The numbers the rows bring are `preview_eval_brought.rs`. Its use
  by the plan is in [Every group in one reading](#every-group-in-one-reading).
- `crates/scan/src/members.rs` folds the groups of a fine grouping into the cells of a coarser one, keeping none: the total of each customer of each day, then their average by day.
- `crates/scan/src/routed.rs` puts the rows together by group first, when a sink reads tables no cache holds.

Codes are looked up last, for the groups written. The order of the groups is that of their first rows, whatever the threads: the evaluation relies on it.

Tests: `firsts_tests.rs`, `every_tests.rs`, `members_tests.rs`.

## Asking the store

`Engine` turns a filter context (`FCtx`) into requests. Everything here gives what evaluating each cell and each row alone would give. A way that cannot be sure of that says so (`None`), and
another one answers.

### Whose files these are

The files named `preview_eval_*.rs` without `batch` are the store and what stands around it: the plan asks them all. Those that end in `_judge.rs` or `_judge_rows.rs` are
[the judge of the tests](#the-judge-of-the-tests), and no program holds them.

### Requests for an aggregation

`Engine::aggregate_storage` gives one aggregation in one filter context. It is made so that the next context pays nothing.

1. **The filters of the context are split** (`split_filters`): a base, and *grouping filters*. A grouping filter keeps one code, or few codes, of a column that each row of the scanned table leads
   to one value of.
2. **One grouped scan** under the base answers every combination of the grouping filters' columns. It is kept (`Entry`).
3. **Each context reads its group**, or folds the groups of its codes.

A filter that does not reach the table is dropped. A column reached by two ways, or by a key with repeats on the one side, refuses the split: see [Relationships and big
dimensions](#relationships-and-big-dimensions).

When a set of codes becomes a grouping column depends on the data: up to 8,192 codes (`MAX_SET_CARD`), or a code for eight rows of the table (`ROWS_PER_CODE`) once two different sets were met
(`FEW_FILTERS`), sixteen (`ROW_FILTERS`) when the scan would have many groups.

Other rules of this file:

- **One state serves several aggregations** (`state_of`): a sum gives the average, `MIN` gives `MAX`, a distinct count the one without the blank.
- **Several sums of one table are one pass** (`prefetch_sums`).
- **A count of rows** is asked of a column (`counted_col`): one already read, else a small one of the relationships. Never the first column for being first: that would read a column nobody asked for.
- **One value alone** (a card) keeps its filter in the base the first time (`preview_eval_onecell.rs`): no other cell shares the scan.
- **A slicer's first choice** is a filter of the scan. The second choice makes the sums by every value (`first_choice`).
- **A ranking under one family after another** is one scan grouped by family too, from a few families on (`preview_eval_families.rs`).
- **The order of groups is first seen first.** The visible rows, groupings and distinct values keep it.

Tests: `storage_engine_matches_*` and `storage_fuzz_matches_the_reference_evaluator`.

### Combinations that rows hold

A grouping by customer and product could make 200 million groups for a million sales. A scan has a group for every combination up to 65,536 (`FEW_GROUPS`), or four a row (`GROUPS_PER_ROW`). Past
that, or past what a scan holds:

- **Columns read through one column are one key** (`preview_eval_fused.rs`, `Engine::fusion`): the customer and the city, both by the customer's key. The combinations are read off the dictionary,
  and no row is read.
- **Columns told by another** are read through it: an id and its name in one table ([Facts of a column](#facts-of-a-column)).
- **What is left is numbered by the rows** (`preview_eval_numbered.rs`, `Numbered`). The numbers are a column of codes like any other, so every kernel groups by them.

The numbers belong to rows, not to codes. So `Lut::numbers_rows` marks them: a kept scan by such numbers is never folded into another grouping, and no aggregation answers one. Ask a scan for the
group of some codes (`Entry::group`) or the codes of a group (`Entry::codes`); never compute the place.

`preview_eval_held.rs` lists the combinations a grouping can show. Instead of crossing the columns, it lists those some row holds, when every value is blank where the tables show no row
(`rows_behind`). `[Sales] + 0` and last year's sales are not such values: they are crossed. An error in a combination that no row holds is then not met.

Tests: `preview_eval_combined_tests.rs`, `preview_eval_fast_edges_tests.rs`.

### Expressions computed by blocks

`SUMX(Sales, Sales[Qty] * RELATED(Product[Price]))` and the conditions of a `FILTER` are computed for all the cells in one reading. Which way is chosen by cost alone, since all give the same bits:

| Way | File | Takes |
|---|---|---|
| Sums of exact products | `preview_eval_linear.rs` | `+`, `-`, `*` over whole numbers and Currency: one grouped scan for each term, 8 terms at most |
| Once for each combination of values | `preview_eval_iterx.rs` | few combinations beside the rows (`ROWS_PER_COMBO`), each weighed by its rows |
| Vectors of one type | `preview_eval_vectors.rs`, `preview_eval_vectors_functions.rs` | arithmetic on numbers, amounts and dates, comparisons, `==`, logic, `IF`, `SWITCH`, `DIVIDE`, `COALESCE`, roundings, `MOD`, `POWER`, roots and logarithms, `MIN` and `MAX` of two values, parts of a date, `DATEDIFF`, `EDATE`; sums, averages, counts, least and greatest values, deviations |
| Typed blocks, then tagged values | `preview_eval_blocks_typed.rs`, `preview_eval_blocks.rs` | everything else a `Program` can say, texts included |

How they fit together:

- **A way gives the whole expression up to the next**, never a part of it.
- **An operation is the evaluator's own function** on the same values. Add a function to both by adding it once.
- **An error is a value.** A branch not taken drops it. A row whose result is an error gives the expression up.
- **Vectors know their magnitudes.** An operation that could pass what a double or 64 bits hold exactly is not typed, or checks its results and gives up.
- **A function on vectors is a loop, or the evaluator's own asked a row at a time** (`Fun::One`, `Fun::Two`): the operations around it stay on arrays either way.
- **Values made one by one, as texts are,** are made once for each combination that the rows hold when these are few, whatever the columns could make (`few_are_held`).
- **A part that reads one column** (`YEAR(Sales[Date])`) and holds a function without a block form is evaluated once for each value.
- **Columns with nearly as many values as rows** are read as one number a row (`preview_eval_blocks_held.rs`).
- **Contexts that differ by a few codes share the iterator** (`preview_eval_itershared.rs`): the codes become grouping columns once a few contexts have asked.
- **A median or a percentile of an expression** in each cell is `preview_eval_blocks_placed.rs`: one pass counts what is before the place and keeps what may stand at it.

The sum of products is taken only when the largest value of a row, and any value on the way to it, stays under 2^52 units. A product is blank when a factor is; a difference is blank when both
sides are.

Tests: `preview_eval_blocks_tests.rs`, `preview_eval_vectors_tests.rs`, `preview_eval_iterx_tests.rs`, `preview_eval_itershared_tests.rs`, `preview_eval_products_tests.rs`.

### Conditions on one column

A slicer, or `FILTER(ALL(Customer[Key]), Customer[Key] <= n)`, keeps some values of one column. No table of values is made.

- **Compiled** (`preview_eval_pred.rs`): comparisons, `&&`, `||`, `NOT`, `IN`, `ISBLANK`, `ISAFTER`, and the functions of a text with constants (`preview_eval_textof.rs`). The condition is judged
  once for each value, on every thread, and gives the codes kept. It needs a column whose codes never share a key.
- **Two ends** (`preview_eval_limits.rs`). A limit on whole numbers or amounts, over 131,072 values or more, is found by halves: the condition itself is asked of some thirty numbers. The scan
  compares ids with the ends (`Span`).
- **Parts that read no row** (`preview_eval_once.rs`): `MAX('Date'[Date])` in a condition is evaluated once, when a row first reaches it. If none does, its error stays unseen; if it fails, it is
  not kept. Variables that read no row are evaluated before the rows. `EARLIER` outside every inner row is written as a variable (`preview_eval_outer.rs`).
- **By the order of the values** (`filter_by_order`): over the rows of a table, comparisons joined by `&&` and `||` are ranges of the sorted values.
- **A short list** (`preview_eval_inlist.rs`): `x IN {…}` of at most 32 values is written as `x == a || x == b`.
- **A few codes of a column of many** are looked for in the packed words, not in a table as long as the column. **A few texts** are looked for once and their codes kept (`preview_store_sought.rs`).

A constant matches a text as the column stores its texts. A value computed from data matches it by `=`, letter case ignored. The two are not the same comparison: keep them apart. An error is left
to the general path, which may not meet it.

The codes kept by a condition on 65,536 values or more stay with the kept results (`kept_condition`).

Tests: `preview_eval_pred_tests.rs`, `preview_eval_once_tests.rs`, `preview_eval_textof_tests.rs`, `variant_compiled_filters_match_the_reference`.

### Conditions over the rows of a fact

`CALCULATE([Sales], FILTER(Sales, Sales[Amount] > 1000))` filters every column of the expanded table of `Sales`. `preview_eval_factrows.rs` keeps the filter as **what selects the rows**, not as a
list of them (`FactRows`).

- An aggregation of the fact reads those conditions as if they were written on the columns (`unfold`), so the cells still share one scan.
- Anything else reads masks, equal to those of the list of rows and made when first asked for: a dimension's values, another fact, a filter removed over it.
- A condition on one column is judged by value; on several columns, by blocks into one mask; compared with a value of the cell, by the combinations the rows hold.
- A measure in the condition sees the row alone, so it is written over the row's own columns (`preview_eval_rowmeasure.rs`). One that sees the row through a few columns has a value for each key
  (`preview_eval_keyed.rs`). Rows equal to one another are counted as many times as they are.

What a change must respect:

- **Two filters that different rows may meet stay apart** (`one_conjunction`). Through a many-to-many relationship a sale has several teams: read as one context, one team would have to satisfy
  both filters.
- **Conditions that hold only together are judged together.** In `NOT ISBLANK(x) && VALUE(x) = 4`, the second fails for the rows the first drops.
- **`ALL` over a table with a blank row** goes the general way: that row is listed, and no filter here keeps it.

Tests: `preview_eval_factrows_tests.rs`.

### Filters on several columns together

A visual filtered by a measure sends the pairs it keeps: `TREATAS({("A", 2024), ("B", 2025)}, Product[Range], 'Date'[Year])`. Filtering each column alone would let ("A", 2025) through. So a table
that leads to several of the columns also keeps its rows by the values together (`FKind::Together`, `preview_eval_together.rs`). A table that leads to some of them is filtered by their part.

A combination is one number, its codes the digits (`ComboSet`, `preview_eval_comboset.rs`). A row's number is looked up in a bit for each number there can be, or in a table of those kept.

Where no table leads to all the columns, each is filtered by its part, and the grouping gives no group that the filter does not hold. A group by another column of such a table (the day, the filter being on the year) stays when one row of each table meets every filter (`preview_eval_beside.rs`).

Tests: `preview_eval_comboset_tests.rs`, `preview_eval_batch_kept_pairs_tests.rs`.

### Relationships and big dimensions

A row of the facts leads to one member of a dimension through a table from the foreign key's code to the member's code (`Lut`, `Engine::group_lut`). The traversal follows the way the filters go:
the active relationships of the context, their directions, the blank row for a key without a match.

Costs that grow with a dimension are avoided so:

- **A dimension much larger than the keys its facts hold** (`preview_eval_keyside.rs`): with at most a key for eight members, the filters are looked up at the row of each key, instead of being
  applied to every member.
- **A few rows follow their own keys** (`preview_eval_codemap.rs`): the whole map is made only when a scan reads it whole.
- **Sets of members stay codes** (`Tuples`, `preview_eval_tuples.rs`): `VALUES`, `FILTER`, `EXCEPT` of a column hold codes, and rows of values are made when something reads them.
- **`RELATED` and `LOOKUPVALUE`** read a table of the row of each value (`rows_of_codes`, `preview_eval_lookup.rs`).
- **A filter implied by another** is dropped (`without_implied`): the product of a lot, once the lot is chosen.

**Several members for one row.** Through a bridge, a many-to-many relationship or one filtered both ways, a key leads to a list of members (`preview_eval_fan.rs`, `Fan`). Keys with the same list
are one *class*. The facts are grouped by class, and each group is given to its members. The cells then share rows: **never make a total from such cells**. The entry says so (`SHARED_ROWS`). A
sixteenth of the keys is read first to tell whether classes cost less than a scan for each member.

Tests: `preview_eval_fan_tests.rs`, `preview_eval_bigdim_tests.rs`, `preview_eval_far_keys_tests.rs`, `preview_eval_key_kinds_tests.rs`.

### Lists of rows

"The 100 largest orders" is a `TOPN` over the rows of a table. `preview_eval_rowlist.rs` finds the few rows first and makes their columns after.

What it makes is **a smaller table that holds every row the selection can keep**. The selection then runs on it as on the whole table. So the order, the ties (all kept) and the blanks (first) are
decided in one place, and a way that keeps a row too many is still right.

- **A place for each value**: a number of 64 bits in the order of the values. Two values may share one, which only keeps a row more. Threads share the last place wanted, and zones past it are not
  read.
- **One key after the other.** The next key is read only for the rows that tie.
- **A page deep in the list** (`preview_eval_rowpage.rs`) is found by rank. A sample gives two places it lies between, one pass counts the rows before and lists those between. Rows equal on every
  key all stay.
- **The shown columns are read at the kept rows alone** (`preview_eval_shownrows.rs`, `preview_store_fewrows.rs`).
- **An expression that may fail** on a row left out is still the list's error. It is evaluated for every row first, or the list goes the general way.
- **The first groups of a grouping** in the order of its own columns are `preview_eval_leading.rs`, shared with the plan through the trait `Maker`: [The first rows of many
  groups](#the-first-rows-of-many-groups). The rows of the first values are found once and read alone (`preview_eval_fewrows.rs`).

Tests: `preview_eval_rowlist_tests.rs`, `preview_eval_leading_tests.rs`.

### Columns made of an expression

`LEFT(Sales[Order], 2)` or `HOUR(Sales[At])` has one answer for each different value of the column. `OfOne` (`preview_eval_ofone.rs`) computes it on the threads, from the value where it is stored:
a piece of a text is a piece of the stored one, and no text is made.

Only what is sure is computed. An error, a date joined to a text or a whole number past what a double holds is *no answer*, and the evaluator is asked for that value. Pieces of texts are cut by
`preview_eval_pieces.rs`, functions of values are the evaluator's.

The blocks above read such parts of an expression through it. `preview_eval_made.rs` tells when a column can be made so, and the plan
has [keys made in the question](#keys-made-in-the-question). Of two texts the store holds as one, the first row's spelling is kept.

Tests: `preview_eval_made_tests.rs`.

### Sorts and first values

A text's sort key is dear and large. The rules:

- **All rows are sorted in one place** (`crates/engine/src/preview_sort.rs`): `ORDER BY`, a visual's rows, the Data view. Sampled keys cut the rows into blocks of about 4,096 (`BLOCK`), and only
  the blocks being sorted hold their keys. Ties go by position. A sort that meets a NaN is done by comparisons.
- **A column is ranked once** and its ranks stay with it (`rank_table`, `preview_eval_ranks.rs`).
- **An end of the order does not rank the column.** `MIN`, `MAX`, `FIRSTNONBLANK` and the first names of a list look for the ends (`end_code`, `first_codes`). What was compared is counted: past
  twice the column's values, it is ranked.
- **Texts are compared by their letters first** (`letters_order` in `crates/collation/src/linguistic.rs`). `Bound` (`crates/collation/src/desktop.rs`) tells that most texts come after a given one
  without making their keys.
- **Rows already in order are not sorted** (`sort_by_keys`).

Tests: `preview_sort_tests.rs`, `preview_eval_ranks_tests.rs`.

### Whole numbers past a double

A double holds every whole number up to 2^53 only, and identifiers of 19 digits would become one. So a number that is no amount is one of two (`crates/engine/src/preview_whole.rs`):

- `V::Whole(i64)`: a whole number of 9·10^15 (`FROM`) or more, plus or minus;
- `V::Num(f64)`: a decimal number, or a smaller whole one.

An amount is `V::Cur`, in ten-thousandths, or `V::Large` past what 64 bits hold: both are exact.

`V::Num` does not say whether its number is whole by type. Where it matters, which is only past that size, the type of the expression tells (`Engine::is_whole`):

| Operation | Whole and whole | Whole and decimal |
|---|---|---|
| `+`, `-`, `*` | whole, exact | decimal |
| `/`, `DIVIDE` | decimal | decimal |
| `SUM`, `SUMX` | whole, added in 128 bits | decimal |
| `AVERAGE`, `AVERAGEX` | the exact sum, then divided | decimal |
| `=`, `<` | digit by digit | as doubles |

A variable has the type of its definition (`preview_eval_vartypes.rs`). A type that is not known counts as whole beside a `V::Whole`. A whole result past 64 bits is the nearest double
([G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23)).

New code that matches `V::Num` must ask itself what a `V::Whole` does there. Test: `preview_eval_whole_tests.rs`.

### Rows the roles keep

Under a role, a column is **replaced by a copy without the hidden rows** (`preview_eval_rls.rs`, `RowSet::segments_of` in `crates/scan/src/keep.rs`). It is made when the column is first read, once
for each set of rows, still compressed.

That is a choice of safety: everything that reads a column (dictionary, order, counts, `ALL`) would otherwise have to ask the role, and one that forgot would show a hidden row. Keep it so. Do not
turn it into a filter of each scan.

- A filter's conditions joined by `&&` are judged once for each value they read, else by blocks, else row by row.
- A condition that fails only for a row the others drop fails nothing.
- The filters are given 120 seconds together (`MAX_TOTAL`).
- Each set of roles has a store of kept results of its own.

Which rows a role keeps, several roles and the blank row are told at the head of the file. What is left to the plan: [Roles](#roles). Tests: `preview_eval_rls_tests.rs`,
`preview_eval_rls_large_tests.rs`.

## Forms the store answers whole

Some questions of a frame are one scan or one list for all its cells. The notes at the head of each file say what it takes; what it does not take, the plan does with its other operators. **Do not
recognise a wording here**: a form is told by what an operator is given.

### Measures computed for all the cells

| File (`preview_eval_….rs`) | What it answers |
|---|---|
| `_percell` | members folded by cell, from one scan by cell and member |
| `_members` | the key that stands for the members of a column; whether their sums add up exactly |
| `_onerow` | a row as a filter told by the code of its key (`FKind::Row`) |
| `_manyrows`, `_sets` | filters without a row, and values already added to a table; `EXCEPT` and `INTERSECT` by codes |
| `_cells` | the tables that an expression depends on (`tables_read`), and whether the model reads a source |

Tests: `preview_eval_cells_tests.rs`, `preview_eval_rowaxes_tests.rs`, `preview_eval_percell_tests.rs`, `preview_eval_customers_tests.rs`.

### Running totals and shifted periods

A count or an exact sum of a run of days is the difference of two running totals. Distinct counts and medians are not: `preview_eval_running.rs` adds and takes away the rows of each value, by the
days that differ from one cell to the next.

Tests: `preview_eval_periods_tests.rs`, `preview_eval_upto_tests.rs`.

### Ranks and places in a group

`preview_eval_within.rs` answers what the rows beside a value of their group give: `aggregate_beside`, `aggregate_beside_numbers`, `rows_of_members_within`.

Rows compared with a limit of their own group are one pass (`rows_between`, `sums_between` in `crates/scan/src/between.rs`). The limits are computed first, and no group of a value and a member is
made. Ranks and windows are the plan's own operators ([windows](#windows)).

Tests: `preview_eval_arranged_tests.rs`, `crates/scan/src/between.rs`.

### First rows of a visual

`preview_eval_first.rs` counts the rows of a long table or of an export without their values and makes the first 8,000 alone (`Near`), the rest when a reader goes past them; `_first_moved.rs`
does so for values of other days; `preview_columns.rs` keeps a large result as columns; `preview_window_rows.rs` finds a window far down, passing over the rows before it. The first rows of a query
are in [first rows and pages](#first-rows-and-pages).

### Measures nested deep

The plan calls itself for each level of an expression, and so does the judge.

- **Stack** (`preview_eval_stack.rs`): where less than 1 MiB is left (`LOW`), the next level runs on another part of 16 MiB, sixteen parts at most. What only looks at an expression
  (`walk`) goes on in its part down to half of that. Past the parts, or 4,096 nested measures
  (`MAX_MEASURE_DEPTH`), the measure is refused. A stack of fixed size, as in the browser, takes 300 levels.
- **Values** (`preview_eval_shared.rs`): in one filter context a measure is evaluated once. From four levels down (`DEEP`), a value is also kept by what its context holds.
- **Never kept**: an error, a value a random number made, a value that depends on the subtotal or the selected measure around it.
- **Questions about a measure** (which tables it reads, whether it is blank without rows) follow each measure once, not once for each path to it. A walk over an expression goes through `inside`
  (`preview_eval_once.rs`), which knows every form.

Test: `preview_eval_stack_tests.rs`.

## Kept results

The session keeps what depends on the model and its data alone (`Store` in `preview_eval_storage.rs`): grouped scans, lookup tables, combinations, `ALL` tables, distinct values, conditions,
iterators, folded members. `dax.clear_cache` empties it. It takes at most 2 GiB (`MAX_CACHE_BYTES`), less under a memory limit, and the largest scans go first.

The plan has no cache of its own: what it asks for is kept here.

### What the key of a result says

**A key must say all that its result depends on.** A stale answer is the worst fault a cache can have. Every kept result is under the model's hash and the data's generation (`Store::key`), and
each set of roles has its own store. Then:

| Kept | Its key |
|---|---|
| Grouped scans | aggregation, column, grouping columns, filters, relationships, codes asked for, terms of a product |
| Combinations numbered or listed | the table, how each column is read, filters, relationships |
| Lookup tables, members of a key | table, column, relationships (and filters, for members) |
| Conditions on a column | the condition compiled, the filters that reach its table |
| Distinct values | column, filters, relationships, with the blank row or not |
| Iterators, ranks, tables | the text, the measures' fingerprint, what is read around, filters, relationships |

- **Filters are compared by content** (`filter_fp`), never by address.
- **Relationships** are what the context changes of them (`RelKey`).
- **A result kept by the text of an expression** also carries a fingerprint of every measure, since a query may redefine one.
- **What the expression reads around it** is in the key (`around_text`): the grouping columns of `ISINSCOPE`, the filters `ALLSELECTED` restores, the subtotal, the calculation groups applied.
- **Only pure expressions are kept by text**: no clock, no user, no random value.
- **A query with columns of its own** shares nothing (`private`).
- **The grouping columns are those whose codes the scan groups by.** Months read through the dates of the sales are not the dates.

The dictionary's own tables (ranks, values by code) stay with the column and outlive `dax.clear_cache`; the rows of each code do not (`Derived::clear` in `preview_store.rs`).

Each new cache needs a test that changes what it depends on. Models: `storage_caches_follow_the_model_and_the_data`, `storage_caches_follow_the_clock_and_allselected`,
`storage_engine_keeps_no_result_across_redefined_measures`. `preview_eval_sequence_tests.rs` asks the queries of a model one after the other, nothing forgotten, against each asked alone.

Evaluations that run side by side borrow the store and give back what they add (`preview_eval_lent.rs`). What two of them need at once is made by one (`preview_making.rs`).

### Relationship indexes

A relationship has a map from the codes of one end to the codes of the other (`preview_eval_rels.rs`, `RelIndexes`). It costs a look at every key of the dimension, so the session keeps it, with
whether some key has no match and whether a column has a blank.

- They are kept by `dax.clear_cache`, as decoded columns are.
- All go when the model's hash or the data's generation changes.
- Each entry also names its two columns: one of the file by where it is there, any other by its address, and the entry then holds the column so that the address cannot be used again.
- Dense whole-number keys use a table (`build_ints`), the others a hash. Both give the same map.

What the measures say as a whole (their fingerprint, whether one uses `ALLSELECTED`) and the registry of tables and columns are kept the same way, by model hash. A query that defines measures,
tables or columns makes its own.

Tests: `preview_eval_rels_tests.rs`, `registry_follows_model_edits`.

### A kept scan that answers another question

A scan by date holds the sums by month. `preview_eval_refold.rs` looks for a kept scan before reading the table; [a slicer clicked again](memory-and-files.md#kept-from-one-click-edit-or-save-to-the-next) too.

- Each group of the kept scan must fall whole into one group asked for, and on one side of each filter. That is checked code by code, **never assumed** from the names of the columns.
- States that add up are folded: rows, exact sums, sums of doubles on one grid, ends, rows of each value. A distinct count keeps its own scan here, but for a subtotal, which merges bitmaps.
- The kept scan has at most a group for two rows, and four at most are tried.
- Kept scans are filed by aggregation, column, relationships and filters (`preview_eval_entries.rs`), so that a search does not look at all of them.
- The finer scan has to come first: the plan reads both at once ([Periods beside a number](#periods-beside-a-number)).

Tests: `preview_eval_refold_tests.rs`, `preview_eval_one_scan_tests.rs`.

### Rows that a page's filters keep

The visuals of a page share their slicers. A scan that filters notes which rows it kept, a bit each (`scan::Found`), and the next scan under the same filters reads the bits instead of the filters'
columns (`shared_rows`).

- The last eight sets are kept (`MAX_SHARED_ROWS`), for tables of 65,536 rows or more, when the memory left is sixteen times their size.
- After four sets that nobody asked for again (`MAX_UNREAD`), only filters met before are noted.
- Where one row in three or fewer is kept, the codes read there are held beside the bits (`KnownRows`).
- A scan that leaves blocks out has not found the rows: `Found` gives them only when every block was seen.

**A condition added to the filters of a scan goes through `PredSet::narrow`**, which lets go of the rows known. Without it the condition is lost, or the next visual takes the narrower rows for its
own.

Tests: `preview_eval_page_tests.rs`, `rows_noted_by_a_scan_filter_the_next_ones`.

### Facts of a column

What a question found of a whole column (its sum, average, median, ends, counts) stays true until the data change. It is kept as a *fact* and answers the next one
(`crates/engine/src/preview_facts.rs`, `preview_eval_facts.rs`).

- **With the data it is of.** A refresh, or a calculated column computed again, are other data without a fact. `dax.clear_cache` leaves facts.
- **Exact.** A fact is the very value the evaluation gave, noted once it ended well. An error or a text is never one.
- **Of every row.** Nothing is noted nor given under a role, over a DirectQuery table, or when a filter reaches the table.
- **Made behind** when the session is idle, given up as soon as a question comes, for columns of numbers with at most 1,048,576 values (`MOST_VALUES`). At most 24 answers a column (`MOST`).
- **Kept between sessions** beside the aggregations, in one small file read as hostile input ([What is kept on this computer](memory-and-files.md#what-is-kept-on-this-computer)). Those of a table that Power Query loaded are in the file of its rows. A one-shot command writes its facts before it ends (`Session::keep_what_was_found`).

**One column that tells another.** Every row with one id has the same name. `scan::told` (`crates/scan/src/tells.rs`) checks it in one pass, the first time such columns are grouped together. What
it finds, yes or no, is held with the data. The columns told are then read through the one that tells.

`BICRAFT_FACTS=0` has every question read its column. Tests: `preview_facts_tests.rs`.

### Work around a scan

On a small table most of the time is around the scan. `Plans` (`crates/engine/src/preview_plans.rs`) keeps the tree of each query found valid, by its text and the session's revision: 256 KiB of
texts, 16 KiB each. Any edit makes another revision. Under a server's model roles nothing is kept, since the names a caller may use are theirs. A query without definitions is validated beside the
model, not against a copy of it.

What depends on rows, filters or answers is never kept here. Tests: `preview_plans_tests.rs`, `queries_validate_the_same_without_a_copy_of_the_model`. The example `around_scan` of `bicraft-engine`
prints the time around each question's scans.

## Report-derived aggregations

BIcraft makes small pre-grouped copies of a large fact, chosen from what the report's visuals ask. A grouped scan is answered from one of them when it can be exactly. They add no table to the
model and are never written in the user's files.

Aggregation tables that a model declares itself are another subject: [their format](../formats/model-objects.md#aggregation-hits-2026-12-20).

### What a report needs

`crates/engine/src/aggs_derive.rs` reads the report and the model, never the data. Its result is deterministic. For each visual it gives a `Requirement`:

- **grain**: the columns grouped or filtered on, by the visual, its page, the report and the page's slicers;
- **values**: the columns under an aggregation, or read in an iterator over their table, with those whose spread is asked for (a median, a deviation);
- **distinct**: the columns whose values are counted, and the ones counted only where another column is not blank;
- **facts**: the tables aggregated, counted or iterated.

Measures are followed through the measures they read, to a depth of 32. A column only removed from the filters (`ALL`, `REMOVEFILTERS`) is no grain. When you add a DAX function, tell this file
whether its columns are read as values or as grain: a column missed only makes the fact answer.

### Which aggregations are chosen

`plan_fact` in `preview_eval_aggs.rs` maps the grain onto the fact's own columns: each code of a foreign key gets a **class**, the combination of the grain columns it leads to. Candidates are each
visual's grain, the union of each pair, and the union of all. They are taken by the rows they save, under these limits:

| Limit | Constant |
|---|---|
| no aggregation for a fact under 100,000 rows | `MIN_FACT_ROWS` |
| an aggregation has at most a tenth of the fact's rows | `MAX_FRACTION` |
| all of a fact's together, at most a quarter | `MAX_TOTAL_FRACTION` |
| 8 for a fact, and as many again for distinct counts | `MAX_AGGS` |
| 2^24 combinations of classes | `MAX_DENSE` |
| 1 GiB for a fact, a quarter of the memory budget when there is one | `MAX_JOB_BYTES` |

Each row holds the fact's rows, and for each value column its count, exact sum and ends. A distinct column has a bitmap of codes for each row. A spread column, or one of real numbers, has the rows
of each code when that stays small. The aggregations keep no sum of doubles and no sum of squares, though both would be exact.

### When an aggregation answers

`Engine::agg_entry` is asked before every grouped scan (`compute_with`). An aggregation covers the scan when:

1. it has every column that the scan filters or groups by, and the values asked for;
2. **each filter is constant on each class**: all the codes of a class allowed, or none;
3. **each grouping is constant on each class**.

The rows asked for are then whole rows of the aggregation, and counts, exact sums, ends, bitmaps and rows of each value add up. The check is made on the scan's own tables of codes, whatever the
relationships or the date functions: a set of dates is covered by months exactly when it is a union of months. The first candidate that can answer does; the smallest come first.

A scan with a mask by row, with limits by ids (`Limits`) or with numbers made for rows is left to the fact. So is a plain total of a value-encoded column, which the segments' statistics give.

### When they are built and dropped

A question never plans nor builds an aggregation. The fact answers, and a job on the background pool does the work when the session is idle. `BICRAFT_AGG_SYNC=1` builds in the foreground, for
tests only. `dax.aggregations` shows them, builds them or turns them off for the session; `BICRAFT_AGGREGATIONS=0` turns them off at first. `dax.clear_cache` keeps them: they are data.

New data or any edit of the model drops them all. A change of the report keeps those it still selects. When the job runs, what it holds and what is kept between sessions: [Aggregations: building
and keeping](memory-and-files.md#aggregations-building-and-keeping).

Tests: `preview_eval_aggs_tests.rs`. `background_work_is_free_without_aggregations` checks that a session without any pays nothing.

## Limits of a request

| Limit | Value | Constant |
|---|---|---|
| Rows of a table | 2 × 10^9 | `STORAGE_TABLE_ROWS` |
| Groups of one scan; past it, those the rows hold | 2^26, and 512 MiB of states | `MAX_GROUPS`, `MAX_ENTRY_BYTES` |
| Places of a histogram; past it, lists | 4 Mi | `MAX_HISTOGRAM` |
| Bitmaps of a distinct count; past it, lists | 64 MiB | `MAX_DENSE_DISTINCT_BYTES` |
| Codes of a set that become a grouping column | 8,192, or one for 8 rows | `MAX_SET_CARD`, `ROWS_PER_CODE` |
| Groups folded for one value | 16,384, or one for 8 rows | `MAX_FOLD` |
| Kept results of a session | 2 GiB | `MAX_CACHE_BYTES` |
| Combinations listed by a query | 50 M | `MAX_CANDIDATES` in `dax_query.rs` |
| Combinations of a visual, by the plan | 16 M | `MAX_HELD_CANDIDATES` |
| Rows that `GENERATESERIES` makes | 2 M | `MAX_TABLE_ROWS` in `preview_eval_tables.rs` |
| Work of a query, of a visual | 2 × 10^11, 4 × 10^8 visits | `MAX_WORK` in `dax_query.rs` and `preview_eval.rs` |
| Time of a visual | 5 s | `MAX_TIME` |

A *visit* is an expression evaluated in one row. A row read by a pass over a column counts for an eighth of one (`SCANNED_PER_VISIT`). A new loop counts its rows with `tick` or `tick_scan`, or a
question can run past its limit unseen.

A limit that chooses a way compares what each way would read, in rows of *this* table. A constant tuned on one star of sales is wrong elsewhere. Memory, time and cancellation: [Limits a question
lives under](#limits-a-question-lives-under).

## Looking at the store

### Query detail

`dax.evaluate {detail: true}` and the Performance analyzer list the requests made to the store, with their filters, rows, cache and time (`preview_eval_trace.rs`). The fields are in
[mcp.md](mcp.md#query-detail).

- The trace exists only while a caller asks for it. Without one, a hook is a test of an empty option and allocates nothing.
- A request made inside another counts once, in its parent.
- A new kind of request gets a `Kind`, and a begin and an end around it, on every way out.

Test: `preview_eval_trace_tests.rs` checks the structure, never a duration.

### Tests of the store

| Test | What it guards |
|---|---|
| `storage_engine_matches_*` | the bench's queries against the judge, on clean and dirty data |
| `storage_fuzz_matches_the_reference_evaluator` | random queries, forgetting everything between two and keeping it |
| `preview_eval_same_tests.rs` | one random question by every way, each turned off in turn: values, order and errors must agree |
| `preview_eval_edges_tests.rs` | families of queries that differ by one thing; `no_edge_reads_the_facts_once_per_cell` counts the readings |
| `crates/scan/src/seams_tests.rs` | the kernels against plain loops, their cuts drawn at random |
| `crates/engine/tests/work_counts` | blocks, values and rows read by some sixty questions, against a reviewed file |

A failure prints its seed and the query shrunk. `BICRAFT_FUZZ_SEED` and `BICRAFT_FUZZ_CASES` ask it again, or more.

A new way needs a comparison with the judge, and a count that says it was taken: without the count, a way nobody takes passes every test. Its sizes are seams ([Loop cuts
drawn at random](#loop-cuts-drawn-at-random)).

### Micro-benches

They build their data in memory and are ignored by the ordinary run:

| What | Command |
|---|---|
| Kernels | `cargo test --release -p bicraft-scan micro -- --ignored --nocapture` |
| Grouped sums, one thread and all | `cargo test --release -p bicraft-scan kernel_micro -- --ignored --nocapture` |
| The pool | `cargo test --release -p bicraft-scan pool_ -- --ignored --nocapture` |
| A star of sales, by query | `cargo test --release -p bicraft-engine storage_micro -- --ignored --nocapture` |
| A big dimension, skewed keys | `cargo test --release -p bicraft-engine variant_micro -- --ignored --nocapture` |
| What a query costs before it reads | `cargo test --release -p bicraft-engine query_overhead_micro -- --ignored --nocapture` |
| Families of edges | `BICRAFT_REAL_LIMITS=1 cargo test --release -p bicraft-engine edges_micro -- --ignored --nocapture` |

`BICRAFT_MICRO_ROWS` sets the rows, `BICRAFT_MICRO_ONLY` the queries of the last ones (`BICRAFT_EDGES_ONLY` for the edges). `BICRAFT_MICRO_SORT=1` sorts the sales as a segment of a real file is,
with long runs. Compile the engine's with `BICRAFT_REAL_LIMITS=1`, or they measure the lowered limits of the tests.

Look at a gain on data unlike the star too, and at the worst query, not the median. Compare two builds run by turns on a quiet machine. A sum or a statistic made when a column is read is a
precomputation: say so, and do not call it a faster scan. The full bench and its method: [benchmarks.md](../benchmarks.md).

The story and the measures: [evaluating by blocks](../history/batch-evaluation.md), [the store](../history/storage-engine.md), [what the old modules know](../history/engine-ideas.md), [the cuts one by one](../history/seams.md), [the tests of the old evaluator](../history/evaluator-tests.md).
