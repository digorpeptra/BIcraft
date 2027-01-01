# What a visual asks

A visual is a question too: Power BI Desktop writes it as one `SUMMARIZECOLUMNS`, and the rows, the totals and the lit parts of ours are those of that query. What the query is in each case:

| In the visual | In its query |
|---|---|
| its groups | the columns of the query: each table's own filters alone narrow its members, and a row is left out where every value is blank ([`Narrowed`](../../crates/engine/src/preview_eval.rs)) |
| a filter on columns, a slicer, a click that filters | a filter table, `TREATAS` of the values listed |
| pairs excluded, or another condition over several tables | the combinations of all the values of these columns that the condition holds, up to 250,000 of them; past that, the rows of the facts that it holds |
| a filter on a measure | the list of the groups where the measure passes and the visual shows a value, the filter's measure under `IGNORE`: a group where the visual shows nothing is not in the total either (Desktop, [figures](../../crates/engine/tests/report/measure_filter_tests.rs)). In a matrix with columns the groups are those of its rows; in a combo with a legend, those with a column |
| a filter on the first N | the N members that a query of their own ranks, grouped by them under the filters from outside: one without a value is not among them, neither the click that lights a part nor the member chosen in a tree has a say |
| a subtotal, a total, a line beside a legend | the same filters, fewer columns |
| the part that a click lights up | `CALCULATE([M], KEEPFILTERS(<the click>))` beside `[M]`, for every group shown ([rule 11](interaction-oracle.md#clicks-on-visuals)) |

- The lit part is asked as the visual under one more filter where that says the same, and with measures of its own where a group outside the click may have a value: a total of everything, a constant, `[M] + 0`
  (`preview_lit.rs`).
- `visual_query_tests` (`preview_visual_query_tests.rs` and the files it names) holds all this: each kind of visual of the registry, filters, clicks, live sources and nine shapes of model, against queries written by hand.
  A new visual is compared by itself. Write the query from the rule, never from what the engine makes.
