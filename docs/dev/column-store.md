# The column store

This page is for people who change how columns are scanned, grouped and added up. What asks the store is the plan of a question ([engine.md](engine.md)); what is kept of its answers is in
[kept-results.md](kept-results.md). A file named here without a folder is in `crates/engine/src/`.

## Codes, groups and scans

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

- **Bitmaps** (`distinct_bits`): a bit for each value of each group. A worker marks bitmaps of its own up to 8 MiB (`OWN_BYTES`) and, all the workers' together, 8 bytes a row (`OWN_A_ROW`).
  Past that, rows are written to pieces of the bitmaps, and one task marks each piece. Rows in the order of their groups are looked for first (`marked_apart`).
- **Lists** (`distinct_lists`): the values each group holds, sorted. They are taken when the bitmaps would pass 64 MiB (`MAX_DENSE_DISTINCT_BYTES` in the engine).
- **Groups that are attributes of the counted values** (`distinct_own`): the customers of each city, counted on the customer's key. The rows are scanned without the groups, and the values found
  are dealt out.

Groups are put together, or counted, on one thread under 2 MiB of bitmaps (`SHARED_WORDS`): a worker that the system wakes on the caller's processor starts some milliseconds late.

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
  by the plan is in [Every group in one reading](engine.md#every-group-in-one-reading).
- `crates/scan/src/members.rs` folds the groups of a fine grouping into the cells of a coarser one, keeping none: the total of each customer of each day, then their average by day.
- `crates/scan/src/routed.rs` puts the rows together by group first, when a sink reads tables no cache holds.

Codes are looked up last, for the groups written. The order of the groups is that of their first rows, whatever the threads: the evaluation relies on it.

Tests: `firsts_tests.rs`, `every_tests.rs`, `members_tests.rs`.

## Asking the store

`Engine` turns a filter context (`FCtx`) into requests. Everything here gives what evaluating each cell and each row alone would give. A way that cannot be sure of that says so (`None`), and
another one answers.

### Whose files these are

The files named `preview_eval_*.rs` without `batch` are the store and what stands around it: the plan asks them all. Those that end in `_judge.rs` or `_judge_rows.rs` are
[the judge of the tests](engine.md#the-judge-of-the-tests), and no program holds them.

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
- **Columns told by another** are read through it: an id and its name in one table ([Facts of a column](kept-results.md#facts-of-a-column)).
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
  groups](engine.md#the-first-rows-of-many-groups). The rows of the first values are found once and read alone (`preview_eval_fewrows.rs`).

Tests: `preview_eval_rowlist_tests.rs`, `preview_eval_leading_tests.rs`.

### Columns made of an expression

`LEFT(Sales[Order], 2)` or `HOUR(Sales[At])` has one answer for each different value of the column. `OfOne` (`preview_eval_ofone.rs`) computes it on the threads, from the value where it is stored:
a piece of a text is a piece of the stored one, and no text is made.

Only what is sure is computed. An error, a date joined to a text or a whole number past what a double holds is *no answer*, and the evaluator is asked for that value. Pieces of texts are cut by
`preview_eval_pieces.rs`, functions of values are the evaluator's.

The blocks above read such parts of an expression through it. `preview_eval_made.rs` tells when a column can be made so, and the plan
has [keys made in the question](engine.md#keys-made-in-the-question). Of two texts the store holds as one, the first row's spelling is kept.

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

Which rows a role keeps, several roles and the blank row are told at the head of the file. What is left to the plan: [Roles](engine.md#roles). Tests: `preview_eval_rls_tests.rs`,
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
made. Ranks and windows are the plan's own operators ([windows](engine.md#windows)).

Tests: `preview_eval_arranged_tests.rs`, `crates/scan/src/between.rs`.

### First rows of a visual

`preview_eval_first.rs` counts the rows of a long table or of an export without their values and makes the first 8,000 alone (`Near`), the rest when a reader goes past them; `_first_moved.rs`
does so for values of other days; `preview_columns.rs` keeps a large result as columns; `preview_window_rows.rs` finds a window far down, passing over the rows before it. The first rows of a query
are in [first rows and pages](engine.md#first-rows-and-pages).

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
drawn at random](engine.md#loop-cuts-drawn-at-random)).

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
