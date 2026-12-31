# What the old modules know

Step 1 of the engine that answers every question by blocks ([batch-evaluation.md](dev/batch-evaluation.md#what-to-do), gap
[G868](gaps-open.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26)): each module that answers questions today, its idea, and the operator or the rule of the plan that takes it. A trick
that serves one wording is not taken; the general rule that covers its questions is named instead.

**128 modules, none left out** (2026-12-26): 100 of the evaluator (`preview_eval*.rs`, the plan's own and the tests apart), of which 75 have an idea about how to answer and 25 are functions or what
surrounds them; the 6 of the columns (`preview_store*.rs`); the 22 of `crates/scan`. Each was read against its code, by helper agents, one for each group; a sample of the claims the plan leans on (nothing calls `ordered`, `fan` may say no, what `vector_agg` reaches, the bounds of `upto`) was then checked again by hand. Where a header said
something else than its code, the code is what is told here ([the differences](#headers-that-do-not-say-what-the-code-does)).

How to read the tables, brought up to date with step 6. *Italics* are the operators of [the design](dev/batch-evaluation.md#operators). **Have**: the plan does it already, or the store does beneath it. The last column is one question for each idea, as the engine answers it now
and by the plan: medians of three, caches emptied before each, on the [bench star](history/benchmarks-log.md) with 200,000 customers at 1 M rows, 4 threads. "left": the plan refuses it. A dash: not measured.

## What comes out of it

- **Five modules are one operator, which the plan lacked** (it has it since 2026-12-26 for the comparisons of `upto` and `within`, and for the days of a period as lists of runs; a state that slides, for extremes and medians, is not there): `periods`, `upto`, `spans`, `sweep` and `running`, and the ranges of `within`. *Running over places*: for each row of the frame, one or more runs of places in the order of
  a key, within a group. Three ways to run it, chosen by the aggregation: a difference of running totals (exact sums and counts), a state carried or sliding (extremes, distinct values, medians), the runs folded. No wording is in it: a function of dates
  gives runs, a comparison gives runs.
- **Two are one rule on *group* over *group***: `percell` and `members` (step 2). `linear` is the same algebra on products.
- **`vectors` is step 8, written already** for one kind of question: filter, value, cell and sum in one loop over a block. The plan's pass over the rows (`preview_eval_batch_stream.rs`) does it for one column under limits; it does not take several expressions.
- **`rowmeasure` has what step 5 lacks** for a table without a key: the number of the class of equal rows is the key.
- **The plan loses what the store does by order**: a coarser grouping is read from a finer one, and rows are counted by a sum, only when these were asked first. It knows all it will ask, so it can ask in that order. (Several sums at once: since step 6.)
- **The store may say no** to a grouping through a many-to-many relationship where a scan for each member costs less (`fan`), and the plan then refuses the question. It should ask for it all the same (`must`), or scan by member (step 5).
- **Two are useless in one question**, since a frame has every context at once: `itershared` and `families`. Between two questions they still save a scan.
- **`crates/scan/src/ordered.rs` is called by nothing**, nor are `scan_ordered*` and `FloatSums`: they can be removed, apart from this work.

## Members and cells

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `cells` 1999 | A measure compiled once to a tree over all the cells; a piece no scan gives is made once for each different set of codes it can see | any composite measure of a visual | **The frame itself** and `narrowed` | `composite_cells_agree_with_the_cells_one_by_one`, `measures_used_many_times_are_looked_into_once` | 296 / 252 |
| `over` 1335 | The members listed once for each different context that decides them, one frame of (cell, member), folded | `AVERAGEX(VALUES(…), [Price])`, ranks, rows of a table | **The frame itself.** Not there yet: a grouping column that the member's key implies is dropped (step 2) | `a_measure_for_each_row_agrees_with_the_reference`, `a_grouping_column_the_rows_imply_changes_nothing` | 28.6 / 16.1 |
| `manyrows` 451 | A filter that reads no row is made once for all of them; `RANKX` is one sorted list | `CALCULATE(MIN(…), REMOVEFILTERS(…))` for each customer | **Have**: `Calc::same`; ranks by *order* | `a_calculate_whose_filters_read_no_row_is_one_scan_for_every_customer`, `sets_of_customers_are_those_of_the_reference` | 244 / 253 |
| `rowaxes` 1024 | A row of a table as the code of its key; the tables it leads to follow from it | `SUMX(Lot, [Stock] * Lot[Cost])` | **Have**: *narrow* on a key, with the keys of the tables it leads to (`_rows.rs`, step 6). Not the row without a match where filters flow both ways ([G893](history/gaps-done.md#g893-the-rows-of-a-table-related-one-to-one-turned-into-filters-the-storage-engine-and-the-general-evaluator-disagree-2026-12-26-closed-2026-12-28)) | `usual_measures_of_rows_are_computed_at_once`, `rows_without_a_day_are_kept_with_the_blank_row_alone` | 0.8 / 0.9 |
| `onerow` 383 | A row turned into a filter is its number and its columns, not a flag a row | context transition of a table's rows | **Have**: a column of codes; `only_way` and `leads` are to be called | `a_row_told_by_another_column_keeps_its_place` | 12.1 / 4.0 |
| `percell` 1158 | One scan by cell and member is the list of members; folded by cell, and past a size without holding the pairs | `MAXX(VALUES(customer), [Total])` by day | *group* over *group*: a rule of step 2, with `scan::Members` and `Alone` | `the_members_of_each_cell_are_folded_from_one_scan`, `members_with_a_row_each_are_read_as_rows`, `folded_members_answer_as_the_general_evaluator` | 17.2 / 76.0 |
| `members` 674 | The members' sums add up to the cell's: an average is a sum over a distinct count. And `f(member) op g(cell)` is two short lists compared | `AVERAGEX(VALUES(customer), [Sales])`, new customers | *group* over *group*, by algebra: step 2. Exact sums alone | `the_measures_of_a_page_answer_as_the_general_evaluator`, `the_measures_of_a_page_read_the_facts_once_or_twice` | 3.7 / 71.5 |
| `ahead` 258 | Members and cells sorted by the value compared, gone through side by side | `COUNTROWS(FILTER(ALL(p), [Sales] > me)) + 1` | **Have**: `running`, for a list the cells share. Its other folds too, which `ahead` leaves | `ranks_among_kept_members_and_those_ahead_read_the_members_once` | 2.4 / 17.4 |
| `absent` 471 | A condition that only asks whether a member has a row is a scan that marks the keys the facts hold | `COUNTROWS(FILTER(Customer, ISBLANK(CALCULATE(COUNTROWS(Sales)))))` | **Have** (step 6, `with_rows`): *choose* by the keys met, whatever the words of the condition | `members_without_a_row_answer_as_the_general_evaluator` | 19.6 / 3.4 |
| `cellrows` 522 | Each row is in one cell, so the cell's value is looked up from the row: one pass keeps the rows of every cell | sales above the month's average | *join* that is a look-up, where a row has one cell: **have** for a column beside a value of the cell (`beside_limits`); the plan refuses a condition written as a table | `a_condition_with_a_value_of_each_cell_is_one_pass`, `a_filter_over_a_fact_tables_rows_gives_what_its_list_of_rows_gives` | 4.2 / left |
| `within` 1165 | A range of one column within each group: groups sorted, bounds found by bisection; or limits by group tested in one pass (`beside_groups`) | the next call of the same person; rows above their group's average | The limits by group: **have** (step 6, `rows_between`). The ranges: **have** by places or in one pass (2026-12-26, `preview_eval_batch_places.rs`, `_stream.rs`) | `a_measure_for_each_row_agrees_with_the_reference`, `rows_beside_a_value_of_their_group_answer_as_the_general_evaluator` | 8000 / 2763 |
| `itershared` 421 | An iterator asked again under other codes is made once for all of them | averages of averages | **Useless within a question**: one frame has every context. Between questions, the store's cache | `an_average_of_averages_reads_the_facts_a_few_times` | 19.1 / 40.6 |
| `iterx` 1327 | The body once for each different combination of codes it reads, weighted by their rows | `SUMX(T, IF(T[a] > 5, T[b] * RELATED(P[c])))` by product | *compute* by value, then *group* by (cell, combination): the frame of an iterator over a table is all its rows today. Step 8 | `grouped_iterators_match_the_reference_evaluator`, `grouped_iterators_overflow_as_the_reference` | 4.1 / 21.1 |
| `linear` 709 | A sum of exact products is a sum of sums, one a term | `SUMX(T, T[a] - T[q] * RELATED(P[b]))` | *group* by algebra: with step 2 | `products_of_columns_have_the_digits_of_the_evaluation_row_by_row`, `whole_products_past_a_double_take_a_fast_path` | 2.1 / 34.9 |
| `shared` 541 | A measure is evaluated once in one context, however many read it | `[a] + [a]`, a thousand levels deep | **Have in part**: aggregations of one frame. Whole measures of a frame: step 8. `Told` is the list of what a measure reads besides its filters: take it with step 7 | `a_measure_many_read_is_evaluated_once`, `a_kept_value_is_not_read_in_another_context` | 2.9 / 3.0 |

## Days and running totals

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `periods` 1743 | A period is a run of places in the order of the days: one scan by day, differences of running totals, or days that enter and leave | `TOTALYTD`, `SAMEPERIODLASTYEAR`, balances | **Running over places**, one operator for these five modules and `within`: runs for each row of the frame over (group, ordered key); step 7 | `measures_over_other_days_answer_as_the_general_evaluator`, `windows_that_slide_over_a_whole_calendar_are_the_evaluators` | 4.2 / left |
| `upto` 969 | A conjunction of comparisons on one table's columns is runs of places too | `FILTER(ALL('Date'), 'Date'[Date] <= last)` | **Have** (2026-12-26, `preview_eval_batch_places.rs`): a comparison is a run of places, whatever the bound is | `a_condition_up_to_a_value_of_the_cell_is_one_scan`, `conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator` | 1.5 / left |
| `spans` 332 | The same, for two functions of dates, and the average of the days | `AVERAGEX(DATESINPERIOD(…), [Sales])` | the same operator | `a_moving_period_adds_a_row_of_several_days_once`, `facts_outside_the_calendar_answer_as_the_general_evaluator` | 5.1 / left |
| `sweep` 264 | The days gone through once, carrying a state | running `MAX`, running sum of doubles | the same operator, by a carried state | `percentiles_deviations_and_sums_of_doubles_are_the_bits_of_the_cells_one_by_one` | 4.4 / left |
| `running` 403 | The union of the last cell changed by the groups that enter and leave | running distinct counts, medians | the same operator, by a sliding state; it knows no wording already (called by the store's `fold`) | `a_running_distinct_count_or_median_changes_the_last_one` | 178 / left |
| `total` 144 | The state of an aggregation, to which groups are added one after the other | all of the above | the state of that operator: call it as it is | `a_sum_of_doubles_is_rounded_once` | 3.2 / left |

## Expressions of a row

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `blocks` 3307 | An expression as a list of operations over blocks of 1,024 rows; by value, by combination or by row, whichever is less | any iterator or condition over the facts | *compute*. Have: by value or by row, whole columns. Step 8: over a morsel, with its group | `row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row`, `cells_whose_values_change_kind_add_up_as_row_by_row` | 2.4 / 32.3 |
| `blocks_typed` 384 | The same on arrays of one type | the same | *compute*: `Data` has the types; one of the two typed ways is enough | `the_last_digits_do_not_depend_on_the_way` | 2.4 / 32.3 |
| `vectors` 1993 | Filter, value, cell and sum in one loop over a block, types and largest values known beforehand | `COUNTROWS(FILTER(T, T[a] * T[q] > 500))` | **Step 8 already written**: several operators over one morsel. To be fed by the plan | `row_expressions_on_vectors_answer_as_the_general_evaluator`, `values_an_array_may_not_hold_are_left_to_the_evaluator` | 4.0 / 26.4 |
| `ofone` 869 | A function of one stored value, a piece of a text not being a text; a value it is not sure of is asked of the evaluator, alone | `LEFT`, `HOUR`, `FORMAT` over many values | *compute*, step 3. Its rule *refuse one value, not the question* is for step 4 | `functions_of_texts_over_many_values_are_the_evaluators` | 24.8 / 10.6 |
| `made` 940 | The results of a function numbered as they are made: rows have codes | grouping by `RIGHT(name, 2)` | **Have**: `Dict::Own`; numbers through the question, step 3 | `columns_made_of_one_match_the_general_evaluator`, `texts_that_all_differ_are_grouped_without_a_row_for_each` | 7.5 / 20.0 |
| `textof` 389 | The constant arguments prepared once; a piece looked for in many texts at once | `CONTAINSSTRING`, `SEARCH` | **Have** (called); the search of many texts at once is not: step 3 | `a_text_is_found_where_the_evaluator_finds_it`, `texts_searched_together_are_those_that_hold_it` | 4.5 / 3.8 |
| `pred` 1544 | A condition on a column is judged once a value, into a bitmap | `FILTER(ALL(c), CONTAINSSTRING(c, "12"))` | **Have** through `calc_ctx`; elsewhere *compute* by value | `numbers_and_texts_are_tested_as_their_values`, `a_kept_condition_is_the_one_asked` | 5.0 / 6.4 |
| `once` 1027 | What does not depend on the row is evaluated once, when a row reaches it | `d <= MAX('Date'[Date])` | **Have**: the frame it is in. *Only when reached* holds by the marks of errors | `a_part_is_evaluated_when_reached_and_only_when_no_row_changes_it` | 1.5 / 2.9 |
| `inlist` 239 | `IN` written as comparisons | `x IN {2, 3}` | **One wording, not taken**: `X::In` and `listed` answer it. The rule of which texts match stays | `a_list_in_a_condition_matches_as_in_does` | 0.4 / 0.5 |
| `keyed` 462 | A measure in a row depends on the few columns that `CALCULATE` leaves: once for each of their combinations | `CALCULATE([Amount], ALLEXCEPT(Sales, Sales[Customer]))` in each row | **Have**: `needs` and `narrowed`, for tables with a key. Its marks, that ask `calc_ctx` what is left, are in `common` | `conditions_made_of_measures_take_the_path` | 21.4 / left |
| `rowmeasure` 534 | A row turned into filters sees the rows equal to it: a sum is its value times their number | `FILTER(Sales, [Amount] > 100)`, a table without a key | **Have** in part: rows of a table without a key are held as they are, by the class of equal rows (`same_rows`). A sum as a value times their number: not taken | `a_condition_sees_the_equal_rows_and_the_blank_row` | 18.2 / left |
| `factrows` 1473 | A filter on the facts kept as the conditions, not as the list of rows | `CALCULATE([Sales], FILTER(Sales, Sales[Amount] > 100))` | **Have** (2026-12-26, `preview_eval_batch_filters.rs`): what the cell does not change is judged once, the rest stays a comparison; rows are listed only where what reads them reads another table | `a_filter_over_a_fact_tables_rows_gives_what_its_list_of_rows_gives`, `two_filters_through_a_many_to_many_relationship_are_met_apart` | 8.8 / left |
| `onecell` 230 | A question of one value filters as it reads; many cells group by the filter's column | cards | a choice of *group*: the number of rows of the frame says it | `the_filter_of_a_card_is_not_a_grouping_until_it_changes` | 0.7 / 1.0 |
| `lookup` 304 | `LOOKUPVALUE` of every key as a table from code to code | `LOOKUPVALUE` in each row | *look up* without a declared relationship: `looked_up_all`, step 7 | `keys_of_every_kind_answer_as_the_general_evaluator` | 630 / left |
| `outer` 421 | What `EARLIER`, `ISAFTER` and `PATH` mean; `EARLIER` read once a row | `EARLIER` | **Have**: a column of the frame around. `PATH`: step 7 | `places_in_a_sort_order_and_earlier_rows_match_the_reference` | 78.4 / 27.0 |

## Groups

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `storage` 7442 | One grouped scan over codes for every cell; filters as bitmaps of codes; the state chosen by the aggregation. Its paths are below | every grouping | **Have**: *group* calls it (`vector_agg`) | `storage_engine_matches_the_reference_evaluator`, `storage_results_are_the_same_bits_on_any_number_of_threads` | 3.0 / 2.7 |
| `aggs` 2989 | Small tables made in idle time answer the scans they cover | visuals of the open report | **Have**: beneath `vector_agg` | `aggregations_answer_exactly_as_the_fact` | 3.0 / 2.7 |
| `aggs_disk` 675 | The same kept in a file | the same | **Have**, as above | `aggregations_are_kept_between_sessions` | 3.0 / 2.7 |
| `refold` 894 | A kept scan by day gives the month's | a total beside its details | **Have** beneath `vector_agg`, if the finest is asked first: the plan has to order its aggregations so (step 8) | `a_kept_scan_gives_the_coarser_ones`, `a_period_and_its_plain_sum_are_one_scan` | 4.5 / 4.3 |
| `entries` 208 | Kept scans filed by their filters | the same | **Have**, as above | `a_scan_to_fold_is_looked_for_among_those_of_its_filters` | 4.5 / 4.3 |
| `families` 190 | The same grouping under one value, then another: one scan by both | a rank in each family | **Useless within a question**: a frame groups by both | `ranks_under_each_member_of_another_column_are_read_off_one_scan` | 3.9 / 3.7 |
| `fused` 283 | Columns read through one key are one column | country, region and town | **Have** by `numbered`; its own way is reached by one-value questions alone | `columns_of_one_dimension_are_numbered_together` | 25.5 / 27.2 |
| `held` 903 | Where a value is blank without a row, only the combinations the facts hold are listed | customers by products | **Have**: `combos(…, behind)`, and `met` for members | `a_grouping_past_any_crossing_lists_what_the_facts_hold`, `cells_find_their_groups_among_the_combinations_rows_hold` | 95.9 / 62.8 |
| `numbered` 669 | Only the combinations that rows hold have a number | 200 million possible pairs, a million held | **Have** beneath `vector_agg` and `combos` | `columns_of_one_dimension_are_one_key_under_a_filter`, `a_filter_leaves_few_keys_to_combine` | 68.4 / 63.3 |
| `combined` 411 | Combinations counted without being listed | `COUNTROWS(SUMMARIZE(T, T[a], D[b]))` | *group*: the count of a `Distinct` nobody else reads. `combinations`, step 2 | `counted_combinations_are_those_the_general_evaluator_lists` | 2.9 / 50.0 |
| `comboset` 294 | Several codes as one number, looked for in bits or a table | filters on pairs | **Have**: beneath the store's filters. Also *join* on several columns | `a_filter_on_a_measure_keeps_the_general_evaluators_combinations` | 1.2 / 1.2 |
| `fan` 2460 | Keys that lead to the same members are one class; the facts are read once by class | many-to-many, bridges, both ways | **Have**: beneath `vector_agg`, and in the plan by places and in a pass, where the conditions of a cell pick the classes | `members_of_several_keys_answer_as_the_general_evaluator`, `a_total_counts_once_the_rows_its_members_share` | — |
| `fewrows` 512 | Few rows left: found once, each column read there alone | the first groups of a visual | *read* of few rows: **have** for the columns of a list (step 6, `few_codes`); not for aggregations (`lead`) | `rows_read_alone_give_the_values_of_the_grouping` | 5.5 / 87.0 |
| `found` 394 | For a median: a histogram, lists, or numbers side by side | medians, percentiles, deviations | **Have** beneath `vector_agg` | `percentiles_deviations_and_sums_of_doubles_are_the_bits_of_the_cells_one_by_one` | 5.1 / 5.8 |
| `percentiles` 203 | Any percentile from one scan | `PERCENTILE.INC` | *group*: the plan lacks the function's name alone (step 7) | the same | 6.1 / left |
| `currentgroup` 842 | Groups numbered by codes, their iterators added in one pass | `GROUPBY(p, [g], SUMX(CURRENTGROUP(), [v]))` | **Have**: `T::Group`, `gathered_by` | `columns_made_of_one_match_the_general_evaluator`, `the_whole_numbers_of_a_querys_table_add_up_exactly` | 162 / 182 |
| `groupcodes` 344 | The same for `SUMMARIZE` | `SUMMARIZE(FILTER(T, …), …)` | **Have**: `different` | `groups_of_rows_and_their_sums_are_read_at_once` | 264 / 40.8 |
| `keyside` 171 | A filter on a dimension larger than its facts starts from the facts' keys | a town among a million customers | **Have** beneath every filter | `a_filter_on_a_dimension_larger_than_its_facts_matches_the_reference` | 1.7 / 1.6 |
| `codemap` 116 | The table from key to column made only when read whole | names of a few rows | **Have** (step 6): *look up* follows the codes of few rows (`lut_unmade`) | `a_relationships_codes_are_made_once_for_all` | 1.4 / 1.6 |
| `rels` 758 | A relationship is a table from code to code, kept by the session | every join | **Have** beneath `group_lut` | `rel_indexes_are_built_once_and_kept_by_warm_queries_and_clear_cache` | 7.2 / 7.1 |

## Order, lists and pages

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `among` 562 | Rows sorted once by group and value; a row's count found by bisection | `COUNTROWS(FILTER(p, [g] = EARLIER([g]) && [v] > EARLIER([v])))` | **Have**: `running` | `ranks_among_the_rows_of_a_variable_answer_as_the_general_evaluator` | 443 / 339 |
| `arranged` 1547 | The relation of a window sorted once for all who ask | `RANK`, `ROWNUMBER`, `OFFSET`, `INDEX`, `WINDOW` | **Have** for the first two (`X::Window`). `OFFSET`, `INDEX`, `WINDOW`: a place or a run of places, step 7 | `ranks_within_groups_answer_as_the_general_evaluator` | 332 / 312 |
| `window` 1535 | Clauses of the windows; `GROUPBY`; joins and balances | the functions themselves | functions, not a shape; the plan reads its clauses | `rank_ties_and_partitions`, `rownumber_breaks_ties` | 332 / 312 |
| `rowlist` 2158 | The first rows found key after key from codes, ties alone going on; columns made for the rows kept | `TOPN(100, SELECTCOLUMNS(Sales, …), …)` | **Have** (step 6): *order* beneath what makes columns (`rows_in_order`) | `lists_of_rows_are_those_of_the_evaluator`, `rows_blank_in_the_first_key_are_told_apart_by_the_next` | 2.3 / 2.1 |
| `rowpage` 939 | A page found by its rank: bounds from a sample, one pass | rows 5,000,001 to 5,000,100 | **Have** (step 6): *order* with rows to pass over | `a_page_deep_in_a_list_is_the_evaluators`, `a_page_costs_no_more_rows_the_deeper_it_is` | 14.0 / 12.5 |
| `topn` 2338 | The first key read off the states of the scan; groups made for the candidates alone | `TOPN(500, SUMMARIZECOLUMNS(…), [a], DESC)` | **Have** (step 6): *order* key after key, the other values made for the cells kept (`first_cells`). Not read off the states of the scan | `topn_over_a_grouping_matches_the_generic_evaluator`, `topn_variable_form_and_ties` | 8.5 / 9.5 |
| `topn_narrow` 523 | In the order of a grouping column, its first values with rows, then their groups alone | first names of a million | *order* over *group*: a filter made of the order, checked, widened. One rule with `leading`, to do | `the_first_rows_of_many_groups_are_those_of_all_of_them` | 4.0 / 11.9 |
| `leading` 1434 | The same, a value of many rows cut by the next column, until there are enough | names by products, in their order | the same rule | `a_value_of_many_rows_is_cut_by_the_next_column`, `more_parts_are_read_until_there_are_enough_rows` | 5.6 / 87.2 |
| `subtotals` 342 | The first rows of a union are among the first of each part | a matrix's first rows | *order* over the levels: step 7, with the subtotals | `the_first_rows_of_a_matrix_are_the_general_evaluators` | 7.7 / left |
| `first` 964 | Groups made and evaluated by batches in their order until there are enough | exports past the caps | **One use, not taken**: it evaluates one by one. By batches in order is the rule of `leading` | `an_export_with_a_measure_past_the_grouping_caps_writes_its_first_rows` | 5.6 / 87.2 |
| `ranks` 435 | A dictionary is ordered, not the rows; its ends found without its order | `MIN`, `MAX`, first names | **Have**: first texts alone (step 6, `first_texts`); numbers by their place | `first_last_and_top_values_are_those_of_a_sort_by_comparisons` | 9.7 / 7.2 |
| `places` 212 | Order keys packed in one number | `ORDER BY` | **Have**: outside the plan, on its answer | `rows_ordered_by_numbers_are_those_ordered_by_comparisons` | 9.7 / 7.2 |

## Sets, filters and tables

| Module, lines | Idea | Serves | In the plan | Tests to keep | Now / plan, ms |
|---|---|---|---|---|---|
| `sets` 56 | `EXCEPT`, `INTERSECT` by marks on codes | customers who did not buy | *join* that keeps or drops: step 7 (one column only here) | `sets_of_customers_are_those_of_the_reference` | 0.8 / left |
| `tuples` 328 | A table is held by column | every table | **Have**: `Rel`, and the answer is one | `values_held_as_codes_read_as_rows` | 12.1 / 11.3 |
| `together` 423 | A filter on pairs is one on each table, and one on the facts | pairs kept by a measure | **Have** through `calc_ctx` and `combos_together` | `values_of_two_tables_kept_together_add_up_pair_by_pair` | 1.6 / 1.4 |
| `cross` 312 | A condition over tables that nothing joins: each keeps the rows some value of the others completes | `a = 1 || b = 2` over two dimensions | **Have** beneath the store's filters | `a_projection_asks_whether_some_unknown_values_complete_the_condition` | 1.7 / 1.9 |
| `rls` 863 | A role's conditions once a value, then through the relationships | roles | **Step 5**: the mask of its rows is a filter of the store | `the_rows_roles_keep_are_those_of_the_filter_in_each_row` | — |
| `levels` 444 | What a reader sees of a `ROLLUP` depends on the columns it reads | `COUNTROWS(SUMMARIZE(…, ROLLUP(…)))` | meaning, not speed: step 7 | `leftovers_oracle_matches_the_engine` | 84.9 / left |
| `tables` 3616 | The table functions | all | functions; each is a `T` or is to be one (step 7) | `query_oracle_matches_the_engine` | 264 / 40.8 |

## The paths of the store

`preview_eval_storage.rs` holds these ways of answering. "Have" is what `vector_agg`, `aggregate`, `combos`, `values_codes`, `group_lut` or `visible_rows` reach, which the plan calls.

| Path | In the plan | Test to keep |
|---|---|---|
| Filters as bitmaps of codes (`pred`) | have | `storage_fuzz_matches_the_reference_evaluator` |
| A filter that changes from cell to cell is a grouping column (`split_filters`) | not beneath `vector_agg`, which keeps the common filters as filters. In a question it changes nothing; from one to the next, it does | `one_filter_alone_is_no_grouping` |
| A slicer's first choice filters, the next ones share a scan (`first_choice`) | the same: a matter of the cache, step 8 | `a_slicers_first_choice_is_a_filter_and_the_next_ones_share_a_scan` |
| Rows of a small table as the codes of its key (`row_codes`) | the running over places wants it (step 7) | `a_sum_beside_its_running_total_is_read_from_it` |
| Filters that others imply are dropped (`without_implied`, `split_combos`, `drop_implied_filters`) | not beneath `vector_agg`: to be called where the common filters are made | `a_grouping_column_the_rows_imply_changes_nothing` |
| The rows a filter keeps, noted by the first scan (`shared_rows`) | have | `the_measures_of_a_page_read_the_facts_once_or_twice` |
| From key to group (`group_lut`) | have | `variant_related_over_a_big_dimension_follows_new_data` |
| Several sums in one pass (`prefetch_sums`) | have for the cells of a visual (step 6) | `the_measures_of_a_page_read_the_facts_once_or_twice` |
| The state of the scan, by aggregation (`scan_entry_of`) | have | `variant_sparse_distinct_counts_match_the_reference` |
| Answers without a scan (`compute_with`) | have | `storage_engine_matches_the_reference_on_sorted_runs` |
| A total from a finer kept scan (`fold_from_finer`) | have, if the finer is asked first | `long_lists_of_values_are_not_merged_for_a_subtotal` |
| Rows counted by a kept sum (`counted_by_sums`) | have, if the sum is asked first | `rows_beside_a_sum_are_counted_by_it` |
| Groups by ranges when memory is short (`range_plan`) | not called: step 8 | `topn_over_a_grouping_by_ranges_gives_the_same_rows` |
| Only the codes asked for (`Wanted`) | not set: *group* of few members of a large column. Step 2 | `variant_bigdim_matches_the_reference_evaluator` |
| Combinations of a table's columns (`combos_scan`) | have | `the_blank_is_listed_where_the_rows_first_meet_it` |
| The values of a column by cell, in one scan (`values_by_cell`) | not beneath `values_codes` as the plan calls it, which joins rows: step 2 | `the_values_of_every_cell_are_listed_from_one_scan` |
| Values of a group already known (`seed_values`) | useless: a frame has its codes | none |
| Rows seen (`visible_rows`) | have | `a_filter_over_a_fact_tables_rows_gives_what_its_list_of_rows_gives` |
| `ALL(columns)` kept | have (`T::Fixed`) | `first_last_and_top_values_are_those_of_a_sort_by_comparisons` |
| An expression once for each combination of codes (`tally_by_codes`) | have by value (`shared`); weighted by rows, step 8 | `every_fast_path_answers_as_the_general_evaluator` |
| A product with a related column (`related_product`) | one wording, not taken: `linear` is the rule | `products_of_columns_have_the_digits_of_the_evaluation_row_by_row` |
| A sum under an `IF` (`conditional_sum`) | one wording, not taken: *group* by what the condition reads is the rule of `iterx` | `every_fast_path_answers_as_the_general_evaluator` |
| The rows of a grouping counted (`count_grouping`) | one wording, not taken: a count of a `Cells` whose values nobody reads is a distinct count (step 2) | `combinations_are_counted_from_distinct_counts` |
| Values to rank among, sorted once (`rank_values`) | have (`rank_among`) | `ranks_by_an_average_of_doubles_compare_sums_added_one_way` |
| A measure for each member (`each_direct`) | have | `storage_fuzz_matches_the_reference_evaluator` |
| Results kept by the text of the expression (`iters`, `tables`) | between questions only; not taken yet | `storage_caches_follow_the_clock_and_allselected` |

## The kernels

| `crates/scan`, lines | Idea | Called by |
|---|---|---|
| `between` 76 | The rows between two limits of their group, in one pass | `within`, and the plan (step 6) |
| `combined` 755 | Combinations that rows hold, numbered: bits, or ranges sorted | beneath `combos`, `vector_agg` |
| `count` 76 | What the scans read, counted | tests |
| `counts` 277 | Rows of each value of each group, as lists | beneath `vector_agg` |
| `distinct` 1045 | Distinct values of a group: bits, lists, or dealt out from a column they depend on | beneath `vector_agg` |
| `ends` 234 | The least and the greatest, by data ids that follow the values | beneath `vector_agg` |
| `exact` 891 | Sums of doubles rounded once, whatever the order | called by the plan |
| `grouped` 231 | Numbers of a group side by side; the k-th by a sample | beneath `vector_agg` |
| `idset` 156 | Ids met so far | loading |
| `idtable` 290 | From data id to code, sized by the ids held | beneath every column |
| `keep` 582 | Rows as bits, reused by the next scans; segments of some rows | beneath the filters; roles |
| `lazy` 982 | Segments read when a scan reaches them | beneath every column |
| `lib` 3294 | The scan: filters, key, blocks, zones, partitions | beneath all |
| `members` 560 | Pairs of cell and member folded without being kept | `percell` alone; step 2 |
| `ordered` 266 | Sums of doubles in the order of the rows | **called by nothing** but its test: to be removed, with `scan_ordered*` and `FloatSums` |
| `packed` 1753 | Compressed columns, read by blocks | beneath every column |
| `pool` 599 | The threads | called by the plan |
| `reals` 605 | Sums of doubles by group as whole numbers of a grid | beneath `vector_agg` |
| `routed` 101 | Rows dealt by group before a sink that reads large tables | `fan` alone; step 5 |
| `sums` 2117 | Exact sums, one word a group, several columns a pass | beneath `vector_agg` |
| `tuples` 231 | Combinations counted | `combined` alone; step 2 |
| `wide` 128 | Loops compiled for the processor's vectors | inside the crate |

The micro-bench `filters_micro` is not counted. The columns beneath: `store` (3621), columns as codes and distinct values; `store_index` (156), from value to code; `store_lazy` (239), columns larger than memory; `store_names` (235), renamed objects; `store_part` (798), a file read by pieces and checked; `store_values` (1298), values in the form that costs least; `numbers`, `ascii_part`, `each` read many at once.

## No shape: functions and what surrounds them

The plan calls the functions of values one value at a time (`bridged`, `kernel`); step 7 has the others.

`preview_eval` (8910), the evaluator itself, the reference; `text` (766), texts; `math` (1167), numbers; `more` (776), look-ups, filters asked about, statistics; `stats` (549), distributions; `finance` (616), annuities; `bonds` (515), securities; `linest` (283), least squares; `calendar` (1146), calendars; `calc` (577), calculation groups; `info` (1076), `INFO.*`; `metadata` (601), `INFO.*`; `described` (196), `TOCSV`, `TOJSON`; `nameof` (131), `NAMEOF`; `pick` (757), `ADDMISSINGITEMS`, `SAMPLE`, `TOPNSKIP`; `calculated` (220), functions lent to visual calculations; `formats` (665), formats of the values shown; `query_tables` (363), tables a query defines; `rows` (87), calculated columns of a page of the Data view, one by one: one frame, later; `struct` (470), calculated tables and columns for a save: one frame of all rows, later; `vartypes` (166), types of variables: columns that have a type need none of it (step 4); `mem` (665), memory reserved: called by the plan; `stack` (62), stack of deep expressions: the translation needs it; `trace` (668), what the store was asked: the operators have to tell theirs; `lent` (224), caches shared between evaluations.

## Headers that do not say what the code does

To be corrected where the module stays; none changes an answer.

| Where | Said | Done |
|---|---|---|
| `sweep` | sums of doubles are carried where the codes of the days are in their order | always: they are exact on a grid |
| `upto` | a bound is any expression that the row does not change | numbers, dates, variables, `MIN`, `MAX`, `SELECTEDVALUE` of a column and functions of these; no measure |
| `spans` | two places tell a cell its sum | only where the date alone groups; else the days of each cell are added |
| `within` | one algorithm | two: `beside_groups` is not named |
| `percell` | a cell whose numbers a double may not add up is left | the whole node is |
| `running` | running totals | every fold of several groups of a kept scan |
| `iterx` | a condition on one column | on several too, counts, `SUMMARIZE`, columns that lead to several members |
| `linear` | a cell is given or not | all of them, or none |
| `pred` | no aggregation is compiled | `CALCULATE` and `RANKX` are, by one grouped scan |
| `made`, `lookup`, `found` | one column; an index at the second call; two forms | two columns too; a whole join at the first call; three forms |
| `rowlist` | columns made are columns or constants | also numbers computed, and others once checked in every row |
| `rowpage` | the rows before a page are never listed | they are, under a filter |
| `arranged` | no row is looked up | only where the relation is the table asked for |
| `sets` | no value is hashed | only where both sides have the codes of one column |
| `storage`, `aggs` | sums of doubles depend on the order of the morsels | they do not, since they are exact |
| `keyside` | the usual way runs on one thread | on all, from 65,536 rows |
| `scan`: `lib`, `members`, `combined`, `packed` | compensated sums; roundings kept; one route; 13 bytes a run | exact sums; none; two routes; 16 |
