# Engine review, December 2026: what is still worth optimizing

A measured review of 2026-12-21 (main at 0.11.0), not an implementation: nothing below has landed,
and no gap is open for it yet. Workload: the engine bench's star schema (`xtask/engine-bench`) at
10 M sales rows with 2,000,000 customers (its `bigdim` variant), and the measures and visuals a
report author writes on it. Release build, aggregations off, `dax.clear_cache` before each run, on
a Windows laptop (20 logical processors) shared with other builds: the Load column is what those
builds used meanwhile, so read ratios rather than seconds. Ranges are of three runs or more unless
marked `n=1`. "Prototype": built, timed against the same binary with the change off, its answers
compared, then removed. "Rewrite": the same question asked in DAX the engine already answers fast.
"Kernel": a separate loop over the same packed columns. "Estimate": none of these.

## Ranked by the gain a person perceives, over effort

| # | What waits | Today | After | Load | Known by | Risk to exact results | Effort |
|---|---|---|---|---|---|---|---|
| 1 | Sorting the rows of a large table, matrix or slicer | table of 2 M customers 111–129 s; 200,000-cell matrix 11.3–12.4 s | 14–21 s; 1.6–1.7 s | 59–94 % | prototype | none: same comparison | S |
| 2 | Margins: a `SUMX` that is not one product | 15–34 s; refused on the canvas | 0.09–0.54 s | 28–93 % | rewrite, kernel | none for whole and Currency numbers, last digits of doubles | S, then L |
| 3 | Running total by day | 6.0–9.3 s; refused on the canvas | 0.09–0.13 s | 33–92 % | rewrite | low | S |
| 4 | Refreshing a file with a large text column | 59–68 s | 35–44 s | 86–93 % | prototype | low | S |
| 5 | Distinct counts over sliding periods | 6.5–8.5 s | 0.9–1.4 s | 60–91 % | prototype | none | S |
| 6 | Visuals of many cells, or of ratios by customer | 3–12 s, or refused | 0.2–1.8 s | 63–94 % | prototype (part), rewrite | medium | M |
| 7 | `FILTER` over the fact table as a filter | 1.9–6.1 s | 0.04–0.10 s | 46–93 % | rewrite (one column) | medium | M |
| 8 | New, returning and best customers | 4 s to over 40 s, or refused | about 1 s | 52–95 % | estimate | medium | L |
| 9 | Detail tables (date, customer, product) | refused | 7–8 s | 51 % | the export's path | low | M |
| 10 | Standard deviation of an amount by store | 4.9–5.1 s | about 0.2 s | 47–60 % | estimate | medium: doubles | M |

Overlaps: 1 and 6 touch the end of a visual's evaluation, where G212 works: land them after it. 6
and 9 extend G70 and G159. Nothing here overlaps G221.

## Evidence

**1. Sort keys are rebuilt at every comparison.** `Sorter::sort` (`crates/engine/src/preview.rs`)
calls `compare`, whose `sort_key` builds a text's collation key, and clones both cells, for each
pair compared, on one thread: 90 % of the time of the customer table and of the store × product
matrix, two thirds of a product × month matrix and of a customer slicer. The prototype makes each
row's keys once, then sorts 64 runs on the scan pool with the same comparison and tie order.
Product × month goes from 2.9–3.5 s to 1.3–1.4 s, the slicer from 6.5–7.0 s to 3.2–3.6 s; the
windows read back were identical. Holding the keys raised the slicer's peak from 1.1 to 1.7 GB:
sorting a stored column by its dictionary's order would avoid them. By reading the code, the keys
became this costly with G53's text order of 2026-12-17.

**2. A row expression that is not one product runs row by row, on one thread.** `product_factors`
(`preview_eval_iterx.rs`) turns a `SUMX` into a grouped scan only for `*`. The usual margin,
`SUMX(Sales, Sales[Amount] - Sales[Quantity] * RELATED(Product[Price]))`, goes through
`iterate_table_scan` and `each_with`: 14.7–20.8 s for the total, 22–34 s by month. On the canvas a
margin by category is refused at the 5 s limit. A quarter to a third of the time is `related_value`
working out on every row which tables that row reaches, another third allocation. *Step one (S)*:
split sums and differences into terms that are each a column or an exact product; written by hand
as two `SUMX`, the margin takes 525–536 ms by month and 86–88 ms by category. *Step two (L)*:
evaluate arithmetic, `IF` and `RELATED` by blocks of rows; a kernel computes the margin by month in
25–54 ms on 20 threads (341–345 ms on one). Whole and Currency sums are exact in any order. Sums of
doubles (Currency × Currency, 14–20 s today) need a fixed merge order to repeat bit for bit; it
is not today's, so last digits may change (today's tests accept a difference of 1e-9).

**3. The constant part of a `FILTER` condition is evaluated on every row.** In
`CALCULATE([Sales], FILTER(ALL('Date'[Date]), 'Date'[Date] <= MAX('Date'[Date])))`, `filter_tab`
(`preview_eval.rs`) computes the maximum 1,826 times for each of 1,826 days. With it in a `VAR`, the
query takes 86–131 ms. Change: evaluate once the parts that read neither the iterated row, `EARLIER`,
a measure nor a volatile function, and only when a row reaches them, so that an error in a branch
never taken stays unseen. Over `ALLSELECTED('Date')`, the whole table, the query takes 10.4–11.8 s
and the `VAR` does not help: `filter_by_codes` (`preview_eval_storage.rs`) should also compare a
column with a constant through the dictionary's order.

**4. A refresh makes text canonical again at each stage.** `TextStorage::canonicalize`
(`crates/vertipaq/src/system/collation.rs`) hashes and copies every distinct text. Loading
(`datasrc.rs`, `pbix_struct.rs`) and encoding (`crates/pbix/src/structural.rs`, `stored_text` and the
end of the encoder) each call it on text already canonical. The prototype first checks whether every
distinct text is in its stored form, then keeps the column. Refreshed in three pairs run side by
side, the file was ready 1.5 to 1.9 times sooner, with 49–53 s of processor time instead of 75–80.
(Run one after the other, the ranges overlapped, 34–70 s against 44–62 s: the other builds' load moved more
than the gain.) Built from CSV: 61–81 s instead of 85–132. The files answer five checks identically
(rows, totals, distinct counts). It covers en-US only; a "canonical" mark passed between stages
would cover every culture. Encoding columns side by side was tried and gained nothing here
(59–85 s): one text column dominates. Adding a relationship also reads the whole customer table to
check that its key is unique (39 % of the build once text is fixed), which the dictionary already
knows.

**5. Distinct counts over sliding or cumulative periods sort every id again.**
`SparseDistinct::count_union` (`crates/scan/src/lib.rs`) copies and sorts the customers of each day of
the period. A bitmap, used when they are many, gives the same counts; year to date by month goes from
2.2–3.8 s to 0.6–1.0 s.

**6. A visual asks for its measures one cell at a time.** `general::evaluate` and `candidate_row`
(`preview_eval.rs`) refuse past 20,000 combinations or 5 s. `dax.evaluate` computes plain
aggregations as whole columns (`summarize_columns_eval`), but a `DIVIDE`, a difference or last year's
value falls back to cells: a customer table with such measures is refused on the canvas and does
not finish in 40 s as a query, where its plain sum takes 1.4–1.8 s. Raising the canvas limits, with 1
in place, gave 0.2–0.3 s for product × month and 0.8–1.3 s for store × product, but the customer
table still stopped at 5 s. What is needed: composite measures computed over columns of cells, for
visuals too.

**7. `FILTER(Sales, …)` as a filter argument becomes a list of rows**, hashed and mapped back to codes
for each cell (`rows_filters`, `propagate_codes`, `filter_fp`). `Sales[Amount] > 1000` written on the
column gives the same answer in 42–102 ms instead of 2.4–2.7 s. A condition on two columns takes
3.0–6.1 s and has no such rewrite. Risk: such a filter also restricts the tables Sales reaches, so
the shortcut holds only for measures that read Sales alone.

**8. Sets of customers are tables of values, not dictionary codes.** New customers by year take
38–40 s, by month over 40 s; returning customers 6.9–8.6 s; customers over an amount, through
`ADDCOLUMNS`, 3.8–7.7 s; `RANKX` over customers 19–25 s. An average per customer and year is refused
(2,000,000 rows of `SUMMARIZE`), but only after 42–55 s and up to 6.1 GB: checking that limit first
is a small fix of its own. The time goes to building row keys, hashing them and finding their codes
again (`stored_row_key`, `code_of`, `tab_filters`). The estimate rests on the bench's two customer
queries that already work on codes, 0.7 s each.

**9. Detail tables are refused**, past 20,000 combinations on the canvas and 50,000,000 in
`dax.evaluate`, because `combos` crosses each table's values where the fact holds 10 M rows. The
visual's own export writes its first 30,000 rows in 7.0–8.2 s through `Eval::top_rows`, which the
canvas could use; under 5 s would need more work. Grouping all the fact's rows is no answer: over
20 s and 3.1 GB.

**10. `STDEV.P` of a column of many values** scans the fact once per store, on one thread
(`aggregate`, `preview_eval.rs`); a grouped sum of squares would scan it once.

## Checked and already good

- The engine bench, cold: its 22 queries 0.5–178 ms and its 14 for large dimensions 19 ms to 1.0 s on
  this file, its 14 for skewed data 1 ms to 1.2 s on theirs (medians, load up to 98 %). A query
  that first reads a large dictionary takes 1 to 2 s, once.
- Opening the 178 MB file: 0.19–0.36 s and 418 MB; its first visual 59–121 ms later.
- Scrolling a 10 M-row table: 0.3–0.4 ms a page anywhere; sorting it 0.4 s, filtering it 41 ms.
- Saving: 0.5 s after adding a page, 1.9 s after adding 29 measures and 46 visuals.
- Time intelligence (year to date, last year, rolling 12 months) by month, category or day, and
  snowflakes: 6–131 ms (`n=1` each).
- A page of 20 visuals: 6.1–6.8 s, of which 5.0 s is one refused margin (2) and 1.1 s a table by
  city; the 18 others take 0.25 s or less each. Its peak memory is 0.85 GB.

## Not measured

- 100 M rows, not to crowd the other builds. Finding 2 grows with the fact's rows, 1 and 8 with the
  customers, so they are worse there.
- Linux, macOS, the browser app, DirectQuery, and data larger than memory.
- Lock waits: no lock was instrumented; the sampled stacks showed single-threaded work, not waiting.
- The gains of 8 and 10 are estimates, and those of 2, 3 and 7 are for the DAX rewritten, not for a
  changed engine. The prototypes' text was ASCII, in one culture; no test suite ran on them.
