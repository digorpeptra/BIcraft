# Evaluating any question by blocks

Design and prototype, 2026-12-26 ([G868](gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)). Nothing here is on by default. The present way is described in
[storage-engine.md](storage-engine.md).

## Where the evaluator goes one by one, and why

The column store is asked for sums, counts and groupings, and answers by blocks on every core. What surrounds these requests is an
interpreter: `Engine::scalar` gives one value for one row context and one filter context, `Engine::table` one table for one filter
context. So a question goes one by one wherever an expression depends on a row or a cell:

| Where | What is done for each | Why |
|---|---|---|
| `each_scalar`, `each_with` | an expression in each row of a table | a row context is one row (`RowB`) |
| `rows_kept` | the condition of a `FILTER` | the same |
| `groupby`, `summarize` | a table of its rows, then each expression, for each group | `CURRENTGROUP` is a table |
| `rankx`, `window_scalar` | the table ranked among, sorted or read again | a rank is asked for one row |
| `summarize_columns_eval` | each measure in each combination that no form recognises | a filter context is one cell (`FCtx`) |
| `calc_ctx`, `transitioned` | a filter context for each member of an iterator | the same |

About sixty modules (`preview_eval_*.rs`) recognise an expression at one of these places and answer it otherwise. Each knows its own wordings and has its
own edges. The cost is not the interpreter's alone: what one form computes cannot be handed to another as columns, so two recognised pieces put
together are often a third form, recognised by nobody.

## The idea the design is built on

**A measure evaluated in each cell is a dependent subquery.** The general unnesting of Neumann and Kemper
([Unnesting Arbitrary Queries](https://btw-2015.informatik.uni-hamburg.de/res/proceedings/Hauptband/Wiss/Neumann-Unnesting_Arbitrary_Querie.pdf), BTW 2015) evaluates such
a subquery once for the *set* of different values it depends on, then joins its results back. In DAX all that an expression can depend on is known: the
columns of its row contexts, its variables, and its filter context. So the unit of evaluation is no longer a row or a cell but a **frame**:

- a frame has `n` rows (cells of a visual, members of an iterator, rows of a table); the row's number is the cell's number;
- its **row context** is columns of values, each `n` long; the frame an iterator is in is its parent, reached by one column of row numbers;
- its **filter context** is a common part, one `FCtx` for all its rows, and **columns of codes**: "column `Product[Color]` is this row's code".
  A context transition adds such columns. `CALCULATE` changes the common part, or removes a column of codes;
- its variables are columns, or tables with a column saying whose row each of their rows is.

An expression is translated once, from the tree the parser gives and the model's names, into operators; each is run once for the whole frame. An
expression with an operator the plan lacks is refused at translation, before any data is read, and goes to the evaluator whole.

### Operators

| Operator | Does | DAX that becomes it |
|---|---|---|
| read | rows of a table under the common filters, as row numbers; columns are read by code, when an operation asks | a table's name, `VALUES`, `ALL` |
| compute | a function of columns, by value of the dictionary where that is less work, else by row | every scalar function, `IF`, `SWITCH`, `&&` |
| look up | a column through many-to-one relationships, as a table from code to code | `RELATED`, a column of another table in a grouping |
| group | an aggregation by columns of codes, one scan | `SUM` in a cell, a measure for each member, `GROUPBY`, `SUMMARIZE` |
| narrow | the different values of what an expression depends on, and each row's place among them | any iterator inside a cell |
| join | rows of a frame with rows of a table, by equal keys, then by a condition | `FILTER` with a value of the cell, `EARLIER`, `KEEPFILTERS(x > m)` |
| order | rows by keys within groups: places, first ones, running aggregation | `RANK`, `ROWNUMBER`, `RANKX`, `TOPN`, `COUNTROWS(FILTER(t, v > EARLIER(v)))` |
| choose | rows kept by a truth | `FILTER`, a measure's blank rows |

### Pages and lists

Rules of step 6, each chosen from the inputs of an operator, none from a wording (`preview_eval_batch_pages.rs`, `_rows.rs`):

- **The first rows before the columns.** `TOPN` over columns made of a table's rows orders the rows of the table: the store finds those that hold the first ones (`rows_in_order`, the code of `rowlist`), and what makes the columns
  makes them for these alone. It goes beneath variables, `CALCULATETABLE`, `FILTER` and any number of `SELECTCOLUMNS`, as long as the columns made cannot fail: a list whose hundredth million row is an error is an error.
- **A page is the last rows of the first ones.** Under an order that is the opposite of the one around it, the rows before the page are counted, not kept (`rowpage`).
- **One key after the other.** Elsewhere the first key says which rows are surely in, which surely out, and which tie at the last place; the next key is read for these alone. The rows equal to the last one are kept, as `TOPN` asks. This is where the
  losers of a ranking leave before the sort (Lindner et al., below). Of many texts, the first ones are looked for without making the order of all.
- **A few rows are read alone.** A column asked for in fewer than one row in sixteen of its table is read there, and a relationship is followed from these rows' keys.
- **The values an order does not read are made for the rows it keeps.** Over the cells of a visual, the value of the first key is made for all, the others for the cells left. Only where no cell can be left out for its blanks, and where the others are
  aggregations, which hide no error.
- **What is the same for every cell is done once.** A condition on a table's rows that does not depend on the cell is judged once a row, then the rows are dealt out, or counted by the store under a filter by row. A filter whose value is one for all the
  rows (`T[c] = one`) is a filter of the store.
- **Limits before rows.** An aggregation under a condition that compares a column with a value of the cell (`x > mean`) is a join of the cells with the rows they see. Where a row is seen from one cell at most, the limits of each cell are
  written down first and one pass tests each row against its own (`rows_between`, the code of `within`).
- **Has it a row?** Whether an aggregation under filters is blank, or a count is beside zero, asks for no value: the keys that the facts hold answer for every member (`with_rows`), however the condition is written (`ISBLANK`, `NOT`, `= 0`,
  `ISEMPTY`).
- **A condition on one column of a table is a filter by its codes** (`kept_by_codes`), judged once a value, so that the rows need not be listed to be filtered, ordered or paged.
- **The sums of a visual's cells in one scan**: the plan knows them all before it asks for the first (`prefetch_sums`). Only where there is a grouping, and each
  column's values are looked up by their code and all fit the first-level cache (4,096): else one scan for each column is faster.
- **A row is the code of its key**, and the codes of the keys of the tables it leads to. When `CALCULATE` takes the key away and leaves other columns of the row, these become filters of their own.

### A filter stays a condition

Filters whose value differs by cell, or that are rows of a table, make no pair of a row and a cell (2026-12-26, `preview_eval_batch_filters.rs`, `_places.rs`, `_stream.rs`). Each rule is chosen from the inputs of an operator, none from a wording:

- **Rows of a table as conditions.** `FILTER(Sales, …)` given to `CALCULATE`, counted or added up, held by a variable or inside another `FILTER`, is a filter that says the same, where what reads the rows reads their table alone. What does not depend on the cell is
  judged once, by value of a column or by row; what compares a column with a value of the cell stays that comparison, its value being computed under the cell's own filters. Elsewhere (members of another table, a filter taken away further in) the rows are lists, as before.
- **A comparison is a run of places** in the order of its column: `x > w` keeps those after `w`. One scan by the column compared answers every cell, each adding the groups between two places; a day set beside the days shown is the same question. Only where the
  groups are no more than the rows. Of a scan that numbers the combinations rows hold, a cell goes through those there are, not through each place of its list, where that saves looking at many. A column of at most 256 values is always grouped by, its values kept being a list.
- **Values that no list tells apart are one group.** The days between two ends of the lists asked for (the last 90 days of each month) are one stretch: the scan groups by stretch, not by day, where the groups by each value would leave the processor's cache and the stretches are at most half as many (`Lists::stretches`, `_lists_store.rs`).
- **Rows that lead to several members are told by their classes**: what a cell asks of such a column, a member or a condition, is the set of classes that have one, and the classes are runs of the places of their key.
- **One pass that deals the rows out**, where the values compared are too many to group by (`row_blocks`): a row belongs to a group of cells, by the columns it leads to one value of and its class; the limits of each of these cells tell which take it. A cell is a sum, a
  count and two ends for each thread; nothing is as long as the table. An expression of one column of rows that lead to several members goes the same way, computed once for each value.
- **Few different values** are each a filter of a scan: at once for two, and up to 64 where nothing above applies. A condition of another kind (texts, several columns) is the list of the values it keeps.
- **A condition on a column that a cell has one value of** is settled by that value: the cell sees its rows, or none.
- **The values of a column in each cell** are the combinations the store lists, less those that no row holds; how many they are is a distinct count. Of a small table, or a column whose rows nearly each have a value of their own (the days of a calendar), the rows are read instead.
- **A number of the member's own beside one of the cell's** (`FILTER(VALUES(c), [first day] >= start)`): the first is made once a member, and the members are counted from the rows whose member's number is within the cell's limits.
- **A frame is told apart by what reaches the tables read.** A last day by month and by product is one for each month: columns whose filters do not reach the calendar, or that `ALL` takes away, make no row of their own.
- **One value filters as it reads**: a card is not a grouping by the columns of its slicers.

### What DAX asks of them

- **`ALL`, `REMOVEFILTERS`, `ALLEXCEPT`** act on the common part and drop the columns of codes they name. **`KEEPFILTERS`** drops none. A filter argument that
  depends on no row is the evaluator's own (`calc_ctx`), so relationships, date tables, `USERELATIONSHIP` and
  `CROSSFILTER` need no second definition. A filter that depends on the row (`x > m`) makes the aggregation a join of the cell with the rows it sees.
- **A filter that keeps several values for each cell** (the days of a period, the members a condition keeps, a table given to `CALCULATE`) is a **list of values**, below.
- **`ALLSELECTED`** is the common part of the visual's cells. In the rows of an iterator it goes back to the filters around the innermost one and to its rows, as lists: a frame made by an iterator whose expression
  may ask for them remembers both.
  `FILTER(ALLSELECTED(T[c]), T[c] <= x)`, outside any iterator, is two filters: the values shown, one filter for every cell, and the condition, which is the one of `FILTER(ALL(T[c]), …)` (`condition_on`, 2026-12-28, G927). It was a table for each cell, every value
  compared with that of every cell: 2.4 to 5.5 s for a running total over calendars of 12,000 to 18,000 days.
- **Variables** are evaluated where they are defined, in the frame of that place, once, whoever reads them.
- **Blanks** are a value of each column; code 0 is the blank and the unmatched row, as in the store.
- **Types.** The seven kinds of values are kept as they are. A column of one kind of number is an array, whole numbers past 2^53 among them; anything else is a list of values. The operators are the evaluator's functions.
  Where a type that only the expression tells changes a result (whole numbers whose sum passes 2^53, a Currency beside a decimal number without a fraction), it is told at translation, by the evaluator's own rules, and the
  operator has it: an iterator knows whether it adds whole numbers, an operator of arithmetic the types of its sides.
- **Sums** are the exact ones of `bicraft-scan` (`RealSum`, 128 bits for Currency), which do not depend on order or threads.
- **Errors** are carried beside the values, each different one once, with its text. A function reads its arguments in the evaluator's order and none that the evaluator would not read, so a branch not taken, `IFERROR`, `COALESCE` or a blank text
  drop the errors of the others. The error of a column is that of its table; the error of a table, or of a filter of `CALCULATE`, is that of each row that reads it. Where several rows of a table are errors the first is told, in the order in which the
  evaluator reads them, which the tables carry with them (`_order.rs`) and nothing else asks for. One that reaches the answer is the answer.
- **Refusals** come before any data is read, as far as the relationships and the filters tell them (`_early.rs`).

### Lists of values

A filter context has a third kind of part beside the common one and the columns of codes: a column of which each row of the frame sees *several* values. Each different list is held once, as runs of places in the order of the
column's values, and a row has the number of its list. A period, `FILTER(ALL('Date'[Date]), 'Date'[Date] <= MAX('Date'[Date]))`, `TOPN(5, VALUES(…), [S])`, `TREATAS(VALUES(…), …)` and a boolean condition on several values are all
one: the argument is translated as a table, evaluated in the frame, and its rows become lists. No name of function is looked for.

- **An aggregation** under lists asks the store for one scan by the listed column and by the columns of codes, then adds the groups of each cell's list: a difference of two running totals where sums are exact, else the totals carried from a
  list to the next that begins alike, else the groups one after another (`preview_eval_batch_lists_store.rs`). A list that holds few of the values filters the scan. A column the rows do not lead to one value of is asked list by list, each a filter.
- **Rows** seen under lists (a table's name, `VALUES`) take a row of the frame for each value, and are joined as under columns of codes.
- **A filter on the same column** meets the list there: one value or one list for a column, never two. A day set beside a condition on the month is therefore never read without it, which is what
  [G822](history/gaps-done.md#g822-a-year-to-date-under-other-days-shows-a-month-that-the-reference-leaves-blank-2026-12-26-closed-2026-12-26) was; and days are found from the calendar's *rows* under every filter, which is what
  [G858](history/gaps-done.md#g858-the-first-or-last-day-with-rows-is-looked-for-on-the-calendar-rows-of-other-cells-2026-12-26-closed-2026-12-26) was.

### Dates

A function of dates is a table: from the lists of days its first argument gives (`VALUES` of the column under the cell's filters, or another function), it makes a list for each *different* one by the evaluator's arithmetic over
days (`moved_dates`, `period_from`, `period_around`). `TOTALYTD` and its like are the `CALCULATE` they stand for. Twelve months by 5,000 products are twelve lists.

### Subtotals

`SUMMARIZECOLUMNS` is a frame for each level: its filter context lacks the columns the level rolls up, and tells which columns the cells are told by, which is all that `ISINSCOPE` reads. The levels' rows come one after the other. A measure is thus asked
again at each level, so one that does not add up (a distinct count, an average of customers) needs no rule; its *scans* are added up from the finer level's by the store where the aggregation allows it. `SUMMARIZE` with `ROLLUP` is
a grouping for each level.

### Calculation groups

In a model that has some, a reference to a measure is a node: the measure's expression and that of each item, translated once whoever refers to it, `SELECTEDMEASURE()` being the node itself. When a frame reaches it, the item of each row is read from the filter
context (one value of the item column, several, none), the rows are parted by it, and each part is evaluated with its group marked as applied. A filter set on the group's column takes the mark away, as in the evaluator (sideways
recursion). An item the plan cannot translate refuses the question only when a row is under it. The type of a measure decides some sums (Currency beside a decimal number, a blank amount plus one): where the
items could change it, it is told while running, for the items each row is under.

### Rows as filters

A row of a table, in a context transition, or a table's rows given to `CALCULATE` filter the table and each table they lead to: a column of codes or a list on the key of each, marked with the rows they come from. Where these rows' own table is read, the
others say nothing more and are left out: a filter knows which rows it was made of, one set or several that met, and whether something else left some out. A table without a key has its rows held as they are; what reads the table starts from them. Where a filter takes the key of such a row away and leaves other columns of its table, the
row becomes a filter on each of these. Two such filters of one table are one list, which still is of rows and names each of their tables: the filters that rows are on relationships themselves are kept beside, idle, and come back where another relationship is used beneath. The blank row of a table related one to one leads to the rows without a match of the other as well,
by the evaluator's own rule. For a row without a match across a one-to-one relationship, in a context transition, the plan goes by the general evaluator's rule, where the engine as it is may have another answer ([G893](gaps-open.md#g893-the-rows-of-a-table-related-one-to-one-turned-into-filters-the-storage-engine-and-the-general-evaluator-disagree-2026-12-26)).

**Rows kept by conditions are not listed** (2026-12-26, `preview_eval_batch_filters.rs`). `CALCULATE(m, FILTER(Sales, …))`, where the condition reads the row alone and the measure reads `Sales` alone, is the measure under a filter that the scan judges, block by block, before it adds. Each condition is judged against the
context around `CALCULATE`, never among the rows another filter, or a `FILTER` inside, keeps; two filters of rows of one table that meet stay rows of that table. **One operator does it since 2026-12-27** (two branches had each made one), whether the rows
are given to `CALCULATE`, counted or iterated over, held by a variable, or kept by several `FILTER`s: a condition that no cell changes is a filter by value or, where it reads several columns, a mask the store judges whole on its vectors; a column compared with a value of the
cell stays such a comparison, which one pass over the rows, or the lists of a column of few values, answers (`preview_eval_batch_places.rs`: the values after `w` are a run of places in the order of the column, so one scan by that column answers every cell).

### Expressions of rows, and numbers

- **An expression that reads its row alone is asked of the store whole** (`preview_eval_batch_expressions.rs`): `SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))` is one scan, from the columns to the sums of every cell, and no array as long as the table is made between them. Not where a variable, a measure or an
  aggregation is in it, nor where a function reads a column of texts nearly all different: the plan's own functions of texts are better there.
- **Numbers by arrays of one type** (`preview_eval_batch_numbers.rs`): what is left to the plan of arithmetic, comparisons, `IF`, `&&` and `||` between decimal numbers and truths is computed 1,024 rows at a time on arrays of doubles. A block with anything else in it (a whole number past 2^53, an error) is computed as before.
- **The least and the greatest of each member** are read by rank, on every thread, whatever the number of members.

**A column of the table whose rows are the filter is added up by these rows** (2026-12-27), and the lists of a filter are made when something reads them: the rows of each group of `SUMMARIZE` cost no list of a million keys.

### Filters that lose a column

A filter on several columns keeps the rows it was made of. When `ALL` or a further argument takes one of its columns away, what is left is the filter on the others, made for all the cells at once: a list's combinations without that column, or, of rows, the rows
that are the same on what stays. A filter where several met remembers each (`Part`), and gives back those that the removal does not touch.

### Windows

`OFFSET`, `INDEX`, `WINDOW`, `RANK` and `ROWNUMBER` (`preview_eval_batch_windows.rs` plans them, `preview_eval_batch_window.rs` runs them) are one operator: the relation is a table of the plan, its rows are numbered once by part and order, and each row of the frame finds its own place there, by its row or, in a filter argument, by what
its filters leave of the relation's columns. What it gets is a range of places, so a window never makes a pair before it knows how many there are. As a filter, the range is rows like any others. Rows that tie follow the order of the relation, as in the evaluator.

### `SUMMARIZE` of any rows

A group is its rows. Where the expressions read the table's own columns alone, the values of the grouping columns say the same and the store adds up (above, *Subtotals*); each expression is looked at by itself, so one that reads something else does not slow the others. Otherwise the rows of each group are a table of the plan
given as a filter, and the grouping columns a row (`T::Summed`). A `ROLLUP` keeps the level of each row while another function reads the table: the reader sees one row for each value of the columns it reads, and rows come by the place where the
rows first have each value, the last column first, as in the evaluator.

### One row at a time

What an operator cannot do for all the rows of a frame at once is asked of each different row, inside the plan (`preview_eval_batch_single.rs`), never of the evaluator:

1. the frame is reduced to the rows that differ in what the expression reads;
2. rows that share the table given as a filter, or the same rows of a table without a key, are asked together, that filter being then one of the store's;
3. what is left is a frame of one row, whose filters are all common ones. The operators are the same; only how a filter is held changes. A row alone that is refused refuses the question: nothing is tried twice.

The tables that `CALCULATE` is given are made once for all the rows, then dealt out. What one part made is let go before the next, so memory is that of one part and of the answer; a cancellation and the time are looked at in each. **It is right, and slow where the cells are many**: a scan or more for each.
What goes there is listed in [G923](gaps-open.md#g923-what-the-plan-by-blocks-asks-a-row-at-a-time-2026-12-27). None of the 880 questions of reports does.

### What stays with the evaluator

**Of what is drawn at random, nothing** (2026-12-27, branch `claude/no-question-refused`): the five first causes of the list that was here are operators of the plan, or are asked [one row at a time](#one-row-at-a-time). Of the questions of reports, nothing either. The figures are [below](#no-question-refused-2026-12-27).

Still refused at translation, seen in no report and not drawn:

1. `NONVISUAL`, `DETAILROWS`, the functions of a parent's path, `INFO`, `RAND`, financial functions;
2. whole models over DirectQuery, with tables the query defines; visual calculations;
3. functions of dates over a calendar the model defines, a column read through its variation, `RANKX` in an order or `PARALLELPERIOD` by an interval that is not constant or known, expressions nested more than 96 deep;
4. what is written where a function does not take it (`SUMMARIZE` by an expression, `IN` something other than a table): the evaluator tells the error.

A question alone that needs more than 134 million pairs of a row and a cell at once is given up, as said below.

### Memory, cancellation, roles, caches

- An operator reserves its columns against the query's memory (`charge_bytes`) before it makes them, counts its rows as work, and looks for a cancellation and the time between blocks.
- **No pair of a row and a cell is written where the rows can be added as they are read** (`preview_eval_batch_stream.rs`): a row belongs to a group of cells, by the columns it leads to one value of and by the class of members it leads to
  several of; the limits of each of these cells tell which take it.
- A join says how many rows it will give before it makes them. Past 16 million (some 400 MB with what is made of them) its cells are taken a part at a time, whatever is computed from it, and what was remembered for a part is let go with it. The plan
  gives up past 134 million for one cell alone, or for a table that the query itself returns.
- Roles take hidden rows out of the columns before anybody reads them, and a plan reads rows only through the store: it sees what the store shows ([rows that lead to several members](#rows-that-lead-to-several-members), Roles).
- Grouped scans go through the store, with its cache and its keys. A plan keeps nothing else between two questions.

## What research offers, and what it gives here

Sizes: 1 M to 100 M rows, 2 to 16 threads, no `unsafe`, the browser too. "Measure" is what would prove the idea *here*.

| Idea | Source | Here | Measure |
|---|---|---|---|
| **General unnesting** | Neumann, Kemper, BTW 2015 (above) | **The base.** Every measure in a cell and every iterator with a context transition is one | time by number of members: flat until the scan is no longer the cost |
| **Vectors, not compiled code** | [Kersten et al., VLDB 2018](https://ir.cwi.nl/pub/28470/28470.pdf) | **The base.** The two are close; code made at run time needs `unsafe` and does not exist in the browser | instructions a row beside `preview_eval_vectors.rs` |
| **Working on codes** | [Abadi et al., SIGMOD 2006](https://15721.courses.cs.cmu.edu/spring2016/papers/abadi-sigmod2006.pdf) | **The base.** A function of a text costs one call a *different* text, a grouping by it none; runs are already used by the scans | time of `UPPER` by number of different texts |
| **Late reading** | [Abadi et al., ICDE 2007](https://dspace.mit.edu/handle/1721.1/34929) | **The base.** A column is row numbers and a dictionary until its values are asked | bytes read for the first rows of a list |
| **Windows by sorting once, then running over it** | [Leis et al., VLDB 2015](https://www.vldb.org/pvldb/vol8/p1058-leis.pdf) | **The base** of ranks; also serves conditions like `v > EARLIER(v)`, which SQL engines run as a join of every pair | time by rows of a group: n log n |
| **Morsels** | [Leis et al., SIGMOD 2014](https://15721.courses.cs.cmu.edu/spring2016/papers/p743-leis.pdf) | Second. The pool deals tasks of 65,536 rows already; what is missing is several operators over one morsel, which saves memory passes | bytes held, and 1 against 4 threads |
| **Filters passed across a join** | in the store already (`keep.rs`, `keyside`) | Second: the join operator should pass its keys to the scan it reads from | rows read by a join that keeps few |
| **One scan for a page** | [Zukowski et al., VLDB 2007](https://ir.cwi.nl/pub/25534) | Second, and better than there: measures of a visual ask the *same* grouping, known from the plan | scans for a visual of 30 measures |
| **Grouping and sorting past memory** | [Kuiper et al., ICDE 2024](https://duckdb.org/library/robust-external-hash-aggregation/) | Third. At 100 M rows 4 bytes a row are 400 MB: needed under a memory cap, not before | the same answer under a tenth of the memory |
| **Plans corrected while they run** | our own small form | In part: an operator knows its input's real size when it starts, and chooses by it (by value or by row, sort or table). Changing the order of joins is not worth it: a model says the joins | worst case over best for one operator |
| **Unnesting from the top, in one pass** | [Neumann, 2024](https://arxiv.org/abs/2412.04294v1), with its proof | **The base**, with the first row: a frame inside a frame (a measure with an `IF` for each member, inside a cell) is one set of values, not one set for each level | time by depth of iterators, and the same value written with and without `IF` |
| **Losers of a ranking left out early** | [Lindner et al., VLDB 2026](https://www.vldb.org/pvldb/vol19/p3525-lindner.pdf) | **First of the new ones.** A condition that stays false once it is false (a rank up to `k`) goes into *order*: a heap of the first `k` for each group and thread before the sort, again when the threads' parts are merged, then a stop. Rows equal to the `k`th are kept, since `TOPN` and `RANKX` give them all | rows sorted, by `k` and by rows of a group |
| **First groups without every total** | [Siddiqui et al., VLDB 2023](https://www.vldb.org/pvldb/vol17/p644-siddiqui.pdf) | Second: `TOPN` by a measure over far more groups than the processor's cache holds. Candidates first, exact totals for them alone. Only where a total can but grow: `COUNTROWS`, `MAX`, a `SUM` whose column has no negative number (the store knows its smallest value) | 100 to 10 M groups, even and uneven |
| **One number for a text through a whole question** | [Afroozeh, CWI 2025](https://homepages.cwi.nl/~boncz/msc/2025-OmidAfroozeh.pdf) | Second. Columns of the model have it; texts *made* by an expression (`LEFT`, `FORMAT`, `&`) do not: number them as they are made, so that grouping and joining them compares numbers. A bound on different texts, past which it stops: with nearly as many texts as rows it costs more than it gives | time by number of different texts, up to one a row |
| **Which filter is worth passing** | [Qiao et al., VLDB 2026](https://www.vldb.org/pvldb/vol19/p1278-qiao.pdf) | Third, a refinement of "Filters passed across a join": smallest and largest key first, which skips whole blocks, then the set of keys, and the choice made while running. A modest gain by its authors' own figures; what it brings is regular times | worst case over best, by share of rows kept |
| **Small blocks put together** | [Qiao, Zhang, SIGMOD 2025](https://duckdb.org/library/data-chunk-compaction/) | Third, with the morsels: after a filter or a join that keeps few rows, join the lists of rows kept rather than copy the columns | instructions a row by share of rows kept |
| **One table of groups for all threads** | [Xue, Marcus, 2025](https://arxiv.org/html/2505.04153v2) | Later. Shown on 24 to 80 cores, and a table that must grow costs much; codes already give most groupings their number | 1, 4 and 16 threads, 1 M groups |
| **Joins of several tables at once** | [Freitag et al., VLDB 2020](https://www.vldb.org/pvldb/vol13/p1891-freitag.pdf) | **No.** They help cycles and growing joins; a model is a tree of many-to-one relationships | — |
| **Compiled pipelines** | the same VLDB 2018 paper | **No**, for the reasons above | — |

**What DAX allows and SQL does not.** The relationships are declared, so a join is a table from code to code made once and kept. A dictionary is shared by every use
of a column, so equal codes are equal values and `EARLIER` compares codes. All that a subquery can depend on is a closed list, so *every* one can be unnested, with no
rule for a hard case. And a measure is named: the same measure in the same frame is computed once, whoever asks.

**Order they can come in**: unnesting, codes, late reading and sorted windows together, since each is useless alone; then operators over one morsel; then one scan for the measures of a frame; last, the disk.

**Where the ideas of 2023 to 2026 come in** (added on 2026-12-26). Nested frames in one pass belong to the first step. Then, one at a time: losers of a ranking left out early; numbers for
texts made by an expression; first groups without every total; the choice of filters; small blocks, with the morsels. The papers were read in part, for their
ideas; no code is taken. **No gain is known here yet**: each is measured before and after, on at least three unlike sets of data, with the
questions it could slow down, and is dropped if it does not pay.

**Questions that must be in the proof.** A study of 667 million statements sent by BI tools ([Szlang et al., VLDB 2025](https://www.vldb.org/pvldb/vol18/p5126-bress.pdf)) finds about half of the
processor time in reading and filtering, and conditions, parts of dates, texts and deep expressions far more common than in the usual benchmarks.
The questions composed at random must hold them in like shares: nested `IF`, years and months of dates, texts, expressions deeper than ten.

## The prototype

`crates/engine/src/preview_eval_batch*.rs`, some 19,000 lines without the tests since the steps were joined, behind an internal switch, off: `BICRAFT_BATCH=1`, or a test's own. It runs one operator after another
over whole columns, each on the worker pool: no pipeline of morsels, which costs memory. It takes a whole
`EVALUATE` with its variables, or none of it. First three families: texts and moments transformed by row then grouped; ranks and first rows within
groups; a measure for each member of a group. Since step 7's first part, also what a report asks most: subtotals, dates, calculation groups, `ALLSELECTED` in an iterator, rows as filters. No wording is recognised as such: what looks like one, a running aggregation for `v > EARLIER(v)` or the pairs of cell and member read
from the facts, is an operator's choice of how to run, made from its inputs, and serves every expression that has them.

**Its answers.** The reference is the general evaluator. Queries are drawn at random over models drawn at random: blanks, texts that differ by case, dates outside the calendar, snowflakes, many-to-many and two-way
relationships, filters of every kind. On the final code, 21 seeds of 2,400 queries, 50,400 in all: 89 % taken by the plan, no answer unlike the reference's. Eight kinds of faults were found on the way, one of them in the first run of twenty seeds on
what was thought final: the queries that showed them are kept in `faults_found_stay_corrected`. The comparisons also found a wrong answer of the engine itself
([G869](history/gaps-done.md#g869-a-renamed-column-of-the-model-is-read-from-the-wrong-row-2026-12-26-closed-2026-12-26)).

**An expression of values is computed whole, by blocks of 1,024 rows** (step 3, `preview_eval_batch_text.rs` and `preview_eval_batch_blocks.rs`), not one operator after another over whole columns: see [Texts](#step-3-texts-2026-12-26).

**What it refuses** of those draws, 11 %: a column that rows lead to several values of, through a many-to-many or two-way relationship (46 % of the refusals); an error in a value, read or not (39 %); the empty table of a
`GENERATE`; the rest is rare. Whole models: calculation groups, roles, DirectQuery, tables defined by the query. (Of the prototype. Since step 5 the first, the third and roles are no longer refused.)

### Rows that lead to several members

Step 5 (2026-12-26). `preview_eval_batch_bridge.rs`. A filter reaches a table by its relationships, whatever they are; what differs is how many members of the filtered column a row leads to.
What Power BI documents ([model relationships](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand)): filters of several tables are joined by *and*; a relationship with a one side
adds a blank row for the keys that have no match, one without does not and joins by equal keys alone; both sides of a one-to-one relationship may have such a row; `RELATED` does not cross a relationship without a one side.
What the comparisons with the general evaluator settled is marked "compared".

| Relationship from the table read | A row leads to | A row without a match | The blank row of the table read is seen under |
|---|---|---|---|
| many-to-one | one member, by a table from code to code | the blank member, if the other side shows its blank row | the blank member alone |
| one-to-many, filtered both ways | each member of the rows that have its key | nobody | the members of the rows whose key matches nothing, and the blank one if those rows have it (compared) |
| one-to-one | one member | the blank member | the blank member (compared) |
| many-to-many, filtered towards the table | each member of the rows of its key, once each | nobody: no blank row is added | it has none by this relationship |
| several, one after the other | what the last leads to, each once | as the one where the match is missing | the same, followed from one to the next |

From which come the rules of the operators:

1. **A row is seen once by each cell**, however many of its members are the cell's; a total is an aggregation of its own rows, never the sum of its members.
2. **Two columns reached by one first relationship are one member** (the same rows of the tables between must have both); by two relationships they are two filters.
3. **A filter of the visual on a table of the way** leaves out the members of the rows it drops, not only the rows of the table read.
4. **A condition on such a column** (`KEEPFILTERS(Team[Size] > m)`) lets a row in when one of its members meets it, with the cell's own filters on the same way, and counts the row once.
5. **A blank is a member only where the column has one**: a blank in a row, or the blank row that unmatched keys add. A condition that a blank meets does not let in the blank row otherwise, nor the rows that lead to a
   blank member a role hides (compared: two of the faults found).
6. **A value the column does not hold** empties the tables that its filter reaches, and no other (compared).
7. **Filters that do not reach the facts** say nothing of which members the facts hold, even when no row of their table has them together (compared).

**How it runs.** The store lists, for each key of the table read, the members it leads to, keys with the same list being one class (`preview_eval_fan.rs`): this is the bridge. The join then repeats either the rows for each member
that some cell asks for, or the cells for each class their member is in, whichever makes fewer; everything after it is the join there was. Aggregations go to the store's own scan by classes. Where the store gives no list,
because filters have several ways to the table or the lists hold too much, each different filter context is asked of the store by its own filters: right by definition, and as slow as the evaluator there.
Conditions seldom come to this join: they are filters, places or limits ([above](#a-filter-stays-a-condition)). A join of more than 16 million rows takes its cells a part at a time, each part letting go of its rows.
The three ways give the same answers on the same draws. `RELATED` follows its relationships one by one where filters have several ways.

**Roles.** The rows a role hides are taken out when a column is read (`Ctx::column`), its dictionary with them: neither a value, nor a code, nor an order of a hidden row is in what the plan reads. What is left to the plan is the
blank row: a table may hide it while rows still lead to it, which is rule 5. **One answer is not settled** (G872, on `claude/wrong-answers-measures`): on the query of that gap
the plan gives the 44 rows of the general evaluator, the engine as it is 71, among them the sales under a blank category. The plan was not bent to either.

**Since step 4** (2026-12-26, branch `claude/engine-types-errors`), errors and types are no reason to refuse. The models of the comparisons hold more whole numbers past 2^53, amounts next to the most Currency holds and texts that are numbers;
the queries more errors, dropped or not. On these, twelve new seeds of 2,400, 28,800 queries: none wrong, before or after; left to the evaluator, 5,495 before (19 %) and 1,780 after (6.2 %). What is left: rows that lead to several members (1,665, step 5) and a column of the
model twice in a table (115, [G869](history/gaps-done.md#g869-a-renamed-column-of-the-model-is-read-from-the-wrong-row-2026-12-26-closed-2026-12-26)). The six first seeds were followed query by query: none that was taken is left now. Of the 1,780, 146 are refused after data were read,
the others before.

**The questions of reports** (2026-12-26, step 7's first part), counted before and after on the same ones:

| Asked | Questions | Taken before | Taken after | Left, before | Left, after |
|---|---|---|---|---|---|
| By reports: the corpus' recipes (23), the templates (152), the pages compared with SQL (475), the everyday measures by the levels of a visual (230) | 880 | 485 | 877 | subtotals 293, tables of dates and sets 71, a filter that depends on the row 14, every row of a table 7, `ISINSCOPE` and its like 6, others 4 | `OFFSET` 1, `WINDOW` 1, rows in an order the question does not tell 1 |
| Drawn at random, six seeds (`preview_eval_batch_coverage_tests.rs`) | 14,400 | 4,095 | 9,910, then 10,276 with step 4 | a model with calculation groups 4,311, a filter that depends on the row 3,260, subtotals 496, functions that read more than values 438, others 1,800 | see *What stays with the evaluator* |

The drawn queries of the second line are made of what the first part of step 7 is about, over models with calculation groups, tables without a key and columns two tables lead to; of the 14,400 of six new seeds on
the final code, joined with step 4, 10,148 are taken and none is unlike the reference; of the 14,400 of six more seeds of the first three families, 13,490 are taken and none differs. Six seeds before that found an answer of the plan that is right where the reference is wrong
([G894](gaps-open.md#g894-a-table-that-filters-itself-loses-the-rows-without-a-match-across-a-one-to-one-relationship-2026-12-26)). Before, a third of the drawn queries went away on the calculation groups of their model alone, before anything else was looked at; so a cause that
was behind another shows more often after (a column that rows do not lead to one value of: 364, then 1,307), while the whole goes from 10,305 to 4,490, and to 4,124 with step 4.

## Folds by algebra

Step 2 of [What to do](#what-to-do), 2026-12-26 (`preview_eval_batch_fold.rs`, `preview_eval_percell_fold.rs`). An iterator over the values of columns, inside a cell or alone, is folded from the store's groups by
cell and member: no row is made for a pair. What a member gives is compiled into **a function of a few aggregations of its rows**, of values of the cell and of the member itself. A condition of `FILTER`, an `IF`, a
variable, a column of `ADDCOLUMNS` read again and a table held in a variable are then the same function, so the wording no longer decides the time.

| Rule | Condition |
|---|---|
| A sum of the members' sums is the cell's sum; a largest of largest, a least of least and a sum of counts likewise. No grouping by member | every row has one member, which the cell lists; the sums are exact however they are added (amounts, whole numbers under 2^53) |
| An average, or a count of members with a value, is the cell's sum and a distinct count | the same, one column of members, each told by one code of the facts, and too many pairs for a scan to hold a place for each (else one grouping serves every fold asked of it) |
| A function of one aggregation is folded while the rows are scanned, the groups not held | the function reads no member's code |
| A function of several is folded from their groups | they are aggregations of one table under the same filters, so that their groups have the same numbers |
| Rows compared with a number of their member (`x > w`, `x = w`): the limits of each group, then one pass over the rows | one column of numbers compared; a condition that replaces filters finds none on that column |
| Members inside members: the finest grouping, folded level by level | what is inside gives nothing for a member without a row |
| Members without a row give what the function gives of blanks, folded as many times as the cell has such members | one column of members, whose number in the cell is known; the repeated sum is exact |

Who is listed decides whether a rule is right. The scan's groups are the members a cell lists only if: no row leads to several members; the facts reach the members' table from many to one (else rows without a match are under a blank it does not list);
and every filter that shows or hides a member where it is listed still holds where its value is computed, those on the facts too when their rows tell the members (`SUMMARIZE(Sales, …)`). Amounts and other numbers met in one cell, and
an error, go to the rows of cells and members as before. Each condition was missing once: random comparisons found it, and its query is kept in `faults_found_stay_corrected`.

A table held in a variable is made before it is read, since its error is the query's ([step 4](#step-4-types-and-errors)); one that is surely no error (members, conditions that compare numbers, aggregations whose sums overflow nowhere) waits, and is folded.

**Answers.** On the final code, with step 4: six new seeds of 2,400 queries drawn as before, and six of 7,200 random folds, none wrong. **Refused** of the same 14,400 queries: 877 by the merged tree without the folds, 831 with them, all of the difference among the
measures for each member (before step 4 was merged, on six other seeds: 1,459 and 1,406). 792 of the 831 are rows that lead to several members (step 5). 179 are refused after data were read, against 72: that a fold would not
do is known late where the members are in a variable, or where a filter may use another relationship.

**Times.** Seed 567980, drawn after the first final build, three unlike models at 1 M and 10 M rows, and the real set of 9.6 M; 4 threads and 1; medians of three, caches emptied. The engine as it is and the plan took turns; the plan before is the merged tree without the folds, asked
alone just after. Every answer is the same, none refused. The figures are those of the code merged with step 4; the run before the merge, on the same seed, gave the same within some 15 %. Milliseconds, 10 M rows, 4 threads:

| | `events`: engine as it is | plan before | plan now | `members`: engine as it is | plan before | plan now |
|---|---|---|---|---|---|---|
| Average of the members' sums, many members | 24.9 | 572 | 13.5 | 30.5 | 397 | 6.9 |
| Members past a value | 97.9 | 623 | 103 | 36.6 | 414 | 38.2 |
| Best less worst | 24.1 | 1,217 | 26.7 | 27.9 | 586 | 26.5 |
| Members above their average | 678 | 1,654 | 47.4 | 398 | 822 | 78.0 |
| An `IF` on the member's values | 978 | 1,177 | 343 | 576 | 706 | 169 |
| Above the mean of the member | 988 | 1,270 | 473 | 2,492 | 637 | 181 |
| The largest row of each | 1,259 | 1,666 | 702 | 2,677 | 714 | 230 |
| Members inside members | 30.8 | 2,607 | 31.4 | 180 | 1,166 | 199 |

All 17 questions together, engine as it is, plan before, plan now: 4.4, 12.1 and 1.9 s on `events`; 6.8, 6.1 and 1.2 on `members`; 0.16, 2.1 and 0.15 on `ledger`; nine questions of the real set 1.5, 3.7 and 0.91. On one thread: 8.4, 23.8 and 5.4; 9.0, 9.4 and 3.0; 0.48, 5.7 and 0.44;
3.1, 6.2 and 2.2. The worst line was 85 times slower than the engine as it is; it is 1.7 times.

**Slower than the engine as it is** by over 10 % and 1 ms: 15 lines of the 222. Two questions are so in both runs, and are real losses:

- the rows above the mean of each member without any group (`ROW`): up to 1.7 times (24 against 41 ms on `ledger`), at most 41 ms more;
- the best share of a total on `ledger` at 10 M rows: 7.3 against 4.7 ms, 25 against 15 on one thread. The total of the cell was scanned before the grouping it could be added up from; since the steps are joined it comes after, and is added up.

The largest row of each on `ledger` takes 1.1 to 1.2 times on one thread in both, some 6 ms. The seven others, 1.1 to 1.3 times and at most 19 ms (members inside members, 180 against 199), were level or faster in the first run.

**Five wordings** of each question, 1 M rows, two kinds of members: the slowest over the fastest is at most 2.2 on answers of 1 to 2 ms, and under 1.7 on all others, against up to 66 for the engine as it is. One exception: `MAXX(…, DIVIDE(…, total))` takes up to 2.4 times
`DIVIDE(MAXX(…), total)`, 8 ms against 3.4: the plan does not take a factor that is the cell's out of a fold.

**Peak memory** of a process that asks all these questions at 10 M rows: 996 MB for the engine as it is, 1,566 for the plan before, 1,219 now on `events`; 687, 740 and 584 on `members`; 1,039, 1,558 and 959 on the real set.

## What it measured

(The prototype, before the folds above.)

Our own times, 2026-12-26: release build, 4 virtual cores at 2.1 GHz, the engine as it is and the plan asked by turns, medians of three, caches emptied before each. Four unlike models of a seed drawn after
the build (three of them at 10 M rows, two on one thread) and a real set of 9.6 M rows. Forty wordings of the three families for each model, and the questions of the project's bench. Wherever both answered, the answers were the same.

| Wordings, one text-heavy model, 4 threads | 1 M rows, now | by blocks | 10 M rows, now | by blocks |
|---|---|---|---|---|
| Texts, moments and numbers transformed by row, then grouped (13 wordings) | 380–1,170 ms | 25–132 ms | 4.7–12.8 s | 0.27–1.5 s |
| Ranks and first rows, wordings a shape answers (7) | 6–12 ms | 9–15 ms | 19–106 ms | 24–156 ms |
| The same questions in wordings no shape answers (3) | stopped at 20 s | 10–11 ms | stopped at 20 s | 25–32 ms |
| A measure for each member, few members (7) | 1.5–9 ms | 4–35 ms | 8–94 ms | 21–514 ms |
| A measure for each member, many members (7) | 5–168 ms | 51–137 ms | 49–6,170 ms | 660–2,060 ms |
| Members inside members (1) | 36 ms | 289 ms | 0.62 s | 5.9 s |

**How far its worst case is from its best.** Within a family, between the slowest and the fastest wording of one question's like:

- **Ranks: 1.2 to 7 times by model, against over 3,000** for the engine as it is. This is the aim, reached.
- **Transformed by row: 1.3 to 13 times**, set by how many different values there are more than by the wording. The engine as it is has 2 to 27 there, from far higher: every one of these wordings is faster by blocks, 1.3 to 48 times.
- **A measure for each member: 12 to 280 times, against 4 to 730.** Not reached. It depends on the number of members: each pair of cell and member is made a row, then folded. The shapes that beat it, by up to 25 times,
  never make the pairs: the average of the members' sums is the sum over their count.

**What it could replace.** Of the 37 questions that a shape, or the store under it, answers today, 5 lose nothing (10 %, or 1 ms) over every model, size and number of threads; 3 lose under 30 % at worst, 29 more. **No module of the engine can go today without a loss.** Two are
near: the ranks (`arranged`, `among`), whose worst loss is 1.9 times, on answers of a few milliseconds, and 1.5 at 10 M rows.

**What else the runs showed.**

- A sum of whole numbers past 2^53 is refused, after it was computed: one of the four models has such a column, and most of its questions went to the evaluator. The time lost before was up to 64 % of the evaluator's own on the texts, and far more, up to 1.8 s,
  where a shape answers in 15 ms. The type has to be carried by the columns (done since: [step 4](#step-4-types-and-errors)).
- One thread takes 1.1 to 2.5 times what four take (medians by model and family): much of the work is still on one thread (dictionaries of results, sorts).
- Without any shape at all (the general evaluator alone, 1 M rows), the first line of the table takes 1.3 to 7.2 s, and no rank nor measure for each member that was tried ends in 20 s: that is what the shapes and the plan both spare.
- Texts nearly all different cost a new text each: 5 s for the first letters of 10 M rows, against 0.1 s for a column of far fewer different ones. (No longer: [step 3](#step-3-texts-2026-12-26).)

### What reports ask (step 7, first part)

2026-12-26, release build, 4 virtual cores, 16 GB, seed 728156 drawn after the first release build (two corrections were made after it was read: the type of a measure inside a calculation item, and a filter told by the values it compares with).
`blocks_page.py`: 33 questions a visual asks, medians of three, caches emptied before each, the engine as it is and the plan by turns; three unlike drawn models at 1 M and 10 M rows and a real set of 9.6 M (scenes of a satellite),
4 threads and 1. **Every answer both gave is the same.** One question of one model is refused (the best members of a table with rows without a match). At 9.6 to 10 M rows, 4 threads, milliseconds, over the four sets:

| Questions | Now | By blocks |
|---|---|---|
| Months or groups by calculation items, with totals or not | 20–478 | 17–80 |
| The best five members as a filter (the three sets that are not refused) | 64–123 | 39–89 |
| Shares of the parent with `ISINSCOPE`, year to date with totals, the quarter before, customers to date, ranks | 7–242 | 6–246 |
| Year to date, last year | 4–17 | 8–27 |
| Members over the last 90 days, by month | 124–2,334 | 185–3,281 |
| Up to the day shown | 11–27 | 15–443 |
| The visuals of a page | 2–20 | 2–60 |
| Rows of the facts as a filter | 6–148 | 212–3,688 |
| Average of members, new and returning customers | 23–365 | 35–5,800 |
| Years, months and groups with totals, an average of customers among the measures | 185–2,300 | 3,825–8,218 |
| A year-to-date item over an average of customers | stopped at 30 s | stopped at 30 s, but 29.8 s on the real set |

- **Faster**: calculation items, 1.2 to 6 times; the best members, 1.4 to 1.9 times.
- **Level or a little slower**: subtotals whose measures add up, periods, ranks. A page's cards that count or read one number take 13 to 60 ms instead of 2 to 12.
- **Much slower** (as measured then; the rows as a filter, the days shown, the cards and the memory have changed since, [here](#rows-as-filters-expressions-and-many-members-2026-12-26) and [here](#conditions-of-cells-rows-as-filters-and-memory-2026-12-27)): whatever averages or counts members one by one (up to 36 times; step 2 folds it), and a table's rows as a filter (22 to 94 times): the rows are listed for each cell, where the present engine filters the scan.
- **One thread**: the same order. The whole of a set, but the question both stop at, takes 4.5 to 8.0 s now and 17 to 44 s by blocks, against 2.2 to 4.5 s and 10 to 18 s on four.
- **After the merge with step 4**: three models at 1 M rows and two at 10 M were asked again, 4 threads. Every answer is the same. The plan took 8 % less to 26 % more time by set than before the merge, and the engine as it is 5 % less to 28 % more: the machine was slower, and the plan's place
  beside it did not move. The figures above are those of before.
- **Memory**, the most a process held over all its questions: 0.3 to 1.4 GB now, 2.9 to 6.6 GB by blocks at 10 M rows; 0.1 to 0.5 and 0.6 to 1.2 at 1 M. It has to come down before the switch (step 8).

### Rows as filters, expressions and many members (2026-12-26)

Four sets of 9.6 to 10 M rows (a real one; `events`, `sensors`, `ledger` of seed 358882, drawn after the build), release build, 4 virtual cores, medians of three to five, answers forgotten before each run. The plan before (044e87a8) and now, milliseconds:

| Questions | 4 threads, before | 4 threads, now | 1 thread, now |
|---|---|---|---|
| Rows of the facts as a filter, one column | 166–1,907 | 3.7–11.8 | 12–36 |
| Two columns together | 530–1,414 | 19–35 | 52–100 |
| One condition or another | 913–1,616 | 28–38 | 79–118 |
| Both, an average | 513–1,397 | 23–53 | 76–174 |
| A sum of products, of three columns, with an `IF` | 279–355 | 15–33 | 47–123 |
| Average of the least of 1 M members and more, by month | 702 | 206 | 491 |

175 other questions on three drawn models of 10 M rows, the two plans by turns: one was slower, a sum of numbers made from texts nearly all different (213 → 1,307 ms), and has its rule since; sums of whole numbers past 2^53 are 3 to 16 times faster; the rest is level.
A value was looked for in the dictionary of its column for each row, which was most of the time of a condition on two columns of millions of values: **done since** ([G913](gaps-open.md#g913-conditions-and-sums-on-columns-of-numbers-nearly-all-different-2026-12-27), 2026-12-27: one number a row, conditions
by their ids). Texts and hours by row (step 3) did not change.

## What to do

**Decided on 2026-12-26 by the maintainer: one engine.** The prototype's own advice was to keep the shapes and to ask the plan after them. It is not followed: the version that carries this engine (0.16.0, without a date) answers
every question by the plan, hands none over, and is not slower than the shapes on what they answer. The evaluator then leaves the product and stays in the tests, as the reference.
Until that day the plan is off, and the engine as it is answers.

What the figures above say of the way there: the plan is right (no wrong answer in 50,400), regular on ranks, and faster than the engine it was measured beside on every text; it loses where a shape knows some algebra, and on texts nearly all
different. So the algebra goes into the plan, as rules on operators that serve every expression, not as shapes.

| Step | What | Size | Done when |
|---|---|---|---|
| 1 | **What the old modules know** ([engine-ideas.md](engine-ideas.md)): for each shape and store path, its idea, the operator or rule that takes it, its tests, and its time. A trick that serves one wording is not taken | M | every module has its line, checked against its code |
| 2 | **Folds by algebra**: sums, counts, extremes, averages and shares over members, without making the pairs of cell and member; members inside members. **Done** 2026-12-26 but for what follows ([what it is](#folds-by-algebra)). **Left**: the two losses it tells; a constant factor taken out of a fold; aggregations of one member under unlike filters (`[Net]` beside `CALCULATE([Net], KEEPFILTERS(…))`), folds of dates, `TOPN` inside a fold and rows compared by several columns still make the pairs; the tests of `ahead` and `absent` asked of the plan | L | no loss over 10 % against `percell`, `ahead`, `over`, `within`, `absent` |
| 3 | **Texts**: a piece as a place in the dictionary's bytes, grouped before it is made; one number for a text through a question; functions of texts and dates said once. **Done, but for what [its section](#step-3-texts-2026-12-26), [One pass](#one-pass) and [Columns in parts](#columns-in-parts) leave** | L | 10 M texts nearly all different cost no text each: reached |
| 4 | **Types and errors**: whole numbers past 2^53 carried by the columns; an error in a value carried beside it to where it is read. **Done** ([below](#step-4-types-and-errors)) | M | neither is a reason to refuse |
| 5 | **Rows that lead to several members**: the look-up as a join, with the store's own bridge; roles. **Done** ([below](#step-5-rows-that-lead-to-several-members-and-roles)) | L | neither is a reason to refuse |
| 6 | **Pages and lists** (2026-12-26: [done and left](#steps-1-and-6-what-is-done-and-what-is-left)): a page deep in a list or a ranking, the rows of one identifier, by the store's operators (`rowlist`, `rowpage`, `numbered`) | M | no loss over 10 % there |
| 7 | **The rest of DAX**. *First part done, 2026-12-26* (below the table): subtotals and `ISINSCOPE`, calculation groups, dates, `ALLSELECTED` in an iterator. **Second part done** 2026-12-27: windows, `SUMMARIZE` of any rows, filters that lose a column, and [one row at a time](#one-row-at-a-time) for the rest; [nothing drawn is refused](#no-question-refused-2026-12-27). **Left**: the short list of *What stays with the evaluator*, DirectQuery and tables defined by the query | L | the count of refused questions is zero |
| 8 | **Several operators over one morsel**, one scan for the measures of a frame, more of the work on every thread. **First part done** 2026-12-26: rows filtered, given columns, grouped and added up at once, 7 to 13 times faster on the real set ([One pass](#one-pass)); [conditions and expressions of rows](#rows-as-filters-expressions-and-many-members-2026-12-26) are one scan with the sum. Filters that stay conditions, cells that see rows by their group, a bound on memory: **done** 2026-12-27 ([figures and what is left](#conditions-of-cells-rows-as-filters-and-memory-2026-12-27)). **Left**: the measures of a frame in one scan; keys made of several columns of many values. *2026-12-27*: numbers are read where the rows are, by vectors ([G913](gaps-open.md#g913-conditions-and-sums-on-columns-of-numbers-nearly-all-different-2026-12-27)); judging and adding a block at once was tried and is slower until the vectors add by cell as well as the scan | L | bytes held, and 1 against 4 threads |
| 9 | **The proof, then the switch**: random questions by tens of thousands, the whole bench, a seed nobody has read | L | no wrong answer, no refusal, no loss over 10 % |

**What is left before the switch, in order** (2026-12-27, sizes estimated):

1. **Refusals**: nothing drawn is refused since 2026-12-27 ([below](#no-question-refused-2026-12-27)); left, the short list of [What stays with the evaluator](#what-stays-with-the-evaluator), DirectQuery and tables defined by the query. L. Then what is asked [a row at a time](#one-row-at-a-time), by blocks ([G923](gaps-open.md#g923-what-the-plan-by-blocks-asks-a-row-at-a-time-2026-12-27)). M each.
2. **Loading**: the plan reads what an import kept without waiting for its codes since 2026-12-27 ([how](storage-engine.md#columns-of-an-import-made-ready-when-they-are-read-2026-12-27-g927)); what is left is in G927, reading the files most of it. M.
3. **The answers left of [G908](gaps-open.md#g908-two-answers-of-the-plan-by-blocks-that-are-not-the-general-evaluators-2026-12-26)**, and which rank equal doubles have ([G914](gaps-open.md#g914-rank-over-amounts-that-a-double-does-not-tell-apart-2026-12-27)). S.
4. **New and returning members** on models of many members, up to 4 times the engine as it is ([left there](#conditions-of-cells-rows-as-filters-and-memory-2026-12-27)); a card beside its month before, year to date. M.
5. **Lines where we are first by less than a tenth**: rows above the mean of their member (two readings of the rows), rows of one beginning on `ledger`, the average of many members' least, a sum of plain doubles under a condition on one thread. M.
6. **Windows, macOS and the browser**: nothing of the plan was run there. S, on the maintainers' machines.
7. **The proof, then the switch** (step 9). L.

**Step 7, first part (2026-12-26, branch `claude/engine-visuals-cells`).** Done: subtotals (`ROLLUP`, `ROLLUPADDISSUBTOTAL`, `ISINSCOPE`, `ISSUBTOTAL`, `HASONEVALUE`), calculation groups (precedence, several groups, format strings, sideways recursion),
dates, `ALLSELECTED` in an iterator, and what the same questions ask beside them: lists of values, rows as filters, sets, percentiles. Of the 880 questions of reports, 395 were refused and 3 are; of the drawn ones, 10,305 of 14,400 and 4,124 with step 4
([the prototype](#the-prototype)); 2,293 where 4,196 since the steps are joined, and [none now](#no-question-refused-2026-12-27). A measure that
averages members (`AVERAGEX(VALUES(…), [S])`) is asked again at each level of subtotals, folded by step 2.

**Joined (2026-12-27, branch `claude/engine-join`).** Steps 1 to 6 and the first part of 7 are one tree ([what it took, and what it gives](#the-steps-joined-2026-12-27)). In order, what is left: the rest of step 7, for no question may be refused; step 8,
where the time and the memory that are left are; what steps 2, 3 and 6 leave; step 9.

Steps 2 to 6 did not wait for one another. **The count of refused questions**, on the same drawn queries, is told at the end of each step: it only goes down. The ideas of the section on research come in at steps 2 (nested frames), 3 (numbers for
texts), 6 (losers of a ranking) and 8 (small blocks, filters).

### Steps 1 and 6: what is done, and what is left

**Step 1, done (2026-12-26).** [engine-ideas.md](engine-ideas.md): 128 modules, none left out, each with its idea, the operator or the rule that takes it, its tests, its lines, and one question timed by the engine as it is and by the plan. Of 67 such questions
the plan refuses 15, most of them over the days of another period; it answers 52, 36 of them level or faster. The widest losses are where a rule of step 2 is missing (`members` 19 times, `linear` 17, `combined` 17) or one of step 8
(`blocks` 14), and on first rows in the order of a grouping (`leading`, `fewrows`, 16).

**Step 6, done in the main (2026-12-26).** The rules are those of [Pages and lists](#pages-and-lists).

- **Answers.** On the final code, six new seeds of 2,400 for the three first families and six for a fourth, of lists, pages, members with or without a row and rows beside their group's average: 28,800 questions, none wrong. A wrong answer that the plan gave before this
  step was found and corrected: a row of a table whose key `ALLEXCEPT` or `ALL` takes away lost its other columns as well. A disagreement between the engine as it is and the evaluator was found too
  ([G893](gaps-open.md#g893-the-rows-of-a-table-related-one-to-one-turned-into-filters-the-storage-engine-and-the-general-evaluator-disagree-2026-12-26)).
- **Refused**, on the same 14,400 drawn questions: 1,531 before, 1,491 after. No cause went up.
- **Times.** A seed drawn after the build, three unlike models, 1 M and 10 M rows, 4 threads and 1. Each cell: the engine as it is, the plan before, the plan now, in ms, at 10 M rows on 4 threads.

| | `events`, texts | `sensors`, numbers | `members`, a large dimension |
|---|---|---|---|
| A page of rows | 13 / 305 / 12 | 26 / 153 / 25 | 9 / 90 / 9 |
| A page far into the rows | 13 / 416 / 13 | 31 / 331 / 33 | 25 / 159 / 24 |
| A page of the rows a condition keeps | 18 / 275 / 20 | 17 / 77 / 15 | 11 / 75 / 9 |
| A page of a ranking | 46 / 198 / 82 | 15 / 15 / 15 | 254 / 796 / 220 |
| A page of a ranking of names | 55 / 407 / 81 | 16 / 15 / 15 | 260 / stopped at 10 s / 292 |
| The rows of one identifier, held by a variable | 1,415 / refused / 59 | 17 / refused / 18 | 3,377 / refused / 141 |
| Members without a row | 19 / 76 / 16 | 4 / refused / 4 | 1,123 / 633 / 68 |
| Members without a row, by group | 13 / 99 / 17 | 4 / refused / 4 | 42 / 832 / 66 |
| Rows above their group's average | 219 / refused / refused | 8,599 / 257 / 181 | 7 / 70 / 6 |

- On a real set of 9.6 M rows every one of ten such questions is within 2 ms of the engine as it is on 4 threads; on one thread a ranking takes 45 ms for 31. The most memory a question holds is that of the engine as it is, within 11 %: up to 3.8 times it before.
- **The aim, no loss over 10 %, is not reached everywhere**: 134 of the 161 answers are level or better, 27 lose more than 10 % and 1 ms. Left:
  - **Rankings of a large dimension** on some models, 1.1 to 1.8 times: the engine as it is reads the first key off the states of the scan and makes no list of the cells.
  - **Members with or without a row, by group**, where the dimension is as large as the facts, 1.2 to 2.5 times, 4.1 on one thread (22 ms for 5): a mask of rows is made where the keys would do.
  - **Conditions of two columns** (1.2 to 1.3) and **rows above their average by group** (1.5): steps 8 and 2.
  - Sums past 2^53 are refused after they were computed, which costs up to twice the time (step 4).
  - First rows in the order of a grouping's own columns (`leading`, `topn_narrow`): one rule for both, not begun.

**The shapes, and what is lost without each today**, at worst: `among` 1.6 times, `arranged` 1.9, `percell`, `over` and `within` 1.7 on the questions of step 2; `ahead` and `absent` 2 to 19 before it, not measured since. None leaves before the plan has shown no loss over 10 % on unlike models.

### Step 3, texts (2026-12-26)

**What is done.**

- **An expression is computed whole.** A scalar made of functions of texts or of dates, or of two operations or more (`IF`, `SWITCH`, `VAR`, `&&`, `COALESCE`, `IFERROR`, arithmetic, any function of values), is one tree whose
  leaves are columns: a column of a row, a variable, an aggregation. It is computed by blocks of 1,024 rows, each operation giving its values for the block before the next reads them, so nothing as long as the table is
  made between two operations (the first piece of step 8). A branch is computed for its own rows alone; a part written several times (`HOUR` in each case of a `SWITCH`) once for a block. No wording is recognised.
- **A piece of a text is a place in the text it comes from**: `LEFT`, `RIGHT`, `MID`, `TRIM`, `SUBSTITUTE` that finds nothing, a branch, a variable give places; what makes letters (`UPPER`, `&`, `REPT`) writes them one after the other in one
  buffer of the block. The texts of a compressed dictionary are decoded together, a task at a time, and where the expression reads only the first characters, only these are decoded.
- **What is computed is chosen while running**: each different value where the leaves are one column's; each different set of values where a sample of 4,096 rows says that they come again four times or more; else each row.
- **One number for each text made.** Texts are numbered as they are made, by the way a loaded column is (`GrowingColumn`): a thread that meets nearly only new ones stops looking them up, and they are told apart once, by their hashes. Few texts are held one by one,
  many stay in the buffers they were written in. Grouping compares numbers, with the equality of the model's language (its case, its trailing spaces); two columns of texts are joined by numbering their different values together, not their rows.
- **Whole numbers near one another** (hours, years, lengths, bands) are numbered by where they are, without a hash. Dates and hours are arithmetic on the numbers of the column, which are copied, not decoded one by one.
- **Functions said once.** The functions of texts are in `preview_eval_pieces.rs`; the general evaluator, the expressions of one column (`preview_eval_ofone.rs`) and the plan call them. `REPT`, `REPLACE`, `SUBSTITUTE` of one instance and `WEEKNUM`, asked of the
  evaluator value by value before, are the plan's own.

**Beside step 4.** The two were made at the same time and merged on 2026-12-26: the blocks carry the error of each value, in the evaluator's words, to where it is read. The figures below are of before that merge, when an error in a value was still
a reason to refuse; the last of the list says what the two do together.

**What it measured.** Our own times, 2026-12-26, medians: release build, 4 virtual cores at 2.1 GHz, a seed drawn after the build (three unlike models at 1 M and 10 M rows, 4 threads and 1) and the real set of 9.6 M rows. "Before" is the plan
before this step, "present" the engine as it is, both built from the same tree. The present engine is not the one of the tables above: since then it computes a column of one or two others by value too, 10 to 38 times faster on these six questions.

| Real set, 9.6 M rows | 4 threads: present | before | now | 1 thread: present | before | now |
|---|---|---|---|---|---|---|
| The first letters of a text, nearly all different | 643 | 2,033 | 422 | 2,329 | 4,916 | 1,222 |
| A piece between two marks of the same text | 508 | 2,218 | 590 | 1,895 | 6,588 | 1,839 |
| The hour of a moment | 310 | 699 | 259 | 988 | 1,578 | 668 |
| Parts of a day, with a category | 1,000 | 1,604 | 404 | 3,377 | 4,835 | 1,304 |
| Two texts joined | 221 | 527 | 177 | 737 | 914 | 424 |
| Bands of a number | 188 | 537 | 146 | 780 | 1,202 | 418 |

- **Against the plan before**, 152 lines (up to 13 wordings of texts, dates and numbers by row, 6 on the real set, each size and number of threads): 2.6 times faster at the median, 0.84 to 9.3. One line is slower, by 3 ms: bands of a number on `members`, 1 M rows, one
  thread (15 to 18 ms).
- **Against the present engine**: level or better on 118 of the 152 lines, slower by over 10 % on 34. Those are answers of a few milliseconds, where the plan's fixed cost shows; the piece between two marks (590 ms against 508, on 4 threads); and
  a text replaced under a `FILTER` (73 ms against 21 at 10 M rows, one thread 208 against 52), where the cost is the rows kept, not the text.
- **The most memory a question adds**, on the real set: 2.1 GB to 0.36 and 0.33 GB for the two questions on the text nearly all different, 480 to 750 MB to 300 to 460 for the other four.
- **The two plans and the present engine in strict turns**, 4 threads, the same models and set, every wording (246 questions): no answer differs. Texts, dates and numbers by row, 76 lines: 3.4 times faster at the median, 1.08 to 8.2. Ranks and members, 170 lines, which this
  step was not to change: 1.00 at the median, 11 slower by over 10 % (by 8 ms at most) and 14 faster.
- **Refusals**, on the same 14,400 drawn queries of six new seeds: 1,583 before, 1,578 now. By cause: rows that lead to several values 768, an error in a value 554 (559 before), `GENERATE` of no row 154, a column twice in a table 58, a rank among
  values that are not numbers 34, the rest 10. **Answers**: none wrong of the 14,400, nor of 41,766 expressions of texts drawn on nine other seeds.
- **With step 4 merged** (2026-12-26). 14,400 drawn queries of six other new seeds, none wrong; 945 refused, the very number of step 4 alone on the same seeds (898 for rows that lead to several values, 47 for a column twice in a table), none for an error or a type.
  42,564 expressions of texts drawn on nine new seeds, none wrong, one in five of them with errors that nothing catches, told in the evaluator's words. The same 246 questions in strict turns before and after the merge: no answer differs, level at the median (0.99);
  texts, dates and numbers by row 4 slower by over 10 % and 7 faster of 76, ranks and members 15 and 18 of 170. One is a real cost to look into: a member of a group within another on `events`, 10 M rows, 6.2 to 7.9 s.
- One fault was found on the way by those draws, corrected and kept in `faults_found_stay_corrected`: the marks of a column whose values are all blank were taken for the codes of a dictionary.

**What is left.**

- `=` between texts in the condition of a join (`FILTER(t, [a] = x)`) makes a key for each different text: it folds a ligature with its letters, which bytes do not tell.
- A function the plan asks of the evaluator (`DATE`, `UNICHAR`, `CONVERT`…) is asked on one thread, once for each different value.
- After the text is made, the sum of each group is most of what is left: the numbers of a column of many values are read out of order. That is the scan's work (steps 2 and 8).

### One pass

**What it is (2026-12-26, step 8 begun for the expressions by row).** The rows of a table filtered, given their columns, grouped and added up were five operators, each over arrays as long as the table. They are one now
(`preview_eval_batch_onepass.rs`, over the kernel `crates/scan/src/onepass.rs`), taken by `GROUPBY` and by an iterator over the rows of a table, whatever is written in them:

- **Cells first, then the expression.** An expression is made of parts that read one column each. Every different value of such a column gives its part a small number, through a table of one or two bytes a value; a row's numbers together are its cell. The rows are read
  1,024 at a time: ids unpacked, numbers looked up, filters tested, sums added, on each thread in cells of its own. What the groups are is then computed once, at the first row of each cell, and the cells that are one group (texts that differ by their case) are joined. A column of
  few values needs no table: its codes are the numbers, and the expression is computed for a few dozen cells.
- **Which values are the same, not which they are** (`preview_eval_batch_classes.rs`). A text of eight bytes or fewer is one number of 64 bits, looked up without a text of its own; a small whole number (an hour, a year, a length) is its own. The expression through which a column is
  read is computed first, what is made of its few values after: the hour of each moment, then the `SWITCH` for 24 hours.
- **Of a compressed text, as much as is read.** Where an expression takes the first characters, or goes up to a mark, a first task finds how many characters that is (6, 8, 10, 12, 16, 24, 48, all) and the others decode so many; one that needs more says so and is decoded further. Texts that
  begin with the same bits are decoded once a page.
- **Numbers in the order of the rows.** Whole numbers, amounts and (since 2026-12-27) decimal numbers of nearly as many values as rows are read one a row (`ByValue`, `RealValues`, which the store keeps with the column), the others by a table; no trip through row numbers. Sums are exact, in 64 bits emptied
  before they can be full: a decimal number is cut in two whole ones on the grid of its column, as the store's own sums do, or in the parts of `CellSums` when it is computed as the rows are read.
- **Rows left before they are read** (2026-12-27). The conditions are those of any scan of the store (`Plan`): a stretch of rows whose least and greatest code keep nothing is left out, a run of one value is judged once, the most selective condition goes first. Where fewer than one row in eight of a block is kept, only these are unpacked.
- **Several columns of many values** (`T[a] * T[b]`, a key made of two of them) are computed in the rows of each block, their codes unpacked there.

**The way out.** More than a cell for 16 rows, or a million; values too many to be numbered (a sample or the first task says so); a value that is an error in a row that is kept; a text made by one table function and read by another; whole numbers whose sum needs their type: the operators of before answer, and
tell the errors in the evaluator's order. Memory is reserved for the cells of every thread before the pass; fewer threads are used when these are many.

**Four choices, each made of what a sample or a first task shows.** A column is read through its innermost expression (the hour of a moment) only where that has 4,096 values or fewer in the first task: `INT(DIVIDE(x, 100))` is computed whole. Columns whose values come together again are computed once for each
different set. Sums that need whole numbers past a double are seen on 1,024 values, before anything is computed for the keys. Where a filter keeps fewer than one row in four of a block, only these rows are read of the other columns.

**What it measured.** Our own times, 2026-12-26, medians: 4 virtual cores at 2.1 GHz, a real set of 9.6 M rows. "Before" is the plan without the pass. First, operator by operator (a build without link-time optimisation, timers around each; ms):

| 4 threads, then 1 | Codes written out | Expression, texts numbered | Tasks joined | Values to rows | Grouping | Sums | **All, before** | Numbers by value | Tables by place | The pass | **All, now** |
|---|---|---|---|---|---|---|---|---|---|---|---|
| The first letters of a text, nearly all different | 35, 80 | 92, 339 | 38, 43 | 9, 17 | 11, 30 | 107, 217 | **297, 729** | 25, 92 | 6, 15 | 11, 36 | **44, 151** |
| A piece between two marks of the same text | 37, 75 | 183, 692 | 37, 42 | 9, 17 | 12, 28 | 104, 216 | **404, 1,072** | 37, 128 | 6, 15 | 10, 36 | **55, 180** |
| The hour of a moment | 34, 75 | 21, 81 | 24, 82 | 8, 16 | 19, 39 | 103, 218 | **224, 536** | 7, 24 | 6, 15 | 10, 37 | **24, 77** |
| Parts of a day, with a category | 40, 89 | 115, 429 | 38, 43 | 8, 17 | 14, 36 | 102, 215 | **332, 857** | 7, 24 | 4, 15 | 11, 42 | **25, 83** |
| Two texts joined | 37, 74 | 17, 39 (sets of values) | - | 17, 30 | 11, 28 | 103, 226 | **188, 402** | - | - | 11, 43 | **12, 44** |
| Bands of a number | 29, 65 | 3, 9 | - | 8, 15 | 12, 30 | 97, 220 | **150, 340** | 4, 8 | under 1 | 10, 36 | **15, 45** |

So the sum read out of order was 100 ms of each question on 4 threads, and the arrays as long as the table some 60 more: both are gone. What is left is reading the texts, for the first two.

The release build, in strict turns with the plan before (`claude/engine-join` at d4da5664), five rounds; every one of these lines was measured on three builds, within 20 % of one another:

| Real set, 9.6 M rows | 4 threads: before | now | 1 thread: before | now |
|---|---|---|---|---|
| The first letters of a text, nearly all different | 328 | 40 | 996 | 152 |
| A piece between two marks of the same text | 344 | 50 | 1,065 | 168 |
| The hour of a moment | 227 | 21 | 616 | 71 |
| Parts of a day, with a category | 348 | 26 | 1,044 | 80 |
| Two texts joined | 169 | 14 | 390 | 40 |
| Bands of a number | 135 | 13 | 345 | 42 |

- **Drawn models** (seed 329638, drawn after the builds; `events`, `members` and `sensors` at 1 M and 10 M rows, 4 threads and 1; five rounds): the 212 lines of expressions by row, errors among them, are 2.4 times faster at the median and 12.5 at most. None is slower by over 10 % and 0.1 ms.
  Ranks and members, 324 lines the pass is not for: level at the median; five of those that lost the most, asked again in seven to nine rounds, are level too (1.01 to 1.02 times).
- **Texts of other kinds**, a table of 5 M rows, 4 threads, before → now: five values 64–68 → 5–6 ms; all different 112–198 → 22–87; long ones (89 characters) 116–216 → 17–129; accents 134–283 → 58–239; other alphabets 114–233 → 38–134; blanks among them 80–85 → 9–12.
  Moments, by hour, month, year and day of the week: 134–165 → 13–19.
- **Memory.** The most a process holds for the six questions: 1.68 GB before, 0.91 now. On the drawn models, asked the same lines: never more than 4 % above before, a third less at best.
- **Answers.** Six new seeds of 2,400 queries on the final code for each of the random tests (texts, dates, errors, lists, members, roles, reports): none wrong. **Refused**, of the 57,600 queries of the four tests drawn on models without several members: 1,568 with the pass and 1,568 without it, for the
  same causes. The pass takes about half of the queries of its own family.
- **Faults found on the way**, each corrected and kept in `faults_found_stay_corrected`. In the pass: the total of amounts too large, sums read at the wrong place, one spelling for a text in the whole column. In what was there before it: a second blank among truths, members under a filter that a row around
  replaces (both corrected on the joined branch too), a value left out by `KEEPFILTERS` where the store had listed the cells, a blank the same for every member counted by `COUNTX`. One is in the engine as it is as well and is left open:
  [G901](gaps-open.md#g901-a-sum-over-the-values-of-a-column-whose-rows-a-role-hides-all-counts-one-that-is-not-listed-2026-12-26).

**What is left.**

- **Several columns of many values** (`ROUND(T[a] + T[b], -3)`) whose results are many: every row is computed, then grouped as before (`sensors`, 10 M rows: 539 → 525 ms). A kernel of the arithmetic for the pass, and functions of values (`ROUND`, `MOD`, `INT`) told a block at a time.
- **Texts whose first characters are not ASCII, and `LEN` of texts nearly all different**: done since by [columns in parts](#columns-in-parts), but for texts whose beginnings are too many to be held, whose pages are still decoded text by text.
- **A month, a year, a day of the week** go through the calendar in whole numbers, value by value: the hour's arithmetic in doubles would halve them.
- Whole numbers whose total passes 2^53, a text made by one table function and read by another, texts of columns made in memory, `WEEKNUM`: the operators of before.
- Only `GROUPBY` and iterators over rows take it: a measure's grouped scan (`SUMMARIZECOLUMNS` by a stored column) is the store's, and the scans of a frame's measures are still one each.
- Windows, macOS and the browser were not run.

### Columns in parts

**What it is (2026-12-27, [G903](gaps-open.md#g903-a-column-is-held-whole-the-first-letters-of-a-text-or-the-hour-of-a-moment-are-made-row-by-row-2026-12-26)).** A code is a satellite, a level, a place and a day; a moment is a day and a second. A column of more than 131,072 values is
held in parts beside its values (`crates/engine/src/preview_store_cut.rs`), and an expression that reads one part is computed for the values of that part alone (`preview_eval_batch_parts.rs`): a dozen satellites, not ten million codes.

- **The parts.** Texts are cut at the mark that at least 99 in 100 of a sample have as many times. A part of too many values (a number of its own for each row) is cut again: its first characters and its last ones, as many as have few values, and the rest, which is not held. Texts without a mark are
  one such part. A moment has the number of its day and that of its second, with whether its fraction makes `SECOND` the next one. Each part has a number a row, in as many bits as it needs, and for each number **a value of the column that has it**.
- **An expression is computed for these values, by the functions it always had.** Nothing is translated to the parts: `LEFT`, `SWITCH`, `FORMAT` or a comparison read a true text of the column. What is new is the proof that any other text of the same number gives the same.
- **The proof** is made from the operators, no wording. What is read of a text has to be pieces of it (`LEFT`, `RIGHT`, `MID`) and numbers told by its lengths and its marks (`LEN`, `SEARCH` or `FIND` of the mark, whatever is computed from them). Every set of lengths the parts have together is held (4,096 at most):
  the numbers are computed on a text of each such lengths, and the characters read must be the same ones of the part for all the lengths that go with one of its values. So texts of unequal lengths, a piece that goes past its part, a place that another part moves are seen, not trusted; several parts, up to three,
  may tell the piece together. A moment is read by its day (`YEAR`, `MONTH`, `WEEKDAY`…) or by its second (`HOUR`, `MINUTE`, `SECOND`); a format string says which by its tokens (`vb::moment_reads`).
- **What does not follow has a number of its own**: a text without as many marks, or shorter than what is held apart, or with a character of two units; a moment before the day 1 of the calendar, or whose thousandths lead to the next day where `YEAR` stays in this one. It is computed alone, as before.
- **Which question makes them.** The first one whose expression reads a part, once; the lengths of a sample are asked first, so that a column that has nothing to give is not cut. They stay as long as the column's other tables do, count against the memory limit with them and are the first to go.
- **Two marks, any script, and lengths** (2026-12-27). A column is cut at the mark its texts have most, and at the first other one that a question looks for. A text with letters that are not ASCII is cut as well: beside ASCII it may have letters and digits that a search takes for no mark
  (`stands_apart`, compared with the folding of `SEARCH` for every character of one unit), the others are texts apart. How many characters a text has is a part of its own, which needs no mark.
- **Who reads them**: the pass over the rows (its cells, its conditions, the numbers it adds up), the different values of an expression (`DISTINCT(SELECTCOLUMNS(…))`), and conditions given to `CALCULATE`, which become a mask of rows.

**What it measured.** Our own times, 2026-12-27, medians of five in strict turns with the plan before (the pass of [One pass](#one-pass), at 47ac7e0e6), release builds, 4 virtual cores, tables imported in memory; ms, 4 threads then 1:

| Real set, 9.6 M rows | Before | Now |
|---|---|---|
| The first letters of a text, nearly all different | 135, 455 | 10, 42 |
| A piece between two marks of the same text | 284, 988 | 11, 54 |
| The hour of a moment | 26, 73 | 19, 47 |
| Parts of a day, with a category | 25, 86 | 17, 59 |
| Two texts joined; bands of a number (no part is read) | 14, 36; 14, 44 | 13, 37; 15, 36 |

- **Drawn models** (seed 991733, drawn after the build; `events`, `sensors`, `ledger` and `members`, 10 M rows of facts but for the last, 2.5 M): first and last letters of texts nearly all different 47–65 → 11–22 ms on 4 threads, the month of a moment 54–103 → 18–39, rows of the morning 128–172 → 24–60. Texts of few values are computed as before.
- **The first question pays for the cut**, once: 1.95 s instead of 1.17 for the first letters on the real set, 0.13 s instead of 0.03 for the hour.
- **Loading** is not touched: 1.27 s and 1.23 on average, five loads each by turns. **Memory**: some 0.1 GB more held after the six questions, the same peak (3.4 GB).
- **Rows a condition drops** are left before their numbers are looked up where a block keeps fewer than three in four of its rows, one in four before: 74 → 55 ms where half are kept and the numbers are many (`sensors`), level on the others.
- **Other families** (rows as filters, limits, members: 30 lines, 4 threads): level. Three lost over 10 % in a run of five rounds; asked again in twenty-one, they are within 9 % of before.
- **Answers.** Six new seeds, 14,400 random questions on the parts (four tables: even and uneven lengths, in memory and opened from a file): none wrong, about seven in ten read a part. Six others of 2,400 for each family of the plan: none wrong.

### Step 4: types and errors

**Done (2026-12-26).** How it works is told in [What DAX asks of them](#what-dax-asks-of-them); what it refuses, in [the prototype](#the-prototype). Our own times: seed 649690, drawn after the build, `events`, `members`, `ledger`, `sensors` at 1 M rows, the first, second and fourth at 10 M,
and the real set of 9.6 M rows; 4 threads, and one thread on `events`, `ledger` (1 M), `sensors` (10 M) and the real set. The plan before and after, and the present engine, asked by turns, medians of three, caches emptied. Every answer was the same.

- **What the plan took already**: level. 317 questions on 4 threads 67.8 → 68.4 s, 147 on one thread 56.4 → 56.1 s. Each set's median ratio is between 0.99 and 1.02. Single questions vary by up to 1.4 times both ways, most of them under 20 ms; those of them asked again were level, but
  `RANKX` over a group (15.7 → 22.3 ms on `sensors` at 10 M, 12.7 → 17.9 ms on `ledger`), which may be a real loss of some milliseconds and was not looked into.
- **Errors that `IFERROR` drops**: 0.6 to 1.15 times the time before.
- **Whole numbers past 2^53, now answered by the plan.** Transformed by row, then grouped: 2.6 s, refusal and evaluator together, → 0.87 s at 10 M rows (`events`), 1.8 → 0.32 s (`sensors`). A plain sum by group, or for each member, is **slower than leaving it** was where a shape answers:
  534 → 693 ms on `events` at 10 M (the shape alone: 164 ms), 323 → 371 ms on the real set. That is the algebra of step 2.
- **What a refusal cost**: the time of the columns read before it, 0.8 s of the 2.6 s above. The bench has no question left that is refused.
- **Memory**, the most a process held: level, 5.6 GB on `events` at 10 M, 3.2 GB on the real set; less where the evaluator is no longer asked (`sensors` at 10 M, 1.4 → 1.1 GB).

The last commit, which adds whole numbers in one pass, was measured on their questions and a few others alone; the other figures are of the build before it.

**Left.**

- A `ROWNUMBER` over a table for each row whose rows nothing tells apart is still refused after data are read. (A join of too many rows, and rows that lead to several members, no longer are, but for the rows of a table themselves: step 5.)
- A column with more than 262,144 rows keeps, past these, the texts of 64 different errors for every 32,768 rows: an answer that would tell another one says that there were too many.
- Currency amounts beside whole numbers (`IF(c, amount, 0)`) are still added a cell at a time.
- Two faults of the reference that the plan does not copy: [G888](gaps-open.md#g888-generate-of-no-row-loses-the-columns-of-its-second-table-2026-12-26) and
  [G889](history/gaps-done.md#g889-whole-numbers-of-a-table-held-by-a-variable-of-the-expression-or-by-a-group-are-added-as-decimal-ones-2026-12-26-closed-2026-12-26). The second is corrected since; the comparisons allow for the first and nothing else.

### Conditions of cells, rows as filters, and memory (2026-12-27)

**Done**, branch `claude/engine-rows-memory`; the rules are in [A filter stays a condition](#a-filter-stays-a-condition) and [Memory](#memory-cancellation-roles-caches). They take the place of the losses told in the two sections of steps 5 and 7.

**Answers.** On the final code, six new seeds of 2,400 queries of every family (25 tests), and a family of conditions that differ by cell, on three kinds of models: none wrong. On the way the comparisons found, and the code now answers: a condition around a `FILTER` inside a filter; rows
kept as a filter that lead to a member a role hides; two filters of rows that meet; a blank the same for every member (corrected as on `claude/engine-texts-first`). Each is a query of `faults_found_stay_corrected`. Two differences that were there before are [G908](gaps-open.md#g908-two-answers-of-the-plan-by-blocks-that-are-not-the-general-evaluators-2026-12-26).
A seventh kind was the reference's own ([G894](gaps-open.md#g894-a-table-that-filters-itself-loses-the-rows-without-a-match-across-a-one-to-one-relationship-2026-12-26)).

**Refusals**, on the same draws as the tree the branch began from: 7,200 questions of reports, 1,250 → 1,129; the conditions of two seeds, 1,287 → 942 of 14,400 (this lot and what was joined with it since, one commit before the last); the other families level. The refusal past 134 million pairs is gone, but
for one cell alone and for a table that the query itself returns.

**Times.** Ours: release build, 4 virtual cores, seed 332220 drawn after the build, five unlike models at 1 M and 10 M rows, `scenes` (9.6 M) and the weather readings (45 M), 4 threads and 1; the engine as it is, the plan of `claude/engine-join` at 14ef6a7e and the plan now, by turns, medians of
three, caches emptied. 683 lines: every answer is the same, and nothing is left to the evaluator. Milliseconds at 9.6 to 45 M rows:

| | 4 threads: as it is | plan before | **plan now** | 1 thread: as it is | plan before | **plan now** |
|---|---|---|---|---|---|---|
| Rows of the facts as a filter, `scenes` | 24 | 2,674 | **12** | 45 | 3,998 | **41** |
| the same, `orders` / `claims` | 29 / 3.8 | 1,553 / 518 | **17 / 19** | 48 / 4.5 | 2,092 / 916 | **46 / 32** |
| Rows above the mean of their member, weather | 793 | 2,648 | **321** | 2,867 | 4,593 | **1,230** |
| the same, `zones` / `survey` | 5,352 / 641 | 1,488 / 138 | **241 / 133** | | | |
| A condition on a column that rows lead to several members of, weather | 34 | 368 | **34** | 123 | 947 | **130** |
| Members seen by such a column, weather | 32 | 2,710 | **30** | 120 | 4,196 | **116** |
| Up to the day shown, `scenes` | 19 | 104 | **19** | 64 | 364 | **68** |
| Members over the last 90 days, `scenes` | 386 | 569 | **330** | 596 | 824 | **554** |
| the same, `orders` / `claims` | 3,188 / 142 | 4,185 / 201 | **2,538 / 139** | 3,254 / 203 | 4,331 / 247 | **2,799 / 191** |
| A card that sums, a card that counts members (`scenes`) | 10 / 4.5 | 15 / 8.3 | **8.3 / 4.8** | 26 / 14 | 58 / 29 | **26 / 14** |
| New and returning members, `scenes` / `orders` / `claims` | 43 / 69 / 113 | 797 / 1,470 / 1,555 | **49 / 158 / 369** | 95 / 196 / 295 | 1,315 / 2,256 / 2,366 | **135 / 376 / 690** |

Against the plan before, over the 683 lines: 0.98 at the median, 120 faster by over 10 % and 1 ms, 16 slower; asked again with 7 to 11 rounds, one stays so (below). Against the engine as it is, over the 378 lines it was asked: 1.00 at the median, 65 faster, 58 slower.

**Memory**, the most a process held over all the questions of a set, MB: as it is, plan before, plan now.

| | `scenes` | weather | `orders` 10 M | `claims` 10 M | `survey` 10 M | `zones` 10 M |
|---|---|---|---|---|---|---|
| 4 threads | 1,330 / 3,420 / **1,342** | 525 / 1,729 / **364** | 799 / 1,632 / **790** | 590 / 1,523 / **615** | 1,324 / 1,388 / **1,131** | 332 / 1,364 / **312** |

By question, over the open file, `scenes` then `claims` and weather: rows as a filter 748 / 3,134 / **744** and 260 / 1,108 / **271**; up to the day 652 / 692 / **710**; members over 90 days 880 / 898 / **888**; new members 110 / 716 / **146** and 200 / 1,216 / **253**; above the mean of the member
488 / 1,478 / **185**; members seen 205 / 1,572 / **208**; a condition on the column 317 / 1,082 / **338**. The aim, at most a fifth over the engine as it is, is kept by all of them but new members, a third and a quarter over (36 and 53 MB).

**Left.**

- **New and returning members** on models of many members, 1.4 to 4 times the engine as it is: the first day of each member is read value by value on one thread. (The engine as it is may answer it wrong there: [G907](history/gaps-done.md#g907-new-members-of-a-period-are-miscounted-by-the-engine-as-it-is-where-members-and-periods-are-many-2026-12-27-closed-2026-12-27).)
- **Rows as a filter on `claims`**, 19 ms for 4: a condition on a column of a million values is judged value by value.
- **Whole numbers past 2^53 added over rows of several members** (`zones` at 10 M rows): 535 → 928 ms, for 1,275 → 775 MB. The pass adds decimal numbers and amounts, not these: their rows are still paired, now a part at a time.
- **A card beside its month before** (1.4 to 1.9 times), **year to date and last year** (1.5 to 1.8, 9 ms at most), **the last day with rows** (up to 1.8), ranks within a column that rows lead to several members of (1.2 to 1.3): as before this branch.
- Extremes and distinct values in a pass, conditions on two columns by which a scan would group, texts compared with a text of the cell: by parts or lists.

### Step 5: rows that lead to several members, and roles

**Done (2026-12-26).** The rules and how they run are in [rows that lead to several members](#rows-that-lead-to-several-members). They were written down from the documentation after the first version of the join ran, not before it.

**Answers.** On the final code, joined with step 4, six new seeds of 2,400 queries on each of three kinds of models, 43,200 queries: the models of the other comparisons; models where rows lead to several members in every way there is, with
questions of their own (measures of each table, members, blanks, conditions on such columns, relationships turned on, off or both ways); the same held to roles, fixed and by the reader's name. None wrong. Six more runs forced each of the three ways of
joining: none wrong. 14,400 queries over models whose roles hide texts that start by "hidden": no answer, error or reason of a refusal holds the word, and the same test fails when the reader is held to no role.
On the way the comparisons showed three faults of the prototype and three of the first version of this step; each is a query of `faults_found_stay_corrected`.

**Refusals**, on the same 14,400 drawn queries, before and after this step alone: 1,556 → 675, of which rows that lead to several members 779 → 0 and `GENERATE` of an empty table 126 → 0. With step 4 beside it, on models drawn wilder: 49 of 14,400 are left (0.3 %),
all of them a column of the model twice in a table ([G869](history/gaps-done.md#g869-a-renamed-column-of-the-model-is-read-from-the-wrong-row-2026-12-26-closed-2026-12-26)).

**Times.** Our own: release build of the final code, 4 virtual cores, the engine as it is and the plan by turns, medians of three, caches emptied. Twelve questions by a column that rows lead to several values of
(`oracles/open-bench/bridge_questions.py`), on three unlike models of seed 976069, drawn after the build (`survey`: panels of the respondents, through a bridge filtered both ways; `zones`: sellers of a zone, many-to-many; `calls`: cells seen from
their calls, filtered both ways), at 1 M and 10 M rows, and the real weather readings, 45 M rows, to which a small table of topics, ours, is related many-to-many. Before this step the plan refused all but a few of them, so "now" is also the time before it.
Nothing is refused, and wherever both answered the answers were the same.

| Milliseconds, now → by blocks | `survey` 10 M, 4 threads | `zones` 10 M, 4 threads | `calls` 10 M, 4 threads | weather 45 M, 4 threads | weather 45 M, 1 thread |
|---|---|---|---|---|---|
| Sum by the column | 24 → 24 | 4.8 → 5.1 | 5.3 → 5.2 | 26 → 28 | 94 → 84 |
| Members seen | 14 → 26 | 0.4 → 0.4 | 6.2 → 7.5 | 0.3 → 0.4 | 0.4 → 0.4 |
| Average of the column's members | 24 → 27 | 9.9 → 11 | 7.5 → 7.5 | 44 → 40 | 136 → 132 |
| Average of the members, by the column | 45 → 71 | 18 → 19 | 8.2 → 16 | 40 → 41 | 114 → 105 |
| Members past a value | 29 → 52 | 8.1 → 8.9 | 6.4 → 17 | 29 → 32 | 98 → 101 |
| Rows above the mean of the member | 188 → 537 | 551 → 1,392 | 23 → 381 | 1,750 → 16,130 | 5,590 → stopped at 20 s |
| A condition on the column | 20 → 18 | 11 → 122 | 9.2 → 8.0 | 43 → 571 | 114 → 1,182 |
| Rank within the column | 46 → 53 | 17 → 18 | 11 → 15 | 45 → 44 | 120 → 119 |
| Share of the column | stopped at 20 s → 57 | 369 → 18 | stopped at 20 s → 20 | stopped at 20 s → 45 | stopped at 20 s → 123 |
| First rows of each | 153 → 76 | 105 → 18 | 223 → 21 | 431 → 39 | 1,546 → 121 |

- **Faster**: shares and first rows of each, 1.4 to over 1,000 times. **Level**: what the store's scan by classes answers for both. **Slower**: members seen, counted or averaged, up to 2.6 times (31 ms at most); rows above the mean of
  their member, up to 16 times, and 9 times on the largest set; a condition on the column, up to 13 times where rows lead to several members of it. The last two are what is left below.
- The most a process held: 0.12 to 0.22 GB by the plan at 1 M rows (0.07 to 0.12 now), 0.6 to 1.2 GB at 10 M (0.15 to 0.20), 2.4 GB on the 45 M (0.43).

**Left.**

- Conditions with a value of their own for each cell or member, and the rows of a table in many cells: **done** since ([figures](#conditions-of-cells-rows-as-filters-and-memory-2026-12-27)); the lines of the table above that tell of them are those of before.
- Members past a value, and the average of members, are folded from pairs of cell and member: step 2.
- The blank member under a role (G872): both answers are above, neither was taken for right.

### No question refused (2026-12-27)

Branch `claude/no-question-refused`: causes 1 to 5 of the list that *What stays with the evaluator* was, and whatever else the draws showed refused. Off by default, as the rest.

**Refused, before and after**, of the 14,400 questions made of what reports ask that six seeds draw (710001 to 710006):

| Cause | Before | After |
|---|---|---|
| `SUMMARIZE` with values of other rows than the group's | 515 | 0 |
| A filter on several columns of which one is removed | 325 | 0 |
| `SUMMARIZE` by a column its rows are not led to | 252 | 0: the evaluator's error, told where it is read |
| `SUMMARIZECOLUMNS` in a cell, or under rows as a filter | 272 | 0 |
| Rows as a filter under another relationship | 189 | 0 |
| Questions about a type | 181 | 0 |
| A column that rows do not lead to one value of | 91 | 0 |
| Queries that are not valid, which nobody evaluates | 91 | not counted |
| Rows of a table without a key that filter another | 82 | 0 |
| Several columns of a table with unmatched rows | 62 | 0 |
| Windows, and rows in an order the question does not tell | 32 | 0 |
| A column of the model twice | 31 | 0 |
| `ALLSELECTED` of several columns, or of some of a filter | 21 | 0 |
| The blank of a row beside unmatched rows; many lists | 19 | 0 |
| **All** | **2,163** | **0** |

Elsewhere, on three of these seeds: lists and pages 362 of 7,200 before, texts 1,538 of 7,200 (columns that no row has, or `RELATED` to a table no row leads to: errors, now told by the plan), numbers of a row 52; none after. Reports' own 880 questions: 3 before, none after. Every comparison now fails when a question is left
to the evaluator, where one said so before.

**Answers.** On the final code, six seeds not drawn before (68164365, 48626960, 28562546, 84501703, 14925301, 32349170) of 2,400 on every family of the plan, five of them new (`preview_eval_batch_refused_tests.rs`: windows, groupings of any rows, filters that lose a column, tables in cells, on models with several members, roles, calculation items, or none):
316,800 questions, all taken, none wrong. One is told unlike and is not wrong: a sum of 9 × 10^15 is written as a whole number by the plan and with `.0` by the evaluator. On the code before its last changes one sum, of four more seeds, differs in its sixteenth digit. Both are there without the branch ([G908](gaps-open.md#g908-two-answers-of-the-plan-by-blocks-that-are-not-the-general-evaluators-2026-12-26)).

Wrong answers that the draws found on the way, each corrected and kept in `faults_found_stay_corrected`. Older than the branch: the blank row that a role hides counts in the filters of `CALCULATE`; values all blank keep the rows without a match; a table without a row lost its blank member in a list; the error of a day that `LASTNONBLANKVALUE` does not
choose was told ([G908](gaps-open.md#g908-two-answers-of-the-plan-by-blocks-that-are-not-the-general-evaluators-2026-12-26)); the values of `SUMMARIZE` inside an iterator were under the iterator's row, which the rows of the group replace (a sum by year told for the year where the evaluator tells the whole). `ALLSELECTED` of one column of a filter on several restored it value by value. Of the branch's own making, and gone before its first figures: ties of a window, the order of a `ROLLUP`'s rows.

**Times.** Seed 775950, drawn after the first of the last builds and not used to choose what to correct but for `SUMMARIZE` of the facts and groups of two tables; sixteen questions the plan refused ([refused_questions.py](../oracles/open-bench/refused_questions.py)); the engine as it is and the plan by turns, medians of three, caches emptied, 4 threads. ms, the engine as it is / the plan. No answer differs where both have one:

| | claims, 1 M | orders, 1 M | calls, 1 M | claims, 10 M | orders, 10 M | calls, 10 M |
|---|---|---|---|---|---|---|
| The month before | 5.5 / 2.6 | 16 / 5.9 | 6.7 / 2.8 | 10 / 8.5 | 24 / 19 | 13 / 8.2 |
| A running total | 6.6 / 2.6 | 25 / 4.9 | 12 / 3.1 | 13 / 7.9 | 29 / 9.2 | 15 / 8.0 |
| The mean of three months | 8.4 / 2.5 | 27 / 5.8 | 12 / 3.1 | 19 / 8.5 | 46 / 11 | 22 / 8.7 |
| The best of each group | 33 / 16 | 115 / 48 | 15 / 7.3 | 73 / 41 | 145 / 67 | 58 / 21 |
| A rank told by the filters | 5.6 / 3.9 | 7.7 / 4.2 | 36 / 3.5 | 42 / 30 | 32 / 23 | 294 / 18 |
| Groups of the facts | 89 / **100** | 314 / 53 | 62 / 50 | 988 / **1,197** | 1,486 / 659 | 656 / 608 |
| Groups of kept facts | 2,344 / 107 | over 6 s / 105 | 3,139 / 89 | over 10 s / 1,349 | over 10 s / 1,339 | 9,788 / 1,257 |
| A mean of groups | over 6 s / 4.3 | over 6 s / 5.0 | 50 / 4.4 | over 10 s / 25 | over 10 s / 52 | 804 / 27 |
| Groups of rows given a column | 213 / 10 | 32 / 12 | 30 / 12 | 2,775 / 98 | 398 / 96 | 514 / 108 |
| A pair of which one goes | 144 / 17 | 981 / 108 | 720 / 37 | 177 / 29 | 3,774 / 145 | 973 / 85 |
| Groups of two tables | 91 / 38 | 68 / 32 | 39 / 32 | 828 / 382 | 719 / 319 | 696 / 253 |
| One set for all the cells | 51 / 5.1 | 462 / 8.1 | 80 / 4.2 | 97 / 32 | 568 / 29 | 104 / 14 |
| A grouping in each cell | 3.1 / 2.9 | 4.1 / 4.2 | 3.2 / 2.7 | 12 / 12 | 19 / 17 | 12 / 13 |
| A grouping in cells of two columns | 149 / 139 | 112 / 104 | 9.7 / **12** | 703 / 713 | 538 / **631** | 47 / 42 |
| What is shown, of two columns | 53 / 2.7 | 1,001 / 12 | 42 / 2.5 | 59 / 6.5 | 1,000 / 17 | 50 / 6.7 |
| A question about a type | 0.7 / 0.6 | 3.6 / 2.8 | 6.7 / 2.4 | 0.8 / 0.6 | 12 / 10 | 13 / 9.2 |

**Slower by over 10 % than the engine as it is**, over these sets, 4 threads and one:

- the facts grouped with a value of other rows beside (`G1`), on `claims` alone: 89 → 100 ms at 1 M rows and 988 → 1,197 at 10 M on 4 threads, 132 → 179 and 1.70 → 2.34 s on one. The facts lead to three tables, whose keys are all read for the filter that a group's rows are;
- a grouping in each cell (`C2`, `C1`), asked cell by cell: on `calls` 9.7 → 12.0 ms at 1 M rows (12.8 → 18.7 on one thread) and, on one thread, 45 → 64 at 10 M; on `orders` 538 → 631 at 10 M, 4 threads.

At 10 M rows on one thread one round was asked, not three. On one thread the others are as in the table: `A1` 942 → 29 ms, `W3` 252 → 26, `F1` 3,541 → 265 (`orders`, 10 M rows).

**Memory.** The most a process held over the sixteen questions, 4 threads, the engine as it is and the plan: 1,903 and 329 MB (`claims`, 1 M rows), 2,301 and 254 (`orders`), 1,958 and 269 (`calls`); at 10 M rows 4,263 and 2,036, 6,186 and 1,407, 7,502 and 1,692.

**Left.** What is asked a row at a time is to be made by blocks ([G923](gaps-open.md#g923-what-the-plan-by-blocks-asks-a-row-at-a-time-2026-12-27)); a window without a relation follows the evaluator, which has two answers ([G924](gaps-open.md#g924-a-window-that-names-no-relation-has-two-answers-inside-an-iterator-2026-12-27)). No run on Windows, on macOS or in the browser, and nothing here was asked of Desktop.

### One tree (2026-12-27)

`claude/engine-one-tree`, then `claude/engine-one-tree-end`, join `columns-in-parts` (with it `engine-rivals` and `engine-texts-first`), `numbers-by-their-values`, `engine-join` at dacebd1f, `engine-rows-memory` at 571629e47 and `lead-merge-1225c` at 7f4e38fa1. One operator does what two did: conditions as filters of the scan, rows that filters
were made of (which name each of their tables), whether a relationship is changed under them.

**No gain was lost.** Each branch's own build and the joined one, by turns, 4 threads, no table kept: 193 lines of conditions, numbers, parts, ranks and rows on seven drawn models and the two real sets, and 428 of folds, ranks, lists, members reached by several ways and pages of a report on six models and the real sets. Against the least of the three
branches the median is 1.01. The lines slower by over 10 % were asked again in nine to fifteen rounds; two stayed so and were corrected, as was a third of our own making.

| Milliseconds, 10 M rows, 4 threads | Best branch | Joined, before | Now | What it was |
|---|---|---|---|---|
| Members over the last 90 days, `scenes` | 330 (its own run) | 317 | 164 to 182 | groups by day for each member: now by stretch of days |
| Rows of one beginning, first and last letters, `orders` | 9.1 to 11 | 51 to 60 | 4.0 to 9.0 | a column of amounts was taken for one that may hold whole numbers |
| Numbers read from texts mostly blank, `survey` | 86 | 256 | 100 | asked of the evaluator value by value, on one thread |
| A key of two columns with a million results, `claims` | 490 | 734 | 569 (582 for the branches in that run) | a pass was tried, then dropped: a sample of 4,096 rows now says so first |

The bench beside other engines was run on this tree too; its figures are kept apart (`oracles/open-bench/`).

**Answers.** On the final code, twelve seeds not drawn before (511760, 662757, 746055, 216900, 208433, 953679, 143705, 5233098, 3644640, 6162371, 8129148, 2683073) of 2,400 on every family of the plan: 432,000 questions, and as many folds, parts and texts again, none wrong. The rounds before found, and the code now answers: numbers held by row read at the rows of others, where a row was asked for each value of a column (in the engine as it is too, on this tree alone); an average of whole numbers in the place of amounts not told as an amount (`IFERROR(T[Qty], T[Price])`; the evaluator itself told it
by the rows it met, and tells it by the type now). Two faults known before are right on the joined tree or are left: the filter by a table whose one row is the blank one is right; `LASTNONBLANKVALUE` past a day whose value overflows is not ([G908](gaps-open.md#g908-two-answers-of-the-plan-by-blocks-that-are-not-the-general-evaluators-2026-12-26)).

**Refused.** Of the 166 questions of the bench beside the other engines and of the pages, none. Of the drawn ones, 12,779 of 403,200 (3.2 %), and 4,408 of the 28,800 made of what reports ask (15 %). Of the first: a column that rows do not lead to one value of 4,648, a column of the model twice in a table 2,952, rows as a filter under another relationship 2,827, a column without a row context 1,796, a table without a key that filters another 1,048, `RELATED` without a row that leads there 800, a row that leads to none of a table it filters 199, the rest under 200 each.

**Memory and loading**, a process that asks all the questions of a set, 4 threads; the engine as it is, the plan of `numbers-by-their-values`, the plan now:

| | `events` | `sensors` | `ledger` | `orders` | `scenes` | weather, 45 M |
|---|---|---|---|---|---|---|
| Most held, MB | 1,110 / 1,091 / **900** | 869 / 807 / **694** | 672 / 683 / **517** | 518 / 545 / **401** | 3,625 / 5,327 / **3,609** | 752 / 1,797 / **749** |
| Loading, s | 0.49 / 0.46 / 0.44 | 0.23 / 0.21 / 0.21 | 0.27 / 0.28 / 0.27 | 0.31 / 0.28 / 0.29 | 0.95 / 0.94 / 0.93 | 0.57 / 0.55 / 0.59 |

### The steps joined (2026-12-27)

The six branches of steps 1 to 7 are one tree (`claude/engine-join`): texts, types and errors, old ideas with pages and lists, several members and roles, visuals and cells, folds. All six were finished; none is left out. Where two had written the same thing, one stays:

| Written twice | What stays | What goes, and what it alone had |
|---|---|---|
| Errors in the blocks of an expression | the errors of a block, numbered, their text held once; whole numbers past 2^53 as such; `IFERROR` and `ISERROR` as nodes | the second way of `engine-texts`; the name of a measure told with its error inside a block was taken from it |
| Rows of a table as filters | those of `engine-visuals-cells`: tables without a key, lists of rows | those of `engine-old-ideas`; a row whose key is taken away still filters by its other columns, and G893 is left to the evaluator |
| Conditions that depend on the row, lists of values | the join of `engine-several-members`, where rows may lead to several members; the lists of `engine-visuals-cells` are judged in it | the second join of `engine-visuals-cells` |
| A condition that is one for all the rows | a filter of the store (`engine-old-ideas`) | - |
| Whether the sums of a column are exact | the check of `engine-folds`, told once for a column | that of `engine-old-ideas` |
| The operator of a condition | its text, beside its function | the side of the value (`engine-old-ideas`), the list of operators (`engine-folds`) |

**Answers.** On the final code, six new seeds of 2,400 queries on every family the branches added, nine of them (ordinary models, lists and pages, members reached by several ways and each way of joining them, roles, what reports ask, texts, folds, values made of counts): 158,400 queries
and expressions drawn, none wrong. On the code before its last change, which only chooses how sums are scanned, eighteen other seeds: 475,200, none wrong. The rounds before them, on other seeds, found one or two wrong answers each, down to one in some 390,000 draws; each round was run on seeds not drawn before, and each fault has its query in `faults_found_stay_corrected`, seen wrong
without its correction. Most were there before the branches met, and rare; those that the joining made:

- a count and zero added up were taken for a comparison with zero; an expression of texts beside a variable that is a table called itself without end; members listed under one value of a column were given values under another, where a row around the iterator replaces the
  cell's filter; a blank amount plus one under a calculation item had the wrong type.

The others: truths for some rows and nothing for others gave `FALSE`; a member whose value is a blank constant was counted; a cell that a filter given as rows empties kept its value in a visual; two filters made of rows, once one list, were let under another
relationship; rows without a match across a one-to-one relationship were given to a blank member, or the blank row to no row; amounts that one double stands for had two ranks; a cell without a row of its own did not see the facts without a match behind a blank row; days that filter a table by two ways were taken one by one; facts under a
blank row that a role hides were given to a member (the engine as it is does so too, G872); of a number and an amount that tie, the last one's type was told.

Known differences that are the reference's own are allowed for: G888, G889, G894, and which of zero and minus zero stands for a group of both.

**Refused.** On the final code:

| Drawn, six seeds of 2,400 | Left by the branch that drew them | Left by the joined tree |
|---|---|---|
| What reports ask (`engine-visuals-cells` with step 4) | 4,196 | 2,293 |
| Pieces of texts, ranks and members (texts with old ideas: some 1,580) | 49 (`engine-several-members`, on six other seeds) | 48, a column of the model twice in a table |
| Lists and pages (old ideas with texts) | some 2,040, on six other seeds | 665 |
| Values made of counts | - | 0 |

Followed query by query (the first line on these seeds, the second and third on one seed): of those a branch took, one is left. It uses another relationship under rows as a filter,
where the branch had lost the mark that they were rows: the same loss gave a wrong answer elsewhere. Of the 880 questions of reports, 3 are left, as before.

**Times.** Seed 472545, drawn after the build, the models the branches used at 1 M and 10 M rows, and the real set of 9.6 M; each branch's own build and the joined one by turns, medians of three, caches emptied. **No answer differs, and none is refused.** All the questions of a set together, in ms, at 10 M rows:

| Questions | Set | 4 threads: branch | joined | 1 thread: branch | joined |
|---|---|---|---|---|---|
| Texts, ranks, members, against `engine-folds` | `events` | 17,281 | 8,507 | 39,105 | 22,637 |
| | `members` | 3,117 | 2,153 | 6,419 | 5,190 |
| | `sensors` | 10,611 | 4,509 | 20,409 | 11,716 |
| | real set | 8,292 | 2,415 | 20,414 | 7,086 |
| The same, against `engine-texts` | `events` | 23,910 | 8,479 | 48,990 | 22,387 |
| | `members` | 7,776 | 2,254 | 13,292 | 5,380 |
| | `sensors` | 6,290 | 4,129 | 16,993 | 11,387 |
| | real set | 4,471 | 2,744 | 9,886 | 7,119 |
| Lists and pages, against `engine-old-ideas` | `events` | 1,917 | 1,883 | 5,324 | 5,408 |
| | `members` | 1,881 | 1,557 | 3,670 | 2,851 |
| | `sensors` | 594 | 446 | 1,650 | 1,212 |
| Members reached by several ways, against `engine-several-members` | `zones` | 2,947 | 1,941 | 6,161 | 3,428 |
| What reports ask, against `engine-visuals-cells` | `claims` | 9,808 | 3,764 | 21,156 | 8,757 |
| | `orders` | 15,630 | 12,210 | 22,527 | 14,776 |
| | real set | 7,587 | 5,642 | 12,526 | 9,481 |

At 1 M rows every total is lower too, but lists and pages on `members`, 4 threads (233 → 246). The lines slower by over 10 % and 1 ms were asked again, nine rounds: three stay so. A rank in the measure on `sensors`, 1 M rows, one thread, 11.4 → 13.1 ms; the share of a column that rows lead to several values of, on `zones`, 1 M rows, one thread, 185 → 207 ms, not looked into; and the rows above their group's mean on `events`, 10 M rows, one thread,
2.0 → 2.3 s, which the branch's plan refused and the engine as it is answered. Two seeds before this one, 946620 and 355957, were read on the way, and what they showed was corrected; they said the same.

**Memory.** The most a process held over all its questions, 10 M rows, 4 threads, branch → joined: `events` 2,595 → 1,812 MB (folds) and 2,489 → 1,813 (texts), `sensors` 1,354 → 1,277, `claims` 3,275 → 1,782, `orders` 4,418 → 4,237, `zones` 1,310 → 781, the real set 3,241 → 1,749; lists and pages level.
On another seed `sensors` took more than the texts' branch alone, 1,668 → 2,281 MB, as the folds' did (2,261).

**What was corrected for time**, each a rule of an operator, none a wording:

- a condition on a column of few values is a list of the values it keeps, so that the store adds up its groups: a running total to the day shown went from 693 back to 35 ms (10 M rows);
- several sums share a scan only where there is a grouping and their values fit the first-level cache;
- a function of a short text is computed once in a block where it comes again;
- a total beside its parts is added up from them; the largest value of a column is looked for by every thread; a function of a truth is asked twice, not for each row; the entries of a fold, which are wide, are sorted by place.

**Left.** The rows above the mean of each member without any group, and what the sections above leave. The last 90 days by member on `orders` passed the memory budget on one of three seeds and went to the evaluator, as before. No run on Windows, on macOS or in the browser.
