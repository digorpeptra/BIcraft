# The tests of the old evaluator

What the tests that ask the old evaluator by its name know, and who asks the new engine (the plan by blocks,
[batch-evaluation.md](batch-evaluation.md)) the same, so that the evaluator can leave the product
([G1010](gaps-done.md#g1010-the-old-evaluator-leaves-the-product-2026-12-28-closed-2026-12-31), [the order](batch-evaluation.md#what-leaves-with-the-evaluator)). Read on
2026-12-28, branch `claude/tests-that-outlive`. No test and nothing of the evaluator was removed.

**In short.** 129 tests in 48 files name it (`by_evaluator`): 3 tell an answer, 27 a way of the evaluator, 99 both. Each answer is asked of the plan: 27 of the tests ask it themselves now, 3 did already, and 15 new tests ask 101 questions whose answers are written in them.
**None of them needed a correction of the plan**: with the evaluator put aside 125 of 128 fail (the last one, `a_list_holds_nan_…`, came with a merge and asks both), each at a count of a way or at a limit of the evaluator's, none at a value.
**One fault was found, in the judge**: drawn with other seeds, the comparisons met a year to date inside an iterator, which the general evaluator gave as the month alone. It is corrected, since the general evaluator stays in the tests as their judge
([G1003](../gaps-open.md#g1003-what-a-hundred-million-rows-show-of-the-plan-by-blocks-2026-12-28)), and two questions of `tests/documented/questions.json` hold it.

## How it was checked

- `BICRAFT_BESIDE` asked the plan every DAX question of 128 of the tests and wrote what differs. Four kinds, none a wrong figure:
  - under a memory cap of a few tens of kilobytes the plan refuses what the evaluator gives by ranges of groups, 161 questions of three tests ([G932](gaps-done.md#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28));
  - it answers where the evaluator stops at a limit of its own: two million rows of `SUMMARIZE`, 8 million rows read for ranks, the keys of a `TOPN` by a text;
  - of two things that do not fit, or two columns that are not there, it names the other one;
  - queries that are not valid are refused before either is asked.
- With `by_evaluator` made to do nothing, these 128 ran by the plan. Where it read the facts more often than the evaluator did was [G1058](gaps-done.md#g1058-the-plan-by-blocks-scans-the-facts-more-often-than-the-evaluator-for-a-sum-beside-its-periods-2026-12-28-closed-2027-01-01).
- The comparisons drawn at random keep asking: where a test names the evaluator, `plan_differs` (`preview_eval_batch_outlive_tests.rs`) gives the same question to the plan, on a thread of its own so that the test's counts stay the evaluator's.

The number of tests in the table, and of those that name the evaluator (both 129):

```sh
grep -c '^| `.*_tests.rs`)\|^| `.*_shared.rs`)' docs/dev/evaluator-tests.md
awk 'FNR==1{n=""} /^ *#\[test\]/{t=1} /^ *fn /{if(t){t=0; n=FILENAME ":" $2; sub(/\(.*/,"",n)}} /by_evaluator\(\)/ && n && !($0 ~ /fn /) {print n}' $(grep -rl "by_evaluator()" crates --include=*.rs) | sort -u | wc -l
```

## When a way goes

A test that is "a way" is deleted with the file named in its last column. A test that is "both" loses its `by_evaluator` line and its counts (`…_hits`, `…_off`, `LEADING`, `PARTS`, …) when that file goes; what is left asks the plan. If nothing is left but questions that a new test asks, it goes too.
The counts and switches of the twenty files that go nearly whole are read by 22 test files, all under `#[cfg(test)]`: the compiler names each line.

## The tests

"Itself" means that the same test asks the plan. **New** tests are in `preview_eval_batch_outlive_tests.rs`, but for the export's. Files of the last column are `crates/engine/src/preview_eval_….rs` unless they have a longer name.

| Test | It tells | What it knows | The new engine is asked by | Goes with it |
|---|---|---|---|---|
| `an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows` (`export_data_tests.rs`) | both | the first rows of an export of 60,000 groups by a value, both ways, and what is counted | `an_export_sorted_by_a_value_writes_its_first_rows_by_blocks` (new) | the order by cells, `_cells.rs` |
| `an_export_stops_evaluating_its_groups_at_its_time_budget` (`export_data_tests.rs`) | a way | group by group, an export stops at its time and keeps the rows made | the plan makes every group at once: nothing is stopped between two | the groups one by one, `preview.rs` |
| `a_large_grouping_leaves_the_small_results_kept` (`memory_values_tests.rs`) | both | a grouping of every order, a sum by segment; the small results stay kept | **new** `the_first_rows_are_those_of_the_whole_order` | none: the cache is the store's, `preview_store.rs` |
| `a_short_list_reads_its_own_texts` (`open_cold_tests.rs`) | a way | a list of twenty texts does not read the dictionary | what is read, by `lists_and_pages_are_found_by_the_store` | `_rowlist.rs` |
| `aggregations_count_distinct_values_under_other_filters` (`preview_eval_aggs_tests.rs`) | both | distinct customers by region and year, from aggregations as from the facts | the counts, `members_of_…_counted_and_joined`; that aggregations answer them it does not (G1058) | `_aggs.rs`, its part for the evaluator |
| `aggregations_count_distinct_values_through_a_measure` (`preview_eval_aggs_tests.rs`) | both | the same through a measure, groups without a value left out | the counts, `members_of_…_counted_and_joined`; that aggregations answer them it does not (G1058) | the same |
| `ranks_within_groups_answer_as_the_general_evaluator` (`preview_eval_arranged_tests.rs`) | both | drawn ranks and neighbours within groups | **itself**: each question goes to the plan too | `_arranged.rs`, its reading for each row |
| `members_without_a_row_answer_as_the_general_evaluator` (`preview_eval_arranged_tests.rs`) | both | drawn members that have no row | **itself**: each question goes to the plan too | `_absent.rs` |
| `ranks_among_the_rows_of_a_variable_answer_as_the_general_evaluator` (`preview_eval_arranged_tests.rs`) | both | drawn ranks among the rows of a variable | **itself**: each question goes to the plan too | `_among.rs` |
| `rows_equal_to_one_another_are_read_once_for_the_rank_of_all` (`preview_eval_arranged_tests.rs`) | both | 6,000 rows of three values: ranks 1, 1,001, 2,001 | **new** `many_equal_rows_have_one_place` | the count of rows ranked |
| `the_ranks_of_many_rows_stop_at_the_limit` (`preview_eval_arranged_tests.rs`) | a way | 8 million rows read for ranks stop at the limit | the plan ranks them at once; its limits: `claude/limits-held` | the count of visits of the evaluator |
| `row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row` (`preview_eval_blocks_tests.rs`) | both | drawn expressions of a row, to the bit | **itself**: each question goes to the plan too | `_blocks.rs`, its entry for the evaluator |
| `sums_of_doubles_by_blocks_are_the_same_bits_on_any_number_of_threads` (`preview_eval_blocks_tests.rs`) | both | one sum of doubles on 1, 2 and 7 threads | `the_plan_answers_the_same_wherever_its_loops_are_cut` | the same |
| `an_average_of_equal_values_by_blocks_is_their_sum_by_their_count` (`preview_eval_blocks_tests.rs`) | both | an average is the exact sum by the count | `a_constants_average_is_its_sum_by_the_count` | the same |
| `the_least_and_greatest_text_of_each_cell_by_blocks` (`preview_eval_blocks_tests.rs`) | both | the least and the greatest text made of a row; the first spelling of equal ones | **new** `numbers_and_texts_made_of_a_row_are_added_and_compared` | the same |
| `cells_whose_values_change_kind_add_up_as_row_by_row` (`preview_eval_blocks_tests.rs`) | both | sums where amounts, whole and decimal numbers meet | **new** `numbers_and_texts_made_of_a_row_are_added_and_compared` | the same |
| `composite_cells_agree_with_the_cells_one_by_one` (`preview_eval_cells_tests.rs`) | both | drawn measures of cells, at once as one by one | **itself**: each question goes to the plan too | `_cells.rs` |
| `the_measures_of_a_report_are_computed_at_once` (`preview_eval_cells_tests.rs`) | a way | which measures of a report the cells take at once | the answers, `what_reports_ask_is_answered_as_the_general_evaluator_does` | `_cells.rs` |
| `composite_measures_of_a_tables_rows_are_computed_at_once` (`preview_eval_cells_tests.rs`) | a way | which measures of the rows of a table are taken at once | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_over.rs` |
| `a_grouping_column_the_rows_imply_changes_nothing` (`preview_eval_cells_tests.rs`) | both | a sum over the products of a category, by category | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_over.rs` |
| `another_column_of_the_groupings_table_is_read_off_its_rows` (`preview_eval_cells_tests.rs`) | both | `SELECTEDVALUE` and `HASONEVALUE` of a column beside the grouping's | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_cells.rs` |
| `a_ranking_by_its_only_column_is_computed_at_once` (`preview_eval_cells_tests.rs`) | both | a rank by the ranked column alone, under a filter or not | **new** `a_place_is_told_among_all_kept_or_equal_members` | `_cells.rs` |
| `the_values_of_every_cell_are_listed_from_one_scan` (`preview_eval_cells_tests.rs`) | both | averages over the values of each cell, some without a match | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_percell.rs` |
| `counted_combinations_are_those_the_general_evaluator_lists` (`preview_eval_combined_tests.rs`) | both | drawn counts of combinations | **itself**: each question goes to the plan too | `_combined.rs`, a few functions |
| `a_condition_every_cell_shares_is_no_grouping_of_a_distinct_count` (`preview_eval_combined_tests.rs`) | both | one, then four distinct counts under a condition | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_combined.rs` |
| `a_calculate_whose_filters_read_no_row_is_one_scan_for_every_customer` (`preview_eval_customers_tests.rs`) | a way | how many scans for 150 customers | what is read: `tests/work_counts` | `_cells.rs`, `_periods.rs` |
| `a_changed_source_is_read_again_when_asked_or_when_its_settings_change` (`preview_eval_dq_asked_tests.rs`) | an answer | a changed source is read when asked: both engines, values written | **itself**: it asks both | its turn by the evaluator |
| `a_filter_over_a_fact_tables_rows_gives_what_its_list_of_rows_gives` (`preview_eval_factrows_tests.rs`) | both | drawn rows as filters | **itself**: each question goes to the plan too | `_factrows.rs`, a few functions |
| `a_condition_sees_the_equal_rows_and_the_blank_row` (`preview_eval_factrows_tests.rs`) | both | equal rows and the blank row under a condition | **itself**: each question goes to the plan too | the same |
| `conditions_made_of_measures_take_the_path` (`preview_eval_factrows_tests.rs`) | both | conditions made of measures of the row | **new** `conditions_on_rows_read_the_cell_the_row_or_the_order` | the same |
| `a_condition_with_a_value_of_each_cell_is_one_pass` (`preview_eval_factrows_tests.rs`) | both | rows compared with a value of their cell | **new** `conditions_on_rows_read_the_cell_the_row_or_the_order` | `_cellrows.rs` |
| `keys_with_members_of_their_own_are_scanned_for_each_member` (`preview_eval_fan_tests.rs`) | both | units by panel through a bridge | `members_of_several_keys_answer_as_the_general_evaluator` | the choice of the scan |
| `ranks_under_each_member_of_another_column_are_read_off_one_scan` (`preview_eval_fast_edges_tests.rs`) | both | ranks under each member of another column | **new** `a_place_is_told_among_all_kept_or_equal_members` | `_cells.rs` |
| `details_of_the_facts_are_listed_from_their_codes` (`preview_eval_fast_edges_tests.rs`) | both | first rows of a table of details, with ties | **new** `the_first_rows_are_those_of_the_whole_order` | `_topn.rs` |
| `an_average_of_averages_reads_the_facts_a_few_times` (`preview_eval_itershared_tests.rs`) | both | averages of averages; how often the facts are read | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_itershared.rs` |
| `a_shared_iterator_tells_its_contexts_apart` (`preview_eval_itershared_tests.rs`) | both | an iterator under filters that differ | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_itershared.rs` |
| `a_function_of_one_column_is_evaluated_once_for_each_value` (`preview_eval_itershared_tests.rs`) | both | a function of a text beside a value of the cell | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_once.rs` |
| `passes_over_the_codes_are_not_counted_as_rows_visited` (`preview_eval_itershared_tests.rs`) | a way | what the cap of a page counts | a limit: `claude/limits-held` | `_iterx.rs`, its counts |
| `sums_of_products_match_the_reference_in_any_filter_context` (`preview_eval_iterx_tests.rs`) | both | drawn sums of products under modifiers | **itself**: each question goes to the plan too | `_iterx.rs` |
| `grouped_iterator_shapes_take_their_paths` (`preview_eval_iterx_tests.rs`) | both | sums, averages and extremes of products, by path | **new** `numbers_and_texts_made_of_a_row_are_added_and_compared` | `_iterx.rs` |
| `a_list_of_keys_is_looked_up_without_reading_the_table_for_each` (`preview_eval_key_kinds_tests.rs`) | both | lookups of 2,000 keys of every kind, values written | `keys_of_every_kind_answer_as_the_general_evaluator`, `texts_and_blanks_…` | the count of tables read |
| `a_filter_on_a_dimension_larger_than_its_facts_matches_the_reference` (`preview_eval_keyside_tests.rs`) | both | drawn filters on a dimension larger than its facts | **itself**: each question goes to the plan too | `_ranks.rs`, `keyside` |
| `a_small_columns_texts_are_ordered_once` (`preview_eval_keyside_tests.rs`) | a way | the order of a column's texts is made once | **new** `the_first_rows_are_those_of_the_whole_order` | `_ranks.rs` |
| `the_rows_of_two_values_keep_their_order` (`preview_eval_leading_tests.rs`) | both | the first rows by two columns | **new** `the_first_rows_are_those_of_the_whole_order` | `_leading.rs` |
| `a_value_of_many_rows_is_cut_by_the_next_column` (`preview_eval_leading_tests.rs`) | both | the same from the last | **new** `the_first_rows_are_those_of_the_whole_order` | `_leading.rs` |
| `more_parts_are_read_until_there_are_enough_rows` (`preview_eval_leading_tests.rs`) | both | the first rows that meet a condition | **new** `the_first_rows_are_those_of_the_whole_order` | `_leading.rs` |
| `members_without_a_value_are_not_listed` (`preview_eval_leading_tests.rs`) | both | the first members that have a value | **new** `the_first_rows_are_those_of_the_whole_order` | `_leading.rs`, `_fewrows.rs` |
| `rows_read_alone_give_the_values_of_the_grouping` (`preview_eval_leading_tests.rs`) | both | every aggregation of the first groups | **itself**: each question goes to the plan too | `_fewrows.rs` |
| `the_next_names_are_tried_when_few_of_the_first_have_rows` (`preview_eval_leading_tests.rs`) | both | the first names that have a sale, both ways | **new** `the_first_rows_are_those_of_the_whole_order` | `_leading.rs` |
| `columns_made_of_one_match_the_general_evaluator` (`preview_eval_made_tests.rs`) | both | drawn columns made of one column | **itself**: each question goes to the plan too | `_made.rs` |
| `texts_that_all_differ_are_grouped_without_a_row_for_each` (`preview_eval_made_tests.rs`) | both | the first groups of texts that all differ | **new** `texts_and_blanks_group_and_are_looked_up_as_one_value` | `_made.rs` |
| `a_calculated_column_is_the_one_made_row_by_row` (`preview_eval_made_tests.rs`) | both | calculated columns of a text or a moment | `calculated_tables_and_columns_are_the_evaluators`, `a_calculated_column_reads_…` | `_made.rs` |
| `topn_over_a_grouping_under_small_caps_gives_the_same_rows` (`preview_eval_mem_tests.rs`) | both | under a small cap: the right rows, or the cap named | `under_a_cap_the_plan_answers_or_says_what_did_not_fit`; it refuses under caps where the evaluator answers ([G932](gaps-done.md#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28)) | `_topn.rs` |
| `topn_over_a_grouping_by_ranges_gives_the_same_rows` (`preview_eval_mem_tests.rs`) | both | the same by ranges of groups | `under_a_cap_the_plan_answers_or_says_what_did_not_fit`; it refuses under caps where the evaluator answers ([G932](gaps-done.md#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28)) | `_topn.rs` |
| `a_grouping_whose_states_do_not_fit_is_answered_by_ranges` (`preview_eval_mem_tests.rs`) | both | the same where the sums alone pass the cap | `under_a_cap_the_plan_answers_or_says_what_did_not_fit`; it refuses under caps where the evaluator answers ([G932](gaps-done.md#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28)) | `_topn.rs` |
| `a_grouping_is_refused_exactly_past_its_rows` (`preview_eval_mem_tests.rs`) | a way | the evaluator's limit of two million rows | the plan has none there: `claude/limits-held` | `_tables.rs` |
| `a_grouping_past_its_limit_is_refused_before_its_rows_are_read` (`preview_eval_mem_tests.rs`) | a way | the same limit, before the rows are read | the same | `_tables.rs` |
| `conditions_against_values_that_read_no_row_match_the_reference` (`preview_eval_once_tests.rs`) | both | drawn conditions against one value | **itself**: each question goes to the plan too | `_once.rs` |
| `running_totals_take_the_paths` (`preview_eval_once_tests.rs`) | both | running totals by six wordings | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_once.rs`, `_upto.rs` |
| `allselected_and_a_column_variable_are_read_once` (`preview_eval_once_tests.rs`) | both | `ALLSELECTED` in a condition, a variable that is a column | **new** `conditions_on_rows_read_the_cell_the_row_or_the_order` | `_once.rs` |
| `places_in_a_sort_order_and_earlier_rows_match_the_reference` (`preview_eval_once_tests.rs`) | both | drawn `ISAFTER`, `ISONORAFTER`, `EARLIER`: the plan already, then the way | **new** `conditions_on_rows_read_the_cell_the_row_or_the_order` | `_once.rs`, the last lines |
| `a_period_and_its_plain_sum_are_one_scan` (`preview_eval_one_scan_tests.rs`) | a way | one scan for a sum and its period | asks the plan itself since G1058 | `_periods.rs`, `_refold.rs` |
| `the_days_up_to_the_cells_are_read_under_the_slicer` (`preview_eval_one_scan_tests.rs`) | a way | days read under the slicer | asks the plan itself since G1058 | `_periods.rs` |
| `a_scan_under_a_filter_is_not_made_again_by_its_column` (`preview_eval_one_scan_tests.rs`) | a way | two scans for two filters | asks the plan itself since G1058 | `_periods.rs` |
| `one_filter_alone_is_no_grouping` (`preview_eval_one_scan_tests.rs`) | a way | one filter is no grouping | asks the plan itself since G1058 | `_cells.rs` |
| `rows_beside_a_sum_are_counted_by_it` (`preview_eval_one_scan_tests.rs`) | a way | a sum counts its rows | asks the plan itself since G1058 | `_shownrows.rs` |
| `the_filter_of_a_card_is_not_a_grouping_until_it_changes` (`preview_eval_onecell_tests.rs`) | both | a card under filters that change; when a scan is kept | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_storage.rs`, the choice |
| `the_measures_of_a_page_answer_as_the_general_evaluator` (`preview_eval_page_tests.rs`) | both | drawn pages, one visual after the other | **itself**: each question goes to the plan too | `_members.rs`, `_spans.rs` |
| `members_of_cells_too_many_for_bitmaps_answer_as_the_general_evaluator` (`preview_eval_page_tests.rs`) | both | new, returning, lost members as lists | `members_of_periods_as_lists_answer_as_the_general_evaluator`, `members_of_each_cell_…` | `_members.rs` |
| `the_measures_of_a_page_read_the_facts_once_or_twice` (`preview_eval_page_tests.rs`) | both | how often a page reads the facts; its values | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_percell.rs`, `_periods.rs` |
| `the_members_of_each_cell_are_folded_from_one_scan` (`preview_eval_percell_tests.rs`) | both | sixteen folds over members, five groupings | **itself**: each question goes to the plan too | `_percell.rs` |
| `members_with_a_row_each_are_read_as_rows` (`preview_eval_percell_tests.rs`) | both | folds where each member has one row | **itself**: each question goes to the plan too | `_percell.rs` |
| `large_decimal_values_of_members_are_folded` (`preview_eval_percell_tests.rs`) | both | folds of decimal numbers past 2^53 | **new** `large_numbers_keep_their_last_digit` | `_percell.rs` |
| `the_members_of_each_cell_are_joined_at_once` (`preview_eval_percell_tests.rs`) | both | names of members joined, in an order | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_over.rs` |
| `folded_members_answer_as_the_general_evaluator` (`preview_eval_percell_tests.rs`) | both | drawn folds over members | **itself**: each question goes to the plan too | `_percell.rs` |
| `percentiles_deviations_and_sums_of_doubles_are_the_bits_of_the_cells_one_by_one` (`preview_eval_percentiles_tests.rs`) | both | drawn percentiles and deviations, to the bit | **itself**: each question goes to the plan too | `_percentiles.rs`, `_periods.rs` |
| `windows_that_slide_over_a_whole_calendar_are_the_evaluators` (`preview_eval_periods_tests.rs`) | both | eight periods by three groupings; days with holes refused | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_periods.rs` |
| `the_first_rows_asked_for_again_are_kept` (`preview_eval_periods_tests.rs`) | both | first rows of a year to date, asked twice | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_periods.rs`, the rows kept |
| `the_same_days_in_every_cell_are_a_filter` (`preview_eval_periods_tests.rs`) | both | periods of a slicer in a visual without a date | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_periods.rs` |
| `whole_products_past_a_double_take_a_fast_path` (`preview_eval_products_tests.rs`) | both | products of whole numbers past 2^53 | **new** `large_numbers_keep_their_last_digit` | the count of the ways |
| `a_sum_beside_its_running_total_is_read_from_it` (`preview_eval_refold_tests.rs`) | both | a sum beside its year to date | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_refold.rs` |
| `a_visual_reads_a_sum_from_its_running_total` (`preview_eval_refold_tests.rs`) | both | the same in a visual | **new** `a_table_of_a_report_adds_its_rows_and_its_total_apart` | `_refold.rs` |
| `a_measure_for_each_row_agrees_with_the_reference` (`preview_eval_rowaxes_tests.rs`) | both | drawn measures for each row | **itself**: each question goes to the plan too | `_rowaxes.rs`, `_within.rs` |
| `usual_measures_of_rows_are_computed_at_once` (`preview_eval_rowaxes_tests.rs`) | both | twelve measures of rows as people write them | **new** `conditions_on_rows_read_the_cell_the_row_or_the_order` | `_rowaxes.rs` |
| `a_calculated_column_of_the_row_before_is_computed_at_once` (`preview_eval_rowaxes_tests.rs`) | both | a calculated column of the row before | **new** `a_calculated_column_reads_the_rows_before_its_own` | `_rowaxes.rs` |
| `a_running_total_over_a_whole_table_shares_its_scans` (`preview_eval_rowkeys_tests.rs`) | a way | how many rows a running total reads | what is read: `tests/work_counts` | `_once.rs` |
| `rows_blank_in_the_first_key_are_told_apart_by_the_next` (`preview_eval_rowlist_tests.rs`) | both | the first rows where the first key is blank | **new** `the_first_rows_are_those_of_the_whole_order` | `_rowlist.rs`, its count |
| `a_page_deep_in_a_list_is_the_evaluators` (`preview_eval_rowlist_tests.rs`) | both | drawn pages of a list | **itself**: each question goes to the plan too | `_rowpage.rs` |
| `a_page_costs_no_more_rows_the_deeper_it_is` (`preview_eval_rowlist_tests.rs`) | both | four wordings of a page; its cost | **new** `the_first_rows_are_those_of_the_whole_order` | `_rowpage.rs` |
| `periods_within_conditions_on_other_columns_answer_as_the_general_evaluator` (`preview_eval_same_inside_tests.rs`) | both | drawn periods within conditions | **itself**: each question goes to the plan too | `_periods.rs`, `_upto.rs` |
| `the_first_rows_of_a_grouping_are_those_of_the_whole` (`preview_eval_same_tests.rs`) | both | drawn first rows of a grouping | **itself**: each question goes to the plan too | `_leading.rs` |
| `measures_over_other_days_answer_as_the_general_evaluator` (`preview_eval_same_tests.rs`) | both | drawn periods | **itself**: each question goes to the plan too | `_periods.rs` |
| `conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator` (`preview_eval_same_tests.rs`) | both | drawn running totals written by hand | **itself**: each question goes to the plan too | `_upto.rs` |
| `ranks_among_kept_members_answer_as_the_general_evaluator` (`preview_eval_same_tests.rs`) | both | drawn ranks among members kept | **itself**: each question goes to the plan too | `_ahead.rs` |
| `groups_of_rows_and_their_sums_are_read_at_once` (`preview_eval_same_tests.rs`) | both | `SUMMARIZE` by a column made, case and blank | **new** `texts_and_blanks_group_and_are_looked_up_as_one_value` | `_groupcodes.rs` |
| `cells_find_their_groups_among_the_combinations_rows_hold` (`preview_eval_same_tests.rs`) | both | a running total for few combinations of many | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_storage.rs`, `fused` |
| `a_measure_many_read_is_evaluated_once` (`preview_eval_shared.rs`) | both | twenty measures that read two each: the value written | **new** `measures_that_read_each_other_twice_have_an_answer` | `_shared.rs` |
| `a_measure_many_read_in_the_same_filters_is_evaluated_once` (`preview_eval_shared.rs`) | both | 240 levels of measures, the plan beside | **itself**: it asks both | `_shared.rs` |
| `combinations_are_counted_from_distinct_counts` (`preview_eval_storage_tests.rs`) | both | combinations of three columns counted by cell | **new** `members_of_each_cell_are_folded_counted_and_joined` | `_combined.rs` |
| `a_slicers_condition_is_kept_for_the_next_query` (`preview_eval_storage_tests.rs`) | both | a search in a slicer, then again | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_pred.rs`, a few functions |
| `a_slicers_first_choice_is_a_filter_and_the_next_ones_share_a_scan` (`preview_eval_storage_tests.rs`) | both | three choices of a slicer | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_storage.rs`, the choice |
| `a_range_under_filters_of_other_tables_reads_the_values_where_they_are` (`preview_eval_storage_tests.rs`) | both | a range of a slicer under other filters | **new** `filters_that_change_or_leave_one_value_answer_for_themselves` | `_pred.rs` |
| `a_blank_in_an_imported_column_leaves_its_values_their_own_keys` (`preview_eval_storage_tests.rs`) | both | combinations of columns with blanks, read from a file | **new** `texts_and_blanks_group_and_are_looked_up_as_one_value` | `_combined.rs` |
| `the_first_rows_of_a_matrix_are_the_general_evaluators` (`preview_eval_subtotals_tests.rs`) | both | drawn first rows of a matrix | **itself**: each question goes to the plan too | `_subtotals.rs`, `_levels.rs` |
| `a_list_holds_nan_wherever_it_is_read_from` (`preview_eval_nan_tests.rs`) | an answer | `IN` a list that holds what is no number, values written | **itself**: it asks both | its turn by the evaluator |
| `where_the_stack_cannot_grow_deep_measures_are_refused` (`preview_eval_tests.rs`) | an answer | fifty measures answered, nine hundred refused: both engines | **itself**: it asks both | its turn by the evaluator |
| `the_first_rows_of_many_groups_are_those_of_all_of_them` (`preview_eval_topn_narrow_tests.rs`) | both | drawn first rows of many groups | **itself**: each question goes to the plan too | `_topn_narrow.rs` |
| `topn_over_a_grouping_matches_the_generic_evaluator` (`preview_eval_topn_tests.rs`) | both | first groups by a value, by a column, with ties | **new** `the_first_rows_are_those_of_the_whole_order` | `_topn.rs` |
| `topn_variable_form_and_ties` (`preview_eval_topn_tests.rs`) | both | the same written with a variable; ties kept | **new** `the_first_rows_are_those_of_the_whole_order` | `_topn.rs` |
| `topn_by_customer_read_from_the_scans_matches_the_generic_evaluator` (`preview_eval_topn_tests.rs`) | both | first customers by sum, count and average | **new** `the_first_rows_are_those_of_the_whole_order` | `_topn.rs` |
| `topn_over_model_rows_by_columns_is_the_one_by_expressions` (`preview_eval_topn_tests.rs`) | both | first rows of a table by a column as by an expression; a cap | **new** `the_first_rows_are_those_of_the_whole_order` | the count of memory of `_topn.rs` |
| `query_detail_shows_a_repeat_answered_from_the_cache` (`preview_eval_trace_tests.rs`) | a way | what the detail of a query lists, by the evaluator | `query_detail_lists_the_column_store_requests` and three others of the file | `_trace.rs`, a few functions |
| `query_detail_names_a_sum_of_products_and_its_scans` (`preview_eval_trace_tests.rs`) | a way | the same of a sum of products | `query_detail_lists_the_column_store_requests` and three others of the file | the same |
| `query_detail_lists_the_scans_of_row_iterators` (`preview_eval_trace_tests.rs`) | a way | the same of an iterator | `query_detail_lists_the_column_store_requests` and three others of the file | the same |
| `a_condition_up_to_a_value_of_the_cell_is_one_scan` (`preview_eval_upto_tests.rs`) | a way | one scan for a running total, 32 wordings | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_upto.rs` |
| `a_running_total_and_its_months_share_a_scan` (`preview_eval_upto_tests.rs`) | a way | one scan for it and its months | asks the plan itself since G1058 | `_upto.rs`, `_refold.rs` |
| `ranks_among_kept_members_and_those_ahead_read_the_members_once` (`preview_eval_upto_tests.rs`) | a way | members ahead without pairs | **new** `a_place_is_told_among_all_kept_or_equal_members` | `_ahead.rs` |
| `a_running_total_of_the_month_before_is_one_scan` (`preview_eval_upto_tests.rs`) | a way | one scan for the total of the month before | **new** `periods_and_days_up_to_a_day_add_their_own_sales` | `_upto.rs` |
| `rows_iterated_in_the_cells_keep_the_last_digits` (`preview_eval_whole_tests.rs`) | both | whole numbers past 2^53 added and ranked in cells, values written | **new** `large_numbers_keep_their_last_digit` | `_over.rs` |
| `margins_of_visuals_come_from_grouped_sums_shared_by_their_cells` (`preview_grid_tests.rs`) | both | a margin in a table, a matrix and a card | **new** `a_table_of_a_report_adds_its_rows_and_its_total_apart` | `_iterx.rs` |
| `the_row_cap_applies_only_to_the_row_by_row_fallback` (`preview_grid_tests.rs`) | a way | the cap of the row by row way | `nothing_a_visual_shows_asks_the_evaluator_by_blocks`, `a_visual_over_a_table_larger_than_the_row_cap_draws_its_values` | the way itself, `preview.rs` |
| `the_row_by_row_fallback_caps_its_groups` (`preview_grid_tests.rs`) | a way | the same of its groups | `nothing_a_visual_shows_asks_the_evaluator_by_blocks`, `a_visual_over_a_table_larger_than_the_row_cap_draws_its_values` | the same |
| `under_a_memory_limit_the_fallback_makes_the_groups_it_admits` (`preview_grid_tests.rs`) | a way | the same under a memory limit | `claude/limits-held` | the same |
| `the_first_rows_of_a_table_are_those_of_its_whole_result` (`preview_grid_tests.rs`) | both | first rows of nine tables, every order | `nothing_a_visual_shows_asks_the_evaluator_by_blocks`, `a_visual_over_a_table_larger_than_the_row_cap_draws_its_values` | `_first.rs`, a few functions |
| `a_detail_table_past_the_caps_shows_its_first_rows` (`preview_grid_tests.rs`) | both | a table of 60,000 rows: its first ones, its total, its export | `nothing_a_visual_shows_asks_the_evaluator_by_blocks`, `a_visual_over_a_table_larger_than_the_row_cap_draws_its_values` | the refusal it starts from |
| `a_table_past_the_evaluators_is_read_up_to_the_rows_written` (`preview_large_tests.rs`) | a way | a table read to the evaluator's last row says so | `nothing_a_visual_shows_asks_the_evaluator_by_blocks`, `a_visual_over_a_table_larger_than_the_row_cap_draws_its_values` | the caps, `preview.rs` |
| `a_question_makes_ready_the_columns_it_reads` (`read_rows_tests.rs`) | both | which columns a question makes ready; its values | the values, by the others of the file; it makes no code for a sum of a column just read | the count of columns |
| `the_columns_a_question_names_are_made_ready_together` (`read_rows_tests.rs`) | both | the columns named by measures are made ready together | the values, by the others of the file; it makes no code for a sum of a column just read | the same |
| `a_continuous_axis_reduced_from_its_codes_draws_the_points_of_the_evaluated_rows` (`visual_rows_tests.rs`) | both | the points of a line, from codes as from rows | `every_way_to_a_continuous_axis_draws_the_same_points` | the points from codes, `preview_axis_codes.rs`, if the plan is quick enough |

## What judges the random comparisons

126 tests draw their questions (`BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`), three of them tools that are run by hand. "General evaluator" is the evaluator without the storage engine (`set_storage_engine(false)`): it goes one row and one cell at a time, by `scalar_of`, `table_of`, `call` and `calc_ctx`, and is what step 5 of the order keeps in the tests.

| Comparisons | Judge today | Judge once the evaluator is in the tests |
|---|---|---|
| `preview_eval_batch_*_tests.rs` but the seams and `asread` (44, and two tools) | the general evaluator; `documented_tests` also the public pages and Desktop's answers | the same, from the tests' own modules. `what_desktop_settled_is_answered_alike_by_the_engine_as_it_is` compares the evaluator with itself: it goes |
| Those of the table above that draw, but the next (23) | the general evaluator, for the evaluator and since this lot for the plan | the general evaluator, for the plan alone |
| `composite_cells_agree_with_the_cells_one_by_one` | the evaluator's own cells one by one | the general evaluator: `agree` is to call `evaluate(s, q, false)` for its first answer |
| Others of `preview_eval_*_tests.rs` against the general evaluator (`arranged`, `desktop`, `fan`, `hidden_members`, `iterx`, `key_kinds`, `once`, `past_currency`, `products`, `refold`, `rowaxes`, `rowkeys`, `rowlist`, `same`, `storage_fuzz`, `texteq`, `vectors`) | the general evaluator; the plan is what answers, being on | the same. In `every_fast_path_answers_as_the_general_evaluator` and its neighbours the ways `NoFacts`, `NoCells`, `NoIterx`, `Fused` become one: `Cold`, `Warm` and `Large` stay |
| `preview_eval_batch_seams_tests.rs` (4), `asread` | the plan itself, on one thread with no loop cut, or once the columns are ready | the same; `the_engine_answers_the_same_wherever_its_loops_are_cut` asks the evaluator (`By::Present`) and goes |
| DirectQuery: `preview_eval_dq_same_tests.rs` (6), `preview_eval_dq_asked_tests.rs` (3) | the same rows imported; for what a source is asked, the evaluator's requests | the same rows imported. The three of `dq_asked` compare a **number of requests with the evaluator's**: a bound is to be written in them before it goes |
| `preview_eval_sequence`, `comboset`, `errors`, `fan` (`a_top_n_filter_…`), windows, axes and files of `same` | the same session with nothing kept, the visual's rows one by one, the file before it was saved | the same: no evaluator |
| Aggregations and facts (`preview_eval_aggs` 2, `preview_facts` 2, `user_defined_aggregations_…`) | the detail table | the same |
| `preview_viscalc_types`, `preview_viscalc_whole`, `export_agree` | the same calculation as a measure; the visual drawn | the same |

**What they need of the product.** Of the twenty files that go nearly whole, no random comparison uses an item that the product compiles: only counters and switches under `#[cfg(test)]`. Two other tests do: `CellItem` (`preview_eval_cells_tests.rs`, one test of `_cells.rs` alone, which goes with it) and `TopKey`, `bound_with`, `finer_shares`, `top_by`
(the unit tests of `preview_eval_topn_tests.rs`), which are among the 184 lines of `_topn.rs` that stay. The general evaluator itself reads what the map calls shared: the filter contexts, the functions of values, the types of expressions, the tables held as values.

**What a judge of our own does not see.** A fault that the general evaluator and the plan share is seen by the answers of others alone: `tests/judged` (DuckDB, PostgreSQL), `tests/documented` (public pages, Desktop) and the values written in the new tests, which a program apart from BIcraft worked out from the rows.

## The others that went

On 2026-12-31, with the code of the evaluator, 35 tests in all: those marked "a way" above, and these.

| Test | Why |
|---|---|
| `an_export_sorted_by_a_value_writes_its_first_rows_by_blocks` | twin: the same test runs by the plan under its first name |
| `every_kind_of_file_shows_the_rows_of_its_last_edit_by_blocks` | twin, the same |
| `a_visual_reads_a_sum_from_its_running_total` | renamed `a_visual_shows_a_sum_beside_its_running_total`: its answers, no count of scans |
| `a_condition_every_cell_shares_is_no_grouping_of_a_distinct_count` | now `distinct_counts_under_the_conditions_of_every_cell` |
| `a_top_n_filter_ranks_members_as_one_by_one` | now `a_top_n_filter_ranks_members_as_judged` |
| `the_filter_of_a_card_is_not_a_grouping_until_it_changes` | now `a_card_has_its_own_answer_under_each_filter_in_turn` |
| `a_slicers_first_choice_is_a_filter_and_the_next_ones_share_a_scan` | now `a_slicers_choices_one_after_another_have_their_own_answers` |
| `a_continuous_axis_reduced_from_its_codes_draws_the_points_of_the_evaluated_rows` | now `a_reduced_continuous_axis_draws_the_points_of_the_judges_rows` |
| `nothing_a_visual_shows_asks_the_evaluator_by_blocks` | now `whatever_a_visual_shows_is_what_the_judge_gives`: there is no other evaluator to count |
| `nothing_the_product_evaluates_asks_the_evaluator_by_blocks` | now `whatever_the_product_evaluates_answers_as_the_judge` |
| `the_engine_answers_the_same_wherever_its_loops_are_cut` | the evaluator's loops; the plan's are cut by `preview_eval_batch_seams_tests.rs` |
| `an_export_stops_evaluating_its_groups_at_its_time_budget` | the evaluator's groups one by one; a stop inside the plan's loops has tests of its own |
| `the_ranks_of_many_rows_stop_at_the_limit` | a function that is deleted (`_arranged.rs`) |
| `a_tie_shares_its_place` | unit test of a deleted function (`Ranked`) |
| `values_given_by_turns_are_those_of_a_whole_sort` | unit test of a deleted function |
| `few_groups_are_not_shared_out` | unit test of a deleted function (`_topn.rs`) |
| `a_grouping_is_refused_exactly_past_its_rows` | the count of rows of a deleted grouping |
| `a_grouping_past_its_limit_is_refused_before_its_rows_are_read` | the same |

The others marked "both" ask the plan and the judge, without their counts.

What judges the comparisons now is in [the judge of the tests](../dev/engine.md#the-judge-of-the-tests).
