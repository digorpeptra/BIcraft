# What a page shows, compared with SQL

The comparisons of [dax-oracle.md](dax-oracle.md) and [engine.md](column-store.md#tests-of-the-store) test DAX and
Power Query. A page adds steps of its own: the members it lists, its totals, its orders, top N and value filters,
percentages, visual calculations, slicers and clicks. This comparison works each page out a second time, by SQL
written from what the visual means, and asks for the same numbers in the same order.

- `oracles/page-sql/pages.py` (Python's standard library only) draws three synthetic models and pages of visuals
  from a seed, translates each visual to one SQL statement run by SQLite, and writes the pages and their
  expected values. It reads nothing of BIcraft.
- `crates/engine/tests/report/page_sql_tests.rs` makes the same pages with the engine's commands and compares
  `visual.data` and the texts `report.render` draws. The gate runs the stored cases of
  `crates/engine/tests/page_sql/cases.json`, our own data; `BICRAFT_PAGE_SQL=FILE` runs others and
  `BICRAFT_PAGE_SQL_ONLY=TEXT` those whose name holds a text.

```sh
python3 oracles/page-sql/pages.py --seed 7 --out /tmp/pages.json
BICRAFT_PAGE_SQL=/tmp/pages.json cargo test -p bicraft-engine-tests --test report page_sql
```

## The models

| Model | Shape |
|---|---|
| retailer | two facts sharing products and dates; number keys with orphans and blanks, text keys with an orphan; negative and blank quantities; accents and two cases in names; months sorted by their number |
| hospital | a snowflake (stay, ward, building) with orphans at both steps, negative and zero keys, an inactive relationship, days outside the calendar; long texts alike in their first 250 letters, quotes; true/false columns with blanks |
| sensors | keys near 2^53, no date table, two facts read against one another, values from 1e-6 to 1e9, one sensor holding most rows, a severity sorted by its rank |

## What is drawn

Tables with their total, matrices (one to three row fields, up to two column fields, members expanded or
collapsed, every subtotal, sorted by a value or not), bar, column, line and area charts with a legend, small multiples, cards, multi-row
cards, pies and treemaps with details, waterfalls with a breakdown (each category's whole too), KPIs and gauges with the number they write, top and bottom N, filters on a value, percentages of the grand, row and column total, items with no data,
one to three slicers (list, single, several, inverted, ranges of numbers and dates, open ranges, relative dates, text) with what another
slicer lists under them, slicers of two levels, charts of two or three levels drilled down, to the next level or opened, clicks that highlight, filter or do nothing (a mark, a cell or a header of a
matrix, a mark of a small multiple, of an opened chart, of a pie or a treemap), the same pages read under one or two roles, and visual calculations over tables, charts
and matrices. Conditions are lists, comparisons, two conditions, text, blanks, dates and relative dates, on the visual,
the page or the report.

The kinds written last are drawn after the others, by numbers of their own (`LATER`, `--later N`): a seed still gives the pages it gave before them.

## The rules the SQL follows

| Rule | From |
|---|---|
| Rows of a many side whose key is blank or matches nothing fall under one blank member of the one side, together with its rows that are blank | Microsoft Learn, "Model relationships in Power BI Desktop"; `VALUES` |
| A row shows when one of its values is not blank; members of different tables are crossed | [interaction-oracle.md](interaction-oracle.md), rule 19 |
| The members of a table are those that the filters on its own columns leave; a filter on another table takes one away through its values alone | `sc-own-` entries, [dax-functions.md](../formats/dax-functions.md) |
| A highlight is the value under the click in each group shown, one the click is not of too | rule 11 |
| A filter reaches the many sides, never up a one-way relationship; a table it does not reach keeps its value | rule 18 |
| A total is the value in the visual's filters without its fields, not the sum of the rows | Microsoft Learn, totals of measures |
| A blank is 0, or an empty date, in a comparison; `in` tells a blank from 0; `is not` keeps blanks | Microsoft Learn, `BLANK`, `IN` |
| Top N keeps the ties of the last place and never a blank | [interface.md](viewer.md#the-rows-of-a-visual), Top N |
| A slicer lists `VALUES(column)` under the other slicers, the blank member included | rule 3 |
| A chart sorted by a value orders its categories by the value of each one whole, whatever its legend | Microsoft Learn, "Change how a chart is sorted" |
| Ties of a sort follow the other fields, ascending; blanks come before every value ascending | [render.md](render.md#category-order), "Category order" |
| A calculation walks an axis with blanks between the negative numbers and zero, the empty meetings of a chart's or matrix's members included | Microsoft Learn, `ORDERBY`; [visual-calculations.md](../formats/visual-calculations.md) |
| A role's filter goes from the one side to the many side and is asked of the blank member too; several roles add up; `REMOVEFILTERS` takes none away | Microsoft Learn, "Row-level security (RLS) with Power BI" |
| A member drilled into is a filter; "next level" shows a level alone, "expand all" the levels together | [drill-desktop.md](../formats/drill-desktop.md) |
| A KPI writes the value and the goal of the last step of its trend | [render.md](render.md#kpi) |
| A category of a waterfall is drawn when one of its steps is | [render.md](render.md#waterfall) |
| Weeks start on Sunday; a filter card's calendar periods reach today when it is included | [pbir.md](../formats/pbir.md), relative dates |

Real numbers are equal within 1e-9 of their size, since the order of additions decides their last digits; a
drawn number within half of its last digit written.
