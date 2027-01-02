# What visuals ask of a live database

Sixty-seven visuals as reports hold them (cards, slicers, matrices with their totals, top N, last year, medians, ratios, two facts) over the same
ten million sales in DirectQuery, on two databases: what each visual sent, the rows that came back and the time until its answer. Before and after
[G1096](../gaps-open.md#g1096-what-a-visual-over-directquery-still-reads-many-rows-for-2026-12-29), which says what is left; how it is done is in [model-objects.md](../formats/model-objects.md#rows-with-their-number-g1096-2026-12-29).

**Measured** on 2026-12-29: Linux, 4 cores, 16 GB, BIcraft's test build, PostgreSQL 16.16 and MariaDB 10.11.14 on the same machine (2 GB of cache each, no index but the primary keys), one run each. Each visual is asked alone, with nothing kept from the one
before: in a report, what one visual learnt of the tables (keys, numbers of values) serves the next. On a network each million rows costs more than here, where the database sends them through memory. `max_rows` was 20 million; at its default, one million, whatever reads
more rows than that was refused. Statements are those the server counts, which describes and runs each one, its catalog's among them.

About one drawn question in a hundred sends one statement more than the evaluator that BIcraft had before 0.16.0, and five in a hundred send fewer (counted on
2026-12-30 over 2,016 questions). The answers are the same, and it is kept so.

The sales have 2,000 products, 50,000 clients, 200 stores and four years of days; the returns two and a half million rows, related to the products and the days; the stores are filtered by the sales, and filter their visits. Every row is made by
the test itself (`crates/engine/src/direct_query_visuals_tests.rs`), the same on both:

```sh
export BICRAFT_DQ_VISUALS_SCHEMA=shop          # and the variables of the servers (model-objects.md, "The same rows imported")
BICRAFT_DQ_VISUALS_WRITE=DIR cargo test -p bicraft-engine --lib the_shop_is_written   # DIR/postgres.sql, DIR/mysql.sql
cargo test -p bicraft-engine --lib visuals_ask_for_their_groups -- --nocapture        # the table
```

**At the default limit**, a million rows, 29 of the 67 visuals had no answer on PostgreSQL and 31 on MariaDB; 2 and 3 on that day: the pairs by year and the clients last year on both, the years of the ten best clients on MariaDB, which are answered since ([below](#refused-before-answered-now)). **Asked twice**, PostgreSQL gave the same statements and rows, and
211 s in all before, 154 s now, where the table has 208 and 122: the seconds of one visual tell little.

"No answer": the visual said that its measures take longer than it may, or that there are too many rows.

### PostgreSQL 16

| Visual | Rows before | Rows now | Statements before | now | Seconds before | now |
|---|---|---|---|---|---|---|
| Card, turnover and goal | 12,504,047 | 23,942 | 76 | 48 | 3.4 | 1.5 |
| Table, best cell by zone | 12,503,767 | 17,126 | 76 | 57 | 3.6 | 2.1 |
| Table, returns by category | 12,502,070 | 8,167 | 72 | 14 | 3.6 | 0.5 |
| Table, returns by month | 12,501,531 | 9,001 | 72 | 20 | 3.4 | 0.8 |
| Card, return rate | 12,500,052 | 74 | 70 | 6 | 3.1 | 0.2 |
| Table, visitors by zone | 10,500,262 | 804 | 49 | 17 | 3.4 | 0.5 |
| Matrix, clients by category and year | 10,007,176 | 7,714 | 21 | 51 | 15.9 | 7.5 |
| Table, goals by category | 10,004,239 | 23,942 | 53 | 48 | 3.5 | 1.7 |
| Table, clients by category | 10,004,127 | 4,390 | 11 | 29 | 11.7 | 4.6 |
| Matrix, median by category and year | 10,003,523 | 8,326 | 49 | 29 | 3.1 | 2.4 |
| Table, aims by category | 10,002,542 | 12,267 | 49 | 22 | 3.3 | 0.6 |
| Table, planned categories | 10,002,542 | 10,812 | 49 | 28 | 3.4 | 0.7 |
| Table, clients beside totals | 10,002,054 | 4,549 | 5 | 40 | 18.9 | 5.2 |
| Table, median quantity by category | 10,002,044 | 4,497 | 47 | 19 | 2.7 | 2.0 |
| Table, median order by category | 10,002,044 | 127,495 | 47 | 19 | 3.1 | 4.0 |
| Table, deviation by category | 10,002,044 | 4,497 | 47 | 19 | 2.7 | 2.3 |
| Table, median of an expression | 10,002,044 | 8,569 | 47 | 25 | 3.2 | 2.3 |
| Table, mean client by category | 10,002,044 | 655,419 | 47 | 25 | 3.5 | 8.0 |
| Table, median order by year | 10,001,505 | 245,542 | 47 | 19 | 3.1 | 5.8 |
| Table, pairs by year | 10,001,505 | 1,579,294 | 47 | 31 | 3.9 | 6.6 |
| Table, shipped clients by year | 10,001,505 | 6,379 | 47 | 41 | 2.8 | 3.3 |
| Card, median order of a year | 10,000,646 | 123,274 | 51 | 21 | 3.2 | 3.7 |
| Table, 90th percentile by zone | 10,000,244 | 363,922 | 47 | 19 | 3.2 | 5.0 |
| Card, median quantity | 10,000,026 | 130 | 45 | 9 | 2.9 | 1.7 |
| Card, median order | 10,000,026 | 60,706 | 45 | 9 | 3.3 | 2.7 |
| Card, mean client | 10,000,026 | 50,110 | 45 | 9 | 2.9 | 1.3 |
| Table, clients last year | 9,996,178 | 9,996,270 | 20 | 28 | 13.3 | 11.5 |
| Card, turnover per client | 9,990,610 | 2,174 | 13 | 28 | 18.4 | 0.8 |
| Table, growth by category | 2,939,273 | 34,768 | 41 | 38 | 17.6 | 2.0 |
| Table, ten clients | 200,163 | 200,200 | 14 | 17 | 1.5 | 1.6 |
| Table, by client | 150,127 | 150,164 | 11 | 14 | 1.6 | 1.5 |
| Table, mean buyer by country | 150,127 | 150,127 | 11 | 11 | 1.5 | 1.3 |
| Table, clients above an amount | 150,127 | 150,164 | 11 | 14 | 1.7 | 1.5 |
| Table, years of the ten best clients | 103,520 | 103,520 | 34 | 34 | 3.0 | 2.9 |
| Table, per client by country | 100,054 | 100,128 | 5 | 11 | 1.3 | 1.4 |
| Card, clients | 50,036 | 166 | 3 | 14 | 0.5 | 0.7 |
| Table, best month by category | 39,787 | 15,931 | 38 | 38 | 2.6 | 1.5 |
| Table, ten best products as a measure | 23,755 | 23,755 | 36 | 36 | 2.3 | 1.5 |
| Table, web by category | 18,219 | 18,219 | 17 | 17 | 1.1 | 0.8 |
| Matrix, category by year | 15,192 | 15,192 | 21 | 21 | 1.2 | 0.8 |
| Matrix, brands by year, two measures | 15,192 | 15,192 | 21 | 21 | 1.0 | 0.9 |
| Table, five measures by category | 10,203 | 10,203 | 17 | 17 | 0.6 | 0.6 |
| Table, rank of the categories | 10,203 | 10,203 | 17 | 17 | 0.8 | 0.6 |
| Card, last year | 9,001 | 9,001 | 20 | 20 | 1.0 | 0.9 |
| Line, last year by month | 9,001 | 9,001 | 20 | 20 | 1.2 | 0.9 |
| Table, to date by month | 9,001 | 9,001 | 20 | 20 | 1.4 | 0.9 |
| Table, rolling three months | 9,001 | 9,001 | 20 | 20 | 1.4 | 1.0 |
| Table, running total by year | 9,001 | 9,001 | 20 | 20 | 1.2 | 0.9 |
| Table, ten products | 8,167 | 8,167 | 14 | 14 | 0.6 | 0.6 |
| Table, turnover by category | 6,131 | 6,131 | 11 | 11 | 0.5 | 0.5 |
| Table, by category and brand | 6,131 | 6,131 | 11 | 11 | 0.7 | 0.5 |
| Table, large orders by category | 6,131 | 6,131 | 11 | 11 | 0.4 | 0.4 |
| Table, listed price | 6,131 | 6,131 | 11 | 11 | 0.5 | 0.4 |
| Slicer, years | 6,028 | 6,028 | 15 | 15 | 0.8 | 0.8 |
| Table, shipped by year | 4,600 | 4,600 | 16 | 16 | 1.7 | 0.8 |
| Line, turnover by month | 4,510 | 4,510 | 11 | 11 | 0.7 | 0.5 |
| Line, turnover by day | 4,510 | 4,510 | 11 | 11 | 0.7 | 0.5 |
| Card, turnover of a year | 3,433 | 3,433 | 13 | 13 | 0.6 | 0.6 |
| Bars, zones of a year | 2,899 | 2,899 | 23 | 23 | 1.1 | 0.7 |
| Slicer, zones with sales | 753 | 753 | 12 | 12 | 0.4 | 0.4 |
| Card, turnover of a zone | 639 | 639 | 17 | 17 | 0.7 | 0.5 |
| Slicer, categories | 49 | 49 | 3 | 3 | 0.0 | 0.0 |
| Slicer, channels | 41 | 41 | 3 | 3 | 0.4 | 0.3 |
| Table, reasons | 40 | 40 | 3 | 3 | 0.1 | 0.1 |
| Card, turnover | 37 | 37 | 3 | 3 | 0.6 | 0.4 |
| Card, orders | 37 | 37 | 3 | 3 | 0.1 | 0.1 |
| Card, unit price | 37 | 37 | 3 | 3 | 0.3 | 0.3 |
| **All** | 297,121,710 | 14,462,633 | 1,885 | 1,344 | 208.2 | 122.4 |

### MariaDB 10.11

| Visual | Rows before | Rows now | Statements before | now | Seconds before | now |
|---|---|---|---|---|---|---|
| Table, best cell by zone | 23,003,784 | 27,211 | 27 | 142 | 13.9 | 13.5 |
| Table, median order by year | 22,501,531 | 245,533 | 16 | 49 | 12.8 | 17.6 |
| Table, 90th percentile by zone | 20,500,270 | 363,922 | 15 | 49 | 12.8 | 17.6 |
| Table, goals by category | 20,003,533 (no answer) | 23,932 | 16 | 116 | 10.1 | 9.5 |
| Table, median order by category | 20,002,055 (no answer) | 127,504 | 12 | 49 | 10.8 | 16.1 |
| Table, deviation by category | 20,002,055 | 4,506 | 12 | 51 | 9.7 | 8.4 |
| Table, mean client by category | 20,002,055 (no answer) | 655,432 | 12 | 63 | 10.4 | 18.2 |
| Table, aims by category | 20,002,055 (no answer) | 12,271 | 12 | 50 | 10.8 | 3.8 |
| Table, returns by category | 15,002,072 | 8,170 | 16 | 32 | 5.9 | 2.4 |
| Table, returns by month | 15,001,531 | 8,990 | 16 | 46 | 6.1 | 5.1 |
| Table, pairs by year | 12,501,514 | 10,007,697 | 13 | 78 | 6.8 | 8.0 |
| Card, return rate | 12,500,036 (no answer) | 72 | 8 | 14 | 5.0 | 1.1 |
| Table, visitors by zone | 10,500,253 | 794 | 11 | 35 | 4.6 | 4.2 |
| Table, years of the ten best clients | 10,101,772 | 10,101,920 | 23 | 51 | 6.6 | 6.9 |
| Matrix, clients by category and year | 10,007,176 | 10,007,267 | 53 | 71 | 30.5 | 30.1 |
| Table, clients by category | 10,004,132 | 4,406 | 25 | 77 | 15.0 | 15.7 |
| Matrix, median by category and year | 10,003,516 | 167,605 | 12 | 74 | 4.8 | 11.2 |
| Table, planned categories | 10,002,535 (no answer) | 10,814 | 12 | 64 | 5.4 | 3.9 |
| Table, clients beside totals | 10,002,055 | 4,571 | 11 | 110 | 20.3 | 17.6 |
| Table, median quantity by category | 10,002,038 | 4,506 | 8 | 49 | 4.4 | 8.4 |
| Table, median of an expression | 10,002,038 | 8,578 | 8 | 63 | 5.5 | 8.9 |
| Table, shipped clients by year | 10,001,497 | 6,364 | 8 | 116 | 4.0 | 10.5 |
| Card, median order of a year | 10,000,419 (no answer) | 123,264 | 12 | 53 | 5.5 | 10.6 |
| Card, median quantity | 10,000,019 | 126 | 4 | 21 | 4.7 | 4.9 |
| Card, median order | 10,000,019 (no answer) | 60,702 | 4 | 21 | 5.8 | 7.3 |
| Card, mean client | 10,000,019 (no answer) | 50,110 | 4 | 21 | 5.7 | 3.8 |
| Card, turnover and goal | 10,000,019 (no answer) | 23,932 | 4 | 116 | 5.7 | 8.7 |
| Table, clients last year | 9,996,167 | 9,996,258 | 46 | 64 | 31.2 | 32.3 |
| Card, turnover per client | 9,990,604 | 2,165 | 29 | 74 | 37.3 | 5.6 |
| Table, best month by category | 2,939,237 | 34,769 | 95 | 95 | 97.3 | 11.0 |
| Table, growth by category | 2,939,237 | 34,769 | 95 | 95 | 93.0 | 11.0 |
| Table, by client | 150,132 | 150,167 | 25 | 32 | 3.5 | 4.0 |
| Table, mean buyer by country | 150,132 | 150,132 | 25 | 25 | 3.2 | 3.1 |
| Table, ten clients | 150,132 | 150,167 | 25 | 32 | 3.2 | 4.0 |
| Table, clients above an amount | 150,132 | 150,167 | 25 | 32 | 3.3 | 4.9 |
| Table, per client by country | 100,055 | 100,129 | 11 | 25 | 3.2 | 3.8 |
| Card, clients | 50,036 | 163 | 7 | 32 | 1.7 | 3.1 |
| Table, ten best products as a measure | 23,749 | 23,749 | 88 | 88 | 8.3 | 8.1 |
| Table, web by category | 18,224 | 18,224 | 39 | 39 | 4.5 | 4.5 |
| Matrix, category by year | 15,192 | 15,192 | 53 | 53 | 5.4 | 5.4 |
| Matrix, brands by year, two measures | 15,192 | 15,192 | 53 | 53 | 7.4 | 6.2 |
| Table, five measures by category | 10,208 | 10,208 | 39 | 39 | 4.1 | 3.8 |
| Table, rank of the categories | 10,208 | 10,208 | 39 | 40 | 3.2 | 3.1 |
| Card, last year | 8,990 | 8,990 | 46 | 46 | 5.5 | 5.3 |
| Line, last year by month | 8,990 | 8,990 | 46 | 46 | 5.8 | 5.4 |
| Table, to date by month | 8,990 | 8,990 | 47 | 46 | 5.3 | 5.5 |
| Table, rolling three months | 8,990 | 8,990 | 46 | 46 | 6.4 | 5.5 |
| Table, running total by year | 8,990 | 8,990 | 46 | 46 | 5.3 | 5.7 |
| Table, turnover by category | 6,136 | 6,136 | 25 | 25 | 2.7 | 2.7 |
| Table, by category and brand | 6,136 | 6,136 | 25 | 25 | 2.8 | 2.7 |
| Table, large orders by category | 6,136 | 6,136 | 25 | 25 | 2.0 | 2.1 |
| Table, ten products | 6,136 | 6,136 | 25 | 25 | 2.8 | 2.7 |
| Table, listed price | 6,136 | 6,136 | 25 | 25 | 2.1 | 2.1 |
| Slicer, years | 6,020 | 6,020 | 35 | 35 | 4.3 | 4.2 |
| Table, shipped by year | 4,594 | 4,594 | 48 | 48 | 10.1 | 7.6 |
| Line, turnover by month | 4,505 | 4,505 | 25 | 25 | 3.0 | 3.0 |
| Line, turnover by day | 4,505 | 4,505 | 25 | 27 | 3.1 | 3.0 |
| Card, turnover of a year | 3,427 | 3,427 | 29 | 29 | 3.1 | 3.0 |
| Bars, zones of a year | 2,893 | 2,893 | 57 | 57 | 4.4 | 5.0 |
| Slicer, zones with sales | 749 | 749 | 26 | 26 | 1.5 | 1.5 |
| Card, turnover of a zone | 639 | 639 | 39 | 39 | 2.5 | 2.5 |
| Slicer, categories | 53 | 53 | 7 | 7 | 0.0 | 0.0 |
| Slicer, channels | 41 | 41 | 7 | 7 | 2.7 | 2.5 |
| Table, reasons | 40 | 40 | 7 | 7 | 0.7 | 0.7 |
| Card, turnover | 37 | 37 | 7 | 7 | 1.2 | 1.2 |
| Card, orders | 37 | 37 | 7 | 7 | 0.8 | 0.7 |
| Card, unit price | 37 | 37 | 7 | 7 | 1.6 | 1.5 |
| **All** | 398,461,842 | 43,025,065 | 1,750 | 3,182 | 633.3 | 463.9 |

## Refused before, answered now

At the default limit of a million rows, over three million sales, 50,000 clients and four years of days, on PostgreSQL 16 and MariaDB 10.11 (Linux, 4 cores, BIcraft's test build, one run each). The database now counts or groups them
([distinct counts](../formats/model-objects.md#distinct-counts-at-the-source-g1096-2026-12-29), [dates by period](../formats/model-objects.md#dates-grouped-by-period-g238-2026-12-31)):

| Visual | PostgreSQL before | now, seconds | MariaDB before | now, seconds |
|---|---|---|---|---|
| Table, clients last year (by year, with the total) | no answer | 1.6 | no answer | 6.3 |
| Table, pairs by year | no answer | 2.2 | not taken | 34.6 |
| Table, last year by client | no answer | 3.4 | not taken | 47.5 |
| Table, growth by client in a year | no answer | 3.6 | not taken | 35.4 |
| Table, years of the ten best clients | 1.4 | 1.3 | no answer | 4.1 |
| Table, clients by category | 2.8 | 2.1 | 28.8 | 7.1 |
| Matrix, clients by category and year | 2.7 | 2.8 | 49.9 | 13.9 |

The last year and the growth by client were added to the sixty-seven of the tables above, which were not measured again.

Over three million sales on the same two servers, at the default limit of a million rows, what had no answer before (the last three were answered, and are here for their many cells):

| Visual | PostgreSQL, rows | seconds | MariaDB, rows | seconds |
|---|---|---|---|---|
| Table, median order by category | 127,287 | 2.4 | not taken | |
| Card, day basket (the mean total of a client's day) | 104,414 | 3.0 | 104,403 | 33.9 |
| Table, day basket by year | 107,344 | 3.0 | 107,333 | 48.0 |
| Card, client days (the pairs of a client and a day) | 31 | 2.4 | 36 | 32.5 |
| Table, bonus by category (of each client whose total is above an amount) | 726,280 | 3.9 | not taken | |
| Table, growth by client | 310,256 | 3.1 | not taken | |
| Table, unit price by client and category | 722,280 | 5.1 | not taken | |

## Under a role

The same sixty-seven visuals on the PostgreSQL of above, each asked alone as a reader held to one kind of role (View as), before and after
[G1152](../history/gaps-done.md#g1152-what-a-visual-under-a-role-still-reads-rows-for-2026-12-29-closed-2027-01-01); [how](../formats/model-objects.md#groups-under-a-role-2026-12-29). Rows are PostgreSQL's own count.

**Before**, a visual read every row the role keeps, of every table the roles restrict, whatever it showed: the same number for each, measured on the five visuals whose name starts with "Card, turnover" (eleven visuals
for the first role, two for the last). **Now** it brings what it asks, the keys of the role among it.

| Role | Rows before, each visual | Rows now: median | mean | most | Visuals still read as rows | Seconds before, median | now, median | now, longest |
|---|---|---|---|---|---|---|---|---|
| `Product[Category] = "Category 7"` | 1,638,425 | 8,761 | 53,151 | 990,959 | 0 | 7.4 | 1.1 | 4.4 |
| `Customer[Country] = "Country 7"` (1,667 clients) | 3,345,529 | 17,450 | 63,033 | 454,904 | 5 | 10.6 | 1.4 | 4.7 |
| `Calendar[Year] = 2024` | 3,739,932 | 10,843 | 271,196 | 3,740,634 | 2 | 12.9 | 1.5 | 13.6 |
| `Store[Zone] = USERPRINCIPALNAME()` | 4,341,541 | 15,905 | 123,202 | 1,820,849 | 2 | 13.4 | 1.4 | 5.7 |
| `Store[Id] = LOOKUPVALUE(…)`, a value of the budget | 2,663,187 | 28,283 | 128,393 | 2,584,139 | 19 | 8.2 | 0.8 | 6.8 |
| `Sales[StoreId] = 7`, the stores filtered by their sales for the roles too | 2,663,733 | 16,322 | 80,486 | 2,582,401 | 9 | 8.7 | 1.1 | 3.9 |
| Two roles: one category; one brand and one zone | 1,710,576 | 9,367 | 54,804 | 1,020,212 | 0 | 8.1 | 1.4 | 5.7 |
| `Sales[Channel] = "Web"`, the stores filtered as above | 4,770,423 | 16,695 | 149,589 | 1,838,315 | 3 | 18.2 | 2.1 | 5.8 |
| `Product[Category] <> "Category 7"` | 12,082,500 | 19,806 | 222,227 | 9,338,046 | 0 | 48.6 | 3.2 | 19.8 |

**More kinds of roles (2026-12-31).** The same visuals over one million sales on a PostgreSQL 16 of the same machine (4 cores), before and after the branch
`claude/roles-at-speed`; "before" is measured on three cards, and is the same number for each visual:

| Role | Rows before, each visual | Rows now: median | mean | most | Visuals still read as rows | Seconds before | now, median | now, longest |
|---|---|---|---|---|---|---|---|---|
| `Customer[Segment] IN {"S1", "S2"}` (20,000 clients, more than a statement names) | 1,324,614 | 28,782 | 69,752 | 432,952 | 5 | 4.4 | 0.4 | 2.8 |
| `LEFT(Sales[Channel], 1) = "W"` | 575,475 | 8,782 | 40,677 | 179,609 | 8 | 2.2 | 0.4 | 1.6 |
| `Sales[Price] > 19.5` (a double) | 1,350,414 | 8,777 | 96,794 | 976,009 | 4 | 5.2 | 0.5 | 3.2 |
| `ROUND([Turnover] / 1000, 0) > 1200` on the products (2027-01-02, 79 visuals) | 1,358,177 | 20,027 | 80,799 | 653,278 | 3 | 2.7 | 0.9 | 3.8 |
| `SUMX(VALUES(Calendar[Year]), [Turnover]) > 2000000` on the products (the same) | 1,364,021 | 30,294 | 69,663 | 271,773 | 3 | 2.7 | 0.8 | 2.6 |

A visual read as rows here brings those of the columns it reads that its filters keep, not the table's: the source would send about as many groups as rows, mostly under the roles that keep few
sales. The two errors of `Calendar[Year]` are the shipped quantities: a measure may not activate a relationship to a table that a role restricts, and every row is still read to say so.
The clients of last year are the most rows of most roles, as without one.

The values are those of the rows kept, for each of the fourteen roles and each visual, on a small shop of 200,000 sales (`BICRAFT_DQ_VISUALS_CHECK=1`).

```sh
BICRAFT_DQ_VISUALS_ROLE=category cargo test -p bicraft-engine --lib visuals_ask_for_their_groups -- --nocapture   # the names are SHOP_ROLES
BICRAFT_DQ_VISUALS_OVER_ROWS=1 BICRAFT_DQ_VISUALS_ROLE=category …                                                 # as before
```
