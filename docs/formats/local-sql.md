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
| `WITH name [(columns)] AS [[NOT] MATERIALIZED] (query), …` | before any query, a subquery's or a view's too ([WITH](#with)) |
| `FROM table [[AS] alias]` | a table, a view or a `WITH` name, `schema.name` allowed (SQLite: `main` only) |
| `FROM (query) [[AS] alias]` | a subquery in `FROM`, in joins too ([Subqueries](#subqueries)) |
| `[INNER] JOIN … ON`, `LEFT [OUTER] JOIN … ON` | any number, evaluated left to right |
| `WHERE`, `GROUP BY`, `HAVING` | `GROUP BY` takes expressions, result positions (`GROUP BY 1`) and result aliases |
| `UNION ALL` | parts in parentheses too, as DuckDB records views |
| `ORDER BY … [ASC \| DESC] [NULLS FIRST \| LAST]` | expressions, result positions, result names |
| `LIMIT n [OFFSET m]`, `OFFSET m` | literal integers; SQLite reads a negative `LIMIT` as no limit |
| Operators | `+ - * / %`, DuckDB's `//`, `\|\|`, `= == != <> < <= > >=`, `AND OR NOT`, `IS [NOT] NULL`, `[NOT] IN (list)`, `[NOT] IN (query)`, `[NOT] EXISTS (query)`, `(query)` as a value, `[NOT] BETWEEN`, `[NOT] LIKE`, DuckDB's `[NOT] ILIKE` and `~~ !~~ ~~* !~~*`, unary `-` and `+` |
| `CASE [x] WHEN … THEN … [ELSE …] END` | both forms |
| `CAST(x AS type)`, DuckDB's `x::type` | SQLite: any type name, by its affinity; DuckDB: `TINYINT`, `SMALLINT`, `INTEGER`, `BIGINT`, `HUGEINT`, `DOUBLE`, `VARCHAR`, `BOOLEAN`, `DECIMAL(p,s)`, `DATE` |
| Aggregates | `COUNT(*)`, `COUNT(x)`, `SUM`, `AVG`, `MIN`, `MAX` (DuckDB's `count_star()` too) |
| Window functions | `ROW_NUMBER`, `RANK`, `DENSE_RANK`, `NTILE`, `LAG`, `LEAD`, `FIRST_VALUE`, `LAST_VALUE` and the aggregates, with `OVER ([PARTITION BY …] [ORDER BY …] [frame])` ([Window functions](#window-functions)) |
| Scalar functions | `LOWER`, `UPPER`, `LENGTH`, `SUBSTR` / `SUBSTRING`, `ABS`, `ROUND`, `COALESCE`, `IFNULL`, `NULLIF`; stage 3: `TRIM`, `LTRIM`, `RTRIM`, `REPLACE`, `INSTR`, `CONCAT`, `SIGN`, SQLite's `MAX`/`MIN` of several values, `TYPEOF`, `date`, `time`, `datetime`, `strftime`, DuckDB's `STRPOS`, `FLOOR`, `CEIL` / `CEILING`, `GREATEST`, `LEAST`, `date_trunc`, `year`, `month`, `day`, `strftime` ([Functions](#functions)) |
| Literals | numbers, `'text'`, `NULL`, `TRUE`, `FALSE` |

Refused by name: other statements, `WITH RECURSIVE` (and a `WITH` name its own query names),
`UNION` without `ALL`, `EXCEPT`, `INTERSECT`, comma joins, `RIGHT`, `FULL`, `CROSS` and `NATURAL`
joins, `USING`, `LATERAL`, a subquery of more than one column in `IN` or as a value, row values,
a correlated subquery in an aggregate query's result or `HAVING`, window functions outside the
result and `ORDER BY` of a query without aggregates, named windows (`WINDOW`, `OVER w`), frames
other than those below (`RANGE` with offsets, `GROUPS`, `EXCLUDE`), `IGNORE NULLS`,
`FILTER`, `DISTINCT` inside an aggregate, `GROUP BY ALL`,
`QUALIFY`, `COLLATE`, `ESCAPE`, `GLOB`, `REGEXP`, `IS` other than `IS [NOT] NULL`, parameters,
table functions, other functions and casts, blob and escaped string literals, `INTERVAL` values
other than those of [INTERVAL arithmetic](#interval-arithmetic), typed literals
(`DATE '2024-01-31'`), `LIMIT a, b`, and,
in an aggregate query, a column neither grouped nor aggregated (SQLite would take it from an
arbitrary row). A DuckDB `Odbc.Query` result column without `AS` that holds a window function, a
subquery, a number with an exponent or another construct whose printing is not listed in
[Names](#names) is refused naming it; a view's columns take the names DuckDB recorded for the view. A SQLite table that declares a
`COLLATE` is refused, since its text would compare differently.

Precedence, lowest first. SQLite: `OR`; `AND`; `NOT`; `= == != <> IS IN LIKE BETWEEN`;
`< <= > >=`; `+ -`; `* / %`; `||`; unary. DuckDB (PostgreSQL's grammar): `OR`; `AND`; `NOT`; `IS`;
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
both engines) are accepted and change nothing. Refused: `WITH RECURSIVE`, a name its own query
names (SQLite treats it as recursive, DuckDB as the table of that name), two names alike in one
`WITH`. The nesting of queries in queries (views, subqueries, `WITH` queries) is bounded at 32
levels at run time.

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
| `NOT x`, `x IS [NOT] NULL` | `(NOT x)`, `(x IS NULL)`, `(x IS NOT NULL)` |
| `x [NOT] IN (a, b)` | `(x IN (a, b))`, `(x NOT IN (a, b))` |
| `x [NOT] BETWEEN a AND b` | `(x BETWEEN a AND b)`, `(NOT (x BETWEEN a AND b))` |
| `CASE WHEN c THEN v … [ELSE e] END` | `CASE  WHEN (c) THEN (v) … ELSE e END` (two spaces, `ELSE NULL` when left out); `CASE x WHEN y` as `WHEN ((x = y))` |
| `CAST(x AS t)`, `x::t` | `CAST(x AS t)` with `t` as DuckDB prints it: `INTEGER`, `BIGINT`, `SMALLINT`, `"TINYINT"`, `"HUGEINT"`, `"DOUBLE"`, `VARCHAR`, `BOOLEAN`, `"DATE"`, `DECIMAL`, `DECIMAL(p)`, `DECIMAL(p, s)` (synonyms by their canonical name) |
| `INTERVAL n unit` | the function DuckDB makes of it: `to_days(CAST(trunc(CAST(n AS DOUBLE)) AS INTEGER))` (`to_millennia`, `to_centuries`, `to_decades`, `to_years`, `to_quarters`, `to_months`, `to_weeks` alike), `AS BIGINT` for `to_hours`, `to_minutes` and `to_microseconds`, `to_seconds(CAST(n AS DOUBLE))` and `to_milliseconds` alike; `INTERVAL 'text'` as `CAST('text' AS INTERVAL)` |
| functions | `name(arg, …)`, the name lower-cased, except `COALESCE` (also for `IFNULL`), `"nullif"`, `"replace"`, `"year"`, `"month"`, `"day"`, `main."substring"`, `main."trim"` and `count_star()` for `COUNT(*)` |

A window function or a subquery without `AS` is refused naming it. A SQLite view's column list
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
| `TYPEOF(x)` (SQLite) | `'null'`, `'integer'`, `'real'`, `'text'` or `'blob'` | refused |

Dates in SQLite (`date`, `time`, `datetime`, `strftime(format, …)`): the time value is text
`YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS[.fff]]` (or with `T`), or `HH:MM[:SS[.fff]]` on 2000-01-01,
spaces after it ignored (spaces before it give NULL); a day up to 31 is read in any month and
carries into the next (`2023-02-31` is `2023-03-03`); other text gives NULL. An integer is a
time value only before the `unixepoch` modifier (seconds since 1970). Modifiers, in order:
`±N days`, `hours`, `minutes`, `seconds`, `months`, `years` (whole `N`; `months` and `years`
change the month or year and carry the day: `2024-01-31` `+1 month` is `2024-03-02`), `start of
day`, `start of month`, `start of year`, `weekday N` (the next day that is weekday `N`, 0 for
Sunday, the day itself when it is). A result outside the years 0000 to 9999 is refused (SQLite
prints such years in a form BIcraft does not copy). `date` gives `YYYY-MM-DD`, `time`
`HH:MM:SS`, `datetime` both. `strftime` formats: `%d %e %f %F %H %I %j %k %l %m %M %p %P %R %s
%S %T %u %U %w %W %Y %%`.

Dates in DuckDB: `year(x)`, `month(x)`, `day(x)` of a DATE or TIMESTAMP as BIGINT;
`date_trunc(part, x)` a TIMESTAMP (from a DATE too) at the start of the `year`, `quarter`,
`month`, `week` (Monday), `day`, `hour`, `minute` or `second`; `strftime(x, format)` with
`%a %A %b %h %B %d %-d %m %-m %y %-y %Y %H %-H %I %-I %M %-M %S %-S %p %f %g %j %-j %u %w %U
%W %%` (names in English). A text first argument (`year('2024-01-02')`) is an error in DuckDB
and refused.

### INTERVAL arithmetic

DuckDB only: a DATE or TIMESTAMP plus or minus an interval, and an interval plus one, give a
TIMESTAMP (a DATE at midnight). The interval is `INTERVAL n unit` (`n` a whole number: an integer
literal, a string of one, or a parenthesized expression of an integer type; the unit `MILLENNIUM`,
`CENTURY`, `DECADE`, `YEAR`, `QUARTER`, `MONTH`, `WEEK`, `DAY`, `HOUR`, `MINUTE`, `SECOND`,
`MILLISECOND` or `MICROSECOND`, singular or plural, `MILLENNIA` and `CENTURIES` included) or
`INTERVAL 'text'` with text of whole amounts each followed by its unit (`'1 month 2 days 3
hours'`, `'-90 minutes'`). As DuckDB adds one, the months apply first, the day clipped to the
new month's last (`2017-12-31` minus a quarter is `2017-09-30`, `2000-02-29` plus a millennium
`3000-02-28`); then the days; then the microseconds, carrying past midnight into the date.
Subtracting adds the interval negated. Months and days are held to 32 bits and microseconds to
64, as DuckDB holds them; past that, or past the TIMESTAMP range, the statement is an error. An
infinite date stays infinite. DATE minus DATE is the days between them, as BIGINT.

Refused by name: an interval anywhere else (on its own, `TIMESTAMP - TIMESTAMP`, whose result is
an INTERVAL), with a TIMESTAMPTZ, an interval minus a date, a fractional amount (`INTERVAL '1.5'
DAY`, `INTERVAL (score) SECOND`) and other interval text (`'1:30:00'`, ISO 8601 forms).

Refused by name: `now` and the functions and modifiers that read the clock or the machine's time
zone (`CURRENT_DATE`, `now()`, `localtime`, `utc`), Julian day numbers, time zones in time
values, fractional modifier amounts, other modifiers (`auto`, `julianday`, `subsec`, `floor`,
`ceiling`, `±YYYY-MM-DD…`), other `strftime` formats (`%G %g %V` in SQLite, `%c %x %X %z %Z %G %V`
in DuckDB, and `%n`, whose nanoseconds DuckDB v1.5.6 prints followed by stray bytes), other
`date_trunc` parts, and every other function. A text a function builds is held to 16 MiB.

## Values and types

Values keep their engine's classes: SQLite's INTEGER, REAL, TEXT, BLOB and NULL; DuckDB's integer
types (with their widths), FLOAT, DOUBLE, DECIMAL (exact, with its scale), VARCHAR, BLOB, BOOLEAN,
DATE, TIME, TIMESTAMP and TIMESTAMPTZ. DuckDB's other values (nested values, INTERVAL, UUID, ENUM,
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
| Comparing classes | affinity first (datatype3 §4.2: a numeric column makes number-like text a number; a TEXT column makes a number text), then NULL < numbers < text < blobs | one type: numbers of any types together, a string literal read as the other side's type (`id = '3'`, `born > '2000-01-01'`); text against a number column is refused |
| Text order | bytes (BINARY) | bytes |
| `LIKE` | `%`, `_`; ASCII letters without regard to case | exact; `ILIKE` without regard to case |
| Truth | a number other than 0, text by its leading number | BOOLEAN; an integer other than 0 |
| NULL order (no `NULLS`) | NULLs are the smallest values: first ascending, last descending | NULLs last both ways |
| `LOWER`, `UPPER` | ASCII letters only | every letter; a character whose case is several characters (`ß` upper-cased) is refused |
| `LENGTH` | characters of text (up to a NUL), bytes of a blob, digits of an integer | characters |
| `SUBSTR(s, i [, n])` | characters, 1-based; `i` < 0 from the end, `i` = 0 before the first, `n` < 0 the characters before `i` | the same on the tested cases |
| `ROUND(x [, n])` | always REAL; `n` < 0 is 0; the number's exact binary value rounded to `n` decimals, a tie away from zero (`round(2.675, 2)` is 2.67, `round(-1.25, 1)` is -1.3) | the argument's type: DOUBLE `round(x * 10ⁿ) / 10ⁿ`, DECIMAL exact half away from zero at scale `n`, integers to `10⁻ⁿ` |
| `ABS` | of the minimum INTEGER an error; of text or a blob a REAL (0.0 when it holds no number) | in the argument's type, overflow an error |
| `CAST` to integer | REAL truncated (saturating); text by its leading integer | DOUBLE rounded half to even, DECIMAL half away from zero; text must be an integer; out of range an error |
| `CAST` to text | integers; a REAL's text is refused (SQLite prints it its own way) | integers, decimals (`1.50`), booleans (`true`), dates; DOUBLE refused |
| `CAST` to number | `REAL`, `NUMERIC` (an integral value becomes INTEGER) by the leading number | `DOUBLE`, `DECIMAL(p,s)` (half away from zero, width checked) |
| `\|\|` | text of both sides, NULL if either is NULL; REAL and BLOB refused | text of both sides (as `CAST AS VARCHAR`), NULL if either is NULL |
| `SUM` | INTEGER while every value is an integer (overflow an error), else REAL by Kahan-Babuska-Neumaier summation; text by its leading number | integers as HUGEINT, DECIMAL at its scale, DOUBLE by plain addition in row order |
| `AVG` | REAL: the sum above over the count | DOUBLE: the integer or decimal sum over the count, doubles summed in row order |
| `MIN`, `MAX` | by the order above, mixing classes | within one type |
| CASE, COALESCE, UNION ALL | values keep their classes | one type: numbers widened to the widest (integer < DECIMAL < DOUBLE), a DECIMAL result at the largest scale of its parts (`coalesce(int, DECIMAL(9,2))` gives `36.00`); text with a number refused |
| `IN ()` | false (true for `NOT IN`) | refused (a syntax error in DuckDB) |

## Evaluation and limits

Tables are read through the existing readers (`bicraft-sqlite`, `bicraft-duckdb`) when the view or
statement runs, each table and each view once per statement, under the evaluation's row cap and
step budget.
Joins are nested loops over rows already read: every pair costs a step and the join's result is
held to the row cap (a join that would pass it is an error, never a partial result); groups,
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
