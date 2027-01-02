# SQL over local SQLite and DuckDB files (as implemented)

Status: implemented 2026-12-17 (G161, G164). BIcraft runs a small subset of `SELECT` itself for
the views of SQLite and DuckDB database files (the Navigator's `Data` of a view) and for
`Odbc.Query` over those files, with one parser and one evaluator
(`crates/data/src/m/local_sql/`) and each engine's own rules where the two differ. SQL outside the
subset is refused with an error naming the construct; it is never run approximately.

**Sources.** Public documentation only: SQLite's SQL language pages on sqlite.org (*SELECT*
`lang_select.html`, *expressions* `lang_expr.html`: operators, precedence, `LIKE`, `BETWEEN`, `IN`,
`CASE`, `CAST`; *Datatypes In SQLite* `datatype3.html`: storage classes, affinity, §4.2 the
affinity of comparisons, §4.1 sort order; *core functions* `lang_corefunc.html` and *aggregate
functions* `lang_aggfunc.html`: `substr`, `round`, `sum` and its Kahan-Babuska-Neumaier summation;
*expressions* "Subquery expressions" and "Correlated subqueries", *WITH clause* `lang_with.html`,
*Window Functions* `windowfunctions.html`: built-in window functions, frames and their default)
and DuckDB's documentation on duckdb.org (*SELECT*, *ORDER BY* with its `NULLS LAST` default,
*expressions*, *typecasting* and implicit casts, *numeric types* and literal types, *text
functions*, *aggregate functions*, *pattern matching*, *subqueries*, *WITH clause*, *window
functions*). Where the pages leave a detail open (`substr` with a start of 0, `round`'s
digits, the order of a sum's additions), the rule below is the one the engines' answers show. The
answers the real engines give are the tests' reference: SQLite itself (the `rusqlite` dev
dependency, its bundled SQLite) answers every SQLite test query at test time; DuckDB v1.5.6's
command-line shell answered the DuckDB test queries once, recorded as our own data next to the
fixture (`crates/duckdb/tests/fixtures/localsql-answers.json`, *Tests* below). For `INTERVAL`
arithmetic, DuckDB's own source (MIT licence, release v1.5.6, `src/common/types/interval.cpp`,
`Interval::Add`) was read as documentation of the order in which an interval's parts apply, as
[duckdb.md](duckdb.md) reads it for the file format; no code is ported.

## Syntax

One statement, one trailing `;` allowed, `--` and `/* */` comments:

| Construct | Notes |
|---|---|
| `SELECT [DISTINCT \| ALL]` | `*`, `t.*`, expressions with `[AS] alias` |
| `WITH [RECURSIVE] name [(columns)] AS [[NOT] MATERIALIZED] (query), …` | before any query, a subquery's or a view's too ([WITH](#with)) |
| `FROM table [[AS] alias]` | a table, a view or a `WITH` name, `schema.name` allowed (SQLite: `main` only) |
| `FROM (query) [[AS] alias]` | a subquery in `FROM`, in joins too ([Subqueries](#subqueries)) |
| `[INNER] JOIN … ON`, `LEFT [OUTER] JOIN … ON` | any number, evaluated left to right |
| `JOIN … USING (a, …)` | the columns equal on both sides; the bare name and `*` give the left side's, the right side's only with its table (`o.id`, `o.*`); with several tables on the left SQLite takes the first that has the column, DuckDB refuses the ambiguity (2026-12-23) |
| `WHERE`, `GROUP BY`, `HAVING` | `GROUP BY` takes expressions, result positions (`GROUP BY 1`) and result aliases; DuckDB's `GROUP BY ALL`, every result expression without an aggregate (2026-12-23) |
| `RIGHT` and `FULL [OUTER] JOIN` | the rows of the right alone come last. With `USING` the bare name and `*` give the value of the side that has one; the left table's own column (`p.id`, `p.*`) is refused, and so in DuckDB are columns of two types (2026-12-31) |
| `NATURAL [LEFT \| RIGHT \| FULL] JOIN` | by the columns both sides have; without any, SQLite joins every row and DuckDB refuses (2026-12-31) |
| `WINDOW w AS (…)`, `OVER w`, `OVER (w ORDER BY …)` | a window may be made from one named before it, which has no frame (2026-12-31) |
| `GROUPS` frames; `EXCLUDE CURRENT ROW`, `GROUP`, `TIES`, `NO OTHERS` | with an `ORDER BY` for `GROUPS` (2026-12-31) |
| Comma joins and `CROSS JOIN` | every row with every row, `WHERE` choosing (2026-12-23) |
| SQLite's `iif(a, b, c)`, DuckDB's `if(a, b, c)` | read as `CASE WHEN a THEN b ELSE c END` (2026-12-23) |
| DuckDB's `FROM t`, `FROM t SELECT …` | the `FROM` first, `*` when there is no list (2026-12-23) |
| DuckDB's `database.schema.table`, `CREATE OR REPLACE VIEW`, a view naming its first columns only | as people type views, which DuckDB records as typed ([duckdb.md](duckdb.md#as-a-data-source); 2026-12-23) |
| `UNION [ALL]`, `INTERSECT`, `EXCEPT`; DuckDB's `INTERSECT ALL`, `EXCEPT ALL` | parts in parentheses too, as DuckDB records views ([Set operators](#set-operators); 2026-12-23) |
| DuckDB's `UNION [ALL] BY NAME` | the columns put together by their names, letter case aside, those of the first part first; NULL where a part has none; each name once in a part |
| DuckDB's `QUALIFY` | a condition on window functions, which may name the results; not in an aggregate query (2026-12-23) |
| DuckDB's `* EXCLUDE (a, b)`, `t.* EXCLUDE a` | an error when a name is not a column (2026-12-23) |
| DuckDB's `* REPLACE (expr AS a)`, `* RENAME (a AS b)` | in this order after `EXCLUDE`; the column keeps its place, a replaced one the name as written in the list; refused: `REPLACE` of a name two tables of the query have |
| DuckDB's `ORDER BY ALL [DESC] [NULLS …]` | every result column, left to right (2026-12-23) |
| SQLite's `x COLLATE name` | `BINARY`, `NOCASE`, `RTRIM` ([Collations](#collations); 2026-12-23) |
| `ORDER BY … [ASC \| DESC] [NULLS FIRST \| LAST]` | expressions, result positions, result names |
| `LIMIT n [OFFSET m]`, `OFFSET m` | literal integers; SQLite reads a negative `LIMIT` as no limit, and `LIMIT m, n` as `LIMIT n OFFSET m` |
| Operators | `+ - * / %`, DuckDB's `//`, `\|\|`, `= == != <> < <= > >=`, `AND OR NOT`, `IS [NOT] NULL`, `[NOT] IN (list)`, `[NOT] IN (query)`, `[NOT] EXISTS (query)`, `(query)` as a value, `[NOT] BETWEEN`, `[NOT] LIKE … [ESCAPE 'c']`, DuckDB's `[NOT] ILIKE` and `~~ !~~ ~~* !~~*`, unary `-` and `+` |
| `CASE [x] WHEN … THEN … [ELSE …] END` | both forms |
| `CAST(x AS type)`, DuckDB's `x::type` | SQLite: any type name, by its affinity; DuckDB: `TINYINT`, `SMALLINT`, `INTEGER`, `BIGINT`, `HUGEINT`, `DOUBLE`, `VARCHAR`, `BOOLEAN`, `DECIMAL(p,s)`, `DATE`, `TIME`, `TIMESTAMP`, `INTERVAL` |
| Aggregates | `COUNT(*)`, `COUNT(x)`, `SUM`, `AVG`, `MIN`, `MAX` (DuckDB's `count_star()` too), `GROUP_CONCAT`, `STRING_AGG`, DuckDB's `LISTAGG` and `MEDIAN`, SQLite's `TOTAL`; `f(DISTINCT x)`, `f(x ORDER BY y)`, `f(x) FILTER (WHERE …)` ([Aggregates](#aggregates); 2026-12-23) |
| Window functions | `ROW_NUMBER`, `RANK`, `DENSE_RANK`, `NTILE`, `LAG`, `LEAD`, `FIRST_VALUE`, `LAST_VALUE` and the aggregates, with `OVER ([PARTITION BY …] [ORDER BY …] [frame])` ([Window functions](#window-functions)) |
| Scalar functions | `LOWER`, `UPPER`, `LENGTH`, `SUBSTR` / `SUBSTRING`, `ABS`, `ROUND`, `COALESCE`, `IFNULL`, `NULLIF`; stage 3: `TRIM`, `LTRIM`, `RTRIM`, `REPLACE`, `INSTR`, `CONCAT`, `SIGN`, SQLite's `MAX`/`MIN` of several values, `TYPEOF`, `date`, `time`, `datetime`, `strftime`, DuckDB's `STRPOS`, `FLOOR`, `CEIL` / `CEILING`, `GREATEST`, `LEAST`, `date_trunc`, `year`, `month`, `day`, `strftime` ([Functions](#functions)) |
| Literals | numbers, `'text'`, `NULL`, `TRUE`, `FALSE`; DuckDB's `DATE '…'`, `TIME '…'`, `TIMESTAMP '…'` (a `CAST` of the text) and `INTERVAL` ([INTERVAL arithmetic](#interval-arithmetic)) |

Refused by name: other statements, a query that names itself otherwise than [WITH](#with) says,
SQLite's `EXCEPT ALL` and `INTERSECT ALL` (no such syntax there), `LATERAL`, a subquery of more than one column in `IN` or as a value, row
values, a correlated subquery in an aggregate query's result or `HAVING`, window functions outside
the result, `ORDER BY` and `QUALIFY` of a query without aggregates, `RANGE` frames with offsets,
`IGNORE NULLS`, `DISTINCT` and `ORDER BY` inside an aggregate over a window, `GROUP BY ALL` in
SQLite or over `*`, `COLLATE` in DuckDB, an `ESCAPE` that is not one character written there, `GLOB`, `REGEXP`, `IS`
other than `IS [NOT] NULL`, parameters, table functions, other functions and casts, blob and escaped
string literals, typed literals in SQLite, and, in an aggregate query, a column neither
grouped nor aggregated (SQLite would take it from an arbitrary row). A DuckDB `Odbc.Query` result
column without `AS` that holds a number with an exponent or another
construct whose printing is not listed in [Names](#names) is refused naming it; a view's columns
take the names DuckDB recorded for the view.

### Set operators

SQLite runs `UNION`, `UNION ALL`, `INTERSECT` and `EXCEPT` from left to right (*SELECT*, "Compound
Select Statements"); in DuckDB `INTERSECT` goes before the others. All but `ALL` give each row once,
NULLs equal to each other; DuckDB's `INTERSECT ALL` and `EXCEPT ALL` count the copies. In DuckDB each
column takes the common type of its parts (as CASE does; integers the widest), before rows are
compared; in SQLite values keep their classes, `1` equals `1.0`, and text compares by the collation
of the first part that has one. As SQLite answers: a statement with any of these operators but
`UNION ALL` gives its rows sorted by every column before its `ORDER BY`, and of equal rows written
differently `UNION` keeps the right side's (`1 UNION 1.0` is 1.0), the others the left side's.
`ORDER BY` takes result columns (a name of the first part, a position), not other expressions.

### Aggregates

`f(DISTINCT x)` takes each value once (by its collation in SQLite); `f(x ORDER BY y, …)` takes the
rows in that order (with `DISTINCT`, only its own argument); `FILTER (WHERE c)` takes the rows where
`c` is true, over a window too. `GROUP_CONCAT(x [, separator])` and `STRING_AGG` join the texts of
the values that are not NULL, a comma by default, NULL when there are none, in the rows' order
without an `ORDER BY`. In SQLite the separator is each row's own, put before its value, none for a
NULL one, and is not allowed with `DISTINCT`; `STRING_AGG` needs one. In DuckDB it is a text in
quotes, and DOUBLE and FLOAT values are refused (their text is not reproduced).

SQLite's `TOTAL(x)` is its `SUM` as a REAL, 0.0 when there is nothing to add, and past 64 bits too. DuckDB's
`MEDIAN(x)` is the middle value, NULLs left out, NULL when there is none. Of an even number of values: halfway between
the two in the middle, a DOUBLE for integers; for a DECIMAL at its own scale, rounded down (`-3.01` and `-3.02` give
`-3.02`). Dates and timestamps give a TIMESTAMP. Refused: the median of texts, which DuckDB answers, and `MEDIAN` over a window.

SQLite gives groups in the order of their `GROUP BY`. When a `GROUP BY` puts together values written
differently (`a` and `A` by NOCASE, `1` and `1.0`) the group shows the first; beside a `MIN` or
`MAX`, SQLite shows the row of that value, which BIcraft refuses.

### Collations

SQLite compares text by a collation (`datatype3.html` §7): `BINARY`, its bytes; `NOCASE`, ASCII
letters without their case; `RTRIM`, spaces at the end left out. BIcraft follows them since
2026-12-23 (`local_sql/collate.rs`; before, a query comparing a collated column was refused). A
comparison takes the `COLLATE` written in its left side, else in its right side, else the collation
of the column on its left, else of the one on its right (`CAST` and unary `+` keep a column's; any
other expression has none). `x IN (list)` takes `x`'s; `x IN (query)` and `BETWEEN` compare as `=`,
`>=` and `<=` do; `MIN`, `MAX`, `NULLIF` the first of their arguments that has one. `ORDER BY`,
`GROUP BY`, `DISTINCT`, `PARTITION BY`, `USING` and the set operators go by it too, and a column of a
view or a subquery keeps the one of its expression. `LIKE`, `INSTR` and `REPLACE` do not. A column
whose collation the application defined itself (any other name), or a DuckDB column that declares
one (`VARCHAR COLLATE NOCASE`), is refused where it would be compared, sorted or grouped; reading it
runs.

Precedence, lowest first. SQLite: `OR`; `AND`; `NOT`; `= == != <> IS IN LIKE BETWEEN`;
`< <= > >=`; `+ -`; `* / %`; `||`; unary; `COLLATE`. DuckDB (PostgreSQL's grammar): `OR`; `AND`; `NOT`; `IS`;
comparisons; `BETWEEN IN LIKE ILIKE`; `||`; `+ -`; `* / % //`; unary `-`; `::`. So
`'a' || 1 + 2` is `'a1' + 2` (2) in SQLite and `'a' || 3` (`a3`) in DuckDB.

## Subqueries

A subquery is a query in parentheses: as a value, after `IN` and `EXISTS`, and in `FROM`.

| Rule | SQLite | DuckDB |
|---|---|---|
| `(query)` as a value | one column, else an error; no row gives NULL; more than one row: the first (*expressions*, "Subquery expressions") | one column, else an error; no row gives NULL; more than one row is an error (DuckDB 1.3 and later; seen in v1.5.6's answers) |
| its class and type | the value's storage class; in a comparison, the affinity of its result column (as `x = y` with `y` that column) | the result column's type |
| `x [NOT] IN (query)` | one column; compared as `x = y` with `y` the column, affinities included (datatype3 §4.2); a hit is true; else NULL when `x` is NULL or the column holds a NULL, else false; an empty result is false (`NOT IN` true) even for a NULL `x` | the same, with the types `x = y` accepts |
| `[NOT] EXISTS (query)` | INTEGER 1 or 0 | BOOLEAN |
| `FROM (query) [AS] alias` | its columns keep their names and affinities | its columns keep their names and types |

A subquery's names are looked up in its own `FROM` first, then in the enclosing queries' `FROM`,
innermost first (a *correlated* subquery). A correlated subquery runs again for each row of the
query that holds it; one that names nothing outside itself runs once. A view never sees the
names of the query that names it. Every row a subquery reads, joins, filters or sorts spends
steps of the evaluation's budget, so a correlated subquery over many rows stops at the step
budget (an error naming it), never a hang; subqueries nest within the parser's 64 levels.

## WITH

`WITH name [(columns)] AS (query)`, several separated by commas, before a query (the statement's,
a view's, a subquery's). Each name is seen by the queries after it in the same `WITH`, by the
query's body and by its subqueries, and hides a table or view of the same name; the column list
renames its columns. Each `WITH` query runs at most once per run of the query that holds it, when
it is first named; one never named never runs. `MATERIALIZED` and `NOT MATERIALIZED` (hints in
both engines) are accepted and change nothing. Refused: a name its own query
names in DuckDB without `RECURSIVE` (the table of that name there), two names alike in one `WITH`. The nesting of queries in queries (views, subqueries, `WITH` queries) is bounded at 32
levels at run time.

**A query that names itself** (`WITH RECURSIVE`; SQLite does not ask for the word). Its parts before the last are run
once. The last, after `UNION` or `UNION ALL`, is run over the rows the turn before gave, until a turn gives none; `UNION`
drops a row met before. The last part reads the name once, in its own `FROM`, and has no `DISTINCT`, group, aggregate or
window: a turn is then the same row by row, as SQLite runs it, or at once, as DuckDB does. In SQLite a `LIMIT` and `OFFSET`
of the query stop it, and may be the only end it has; DuckDB allows none. In DuckDB the columns have the types of the first
parts: integers are cast to them (an error when they do not fit); a DECIMAL column, and one whose types differ, are
refused, for DuckDB casts to a width BIcraft does not know. Every turn that goes on adds a row, so a query without an
end stops at the caps on rows and steps. Code: `local_sql/recursive.rs`.

## Window functions

`f(…) OVER ([PARTITION BY e, …] [ORDER BY e [ASC|DESC] [NULLS FIRST|LAST], …] [frame])` in the
result columns and `ORDER BY` of a query without `GROUP BY` or aggregates. The rows after `WHERE`
are split by the `PARTITION BY` values and each partition sorted by the window's `ORDER BY`
(stable: ties keep the rows' order); *peers* are rows whose `ORDER BY` values are equal.

| Function | Value (both engines) | Type: SQLite / DuckDB |
|---|---|---|
| `ROW_NUMBER()` | the row's position in its partition, from 1 | INTEGER / BIGINT |
| `RANK()` | the position of the row's first peer | INTEGER / BIGINT |
| `DENSE_RANK()` | the number of distinct peer groups up to the row's | INTEGER / BIGINT |
| `NTILE(n)` | the partition cut in `n` groups as even as can be, the first ones one row larger; `n` must be a positive integer (an error otherwise) | INTEGER / BIGINT |
| `LAG(x [, k [, default]])`, `LEAD(…)` | `x` on the row `k` (1 when left out) before or after in the partition, else `default` (NULL when left out); `k` must not be negative | the value's / the type `x` and `default` share |
| `FIRST_VALUE(x)`, `LAST_VALUE(x)` | `x` on the frame's first or last row; NULL for an empty frame | the value's / `x`'s |
| `COUNT(*)`, `COUNT(x)`, `SUM`, `AVG`, `MIN`, `MAX` | the aggregate over the frame's rows, by the rules of *Dialects* | as the aggregate |

The frame of the aggregates, `FIRST_VALUE` and `LAST_VALUE` (the other functions ignore it). With
no frame written it is, with an `ORDER BY`, the partition's rows up to the row's last peer
(`RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW`) and, without, the whole partition; both
engines document that default. Written frames: `ROWS BETWEEN a AND b` or `ROWS a` (to `CURRENT
ROW`), each bound `UNBOUNDED PRECEDING`, `n PRECEDING`, `CURRENT ROW`, `n FOLLOWING` or `UNBOUNDED
FOLLOWING` with `n` a literal non-negative integer, a start after the end giving an empty frame;
and `RANGE` with `UNBOUNDED PRECEDING`, `CURRENT ROW` (the row's peers) and `UNBOUNDED FOLLOWING`
as bounds. Sums the engines compute in an order BIcraft does not reproduce are refused when they
are not exact: in SQLite, `SUM` and `AVG` of values other than integers (REAL, or text and blobs
read as numbers) over a frame whose start moves (SQLite takes leaving rows off its running sum by
subtraction); in DuckDB, `SUM` and `AVG` of DOUBLE and
FLOAT values in any window. DuckDB v1.5.6's answers show why: over frames of a few rows its
window sums are the plain row-order sums, but over a partition of 3,000 doubles its running sums
and its sum over the whole partition differ from row-order addition (and from its own `SUM`
without a window) in the last digits, so its order of additions is not one BIcraft can
reproduce. Integers and decimals are exact either way.

Rows come out in the order of the query's `ORDER BY`. Without one, a query whose window
functions share one `PARTITION BY` and `ORDER BY` gives its rows sorted by them, as SQLite gives
them (DuckDB's order is then unspecified); windows of different specifications with no `ORDER BY`
give the rows sorted by the first window's.

`SEMI`, `ANTI`, `ASOF` and `POSITIONAL` joins are refused by name (DuckDB); before 2026-12-23 the word was
read as the alias of the table before it, and the join as an inner one.

## Names

A view is expanded where it is named (at most 16 levels deep, 256 expansions per statement); an
unqualified name in a DuckDB view is looked up in the view's schema, then in `main`. A result
column is named by its alias, else by the column it passes through (as the table declares it),
else, in SQLite, by the expression's text as written (`a+1`, `sum( age )`, comments included),
and in DuckDB by the expression printed back as DuckDB v1.5.6 prints it (its answers to
`localsql-queries3.sql` and `DESCRIBE`):

| Expression | DuckDB's name |
|---|---|
| a column `c`, `t.c` (inside an expression) | as written, case kept, quotes dropped; in double quotes (`""` for `"`) when it is not an ASCII identifier (letters, digits, `_`, no digit first) or is one of DuckDB's 489 keywords (`duckdb_keywords()`, every category: `"name"`, `"year"`, `"select"`) |
| an integer literal | its value (`00012` is `12`); negated, `-12` (`-0` is `0`) |
| a decimal literal | as written (`1.50`, `.5`); negated, `-1.50`; refused: `5.`, a negated zero, an exponent (DuckDB prints the DOUBLE) |
| `'text'`, `NULL`, `TRUE`, `FALSE` | `'text'` (`''` for `'`), `NULL`, `CAST('t' AS BOOLEAN)`, `CAST('f' AS BOOLEAN)` |
| `-x`, `+x` | `-(x)`, `+(x)`; a sign before a sign refused |
| `a op b` | `(a op b)`, with `<>` as `!=` and `==` as `=`; `LIKE`, `NOT LIKE`, `ILIKE`, `NOT ILIKE` as `~~`, `!~~`, `~~*`, `!~~*` |
| `a AND b AND c`, `OR` alike | flat: `(a AND b AND c)` |
| `NOT x`, `x IS [NOT] NULL` | `(NOT x)`, `(x IS NULL)`, `(x IS NOT NULL)`; `NOT` of a comparison is the comparison turned round: `NOT a = b` as `(a != b)`, `NOT a < b` as `(a >= b)`, `NOT (a IN (1))` as `(a NOT IN (1))` |
| `x [NOT] IN (a, b)` | `(x IN (a, b))`, `(x NOT IN (a, b))` |
| `x [NOT] BETWEEN a AND b` | `(x BETWEEN a AND b)`, `(NOT (x BETWEEN a AND b))` |
| `CASE WHEN c THEN v … [ELSE e] END` | `CASE  WHEN (c) THEN (v) … ELSE e END` (two spaces, `ELSE NULL` when left out); `CASE x WHEN y` as `WHEN ((x = y))` |
| `CAST(x AS t)`, `x::t` | `CAST(x AS t)` with `t` as DuckDB prints it: `INTEGER`, `BIGINT`, `SMALLINT`, `"TINYINT"`, `"HUGEINT"`, `"DOUBLE"`, `VARCHAR`, `BOOLEAN`, `"DATE"`, `DECIMAL`, `DECIMAL(p)`, `DECIMAL(p, s)` (synonyms by their canonical name) |
| `f(DISTINCT x ORDER BY y DESC) FILTER (WHERE c)` | the same, `ASC` and `NULLS …` only as written: `count(DISTINCT city) FILTER (WHERE (id > 1))` |
| `DATE 'text'`, `TIMESTAMP 'text'` | `CAST('text' AS "DATE")`, `CAST('text' AS TIMESTAMP)` |
| `INTERVAL n unit` | the function DuckDB makes of it: `to_days(CAST(trunc(CAST(n AS DOUBLE)) AS INTEGER))` (`to_millennia`, `to_centuries`, `to_decades`, `to_years`, `to_quarters`, `to_months`, `to_weeks` alike), `AS BIGINT` for `to_hours`, `to_minutes` and `to_microseconds`, `to_seconds(CAST(n AS DOUBLE))` and `to_milliseconds` alike; `INTERVAL 'text'` as `CAST('text' AS INTERVAL)` |
| functions | `name(arg, …)`, the name lower-cased, except `COALESCE` (also for `IFNULL`), `"nullif"`, `"replace"`, `"year"`, `"month"`, `"day"`, `"hour"`, `"quarter"`, `"left"` and the like (DuckDB's keywords), `main.date_part('year', x)` for `EXTRACT`, `main.like_escape(x, p, 'c')` for `LIKE … ESCAPE`, `main."substring"`, `main."trim"` and `count_star()` for `COUNT(*)` |
| `f(x) OVER (…)` | `f(x) OVER (PARTITION BY a ORDER BY b DESC frame)`: `ASC` and `NULLS …` only as written, `count()` for `COUNT(*)`, the default frame left out, a `RANGE` frame over everything as `ROWS`, a window named in `WINDOW` written out |
| `(query)`, `EXISTS (query)` | the query printed whole in parentheses: keywords in capitals, `INNER JOIN … ON ((…))`, conditions in parentheses |
| `x IN (query)`, `x NOT IN (query)` | `(x = ANY(query))`, `(NOT (x = ANY(query)))` |

The rows of windows and queries were checked with `localsql-queries10.sql`; one in a `*` that changes
several columns is refused. A SQLite view's column list
renames its columns; a DuckDB view's columns are named as DuckDB recorded them. Two result
columns with one name are an error (M tables need distinct names).

## Functions

Stage 3 (2026-12-17) adds the functions below, from sqlite.org's *core functions*, *math
functions* and *date and time functions* pages and duckdb.org's *text functions*, *numeric
functions*, *date functions*, *timestamp functions* and *date format* pages; each case in the
tests agrees with SQLite itself or with DuckDB v1.5.6's recorded answers. A NULL argument gives
NULL unless the row says otherwise.

| Function | SQLite | DuckDB |
|---|---|---|
| `TRIM(s [, chars])`, `LTRIM`, `RTRIM` | the characters of `chars` (a space when left out) taken off both ends, the start or the end; an integer is read as its text | VARCHAR arguments only |
| `REPLACE(s, from, to)` | every `from` replaced; an empty `from` changes nothing | the same, VARCHAR only |
| `INSTR(s, t)` | the 1-based character position of `t`, 0 when absent, 1 for an empty `t`; of two blobs, the byte position | `INSTR` and `STRPOS`, as BIGINT |
| `CONCAT(x, …)` | the texts of the arguments that are not NULL; `''` when all are | the same, each argument as `CAST(x AS VARCHAR)`; DOUBLE, FLOAT and timestamps refused |
| `SIGN(x)` | INTEGER -1, 0 or 1; NULL for text that is not a number throughout | TINYINT |
| `FLOOR(x)`, `CEIL(x)`, `CEILING(x)` | refused: SQLite builds include its math functions only on request, and the build the tests use has none | an integer or a DOUBLE gives a DOUBLE; a `DECIMAL(p,s)` gives a `DECIMAL(p,0)` |
| `MAX(a, b, …)`, `MIN(…)` (SQLite) | the largest or smallest by SQLite's order (NULL < numbers < text < blobs); NULL when an argument is NULL; of equal values, `MAX` keeps the first and `MIN` takes the last (`min(1.0, 1)` is the integer 1) | — (`GREATEST`, `LEAST`) |
| `GREATEST(a, …)`, `LEAST(…)` (DuckDB) | — | the arguments in their common type (as `COALESCE`), NULLs skipped, NULL when all are; an integer literal takes the other arguments' integer type when it fits (`greatest(tiny, 1)` is TINYINT); a column's declared integer type counts on the rows where it is NULL too, as DuckDB types the whole result column (`greatest(tiny, 1)` is TINYINT 1 where `tiny` is NULL; checked against DuckDB's answers, `localsql-answers4.json`) |
| `LEFT(s, n)`, `RIGHT(s, n)` (DuckDB) | — | the first or last `n` characters; below 0, all but `-n` |
| `SPLIT_PART(s, separator, n)` (DuckDB) | — | the `n`th piece from 1, from the end below 0, `''` when there is none; an empty separator parts the characters |
| `CONTAINS(s, t)`, `STARTS_WITH` (`PREFIX`), `ENDS_WITH` (`SUFFIX`) (DuckDB) | — | BOOLEAN, letter case counting; VARCHAR only |
| `PRINTF(format, …)`, `FORMAT` (SQLite) | `%d %i %x %X %f %s %%` with the flags `-`, `+`, `0`, a space and `,` (integers), a width and a precision; a real has 16 significant digits, half rounded up; a missing argument is 0 or `''`. Any other conversion is refused by name | refused |
| `TYPEOF(x)` (SQLite) | `'null'`, `'integer'`, `'real'`, `'text'` or `'blob'` | refused |

Dates in SQLite (`date`, `time`, `datetime`, `strftime(format, …)`): the time value is text
`YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS[.fff]]` (or with `T`, or several blanks), or `HH:MM[:SS[.fff]]` on 2000-01-01,
the digits after the third rounded to it, `24:00:00` the next midnight, spaces after it ignored (spaces before it give NULL); a day up to 31 is read in any month and
carries into the next (`2023-02-31` is `2023-03-03`); other text gives NULL. An integer is a
time value only before the `unixepoch` modifier (seconds since 1970). Modifiers, in order:
`±N days`, `hours`, `minutes`, `seconds`, `months`, `years` (whole `N`; `months` and `years`
change the month or year and carry the day: `2024-01-31` `+1 month` is `2024-03-02`), `start of
day`, `start of month`, `start of year`, `weekday N` (the next day that is weekday `N`, 0 for
Sunday, the day itself when it is). A result outside the years 0000 to 9999 is refused (SQLite
prints such years in a form BIcraft does not copy). `julianday(…)` takes the same arguments and gives the days since noon
of November 24th, 4714 BC, as a REAL; `unixepoch(…)` the whole seconds since 1970. `date` gives `YYYY-MM-DD`, `time`
`HH:MM:SS`, `datetime` both. `strftime` formats: `%d %e %f %F %H %I %j %k %l %m %M %p %P %R %s
%S %T %u %U %w %W %Y %%`.

Dates in DuckDB: `year(x)`, `month(x)`, `day(x)` of a DATE or TIMESTAMP as BIGINT;
`date_trunc(part, x)` a TIMESTAMP (from a DATE too) at the start of the `year`, `quarter`,
`month`, `week` (Monday), `day`, `hour`, `minute` or `second`; `strftime(x, format)` with
`%a %A %b %h %B %d %-d %m %-m %y %-y %Y %H %-H %I %-I %M %-M %S %-S %p %f %g %j %-j %u %w %U
%W %%` (names in English). `EXTRACT(part FROM x)`, `date_part(part, x)` and `datepart` give a part as a BIGINT: `year`, `month`,
`day`, `decade`, `century`, `millennium`, `quarter`, `week` (ISO), `isoyear`, `yearweek`, `dow` (Sunday 0), `isodow`
(Monday 1), `doy`, `hour`, `minute`, `second`, `millisecond` and `microsecond` (those of the minute), by any of DuckDB's names for
them, and `epoch`, the seconds since 1970 as a DOUBLE. Those with a name of their own are functions too (`quarter(x)`,
`weekofyear(x)`, `dayofweek(x)`, `epoch_ms(x)`, …). `date_diff(part, a, b)` and `datediff` count the starts of the part
passed from `a` to `b` (`date_diff('year', '2023-12-31', '2024-01-01')` of two dates is 1), but whole weeks of seven days
for `week`. `dayname`, `monthname`, `last_day(x)` (a DATE) and `make_date(y, m, d)`. The part is a text written
there. A text first argument (`year('2024-01-02')`) is an error in DuckDB
and refused.

### INTERVAL arithmetic

DuckDB only. An INTERVAL holds months, days and microseconds apart. It is written `INTERVAL n unit`
(`n` a number, a string of one or a parenthesized expression; the unit `MILLENNIUM`, `CENTURY`,
`DECADE`, `YEAR`, `QUARTER`, `MONTH`, `WEEK`, `DAY`, `HOUR`, `MINUTE`, `SECOND`, `MILLISECOND` or
`MICROSECOND`, singular or plural, `MILLENNIA` and `CENTURIES` included), or `INTERVAL 'text'` with
amounts each followed by its unit, then a time (`'1 month 2 days'`, `'-90 minutes'`,
`'1 day 02:30:00'`). DuckDB drops the fraction of `n` (`INTERVAL '1.5' DAY` is one day) but for
seconds and milliseconds, rounded to the microsecond; in text a fraction counts (`'1.5 days'` is
`1 day 12:00:00`).

| Operation | Gives |
|---|---|
| DATE or TIMESTAMP `+`, `-` INTERVAL, INTERVAL `+` one | TIMESTAMP: the months first, the day clipped to the new month's last (`2017-12-31` minus a quarter is `2017-09-30`), then the days, then the time, carrying past midnight |
| TIMESTAMP `-` TIMESTAMP, or with a DATE on one side | INTERVAL of whole days and a time, both of one sign (`-8769 days -22:00:00`) |
| DATE `-` DATE; DATE `+`, `-` an integer of at most 32 bits | BIGINT days; DATE |
| INTERVAL `+`, `-` INTERVAL, `-` INTERVAL, INTERVAL `*` an integer | INTERVAL, part by part |
| comparing, sorting, `MIN`, `MAX`, `DISTINCT` | 24 hours carried into a day, then 30 days into a month, each toward zero: `'30 days'` equals `'1 month'`, `'1 month -1 day'` does not equal `'29 days'` |
| `CAST AS VARCHAR`, `\|\|`, `CONCAT`, `STRING_AGG` | `1 year 2 months 3 days 04:05:06.5` |

A result column of them loads as an M `duration`, a month counted as 30 days, as an INTERVAL column
of a table does ([duckdb.md](duckdb.md#types)). Months and days are held to 32 bits and microseconds
to 64, as DuckDB holds them; past that, or past the TIMESTAMP range, the statement is an error. An
infinite date stays infinite. Checked against DuckDB v1.5.6's answers (`localsql-answers4.json`,
`localsql-answers7.json`).

Refused by name: an interval with a TIMESTAMPTZ or a TIME, an interval minus a date, `SUM` and `AVG`
of intervals (`SUM` is an error in DuckDB too), an interval times or divided by a number that is not
an integer, `INTERVAL '3'` without a unit, a fraction of weeks or longer units in text, and ISO 8601
forms.

Parts of dates, pieces of texts, `MEDIAN`, `ESCAPE` and `WITH RECURSIVE` follow DuckDB's answers in
`localsql-answers11.json` and SQLite's own at test time.

Refused by name: `now` and the functions and modifiers that read the clock or the machine's time
zone (`CURRENT_DATE`, `now()`, `localtime`, `utc`), Julian day numbers, time zones in time
values (after a blank too), fractional modifier amounts, other modifiers (`auto`, `julianday`, `subsec`, `floor`,
`ceiling`, `±YYYY-MM-DD…`), other `strftime` formats (`%G %g %V` in SQLite, `%c %x %X %z %Z %G %V`
in DuckDB, and `%n`, whose nanoseconds DuckDB v1.5.6 prints followed by stray bytes), other
`date_trunc` parts, and every other function. A text a function builds is held to 16 MiB.

## Values and types

Values keep their engine's classes: SQLite's INTEGER, REAL, TEXT, BLOB and NULL; DuckDB's integer
types (with their widths), FLOAT, DOUBLE, DECIMAL (exact, with its scale), VARCHAR, BLOB, BOOLEAN,
DATE, TIME, TIMESTAMP, TIMESTAMPTZ and INTERVAL. DuckDB's other values (nested values, UUID, ENUM,
TIMESTAMP_NS, ±infinity dates, unreadable columns) pass through unchanged but are refused in any
operation, comparison, grouping or sort.

The result's M type: a column passed through keeps its table's M type (docs/formats/sqlite.md,
docs/formats/duckdb.md *Types*); a computed column is typed by its values (all integers
`Int64.Type`, or the DuckDB integer type's own facet; DuckDB doubles `Double.Type`, decimals
`Decimal.Type`; SQLite reals `number`; text `text`; …), and `any` when they mix classes or are
all NULL. This is BIcraft's choice: the ODBC drivers' column types were not observed.

## Dialects

| Rule | SQLite | DuckDB |
|---|---|---|
| Integer literal | INTEGER (64-bit), REAL when larger | INTEGER, BIGINT or HUGEINT by size; takes the other operand's integer type when it fits (`tinyint + 1` is TINYINT) |
| Literal with a point | REAL | exact DECIMAL (`0.1 + 0.2` is `0.3`); with an exponent DOUBLE |
| `+ - *` on integers | 64-bit; an overflow gives a REAL | in the operands' type (the wider, or a signed type wide enough for a signed and an unsigned one); an overflow is an error |
| `/` | integer division on two integers (toward zero), else REAL; `/ 0` is NULL | always DOUBLE (`7 / 2` is 3.5, `/ 0` infinity); DECIMAL `/` gives DOUBLE |
| `//` | — (refused) | integer division toward zero, `// 0` NULL; integers only |
| `%` | on the operands' integer parts, REAL when either is REAL; `% 0` NULL | remainder with the dividend's sign; `% 0` NULL on integers and decimals, NaN on doubles |
| Text in arithmetic | its leading number (`'12abc' + 0` is 12, `'abc'` 0); a blob's bytes read as text the same way | refused |
| DECIMAL arithmetic | — | `+ - %` at the larger scale, `*` at the sum of the scales, exact; past 38 digits an error |
| Comparison result | INTEGER 1 or 0 | BOOLEAN |
| Comparing classes | affinity first (datatype3 §4.2: a numeric column makes number-like text a number; a TEXT column makes a number text; the values of an `IN` list have none, and the numeric columns of a `UNION` keep one), then NULL < numbers < text < blobs | one type: numbers of any types together, a string literal read as the other side's type (`id = '3'`, `born > '2000-01-01'`); text against a number column is refused |
| Text order | the collation's ([Collations](#collations)), bytes by default | bytes |
| `LIKE` | `%`, `_`; ASCII letters without regard to case | exact; `ILIKE` without regard to case |
| `LIKE … ESCAPE 'c'` | the character after `c` stands for itself; `c` at the end of the pattern matches nothing | the same; `c` at the end is an error once the text reaches it, and `''` is no escape |
| Truth | a number other than 0, text by its leading number | BOOLEAN; an integer other than 0 |
| NULL order (no `NULLS`) | NULLs are the smallest values: first ascending, last descending | NULLs last both ways |
| `LOWER`, `UPPER` | ASCII letters only | every letter; a character whose case is several characters (`ß` upper-cased) is refused |
| `LENGTH` | characters of text (up to a NUL), bytes of a blob, digits of an integer | characters |
| `SUBSTR(s, i [, n])` | characters, 1-based; `i` < 0 from the end, `i` = 0 before the first, `n` < 0 the characters before `i` | the same on the tested cases |
| `ROUND(x [, n])` | always REAL; `n` < 0 is 0; the number's exact binary value rounded to `n` decimals, a tie away from zero (`round(2.675, 2)` is 2.67, `round(-1.25, 1)` is -1.3) | the argument's type: DOUBLE `round(x * 10ⁿ) / 10ⁿ`, DECIMAL exact half away from zero at scale `n`, integers to `10⁻ⁿ` |
| `ABS` | of the minimum INTEGER an error; of text or a blob a REAL (0.0 when it holds no number) | in the argument's type, overflow an error |
| `CAST` to integer | REAL truncated (saturating); text by its leading integer | DOUBLE rounded half to even, DECIMAL half away from zero; text must be an integer; out of range an error |
| `CAST` to text | integers; a REAL's text is refused (SQLite prints it its own way) | integers, decimals (`1.50`), booleans (`true`), dates, times, timestamps, intervals; DOUBLE refused |
| `CAST` to number | `REAL`; `NUMERIC`: a number stays as it is (`CAST(3.0 AS NUMERIC)` is REAL), a text by its leading number, INTEGER when whole | `DOUBLE`, `DECIMAL(p,s)` (half away from zero, width checked) |
| `\|\|` | text of both sides, NULL if either is NULL; REAL and BLOB refused | text of both sides (as `CAST AS VARCHAR`), NULL if either is NULL |
| `SUM` | INTEGER while every value is an integer (overflow an error), else REAL by Kahan-Babuska-Neumaier summation; a text that is a whole number throughout is an integer, another by its leading number, as REAL | integers as HUGEINT, DECIMAL at the largest scale of its values, DOUBLE by plain addition in row order |
| `AVG` | REAL: the sum above over the count | DOUBLE: the integer or decimal sum over the count, doubles summed in row order |
| `MIN`, `MAX` | by the order above, mixing classes | within one type |
| CASE, COALESCE, UNION ALL | values keep their classes | one type: numbers widened to the widest (integer < DECIMAL < DOUBLE), a DECIMAL result at the largest scale of its parts (`coalesce(int, DECIMAL(9,2))` gives `36.00`); text with a number refused |
| `IN ()` | false (true for `NOT IN`) | refused (a syntax error in DuckDB) |

## Evaluation and limits

Tables are read through the existing readers (`bicraft-sqlite`, `bicraft-duckdb`) when the view or
statement runs, each table and each view once per statement, under the evaluation's row cap and
step budget. The result is written into the evaluator's columns, not kept as rows.

A query over one table that keeps or drops each row by itself (columns, `*`, expressions of the row,
`WHERE`) is run row by row as the table is read (`local_sql/stream.rs`): neither the table nor the result is held as
rows. For the others (`local_sql/exec.rs`):

- **The first table of `FROM`** is read as its rows are asked for, unless it is joined with itself. A group keeps its groups, not its rows; `LIMIT` without a
  sort stops the reading; `ORDER BY` with a `LIMIT` keeps the rows it may still give (4,096 at most beside them).
- **A join** whose condition asks a value of one side to equal one of the other (`ON`, `USING`, `NATURAL`, or `WHERE` after
  a comma or a `CROSS JOIN`) looks the rows of the right side up by these values (`local_sql/matching.rs`), and asks the whole
  condition of those it finds. Without an equality every pair is asked, and costs a step. The rows joined are made one after the other, through every join, and none is held.
- **`x IN (SELECT …)`** of a subquery that does not read the row looks `x` up among its values, found once; where the two are of kinds
  that do not compare by their keys, each value is compared.
- **Rows that have to be held** are held by column (`local_sql/store.rs`): a table on the right of a join or read twice, the rows of a window
  function, of a sort without a limit, of `DISTINCT`, of a set operator, and a result. A value takes eight bytes, a tag where the kinds of
  the column differ, and its text once; a value keeps its type. Of a window, the columns that an expression reads are held alone.
  A sort compares a number made of the first key, then the values; `DISTINCT` and groups find a row by the hash of its values.
  `LIMIT` stops a `DISTINCT` without a sort.

A join's result is held to the row cap (a join that would pass it is an error, never a partial result). Tests:
`statements_and_views_by_column_are_their_rows` compares every test query with the same one run with each table held and
each pair asked; `drawn_joins_groups_and_limits_are_sqlites` compares drawn queries with SQLite. Groups,
sorts and filters spend steps too. The parser keeps a statement to 1 MiB, 50,000 tokens, 64
nested levels, 20,000 expression nodes and an expression tree 256 operations deep (a chain such as
`a + b + …` nests one level per operator without parentheses); anything past them is an error
naming the limit. A subquery's expressions count toward the depth of the expression holding it
(it runs inside it), and queries run inside queries (views, subqueries, `WITH` queries) nest at
most 32 deep. A
statement is hostile input: errors, never panics (fuzz target `local_sql` and `bicraft-data`'s
fuzz smoke test, which parse each input in both dialects and run it over a few built-in tables and
views, `m::local_sql::fuzz`).

## Tests

`crates/data/src/m/tests_local_sql.rs`: every SQLite test query runs in SQLite itself (rusqlite)
and in BIcraft over the same file, and their columns, values and storage classes must match; every
DuckDB test query's answer, as DuckDB v1.5.6's shell gave it on `localsql.duckdb` (written by
`crates/duckdb/tests/fixtures/make.sql`; the queries in `localsql-queries.sql`, the answers with
each row as the shell's `-json` mode printed it, numbers as written), must match BIcraft's: names,
values, and each value's DuckDB type (integer width, DECIMAL scale). Eight of the DuckDB queries
are errors in DuckDB (overflows, failed casts) and must be errors in BIcraft. Further tests cover
views in the Navigator, refused constructs named in their errors, and the caps.

The subqueries, `WITH` queries and window functions (2026-12-17, stage 2) are tested the same way
in SQLite: each statement runs in SQLite and in BIcraft and must agree, the affinities a subquery
carries and the rows' order without `ORDER BY` included. Their DuckDB statements are in
`localsql-queries2.sql` and DuckDB v1.5.6's answers in `localsql-answers2.json`, recorded as
`localsql-answers.json` was; the answer test reads both files. They confirm the rules stage 2
took from DuckDB's documentation: a scalar subquery of several rows is an error, ranks, row
numbers, `NTILE` and `COUNT` are BIGINT, an integer `SUM` over a window is HUGEINT and a DECIMAL
one `DECIMAL(38,s)`.

`localsql-queries4.sql` (2026-12-21) adds `INTERVAL` arithmetic, with its names without `AS`, and
`GREATEST`/`LEAST` over integer columns where they are NULL; DuckDB v1.5.6's answers, recorded the
same way, are in `localsql-answers4.json`, which the answer test reads too.

`localsql-queries6.sql` and `localsql-queries7.sql` (2026-12-23) add the set operators, `USING`,
`QUALIFY`, `EXCLUDE`, `ORDER BY ALL`, what an aggregate takes, INTERVAL values and typed literals,
their answers recorded the same way. The SQLite statements with set operators, collations and the
rest run in SQLite 3.55.0 at test time as the others do. `localsql-queries10.sql` adds `BY NAME`,
`* REPLACE`, `* RENAME` and the names of windows, subqueries and `NOT`; its answers were recorded by
the v1.5.6 package of PyPI.
