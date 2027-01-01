# The order and the equality of texts

Which function each place that sorts or compares texts calls (G253, 2026-12-23). A new one uses the
same: never `to_lowercase`, `eq_ignore_ascii_case` or a sort of its own on the values of a model.

There is one order and there are two equalities, all made from the model's language (`Model.Culture`;
none is en-US). What was seen in Power BI Desktop is in
[formats/export-data.md](../formats/export-data.md#text-order) and
[formats/locales.md](../formats/locales.md#collation).

| What | Function | Says |
|---|---|---|
| Order of a column's values, everywhere they are listed | `TextOrder::compare`, `sort_key` | accents and `-` next to their letters, the language's own letters in their places; two different texts never tie |
| `<`, `<=`, `>`, `>=`, a sort by a computed text | `TextOrder::compare_without_case`, `sort_key_without_case` | the same, texts that differ by case (or a ligature) tie |
| `=`, `<>`, `IN` between two computed texts | `collation::equal`, `equality_key` | those ties in the default order, the same in every language |
| What is one value: groups, `DISTINCTCOUNT`, relationships, a column against a constant, the lists of filters (over DirectQuery too, where a constant goes by `=`), sort-by values, members of a visual | `TextStorage::equivalence_key` (`datasrc::relationship_keys`); above the engine, `TextIdentity` | as the column is stored: ASCII case in en-US, the language's collation elsewhere |

One value always ties in the order, and so in `<=`. The reverse does not hold, in Desktop either: in en-US
`Ωmega` and `ωmega` are equal under `=` and two values of a column.

## Places

"Before" is where a place disagreed with the table until 2026-12-23.

| Place | Code | Before |
|---|---|---|
| Rows of a visual, `ORDER BY`, `TOPN`, `RANK`, windows, exports | `preview.rs`, `preview_eval_*.rs` | agreed |
| Data view: sort | `preview_rows.rs` | en-US by lower-case code points |
| Data view: `=`, `in` | `preview_rows.rs` | by lower case: `ILIK` found `ilik` in tr-TR, `École` found `école` in en-US |
| A column's values (filter cards, slicers) | `distinct_values` in `preview.rs` | en-US by lower-case code points |
| Legends, matrix columns, small multiples, slicers, colours by category | `cmp_raw`, `cmp_col` in `crates/render/src/data.rs` | en-US by lower-case code points |
| Points of a sparkline | `preview_sparklines.rs` | en-US by code points |
| Members of a visual calculation's axes | `V::key` in `preview_viscalc.rs` | by ASCII case: `ILIK` and `ilik` one member in tr-TR |
| The sort-by value of a value | `out_key` in `preview.rs` | by ASCII case: `ILIK` and `ilik` had one in tr-TR |
| Filters on a field parameter | `preview_field_params.rs` | by lower case |
| HTML page | `byColumn` in `page.html`, told the order by `mark_texts` ([interface.md](interface.md#the-older-html-page)) | the browser's language, sort-by columns ignored |
| A slicer's ticks, a click's mark, a value's colour, a Gantt's categories (app, images, PDF) | `sel_key` in `crates/render/src/data.rs`, `same` in `hits.rs` | by lower case |
| The same on the HTML page | equality, the named values respelled as the rows' by `mark_texts` | by lower case |
| `visual.analyze`, `visual.explain_anomaly` | `Spellings` in `visual_analyze.rs` | by lower case |
| The entry of a value in a visual's formats, value styles | `same_selector` in `visual_series.rs` | by exact text |
| Members a matrix has expanded | `respell_expansion` in `preview_matrix.rs` | by exact text |
| The analysed class of a key influencers visual | `preview_key_influencers.rs` | by exact text |
| Values of a list group | `value_key` in `groups.rs`, `key` in `crates/ui/src/group_dialog.rs` | by ASCII case, by exact text in the dialog |
| Values the options of BIcraft's visuals name (nodes, series, a choice) | `spell` in `crates/render/src/chart_pack.rs`; in Power BI `respelled` in `kit.ts`, in the language an edit writes in the hidden setting `model.language` (`own_language.rs`; Power BI tells a visual its reader's language only), ASCII case where there is none | by exact text |
| Colours of the Format pane's values | `same_value` in `crates/ui/src/format_pane.rs` | by exact text |
| Ticks of the Filters pane | `spelled` in `crates/ui/src/filters_pane.rs` | by exact text |
| Rows of a query preview or See records held by the app, the value list of a Power Query filter | `cmp_cells` in `crates/ui/src/data_view.rs` | by lower-case code points |

## Not this order, on purpose

- Power Query compares texts by their code units
  ([Comparer.Ordinal](https://learn.microsoft.com/powerquery-m/comparer-ordinal)), so `Table.Sort`, and the
  sort of a preview whose rows were not all read, which runs it over the source.
- The SQL BIcraft runs over SQLite and DuckDB files sorts as those engines do, and a folded sort as its source.
- Names of tables, columns and files in lists of the app go by lower case.
- Searches ("contains", "starts with") ignore case by `to_lowercase`.
