# Kept results and limits

What the engine keeps from one question to the next, which aggregations it makes for a report, and the limits a request lives under. How a question is answered is in [engine.md](engine.md); what
reads the columns is in [column-store.md](column-store.md). A file named here without a folder is in `crates/engine/src/`.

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
- The kept scan has at most a group for two rows, and four at most are tried, the smallest first, of those that group by what is asked for (`telling`). The scan of a slicer's second choice, by every choice, is read at once (`by_choices`), never looked for.
- Kept scans are filed by aggregation, column, relationships and filters (`preview_eval_entries.rs`), so that a search does not look at all of them.
- The finer scan has to come first: the plan reads both at once ([Periods beside a number](engine.md#periods-beside-a-number)).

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
lives under](engine.md#limits-a-question-lives-under).
