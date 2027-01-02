# Table data sources (as implemented in `crates/data`)

Status: implemented, 2026-10-13 (milestone M5.5). The M evaluator was added on 2026-10-14 (G21)
and wired into the engine the same day (*In the engine*). The Databricks connector, query folding
and BIcraft's own refresh were added on 2026-10-23 (*Connectors*, *Refresh by BIcraft*).
These sources feed the VertiPaq encoder ([`vertipaq.md`](vertipaq.md)), so a PBIX can be
compiled **with** data, without Power BI Desktop.

**Sources.** Public documentation only:

- RFC 4180 (CSV)
- the Power Query M formula language specification and function reference
- the DAX reference (`DATATABLE`, table constructors, `ROW`, `CALENDAR`, `DATE`, `TIME`)

Behaviour the M documentation leaves open was settled by comparing results with Power BI Desktop
(see *Desktop agreement*).

BIcraft reads:

- CSV
- partition sources written in M, through a small sandboxed evaluator: literals, Desktop's
  "Enter data", the common transforms, and local CSV/JSON/Excel files and folders under an
  explicit allow-list of roots
- DAX literal tables; other DAX calculated tables are evaluated by the engine's DAX evaluator
  (*DAX calculated tables* below)

An external connector (`Sql.Database`, `Web.Contents`, `OData.Feed`, `Python.Execute`, …) is
not run unless the caller explicitly allows its family (`SourceOptions::connectors`,
*Connectors*; scripts: [scripts.md](scripts.md)): otherwise it is `Error::ExternalSource` ("external source, not
evaluated"). Anything else
BIcraft cannot evaluate is `Error::UnsupportedSource`, with a message naming the construct: an
unsupported function, or a DAX column reference in `bicraft-data`.

## API (`bicraft-data`, layer L2)

| Item | Purpose |
|---|---|
| `TableData` / `ColumnData { name, data_type, values: Vec<CellValue> }` | Row-aligned typed columns. `CellValue` is the VertiPaq crate's value type, so the encoder consumes it directly. |
| `TableData::new(columns)` | Validates: equal lengths, non-empty names unique case-insensitively, every value fits its column type. |
| `csv::read_csv(bytes, &CsvOptions)` / `csv::write_csv(&TableData, &CsvWriteOptions)` | CSV in and out. |
| `m::load_m(expr, &Limits)` | Evaluates an M expression (no file access). |
| `m::load_m_with(expr, &SourceOptions)` | The same, with a file root, culture, shared queries/parameters and error mode. |
| `dax::load_dax(expr, &Limits)` | DAX literal tables. |
| `conform(data, &[Column])` | Maps loaded data onto a model table's declared columns and types. |
| `load_partition(&Partition, &[Column])` | `source_type` `m` → `load_m`, `calculated` → `load_dax`, then `conform`. Other source types → `UnsupportedSource`. |
| `load_partition_opts(&Partition, &[Column], &SourceOptions)` | `load_partition` with `SourceOptions` (M only; DAX ignores them). |

### Value representation

| Model `DataType` | `CellValue` |
|---|---|
| `String` | `Text` |
| `Int64` | `Int` |
| `Double` | `Real` |
| `Decimal` (fixed decimal, "currency") | `Decimal(value × 10 000)` |
| `DateTime` | `DateTime(days since 1899-12-30)` — continuous: the fraction is the time of day, also for negative days |
| `Boolean` | `Bool` |
| `Unknown`, `Variant` | any |
| `Binary` | blanks only |

`Null` (blank) fits every type. Date-only values have a zero fraction; a time-only value is a
fraction on day 0 (1899-12-30), which is how Power BI stores `time` columns.

## CSV

- **Encoding.** UTF-8 (BOM stripped); UTF-16LE/BE when the file starts with a BOM (Excel "Unicode
  text"). Invalid text is `Error::Syntax` with the line.
- **Records (RFC 4180).** Fields may be quoted; `""` inside quotes is a quote; quoted fields may
  contain delimiters and line breaks. Line endings CRLF, LF and lone CR are all accepted. A quote
  inside an unquoted field is kept literally; text after a closing quote (`"a"b`) and an
  unterminated quote are syntax errors.
- **Delimiter.** Given explicitly, or auto-detected among tab, `;` and `,`: the first 20 records
  are split with each candidate, and the candidate that yields more than one field, consistently,
  with the most fields wins (ties: tab, then `;`, then `,`); fallback `,`. A comma that is only ever
  between two digits, in records another candidate cuts evenly, is a decimal comma and not a candidate.
- **Header.** `has_header` (default on) takes names from the first record (trimmed; an empty name
  becomes `ColumnN`). Without a header, columns are `Column1…N`. Duplicate names (case-insensitive)
  are an error.
- **Shape.** Every record must have as many fields as the first one (`Error::RowLength`). Blank
  lines are skipped, except in single-column files, where they are blank values.
- **Blanks.** An unquoted empty field is `Null`. A quoted empty field `""` is the empty string in
  text columns and `Null` elsewhere.
- **Types.** `column_types` sets types by column name (case-insensitive); a cell that does not
  parse is `Error::Value { row, column }`. Other columns are inferred (unless `infer_types` is
  off, which reads them as text): the first of **int64 → double → dateTime → boolean** that
  every non-empty cell parses as, else **string**; an all-empty column is string. Numbers with the
  culture's currency symbol make a fixed decimal column. Numbers may be written as
  [below](#text-files-of-other-countries-g530-2026-12-24).

### Culture

`Culture { decimal_separator, date_order }`; `Culture::from_name("fr-FR")` maps a culture name by
language (approximation: `en-US` → `.`/MDY, other `en-*` → `.`/DMY; fr, de, es, it, pt, nl, …
→ `,`/DMY; hu, lt, lv → `,`/YMD; ja, zh, ko → `.`/YMD; unknown → invariant). The invariant
culture is `.` and month/day/year.

| Kind | Accepted text |
|---|---|
| int64 | optional sign, ASCII digits, fits in i64 (`007` is 7) |
| double | optional sign, digits with at most one culture decimal separator, optional exponent (`1,5e3` in fr-FR); separators between thousands, a per cent sign and brackets as [below](#text-files-of-other-countries-g530-2026-12-24). `NaN`/`inf` only with an explicit type. |
| decimal | as double, rounded half away from zero to 4 places, range-checked |
| dateTime | ISO 8601 first: `2026-01-05`, `2026-01-05T13:45[:00[.123]]` (`T` or space), optional `Z` or `±hh:mm` (converted to UTC). Then the culture short date: `d/m/yyyy` (DMY), `m/d/yyyy` (MDY) or `yyyy/m/d` (YMD), separators `/`, `-` or `.`, 4-digit years, optional ` H:MM[:SS[.fff]]` and ` AM`/` PM`. Millisecond precision. |
| boolean | `true` / `false`, any case |

With fr-FR, `1,5` is a number and `1.5` is text; a `,`-delimited fr-FR file must quote such
numbers, which is why fr-FR exports use `;`.

### Text files of other countries (G530, 2026-12-24)

What a file read by `table.import {csv}`, `source.navigate` and Enter data may hold, in the culture given or
the model's (`crates/data/src/textforms.rs`). These rules are BIcraft's own choices, not compared with Desktop's
detection.

| Form | Read as |
|---|---|
| `1.234,50` (de-DE), `1’234.50` or `1'234.50` (de-CH), `1,23,456.50` (en-IN) | a number whose separators stand between thousands (in India also between groups of two before the last three), one separator all along, no zero in front: `1,5` in en-US, `001 234` and `1 23` are texts |
| `1 234,50` (fr-FR, sv-SE, pl-PL) | the same with a plain, no-break, narrow no-break or thin space |
| `(12,50)`, `−5` (U+2212) | a negative number |
| `12,5 %` | a hundredth; a column where only some numbers have the sign is text |
| `1.234,50 €`, `-£5.10`, `CHF 5.10` | a fixed decimal, with the culture's own symbol only |
| `05914` beside `71239` | a text: whole numbers all of one width, three digits or more, of which one starts with a zero, are codes (G618). `07` beside `12`, and `007` beside `8`, are numbers |
| `05/01/26` | a date of 1950 to 2049, day and month written with two digits (`1.2.10` stays text); not in a culture that writes the year first |

The type step of a query is read by Power Query's rules, which accept less (a plain or U+00A0 space between thousands is an
error in fr-FR, as are `1'234` in de-CH and `−5`). Since 2026-12-24 (G632) Get data writes a step before it that
replaces these characters in the columns that need it (`Table.ReplaceValue(…, " ", "", Replacer.ReplaceText, {…})`). A column gets
a type only when these steps give every text looked at the value it writes; else it stays text: one later text whose spaces are not
between thousands (`01 23 45`) is enough. The invariant culture takes no separator between thousands.

**Other forms** (2026-12-31). Times alone (`10:30`, `1:45 PM`, and the culture's own `1:45 p. m.`) are detected as `type time` by Get data, Detect data type and
Enter data; `2026年1月5日` is a date in the cultures of Chinese and Japanese, `2026년 1월 5일` in Korean. `table.import {csv}` reads besides digits of full
width and a minus at the end (`12-`); its times alone stay text. An amount in the currency of another country stays text on purpose: it is not the same amount.

**`table.import {csv}` without `culture`** (2026-12-31): the file is read in the invariant culture and in the model's; the model's is
kept when it types every column the other does, unless commas cut the fields of a file whose reader writes decimal commas.
A column that is text for its marks alone is told too (`marks`). `encoding` gives the code page, else it is found as below.

A column of percentages is typed `Percentage.Type` (G632) and its model column gets the format string `0.00%`; the one
Desktop writes for that type was not compared.

**Remarks.** The same texts often read in two cultures, with other values. `source.navigate`'s items and
`query.detect_types` answer `warnings: [{column, kind, text, read?, other?, row, count, message}]`, `table.import` the
messages among its `warnings`, and the app's Navigator shows them above the preview:

| `kind` | Said when |
|---|---|
| `day_month` | every date of the column reads with the day and the month swapped, one of them to another day |
| `separator` | every number with a point or a comma has three digits after it: `1.234` is 1.234 or 1234 |
| `groups` | a separator taken for one between thousands is not where thousands are: `1,5` is 15 in en-US, as .NET's parsers read it |
| `unread` | a text the type step cannot read: its cell is blank |
| `zeros` | digits after a zero are read as a number (`01001` beside `2002` is 1001) (G578); codes of one width are texts, with nothing to say |
| `nested` | a column of lists or records is left out of the item (G578) |
| `skipped` | lines above the table are left out (G578) |
| `marks` | `NA`, `-`, `..` and the like stand among numbers or dates: the column is kept as text (G632) |
| `cut` | the lines are cut into columns where all of them have spaces (G632) |
| `crossed` | further in such a file, up to 1 GB, a line has a value where the first ones have spaces: it is cut in two (2026-12-31) |
| `blank` | lines with nothing in them, each a row of blanks as in Power Query (2026-12-31) |
| `calendar` | every date has a year from 1250 to 1500: a solar or lunar Hijri date, which is not converted (2026-12-31) |
| `characters` | a character that could not be read, or a sign or capital out of place in a word (`z³oty`, `£ódŸ`): another code page |

`day_month`, `separator` and `calendar` are said once for a file, with the other columns they are about in `also` (2026-12-31).

The first two are not said when the file's culture is given, nor when another column proves the order or the
separators (`06/20/2026`, `12.5`). A local file is looked at up to its 100,000th row, a folder's files appended up to
the 5,000th, a file behind a connector in the rows types are detected from. Not looked at when the types are not
detected.

**Marks for a missing value (G632, 2026-12-24).** `NA`, `n/a`, `#N/A`, `NaN`, `null`, `none`, `nd`, `k.A.`, `s/d` and a few more words, or a
sign alone or up to four times (`-`, `–`, `.`, `…`, `*`, `?`, `:`, `/`, `#`), in the rows types are detected from, make a column of
numbers or dates text, as nothing says what the file means by them (a `*` may be a number kept secret, a `-` a
zero). The column is remarked (`marks`), and the item's `blank_marks: {m, warnings}` holds the query that makes them null
(`Table.ReplaceValue(…, "NA", null, Replacer.ReplaceValue, {…})`, a step per mark) and then types the column, with what is
left to remark; the Navigator's **Make the marks blank** takes it, and gives the first query back. It is not offered for a
column with any other text in the rows looked at, nor for codes with zeros in front. Marks met only after the first 200 rows leave the
column its type, are remarked as `unread`, and are in `blank_marks` too. The same for the cells of a workbook and
the values of a JSON document.

**At a refresh (G632).** `model.refresh` answers in its `warnings`, for each table read again, the columns with values that did not read
as their type and how many: the load leaves them blank, in every kind of source. The first load says the same (`table.import {m}`,
`source.load`), and both name, whichever row it is in, a column of which a text was read past a separator that is not between
thousands (`1,5`, 15 in en-US), and since 2027-01-01 one where digits after a zero (`00123`) were read as a number, with one of them as it is written. A table that had rows and whose source answers with its header alone is told, with the rows it had (2026-12-31). A table whose source did not
change keeps its rows and says nothing.

**Lines and columns (2026-12-31).** Lines may end with a carriage return alone. After a first line `sep=;`, `Columns` gives the number of
columns, which `Csv.Document` would count in that line. Numbers with decimal commas lined up with spaces are cut at the spaces. `delimiter` takes
the places where columns start in place of a sign (`0, 4, 12`, counted from 0), for columns that touch.

**Encoding.** A byte order mark, else UTF-16 when every other byte is mostly zero, else UTF-8 when the first 64 KB
read so, else the Windows code page of the culture's language (1250 in pl-PL, 932 in ja-JP, 1252 in fr-FR;
[code page identifiers](https://learn.microsoft.com/en-us/windows/win32/intl/code-page-identifiers)). In a culture
of 1252, bytes this page has no character for are Japanese when they read so throughout. `encoding` gives it. Code
pages 932, 936, 949, 950, 51932 and 54936 are read by the `encoding_rs` crate, in `Csv.Document` too. In a file read by a page
from 1250 to 1258 so chosen, a letter the culture's language does not write (`Gdañsk` in fr-FR) is remarked as of another encoding (2026-12-26).

### Writer

`write_csv` quotes a field when it contains the delimiter, a quote, CR or LF (and the empty
string, written `""`); blanks are empty. Numbers use the culture's decimal separator; doubles are
written with full round-trip precision (`1.0`, `1e300`); decimals minimally (`12.34`); dates as
ISO 8601 (`2026-01-05`, `2026-01-05T12:00:00[.fff]`); booleans `true`/`false`. Reading the output
back with the same delimiter, culture and column types reproduces the table (property-tested).

## Power Query (M)

`m::load_m(expr, &Limits)` and `m::load_m_with(expr, &SourceOptions)` evaluate a partition's M
expression with a small interpreter (`crates/data/src/m/`). It covers the queries agents write and
the ones Desktop generates for local data.

**Sources and checks.**

- **Language.** The interpreter follows the public *Power Query M formula language
  specification*: lexical grammar, expressions, values, operators, `let`, `each`, `try` and
  `meta`.
- **Library.** It follows the public M function reference.
- **Desktop.** Behaviour the reference leaves open was settled by comparing results with Power BI
  Desktop 2.158.1304.0, row by row (see *Desktop agreement*).

### Options (`SourceOptions`)

| Field | Default | Meaning |
|---|---|---|
| `limits` | `Limits::default()` | Caps (see *Hostile input*). |
| `file_roots` | empty | The allow-list of folders `File.Contents`, `Folder.Files` and `Folder.Contents` may read (recursively). Empty disables file access. |
| `culture` | `None` (`en-US`) | Culture for conversions without an explicit culture: the model's `culture` / `sourceQueryCulture`. |
| `shared` | empty | Named M expressions the partition may reference: other queries and parameters (a model's `expressions`), as `(name, M text)`. |
| `connectors` | empty | The connectors the evaluation may run (*Connectors*); empty: none. |
| `clock_utc_ms` | `None` | What `DateTimeZone.UtcNow()` / `FixedUtcNow()` return (ms since 1899-12-30 UTC); `None`: unsupported. |
| `clock_local_offset_minutes` | `None` | Local time minus UTC (minutes) for `DateTime.LocalNow()`, `DateTimeZone.LocalNow()` and their `Fixed` forms, with `clock_utc_ms`; `None`: unsupported. The engine passes the process's local clock at the evaluation's instant (below, "Clock"). |
| `local_zone` | `None` | The time zone that offset is the present one of: converts instants other than now ("Clock" below); `None`: the one offset at every date. |
| `strict_errors` | `false` | When set, a cell holding an M error is `Error::Value { row, column }`. By default it loads as a blank, as Desktop does whether or not the model sets `returnErrorValuesAsNull`. |
| `privacy` | off | The data privacy firewall (the engine always turns it on unless the user confirmed a file's option to ignore the levels): `enforce`, the levels set (`SourceLevel {kind, source, level}`) and the query name its errors show (*Privacy levels and the firewall*). |
| `by_rows` | `false` | Every table step evaluated row by row, none by blocks (*Steps by blocks*): the same tables, slower. For the tests and benchmarks that compare the two; no command sets it. |

`load_partition_opts(&Partition, &[Column], &SourceOptions)` is `load_partition` with options.
`load_partition` and `load_partition_with` keep their signatures and allow no file access.

### Language

Supported:

- `let`/`in`, with lazy, mutually recursive bindings. A step that is never used is never evaluated.
- Records `[a = 1, b = a + 1]`: a field can see the other fields.
- Lists `{1, 2}`, ranges `{1..10}`.
- Functions `(x, optional y as number) as number => …` and `each … _ …`. `[Col]` is `_[Col]`, and
  `@name` refers to the binding itself.
- `if`/`then`/`else`, `try` (alone, `otherwise`, `catch (e) =>`), `error` (text or record).
- `meta`: evaluated, then ignored.
- Field access `x[f]`, `x[f]?`, projection `x[[a], [b]]`.
- Item access `x{0}`, `x{0}?`, and `table{[Key = value]}`.
- Operators: arithmetic, `&` (text, lists, records, tables, date & time), comparisons, `and`, `or`,
  `not`, `??`, `is`, `as`.
- Literals: numbers (decimal, exponent, hex), text with `#(…)` escapes, `#date`, `#datetime`,
  `#datetimezone`, `#time`, `#duration`, `#binary`, `#table` (header as a `type table`, a list of
  names, or a column count), `#infinity`, `#nan`.
- Type expressions: `type text`, `type nullable number`, `type table [A = text, B = Int64.Type]`,
  `type {number}`, `type [a = text]`, function types (parsed only).

Not supported, each an `UnsupportedSource`:

- section documents (`section Section1; …`): a model's queries are the members of one section,
  `Section1`, which `#shared` and `#sections` give (*The shared environment*)
- a two-argument comparer function among several sort criteria, or in `Table.Max`, `Table.Min`
  and the other functions that take sort criteria (`Table.Sort` and `List.Sort` take one alone or
  with an `Order`)
- functions that read the clock (`Date.IsInCurrentYear`, …), except `DateTimeZone.UtcNow`,
  `DateTimeZone.FixedUtcNow` when the caller gives the time (`SourceOptions::clock_utc_ms`), and
  `DateTime.LocalNow`, `DateTimeZone.LocalNow` and their `Fixed` forms when it also gives the
  offset (`clock_local_offset_minutes`)
- random functions (`Number.Random`, `Number.RandomBetween`, `Text.NewGuid`, `List.Random` without a
  seed) when the caller gives no time
- conversions to `datetimezone` of a value without an offset, except `DateTimeZone.From` and
  `FromText` when the caller gives the offset
- every connector (`Sql.Database`, `Web.Contents`, `SharePoint.*`, …), except
  `DatabricksMultiCloud.Catalogs` / `Databricks.Catalogs` when the Databricks connector is allowed
  and `Sql.Database` / `Sql.Databases` when the SQL Server one is ([tds.md](tds.md)), `PostgreSQL.Database`
  when the PostgreSQL one is, `MySQL.Database` when the MySQL one is ([mysql.md](mysql.md)), `Web.Contents`
  when the Web one is and `OData.Feed` when the OData one is ([odata.md](odata.md)), and
  `SharePoint.Files` / `SharePoint.Contents` / `SharePoint.Tables` when the SharePoint one is
  ([sharepoint.md](sharepoint.md))

How unknown names are reported:

- An unknown dotted name: ``M function `X` is not supported by BIcraft`` (BIcraft cannot tell
  a name nothing defines from a library function it lacks; Desktop gives the missing-name error).
- An unknown plain name (a query or parameter not supplied in `shared`, a misspelt step, a
  recursion written without `@`): Power Query's `Expression.Error` "The import X matches no
  exports. Did you miss a module reference?", raised where the name is read, so `try` catches
  it (*Names and scopes in Power BI Desktop*).

### Evaluation model

- **Names.** A name is looked up in the innermost scope first: the fields of the record being
  built (so `[Threshold = 3, A = Threshold]` gives `A = 3`), then each enclosing `let`, record or
  function, then the shared queries and parameters (`SourceOptions::shared`, evaluated once each,
  lazily, in any order, and allowed to reference each other), then the library. Another record's
  fields are never in scope. A plain name inside the initializer of the `let` variable or record
  field of that name does not see that binding (the M specification's exclusive identifier
  references, the same for `let` and records): `let x = 1 in [x = x]` is `[x = 1]`, and with no
  enclosing `x` the name is bound nowhere (the missing-name error where it is read). `@x`, an
  inclusive reference, does see it: recursion is written
  `let f = (n) => if n = 0 then 1 else n * @f(n - 1) in f(5)` (120), and `[x = @x]` is the
  cyclic-reference error. Power BI Desktop 2.160.1233.0 does the same, in `let` and records
  alike (*Names and scopes in Power BI Desktop*). A shared query naming itself stays a cyclic
  reference. Pinned by
  `a_plain_name_in_its_own_initializer_reads_the_enclosing_scope` and
  `an_inclusive_reference_sees_the_binding_being_initialized` (`tests_shared.rs`). A parameter's
  `meta` record does not change its value: `6 meta
  [IsParameterQuery=true, Type="Number"]` is 6 and `"6"` stays text. Pinned by
  `shared_expressions_in_record_initializers` (crates/data) and
  `import_m_reads_a_parameter_in_a_record_initializer` and `query_preview_reads_a_shared_expression_in_a_record` (crates/engine).
- **Errors.** An M error (`error`, a failed conversion, a missing field) can be caught with
  `try`. Inside a list, a record field or a table cell, the error is stored and raised only when
  that value is read.
  - These are *fatal*: an unsupported function, a cap, a file outside the root. `try` does not
    catch them, so an unsupported source never turns silently into fallback data.
  - An M error that reaches the top is `Error::Evaluation { reason, message }`.
  - Error cells of the result load as blanks, unless `strict_errors` is set.
- **Numbers** are doubles or exact decimals (see *Numbers* below). Facets come from the
  library type names (`Int64.Type`, `Currency.Type`, …).
  - Conversions to an integer facet (`Table.TransformColumnTypes`, `Int64.From`) round half to
    even, exactly: 2.5 → 2, 3.5 → 4, −2.5 → −2, `9007199254740993` stays itself.
  - `Currency.Type` keeps 4 decimal places (the decimal rounded half to even).
- **Text** positions and lengths count Unicode scalar values. M counts UTF-16 code units, so the
  two differ only outside the BMP.
- **Comparisons.** Text compares ordinally (by UTF-16 code unit), for the operators and for
  `Table.Sort`/`List.Sort`. Desktop agrees: `10 < 9 < A < Ab < B < Z < _x < a`.
  - `null` sorts first. Sorting is stable.
  - Equality is structural for lists, records and tables. `null = null` is true, and `null < 1` is
    null.
  - Joins and `Table.Group` use M equality: case-sensitive, and `null` keys match.
  - A `Comparer.OrdinalIgnoreCase` criterion is honoured by `Table.Distinct`, `Table.Group` and the
    `List.*` set functions.
- **Dates.** Dates, times and durations are kept in ticks of 100 ns, as the M specification counts
  them (milliseconds before 2026-12-23); a load into a model keeps the milliseconds. Years run 1–9999. Out-of-range arithmetic is
  an M error.

### Numbers

A Power Query number is either a double or a decimal (`Decimal.Type` in the M specification).
BIcraft keeps a decimal in the .NET `System.Decimal` layout (a 96-bit mantissa, 0 to 28 decimal
places, a sign; `crates/data/src/m/decimal.rs`, `Num` in `value.rs`), which gives the results
below. Every rule below was settled by probing
Desktop 2.158.1304.0 (*Desktop agreement*, round 3).

**Where decimals come from.**

| Source | Rule |
|---|---|
| Literals, `Number.FromText`, `Number.From(text)`, `Value.FromText`, text → `type number`, `Json.Document`, `Excel.Workbook` cells | A **decimal** when the text has more than 15 significant digits or more than 15 decimal places and fits a decimal (`123456789012345678`, `0.1234567890123456789`, `1e-16`; digits past 28 places round half to even). Otherwise a **double** (`2.50`, `0.1`, `1e-15`, `1e30`, `1e-29`). |
| Hex literals, `{1..n}` | Integers: a double up to 15 digits, else a decimal. |
| `Decimal.From`, `Decimal.Type` | A decimal. A double converts with 15 significant digits (`1/3` → `0.333333333333333`); NaN, infinities and values beyond ±7.9e28 are an error. |
| `Currency.From`, `Currency.Type` | A decimal rounded half to even to 4 places. |
| `Int64.From` and the other integer types | An exact integer. |
| `Number.Round`, `RoundUp`, `RoundDown`, `RoundTowardZero`, `RoundAwayFromZero` | A decimal, also for doubles within the decimal range (converted with 15 digits). NaN, infinities and larger doubles are returned as they are. |
| `Value.Add`/`Subtract`/`Multiply`/`Divide`, `List.Sum`, `List.Average` with `Precision.Decimal` | Decimal arithmetic. An overflow gives ±∞, a division by zero ±∞ or NaN. |
| Negation, `Number.Abs`, `List.Max`/`Min`, record fields, table cells, `type number`, `Number.From(number)`, the first row of `Table.AddIndexColumn` | The value as it is. |

Everything else computes in **double**: the operators `+ - * /` (M specification),
comparisons and equality (`123456789012345678 = 123456789012345679` is true, and
`List.Distinct` keeps one of them), `Number.Mod`, `IntegerDivide`, `Power`, `Sqrt`,
`List.Sum`/`Average`/`Product`/`Median`/`StandardDeviation` by default, `List.Numbers`.

**Decimal → double.** A decimal read from text converts to the nearest double. A computed
decimal converts as the documented OLE Automation function `VarR8FromDec` does (the mantissa as a
double divided by the double `10^scale`), which reproduces Desktop's results, sometimes one unit
off the nearest double: `Value.Divide(29, 7, Precision.Decimal)` gives `4.1428571428571423`, not `…432`. Desktop loads the same doubles into VertiPaq.

**Double → decimal** (`VarDecFromR8`): rounded to 15 significant digits, trailing zeros
removed: `2.5` → `2.5`, `1.005` → `1.005`, `1e20/3` → `33333333333333300000`.

**Decimal arithmetic** follows .NET: sums and products are exact when they fit, else rounded
half to even; a quotient is exact at the smallest scale that holds it (`2.680 / 2` → `1.340`,
`12.000 / 0.01` → `1200.0`), else rounded at 28-29 significant digits.

**`Number.Round(x, digits, mode)`** on a decimal:

1. `s = x × 10^digits` (decimal).
2. When `s` is exactly halfway (fractional part .5), `mode` decides, and the result keeps the
   scale: `Up` adds 0.5, `Down` subtracts 0.5, `AwayFromZero` moves away from zero, `ToEven`
   (the default) towards the even neighbour, `TowardZero` truncates (scale 0).
3. Otherwise `s ± 0.5` (decimal, so a 29-digit value first rounds to 28-29 digits), truncated.
4. The result is divided by `10^digits` (decimal division, so exact quotients keep the scale).

So the mode only breaks ties, and ties keep a trailing zero: `Number.Round(2.675, 2)` →
`2.680`, `Number.Round(-2.5)` → `-2.0` (loaded as −0.0 from `-0.5`), `Number.Round(2.25, 1)` →
`2.20`, `Number.Round(10/4)` → `2.0`, but `Number.Round(2.674, 2)` → `2.67`,
`Number.Round(2.675, 2, RoundingMode.TowardZero)` → `2.67`, `Number.Round(1250, -2)` → `1200`.
More than 28 digits leaves the value as it is, fewer than −28 gives 0, a fractional `digits`
leaves the value as it is. `RoundUp` and the like scale, take the ceiling (floor, …) and divide
back: `Number.RoundUp(123456789012345678.1)` → `123456789012345679`.

**`List.Average`** in double precision computes `x0 + Σ(x − x0) / n` (deviations from the first
value): `{1, 2, 4}` → `2.333333333333333`, `{-1, 2, 10}` → `3.666666666666667`,
`{-33, 3, 62}` → `10.666666666666664`. These last digits matched 45 Desktop averages.

**Decimals as text.**

- `Text.From` writes every digit of the scale and no exponent: `2.680`, `123456789012345678`,
  `0.0000000000000001`; no sign on zero (`Number.Round(-0.5)` → `0.0`).
- `Number.ToText` formats decimals from their exact digits, rounding half away from zero: `F20`,
  `N0` (`123,456,789,012,345,678`), `E3` (`1.235E+017`), `G5` (`1.2346E+17`), `G` without
  precision (all digits), `D20`, `X` (`1B69B4BA630F34E`), `P` and custom patterns.
- Whole doubles below 2^96 are written out in full (`1152921504606846976`), larger ones in the
  round-trip form (`1E+30`). Infinities are `∞` and `-∞`.
- Doubles in `G`/`E` with fewer than 15 digits round their first 15 significant digits half
  away from zero, like the other formats: `Number.ToText(0.125, "G2")` → `0.13`.

### Binary columns

A Power BI model holds no binary column: Microsoft Learn (*Data types in Power BI*, "Binary type",
read 2026-12-23) says that such columns are not supported in the model and advises removing them
as a query's last step. Since 2026-12-23 (G68) a load leaves them out, whatever the source, and
names them in its `warnings`; before, one binary value refused the whole table. The fast path of a
Parquet file does not read them, so damage in such a column alone does not stop the load. This holds for
the columns whose M type is `binary`; a binary value in a column of no type (`any`) is still
refused, with its row.

- **Databases.** SQL Server, PostgreSQL, MySQL, Oracle, Db2, SAP HANA, BigQuery, Trino, Hive and Spark, Athena, OpenSearch and OData are asked for the table's columns
  first and then for the others only (`Source::may_hold_binary`). A column that is read all the
  same (a native query's, a grouping's, or Snowflake's and Databricks', which are not sent one
  more billed statement to learn the columns) is dropped.
- **Types BIcraft does not read.** A table with an Oracle `BFILE`, an SAP HANA
  spatial column, an Athena `varbinary` or an OpenSearch `binary` field loads
  without it. A large text (`CLOB`, `NCLOB`, `DBCLOB`) of Db2, Oracle and SAP HANA is read whole since 2027-01-01.
- **File listings.** `Folder.Files`, `Folder.Contents`, `SharePoint.Files`, `SharePoint.Contents`,
  HDFS, Amazon S3 and Azure listings load without `Content` and `Attributes` (a record on every
  row).
- **A project that declares a binary column** (written elsewhere; a PBIX cannot be saved with one): its values are blank, and
  `model.refresh` says so in its `warnings`. `model.refresh_schema` adds none.
- The editor's preview shows the values as `[Binary]`.

What Power BI Desktop does with such a column when it loads was not observed here. A Parquet file
or a database file with a binary column is read by the general path, not by the fast one. The rows of an answer
kept until its columns of no type have one are kept without the binary columns.

### Conversions and text (as Desktop does them)

**`Table.TransformColumnTypes`, `*.From`, `*.FromText`.** These use the culture argument (text,
or a record with `Culture`), else `SourceOptions::culture`.

- **Numbers.** Surrounding blanks are ignored and group separators are accepted (`1,234.5` in
  en-US). `(2.5)` is −2.5; `NaN` is read, `Infinity` and `0x1F` are not. In fr-FR the group separator is exactly U+202F: a plain or no-break space makes the value
  an error.
- **Dates.** A `date` accepts ISO dates, the culture's short date and month names
  (`Jan 7, 2026`). Text with a time part is an error.
- **Second argument.** `*.FromText(text, "fr-FR")` reads a text second argument as a culture.
  `*.ToText(value, "yyyy-MM")` reads it as a format.

**Default text.** This is what `Text.From` and `*.ToText` without a format produce:

- **Whole numbers** are written in full: `100000000000000000000`.
- **Other doubles** use the .NET Framework round-trip form: 15 significant digits when they
  read back to the same double, else 17. So `0.1 + 0.2` → `0.30000000000000004`, and `1e-5` →
  `1E-05`. Decimals: see *Numbers*.
- **Dates and times.**
  - Dates use the culture's short date (`1/5/2026`, `05/01/2026`).
  - Datetimes add the long time without fractions of a second (`1/5/2026 1:04:05 PM`).
  - `time` values use the short time (`9:05 AM`, `09:05`).
- **Durations** are written as `d.hh:mm:ss[.fffffff]`.

**Formats.**

- **Fixed formats.** `F`, `N`, `P` and custom patterns round half away from zero, after
  limiting the value to 15 significant digits: `Number.ToText(2.5, "F0")` → `3`.
- **Separators.** `N` groups digits with the culture's separator. `P` writes `25,6 %` in fr-FR
  and `25.6%` in en-US.
- **Culture names.** Month and day names, and their abbreviations, are tabulated for en, fr
  (`janv.`, `lun.`), de and es. The other languages use the English names.

**Other behaviour Desktop confirmed.**

| Function | Behaviour |
|---|---|
| `Text.Proper` | A letter that does not follow a letter starts a word: `O'Neil`, `2Nd`. |
| `Text.Middle` | A start beyond the end gives `""`. |
| `Text.BeforeDelimiter`, `Text.AfterDelimiter`, `Text.BetweenDelimiters` | `null` input reads as `""`. |
| `Table.PromoteHeaders` | Text and numbers are promoted. Other scalars are promoted only with `[PromoteAllScalars = true]`. A `null` keeps the column's name. Duplicates get `_1`, `_2` (not compared with Desktop). |
| `List.Sum`, `List.Average`, `List.Min` | Of an empty or all-null list: `null`. |

### Library

| Area | Functions |
|---|---|
| Tables | `#table`, `Table.FromRows`, `FromRecords`, `FromColumns`, `FromList`, `FromValue`, `ToRows`, `ToRecords`, `ToColumns`, `TransformRows`, `Column`, `ColumnNames`, `ColumnCount`, `RowCount`, `IsEmpty`, `First`, `Last`, `FirstValue`, `HasColumns`, `PromoteHeaders`, `DemoteHeaders`, `TransformColumnTypes`, `TransformColumns`, `RenameColumns`, `SelectColumns`, `RemoveColumns`, `ReorderColumns`, `DuplicateColumn`, `PrefixColumns`, `SelectRows`, `AddColumn`, `AddIndexColumn`, `Sort`, `Distinct`, `FirstN`, `LastN`, `Skip`, `RemoveFirstN`, `RemoveLastN`, `Range`, `ReverseRows`, `Repeat`, `InsertRows`, `ReplaceValue`, `ReplaceErrorValues`, `RemoveRowsWithErrors`, `SelectRowsWithErrors`, `Group` (global or local), `NestedJoin` and `Join` (every `JoinKind`, below), `ExpandTableColumn`, `ExpandRecordColumn`, `ExpandListColumn`, `Combine`, `FillDown`, `FillUp`, `Unpivot`, `UnpivotOtherColumns`, `Pivot`, `SplitColumn`, `CombineColumns`, `Transpose`, `Max`, `Min`, `MatchesAnyRows`, `MatchesAllRows`, `Contains`, `PositionOf`; `Buffer`, `StopFolding`, `AddKey` and `ReplaceKeys` return their input |
| Lists | `List.Count`, `NonNullCount`, `IsEmpty`, `Sum`, `Product`, `Average`, `Min`, `Max`, `Median`, `Mode`, `StandardDeviation`, `First`, `Last`, `FirstN`, `LastN`, `Skip`, `RemoveFirstN`, `RemoveLastN`, `Range`, `Reverse`, `Distinct`, `Sort`, `Transform`, `TransformMany`, `Select`, `Contains`, `ContainsAny`, `ContainsAll`, `PositionOf`, `Combine`, `Zip`, `Numbers`, `Dates`, `DateTimes`, `Durations`, `Times`, `Repeat`, `RemoveNulls`, `RemoveItems`, `Difference`, `Intersect`, `Union`, `Accumulate`, `Generate`, `AnyTrue`, `AllTrue`, `MatchesAny`, `MatchesAll`, `Single`, `SingleOrDefault`, `InsertRange`, `ReplaceValue`, `Split`, `Alternate`, `Buffer` |
| Text | `Text.From`, `Upper`, `Lower`, `Proper`, `Trim`, `TrimStart`, `TrimEnd`, `Clean`, `Length`, `Start`, `End`, `Middle`, `Range`, `At`, `Contains`, `StartsWith`, `EndsWith`, `PositionOf`, `PositionOfAny`, `Replace`, `ReplaceRange`, `Insert`, `Remove`, `RemoveRange`, `Select`, `Split`, `SplitAny`, `Combine`, `PadStart`, `PadEnd`, `Repeat`, `Reverse`, `ToList`, `BeforeDelimiter`, `AfterDelimiter`, `BetweenDelimiters`, `Format`, `FromBinary`, `ToBinary`; `Character.FromNumber`, `ToNumber`; `Lines.FromText`, `FromBinary`, `ToText` |
| Numbers | `Number.From`, `FromText`, `ToText` (`G`, `R`, `F`, `N`, `P`, `D`, `E`, `X` and `0`/`#`/`,`/`.`/`%` patterns), `Round` (with `RoundingMode`), `RoundUp`, `RoundDown`, `RoundTowardZero`, `RoundAwayFromZero`, `Abs`, `Sign`, `Sqrt`, `Power`, `Exp`, `Ln`, `Log`, `Log10`, `Mod`, `IntegerDivide`, `IsEven`, `IsOdd`, `IsNaN`; `Int64.From` and the `Int32`, `Int16`, `Int8`, `Byte`, `Double`, `Single`, `Decimal`, `Currency` and `Percentage` variants; `Logical.From`, `FromText`, `ToText`; `Value.Equals`, `Compare`; `Precision.Double`/`Decimal` in `Value.Add`/`Subtract`/`Multiply`/`Divide`, `List.Sum`, `List.Average` |
| Dates | `Date.From`, `FromText`, `ToText`, `Year`, `Month`, `Day`, `DayOfWeek`, `DayOfWeekName`, `DayOfYear`, `DaysInMonth`, `WeekOfYear`, `WeekOfMonth`, `QuarterOfYear`, `MonthName`, `IsLeapYear`, `AddDays`, `AddWeeks`, `AddMonths`, `AddQuarters`, `AddYears`, `StartOf…` and `EndOf…` (`Day`, `Week`, `Month`, `Quarter`, `Year`), `ToRecord`; `DateTime.From`, `FromText`, `ToText`, `Date`, `Time`, `AddZone`, `ToRecord`; `DateTimeZone.From`, `FromText`, `ToText`, `RemoveZone`, `ZoneHours`, `ZoneMinutes`, `ToUtc`, `SwitchZone`; `Time.From`, `FromText`, `ToText`, `Hour`, `Minute`, `Second`, `StartOfHour`, `EndOfHour`; `Duration.From`, `FromText`, `ToText`, `Days`, `Hours`, `Minutes`, `Seconds`, `TotalDays`, `TotalHours`, `TotalMinutes`, `TotalSeconds` |
| Records, values | `Record.Field`, `FieldOrDefault`, `FieldNames`, `FieldValues`, `ToList`, `FieldCount`, `HasFields`, `AddField`, `RemoveFields`, `RenameFields`, `SelectFields`, `TransformFields`, `Combine`, `ToTable`, `FromList`, `FromTable`; `Value.Is`, `As`, `ReplaceType` (renames and retypes table columns), `Metadata`, `RemoveMetadata` (*Metadata on values*), `FromText`, `Add`, `Subtract`, `Multiply`, `Divide`; `Error.Record`; `Function.Invoke`; `Diagnostics.Trace` |
| Splitters, combiners, replacers | `Splitter.SplitTextByDelimiter`, `SplitTextByAnyDelimiter` (`QuoteStyle.Csv` quoting), `SplitTextByPositions`, `SplitTextByLengths`, `SplitByNothing`; `Combiner.CombineTextByDelimiter`; `Replacer.ReplaceText`, `ReplaceValue`; `Comparer.Ordinal`, `OrdinalIgnoreCase`, `FromCulture` |
| Binary | `Binary.FromText` (base64, hex), `ToText`, `FromList`, `ToList`, `Length`, `Buffer`, `Decompress` (`Compression.Deflate`, which is raw DEFLATE, and `Compression.GZip`); `#binary` |
| Sources | `File.Contents`, `Folder.Files`, `Folder.Contents` (sandboxed), `Csv.Document`, `Json.Document`, `Excel.Workbook` |

Enumerations: `Order`, `JoinKind`, `MissingField`, `GroupKind`, `QuoteStyle`, `Compression`,
`BinaryEncoding`, `Occurrence`, `RoundingMode`, `Day`, `ExtraValues`, `TextEncoding`.

Type names: `Int64.Type` and the other number facets, `Text.Type`, `Date.Type`, and so on.
`Culture.Current` is the options' culture.

#### Added in M11.34

Each function follows its Microsoft Learn reference page
(`learn.microsoft.com/powerquery-m/<function name, dots as dashes, lower case>`, e.g.
`list-percentile`); the tests (`crates/data/src/m/tests_library.rs`) evaluate the pages'
examples and the edge cases below. The code is ported from DashCraft's `crates/pbi-m/src/stdlib/`
at commit `0958fd82` (MIT, see THIRD_PARTY_NOTICES.md) where it fitted bicraft's values
(`lib/list_more.rs`, `lib/table_more.rs`, `lib/misc_more.rs`). None of these was compared with
Desktop: the M oracle data covers none of them.

| Area | Functions and behaviour |
|---|---|
| Lists | `List.Modes` (every most frequent value, in order of first appearance; an empty list is an error since 2026-12-23, as its page says), `Covariance` (population; lists of different lengths are an error), `Percentile` (`PercentileMode.ExcelInc`, the default, `ExcelExc`, `SqlDisc`, `SqlCont`; one percentile or a list; `null` for an empty list), `MaxN` / `MinN` (a count or a condition, nulls left out unless asked, a count past the end gives the whole list), `PositionOfAny` (`Occurrence.First`, `Last`, `All`), `Positions`, `IsDistinct` (with a comparer), `RemoveMatchingItems`, `RemoveRange` (an offset past the end is an error), `ReplaceMatchingItems`, `ReplaceRange`, `DateTimeZones`. `List.Mode` now returns, among the most frequent values, the one whose run ends last (`List.Mode({"A", 1, 2, 3, 3, 4, 5, 5})` is 5, as on Learn) and an empty list is an error |
| Tables | `Table.AddJoinColumn`, `AddRankColumn` (`RankKind.Competition`, the default, `Dense`, `Ordinal`; rows in rank order), `AggregateTableColumn`, `AlternateRows`, `ApproximateRowCount`, `ColumnsOfType`, `CombineColumnsToRecord`, `ContainsAll`, `ContainsAny` (partial records match, as `Table.Contains`), `FindText` (text anywhere in a cell, nested values included, within the evaluation depth), `IsDistinct`, `MaxN`, `MinN` (stable: rows that tie keep their order), `Partition`, `PositionOfAny`, `RemoveMatchingRows`, `ReplaceMatchingRows` (whole rows unless equation criteria name the columns), `RemoveRows`, `ReplaceRows`, `Schema` (its 19 columns), `SingleRow` (an error unless exactly one row), `Split`, `SplitAt`, `ToList` (default combiner: texts joined with commas), `TransformColumnNames` |
| Numbers | `Number.BitwiseAnd`, `BitwiseOr`, `BitwiseXor`, `BitwiseNot`, `BitwiseShiftLeft`, `BitwiseShiftRight` (64-bit integers; a fraction or a number out of range is an error; shift counts modulo 64; null gives null); constants `Number.PI`, `E`, `Epsilon`, `PositiveInfinity`, `NegativeInfinity`, `NaN` |
| Binary, JSON | `Binary.From` (null, binary, or a text decoded as `Binary.FromText`), `Combine`, `Range` (offsets clamp to the end), `Split` (page size at least 1), `ApproximateLength`; `Json.FromValue` (records and tables as objects, lists as arrays, dates `yyyy-MM-dd`, times `HH:mm:ss[.fff]`, durations as ISO 8601, binary as base64, `/` and non-ASCII escaped; functions and types are an error), UTF-8 unless an encoding is given |
| Values, types, records | `Value.Type`, `Value.ReplaceMetadata` (*Metadata on values*), `Value.NullableEquals`; `Type.Is`, `IsNullable`, `NonNullable` (`any` gives `anynonnull`), `TableColumn`; `Record.ReorderFields` (the listed fields take the listed fields' places, others stay; `MissingField` honoured); `Time.ToRecord`, `DateTimeZone.ToRecord` |
| Splitters | `Splitter.SplitTextByEachDelimiter` (each delimiter once, in order; `startAtEnd`), `SplitTextByRanges`, `SplitTextByRepeatedLengths`, `SplitTextByWhitespace` (`QuoteStyle.Csv` by default), `SplitTextByCharacterTransition` (a list of characters or a function on each side) |

Enumerations added: `PercentileMode`, `RankKind`. A list range of single characters
(`{"a".."z"}`, as in Learn's examples) is now evaluated. Hostile inputs are capped: lists, binary
pages and split parts count against `Limits::max_rows`, binary values against `max_bytes`,
`Json.FromValue` and `Table.FindText` nesting against `max_eval_depth`, and counts past the
addressable range clamp.

#### Added in G108

Each function follows its Microsoft Learn reference page (same URL scheme as above); the tests
(`crates/data/src/m/tests_library_more.rs`, `tests_library_types.rs` for the 2026-11-30 lot,
`tests_library_lot3.rs` for the third lot, also of 2026-11-30, `tests_library_lot4.rs` for the
fourth lot, of 2026-12-01, `tests_library_lot5.rs` for the fifth lot, of 2026-12-02, and
`tests_library_lot6.rs` for the sixth lot, of 2026-12-11, and `tests_access.rs` for the tenth lot, of 2026-12-13) evaluate
the pages' examples and the edge cases below.
Their parameter counts are those Desktop 2.159.1231.0 listed for them in `#shared` (the
`library_only` list of `crates/mlang/tests/oracle/m_signatures.json`); their parameter names and
types come from the reference pages and were not recorded on Desktop. None of their results was
compared with Desktop.

| Area | Functions and behaviour |
|---|---|
| Clock tests | `Date.IsInCurrent…`, `IsInNext…`, `IsInPrevious…` (`Day`, `Week`, `Month`, `Quarter`, `Year`), `IsInNextN…` and `IsInPreviousN…` (`Days`, `Weeks`, `Months`, `Quarters`, `Years`), `IsInYearToDate`; `DateTime.IsInCurrent…`, `IsInNext…`, `IsInPrevious…` (`Hour`, `Minute`, `Second`) and their `N…s` forms. The value (a date, datetime or datetimezone; a datetimezone is moved to local time first) and the local clock are each placed in a numbered period of the unit, and the numbers are compared: the same, one after, one before; the next or previous N never include the current period; year to date is the current year, on or before today. Weeks start on the culture's first day. A count must be whole; null gives null. Without the caller's clock (*Clock* below) they are unsupported |
| Local time | `DateTimeZone.ToLocal` (the same instant at the local offset), `DateTime.FromFileTime`, `DateTimeZone.FromFileTime` (100-nanosecond ticks since 1601-01-01 UTC, at the local offset); unsupported without the caller's clock |
| Numbers | `Number.Atan2(y, x)`, `Sinh`, `Cosh`, `Tanh`, `Combinations`, `Permutations` (whole non-negative counts; a subset larger than the set gives 0; computed term by term in doubles and stopped once infinite, so a huge count costs little) |
| Combiners | `Combiner.CombineTextByEachDelimiter` (the delimiters in turn; fewer delimiters than gaps is an error), `CombineTextByLengths`, `CombineTextByPositions` (each text cut where the next position starts, the last one whole), `CombineTextByRanges` (offset and length, a null length keeps the whole text): each text is written over the optional template, which grows with spaces where needed; null items are empty. `CombineTextByDelimiter` and `CombineTextByEachDelimiter` now read their quote style: with `QuoteStyle.Csv`, a text holding a delimiter or a quote is quoted, its quotes doubled |
| Comparers | `Comparer.Ordinal` and `OrdinalIgnoreCase` called with two values give -1, 0 or 1 (texts by UTF-16 code units, upper-cased for the second); a culture comparer answers by its culture's order since 2026-12-23 (*Second pass over the reference pages*). `List.Sort` takes a two-argument comparer, alone or with an `Order` (a stable merge sort of ours, one call per comparison, which ends even when the comparer is not a consistent order); `Table.Sort` too (2026-11-30, G21), the comparer called with two rows as records |
| Joins (2026-11-30, G21) | Every `JoinKind` of the public reference: `Inner`, `LeftOuter`, `RightOuter`, `FullOuter`, `LeftAnti`, `RightAnti`, `LeftSemi`, `RightSemi`. `Table.Join`: the matched pairs in the left table's order (a left row without a match in place for left and full outer, right columns null), then for right and full outer the right rows no left row matched, in the right table's order, left columns null; the anti and semi kinds keep one side's rows and only its columns. `Table.NestedJoin`: the left rows the kind keeps, each with its matching right rows nested, then for right outer, full outer and right anti one row per key of the right rows left over (right semi: of the right rows matched), left columns null. Inner, left outer and left anti were compared with Desktop (round 1); the other kinds' row order and the anti/semi columns of `Table.Join` are not |
| Lists, durations | `List.FindText` (the text items that contain the text, case-sensitive; other items are skipped), `Duration.ToRecord` (`Days`, `Hours`, `Minutes`, `Seconds` with its fraction; a negative duration has negative parts) |
| URIs, GUIDs | `Uri.EscapeDataString` (every UTF-8 byte but letters, digits and `- . _ ~` as `%XX`), `Uri.BuildQueryString` (fields as `name=value` joined by `&`, both escaped; a list value repeats the name; values must be texts); `Guid.From` (32 hex digits, alone or 8-4-4-4-12, optionally in braces or parentheses, to lower-case 8-4-4-4-12) |
| Arguments | `Error.Record`'s `parameters` (a list) and `errorCode` (a text): the error's record in `try` then also has `Message.Format` (the message), `Message.Parameters` and `ErrorCode`, which an `error` raised from such a record keeps, null when not given (the page's first example, since 2026-12-23); any other error has the three fields `Reason`, `Message`, `Detail`. `Splitter.SplitTextByDelimiter`'s `csvStyle`: `CsvStyle.QuoteAfterDelimiter` (the default, a quote opens a quoted part only at the start of a field) or `CsvStyle.QuoteAlways` (anywhere) |
| Parameter types | Every library call checks its arguments against the catalogue's parameter types (`bicraft-mlang`, the types Desktop reports) before running: another kind, or null where the type is not nullable and the parameter not optional, is the error `We cannot convert the value … to type …`. A function written in M checks its typed parameters (`(x as number) =>`) the same way; an optional parameter left out passes. A stored error value passes, for the function to raise when it reads it. Return types (`as number` after the parameters) are still not checked |
| Types (2026-11-30) | Types keep what the type expression says: a list type its item type, a record type its optional fields and whether it is open (`...`), a function type its parameters and return type, a table type its keys and partition key. `Type.ListItem` (`any` for `type list`), `Type.RecordFields` (each field as `[Type, Optional]`), `Type.ForRecord(fields, open)` (each field given as `[Type, Optional]`), `Type.IsOpenRecord` (the primitive `record` type is open), `Type.OpenRecord`, `Type.ClosedRecord` (the fields kept); `Type.FunctionParameters` (name to type), `Type.FunctionRequiredParameters`, `Type.FunctionReturn` (the primitive `function` type has no parameter and returns `any`), `Type.ForFunction([ReturnType, Parameters], min)` (the first `min` parameters required, the rest optional; `min` above the count is an error); `Type.TableRow` (a closed record type of the columns), `Type.TableSchema` (what `Table.Schema` gives for an empty table of the type), `Type.TableKeys` (`[Columns, Primary]` records), `Type.AddTableKey`, `Type.ReplaceTableKeys` (a column the type does not have, or a second primary key, is an error), `Type.TablePartitionKey` (null when none), `Type.ReplaceTablePartitionKey`. `Type.Union` is our reading: `none` types add nothing; types of one kind give that kind, nullable when one is, with the facet all share and, for records and tables with the same field names, each field the union of its types; types of several kinds give `any`, or `anynonnull` when none is nullable; an empty list gives `none`. `Value.Type` of a library function gives its catalogue signature, of a function written in M its parameters (untyped ones `any`, return `any`), of a record a closed record type whose fields are `any`. Tables carry keys since the third lot (below) |
| Functions, expressions | `Function.From(type, f)`: a function of the type (its argument count checked against it, `Value.Type` gives the type) that calls `f` with its arguments as one list. `Expression.Identifier` (a regular identifier as is, else `#"…"` with quotes doubled, keywords quoted); `Expression.Constant` (null, logicals, numbers in their shortest form or `#nan`, `#infinity`, `-#infinity`, texts quoted with `#(cr)`, `#(lf)`, `#(tab)` and `#(XXXX)` for other control characters, `#date`, `#datetime`, `#datetimezone`, `#time`, `#duration` with their parts, fractional seconds as decimals; other values are an error). `Value.Optimize` gives its value back (a folding hint) |
| URIs (2026-11-30) | `Uri.Parts`: `Scheme` and `Host` lower-cased, `Port` (written, else 80 for http and ws, 443 for https and wss, 21 for ftp, -1 otherwise), `Path` as written (`/` when empty), `Query` a record of the `%XX`- and `+`-decoded fields (a name given more than once holds a list of its values), `Fragment`, `UserName`, `Password` (empty texts when absent); a URI without scheme and host is an error. `Uri.Combine`: the relative reference resolved against the base by the steps of RFC 3986 section 5.2 (dot segments removed); a base without scheme is an error |
| Binary formats (2026-11-30) | A binary format reads a value from the start of a binary value; bytes left over are ignored, too few bytes is a `DataFormat.Error`. Numbers are big-endian unless `BinaryFormat.ByteOrder(format, ByteOrder.LittleEndian)` (0; `BigEndian` is 1) says otherwise: `Byte`, `SignedInteger16/32/64`, `UnsignedInteger16/32/64` (64-bit values beyond 15 digits as decimals), `Single`, `Double`, `Null` (reads nothing), `7BitEncodedUnsignedInteger` (seven bits a byte, lowest first, a set high bit continuing; more than ten bytes is an error) and `7BitEncodedSignedInteger` (the same 64 bits read as signed). Combinators: `Binary(length)` (the rest when omitted), `Text(length, encoding)` (UTF-8 by default), `List(format, countOrCondition)` (to the end of the data; a count; a format that reads the count; or a condition: items are read while it holds, the first item it is false for kept and ending the list, as the reference's example shows), `Record` (fields in turn), `Length(format, length)` (the format reads within that many bytes, which are always used up), `Choice(format, choose)` (reads a value, then reads with the format `choose` gives for it; a last function combines the two values, since 2026-12-23), `Transform(format, f)`. A length may be a number or a format that reads it. A function that is not a binary format is an error. Bounds of ours: formats nest at most 200 deep (built or read, so a choice that keeps choosing stops), a list stops when an item reads no byte, and a count read from the data is held to the row limit. `BinaryFormat.Decimal` and `BinaryFormat.Group` came with the third lot (below) |
| Compression, lines (2026-11-30) | `Binary.Compress` with `Compression.Deflate` or `GZip` (our deflate encoder at its default level, so the bytes need not be the ones another engine writes; `Binary.Decompress` reads them back; a gzip header with no name or time); other kinds are unsupported, as for `Binary.Decompress`. `Lines.ToBinary(lines, separator, encoding, includeByteOrderMark)`: each line followed by the separator (CR LF by default), encoded as `Text.ToBinary` does (UTF-8 by default), the encoding's byte order mark first when asked. Dotted names whose part starts with a digit (`BinaryFormat.7BitEncodedSignedInteger`) now read as one name |
| XML (third lot, 2026-11-30) | `Xml.Tables(contents, options, encoding)` and `Xml.Document(contents, encoding)` read a text or a binary value (UTF-8 unless a byte order mark or the encoding says otherwise) with the `roxmltree` crate. A document that declares a DTD is refused, so no entity is expanded but the five predefined ones and character references, and nothing outside the document is read; an unknown entity or malformed XML is a `DataFormat.Error`. Bounds of ours: at most 16 nodes per allowed row (a cap error beyond), elements nested at most 256 deep in the values built. The public reference pages give no example of either result, so the shapes are BIcraft's reading. `Xml.Tables` gives the root element as a one-row table; an element's table has, in order of first appearance among the sibling elements of one name, a column per child element name, then `Attribute:name` per attribute (local names; namespace declarations left out), then `Element:Text` when one of them has text of its own (or when all are plain text elements); a cell is null when the element has no such child, the text of a single child with neither attributes nor children (null when empty), else a nested table of those children. The options record is accepted and changes nothing. `Xml.Document` gives rows `Name`, `Namespace` (the URI, empty when none), `Value`, `Attributes` (a table `Name`, `Namespace`, `Value`): the root element as one row; an element's `Value` is the table of its child elements, or its text when it has none; text between child elements is a row with only a `Value`, whitespace there left out. The Power Query editor's Parse › XML (`column_op` `parse_xml`) applies `Xml.Tables` to each text |
| Keys, facets (third lot) | Tables carry keys: `Table.AddKey(table, columns, isPrimary)` (a column the table lacks, or a second primary key, is an error; the values are not checked for uniqueness), `Table.ReplaceKeys(table, keys)` (`[Columns, Primary]` records), `Table.Keys(table)` (the reference's example); `Value.Type` of the table gives them to `Type.TableKeys`, `Value.ReplaceType` takes those of the new type, and the functions that keep a table's columns and pick some of its rows (`Table.SelectRows`, `Sort`, `FirstN`, `Skip`, `Distinct`, …) keep them; others give a table without keys. `Type.Facets(type)`: a record of `NumericPrecisionBase`, `NumericPrecision`, `NumericScale`, `DateTimePrecision`, `MaxLength`, `IsVariableLength`, `NativeTypeName`, `NativeDefaultExpression`, `NativeExpression` (the facet columns of `Table.Schema`; the reference page lists none), null unless set; the named number types (`Int64.Type`, …) set none, which is our reading. `Type.ReplaceFacets(type, facets)`: exactly the record's facets (an unknown name or a value of another kind is an error; null leaves one unset); `Table.Schema` shows a column type's facets |
| Binary formats (third lot) | `BinaryFormat.Decimal`: 16 bytes as .NET stores a decimal, the 96-bit mantissa in three 32-bit parts lowest first, then the word with the scale (bits 16 to 23, at most 28) and the sign (bit 31), every part little-endian whatever `ByteOrder` says (our reading); other bits set is a `DataFormat.Error`. `BinaryFormat.Group(keyFormat, items, extra, lastKey)`: each item `{key, format, occurrence, default, transform}` with `BinaryOccurrence.Optional` (0), `Required` (1) or `Repeating` (2) (the numbers are ours); keys are read to the end of the data, or to `lastKey` (our reading of a parameter the reference does not describe); an unexpected key, or a second one for an item that does not repeat, has its value read with the format `extra` gives for the key and dropped (an error without `extra`); the result lists one value per item in the group's order: a repeating item's values as a list, a missing item its default (`{}` for a repeating one, else null), a missing required item an error, the transform applied only to values read. Both reference examples are tests. A key and value that read no byte end the group |
| Random lists (third lot) | `List.Random(count, seed)`: numbers from 0 (included) to 1 (excluded) from BIcraft's own generator (SplitMix64), so not the numbers another engine draws. A seed (a whole number) gives the same list each time. Without one the list is seeded per evaluation from the caller's clock and the number of unseeded lists already drawn, so two calls differ; without the caller's clock it is unsupported, as `Number.Random` is |
| Views (third lot) | `Table.View(table, handlers)` is evaluated into a table at once: the rows `GetRows` gives (else the table's), with the type `GetType` gives (else the rows' own), its column names and types applied by position as `Value.ReplaceType` does. Without a table both handlers are required; with one, a missing or failing handler falls back to it. The other handlers (`GetRowCount`, `OnTake`, `OnSelectRows`, `GetExpression`, …) are never called: the reference requires each to give what the default operation gives, which BIcraft works out over the rows, so a view folds nothing. `Table.ViewFunction(f)` is `f` (the view's `OnInvoke` is never called, the reference's behaviour when no handler takes the call). `Table.ViewError` and the rest came with the fourth lot (below) |
| Fuzzy matching (third lot) | `Table.FuzzyJoin(table1, key1, table2, key2, joinKind, options)` (inner by default) and `Table.FuzzyNestedJoin(…, newColumnName, joinKind, options)` (left outer by default) are `Table.Join` and `Table.NestedJoin` with rows matched by similarity: a left and a right row match when the mean similarity of their key texts is at least `Threshold` (0.80 by default; from 0 to 1); a null key matches nothing; a key value that is not a text is an error. The similarity is BIcraft's own set-overlap measure, not Desktop's: each text (after `TransformationTable` replaces a whole text equal to a `From` by its `To`, then with `IgnoreCase`, default true, lower-cased and with `IgnoreSpace`, default true, without whitespace) is cut into its pairs of adjacent characters (one character alone for a one-character text), and the score is twice the pairs both share over the pairs both have, counted with repeats (a Dice coefficient, of the Jaccard family; equal texts score 1). `NumberOfMatches` keeps the most similar right rows (ties in table order), listed in table order; `SimilarityColumnName` adds each pair's score to `Table.FuzzyJoin` (unsupported for the other two); `ConcurrentRequests` (1 to 8) and `Culture` are accepted and change nothing. `Table.FuzzyGroup(table, key, aggregatedColumns, options)`: the keys in order of first appearance each join the first group whose first key is similar enough, else start one (equal keys always share a group, null keys group together); a group's key is its most frequent key as written (the first on a tie) and the aggregations are those of `Table.Group`. The reference's three examples are tests; scores near the threshold need not agree with Desktop |
| Cubes (fourth lot, 2026-12-01) | Power Query gets cubes only from analytical connectors, which BIcraft never opens, so the 16 `Cube.*` functions work on BIcraft's own cube view of a table (our representation; no cube result was compared with Desktop). The cube is a table, its tabular view, with a cube behind it: the facts (the rows of the table it started from), its dimensions, its measures and the view's columns. A plain table's cube has one dimension per column, of one attribute, both named after the column, and one measure per column whose non-null values are all numbers (at least one), which sums the column (nulls skipped, null when none); any function of a table is a measure too. Ids are `[Dimension]`, `[Dimension].[Attribute]` or `[Dimension].[Attribute].[Attribute]`, and `[Measures].[Measure]`; names are accepted too. The view starts with no column. `Cube.AddAndExpandDimensionColumn(cube, dimension, attributes, newColumnNames)` adds the attributes as columns (named as given, or `newColumnNames`, a text or a list of the same length; the dimension by id, name or its `Data` table); the view then has a row per combination of the attribute columns' values, in order of first appearance. `Cube.AddMeasureColumn(cube, column, measure)` adds a column holding the measure of each row's facts (an error there is stored in the cell). With measure columns and no attribute column the view is one row, the grand total; with no column it is empty. Columns stay in the order they were added. `Cube.CollapseAndRemoveColumns(cube, columns)` removes attribute or measure columns (an unknown name is an error) and the measures aggregate again over the coarser rows. `Cube.Dimensions` and `Cube.Measures` are navigation tables `Id`, `Name`, `Data` (a dimension's `Data` is the table of its attributes' distinct combinations; a measure's is its function); `Cube.ReplaceDimensions(cube, dimensions)` reads `Name` and `Data` from such a table, each `Data` column naming a fact column. `Cube.DisplayFolders` has no folders: one level, the dimensions then the measures, with a `Kind` (`Dimension`, `Measure`). `Cube.Parameters`, `Cube.Properties` and `Cube.MeasureProperties` are empty `Id`, `Name`, `Data` tables; `Cube.AttributeMemberId`, `Cube.AttributeMemberProperty`, `Cube.MeasureProperty` and `Cube.PropertyKey` give null (the view's values carry no member identity or property). `Cube.ApplyParameter(cube, parameter, arguments)` calls a parameter function with the arguments, which must give a table; a parameter named by text is not found. `Cube.Transform(cube, transforms)` calls each `{function, arguments…}` with the cube so far first, so the steps an analytical connector's navigation writes (`{Cube.AddAndExpandDimensionColumn, "[Year]", {"[Year].[Year].[Year]"}, {"Year"}}`, `{Cube.AddMeasureColumn, "Amount", "[Measures].[Amount]"}`) run on a table. Any other table function gives a plain table, whose cube view starts again from its rows |
| Profiles (fourth lot) | `Table.Profile(table, additionalAggregates)`: one row per column with `Column` (its name), `Min` and `Max` (when the column's non-null values are all of one ordered kind: numbers, texts, dates, datetimes, datetimezones, times, durations or logicals; else null), `Average` and `StandardDeviation` (when they are all numbers; the sample deviation, null under two values), `Count` (rows), `NullCount` and `DistinctCount` (null counted as one value). Each additional aggregate `{name, typeCheck, aggregate}` adds a column: `typeCheck` is called with the column's type and, when true, `aggregate` with the list of its values; else null. A cell holding an error raises it. The reference names the statistics without their rules, so these are our reading |
| Partitions (fourth lot) | Tables carry a partition key, which `Value.Type` gives to `Type.TablePartitionKey` and `Value.ReplaceType` takes from the new type; the functions that keep a table's columns and pick some of its rows keep it, as for keys. `Table.PartitionKey(table)` (the columns, or null), `Table.ReplacePartitionKey(table, key)` (null clears it; a column the table lacks is an error), `Table.PartitionValues(table)` (a column per key column, a row per distinct combination of their values in order of first appearance; a table without a key is one partition: one row, no column, our reading), `Table.FromPartitions(column, partitions, type)` (each `{value, table}` pair's rows, the tables combined as `Table.Combine` does, with a last column of the value, typed `any` unless a type is given; the reference's example is a test). Its partition key is that column, followed by the parts' key when they all have the same one, so nested calls give `{"Year", "Month", "Day"}` (our reading) |
| Views (fourth lot) | `Table.ViewError(record)`, `Value.ViewError` and `Binary.ViewError` give the record marked so that an error raised from it in a view's handler is raised instead of making the view fall back to its table (a record changed afterwards loses the mark). `Binary.View(binary, handlers)` is evaluated at once like `Table.View`: the bytes `GetStream` gives (a binary), else the binary's; without a binary `GetStream` is required; a failing handler falls back to the binary; the other handlers (`GetLength`, …) are never called (the reference's example is a test). `Value.ViewFunction` and `Binary.ViewFunction` are the function itself, as `Table.ViewFunction` is. Desktop's `#shared` has no `Value.View` |
| Fuzzy clusters (fourth lot) | `Table.AddFuzzyClusterColumn(table, column, newColumn, options)`: a last column holding each row's representative value: the column's values are grouped as `Table.FuzzyGroup` groups keys (the same options and similarity, with `Threshold`, `IgnoreCase`, `IgnoreSpace`, `TransformationTable`), and a group's representative is its most frequent value as written (the first on a tie); null stays null; a value that is not a text is an error. `SimilarityColumnName` adds each value's similarity to its representative (null for null). The reference's example is a test |
| Traits, environment (fourth lot) | The reference marks `Value.Lineage` and `Value.Traits` for internal use and describes no result: BIcraft keeps no lineage or traits, so `Value.Lineage` gives null and `Value.Traits` an empty table (no column, no row). `Value.VersionIdentity` gives null (no value has versions). BIcraft's evaluation environment defines no variables: `Variable.Value(name)` is an error naming it, `Variable.ValueOrDefault(name, default)` the default (null when omitted). `Function.InvokeAfter(function, delay)` calls the function at once: an evaluation never waits on a query's timers (a negative delay is an error) |
| Expression trees (fifth lot, 2026-12-02) | `RowExpression.From(function)` and `ItemExpression.From(function)` give the tree of a one-parameter function's body as records with a `Kind` field: the parameter is `RowExpression.Row` / `ItemExpression.Item` (both `[Kind = "Identifier", Name = "_"]`, our reading), `x[c]` is `FieldAccess` (`Expression`, `MemberName`; `RowExpression.Column(c)` builds it), `x{k}` `ElementAccess` (`Collection`, `Key`), a call `Invocation` (`Function`, `Arguments`), `not`, `-`, `+` `Unary` (`Operator` `Not`, `Negative`, `Positive`; `Expression`), the binary operators `Binary` (`Operator` `Equals`, `NotEquals`, `LessThan`, `LessThanOrEquals`, `GreaterThan`, `GreaterThanOrEquals`, `And`, `Or`, `Add`, `Subtract`, `Multiply`, `Divide`, `Concatenate`, `Coalesce`; `Left`, `Right`), `if` `If` (`Condition`, `TrueCase`, `FalseCase`). A part that does not use the parameter is evaluated in the function's environment and becomes `[Kind = "Constant", Value = …]` (a library function or another step is a constant). A part that uses the parameter in anything else (`let`, a list or record, `try`, an optional access `[c]?`), a library function, or a function of another arity is an error; trees deeper than 256 levels too. `Value.Expression(value)`: BIcraft keeps no expression behind a value, so a `Constant` node holding it. Operator names and the parameter node are our reading |
| Well-Known Text (fifth lot) | `Geography.FromWellKnownText`, `Geometry.FromWellKnownText` read OGC Well-Known Text (shape names and `EMPTY` in any case, an optional `Z`, `M` or `ZM` tag, without a tag a third number is `Z` and a fourth `M`; an optional `SRID=n;` prefix becomes a last `SRID` field) into records: `Kind` (`POINT`, `LINESTRING`, `POLYGON`, `MULTIPOINT`, `MULTILINESTRING`, `MULTIPOLYGON`, `GEOMETRYCOLLECTION`), a point's `Longitude`/`Latitude` (geography) or `X`/`Y` (geometry) then `Z`, `M`; `Points` (a line string), `Rings` (a polygon, each ring a line string), `Components` (the others; a multipoint's points written with or without parentheses). `ToWellKnownText(record, omitSRID)` writes them back (`POINT(1 2)`, `POLYGON ((…), (…))`, `MULTIPOINT ((1 2), (3 4))`, an `M` tag when the first point has `M` but no `Z`, `SRID=n;` first when the record has `SRID` and `omitSRID` is not true; coordinates in their shortest form). `GeographyPoint.From(longitude, latitude, z, m, srid)` and `GeometryPoint.From(x, y, z, m, srid)` build a point (`Z`, `M`, `SRID` only when given). Null gives null; a malformed text is a `DataFormat.Error`; non-finite coordinates, an `SRID` that is not a whole number, a record without its fields and collections nested over 64 levels are errors. Spacing, the `SRID` prefix and the fields' order are our reading |
| Inference (fifth lot) | `Text.InferNumberType(text, culture)`: `Percentage.Type` for a trailing `%`, `Int64.Type` for a whole number written without the culture's decimal separator or an exponent that fits 64 bits, else `Double.Type`; text that is not a number in the culture is a `DataFormat.Error`. `Binary.InferContentType(binary)`: `[Content.Type]` from the first 64 KB: the leading bytes of PDF, the Open Packaging packages (spreadsheet, document, presentation, else `application/zip`), compound files (`application/x-ole-storage`), PNG, JPEG, GIF, gzip, Parquet and SQLite; else text (a UTF-8 or UTF-16 byte order mark, or valid UTF-8 without NUL) with `Content.Encoding` (65001, 1200, 1201): `text/html` (a doctype or `<html` first), `text/xml` (another `<` first), `application/json` (an object or list that parses), `text/csv` when the first 50 non-empty lines all split into the same number of fields (at least two) at a comma, semicolon, tab or vertical bar (double quotes enclose fields), with `Csv.PotentialDelimiter` (a table of `PotentialDelimiter` and `ColumnCount`, most columns first), else `text/plain`; other bytes are `application/octet-stream`. The rules, the table's columns and the MIME names are BIcraft's own; fixed-width text (`Csv.PotentialPositionalDelimiter`) is not detected |
| Functions, host (fifth lot) | `Function.ScalarVector(scalarFunctionType, vectorFunction)`: a function of the scalar type (`Value.Type` gives it, its argument count is checked) that passes the vector function a one-row table of its arguments (a column per parameter, named and typed as the type says) and gives the one item of the list it returns (another count or a non-list is an error). BIcraft never batches the calls of a column, which gives the same results when the vector function gives each row its own result, as the reference requires. `Function.IsDataSource(function)`: true for `File.Contents`, `Folder.Contents`, `Folder.Files`, an allowed connector's function and the connector namespaces BIcraft never opens, false otherwise. The reference marks the next ones for internal use and describes no result: `Function.InvokeWithErrorContext(function, context)` calls the function without arguments, `Action.WithErrorContext(action, context)` gives the action, `Table.WithErrorContext(table, context)` and `Table.ReplaceRelationshipIdentity(table, identity)` give the table (BIcraft keeps no error context or relationship identity), `Value.Versions(value)` an empty table and `Module.Versions()` an empty record (no versions, no extension module). `Diagnostics.ActivityId()` and `Diagnostics.CorrelationId()`: two different GUID-shaped texts of BIcraft's own, the same for every call of an evaluation, drawn from the caller's clock; null without it. `Comparer.Ordinal` and `Comparer.OrdinalIgnoreCase` are catalogue functions now (two parameters, a number back), as `#shared` lists them, and behave as before. The context and identity parameters are typed `any`, our reading |
| Native queries, Arrow, workbook (sixth lot, 2026-12-11) | `Value.NativeQuery(target, query, parameters, options)` runs a query in the source's own language on a database's node of an allowed SQL connector (*Native queries* under *Connectors* below); on any other value it is an `Expression.Error`. `Arrow.Document`, `Arrow.FromBinary` and `Arrow.ToBinary` read Arrow IPC files and streams and write streams ([arrow.md](arrow.md)). `Excel.CurrentWorkbook()` reads the workbook a query runs in, which only Excel hosts: refused with that reason. Left, with the reason: `Pdf.Tables` (no PDF reader in the tree: decoding content streams, fonts and text positions, then finding tables in the layout, is a reader of its own; its pages added by the ninth lot, below), `Access.Database` (not attempted: it needs a description of the Access file format under a permissive licence; mdbtools is GPL and is not read; added by the tenth lot, below, from Jackcess), `RData.FromBinary` (not attempted: R's serialization format still needs a source BIcraft may learn from; added by the eleventh lot, below, from the MIT `rdata` and `librdata` readers), `Tables.GetRelationships` and `Table.FilterWithDataTable` (the reference describes no result; BIcraft's tables carry no foreign keys to relate; both added by the seventh lot, below) |
| Parquet metadata, SQL expressions (eighth lot, 2026-12-12) | `Parquet.Metadata(binary)`: Microsoft Learn has no page for it and Desktop's library gives only its arity, so the record follows the Apache Parquet specification's `FileMetaData`: `version`, `schema`, `num_rows`, `row_groups` (each with its column chunks), `key_value_metadata`, `created_by`, enumerations by the specification's names, read from the footer only (a nested file gives its metadata too); fields and shapes in [parquet.md](parquet.md) *Metadata*. `SqlExpression.SchemaFrom(schema)` and `SqlExpression.ToExpression(sql, environment)`: the reference marks both for internal use; the first describes no behaviour, the second converts SQL to M code without naming the SQL dialect read or the M written, so both are refused with that reason (their arguments checked against the catalogue first). None was compared with Desktop |
| PDF pages (ninth lot, 2026-12-12) | `Pdf.Tables(pdf, options)`: a row per page of an unencrypted PDF file, `Id` and `Name` `Page001`…, `Kind` "Page", `Data` the page's text in rows by baseline and columns by horizontal gaps (text columns `Column1`…, BIcraft's own rules), from fonts with a `ToUnicode` map or a standard encoding; `StartPage` and `EndPage` select pages; a page whose text cannot be known (a CID font without `ToUnicode`, a built-in encoding, an unknown glyph name) or that holds only images gives an error in its `Data`; encrypted files are refused. Since the second lot (2026-12-12), rows `Table001`…, `Kind` "Table", follow the pages: ruled grids and blocks of aligned text (BIcraft's own rules), joined across pages unless `MultiPageTables` is false. Since 2026-12-23 (G440) merged cells keep their text whole, rows without lines between them and pages drawn sideways are read, and `EnforceBorderLines` is honoured both ways; `Implementation` takes `"1.3"`, the older versions are refused by name. The reader, its sources and caps: [pdf.md](pdf.md). Not compared with Desktop |
| Relationships, internal filter (seventh lot, 2026-12-11) | `Tables.GetRelationships(tables, dataColumn)` follows its reference page: the relationships among the tables in the column `dataColumn` (`Data` when null) of a table shaped like a navigation table. The page gives no result shape; BIcraft answers a table of columns `FromTable` (text), `FromColumns` (list), `ToTable` (text), `ToColumns` (list), our own. A table built in M carries no relationship. A connector's tables as navigated carry their source's foreign keys (2026-12-12): a row per key whose two tables are both in the column, `FromColumns` and `ToColumns` in key order, a table named by its row's `Name`, read in one catalog query per source (per database for `Sql.Databases`): SQL Server's `sys.foreign_keys` and `sys.foreign_key_columns`, PostgreSQL's `pg_constraint` (a partition's copy of its parent's key left out), MySQL's `information_schema.KEY_COLUMN_USAGE` (the databases the navigation lists). Another connector's table, a table a step changed and a native query's table are refused with that reason rather than answered as unrelated. The catalog queries were tried on each connector's fake server only; a missing column or a cell that is neither a table nor null is an `Expression.Error`. `Table.FilterWithDataTable(table, dataTableIdentifier)`: the reference marks it for internal use and describes no behaviour, so it is refused with that reason. Neither was compared with Desktop |
| Access databases (tenth lot, 2026-12-13) | `Access.Database(database, options)` reads Jet 4 (`.mdb`) and ACE (`.accdb`) files with `bicraft-access` ([access.md](access.md)): a navigation table `Name`, `Data`, `Schema` (empty), `Item` (the name), `Kind`, the user tables first (`Kind` "Table"), then the saved queries (`Kind` "View"), each sorted by name; a table's `Data` its rows typed from the column types (text, memo, yes/no, byte, integer, long, large number, single, double, currency, date/time, GUID as `Guid.From` writes it, decimal, binary), deleted rows left out; OLE, attachment, multi-value and extended-date cells, a linked table's `Data` and a saved query's `Data` are errors saying why (BIcraft runs no Access query). `CreateNavigationProperties` is accepted and adds nothing; other options, encrypted and password-protected files, and Jet 3 files are refused. The shape is BIcraft's reading (the Learn page describes no result) and nothing was compared with Desktop; the tests read databases BIcraft's script created with the Access database engine (`oracles/access-fixtures`) |
| Access databases, second lot (2026-12-13) | Each table of `Access.Database`'s navigation table is read the first time its `Data` is used (field and item access, library calls, `try`, comparisons read it), once; a table that does not read is an error there, never when the database is listed. Get data's *Access database* entry and `source.navigate {kind: access}` list the tables and saved queries (*Navigator* below); load and refresh run their queries. Saved queries' SQL is still not rebuilt ([access.md](access.md), *Left*) |
| Access databases, third lot (2026-12-13) | A saved query's SQL is rebuilt from its rows in `MSysQueries`, and the simple select queries run over the reader: one table or saved query, or two joined once on equal columns (inner, left, right), a list of columns (aliases kept, typed as the columns they read), `WHERE` with comparisons, `IS NULL`, `LIKE` (Access's wildcards), `BETWEEN`, `AND`, `OR`, `NOT`, `ORDER BY` (nulls first when ascending), `DISTINCT`, `TOP n` (ties kept). Any other query's `Data` is an error saying why, with its rebuilt SQL. The rows are compared with those the Access database engine gave the fixture script for the same queries ([access.md](access.md), *Saved queries*); nothing was compared with Desktop |
| SQLite database files (2026-12-14, issue #22) | `Odbc.DataSource(connectionString, options)` and `Odbc.Query(connectionString, query, options)` run when the connection string (text, or a record of text fields) names a SQLite ODBC driver (`driver=` one of `SQLite3 ODBC Driver`, `SQLite ODBC Driver`, `SQLite ODBC (UTF-8) Driver`, `Devart ODBC Driver for SQLite`, compared without regard to case, braces allowed) and a `database=` file: BIcraft reads the file itself with `bicraft-sqlite`, no driver needed, as `File.Contents` reads a file (under the file roots, a relative path from the first root, the byte cap, the refresh stamps, the privacy firewall as a `file` source). `Odbc.DataSource` gives a navigation table `Name`, `Data`, `Schema` (null), `Item`, `Kind` ("Table", then "View"; SQLite's own `sqlite_` tables left out), each `Data` read when first used; options `HierarchicalNavigation` and `CreateNavigationProperties` are accepted, others refused. Views and `Odbc.Query` run with BIcraft's SQL subset ([local-sql.md](local-sql.md), 2026-12-17: joins, filters, grouping, ordering, `UNION ALL`, SQLite's affinity rules); a statement outside it is refused as unsupported, naming the construct. Any other driver, or a `dsn=`, stays an external source, never run. Types and the reader's limits: [sqlite.md](sqlite.md), *As a data source*. Not compared with Desktop |
| DuckDB database files (2026-12-16, issue #30) | `Odbc.DataSource(connectionString, options)` and `Odbc.Query(connectionString, query, options)` run when the connection string (text, or a record of text fields) names DuckDB's ODBC driver (`driver=DuckDB Driver`, compared without regard to case, braces allowed) and a `database=` file (not `:memory:`): BIcraft reads the file itself with `bicraft-duckdb`, no driver needed, as `File.Contents` reads a file (the file roots, the byte cap, the refresh stamps, the privacy firewall as a `file` source); a non-empty `.wal` beside it is refused, saying to run `CHECKPOINT`. With `HierarchicalNavigation=true` the navigation goes database (`Kind` "Database", the file's stem), schemas ("Schema"), then each schema's tables ("Table") and views ("View"); without it one table `Name`, `Data`, `Schema`, `Item`, `Kind`. Views and `Odbc.Query` run with BIcraft's SQL subset ([local-sql.md](local-sql.md), 2026-12-17, with DuckDB's types, casts and NULL order); a statement outside it is refused, naming the construct. Columns of types BIcraft does not read keep their place with error cells naming the type. Types, compressions and limits: [duckdb.md](duckdb.md). Not compared with Desktop |
| OLE DB providers BIcraft stands in for (2026-12-15) | `OleDb.DataSource` and `OleDb.Query` whose connection string (OLE DB's grammar: quotes, `==`, the last of a repeated keyword) names a SQL Server provider (`MSOLEDBSQL`, `MSOLEDBSQL19`, `SQLOLEDB`, `SQLNCLI*`) run as `Sql.Database` (hierarchical navigation by default, as Learn documents), the ACE or Jet provider as `Access.Database(File.Contents(path))`, `MSOLAP` over HTTP(S) as `AnalysisServices.Database`, `MSDASQL` (or no provider) through the ODBC mapping; credentials and privacy of the mapped kind; user names, passwords and tokens refused by keyword, never with a value; other providers external sources named by provider ([oledb.md](oledb.md)). Fake servers and the Access fixtures only; not compared with Desktop |
| ODBC drivers BIcraft stands in for (2026-12-15) | `Odbc.DataSource` and `Odbc.Query` whose connection string names Microsoft's ODBC driver for SQL Server (`ODBC Driver 18 for SQL Server`, 17, 13.1, 13, 11, SQL Server Native Client, `SQL Server`), psqlODBC (`PostgreSQL Unicode`, `PostgreSQL ANSI`, `(x64)`) or MySQL Connector/ODBC (`MySQL ODBC <version> Driver`, and `Unicode`/`ANSI` names) run as `Sql.Database` (`Sql.Databases` without a database), `PostgreSQL.Database` or `MySQL.Database` with the server, port and database the string names (and, also since 2026-12-15, MariaDB's, Snowflake's, ClickHouse's, the Databricks and Simba Spark drivers and IBM's Db2 driver as `MariaDB.Contents`, `Snowflake.Databases`, `ClickHouse.Database`, `DatabricksMultiCloud.Catalogs`, `ApacheSpark.Tables`, `DB2.Database`, navigated to the database and schema the string names): the same navigation table, folding, credentials (kind `sqlserver`, `postgresql`, `mysql`) and privacy level; `Odbc.Query` as `Value.NativeQuery` over that database. Attributes per `SQLDriverConnect` (braces, the first of a repeated keyword), capped; a user name or password in the string, Windows sign-in, `TrustServerCertificate=yes`, unencrypted SSL modes and unknown keywords refused by keyword, never with a value; a DSN or another driver stays an external source, its error naming it ([odbc.md](odbc.md)). Fake servers only; not compared with Desktop |
| R data files (eleventh lot, 2026-12-13) | `RData.FromBinary(stream)` reads R workspaces (`.RData`, `.rda`) and `.rds` files in the XDR format, versions 2 and 3, plain or gzip-compressed, with `bicraft-rdata` ([rdata.md](rdata.md)): a record with a field per data frame, named as the object (a `.rds` file's is `Data`, BIcraft's reading), each a table typed from its columns (logical, `Int32.Type`, `Double.Type`, text, factors as their levels' text, `Date` as date, `POSIXct` as datetimezone at UTC), R's `NA` as null; objects that are not data frames are left out; list, complex, raw, matrix and `integer64` columns are errors in their cells; bzip2, xz and zstd compression and the ASCII and native formats are refused by name. Tested on files written by the MIT Python package `rdata`'s writer and on streams BIcraft's tests write; R itself was not run and nothing was compared with Desktop |
| Delta Lake tables (twelfth lot, 2026-12-23) | `DeltaLake.Table(directory, options)`: the rows of the last version of a Delta table, from the listing of its folder as a tree (`Folder.Contents`): *Delta Lake tables* below. `DeltaLake.Metadata` is left out: its Learn page says it returns the table's log entries and names none of their columns |
| Scripts (2026-12-13) | `Python.Execute(script, arguments)` and `R.Execute(script, arguments)` (one or two arguments, as `#shared` counts them) run the script with the user's own Python (pandas) or R through the script connectors `bicraft-scripts` registers when the caller allows `python` or `r` ([scripts.md](scripts.md)): each table field of `arguments` becomes a data frame of that name, the result is a `Name`/`Value` navigation table of the data frames the script leaves (BIcraft's reading of the step Desktop writes, `Source{[Name = "dataset"]}[Value]`), typed as scripts.md's table says; another argument value is an `Expression.Error`, the script's failure a `DataSource.Error` with the interpreter's message. Learn has no reference page for either; nothing was compared with Desktop, and R was not run |
| Web pages (G69, 2026-12-01) | `Web.Page(html)` and `Html.Table(html, columnNameSelectorPairs, options)` read a text or a binary value (UTF-8 unless a byte order mark says otherwise; since 2026-12-23 bytes that name their code page in a `<meta charset=…>` of their first 1024 bytes are read in it, when it is UTF-8 or single-byte, and bytes that name none and are not UTF-8 in Windows-1252, the HTML standard's usual fallback) with BIcraft's own tolerant HTML reader (`crates/data/src/html.rs`, written from the public HTML and CSS Selectors standards: not a conforming HTML5 parser). It closes what pages leave open (paragraphs, list items, table sections, rows and cells; a row straight in a table goes into an implied `tbody`, as browsers do), skips comments, `script` and `style` content, and decodes numeric character references and the common named ones (markup, spaces and punctuation, Latin-1; an unknown name stays as written). `Web.Page` gives one row per `table` element in page order (nested tables too), columns `Caption` (the `caption` text, null when none), `Source` (`Table`), `ClassName` and `Id` (the attributes, null when absent), `Data` (the table), then one row `Document` (`Caption` and `Source` both `Document`) whose `Data` is the page as a tree: rows `Kind`, `Name`, `Children`, `Text`, an element's attributes first (`Attribute`, its name, its value in `Text`), then its child elements (`Element`, the upper-case tag name, their own rows in `Children`) and texts (`Text`; text that is only white space left out). A table's rows are its header section, its bodies and loose rows, then its footer, as a page shows them; `rowspan` and `colspan` repeat the cell's text in every place it covers (a `rowspan` stops at the end of its section, `0` reaches it; `colspan` at most 1000); the header rows are the `thead`'s, else the leading rows made only of `th` cells; a column is named by its header texts joined with a space (repeats from spans once), `Column<n>` when none, `_1`, `_2`… added to a repeated name; a cell's text has its white space runs made one space and a `br` a line break; a row shorter than the table ends with nulls. `Html.Table`: a column per `{name, selector}` or `{name, selector, transform}`; a column's value is the matched element's text, or what `transform` gives for the record `[TextContent, Attributes]` (`Attributes` a record of the element's attributes). With the option `RowSelector`, a row per element it matches, each column taking its first match from that element up to the next row's start (so the public reference's example, a name in the row element and a title just after it, reads as the reference shows); without it, each column lists its matches in page order and shorter columns end with nulls. Selectors: type (case-insensitive), `*`, `#id`, `.class`, `[attr]`, `[attr=v]`, `~=`, `^=`, `$=`, `*=`, `|=`, `:nth-child()`, `:nth-last-child()`, `:nth-of-type()`, `:nth-last-of-type()` (`an+b`, `odd`, `even`), `:first-child`, `:last-child`, `:only-child`, `:first-of-type`, `:last-of-type`, `:only-of-type`, `:empty`, `:not()`, `:is()` and `:where()` of lists of simple selectors without a combinator, the `i` flag of an attribute test (these since 2026-12-23), comma lists, and the descendant, `>`, `+`, `~` combinators; anything else is an `Expression.Error`. The reference's two examples are tests. Bounds of ours: 16 nodes per allowed row (at most 4 million), elements nested at most 256 deep (deeper ones kept flat), a table's grid at most 16 million cells and the evaluation's column cap, a cell's text cut at the cell size cap, and the work of texts, tables and selector matching counted against the evaluation's steps (a cap error beyond). `Web.BrowserContents` (a page run as a browser would, scripts included) is not provided |

#### Second pass over the reference pages (2026-12-23)

Arguments and forms the reference pages (same URL scheme) describe, which BIcraft ignored or refused.
The tests (`crates/data/src/m/tests_criteria.rs`, `tests_table_args.rs`, `tests_text_args.rs`) are our own cases, one per
rule. None was compared with Desktop; the readings BIcraft chose where a page is silent are listed
in [G108](../gaps-open.md#g108-m-queries-to-run-in-desktops-engine-and-delta-lake).

| Area | Behaviour |
|---|---|
| Equation criteria of lists (`lib/criteria.rs`) | `List.Contains`, `ContainsAll`, `ContainsAny`, `Difference`, `Distinct`, `Intersect`, `IsDistinct`, `Mode`, `Modes`, `PositionOf`, `PositionOfAny`, `RemoveMatchingItems`, `ReplaceMatchingItems` and `Union` match by a key selector (applied to both values), a comparer (true or 0: they match) or `{key selector, comparer}`. A library function that can be called with one value (`Text.Lower`) is a key selector. Anything else is an error |
| Equation criteria of tables | `Table.Contains`, `ContainsAll`, `ContainsAny`, `PositionOf`, `PositionOfAny`, `RemoveMatchingRows`, `ReplaceMatchingRows`, `Distinct`, `IsDistinct`: a column, a list of columns each with its own comparer (`{{"a", Comparer.OrdinalIgnoreCase}, "b"}`), a key selector or a comparer of the rows as records, or `{key selector, comparer}`. Plain columns keep the path by blocks of columns; a function runs row by row. `Table.PositionOf` honours its `occurrence` |
| `Table.Group`'s comparer | Any function: with `GroupKind.Local` a row for which it answers other than 0 (or true) starts a group; with `GroupKind.Global` a row joins the first group it matches |
| Comparison criteria | `List.Max` and `List.Min` (an `Order`, a key selector, a comparer, or a list), with `includeNulls`; `Table.Max` and `Table.Min` take the criteria of `Table.Sort`; `List.MaxN` counts nulls by default; `List.MinN` with a null count gives the smallest item |
| Averages | `List.Average` of dates, times, datetimes and datetimezones; `List.Median` of any values, the first of the two middle ones unless they are all numbers, durations, times or datetimes, by a comparison criterion |
| Missing columns | `MissingField.UseNull` adds the column, null, in `Table.TransformColumns`, `TransformColumnTypes` (a `[Culture, MissingField]` record), `RenameColumns`, `ReorderColumns`, `Record.TransformFields` and `RenameFields` |
| Tables | `Table.ClearDown(table, columns)`: the columns are null in a row that repeats all of them from the row before. `Table.SplitColumn`'s `extraColumns`: with `ExtraValues.List` the last column holds lists. `Table.TransformColumnNames`' `MaxLength` and `Comparer`: a cut or repeated name ends with the first number that makes it new. `Table.FromValue`'s `DefaultColumnName`; `Table.Combine` into a table type; `#table(null, rows)`; `Table.ExpandListColumn` of tables, `Table.ExpandTableColumn` of lists of records; an inner `Table.Join` on keys of one name; `Table.FuzzyNestedJoin`'s `SimilarityColumnName` |
| Texts | `startAtEnd` of `Splitter.SplitTextByAnyDelimiter`, `ByLengths` and `ByPositions`; `{n, RelativePosition.FromEnd}` in `Text.AfterDelimiter`, `BeforeDelimiter` and `BetweenDelimiters`; `Text.ToBinary` in the single-byte code pages BIcraft reads (`?` for a character they lack) and with a byte order mark; `Text.Upper` and `Lower` in Turkish and Azerbaijani; `Text.From` of a binary (base-64); `Lines.FromText` and `FromBinary` with quoted line breaks, the breaks kept, and an options record |
| Culture comparers | `Comparer.FromCulture(culture, ignoreCase)` called with two texts answers by the culture's linguistic order (`bicraft-collation`), the lower case first between texts that differ by case alone; `List.Sort` takes one |
| Dates and times | `Time.FromText` of an hour or of `HHmm`; the standard formats (`d`, `s`, `o`, …) and the offset (`z`, `K`) in the `FromText` functions; a month name followed by a time; `DateTime.From` of a time; `DateTimeZone.From` of a value without an offset takes the caller's (`clock_local_offset_minutes`), and stays refused without it |
| Numbers | `Number.Mod` and `IntegerDivide` with `Precision.Decimal` (exact); `Number.Random`, `Number.RandomBetween` and `Text.NewGuid` (version 4) from the generator of `List.Random`, refused without the caller's clock |
| Values, binaries | `Value.FromText` of a percentage and of a duration; `Record.FieldOrDefault` of null; a value that is not a format in `BinaryFormat.Record` is the field's value; `BinaryFormat.Choice`'s combine function; `Compression.None`; `Uri.Parts` of a host without a scheme |

Constants added, with the values their pages list: `RelativePosition`, `BufferMode`, `TraceLevel`,
`JoinSide`, `JoinAlgorithm`, `Compression.None`, and the enumerations' types (`JoinKind.Type`, …).

#### Answers that follow their page (G330, 2026-12-23)

Each function's reference page (same URL scheme) gives the answer; the tests are in
`crates/data/src/m/tests_reference.rs`. None was compared with Desktop.

| Area | Behaviour |
|---|---|
| Digits of a time | Seven, in literals, arithmetic, `FromText` (ISO 8601, a culture's date, a month's name, a `Format`), `ToText`, JSON, `Expression.Constant` and the readers of DuckDB, file times and folders; digits after the seventh are dropped. The ends of a day and an hour are `….9999999`. A number read as a date, time or duration is rounded to the millisecond; a datetime read as a number keeps milliseconds. The readers of Parquet and Arrow files and every connector give the digits their source has, up to these seven (since 2026-12-31); an R file and an R script give a microsecond, the last digit of their doubles; an Access date, a number of days, is read to the millisecond |
| `ar-SA` | With a `Format`, `Date.FromText`, `Date.ToText` and the other date and time functions use the Hijri calendar: .NET's documented `HijriCalendar` (a cycle of 30 years, the leap years <https://learn.microsoft.com/en-us/dotnet/api/system.globalization.hijricalendar> lists), from 18 July 622, which gives both examples of the pages (`1400` is 1979-11-20, 2000-01-01 is in `1420`). `MMM` and `MMMM` print the Arabic month names of CLDR. A date before the calendar is an error; `o`, `s` and `u` stay Gregorian, and so does a text without a `Format`. `crates/data/src/m/hijri.rs` |
| A `datetimezone` as another type | `Date.From`, `Time.From`, `DateTime.From`, `Number.From` and a column's type change give the local equivalent, at the caller's offset (`clock_local_offset_minutes`); without one, the clock as written (`Number.From`: at UTC). `DateTime.Date`, `DateTimeZone.RemoveZone` and a load into a model keep the clock as written (the load as Desktop does) |
| Last digits | `12.3%` is read as the double nearest 0.123; `Number.Log(x, 10)` is the base 10 logarithm; `Duration.TotalDays`, `TotalHours`, `TotalMinutes` and `TotalSeconds` multiply the ticks by the unit's reciprocal |
| Errors | `List.Modes({})`; `List.LastN` without a count or a condition; a sum or a difference of durations past what a duration holds, and a `List.Dates` or `List.DateTimes` value past the year 9999 (2026-12-23; they gave the largest duration and a date of the year 10000) |
| Texts | A point is written `POINT(1 2)` by `Geography.ToWellKnownText` and `Geometry.ToWellKnownText`; the page shows no other shape, and they keep their blank |

`Number.ToText(x, "P1")` in `en-US` stays `25.6%`, as Desktop 2.158.1304.0 answered, where the page
shows a blank before `%`.

#### Forms of Csv.Document, comparers and offsets (2026-12-23)

**Sources** (G108). The reference pages of `Csv.Document`, `CsvStyle.Type`, `ExtraValues.Type`,
`Table.SplitColumn`, `Text.Contains`, `Text.PositionOf`, `Text.Proper`, `Table.TransformColumnTypes` and
`DateTimeZone.From` (same URL scheme). They do not name a list of positions: users' queries for files of
fixed width show it
(<https://community.fabric.microsoft.com/t5/Power-Query/Not-all-rows-imported-by-Power-Query-from-a-fixed-width-text/m-p/3492436>),
and an answer on Microsoft Q&A says an unpaired quote merges the lines after it
(<https://learn.microsoft.com/en-us/answers/questions/5004884/power-query-import-from-txt-(fixed-width-method)-m>).
Tests: `crates/data/src/m/tests_forms.rs`, `tests_columns.rs`. Not compared with Desktop.

| Form | Behaviour |
|---|---|
| `Csv.Document`, a list of texts as delimiter | Any of them ends a field, the first of the list when several fit; an empty list or an empty text in it is an error |
| An empty delimiter | A run of white space ends a field; white space at either end of a line gives an empty field, as with `Splitter.SplitTextByWhitespace` |
| A list of numbers | Fields start at these positions, in characters, as with `Splitter.SplitTextByPositions`. Quotes stay in the text; with `QuoteStyle.Csv` a line break after an odd number of them stays in the row |
| `CsvStyle.QuoteAlways` | A quote opens a quoted part anywhere in a field; another number than 0 or 1 is an error |
| `ExtraValues.List` | The last column holds the list of the fields from there on, in each row that reaches it |
| A comparer of the query in `Text.Contains`, `StartsWith`, `EndsWith`, `PositionOf` | Called with each part of the text as long as the one searched for, and that one; true or 0 is a match; matches do not overlap |
| `Text.Proper` in Turkish and Azerbaijani | `i` and `İ`, `ı` and `I` |
| A column changed to `datetimezone` | A text, date, datetime, time or number without an offset takes the caller's (`clock_local_offset_minutes`), as `DateTimeZone.From`; without one, refused. A text that is no date is an error in its cell |
| A date as text | An offset after the time in a culture's form (`13/08/2025 15:43:00 -03:00`); the words between the parts of the culture's long date (`13 de agosto de 2025` in `pt-BR`) |

The paths by blocks and for whole files leave these forms of `Csv.Document` to the evaluator's reader.

#### Metadata on values (G331, 2026-12-23)

**Sources.** The M language specification, *Operators and metadata* and *Metadata operator*
(<https://learn.microsoft.com/en-us/powerquery-m/m-spec-operators>) and *Metadata*
(<https://learn.microsoft.com/en-us/powerquery-m/m-spec-introduction>); the pages of
`Value.Metadata`, `Value.ReplaceMetadata` and `Value.RemoveMetadata`. Compared with Desktop where it is said.

- `x meta y` merges the record `y` into the metadata `x` has. `Value.ReplaceMetadata` replaces it
  (null: none), `Value.RemoveMetadata` removes it, or the fields named. Any value may have metadata,
  and a metadata record and its fields too. Comparisons, types and every other function do not see it.
- **Kept** where a value is only passed on: `let`, `if`, a function's argument and result, `try`, an
  item or field read, a query or parameter read by name.
- **Dropped** by every operator but `meta` (the specification: the only one whose result carries
  metadata; so `as`, `??` and unary `+` drop it too) and by the library functions, which make a new value.
- **Items.** The items of a list, the fields of a record and the cells of a table made by `#table`,
  `Table.FromRows` or `Table.FromRecords` keep theirs. `&` and the functions that only move items
  carry it along: `List.First`, `Last`, `FirstN`, `LastN`, `Skip`, `RemoveFirstN`, `RemoveLastN`,
  `RemoveRange`, `Range`, `Reverse`, `Repeat`, `Alternate`, `Single`, `SingleOrDefault`, `Buffer`,
  `InsertRange`, `ReplaceRange`, `Combine`, `Select`, `Transform`, `Generate`, `Accumulate`;
  `Record.Field`, `FieldOrDefault`, `FieldValues`, `ToList`, `FromList`, `AddField`, `RemoveFields`,
  `SelectFields`, `RenameFields`, `ReorderFields`, `TransformFields`, `Combine`; `Function.Invoke`.
  Since 2026-12-28 also those that compare or group the items they give: `List.Sort`, `Distinct`, `RemoveNulls`,
  `RemoveItems`, `RemoveMatchingItems`, `Difference`, `Intersect`, `Union`, `Zip`, `Split`, `TransformMany`, `ReplaceValue`,
  `ReplaceMatchingItems`, `Min`, `Max`, `MinN`, `MaxN`, `Mode`, `Modes`.
- **Cells through steps** (2026-12-28). `Table.AddColumn`, `TransformColumns`, `SelectRows`, `Sort`, `FirstN`, `LastN`, `Skip`,
  `RemoveFirstN`, `RemoveLastN`, `Range`, `ReverseRows`, `RenameColumns`, `SelectColumns`, `RemoveColumns`, `ReorderColumns`,
  `PrefixColumns`, `AddIndexColumn`, `Buffer` and `StopFolding` keep the metadata of the cells they move, their row functions see
  it, and a column keeps that of the values made for it; `Table.ToRecords`, `ToRows`, `ToColumns`, `Column`, `First`, `Last` and
  `TransformRows` give it back. Since 2026-12-29 also `Table.Combine`, `Table.Distinct` (the first of equal rows) and `Table.Group`
  (the keys, the rows given to each function and what it makes of them), as in Power BI Desktop 2.161.851.0. The other steps
  (joins, `Pivot`, …) give cells without metadata, and so does a step read for its first rows only (`Table.FirstN` with a number
  written in the query).
- **Types** (2026-12-28). A type written inside another one keeps its metadata (`type table [A = (type text meta [x = 1])]`, a
  function type's parameters): `Type.TableColumn`, `ListItem`, `RecordFields`, `FunctionParameters` and `FunctionReturn` give it
  back. `Value.ReplaceType` of a function with a function type gives the same function, whose `Value.Type` is that type, metadata
  included: where the documentation of a custom function is
  (<https://learn.microsoft.com/en-us/power-query/handling-documentation>). The parameters of a function type may be any type, in
  parentheses, as that page writes them (`message as (type text meta [..])`): a syntax error until then.
  `Type.ForRecord` and `Type.ForFunction` keep that of the types they are given (2026-12-31).
- **How it is held** (`crates/data/src/m/described.rs`). A value with metadata is a wrapper around the
  plain value, with the metadata of its items beside it, so a list, record or table never holds a
  wrapped value: functions, blocks of columns and loads read plain values, and a value without
  metadata is held as before.

### Delta Lake tables (`DeltaLake.Table`, G108, 2026-12-23)

**Sources.** Microsoft Learn, *DeltaLake.Table*
(<https://learn.microsoft.com/en-us/powerquery-m/deltalake-table>): the signature
`DeltaLake.Table(directory as table, optional options as nullable record) as any`, and that it
returns the table's contents; it describes neither `directory` nor `options`. *DeltaLake.Metadata*
(<https://learn.microsoft.com/en-us/powerquery-m/deltalake-metadata>). *AzureStorage.DataLake*
(<https://learn.microsoft.com/en-us/powerquery-m/azurestorage-datalake>): its
`HierarchicalNavigation` option gives the files as a tree of folders instead of a flat list. The
Delta Transaction Log Protocol
(<https://github.com/delta-io/delta/blob/master/PROTOCOL.md>, Apache-2.0), read as a
specification on 2026-12-23; no source code of a Delta implementation was read.

**The argument.** Learn leaves its shape open. The Microsoft Fabric blog's post on the function
(<https://blog.fabric.microsoft.com/en-us/blog/read-data-from-delta-lake-tables-with-the-deltalake-table-m-function>)
is reported by a web search to pass `AzureStorage.DataLake` with `HierarchicalNavigation = true`,
the folder being the one that holds `_delta_log`, and to name two options, `MaxDepth` and
`UseStatistics`; the page itself could not be opened from the session that wrote this. BIcraft
follows that example: `directory` is a listing as a tree, with the columns `Name` and `Content` (a
file's bytes, a folder's own listing), which `Folder.Contents` gives for a local folder. A flat
listing (`Folder.Files`) is an error naming `Folder.Contents`. Any option is refused by name.

**The log.** The files of `_delta_log` are read by their names: 20-digit versions, JSON commits,
and checkpoints that are classic, in parts (used only when no part is missing) or named with a UUID
(Parquet or JSON), with their sidecars. The newest whole checkpoint is the starting state, then
each later commit is applied in order; without a checkpoint the log starts at version 0. A
missing version is an error, never skipped, and so is a table whose last commits are gone: a checkpoint,
even one in parts that lacks some, says that the table has reached its version. Checksums, compacted commits and `_last_checkpoint` are
not needed and not read. `add` and `remove` are matched by path (its escapes decoded) and
deletion vector; actions and fields the protocol does not require are ignored.

**The rows.** The schema's columns in its order, typed by the schema; rows by file, in the order
the log added the files.

| Delta type | M type |
|---|---|
| `string`, `binary`, `boolean` | text, binary, logical |
| `byte`, `short`, `integer`, `long` | `Int8.Type`, `Int16.Type`, `Int32.Type`, `Int64.Type` |
| `float`, `double`, `decimal(p,s)` | `Single.Type`, `Double.Type`, `Decimal.Type` |
| `date` | date |
| `timestamp` | datetimezone at UTC (as `Parquet.Document` types it; `INT96` values are UTC) |
| `timestamp_ntz` | datetime |
| `void` | any, always null |

- A partition column's value comes from the log, never from the file, converted from its text to
  the column's type; an empty text is null.
- A column the file lacks is null; one of another type is an error, and so are two columns that would read
  one column of the file. Names match by case first,
  then without it (the protocol keeps them unique whatever their case).
- Column mapping is followed when the protocol asks for it (reader version 2, or 3 with
  the feature `columnMapping`): by name, files and partition values by the physical names; by id, the
  files' columns and the fields inside them by the number (`field_id`) their writer gave them, the partition values by the
  physical names. A file without numbers in a table mapped by id is an error.
- `struct` gives a record with the schema's fields, `array` a list, `map` a list of records `[key, value]`, all typed
  any: a model load leaves these columns out, as it does those of a Parquet file. A field the file lacks is null.
- The rows a deletion vector names are left out, whether it is in the log or in a file of the folder. The vector's
  size, checksum and count of rows are compared, and a row past the file's last is an error. The magic number read is the one the
  protocol describes (1681511377); its inline example has the one before, which is refused.
- With the feature `typeWidening`, a file written before a column changed is read as the type of today: a whole number as a
  wider one, a double or a decimal, `float` as `double`, `date` as `timestamp_ntz`, a decimal as a larger one. A change
  in `delta.typeChanges` that is not one of these is refused.

**Refused by name**, rather than answered with rows that may be wrong: reader versions over 3, reader features other
than `columnMapping`, `deletionVectors`, `timestampNtz`, `typeWidening`, `v2Checkpoint` and
`vacuumProtocolCheck` (so variants and catalog-managed tables), variant columns, data files in another format than
Parquet, absolute paths (of a file or of a deletion vector), a partition timestamp without a time zone (it is in the one of the system that wrote
it, which the table does not name), and a binary partition value with bytes over 127.
**Errors** (`DataFormat.Error`): a line that is not JSON, a commit without an action or that adds and
removes the same file, a path that leaves the folder, a version out of range, a file or a partition
value that does not fit its type. A file the log names that is not in the folder is a
`DataSource.Error`. No path of the log is opened on the disk: files are only taken from the listing.

**What is read.** Not more than the query needs, in this order of preference:
- A load whose steps only choose, order, rename and type columns goes data file by data file through the fast path of Parquet files
  (`crates/data/src/m/fastdelta.rs`), small files several at a time; not with rows deleted, a column of 8 or 16 bits, or a file of other types.
- Other steps get the rows a piece at a time (*Tables read in pieces*), the columns no step reads left out.
- `Table.SelectRows` leaves out the data files that no row it keeps is in (`lib/delta_prune.rs`): the part of the condition that reads partition
  columns alone is evaluated with the values of the log, whatever functions it calls; a column compared with a value (`=`, `<`, `<=`, `>`, `>=`,
  `= null`, `<> null`, under `and` and `or`) is compared with the file's `minValues`, `maxValues` and `nullCount`. Numbers and moments only: texts are cut at a length the log does
  not say, and moments at the millisecond, which is allowed for. A file is kept when the condition could raise an error on its rows, and the filter still
  runs on every row read. The statistics of a checkpoint of more than 64 MiB are not read.
- `Table.FirstN` reads the first files alone.

**Caps.** 100,000 commits after the checkpoint and `Limits::max_bytes` of them in all, 1,000,000
files, 32 M checkpoint values; the rows, cells and text of all the files together under the caps
of one Parquet read.

**Source and privacy.** The function opens no source: the folder is the source of the call that
lists it, for `sources.list`, the external connectors' list and the privacy firewall, whose levels
follow the folder's data into the table.

Code: `crates/data/src/m/lib/delta_log.rs` (the log), `delta_rows.rs` (the rows of a data file), `delta_vector.rs` (deletion
vectors), `delta.rs` (the function), nested Parquet columns ([parquet.md](parquet.md), *Nested columns*). Tests:
`crates/data/src/m/tests_delta.rs`, on tables the tests write. Also read by hand, 2026-12-23, and
equal in rows, sums, nulls and partition values to that package's own reading: three tables
written by the Python package `deltalake` 1.7.0 (partitioned by text, date and timestamp, deletes, a
compaction, its checkpoints, `timestamp_ntz`), not kept in the repository; and, 2026-12-31, two million rows of a table of `deltalake` 1.8.0
with a deletion vector serialized by the Python package `pyroaring` 1.2.0, equal by checksum to the rows left. Not compared with Power
BI Desktop.

### The shared environment (`#shared`, `#sections`, `Expression.Evaluate`, G108, 2026-12-14)

Sources: the Microsoft Learn pages of `Expression.Evaluate`
(learn.microsoft.com/powerquery-m/expression-evaluate) and of the M language's sections
(learn.microsoft.com/powerquery-m/m-spec-sections); the names Power BI Desktop 2.159.1231.0's
`#shared` listed (`crates/mlang/tests/oracle/m_signatures.json`, black box). Code:
`crates/data/src/m/eval/shared.rs`; tests: `crates/data/src/m/tests_shared.rs`,
`queries_read_by_name_lookup_meet_the_same_firewall` (`tests_firewall.rs`) and
`empty_tables_writes_every_source_that_cannot_run` (crates/engine, a PBIX whose `#shared` queries
now load their rows). Compared with Power BI Desktop 2.160.1233.0 on 2026-12-14: *Names and
scopes in Power BI Desktop* below.

- **`#shared`** is a record: the document's queries first, in the order the evaluation was given
  them (`SourceOptions::shared`), then the library's names in ordinal order: the functions the
  evaluator runs, the constants and types of BIcraft's catalogue, and the documented functions it
  does not run. The `#` intrinsics (`#date`, `#table`, …) are not listed, as in Desktop's. Every
  constant the evaluator knows is in that catalogue (`HiveProtocol.*`, `SparkProtocol.*` and
  `JoinKind.LeftSemi`/`RightSemi` since 2026-12-14, a test checks it); the recording has no value
  names, so these were not checked against Desktop's. A
  query named like a library name hides it. Measured on 2026-12-14 (a one-off test listing
  `Record.FieldNames(#shared)` against the recording): 757 fields, 655 functions and 102 other
  values, where Desktop listed 941 functions and 201 values; 287 of Desktop's function names are
  absent (functions BIcraft neither runs nor documents) and one name BIcraft lists as documented
  (`Facebook.Graph`) is not in Desktop's. The recording keeps names in ordinal order, not
  Desktop's field order, so the order of the fields was not compared.
- **A documented function BIcraft does not run** is a function value (`is function` is true, as
  in Desktop): calling it gives exactly what calling the name written in the query gives (an
  allowed connector runs; otherwise the external-source or not-supported refusal, which `try` does
  not catch); its type is the catalogue's signature when the catalogue has one, else the plain
  function type. Leaving such names out would have turned the refusal into a missing field.
- **`#sections`** is `[Section1 = [<query> = …, …]]`: a model's queries are the members of one
  section.
- **Queries the evaluated query does not name are null there.** In Desktop's refresh,
  `#shared[Q]`, `#sections[Section1][Q]` and `Expression.Evaluate("Q", #shared)` give null unless
  the query being evaluated also names `Q` by a plain reference (anywhere in its text, a step
  never read included); the names stay listed. BIcraft gives null for every query that the
  evaluated query does not name directly or through the queries it names (that transitive
  closure is BIcraft's reading: Desktop was observed on direct names only, and Desktop's Power
  Query editor preview was not compared).
- **Laziness.** Building `#shared` or `#sections` evaluates no query (each is built once per
  evaluation, its work counted against the step cap). A query field is read when a step uses it
  (`#shared[Q]`, `Record.Field(#shared, "Q")`, a row's `[Value]`), through the query's own slot:
  once per evaluation, shared with references by name, and a query that reaches itself this way
  gets the cyclic-reference error. `Record.ToTable(#shared)` keeps each query unread until a step
  reads its cell; loading a cell no step read is refused (as loading a function value is).
- **`Expression.Evaluate(text, environment)`** parses `text` as an expression and evaluates it
  with only the fields of `environment` in scope (none when it is left out) and the `#`
  intrinsics: not the caller's steps, queries or the library, so
  `Expression.Evaluate("Text.Upper(""a"")")` fails and `Expression.Evaluate("Text.Upper(""a"") & Q", #shared)` works. Every name of the
  text is checked before it runs, as Desktop does: the first one the environment lacks, even in
  a branch never taken, is the `Expression.Error` "[1,1-1,11] The name 'Text.Upper' does not
  exist in the current context." (the range is the name's, line and column, end exclusive).
  Text that does not parse is an `Expression.Error` too, placed the same way at the token where
  parsing stopped: a missing operand is Desktop's "Token Literal expected.", other errors keep
  BIcraft's own words after the range.
- **Privacy firewall.** A query read through `#shared`, `#sections` or an environment record is
  the same partition as a reference to it by name: its sources and what it inherits pass to the
  step that read it, so name lookup is no way around the firewall.
- **In the engine**, a query that reads `#shared` or `#sections` is given every query of the
  model, its own included (*In the engine* below), in the model's order: the shared expressions,
  then the tables, the reading table at its own place, as Desktop's `#sections` lists them. A
  shared query that does not parse is an `Expression.SyntaxError` naming the query, raised only
  where it is read (a size cap is still an error at once), so the other queries reading `#shared`
  still run. Desktop does not get that far: it does not open a model holding such a query (an
  "M engine" error at open, then an empty report), so BIcraft's behaviour is its own; its
  `expression.add` and `partition.set` refuse such text unless forced.

### Names and scopes in Power BI Desktop (G108, 2026-12-14)

Source: black-box observation of Power BI Desktop 2.160.1233.0 (Store), 2026-12-14. BIcraft
wrote PBIX files (`bicraft-cli run`: one table per probe whose M partition wraps the probe in
`try` and writes its outcome as text, plus non-loaded queries `Q1 = 41` and `Q2 = "hello"`);
Desktop opened them, refreshed (Home › Refresh) and saved them, and BIcraft read the loaded rows
back (`bicraft-cli dax-query`). A query that failed the refresh was read from Desktop's refresh
dialog. Desktop ran with a French interface, so its M messages were French; the English messages
below are the same messages in English as BIcraft writes them. The probes and Desktop's answers
are `crates/data/tests/desktop/m_semantics.json` (83 probes); the test
`names_and_scopes_follow_desktop` (`crates/data/src/m/tests_shared.rs`) runs each one through
BIcraft beside the same queries and compares value, reason and message: all agree but one
(the unknown dotted name, below).

| Probe | Desktop |
|---|---|
| `let x = 1 in [x = x]` | `[x = 1]`: the field's own name reads the enclosing `x` (the M specification's exclusive reference) |
| `[x = @x]`, `let x = 1 in [x = @x]` | a record whose field `x` is the cyclic-reference error |
| `[x = x]`, `let x = x in x` | the missing-name error (in the field, or for the expression) |
| `let f = (n) => if n = 0 then 1 else n * f(n - 1) in f(5)`, the same as a record field | the missing-name error for `f` when called: recursion without `@` is not accepted, in a `let` or a record |
| the same with `@f` | 120 |
| `let x = 1 in let x = x + 1 in x`; `let x = 1 in let x = @x + 1 in x` | 2; the cyclic-reference error |
| `[a = 1, b = a + 1]`, `[a = b + 1, b = 2][a]` | siblings see each other: `[a = 1, b = 2]`, 3 |
| `let g = (n) => … h(n - 1), h = (n) => g(n) in g(3)` (nested), the same as a record | 0: mutually recursive functions in a nested `let` or a record work |
| the same two functions as steps of a query's outermost `let`, read | the query fails with the cyclic-reference error, also with `@g`/`@h` and also when another top-level step wraps the call in `try`; unread, they do no harm |
| `zz`, `#"No Such"`, `Text.NoSuch("a")`, `[a = 1, b = zz]` | `Expression.Error` "The import zz matches no exports. Did you miss a module reference?", raised where read (`let a = zz in 1` and `if false then zz else 1` give 1) |
| `Expression.Evaluate("1 + 1")`, `("x * 2", [x = 21])`, `("#date(2024, 1, 2)")` | 2, 42, the date |
| `Expression.Evaluate("Text.Upper(""a"")")`, `("y", [x = 1])`, `("if false then zz else 1")` | `Expression.Error` "[1,1-1,11] The name 'Text.Upper' does not exist in the current context." (and `[1,1-1,2]`, `[1,15-1,17]`): names are checked before the text runs |
| `Expression.Evaluate("x + ", [x = 1])`, `("1 +")`, `("let x = in x")` | `Expression.Error` "[1,5-1,5] Token Literal expected." (`[1,4-1,4]`, `[1,9-1,11]`) |
| `Expression.Evaluate("Text.Upper(""a"")", #shared)` | `"A"` |
| `#shared[Q1] + 1`, `Expression.Evaluate("Q1 + 1", #shared)`, `#sections[Section1][Q1]`, `#shared[Q2]`, `#shared[n01]` | null: a query the evaluated query does not name reads as null |
| `[a = Q1, b = #shared[Q1]]`, `Expression.Evaluate("Q1", [Q1 = Q1])` | `[a = 41, b = 41]`, 41: named, it has its value |
| `Record.FieldNames(#sections[Section1])` | the non-loaded queries first, then the tables in the model's order, the reading one included at its place |
| `List.FirstN(Record.FieldNames(#shared), 3)` | the document's queries first |
| `Value.Type(#shared[Text.Upper])` | a function type, 1 required parameter, parameters `text` and `culture`, nullable return |
| `Text.Upper = Text.Upper`, `#shared[Text.Upper] = Text.Upper` | true |
| `Value.Type(Text.Upper) = Value.Type(Text.Upper)`, `type text = type text`, `Value.Type(1) = Value.Type(2)` | true |
| `Value.Type(Text.Upper) = Value.Type(Text.Lower)`, two function types written the same | false |
| a model whose non-loaded query does not parse (`let x = in x`) | the file does not open: an "M engine" error dialog, then an empty report |

What BIcraft does with these:

- **Scopes** were already the specification's (G108, 2026-12-14) and agree with Desktop. Desktop
  does not accept recursion without `@`, so BIcraft keeps refusing it; since 2026-12-14 the
  refusal is Desktop's catchable missing-name error, raised where the name is read, instead of
  stopping the evaluation, and `m.validate` reports the plain own name as an undefined name
  (`check.rs`, `scopes_functions_records_each_and_catch`).
- **Top-level step cycles**: a step of a query's outermost `let` on a cycle of two or more steps
  (static references, through function bodies) fails the evaluation with the cyclic-reference
  error when read, which `try` does not catch (`mark_step_cycles` in `crates/data/src/m/mod.rs`);
  nested lets and records keep calling each other freely.
- **Unknown names**: plain names give the missing-name error above. A dotted name BIcraft does
  not know stays refused as not supported: it may be one of the library functions BIcraft lacks
  (`#shared` lists 941 functions in Desktop), so calling it missing would be wrong there.
- **`Expression.Evaluate`**, **`#shared` values**, **the order of `#sections`**: as described in
  *The shared environment*.
- **Equality**: a library function equals itself however it is reached; primitive types compare
  by kind, nullability and facet; a library function's type equals itself (the type is built once
  per function); other types and function types written in M are never equal (not compared
  further).

### Desktop's "Enter data"

The query Desktop writes for a typed-in table loads as is:

```text
Table.FromRows(Json.Document(Binary.Decompress(Binary.FromText("…", BinaryEncoding.Base64),
    Compression.Deflate)), let _t = ((type nullable text) meta [Serialized.Text = true]) in
    type table [A = _t, B = _t])
```

It is usually followed by `Table.TransformColumnTypes`. The payload is raw DEFLATE (RFC 1951) of
UTF-8 JSON: a list of rows of texts or nulls. Decompression is capped at `max_bytes`.

**Writing it** (`bicraft_data::m::entered`, the `table.enter_data` command). BIcraft writes the
same shape from a grid of cells: every empty or `null` cell is written as `""`, never `null`
(the type step reads `""` as null in a typed column; a text column keeps `""`), every column is
`_t`, and one
`#"Changed Type" = Table.TransformColumnTypes(Source,{{…}})` step without a culture follows.
That step reads the texts with the model's query culture, so each cell is written as that
culture reads it back: numbers with its decimal separator and no grouping, dates and times in ISO
8601, logicals `true`/`false`. A column without a type takes the type detected from its first 200
texts (whole number, decimal number, date, date/time, true/false, else text). Limits: 1000
columns, 1 000 000 cells. Power BI Desktop 2.159.1231.0 (2026-11-23): its Edit data (the Create
Table dialog) failed on rows holding `null`, which BIcraft used to write; Desktop's own payload
holds `""` for an empty cell. Written with `""`, the query opens in the dialog with every row,
and Desktop's save after an edit changes only the payload and adds the annotation
`PBI_NavigationStepName = Navigation` to the partition.

**Reading it back** (`table.entered_data`). Accepted: this shape with or without its type step,
and a plain `#table` literal (the query `table.import {csv}` writes); any M that names a library
function outside these shapes is refused, so a hand-written query is never rewritten as a
literal. The query is evaluated (no files, no other queries) and its values written back as texts
in the query culture.

### Navigator (Get data)

`bicraft_data::m::navigate` (the `source.navigate` command) lists what a local source holds and
writes the M query of each item. Every query reads the source through `File.Contents` or
`Folder.Files`, so only under the session's data root. Shapes (BIcraft's own; the step names
follow Power Query's usual English names, not checked against a Desktop capture):

| Source | Items | Query |
|---|---|---|
| Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`), OpenDocument (`.ods`) | each sheet, table and defined name | `Excel.Workbook(File.Contents(p), null, true)`, `Source{[Item=…,Kind=…]}[Data]` |
| Text/CSV (`.csv`, `.tsv`, `.txt`, `.prn`) | the file | `Csv.Document(File.Contents(p),[Delimiter=…, Encoding=65001 or 1252, QuoteStyle=QuoteStyle.Csv])` |
| JSON | a list: the file; a record: the record and each list or record field | `Json.Document(File.Contents(p))`, then `Table.FromRecords` (records) or `Table.FromList` (other values), `Record.ToTable` |
| XML | the root element (named after it) and each element path whose cells hold tables (`root/child/…`), depth first; a path whose tables hold only nested tables is not listed | `Xml.Tables(File.Contents(p))`, then per path segment a step named after the element, `Table.Combine(List.Select(<previous>[<element>], each _ is table))` (each parent's tables appended), then `#"Removed Nested Tables" = Table.RemoveColumns(…)` when columns hold tables, so the item loads. BIcraft's own steps over its own `Xml.Tables` shape (*Added in G108* above), not Desktop's: Desktop's XML Navigator was not observed. A child element that is a single text element in one parent and a table in another keeps only its tables |
| Access (`.accdb`, `.mdb`) | each table and saved query (`Table`, `View`), in the navigation table's order | `Access.Database(File.Contents(p), [CreateNavigationProperties=true])`, `_<item> = Source{[Schema="",Item=…]}[Data]`, no type step (the file types the columns); a simple saved query's item previews its rows, another has the error saying why with its SQL ([access.md](access.md), *Get data*, *Saved queries*) |
| SQLite (`.db`, `.sqlite`, `.sqlite3`, `.db3`) | each table and view (`Table`, `View`), in schema order | `Odbc.DataSource("driver={SQLite3 ODBC Driver};database=p", [HierarchicalNavigation=true])`, `<name>_Table = Source{[Name=…,Kind="Table"]}[Data]` (`_View` for a view), no type step (the declared columns type it); a view outside BIcraft's SQL subset ([local-sql.md](local-sql.md)) has an error naming the construct. The shape of Desktop's ODBC Navigator with hierarchical navigation for a driver without catalogs or schemas, from Microsoft Learn's ODBC connector page; not compared with Desktop (no SQLite ODBC driver installed) ([sqlite.md](sqlite.md), *As a data source*) |
| DuckDB (`.duckdb`, `.ddb`; kind `duckdb` for another extension) | each schema's tables then views (`Table`, `View`), schemas in catalog order; an item whose name another schema also has is named `schema.name` | `Odbc.DataSource("driver={DuckDB Driver};database=p", [HierarchicalNavigation=true])`, `<db>_Database = Source{[Name=…,Kind="Database"]}[Data]`, `<schema>_Schema = <db>_Database{[Name=…,Kind="Schema"]}[Data]`, `<name>_Table = <schema>_Schema{[Name=…,Kind="Table"]}[Data]` (`_View` for a view), no type step (the file types its columns); a view outside BIcraft's SQL subset ([local-sql.md](local-sql.md)) has an error naming the construct. The shape of Desktop's ODBC Navigator with hierarchical navigation for a driver with catalogs and schemas, from Microsoft Learn's ODBC connector page; not compared with Desktop (no DuckDB ODBC driver installed) ([duckdb.md](duckdb.md), *As a data source*) |
| ZIP archive (`.zip`) | the items of each file in it, and its CSV files appended when they have the same headers | the archive's list of files read with `Binary.Range`, one of them unpacked with `Binary.Decompress`, then the query of a file of its kind ([archives.md](archives.md)) |
| Folder | the file list, `<folder> (combined)` when it holds CSV files, then the items of its ZIP archives ([archives.md](archives.md#behind-a-url-and-in-a-folder)) | `Folder.Files(p)` then `Table.SelectColumns` (without `Content`); the combined item `Table.Combine` of the `.csv` files read as the first one |
| SQL Server database (`server`, `database`, `query?`) | each user table and view, or the SQL statement's result | `Sql.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]`; with a statement `Sql.Database(server, database, [Query=…])` ([tds.md](tds.md)) |
| PostgreSQL database (`server`, `database`, `query?`) | each table, view, materialized view and foreign table the user may read, or the SQL statement's result | `PostgreSQL.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]`; with a statement `PostgreSQL.Database(server, database, [Query=…])` (*PostgreSQL* below) |
| OLE DB (`connection_string`, `query?`), a SQL Server provider (2026-12-15) | each table and view of the database by schema, or the SQL statement's result | `OleDb.DataSource(connection_string)`, `<schema>_Schema = Source{[Name=…,Kind="Schema"]}[Data]`, `<table>_Table = …{[Name=…,Kind="Table"]}[Data]`; through `MSDASQL` as ODBC's below; with a statement `OleDb.Query(connection_string, query)` ([oledb.md](oledb.md)); not compared with Desktop |
| ODBC (`connection_string`, `query?`), a SQL Server, PostgreSQL, MySQL, Spark or Db2 driver (the MariaDB, Snowflake, ClickHouse and Databricks drivers with `query` only) | each table and view the mapped connector lists, or the SQL statement's result | `Odbc.DataSource(connection_string)`, `Source{[Schema=…,Item=…]}[Data]`; with a statement `Odbc.Query(connection_string, query)` ([odbc.md](odbc.md)); not compared with Desktop |
| Azure Database for PostgreSQL (`server`, `database`) | as PostgreSQL's | `AzurePostgreSQL.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]` (*Azure Database for PostgreSQL* below) |
| Azure HorizonDB (`server`, `database`) | as PostgreSQL's | `AzureHorizonDB.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]` (*Azure HorizonDB* below) |
| Amazon Redshift (`server`, `database`) | each table and view of the database outside the system schemas, named `schema.table` | `AmazonRedshift.Database(server, database, [Implementation="2.0"])`, then `<schema> = Source{[Name=…]}[Data]` and `<table>1 = <schema>{[Name=…]}[Data]` (*Amazon Redshift* below) |
| Azure Database for MySQL (`server`, `database`) | as MySQL's | `AzureDatabaseForMySQL.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]` ([mysql.md](mysql.md), *Azure Database for MySQL*) |
| SingleStore (`server`, `database`) | each table and view of the database (`Kind` `Table`, `View`) | `SingleStoreODBC.Contents(server, database)`, `<table>_Table = Source{[Name=…,Kind="Table"]}[Data]` ([mysql.md](mysql.md), *SingleStore*) |
| MySQL database (`server`, `database`, `query?`) | each table and view the user may read in every database but the system ones, or the SQL statement's result | `MySQL.Database(server, database)`, `Source{[Schema=…,Item=…]}[Data]`; with a statement `MySQL.Database(server, database, [Query=…])` ([mysql.md](mysql.md)) |
| Web (`url`, Desktop's *From Web*, Basic) | as a JSON file (the content starts with `{` or `[`), as an HTML page (it starts with `<` and has an `html`, `head`, `body`, `table`, `meta` or `title` tag or an HTML doctype near its start: each table that has rows, named by its caption, else `Table <n>`, its position in `Web.Page`'s result; a page with none is refused), or as a text file (anything else); an XML document is refused | `Json.Document(Web.Contents(url))`, `Web.Page(Web.Contents(url))` then `Data<n> = Source{n}[Data]`, or `Csv.Document(Web.Contents(url),[…])`, the rest as for files; a JSON or text item is named after the URL's last path segment ([odata.md](odata.md), *Web.Contents*). Desktop's own web Navigator may write another shape (it has also used `Web.BrowserContents` and `Html.Table`); not compared |
| OData feed (`url`) | each entity set of the service document (`Kind` `Table`); a feed URL that is an entity set: that table | `OData.Feed(url, null, [Implementation="2.0"])`, `Source{[Name=…,Signature="table"]}[Data]` in a step `<Name>_table` ([odata.md](odata.md)) |
| SharePoint folder (`url`, a site) | the site's files as a folder: `Combine` and `Load` items, as for a local folder | `SharePoint.Files(url, [ApiVersion = 15])`, the rest as for a folder ([sharepoint.md](sharepoint.md)) |
| Hadoop File (HDFS) (`url`, a name node's WebHDFS address and a folder) | the folder's files as a folder: `Combine` and `Load` items, as for a local folder | `Hdfs.Files(url)`, the rest as for a folder ([hdfs.md](hdfs.md)) |
| Google Sheets (`url`, a spreadsheet) | each sheet of the spreadsheet exported as a workbook (`Kind` `Sheet`), as for an Excel workbook | `GoogleSheets.Contents(url)`, the rest as for a workbook ([google-sheets.md](google-sheets.md)) |
| Google Analytics (`property?`, `dimensions?`, `measures?`) | without a property, each property of the accounts (`Kind` `Cube`, not loadable as such); with one, its dimensions and measures, one item each; with dimensions and measures, one report (`Kind` `Table`) | `GoogleAnalytics.Accounts([Implementation="2.0"])`, the account and property by `Id`, then `Cube.Transform` with `Cube.AddAndExpandDimensionColumn` and `Cube.AddMeasureColumn` ([google-analytics.md](google-analytics.md)) |
| Smartsheet (`region?`, `within?`) | without `within`, the workspaces (`Kind` `Workspace`, each naming its `within`), then every sheet and every report; with it, that workspace's or folder's folders, sheets and reports | `SmartsheetGlobal.Contents(region)`, then each level by `Id` ([smartsheet.md](smartsheet.md)) |
| SharePoint list (`url`, a site) | each list of the site that is not hidden, named by its `Title` (`Kind` `Table`) | `SharePoint.Tables(url, [Implementation = "2.0", ViewMode = "All"])`, `Source{[Id="<id>"]}[Items]` in a step named after the list's id ([sharepoint.md](sharepoint.md)) |

The delimiter is the one given, else the one a first line `sep=;` names, else tab for `.tsv`, else the one of
`,` `;` tab `|` that cuts the first 20 records into the most fields, as many each (a decimal comma aside), else
the one most of the first 60 lines are cut into as many fields by, else white space when it cuts every line into as
many, else the most frequent in the first record. The encoding is the file's as found or given
([Text files of other countries](#text-files-of-other-countries-g530-2026-12-24)). The first
row is promoted (`Table.PromoteHeaders(…, [PromoteAllScalars=true])`) when it reads as headers:
no cell is a number but years in order, at least one is not empty, and a second row follows (CSV). A last
`#"Changed Type"` step types the columns detected from the first 200 rows, corrected by the first 100,000 of a
local text file, 20,000 of any source behind a connector, 5,000 of a sheet or of files appended, then by the decimals further down (G905: to the end behind a connector, 10,000,000 rows of a local file) ([Shapes of real files](#shapes-of-real-files-g578-2026-12-24)); `detect_types: false`
leaves it out. With `culture`, the types are detected in it and the step names it
(`Table.TransformColumnTypes(…, {…}, "de-DE")`). A workbook is listed from the first 1,000 rows of each sheet (enough to tell its
headers and the tables in it); its type detection reads the first rows of the item only (*First rows only* below),
so listing a large sheet does not load it. A first row that stands above the headers is not promoted (since
2026-12-24, G582): one cell, then blank rows, then a row of several cells; or at most half as many cells as
the second row, which has three or more (a title, the names of groups of columns). **Two header rows** (2026-12-31): names of groups over names of columns are joined
(`North Units`), a group's name going on to the right until the next; the query reads both rows at each refresh. It is done only when
the names so made differ, else the rows are left. **Tables in a sheet** (2026-12-31): the parts that blank rows and blank columns set
apart, or that stand under a title, are offered as items of kind `Suggested` named by their first cell (`Stock A3`), each down to
its first blank row at the time of the refresh. **A word under a column** (2026-12-31): in a sheet of fewer than 200 rows, one or two cells such as
`Total` under three dates or numbers or more leave the column its type; the word is told (`unread`) and blank. Its first 5,000 rows are read
as a text file's 100,000 are: whole numbers followed by decimals are numbers, codes that start as whole
numbers (`2`, then `2A`) are texts, a column blank at first gets the type of its later values, and the
texts the types do not read (a `Total` under dates) are remarked in `warnings`. A page saved on the disk (`.html`, `.htm`, or one named as a
workbook) lists its tables (`Web.Page(File.Contents(…))`, 2026-12-31). `Csv.Document` is written without `Columns=`, unlike
Desktop's usual query, but when the first line has fewer fields than the others. An item
whose first rows do not load keeps its query and gives the reason (`error`).

### Shapes of real files (G578, 2026-12-24)

What public data files have and our synthetic ones had not, seen by importing them with `source.navigate` and
`source.load` ([the sources](../history/gaps-done.md#g578-real-public-files-what-is-left-2026-12-24-closed-2027-01-01)). The rules are
BIcraft's own, not compared with Desktop's Navigator; each has a synthetic file in
`crates/data/src/m/tests_real_shapes.rs`.

| Shape | What was wrong | Now |
|---|---|---|
| JSON records that lack a field, or have one the first lacks | the item did not load, or the field was missing | `Table.FromRecords(…, {every field}, MissingField.UseNull)` |
| JSON records inside records (GeoJSON's `properties`), lists inside records | the item did not load | records become columns `properties.name`; columns of lists are removed and remarked (`nested`) |
| A JSON record of records (`{"75": {…}, "13": {…}}`) | one item per record; a file of 34,006 did not finish in 100 s | one table with the key as `Name`; the records are listed one by one up to 20 |
| JSON rows as lists beside a list of names (`columns`, `data`) | the item did not load | `Table.FromRows(rows, names)` |
| One JSON record per line, `.jsonl` or `.json` | refused | `Lines.FromBinary`, `Json.Document` on each line |
| Digits after a zero in a JSON text (`"01"`) | a whole number | text |
| The same in a text file (`01001`) | a whole number, without a word | text when the codes have one width (G618); else still a whole number, remarked (`zeros`) |
| Codes that are numbers in the first 200 rows (`20A` at row 8,225) | blank cells, remarked | text. A mark for a missing number (`n/a`) leaves the numbers and is remarked |
| A column blank in the first 200 rows | text, so no sum | the type of its first values in 100,000 rows |
| Whole numbers, then decimals | rounded | a decimal number |
| Years as headers (`Country,1960,1961`) | `Column1`, `Column2`… and the names a row | headers |
| Lines of a title or notes above the table, `sep=;` | one column, the others lost | `Table.Skip`, remarked (`skipped`) unless blank or `sep=` |
| A header with fewer fields than the rows | the last fields lost | `Columns=` the rows' |
| Names that differ by their case (`ID`, `id`) | the item did not load | the second is `id_1` |
| A name that ends or starts with a space | the model could not be saved nor refreshed | found by its exact name |
| Columns lined up with spaces | one column whose name was the first row | cut by white space when every line has as many words and none starts with a space; else at the positions where every line has a space (below, G632); else one column, its first row kept |
| `.gz` files, of one or several members | refused; only the first member was read by `Binary.Decompress` | `Binary.Decompress(…, Compression.GZip)`, every member; unpacked as it is read, so a text file of any size loads as an unpacked one does (G632) |
| Lists two records deep or more in a JSON document (`{"cases": {"values": […]}}`) | not listed; the document's own item did not load | an item each, named by its path (`cases.values`), up to six records deep; the item of a record holds its own values, without its lists and records (G632) |
| A sheet of whole numbers, then decimals after row 200 | rounded | a decimal number: the scan that finds the sheet's used range notes the columns with a fraction (G632) |
| A Parquet file of nested columns | its first 200 rows decoded the whole row group | only the pages those rows need |
| `.dat`, `.tab`, `.asc`, `.geojson`, `.ndjson` | `kind` to be given | known |

**Files of fixed width (G632, 2026-12-24)** (`crates/data/src/linedup.rs`). A text file that no delimiter cuts is looked at line by line, up
to its first 8 MB: the places where every line has a space separate the columns, two places at least when there are fewer
than 20 lines, never with a tab, and under five lines only when the first one names the columns, each line fills them all and one holds numbers. Words that begin and end at other places from line to line go on from the column
before them (`NORTH PIER`). A column begins where its texts do; one lined up on the right begins just after the column before it, so
that a longer number is not cut. The query is `Csv.Document(…, [Delimiter={0, 12, 21}, Columns=3, …])`, then `Text.Trim` on each column. The first line is
headers when it has a name for each column and some column has a number in every other line. The cut is remarked (`cut`).
A second line of dashes or `=` alone, in runs parted by spaces (`-----  ---`), says where the columns are when no line has a character just
before one of them, however few the lines; it is skipped, and the first line is headers (2026-12-26). A load reads such a file in pieces, of any size (*Tables read in pieces*).

### Files

`File.Contents(path)`, `Folder.Files(path)` and `Folder.Contents(path)` read only under the
allow-list `SourceOptions::file_roots`; an empty list disables file access.

- **Paths.** A relative path is joined to the first root. An absolute path is accepted as
  written. Both are resolved (`..` and symbolic links) and must lie under one of the resolved
  roots. Anything else is `UnsupportedSource`, and `try` cannot catch it.
- **Missing files.** A missing file or folder inside a root is a catchable `DataSource.Error`.
- **Size.** Files larger than `max_bytes` are `LimitExceeded`, except CSV files the fast path
  streams (*Fast CSV loading*), capped by `max_file_bytes` and the memory budget, text and Parquet files read in pieces (*Tables read in pieces*), and
  SQLite and DuckDB files ([read from the disk](sqlite.md#reading-from-the-disk)).
- **Access.** There is no network, environment or registry access.

**`Folder.Files(path)`** lists every file under the folder and its subfolders;
**`Folder.Contents(path)`** lists the files and folders directly in it, a folder's `Content`
being its own contents table.

- **Columns.** `Content` (binary), `Name`, `Extension`, `Date accessed`, `Date modified`,
  `Date created` (datetime), `Attributes` (record), `Folder Path` (text), as in Desktop.
- **Order.** Per folder, the files sorted by name ignoring case, then each subfolder (sorted the
  same way); `Folder.Contents` lists files and folders together, by name.
- **Values.**
  - `Extension` runs from the last dot of the name, in lower case (`b.CSV` → `.csv`); it is
    empty for folders and names without a dot.
  - `Folder Path` is the folder as the query names it, with a trailing separator; on Windows
    `/` is spelled `\` (`Folder.Files("C:/data")` lists `C:\data\`).
  - `Attributes` holds, in this order, `Content Type`, `Kind`, `Size`, `ReadOnly`, `Hidden`,
    `System`, `Directory`, `Archive`, `Device`, `Normal`, `Temporary`, `SparseFile`,
    `ReparsePoint`, `Compressed`, `Offline`, `NotContentIndexed`, `Encrypted`, `ChangeTime`,
    `SymbolicLink`, `MountPoint`. `Content Type` and `Kind` come from the extension: `.csv` is
    `text/csv`, `CSV File`; `.txt` and no extension `text/plain`, `Text File`; `.json`
    `application/json`, `JSON File`; a folder `Folder`. Other extensions follow the same
    pattern with their registered media types (IANA), not checked against Desktop: `.xml`,
    `.htm`/`.html`, `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.tsv`, `.parquet`
    (`application/vnd.apache.parquet`), `.pdf`, `.zip`, `.png`, `.jpg`/`.jpeg`, `.gif`, `.svg`;
    any other is `File` with no content type. The flags are Windows' own; on Linux read-only
    comes from the permissions and hidden means a dot file. `ChangeTime` is the modification
    time.
  - Dates are local time, as Desktop shows them: the file times plus the caller's local offset
    (`SourceOptions::clock_local_offset_minutes`, the one the clock functions use), UTC when it
    gives none. One offset serves every file, the one at the evaluation's instant: a file
    written on the other side of a daylight-saving change is an hour off from Desktop, which
    uses the offset at the file's own time.
- **Laziness.** A file's content is read only when used (each read capped at `max_bytes`), so
  `Table.SelectRows(Folder.Files(…), each [Extension] = ".csv")` never reads the other files.
- **Links.** An entry whose resolved path is outside the roots is skipped; a linked folder is
  never entered (no loops). Entries count against `max_rows` and the step budget; nesting is
  capped by `max_depth`.

Desktop's "Combine files" queries load: the filter on `[Attributes]?[Hidden]?`, a function
query over `[Content]`, `Table.ExpandTableColumn`.

### The steps of Combine files and of the splits

Sources: Microsoft Learn, [Combine files overview](https://learn.microsoft.com/en-us/power-query/combine-files-overview),
[Combine CSV files](https://learn.microsoft.com/en-us/power-query/combine-files-csv),
[Split columns by positions](https://learn.microsoft.com/en-us/power-query/split-columns-positions) and
[Splitter.SplitTextByCharacterTransition](https://learn.microsoft.com/en-us/powerquery-m/splitter-splittextbycharactertransition);
the function's tie to its sample as black-box observed for Create function
([model-objects.md](model-objects.md)). The queries below have not been opened in Desktop (G67).

`query.combine_files` (`crates/engine/src/query_combine.rs`) writes, for a query `Sales` over `Folder.Files`:

| Query | M | Group |
|---|---|---|
| `Sample File` | the list, then `Navigation1 = Source{0}[Content]` (the first file), or `Source{[#"Folder Path"=…,Name=…]}[Content]` | `Transform File from Sales\Helper Queries` |
| `Parameter1` | `#"Sample File" meta [IsParameterQuery=true, BinaryIdentifier=#"Sample File", Type="Binary", IsParameterQueryRequired=true]` | the same |
| `Transform Sample File` | what the Navigator writes for that file, `Parameter1` in the place of `File.Contents(…)`, without a type step | `Transform File from Sales` |
| `Transform File` | `let Source = (Parameter1 as binary) => <Transform Sample File> in Source`, tied to it | `Transform File from Sales\Helper Queries` |

and adds to `Sales`: the hidden files filtered out, `Table.AddColumn(…, "Transform File", each #"Transform File"([Content]))`,
`Name` renamed `Source.Name`, the other columns removed, `Table.RemoveRowsWithErrors` when files with errors are skipped,
`Table.ExpandTableColumn(…, Table.ColumnNames(#"Transform File"(#"Sample File")))`, and a type step from the first 200
rows put together. Its columns are the example's: the answer's `warnings` name the columns that only other files have (`left_out`) and those a file
lacks (`blank`), from the columns of at most 200 files and 32 MiB (10 files when the folder is a URL), `not_compared` counting the rest;
`all_columns` expands the others too, `Table.ColumnNames(…) & {"Discount"}`, renamed when two names differ by their case alone.
An archive gives what it holds, its file taken as the only one (`List.Single` over the entries that are no folder and no
`__MACOSX/` one) when the example holds one, whatever its name. A SQLite or DuckDB file is read where it is: `Sample File` is its path, `Parameter1`
a text, and the connection string is written around it; a folder at a URL is refused. A file left without a row gives one row of blanks, as an expand does in M.
A refresh reads the files several at a time and holds none longer than its rows take to go through the steps (*Tables read in pieces*).

The splits are `Table.SplitColumn(prev, column, splitter, names)`. By delimiter ([Split columns by delimiter](https://learn.microsoft.com/en-us/power-query/split-columns-delimiter)):
`Splitter.SplitTextByDelimiter(d, QuoteStyle.Csv)`, once `Splitter.SplitTextByEachDelimiter({d}, QuoteStyle.Csv, fromEnd)`. By number of characters:
`SplitTextByRepeatedLengths(n)`, from the end `(n, true)`, once `SplitTextByPositions({0, n}, fromEnd)`. Into rows, for any of them:
`Table.ExpandListColumn(Table.TransformColumns(prev, {{column, splitter, let itemType = (type nullable text) meta [Serialized.Text = true] in type {itemType}}}), column)`.
The gear reads each back.

Change type with a culture (*Using locale*) is `Table.TransformColumnTypes(prev, {{column, type}}, "de-DE")`, named *Changed Type with Locale*.

The last two are `Table.SplitColumn` with `Splitter.SplitTextByPositions({0, 6, 14})` (a column for each position) or
`Splitter.SplitTextByCharacterTransition({"a".."z"}, {"A".."Z"})`; what is no digit is `(c) => not List.Contains({"0".."9"}, c)`.
A test written as a function is asked once for each character, not for each row: 1,200,000 texts of a file split in 3.6 s
instead of 26 (4 cores, 2026-12-28); a test written as a list, 0.8 s.

### Fast CSV loading

CSV files load without building an M value per cell when the query has the common shape:
`Csv.Document(File.Contents(path), options)`, optionally followed by
`Table.PromoteHeaders(…)` and then `Table.TransformColumnTypes(…, {{name, type}, …}, culture)`
(as `let` steps or as nested calls; `crates/data/src/m/fastcsv.rs`, and `csvrows.rs` for the
records). `read_csv` (`table.import {csv}`) uses the same tokenizer
(`crates/data/src/csv_fast.rs`).

- **Also taken (G632, 2026-12-24).** The file may be packed: `Binary.Decompress(File.Contents(path), Compression.GZip)` is unpacked as the
  blocks are read (`crates/data/src/gunzip.rs`), what it unpacks to counted against `max_file_bytes`. `Table.ReplaceValue` steps
  may stand before the type step, on columns it types: a text without a digit replaced by null (`Replacer.ReplaceValue`), or a
  space, an apostrophe or a character beyond ASCII replaced in a column of numbers (`Replacer.ReplaceText`). None of these is
  in a field read in place, so only the other fields go through them, and a query without such steps is read as before.
  On columns of texts (2026-12-24, G490) such steps may stand before or after the type step: any text replaced by null, an
  empty one included, or any part of the texts by another. A step after the types that names a column of numbers or
  dates too leaves it as it is, as the evaluator does: no number is a text.
- **Only the columns kept (G725, 2026-12-24).** `Table.SelectColumns` and `Table.RemoveColumns`, with a plain list of
  names, may stand before or after the type step: a column not kept is not converted, and several in a row are
  passed over together, eight bytes at a time, unless a quote is met.
- **Steps on whole columns (G829, 2026-12-25).** `Table.RenameColumns` and `Table.ReorderColumns` too, and any number of
  these steps and of type steps one after the other ([parquet.md](parquet.md#large-files), *Steps on whole columns*),
  before or after the replacements; in each file of a `Table.Combine` as well.
- **Files put together (G725, 2026-12-24).** `Table.Combine({A, B, …})`, each a query of this shape or a
  Parquet file's, is read file by file into the same sink (`crates/data/src/m/fastcombine.rs`), the type step
  and the choices of columns after it made in each. The names and types in M of every file's columns are
  read first: when they are not the same, in the same order, the evaluator combines them, as it does
  under the privacy firewall, for an untyped column, and for tables that are other queries.
- **Also taken (G714, 2026-12-24).** A file the query takes out of a ZIP archive, and the text files of one appended
  ([archives.md](archives.md#large-archives)): its bytes are read where they are in the archive and unpacked as the blocks are read.
- **Same result.** Names, types, values, blanks, date kinds and errors are the evaluator's (or
  `read_csv`'s sequential reader's): differential tests compare both paths on generated files
  (quotes, embedded line breaks, empty fields, short and long records, en-US/fr-FR/de-DE,
  dates, decimals, currency, BOM, CRLF and lone CR, code pages, multi-byte delimiters,
  malformed and binary input). Cells are converted by the same functions, with exact fast forms
  for plain integers, fixed decimals, plain numbers and ISO dates.
- **What it takes.** `Delimiter` (any text without `"`, CR or LF), `Columns` as a count,
  `Encoding` 65001, 1200, 1201, 1252, 28591, 20127 or none, `QuoteStyle.Csv` or `.None`,
  `ExtraValues.Ignore` or `.Error`; column types text, any, number (every facet), logical,
  date, datetime, time, duration. Anything else (another option or type, a column list, a
  missing column, a step that shadows a library name, a parameter as the path) runs in the
  evaluator as before.
- **Parallel and streamed.** One thread reads the file ahead in blocks of at most 4 MiB, each
  ending at a line break, and the other cores parse them, typed straight into the columns; the
  blocks are taken in the file's order. With `QuoteStyle.Csv` a line break may sit inside quotes,
  so a block ends where the number of quotes before it is even. That is a guess (a stray quote
  makes it wrong): a record a block does not finish is read again with the block after it, so the
  records are always the sequential reader's. Every encoding streams, bytes that are not valid
  UTF-8 included, but UTF-16, which is decoded whole first.
- **Fields read in place** (2026-12-23). A whole number, a fixed decimal, a number of at most 15
  digits or an ISO date is computed from the block's bytes, eight at a time, as its digits are
  recognised; a number's digits and its power of ten are then both exact doubles, so their quotient
  is the double parsing the text gives. Since 2026-12-24 (G248) whole numbers of 19 digits, numbers of up to
  28 digits or with an exponent, ISO dates followed by a time, `true` and `false`, and all of these
  between quotes are read there too. A number of 16 to 19 digits is the double around the quotient of its
  digits and its power of ten that is nearest, found in whole numbers, not by parsing it again (G725). Other fields go to the plain forms other programs write
  (`crates/data/src/m/written.rs`: groups, currency symbols, dates in the culture's order), then to the
  evaluator's conversion, and a column keeps the answers while its texts repeat; a quoted field with a
  doubled quote and any other record are read again by the tokenizer.
- **Packed chunks** (2026-12-23). A refresh (`bicraft_data::m::load_m_chunks`) gets whole numbers,
  currency, doubles and dates as one machine number per row, and a text column as its distinct
  values and codes, as from Parquet. Since 2026-12-24 a block's texts are kept once each in one buffer, with
  the hash they are looked up by, a code per row (`bicraft_vertipaq::TextRows`,
  `crates/vertipaq/src/texts.rs`), and put after the column's with one lookup each
  (`CodedColumn::append_texts`): no text of a row is allocated. Once more than three quarters of the rows had a text of
  their own, the texts that follow are kept as they come. `load_m_chunked`, the profile and a table kept whole have one cell per row.
- **Limits.** `max_rows`, `max_cell_bytes`, `max_steps` (the evaluator's count for these
  steps) and `max_millis` apply as in the evaluator, with the same messages. `max_bytes` does
  not cap these files: `max_file_bytes` (default 64 GiB) does, and the memory budget
  `max_load_bytes` (default 16 GiB) refuses a load whose table (24 bytes a cell plus texts) and
  blocks, estimated from the first 64 MiB and counted while loading, would not fit. The same bytes are
  reserved against the process-wide limit (`BICRAFT_MEMORY_LIMIT`, class `io`) while loading.
  `read_csv` applies the budget too.
- **Counted, not held** (2026-12-03, G135). The full column profile (`query.profile {full:
  true}`) reads a query of this shape block by block through
  `bicraft_data::m::load_m_streamed_counting`: each block's rows, with the error values each
  column held (a text that does not convert, loaded as a blank), go to the profile's counters
  and are dropped. Nothing is kept, so `max_rows` does not apply there; every other limit and
  the memory budget do. Other queries are evaluated whole, under every cap.

### Fast Excel and JSON loading

Since 2026-12-03 (G137), the Navigator's queries of a workbook item and of a JSON list of
records load without building an M value per cell, as CSV and Parquet files do
(`crates/data/src/m/fastexcel.rs`, `fastjson.rs`, sharing `fastload.rs` with the Parquet path):

- **Excel.** `Excel.Workbook(File.Contents(path)[, useHeaders[, delayTypes]])`, an item
  `Source{[Item=…, Kind=…]}[Data]` (a sheet or an Excel table; the key's fields among `Name`,
  `Item`, `Kind` and `Hidden`, naming exactly one item), optionally `Table.PromoteHeaders(…)`
  and then `Table.TransformColumnTypes(…)`. The item's worksheet is read once, cell by cell,
  with a tokenizer that allocates nothing per cell (`xml::Lexer`, which the evaluator's
  `xml::Reader` and `Excel.Workbook` itself now use too), and each cell is converted straight
  into its column. The header rows are promoted by the evaluator's own functions; the
  workbook's other items are read for their header rows only, for the errors `Excel.Workbook`
  raises on them (a header cell holding an error, a sheet too wide). A cell right of the first
  row's widens the table (a promoted name depends only on the columns before it); a cell left of
  it, rows written out of order or a cell given twice run in the evaluator.
- **JSON.** `Json.Document(File.Contents(path)[, encoding])`, then `Table.FromRecords(…)`
  (one argument), optionally `Table.TransformColumnTypes(…)`. The document is read record by
  record; the columns are the first record's fields (a repeated key keeps its last value), a
  field that is not a column is left out. A field holding an object or a list, a record without
  one of the columns, an empty list or text `Json.Document` refuses run in the evaluator.
- **Same result.** Names, types, values, blanks, date kinds, error counts and errors are the
  evaluator's: differential tests compare both paths on generated workbooks (shared and inline
  strings, rich text, numbers in every form, date styles of both date systems, phantom
  1900-02-29 serials, booleans, error cells, ISO dates, empty cells, blank rows, sheets away
  from A1, Excel tables, `useHeaders`, double promotion, cultures, `strict_errors`) and on
  generated JSON lists (numbers in every form, escapes, surrogate pairs, BOM, keys in another
  order, extra, repeated and missing keys, nested values). Cells go through the same
  conversions (`Table.TransformColumnTypes`, then the load), with exact fast forms for whole
  numbers, amounts with up to 4 decimals, numbers of at most 15 digits, whole date serials, ISO
  dates and texts.
- **Packed columns** (since 2026-12-23, G261, `packed.rs`). A column is filled as a CSV file's: one
  machine number per row, or the distinct texts and a code per row. A column without a type holds
  the type of the values met so far, and the parts of the table are typed together at the end, as
  their cells would be. A JSON text is cut before records into blocks of 4 MiB the scan pool reads;
  a cut is a guess (`}, {` may be inside a string), so a block counts only when it starts where the
  one before it stopped, and is read again from there otherwise. A worksheet cell written
  `<c r="A1" s="1" t="s"><v>7</v></c>` is read whole (`Lexer::plain_cell`), any other form token by
  token.
- **Limits.** `max_rows` and `max_columns` apply; a JSON document past a cap and an error the
  evaluator reports run in the evaluator, which reports them with its own messages. The rows go
  to a refresh's sink 65,536 (a sheet) or a block (JSON) at a time as they are read, when every
  column has a type (an untyped column's type is inferred from all its rows: every chunk at the
  end). Not checked: a row cap or step limit the workbook's other
  items would hit when read whole.

### Fast reading of table literals

A `let` of one step, a typed `#table` literal, as `table.import {csv}` writes it, is read once from its
text into columns (`crates/data/src/m/fastliteral.rs`, since 2026-12-23, G261): no token, expression or M
value is made of a cell. The import, which reads its literal back to check it, a save and a
visual over a table not saved yet all read it so.

- **Taken.** `type table [#"Name" = type, …]` with the types text, `Int64.Type`, number,
  `Currency.Type`, date, datetime and logical, and rows of literals of the column's own type or null
  (`#date`, `#datetime`, `#nan`, `#infinity`, texts with the lexer's escapes). Numbers, dates and the load's
  conversions are the evaluator's functions.
- **Left to the evaluator**, for its table or its error: anything else (another type, form or step, a
  comment, a value of another type, two columns of one name, another query named as a type is), a text
  or table past a cap, and a literal within a factor of the step budget (16 steps are counted for each cell).
- **Checked by** `tests_fastliteral.rs`: generated literals, whole and with characters lost, doubled or
  moved, give the evaluator's table wherever this reading answers.

### Fast loading of database files

A table of a DuckDB or SQLite file ([duckdb.md](duckdb.md#as-a-data-source),
[sqlite.md](sqlite.md#as-a-data-source)), as the Navigator writes the query, alone or followed by
steps on whole columns (`Table.TransformColumnTypes`, `SelectColumns`, `RemoveColumns`, `RenameColumns`,
`ReorderColumns`; [parquet.md](parquet.md#large-files)), loads block by block into packed columns
(`crates/data/src/m/fastdb.rs`, 2026-12-23), as CSV and Parquet do. The evaluator navigates to the table, so the sandbox, the
privacy firewall and the refresh stamps are its own; a block is a DuckDB row group
(`Database::groups`) or 4 MiB of SQLite leaf pages (`Database::blocks`; for a `WITHOUT ROWID` table,
the rows its interior pages hold come between them, in key order), read and converted by
whichever thread of the scan pool takes it, two blocks per thread in flight.

- Whole numbers, doubles and dates load as one number per row, texts as their distinct values and
  codes (a DuckDB dictionary is never written out row by row), and a type step converts each distinct
  text once. Any other value goes through the evaluator's own conversion, one by one.
- In a SQLite table (G736, 2026-12-24), a type step to the type a column has changes nothing, one to a currency takes whole
  numbers and the doubles that are an amount of at most four decimals as they are, and a date or time stored as a text
  is converted once per block for each text. A block's texts are kept in one buffer (`TextRows`), as a CSV file's.
- A SQLite column without a type (dates, booleans, undeclared columns) takes the type its values
  give, as the evaluator infers it from the whole column: a first pass over the blocks finds it.
- SQLite's `VIRTUAL` columns are computed for each block's rows by the thread that reads it (their
  expressions read their own row only). A column BIcraft does not read (one DuckDB computes) is
  blank, an error counted for each row, as the evaluator's error cells load.
- The evaluator runs the query when a value does not load into its column's type (its error names the
  row), for views, full-text tables, a nested column that no step removes (it does not load), and any
  other step.
- The file is held in memory while it is read: it counts against `max_load_bytes` and the process-wide
  memory limit, no longer against `max_bytes`, which refused files over 256 MiB.

Same names, types, values and errors as the evaluator, checked on the DuckDB fixtures and on SQLite
files in both text encodings with random type steps (`tests_fastdb.rs`); times in
[benchmarks-log.md](../history/benchmarks-log.md#tables-of-duckdb-and-sqlite-files-2026-12-23).

### Workbook files read as streams

Since 2026-12-03 (G137, G138), `Excel.Workbook` over a workbook file not read yet
(`File.Contents(path)`, sandboxed) does not inflate the whole package. It reads the ZIP directory
and the small parts (workbook, relationships, shared strings, styles, tables) and leaves each
worksheet part (`xl/worksheets/*.xml`) in the file (`bicraft_opc::Package::open_deferring_if`).
A worksheet is inflated on another thread while its cells are read, a few chunks of 64 KiB ahead
(`xml::Stream`, whose tokens are those of the whole text whatever the pieces), and the inflating
stops when the reading stops: the Navigator's listing (two rows per sheet) and the first rows of
an Excel table inflate only the start of the sheet. A read to the sheet's end (a refresh, the
used range's scan below) also walks it on several threads: the inflated text is cut into pieces
of about 1 MiB before a `<row` tag, each piece is walked on its own thread into compact records
of its rows and cells, and the records are taken in document order (`lib/source/par.rs`). A
piece walked alone is used only when that is what one walk of the whole text gives there (the
text before it ends between two tokens outside a cell, and the piece starts with a numbered
`row` tag and reads no cell end before a cell start); otherwise it is walked again from where
the walk before it stopped, so a comment, a CDATA section or a tag cut by a piece's end, rows
without numbers or malformed cells give the same rows as before. The size caps are the same as for a package
read whole, checked on the parts' declared sizes; a stream fails past its part's declared size,
and a part read to its end is checked against its size and CRC-32 (`Part::stream`).

The first rows of a sheet (`Table.FirstN`, the Navigator's type detection) also need the sheet's
used range, so the whole sheet is scanned once. What that scan finds (the used range, the cells
holding a value, whether the row numbers never go down) is kept for later reads of the same part,
keyed by its CRC-32, its sizes and the number of shared strings (at most 64 entries, a few words
each, for the process): the next read of the first rows of a sheet whose rows are in order stops
after them. A workbook in memory (from `Binary.Combine`, a web source, …) is read whole as before.

Differences on damaged files: a worksheet whose text is not UTF-8 is left out of the
navigation table, as before, by the reads that reach its bad bytes; a read that stops before
them shows the sheet. A worksheet whose bytes do not match the ZIP entry's CRC-32 fails when
read to its end ("The file is not a valid Excel workbook"), not when the package is opened.

### First rows only

`Table.FirstN(table, n)` with a literal count (the Power Query editor's preview and column
profiling, `query.preview` and `query.profile`, a Keep top rows step, the Navigator's type
detection) evaluates its table for its first rows only (`crates/data/src/m/eval/prefix.rs`,
2026-12-01, G70):

- **Steps run on their input's first rows**: `Table.AddColumn`, `TransformColumnTypes`,
  `TransformColumns`, `RenameColumns`, `SelectColumns`, `RemoveColumns`, `ReorderColumns`,
  `DuplicateColumn`, `ReplaceValue`, `ReplaceErrorValues`, `AddIndexColumn`,
  `ExpandRecordColumn`, `FillDown` (their row `i` depends only on rows up to `i`);
  `PromoteHeaders` takes one row more, `Skip` / `RemoveFirstN` with a literal count that many
  more, `FirstN` the smaller count. `Csv.Document` stops after the rows wanted and, over a
  file not read yet (`File.Contents` gives a binary read when its bytes are used), reads only
  the start of the file: 64 KiB, then four times more each time, cut at a line feed, until it
  holds the rows wanted (since 2026-12-03, G135; UTF-16 files are read whole). The text read
  stays under `max_bytes`, so the first rows of a 348 MB file preview while the whole file is
  still refused. `Parquet.Document` reads only the row groups the rows need
  ([parquet.md](parquet.md), *Large files*). `Table.FromColumns` of a literal list reads the first items of each list, through
  `List.Numbers` and `List.Transform`.
- **A workbook's item** (`Source{[Item=…,Kind=…]}[Data]` over `Excel.Workbook`, the Navigator's
  queries): each sheet is read into values for its first rows only (one more with `useHeaders`);
  its other cells are scanned for the used range alone, so the item has the columns and blank rows
  of the whole read. An Excel table reads its header row and its first rows (2026-12-02, G138).
- **Since 2026-12-24 (G248)**, without a connector (which is sent the requests of the whole step):
  `CombineColumns`, `DemoteHeaders`, `ExpandListColumn`, `ExpandTableColumn` and `SplitColumn` into a
  number or a list of columns run on their input's first rows; `RemoveLastN`, `Range` and `AlternateRows`
  with literal counts on as many more as those say. `Table.Combine` of a written list reads its tables one after
  the other until there are n rows, and one row of each of the others, for its columns.
- **A filter** (`Table.SelectRows`) runs on the first 8 × n rows (at least 8,192), then 16 times
  more, then on as many as the rows found so far say (when that is at most 16 times more again), then
  on every row when those did not give n rows. So do, since 2026-12-24, `Distinct`, `Unpivot`,
  `UnpivotOtherColumns`, `RemoveRowsWithErrors`, `SelectRowsWithErrors`, and `NestedJoin` and `Join` of the kinds whose
  rows follow the left table's (inner, left outer, full outer, left anti, left semi), the right table read whole.
- **A sort** (`Table.Sort`) reads every row's keys but orders only its first n rows: the best n
  are kept while the rows go by, ties in their input order as the stable sort keeps them (a
  comparer of two rows sorts every row). A `Table.AddColumn` under the sort whose column the
  sort does not name (by column names only, no key function) runs after it, on those n rows
  only (2026-12-03, G140).
- **Steps that need every row of large files** (since 2026-12-29, G1074; for a sort over a CSV file since 2026-12-06, G140): a
  sort, a group by, a removal of duplicates, a merge or files put together are read a piece at a time (*Tables read in pieces*
  below). A sort keeps the best n rows of each piece; the others stop as soon as n rows are there, which a group by, whose totals need every row, never does.
  So a CSV file larger than `max_bytes` previews after a sort, whatever row-wise steps are under it. Files of less than 32 MiB together,
  or small enough for the editor to keep their steps' tables (*Step tables kept between previews*), are read whole. When an error stops a step, the evaluator starts again and says it.
- **Anything else** (a grouping of small files, a step this list does not name, a step a `let`
  shadows) is evaluated whole and cut. A step read for its first rows is not kept: a step
  that needs it whole (a function reading `Table.RowCount(Source)`) evaluates it then.
- **Same rows.** The rows given are the first rows of the whole evaluation (differential tests
  in `crates/data/src/m/tests_prefix.rs`). An error the whole evaluation would raise on a later
  row (a filter's condition, a list item) is not raised: those rows are not read.
- **With a connector allowed** (since 2026-12-03, G140) the steps above take exactly the rows
  they need and a filter runs on every row (no first tries, which would send more requests); a
  remote table is cut by folding the row limit into its query. So the first rows of a sort after
  an added column reach the source as one query with the filter, the `ORDER BY` and the limit
  (*Query folding*), and the column is added to those rows only.
- **Privacy firewall.** Each `let` binding read for its first rows is a step of the firewall, as
  when it is evaluated whole: the same requests are allowed and refused, with the same message
  (`tests_firewall.rs` compares both). Never used for folding probes and query diagnostics.

A grouping of rows that follow one another (`GroupKind.Local`) is read from the first rows since 2026-12-31: its first groups are whole once another
has started. Any other grouping, and a pivot, need every row: the last one of the table may belong to the first group.

Tables that an added column makes, one a row, then expanded (Combine files; 2026-12-28): the first row's table is made and expanded,
then sixteen rows' and so on until the rows asked for are there. The first 101 rows of 12 files of 100,000 rows
take 0.14 s instead of 1.6 (4 cores); the whole, at the load, 1.8 s. Not when a connector is allowed.

### Steps by blocks

Since 2026-12-22 (G248) the evaluator holds a table's rows as columns where a step made them so,
and runs the common steps over blocks of 16,384 rows on the scan pool's threads
(`crates/data/src/m/cols.rs`, `m/eval/blocks.rs`, `m/lib/columns.rs`). The row evaluator is the
reference: the values, their types and number forms (double or exact decimal), nulls, error
values, the error that stops a step and its row, the row order, and the steps counted against
`max_steps` are its own.

- **Columns.** A cell is one tag byte and 64 bits: a double, a decimal's mantissa (its scale in
  the tag), a day, a time, or where its text is in the column's one text buffer. A value without
  such a form (an error, a list, a record, a date with a time zone at another offset than 0, a decimal kept as read from
  text) stays an M value beside the column. Steps share columns: renaming, removing, reordering
  and duplicating columns copy nothing, adding one copies nothing of the others. A function that
  asks for rows gets them, made once from the columns.
- **Steps with a columnar form.** `Csv.Document` (over rows read whole), `PromoteHeaders`,
  `SelectRows`, `AddColumn`, `TransformColumns`, `TransformColumnTypes`, `RenameColumns`,
  `RemoveColumns`, `SelectColumns`, `ReorderColumns`, `DuplicateColumn`, `AddIndexColumn`,
  `ReplaceValue` (with a library replacer), `FillDown`, `FillUp`, `SelectRowsWithErrors`,
  `RemoveRowsWithErrors`, `FirstN`, `LastN`, `Skip`, `RemoveLastN` and `Range`, `Sort` by columns,
  `Distinct` and `Group` by columns (texts whatever their case too, `GroupKind.Local` too, not with
  a function as comparer), `NestedJoin` and
  `Join` of every kind, `ExpandTableColumn` of the column a join made, and, in
  `m/lib/reshape.rs`, `Combine`, `Unpivot` and `UnpivotOtherColumns`, `Pivot`, `SplitColumn` by
  any library splitter (not one whose characters are tested by a function), `CombineColumns` by a
  delimiter or a function the workers may call (below), and `ExpandRecordColumn`. A
  step whose result would pass the row limit takes the row form, which says so. A table of fewer than 256 rows held as values
  keeps the row form.
- **The other steps of the menus** (`m/lib/unfold.rs`, since 2026-12-24): `ReplaceErrorValues`,
  `DemoteHeaders`, `ExpandTableColumn` of any column of tables (the groups of All Rows, the tables of files),
  `ExpandListColumn`, `AggregateTableColumn` of the column a join made. The lists a splitter gives a column of texts
  (Split Column into rows) are held as one column of their items.
- **Rows kept or put in order.** A filter, a sort, a join or a removal of rows holds, for each column of
  cells, the numbers of its rows (`Col::Later`), once for all of them; the cells are made the first time a step
  reads the column, together for the columns a step reads. When fewer than one row in eight is left, they are made at once, so
  that the source is not held for them.
- **Sorting** (`m/lib/sorting.rs`). The keys of a row are packed into one number of at most 128 bits that
  compares as they do: whole numbers by their distance from the smallest, other numbers and dates by their ordered bits, texts
  by the bytes after those they all begin with, a bit for null; a descending key is turned round. Rows of the same number are compared
  cell by cell when it does not hold their keys whole. Texts compare by UTF-16 units, on their UTF-8 bytes.
- **Literals.** A call of literals alone in a row function (`#date(2024, 1, 1)`, `Date.From("2024-01-01")`) and
  the local clock, which an evaluation reads once, are evaluated once for every row, their steps counted for each.
- **Row functions.** `each` (or a function of one untyped parameter) is compiled once when it is
  made of field reads (`[A]?` too), literals, names whose value is a scalar already evaluated,
  operators, `if`, `let`, `try` (`otherwise`, `catch`, or the `[HasError]` and `[Value]` of its
  record), a field of a record written there, a field of the row by a name that is computed (`Record.Field(_, …)`,
  `Record.FieldOrDefault`), `is` and `as` of a primitive type, a function of the
  query (its body takes the place of the call),
  `List.Contains` of a list of literals or of a name whose list is already evaluated, and the
  library functions of a list that only read their arguments and the culture (text, number, date
  and duration functions, `blocks::PURE`; on a list written there, `List.Sum`, `Text.Combine`,
  `Text.Split(…){0}` and the others of `blocks::OF_LIST` and `TO_LIST`). A list may be the value of a name of a `let`, or what a
  splitter of literals gives (`Splitter.SplitTextByDelimiter("-")([A]){0}`, a column from examples); an argument may be a list or a record of
  literals (`{"0".."9"}`, `[Format = "yyyy"]`), a library function, or a function that reads nothing of the row
  (`List.Transform(Text.Split([A], "-"), each Text.Trim(_))`): each worker makes these once. A name of a `let` is
  evaluated where a row first reads it, once; `try` catches what the row evaluator would raise; what
  reads the error a `catch` is given is the row evaluator's.
- **Functions carried to the workers** (`m/eval/carried.rs`, since 2026-12-23). A function without a
  compiled form whose every name is its own, a value already evaluated, a function of the query or a
  library function that reads only its arguments, the culture and the limits is copied into a form a
  thread may take (its expression and the values it reads, at most 20,000 parts, 40 deep). Each
  worker makes it again and calls it with a row evaluator of its own, 1,024 rows at a time, from
  1,024 rows on; a list or a record it gives is made again on the evaluator's thread. A worker has no
  clock, connector or file, nor a query not evaluated yet, goes at most 40 expressions deeper than the step, and counts
  against the steps left: a row that raises an error, meets one of these or gives another kind of
  value is the row evaluator's, in row order. Anything else (`#shared`, a file, a connector,
  a function that calls itself by its query's name) takes the row evaluator for every
  row: a step with a side effect or an unknown function is never split. A name some rows only read (`if [I] = 0 then null else
  Previous{[I] - 1}`) is looked at again after a few rows, then after more: the rows after the first that reads it are the workers'.
- **Tables of the query in a row function** (since 2026-12-28, G1044). `Rates{[Code = [Code]]}[Rate]` or
  `Table.SelectRows(Rates, each [Code] = r[Code])` is carried too: a table already evaluated, without keys and whose columns'
  types have no fields of their own, is shared with the threads, its columns not copied; so are the tables a join put in the
  row (Merge Queries), each made of the rows it matches, and a table of a database file once it was read. The step's table of a source that is asked by queries (a connector's) stays
  with the evaluator: nothing more is asked of a source, nor more often. A table the function gives comes back when it is some
  rows of columns; one made row by row is the evaluator's. A step table kept from one evaluation to the next (the editor) is taken as one just evaluated.
- **Rows found by a value** (`m/lib/lookup.rs`, since 2026-12-28, G1044). Inside a row function, the rows of `T{[K = v]}` and of
  `Table.SelectRows(T, each [K] = v and …)` are looked for by the value: the column is gone through the first two times, then has an
  index of its values (a hash a distinct value, drawn from a secret of the process, and the rows by value), made once and shared by the threads, freed with the column. The
  equality must come first in the condition, or one on each side of every `or` (the rows of each together, 64 at most), `v` must read nothing of `T`'s row, and the column hold no error nor a value without a cell. The rows
  found are only where to look: the evaluator compares them, so that equality, duplicates (*The key matched more than one
  row*) and the errors of the rest of the condition are its own. This is the one place where fewer evaluation steps are counted than row by
  row: the rows found, not those of the table. In place of `[K]` the equality may have an expression of the row's fields, literals, operators, `if` and
  the functions run by blocks (`Text.Lower([K]) = r[A]`, `[K] & "-" & [L] = r[A]`): it is made a column the first time, on each thread, and the last eight are kept. Where it raises
  an error for a row, or gives a value without a cell, every row is gone through as before. Another condition over 48 rows or more is compiled on the worker, with the fields of the outer row as literals.
- **A list or a table gone through for each row** (`m/eval/blocks/loops.rs`, since 2026-12-29, G1044) runs on the cells, when it is written in one of these ways:
  - keywords: `List.AnyTrue` or `List.AllTrue` of a `List.Transform`, `List.MatchesAny`, `List.MatchesAll`, and `List.First`, `List.Last`, `List.Count` or `List.IsEmpty` of a `List.Select`,
    over a list of the query of at most 1,000 scalars, by a function whose body has a compiled form (it may read the outer row: `each Text.Contains(r[Note], _)`, with or without `Comparer.OrdinalIgnoreCase`);
  - the pieces of a text: `Text.Combine(List.Transform(Text.Split([A], "-"), Text.Proper), " ")`, by a function of one argument or one written there;
  - rows of a table of the query by comparisons with the row: `Table.SelectRows(Rates, each [From] <= r[Day] and [To] >= r[Day])`, then an item, a column or `List.Sum` of one. Each comparison has a column of the
    table on one side and, on the other, an expression that does not read the table's row, evaluated once a row. A null comparison, an error or a cell of another kind gives the row back to the evaluator. An equality first, over 500 rows or more, takes the index above.
- **Lists of the query.** `List.Contains(T[K], v)`, `List.PositionOf(L, v)` and `L{i}` of a list or a column already evaluated read a
  table of its values, or the item, without the list being made again for each row. `List.Count`, `List.First`, `List.Last`, `List.IsEmpty` and `List.Range` do not
  go through the list looking for tables to read: a running total by `List.Generate` was quadratic for it.
- **Records and lists held by field** (`m/fields.rs`, since 2026-12-28, G1045). A row function that ends in a record, a list of a given
  length or a `try` written there, in a `Record.TransformFields` of the row or of such a record by functions written there or of the library, or whose first row gives a record, writes a column for each field; the record of a row is made when
  something reads it, and `ExpandRecordColumn` or `ExpandListColumn` takes the columns. A record of other fields (the `Error` of a `try`) has columns of its own.
- **Replace and split by a function** (since 2026-12-28, G1044). `ReplaceValue` whose value to find or to put is a function of the row, by a library
  replacer; `SplitColumn` by a function, and a library splitter with `ExtraValues.List` or `ExtraValues.Error` when the names or the number of the columns
  are given and the default is null.
- **Aggregations of `Group`** (`m/lib/grouped.rs`). `Table.RowCount`, `each Table.RowCount(_)`,
  and `each F([c])` where `F` is `List.Sum`, `List.Average`, `List.Min`, `List.Max`, `List.Count`,
  `List.NonNullCount` or `List.Count(List.Distinct(…))` are read off the groups' cells by the
  workers. Any other function that may be carried to the workers (above) is called there on each
  group's table (`List.Sum([a]) / List.Sum([b])`, `Text.Combine([c], ", ")`,
  `List.Sum(Table.SelectRows(_, …)[a])`), unless the table has keys or a column of nested tables it
  may read. The others, and a group with a value these do not take (a text to add, an error value),
  are the evaluator's, called on the group's table in the evaluator's order.
- **Rows given up.** A row whose compiled form meets anything but a plain result (a value of the
  wrong type, an error value, a function that raises) is evaluated again by the row evaluator, in
  row order, which gives the error or the value. When half the rows of a run do, the rest takes
  the row evaluator alone.
- **A Parquet file** (since 2026-12-24) has its row groups decoded into columns on every core, a text of
  a dictionary held once; its size is limited by `max_load_bytes` at 9 bytes a cell and by the memory limit, no longer by
  100,000,000 cells.
- **Sources.** A SQLite or DuckDB table, a view or statement over one
  ([local-sql.md](local-sql.md#evaluation-and-limits)), the rows of `Table.FromRecords`, of a Parquet
  file and of a connector (256 or more) are written into columns as they are read (since 2026-12-23, G261
  and G248); a workbook gives rows of values, turned into columns by the first step (columns from the
  start took 1.2 times less, most of the time being the reading of its XML); the records of a JSON list whose
  names are the same share them.
- **Laziness.** A name not evaluated yet is not evaluated for the function: the first row goes to
  the row evaluator, which evaluates it if it reads it, and the function is compiled again. A
  name only some rows read is evaluated when one does. *First rows only* applies as before: a
  preview's filter runs on the first rows, not the file.
- **Several columns at once.** `TransformColumns` and `TransformColumnTypes` make one column
  after the other where the row evaluator goes row by row. An error that stops the step may then
  be another row's: the step is done again row by row to give the first one. Several functions
  of which one does not compile take the rows.
- **Privacy firewall.** A value the firewall follows (one that carries a protected source's
  data) is not taken into a compiled function: the row evaluator reads it and passes it on.
- **Limits.** On a server, a sort, a group, an append, an unpivot, an expand and the read of a Parquet file ask the memory
  limit for what they are about to hold, and are refused before they take it. The time budget and the cancel flag are checked between blocks, `max_steps` and
  `max_rows` as by the row evaluator, with the same messages.
- **Checked by** `crates/data/src/m/tests_columns.rs`: generated tables (every kind of cell, NaN,
  infinities, both zeros, error values, long and short decimals) and generated queries of these
  steps in seven cultures, evaluated both ways (`SourceOptions::by_rows`) and compared by value,
  kind of number, error text and steps counted; every operator on every pair of values; every type,
  list and aggregation on every kind of value; keys of every kind; files of every encoding and quoting.

### Tables read in pieces

Since 2026-12-29 (G1074, G725, G248) a query of large files is evaluated holding no more of its tables than its steps need: a refresh, and the previews that need every row
(`crates/data/src/m/eval/pieces.rs`; the tree of steps, `pieces/plan.rs`). The steps are the evaluator's own functions, called on a piece of
their table; the values, types, order and error are those of the whole evaluation. The fast paths (*Fast CSV loading*) come first when a query has their shape.

- **What is read in pieces.** `Csv.Document(File.Contents(…))`, by a delimiter or by fixed places, in UTF-8 or a code page of one byte a character, in regions of 16 MiB cut at a record, the next one read while the steps run; `Parquet.Document` by row groups of up to 1,048,576 rows, the columns
  no step reads left out; the files of a folder (`Folder.Files` or a list, then *Combine files*), several at a time on the threads, given in the table's order; the tables of `Table.Combine` in their order, files under 4 MB several at a time. At most 192 MiB of files are
  read ahead. Files of less than 32 MiB together are left to the evaluator, which holds them and is as fast, but for Parquet files of 4 MiB or more of which the steps read at most half the columns.
- **A file of a folder larger than `max_bytes`**, when *Combine files* or a function of the query reads it, is read the same way as such a file alone: the steps of the function are followed to the file, and each
  piece goes through the steps after in its place. The steps between the read and the expand may only remove, rename, reorder or choose columns. The names of its columns (`Table.ColumnNames` of the function called on it) are those of its first rows. What is not of that form is refused with the
  size of the file, as before.
- **Steps on a piece**: those that give each row what they give it alone (add, type, transform, rename, remove, choose, reorder, duplicate, replace, filter, split, merge columns, unpivot, expand…), `AddIndexColumn`, `Skip`, `FillDown` and `PromoteHeaders`, which carry a
  number, a row or the names from one piece to the next.
- **`Table.ColumnNames` of a step**, in the arguments of another, is read from its first rows; any other use of a step's name there has it evaluated whole.
- **Steps that hold less than their table.**
  - `Table.Group` by columns with sums, averages, counts, distinct counts, least and greatest values holds a total a group. With another aggregation (a median, a function) it holds the columns read, nothing else.
  - `Table.Distinct` holds the keys met, and the rows given leave as they come.
  - `Table.NestedJoin` and its expand, `Table.Join`: the right table is held, with the columns read of it, and the left one goes by. When the left files are at least four times smaller than the right ones, the left table is held
    instead and the right one goes by, keeping only the rows that match. Keys are hashed and compared by the functions of the whole merge, so what matches is the same.
  - `Table.Sort`, `Pivot`, `FillUp`, `LastN`, `RemoveLastN`, `ReverseRows`, `AddRankColumn` need the rows the steps below left: up to a share of the memory in memory, the others on the disk (next section).
  - A step two others read (a table merged with a group of itself) is evaluated once, for the first of them, and kept for the second, the same way.
- **A connector's table** (G855): the source takes the steps it can, as for the whole evaluation, and its rows go through the others as it sends them, 262,144 at a time. The source is asked the same questions as before. Two readers of one of its tables, and a
  function of a row that reads another, stay the evaluator's.
- **What is said of a value** (`meta`, a parameter's `IsParameterQuery`) no longer sends a query back to the evaluator, unless it names a function that reads it (`Value.…`).
- **Left to the evaluator.** A function that draws at random, a query whose files the privacy firewall might refuse together (next line), a step whose result holds tables, lists or records and
  that has to be set aside.
- **Files of several places, with the privacy firewall on.** What each step reads is noted for it, as the evaluator does, though the steps are read in another order. Files without a level, on two drives, are read in pieces when no step that
  opens one itself is given the rows of the other (each is a query's step of its own, then merged or appended); files with a level, when all their levels let the data go both ways. Otherwise nothing is given on, and the evaluator reads the query and says what it refuses.
- **Connectors' tables, with the privacy firewall on** (2027-01-02; the evaluator had them before). What the query of a table carries was settled by the step that made it. Before any table is asked for its rows, each is noted as read by its step; when the data of one could
  be refused to another, in whatever order they are asked, nothing is asked and the evaluator has the query, its refusal with it.
- **Errors.** The evaluator makes a whole step before the next, so its error is the innermost step's, whatever the row. The steps are numbered in that order; after an error the rows still go through the steps before
  it, whose error comes first. An error met while reading one of several files says which: `… (file: sales-07.csv)`, in the evaluator's own reading too (the expand of a column beside `Source.Name`, or beside a folder's `Name` and `Content`); `try` in M sees the message without it.
- **Caps.** `max_rows` counts the rows given, not those read; `max_bytes` a file held whole, not one read in regions.
- **Stopped** (a cancellation, a time limit, since 2026-12-30): looked at before each step on a piece, each region, each MiB read and each piece handed over. The thread that reads the next region has ended, and its file is closed,
  before the query answers, also when the first rows are enough; so have those that read the files of a folder.
- **Checked by** `crates/data/src/m/tests_columns/pieces.rs`: drawn files (CSV in UTF-8 with its mark or without, Windows-1252 and UTF-16, of several quoting and line ends, some cut within a record, Parquet, folders, some with values that do not convert), drawn steps over them, the
  result, its types and its error compared with the row by row evaluation.

### Rows set aside on the disk

Since 2026-12-31 (G50). A step that needs every row of its table holds up to `Limits::held_bytes` of it: a sixteenth of the process' memory limit, or a sixth of what it has over 3 GiB, between 16 MiB and 3 GiB (twice that for the totals of groups and the keys met). Past it the rows go to a temporary file in `BICRAFT_SPILL_DIR` (else the system's temporary
folder), without a name on Unix, deleted when it closes on Windows, each 64 KiB with a checksum (`crates/env/src/aside.rs`). A disk that takes no more leaves the rows in memory. Code: `crates/data/src/m/eval/pieces/{shelf,large}.rs`, `m/cols/bytes.rs`.

- **What is written**: blocks of columns as their cells are held: the kind of each cell, the 64 bits of each less the smallest and in as few bytes as the largest needs, the texts one after the other, or their buffer when they repeat. The cells read back are the
  same, the kind of number included. A value no cell holds (an error, a list) stays in memory beside its block.
- **A sort, a rank**: the rows held are sorted and written, again and again; the runs are then merged a few blocks at a time by the sort's own function, equal rows in the order of their runs. Runs in order one after the other, or in the reverse order, are read so.
- **By key** (a pivot, a group by any function, a merge): the rows are dealt among 64 files by the hash of their key, each with its number; a file is worked on alone by the evaluator's function, and the results are put in the order of the rows they begin at. Groups
  by sums, counts and the like, and a removal of duplicates, keep the keys met first and deal the rows of the others: these all begin after them. A merge deals its left table once its right one is more than may be held.
- **From the end** (`FillUp`, `ReverseRows`, `LastN` and `RemoveLastN` by a condition): the blocks are read from the last one back. The last rows by a number are all that is held.
- **`GroupKind.Local`** holds the rows of the last run alone.
- **A column without a type** is typed by all its values: past the same share of the memory the pieces that follow wait on the disk and are coded again on their way to the load.
- **An error** of one share may not be the first of the whole table: where nothing limits the memory the evaluator then evaluates the query; under a limit that error is the query's.
- **Not bounded so**: `Table.Distinct` by a function or whatever the case, `Table.Sort` by a comparer, groups by a comparer, the distinct values counted within few groups, a merge whose tables are kept in their column without being expanded, one key that most rows have.
- **Checked by** `steps_that_set_rows_aside_are_the_evaluators` (each of these steps, every kind of merge, all but a few rows on the disk), `files_read_in_pieces_give_the_evaluators_table` (three queries of five drawn with few bytes held), `cells_read_back_are_those_written`,
  `steps_the_source_does_not_take_are_streamed`.
- **How far it is**: `SourceOptions::rows_read` is told the rows read of the query's sources, at most four times a second; a refresh passes them on ([docs/dev/mcp.md](../dev/mcp.md#cancelling-ping-and-progress), the status bar, a terminal every 3 s, the browser).

### From the columns to the file

Since 2026-12-22 (G248), a refresh hands the encoder the columns of M's result as coded columns
(the distinct values in the order they first appear, and a code a row), without a value per cell:

- **Coding** (`crates/data/src/m/coded.rs`). The type of a column that declares none, the
  conversion to its type and its distinct values are worked out by blocks on the scan pool, then
  the blocks are put together in row order (`CodedColumn::append_block`), so the values, their
  order and the codes are those of a row by row pass. A column holding a value that does not load
  into its type (an error value, a list, a text among numbers) takes that pass. Texts are made
  canonical once, on the distinct ones (G236).
- **Numbers and dates of a CSV, Parquet, JSON or Excel file, or of M's result**
  (`CodedColumn::extend_numbers`, `crates/vertipaq/src/coded.rs`, since 2026-12-23) come as one machine number per row. They are looked up 64
  rows at a time in a table that holds each number beside its code; the index of the values of every kind
  is completed when a value is next looked up there. The values, their order and the codes are those
  of a row by row pass ([benchmarks-log.md](../history/benchmarks-log.md#a-csv-file-into-a-pbix-2026-12-23)). Since 2026-12-24 a number
  greater than every one before it, as keys and moments are, is a new one without a lookup, and one table
  finds the values of every kind instead of a map and chains (`Index`).
- **Encoding** (`crates/pbix/src/structural.rs`). A table of 4,096 rows or more has its columns
  encoded several at once, as many as take about 512 MiB, those of the most distinct values first and
  the next one as soon as one ends (`encode_ahead`); the files are written in the same order as
  before. The segments of a column are encoded, then read back and compared with the ids of its
  values, each as a task of the scan pool (`encode_coded_on`, `rows_read_back`); the distinct values are
  compared once, by their ids (`read_back`). No column keeps an id per row (since 2026-12-23, G262).
- **Sorting** (`crates/vertipaq/src/system/attribute.rs`, `Collation::sort_bytes`). The members of a
  hierarchy are sorted on keys made once per text instead of at each comparison, and numbers of one
  kind on their bits (`number_order`, since 2026-12-23), unless their ids already give the order, as a
  value-encoded column's do. Since 2026-12-24 many distinct values are sorted as pairs of a word and a place, on
  several threads (`crates/vertipaq/src/system/sorting.rs`): the word of a text holds the next bits of its key
  that differ between the texts sorted, and keys are read again only where their words are equal.
- **Ids of distinct values** follow the codes when no two values are stored as one (since 2026-12-24); the
  dictionary borrows the column's texts, and the ids of a value-encoded column whose values are far apart are
  held sorted instead of hashed twice.
- **Reading the file back.** Only the blocks that hold the backup's directory and `metadata.sqlitedb` are
  decompressed (`read_data_model_ranged`, `crates/pbix/src/large.rs`): the whole part was decompressed and
  compared with the backup before it went into the file, whose CRC-32 is checked.

The files are the same byte for byte (checked on four refreshes of 40,000 to 1,000,000 rows, and on an
import of 10,000,000 rows for the changes of 2026-12-23, and on twelve files of 0.6 to 10 million rows for
those of 2026-12-24).

### One preview, one request

A preview evaluates its query again when the rows do not load as they are, and to find the step an error starts at.
What the first evaluation asked of a connector serves the others (`crates/data/src/replay.rs`, G1239, 2026-12-31):

- a **refusal** is kept for the length of the command, so an address that answers 500 is asked once;
- the **rows** of a statement are kept while they are few (64 MiB for the command), and given again to the same statement. Past that, the
  statement is sent again;
- nothing is kept from one command to the next.

A refresh is not concerned: it evaluates each query once.

### Step tables kept between previews

An error's detail may hold the table a key was looked for in (since 2026-12-31): it is kept once for all the errors of a step.

Since 2026-12-21 (G221, `crates/data/src/m/eval/reuse.rs`), `query.preview` and `query.profile`
keep, for the next previews of the session, the table of each step their evaluation held
whole, so a preview after an edit of step k starts from step k−1's table instead of the source
(an edit below a group by no longer reads the file and groups it again):

- **What is kept.** Once an evaluation succeeds, each step of the query's `let` (the steps of
  `query.steps`) whose value was evaluated in full, or read for its first rows when those were
  all its rows (*First rows only*: a group by's few rows, a sort of fewer rows than asked). Only
  plain tables are kept: not a lazy, connector or cube table, nor a table holding nested tables,
  records, lists, functions or binary values, nor columns whose type has facets or fields. A
  step read for its first rows only, or streamed (*First rows only*, a sort over a CSV file), is
  not kept: nothing holds its whole table. Nothing is kept of an evaluation that read something
  without a stamp (a connector, the clock, `List.Random`), that failed, or that was cancelled.
- **Key.** A table is found again under a key of everything its value depends on: the step's
  expression and those of every step it reads, directly or not; the other queries' M (the
  editor's drafts included); the culture, the folders file functions may read, the connectors
  allowed, the privacy settings and the limits. A step that reads a name of the preview's
  wrapper is never kept.
- **By structure** (since 2026-12-22, `crates/data/src/m/eval/step_keys.rs`). In a step's
  expression, each reference to another step counts as that step's own key, not its name, and the
  step's own name does not count: a step renamed with its readers, or moved without a change to
  what any step reads, keeps its table and those of the steps below it. A name that is no step's
  (another query, a library function) and the names bound inside the expression (inner `let`
  variables, record fields, parameters) count as written.
- **Where the names stay in the key.** The key is made of the names and the M of the step and of
  every step it reads when the step names itself, names a step with `@`, uses a name it also
  binds inside that is a step's, or is on a cycle of steps; and when it, a step it reads or any
  other query may see more than values: `#shared`, `#sections`, `Expression.Evaluate`,
  `Value.Metadata`, `Value.Expression`, `RowExpression.From`, `ItemExpression.From`. Those last
  keys also say which queries the whole query names, since `#shared` gives the others as null
  (*The shared environment*).
- **Sources.** With each table go the stamps (size and modification time; a folder's entries) of
  the local files and folders its evaluation read (`crate::stamp`). Before a kept table is used,
  every stamp is taken again: a file changed on disk drops the table, and the step is evaluated
  from its sources. Home › Refresh preview (`query.preview {refresh: true}`) drops every table
  kept.
- **Privacy firewall.** A kept table carries the protected sources whose data the firewall
  followed into it: the step that reads it inherits them, so a request carrying that data is
  refused as when the step is evaluated (`tests_reuse.rs`).
- **Memory.** The session keeps at most 128 MiB of tables, the least recently used dropped first. A
  column that several steps share counts once, and its texts are kept once each where they repeat.
  One table takes at most a quarter of that, but for the large tables above a small one (the
  steps over a large file before a group by; since 2026-12-23, G244): they are kept from the last
  one up, while they and the small tables of the query take at most three quarters of it.
- **Report.** The answer of `query.preview` lists the steps read from kept tables
  (`kept_steps`) and those evaluated (`evaluated_steps`).

**Cancellation.** An evaluation given a cancel flag (`SourceOptions::cancel`) checks it where it
checks its time budget and stops with "the M evaluation was cancelled"; `query.preview` then
answers "cancelled by the client", with no rows, and keeps nothing. Each `query.preview` has its
own flag: the Power Query editor raises it when another step is shown while that preview is read,
in the desktop app on a local file and, since 2026-12-22, on a BIcraft server and in the browser
(docs/dev/interface.md).

A command that is cancelled, or whose time on a server is over, waits for no source either (`bicraft_env::deadline`):
a read of a socket looks every 100 ms, a connection being made and a name being looked up are left to a thread of
their own. A server that would go on with the query is told, within a second (G1103):

| Source | What it is told |
|---|---|
| PostgreSQL, Amazon Redshift, Vertica | `CancelRequest` with the key given at sign-in, on a connection of its own, encrypted when the query's is ([PostgreSQL, "Canceling Requests in Progress"](https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-CANCELING-REQUESTS)) |
| MySQL, MariaDB | `KILL CONNECTION <connection>` on another connection (`KILL QUERY` passes over a statement not begun yet) ([MySQL, `KILL`](https://dev.mysql.com/doc/refman/8.4/en/kill.html)) |
| SQL Server, Azure SQL, Fabric | an attention packet on the same connection ([MS-TDS] 2.2.1.7) |
| Databricks | `POST …/cancel` of the statement; one cancelled before the API gave its id, as soon as the id comes, by a thread left to wait for it |
| Snowflake | `POST …/cancel` of the statement; one cancelled before the API gave its handle, as Databricks' |
| BigQuery, Amazon Athena | `jobs.cancel`, `StopQueryExecution` |
| Starburst (Trino) | `DELETE` of the next page |
| ClickHouse | `KILL QUERY` by the statement's own `query_id`, a few times while the server does not know it yet ([ClickHouse, *KILL Statements*](https://clickhouse.com/docs/sql-reference/statements/kill)); seen on 26.12.13, which went on with a statement whose client had hung up |
| Exasol | `abortQuery` on the same connection ([Exasol, WebSocket API](https://github.com/exasol/websocket-api/blob/master/docs/commands/abortQueryV1.md)) |
| Azure Data Explorer, Fabric KQL databases | `.cancel query` by the request's own id ([Microsoft Learn, *.cancel query command*](https://learn.microsoft.com/en-us/kusto/management/cancel-query-command)) |
| Spark, Impala, Hive over HTTP | `CancelOperation` |
| the others | the connection closes |

### External sources

Connectors that reach a database or analytical server (`Sql.Database`, `Oracle.Database`,
`Odbc.Query`, `AnalysisServices.Database`, `Snowflake.Databases`, …), a web service or online
store (`Web.Contents`, `OData.Feed`, `SharePoint.Files`, `AzureStorage.Blobs`,
`PowerPlatform.Dataflows`, …) or a script runtime (`Python.Execute`,
`R.Execute`) are never run, unless the caller registered a connector for them (*Connectors*;
scripts: [scripts.md](scripts.md), whose message names the family to allow). Naming one is
`Error::ExternalSource` ("external source, not evaluated: `Sql.Database` reads a database or
analytical server; …"); `try` cannot catch it.
The query text is never changed: a PBIP, PBIT or `.bim` save keeps it as written, the viewer
shows the table as unavailable with that reason, and a PBIX save that needs its rows is refused
with it (give the table data with `table.set_data`, or refresh it in Desktop).

**`Csv.Document(source, [Delimiter, Columns, Encoding, QuoteStyle, ExtraValues])`.** The older
positional form `(source, columns, delimiter, extraValues, encoding)` is also accepted.

- **Source.** Binary or text. The encoding is a code page: 65001 (the default), 1200, 1201, 1252,
  28591, 20127 or one of `crates/data/src/codepage.rs`. A byte-order mark wins.
- **Quoting.** Fields may be quoted (`""` is a quote).
  - `QuoteStyle.Csv`: a quoted field may span lines.
  - `QuoteStyle.None`: a line break always ends the record, so the rest of a multi-line field
    starts a new row (Desktop does the same).
- **Width.** `Columns` gives the width. Without it, the **first** record does.
  - Extra fields are dropped.
  - Missing fields are `""` (empty text, not `null`), as Desktop 2.158.1304.0 gave.
- **Values.** Every value is text, in columns `Column1…N`.
- **Other forms** (a list of delimiters, white space, positions, `ExtraValues.List`, `CsvStyle`):
  [below](#forms-of-csvdocument-comparers-and-offsets-2026-12-23).

**`Json.Document(source)`.** Objects become records (key order kept), arrays lists and numbers
numbers. Nesting and the number of values are capped.

**`Excel.Workbook(source, useHeaders)`** reads `.xlsx` and `.xlsm`, and since 2026-12-24 `.xlsb`, `.xls` and
`.ods` (G583, [workbooks.md](workbooks.md)). A workbook protected
by a password and a text, XML or web page named as a workbook are refused, each by its name and with what to do
(save it as `.xlsx`, without the password; open it as text/CSV). A protected *sheet* reads as any other.
`useHeaders` may be an options record
([Excel.Workbook](https://learn.microsoft.com/en-us/powerquery-m/excel-workbook)): `UseHeaders`, `DelayTypes` and
`InferSheetDimensions`; the last changes nothing, see *Sheet data*.

- **Result.** A navigation table `[Name, Data, Item, Kind, Hidden]` with one row per sheet
  (`Kind = "Sheet"`) and one per Excel table (`Kind = "Table"`, headers promoted), then one per defined name that is
  one range of a sheet (`Kind = "DefinedName"`, since 2026-12-24, G582).
- **Tables.** A table without a header row (`headerRowCount="0"`, ECMA-376 Part 1, 18.5.1.2) keeps its first row
  and has its columns' own names. A total row is part of the table, as in the file's range.
- **Defined names** (ECMA-376 Part 1, 18.2.5). `Name` and `Item` are the name, after its sheet for a name of one sheet
  or of Excel's own (`Data!Print_Area`, `'My sheet'!_FilterDatabase`, the latter hidden; the Navigator leaves hidden
  names out). No row is promoted. Blank cells of the range are kept; a range of whole columns or rows, or of more
  than 1,048,576 cells, has the rows (or columns) the sheet uses. A constant, a formula, a range in several pieces or of
  another workbook is not listed.
- **Sheet data.**
  - The data runs from the first used row and column to the last, and includes empty rows inside
    that range. The sheet's `dimension` is not followed, so blank formatted rows under the data are not read, and
    a wrong `dimension` loses nothing; Power Query follows it unless `InferSheetDimensions` is true
    ([Excel connector](https://learn.microsoft.com/en-us/power-query/connectors/excel)).
  - Hidden rows, columns and filtered rows are read. A merged cell's value is in its first cell, the others are blank.
    A formula the file holds no result for (openpyxl writes none) is blank. Phonetic texts are left out.
    `_x000D_` or `_x0041_` in the text of an `.xlsx` cell is the character of that UTF-16 code, `_x005F_` an underscore (`ST_Xstring`,
    ECMA-376 Part 1, §22.9.2.19), as Excel and LibreOffice read them (2026-12-26); what Power Query gives was not observed.
  - Values: shared and inline strings, numbers, booleans, cached formula results, error cells
    (stored errors).
- **Dates.**
  - Numbers whose cell format is a date or time format become `datetime`. Built-in ids 14–22,
    27–36, 45–47 and 50–58 count, as do custom formats with date or time tokens, elapsed hours, minutes or
    seconds (`[h]`) included; a character in quotes or after `\`, `_` or `*` is no token (`0\ \d` is a number).
  - In the 1900 date system, serials 1–60 are shifted one day, as Desktop does, so serial 60 reads as
    1900-03-01. Since 2026-12-24, a time of day or a duration under a day is shifted with them, on 1899-12-31 (before,
    on 1899-12-30, a day off from a duration of a day or more): users of Power BI report that date for the times of
    their workbooks in its public forum; not observed by us.
  - The 1904 date system is honoured.

### Privacy levels and the firewall

Status: implemented 2026-12-01 (G46); levels kept per user and sources without a level refused
2026-12-02. `bicraft_data::privacy` (the levels and the options,
`SourceOptions::privacy`), `crates/data/src/m/firewall.rs` (the evaluator's side),
`crates/engine/src/source_settings.rs` (`source.privacy`, `source.firewall`, `source.settings`).

**Sources.** Microsoft Learn, *Privacy levels in Power Query* (the four levels, which sources a
level's data may be folded into, the per-file option to ignore the levels) and *Behind the scenes
of the Data Privacy Firewall* (partitions, the two `Formula.Firewall` errors and how they name the
query and the step). Everything else below is BIcraft's own reading; nothing was compared with
Desktop.

**Levels.** A data source is a web URL (`Web.Contents`, `OData.Feed`, `SharePoint.*`: kind
`web`), a SQL Server server (`Sql.Database`, `Sql.Databases`: `sqlserver`), a PostgreSQL server
(`PostgreSQL.Database`: `postgresql`), a MySQL server (`MySQL.Database`: `mysql`) or a file or folder
path (`File.Contents`, `Folder.Files`, `Folder.Contents`: `file`); other connectors are sources
of their own kind named by their first text argument, which no command sets a level for yet. A
level set for a URL or a folder covers what is below it (whole path segments; the longest set
prefix wins); servers match by name, case-insensitively.

| Data of a source at… | may be sent to another source at… |
|---|---|
| no level | none, until the user sets one |
| None | any level |
| Public | any level |
| Organizational | Organizational or Private |
| Private | none |

Learn gives the last three rows. It does not say what None means for a source that receives
data: BIcraft treats it as public. Desktop asks for the level of a source that has none before
combining it; BIcraft stops instead, with a `Formula.Firewall` error that names the sources
without a level and says to set them (`source.privacy`, Home › Data source settings). A source
without a level is keyed by its place: a URL's scheme and host, a path's drive, share
(`//server/share`) or root, a server's name; requests to one place count as one source, and a
level set for that key covers them all. The same source (the same key) always may.

**Where they are kept.** Desktop shows the levels in *Data source settings*, per user. In BIcraft
they are the user's too: the session keeps them in memory (`source.privacy`, not journaled), never
in the file, and the desktop app keeps them in its settings file in the user's settings folder
(`desktop.json`, `privacy`) and sets them again in each local session. A level written in a file
is never read. The per-file option *ignore the privacy levels* is the model's
`dataAccessOptions.fastCombine` (TMSL/TMDL `dataAccessOptions`), true when ignored, written by
`source.firewall` (a model edit, undone with `edit.undo` and journaled). Found in an opened file,
it applies only once the user confirms it in the session (`source.firewall
{ignore_privacy_levels: true}`, File › Options and settings › Privacy); until then
`source.settings` reports `file_ignores_privacy_levels` with a note and the levels are enforced.
Opening a file or starting a new model forgets the confirmation. The firewall runs for every M
evaluation of the model (`table.import`, `source.load`, `query.preview`, `model.refresh`, the PBIX
save that materializes data, DirectQuery reads) unless the levels are ignored. The Navigator's
own listing of one source runs without it.

**Partitions.** Each step the evaluator evaluates (a `let` binding, a record field, a shared
query) is a partition. It records the organizational, private and unset sources it read itself and
those whose data reached it from the steps and queries it referenced (also when their values are
reused from the cache), and hands both on to its referrer. A connector value (a navigation table,
a remote table still to fetch) remembers what its requests may carry: what the step that called
the connector held, and what each step that looked up a child or folded a transform into its
query held then. A left join folded into one query (two tables of one connector call, so of one
source) carries what both tables' own queries would; a nested join left unexpanded sends the two
tables' queries as the row path does, each checked with what it carries itself.

**Requests.** Before a request is sent (`File.Contents`, a folder listing, `Web.Contents`, a
navigation listing or key lookup, a remote table's query, the question about its columns that folding a
step asks), every followed source (protected, or
without a level) whose data it may carry must be allowed to send to the request's source;
otherwise nothing is sent and the evaluation stops (`try` cannot catch it) with
`Error::Evaluation { reason: "Formula.Firewall" }`. When the source has no level, the message is
BIcraft's own: *Query 'Q' (step 'S') combines data sources, and information about data privacy is
required: web https://host has no privacy level. Set the privacy level of each source
(source.privacy, or Home › Data source settings), then try again.* (both sources named when
neither has a level). Otherwise it is one of the two messages Learn shows, with the query and the
step:

- *Query 'Q' (step 'S') is accessing data sources that have privacy levels which cannot be used
  together. Please rebuild this data combination.* when the step read the other source itself;
- *Query 'Q' (step 'S') references other queries or steps, so it may not directly access a data
  source. Please rebuild this data combination.* when that data came from a referenced step or
  query.

The query is the table's (or the shared query's) name, the step the binding being evaluated; a
remote table read at the end of a query is named after the last of its own steps. So:

- a query that only combines what other queries read (`Table.Combine({PrivateQuery,
  PublicQuery})`, a merge) is allowed: the remote tables' queries carry nothing from the other;
- a private value used in a URL, a lookup key or a folded filter of another source is refused, at
  the request, before anything is sent;
- in one step, reading a private source and then any other source is refused even when no value
  passes (BIcraft does not follow single values, only steps), as Learn's partition rule refuses
  it; split the step or reference another query;
- in one step, reading a public source and an organizational or private one is refused whichever
  comes first (2026-12-23; before, only when the public one came last): Learn's *Behind the
  scenes* page lets one partition read two sources only when both are public or both
  organizational. What another query read from a public source goes anywhere;
- the steps of one query that reference no other query are one partition, as that page groups them
  (2026-12-31): a public and an organizational source read by two steps of one query are refused as in one step,
  *cannot be used together*, whether data goes from one to the other or not. A step that references a query
  which reads a source is a partition apart, and so is each other query: read each source in a query of its own, then
  combine them in a third. Sources without a level, or at the level None, are still judged by where their data goes alone: the query
  loads as before when nothing goes from one to the other;
- the document `OData.Feed` reads when it is called is a request like the others: it is checked
  before it is sent (2026-12-23; it was sent first, with whatever the URL held).

Metadata reads of a table already named (its columns) are not checked again: they carry nothing
new. Lazy contents a source listed (a folder's files, a SharePoint file) are read without a
check, as part of the listing. One evaluation follows at most 61 protected or unset sources
(more is a limit error).

### Static checks without evaluation (`m::analyze`, M9.7)

`bicraft_data::m::analyze` / `analyze_all` parse an expression with the same lexer and parser
and evaluate nothing, so connectors (Databricks, SQL, …) are fine. They return:

- the first **syntax error** with its 1-based line and column;
- the **free names**: identifiers the expression uses but does not define, with position and
  byte span (for rewrites). Scoping per the M specification: `let` variables are visible in all
  variable expressions and the body (mutually recursive), record fields in all field
  expressions, function parameters in the body, `each` defines `_`, a `catch` parameter only in
  its handler. A `[Field]` outside `each` uses an undefined `_`;
- the **steps** (variables of the outermost `let`) and, when the text tells it, the **result
  type** in Desktop's `PBI_ResultType` spelling: `Table` (a `#table`, a `Table.*` function that
  returns a table, a connector or file function, a navigation step `x{[...]}[Data]`), `Text`,
  `Number`, `Logical`, `Date`, `DateTime`, `Time`, `Duration`, `List`, `Record`, `Function`.
  `let … in Step` is followed to the step; `meta` is looked through (parameters).

`library_name` classifies a free name: `Evaluated` (in the evaluator's library), `Documented`
(the public M function reference, enumeration members such as `JoinKind.Inner`, `*.Type`,
`#date` and the other intrinsics), `Connector` (the external namespaces above), or `Unknown`.
`identifier` writes a name as M needs it (`Sales`, `#"My Query"`, `#"a""b"`).

The engine's `m.validate` turns this into diagnostics: `m-syntax` (error), `m-undefined-name`
(error: not a step, a query or parameter of the model, nor a library name) and
`m-unknown-function` (warning: a dotted name BIcraft does not know; the reference list is not
exhaustive). A quoted name (`#"Sales.Fact"`) is a query name, never a library function. The
walk uses an explicit stack and runs on a large-stack thread, like the evaluator, so deep or
long expressions are bounded by the parser's `max_depth` and `max_bytes` only.

### Formatting (`m::format`, M11.35)

`m::format(text, options, limits)` lays an M expression out; the engine's `m.format` command
and the Format buttons of the Power Query editor (Advanced editor, formula bar) call it. The
layout is ported from DashCraft's `crates/pbi-m/src/service/format.rs` at commit `0958fd82`
(MIT, see THIRD_PARTY_NOTICES.md), driven by a syntax tree of token ranges that mirrors
bicraft's own grammar (`crates/data/src/m/format.rs`):

- Only white space changes. Tokens, text literals, quoted identifiers and generalized names
  (`[Order   Date]`) are written as they were; comments stay after their token on its line or on
  their own lines before the next token; one blank line between steps or before a comment is
  kept. A BOM and CR LF line breaks outside literals become `\n`.
- `let` puts each step on its own line and the result after `in` on the next, indented, as
  Desktop writes queries. A group (a call's arguments, a record, a list, parentheses, a chain of
  operators of one precedence, an `if`, a `try`, a step's value) stays on one line when it fits
  in `max_width` (default 100), else one item per line with the closing bracket on its own line,
  operators at the start of the continuation lines, `then` / `else` branches indented.
- `indent` (default 4 spaces, at most 16) or tabs.
- The result is checked before it is returned: it must lex to the same tokens and comments,
  parse to the same tree and keep the same generalized names; otherwise the text is refused as
  `Unstable` rather than changed. Formatting is idempotent.
- Section documents are not formatted (bicraft's parser reads expressions only). The work runs
  on the evaluator's large-stack thread under the same `Limits` (`max_bytes`, `max_depth`); long
  operator chains and lists are flat in the tree, so their length does not nest.

### Everyday queries (G528, 2026-12-24)

155 queries people write to clean files and pages run in one test, `crates/webdata/tests/everyday_queries.rs`:
exports in the encodings and cultures of several countries, a crosstab with two header rows, merged cells,
columns split and merged, groups, joins on two columns, a folder of files whose columns differ, dates, the
previous row, duplicates, parameters and functions, errors in cells, lists, records, JSON, XML, and pages from a
server on the same machine. Their tables were worked out in plain Python from the rows the files are written from
(`oracles/everyday-queries/`), not by an engine; each is compared, with its column types and its count of
errors, with the evaluator row by row, the usual load and the packed load. Three answers were corrected:

| Query | Behaviour |
|---|---|
| An empty text converted to a number, logical, date, time or duration | Null, by a column's type change and by the `From` and `FromText` functions; it was an error, so one empty cell of a CSV file failed the sum of its column. Any other text that does not convert, a blank space too, stays an error. The page of `Value.FromText` reads an empty text as null; answers on Microsoft's forum say an empty cell shows null in a number column and nothing in a text column (<https://community.fabric.microsoft.com/t5/Desktop/Dealing-with-blanks-when-transforming-a-CSV-file/td-p/2270234>); Desktop writes the empty cells of *Enter data* as `""` before their type change |
| `Table.ExpandTableColumn` of a column some nested tables lack | Null in their rows; it was an error. Users expand files with different columns so (<https://community.fabric.microsoft.com/t5/Power-Query/Files-With-Different-Columns-Changing-to-Null-Transform-Function/td-p/2018592>) |
| `Table.ExpandListColumn` of a column of type `{date}` | The expanded column has the items' type; it had none |

`List.Count` in `Table.AggregateTableColumn` gives 1 for a row without a match and `List.NonNullCount` 0, as Desktop
does (<https://community.fabric.microsoft.com/t5/Power-Query/AggregateTableColumn-with-List-Count-returns-1-instead-of-0/td-p/724962>).
What only Desktop can settle is in [G528](../gaps-open.md#g528-everyday-power-query-queries-what-is-left-2026-12-24).

### Functions at their edges (G586, 2026-12-24)

1,914 calls of 540 library functions in one file, `crates/data/tests/m_edges/cases.txt`, each with its answer: null, empty lists,
tables without rows or columns, a missing field, a value of another type, a negative count, cultures, each
optional argument left out or null, comparers and functions of the query, an error inside a list, a record or a
cell, and the types of the columns made. The answers were written by hand from each function's reference page
(same URL scheme as above) and the M specification, and one test (`crates/data/src/m/tests_edges.rs`) compares
them as text, types included. None was compared with Desktop. Corrected:

| Area | Behaviour |
|---|---|
| Error messages | The value is in the error's `Detail`, no longer inside its message, for a text that does not convert (`We couldn't convert to Number.`, `We couldn't parse the input provided as a Date value.`); outside M, a load's error still names it. A value of a type that never converts is an `Expression.Error`: `We cannot convert a value of type List to type Number.`, `We cannot convert the value true to type Date.`; dates are shown as M writes them. `The 'count' argument is out of range.` (or `index`, `offset`, `start`), the argument its `Detail`. `The field 'a' already exists in the record.` for a column too. Users quote these messages: <https://community.fabric.microsoft.com/t5/Issues/Power-Query-error-message-is-wrong-on-List-Dates-for-negative/idi-p/3053514>, <https://community.fabric.microsoft.com/t5/Power-Query/Expression-error-the-field-xx-already-exist-in-the-record/td-p/3273283>, <https://community.fabric.microsoft.com/t5/Desktop/DataFormat-Error-We-couldn-t-parse-the-input-provided-as-a/m-p/5155976>, <https://community.fabric.microsoft.com/t5/Power-Query/We-cannot-convert-a-value-of-type-Record-to-type-Number/td-p/3042057> |
| Error details (2026-12-28) | `[Error][Detail]` holds what the error is about: the name of a missing column (*Dealing with errors*, <https://learn.microsoft.com/en-us/power-query/dealing-with-errors>); the record a field is missing from; the list or table that has not enough items, or too many; `[Key, Table]` for a key that matches no row, or several; `[Operator, Left, Right]` for an operator; `[Value, Type]` for a conversion; `[Value, Key]` for a field read in a value without fields. All but the first follow the details that error messages quoted in public forums show; Power BI Desktop 2.161.851.0 gave the same for the seven kinds asked (2026-12-29, [G1042](../gaps-open.md#g1042-what-only-power-bi-desktop-a-workspace-or-a-real-source-can-say-outside-measures-2026-12-28)). `-` on one value gives `[Operator, Value]`, `+` by the same rule; a value that is no logical beside `and` or `or` is an error of conversion, `We cannot convert the value 1 to type Logical.`, with `[Value, Type]`, `or` by the same rule. `not` on one value has none (not asked) |
| Null | Gives null in `Text.At`, `Text.Insert`, `Text.RemoveRange`, `Text.ReplaceRange`, `Character.FromNumber`, `Character.ToNumber`, `Binary.Length` and `Binary.ToText`, whose pages take and return a nullable value; it was an error |
| Numbers of dates before 1899-12-30 | The days count down and the hours up, as `Date.From`'s page says: -1.25 is 06:00 on 29 December 1899, both ways (left by G330) |
| Limits | `#datetime` and `#datetimezone` refuse the hour 24, and an offset past 14 hours in all; `Currency.From` and `Single.From` a number past their type's range |
| Names given twice | An error in `Record.FromList`, `Record.FromTable` and `Record.RenameFields`; two fields, or two columns, may exchange their names in one `Record.RenameFields` or `Table.RenameColumns`, which gave the old names back. An empty list of renames or transforms of a record changes nothing; it was an error |
| Errors inside | An item that is an error stays one in `List.Transform`, without the others, and a field in `Record.TransformFields`; so does an item `List.TransformMany` fails to make |
| Lists | `List.Sum` of a number and a text is the error of adding them; of a number and a duration too, which were added. `List.Single({})` says there were not enough elements |
| Tables | `Table.InsertRows` refuses a row without one of the columns, `Table.ReplaceErrorValues` two replacements for a column, `Table.FromRecords` `MissingField.Ignore`; a time column changes to `datetime`; `Table.Schema` names `DateTime.Type` and `DateTimeZone.Type` (it wrote `Datetime.Type`) |
| Others | `Record.AddField` with `delayed` true calls the function for the field's value (the page names the parameter only: our reading); `Text.Trim` and its two sisters refuse a text of several characters (<https://community.fabric.microsoft.com/t5/Power-Query/Error-with-Text-Trim/m-p/3084881>); `Text.Format` an index past the list |

What the pages leave open is in [G586](../history/gaps-done.md#g586-power-query-functions-at-their-edges-what-is-left-2026-12-24-closed-2027-01-01).

### Result mapping

The result must be a table. Its column types map to model types:

| M column type | Column type |
|---|---|
| `text` | String |
| `number`, `Double.Type`, `Single.Type`, `Decimal.Type`, `Percentage.Type` | Double |
| `Int64.Type`, `Int32.Type`, `Int16.Type`, `Int8.Type`, `Byte.Type` | Int64 |
| `Currency.Type` | Decimal |
| `date`, `datetime`, `time` | DateTime (`time` on 1899-12-30) |
| `datetimezone` | DateTime: the local clock time, offset dropped (as Desktop loads it) |
| `logical` | Boolean |
| `duration` | Double (days) |
| `any` (untyped) | inferred from the values: one kind gives that kind, only numbers give Double, any other mix gives String |
| `list`, `record`, `table`, `function`, `type` | `UnsupportedSource` |

Typed columns convert strictly: numeric widening only. A value of the wrong kind is
`Error::Value`. `conform` then maps the data onto the model's declared columns.

### Desktop agreement

The test projects were PBIPs whose tables are M queries over our own synthetic data, including
CSV, JSON and `.xlsx` files we generated. Each was compared with Power BI Desktop 2.158.1304.0:

1. Open the PBIP.
2. Refresh each table through the local Analysis Services instance (TMSL `refresh`).
3. Run `EVALUATE 'table'`.
4. Compare the rows, as a multiset, with `load_partition_opts`.

The queries and expected rows are kept as golden tests in `crates/data/src/m/tests_desktop.rs`.

| Round | Model | Tables | Result |
|---|---|---|---|
| 1 | en-US, `returnErrorValuesAsNull` | 22 | 22 identical (the 6 decimal cells since round 3). |
| 2 | fr-FR, `returnErrorValuesAsNull` off | 14 | 14 identical. |
| 3 | en-US: decimal and double numbers | 2 | 52 probes and a typed load table (double, whole-number and currency columns) identical; about 480 further probes agree except for error-message wording and `$2.675`. |
| 4 | en-US: folders and files (2026-10-14) | 6 | `Folder.Files` (names, extensions, folder paths, every `Attributes` field, sizes, flags, order), the "Combine files" shape over it, `Folder.Contents` (nested folders), `Json.Document`, a forward-slash path: identical once the extension case, the `Kind` names, the four last attributes and the path separator were fixed; file dates differ by the time zone (see *Files*). `Folder.Files` and `Folder.Contents` are golden-tested in `crates/data/src/m/tests_safety.rs` (`folder_sources_match_desktop`). |

Round 1 tables:

- Enter data with `TransformColumnTypes`
- a 13-step transform chain
- `Group`
- `NestedJoin` left, inner and anti
- `Distinct`, `Combine`, `ReplaceValue`
- a `List.Dates` calendar
- rounding and number formats
- text sort
- 15 `Text.*` functions
- 38 to-text conversions
- duration, datetimezone and time columns
- three CSV reads
- JSON
- two Excel reads
- fill, split and unpivot with a parameter
- fr-FR conversions
- 54 expressions

Round 2 tables:

- fr-FR defaults and formats
- error cells
- `Pivot`, `ExpandListColumn`, `TransformColumns`, `Text.Format`
- case-insensitive `Distinct`, local `Group`, flat `Join`
- `ReplaceErrorValues` and `RemoveRowsWithErrors`
- cp1252 CSV and CSV extra values
- an Excel table
- `PromoteHeaders`
- 62 expressions

**Analysis Services storage, not M.** M results keep every string as computed. What the engine
then stores differs (see *Stored text* below); the comparisons above account for it, and the
engine applies it after loading (`TextStorage`).

### The editor's M in Desktop's editor (G67, 2026-12-18)

Sources: Power BI Desktop 2.161.851.0 (Store, French UI) opened a PBIP and a PBIX that BIcraft's
own commands wrote from a synthetic model, `PqCheck` (2026-12-18): two source tables, a
parameter, a query not loaded, a function, and 19 queries whose steps `query.apply_step` wrote
(group by, split, merge and expand, pivot, conditional column, unpivot, merge columns, index,
text and date column operations, filters, replace values, custom column, keep and remove rows,
append, rounding), in two groups and a subgroup. What the editor listed was read as its page's
text; the corpus is `crates/engine/tests/desktop/pq_g67.json`.

- **Opened.** Both files opened without an error; a full refresh of the project ran every query
  without one, and each table's rows and columns equal BIcraft's preview of its query (in the
  project after the refresh and in the PBIX's stored rows). The editor showed no step error.
- **The queries list.** The groups in their `PBI_QueryGroupOrder`, each followed by its
  subgroups then its queries in `PBI_QueryOrder`'s order, the queries in no group last; the
  count shown beside a group is its direct children, subgroups included.
- **The step settings gear.** Desktop offered the gear on these steps BIcraft wrote, where
  `query.steps` gave no `settings`: Pivot column (`Table.Pivot`, its values column and
  aggregation) and Append (`Table.Combine` of the step and one other query); Choose columns
  (`Table.SelectColumns`), a filter that keeps a list of values, the date column operations
  added as a new column (Year, Month name), Is even added as a column and Custom column. BIcraft
  reads all of them back (`crates/data/src/m/transform_parse.rs`; the last five since
  2026-12-19). Desktop's step kinds list Year and Is even added as a column as plain Add column
  steps and Month name as a date-name step; BIcraft reopens the operation's own form (the new
  column's name) for the three. BIcraft offers settings on a few steps Desktop opens no gear for (Sort, Change
  type, Remove columns, Duplicate column, Unpivot, text and date operations in place): not an
  interoperability matter.
- **Not observed.** Copy and Paste of a query (the clipboard was not reachable in the session).
- **Step names (2026-12-19).** Desktop's French editor named the steps of 99 actions done on a
  synthetic query (corpus `crates/engine/tests/desktop/pq_step_names_fr.json`); BIcraft's French
  step names follow them for the 94 it writes. The names, and the steps not observed:
  [locales.md](locales.md#power-query-step-names).

## Connectors (`bicraft_data::connect`, `crates/databricks`)

Status: implemented 2026-10-23 (G21). Six families: **Databricks**, **SQL Server**
(2026-11-18, M11 lot 11: `crates/sqlserver`, described in [tds.md](tds.md)), and **Web**
(`Web.Contents`) and **OData** (`OData.Feed`) (2026-11-19, lot 11: `crates/webdata`, described in
[odata.md](odata.md)), and **SharePoint** (`SharePoint.Files`, `SharePoint.Contents`,
`SharePoint.Tables`, 2026-11-20: `crates/webdata`, described in [sharepoint.md](sharepoint.md),
with the web credentials and privacy levels), and **Snowflake** (`Snowflake.Databases`,
2026-11-30: `crates/snowflake`, *Snowflake* below), and **PostgreSQL** (`PostgreSQL.Database`,
2026-12-02: `crates/postgres`, *PostgreSQL* below), and **MySQL** (`MySQL.Database`, 2026-12-02:
`crates/mysql`, [mysql.md](mysql.md)), and **MariaDB** (`MariaDB.Contents`, 2026-12-13: the MySQL
client, [mysql.md](mysql.md) *MariaDB*), and **Vertica** (`Vertica.Database`,
2026-12-13: the PostgreSQL client's Vertica mode, [vertica.md](vertica.md)), and **Data Virtuality LDW** (`DataVirtuality.Database`,
2026-12-17: the PostgreSQL client's Data Virtuality mode, [data-virtuality.md](data-virtuality.md)), and **ClickHouse** (`ClickHouse.Database`,
2026-12-13: `crates/clickhouse`, [clickhouse.md](clickhouse.md)), and **Google BigQuery**
(`GoogleBigQuery.Database`, 2026-12-14: `crates/bigquery`, [bigquery.md](bigquery.md)), and **Salesforce Objects** and
**Salesforce Reports** (`Salesforce.Data`, `Salesforce.Reports`, 2026-12-15: `crates/salesforce`, Salesforce's REST
API, [salesforce.md](salesforce.md)), and **Starburst** (`StarburstPresto.Contents`, and `StarburstAad.Contents` since 2026-12-15,
2026-12-14: `crates/trino`, Trino's client protocol, [trino.md](trino.md)), and **Azure Data Explorer**
(`AzureDataExplorer.Contents`, `AzureDataExplorer.Databases`, `Kusto.*`, 2026-12-14: `crates/kusto`,
[kusto.md](kusto.md)), and **SQL Server Analysis Services** (`AnalysisServices.Database` with
`Query`, `AnalysisServices.Databases`, 2026-12-15: `crates/xmla`, [xmla.md](xmla.md)), and **Azure
Blob Storage** and **Azure Data Lake Storage Gen2**
(`AzureStorage.Blobs`, `AzureStorage.DataLake` and their `…Contents`, 2026-12-14: `crates/azstorage`,
[azure-storage.md](azure-storage.md)), and **Azure Cosmos DB** (`DocumentDB.Contents` and the v2 connector's `CosmosDB.Contents`, 2026-12-15: `crates/cosmosdb`,
[cosmosdb.md](cosmosdb.md)), and **Azure Resource Graph** (`AzureResourceGraph.Query`, 2026-12-15:
`crates/resourcegraph`, [resource-graph.md](resource-graph.md)), and **Azure Cost Management** (`AzureCostManagement.Tables`, 2026-12-17: `crates/resourcegraph`, [cost-management.md](cost-management.md)), and **Active Directory**
(`ActiveDirectory.Domains`, 2026-12-15: `crates/ldap`, LDAP v3, [active-directory.md](active-directory.md)), and **Amazon S3** (`AmazonS3.Storage`, 2026-12-15: `crates/amazons3`,
[amazon-s3.md](amazon-s3.md)), and **Amazon Athena** (`AmazonAthena.Databases`, 2026-12-16: `crates/athena`,
[amazon-athena.md](amazon-athena.md)), and **Delta Sharing** (`DeltaSharing.Contents`, 2026-12-16: `crates/deltasharing`, [delta-sharing.md](delta-sharing.md)), and **OpenSearch Project** and **Amazon OpenSearch Service** (`OpenSearchProject.Contents`, `AmazonOpenSearchService.Contents`, 2026-12-16: `crates/opensearch`, the SQL plugin's REST API, [opensearch.md](opensearch.md)), and **FHIR** (`Fhir.Contents`, 2026-12-16: `crates/fhir`, the HL7 FHIR R4 RESTful API, [fhir.md](fhir.md)), and **Elasticsearch** (`ElasticSearch.Database`, 2026-12-16: `crates/opensearch`'s Elasticsearch dialect, the SQL REST API, [opensearch.md](opensearch.md#elasticsearch)), and **HDFS** (`Hdfs.Files`, `Hdfs.Contents`, 2026-12-14: `crates/webdata`, the
name node's WebHDFS REST API, [hdfs.md](hdfs.md)), and **Google Sheets** (`GoogleSheets.Contents`, 2026-12-15:
`crates/webdata`, a Drive API export read as a workbook, [google-sheets.md](google-sheets.md)), and **Google Analytics** (`GoogleAnalytics.Accounts`, 2026-12-15:
`crates/webdata`, the Analytics Admin and Data APIs, a property's cube steps folded into one report, [google-analytics.md](google-analytics.md)), and **Smartsheet** (`SmartsheetGlobal.Contents`, 2026-12-17:
`crates/webdata`, Smartsheet's REST API at the region's host, [smartsheet.md](smartsheet.md)), and **Dataverse** (`CommonDataService.Database`, 2026-12-14: the SQL Server
connector over the environment's TDS endpoint, [tds.md](tds.md) *Dataverse*), and **Common Data Service (legacy)** and
**Business Central** (`Cds.Entities`, `Dynamics365BusinessCentral.ApiContentsWithOptions`, 2026-12-14: the
OData connector, [dynamics.md](dynamics.md)), and **Dynamics NAV** and **Business Central (on-premises)** (`DynamicsNav.Contents`, `Dynamics365BusinessCentralOnPremises.Contents`, 2026-12-15: the OData
connector, [dynamics.md](dynamics.md)), and **Intune Data Warehouse (v2)** (`IntuneV2.Contents`, 2026-12-16: the OData
connector, [intune.md](intune.md)), and **Cognite Data Fusion (OData)** (`Cognite.Contents`, 2026-12-17: the OData
connector, [cognite.md](cognite.md)), and **Power BI datamarts** (`PowerBI.Datamarts`, 2026-12-17: the SQL Server
connector over the datamart's TDS endpoint, [fabric.md](fabric.md#power-bi-datamarts)), and **Microsoft Outlook Calendar** (`MicrosoftGraphCalendar.Contents`, 2026-12-17: the OData
connector's client over Microsoft Graph, [outlook.md](outlook.md)), and **IBM Db2** (`DB2.Database`, 2026-12-11: `crates/db2`,
[db2.md](db2.md)), and **IBM Informix** (`Informix.Database`, 2026-12-13: the same DRDA client,
[db2.md](db2.md) *IBM Informix*), and **SAP HANA** (`SapHana.Database`, 2026-12-13: `crates/hana`,
[hana.md](hana.md)), and **Spark**, **Impala** and **Hive LLAP** (`ApacheSpark.Tables`,
`Impala.Database`, `ApacheHiveLLAP.Database`, `AzureHiveLLAP.Database`, 2026-12-13:
`crates/hive`, [hiveserver2.md](hiveserver2.md)), and **Exasol** (`Exasol.Database`, 2026-12-13:
`crates/exasol`, [exasol.md](exasol.md)), and **IBM Netezza** (`Netezza.Database`, 2026-12-15:
`crates/postgres`, [netezza.md](netezza.md)), and **Oracle Database** (`Oracle.Database`, 2026-12-15: `crates/oracle`,
[oracle.md](oracle.md)). A connector function may return a binary value instead of a navigation
root (`Connector::returns_binary` and `contents`: `Web.Contents`), which the evaluator's own
readers then read.

**Sources.** Public documentation only:

- Databricks, *Statement Execution API* reference (`/api/2.0/sql/statements`) and the guide *Run
  SQL statements on warehouses* (request fields, states, manifest, chunks, external links, error
  shape);
- Databricks, *SQL data types* and *Collation* references (type names, `collate` in a type's
  text);
- the Power Query M function reference (`Table.SelectRows`, `Table.SelectColumns`,
  `Table.FirstN`, navigation tables).

The query shape is the one Power BI Desktop
writes for Databricks (the shape of a Databricks partition template).

### Activation

A connector runs only when the caller registers it in `SourceOptions::connectors`. The engine does
so only for `model.refresh {allow_connectors: ["databricks"]}` (CLI `bicraft-cli refresh PATH
--allow-connector databricks`, MCP `refresh_model`). Everything else is as before:

- `dax.evaluate`, `report.render`, the viewer, the structural PBIX save, `table.import` never run
  a connector, except to read a DirectQuery table once `view.set_direct_query` allows its family
  for the session ([model-objects.md](model-objects.md) "DirectQuery evaluation");
- without registration a connector function is `Error::ExternalSource`;
- registering one family does not enable another (`Sql.Database` needs `"sqlserver"`,
  `Snowflake.Databases` needs `"snowflake"`, `PostgreSQL.Database` needs `"postgresql"`, `MySQL.Database` needs `"mysql"`, `DB2.Database` needs `"db2"`, `SapHana.Database` needs `"saphana"`, `ApacheSpark.Tables` needs `"spark"`, `Impala.Database` needs `"impala"`, `ApacheHiveLLAP.Database` needs `"hivellap"`, `AzureHiveLLAP.Database` needs `"azurehivellap"`, `Exasol.Database` needs `"exasol"`, `Netezza.Database` needs `"netezza"`, `Oracle.Database` needs `"oracle"`, `StarburstPresto.Contents` needs `"starburst"`).

`query.preview`, `source.navigate` (SQL Server, PostgreSQL, MySQL, Db2, SAP HANA, Oracle, Exasol, IBM Netezza, Starburst, Spark, Impala, Hive LLAP, Web, OData), `source.load` and `table.import` take the same
`allow_connectors` list since lot 11; `table.import` and `source.load` then read only the
columns (`Table.FirstN(query, 0)`), the rows come with `model.refresh`.

### Interface (`bicraft-data`, L2)

`bicraft-data` never opens a socket. A `Connector` (`Send + Sync`) names the M functions it
implements (`handles`) and `open`s a `Source` per call, with the evaluated arguments as plain
data (`Arg`).

| `Source` method | Meaning |
|---|---|
| `lookup(path, name, kind)` | The child of a navigation node, when it can be named without listing (`{[Name = "main", Kind = "Database"]}`); `None` → the node is listed |
| `list(path)` | The children: `NavEntry {name, kind, leaf}` |
| `columns(path)` | A table's columns (`RemoteColumn {name, ty, comparable}`) |
| `fetch(RemoteQuery, max_rows)` | Rows of `{table, columns?, filter: [Pred], sort: [SortKey], limit?}` |
| `fetch_chunked(RemoteQuery, max_rows, chunk)` | The same rows handed over in chunks as they arrive (at least one chunk, the first with the columns; an error from `chunk` stops the read). The default sends `fetch`'s rows as one chunk; PostgreSQL and MySQL send chunks of 65,536 rows (`connect::CHUNK_ROWS`) |
| `fetch_columns(RemoteQuery, max_rows, out)` | The same rows written value by value into `out` (`connect::ColumnChunks`), which hands them over by column in chunks of 65,536 rows: a text or decimal as the bytes it arrived in, no per-value `RemoteValue` for them. The default hands `fetch_chunked`'s rows over as they are; PostgreSQL (text and binary formats) and MySQL (text and binary rows) decode each value from the message buffer into its column. Past the first chunk of an answer, PostgreSQL's rows are decoded by several threads while the connection's own reads them (`ColumnChunks::maker`, `hand_made`; batches of 4 MiB or 65,536 rows): same order, same errors (G736). A large table is read by several connections ([PostgreSQL](#postgresql), G854); a decimal of at most 18 digits and a date go into their column as a number, without a text or a year, month and day (`ValueWriter::scaled`, `moment`) |
| `folds_sort()` | The source orders rows as M does for the columns it marks comparable (default false) |
| `root_is_table()` | The call itself is a table that nothing folds into (a native query; default false) |

A `NavEntry` may carry extra `fields` (SQL Server: `Schema`, `Item`), which become columns of
the navigation table between `Data` and `Kind`, the same for every entry of a node.

In the evaluator a connector call is a lazy **remote value** (`crates/data/src/m/remote.rs`):

- A navigation node becomes a table `[Name, Data, Kind]` only when it is used as a table (listed
  once); its `Data` cells are again remote values, so `Table.SelectRows(Schema, each [Name] =
  "t"){0}[Data]` lists the schema and keeps the table itself lazy.
- A key lookup on a node the connector can name descends without a query.
- Any use the evaluator cannot fold fetches the rows once (kept for later uses) and continues in
  the local evaluator: operators, field access, `Table.Buffer`, every other library function.
- A query whose value is a folded table not read yet is **streamed** into the load, the Power
  Query editor's fast evaluation and the folding diagnostics (`crates/data/src/m/fastremote.rs`):
  the rows come chunk by chunk from `fetch_columns`, each value goes straight to its column (with
  the conversions the evaluator and the load would make: the same names, types, values, error
  values, caps and first error), and no M row is built. A column of a declared type whose
  values all load as they are is handed over packed: whole numbers, doubles, exact decimals and
  dates as typed arrays with their blanks, texts and logicals coded by distinct value
  (`crates/data/src/m/wire.rs`); a value that needs the general conversion turns its column
  back into cells for that chunk. In the refresh each chunk is coded and dropped on a thread of
  its own while the next one is read, so the answer is never held whole.

**Errors.** A source error (SQL error, missing table, unresolved column) is a catchable M
`DataSource.Error`, as in Desktop. Missing or rejected credentials, network and service failures
are `Error::Connector`; limits are `Error::LimitExceeded`. `try` cannot catch these, so a
credentials problem never turns into fallback data.

### Query folding

Folding only moves work to the source; the result is the one the local evaluator would give
(tested: every case is also evaluated after `Table.Buffer`, which fetches first, and both results
are compared; on real databases, *Compared on real databases* below). While a remote table has not been
fetched:

| M | Folds into | When |
|---|---|---|
| `Table.SelectColumns(t, names)` | the column list, in that order | names are texts without duplicates; missing-field mode `MissingField.Error` (default); a selection after a selection only narrows it |
| `Table.RemoveColumns(t, names)` | the column list | same; the names exist (from `columns`) |
| `Table.FirstN(t, n)` | `LIMIT n` | `n` a whole number (not a condition) |
| `Table.SelectRows(t, each …)` | the filter | no limit before it; the function has one parameter and its body is a conjunction (`and`) of comparisons and lists below |
| `Table.Sort(t, keys)` | the sort (`RemoteQuery::sort`; a later sort's keys first) | only for a source whose `folds_sort` is true (SQL Server, PostgreSQL, MySQL, OData), no limit before it, every key a visible column the source compares as M does, and not text |
| `Table.Group(t, keys, {{name, each F}, …})` | the grouping (`RemoteQuery::group`: `SELECT keys, aggregates … GROUP BY keys`; without keys `HAVING COUNT(*) > 0`, so no row for no rows, as M) | only for a source whose `folds_group` is true (Snowflake, Databricks, SQL Server, PostgreSQL, MySQL; added 2026-12-01), no sort or limit before it, `GroupKind.Global` and no comparer; every key a visible column the source compares as M does (text of a binary collation, logical, numbers, date; for DirectQuery since 2026-12-31 a moment too); each aggregate `{name, each F}` or, since 2026-12-24 (G613), `{name, each F, type}` with a type of its values' kind (a number type, `type date`, `type any`; a whole-number or currency one not on a sum of decimals or doubles) where `F` is the library's `List.Sum([c])` (numbers), `List.Min([c])` / `List.Max([c])` (numbers, dates; comparable), `List.NonNullCount([c])` or `Table.RowCount(_)`, or, for PostgreSQL and MySQL (`folds_products`, 2026-12-03 for products, 2026-12-08 for the rest) and Snowflake, SQL Server and Databricks (2026-12-08), one of the four list functions of `Table.TransformRows(_, each e)` where `e` is a row expression of at most 32 parts and, since 2026-12-31, 1,000 values listed (`AggFn::Row`, `RowExpr`): fields, number constants, `-x`, `a * b`, `a ?? b`, `List.Sum({a, b, …})`, `if c then e else null`, `if c then a else b` (2026-12-09; branches of one kind, whole with double or, since 2026-12-31, whole with decimal) and `a / (if b = 0 then null else b)` or `a / n` by a constant other than 0 (2026-12-09; whole numbers and doubles only, a double), `c` an `and`, `or` or `not` (`or`, `not` 2026-12-09) of comparisons whose sides are never null (constants, `x ?? constant`), of `List.Contains({whole numbers}, x)` and (2026-12-12) of `List.Contains({texts}, [c])` of a text column the source groups and compares as M does (as a key: a binary collation, or `BIN` / `BIN2`, MySQL `utf8mb4_bin` or an explicit binary collation under DirectQuery's stored texts), written `c IN (…)` with the texts as a filter's (`RowCond::Texts`); since 2026-12-31 also `[d] <> null and [d] >= #date(y, m, d)` of a date column the source is sent such a filter of (`RowCond::DateCmp`), `Record.FieldOrDefault([a = 1, …], [c] ?? "", n)` as a `CASE` of lists (`RowExpr::Rank`), `([a] ?? "") = ([b] ?? "")` of two text columns under a binary collation (`RowCond::SameTexts`), and `Int64.From([c])` of a decimal column without decimals (`RowExpr::Whole`, `Source::whole_decimals`: Snowflake's `NUMBER(38, 0)`, SQL Server's `decimal(38, 0)`); numbers that are whole with doubles, or whole with decimals (a decimal with a double, two decimals multiplied, a decimal in a division and a decimal branch beside a double are not taken). The SQL keeps M's meaning: `List.Sum({a, b})` is `CASE WHEN a IS NULL AND b IS NULL THEN NULL ELSE COALESCE(a, 0) + COALESCE(b, 0) END`, `??` is `COALESCE`, `if` is `CASE WHEN c THEN e [ELSE f] END` (M's comparisons of values never null agree with SQL's, and `List.Contains` of a null is false as SQL's `IN` is not true; under a `not` it is `x IS NOT NULL AND x IN (…)`, so the `NOT` of a null's list is true as in M), a division `(1.0 * a / NULLIF(b, 0))` with the source's double 1.0 first (no source divides whole numbers or decimals; the `NULLIF` left out for a constant divisor); PostgreSQL casts whole columns and constants to `bigint` (its `integer` overflows at 2^31), the columns of a condition too (2026-12-08), or every column to `double precision` when the value has a double, MySQL to `SIGNED` and starts a product of doubles from `1e0`; Snowflake computes in its exact `NUMBER` and casts every column to `DOUBLE` when the value has a double; SQL Server casts whole columns and constants to `bigint` (its `int` overflows at 2^31), the columns of a condition too, or every column to `float`, and counts with `COUNT_BIG`; Databricks casts whole columns and constants to `DECIMAL(38,0)` (Spark's integers wrap past their width without ANSI mode), the columns of a condition too, or every column to `DOUBLE`; a double constant is `CAST(5e-1 AS DOUBLE)` (`float` for SQL Server); decimals stay exact ([model-objects.md](model-objects.md) "Iterators sent to the source" says what each source computes). Unlike M, which computes in double precision, a value of whole numbers is the source's exact 64-bit one (a row past it fails the query) and one with a decimal the source's exact decimal. After it, `Table.SelectRows`, `Table.Sort` and `Table.FirstN` over the groups' columns fold on PostgreSQL, MySQL and MariaDB (`Source::folds_having`, 2026-12-23) and, since 2026-12-31, on SQL Server, ClickHouse, Trino, Db2, BigQuery, Snowflake, Databricks and Amazon Redshift: `SELECT … FROM (SELECT … GROUP BY …) AS bicraft_groups WHERE … ORDER BY … LIMIT n`; nothing else does, nor anything on the other sources (SAP HANA, Exasol, Hive, Impala, Vertica). A type changes no value in M: it is put on the answer's column and not sent, so the SQL is the same with and without. An aggregate without one has none: a load takes the one their values have, and a sum is a double, as `List.Sum`'s (2026-12-23, G482; the source's types before, and still for DirectQuery's stored texts). A sum of whole numbers past 64 bits is a number too on PostgreSQL, MySQL, SQL Server, ClickHouse and Trino (`RemoteQuery::wide_sums`), whose row expressions of whole numbers are then computed as doubles. A sum of fractions has the source's order of additions; the groups come in the source's order. SQL Server sums `tinyint`/`smallint`/`int` as `bigint` and counts with `COUNT_BIG` |
| `Table.NestedJoin(l, lkeys, r, rkeys, name, JoinKind.LeftOuter)` then `Table.ExpandTableColumn(…, name, columns, newNames)` | a left join (`RemoteQuery::joins`: `LEFT JOIN (SELECT rkey AS alias, column AS newName … FROM r WHERE …) AS bicraft_joinN ON lkey = alias`), whose rows list the table's kept columns, then each join's columns once (with no column list, every column of the table: SQL Server, PostgreSQL and MySQL name them, Snowflake and Databricks write `bicraft_table.*` over `FROM table AS bicraft_table`, since a bare `*` would also list the joins' keys and columns; 2026-12-10) | only for a source whose `folds_join` is true (Snowflake, Databricks, SQL Server, PostgreSQL, MySQL; added 2026-12-01); `r` a remote table of the same connection (the same connector function with the same arguments) only selected and filtered, its filter holding `[key] <> null` for each right key (M's join matches two nulls, SQL's does not); no sort or limit on either side; each key pair a group key (above) of the same type or both numbers; since 2026-12-18, for DirectQuery evaluation (`stored_text`), also two text keys each compared exactly up to trailing spaces, as their own (padded) collation does or under the explicit binary collation one of them has, written on both sides (`ON k COLLATE c = alias COLLATE c`, `JoinKey::collation`; two different ones do not fold), whose matches the caller checks ([model-objects.md](model-objects.md), *Text keys*). Also since 2026-12-18, for DirectQuery evaluation and on PostgreSQL, MySQL, SQL Server, Snowflake and Databricks (`folds_upper_key`), a key pair each computed by `Table.AddColumn(t, name, each Text.Upper([k]))` or `each Text.Upper(Text.TrimEnd([k], " "))` (no type) over such a text column, both alike: the `ON` compares `UPPER(RTRIM(k))` of both sides (`JoinKey::upper`; under the key's explicit binary collation where it has one; PostgreSQL `UPPER(… COLLATE "C")`, whose case mapping changes ASCII letters only). The sources agree with M's `Text.Upper` on ASCII letters only, so the caller checks the keys' values (ASCII). The added column reaches no query but the `ON`: a grouping drops it, and a table read with it (no grouping) gets it computed here, in its place; while a table has one, only `Table.AddColumn`, joins, filters and a grouping fold. After the join only filters and a grouping fold. A nested join that is not expanded, or any other kind, runs locally (the right table fetched on its own) |
| `Table.Combine({t1, t2, …})` | one `UNION ALL` (`RemoteQuery::union`: `FROM (SELECT columns FROM t1 WHERE … UNION ALL SELECT … FROM t2 …) AS bicraft_union`; the rows of every branch, duplicates kept; 2026-12-17, G10) | only for a source whose `folds_union` is true (Snowflake, Databricks, SQL Server, PostgreSQL, MySQL, each over tables and not over its own SQL query; not Redshift, Vertica or Data Virtuality); at least two tables, each remote on the same connection, only selected and filtered, with the same visible columns in the same order. After it, a selection narrows every branch (a column the union is sorted by stays in them, 2026-12-23) and a filter before any join goes into every branch; the other steps above (sort, limit, join, grouping) fold over the union as over one table, the union being their `FROM`. Any other combine runs locally |

**Over the rows of a query (G660, 2026-12-24, SQL Server since 2026-12-31).** PostgreSQL, MySQL, MariaDB and SQL Server also read the rows of a
folded query as a table (`Source::folds_rows`, `RemoteQuery::rows`: `FROM (SELECT …) AS bicraft_rows`).
A step above that cannot join the query so far (a filter after a limit, a column selection or a sort after
a join, a grouping of the first rows, a merge of groups and their totals) is then written around it, up to 12 queries inside one;
the rows keep the order of a sort by carrying it to the outer query, whose columns must hold its keys. Not
when a visible column is structured, binary or of no type. A sum of decimals, doubles or 64-bit whole numbers is a double in M, whose last digits
are not the source's: it is no key of a merge or a grouping, and no condition of a later query reads it. These steps fold there too:

| M | Folds into | When |
|---|---|---|
| `Table.NestedJoin` of keys that may hold nulls | a plain `=` when the catalog (`Source::table_keys`: `NOT NULL` columns of a table) or a filter says one side holds none; else an equality two nulls satisfy: MySQL `a <=> b`, PostgreSQL `COALESCE(a, x) = COALESCE(b, x) AND (a IS NULL) = (b IS NULL)`, by which it hashes or merges the rows where `IS NOT DISTINCT FROM` compares every pair; SQL Server `(a = b OR (a IS NULL AND b IS NULL))`, whose plan is a hash join of the two (seen on 2022) | keys the source groups and compares as M does; a zero date of MySQL is a null key |
| `JoinKind.Inner`, `JoinKind.RightOuter`, `JoinKind.FullOuter`, then the expansion | `INNER`, `RIGHT`, `FULL JOIN` | MySQL has no `FULL JOIN`: read there. What was filtered or joined before a right or full join is a query inside it, since its conditions must not drop the rows of the other table |
| `JoinKind.RightAnti`, then the expansion | `RIGHT JOIN` of the rows that none matches: no key pair is equal beside one; where both keys may be null, and two nulls match, a column of 1 added to the left rows is null there (2027-01-02) | as above |
| `JoinKind.LeftAnti`, `JoinKind.LeftSemi`, `JoinKind.Inner` or `LeftOuter`, then `Table.RemoveColumns` of the nested column | `WHERE NOT EXISTS (…)`, `WHERE EXISTS (…)`, or no join at all (left outer) | as above |
| `Table.NestedJoin` with a table that is grouped (with totals or not), merged, cut, sorted or changed | the join of `(SELECT … ) AS bicraft_rows` (`RemoteQuery::join_rows`) | its columns are of types the source tells |
| `Table.NestedJoin` of any kind but left semi, then `Table.AggregateTableColumn` (left outer and inner alone before 2027-01-02) | the join of the other table grouped by its keys; a row without a match counts 1 row (`List.Count`) and 0 values (`List.NonNullCount`), as M's functions of `{null}` do; the rows of the other table that none matches are one row for each of their keys | the functions of `Table.Group` above, and `List.Count`; keys compared as they are |
| `Table.Join(t, keys, r, keys, JoinKind.Inner)` with a table of these keys alone, each once (the *Keep duplicates* button's) | `WHERE EXISTS (…)` | `r` is a grouping by these keys, its conditions and removed totals included |
| `Table.FillDown`, `Table.FillUp` | `FIRST_VALUE(c) OVER (PARTITION BY run ORDER BY keys)`, `run` the number of values up to the row | after a sort without ties (as the cuts below), by keys that are not filled; numbers, dates, moments, logicals and the texts compared as M does; MySQL from 8.0, MariaDB from 10.2 (`Source::folds_fill`) |
| `Table.AddIndexColumn(t, name, start, step, type)` | `start + step * (ROW_NUMBER() OVER (ORDER BY keys) - 1)` (2027-01-02) | after a sort without ties, where the source fills; whole numbers up to a million in size, the step not 0, the type a number's |
| `Table.Distinct(t)`, or by every column | `GROUP BY` every column | every column is one the source groups as M does (as a key of `Table.Group`) |
| `Table.Group` whose aggregates are each `Table.RowCount(Table.Distinct(_))` | `COUNT(*)` over the distinct rows | as `Table.Distinct` |
| `Table.Group` with `List.Median([c])` | `percentile_cont(0.5)` | PostgreSQL, `c` of whole numbers of at most 32 bits: the mean of two of them is exact in a double |
| `Table.Group` with `List.Average([c])` | `AVG` in double precision (2026-12-31) | `c` of numbers; decided by the maintainers on 2026-12-31. Its last digit is the source's: the evaluator adds how far each value is from the first one, whatever row that is: of 1, 0, 0 it gives 0.33333333333333337, and `SUM / COUNT` gives 0.3333333333333333. So it does not fold under a currency or whole-number type, which a load would round to |
| `Table.Skip`, `Table.Range`, `Table.LastN`, `Table.RemoveLastN` with counts | `LIMIT … OFFSET …` (SQL Server: `OFFSET … ROWS FETCH NEXT … ROWS ONLY`); the last rows are the first ones of the reverse sort, sorted again | after a sort whose keys hold a unique key without nulls (`table_keys`: a primary key or a unique index over whole columns and every row); with ties a source has no order to cut by |
| `Table.Unpivot`, `Table.UnpivotOtherColumns` | `CROSS JOIN` with the columns' names, `CASE` for the value, nulls left out | the columns are all whole numbers, all doubles, all decimals or all dates, or one text; no sort before it; on SQL Server one decimal column only, as it gives decimals of several scales one scale, which rounds them (`RowsFolding::mixed_decimals`) |
| `Table.ReplaceValue` with `Replacer.ReplaceValue` | `CASE WHEN c IS NULL THEN v ELSE c END`, or `c = old` | numbers, dates and texts (a text to look for only where the source compares it exactly), the new value a constant of the column's kind or null; not a key of the sort before it |
| `Table.ReplaceValue` with `Replacer.ReplaceText` | `REPLACE(c, old, new)` | texts the source compares exactly (none on SQL Server, whose comparisons drop the spaces at the end; PostgreSQL's deterministic collations, MySQL's `utf8mb4_0900_bin`), the text to look for not empty |

`table_keys` believes only what the server enforces: no view, no foreign table, no PostgreSQL table others
inherit from, no partial index or index over an expression, no prefix index of MySQL; a `NOT NULL` date
column of MySQL may hold a zero date, a null for M; on SQL Server a unique index that is neither disabled nor filtered, of a
server that enforces it (`EngineEdition` 2, 3, 4, 5 or 8). Its listing is read once for each table, and only for a
merge or a cut that needs it.

What stays here, and why:

| Step | Why |
|---|---|
| Group By's median on MySQL, MariaDB, SQL Server; of decimals or doubles anywhere | no aggregate for it (MariaDB's and SQL Server's are window functions); the mean of the middle two may round otherwise |
| Remove duplicates of some columns | M keeps the first row of each, a source has no first row |
| Pivot | the window writes its columns as `List.Distinct` of the column pivoted, which reads the rows before the step is known |
| Split by a delimiter or by positions | the window's splitter follows the quotes of a CSV; positions count UTF-16 units in M, characters in SQL |
| Fill down and up of rows in no order, or with ties | nothing says which value is before |
| A right outer, full outer or anti merge, aggregated | its rows without a match in the first table are nested one per key, or all together, and were not compared |
| Any of these on Dataverse, a datamart, Synapse or a Fabric warehouse | they take a part of T-SQL, and none was at hand: they are sent one `SELECT` over their tables, as before |
| Two columns whose names differ by their case alone | SQL Server and MySQL refuse such a table inside a statement; the step is read on every source |

The first rows of a query (`Table.FirstN` with a literal count: the editor's preview, a Keep top
rows step) also reach the source through the steps that keep their input's rows in order:
`Table.FirstN(Table.Sort(Table.AddColumn(t, …), keys), n)` folds the sort and `LIMIT n` into
`t`'s query when the keys do not name the added column, which is then computed for those rows
only (*First rows only*, 2026-12-03, G140).

A comparison is `[column] op constant` or `constant op [column]`, `op` one of `=`, `<>`, `<`,
`<=`, `>`, `>=`. The constant is evaluated once in the function's environment (literals,
parameters, `#date(…)`); it must not mention the row. The column must be visible (selected) and
the source must compare it as M does (`comparable`):

| Column | Constant | Operators |
|---|---|---|
| any | `null` | `=` (→ `IS NULL`), `<>` (→ `IS NOT NULL`) |
| text (binary collation) | text | `=`, `<>` |
| logical | logical | `=`, `<>` |
| whole numbers, decimal, double | whole number, \|n\| ≤ 2^53 | all |
| date | date | all |

A list is `List.Contains({c1, c2, …}, [column])` (the library function itself; 1 to 1 000
constants, none `null`, each a valid `=` constant above): it folds into `column IN (…)` (OData:
`(column eq c1 or column eq c2 …)`), every value a bound parameter (Snowflake, Databricks) or an
escaped `N'…'` literal (SQL Server) or `'…'` literal (PostgreSQL), or a `_utf8mb4 X'…'` literal (MySQL; text folds only on a `utf8mb4_0900_bin` column, or a
`utf8mb4_bin` one for DirectQuery's stored texts, collations read from
`information_schema.COLUMNS`, [mysql.md](mysql.md)).

**DirectQuery's stored texts** (`SourceOptions::stored_text`, set only by the DirectQuery
evaluation, model-objects.md): a SQL Server text column of a `BIN` or `BIN2` collation (read from
the column's collation flags, [MS-TDS] 2.2.5.1.2: sort id 0 and the binary flag) compares
exactly but for trailing spaces; the model drops trailing spaces from the texts it stores, so
there such a column also folds as a group key, a join key, in `=` and in lists; so does a MySQL
`utf8mb4_bin` column ([mysql.md](mysql.md)). A text column of a case- or accent-insensitive
collation that the source compares exactly under an explicit binary one
(`RemoteColumn::binary_collation`, 2026-12-13: SQL Server `Latin1_General_100_BIN2` for Unicode
and Windows-1252 text, `Latin1_General_100_BIN2_UTF8` for UTF-8 text, [tds.md](tds.md); MySQL
`utf8mb4_bin` for utf8mb4 text; Snowflake `COLLATE(c, 'utf8')`; Databricks
`COLLATE UTF8_BINARY`) folds as a group key, in a row expression's text list and, since the same
day's second lot, in `=`, `<>` and lists (`Pred::Collated`), the connector writing the collation on
the key in the select list and the `GROUP BY`, on the list's column (`sql_text::key`) and on the
column of the `WHERE` comparison or `IN` list: under it the source compares the column as M does
up to trailing spaces, which the model drops. Joins and sorts never fold on it: a join key must
be a whole number (the DirectQuery joins) and text sorts never fold. A Databricks
`UTF8_BINARY_RTRIM` string (trailing spaces ignored, Databricks "Collation", *RTRIM*) is taken as
SQL Server's `BIN2` text, not as exact: it folds only for stored texts.

**M semantics in the filter (`Pred`).** `null = v` is false, `null <> v` is **true**, `null < v`
is null, which `Table.SelectRows` treats as false. In SQL `NULL <> v` is null (excluded), so `<>`
becomes `(c <> v OR c IS NULL)`; the other comparisons exclude nulls in both.

Not folded (evaluated locally after the fetch): text order comparisons (M orders by UTF-16 code
unit, SQL by code point or collation), non-binary collations, `FLOAT` columns (SQL compares them
in single precision), timestamps (M `date` vs `datetime` types and time zones), fractional
numbers, `or`, `not`, functions of the row (`Text.StartsWith([c], …)`), comparisons between two
columns, a filter after a limit, `Table.RenameColumns`, `Table.TransformColumnTypes` and the
rest. Caveat: a `BIGINT` or `DECIMAL` value beyond 2^53 compares exactly in SQL but as a double
in M; a folded comparison on such values can keep a row M would drop (or the reverse), and two
such values of one double are two keys of a folded grouping, join or sort, one for M.

Column names are case-sensitive in M and not in Databricks SQL: the names the source returns
must equal the selected ones exactly, else the M error *The column 'X' of the table wasn't
found*.

**Compared on real databases (G482, 2026-12-23).** `testsupport/folding.rs` writes random queries over three
tables made to be difficult (blanks, empty texts, trailing spaces, cases and accents, dates from the
year 1, moments with fractions, decimals of 38 digits, 64-bit whole numbers, `NaN` and infinities) and
compares what each gives folded and over `Table.Buffer`: values, types, and the order a sort gives.
The live test of each connector runs it when its server's variables are set (`BICRAFT_…_TEST_SERVER`;
`BICRAFT_FOLD_TEST_CASES`, `_SEED`, `_CASE`). On PostgreSQL 16.16, MySQL 8.4.13, MariaDB 10.11.14, SQL Server
2022, ClickHouse 26.12 and Trino 484, what the servers answered otherwise and how it is written since:

| Source | What it does | Written |
|---|---|---|
| PostgreSQL | `NaN` is greater than every number; M finds it greater than nothing | `(c > n AND c <> 'NaN')` for `>` and `>=` on `double precision` and `numeric`; within a row expression too since 2026-12-31 |
| PostgreSQL | a text holds no NUL character, nor does a literal | a comparison with such a text is not folded |
| PostgreSQL | a nondeterministic collation finds unlike texts equal (`a` and `A`), and groups, joins and compares by it | the listing of the tables names such columns: not folded for M, under `COLLATE "C"` for DirectQuery. For a statement of the user's own, each answered column is looked up by the table and the number its description gives; one the statement computes is taken for such a column where the database has such a collation |
| ClickHouse | `CAST(NULL AS Int64)` is an error, so were the sums of a nullable column and its row expressions | `Nullable(Int64)`, `Nullable(Float64)` |
| Databricks, Snowflake, Oracle (by their documentation; no server met) | `NaN` is greater than every number | `(c > n AND NOT isnan(c))`; `c <> 'NaN'::FLOAT`; `c IS NOT NAN`, for `>` and `>=` on a double. Databricks compares with 0 as Spark is asked to ([hiveserver2.md](hiveserver2.md)) |
| ClickHouse | `NULLS FIRST` and `NULLS LAST` place `NaN` with the nulls; `max` passes it over; M sorts it after the numbers and gives it as the maximum | `isNaN(c)` sorted first; `CASE WHEN max(isNaN(c)) = 1 THEN nan …` (not for DirectQuery) |
| ClickHouse | a count is a `UInt64`, which reads as a decimal | `CAST(count(c) AS Int64)` |
| ClickHouse | a `Decimal` compared with a whole number its type does not hold may fail, and so does an `IN`; equalities joined by `OR` are made one | `toDecimal256(n, 0)`; `toDecimal256(c, 38) IN (…)` |
| ClickHouse | `-0.0` and `0.0` are two values of a group, of a list and of a join; `min` gives `NaN` where the first rows hold it | `c + 0.`, or a `CASE` for a group; the smallest of those that are not `NaN` first |
| Impala, BigQuery (by its documentation) | a join matches no two `NaN`, and on Impala no `-0.0` with `0.0` | two `double` keys are not joined there |
| ClickHouse | a `Float64` key has no common type with an `Int64` or a `Decimal` one | such a join is not folded (`Source::joins_types`) |
| ClickHouse | its dates are of the years 1900 to 2299 | a comparison with another date is not folded (an error before) |
| Trino | dates and times are rounded to the millisecond unless the client says it reads all their digits | the header `X-Trino-Client-Capabilities: PARAMETRIC_DATETIME` |
| Trino | `NaN` comes first in a sort both ways, `max` passes it over, a join matches no two of them | `is_nan(c)` sorted first; `CASE WHEN bool_or(is_nan(c)) THEN nan() …` (not for DirectQuery); two `double` keys are not joined there |
| MySQL, MariaDB | a `UNION ALL` gives a `TINYINT(1)` column the width 4, so it read as a number | the tables' logical columns are read so in its answer |
| ClickHouse | a sum of `Decimal(38, s)` or `UInt64` values wraps past the digits of its type | added as `c * toDecimal256(1, 0)`, of 76 digits (2026-12-24, G612) |
| MySQL, MariaDB | a zero date (`0000-00-00`), null for M, is counted, is the minimum, is not `NULL` and is before every date; a date with a zero month or day, null for M too, is after the first day of the year 1 | `CASE WHEN TO_DAYS(c) >= 366 THEN c END` in `MIN`, `MAX`, `COUNT`, the group keys and the sorts, and that condition beside comparisons and null tests: the function is null for a date that is none |
| MySQL, MariaDB; ClickHouse | a sum past 64 bits is cut to the largest, or wraps, without an error | see `Table.Group` above |

Db2 11.5.8 gives the same answers since 2026-12-24 without a change of its SQL ([db2.md](db2.md), *Tested*).

Left to the source, and said here: a sum of decimals past 38 digits is an error on SQL Server and Trino;
ClickHouse refuses a join of two `Decimal` keys of unlike scales when a value
does not fit their common type; a sort by a moment with digits below the millisecond follows them,
which the values BIcraft reads do not have.

### What each window of the editor folds

The steps Power Query's windows and buttons write, as BIcraft's editor writes them too, compared over the same rows
imported (`Table.Buffer`) on PostgreSQL 16.16, MariaDB 11.8.10, MySQL 8.4.13, SQL Server 2022, a SQLite file and a DuckDB file
(`DIALOGS` in `testsupport/folding.rs`; G613, 2026-12-24): the same rows, types and order whether they fold or not.
Compared again with the steps of G660 on PostgreSQL 16.16, MariaDB 10.11.14 and MySQL 8.0.46 (2026-12-24), and on SQL Server 2022 (2026-12-31). All of them, with merges with an aggregation or with the rows of a query, *Keep duplicates*, the fills and the index column, were
compared on PostgreSQL 16.16, MySQL 8.4, MariaDB 10.11 and SQL Server 2022 on 2027-01-02, with 2,500 random chains on each.
"Folds" is the whole step answered by the four servers; "read" is the source's answer up to the step before, the step
run here. A step after one that is read is read too. BIcraft reads the rows of SQLite and DuckDB files itself: nothing
folds there. Not compared with what Desktop folds.

| Window or button | Folds |
|---|---|
| Group By: count rows, sum, min, max | yes, with the types the window writes (`Int64.Type`, `type nullable number`, …), by whole numbers, dates and the texts the source compares as M does; a min or max of whole numbers, decimals, doubles and dates |
| Group By with a whole-number or currency type on an average, or on a sum of decimals or doubles | read: a load rounds to these types or refuses a fraction, and the last digits of such a sum are the source's |
| Group By: count distinct rows | yes, alone or beside another of its kind |
| Group By: median | PostgreSQL, of whole numbers |
| Group By: average | yes, of numbers of any kind; its last digit is the source's |
| Group By: all rows | read |
| A filter, sort or top rows after Group By | yes |
| Merge (left outer), then expand | yes, two nulls matching as in M |
| Merge, inner or right outer, then expand; left anti, its column removed | yes |
| Merge, full outer | PostgreSQL and SQL Server |
| Merge, right anti | yes |
| Merge, aggregate instead of expand | yes, whatever the kind (a full one as above): sums, averages, counts, and the least and greatest of numbers and dates |
| Merge with a table that is grouped, merged, cut, sorted or changed; a merge after Group By | yes |
| After Group By, an aggregate or a key removed | yes: an aggregate is not asked for |
| Append | yes, for tables of the same columns, types and order |
| Keep top rows | yes, after a sort too |
| Keep bottom rows, keep a range, remove top or bottom rows | yes, after a sort by a unique key; else read |
| Remove duplicates of every column | yes, of whole numbers, decimals, doubles, dates and the texts compared as M does |
| Unpivot columns, unpivot other columns | yes, of columns of one kind; on SQL Server several decimals are read |
| Replace a value | yes |
| Replace a text | PostgreSQL; MySQL on `utf8mb4_0900_bin` columns |
| Keep duplicates | yes, by columns compared as M does |
| Fill down and up, index column | yes, after a sort by a unique key; else read |
| Remove duplicates of some columns, remove blank or alternate rows | read |
| Pivot, split by a delimiter or by positions | read |

### Folding indicators

Power Query's editor marks each applied step with a folding indicator and offers *View native
query* on a step's context menu (Microsoft Learn: "Query folding indicators", "Query folding
basics", "View native query"). BIcraft's indicators come from its own evaluator, not from
Desktop's rules: each step is the query `let … in <step>`, evaluated with
`bicraft_data::m::folding::probe`, which never reads a remote table's rows (navigation listings
and the `columns` metadata may be read):

| Indicator | The query up to the step | View native query |
|---|---|---|
| `folded` | is still a connector value: one request to the source | the table's query (`Source::native`); none for a navigation table |
| `partial` | needs the rows of a source's query: the source runs the folded part, BIcraft the rest | greyed out |
| `not_folded` | reads no source that folds (local data, `Web.Contents`) | greyed out |
| `unknown` | could not be evaluated (connector not allowed, credentials, an error) | greyed out |

Only a connector's tables fold: a query that calls no connector, itself or through the model's
queries, with none allowed, is `not_folded` at every step without being evaluated (G221, since
2026-12-21: a probe evaluated each step's sources whole, which the editor waited for after each
edit of a query over a large local file); an error such a query raises shows in its preview,
not as `unknown`.

The indicator is that of the whole query up to the step, so a navigation step after a listing
can be `folded` again (Learn's indicator is per step and may differ; not compared with Desktop).
`Source::native` returns what `fetch` would send, built by the same code: Databricks SQL with
its parameter markers listed as `-- :p0 = value (TYPE)` comment lines (the values travel apart
from the text), SQL Server's `SELECT` (or the `[Query=…]` text as written), the OData URL with
its `$select`, `$filter`, `$orderby` and `$top`.

**Query diagnostics.** `bicraft_data::m::folding::diagnose` evaluates a query as a refresh does
and keeps each request sent to a source (`list` of a navigation node, `query` of a table: its
native text, rows returned and BIcraft's own time in milliseconds).

### Native queries (`Value.NativeQuery`, G108, 2026-12-11)

`Value.NativeQuery(target, query, parameters, options)` runs `query`, written in the source's own
language, against `target`, following the function's Microsoft Learn reference page (parameters a
record or a list "as appropriate" to the target, options target-specific, `EnableFolding` the
documented option that lets later steps fold). `target` must be a database's node of an allowed
connector: the root of `Sql.Database`, `PostgreSQL.Database` or `MySQL.Database`, a database of
`Sql.Databases`, a database or schema of `Snowflake.Databases`, a catalog or schema of
`Databricks.Catalogs` / `DatabricksMultiCloud.Catalogs`. The result is a table of the same source
and connection rules as the connector's own tables (privacy firewall included: the parameters
are data the step sends); a navigation node of another connector is refused with that reason, a
table or a local value is a catchable `Expression.Error`, an option other than `EnableFolding` is
refused.

| Connector | Runs in | Parameters | `EnableFolding = true` |
|---|---|---|---|
| SQL Server | the database named | a record: each field a `DECLARE @name type = literal;` line sent before the query in the same batch (null `sql_variant`, logical `bit`, whole number up to 2^53 `bigint`, other number `float`, text `nvarchar(max)`, binary `varbinary(max)`); a regular name (letter or `_`, then letters, digits, `_`), each once | later steps fold into `SELECT … FROM (<query>) AS [_]` (the query on lines of its own, so a final comment does not swallow the parenthesis) |
| PostgreSQL | the connection's database | a record, each field naming `@name` (ASCII case ignored; an `@` name that is no field stays as written), or a list naming the positional markers `$1`, `$2`…; markers inside quotes, quoted names, dollar-quoted text and comments are left alone. The markers become placeholders `$1`, `$2`… numbered by each parameter's first use (a parameter no marker names is not sent), and the query runs as an extended query whose `Bind` carries the values in text format, never in the query's text: null and text of no declared type (the server infers it from where the placeholder stands, as for a quoted constant), logical `boolean`, whole number up to 2^53 `integer` or `bigint`, other number `double precision`, binary `bytea`; text holding a NUL character is refused. A regular name (letter or `_`, then letters, digits, `_`), each once (2026-12-11; bound since the same day's follow-up, written into the text before) | as SQL Server, `AS "_"`, the folded steps sent with the same values bound |
| MySQL | the connection's database | a record, each field naming `@name` (ASCII case ignored; an `@` name that is no field stays as written, so user variables still work), or a list naming the `?` markers in order, as many as items; markers inside quotes, quoted names and comments are left alone. Each marker becomes a `?` bound to its value (a field named twice is bound twice), and the query runs as a prepared statement (`COM_STMT_PREPARE`, `COM_STMT_EXECUTE`, `COM_STMT_CLOSE`), never with the values in its text: null `NULL`, logical `TINYINT` 1 or 0, whole number up to 2^53 `BIGINT`, other number `DOUBLE`, text in utf8mb4, binary `BLOB`; its answer comes in binary rows, read to the values the text protocol gives ([mysql.md](mysql.md) "Connection"). One statement only: a multi-statement query with parameters is the server's error (2026-12-11, seventh lot; bound since 2026-12-12, written into the text before) | as SQL Server, ``AS `_` ``, the folded steps and their column query prepared with the same values bound |
| Snowflake | the request's `database` (and `schema`) | a list, bound in order to the `?` markers (whole number `FIXED`, other `REAL`, text `TEXT`, logical `BOOLEAN`) | accepted; later steps run in BIcraft over the query's rows |
| Databricks | the request's `catalog` (and `schema`) | a record, each field a named parameter `:name` (`BIGINT`, `DOUBLE`, `STRING`, `BOOLEAN`) | accepted; later steps run in BIcraft over the query's rows |

Without `EnableFolding` nothing folds into a native query, as with `[Query = "…"]`; a join never
folds into one. A native query runs on a connection of its own, never returned to the pool (it
may change the session). View native query shows the declarations and the query, or the query
over it. Folding changes only where the work is done: the rows are the same either way. The type
names of the parameters, the PostgreSQL and MySQL marker forms (both bound, so View native query
shows their placeholders) and the derived-table form are BIcraft's; none was compared with
Desktop's connectors.

### Databricks

`DatabricksMultiCloud.Catalogs(host, httpPath, options)` (and `Databricks.Catalogs`, Azure):

- **Host**: a DNS name with an optional port, with or without `https://` and a trailing `/`;
  anything else (a path, `user@`, `http://`) is refused before any request. Requests go to
  `https://<host>` only: no proxy, no redirect.
- **HTTP path**: `/sql/1.0/warehouses/<id>` (or the older `/sql/1.0/endpoints/<id>`); the id is the
  SQL warehouse. A cluster path (`/sql/protocolv1/o/…`) is refused: the Statement Execution API
  runs on SQL warehouses only.
- **Options** (`Catalog`, `Database`, `Implementation`, …) are accepted and not used.

**Navigation.** Catalogs (`Kind = "Database"`, `SHOW CATALOGS`), schemas (`"Schema"`, `SHOW
SCHEMAS IN`), tables and views (`"Table"`, `"View"`; `SELECT table_name, table_type FROM
<catalog>.information_schema.tables WHERE table_schema = :p0`, else `SHOW TABLES IN` without the
kind when there is no `information_schema`, as in `hive_metastore`). A lookup by name with the
kind `Database`, `Schema`, `Table` or `View` needs no query; a missing object is then reported by
the query that reads it (`TABLE_OR_VIEW_NOT_FOUND`, a `DataSource.Error`). The column list for a
folding decision is one `SELECT * … LIMIT 0` per table (manifest only), shared by the tables of a
refresh.

**SQL.** `SELECT <columns or *> FROM `catalog`.`schema`.`table` [WHERE …] [LIMIT n]`.
Identifiers are quoted with backticks (doubled inside); every literal is a named parameter
(`:p0`, sent in `parameters` with its type: `STRING`, `BOOLEAN`, `BIGINT`, `DATE`), never spliced
into the text.

**API flow.** `POST /api/2.0/sql/statements/` with `statement`, `warehouse_id`, `parameters`,
`format: "JSON_ARRAY"`, `disposition: "INLINE"` (or `"ARROW_STREAM"` and `"EXTERNAL_LINKS"`, when
external links are allowed: [databricks-results.md](databricks-results.md)), `wait_timeout: "30s"`,
`on_wait_timeout: "CONTINUE"`:

| State | Then |
|---|---|
| `PENDING`, `RUNNING` | `GET /api/2.0/sql/statements/{id}` after 0.5 s, doubling up to 5 s; past 15 min: `POST …/{id}/cancel` and an error |
| `SUCCEEDED` | rows of the first chunk from the response, then `GET …/{id}/result/chunks/{n}` while there is a `next_chunk_index`; Arrow files several at a time, by the manifest's count |
| `FAILED` | `DataSource.Error` "Databricks: `error_code`: `message`" |
| `CANCELED`, `CLOSED` | connector error |

`manifest.truncated: true` is refused (`LimitExceeded`): rows are never silently missing. HTTP
401/403 are credentials errors; 429, 500, 502, 503 and 504 and transport failures are retried 4
times (honouring `Retry-After`, at most 60 s), then fail; any other status fails with its
`error_code` and `message`. A native query that may write (its first word does not read, or it holds an `INSERT`, `UPDATE`,
`DELETE` or `MERGE`) is sent once, and its rows read one way: the API has no key by which it would know the same request. Responses are capped at 512 MiB, rows at the evaluator's `max_rows`.

**Why this API (not ODBC or Thrift).**

| | SQL Statement Execution API (chosen) | ODBC (Simba Spark / Databricks ODBC driver) | Thrift / HiveServer2 over HTTP |
|---|---|---|---|
| What it is | Documented, versioned REST + JSON over HTTPS | A native driver library loaded by the process | The binary RPC protocol drivers speak (`TCLIService`) |
| In pure Rust, static musl | Yes: an HTTPS client (ureq + rustls) and JSON | No: a C driver per platform, a driver manager, a licence to accept; nothing to link statically | Possible, but a Thrift client to generate and maintain, Arrow decoding, an undocumented-in-detail session protocol |
| Auth | Bearer token (PAT, or an OAuth access token) | Driver options | HTTP bearer header |
| Results | `JSON_ARRAY` inline (≤ 25 MiB per statement), or `ARROW_STREAM` and `JSON_ARRAY` files behind presigned links (large results) | Driver buffers | Arrow batches or row sets |
| Needs | A SQL warehouse | Cluster or warehouse | Cluster or warehouse |

The API is the only one of the three that is public, stable and implementable with the
workspace's existing dependencies. `INLINE` keeps every request on the
workspace host; `EXTERNAL_LINKS` (`external_links`, on by default on the user's computer since 2026-12-31, off in
server mode) lifts the 25 MiB cap at the price of requests to the cloud storage host named by the API, made **without** the token. Results then
come as Arrow files, read by BIcraft's own reader ([arrow.md](arrow.md)), with the values of the
JSON answers; what is asked for when, and the ways back to JSON:
[databricks-results.md](databricks-results.md).

### Types

The M type the connector gives each column, from the manifest's `type_name` (and `type_text` for
collations). This is what a query that does not convert the column loads; the queries Desktop
writes for a model then apply `Table.TransformColumnTypes`, which decides the model types
(*Result mapping*). It is aligned on what the column holds and on Desktop's model types for these
SQL types (fixed decimal only through `Currency.Type`, dates without time); it was not compared
with Desktop's own Databricks connector (no workspace was available while it was written).

| Databricks | M type | Values (`JSON_ARRAY` text) | Folded comparisons |
|---|---|---|---|
| `STRING`, `CHAR`, `VARCHAR` | `text` | as is | `=`/`<>` unless the type text has a `collate` other than `UTF8_BINARY` (`UTF8_BINARY_RTRIM` and the others: for DirectQuery's stored texts only) |
| `BOOLEAN` | `logical` | `true`/`false` | `=`/`<>` |
| `TINYINT`/`BYTE`, `SMALLINT`/`SHORT`, `INT`, `BIGINT`/`LONG` | `Int8.Type` … `Int64.Type` | decimal integers | all |
| `FLOAT` | `Single.Type` | `NaN`, `Infinity`, exponents | none |
| `DOUBLE` | `Double.Type` | same | all |
| `DECIMAL(p,s)` | `Decimal.Type`, exact decimals (> 28 digits: the double) | `-123.4500` | all |
| `DATE` | `date` | `YYYY-MM-DD` | all |
| `TIMESTAMP`, `TIMESTAMP_NTZ` | `datetime` | ISO 8601, `T` or space, fractions truncated to 100 ns, `Z` or `±hh:mm` converted to UTC (the warehouse session time zone is UTC by default) | none |
| `BINARY` | `binary` | base64 | none |
| `VOID` | `any` | null | none |
| `INTERVAL`, `ARRAY`, `MAP`, `STRUCT`, `VARIANT`, others | `text` | the text the API returns (JSON for complex types) | none |

A value that does not parse as its type is a `DataSource.Error` naming the column and row.

### Authentication

- The connector receives a **token provider**, called once, when the first request is made
  (navigation by key needs none): no request, no prompt for a table that is never read.
- The engine's provider reads the environment variable `BICRAFT_DATABRICKS_TOKEN` (a personal
  access token, or any bearer token). The CLI adds a masked prompt on an interactive console when
  the variable is unset. The MCP server reads the variable of its own process: the user sets it
  where the server is started. A command-line option for the token does not exist (`--token` is
  refused with a message); the only command parameter that takes one is `source.credentials`
  `{kind: databricks, token}` (G58, below).
- The token is sent only as `Authorization: Bearer …` to the workspace host. It is never written
  (not in the snapshot, the model, a log), never in a result, an error or `Debug` output (`Token`
  prints `Token(***)`); any server message is scrubbed of it. Errors name the host and the
  variable, not the token.
- **OAuth U2M** (user-to-machine, the browser sign-in Desktop offers) is not implemented. The
  plan: the OAuth 2.0 authorization-code flow with PKCE against the workspace's
  `/oidc/v1/authorize` and `/oidc/v1/token` endpoints, with the public `databricks-cli` client id
  and a loopback redirect, the access token kept in memory only and fed through the same token
  provider (so nothing else changes); refresh tokens would need an OS keychain, hence not stored.
  M2M (service principal client credentials) fits the same provider.
- **Get data (G58, 2026-12-10).** Home › Get data › Databricks takes the server hostname, the
  HTTP path, an optional catalog and a token. A token typed there is kept by
  `source.credentials {kind: databricks, server, token}` for that workspace host, in the
  session's memory only, and asked at each request **before** `BICRAFT_DATABRICKS_TOKEN`
  (`HostTokens`); Data source settings lists the host, takes a new token and clears it.
  `source.navigate {kind: databricks}` lists the catalogs' schemas and their tables and views
  (only the catalog named, when one is; `information_schema` left out; at most 200 listings),
  each named `catalog.schema.table`, with the navigation query
  `Source = DatabricksMultiCloud.Catalogs(host, httpPath, [Catalog=null, Database=null,
  EnableAutomaticProxyDiscovery=null])` (`Databricks.Catalogs` for an `*.azuredatabricks.net`
  host), then `<catalog>_Database`, `<schema>_Schema` and `<table>_Table` (or `_View`) steps
  `{[Name=…,Kind=…]}[Data]`, the shape the connector reads (above). The step names follow the
  Snowflake navigation; they were not compared with a query Desktop's Databricks Navigator wrote.
  Tested against the fake warehouse only.

### Snowflake

Status: implemented 2026-11-30 (G21), `crates/snowflake`, allowed by `allow_connectors:
["snowflake"]` (CLI `--allow-connector snowflake`). Sources: Snowflake's public *SQL API*
documentation (submitting statements, checking status and fetching partitions, the
`resultSetMetaData` reference and *Getting the data from the results*, bind variables), the
*Using programmatic access tokens* page, and the Power Query M reference. Tested against a local
fake of the API and once against one real trial account (below).

`Snowflake.Databases(server, warehouse [, options])`, the function Desktop writes:

- **Server**: `<account>.snowflakecomputing.com` (or `.snowflakecomputing.cn`), with or without
  `https://`, a trailing `/` or `:443`; any other host, a path or a port is refused before any
  request, so the token only ever goes to a Snowflake account host. Requests go to
  `https://<server>` only: no proxy, no redirect.
- **Warehouse**: sent as the statement's `warehouse`.
- **Options**: `Role` is sent as the statement's `role`; the others (`Implementation`,
  `CreateNavigationProperties`, timeouts, …) are accepted and not used.

**Navigation.** Databases (`Kind = "Database"`, `SHOW DATABASES`, its `name` column), schemas
(`"Schema"`, `SHOW SCHEMAS IN DATABASE`), tables and views (`"Table"`, `"View"`; `SELECT
TABLE_NAME, TABLE_TYPE FROM "<db>".INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = ?`). A lookup by
name with its kind needs no query, as for Databricks; a missing object is reported by the query
that reads it (`002003`, a `DataSource.Error`). The column list for folding is one `SELECT * …
LIMIT 0` per table.

**SQL and folding.** The same folding as Databricks (column selection, `SelectRows`
conjunctions, `FirstN`; no sort): `SELECT <columns or *> FROM "db"."schema"."table" [WHERE …]
[LIMIT n]`, identifiers in double quotes (doubled inside, so names keep their case). Text and
whole numbers are bind variables (`?`, `bindings: {"1": {"type": "TEXT"|"FIXED", "value"}}`); a
date is a `TEXT` binding read by `TO_DATE(?, 'YYYY-MM-DD')`; a logical is `TRUE`/`FALSE`. View
native query lists the bindings as `-- ?1 = value (TYPE)` lines. `Value.NativeQuery` runs in a
database or schema (*Native queries* above).

**API flow.** `POST /api/v2/statements` with `statement`, `timeout` (900 s), `warehouse`,
`role`, `bindings` and `parameters: {multi_statement_count: "1", binary_output_format: "HEX"}`,
headers `Authorization: Bearer <token>` and `X-Snowflake-Authorization-Token-Type:
PROGRAMMATIC_ACCESS_TOKEN`:

| Answer | Then |
|---|---|
| HTTP 202 (running) | `GET /api/v2/statements/{handle}` after 0.5 s, doubling up to 5 s; past 15 min: `POST …/{handle}/cancel` and an error |
| HTTP 200 | metadata and partition 0; `GET …/{handle}?partition=n` for the others (gzip-compressed bodies are decoded) |
| HTTP 422 | `DataSource.Error` "Snowflake: `code`: `message`" |
| 401, 403 | credentials error naming the variables, never the token |
| 429, 500, 502, 503, 504, transport | retried 4 times (honouring `Retry-After`, at most 60 s), then an error. A statement is sent again under its own `requestId` with `retry=true`, by which Snowflake does not run it twice |

Hostile answers: responses are capped at 512 MiB (after decompression), the row count the
metadata announces and the rows read at the evaluator's `max_rows`, partitions at 100 000; a
handle is checked before it goes into a URL; a format other than `jsonv2` is refused. A fuzz
smoke test runs truncated, flipped and random bodies through the parsers.

**Types** (from `rowType[i].type`, `precision`, `scale`, `collation`; values are text):

| Snowflake | M type | Values | Folded comparisons |
|---|---|---|---|
| `fixed`, scale 0, precision ≤ 18 | `Int64.Type` | decimal integers | all |
| other `fixed` (`NUMBER(38,0)`, the default, and fractions) | `Decimal.Type` (exact text; a Double in the model) | `-12.50` | all |
| `real` | `Double.Type` | `NaN`, `inf`, exponents | all |
| `text` | `text` | as is | `=`/`<>` unless a collation is set |
| `boolean` | `logical` | `true`/`false` | `=`/`<>` |
| `date` | `date` | days since 1970-01-01 | all |
| `time` | `time` | seconds since midnight, fraction truncated to 100 ns | none |
| `timestamp_ntz`, `timestamp_ltz` | `datetime` (LTZ in UTC) | seconds since the epoch | none |
| `timestamp_tz` | `datetimezone` | seconds since the epoch, a space, the offset in minutes plus 1440 | none |
| `binary` | `binary` | hex | none |
| `variant`, `object`, `array`, others | `text` | the JSON text | none |

The mapping follows the values; it was **not compared with Desktop's own Snowflake connector**.

**Authentication.** A programmatic access token: from `BICRAFT_SNOWFLAKE_TOKEN`, else the
file `BICRAFT_SNOWFLAKE_TOKEN_FILE` names (at most 16 KiB, trimmed); the CLI asks for it, masked,
on an interactive console. The token provider is called once, at the first request; the token is
handled as the Databricks one (never written, logged, returned or shown in `Debug`; server
messages are scrubbed of it). Not implemented: OAuth, username and password.

Or a **key pair**, as services have one (since 2027-01-01; `crates/snowflake/src/keypair.rs`; Snowflake's
documentation, *Key-pair authentication and key-pair rotation* and the SQL API's *Authenticating to the server*):
`BICRAFT_SNOWFLAKE_USER` and `BICRAFT_SNOWFLAKE_PRIVATE_KEY_FILE` where there is no token, or
`source.credentials {kind: snowflake, server, authentication: "key_pair", user, private_key_file}`. The file is the PEM of
an RSA key (`PRIVATE KEY` or `RSA PRIVATE KEY`), without a passphrase: an encrypted one is refused in words. Each
request carries a JSON Web Token signed RS256 (`X-Snowflake-Authorization-Token-Type: KEYPAIR_JWT`): `iss`
`ACCOUNT.USER.SHA256:<digest of the public key>`, `sub` `ACCOUNT.USER`, in capitals, the account without its region; it says
59 minutes and is made again after 50. Checked on a scripted server and by the signature itself, not on an account.

**Get data (G58, 2026-12-10).** Home › Get data › Snowflake takes the server (account host),
the warehouse, an optional role and database, and a token. A token typed there is kept by
`source.credentials {kind: snowflake, server, token}` for that account host, in the session's
memory only, and the connector asks for it at each request **before** the environment's token
(`HostTokens`, `with_host_tokens`); without one it falls back to `BICRAFT_SNOWFLAKE_TOKEN` as
before. Data source settings lists the host (credential kind `token`), takes a new token and
clears it. `source.navigate {kind: snowflake}` lists each database's schemas and their tables and
views (`SHOW DATABASES`, `SHOW SCHEMAS IN DATABASE`, the `INFORMATION_SCHEMA.TABLES` listing; only
the database named, when one is; `INFORMATION_SCHEMA` left out; at most 200 listings, then
`truncated`), each item named `database.schema.table` and loaded by the navigation query Desktop
writes for Snowflake (the shape `crates/snowflake/tests/sql_api.rs` loads as Desktop's navigation;
spacing inside the steps is BIcraft's):

```
let
    Source = Snowflake.Databases("<host>", "<warehouse>", [Role="<role>", Implementation="2.0"]),
    SALES_Database = Source{[Name="SALES",Kind="Database"]}[Data],
    PUBLIC_Schema = SALES_Database{[Name="PUBLIC",Kind="Schema"]}[Data],
    ORDERS_Table = PUBLIC_Schema{[Name="ORDERS",Kind="Table"]}[Data]
in
    ORDERS_Table
```

`Role` is written only when one is typed. The database typed narrows the listing only: it is not
written into the query (Desktop's own use of a database option was not observed, and the
connector does not read one). A view's last step is `<name>_View` with `Kind="View"`. Not
compared with a query Desktop's Navigator wrote; tested against the fake account only, never a
live account.

**Tested.** 9 unit tests (types, SQL, parsers, gzip, the fuzz smoke), 9 tests against the fake
(Desktop's navigation shape, polling, gzip partitions, listings, folded bound filters, every
type, SQL errors, credentials, throttling, cancel, host checks, row cap), 2 engine tests
(`model.refresh` and `query.preview` with `allow_connectors: ["snowflake"]`, a missing token).
One live test (`BICRAFT_SNOWFLAKE_LIVE_DIR`, skipped when unset) read
`SNOWFLAKE_SAMPLE_DATA.TPCH_SF1.NATION` from one trial account on 2026-11-30: 25 rows, the
column types above, a listing and two folded filters with bindings.

**Not tested or not done.** Key pair and OAuth sign-in; proxies; private link hosts (accepted by
the host check, never tried); multi-partition and gzip answers from a real account (only the
fake); `timestamp_*`, `time`, `binary` and semi-structured values from a real account; the type
mapping against Desktop's connector; `Value.NativeQuery` against a real account (only its
statement checked); sort folding.

### PostgreSQL

Status: implemented 2026-12-02 (G21), `crates/postgres` (layer L3, like `crates/sqlserver`),
allowed by `allow_connectors: ["postgresql"]` (CLI `--allow-connector postgresql`). Sources: the
PostgreSQL documentation, chapter *Frontend/Backend Protocol* (*Message Flow*, *Message Formats*,
*SASL Authentication*, *SSL Session Encryption*), the data types chapter (the text and binary forms
of each type), and the system catalogs `pg_class` and `pg_namespace`; RFC 5802 and RFC 7677
(SCRAM-SHA-256); Microsoft Learn's Power Query *PostgreSQL database* connector page for the
function, its options and what the Navigator shows; the Power Query M reference. Tested against
an in-process fake server, and once against a real PostgreSQL server (below). Desktop
2.160.1233.0's own PostgreSQL driver was pointed at the fake (2026-12-14,
[desktop-connectors.md](desktop-connectors.md)): it wrote the `PostgreSQL.Database(server,
database)` and `Source{[Schema=…,Item=…]}[Data]` steps BIcraft writes, showed `schema.table`
items and loaded `public.sales` as the table `public sales`; the fake now sends a numeric
`server_version`, answers `Describe` of a portal and a simple-query `DISCARD ALL` as that driver
needs.

`PostgreSQL.Database(server, database [, options])`, the function Desktop writes:

- **Server**: `host`, `host:port`, `[v6]:port` or a bare IPv6 address; port 5432 by default.
  The credential and privacy key is `host:port` in lower case.
- **Options**: `Query` (a SQL statement whose result is the table), `CommandTimeout` (a
  duration); `CreateNavigationProperties` and `NavigationPropertyNameGenerator` are accepted and
  not used; any other option is an error.

**Navigation.** One listing query over `pg_class` and `pg_namespace`: ordinary and partitioned
tables, foreign tables (`Kind = "Table"`), views and materialized views (`"View"`), not
partitions (`relispartition`, so PostgreSQL 10 or later), not in `information_schema` or a
`pg_*` schema, only those the user may `SELECT` (`has_table_privilege`). Each row has `Name`
(`schema.item`), `Schema` and `Item`, the fields Desktop's navigation step reads:
`Source{[Schema="public",Item="orders"]}[Data]`. The Get data Navigator writes that shape
(`source.navigate {kind: "postgresql", server, database, query?}`). A table's columns come from
describing `SELECT * FROM "schema"."item" LIMIT 0` (no rows read).

**Protocol.** Protocol 3.0 over TCP. TLS by default: an `SSLRequest`, then rustls (TLS 1.2 or
1.3) checking the server's certificate against the Mozilla roots of `webpki-roots` plus
`BICRAFT_POSTGRESQL_CA_FILE` (PEM); `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE=1` accepts any
certificate (tests, self-signed servers), `BICRAFT_POSTGRESQL_ENCRYPT=0` connects without TLS. A
server that refuses TLS is an error unless encryption is off. The startup sends `user`,
`database`, `client_encoding=UTF8`, `DateStyle=ISO, MDY`, `bytea_output=hex`,
`extra_float_digits=3` and `application_name=bicraft`; a server that does not report
`client_encoding` UTF8 is refused. A pooler that refuses a startup setting (below) is asked again
without `bytea_output` and `extra_float_digits`. Sign-in: trust, SCRAM-SHA-256 (without channel binding; the
server's signature is checked; at most 10 000 000 iterations), md5, and a cleartext password only
over TLS. Kerberos, GSSAPI, SSPI and certificate sign-in are not supported. Navigation and
`[Query=…]` statements run as simple queries (text values, the first result set); folded
`SELECT`s as extended queries (`Parse`, `Describe`, then `Bind` asking for the binary form of
every type below except `interval` and unknown types, `Execute` asking for every row), and so
does a `Value.NativeQuery` with parameters, its values bound in text format (*Native queries*). A server error
is the M error `PostgreSQL: <SQLSTATE>: <message>` (a `DataSource.Error`; class `28` is a
credentials error), catchable with `try`.

**Behind a pooler** ([PgBouncer, *Features* and `ignore_startup_parameters`](https://www.pgbouncer.org/config.html); tried with PgBouncer 1.26.2 before PostgreSQL 16, over TLS, in its `session`, `transaction`
and `statement` modes). In the last two, a connection of the server goes to somebody else after each transaction or statement, and the unnamed prepared statement with it. So a statement described is parsed again in
the message that runs it: nobody can put another in its place in between. A pooler refuses the startup settings it does not follow: they are left out then, and `extra_float_digits` is set by a statement for a server before
version 12, whose texts of doubles would lose digits. A large table read by several connections waits two seconds at most for each of the others (a pool may be smaller than what is asked), and the `statement` mode, which gives no
transaction, has it read by one.

**Connections.** BIcraft's own design (2026-12-08, `bicraft_data::pool`): the
connectors of one session share up to 4 idle connections, each kept for the server, database,
user, password and connection settings it was opened with, at most 60 s. A source gives its
connection back when its last answer was read to the end outside a transaction; one of a
`[Query=…]` source never goes back, and one stopped in the middle of an answer is dropped. Before
reuse, an idle connection must answer an empty query (`EmptyQueryResponse`, then
`ReadyForQuery` outside a transaction), else it is closed and another one opens. A DirectQuery
visual's evaluations (the query's columns, a dimension's key check, whether the grouping folds,
the grouped query) used to open a connection each, about ten at 50 ms each on a local
PostgreSQL 18; they now sign in once. The check waits at most 5 s for each read and write
(`bicraft_data::pool::CHECK_TIMEOUT`, set on the socket), not the command timeout (10 minutes
by default): it is a round trip of a few bytes, which a server that answers at all sends back
well within 5 s, even across continents or under load, while a server that stopped answering
without closing the connection (a dropped route, a stalled host) now costs a visual 5 s instead
of stalling it until the command timeout. The command timeout is set back after a check that
succeeds; a connection whose check fails or times out is closed and another one opens. Tested
against the scripted server with a check it never answers
(`a_silent_pooled_connection_is_replaced_within_the_check_bound`, in each connector).

**A table described once for a question** (2026-12-30, G1261; BIcraft's own design, `bicraft_data::told`). Each evaluation of a
DirectQuery question opens a source of its own, which listed the database's tables and asked for the columns of the table it reads
(`SELECT * FROM … LIMIT 0`, described). The sources of one question now share what the server said: one command, one page's
snapshot. The next question asks again, so a table that another program changed is seen as before. The answers are kept by server,
database, account, settings and native query; an error is not kept, and two sources that ask at once send one statement. For
PostgreSQL's protocol (Amazon Redshift, Vertica and Data Virtuality with it), MySQL, MariaDB, SQL Server and the SQL endpoints of Fabric and Synapse, ClickHouse, Trino, Db2, Informix, SAP HANA, Oracle, Exasol, Spark, Hive and Impala, Snowflake, Databricks, BigQuery, Amazon
Athena and Azure Data Explorer; a refresh, the query editor and the other connectors ask as they did.

**Large tables by several connections** (2026-12-26, G854; PostgreSQL documentation, *System Columns*, *TID Scan* in the release
notes of version 14, *Snapshot Synchronization Functions*, `SET TRANSACTION SNAPSHOT`). A load that reads a table whole, or some of
its columns, reads it by up to four connections (as many as the machine has processors) when the table has 32 MB or more in its own pages (`pg_class.relpages`, or
`pg_relation_size` where the catalogue never counted them). The first connection opens a `REPEATABLE READ, READ ONLY` transaction and exports its snapshot; the
others import it, so **all read the table as it was at one moment**. Each takes the next range of 4,096 pages
(`WHERE ctid >= '(a,0)'::tid AND ctid < '(b,0)'::tid`, the last one without an end) and decodes its own rows; the rows
are handed over in the order of the pages. Only ordinary tables and materialized views stored by `heap`, without inheriting tables, on a server of
version 14 or later (an older one would read the whole table for each range; to name every row it may hold, `ctid = ANY (…)`, takes version 12 more than five times as long for each page, which four connections do not win back). A grouping, sort, limit or join, Amazon Redshift, Vertica
and Data Virtuality are read by one connection, as before; filters, partitioned tables, views and native queries: next paragraph. When the server refuses the transaction, the snapshot or `ctid` (some poolers and
servers that only speak the protocol), one connection reads the table; when it refuses more connections, those it gave do. Tables loaded together
open at most six connections beside the first one of each. The command timeout is that of the whole read. Several connections do
not change how much is read, only how soon: the server works for up to four sessions at once meanwhile.

**Filtered and partitioned tables, views and native queries by several connections** (2026-12-29, G854; PostgreSQL documentation, *Table
Partitioning*, `pg_inherits`, *System Information Functions* (`pg_get_viewdef`), *EXPLAIN*, *Function Volatility Categories*). A statement that gives the rows of one
table one by one, `SELECT … FROM table [alias] [WHERE …]`, whoever wrote it, is asked of one range of pages at a time by the same connections and in the same
snapshot (`crates/postgres/src/{simple,parts}.rs`). In the transaction, BIcraft asks what the name is, a view being followed to the table under it by its definition;
then how the server would read the rows. They are shared out when every table the filter leaves is read whole (`Seq Scan`), these tables have 32 MB together, and nothing
else is done (`Append`, `Gather`). The rows come table after table in the order of the partitions' bounds.
**One connection reads the rest, as before**: a filter that an index answers; a join, a grouping, `DISTINCT`, a limit, a query in the query, `WITH`; a statement that
names the time, the user or a function that is volatile, not the server's own and only stable, or unknown; a parameter; a text with escapes or between
dollars; a table with row security, which a view's owner may pass and its reader not; a partition that is a foreign table or not a `heap`. Nothing was read by then, and
the same connection goes on.

**The other databases: one connection** (2026-12-29, G854, G1138). MySQL has no way to give two connections one snapshot: `START TRANSACTION WITH CONSISTENT SNAPSHOT` makes
one for its own connection (MySQL reference manual, *START TRANSACTION*), and two are the same only behind a lock on the table, which a report does not take from those who
write. MariaDB says the place in the binary log each was made at (`binlog_snapshot_position`), but not whether the log leaves some changes out. SQL Server's snapshot isolation is each session's own, and off unless a database
allows it. Two connections could each have half of a change there, so one reads. Decoding on several threads was tried and left out: a server's one connection gives its rows no faster than BIcraft
takes them (MySQL 8.0, MariaDB 10.11), and handing SQL Server's values from thread to thread costs more than it saves. The answer of SQL Server was held whole before the load had its first row: it is handed over
as it comes.

**A type step at the end of the query** (2026-12-26, G855; every connector). `Table.TransformColumnTypes(table, …)` as the query's last step, over a table
navigated to and at most columns chosen or removed and rows selected, is read by chunks as the table alone is, and each value goes through the step's conversion: same values, types, error values and errors as
the evaluator's. Blanks, and numbers of at most four decimals that become `Currency.Type`, need none. Anything else is evaluated as before.

**Hostile answers.** A message is at most 512 MiB and a value 256 MiB; every length is checked
before it is used; a result over the evaluator's `max_rows` is an error (the rows are counted as they
arrive; `Execute` asks for every row so that PostgreSQL may plan the query in parallel). Data
rows are decoded in place from one reused message buffer, the framing of a row checked before
its values; an answer out of order, a truncated message or an
unknown message type ends the connection with an error; after anything but a server error the
connection is dropped, never reused. The fuzz smoke test `pg_messages` ([checks.md](../dev/checks.md#fuzzing))
runs truncated, flipped and random messages through the parser and the decoders.

**Types** (by type OID; text and binary forms decode to the same value):

| PostgreSQL | M type | Folded comparisons |
|---|---|---|
| `boolean` | `logical` | `=`/`<>` |
| `smallint`, `integer`, `bigint`, `oid` | `Int16.Type`, `Int32.Type`, `Int64.Type` | all |
| `real` | `Single.Type` | none (single precision) |
| `double precision` | `Double.Type` | all |
| `numeric` | `Decimal.Type` (the exact text, `NaN` and infinities kept) | all |
| `text`, `varchar` | `text` | `=`/`<>`, under `COLLATE "C"` (byte equality, as M) |
| `character(n)` | `text` (padded) | none, except as a DirectQuery stored text |
| `date` | `date` | all (`make_date(y, m, d)`) |
| `time` | `time` | none |
| `timestamp` | `datetime` | none |
| `timestamptz` | `datetimezone`, in UTC | none |
| `bytea` | `binary` | none |
| `uuid`, `json`, `jsonb`, `name`, `interval`, arrays, enums, others | `text` (the server's text form; `uuid` and `jsonb` read from binary give the same text) | none |

The mapping follows the values; it was **not compared with Desktop's own PostgreSQL connector**.

**SQL and folding.** Selection, removal, filters, lists (`IN`), `Table.FirstN` (`LIMIT n`),
sorts (`ASC NULLS FIRST`, `DESC NULLS LAST`, M's order of nulls), groups (integer sums as
`CAST(SUM(x) AS bigint)`, `COUNT`) and left joins fold, with the rules of *Query folding*.
DirectQuery tables read through the same folding (a visual's filters, and its `GROUP BY` for
simple aggregates).
Identifiers are in double quotes (doubled inside); constants are literals: text `'…'` (or
`E'…'` when it holds a backslash, so the text is the same whatever
`standard_conforming_strings` says; a NUL character is refused), `TRUE`/`FALSE`, whole numbers,
`make_date`. View native query shows that `SELECT`, or the `[Query=…]` text as written.
`Value.NativeQuery` runs on the database (*Native queries* above). A text column of a nondeterministic
collation (`pg_collation.collisdeterministic`, created on purpose) is grouped, joined and compared
by it at the source: the listing query names such columns by their numbers (`attnum`), M's steps on
them are not folded and DirectQuery writes `COLLATE "C"` on them (2026-12-24; run with an ICU
collation of level 2 on PostgreSQL 16.16). A server that refuses that part of the listing is asked it without; the
columns of a native query are not known to have one.

**Credentials.** `source.credentials {kind: "postgresql", server, user, password}` (or `clear`)
keeps a user name and password per server in the session's memory only; without one,
`BICRAFT_POSTGRESQL_USER` and `BICRAFT_POSTGRESQL_PASSWORD`. The password is never written,
logged, returned, shown in `Debug` or put in an error. `source.settings` lists the server with
the credential kind `database`; `source.privacy {kind: "postgresql"}` sets its level, and the
firewall treats it as a source of kind `postgresql` named by its server text as written.

**A statement given up** (2026-12-29, G1096). When whoever asked leaves (a cancelled visual, a command whose time is over), the server is sent a `CancelRequest` with the
process and the secret of its `BackendKeyData`, on a connection of its own (PostgreSQL's documentation, "Canceling Requests in Progress"), and the connection is closed. A request
that arrives before the statement has begun is passed over, so it is sent again, four times at most, until the server says something. The secret is never shown.

**Tested.** Unit tests (messages, SCRAM with RFC 7677's vector, md5, numerics, dates, SQL), 8
tests against the fake server (Desktop's navigation shape loaded with binary values, one folded
`SELECT` for the common steps, navigation and `[Query=…]`, every sign-in method, refused
sign-ins and connections, server errors as M errors, row caps and hostile answers; since
2026-12-08 also `sources_sharing_a_pool_sign_in_once`), the fuzz
smoke test, 3 engine tests (credentials, Navigator, preview, load, refresh, folding
indicators, native query, privacy, refusals), one DirectQuery test (grouped visuals give the
values of the rows) and one Get data UI test. The opt-in live test `real_server_opt_in` in
`crates/postgres/tests/fake_pg.rs` runs when `BICRAFT_POSTGRESQL_TEST_SERVER` is set (with
`BICRAFT_POSTGRESQL_USER`, `BICRAFT_POSTGRESQL_PASSWORD`, optionally
`BICRAFT_POSTGRESQL_TEST_DATABASE`, default `postgres`, and the TLS variables above): it creates
and drops `public.bicraft_live_types`, compares the text and binary decoding of every type above,
and runs folded M. Run once on 2026-12-02 against PostgreSQL 18.6 (Ubuntu's package, a local test cluster with
its self-signed certificate, `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE=1`): TLS, SCRAM-SHA-256
sign-in, 23 columns of the types above equal in text and binary form, a folded filter on an
integer, a non-ASCII text and a date, passed.

**Not tested or not done.** SASLprep of passwords (a non-ASCII password the server normalises
may not match), channel binding (`SCRAM-SHA-256-PLUS`), Kerberos, GSSAPI, certificate sign-in,
connection options beyond the variables above, `Value.NativeQuery` parameters, `PostgreSQL.Database`
without a database, error texts and the type mapping against Desktop's connector, navigation on
servers older than PostgreSQL 10.

#### Azure Database for PostgreSQL (2026-12-12, G21)

Source: Microsoft Learn, Power Query connector page "Azure Database for PostgreSQL"
(`power-query/connectors/azure-database-postgresql`): the connector's function is
`AzurePostgreSQL.Database(server, database)`, with Basic, Microsoft Entra ID and service principal
sign-in; Azure's PostgreSQL documentation gives the server form
`<name>.postgres.database.azure.com` and says the service takes encrypted connections by default.
BIcraft runs `AzurePostgreSQL.Database` through the PostgreSQL connector exactly as
`PostgreSQL.Database` (same navigation, folding, credentials of kind `postgresql`, privacy kind
`postgresql`, `allow_connectors: ["postgresql"]`), with one difference: an Azure server, named by
that function or by a host under `.postgres.database.azure.com` (or the US Government and China
clouds' `.postgres.database.usgovcloudapi.net`, `.postgres.database.chinacloudapi.cn`), is refused
before any connection when `BICRAFT_POSTGRESQL_ENCRYPT=0` turned TLS off ("… takes encrypted
connections only"), so no password, hash or login goes out in clear. A user name of the
`user@server` form goes as typed in the startup message. A Microsoft Entra sign-in is the Entra
user or group and an access token as the password: the server asks for a clear-text password,
which BIcraft sends inside TLS only; `source.credentials` and the gallery take passwords up to
16,384 characters for it. Get data's *Azure Database for PostgreSQL* entry writes the function's
navigation query (`source.navigate {kind: azure_postgresql}`, no SQL statement: Learn names
no native-query option for it). **No real Azure server was tried**: tested against the fake server
(`azure_servers_run_over_tls_only` in `crates/postgres/tests/fake_pg.rs`,
`the_azure_postgresql_entry_writes_its_function_and_loads_rows` in `crates/ui`). Not done:
service principal sign-in and getting the Entra token (the user pastes one), Desktop's own Navigator
for this connector not compared.

#### Azure HorizonDB (2026-12-15, G21)

Sources: Microsoft Learn, Power Query connector page "Azure HorizonDB Database"
(`power-query/connectors/azure-horizondb`, read 2026-12-15): generally available for Power BI
semantic models (Import only), data source kind `AzureHorizonDB`, the function
`AzureHorizonDB.Database(server, database [, options])` with one documented option,
`CommandTimeout` (a duration), and Basic, Microsoft Entra ID and service principal sign-in.
Microsoft Learn's Azure HorizonDB documentation (`azure/horizondb/`: overview, "TLS in Azure
HorizonDB", "SCRAM authentication", "Public access and private endpoints", "Microsoft Entra
authentication"): a PostgreSQL-compatible service on TCP port 5432, endpoints named
`<cluster>.rw.<cluster id>.<region>.horizondb.azure.com`, TLS 1.2 or 1.3 required on every
connection, passwords checked with SCRAM-SHA-256, a Microsoft Entra access token taken in place of
the password.

BIcraft runs `AzureHorizonDB.Database` through the PostgreSQL connector as `PostgreSQL.Database`
(same navigation, folding and type mapping; credentials and privacy kind `postgresql`,
`allow_connectors: ["postgresql"]`), with these differences:

- **TLS required**: a HorizonDB server, named by the function or by a host under
  `.horizondb.azure.com` (even through `PostgreSQL.Database`), is refused before any connection
  when `BICRAFT_POSTGRESQL_ENCRYPT=0` turned TLS off ("… takes encrypted connections only").
- **Options**: `CommandTimeout` alone; any other option (PostgreSQL's `Query`,
  `CreateNavigationProperties`) is an error naming it, since Learn documents none.
- **Sign-in**: a user name and password (SCRAM-SHA-256 inside TLS), or an Entra user and an access
  token as the password (up to 16,384 characters, as for Azure Database for PostgreSQL); service
  principal sign-in and getting the token are not done (the user pastes one).

Learn does not describe the Navigator; BIcraft writes PostgreSQL's
(`Source{[Schema=…,Item=…]}[Data]`), the shape of Microsoft's other PostgreSQL connectors, not
compared with Desktop. Get data's *Azure HorizonDB* entry writes it (`source.navigate {kind:
azure_horizondb}`, no SQL statement). **No real HorizonDB cluster was tried**: tested against the
fake PostgreSQL server only (`azure_horizondb_runs_as_postgresql_over_tls_only` in
`crates/postgres/tests/fake_pg.rs`, `the_azure_horizondb_entry_writes_its_function_and_loads_rows`
in `crates/ui`); the catalog, the folded SQL and the types are PostgreSQL's, unchecked against the
service.

#### Amazon Redshift (2026-12-12, G21)

Sources: Microsoft Learn, Power Query connector page "Amazon Redshift"
(`power-query/connectors/amazon-redshift`, updated 2026-12-02): the function is
`AmazonRedshift.Database(server, database [, options])` with the options `ProviderName` (Microsoft
Entra sign-in), `BatchSize` and `Implementation` (`null` or `"2.0"`); its sample writes
`AmazonRedshift.Database(server, "dev", [Implementation="2.0"])`, then a step named by the schema,
`Source{[Name="northwind"]}[Data]`, and one named by the table with `1` appended,
`northwind{[Name="orders"]}[Data]`; servers are written `host:port` with port 5439. AWS's Amazon
Redshift documentation: its SQL reference (the PostgreSQL features and functions Redshift does not
support, the `COLLATE` function, `ORDER BY … NULLS FIRST | LAST`, date literals, `CHR`,
`SVV_TABLES`), and its management guide on SSL (a cluster accepts connections with or without SSL
unless `require_SSL` is set).

BIcraft runs `AmazonRedshift.Database` through the PostgreSQL connector (Redshift speaks the
PostgreSQL protocol), with the credentials of kind `postgresql`, privacy kind `postgresql` and
`allow_connectors: ["postgresql"]`, and these differences:

- **Server and port**: port 5439 when none is given; a host under `.redshift.amazonaws.com` or
  `.redshift-serverless.amazonaws.com` (and their `.cn` forms) also keys credentials with 5439.
- **TLS required**: a Redshift server, named by the function or by such a host (even through
  `PostgreSQL.Database`), is refused before any connection when `BICRAFT_POSTGRESQL_ENCRYPT=0`
  turned TLS off. AWS accepts plain connections by default; BIcraft's own choice is that no
  password or hash crosses the network in clear.
- **Options**: `Implementation` (`null` or `"2.0"`) and `BatchSize` change nothing in the rows read
  and are accepted; `ProviderName` and any other option (PostgreSQL's `Query` too) are errors.
  A SQL statement goes through `Value.NativeQuery` on the database.
- **Navigation**: the root lists the schemas (`Kind` `Schema`), a schema its tables and views
  (`Kind` `Table` or `View`), each row keyed by `Name` alone, as Learn's sample navigates. The
  listing reads `SVV_TABLES` of the current database (base tables, views and external tables)
  outside `information_schema` and the `pg_` schemas, not `pg_class` (whose PostgreSQL 10
  columns, such as `relispartition`, Redshift lacks). Learn says Desktop's Navigator also shows
  system tables and views; BIcraft leaves them out.
- **Folded SQL** (`sql::select_redshift`): a date is `CAST('yyyy-mm-dd' AS DATE)` (no
  `make_date`); text compares through `COLLATE(column, 'case_sensitive')` (Redshift has no
  `COLLATE "C"` clause), so a case-insensitive database still compares as M does; a backslash in
  text is written `CHR(92)` between quoted parts, because whether Redshift takes `\` as an escape
  in a literal is not documented (and `E'…'` neither). Sorts, row limits, groupings with sums,
  counts, minimums, maximums (text keys of groups and joins under the same `COLLATE`) and row expressions (`CASE`, `COALESCE`, `NULLIF`, `FLOOR`, `ABS`,
  `SIGN`, casts to `bigint` and `double precision`) and left joins fold as for PostgreSQL, so
  DirectQuery tables get the grouped query: none of those constructs is on AWS's list of
  unsupported PostgreSQL features or functions, though no page documents each one.
- **Protocol**: no `bytea_output` in the startup message (Redshift has no `bytea`), and every
  result value asked for in text format (binary results are not documented for Redshift).
- **Foreign keys**: none read (`Tables.GetRelationships` gives nothing): PostgreSQL's catalog
  query unnests key arrays, which Redshift's SQL lacks.

Get data's *Amazon Redshift* entry writes the navigation query (`source.navigate {kind:
amazon_redshift}`, no SQL statement). Desktop 2.160.1233.0's own Redshift driver did not get
past the fake (2026-12-14, [desktop-connectors.md](desktop-connectors.md)): it requires TLS and
rejects the fake's test certificate, so what its Navigator writes was not seen. **No real
Redshift was available**: tested against the fake
PostgreSQL server only (`amazon_redshift_runs_over_tls_in_its_dialect` in
`crates/postgres/tests/fake_pg.rs`, `the_amazon_redshift_entry_writes_its_function_and_loads_rows`
in `crates/ui`), so the catalog query, the dialect choices and the type mapping (Redshift's
`SUPER`, `GEOMETRY`, `VARBYTE`, `TIMETZ` types never seen) are unchecked against Redshift, and
Desktop's Navigator for this connector was not compared. Not done: IAM and Microsoft Entra sign-in
(`ProviderName`), a SQL statement in Get data, the system tables in the Navigator.

### MySQL

Status: implemented 2026-12-02 (G21), `crates/mysql` (layer L3), allowed by
`allow_connectors: ["mysql"]` (CLI `--allow-connector mysql`). `MySQL.Database(server, database
[, options])` over MySQL's client/server protocol with TLS: its options, navigation, sign-in
methods, type mapping, folding, credentials and tests are in [mysql.md](mysql.md).
SingleStore's `SingleStoreODBC.Contents(server, database)` (2026-12-15) runs through the same
connector: SingleStore documents its wire compatibility with MySQL ([mysql.md](mysql.md),
*SingleStore*, with its sources).

**Wire-compatible connectors not run (2026-12-15).** Of the Get data connectors whose database
might speak a protocol BIcraft has a client for, these stay refused: Denodo (`Denodo.Contents`:
Denodo's public pages say only that its ODBC driver "is based on the ODBC PostgreSQL driver"; its
catalog queries, sign-in methods, port and SQL over that interface are not documented publicly,
so a client over `crates/postgres` would guess them), Data Virtuality LDW
(`DataVirtuality.Database`, now CData Virtuality: Learn and the vendor's pages name a proprietary
ODBC driver on ports 35432 and 35433 and no PostgreSQL protocol), and CockroachDB, TiDB, YugabyteDB
and the other PostgreSQL- or MySQL-compatible databases that have no connector of their own on
Learn's connector list (read 2026-12-15): there is no function to add for them.

**Connections.** BIcraft's own design (2026-12-08, `bicraft_data::pool`, the shape of
PostgreSQL's above): the connectors of one session share up to 4 idle connections, each kept for
the server, database, user, password and connection settings it was opened with, at most 60 s.
A source gives its connection back when its last answer was read to the end without an error and
the final `OK_Packet` or `EOF_Packet` says no transaction is open (`SERVER_STATUS_IN_TRANS`
clear); one of a `[Query=…]` source never goes back, and one stopped in the middle of an answer
or left after a server error is dropped. Before reuse, an idle connection must answer
`COM_PING` with an `OK_Packet` outside a transaction within the same 5 s bound, else it is
closed and another one opens.
A DirectQuery visual's evaluations (the query's columns, a dimension's key check, whether the
grouping folds, the grouped query) used to open a connection each, about ten; they now sign in
once. SQL Server does the same ([tds.md](tds.md) "Connection").

### IBM Db2

Status: implemented 2026-12-11 (G21), `crates/db2` (layer L3), allowed by
`allow_connectors: ["db2"]` (CLI `--allow-connector db2`). `DB2.Database(server, database
[, options])` over DRDA with TLS: its options, navigation, connection flows, type mapping,
folding, credentials and tests are in [db2.md](db2.md). No real Db2 server has been reached yet:
it is tested against a scripted DRDA server of our own only.

### MariaDB

Status: implemented 2026-12-13 (G21), over `crates/mysql`'s client, allowed by
`allow_connectors: ["mariadb"]` (CLI `--allow-connector mariadb`). `MariaDB.Contents(server[;database]
[, database [, CreateNavigationProperties]])`, navigated by `Name` and `Kind` (the databases first
when none is named), with MySQL's SQL and credentials of kind `mariadb`: [mysql.md](mysql.md)
*MariaDB*. No real MariaDB server has been reached: it is tested against the fake MySQL server's
MariaDB mode only.

### Vertica

Status: implemented 2026-12-13 (G21), over `crates/postgres`'s client in its Vertica mode, allowed by
`allow_connectors: ["vertica"]` (CLI `--allow-connector vertica`). `Vertica.Database(server, database
[, [ConnectionTimeout, CommandTimeout]])`, navigated by schema then table (`Name` and `Kind`), with
Vertica's startup, sign-in and row description, simple queries, the PostgreSQL dialect where Vertica's
SQL agrees and credentials of kind `vertica`: [vertica.md](vertica.md). No real Vertica server has
been reached: it is tested against the fake PostgreSQL server's Vertica mode only.

### Data Virtuality LDW

Status: implemented 2026-12-17 (G21), over `crates/postgres`'s client in its Data Virtuality mode,
allowed by `allow_connectors: ["datavirtuality"]` (CLI `--allow-connector datavirtuality`).
`DataVirtuality.Database(server, database [, options])` (default port 35433, an empty options
record only), navigated by schema then table (`Name` and `Kind`), with simple queries, column picks
and number, date and logical filters folded, text comparisons, sorts, groupings and joins run
locally, and credentials of kind `datavirtuality`: [data-virtuality.md](data-virtuality.md). No real
Data Virtuality server has been reached: it is tested against the fake PostgreSQL server only.

### ClickHouse

Status: implemented 2026-12-13 (G21), in `crates/clickhouse`, allowed by `allow_connectors:
["clickhouse"]` (CLI `--allow-connector clickhouse`). `ClickHouse.Database(server, port [, database
[, options]])` over ClickHouse's HTTP interface (HTTPS by default), navigated by database then table
(`Name` and `Kind`), with ClickHouse's SQL for folded and grouped queries and credentials of kind
`clickhouse`: [clickhouse.md](clickhouse.md). No real ClickHouse server has been reached: it is
tested against the fake HTTP server of `crates/clickhouse/src/fake.rs` only.

### Google BigQuery

Status: implemented 2026-12-14 (G21), in `crates/bigquery`, allowed by `allow_connectors:
["bigquery"]` (CLI `--allow-connector bigquery`). `GoogleBigQuery.Database([options])` over
BigQuery's REST API v2 with an OAuth access token, navigated by project, dataset (`Kind =
"Schema"`) then table or view, with GoogleSQL for folded and grouped queries, queries run in the
billing project and credentials of kind `bigquery` (one source, `GoogleBigQuery`):
[bigquery.md](bigquery.md). Real BigQuery has not been reached: it is tested against the fake REST
server of `crates/bigquery/src/fake.rs` only; `BICRAFT_BIGQUERY_API_ROOT` points the client at it
(or at a private endpoint).

### Salesforce Objects and Salesforce Reports

Status: implemented 2026-12-15 (G21), in `crates/salesforce`, allowed by `allow_connectors:
["salesforce"]` (CLI `--allow-connector salesforce`). `Salesforce.Data([loginUrl, options])` lists
an org's queryable objects by API name and reads each through SOQL, page by page;
`Salesforce.Reports([loginUrl, options])` lists its reports by name and runs each (tabular reports,
their detail rows); both over Salesforce's REST API with an OAuth access token entered, from
`source.sign_in {kind: salesforce}` or `BICRAFT_SALESFORCE_TOKEN`. Credentials, privacy levels and
Data source settings are keyed by the login URL (kind `salesforce`, production's
`https://login.salesforce.com` when the call names none): [salesforce.md](salesforce.md). No real
org has been reached: it is tested against the fake server of `crates/salesforce/src/fake.rs` only.

### Azure Data Explorer (Kusto)

Status: implemented 2026-12-14 (G21), in `crates/kusto`, allowed by `allow_connectors: ["kusto"]`
(CLI `--allow-connector kusto`). `AzureDataExplorer.Contents(cluster [, database [, tableOrQuery [,
options]]])`, `AzureDataExplorer.Databases(cluster [, options])` and the older `Kusto.*` names over
the Kusto REST API (HTTPS by default), navigated by database then table (`Name`), with KQL for
folded and grouped queries and a Microsoft Entra access token (entered, from BIcraft's own sign-in,
or `BICRAFT_KUSTO_TOKEN`): [kusto.md](kusto.md). No real cluster has been reached: it is tested
against the fake Kusto REST server of `crates/kusto/src/fake.rs` only.

### SQL Server Analysis Services

Status: implemented 2026-12-15 (G21), import mode with a statement, and a database's cubes since
2026-12-17, in `crates/xmla`, allowed
by `allow_connectors: ["analysisservices"]` (CLI `--allow-connector analysisservices`).
`AnalysisServices.Database(server, database, [Query = "…"])` runs the DAX or MDX statement and
`AnalysisServices.Databases(server)` lists the databases, over XML for Analysis ([MS-SSAS]) sent to
the URL of `msmdpump.dll`, with Basic sign-in, an access token or anonymous access over HTTPS:
[xmla.md](xmla.md). Without `Query`, a database is a navigation table of its cubes and their
perspectives, whose views `Cube.Transform`, `Cube.AddAndExpandDimensionColumn`,
`Cube.AddMeasureColumn` and `Cube.CollapseAndRemoveColumns` choose, each view one MDX query, a
filter on its attribute columns folded ([xmla.md](xmla.md#cubes)). Two levels of one hierarchy in a
view, the other cube functions, Azure Analysis Services and Windows sign-in are not supported. No real server has been reached: it is tested against the fake
endpoint of `crates/xmla/src/fake.rs` only.

### Azure Blob Storage, Data Lake Storage Gen2, Table Storage and HDInsight (HDFS)

Status: implemented 2026-12-14 (G21), in `crates/azstorage`, allowed by `allow_connectors:
["azurestorage"]` (CLI `--allow-connector azurestorage`). `AzureStorage.Blobs(account [, options])`
gives the account's containers (`Name`, `Data`), each container's `Data` its blobs as a files
table (`Content`, `Name`, `Extension`, `Date accessed`, `Date modified`, `Date created`,
`Attributes`, `Folder Path`); `AzureStorage.DataLake(url [, options])` the files under a Data Lake
folder, flat or with `HierarchicalNavigation`; `AzureStorage.BlobContents` and
`AzureStorage.DataLakeContents` one file's bytes. Requests carry a Shared Key signature (the
account key), a Microsoft Entra access token (entered, or BIcraft's own sign-in), or nothing:
[azure-storage.md](azure-storage.md). No real account has been reached: it is tested against the
fake storage server of `crates/azstorage/src/fake.rs` only. Since 2026-12-15
`AzureStorage.Tables(account [, options])` gives the account's tables (`Name`, `Data`), each
table's entities as `PartitionKey`, `RowKey`, `Timestamp` and `Content` (a record of the other
properties, typed by their `odata.type` annotations), with the account key or a token only; and
`HdInsight.Containers`, `HdInsight.Contents` and `HdInsight.Files` list an HDInsight cluster's
storage account as `AzureStorage.Blobs` does, with the account key or anonymously.

### Azure Cosmos DB

Status: implemented 2026-12-15 (G21), in `crates/cosmosdb`, allowed by `allow_connectors:
["cosmosdb"]` (CLI `--allow-connector cosmosdb`). `DocumentDB.Contents(url [, database,
collection, options])` (Desktop's Azure Cosmos DB v1 connector) gives the account's databases
(`id`, `Collections`), a database's collections (`db_id`, `id`, `Documents`) and a collection's
documents (`Document`, one record each) over the REST API of the SQL API, signed with the account
key: [cosmosdb.md](cosmosdb.md). The column names are BIcraft's own, not compared with Desktop; no
real account has been reached: it is tested against the fake server of
`crates/cosmosdb/src/fake.rs` only. The v2 connector (`CosmosDB.Contents(host [, options])`, 2026-12-15)
lists databases then containers and reads a container's scalar top-level properties as columns,
inferred from its first 1000 documents, the same fake server only: [cosmosdb.md](cosmosdb.md).

### Azure Resource Graph

Status: implemented 2026-12-15 (G21), in `crates/resourcegraph`, allowed by `allow_connectors:
["resourcegraph"]` (CLI `--allow-connector resourcegraph`). `AzureResourceGraph.Query(query [,
scope, subscription, managementGroup, options])` runs a Resource Graph query over the tenant, the
subscriptions or the management groups the call names, with a Microsoft Entra token for Azure
Resource Manager; `resultTruncated = false` follows the skip tokens to the last page, otherwise the
first 1000 records load: [resource-graph.md](resource-graph.md). The column types come from the
answer and are not compared with Desktop; no real tenant has been reached: it is tested against
the fake server of `crates/resourcegraph/src/fake.rs` only.

### Azure Cost Management

Status: implemented 2026-12-17 (G21), in `crates/resourcegraph` (module `cost`), allowed by
`allow_connectors: ["costmanagement"]`. `AzureCostManagement.Tables(scope, scopeValue,
numberOfMonths [, options])` lists the tables of an EA enrollment or an MCA billing account or
billing profile, each read from the Microsoft.Consumption REST API with the Resource Graph
connector's token: [cost-management.md](cost-management.md). Usage details, Usage details
amortized, Price sheets and RI charges do not run yet; no real billing account has been reached:
it is tested against the fake server of `crates/resourcegraph/src/fake/cost.rs` only.

### Azure Synapse Analytics workspace

Status: implemented 2026-12-17 (G21), in `crates/sqlserver` (module `synapse`), allowed by
`allow_connectors: ["synapse"]`. `Synapse.Contents(option?)` lists the workspaces, their SQL pools
and a pool's databases through Azure Resource Manager and TDS, then reads a database's tables as
`Sql.Database` does: [synapse-workspace.md](synapse-workspace.md). No Get data entry yet; no real
tenant has been reached: it is tested against the fake servers of `crates/sqlserver/src/fake_fabric.rs`
and `crates/sqlserver/src/fake.rs` only.

### Active Directory

Status: implemented 2026-12-15 (G21), in `crates/ldap`, allowed by `allow_connectors:
["activedirectory"]` (CLI `--allow-connector activedirectory`). `ActiveDirectory.Domains(domain)`
lists the forest's domains, each domain's object categories and each category's objects over LDAP
v3 (LDAPS or StartTLS, a simple bind with a user name and password, paged searches):
[active-directory.md](active-directory.md). The table shape is BIcraft's own, not compared with
Desktop; no real domain controller has been reached: it is tested against the fake server of
`crates/ldap/src/fake.rs` only.

### Amazon S3

Status: implemented 2026-12-15 (G21), in `crates/amazons3` (signatures by `crates/sigv4`), allowed by
`allow_connectors: ["amazons3"]` (CLI `--allow-connector amazons3`). `AmazonS3.Storage([url,
roleArn, options])` gives the buckets of the access key (`Name`, `Data`) when the URL is blank, or
one folder level of a bucket (`Content`, `Name`, `Extension`, the dates, `Attributes`,
`Folder Path`; folders first) over S3's REST API, each request signed with AWS Signature Version 4:
[amazon-s3.md](amazon-s3.md). The folder shape is BIcraft's own, not compared with Power BI;
`roleArn` (Microsoft Entra ID) is refused; no real bucket has been reached: it is tested against
the fake server of `crates/amazons3/src/fake.rs` only.

### Amazon Athena

Status: implemented 2026-12-16 (G21), in `crates/athena` (signatures by `crates/sigv4`), allowed by
`allow_connectors: ["amazonathena"]` (CLI `--allow-connector amazonathena`).
`AmazonAthena.Databases(DSN, role [, options])` reads the DSN's settings (`odbc.ini` or the
registry; no ODBC driver is loaded), lists catalogs, databases, then tables and views, and reads a
table with a `SELECT` started, polled and read page by page over Athena's public API, each request
signed with AWS Signature Version 4: [amazon-athena.md](amazon-athena.md). The navigation shape is
BIcraft's own, not compared with Power BI; `role` (Microsoft Entra ID) is refused; real Athena has
not been reached: it is tested against the fake server of `crates/athena/src/fake.rs` only.

### Delta Sharing

Status: implemented 2026-12-16 (G21), in `crates/deltasharing`, allowed by
`allow_connectors: ["deltasharing"]` (CLI `--allow-connector deltasharing`).
`DeltaSharing.Contents(host, [rowLimitHint])` gives the server's shares, then their schemas and
tables (kinds `Share`, `Schema`, `Table`), over the open Delta Sharing REST protocol with a bearer
token; a table is read by its query (`limitHint`, the row limit, 1,000,000 by default) and the
pre-signed Parquet files it names, partition values added as columns:
[delta-sharing.md](delta-sharing.md). OIDC, the change data feed, deletion vectors and
Delta-format answers, predicate hints and table versions are refused by name. The navigation kinds
are BIcraft's own, not compared with Power BI; no real sharing server has been reached: it is
tested against the fake server of `crates/deltasharing/src/fake.rs` only.

### OpenSearch Project and Amazon OpenSearch Service

Status: implemented 2026-12-16 (G21), in `crates/opensearch` (Amazon's signatures by
`crates/sigv4`), allowed by `allow_connectors: ["opensearch"]` (CLI `--allow-connector
opensearch`). `OpenSearchProject.Contents(Server, Port, UseSSL)` and
`AmazonOpenSearchService.Contents(Server, Port, UseSSL)` list the cluster's indexes and read one
over the SQL plugin's REST API, page by page with its cursor: [opensearch.md](opensearch.md). Only
null tests and the row count fold; no Get data entry yet; no real cluster has been reached: it is
tested against the fake cluster of `crates/opensearch/src/fake.rs` only.

### FHIR

Status: implemented 2026-12-16 (G21), in `crates/fhir`, allowed by `allow_connectors: ["fhir"]`
(CLI `--allow-connector fhir`). `Fhir.Contents(url, searchQuery)` lists the resource types the
server's CapabilityStatement says it searches (or the type of the search query) and reads a type's
search page by page through the Bundles' `next` links, each resource a row: [fhir.md](fhir.md).
Anonymous or an organizational account's pasted token; nothing folds into the search; no Get
data entry yet; no real FHIR server has been reached: it is tested against the fake server of
`crates/fhir/src/fake.rs` only.

### Elasticsearch

Status: implemented 2026-12-16 (G21), as the Elasticsearch dialect of `crates/opensearch`
(`elastic.rs`), allowed by `allow_connectors: ["elasticsearch"]` (CLI `--allow-connector
elasticsearch`). `ElasticSearch.Database(url)` lists the cluster's indexes and reads one over the
SQL REST API, page by page with its cursor: [opensearch.md](opensearch.md#elasticsearch). A
non-empty `keyColumnName` is refused (no document identifiers through SQL). Anonymous or Basic
sign-in; only null tests and the row count fold; no Get data entry yet; no real cluster has been
reached: it is tested against the fake cluster's Elasticsearch mode only.

### Intune Data Warehouse (v2)

Status: implemented 2026-12-16 (G21), in `crates/webdata` (`intune.rs`) over the OData connector's
feed, allowed by `allow_connectors: ["odata"]`. `IntuneV2.Contents(dataWarehouseAsuUri[,
[maxHistoryDays]])` lists the warehouse's entity collections and reads one page by page through
`@odata.nextLink`, the URL's query options (`api-version`, added as `v1.0` when absent) sent with
every request: [intune.md](intune.md). Microsoft Entra ID only (a sign-in or a pasted token); no
Get data entry yet; no real tenant has been reached: it is tested against the fake warehouse of
`crates/webdata/src/fake.rs` only.

### Cognite Data Fusion (OData)

Status: implemented 2026-12-17 (G21), in `crates/webdata` (`cognite.rs`) over the OData connector's
feed, allowed by `allow_connectors: ["odata"]`. `Cognite.Contents(project[, environment])` reads a
CDF project's OData service at `<environment>/odata/<version>/projects/<project>` (or a data model
URL given as the identifier) and lists its entity sets: [cognite.md](cognite.md). Microsoft Entra ID
only (a sign-in or a pasted token); custom queries refused; no Get data entry yet; no real project
has been reached: it is tested against the fake CDF service of `crates/webdata/src/fake.rs` only.

### Power BI datamarts

Status: implemented 2026-12-17 (G21), in `crates/sqlserver` (`datamarts.rs`), allowed by
`allow_connectors: ["sqlserver"]`. `PowerBI.Datamarts(server)` reads the datamart's TDS endpoint as
`Sql.Databases` reads a server (its databases, then their tables), with a Microsoft Entra token
only: [fabric.md](fabric.md#power-bi-datamarts). Without a server it is refused; imported, not
DirectQuery; no Get data entry yet; no real datamart has been reached: it is tested against the fake
TDS server only.

### Microsoft Outlook Calendar

Status: implemented 2026-12-17 (G21), in `crates/webdata` (`outlook.rs`) over the OData connector's
HTTP client, allowed by `allow_connectors: ["odata"]`. `MicrosoftGraphCalendar.Contents([options])`
lists the signed-in user's calendars from Microsoft Graph and reads a calendar's events page by
page through `@odata.nextLink` (`HierarchicalNavigation = false`: the user's events as one table;
`ColumnView = "All"`: every event property): [outlook.md](outlook.md). Microsoft Entra ID only (a
sign-in or a pasted token); no Get data entry yet; no real mailbox has been reached: it is tested
against the fake Graph of `crates/webdata/src/fake.rs` only. Microsoft Outlook Mail
(`MicrosoftGraphMail.Contents`) does not run.

### IBM Informix

Status: implemented 2026-12-13 (G21), over `crates/db2`'s DRDA client, allowed by
`allow_connectors: ["informix"]` (CLI `--allow-connector informix`). `Informix.Database(server,
database [, options])` with Informix's SQL (`systables`, `SELECT FIRST n`, `MDY` dates, unquoted
lower-case names): [db2.md](db2.md) *IBM Informix*. No real Informix server has been reached: it
is tested against the fake DRDA server's Informix mode only.

### SAP HANA

Status: implemented 2026-12-13 (G21), `crates/hana` (layer L3), allowed by
`allow_connectors: ["saphana"]` (CLI `--allow-connector saphana`). `SapHana.Database(server
[, options])` over SAP HANA's SQL Command Network Protocol with TLS: its options, navigation,
connection steps, type mapping, folding, credentials and tests are in [hana.md](hana.md). No
real SAP HANA server has been reached yet: it is tested against a scripted server of our own
only.

### Starburst

Status: implemented 2026-12-14 (G21), `crates/trino` (layer L3), allowed by
`allow_connectors: ["starburst"]` (CLI `--allow-connector starburst`).
`StarburstPresto.Contents(Host, Port [, options])` and `StarburstAad.Contents(Host, Port [, options])`
(an access token, 2026-12-15) over Trino's HTTP client protocol (HTTPS by
default), navigated by catalog, schema, then table (`Name` and `Kind`), with Trino's SQL for folded
and grouped queries and credentials of kind `starburst`: [trino.md](trino.md). No real Starburst or
Trino server has been reached: it is tested against the fake coordinator of
`crates/trino/src/fake.rs` only.

### Exasol

Status: implemented 2026-12-13 (G21), `crates/exasol` (layer L3), allowed by
`allow_connectors: ["exasol"]` (CLI `--allow-connector exasol`). `Exasol.Database(server,
encrypted)` over Exasol's JSON API on a WebSocket, inside TLS when `encrypted` is `"Yes"`: the
server text, navigation, connection steps, bounds, type mapping, SQL, credentials and tests are
in [exasol.md](exasol.md). No real Exasol server has been reached yet: it is tested against a
scripted server of our own only.

### IBM Netezza

Status: implemented 2026-12-15 (G21), in `crates/postgres` (`nz_proto.rs`, `nz_conn.rs`,
`netezza.rs`), allowed by `allow_connectors: ["netezza"]` (CLI `--allow-connector netezza`).
`Netezza.Database(server, database, [options])` over Netezza's own protocol, inside TLS unless
`BICRAFT_POSTGRESQL_ENCRYPT=0`: the handshake, sign-in, options, navigation, type mapping, SQL,
credentials and tests are in [netezza.md](netezza.md). No real Netezza server has been reached
yet: it is tested against a scripted server of our own only.

### Oracle Database

Status: implemented 2026-12-15 (G21, part 1), `crates/oracle` (layer L3), allowed by
`allow_connectors: ["oracle"]` (CLI `--allow-connector oracle`). `Oracle.Database(server [,
options])` over Oracle Net and its two-task protocol on TCP, or TLS for a `tcps://` server,
signing in with O5LOGON: the server text, navigation, connection steps, type mapping, SQL,
credentials and tests are in [oracle.md](oracle.md). No real Oracle server has been reached
yet: it is tested against a scripted server of our own only.

### Spark, Impala and Hive LLAP

Status: implemented 2026-12-13 (G21), `crates/hive` (layer L3), allowed by
`allow_connectors: ["spark"]`, `["impala"]`, `["hivellap"]` and `["azurehivellap"]` (CLI
`--allow-connector spark`, `impala`, `hivellap`, `azurehivellap`).
`ApacheSpark.Tables(server, protocol [, options])`, `Impala.Database(server [, options])`,
`ApacheHiveLLAP.Database(server, database, thriftTransport [, options])` (transport
`HiveProtocol.Standard` 1 or `HiveProtocol.HTTP` 2, as Desktop's shared environment gives them) and `AzureHiveLLAP.Database(server, database [, options])` (HTTPS)
over HiveServer2's Thrift protocol (TCP with SASL or bare messages, inside TLS, or HTTP); the
evaluator defines `SparkProtocol.Standard` (0), `SparkProtocol.Azure` (1), `SparkProtocol.HTTP`
(2) and the two `HiveProtocol` constants. Options, navigation,
transports, type mapping, folding, credentials and tests are in [hiveserver2.md](hiveserver2.md).
No real cluster has been reached yet: it is tested against a scripted HiveServer2 server of our
own only.

## Refresh by BIcraft (`model.refresh`, `crates/engine/src/refresh.rs`)

`model.refresh {tables?, allow_connectors?, external_links?, data_root?}` on an open PBIP project:

1. Every import table in scope (M partitions; DirectQuery and other source types are listed in
   `skipped`) is loaded as those of a PBIX are, its rows coded as they are read (`refresh_rows.rs`; a table whose
   columns have no declared type is still evaluated whole): the model's culture and shared queries, the
   allowed connectors, files only under `data_root`, `DateTimeZone.UtcNow()` = the refresh's start
   time, as many rows as a PBIX's table (50 million before 2026-12-28), no time cap. Text is stored as Analysis Services stores it
   (*Stored text*).
2. If any of them fails, nothing is written and the error lists every failure (an external source
   without `allow_connectors` says so).
3. Calculated tables and calculated columns are evaluated by the DAX evaluator over the refreshed
   tables, in passes of at most 16; one that cannot be evaluated is listed in `not_computed` with
   its reason and stays unavailable (the refresh still succeeds).
4. The snapshot is written atomically (temporary file, then rename). Past 128 MiB the loaded tables wait in a temporary file
   of their own, and so does the compressed snapshot until all of it is there (G438).

With `tables`, only those are refreshed; the other tables of the previous snapshot that still
match the model are kept (`kept`) and seen by the calculated objects. The result lists per table
its origin (`m`, `dax`), rows, columns, time, and the SQL statements run (with parameter values,
never a credential). A warning says when no `.gitignore` between the project and its repository
ignores the snapshot, and the line is added (*The rows a project keeps*, below).

**On an open PBIX** (M11.18, `crates/engine/src/refresh_pbix.rs`) the sources run the same way
(the stored model's partitions, its culture and shared queries, the allowed connectors, files
only under `data_root`, the refresh's start time as the clock), but through the structural
save's loaders (at most 1,999,999,997 rows per table, the format's limit, and the memory limit)
and every calculated object must evaluate:
the rows go into the file's `DataModel` ([`datamodel-fresh.md`](datamodel-fresh.md), *Refresh of
an existing PBIX*), never into a snapshot.

### Cache between refreshes (G126, `crates/engine/src/refresh_cache.rs`)

BIcraft's own behaviour (Desktop runs every query of a refresh); the rows are the same either
way. Sources: none beyond this repository: the cache is our own design.

- **What is reused.** An import table whose query cannot give other rows keeps its previous
  ones, listed in the result's `reused` (and `reused: true` on its row of a project's
  `tables`). That needs, since the refresh that loaded it: the same definition (its partitions'
  M text, every query and parameter they reference, its columns, the model's cultures, the
  snapshot's table fingerprint); the same evaluation options (data root, privacy levels, local
  offset, limits, the connectors allowed); and the same stamp for every local source the query
  read.
- **Stamps** (`bicraft_data::stamp`). The evaluator records each path it resolves through the
  file sandbox (`File.Contents`, `Folder.Files`, `Folder.Contents`, every fast path included)
  and its stamp at that moment, before reading: a file's size and modification time; a folder's
  every entry under it (relative name, kind, size, modification time; linked folders listed,
  not entered; at most 200,000 entries and 64 levels, else no stamp). A missing source has no
  stamp.
- **Always run again**: a query that read a connector (web, OData, SharePoint, every database),
  or the clock (`DateTime.LocalNow`, `DateTimeZone.UtcNow`, unseeded random numbers and
  evaluation ids, which derive from it), or a source without a stamp; every query with
  `full: true` (CLI `--full`, MCP `refresh_model {full}`, the `full` box of Refresh's form:
  command palette, Shift+Enter on Refresh). Calculated tables and columns are always computed again.
- **Where the entries live.** A project keeps them as `reuse` notes of its data snapshot
  (`bicraft-data.bin`), next to the rows they describe, so they last across sessions; a reused
  table's data columns are read back from the previous snapshot, and when every table in scope
  is reused and no calculated table or column is computed over them, the snapshot is not
  written again (`written: false`, its refresh time stays the previous one). A PBIX keeps them in the
  session, valid while the file keeps the size and modification time it had once written; a
  reused table keeps its storage byte for byte, and when every table is reused the file is not
  written (`written: false`). Nothing else is held in memory between refreshes.
- **A PBIX opened again** (`crates/engine/src/refresh_kept.rs`). Its entries are also in this user's cache folder
  ([what is kept on this computer](../dev/memory-and-files.md#what-is-kept-on-this-computer), kind `refreshes`), never in the
  file, which travels: they are paths of this computer. They are used by the same version of BIcraft, while the file
  keeps its size and modification time, and only when it is the file the session opened: a session that holds older rows does not
  take them for the new ones. A save of the report alone leaves the tables as they are stored, so the entries follow the
  file; a save that writes the model drops them, and so does **Save As**: the next refresh of the new file runs every query.
- **Limits.** A source changed without changing its size or modification time (a tool that
  restores the time) is not seen; `full: true` covers that case.

### Refresh scope (G130, `crates/engine/src/refresh_scope.rs`)

Sources: the TMSL and TMDL table property `excludeFromModelRefresh` (Microsoft Learn's Tabular
Object Model reference, `Table.ExcludeFromModelRefresh`: the table is left out of a refresh of
the whole model) and the `ExcludeFromModelRefresh` column of the `Table` rows of a PBIX's
`metadata.sqlitedb` ([metadata-sqlitedb.md](metadata-sqlitedb.md)); Desktop 2.160.1151.0's Home ›
Refresh menu (schema and data, schema only, data only) and the queries list's "Include in report
refresh", read as UI items only ([standing.md](../standing.md) "Desktop UI
inventory").

- **Include in report refresh** is written as the table's `excludeFromModelRefresh: true` (absent
  when on), the documented model property for it. Power BI Desktop 2.161.851.0 (Store) wrote the
  same when it saved a project (TMDL) of BIcraft's after the box was cleared, from the query's
  Properties and from the queries list's menu, and kept the flag BIcraft had written on another
  table (2026-12-18, synthetic model; corpus `crates/engine/tests/desktop/pq_g67.json`). What a
  PBIX Desktop saves holds besides the metadata's `ExcludeFromModelRefresh` (a flag of the
  mashup's own) was not looked at; BIcraft does not write or read one. `query.set_refresh {name,
  include}` and `query.apply {includes}` set it, for a table loaded by an M query only (a query
  that is not loaded takes no part in a refresh).
- `model.refresh` and `model.refresh_schema` without `tables` skip such a table: it is listed in
  `skipped` with the reason and keeps its rows (a PBIX's storage byte for byte, a project's
  previous snapshot). Naming it in `tables` refreshes it, as Desktop's refresh of one table does.
- **Data only** is `model.refresh`: the rows load into the columns the model has; a column the
  query adds is not taken, a column the model has and the query no longer gives fails the load
  (`conform`, *Mapping onto the model*).
- **Schema only** is `model.refresh_schema`: each query runs as `Table.Schema(Table.FirstN(query,
  0))`, so its columns and M types are read without its rows (a source that folds a row limit
  reads none; one that does not, a plain CSV file for example, is still read up to its first
  rows only where *First rows only* applies). The table's data columns follow: a new column is
  added with Desktop's defaults for a new column (`pbix_struct::new_column`; text when the
  query gives no type), a column the query no longer gives is removed (refused while a
  relationship uses it), a column whose M type maps to another model type takes it (*Result
  mapping*); an untyped (`any`) column keeps its type. One undo step; nothing is loaded. On a
  project the snapshot of a changed table is then stale until the next data refresh; on a PBIX
  `file.save` reads the new columns' values from the queries (the structural save's rule for an
  added column).
- **Schema and data** is `model.refresh {schema: true}`: the schema step, then the rows. On a PBIX
  the file's saved model takes the new columns and each table whose columns changed is written
  whole with its new rows, as a refreshed table always is (*Refresh of an existing PBIX*).

### BIcraft data snapshot (`bicraft_data::store`)

`<Name>.SemanticModel/.pbi/bicraft-data.bin`, next to Desktop's files, in BIcraft's own format:
it is **not** an Analysis Services backup, Desktop never reads it, and BIcraft never writes,
modifies or copies `.pbi/cache.abf` (nor reads `localSettings.json`).

| Bytes | Content |
|---|---|
| 16 | `BICRAFT-DATA` and four NUL bytes |
| 4 | format version, 2 (version 1 is read too; another is refused: refresh again) |
| 8 | directory length |
| n | directory, raw DEFLATE |
| … | the pieces of every column, one after the other, raw DEFLATE each |

Directory: refresh time (ISO UTC), producer, notes (connector names; `older_tables`, a JSON object with the
refresh time of each table whose rows are older than the file's: kept by a refresh of other tables, or
read back because nothing they came from changed), the rows of a piece (65,536), then per table its name, a
**fingerprint**, its origin, its rows and its columns (name, data type, and for each piece its bytes in the file and once
decompressed).

A **piece** is 65,536 rows of one column, compressed by itself: several threads write and read as many at once, and a table nobody
asks for is passed over without being read. Its first byte says how its rows are (`crates/data/src/store/pieces.rs`):

| First byte | Rows |
|---|---|
| 0 | tagged cells: blank, int64, double, fixed decimal ×10 000, date, boolean, text |
| 1, 3 | whole numbers, fixed decimals: the blanks, the least, and what each is over it in as few bytes as they need |
| 2, 4 | doubles, dates: the blanks, then eight bytes each |
| 6 | texts: their lengths, then the texts |
| 7 | few values beside the rows: a code of one or two bytes a row, then the values as one of the kinds above |

Numbers are written byte by byte, the lowest of every row first. **Version 1**, written until 0.16.2, is one compressed body: the same directory
without pieces, each column followed by its tagged cells. A BIcraft of before refuses version 2 and asks for a refresh.

Integers are little-endian, strings
`u32` length + UTF-8. Reading is bounded (16 GiB file and body, the rows of a PBIX's table, the column and
text caps of `Limits`; a refresh whose rows take more is refused) and checks every length; truncated or corrupted files are errors (tested
by truncating and flipping bytes).

The fingerprint is a stable 64-bit FNV-1a hash of what produced the rows: the table name, its
partitions (type and text), its columns (name, source column, expression, data type), the model's
culture and source query culture, and the shared queries and parameters its M partitions
reference (as `shared` gives them). Descriptions and other metadata do not count. A file with the notes
`rows_of` and `computed` is read by them instead: the first says which query gave each table's rows and which
source column each of its columns came from, the second has a print of all that each calculated table and column
is computed from (its expression, those it goes through, the tables, columns and relationships it reads).

**Which rows are read** (`crates/engine/src/newest_rows.rs`, G706; BIcraft's own rule, no source). One rule, table by
table, for `dax.evaluate`, `table.rows`, `report.render`, the viewer, edit-time checks, a refresh of some tables and the
files saved. For an import table, the first of:

1. the newer of the snapshot and the project's `.pbi/cache.abf` (a refresh in Desktop afterwards wins), when it has the
   rows its present query gives: the same text over the same parameters and shared queries, whatever the table
   and its columns are called now;
2. the older one, on the same condition;
3. its query, when it can run here: a table given other rows (`table.import` with `replace`), an edited step;
4. `cache.abf`, though its rows are older than the model. The answers then name the table in `older_rows` and say so
   in `warnings`, `model.data_state` gives it as `older`, and the status bar says **Data out of date**, until a
   refresh. When the last refresh read the table by a definition it no longer has, it shows no rows instead,
   and the error says since when.

**A PBIX** has one model and no snapshot, so it keeps a print of what each table's rows were read by: the model
annotation `BIcraft_RowsReadBy`, written by a save that finds rows older than the model, and only for those tables;
a refresh takes it away. The warning said before a save is then said by the next session too, by `older_rows`
and by the status bar (G978, 2026-12-31). A table whose own query reads another place since (`sources.rebase`, `env.apply`) has
the annotation `BIcraft_RowsKept`, `ORIGIN>NOW@TIME`: a print of the queries that read its rows, one of those it has now, and when the rows were
read (`crates/model/src/rows_kept.rs`). Its rows are kept as long as the queries are those of `NOW`; any other edit of them loads the table
as before. Given back its first source, the table has no annotation and is no longer older. A calculated table made over a table of a database (`table.import {dax}`)
reads the rows kept, as the measures do.

Calculated tables and columns keep the values of the file they are in while nothing they come from changed or is
read elsewhere, and are computed when read otherwise. An explicit `cache_abf` (session or command) is the backup read
in place of the project's, and the snapshot is then not read.

`dax.evaluate` reports `data_source: "bicraft-data"`. An unreadable snapshot is ignored (the
data falls back as if it were absent).

### The rows a project keeps (G270)

A table over a database or the web cannot be known unchanged without asking its source: a project shows the rows
of its last refresh, with their age, and asks again only when told to (`crates/engine/src/kept_data.rs`,
2026-12-24; BIcraft's own behaviour, no source).

- **`model.data_state`** reads the head of the file, not its rows: the notes `tables` (each table's fingerprint)
  and `sign_ins`. Each table is `kept`; `older` (shown from `cache.abf`, see *Which rows are read*); `query_changed`
  (its rows are of another query: they are not shown, and
  an evaluation's error says when they were read); `other_sign_in`; `not_kept`; or `unknown` in a file
  written before these notes. A role, a warehouse or a time limit is an option of the query, so another
  one is a changed query. Under model roles on a server it gives the time only.
- **Over local files** (#50, 2026-12-25). Such a query runs by itself once a folder is allowed (`data_root`), so its
  table is then listed only when a refresh kept it. Before that it cannot run: without kept rows the table is
  `not_kept`, in `missing`, and `files` is true, which says that a refresh needs a `data_root`. A project saved by 0.14
  or before is so when it is opened.
- **Another sign-in.** The user names of `source.credentials`, of an organizational account (`source.sign_in`) and of
  `BICRAFT_<KIND>_USER` are compared with those the rows were read under, source by source. The file holds
  SHA-256 digests of the source and the name under a random salt of its own, no name. A token has no name
  and is not compared; a source this session has no name for says nothing. The rows stay on show.
- **Out of git.** Before the rows are written, the nearest `.gitignore` with a line for the file, up to the
  repository's folder (a server: up to the workspace), must cover it: the file name, `.pbi/` or `*.bin`
  patterns, the last such line of a file deciding, `!` included; git's whole matching is not reproduced. Else
  `**/.pbi/bicraft-data.bin` is added to the project's `.gitignore`, which a warning says. When that fails, or
  a nearer `.gitignore` takes the file in, the refresh writes nothing. A file git follows already
  (its index names it) is written, with a warning: `git rm --cached` is the user's to run.
- **For the user only**: mode 0600 on Linux and macOS; on Windows the folder's permissions. No query text,
  parameter, user name or credential is in it.
- **Saved as another project** (`file.save_as`, `project.new`, `file.convert`), the project takes along the rows of the
  last refresh the session shows, under the names tables and columns have now, with their time, their sign-ins and
  the `.gitignore` line (G644, 2026-12-24), and its `.pbi/cache.abf`, the only file Desktop reads, has the newest rows
  too (G706, 2026-12-28): those of a table removed or whose query changed
  since stay behind, `cache: false` takes none, and the project a viewer's Convert downloads has them in its `cache.abf` only.
- **`model.forget_data`** removes the file; `{cache: true}` empties the user's cache of loaded tables
  ([memory-and-files.md](../dev/memory-and-files.md#tables-kept-between-sessions)),
  refused on a server, which keeps none.
- **In the window** the status bar says **Data not loaded**, **Data read …** or **Data out of date, read …**; a click,
  or a refresh refused for want of a connector, opens the dialog that names the sources and runs the
  refresh with their connectors allowed, then without asking while the report is open. For files it names their folder,
  and its **Refresh…** goes on in **Allow access to files** ([interface.md](../dev/interface.md#files-a-refresh-reads)).
- **In a PBIX** (G618, G638, G644; `crates/engine/src/kept_rows.rs`). `file.save_as` and `file.convert` to `.pbix` write, for
  each import table, the newest rows its present query gave, and ask no source for rows that are kept:
  - those of the last refresh when they are newer than `.pbi/cache.abf`, or when the cache does not hold the table as it
    is defined now; else the cache's. An explicit `cache_abf` is always the data asked for;
  - a table neither holds is read from its files, or refused with what to do: refresh first;
  - the note `rows_of` of the file says which query gave each table's rows, which source column each of its columns came from
    and how many rows each partition has. Rows survive a table or a column renamed, a column removed, and a calculated
    column changed; not a query, a parameter it reads or a column's type changed;
  - the ranges of an applied refresh policy become the table's partitions, as `model.refresh` writes them in a PBIX;
  - calculated tables and columns are computed again over the rows written. One BIcraft cannot compute keeps the values
    of the cache, and a warning names it;
  - each partition's `RefreshedTime` is when its rows were read, not the time of the save. The answer's `read_at` gives it for
    each table, and a warning says which tables have the rows of the last refresh, and of when.

### Limits

- Databricks only; one SQL warehouse per query; no `Databricks.Query` (`Value.NativeQuery` runs,
  *Native queries* above).
- Inline results capped at 25 MiB per statement by the API (past it, `external_links`: Arrow files,
  [databricks-results.md](databricks-results.md)).
- Folding covers selections, simple filters and limits; joins, groupings and renames run locally
  over the fetched rows.
- The Databricks type mapping and folding were tested against a local fake of the API
  (`testsupport/fake_databricks.rs`, shapes from the public documentation), not yet against a
  workspace; Desktop's own connector was not compared.
- The requests go through the proxy the network needs ([proxy.md](../dev/proxy.md)).
  A company's own certificate authority, its proxy's that opens TLS included, is named once for every
  connector and sign-in by `BICRAFT_CA_FILE` (a PEM file; 2026-12-24, G434,
  [auth.md](../dev/auth.md#an-organizations-own-authority)); it is trusted besides the bundled Mozilla roots
  (`webpki-roots`), and the certificate is always checked. For one source only, there is the
  `BICRAFT_<SOURCE>_CA_FILE` variable of its connector, `BICRAFT_WEB_CA_FILE` for `Web.Contents`,
  `OData.Feed`, `SharePoint.*`, `Hdfs.*` and `SDMX.Contents`. For a SQL Server, PostgreSQL, MySQL or MariaDB the app's
  connection asks for the file, too (`source.credentials {ca_file}`: added for that kind of source and this session; the
  certificate and the server's name stay checked). Databricks, Snowflake, Salesforce, BigQuery
  and the Fabric API have none of their own.
- DirectQuery and Dual partitions are not refreshed; a refresh policy is applied when asked for, real
  time excepted ([model-objects.md](model-objects.md#the-policy-applied)).
- On a server the local-time clock functions (`DateTime.LocalNow`) read UTC (offset 0), as in
  the Power BI service, unless `--local-offset` or `TZ` says otherwise; the desktop app and the
  CLI read the machine's time zone, as Desktop does ("Clock", below).

## In the engine (`crates/engine/src/datasrc.rs`)

Every place the engine needs a partition's rows calls `load_partition_opts` / `load_m_with`:

- `table.import {m}` / `table.set_data {m}`: the query is evaluated to get the columns and rows,
  and kept as the partition expression;
- a structural PBIX save (`file.save`, `file.save_as`) of a new or replaced import table;
- the viewer's preview of a table without stored data (a PBIP without `cache.abf`, a new model).

`SourceOptions` come from the model and the session:

| Field | Value |
|---|---|
| `culture` | the model's `sourceQueryCulture`, else its `culture` |
| `shared` | the model's M `expressions` and the single M partition of every other table (by table name), restricted to the names the query mentions, directly or through each other (`#"name"` or a whole identifier). Unrelated queries are never parsed. A query that reads `#shared` or `#sections` (or mentions one that does) gets every query, its own included (G108). |
| `file_roots` | the session's `data_root` as a one-folder allow-list: empty unless a command was given `data_root` (`file.open`, `file.save`, `file.save_as`, `table.import`, `table.set_data`, `bicraft-cli view --data-root`). `file.open` without it resets it. Never inferred from the file's location. |
| `limits` | defaults, `max_rows` = the save's or the preview's row cap |
| `clock_utc_ms`, `clock_local_offset_minutes` | the time of the evaluation (`model.refresh`: its start time) and the local clock's offset at that instant: `DateTimeZone.UtcNow()` and `DateTime.LocalNow()` give the import, save or preview time (`table.add_refresh_info` relies on it) |

### Clock

`DateTime.LocalNow()`, `DateTimeZone.LocalNow()` and their `Fixed` forms are the UTC clock plus
an offset that comes from the **process's local clock** (`bicraft_engine::set_local_clock`,
`crates/engine/src/clock.rs`), read at the instant of each evaluation, so a refresh after a
daylight-saving change gets the new offset:

| Host | Local clock |
|---|---|
| `bicraft`, the CLI (`bicraft-cli run`, `render`, `mcp`, `view`, …) | the machine's time zone, as Power BI Desktop (jiff's system time zone, `bicraft-locale` feature `clock`: on Windows the system's time zone, resolved in jiff's bundled tz database; on Unix `TZ`, then `/etc/localtime`, names resolved in `/usr/share/zoneinfo`, else in the bundled database; UTC when none is found) |
| `bicraft-cli serve` (and the pods of `bicraft-cli controller`) | **UTC**, as the Power BI service, unless `--local-offset` says otherwise: `±HH:MM` (`+02:00`), a whole number of minutes (`-300`), a time zone (`Europe/Paris`), `UTC`, or `machine` (the host's zone). Without the flag, a non-empty `TZ` means `machine`: a time zone, or a POSIX rule (`CET-1CEST,M3.5.0,M10.5.0/3`) (Helm: `server.localOffset`, controller: `workspaces.pod.localOffset`) |
| a library caller (tests, other embedders) | UTC until it calls `set_local_clock` |

`model.refresh`'s `utc_offset_minutes` (-1080 to 1080), when given, replaces that offset for the
refresh, in its M queries and in the `NOW()`/`TODAY()` of its calculated tables and columns,
which otherwise read the same local clock as DAX measures (`docs/formats/dax-functions.md`,
"Calendar-based time intelligence").

**Other dates than now (2026-12-24, G676).** A time zone's offset changes with the date, so an instant is
converted with the offset the zone has at that instant, not the refresh's: `2026-01-14T22:30Z` is 14 January
23:30 in Paris whether it is read in January or in July (with July's offset it was 00:30 on the 15th).

- `Date.From`, `Time.From`, `DateTime.From`, `Number.From` of a `datetimezone`, a column's type change,
  `DateTimeZone.ToLocal`, the `Date.IsIn…` and `DateTime.IsIn…` tests, `DateTime.FromFileTime`,
  `DateTimeZone.FromFileTime` and the dates of `Folder.Files`: the offset at the instant.
- `DateTimeZone.From` and `DateTimeZone.FromText` of a value without an offset, a column changed to
  `datetimezone`: the offset of that local time. An hour the clocks show twice (Paris, 25 October 2026, 02:30)
  or skip (29 March, 02:30) has the standard offset, as .NET documents
  ([TimeZoneInfo.GetUtcOffset](https://learn.microsoft.com/en-us/dotnet/api/system.timezoneinfo.getutcoffset));
  not observed in Desktop.
- `utc_offset_minutes` and a fixed `--local-offset` are one offset for every date.

The zone is `SourceOptions::local_zone` (`crates/data/src/zone.rs`). Rows and steps kept from an earlier
evaluation depend on it: two zones are the same when they answer the same offsets from 1970 to 2050.

**Which day it is, everywhere.** `TODAY()`, relative date filters and slicers (the days written under a
slicer's inputs too), a new report's dates (`template.new`), a forecast from `today` and the periods of a refresh
policy all take the process's local day. Kept answers change at local midnight and, for `UTCTODAY()`, at
UTC's; a filter by minutes or hours is evaluated again each minute, and so is a server's kept snapshot that has one.

| | Power BI | BIcraft |
|---|---|---|
| `DateTime.LocalNow` | Desktop: the machine's time; online: UTC ([reference](https://learn.microsoft.com/en-us/powerquery-m/datetime-localnow)) | the same: the machine's in the app and the CLI, UTC on a server |
| Relative date slicers and filters of a published report | UTC, for every reader ([Learn](https://learn.microsoft.com/en-us/power-bi/visuals/desktop-slicer-filter-date-range)) | the server's clock for every reader: UTC, or the zone the operator gives. Two readers in two zones see the same rows; the browser's zone is not used |
| The current date of a refresh policy | UTC, or the time zone set for the model's refresh ([Learn](https://learn.microsoft.com/en-us/power-bi/connect-data/incremental-refresh-overview#current-date-and-time)) | the server's clock, or `model.refresh`'s `utc_offset_minutes` |

The reader's own zone serves only what is said about the reader's moment: the time of the last action and the today line
of a Gantt.

**Refreshes at set times.** `bicraft-cli serve` has no schedule: a scheduler outside calls `model.refresh`
(G518), and what happens at 02:30 the nights the clocks change is that scheduler's: one that counts in local time may
skip the run in spring and make two in autumn. Schedule in UTC, or outside 01:00 to 03:00. For BIcraft a
second run is a refresh like another, and a missed one is made up by the next as long as the policy's refresh
period covers the days between.

**A zone the machine does not know.** Time zones are found without the system's zone files (the container image has
none): BIcraft carries the tz database since 2026-12-31 (G676; the crate `jiff-tzdb`), and `TZ=Europe/Paris` is Paris
everywhere. A `TZ` that names no zone (`Europe/Pariss`) is UTC, and the server, the CLI and the app say so when they
start. `--local-offset` refuses such a name.

An offset outside M's ±14:00, or a zone that cannot answer for that instant, is UTC. Tests:
`crates/data/src/m/tests_zones.rs` (Paris, New York, Kolkata, Adelaide, Kiritimati),
`crates/engine/tests/local_clock.rs` (UTC by default, a fixed offset, an injected zone read at the
instant, out-of-range offsets), `crates/engine/src/clock.rs` (the `--local-offset` forms),
`apps/bicraft-cli/src/serve_cmd.rs` (`server_clock`: flag, `TZ`, default).

A query that calls `File.Contents` or `Folder.*` without a data root fails with the evaluator's message plus a
hint to pass `data_root`. The viewer reloads its partition data when the data root, the culture,
the expressions or any partition change.

### Stored text

Desktop 2.158.1304.0, our synthetic probe table (68 strings: case, accent, width and kana
variants, trailing and leading blanks, control characters) loaded by Power Query in en-US and
fr-FR models, `EVALUATE` of every row as code points, `VALUES` and `DISTINCTCOUNT`; then the same
table written by BIcraft into a PBIX, opened in Desktop and refreshed there. The values BIcraft
writes are identical to Desktop's own, row by row, in both cultures.

| Rule | Imported (M) | Calculated (DAX) |
|---|---|---|
| Control characters XML forbids (U+0000–U+0008, U+000B, U+000C, U+000E–U+001F, U+FFFE, U+FFFF) | removed anywhere (`"a\u{1}b"` → `"ab"`, `"\u{1}"` → `""`) | (DAX cannot produce them) |
| Trailing space, tab, CR, LF | removed (`"Q  "` → `"Q"`, `"   "` → `""`, not blank) | kept |
| Leading blanks; U+00A0, U+0085, U+2003, U+3000, U+200B, U+007F; inner tab, CR, LF | kept | kept |
| Equal values | one dictionary entry, spelled as the first one loaded (after the rules above: `"y "` then `"Y"` → both `"y"`) | same |
| en-US equality | ASCII case only: `apple` = `APPLE`, `à` ≠ `À`, `Ω` ≠ `ω` | same |
| fr-FR equality | the collation's: `à` = `À`, `Ω` = `ω`, `А` = `а`, `Œ` = `œ`; width (`Ａ`/`A`), kana, `é`/`e◌́`, `ß`/`ss` stay apart | same |

Other cultures are assumed to behave like fr-FR (not checked). DAX comparisons do not trim:
`'T'[S] = "APPLE "` matches nothing once `APPLE ` is stored as `apple`. The structural save, the
viewer's literal tables and the values given to the DAX evaluator during a save all go through
the same `bicraft_vertipaq::system::TextStorage`, so `DISTINCTCOUNT` over `a`, `A ` is 1 in the
viewer as in Desktop.

## DAX literal tables

Keywords are case-insensitive; comments `--`, `//`, `/* */`.

| Expression | Columns |
|---|---|
| `DATATABLE("A", STRING, "B", INTEGER, {{"x", 1}, {"y", 2}})` | declared: `STRING` String, `INTEGER` Int64, `DOUBLE` Double, `CURRENCY` Decimal, `DATETIME` DateTime, `BOOLEAN` Boolean; `{}` = no rows |
| `{1, 2, 3}` | `Value`, inferred |
| `{(1, "a"), (2, "b")}` | `Value1`, `Value2`, …, inferred |
| `ROW("A", 1, "B", "x")` | named, inferred, one row |
| `CALENDAR(DATE(2026,1,1), DATE(2026,12,31))` | `Date` (DateTime), one row per day, capped by `max_rows` |

Values: numbers (unary `+`/`-`; integers that overflow i64 become doubles), strings (`""`
escape), `TRUE`/`FALSE` with or without `()`, `BLANK()`, `DATE(y,m,d)` with DAX semantics
(years 0–1899 add 1900; months and days overflow into the next year/month), `TIME(h,m,s)` (hours
wrap at 24), `DT"2026-01-05[T12:00:00]"`. In `DATATABLE`, text is parsed into the declared type
(invariant culture: ISO dates or `m/d/yyyy`), numbers are formatted into `STRING` columns.
Inference for constructors and `ROW` is the same as for untyped M columns.

The auto date tables Desktop creates (`Calendar(Date(2015,1,1), Date(2015,1,1))` placeholders)
load; the real ones (`Calendar(Date(Year(MIN('T'[Date])), 1, 1), …)`) are `UnsupportedSource`,
as is anything with a table or column reference, an operator or another function.

## DAX calculated tables (in the engine)

A calculated table over the model's data (`SUMMARIZECOLUMNS`, `ADDCOLUMNS`, `FILTER`,
`SELECTCOLUMNS`, `GENERATESERIES`, `CALENDARAUTO`, `UNION`, `DISTINCT`/`VALUES`, `TOPN`, …) is
evaluated by the engine's DAX evaluator (`crates/engine/src/preview_eval*.rs`), not by
`bicraft-data`. The evaluator needs the session's stored data and the other tables, which only
the engine (layer L5) has, and the layer rules forbid `bicraft-data` (L2) from depending on it;
moving the evaluator down would split one 6 000-line module. So `bicraft-data` keeps the literal
tables and returns `UnsupportedSource` for the rest, and the engine takes over:

- **PBIX save** (`file.save`, `file.save_as`): a new or replaced calculated table is evaluated in
  an empty filter context; its columns (name, data type, source column) are created as the
  engine creates them when the table declares none (`crates/engine/src/pbix_struct.rs`).
- **Before the first refresh** (2026-12-23, G46): a calculated table the stored data does not hold
  (a new project whose tables were loaded and never refreshed) is computed when a visual or a
  query reads it (`Ctx::computed_table`, `crates/engine/src/preview.rs`), in an empty filter
  context and without roles, as a refresh computes it: at most 2,000,000 rows, 60 s, 16 tables or
  columns one inside another; one that needs itself is an error. Any change of the model computes
  it again; `model.refresh` stores it.
- **`table.import {dax}` / `table.set_data {dax}`**: a literal table loads through
  `bicraft-data`; any other expression is evaluated over the open file's stored data (a PBIX's
  `DataModel`, a PBIP's `cache.abf`) and the tables BIcraft can load (M queries, literal tables).
- **Viewer**: calculated tables evaluate on demand.

**Engine rules** (Analysis Services of Power BI Desktop 2.158, our synthetic model
`crates/engine/tests/table_functions/model.bim` plus one calculated table per probe, recorded with
the maintainers' development oracles into `crates/engine/tests/calc_tables/expected.json`; the
test `calculated_tables_match_the_engine` checks all 66 probes: columns with name, data type and
source column, and the stored rows):

| Case | Engine |
|---|---|
| A column with lineage (`VALUES(T[C])`, a group-by column, an unnamed `SELECTCOLUMNS` column) | named `C` (`T_C` for `SELECTCOLUMNS`), source `T[C]` |
| A computed or explicitly named column | source `[Name]` |
| `UNION` of columns with different lineages | the first table's column (`Customer[City]`), also when the other is a literal; none when the first one has none or is explicitly named |
| A column of blanks only (`"X", BLANK()`) | whole number |
| Arithmetic types | as the evaluator computes them: Currency `+`/`-` whole number → Currency, Currency `+` double → double, Currency `*` double or whole number → Currency, Currency `*` Currency → double, Currency `/` whole number or double → Currency, `x /` Currency → double |
| `{1, "a"}`, `{1, 2.5}` | a text column (`"1"`, `"a"`), a double column |
| `CALENDARAUTO()` without dates in data tables | an empty table |
| `CALENDARAUTO()`, `CALENDARAUTO(6)` over an import table with 2022-03-04 and 2025-11-30 | 1 461 days from 2022-01-01, 1 826 days from 2021-07-01 (Desktop round 4) |
| `GENERATESERIES` with a negative step | refused |
| Text functions on a blank (`UPPER`, `LOWER`, `LEN`, `LEFT`, `RIGHT`, `MID`, `TRIM`, `SUBSTITUTE`, `REPT`, `CONCATENATE(BLANK(), BLANK())`, `BLANK() & BLANK()`) | blank; `""` stays `""`; `REPLACE(BLANK(), 1, 1, "x")` is `"x"`, `FORMAT(BLANK(), "0")` is `""` |
| `CALCULATE` in a row context | the row becomes a filter once; a measure inside does not transition again (`CALCULATE([Total], ALL(Sales))` in `ADDCOLUMNS` is the grand total) |
| Nested row contexts on the same column | the inner one wins (`RANKX(ALL(T[C]), [M])` in `ADDCOLUMNS(VALUES(T[C]), …)`) |

The text, conversion and date-part functions calculated tables commonly use were added to the
evaluator for this (`crates/engine/src/preview_eval_text.rs`): `UPPER`, `LOWER`, `LEN`, `LEFT`,
`RIGHT`, `MID`, `TRIM`, `SUBSTITUTE`, `REPLACE`, `REPT`, `CONCATENATE`, `EXACT`, `FIND`, `SEARCH`,
`CONTAINSSTRING`, `CONTAINSSTRINGEXACT`, `UNICHAR`, `UNICODE`, `VALUE`, `FORMAT`, `WEEKDAY`,
`WEEKNUM`, `HOUR`, `MINUTE`, `SECOND`, `TRUNC`, `ROUNDUP`, `ROUNDDOWN`, `SQRT`, `POWER`, `MOD`.
`FORMAT` covers the named formats (`General Number`, `Currency`, `Fixed`, `Standard`, `Percent`,
`Short Date`, `Long Date`, `Medium Date`, `General Date`, the time formats, `Yes/No`, …) and
custom number (`0`, `#`, `,`, `.`, `%`, sections, quoted text) and date/time (`yyyy`, `mmmm`,
`dddd`, `q`, `hh:nn`, `AM/PM`, …) format strings, plus scientific formats, in the model's
culture or the culture argument (crate `bicraft-locale`; agreement with the engine in 59
cultures in [locales.md](locales.md)). `SEARCH` and `CONTAINSSTRING` wildcards and `FORMAT` in a
language BIcraft has no data for are refused, not guessed.

## Mapping onto the model (`conform`)

For each model column **without** a DAX `expression` (data columns and calculated-table columns):

1. The source name is `sourceColumn` (with `[...]` / `Table[...]` brackets of calculated-table
   columns removed), else the column name. It is looked up exactly, then case-insensitively;
   missing → `Error::MissingColumn`.
2. Values are converted to the declared `dataType` (`Unknown` keeps the source type). Errors are
   `Error::Value { row, column }` with the model column name and the 1-based row.

Calculated columns (with an `expression`) are not produced: the engine computes them. Source
columns no model column reads are dropped. Two model columns may read the same source column.

### Coercion

| From → To | Rule |
|---|---|
| blank → any | blank |
| Int → Double | `n as f64` |
| Decimal → Double | `n / 10 000` |
| Real → Int64 | only when integral and in range |
| Decimal → Int64 | only when integral |
| Int → Decimal | `n × 10 000`, range-checked |
| Real → Decimal | rounded to 4 places, range-checked |
| anything → String | invariant text: `1`, `1.5`, `true`/`false`, ISO dates, minimal decimals (`conform` and DAX only, not typed M columns) |
| Text → other | parsed with the invariant culture (`conform` and `DATATABLE` only) |
| Bool ↔ number, number → DateTime, DateTime → number | error |

## Hostile input

`Limits` (defaults). Exceeding any of them is `Error::LimitExceeded`:

| Limit | Default | Covers |
|---|---|---|
| `max_bytes` | 256 MiB | CSV input, M/DAX expression, files read by M, decompressed binaries |
| `max_rows` | 10 000 000 | rows, list items |
| `max_columns` | 4096 | columns |
| `max_cell_bytes` | 1 MiB | one CSV field or text value |
| `max_depth` | 64 | M/DAX parse nesting |
| `max_eval_depth` | 2000 | nested M calls, step references and recursion |
| `max_steps` | 500 000 000 | units of M work: expression steps, rows and items touched |
| `max_millis` | 120 000 | wall-clock time of one M evaluation (0 = none) |
| `max_file_bytes` | 64 GiB | CSV files streamed by the fast path (*Fast CSV loading*) |
| `max_load_bytes` | 16 GiB | memory of one fast CSV load (cells, texts, buffers) |

The M evaluator runs on its own thread with a 256 MiB stack, so `max_eval_depth` is reached
before the stack runs out. `try` does not catch these errors.

Parsers never index without bounds checks, and arithmetic on parsed numbers is checked or
range-validated first. Date arithmetic saturates and is then range-checked. The tests fuzz:

- random-byte CSV input
- random-token and random-byte M programs
- extreme M values: huge durations, counts and offsets
