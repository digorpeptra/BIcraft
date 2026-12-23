# Known gaps: open entries

The full entry of every open gap, moved unedited from `gaps.md` on 2026-11-25 and kept up to date
since. The one-line summary of each is in [gaps.md](gaps.md); closed entries are in
[history/gaps-done.md](history/gaps-done.md).

## P1

### G10. Large-model storage layouts have not been seen — fixed

- **Status.** Fixed on 2026-10-14 by the large-model oracle
  ([`vertipaq-large.md`](formats/vertipaq-large.md),
  `crates/vertipaq/tests/large.rs`, data local only): synthetic models of 1M, 5M and 20M rows,
  200 tables, multi-segment and multi-partition columns, 5M distinct strings, Huffman pages,
  every data type with blanks, relationships and hierarchies, processed by a local engine instance.
  - Reader: all 968 user columns match the engine's DAX aggregates; two reader bugs fixed
    (`.hidx` bins spilling to the overflow list, 1-bit Huffman codes).
  - Encoder and system tables: byte-identical with the engine on every file but one RLE
    allocation (3 392/3 394 column files, 1 888/1 890 `H$`, 202 `R$`, 12 `U$`); rules fixed for
    `bookmark_bits`, `.hidx` growth, string page size and compression, value-encoded doubles,
    statistics.
  - Restore: images with every hash column re-encoded and every system table rebuilt load
    into the engine (AMO `ImageLoad`) and answer every query identically.
  - **Incremental refresh and rare layouts** (second round, `vertipaq-large.md` §5; cases
    `incr`, `hybrid`, `rare`, small, data local only): a table with a refresh policy and 8
    policy-range partitions (one DirectQuery in hybrid mode), and columns of blanks, one-value
    and 100 000-character strings, int64 near ±2^62, scaled doubles, int64 sweeps. Every
    column decodes like the engine; BIcraft's metadata-only save (measure added) and
    structural save (rename, column removed, table + relationship added, new columns on the
    8-partition table) load into the engine with the policy, partitions and every answer
    intact; re-encoded images of all three load too.
  - Fixed: columns of blanks have no `.dictionary` (reader, `bicraft-pbix`, preview, encoder);
    1-bit Huffman pages decode to 8 characters per byte (reader bound); empty partitions and
    negative double magnitudes (encoder); the int64 hash-versus-value choice (at most 20 rows
    per distinct value, ids below 2^31: 117/117 engine columns); new columns on
    multi-partition tables (structural writer); the RLE statistics are sums over segments and
    partitions.
  - **Left (minor, no load impact):** `General` class and ids 0/1 (never produced),
    `DictionaryStorage.Size` beyond the fitted formulas, the RLE allocation of re-sorted
    segments, the exact int64 threshold (20–22 rows per value), replacing the data of a
    multi-partition table (refused), skipping `H$` for new columns of hybrid tables (the
    engine materializes none; it loads ours).
- **What (original).** One local sample does not cover these:
  - **Segments and partitions.** Multi-segment and multi-partition columns. Only segment 0 has been
    seen, so the `.idf` naming for later segments, the default segment size and blank packing are
    unknown (`vertipaq.md` open questions, `abf.md` "Naming of multi-segment `.idf` files").
  - **Strings.** Huffman-compressed string pages: `decode_bits` is unknown.
  - **Rare encodings.**
    - Some `XMRENoSplit` widths and the `General` compression class.
    - Data ids 0 and 1 in user columns.
    - Inconsistent `DistinctStates` statistics.
  - **Pbixray cross-check.** 4 of 44 real columns could not be cross-checked against pbixray.
  - **Incremental refresh.** Policy-range partitions are mapped (G16); their data layout is unobserved.
- **Why it matters.**
  - Reading data, and writing it once G1 lands, may fail on exactly the models where users need a
    tool most.
  - Model metadata is not affected.
- **Where.** `crates/vertipaq`, `crates/abf`, `docs/formats/vertipaq.md` §"Open questions".
- **Effort.** S for what is left.
- **Depends on.** Nothing.
- **Storage mode authoring (2026-11-19).** `table.set_storage_mode` writes Import, DirectQuery
  and Dual (composite models) with Desktop's rules, and the Model view shows and changes them
  ([model-objects.md](formats/model-objects.md), "Storage mode"). Left:
  - **DirectQuery execution, first lot (2026-11-30).** `view.set_direct_query
    {allow_connectors, max_rows?}` lets the session read DirectQuery tables from their sources
    live (BIcraft's own design, [model-objects.md](formats/model-objects.md) "DirectQuery
    evaluation"): the table's M query runs through the connector with the model's columns
    selected and, for a visual whose measures cannot widen the filters, its whole-number and
    logical filters on that table folded into the source query; the rows are cached for the
    session (cleared by the command, `model.refresh` and query edits), capped by `max_rows`
    ("too many rows for DirectQuery evaluation"), and DAX runs over them; results carry a
    `direct_query` note and the status bar says so. Without the connector allowed, "not
    evaluated: DirectQuery" stays, with the reason.
  - **DirectQuery aggregations sent to the source (2026-12-01).** A visual whose values are
    only implicit `Sum`/`Min`/`Max`/distinct `Count` and measures that are one `SUM`, `MIN`,
    `MAX`, `COUNT`, `COUNTA`, `AVERAGE`, `COUNTROWS` or `DISTINCTCOUNT` of one DirectQuery table,
    grouped and filtered by that table's columns, gets groups from a `GROUP BY` query (a
    `Table.Group` that folds; `folds_group` on Snowflake, Databricks and SQL Server) and is
    evaluated over them on a copy of the model; the `direct_query` note says `path: aggregate`
    or `rows`. Tested on the fake Snowflake account, the fake Databricks warehouse and the fake
    TDS server: the same values as from the rows.
  - **DirectQuery, third lot (2026-12-01).** Implicit `Avg` and `CountNonNull` fields are
    answered from the groups (a hidden measure of the groups' sums and counts, the field keeping
    its name and kind). Filters sent to the source now include whole-day dates, `IN` lists
    (`List.Contains` → `IN (…)`, values bound) and text conditions: BIcraft reads the column's
    distinct source values with a folded grouping, keeps those whose stored text (or a text the
    model stores as the same value) satisfies the condition, and sends them as an exact list, so
    the source's own collation never decides (Snowflake, Databricks: binary; SQL Server: only
    `BIN`/`BIN2` columns, which compare up to trailing spaces as the model stores them; a
    case- or accent-insensitive SQL Server column keeps the visual on the rows; since
    2026-12-13, G141, such a column, and a case-insensitive MySQL, Snowflake or Databricks one,
    is read and filtered under an explicit binary collation, the list holding every source
    variant of the model's values). A visual whose
    columns belong to tables related to the fact many-to-one, single direction, on whole
    numbers, DirectQuery or Dual tables of the same connection, sends one query: the dimension
    selects are `LEFT JOIN`ed on their non-null keys (`Table.NestedJoin` +
    `Table.ExpandTableColumn`, folded by `folds_join` on the three SQL connectors), grouped by
    the dimension columns, with the dimension's filters in its select; a dimension whose key is
    not unique at the source (checked with two folded queries, kept for the session) leaves the
    visual on the rows, since the join would repeat fact rows. Tested on the fakes:
    same values as from the rows, the statements' text, hostile texts (quotes, an injection
    attempt, unicode, `#(lf)`) bound and never in a statement. A join with no column list
    (never built by the M evaluator, which names the table's columns before a join) lists each
    joined column once on every connector (2026-12-10).
  - **DirectQuery, more folding (2026-12-17).** A table of several partitions is read as
    `Table.Combine` of their queries, which folds into one `UNION ALL` (filters in each branch)
    when they are tables of one connection with the same columns (`folds_union`: PostgreSQL,
    MySQL, SQL Server, Snowflake, Databricks); else each partition is read and combined here, the
    note saying so. Snowflaked dimensions (fact → product → category → segment, at most 5 steps,
    the only path) are joined in the same `GROUP BY`, every step's key checked unique; a visual
    with a group whose chain breaks at a middle table reads the rows (the copy cannot give that
    group's blank row as DAX does). Measures activating one inactive many-to-one relationship by
    `USERELATIONSHIP` are joined on it. A Dual table read alone with no imported rows stored (a
    cache miss) is read from its source. Tested on the five fakes: the statements' text and the
    same values as from the rows. Left: both-direction and many-to-many relationships,
    snowflakes with broken chains, a visual mixing `USERELATIONSHIP` measures with others, and
    richer measures read the rows; nothing compared with Desktop.
  - **DirectQuery, text keys (2026-12-18).** A relationship on text keys is joined at the source
    too, the keys compared exactly or up to trailing spaces: under the column's binary or padded
    collation, or, for a case- or accent-insensitive one (MySQL, SQL Server, Snowflake,
    Databricks), under the explicit binary collation written on both sides of the `ON`
    (`JoinKey::collation`), never under the case-insensitive collation itself, whose
    equivalences are not the model's. Before the join is sent, the distinct values of both keys
    are read at the source (at most 100 000 each, kept for the session): each value the model
    identifies with a dimension key (its text identity) must be spelt one way, else the visual
    reads the rows. Tested on the five fakes, whose joins now follow the column's collation: the
    statements' `ON` and the same values as from the rows; a key the fact spells three ways is
    left on the rows. Left: text keys spelt several ways (an `UPPER` on both sides would match
    ASCII case variants), a MySQL key without a known collation and SQL Server text in other code
    pages read the rows.
  - **DirectQuery, mixed relationships and broken snowflakes (2026-12-18).** A visual mixing
    measures that activate an inactive relationship (`USERELATIONSHIP`) with measures of the
    active ones, or measures activating different relationships, sends one folded `GROUP BY` per
    relationship (a pass), each over the same group keys; the model copy holds every pass's
    groups one after the other (each pass's hidden columns blank in the others', each
    relationship's column holding the joined key only where its pass joined it) and keeps the
    model's relationships, each activating measure wrapped in its own `USERELATIONSHIP`, so a
    group one pass lacks is blank for its measures, as DAX does. A `DISTINCTCOUNT` beside another
    pass keeps the rows (the other passes' groups would count its key again in the blank row). A
    snowflake whose chain breaks at a middle table keeps its folded `GROUP BY` for the fact, and
    the copy holds the dimensions the visual reads as the source holds them (read whole, with the
    filters that can be sent), since which groups take the broken rows depends on rows no group
    names. Tested on the five fakes against the rows (`activated`, `snowflaked` in
    `direct_query_fold_tests.rs`), each check seen failing without its change. Left: text keys
    spelt several ways: the M join folds only keys that are columns of the joined tables
    (`fold_nested_join`'s `join_keys`), so an `UPPER(l) = UPPER(r)` join needs a computed key
    (`Table.AddColumn` of `Text.Upper`, ASCII values only) folded as a join key on every SQL
    connector first; both-direction and many-to-many relationships.
  - **DirectQuery, keys spelt several ways and both-direction relationships (2026-12-18).** The M
    join folds a key computed by `Table.AddColumn` of `Text.Upper([k])` or
    `Text.Upper(Text.TrimEnd([k], " "))` on both sides into `UPPER(RTRIM(k))` in the `ON`
    (`JoinKey::upper`, `Source::folds_upper_key`: PostgreSQL, whose `UPPER` runs under
    `COLLATE "C"`, MySQL, SQL Server, Snowflake, Databricks; under the key's explicit binary
    collation where it has one), for DirectQuery evaluation only (`stored_text`); a table read with
    the added column computes it here. A text key whose values are spelt several ways is joined
    so when every distinct value of both keys is ASCII, two values have the same upper-cased text
    without trailing spaces exactly when the model identifies them, and no two dimension keys do
    (`text_join`); else (a value outside ASCII, a key joined through another dimension) the
    visual reads the rows and its note says why (`direct_query.rows_because`). A both-direction
    relationship to a dimension the visual reads directly is joined when every filter of the
    visual is on the fact and there is one pass; a filter on another table keeps the rows, named
    in the note when the visual's groups were built (a filter on a column the visual does not
    show can stop them earlier, and the note then names no reason). Tested on the five fakes
    against the rows (`text_spelt`, `both_ways` in `direct_query_fold_tests.rs`;
    `joins_on_upper_cased_text_keys_fold_for_stored_text` in `bicraft-data`), each seen failing
    without its change. Left: many-to-many relationships; both-direction ones under a filter on
    another table, in a snowflake, beside another pass or for a dimension only `RELATED` reads;
    keys spelt several ways with values outside ASCII or joined through another dimension; a
    reason in the note for every visual that reads the rows.
  - **DirectQuery, many-to-many relationships, both-direction filters elsewhere and reasons
    (2026-12-18, later lot).** A many-to-many relationship (`toCardinality` many) from the fact to
    a dimension the visual reads directly, in a visual of one pass, is answered from groups
    without a join (`relation_many`, `Dim::many`): the fact's column of the relationship is a
    group key of its `GROUP BY` and the copy holds the dimension read whole (`whole`), so DAX
    relates each group to every dimension row of its key, none to a key the dimension lacks (no
    blank group) and counts each in the total once, as over the rows; `DISTINCTCOUNT` and
    averages stay exact (the counted column is a key too), so they fold rather than read the rows.
    A both-direction relationship is now joined also when a filter sits on a dimension joined to
    the fact directly that filters it one way (the copy narrows the fact's groups as the rows, and
    the both-direction dimension sees those groups); a filter on that dimension itself, on a table
    reached through another one, or a second pass keeps the rows. Every visual that reads the rows
    once groups were tried now names why in `direct_query.rows_because` (the stage `grouped` or
    `compute` stopped at: security, features, measures, filters, the fact, passes, tables, columns,
    row expressions, a key held twice, the grouped query). Tested on the five fakes against the
    rows (`many_to_many`, `both_ways`, `hostile` in `direct_query_fold_tests.rs`), each seen failing
    without its change. Left: many-to-many relationships read by `RELATED`, in a snowflake or
    beside another pass; both-direction ones under a filter on the dimension itself or a table
    reached through another one, in a snowflake, beside another pass or for a dimension only
    `RELATED` reads; keys spelt several ways with values outside ASCII or joined through another
    dimension; a fact column both joined to one dimension and grouped for a many-to-many one.
  - **DirectQuery, many-to-many and both-direction relationships everywhere, keys beyond ASCII
    (2026-12-19).** A many-to-many step of a snowflake, and every table reached through one, is
    read whole like a many-to-many dimension, the table before it holding the relationship's
    column (a group key of the fact, or a column of the joined dimension before it); a
    many-to-many dimension is answered beside another pass too (`Dim::apart`, formerly
    `Dim::many`; `chain`, `grouped`).
    A dimension whose relationship's column the groups also hold as it is (the column of a
    many-to-many dimension, or one the visual shows or counts) is read whole rather than joined,
    with every table joined after it. Every active many-to-one relationship filtering both ways is
    joined as one filtering one way, whatever the filters, in snowflakes, beside other passes and
    for dimensions only `RELATED` reads: the copy keeps the relationship, the groups hold every
    column a filter reads, and a dimension row no group names has no fact row a filter could keep
    (`relation`; the reason `BOTH_WAYS` is gone). Keys spelt several ways with a value outside
    ASCII, or joined on a column of a dimension joined before it, are joined upper-cased when the
    source's own upper-casing, read back as the distinct pairs (value, key met) of the same folded
    join, meets each value with exactly the dimension key the model relates it to, and no two
    dimension keys share a Unicode upper-casing (`upper_agrees`); else the rows, the note naming
    non-ASCII keys. `RELATED` across a many-to-many relationship is an error in DAX over the rows
    as over groups: nothing to fold. Tested on the five fakes against the rows
    (`many_to_many_chained`, `joined_and_many`, `both_ways`, `text_beyond_ascii`, and `hostile`,
    `hostile_hops`, `hostile_hops3`, `snowflaked` and `text_keyed`, whose both-direction and
    non-ASCII cases now fold), each seen failing without its change; PostgreSQL's fake now
    upper-cases ASCII letters only under `COLLATE "C"`, as PostgreSQL does. Left: a snowflake
    beside another pass, a relationship filtering both ways or many-to-many activated by
    `USERELATIONSHIP`, text keys the source's upper-casing meets otherwise than the model (`é`
    beside `É` on a source that upper-cases `é`), a MySQL key without a known collation and SQL
    Server text in other code pages read the rows; nothing compared with Desktop.
  - **DirectQuery, snowflakes beside other passes, activated both-direction and many-to-many
    relationships, keys the source upper-cases otherwise (2026-12-20).** A snowflake is joined in
    every pass of a visual that mixes measures activating a relationship (`USERELATIONSHIP`) with
    others, its first step on the relationship the pass activates when that one links the fact
    to the step's table (`chain`'s `over`, `many_step`). An activated relationship filtering both
    ways is joined as one filtering one way, the copy keeping it (`activated_relation`); an
    activated many-to-many one has its dimension read whole, the pass's groups keyed by the
    fact's column (`activated_many`). Text keys no join of the source matches as the model does
    (a source upper-casing `ß`, `é` or the Turkish `i` otherwise than the model) no longer read
    the rows: the fact is grouped by its key as stored, under the explicit binary collation, the
    dimension is read whole, and DAX relates the two in the copy (`text_join` gives
    `KeyJoin::Whole`, `Grouped::apart`); a dimension only `RELATED` reads keeps the rows. A key
    the source cannot compare exactly keeps the rows and the note now names the collation (`COLLATION`, formerly reported
    as a key not unique): a MySQL column of an unknown collation or outside utf8mb4, a SQL Server
    `char` or `varchar` in a code page without a known binary collation. SQL Server `char` and
    `varchar` in Windows code pages 1250, 1251, 1253, 1255 to 1258 and 874 are compared under
    the `_100_BIN2` collation of the same code page (`TypeInfo::binary_twin`, `code_page`);
    Turkish (1254) is left out, its `UPPER('i')` being `İ`. Tested on the five fakes against the
    rows, over a key in two groups, fact keys missing from the dimension, a blank key, mixed
    case, `é` beside `É`, `ß` beside `SS` and the Turkish dotted and dotless `i`
    (`snowflake_beside_pass`, `activated_both_and_many`, `text_whole`, `text_unknown`, and
    `text_beyond_ascii`, whose dimension holding `É` beside `é` now folds on MySQL, SQL Server,
    Snowflake and Databricks), each seen failing without its change; on PostgreSQL, which
    upper-cases ASCII letters only, `text_whole` is answered by the upper-cased join as before.
    Since 2026-12-20 a `RELATED` through middle tables in a pass activating a relationship is
    joined too, its first step on the activated relationship, as `RELATED` follows it there
    (G204, `related_through_middle_in_pass` over the five fake servers, seen failing without the
    change). Left then: MySQL latin1 keys (a `latin1_bin` join would change how literals compare)
    and SQL Server keys in the Turkish or a double-byte code page kept the rows (done on
    2026-12-21, next block); nothing compared with Desktop.
  - **DirectQuery, keys in other character sets and code pages (2026-12-21).** A MySQL text
    column in another character set than utf8mb4 (latin1, utf8mb3, …), whatever its collation,
    is compared converted to utf8mb4, the text the connection receives, under `utf8mb4_bin`
    (`CONVERT(c USING utf8mb4) COLLATE utf8mb4_bin`, `types::CONVERTED_BIN` and the dialect's
    `collate`): exact up to trailing spaces, literals included, where `COLLATE latin1_bin` would
    compare a utf8mb4 literal converted to latin1 (a character latin1 lacks becoming `?`). Its
    keys are joined as stored, joined upper-cased, or answered from the fact's groups beside the
    dimension read whole, as utf8mb4 ones are, and its text conditions are sent (G141). SQL
    Server `char` and `varchar` in a code page BIcraft uses no binary collation of (Turkish 1254,
    whose `UPPER('i')` is `İ`; the double-byte code pages 932, 936, 949 and 950, where a
    `_BIN2` collation compares bytes and two byte sequences may decode to one character; a code
    page BIcraft does not know) are compared as the Unicode text BIcraft reads them as,
    `CAST(c AS nvarchar(max)) COLLATE Latin1_General_100_BIN2` (`types::UNICODE_BIN2`), so no
    join meets the Turkish upper-casing and no comparison separates two spellings the client
    reads as one; the single-byte code pages keep the `_100_BIN2` collation of their own code
    page, which an index can serve. Tested against the rows on the fakes, which now refuse an
    explicit `COLLATE` of another character set on such a column and upper-case `i` to `İ`
    under a Turkish collation: MySQL latin1 keys joined, joined upper-cased and with `é` in the
    fact beside `É` among the keys and keys the dimension lacks
    (`mysql_text_keys_in_latin1_are_answered_from_groups`), latin1 text conditions
    (`mysql_text_conditions_in_latin1_are_sent_converted_to_utf8mb4`); SQL Server Turkish keys,
    `izmir` beside `Izmir` and the dotted and dotless `i`
    (`sql_server_turkish_varchar_text_keys_are_compared_as_unicode`), Japanese and Chinese keys
    (`sql_server_double_byte_varchar_text_keys_are_answered_from_groups`); each seen failing
    without its change. Left: a MySQL key whose collation could not be read keeps the rows, the
    note naming the collation; a SQL Server key under a binary Turkish or Azeri collation
    (`Turkish_BIN2`, compared as it is) is still joined upper-cased under its own collation when
    its values are ASCII spelt several ways, where `UPPER('i')` is `İ` (found reading the code,
    not tested: its binary twin could be the Unicode comparison too); SQL Server text in code
    pages other than 1252 or UTF-8 is decoded
    only through the `nvarchar` cast the folded queries write (a native query's `varchar` in
    such a code page is an error asking for the cast); nothing compared with Desktop.
  - One DirectQuery source group: limited relationships between two DirectQuery sources are not
    detected; Desktop's "minimum set" of Dual tables is approximated by every DirectQuery table
    on the one side; an Import table a PBIX stores cannot change mode (edit a PBIP).
  - Nothing opened in Desktop.
- **Incremental refresh authoring (2026-11-19).** `table.set_refresh_policy` and
  `table.remove_refresh_policy` write a table's `refreshPolicy`, checked against the RangeStart and
  RangeEnd parameters and the query's filter step, from a table's menu › Incremental refresh
  ([model-objects.md](formats/model-objects.md), "Incremental refresh policy"). Left:
  - BIcraft does not apply the policy (no range partitions are created; the service does it).
  - The filter step check finds references to RangeStart, RangeEnd and `Table.SelectRows`, not
    which bound has the equal sign; the polling expression is BIcraft's own text.
  - Nothing opened in Desktop or published.

## P2

### G12. Thin PBIX not yet opened against a published model (M3.2)

- **Not pursued, by the maintainers' decision (2026-11-24).** Opening a thin PBIX signed in,
  against a model published in the Power BI service, needs a Power BI account, a published
  dataset and a sign-in BIcraft never makes; it is accepted as a known limitation. BIcraft
  reads and edits a thin report's report, and reports its live connection: `file.open` and
  `file.inspect` give `live_connection` (`type`, `data_source`, `catalog`, read from the
  `Connections` part; the rest of the connection string is never shown), the snapshot's
  `source.live_connection` too, and the model error and the Model view say that the model is
  published in the Power BI service, that BIcraft does not sign in, and that this is not pursued
  (tests: `a_thin_reports_live_connection_is_read_without_the_rest_of_its_string` in
  `crates/pbix`, `a_thin_pbix_says_its_model_is_published_and_not_opened` in `crates/engine`,
  `a_thin_report_says_its_model_is_published` in `crates/ui`).
- **Seen in Desktop (2026-11-23, Power BI Desktop 2.159.1231.0, Store edition, not signed
  in).** A thin PBIX BIcraft wrote (`write_thin_pbix_documents`, one page with a card on a
  measure; `Connections` = `pbiServiceXmlaStyleLive`, `Data Source=powerbi://…/myorg/<workspace>;
  Initial Catalog=<model>`) shows an error dialog ("object reference not set to an instance of
  an object") and Desktop then opens a blank untitled report: no page of the file, no visual.
  The same package with only `Connections` changed to `analysisServicesDatabaseLive` and an
  unreachable `localhost` server gets Desktop's "cannot connect" dialog (Retry, Edit, Cancel)
  instead, so the parts are read and the failure is tied to the service connection while
  signed out. Whether a signed-in Desktop binds the minimal connection string is still open.
- **What.** These parts of a thin PBIX are unverified (`pbit.md` open questions):
  - the minimal connection string (`Data Source=…;Initial Catalog=…`)
  - percent-escaped part names
  - the mashup package version `2.130.0.0`
- **Why it matters.** The file may not open, and the first user to try it finds out.
- **Where.** `crates/pbixwriter`, `docs/formats/pbit.md`.
- **Effort.** S.
- **Depends on.** A published dataset to connect to.

### G14. Report validation does not check everything

- **Done.** Data roles are checked per built-in visual type (role names, kinds, field counts and
  accepted combinations from black-box tests against Desktop 2.158, `docs/formats/visual-roles-bb.md`)
  in `visual.add`, `visual.bind`, `report.apply` and `report.validate`. Report-level measures
  (`reportExtensions.json` / legacy `modelExtensions`) are read, their DAX validated against the
  model, bindable by name, and edited with `report_measure.*`.
- **Done (2026-10-14).** `report.validate` also checks (`crates/engine/src/report_checks.rs`,
  `docs/formats/pbir.md` "Report validation against Desktop"):
  - every filter container (report, page, visual, bookmark filter states): the filter `type`
    against its field (relative dates need a date column; categorical types on measures) and the
    shape of its conditions (`TopN` subquery, relative dates, value lists), text operators on
    non-text columns, literals of the wrong type for their column;
  - `Hierarchy`, `HierarchyLevel` and `PropertyVariationSource` references in visuals, filters and
    bookmarks against the model's hierarchies, levels and date variations;
  - bookmark targets: active page, section pages, visuals and groups, captured visual types,
    target visuals.

  Calibrated with Desktop 2.158 through UI Automation on generated projects: what makes a visual
  show an error (relative date on a non-date, wrong literal type, text operator on a number,
  missing hierarchy or level) is an error; filter types Desktop runs anyway are warnings; Desktop
  opens and applies bookmarks whatever they point to, so bookmark findings stay warnings.
- **Done (2026-10-15).** Condition `kind`s (scatter chart, bubble map, Azure Maps: with details,
  X/Y must be summarized) and the "hierarchically related" rule of multi-field slicers and list
  slicers (Desktop's relationship-chain search over active relationships) are errors; a scorecard
  with a field is an error; Q&A and AI narratives visuals warn (fields ignored, Q&A retired in
  February 2027). Checked in Desktop 2.158 on generated PBIX files (`docs/formats/visual-roles-bb.md`,
  "Kinds and relationships"), plus: relative-date filters on a
  measure break the visual (error, as encoded), `VisualTopN` with an item count or a plain list runs
  (as encoded), a generated `reportExtensions.json` opens and its measure shows. No new error or
  warning on the 32 local reports (incl. the render-oracle reports).
- **Done (2026-11-24).** `report.validate` also checks the column a field takes from a date
  variation's date table (`Column` over a `PropertyVariationSource`, an auto date/time level
  bound without its hierarchy): a column the date table lacks is an error (a warning in
  bookmarks), next to the existing check of the variation's name
  (`date_variation_columns_are_resolved`). Legacy-layout report measures: `report_measure.add`
  and `.set` write the shape Desktop writes in `config.modelExtensions` (LO-report:
  `dataType` as its `PrimitiveType` code from `microsoft/powerbi-visuals-utils-typeutils`,
  `errorMessage`, `hidden`, `formulaOverride`, `formatInformation`), and `report.validate` warns
  on a `dataType` that is no known code and on a document a PBIR save would leave out
  (`legacy_layouts_take_and_check_report_measures`).
- **What is left.**
  - Legacy report measures: a legacy layout without `modelExtensions` still refuses
    `report_measure.add` (the first extension's name and place were not observed);
    `description` and `display_folder` are refused there (their legacy names are only inferred);
    `formatInformation.format` is written `General` as observed, its meaning unknown; a legacy
    layout edited this way was not opened in Desktop (a legacy layout with `modelExtensions` is a
    report connected to a published semantic model, which the test machine has no access to).
  - Maps with a wrong kind not tried in Desktop (map visuals are disabled on the test machine;
    verdict from the capabilities).
  - Date variations bound as a `Column` over the `PropertyVariationSource`: Desktop 2.160 drew an
    empty visual without a message even for a resolved variation (below), so that form's
    verdicts are unconfirmed; BIcraft never writes it.
- **Checked in Desktop (2026-12-01, 2.160.1151.0 Store, French UI).** PBIP projects BIcraft wrote,
  opened as a black box ([formats/pbir.md](formats/pbir.md) "Hierarchies and date variations"):
  - date variations through their hierarchy level: a wrong variation name or a level the
    hierarchy lacks makes the visual show "one or more fields have a problem", the resolved one
    draws, matching `report.validate`'s errors;
  - a scatter chart with Sum(Amount) in X and Y under one `queryRef` (as BIcraft writes it) draws
    its points; with `Sum(Sales.Amount)1` in Y the visual shows "couldn't retrieve the data", as
    `report.validate` already said (an error, with `report.repair`, since before this check);
  - a one-to-one relationship crossing in both directions opens; the same with single
    direction is not opened (Desktop falls back to an empty untitled report), as
    `relationship.add` and `model.validate` already refuse it.
- **Where.** `crates/visuals/src/roles_bb.rs`, `crates/engine/src/roles.rs`,
  `crates/engine/src/report_measures.rs`, `crates/engine/src/report_checks.rs`.
- **Effort.** S.
- **Depends on.** A model with auto date/time tables for the variation case.

### G16. `metadata.sqlitedb` objects that are not mapped — mostly fixed

- **Done.** Every object TOM exposes is read and, where no stored data depends on it, written
  through one declarative mapping (`crates/metadata/src/spec.rs`): translations, linguistic
  metadata, perspectives, calculation-group selection expressions, refresh policies and
  policy-range partitions, calendars, related column details, alternateOf, data coverage
  definitions, data sources, query / entity partition sources, functions, and annotations,
  extended and changed properties on every object. Checked on Desktop's engine in both
  directions (engine-written files read equal to the engine's TMSL; files written by BIcraft
  loaded by the engine and scripted back equal); fixtures in `crates/metadata/tests/engine`,
  status table in `metadata-sqlitedb.md` §"Nested objects".
- **Done 2026-10-14.**
  - Compatibility level 1000000 on the same engine (case `preview`): sets and perspective sets
    (the engine needs sets enabled), `bindingInfoCollection`,
    `analyticsAIMetadata`, `excludedArtifacts` on model / table / expression,
    `metadataAccessPolicy`, the Direct Lake indexing behaviors; read and add / change / remove
    written and loaded back by the engine. The earlier "no TMSL shape" verdict came from a wrong
    collection name (`bindingInfos`) and a too-low level. `metadata-sqlitedb.md`
    §"Compatibility level 1000000".
  - Encrypted data-source secrets: opaque, listed by `encrypted_secrets`, kept byte for byte by
    every write; the engine still decrypts them after loading a file BIcraft rewrote. Adding a
    data source stays refused (the engine requires an encrypted credential or connection
    string). §"Encrypted data-source secrets".
  - Direct Lake: Desktop's engine refuses `mode: directLake` at every level ("not available in
    this product") but accepts the same entity partition in DirectQuery mode; the row shape,
    the framing tables (`DeltaTableMetadataStorage`, `ParquetFileStorage`,
    `DeltaTableColumnStorage`) and the `parquet` source code are documented from that and the
    published TOM, and Direct Lake rows read and survive metadata edits (synthetic test).
    §"Direct Lake".
  - Removing a table now also removes its sets (regression test); BIcraft's TMDL round-trips
    the new kinds (`excludedArtifact`, `analyticsAIMetadata`).
- **What is left.**
  - A Fabric-written Direct Lake file, to observe filled framing rows and confirm the
    `parquet` source's `location` column (inferred, unobserved).
  - Not TOM objects at all, so not mapped: partition `MAttributes`.
  - TMDL spelling of the level-1000000 objects: the public TOM serializer (17.0.87.18) does not
    know them, so BIcraft's spelling follows TOM's naming rules without a reference.
  - Writes not confirmed on the engine: Azure AD role members (an offline engine cannot load
    them), removing functions / query groups / data sources, adding or removing refresh policies.
  - Unknown enum codes are dropped; compatibility level and database name are left empty; measure
    `DataType` is written as variant for non-literal expressions.
- **Why it matters.** Models that use these features lose information when read, or show it
  incompletely to agents.
- **Where.** `crates/metadata`.
- **Effort.** S for what is left.
- **Depends on.** A Fabric sample for filled Direct Lake framing rows.

### G17. Writer behaviour Desktop has not confirmed — mostly fixed

- **Status.** Mostly fixed on 2026-10-15, with variants of a PBIX BIcraft built, loaded by the
  engine of Desktop 2.158.1304.0 (`ImageLoad`) and opened in Desktop (cases
  `variants` / `chunks` / `markers`; `xpress9.md` §6.2):
  - single-threaded framing: accepted at every size tried; a bare ABF also opens;
  - session signature: any constant loads (0, all ones, ours); a change mid-stream, a wrong
    header CRC or restarted block indices are refused;
  - chunk size: at most 2 MiB (2 MiB + 1 byte is refused, by Desktop too). **Fixed:** the writer
    refused nothing up to 4 GiB and took up to 64 MiB from a sample; it now refuses more than
    2 MiB;
  - other windows and MTF settings load (the writer keeps Desktop's);
  - ABF `ErrorCode` true without markers fails: the flag is honoured; Power BI never sets it;
  - restore checks: `DBPROPERTIES` markers and row times moved to 1970 or 2174 load;
  - `DictionaryStorage.Size`: **fixed**, derived from 702 engine dictionaries and three sweeps
    of our own; long, real and string dictionaries follow the engine's in-memory hash table
    (`vertipaq.md`, "Dictionary size"), exact without hash collisions (the engine's 64-bit and
    string hashes are not identified, so their 12- or 8-byte collision entries are left out).

  Left: other Desktop releases (schema drift; only 2.158 is installed here), Excel CRC markers
  and `ApplyCompression` (no sample), the two hash functions.

- **What.** These have not been checked against Desktop:
  - **XPress9 framing.**
    - Whether a single-threaded `DataModel` stream is accepted at any size. The writer only
      emits that form. Accepted so far up to the local samples' 0.9 MiB of ABF, including
      parts of 15 chunks whose blocks were compressed independently (`CompressionMode::Fast`,
      fresh MTF state per block, renumbered indices; checked 2026-10-14). A local engine instance's
      AMO `ImageLoad` also accepted single-threaded images of 578 MB and 845 MB of ABF, where
      its own `ImageSave` writes the multithreaded form (`vertipaq-large.md`, 2026-10-14).
    - The content-derived session seed (any constant signature loads, `xpress9.md` §6.2).
    - The 2 MiB chunk size, which is inferred.
  - **ABF CRC markers.** Excel backups are unsupported. `ApplyCompression` (xpress8) is
    unsupported.
  - **`metadata.sqlitedb` schema drift.** Only Desktop 2.158 has been seen.
  - **Restore checks.** Whether a restore checks timestamps, storage names or the `DBPROPERTIES`
    markers. Seen with `ImageLoad`: replaced files keep their timestamps and storage names and
    load; stale `DictionaryStorage.Size` values load; `H$` tables are consistency-checked,
    `R$` indexes are not.

  Sources: `xpress9.md`, `abf.md`, `datamodel-abf.md`, `metadata-sqlitedb.md`.
- **Why it matters.** A file that opens with 2.158 may not open with other Desktop releases or
  other model sizes.
- **Where.** `crates/xpress9`, `crates/abf`, `crates/metadata`.
- **Effort.** Varies. Most items need a Desktop session per release.
- **Depends on.** The Desktop oracle (Windows only).

### G19. Gaps in the DAX type vocabulary — mostly fixed

- **Status.** Mostly fixed on 2026-10-13, with additive changes to `types.rs`; `signature()` is
  unchanged.
  - `Param::group` carries the engine's `REPEATGROUP` for `SUMMARIZECOLUMNS`, `SUMMARIZE`,
    `GROUPBY` and `ADDMISSINGITEMS`.
  - `Signature::min_args` carries their engine minimum. This removes 3 of the 8 arity deviations.
    The 5 left are justified probe artifacts and documented choices: `TRUE`, `FALSE`, `NOT`,
    `USERNAME`, `RANK`.
  - New kinds: `Dates`, `Calendar`, `MeasureRef`, `TableOrColumn`, `Relation`, `OrderBy`,
    `PartitionBy`, `MatchBy`, `KeywordOrScalar`.
  - The type checker binds the multi-section functions' arguments by shape and checks the order
    of their sections (oracle category `sections`).
  - Filter modifiers, 2026-10-14. The type checker marks `USERELATIONSHIP`, `CROSSFILTER`,
    `REMOVEFILTERS`, `ALLCROSSFILTERED`, `KEEPFILTERS`, `NONVISUAL` and `ALL()`/`ALLSELECTED()`
    without arguments as modifiers, with an internal marker. Their serialized result type and
    `signature()` are unchanged. It checks where each one stands, following engine rules probed
    with 100 corpus entries (category `modifiers`):
    - `misplaced-filter-modifier` errors, for example `COUNTROWS(KEEPFILTERS(…))`,
      `SUMX(REMOVEFILTERS(T), …)`, or `USERELATIONSHIP` outside a `CALCULATE` filter
    - `runtime-misplaced-filter-modifier` warnings where a measure's definition is accepted but
      evaluation fails, for example `COUNTROWS(REMOVEFILTERS(T))`
    - `ALL` and `ALLSELECTED` with arguments stay table functions
  - Signature corpus, 2026-11-23 (M11.40, [dax-oracle.md](dax-oracle.md) "Signature corpus"):
    the argument counts of all 472 catalogued functions and 3807 generated signature probes,
    recorded on the engine. 467 functions have the engine's counts (the 5 deviations above);
    3750 probes agree. The type checker now refuses constants for keyword, window and
    measure-reference parameters, table expressions for table references, constant filters,
    visual-calculation functions outside visual calculations, `IGNORE`-like functions outside
    their parent, calendar-only arguments without a calendar, and wrong row widths in
    `CONTAINSROW`/`TREATAS`.
  - Still open: `SAMPLEAXISWITHLOCALMINMAX`'s second section, and the 33 probe deviations of
    `PROBE_DEVIATIONS` in `crates/dax/tests/oracle/signatures.rs` (they cover 91 probes, 57 of which disagree): mostly
    `ADDMISSINGITEMS` and `SAMPLEAXISWITHLOCALMINMAX` section shapes, `INFO.*` functions this
    engine edition lacks or whose restrictions it checks against its own names, `TOPNSKIP`,
    `ISAFTER`/`ISONORAFTER` with 40 arguments, `EXTERNALMEASURE`, `TOCSV`/`TOJSON` given text.
    The M catalogue is recorded against Power BI Desktop's M engine (G108).

  The rest of this entry is the state before the fix.
- **What.**
  - **Flattened multi-section functions.** There is no repeat-group id per parameter, so these
    are flattened: `SUMMARIZECOLUMNS`, `GROUPBY`, `SUMMARIZE`, `ADDMISSINGITEMS`,
    `SAMPLEAXISWITHLOCALMINMAX`.
  - **Missing kinds.** There is no kind for:
    - keyword-or-scalar sort orders
    - `dates` arguments
    - calendar references
    - measure references
    - "table or column" (`DISTINCT`)
    - filter modifiers
  - **Arity.** 8 functions deviate deliberately from the engine.

  Source: `dax-functions.md` §"Gaps in the type vocabulary".
- **Why it matters.** Argument checks are weaker for these functions.
- **Where.** `crates/dax/src/types.rs` (frozen API), `crates/dax/src/catalog`.
- **Effort.** M.
- **Depends on.** Agreement to change the frozen `types.rs` API.

### G21. `bicraft-data` evaluates literals only (mostly fixed 2026-10-14)

- **Done.** `crates/data/src/m/` holds a sandboxed Power Query evaluator. The supported surface
  and the Desktop comparison are in [formats/data-sources.md](formats/data-sources.md), *Power
  Query (M)*.
  - **Language and library:** `let`, `each`, `try`, records and lists, Desktop's "Enter data",
    about 340 `Table.*`/`List.*`/`Text.*`/`Number.*`/`Date.*` functions, and `#duration` columns.
  - **Files:** `Csv.Document`, `Json.Document` and `Excel.Workbook` over `File.Contents`, under an
    explicit file root only.
  - **Caps:** depth, steps, time, rows and bytes.
  - **Options:** `SourceOptions` and `load_partition_opts` carry the file root, culture,
    shared queries and parameters, and the error mode.
  - **Desktop agreement:** all 36 Desktop-refreshed test tables are identical, plus 52 decimal
    probes and a typed load table (2026-10-14).
  - **Numbers:** M numbers are doubles or exact .NET-style decimals, as in Desktop: literals and
    number text with more than 15 digits stay decimal; `Number.Round` keeps the scale on ties
    (`2.675` → `2.680`); `Precision.Decimal`; decimal formats; decimals load exactly into
    whole-number and currency columns (`crates/data/src/m/decimal.rs`).
  - **Engine (2026-10-14):** `table.import {m}`, structural PBIX saves and the viewer run M
    queries with the model's culture and the queries/parameters they name; files only under an
    opt-in `data_root` (`crates/engine/src/datasrc.rs`). Text is stored as Analysis Services
    stores it (`TextStorage`: XML-invalid controls and trailing blanks dropped on import, one
    spelling per equal value, en-US = ASCII case only); a PBIX written this way matched Desktop's
    own refresh value for value (en-US, fr-FR).
  - **Folders (2026-10-14):** `Folder.Files` and `Folder.Contents` under an allow-list of roots
    (`SourceOptions::file_roots`), file contents read only when used, links never followed out
    of the roots; identical to Desktop on a synthetic tree (Desktop round 4), dates aside (UTC).
  - **External connectors (2026-10-14):** `Sql.Database`, `Web.Contents`, `OData.Feed`,
    `Python.Execute` and the other database, web and script connectors are never run:
    `Error::ExternalSource` ("external source, not evaluated"); the query is kept as written.
  - **Databricks and refresh (2026-10-23):** a connector interface in `bicraft-data`
    (`connect.rs`: lazy navigation and remote tables, folding of `Table.SelectColumns`,
    `RemoveColumns`, `FirstN` and `SelectRows` conjunctions in exact M semantics, everything else
    local) and the Databricks connector (`crates/databricks`: SQL Statement Execution API,
    parameterized SQL, polling, chunks, optional external links, retries, types), run only when
    the caller allows it: `model.refresh {allow_connectors: ["databricks"]}`, CLI `bicraft
    refresh`, MCP `refresh_model`. The rows, calculated tables and columns go to bicraft's own
    snapshot `.pbi/bicraft-data.bin` (`cache.abf` is never written), read by `dax.evaluate`,
    `report.render` and the viewer while it is newer than `cache.abf`. Token from
    `BICRAFT_DATABRICKS_TOKEN` (or a masked prompt), never stored or shown. 11 end-to-end tests
    against a local fake of the API, 5 engine tests, 11 evaluator tests
    ([formats/data-sources.md](formats/data-sources.md), *Connectors*).
  - **Snowflake (2026-11-30):** `Snowflake.Databases(server, warehouse [, [Role]])` now runs
    (`crates/snowflake`, `allow_connectors: ["snowflake"]`, refresh and the Power Query preview):
    Snowflake's SQL API v2 with a programmatic access token (`BICRAFT_SNOWFLAKE_TOKEN`, or the
    file `BICRAFT_SNOWFLAKE_TOKEN_FILE` names, or the CLI's masked prompt), navigation by name or
    listing, the Databricks folding with bind variables, polling, cancel, partitions (gzip),
    retries, size caps, types mapped from the result metadata. Tested against a local fake and once
    against one real trial account (`SNOWFLAKE_SAMPLE_DATA.TPCH_SF1.NATION`: 25 rows, the column
    types, a listing and folded filters) ([formats/data-sources.md](formats/data-sources.md),
    *Snowflake*).
  - **PostgreSQL (2026-12-02):** `PostgreSQL.Database(server, database [, [Query, CommandTimeout]])`
    now runs (`crates/postgres`, `allow_connectors: ["postgresql"]`, refresh, the Power Query
    preview, folding indicators and View native query): the PostgreSQL frontend/backend protocol
    3.0 in Rust over rustls TLS, SCRAM-SHA-256, md5 and (over TLS only) password sign-in, simple
    and extended queries with text and binary values, Desktop's `Schema`/`Item` navigation, the
    folding of selections, filters, lists, limits, sorts, groups and left joins into one `SELECT`
    (DirectQuery visuals too),
    user and password through `source.credentials` (memory only) or `BICRAFT_POSTGRESQL_USER`
    and `_PASSWORD`, privacy levels of kind `postgresql`. Tested against an in-process fake server
    (protocol, every sign-in, hostile answers, a fuzz smoke test) and once against a local PostgreSQL
    18.6 server ([formats/data-sources.md](formats/data-sources.md), *PostgreSQL*).
  - **MySQL (2026-12-02):** `MySQL.Database(server, database [, options])` now runs
    (`crates/mysql`, `allow_connectors: ["mysql"]`, refresh, the Power Query preview, folding
    indicators and View native query): MySQL's client/server protocol in Rust over rustls TLS,
    `caching_sha2_password` and `mysql_native_password` sign-in (the full path and the clear-text
    methods over TLS only), text result sets, the `Query`, `CommandTimeout`, `ConnectionTimeout`,
    `TreatTinyAsBoolean` and `ReturnSingleDatabase` options, `Schema`/`Item` navigation over
    `information_schema`, the folding of selections, filters, lists, limits, sorts, groups and
    left joins into one `SELECT` (DirectQuery visuals too; text kept local: MySQL's collations
    ignore case), user and
    password through `source.credentials {kind: "mysql"}` (memory only) or `BICRAFT_MYSQL_USER`
    and `_PASSWORD`, privacy levels of kind `mysql`. Tested against an in-process fake server
    (handshake, every sign-in, every type, error packets, hostile answers, a fuzz smoke test) and
    once against a local MySQL 8.4.13 server ([formats/mysql.md](formats/mysql.md)).
  - **IBM Db2 (2026-12-11):** `DB2.Database(server, database [, options])` runs over DRDA
    (`crates/db2`, written from The Open Group's DRDA V5 volumes): TLS from the first byte,
    `EXCSAT`, `ACCSEC`/`SECCHK` with a user id and password, `ACCRDB`, statements prepared in
    `NULLID.SYSSH200` (`PackageCollection` changes the collection) and read through
    `OPNQRY`/`CNTQRY` query blocks in the server's representation (both byte orders, EBCDIC
    parameters), `Schema`/`Item` navigation over the platform's catalog (Linux, UNIX and
    Windows, z/OS, i), the folding of selections, filters, limits (`FETCH FIRST`), sorts, groups
    and left joins into one `SELECT` (text kept local), user and password through
    `source.credentials {kind: "db2"}` (memory only) or `BICRAFT_DB2_USER` and `_PASSWORD`,
    privacy levels of kind `db2`, Get data's IBM Db2 database entry and Navigator. **No real Db2
    server was available**: tested only against an in-process fake DRDA server (every type,
    rows across query blocks, refusals, SQL errors, hostile answers, a fuzz smoke test and the
    `db2_replies` fuzz target) ([formats/db2.md](formats/db2.md)).
  - **SAP HANA (2026-12-13):** `SapHana.Database(server [, options])` runs over SAP HANA's SQL
    Command Network Protocol (`crates/hana`, written from SAP's protocol reference): TLS (never
    turned off for a `*.hanacloud.ondemand.com` host), the initialization request,
    `AUTHENTICATE`/`CONNECT` with `SCRAMPBKDF2SHA256` or `SCRAMSHA256`, `EXECUTEDIRECT`,
    `FETCHNEXT` and `CLOSERESULTSET`, every integer, `DECIMAL`, `REAL`/`DOUBLE`, text, binary,
    date and time (`DATE`/`TIME`/`TIMESTAMP`, `LONGDATE`/`SECONDDATE`/`DAYDATE`/`SECONDTIME`) and
    `BOOLEAN` value mapped to M types, large objects and spatial values refused by column, SQL
    errors as `DataSource` errors; the `Query`, `CommandTimeout`, `ConnectionTimeout`,
    `Implementation` and `EnableColumnBinding` options (`Distribution` accepted, ignored);
    `Schema`/`Item` navigation over `SYS.TABLES` and `SYS.VIEWS`, the folding of selections,
    filters, limits (`LIMIT`), sorts, groups and left joins into one `SELECT` (DirectQuery
    visuals' grouped query too; text kept local), user and password through
    `source.credentials {kind: "saphana"}` (memory only) or `BICRAFT_SAPHANA_USER` and
    `_PASSWORD`, privacy levels of kind `saphana`, Get data's SAP HANA database entry and
    Navigator. **No real SAP HANA server was available**: tested only against an in-process fake
    server (both sign-in methods, every type, rows across fetches, refusals, SQL errors, hostile
    answers, a fuzz smoke test) ([formats/hana.md](formats/hana.md)). Hardened 2026-12-13: after
    a `SCRAMPBKDF2SHA256` sign-in the server's own proof in the connect reply is checked, and a
    missing or wrong one stops the connection before any statement; the client proof's field
    count and the field length indicators follow SAP's own Apache-2.0 client (node-hdb), read
    because SAP's reference still could not be fetched; a decimal's exponent is bounded (no more
    thousands of digits from 16 bytes); a cargo-fuzz target `hana_replies` with its seeds.
  - **Spark and Impala (2026-12-13, client):** `crates/hive` (`bicraft-hive`) speaks HiveServer2's
    `TCLIService` from Apache Hive's Thrift IDL (Apache-2.0, read as a specification): Thrift's
    binary protocol (bounded decoder: size budget per reply, nesting cap), SASL `PLAIN` frames or
    bare messages (`NOSASL`, Impala's anonymous access) on TCP with TLS by default, or Thrift over
    HTTP with basic authentication; `OpenSession` (V10 asked, V6 or later required),
    `ExecuteStatement` run asynchronously and polled, `GetResultSetMetadata`, `FetchResults`
    until an empty row set (Hive's `hasMoreRows` is not trusted), `GetSchemas`/`GetTables`
    navigation, `CloseOperation`/`CloseSession`; every `TTypeId` mapped to an M type; the
    connectors `spark` (`ApacheSpark.Tables(server, protocol [, options])`, Standard and HTTP
    protocols, `BatchSize`, `HierarchicalNavigation`, `Implementation`) and `impala`
    (`Impala.Database(server [, options])`, port 21050), folding into one backtick-quoted
    `SELECT` (filters, limits, sorts, groups, left joins; text kept local) and
    `Value.NativeQuery` at the root. **No real cluster was available**: tested only against an
    in-process fake HiveServer2 server on every transport (`crates/hive/tests/fake_hive.rs`) and
    a fuzz smoke test of the reply parsers ([formats/hiveserver2.md](formats/hiveserver2.md)).
    Wired into the engine and the app the same day: `allow_connectors` `spark` and `impala` for
    previews, loads, refresh and DirectQuery (the grouped query sent in HiveServer2's SQL),
    credentials of kinds `spark` and `impala` in memory or from `BICRAFT_SPARK_USER` /
    `_PASSWORD` and `BICRAFT_IMPALA_USER` / `_PASSWORD` (Impala also anonymous), privacy levels
    and Data source settings, `source.navigate {kind: spark, protocol?}` (the flat
    `Schema`/`Item` list over `ApacheSpark.Tables(server, SparkProtocol.Standard | HTTP)`) and
    `{kind: impala}` (database then table steps over `Impala.Database(server,
    [Implementation="2.0"])`), `Value.NativeQuery`, the evaluator's `SparkProtocol.Standard` (0)
    and `SparkProtocol.HTTP` (2), and Get data's Spark and Impala entries; tested against the
    fake server only (`hive_tests.rs`, `direct_query_fold_tests::hive`,
    `get_data_spark_over_http_signs_in_lists_and_previews`,
    `get_data_impala_anonymous_lists_and_previews`).
  - **Hive LLAP (2026-12-13):** `ApacheHiveLLAP.Database(server, database, thriftTransport [,
    options])` and `AzureHiveLLAP.Database(server, database [, options])` (arities from Desktop
    2.159's `#shared`, names and options from the M function reference's mirror) run over the
    same client: transport 1 (TCP, SASL `PLAIN`, TLS, port 10500) or 2 (HTTPS, port 10501), Azure
    HDInsight over HTTPS (port 443, path `/hive2`); the options `ConnectionTimeout` and
    `CommandTimeout`; the session opens in the call's database (`use:database`) and the
    Navigator lists its tables and views by `Name` and `Kind`. Engine and app: `allow_connectors`
    `hivellap` and `azurehivellap`, credentials of those kinds (no anonymous access) or
    `BICRAFT_HIVELLAP_USER` / `_PASSWORD` and `BICRAFT_AZUREHIVELLAP_USER` / `_PASSWORD`,
    privacy levels, Data source settings, `source.navigate {kind: hivellap, server, database,
    protocol?}` and `{kind: azurehivellap, server, database}`, DirectQuery's grouped query, and
    Get data's Hive LLAP and Azure HDInsight Interactive Query entries (EN, FR); tested against
    the fake HiveServer2 server only (`hive_llap_lists_its_database_on_each_transport`,
    `hive_tests.rs`, `direct_query_fold_tests::hive`, `get_data_hive_llap_*`,
    `get_data_azure_hive_llap_*`). 2026-12-14 (Power BI Desktop 2.160.1233.0's `#shared`, read
    through a synthetic query, [formats/hiveserver2.md](formats/hiveserver2.md#constants-seen-in-desktop)):
    the transports are `HiveProtocol.Standard` (1) and `HiveProtocol.HTTP` (2), which the
    evaluator now has with `HiveProtocol.Type`, and `thriftTransport` allows 1 and 2 (BIcraft took
    0 and 2; 0 is now refused); `SparkProtocol.Azure` (1) and `SparkProtocol.Type` added beside
    `SparkProtocol.Standard` (0) and `HTTP` (2); the recorded values are in
    `crates/data/tests/desktop/shared_constants.json`, read by
    `connector_constants_are_desktops` and `hive_llap_lists_its_database_on_each_transport`.
  - **IBM Informix (2026-12-13):** `Informix.Database(server, database [, options])` runs over
    the Db2 connector's DRDA client (Informix answers DRDA clients at DRDA Level 5, SQL
    application manager level 7, per IBM's documentation): the server's DRDA port required, TLS,
    a user id and password; Learn's options (`Query`, `CommandTimeout`, `ConnectionTimeout`,
    `HierarchicalNavigation` false); `Schema` (owner)/`Item` navigation over `systables` (user
    objects from `tabid` 100); folded queries and DirectQuery's grouped query in Informix's SQL
    (`SELECT FIRST n`, plain `ASC`/`DESC`, `MDY` dates, `'t'`/`'f'`, `FLOAT`, lower-case names
    unquoted); `Value.NativeQuery` and `[Query = …]` as Db2's; credentials of kind `informix`
    (memory only, or `BICRAFT_INFORMIX_USER` / `_PASSWORD`), privacy levels, Data source settings
    and Get data's IBM Informix database entry. **No real Informix server was available**: tested
    only against the fake DRDA server's Informix mode, which refuses Db2-only SQL
    ([formats/db2.md](formats/db2.md) *IBM Informix*).
  - **MariaDB (2026-12-13):** `MariaDB.Contents(server[;database] [, database [,
    CreateNavigationProperties]])` runs over the MySQL connector's client (connector `mariadb`,
    `MySqlConnector::mariadb`): navigation by `Name` and `Kind` as Learn's MariaDB page describes
    (the databases first without a database, else that database's tables and views), the sign-in
    without `CLIENT_CONNECT_WITH_DB` when no database is named, MySQL's folded queries and
    DirectQuery's grouped query, credentials of kind `mariadb` (memory only, or
    `BICRAFT_MARIADB_USER` / `_PASSWORD`), privacy levels, Data source settings,
    `source.navigate {kind: mariadb}` and Get data's MariaDB entry. MariaDB's protocol differences
    (the `5.5.5-` version, `CLIENT_MYSQL` and MariaDB's own capabilities, never asked for) are in
    [formats/mysql.md](formats/mysql.md) *MariaDB*. **No real MariaDB server was available**:
    tested only against the fake MySQL server's MariaDB mode, which refuses a client asking for a
    MariaDB capability.
  - **Vertica (2026-12-13):** `Vertica.Database(server, database [, [ConnectionTimeout,
    CommandTimeout]])` runs over the PostgreSQL connector's client in a Vertica mode (connector
    `vertica`, `PostgresConnector::vertica`): Vertica's startup (version 3.5 with a requested
    3.16), its SHA-512 and MD5 sign-ins, its row description (a type pool, 64-bit table ids),
    simple queries with text results (binary in escape format), navigation by schema then table
    (`Name` and `Kind`) from `v_catalog`, folded queries and DirectQuery's grouped query in the
    PostgreSQL dialect where Vertica's SQL agrees (dates by `CAST`, texts without `COLLATE`,
    sorts not folded), credentials of kind `vertica` (memory only, or `BICRAFT_VERTICA_USER` /
    `_PASSWORD`), privacy levels, Data source settings, `source.navigate {kind: vertica}` and Get
    data's Vertica entry; the PostgreSQL TLS settings and pool. Differences in
    [formats/vertica.md](formats/vertica.md). **No real Vertica server was available**: tested
    only against the fake PostgreSQL server's Vertica mode.
  - **ClickHouse (2026-12-13):** `ClickHouse.Database(server, port [, database [, options]])` runs
    over ClickHouse's HTTP interface (a new crate, `crates/clickhouse`, connector `clickhouse`):
    HTTPS by default, the user and password in headers, each answer in
    `JSONCompactEachRowWithNamesAndTypes` read as it arrives and bounded in rows, bytes and time,
    errors before and after the rows (sign-in codes as credentials errors); navigation by database
    then table or view (`Name` and `Kind`) from `system.databases` and `system.tables`, one
    database when the call names it; ClickHouse's types mapped to M (`UInt64` as decimal, wider
    integers as text); folded queries and DirectQuery's grouped query in ClickHouse's SQL
    (backticks, `toDate32`, `NULLS FIRST`/`LAST`, no `COLLATE`; DAX's Currency rounding of a
    product as an exact `Int64` count of ten-thousandths times `toDecimal128('0.0001', 4)`, since
    2026-12-14; function names as ClickHouse documents them, `sum`, `nullIf`, `floor`…, as they
    are case-sensitive);
    Learn's options (`Timeout`, `SSLMode`, `UseUnicode`, as text or a record); credentials of kind
    `clickhouse` (memory only, or `BICRAFT_CLICKHOUSE_USER` / `_PASSWORD`), privacy levels, Data
    source settings, `source.navigate {kind: clickhouse}` and Get data's ClickHouse entry.
    Differences in [formats/clickhouse.md](formats/clickhouse.md). **No real ClickHouse server was
    available**: tested only against the fake HTTP server of `crates/clickhouse/src/fake.rs`.
  - **Azure Data Explorer (2026-12-14):** `AzureDataExplorer.Contents(cluster [, database [,
    tableOrQuery [, options]]])`, `AzureDataExplorer.Databases(cluster [, options])` and the older
    `Kusto.*` names run over the Kusto REST API (a new crate, `crates/kusto`, layer L3, connector
    `kusto`): HTTPS by default, a Microsoft Entra access token as a bearer token, the v2 answer's
    frames read as they arrive (one `DataTable` or progressive fragments) and bounded in frames,
    columns, rows, bytes and time, partial failures (`HasErrors`, an error among the rows) and
    refused tokens reported; navigation by database then table (`Name`) from `.show databases` and
    `.show tables`, one database when the call names it; a query argument run as given; Kusto's
    types mapped to M (`timespan`, `guid` and `dynamic` as text); folded queries and DirectQuery's
    grouped query in KQL (`['name']`, `datetime(…)`, `!=` with `isnull`, sums blank over blanks
    alone through `countif(isnotnull(…))`, no row for no rows without keys); Learn's options
    (`MaxRows`, `MaxSize`, `NoTruncate`, `AdditionalSetStatements`, `Timeout`,
    `ClientRequestIdPrefix`; `CaseInsensitive=true` refused). The token comes from
    `source.credentials {kind: kusto}` (memory only, not renewed), else the cluster's sign-in,
    which BIcraft runs itself (`source.sign_in {kind: kusto}`, scope `https://<cluster
    host>/.default`, renewed), else `BICRAFT_KUSTO_TOKEN`; privacy levels and Data source settings
    keyed by the cluster's host; `source.navigate {kind: kusto}` and Get data's Azure Data Explorer
    entry. KQL rather than Kusto's T-SQL subset, and each dialect difference, in
    [formats/kusto.md](formats/kusto.md). **No real cluster was available**: tested only against
    the fake REST server of `crates/kusto/src/fake.rs`.
  - **SQL Server Analysis Services (2026-12-15):** `AnalysisServices.Database(server, database,
    [Query = "…"])` and `AnalysisServices.Databases(server)` run in import mode over XML for
    Analysis (a new crate, `crates/xmla`, layer L3, connector `analysisservices`), written from
    [MS-SSAS] and Learn: SOAP `Discover` (`DBSCHEMA_CATALOGS`) and `Execute` (`Statement`,
    `Format` `Tabular`, `Content` `Schema` or `SchemaData`, `Timeout`) in clear text XML
    (`X-Transport-Caps-Negotiation-Flags: 0,0,0,0,0`) to the URL of `msmdpump.dll`; the rowset typed
    from its inline schema (`sql:field` names, `_xHHHH_` escapes, `xsd` types, untyped columns by
    each cell's `xsi:type`), read whole and bounded in bytes, XML nodes, columns, rows and time; SOAP
    faults and exceptions as catchable `DataSource.Error`s, HTTP 401/403 as credentials errors;
    Learn's options (`Query`, `TypedMeasureColumns`, `CommandTimeout`, `ConnectionTimeout`,
    `SubQueries` 2, `Implementation`; `Culture` and `SubQueries` 0/1 refused). Basic sign-in, an
    access token or anonymous access from `source.credentials {kind: analysisservices}` (memory
    only), else the endpoint's sign-in (`source.sign_in {kind: analysisservices}`), else
    `BICRAFT_ANALYSISSERVICES_USER`/`_PASSWORD` or `_TOKEN`; a password or token only over HTTPS;
    privacy levels and Data source settings keyed by the endpoint's URL. `asazure://`,
    `powerbi://` (no documented HTTPS endpoint for their XMLA requests), bare server names (TCP and
    Windows sign-in) and a database without `Query` (its cubes) are refused with the reason
    ([formats/xmla.md](formats/xmla.md)). **No real server was available**: tested only against the
    fake endpoint of `crates/xmla/src/fake.rs`. A refreshed column whose source column is named
    with its brackets (`Orders[id]`, a DAX query's column) is now read by that whole name before the
    name inside the brackets (`bicraft_data` conform).
  - **SQL Server Analysis Services cubes (2026-12-17):** without `Query`,
    `AnalysisServices.Database(server, database)` (and a database of `AnalysisServices.Databases`)
    is a navigation table of the database's cubes (`MDSCHEMA_CUBES`, dimension cubes left out),
    each a table of the cube and its perspectives by `Id` (BIcraft's shape for
    `Source{[Id=…]}[Data]{[Id=…]}[Data]`); each is a cube (`Source::folds_cube`) whose dimensions,
    levels and measures come from `MDSCHEMA_DIMENSIONS`, `_LEVELS` and `_MEASURES` (bounded, read
    once). `Cube.Transform` with `Cube.AddAndExpandDimensionColumn` (a level by its unique name),
    `Cube.AddMeasureColumn` (a measure by its unique name or name) and
    `Cube.CollapseAndRemoveColumns` becomes one MDX query (`SELECT {measures} ON 0, NON EMPTY
    {level.MEMBERS} * … ON 1 FROM [cube]`) asked as a multidimensional data set and read back as
    the view (captions as text; measures typed by `DATA_TYPE` with `TypedMeasureColumns = true`,
    numbers otherwise); an `=` or `List.Contains` filter on an attribute column narrows its level
    with `FILTER(… MEMBER_CAPTION …)` and is applied again exactly (MDX compares captions without
    case), the limit taken after it (`crates/xmla/src/cube.rs`,
    [formats/xmla.md](formats/xmla.md#cubes)). The fake endpoint has a synthetic cube that
    evaluates the MDX BIcraft writes. Left: two levels of one hierarchy in one view, member keys
    and properties, `Cube.ApplyParameter` and the other cube functions; a comparison with
    Desktop's navigation, column names and types; a real server. `source.navigate {kind:
    analysisservices}` and Get data's entry came the same day (see G58), and the Navigator's choice
    of a view's fields: `source.navigate {…, view: {database, cube, view?}, fields?}` lists a cube's
    dimensions, hierarchies, levels and measures by display folder (`Source::cube_fields`,
    `bicraft_xmla::cube::fields`, captions from `LEVEL_CAPTION` and `MEASURE_CAPTION`, at most
    10 000 levels or measures) and writes the view's `Cube.Transform` step for the fields chosen
    (`bicraft_data::m::navigate::analysis_services_view`, BIcraft's own step and column names), which
    previews and loads ([formats/xmla.md](formats/xmla.md#cubes), *A view's fields*); tested
    against the fake endpoint (`analysis_services_cube_fields_write_a_view_that_previews_and_loads`,
    the hostile rowsets in `cube::tests` and the fuzz smoke test).
  - **AtScale cubes (2026-12-17):** `AtScale.Cubes(server [, options])` (Learn's options
    `TypedMeasureColumns`, `CommandTimeout`, `ConnectionTimeout`; any other refused) runs as a
    dialect of `crates/xmla` (`XmlaConnector::atscale`, connector `atscale`): the endpoint
    `https://<host>:10502/xmla/<organization>`, its catalogs (AtScale projects) then each
    catalog's cubes and perspectives as for Analysis Services, the schema rowsets read with the
    `SELECT … FROM $system.<rowset>` statements of AtScale's Data Catalog API (rows kept by
    `CUBE_NAME`), a view's MDX and answer shared with SSAS. A user name and password (Basic) or
    an AtScale API token (Bearer), over HTTPS only (`source.credentials {kind: atscale}`, else
    `BICRAFT_ATSCALE_*`); `source.navigate {kind: atscale, server}` lists each catalog's views
    with their query and why they load only once `Cube.Transform` picks columns; privacy kind
    `atscale` ([formats/xmla.md](formats/xmla.md#atscale)). **No real server was available**:
    tested against the fake endpoint's AtScale mode. The Navigator's choice of a view's dimensions
    and measures (2026-12-17) works as Analysis Services' (`source.navigate {kind: atscale, server,
    view, fields?}`, `atscale_cube_fields_write_a_view_of_a_perspective`), its levels and measures
    captioned by their unique names (no caption or display folder read). Left: a real server; its
    credential form in Data source settings; captions and display folders; the `/auth` token
    exchange and the `/engine/xmla/…` DAX endpoints; DirectQuery.
  - **Azure Blob Storage and Azure Data Lake Storage Gen2 (2026-12-14):** `AzureStorage.Blobs`,
    `AzureStorage.DataLake`, `AzureStorage.BlobContents` and `AzureStorage.DataLakeContents` run
    over the Storage REST API (a new crate, `crates/azstorage`, layer L3, connector
    `azurestorage`): HTTPS by default; the account key as a Shared Key signature, a Microsoft
    Entra access token as a bearer token, or anonymous access; the containers (`Name`, `Data`),
    each container's blobs and a Data Lake folder's files (flat, or one level with
    `HierarchicalNavigation`) as files tables whose `Content` is read when used, so the file
    functions combine them; listings paged by `NextMarker` and `x-ms-continuation`, bounded in
    pages, bytes, rows and time; missing items catchable. Credentials from `source.credentials
    {kind: azurestorage}` (memory only), else the account's sign-in (`source.sign_in {kind:
    azurestorage}`, scope `https://storage.azure.com/.default`), else `BICRAFT_AZURE_STORAGE_KEY`
    or `_TOKEN`; privacy levels and Data source settings keyed by the account's name;
    `source.navigate {kind: azurestorage, account | url}`. Fuzz target `azstorage_answers`.
    [formats/azure-storage.md](formats/azure-storage.md). **No real account was available**:
    tested only against the fake server of `crates/azstorage/src/fake.rs`. Later the same day:
    Get data's *Azure Blob Storage* (account, optional container) and *Azure Data Lake Storage
    Gen2* (folder URL) entries, EN and FR, with an account key, an organizational account's token
    (else its sign-in), a shared access signature or anonymous access; `source.navigate {kind:
    azurestorage, account, container}` and `{…, url}` list the files as a folder's (the file list
    and its CSV files appended, `navigate::file_list`), each container of an account its loadable
    columns; shared access signatures (`source.credentials {…, authentication: "sas", token}`)
    appended to each request's query string, sent only over HTTPS or to a loopback address, masked
    in errors. 2026-12-15: `AzureStorage.Tables` (Azure Table Storage) runs over the Table
    service's REST API (*Query Tables*, *Query Entities*, JSON with minimal metadata, the Table
    service's own Shared Key string, paged by `x-ms-continuation-NextTableName`,
    `-NextPartitionKey` and `-NextRowKey`, bounded): the account's tables (`Name`, `Data`), each
    table's entities as `PartitionKey`, `RowKey`, `Timestamp` and `Content`, a record of the other
    properties typed by their `odata.type` annotations (columns BIcraft's own: Learn documents
    none), with the account key or a Microsoft Entra token (a shared access signature and
    anonymous access refused with Learn's reason), Learn's `Timeout` option; `HdInsight.Containers`,
    `HdInsight.Contents` and `HdInsight.Files` (documented in Learn's M reference) list an
    HDInsight cluster's storage account over the Blob client, with the account key or anonymously
    (Learn's *Azure HDInsight (HDFS)* page); a Data Lake file's `Date created` from Path - List's
    `creationTime` (in the MIT OpenAPI description from version 2020-06-12, a Windows file time as
    the MIT Azure SDK for Python reads it; Learn's page omits it); Get data's *Azure Table Storage*
    and *Azure HDInsight (HDFS)* entries and `source.navigate {kind: azurestorage, service: table |
    hdinsight}`; Data source settings show an Azure Storage account's credential kind and change
    it through `source.credentials` (G58). Tested against the fake server only. Left: service
    principals; Table Storage's `$filter`/`$select` folding; the entities' columns, `Content`
    record and the Navigator's M compared with Desktop; `creationTime` from a real account.
  - **Azure Cosmos DB (2026-12-15):** `DocumentDB.Contents(url [, database, collection,
    options])`, Desktop's Azure Cosmos DB v1 connector, runs over the REST API of the SQL API (a
    new crate, `crates/cosmosdb`, layer L3, connector `cosmosdb`): HTTPS by default, each request
    signed with the account key (the master-key token, checked against Learn's worked example);
    the databases (`id`, `Collections`), a database's collections (`db_id`, `id`, `Documents`) and
    a collection's documents (`SELECT * FROM root` across partitions, one `Document` record each,
    arrays as lists, a new `RemoteValue::List`), paged by `x-ms-continuation`, bounded in pages,
    bytes, rows and time; missing databases and collections catchable; options refused (Learn
    documents none; its `DocumentDB.Contents` reference page is gone). The key from
    `source.credentials {kind: cosmosdb, url, key}` (memory only), else `BICRAFT_COSMOSDB_KEY`;
    privacy levels and Data source settings keyed by the endpoint's host; `source.navigate {kind:
    cosmosdb, url, database?}` lists the collections, each `m` `DocumentDB.Contents(url, database,
    collection)`. Fuzz target `cosmosdb_answers`. [formats/cosmosdb.md](formats/cosmosdb.md).
    **No real account was available**: tested only against the fake server of
    `crates/cosmosdb/src/fake.rs`; the column names are BIcraft's own, not compared with Desktop.
    The v2 connector (`CosmosDB.Contents`) runs since 2026-12-15 (below). The app's Get data entry and
    Data source settings' key field came 2026-12-15 (G58). Left: a real account, a Desktop
    comparison of the column names and the Navigator's M, resource tokens
    and Microsoft Entra sign-in. Since 2026-12-15 a
    throttled request (HTTP 429) is retried after its `x-ms-retry-after-ms`, else after a backoff,
    within bounded retries and waits (`bicraft_data::retry`, shared with Google Analytics and Azure
    Resource Graph), then reported naming the wait.
  - **Azure Resource Graph (2026-12-15):** `AzureResourceGraph.Query(query [, scope,
    subscription, managementGroup, options])`, Desktop's Azure Resource Graph connector, runs over
    Resource Graph's REST API on Azure Resource Manager (a new crate, `crates/resourcegraph`,
    layer L3, connector `resourcegraph`): HTTPS by default, a Microsoft Entra bearer token for
    Azure Resource Manager; the connector page's scopes (`Tenant`, `Subscription`, `Management
    group` with comma-separated ids; a scope without its ids, the Tenant scope with ids, or both
    kinds of ids refused before any request); `resultTruncated` true by default (the first 1000
    records), false follows `$skipToken` to the last page, and an answer marked truncated without
    a skip token while `totalRecords` counts more is a `DataSource.Error`, never a silent cut; the
    answer asked in the table format, its column types mapped to M (`string`, `integer`,
    `number`, `boolean`, `datetime` on UTC's clock, `object` as records and lists); HTTP 429
    retried after `Retry-After` or `x-ms-user-quota-resets-after` when the wait is short (at most
    10 s, 5 times), else an error naming the reset; refused queries catchable with the service's
    details; bounded in pages, bytes, rows and time; other options refused. The token from
    `source.sign_in {kind: resourcegraph}` (scope `https://management.azure.com/.default`),
    `source.credentials {kind: resourcegraph, token}` (memory only) or
    `BICRAFT_RESOURCE_GRAPH_TOKEN`; one source per session (`AzureResourceGraph`) in privacy
    levels and Data source settings; `source.navigate {kind: resourcegraph, query, scope?,
    subscriptions?, management_groups?, result_truncated?}` runs the query and gives one item
    whose `m` is the call. Fuzz target `resourcegraph_answers`.
    [formats/resource-graph.md](formats/resource-graph.md). **No real tenant was available**:
    tested only against the fake server of `crates/resourcegraph/src/fake.rs`; the column types
    and the Navigator's item name and M are BIcraft's own, not compared with Desktop. The app's
    Get data entry (a query box, the scope and its ids) and Data source settings' token field and
    sign-in came 2026-12-15 (G58). Left: a real tenant, a Desktop comparison of the types and the
    Navigator, facets and `allowPartialScopes`.
  - **Azure Cost Management (2026-12-17, branch `feat/g21-azure-cost-management`):**
    `AzureCostManagement.Tables(scope, scopeValue, numberOfMonths [, options])`, Desktop's Azure
    Cost Management connector, runs in `crates/resourcegraph` (module `cost`, connector
    `costmanagement`) over the Microsoft.Consumption REST API (api-version 2026-06-01) with the
    Resource Graph connector's HTTPS client, bounds and token (Microsoft Entra, Azure Resource
    Manager). Scopes `Enrollment Number` and `Manually Input Scope` (a billing account or billing
    profile path); `numberOfMonths` 1 to 120 counts the current month and the ones before it, 0
    takes the options' `startDate` and `endDate` (M dates now reach connectors as
    `bicraft_data::connect::Arg::Date`). The call is a navigation table (`Name`, `Data`, `Key`,
    `Kind`) of the tables whose REST call Learn documents, by the scope's level: Balance summary,
    Billing events, Budgets, Charges, Credit lots, RI recommendations (shared and single), RI
    transactions, RI usage details and RI usage summary; each reads its list across `nextLink`
    pages (kept on the endpoint, never the same link twice), its columns the item's `properties`
    typed as the REST reference says; the date range sent as `startDate`/`endDate` or a
    `properties/eventDate` or `properties/usageDate` filter where the call takes one. HTTP 429
    retried after `Retry-After` or `x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after` when
    short, else an error naming the wait. One source per session (`AzureCostManagement`, privacy
    kind `costmanagement`) in privacy levels and Data source settings, its credential the
    Resource Graph token; `source.navigate {kind: costmanagement, scope, scope_value, months,
    start_date?, end_date?}` lists the tables with their columns and M, reading nothing. Fake
    Cost Management endpoint (`crates/resourcegraph/src/fake/cost.rs`), crate and engine tests,
    the answers added to the `resourcegraph_answers` fuzz target and smoke test.
    [formats/cost-management.md](formats/cost-management.md). **No real billing account was
    available**: tested against the fake only; the navigation keys other than `riusagedetails`,
    the column sets and the date arithmetic of `numberOfMonths` are BIcraft's reading of Learn,
    not compared with Desktop. Left: Usage details and Usage details amortized (no date-range
    parameter documented for the current Usage Details API), Price sheets (an asynchronous
    download), RI charges (retired, no REST call named), the `Billing Profile Id` scope,
    `startBillingDataWindow`/`endBillingDataWindow`, `AzureCostManagement.Contents`, the Get data
    entry, a real account.
  - **Active Directory (2026-12-15):** `ActiveDirectory.Domains([forestRootDomainName])` runs
    over LDAP v3 (a new crate, `crates/ldap`, layer L3, connector `activedirectory`): its own BER
    reader and writer (RFC 4511, definite lengths, bounded sizes and filter depth), a simple bind
    only over LDAPS (port 636, the default) or StartTLS (refused before any password is sent on a
    plain connection), the Simple Paged Results control (RFC 2696) with a repeated cookie as an
    error, unbind with TLS close. The forest's domains come from the crossRef objects of its
    partitions (`systemFlags` 3), each domain's categories from the schema's `classSchema` objects,
    each category's objects from a subtree search of the domain on `objectCategory`;
    `distinguishedName`, `objectClass` and an `Attributes` record (binary attributes as binary).
    The shape is BIcraft's own (Learn names no columns). Windows sign-in as the current user is
    refused with the reason (no Kerberos or NTLM in the LDAP client); alternate credentials from
    `source.credentials {kind: activedirectory, domain, user, password}` (memory only) or
    `BICRAFT_ACTIVEDIRECTORY_USER`/`_PASSWORD`; one source per forest in privacy levels and Data
    source settings; `source.navigate {kind: activedirectory, domain}` lists `domain.category`
    items. Fuzz smoke `ldap_messages`. [formats/active-directory.md](formats/active-directory.md).
    **No real directory was available**: tested only against the fake server of
    `crates/ldap/src/fake.rs`, not compared with Desktop. Get data's entry came 2026-12-16 (G58).
    Left: Windows
    (Kerberos or NTLM) sign-in, the machine's own domain when no name is given, the Global
    Catalog, ranged retrieval of long multi-valued attributes, values typed from the schema, a
    cargo-fuzz target, a real directory and a Desktop comparison of the shape.
  - **Amazon S3 (2026-12-15):** `AmazonS3.Storage([url, roleArn, options])`, Power Query's Amazon
    S3 connector (Learn: Preview, kind `AmazonS3`), runs over `crates/amazons3` (layer L3, connector
    `amazons3`) and S3's REST API, HTTPS by default. Each request is signed with AWS Signature
    Version 4 by `crates/sigv4` (layer L0, on `aws-lc-rs`, for other AWS connectors to reuse), whose
    tests check AWS's four published worked examples signature by signature. Without a URL the
    call lists the access key's buckets (`Name`, `Data`, each reached in the region ListBuckets
    names); with a bucket or folder URL (virtual-hosted or path style, legacy and dualstack hosts,
    the region from the host, dotted buckets path style over HTTPS) it gives one folder level,
    folders first, as a folder table (`Content`, `Name`, `Extension`, the dates, `Attributes`,
    `Folder Path`), paged by continuation tokens, a file read with one GET when its `Content` is
    used. An answer naming another region is a catchable error that names it; 401 and 403 are
    credential errors. Pages, bytes, rows and time are bounded; the XML has no DTD and a node cap;
    a token sent back twice is an error. A non-empty `roleArn` (tied by Learn to Microsoft Entra
    ID) and any option are refused with the reason. The access key (key id, secret, optional
    session token) comes from `source.credentials {kind: amazons3, url?, access_key_id,
    secret_access_key, session_token?}` (memory only, by bucket URL or `AmazonS3`) or
    `BICRAFT_AMAZON_S3_ACCESS_KEY_ID` / `_SECRET_ACCESS_KEY` / `_SESSION_TOKEN`; the secret and the
    token appear in no error, answer, history or `Debug`. Privacy levels key a bucket by its URL
    and cover its folders; Data source settings list it; `source.navigate {kind: amazons3, url?}`
    lists the buckets or gives the folder as one item. Fuzz target `amazons3_answers`.
    [formats/amazon-s3.md](formats/amazon-s3.md). **No AWS account was available**: tested only
    against the fake server of `crates/amazons3/src/fake.rs`, which checks every signature on its
    own; the folder shape and the Navigator's M are BIcraft's own, not compared with Power BI.
    Get data's entry came 2026-12-16 (G58). Left: a real bucket; the key's field in Data source settings'
    window; `roleArn` and Microsoft Entra ID; S3-compatible hosts and `s3://`; keys with
    XML-invalid control characters.
  - **Amazon Athena (2026-12-16):** `AmazonAthena.Databases(DSN, role [, options])`, Power Query's
    Amazon Athena connector, runs over `crates/athena` (layer L3, connector `amazonathena`), BIcraft's
    own client of Athena's public API (AWS JSON 1.1 over HTTPS, each request signed with AWS
    Signature Version 4 by `crates/sigv4`); no ODBC driver is loaded. The DSN's settings
    (`AwsRegion`, `Catalog`, `Schema`, `Workgroup`, `S3OutputLocation`, `AuthenticationType`,
    `UID`, `PWD`, `SessionToken`, `EndpointOverride`) are read from the registry's `ODBC.INI` keys
    on Windows, `odbc.ini` files elsewhere, or `BICRAFT_AMAZON_ATHENA_ODBC_INI`. Navigation lists
    catalogs, databases, then tables and views, page by page. A table read is a `SELECT` run by
    StartQueryExecution (a random client request token, the DSN's catalog, database, workgroup and
    output location), GetQueryExecution polled with a doubling wait bounded in time and polls
    (StopQueryExecution sent on giving up), then GetQueryResults paged by 1 000, the header row
    dropped. Text, logical, the integers, `double`, `float`, `decimal`, `date` and `timestamp` are
    mapped; `time`, zoned timestamps, intervals, `varbinary` and the complex types are refused by
    column and type name. Column selection, filters, sorts and row limits fold into Athena's SQL.
    A non-null `role` (Microsoft Entra ID) and any option are refused with the reason. The access
    key comes from `source.credentials {kind: amazonathena, dsn, access_key_id,
    secret_access_key, session_token?}` (memory only, by DSN), else
    `BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID` / `_SECRET_ACCESS_KEY` / `_SESSION_TOKEN`, else the DSN's
    own key with `AuthenticationType=IAM Credentials`; the secret and the token appear in no error,
    answer or `Debug`. Pages, bytes, columns, rows, polls and time are bounded; a token sent back
    twice is an error. Privacy levels and Data source settings key the source by its DSN;
    `source.navigate {kind: amazonathena, dsn}` lists its tables. Fuzz target `athena_answers`.
    [formats/amazon-athena.md](formats/amazon-athena.md). **No AWS account was available**: tested
    only against the fake server of `crates/athena/src/fake.rs`, which checks every signature on
    its own; the navigation shape is BIcraft's own, not compared with Power BI. Get data's entry
    and the key's field in Data source settings came 2026-12-16 (G58). Left: real Athena; `role`
    and Microsoft Entra ID, the driver's other authentication types (profiles, roles, SAML, OAuth),
    Lake Formation; `varbinary`, `time`, zoned timestamps, intervals and complex types; group and
    join folding, `Value.NativeQuery`; the driver's endpoint key name is BIcraft's reading; the
    Windows registry path has no automated test.
  - **Delta Sharing (2026-12-16):** `DeltaSharing.Contents(host, [rowLimitHint])`, Power Query's
    Delta Sharing connector (Learn: import only, a bearer token from the provider's profile file
    or OIDC), runs over `crates/deltasharing` (layer L3, connector `deltasharing`) and the open
    Delta Sharing REST protocol, HTTPS by default. The host is the profile's endpoint; the
    Navigator goes shares → schemas → tables (kinds `Share`, `Schema`, `Table`, BIcraft's own
    reading), each listing paged by its tokens. A table is read by its query (POST with
    `limitHint`, the row limit, default 1,000,000), then the pre-signed Parquet files it names
    are fetched without the token and read by `crates/parquet`, file by file until the limit;
    partition values become the partition columns' cells, typed from the table's schema. Delta
    types map to Power Query types (timestamps as UTC date-times); arrays, maps, structs,
    intervals and binary partition columns are refused by name, as are OIDC profiles, the change
    data feed, deletion vectors and Delta-format answers (`responseformat=delta`), predicate
    hints and table versions. Lines, pages, files, bytes and columns are bounded; a page token
    sent back twice is an error. The token comes from `source.credentials {kind: deltasharing,
    url, token}` (memory only, by server), `BICRAFT_DELTA_SHARING_TOKEN` or a profile file named
    by `BICRAFT_DELTA_SHARING_PROFILE` (its endpoint must match, an expired one is refused); it
    appears in no error, answer, history or `Debug`. Privacy levels key the server by its URL,
    and the pre-signed file URLs count as the same source; Data source settings list it;
    `source.navigate {kind: deltasharing, url, share?}` gives the tables. Fuzz target
    `deltasharing_answers`. [formats/delta-sharing.md](formats/delta-sharing.md). **No sharing
    server was available**: tested only against the fake server of
    `crates/deltasharing/src/fake.rs`; the Navigator's kinds and M are BIcraft's own, not
    compared with Power BI. Get data's entry and the token's field in Data source settings came
    2026-12-16 (G58). Left: a real server, OIDC sign-in, the change data feed, deletion vectors and
    Delta-format answers, predicate hints, table versions and time travel.
  - **OpenSearch Project and Amazon OpenSearch Service (2026-12-16):**
    `OpenSearchProject.Contents(Server, Port, UseSSL[, HostnameVerification, FetchSize])` and
    `AmazonOpenSearchService.Contents(Server, Port, UseSSL)` run over `crates/opensearch` (layer
    L3, connector `opensearch`), a client of the SQL plugin's REST API: `POST /_plugins/_sql` with
    JDBC answers, cursor pages of `FetchSize` rows (1000 by default, at most 10,000; 0 reads
    one answer), the cursor closed when the read stops early. The navigation table lists the
    indexes (`SHOW TABLES`), each by `Name` and `Kind`; columns come from `DESCRIBE TABLES`, an
    object field as its dotted leaves. Text, numbers, logicals, dates and times (an index's
    `date` as a date and time) and `ip` (as text) are read; `geo_point`, `binary`, `nested` and
    other types are refused by name. Only null tests and the row count fold; other steps run in
    BIcraft. Sign-in is anonymous, a user and password (Basic, never over plain HTTP) or, mainly
    for Amazon, an access key signed with AWS Signature Version 4 (service `es`, `crates/sigv4`),
    the region from a `*.<region>.es.amazonaws.com` host or entered. The credential comes from
    `source.credentials {kind: opensearch, server, authentication?, user?, password?,
    access_key_id?, secret_access_key?, session_token?, region?}` (memory only, by host) or
    `BICRAFT_OPENSEARCH_*`; no password, secret or token appears in an error, answer or `Debug`.
    Privacy levels key a cluster by its host; Data source settings list it; `source.navigate
    {kind: opensearch | amazon_opensearch, server, port?, use_ssl?}` lists the indexes. Pages,
    bytes, rows, columns, cursor length and time are bounded. Fuzz smoke `opensearch_answers`.
    [formats/opensearch.md](formats/opensearch.md). **No cluster was available**: tested only
    against the fake cluster of `crates/opensearch/src/fake.rs`, which checks Basic sign-in and
    every signature on its own; not compared with Desktop. Get data's two entries and the
    credential's fields in Data source settings came 2026-12-16 (G58). Left: navigation by `Item`,
    `Schema` and `Catalog` as Desktop's ODBC-based connector writes it; comparison filters, sort
    and limit in the SQL (the plugin's typed comparisons not checked); PPL; Amazon OpenSearch
    Serverless (`aoss`); the AWS credential chain (profiles, roles); a cargo-fuzz target; a real
    cluster.
  - **FHIR (2026-12-16):** `Fhir.Contents(url, searchQuery)`, Power Query's FHIR connector
    (Learn: import only, Anonymous or Organizational account), runs over `crates/fhir` (layer L3,
    connector `fhir`) and the RESTful API of HL7 FHIR R4, HTTPS by default. The navigation table
    lists the resource types the CapabilityStatement (`GET [base]/metadata`) says the server
    searches, navigated by `Name` as Learn's examples write it; with a `searchQuery`
    (`Patient?gender=female`, Learn's *Query*: relative to the URL, a resource type first, no
    scheme, host, path, space or fragment, at most 4 KiB) it lists that type alone and its table
    runs that search. A type's table reads every page of `GET [base]/<Type>?<parameters>`
    (`_count=1000` added when the search sets none) by following each Bundle's `next` link, which
    must be on the server's base and never repeat; `include` and `outcome` entries are skipped.
    Each resource is one row, its top-level elements the columns in first-seen order (all `any`),
    objects as records, arrays of objects as nested tables (Learn's folding examples filter
    `[category]` and `[coding]` with `Table.MatchesAnyRows`), other arrays as lists, then
    `<referenceId>` (`Type/id`, Learn's *FHIR relationships*). Pages, bytes, resources, links,
    columns and nesting are bounded. Sign-in is anonymous, or an organizational account's
    Microsoft Entra access token from `source.credentials {kind: fhir, url, authentication?:
    organizational | anonymous, token?}` (memory only, by base URL; Basic, keys and Windows
    refused by name), sent as `Authorization: Bearer` to that server only; it appears in no error,
    answer or `Debug`. Privacy levels key the server by its base URL; Data source settings list it
    and edit or clear its token; `source.navigate {kind: fhir, url, search_query?}` gives the
    types. Fuzz smoke `fhir_answers`. [formats/fhir.md](formats/fhir.md). **No FHIR server was
    available**: tested only against the fake server of `crates/fhir/src/fake.rs`; the
    navigation table's kind, the column order and types and `<referenceId>`'s place are BIcraft's
    own, not compared with Desktop. Get data's entry landed 2026-12-16 (G58), and
    Microsoft Entra sign-in on 2026-12-17 (`source.sign_in {kind: fhir, url}`, scope `<base
    URL>/user_impersonation`, the token sent to that server only; Get data's button, Data source
    settings' Sign in…). On 2026-12-16
    (branch `feat/g21-fhir-folding`): when the server serves `GET [base]/StructureDefinition/<Type>`,
    the table's columns are its snapshot's top-level elements (choice elements one column per type,
    `deceasedBoolean`), known without reading a row, those of one value typed from FHIR's
    primitives (`date` a date, `dateTime` and `instant` a date-time with offset, `boolean`,
    `integer`, `decimal`, text types; a partial date stays text) (`schema.rs`); a `Table.SelectRows`
    on a typed column folds into a search parameter the CapabilityStatement declares for the type
    under the element's name in lower case, of the matching type and defined by FHIR (`date`
    `eq lt le gt ge`, token and string `=` and `List.Contains`, boolean, number; `and`), never an
    undeclared one, every filter applied again to the rows read so the table is the same folded or
    not (`fold.rs`; Learn's `birthdate=lt1980-01-01`); a query with a row limit (a preview) stops
    following `next` links once it has its rows, asking `_count` of that size when it filters
    nothing, and a limit of 0 reads nothing when the columns are known. Tested against the fake
    server only (its StructureDefinition and search parameters written for the tests). Left:
    Learn's nested `Table.MatchesAnyRows` pattern (`category=vital-signs`: the evaluator has no
    predicate over a nested table); types when the server serves no StructureDefinition (FHIR R4's
    published definitions not bundled); primitive extensions (`_birthDate`) as columns of a typed
    table; `<>`, `or`, null tests (`:missing`), `_sort` and `_elements` (Learn names none of them);
    a cargo-fuzz target; a real server.
  - **Elasticsearch (2026-12-16):** `ElasticSearch.Database(url[, keyColumnName])` runs over
    Elasticsearch's SQL API as a second dialect of `crates/opensearch` (`elastic.rs`, connector
    `elasticsearch`), which shares the OpenSearch client, answer reader, bounds and SQL writer:
    `POST /_sql?format=json` with `fetch_size` (1000 by default), the JSON format's `columns` and
    `rows`, cursor pages, `POST /_sql/close` when a read stops early. The navigation table lists
    the indexes (`SHOW TABLES`) as one flat list by `Name` and `Kind` (BIcraft's shape; Learn shows
    none, not compared with Desktop); columns come from `SHOW COLUMNS` (an object field as its
    dotted leaves); `keyword`, `text`, `ip`, the integer and float types (`half_float`,
    `scaled_float` too), `boolean` and `datetime` are read, `nested`, `unsigned_long`, `version`,
    `geo_point` and other types refused by name. A non-empty `keyColumnName` (later the same
    day, `search.rs`) names a column of each document's `_id`, read through the search API since
    the SQL API gives none: a point in time on the index, `POST /_search` pages with `size`, `sort`
    on `_shard_doc`, `search_after`, `_source: false` and `fields` (the SQL API's own way of
    reading columns, so the same values and types; dates asked as `strict_date_optional_time`),
    the latest `pit_id` each page, `DELETE /_pit` however the read ends; a timed-out search or a
    failed shard is an error; with a key column no filter folds (the evaluator filters after the
    read). A URL may carry a path prefix that every request goes under (segments of unreserved
    characters only, no `.` or `..`, no percent-encoding). Arrays stay refused (Learn says nothing
    about them; Elastic's `field_multi_value_leniency` returns an arbitrary first value): the SQL
    path passes the cluster's exception on, the search path names the field and the document.
    Sign-in is anonymous or Basic (Learn's two kinds,
    never over plain HTTP) from `source.credentials {kind: elasticsearch, url, authentication?,
    user?, password?}` (memory only, by host) or `BICRAFT_ELASTICSEARCH_USER` / `_PASSWORD`; no
    password appears in an error or `Debug`. Privacy levels (kind `elasticsearch`, by URL), Data
    source settings (edit and clear) and `source.navigate {kind: elasticsearch, url}`. Fuzz smoke
    `opensearch_answers` covers the JSON format too. [formats/opensearch.md](formats/opensearch.md#elasticsearch).
    **No cluster was available**: tested only against the fake cluster's Elasticsearch mode. Get
    data's entry landed 2026-12-16 (G58). Left: API keys; filters folded into the search's `query`
    with a key column; a real cluster. Get data's entry has a *Key column name* field since
    2026-12-17 (`source.navigate {kind: elasticsearch, url, key_column}`, G58).
  - **Intune Data Warehouse (v2) (2026-12-16):** `IntuneV2.Contents(dataWarehouseAsuUri [,
    [maxHistoryDays]])` runs in `crates/webdata` (`intune.rs`) as the OData connector's `Feed`
    (connector `odata`, no new client): the feed URL's query options are decoded and sent with
    every request, `$metadata` included (`Feed::query_on_metadata`), `api-version=v1.0` added when
    absent, `$` options and more than 32 refused; `maxHistoryDays` (Learn's 1–7, 14, 30) sent as
    `maxhistorydays`. The navigation table is the service document's entity sets (`OData.Feed`'s
    shape, BIcraft's, not compared with Desktop); rows follow `@odata.nextLink` within the OData
    caps. Microsoft Entra ID only (any other credential refused before a request): BIcraft's
    sign-in (`source.sign_in {kind: odata, url}`, default scope
    `https://api.manage.microsoft.com/.default` for a `*.manage.microsoft.com` URL) or a pasted
    token (`source.credentials {kind: web, url, authentication: bearer}`); the privacy kind is
    `web`, as for `OData.Feed`. `source.navigate {kind: intune, url, max_history_days?}`.
    [formats/intune.md](formats/intune.md). **No tenant was available**: tested only against the
    fake warehouse of `crates/webdata/src/fake.rs`, each new test seen failing with its guard
    broken. Get data's entry and folding limited to what the warehouse accepts landed 2026-12-16
    (G58; branch `feat/g58-get-data-intune`): a `$filter` is sent only when every condition
    compares `DateKey` or `RowLastModifiedDateTimeUTC` with `lt le eq ge gt` joined by `and`
    (Learn's rule; `Feed::filter_only` through a new `Source::folds_filter` hook), else the rows
    are filtered once read; no `$orderby` (not among the warehouse's options); the fake refuses
    any other `$filter` as the warehouse does. A `RowLastModifiedDateTimeUTC` filter folds since
    2026-12-16 (branch `feat/g21-odata-date-literals`): every `OData.Feed` writes a `#datetimezone`
    compared with an `Edm.DateTimeOffset` property as an OData `dateTimeOffset` literal (its
    offset kept; v2/v3 `datetimeoffset'…'`, and a `#datetime` against a v2/v3 `Edm.DateTime` as
    `datetime'…'`), per OASIS URL Conventions §5.1.1.14.1 and its ABNF; a `#datetime` or `#date`
    against an `Edm.DateTimeOffset`, or a property of another or unknown type, is not folded. The
    evaluator builds the new `Literal::DateTime` only for a source whose
    `Source::folds_datetime` is true (the OData connector), so the SQL connectors are unchanged
    (each refuses one by name). [formats/odata.md](formats/odata.md#folding). Tested against
    the fake warehouse only, each new test seen failing with its guard broken. Left: a real
    tenant (whether the warehouse types the property `Edm.DateTimeOffset` and accepts an offset
    other than `Z`); `Edm.TimeOfDay` and `Edm.Duration` comparisons.
  - **Power BI datamarts (2026-12-17, branch `feat/g21-cognite-datamarts`):**
    `PowerBI.Datamarts(server)` runs in `crates/sqlserver` (`datamarts.rs`) over the TDS client and
    the Fabric entries' Microsoft-Entra-only source (`fabric::entra_source`, connector
    `sqlserver`, no new client): Learn's connector page (read 2026-12-17) names one optional
    `server`, a datamart's TDS endpoint. With it, the endpoint is read as `Sql.Databases` reads a
    server: the databases the login reaches (so no database name is guessed), then each one's
    tables and views, steps folded into one `SELECT`; a SQL Server or Windows login is refused
    before anything is sent; imported (Learn lists DirectQuery only). Without a server it is
    refused by name (no public API gives the datamarts with their endpoint). Privacy kind
    `sqlserver`, named by the endpoint; `source.navigate {kind: datamarts, server}`
    (`navigate::datamarts`, items `database.table`). [formats/fabric.md](formats/fabric.md#power-bi-datamarts).
    Tested against the fake TDS server only, each new test seen failing with its guard broken.
    Left: a real datamart (the token's resource, the databases the endpoint lists); the listing
    without a server; Desktop's Navigator compared. Get data entry *Power BI datamarts* since 2026-12-17 (G58).
  - **Cognite Data Fusion (OData) (2026-12-17, branch `feat/g21-cognite-datamarts`):**
    `Cognite.Contents(project[, environment])` runs in `crates/webdata` (`cognite.rs`) as the
    OData connector's `Feed` (connector `odata`, no new client or sign-in): a project name is read
    at `{environment}/odata/{apiVersion}/projects/{project}` (Cognite's documented service URL;
    `environment` defaults to `https://api.cognitedata.com`, one path segment after it is the API
    version, else `v1`: BIcraft's reading, neither Learn nor Cognite gives the rule), an http or
    https identifier (a data model's URL) is read as given, `tenantId` after `?` is dropped and
    any other option refused, a custom query (`$filter`…) by name. Microsoft Entra ID only
    (`require_entra`: any other credential refused before a request). The navigation table is the
    service document's entity sets (OData.Feed's shape). Privacy kind `web`, named by the
    identifier; `source.navigate {kind: cognite, project, environment?}`; the fake service
    `fake::cognite`. [formats/cognite.md](formats/cognite.md). Tested against the fake service
    only, each new test seen failing with its guard broken. Cognite retires this connector on
    2026-12-31 (for existing reports only). Left: a real project (the URL rule, the token's
    resource); custom queries; Desktop's Navigator compared. Get data entry *Cognite Data Fusion (OData)* since 2026-12-17 (G58).
  - **Microsoft Outlook Calendar (2026-12-17):** `MicrosoftGraphCalendar.Contents([options])` runs
    in `crates/webdata` (`outlook.rs`) over the OData connector's HTTP client (connector `odata`,
    no new client or sign-in): `HierarchicalNavigation` (default true) lists the signed-in user's
    calendars (`GET /me/calendars`), each row's `Data` its events (`/me/calendars/{id}/events`),
    false makes the call the events table (`/me/events`); `ColumnView` `"Basic"` gives fourteen
    event properties (**BIcraft's choice**: Learn lists no columns), `"All"` Graph's 42, typed as
    Graph's *event* resource says (`DateTimeOffset` as `datetimezone`, complex types as records,
    collections as lists, at most 32 levels). `$select` on every request, `$top` on the first;
    pages through `@odata.nextLink` on Graph's origin, within the page cap, stopping at a row
    limit (the flat table folds its steps: `root_folds`). A 429 or 503 is retried after its
    `Retry-After` (now read by `http::Response`) within `Settings::retry`. Microsoft Entra ID
    only (any other credential refused before a request): `source.sign_in {kind: odata, url:
    "https://graph.microsoft.com/"}` or a pasted token (`source.credentials {kind: web}`); the
    privacy kind is `web`, one source `https://graph.microsoft.com/` (`sources::MICROSOFT_GRAPH`).
    `source.navigate {kind: outlook_calendar, hierarchical?, column_view?}`.
    [formats/outlook.md](formats/outlook.md). **No mailbox was available**: tested only against
    the fake Graph of `crates/webdata/src/fake.rs` (bearer checked, two items a page, 429 with
    `Retry-After`), each new test seen failing with its guard broken. Left: a real mailbox (the
    Graph scopes BIcraft's sign-in application is granted); Desktop's Navigator and Basic columns
    compared; the Get data gallery entry; Microsoft Outlook Mail (`MicrosoftGraphMail.Contents`):
    Learn's page names the function but no parameter, Navigator or column, so it is not run.
  - **Smartsheet (2026-12-17, branch `feat/g21-smartsheet`):** `SmartsheetGlobal.Contents(region
    [, options])` runs in `crates/webdata` (`smartsheet.rs`, connector `smartsheet`) over the web
    connectors' HTTP client, against Smartsheet's REST API 2.0 at the region's host (`"US"`
    `api.smartsheet.com`, `"EU"` `api.smartsheet.eu`, Learn's two values; others refused; the
    options record takes no field). The Navigator is **BIcraft's own shape** (Learn shows none):
    the workspaces (`maxItems`/`lastKey` pages), then a `Sheets` folder (`GET /sheets`, every
    sheet) and a `Reports` folder; a workspace or folder lists its folders, sheets and reports
    (`…/children`, dashboards and templates left out), each row with its `Id`. A sheet or report
    is read 1000 rows a page up to `totalRowCount` or the row limit (a short page before the end
    is an error), its columns typed by their Smartsheet type (text and number `any`, `DATE` a
    date, `ABSTRACT_DATETIME` a datetime, `DATETIME` a datetimezone, `CHECKBOX` logical, an
    unticked one false, contacts, picklists, durations and predecessors text). A 429 is retried
    within `Settings::retry`, then a catchable `DataSource.Error` naming the rate limit. A
    pasted API access token (`source.credentials {kind: smartsheet, token}` or
    `BICRAFT_SMARTSHEET_TOKEN`) goes as a bearer to the two API roots only; Desktop's OAuth
    sign-in is not available. Privacy kind `smartsheet`, one source `Smartsheet`, Data source
    settings, `source.navigate {kind: smartsheet, region?, within?}`.
    [formats/smartsheet.md](formats/smartsheet.md). **No Smartsheet account was tried**: tested
    against the fake API of `crates/webdata/src/fake/smartsheet.rs` (bearer checked, list pages,
    a 2345-row sheet, a report, 429 answers), each new test seen failing with its guard broken.
    Left: a real account; `SmartsheetGlobal.Query` (named on Learn without its parameters, so
    refused); the Navigator, column types and contact columns compared with Desktop's;
    multi-contact and multi-picklist values as lists (the API's `level`).
  - **Data Virtuality LDW (2026-12-17, branch `feat/g21-data-virtuality`):**
    `DataVirtuality.Database(server, database [, options])` runs over the PostgreSQL connector's
    client in a Data Virtuality mode (connector `datavirtuality`,
    `PostgresConnector::data_virtuality`), since Data Virtuality's documentation names the
    PostgreSQL protocol for its ODBC port: default port 35433 (its TLS port), the PostgreSQL TLS
    settings and pool, a startup with only `user`, `database` and `client_encoding`, simple
    queries only (text results), navigation by schema then table (`Name`/`Kind`) from
    `information_schema.tables`. Folded: column picks, filters on numbers, dates (`CAST('…' AS
    DATE)`) and logicals, row counts (`LIMIT`); text comparisons, sorts, groupings and joins run
    locally (the server's collation is not documented); no native query or foreign keys; the
    options record must be empty (Learn documents none of its fields). Credentials of kind
    `datavirtuality` (memory only, or `BICRAFT_DATAVIRTUALITY_USER` /
    `BICRAFT_DATAVIRTUALITY_PASSWORD`), privacy kind, Data source settings, `source.navigate
    {kind: datavirtuality, server, database}`. [formats/data-virtuality.md](formats/data-virtuality.md).
    **No Data Virtuality server was tried**: tested against the fake PostgreSQL server
    (`crates/postgres/tests/fake_pg/data_virtuality.rs`,
    `data_virtuality_from_navigator_to_refresh`), each new test seen failing with its guard broken.
    Left: a real server; Desktop's Navigator M; the options fields; DirectQuery's grouped query
    (not folded). Get data's *Data Virtuality LDW* entry landed 2026-12-17 (G58).
  - **Azure Synapse Analytics workspace (2026-12-17, branch `feat/g21-synapse-workspace`):**
    `Synapse.Contents(option?)` runs in `crates/sqlserver` (`synapse.rs`, connector `synapse`).
    Learn names the function and a Navigator of workspaces, databases and tables found through
    Azure role-based access control; BIcraft lists them through Azure Resource Manager's public
    REST API (*Subscriptions - List*, *Workspaces - List*, *Sql Pools - List By Workspace*, each
    paged by `nextLink`, a link off the Azure Resource Manager URL refused before any token goes
    there) with the Fabric entries' REST client, then reads a pool over TDS as `Sql.Database`
    does (folding included): the serverless pool `Built-in` lists its databases, a dedicated pool
    is one database named after it, and a pool whose REST status is not `Online` is named with
    that status and never reached. The listings send the Azure Resource Graph token
    (`source.sign_in {kind: resourcegraph}`), the endpoints the SQL Server sign-in of the
    endpoint or of `sql.azuresynapse.net` (Microsoft Entra only; an endpoint outside that domain
    gets no token). Privacy kind `synapse`, one source `Synapse`, Data source settings,
    `source.navigate {kind: synapse_workspace, workspace, pool, database?}`.
    [formats/synapse-workspace.md](formats/synapse-workspace.md). **No Azure tenant was tried**:
    tested against the fake Fabric REST server's new Azure Resource Manager listings and the fake
    TDS server, each new test seen failing with its guard broken. Left: a real tenant; the
    Navigator's levels, keys and columns compared with Desktop's; national clouds; Spark pools as
    such (their tables are reached through the serverless pool). Get data's *Smartsheet* entry
    landed 2026-12-17 (G58), as did the *Azure Synapse Analytics workspace* entry, for which
    `source.navigate {kind: synapse_workspace}` now also lists the levels above a database (the
    workspaces, a workspace's pools, the serverless pool's databases), each with the parameters
    that open it, a paused pool with its error.
  - **SIS-CC SDMX (2026-12-17, branch `feat/g21-sdmx`):** `SDMX.Contents(url, option [,
    language])` runs in `crates/webdata` (`sdmx.rs`, connector `sdmx`) over the web connectors'
    HTTP client: one anonymous `GET` of the SDMX REST data query URL (Learn: Anonymous only) with
    `Accept: application/vnd.sdmx.data+csv; version=1.0.0; labels=both` and the language
    preference as `Accept-Language`. The SDMX-CSV 1.0 message (Learn: the one format read) is
    read by `bicraft-data`'s RFC 4180 reader (delimiter `,` or `;` after `DATAFLOW`, row limit,
    1000 columns): one row per observation, the message's columns in order, `OBS_VALUE` a number
    (empty or `NaN` null, `,` decimals in a `;` message, other text an error), the rest text;
    `"Show codes and labels"` keeps `FREQ: Frequency`, `"Show codes only"` the code, `"Show
    labels only"` the label or the code when the service gave none (the language fallback is the
    service's, per the field guide). Another format (SDMX-ML), a message without `OBS_VALUE`, two
    columns of one name and a non-2xx status are errors. Privacy kind `web`, the source the URL;
    family `sdmx`; no Navigator (the call is a table). [formats/sdmx.md](formats/sdmx.md). **No
    SDMX service was tried**: tested against the fake service of `crates/webdata/src/fake/sdmx.rs`
    (labels in English and French chosen by `Accept-Language`, a `;` message for French, a
    missing value, an unnamed code, SDMX-ML and bad answers), each new test seen failing with its
    guard broken. Get data entry *SIS-CC SDMX* since 2026-12-17 (G58). Left: a real SDMX service; the
    table's columns and types compared with Desktop's; whether Desktop splits a free-text
    attribute of the form `Word: text` (the message does not say which columns are coded).
  - **Exasol (2026-12-13):** `Exasol.Database(server, encrypted)` runs over `crates/exasol`
    (layer L3, connector `exasol`), a client of Exasol's JSON API on a WebSocket (RFC 6455, its
    own frame reader and bounded JSON parser): TLS when `encrypted` is `"Yes"` (bundled roots,
    `BICRAFT_EXASOL_CA_FILE`, `BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE`, or a certificate
    fingerprint in the server text), protocol version 3, the password encrypted with the
    server's RSA key (PKCS #1 v1.5, `num-bigint`), the command timeout as the session's
    `queryTimeout` and as a deadline; host lists and ranges (`exa1..3:8563`) tried in order;
    navigation by schema then table or view (`Name` and `Kind`) from `EXA_ALL_TABLES` and
    `EXA_ALL_VIEWS`; result sets fetched by handle in 5 MiB requests, then closed; folded
    queries and DirectQuery's grouped query in Exasol's SQL (`LIMIT`, no widening cast around
    `SUM`); `Value.NativeQuery` without parameters; credentials of kind `exasol` (memory only, or
    `BICRAFT_EXASOL_USER` / `_PASSWORD`), privacy levels, Data source settings,
    `source.navigate {kind: exasol, server, encrypted?}` and Get data's Exasol entry. Sources
    and differences in [formats/exasol.md](formats/exasol.md). **No real Exasol server was
    available**: tested only against a scripted server of our own.
  - **IBM Netezza (2026-12-15):** `Netezza.Database(server, database, [options])` runs over a
    client of Netezza's own protocol in `crates/postgres` (`nz_proto.rs`, `nz_conn.rs`,
    `netezza.rs`; connector `netezza`), which reuses the PostgreSQL connector's TCP, TLS
    settings, bounds and SQL writer: the handshake (version 6, older versions a server proposes
    down to 2), TLS only-secured by default and never a fall-back to clear text, a user and
    password signed in with MD5 or SHA-256 (clear text inside TLS only; Kerberos and crypt
    refused with the reason), binary records (`X`/`Y`) and text rows (`D`) decoded with every
    length bounded; the options Learn documents (`ConnectionTimeout`, `CommandTimeout`,
    `NormalizeDatabaseName` upper-casing the database by default, `HierarchicalNavigation` flat
    by default, `CreateNavigationProperties`); navigation from `_V_TABLE` and `_V_VIEW`; column
    selection, row filters and row limits folded into one `SELECT`; credentials of kind
    `netezza` (memory only, or `BICRAFT_NETEZZA_USER` / `_PASSWORD`), privacy levels, Data source
    settings and `source.navigate {kind: netezza, server, database}`. A scripted fake server
    (`crates/postgres/src/fake/netezza.rs`) and a fuzz smoke test. Sources and differences in
    [formats/netezza.md](formats/netezza.md). **No real Netezza server was available.**
  - **Oracle Database (2026-12-15, part 1):** `Oracle.Database(server [, options])` runs over
    `crates/oracle` (layer L3, connector `oracle`), BIcraft's own client of Oracle Net (TNS
    packets: connect, accept, refuse, redirect, resend, markers) and the two-task protocol (TTC,
    field versions 8 to 24, i.e. 12.2 to 23ai): TCP, or TLS for a `tcps://` server (bundled
    roots, `BICRAFT_ORACLE_CA_FILE`, `BICRAFT_ORACLE_TRUST_SERVER_CERTIFICATE`); the O5LOGON
    sign-in with the 12c (PBKDF2-SHA512) and 11g verifiers, the server's proof checked before any
    statement (AES over the `aes` crate); Easy Connect server texts (`host`, `host:port/service`,
    `tcps://…`); `SELECT` executed and fetched 500 rows at a time, repeated values read from
    bit vectors, cursors closed with the next call; NUMBER as exact decimals, the binary floats,
    text in the database and national character sets, RAW, DATE and the TIMESTAMP types (with
    time zone offsets), BOOLEAN; LOBs, intervals, ROWIDs, objects, JSON and vectors refused by
    name; navigation of the tables and views outside Oracle-maintained schemas (flat `SCHEMA.TABLE`,
    or by schema with `HierarchicalNavigation = true`); folded column selection, filters, sorts
    and row limits in Oracle's SQL (`FETCH FIRST n ROWS ONLY`, `NULLS FIRST`/`LAST`); `Query` and
    `Value.NativeQuery` without parameters; credentials of kind `oracle` (memory only, or
    `BICRAFT_ORACLE_USER` / `_PASSWORD`), privacy levels, Data source settings and
    `source.navigate {kind: oracle, server}`. Facts from Oracle's open-source python-oracledb
    (UPL-1.0 or Apache-2.0), sources and differences in [formats/oracle.md](formats/oracle.md).
    **No real Oracle server was available**: tested only against a scripted server of our own.
  - **Google BigQuery (2026-12-14):** `GoogleBigQuery.Database([options])` runs over BigQuery's
    REST API v2 (a new crate, `crates/bigquery`, layer L3, connector `bigquery`): an OAuth access
    token as a bearer header (`source.credentials {kind: bigquery, token}`, memory only, or
    `BICRAFT_BIGQUERY_TOKEN`); navigation by project, dataset (`Kind = "Schema"`) and table or
    view from the paged listings, columns from `tables.get`; queries posted in the billing project
    (Learn's `BillingProject`, else the first project listed), polled while `jobComplete` is false
    and read page by page, all under one deadline (`CommandTimeout`) and bounded in pages, bytes
    and rows; BigQuery's types mapped to M (`TIMESTAMP` as a datetimezone at offset 0, records and
    repeated fields as JSON text); folded queries and DirectQuery's grouped query in GoogleSQL
    (backticks per part of `project.dataset.table`, `DATE '…'`, `NULLS FIRST`/`LAST`, no
    `COLLATE`; DAX's Currency rounding times `NUMERIC '0.0001'`, as `0.0001` is a `FLOAT64`);
    Learn's options (`BillingProject`, `UseStorageApi` accepted, `ConnectionTimeout`,
    `CommandTimeout`, `Implementation`); privacy levels and Data source settings with the one
    source `GoogleBigQuery`, `source.navigate {kind: bigquery, project?, billing_project?}` and
    Get data's Google BigQuery entry. `BICRAFT_BIGQUERY_API_ROOT` points the client at another
    root, for tests and private endpoints. Differences in [formats/bigquery.md](formats/bigquery.md).
    **Never tried against real BigQuery**: tested only against the fake REST server of
    `crates/bigquery/src/fake.rs`.
  - **Google BigQuery (Microsoft Entra ID) (2026-12-16):** `GoogleBigQueryAad.Database(billingProject[,
    options])` runs over the same client (same Navigator, rows, types and folding; every query in
    `billingProject`; options `BYOID_AudienceUri` or `AudienceUri`, `UseStorageApi`,
    `ConnectionTimeout`, `CommandTimeout`, `Implementation`). Before its first request the source
    exchanges the Microsoft Entra access token for a Google one at Google's Security Token Service
    (RFC 8693, form-encoded: the workforce pool provider's audience, by default Learn's
    `powerquery-<tid>/providers/azuread`, `cloud-platform` scope, subject token type JWT,
    `userProject` the billing project), again when `expires_in` is near; a refused exchange is a
    credentials error naming the STS's `error` without either token. The Entra token is the one
    `source.credentials {kind: bigquery, server: GoogleBigQueryAad, token}` stored or the session's
    sign-in `source.sign_in {kind: bigquery, scope}`; one source, `GoogleBigQueryAad`, for privacy
    levels and Data source settings; `source.navigate {kind: bigquery_entra, billing_project,
    audience?, project?, use_storage_api?, connection_timeout?, command_timeout?}` (the last three
    added with Get data's entry, G58). `BICRAFT_BIGQUERY_STS_URL` points the exchange elsewhere
    for tests.
    Facts in [formats/bigquery.md](formats/bigquery.md#microsoft-entra-id-sign-in-googlebigqueryaaddatabase).
    **Never tried against Google's STS or a real workforce pool**: tested only against the fake
    STS of `crates/bigquery/src/fake.rs`.
  - **Starburst (2026-12-14):** `StarburstPresto.Contents(Host, Port [, options])` runs over
    `crates/trino` (layer L3, connector `starburst`), a client of Trino's HTTP client protocol
    (`POST /v1/statement`, then each page's `nextUri`): HTTPS by default (bundled roots,
    `BICRAFT_STARBURST_CA_FILE`, `BICRAFT_STARBURST_TRUST_SERVER_CERTIFICATE`), basic
    authentication with a user and optional password (the password sent over HTTPS only), the
    `Catalog` option (also `X-Trino-Catalog`) and `ExtraConnectionString`'s TLS properties; one
    deadline per statement, each page and the whole answer capped in bytes, the rows at the
    caller's cap, a statement stopped early cancelled with a `DELETE` on its last `nextUri`, a
    `nextUri` on another origin refused, `429`/`502`/`503`/`504` retried; navigation by catalog,
    schema, then table or view (`Name` and `Kind`) from `SHOW CATALOGS` and `information_schema`;
    Trino's types mapped to M (`timestamp with time zone` with an offset only); folded queries and
    DirectQuery's grouped query in Trino's SQL (`NULLS FIRST`/`LAST`, `U&''` for NUL, `CAST(… AS
    double)` for doubles); credentials of kind `starburst` (memory only, or
    `BICRAFT_STARBURST_USER` / `_PASSWORD`), privacy levels, Data source settings,
    `source.navigate {kind: starburst, server, port?, catalog?}` and Get data's Starburst entry.
    Sources and differences in [formats/trino.md](formats/trino.md). **No real Starburst or Trino
    server was available**: tested only against the fake coordinator of `crates/trino/src/fake.rs`.
  - **Starburst secured by Microsoft Entra ID (2026-12-15):** `StarburstAad.Contents(Host, Port [,
    options])` runs through the same connector (`starburst`), as Learn's *Starburst secured by
    Entra ID* page documents it: an access token sent as `Authorization: Bearer` without a user
    name (HTTPS only), from `source.credentials {kind: starburst, authentication: token}` or the
    host's Entra sign-in (`source.sign_in {kind: starburst, server, scope}`, the coordinator's
    scope required), else the user name and password; `StarburstPresto.Contents` never sends a
    token. The `Role` option now runs for both functions: `SET ROLE` once, then the coordinator's
    `X-Trino-Set-Role` answer sent back as `X-Trino-Role`. Undocumented `ExtraConnectionString`
    keys are refused by the name the user wrote. `source.navigate {kind: starburst_entra}` writes
    `StarburstAad.Contents`; Data source settings show a token as `token` and a sign-in's state.
    [formats/trino.md](formats/trino.md). Fake coordinator only; Get data's *Starburst (Microsoft
    Entra ID)* entry came 2026-12-16 (G58).
  - **Azure's databases (2026-12-12):** Get data's *Azure SQL database*, *Azure Synapse Analytics
    SQL* and *Azure SQL Managed Instance* entries write `Sql.Database(server, database)` (Learn's
    Azure SQL database and Azure Synapse Analytics (SQL DW) connector pages) through the SQL
    Server connector, always encrypted, gateway redirect followed, Entra through `FEDAUTH`
    ([formats/tds.md](formats/tds.md), *Azure SQL, Synapse and SQL Managed Instance*). *Azure
    Database for PostgreSQL* and *Azure Database for MySQL* write `AzurePostgreSQL.Database` and
    `AzureDatabaseForMySQL.Database` (Learn's pages for those connectors), which the PostgreSQL
    and MySQL connectors now run as their own functions; an Azure server (by function or by its
    `*.postgres.database.azure.com` / `*.mysql.database.azure.com` name) is refused before any
    connection when TLS was turned off, a `user@server` name goes as typed, and an Entra access
    token is taken as the password (up to 16,384 characters, sent inside TLS only). **No real
    Azure service was tried**: fake servers only (`azure_servers_run_over_tls_only` in both
    crates, four Get data UI tests) ([formats/data-sources.md](formats/data-sources.md), *Azure
    Database for PostgreSQL*; [formats/mysql.md](formats/mysql.md)).
  - **Dataverse (2026-12-14):** the SQL Server connector runs `CommonDataService.Database(server
    [, [CreateNavigationProperties]])`, Power Query's Dataverse connector (Learn's Dataverse
    connector page and "Use SQL to query data"), over the environment's TDS endpoint
    (`<org>.crm.dynamics.com`, port 1433 or a `,port`): Microsoft Entra sign-in only (a stored
    login, a Windows account or the environment variables' login refused before any connection;
    `source.sign_in` asks for a token for the environment's own URL), the environment's default
    database, the flat list of its tables (`dbo`, so named by logical name), the SQL Server
    connector's folded `SELECT`, `Value.NativeQuery` limited to Dataverse's read-only SQL (a
    `SELECT` or `DECLARE`; DML, DDL, procedures, `INTO`, `WITH`, `OPTION`, `OVER`, `ROLLUP`,
    `CUBE`, grouping sets, `FREETEXT` and `AT TIME ZONE` refused before sending), no foreign keys
    read; `source.navigate {kind: dataverse, server}`, privacy levels and Data source settings of
    kind `sqlserver`, Get data's *Dataverse* entry. **No real environment was tried**: the fake TDS
    server only (`dataverse_signs_in_with_entra_only_and_reads_its_tables`,
    `dataverse_lists_and_previews_its_tables_after_an_entra_sign_in_only`, two Get data UI tests)
    ([formats/tds.md](formats/tds.md), *Dataverse*).
  - **Hadoop File System (2026-12-14):** `Hdfs.Files(url)` and `Hdfs.Contents(url)` run
    (`allow_connectors: ["hdfs"]`, `crates/webdata/src/hdfs.rs`) over the name node's WebHDFS
    REST API (Apache Hadoop's *WebHDFS REST API*: `op=LISTSTATUS`, `op=OPEN`): the URL is the name
    node's `http` or `https` address and the folder (`hdfs://` refused with the form to use); the
    columns of `Folder.Files` (`Content` read when used, dates from the listing's milliseconds as
    UTC, no creation time), subfolders followed at most 64 deep and 10 000 folders, a read
    following the name node's redirect to a data node on the same scheme only, at most 10
    redirects; anonymous, or the credential stored for the URL (`source.credentials {kind: web}`),
    no Kerberos; privacy levels and Data source settings as a web source; `source.navigate {kind:
    hdfs, url}` and Get data's *Hadoop File (HDFS)* entry. **No real cluster was tried**: the fake
    name node only (`hdfs_files_lists_every_file_and_combines_csv_contents`,
    `hdfs_contents_navigates_folders_with_dates_and_sizes`,
    `hdfs_refusals_are_errors_with_their_reason`, a Get data UI test)
    ([formats/hdfs.md](formats/hdfs.md)).
  - **Common Data Service (legacy) and Business Central (2026-12-15):** the OData connector
    (`allow_connectors: ["odata"]`) also runs `Cds.Entities(url [, options])`, a Dataverse
    environment's Web API (`<url>api/data/v9.2/`), and
    `Dynamics365BusinessCentral.ApiContentsWithOptions(environment, company, apiRoute [,
    options])`, Business Central online's API (`api.businesscentral.dynamics.com/v2.0/<environment>/
    api/<route>/`), both over its OData client and with a Microsoft Entra sign-in only (any other
    credential refused before a request; `source.sign_in {kind: odata, url}`). `Cds.Entities`:
    `Source{[Group="entities"]}[Data]` then `{[EntitySetName]}[Data]`, `ReorderColumns` (columns in
    name order) and `UseFormattedValue` (a `<field>_display` label column per choice, state and
    status field, from `EntityDefinitions` and the `FormattedValue` annotation; a label column
    selects its field), `Prefer: odata.maxpagesize=5000`. Business Central: the companies, the
    `v2.0` route (or a custom `publisher/group/version` given), then the entity sets read at
    `companies(<id>)/<set>`; `UseReadOnlyReplica`, `AcceptLanguage`, `Timeout` and
    `ODataMaxPageSize`; no environment list (refused with the reason).
    `source.navigate {kind: dataverse_legacy, url}` and `{kind: business_central, environment,
    company?}`, privacy levels and Data source settings as web sources, Get data's two entries.
    **No real environment or tenant was tried**: the fake OData services only
    (`crates/webdata/tests/dynamics.rs`, an engine and two Get data UI tests)
    ([formats/dynamics.md](formats/dynamics.md)). The other `Dynamics365BusinessCentral.*` and
    `Cds.*` functions stay refused: Learn documents neither their arguments nor their navigation.
  - **Dynamics NAV (2026-12-15):** `DynamicsNav.Contents(url, company)` runs over the same OData
    client (`allow_connectors: ["odata"]`, `crates/webdata/src/dynamics.rs`), as Learn's
    *Dynamics NAV* connector page now documents it (a required OData URL, an optional company,
    Basic only): the company's published web services (the service document's entity sets but
    `Company`), each read at `Company('<name>')/<service>` (quotes doubled, the name
    percent-encoded), typed from `$metadata`, paged by `@odata.nextLink`, folded as OData's. Only a
    Basic credential is sent (a user name and a password or web service access key, stored by
    `source.credentials {kind: web, authentication: basic}`); anonymous, key and Entra
    credentials are refused before any request. A company must be given: Learn does not say what
    the connector lists without one, so `null` is refused with that reason.
    `source.navigate {kind: dynamics_nav, url, company}`, privacy levels and Data source settings
    as a web source. **No real NAV or Business Central server was tried**: the fake OData service
    only (`crates/webdata/tests/dynamics.rs`, one engine test). Not run, with the reason:
    Azure DevOps and Azure DevOps Server (`VSTS.Feed`, `VSTS.AnalyticsViews`, `VSTS.Views`,
    `VSTS.AccountContents`): Learn's connector page gives only `VSTS.AnalyticsViews(url, project,
    options)` with no option names, and no page documents `VSTS.Feed`'s arguments or the Analytics
    views' listing API (the Analytics OData endpoint itself, `https://analytics.dev.azure.com/
    <organization>/<project>/_odata/<version>/`, already reads through `OData.Feed` with a Basic
    credential holding a personal access token as its password, as Learn's *Client
    authentication options* describes); Dynamics 365 Customer Insights
    (`CustomerInsights.Contents(options)`, Entra only, no URL or API given on its connector page);
    Project Online (no Learn connector page found).
  - **Business Central (on-premises) (2026-12-15):**
    `Dynamics365BusinessCentralOnPremises.Contents(url, company)` runs through the same code as
    `DynamicsNav.Contents` (`dynamics::Nav`, `nav_options_for`), as Learn's *Dynamics 365
    Business Central (on-premises)* page documents it (a required OData URL of the same shape, a
    nullable company, Basic only): the company's web services, read at
    `Company('<name>')/<service>`, Basic only (a Windows sign-in is not sent and the refusal says
    so), a company required for the same reason; `source.navigate {kind: business_central_onprem,
    url, company}`, privacy levels and Data source settings as a web source,
    `allow_connectors: ["odata"]`. [formats/dynamics.md](formats/dynamics.md). Fake OData service
    only; Get data's entry came 2026-12-16 (G58).
  - **Azure Cosmos DB v2 (2026-12-15):** `CosmosDB.Contents(host [, options])` runs over
    `crates/cosmosdb` (`v2.rs`, connector `cosmosdb`, the account key): a navigation table of the
    databases (`Kind` `Database`), then their containers (`Kind` `Table`); a container's columns
    are the top-level properties holding text, numbers, logicals or null in its first 1000
    documents (Learn's sample size; objects and arrays left out, as Learn says the connector does
    not support them), its rows every document, a value of another type than its column a
    catchable error naming the property. `NUMBER_OF_RETRIES` bounds the retries of HTTP 408, 412
    and 429 (the v1 function keeps retrying 429 only); the two passdown options are accepted and
    change nothing (BIcraft sends no aggregate or sort to the service, Learn's behaviour for
    `0`); other options refused by name. `source.navigate {kind: cosmosdb_v2, url}`.
    [formats/cosmosdb.md](formats/cosmosdb.md). Fake server only; the navigation keys and
    inferred types are BIcraft's own, not compared with Desktop; Get data's entry came 2026-12-16 (G58).
  - **Google Sheets (2026-12-15):** `GoogleSheets.Contents(url)` runs
    (`allow_connectors: ["googlesheets"]`, `crates/webdata/src/google_sheets.rs`): the URL must
    start with `https://docs.google.com/spreadsheets/d/` (any other refused with the reason, before
    a request), the spreadsheet id is read from it and the rest ignored, and the spreadsheet is
    exported as an Excel workbook through the Google Drive API's `files.export` (at most 10 MB,
    the Drive API's own export limit; a larger answer is a limit error) and read by BIcraft's
    workbook reader, so the navigation table lists its sheets as `Excel.Workbook` does. An access
    token the caller gets from Google (`source.credentials {kind: googlesheets, token}` or
    `BICRAFT_GOOGLE_SHEETS_TOKEN`) is sent to the Drive API only; no browser sign-in. Privacy
    levels and Data source settings (one source per spreadsheet URL), `source.navigate {kind:
    googlesheets, url}` and Get data's *Google Sheets* entry. Import only, as Learn's connector page
    says. **No real Google account was tried**: a fake Drive API serving a workbook BIcraft writes
    (`crates/webdata/tests/google_sheets.rs`, `google_sheets_from_get_data_to_refresh`,
    `other_urls_and_hostile_params_are_refused`, a Get data UI test)
    ([formats/google-sheets.md](formats/google-sheets.md)).
  - **Microsoft Fabric Warehouse, Lakehouse and KQL Database (2026-12-15):** the SQL Server
    connector runs `Fabric.Warehouse(options?)` and `Lakehouse.Contents(options?)`: the
    workspaces, then the chosen workspace's warehouses or lakehouses, listed through the Fabric
    REST API (`/v1/workspaces`, `…/warehouses`, `…/lakehouses`) page by page by
    `continuationToken`, bounded in pages, bytes, entries and time; each item's SQL connection
    string is its TDS endpoint (a lakehouse's SQL analytics endpoint only once provisioned), its
    database the item's name, read and folded as `Sql.Database` does (joins not folded); the
    navigation columns (`workspaceId`, `warehouseId`, `lakehouseId`) are BIcraft's own. Microsoft
    Entra tokens only: `api.fabric.microsoft.com`'s (default scopes `Workspace.Read.All` and
    `Item.Read.All`) and the endpoints' (their own, else the one kept under
    `fabric.microsoft.com`); a token goes only to a host under `fabric.microsoft.com`. Options
    `HierarchicalNavigation`, `EnableVorder`, `OutputMetadataRefresh` (false only). The Kusto
    connector runs `AzureDataExplorer.KqlDatabase(queryUri, database, …)`; its discovery mode is
    refused (the REST API gives no database name). Privacy levels and Data source settings list the
    Fabric calls under `api.fabric.microsoft.com`. Azure Synapse Analytics SQL already ran through
    `Sql.Database`. Sources in [formats/fabric.md](formats/fabric.md). **No real Fabric tenant was
    tried**: the fake Fabric REST server (`crates/sqlserver/src/fake_fabric.rs`) and the fake TDS
    and Kusto servers only.
  - **SQL database in Fabric and Fabric SQL analytics endpoint (2026-12-16):** the SQL Server
    connector runs `FabricSql.Contents([HierarchicalNavigation])` (the workspaces, then a
    workspace's SQL databases from `…/sqlDatabases`, each read at its `serverFqdn` in its
    `databaseName`, navigation column `sqlDatabaseId`) and `OneLake.SqlAnalytics(workspace,
    database, artifactType[, [ConnectionTimeout]])` (the lakehouse or warehouse named `database` in
    the workspace whose id is `workspace`, found through the same listings, its database navigated
    as `Sql.Database`'s; an unknown workspace id or item refused by name, another item type
    refused before any request), over the Warehouse entry's discovery, tokens, bounds and folding.
    Learn lists DirectQuery only for both; BIcraft imports. `allow_connectors: ["sqlserver"]`,
    privacy levels and Data source settings under `api.fabric.microsoft.com`, `source.navigate
    {kind: fabric_sql, workspace, database}` and `{kind: fabric_sql_analytics, workspace, database,
    artifact_type}`. **No real Fabric tenant was tried**: the fake Fabric REST and TDS servers only
    (`fabric_sql_database_lists_its_items_and_loads_a_folded_table`,
    `onelake_sql_analytics_reads_the_named_items_endpoint`). Get data's two entries came 2026-12-16
    (G58; no credential field: Microsoft Entra sign-in only). Left: `OneLake.SqlAnalytics` for item
    types other than Lakehouse and Warehouse (mirrored databases), DirectQuery. - **OneLake Files
    (2026-12-16):** the Azure Storage connector runs `OneLake.Contents(path[,
    [ConnectionTimeout]])` over OneLake's Data Lake Storage compatible endpoint
    (`onelake.dfs.fabric.microsoft.com`, the path's workspace the filesystem, the rest the
    listing's directory): the files under the path in `AzureStorage.DataLake`'s flat shape
    (BIcraft's own; Learn shows none), each `Content` read when used. The path is checked before
    any request (`/<workspace>/<item>[/<folder>…]`, the item an id or a name with its type), other
    options refused by name; a Microsoft Entra token for the account `onelake` only (key, SAS and
    anonymous refused), never shown in an error, even echoed by the server.
    `allow_connectors: ["azurestorage"]`, privacy levels and Data source settings under
    `onelake.dfs.fabric.microsoft.com` (the account `onelake`), `source.navigate {kind: onelake,
    path}`. **No real OneLake was tried**: the fake storage server only
    (`onelake_lists_a_folder_and_reads_a_file`, `onelake_files_with_a_token`;
    [formats/azure-storage.md](formats/azure-storage.md#onelake-files)).
  - **Google Analytics (2026-12-15):** `GoogleAnalytics.Accounts([Implementation = "2.0"])` runs
    (`allow_connectors: ["googleanalytics"]`, `crates/webdata/src/google_analytics.rs`) over Google's
    Analytics Admin API (accounts and properties, paged by `nextPageToken`) and Data API (a
    property's metadata, then `runReport` paged by `offset` up to `rowCount`). A property is a cube:
    the evaluator folds `Cube.Transform`, `Cube.AddAndExpandDimensionColumn`,
    `Cube.AddMeasureColumn`, `Cube.CollapseAndRemoveColumns` and `Table.FirstN` into one report
    (a new `Source::fetch_cube` in `bicraft-data`), the other cube functions refused naming the
    connector. Columns typed from the metadata (`date` a date, integer metrics Int64, currency a
    decimal). Bounded in pages, rows, bytes and time; a `429` or `RESOURCE_EXHAUSTED` answer is
    retried after its `RetryInfo` wait, else after a backoff, within bounds (`bicraft_data::retry`,
    2026-12-15), then a catchable `DataSource.Error` naming the wait. A `Table.SelectRows` comparing
    the `date` column with dates (`=`, `<`, `<=`, `>`, `>=`, `List.Contains`, `and`) narrows the
    report's `dateRanges` (2026-12-15, a new `CubeQuery::filter` and `Pred::holds`), the connector
    applying the filter to the rows exactly; the relative date tests (`Date.IsInPreviousNDays`,
    `Date.IsInCurrentWeek`, `Date.IsInYearToDate`, …) of that column narrow it too (2026-12-15),
    as the days they keep under the evaluation's clock (`clock::test_days`, from the tests' own
    periods). Universal Analytics (`Implementation = "1.0"`) refused with the
    reason. An access token for the `analytics.readonly` scope (`source.credentials {kind:
    googleanalytics, token}` or `BICRAFT_GOOGLE_ANALYTICS_TOKEN`) goes to the two API roots only.
    Privacy levels and Data source settings (one source, `GoogleAnalytics`), `source.navigate {kind:
    googleanalytics, property?, dimensions?, measures?}` and Get data's *Google Analytics* entry.
    **No real Google account was tried**: a fake Admin and Data API with synthetic facts
    (`crates/webdata/tests/google_analytics.rs`, `crates/data/src/m/tests_cube_connect.rs`,
    `google_analytics_from_get_data_to_refresh`, a Get data UI test)
    ([formats/google-analytics.md](formats/google-analytics.md)).
  - **Salesforce Objects and Salesforce Reports (2026-12-15):** `Salesforce.Data([loginUrl,
    options])` and `Salesforce.Reports([loginUrl, options])` run over Salesforce's REST API (a new
    crate, `crates/salesforce`, layer L3, connector `salesforce`) with an OAuth access token: entered
    (`source.credentials {kind: salesforce, url?, token}`, memory only), from BIcraft's own sign-in
    (`source.sign_in {kind: salesforce}`: the browser flow with PKCE, the consumer key of the
    user's connected app, a fixed loopback port when the app's callback URL names one; renewed),
    or `BICRAFT_SALESFORCE_TOKEN`. The login URL is `https://` on `salesforce.com` or
    `cloudforce.com` (production's by default; Learn's rule), the instance found by the userinfo
    endpoint. Objects: the queryable objects by API name, columns typed from each describe, rows
    by one SOQL `SELECT` read page by page by `nextRecordsUrl` (checked to stay under
    `/services/data/`), the columns kept and first rows folded (`LIMIT`), null tests applied
    locally. Reports: listed by name, tabular reports run synchronously for their detail rows
    (Salesforce's 2,000), summary and matrix reports refused. Options `ApiVersion`, `Timeout` and
    `CreateNavigationProperties` (false only); every read bounded in time, pages, bytes and rows.
    `source.navigate {kind: salesforce, url?, reports?, api_version?}`, privacy levels and Data
    source settings keyed by the login URL, Get data's two entries, a fuzz target
    (`salesforce_answers`). Sources and BIcraft's own choices in
    [formats/salesforce.md](formats/salesforce.md). **No real org was tried**: the fake server of
    `crates/salesforce/src/fake.rs` only.
  - **Amazon Redshift (2026-12-12):** the PostgreSQL connector runs `AmazonRedshift.Database(server,
    database [, options])` (Learn's Amazon Redshift connector page: `Implementation` and `BatchSize`
    accepted, `ProviderName` refused), navigated by schema then table on `Name` as Learn's sample,
    listed from `SVV_TABLES`; port 5439 by default; a Redshift server (by function or by its
    `*.redshift.amazonaws.com` / `*.redshift-serverless.amazonaws.com` name) refused before any
    connection when TLS is turned off; folded queries and DirectQuery's grouped query in Redshift's
    SQL (dates cast from text instead of `make_date`, text through the `COLLATE` function instead
    of `COLLATE "C"`, a backslash as `CHR(92)` instead of `E'…'`), every value read in text format,
    no `bytea_output` at startup, no foreign keys read; Get data's *Amazon Redshift* entry. **No
    real Redshift was available**: fake PostgreSQL server only
    (`amazon_redshift_runs_over_tls_in_its_dialect`, a Get data UI test)
    ([formats/data-sources.md](formats/data-sources.md), *Amazon Redshift*).
  - **Azure HorizonDB and SingleStore (2026-12-15):** the PostgreSQL connector runs
    `AzureHorizonDB.Database(server, database [, [CommandTimeout]])` (Learn's Azure HorizonDB
    Database connector; HorizonDB is PostgreSQL-compatible and requires TLS 1.2+ per Microsoft's
    HorizonDB documentation): PostgreSQL's navigation, any other option refused, a HorizonDB
    server (by function or `*.horizondb.azure.com` name) refused before any connection when TLS
    is off. The MySQL connector runs `SingleStoreODBC.Contents(server, database [, options])`
    (Learn's SingleStore connector; SingleStore documents MySQL wire compatibility): the
    database's tables and views by `Name` and `Kind`, MySQL's folding, a DSN or connection string
    and any option refused. Both under the client's family and credential kind (`postgresql`,
    `mysql`), `source.navigate` kinds `azure_horizondb` and `singlestore`, Get data entries (EN,
    FR). Fake servers only (`azure_horizondb_runs_as_postgresql_over_tls_only`,
    `singlestore_contents_runs_over_the_mysql_client`, two Get data UI tests)
    ([formats/data-sources.md](formats/data-sources.md), *Azure HorizonDB*;
    [formats/mysql.md](formats/mysql.md), *SingleStore*).
  - **Parquet files (2026-12-02):** `Parquet.Document(binary [, options])` now runs over
    `crates/parquet` (`bicraft-parquet`, BIcraft's own reader of the flat subset, read from the
    format specification): the footer's Thrift compact metadata (bounded), data pages v1 and v2,
    dictionary pages, `PLAIN`, dictionary, `RLE`, `DELTA_BINARY_PACKED`,
    `DELTA_LENGTH_BYTE_ARRAY`, `DELTA_BYTE_ARRAY` and `BYTE_STREAM_SPLIT` values, uncompressed,
    Snappy, GZIP, ZSTD, LZ4 and LZ4_RAW pages; required and optional columns typed by the
    mapping of [formats/parquet.md](formats/parquet.md), under the evaluator's caps; Get data's
    Parquet entry and `source.navigate {kind: parquet}`. Tested by unit and round-trip tests over
    files of its own test writer, a fuzz smoke test and the `parquet_read` fuzz target.
  - **DAX (2026-10-14):** calculated tables over the model's data are evaluated by the engine's
    DAX evaluator (the layer rules keep it out of `bicraft-data`): PBIX saves, and now
    `table.import {dax}` / `table.set_data {dax}`. 66 calculated-table probes (`SUMMARIZECOLUMNS`,
    `ADDCOLUMNS`, `FILTER`, `SELECTCOLUMNS`, `GENERATESERIES`, `CALENDARAUTO`, `UNION`,
    `DISTINCT`/`VALUES`, `TOPN`, text and `FORMAT` functions, …) match the engine of Desktop 2.158
    in column names, data types, source columns and rows
    (`crates/engine/tests/calc_tables/`). Fixed on the way: context transition inside `CALCULATE`
    and nested row contexts, currency result types, blank text results, `UNION` source columns,
    mixed table constructors, `CALENDARAUTO` without dates; 31 text, conversion and date-part
    functions added, `FORMAT` among them.
  - **Done 2026-11-30 (no Desktop needed):** every `JoinKind` in `Table.Join` and
    `Table.NestedJoin` (right and full outer, right anti, left and right semi); `Table.Sort` with
    a two-argument row comparer (`List.Sort` had it since G108); `Folder.*` dates in local time
    (the caller's `clock_local_offset_minutes`, UTC without one); `Content Type`/`Kind` for
    `.xlsx`, `.xlsm`, `.xlsb`, `.tsv`, `.parquet`, `.zip` and common image types from their
    public media types ([formats/data-sources.md](formats/data-sources.md), *Library*, *Files*).
    DAX `SEARCH`/`CONTAINSSTRING` wildcards had landed with G30 on 2026-11-25
    (`dax_leftovers_tests`).
- **Done 2026-12-13 (bounded database clients, branch `fix/db-client-bounds`).** No database
  client can be held by a server that never stops: the TCP clients (SAP HANA, Db2 and Informix,
  PostgreSQL and Redshift, MySQL, SQL Server, Spark and Impala on TCP) stop a statement at its
  command timeout however slowly the server sends (`bicraft_data::wire::Timed`, under TLS), and the
  sign-in at the connect plus command timeouts; SAP HANA's table description takes no row; a Db2
  continuation answered by an empty block is refused; Snowflake and Databricks check the
  statement's `max_wait` before each partition or chunk. Each tested against its fake server (a
  drip proxy, endless rows or blocks, slow partitions), seen red without its change
  ([fuzzing.md](fuzzing.md#servers-that-never-stop-database-clients)).
- **Done 2026-12-14 (Desktop's drivers against the fakes, branch
  `feat/desktop-connectors-vs-fakes`).** `cargo xtask fake-serve` runs the PostgreSQL, SQL
  Server and HiveServer2 fakes on a loopback port with a synthetic catalogue, and Power BI
  Desktop 2.160.1233.0's own PostgreSQL, SQL Server, Spark (TCP and HTTP) and Impala drivers
  signed in, listed, previewed and loaded through them
  ([desktop-connectors.md](formats/desktop-connectors.md)). What those drivers send, read from
  the fakes' logs, now has an answer in the fakes: a numeric PostgreSQL `server_version`,
  `Describe` of a portal and a simple-query `DISCARD ALL`; SQL Server's login-only encryption
  (`PRELOGIN` `ENCRYPT_OFF`); a SASL response frame with the status `OK`, `GetInfo` and
  `GetColumns` in HiveServer2. BIcraft's Spark and Impala connectors take the options record
  Desktop writes (`ConnectionTimeout=null`, `CommandTimeout=null`), Impala's databases are
  `Schema`s and the flat lists name `dbo`'s (SQL Server) and `default`'s (Spark) tables without
  their schema, as Desktop does. Amazon Redshift's driver insists on TLS with a certificate
  Windows trusts, so it did not get through.
- **Tried 2026-12-15 (branch `feat/desktop-redshift`).** `cargo xtask fake-serve` takes
  `--cert PEM --key PEM` for the PostgreSQL fakes (postgres, redshift, vertica), so the Redshift
  fake serves a certificate made for one run. The run's throwaway CA was to be trusted in the
  current user's root store for that run (maintainer's approval of 2026-12-14); Windows' confirmation
  prompt was not answered (twice), so nothing was imported, Desktop was not started, and the
  keys were deleted. Left: the same run with someone at the machine to accept the prompt; then
  Desktop's Redshift M, types and driver traffic. Snowflake was not tried: BIcraft has no
  Snowflake server `fake-serve` can run with TLS.
- **Done 2026-12-14 (second round, branch `feat/desktop-connectors-vs-fakes-2`).**
  `cargo xtask fake-serve` also runs the Db2 and Informix (DRDA), MySQL, Vertica (PostgreSQL
  fake) and Starburst (Trino fake) fakes; the Db2 fake speaks DRDA without TLS when asked,
  answers `RDBRLLBCK` (a rollback, sent by Desktop's Db2 client after its sign-in) and logs the
  commands it does not support. Desktop 2.160.1233.0's IBM Db2 and Informix connectors run
  Microsoft's DRDA client, which signed in to the fake (unencrypted, after Desktop's prompt) but
  asks for SQL application manager level 8 or later and reads no level-7 description, so no
  Navigator came up; MySQL's (.NET) and Vertica's (ODBC) drivers are not installed with Desktop;
  Starburst's driver never reached the fake. Spark's hierarchical navigation was recorded and
  BIcraft's Spark connector and Navigator now follow it (G58)
  ([desktop-connectors.md](formats/desktop-connectors.md)).
- **Done 2026-12-15 (ODBC drivers BIcraft stands in for, branch `feat/g21-odbc-drivers`).**
  `Odbc.DataSource` and `Odbc.Query` whose connection string names Microsoft's ODBC driver for SQL
  Server, psqlODBC or MySQL Connector/ODBC run through BIcraft's own connector as `Sql.Database`
  (`Sql.Databases` without a database), `PostgreSQL.Database` or `MySQL.Database`: the same
  navigation table, folding, credentials and privacy level (kind `sqlserver`, `postgresql`,
  `mysql`, keyed by the server), `Odbc.Query` as `Value.NativeQuery`. The connection string is
  read per `SQLDriverConnect` (braces, the first of a repeated keyword, capped;
  `crates/data/src/m/odbc_drivers.rs`); credentials in it, Windows sign-in,
  `TrustServerCertificate=yes`, unencrypted SSL modes and unknown keywords are refused by keyword,
  never with a value; a DSN or another driver stays an external source whose error names it.
  `source.navigate {kind: odbc, connection_string, query?}` lists the tables, `source.settings`
  lists the server under the mapped kind. Fake servers only ([formats/odbc.md](formats/odbc.md)).
  ODBC is not counted among the connectors that run (Desktop's runs any driver; BIcraft four
  families).
- **Done 2026-12-15 (more ODBC drivers, branch `feat/g21-odbc-drivers-2`).** MariaDB
  Connector/ODBC, Snowflake's driver (`Snowflake ODBC`, `SnowflakeDSIIDriver`), ClickHouse's
  Unicode driver, the Databricks driver and the Simba Spark driver (Databricks for a workspace
  host, `ApacheSpark.Tables` otherwise) and IBM's `IBM DB2 ODBC DRIVER` run through BIcraft's
  MariaDB, Snowflake, ClickHouse, Databricks, Spark and Db2 connectors: each vendor's host, port,
  database, schema, warehouse, role, HTTP path and encryption keywords mapped onto the function's
  arguments, options or navigation steps (Snowflake's and Databricks' database and schema, the
  ClickHouse database), a missing required keyword named, tokens, key files and OAuth secrets
  refused as credentials, never echoed. `Odbc.Query` runs as `Value.NativeQuery` on the node the
  string names (Db2: the `Query` option). Fake servers only ([formats/odbc.md](formats/odbc.md)).
- **Done 2026-12-15 (ODBC part 3, branch `feat/g21-odbc-drivers-3`).** Cloudera's and Simba's
  Impala and Hive drivers, `IBM INFORMIX ODBC DRIVER`, Exasol's driver (`Exasol Driver`,
  `Exasol`), Vertica's (`Vertica`) and SAP HANA's `HDBODBC`/`HDBODBC32` run through BIcraft's
  Impala, Hive LLAP, Informix, Exasol, Vertica and SAP HANA connectors, each vendor's keywords
  mapped onto the function's arguments (Hive's `Schema` the database, its transport
  `HiveProtocol.Standard` or `.HTTP` with the path; Informix's numbered `Service` the port),
  required keywords named, session-default schemas (`Schema`, `EXASCHEMA`, `currentSchema`), a
  HANA tenant name, other sign-ins and unencrypted modes refused with the reason, the vendors'
  passwords, tokens and keys refused as credentials, never echoed. `Odbc.Query` as
  `Value.NativeQuery` at the root (Impala, Hive, Exasol), the `Query` option (Informix, SAP HANA),
  refused for Vertica (Learn documents no native query). Get data's ODBC listing now walks the
  nodes navigated by `Name` and `Kind` (Snowflake, Databricks, ClickHouse, MariaDB, Impala, Hive,
  Exasol, Vertica), one step per level, and refuses a statement the driver's connector does not
  run. Fake servers only ([formats/odbc.md](formats/odbc.md)).
- **Done 2026-12-15 (OLE DB providers BIcraft stands in for, branch `feat/g21-oledb`).**
  `OleDb.DataSource` and `OleDb.Query` run when the connection string (text or a record) names a
  provider BIcraft stands in for: `MSOLEDBSQL`, `MSOLEDBSQL19`, `SQLOLEDB`, `SQLNCLI*` as
  `Sql.Database` (`Sql.Databases` without `Initial Catalog`; `HierarchicalNavigation` true by
  default, as Learn documents for `OleDb.DataSource`), the ACE and Jet providers with an `.accdb`
  or `.mdb` file as `Access.Database(File.Contents(path))`, `MSOLAP` over HTTP(S) as
  `AnalysisServices.Database(s)`, and `MSDASQL` (the default without a provider) through the ODBC
  mapping. The string is read per OLE DB's grammar (double or single quotes with the quote doubled
  inside, `==` in a keyword, the **last** of a repeated keyword, capped;
  `crates/data/src/m/oledb_providers.rs`); each provider's documented keywords are mapped or
  accepted, the rest refused by name; `User ID`, `Password`, `Access Token` and the Jet database
  passwords refused as credentials, never echoed; another provider stays an external source named
  by its provider. `OleDb.Query` as `Value.NativeQuery` (SQL Server), the `Query` option (Analysis
  Services), `Odbc.Query` (`MSDASQL`), refused for Access. `source.navigate {kind: oledb,
  connection_string, query?}` lists a SQL Server database by schema then table (and `MSDASQL` as
  ODBC does), `source.settings` lists the server under the mapped kind. Fake SQL Server and the
  Access fixtures only ([formats/oledb.md](formats/oledb.md)). OLE DB is not counted among the
  connectors that run (Desktop's runs any provider; BIcraft four families).
- **Left.**
  - **OneLake Files (2026-12-16):** Get data's entry came the same day (G58). Left: a path that
    names a file (only folders are listed), shortcuts' special cases, a real OneLake, the table's
    shape compared with Desktop. - **ODBC (2026-12-15):** the Navigator's shape and M against
    Desktop's ODBC connector
    with a real driver (none installed; Learn names the levels, catalog, schema and table, but no
    key columns or M), ODBC credentials kept with the connection string as Desktop may key them
    (Learn does not say). Part 2 left: `Odbc.Query` over ClickHouse (its connector runs no native
    statement), the Spark driver's HTTP transport to a server other than Databricks, Spark's
    `Schema`/`Catalog` (default database), ClickHouse's `Url` keyword, Db2's client-copy driver
    names (`IBM DB2 ODBC DRIVER - DB2COPY1`, not found in IBM's pages) and `CurrentSchema`. Part 3
    left: session-default schemas (Impala's `Schema`, Exasol's `EXASCHEMA`, HANA's
    `currentSchema`), a HANA tenant by `databaseName`, several HANA hosts, Impala's HTTP transport,
    Exasol's `FINGERPRINT` keyword and `AUTHMETHOD` tokens, Informix's locales and service names,
    the Linux and `64-bit` names of the Informix and Exasol drivers and Simba's older Hive driver
    name (not in the vendors' pages read), Linux library paths as `Driver` (HANA), SQL Server's
    listing without a database (`Sql.Databases`).
  - **OLE DB (2026-12-15):** a credential typed in Get data's OLE DB entry (2026-12-16, G58; it
    signs in as the mapped connector, with no `source.credentials {kind: oledb}`), `source.navigate
    {kind: oledb}` for Analysis Services (no Navigator for it yet) and
    Access (kind `access` lists the file), the Navigator's shape and M against Desktop's OLE DB
    connector (Learn documents hierarchical navigation by default but no key columns or steps),
    other providers (Oracle's, IBM's, `.udl` files), `Use Encryption for Data=Strict`, the
    `Jet OLEDB:` properties but `Engine Type`, MSOLAP's `Cube`, `Roles`, `CustomData`,
    `EffectiveUserName` and non-HTTP data sources, ODBC values in braces holding a `;` through
    `MSDASQL` (OLE DB's grammar splits them), OLE DB credentials kept with the connection string as
    Desktop may key them (Learn does not say).
  - **M:**
    - compare with Desktop: the row order of right and full outer joins, the columns of
      `Table.Join`'s anti and semi kinds, the new `Kind`/`Content Type` names, and file dates
      across a daylight-saving change (one offset, the evaluation's, serves every file;
      Desktop uses the offset at each file's time)
    - a two-argument comparer among several sort criteria or in `Table.Max`/`Min` stays
      unsupported
    - error messages are English (`Number.FromText` with currency symbols such as `$2.675` and
      the per-culture conversions were added in M10.1/M10.3, [locales.md](formats/locales.md))
  - **DAX:** compare the wildcards with the engine (a lone `~`); whatever else the evaluator
    does not support is refused with the reason (`FORMAT` follows the model culture since M10.1).
  - **Connectors:** a first run against a real Databricks workspace (the user's, with their
    token); Arrow results; OAuth U2M; other connectors (Oracle, BigQuery, …); Azure Storage: a
    real account, service principals, Table Storage's columns compared with Desktop;
    Azure Cosmos DB: a real account, the column names and Navigator M against Desktop's;
    Azure Resource Graph: a real tenant, the column types and Navigator M against Desktop's;
    Azure Cost Management: Usage details (and amortized), Price sheets, RI charges, the
    `Billing Profile Id` scope, the billing data windows, the Get data entry, a real account,
    the keys and columns against Desktop's;
    Active Directory: a real directory, Windows sign-in (Kerberos or NTLM), the Global Catalog,
    the shape against Desktop's;
    Amazon S3: a real bucket, the folder shape and Navigator M against Power BI's, `roleArn` and
    Microsoft Entra ID, S3-compatible hosts;
    Amazon Athena: real Athena, the navigation shape and Navigator M against Power BI's,
    `role` and Microsoft Entra ID, the driver's other authentication types;
    Delta Sharing: a real sharing server, OIDC sign-in, change data feed,
    deletion vectors and Delta-format answers, predicate hints, the Navigator against Desktop's;
    OpenSearch: a real cluster and Amazon OpenSearch Service domain, PPL,
    Serverless, the AWS credential chain, comparison folding;
    comparing the Databricks type mapping with Desktop's connector; proxies. Snowflake: key-pair
    (JWT) and OAuth sign-in, proxies, private link hosts (accepted, never tried), multi-partition
    and gzip answers and the time, timestamp, binary and semi-structured types from a real account
    (only the fake), the type mapping against Desktop's Snowflake connector, `Value.NativeQuery` on a real account,
    sort folding, the Kubernetes chart's Secret for the token. PostgreSQL:
    SASLprep, channel binding, Kerberos, GSSAPI and certificate sign-in, `Value.NativeQuery` with
    bound parameters against a real server (bound since 2026-12-11, tried on the fake only), the
    type mapping and error texts against Desktop's PostgreSQL connector. MySQL: the RSA key exchange
    on unencrypted connections, `OldGuids`, `HierarchicalNavigation`, stored functions in the
    navigation, text folding, `Value.NativeQuery` parameters bound through a prepared statement
    against a real server (bound since 2026-12-12, binary rows read, tried on the fake only), the navigation shape, type mapping
    and error texts against Desktop's MySQL connector. Db2: a first run against a real server
    (the SQLCA and descriptor layouts follow the specification only), connections without TLS
    and the encrypted user id and password mechanisms, Kerberos, a connection pool, large
    objects, `XML` and `DECFLOAT` (refused with a `CAST` advice), EBCDIC text beyond printable
    ASCII, `HierarchicalNavigation`, text folding, the navigation shape, type mapping and error
    texts against Desktop's Db2 connector (2026-12-14: Desktop's client, Microsoft's DRDA client,
    needs a server at SQL application manager level 8 or later; the fake's level-8 to 11
    description and communications area layouts are not written, the public DRDA volumes at
    hand being the 1998 editions, so the comparison stopped at its first catalogue statement).
    SAP HANA (2026-12-13): a first run against a real server or HANA Cloud instance (the
    message, part and value layouts follow the reference only; SAP's PDF could not be fetched
    while writing or on 2026-12-13, so the note lists what to check against it), the server's
    proof for `SCRAMSHA256` (SAP's own client checks none), Kerberos, SAML, JWT and X.509 sign-in, large objects, spatial values and `FIXED8`/
    `FIXED12`/`FIXED16`, multi-node distribution (`Distribution`), Desktop's package and
    calculation view navigation (only tables and views by schema are listed), parameterized
    native queries, text folding, the navigation shape, type mapping and error texts against
    Desktop's SAP HANA connector.
    Dataverse (2026-12-14): a first run against a real environment (whether it answers the
    `sys.objects` listing, takes a token for the environment's URL, and how its choice, lookup
    and owner columns type), the environment list without a server (needs the Power Platform
    service), the port 5558 fallback, the Navigator's M against Desktop's.
    Common Data Service (legacy) and Business Central (2026-12-15): a first run against a real
    environment and tenant (the fakes follow Learn's Web API and API v2.0 references: whether
    `EntityDefinitions` takes a filter on `EntitySetName`, whether Business Central's service
    document and `$metadata` list its entity sets as such), the navigation tables' column names
    and the M against Desktop's (Learn gives neither), Business Central's environment list
    (needs its administration service), multi-select choice labels, relationship columns,
    the other `Dynamics365BusinessCentral.*` functions.
    Dynamics NAV (2026-12-15): a first run against a real server instance (whether its service
    document lists `Company` and the published web services as entity sets, as the fake does),
    the navigation table's columns and the M against Desktop's, the company list without a
    company (Learn does not describe it), Windows sign-in; the same for
    Business Central (on-premises) (2026-12-15), whose connector runs the same code.
    Azure Cosmos DB v2 (2026-12-15): a real account, Desktop's navigation keys, inferred types
    and M, Microsoft Entra sign-in, the passdown of filters, sorts and aggregates (DirectQuery).
    Azure DevOps (`VSTS.*`) and Dynamics 365 Customer Insights, once their arguments and APIs are
    documented publicly.
    Azure Cost Management (`AzureCostManagement.Tables`), checked 2026-12-15 and not built: Learn
    does not tie its tables to documented APIs. Learn's Power Query page (updated 2026-12-02)
    and Power BI page (2026-09-18) give the function, the data source kind `AzureCostManagement`,
    the scopes `Billing Profile Id`, `Enrollment Number` and `Manually Input Scope` (a billing
    account or billing profile path), `numberOfMonths` and the options `startDate` and `endDate`,
    and the fourteen Navigator tables with the agreements (EA, direct MCA) and scopes each serves.
    They name no REST operation, API version or column for any table. The only navigation key
    shown is `riusagedetails`, in a workaround whose options record uses other names
    (`startBillingDataWindow`, `endBillingDataWindow`) than the parameter table. The only API
    named is "the current UCDD API", for the Usage details tags. The FinOps toolkit's *Choosing a
    Power BI data source* (2025-05-08) says the connector "uses an old API version" without
    naming it, and is no longer maintained. The Consumption and Cost Management REST APIs have
    operations whose names match most tables (usage details, price sheet, budgets, balances,
    charges, lots, events, reservation details, summaries, recommendations and transactions).
    But reading those as the connector's sources, and their properties as its columns, would be
    a guess. Learn's own hints disagree with it: the template app's Budgets error names a
    `budgetAmount` column, while the Budgets API returns `amount`. So a report written in Desktop
    would not be served faithfully. Left: the table-to-API mapping, the API versions, navigation
    keys and columns, from a public source or a black-box observation of Desktop on a real EA or
    MCA billing account (none available).
    SQL Server Analysis Services (2026-12-15): a first run against a real server behind
    `msmdpump.dll`; of the cube functions (2026-12-17), two levels of one hierarchy in a view,
    member keys and properties, parameters and the other functions, and the cube navigation,
    the Navigator's fields and columns compared with Desktop's (their M not observed); AtScale
    (2026-12-17): a real server, its credential form, captions and display folders; Azure Analysis
    Services and Power BI's XMLA endpoint (no documented HTTPS endpoint for XMLA), Windows
    sign-in, the TCP transport; `Culture`, `SubQueries` 0 and 1; reading the answer as it arrives
    (held whole today); the column names, types (measure columns without `TypedMeasureColumns`)
    and errors against Desktop's.
    Fabric (2026-12-15): `AzureDataExplorer.KqlDatabase`'s discovery mode, `OutputMetadataRefresh =
    true`, folded
    joins, Get data's Warehouse, Lakehouse and KQL Database entries and `source.navigate`, a first
    run against a real tenant, the Navigator's M and columns against Desktop's.
    Salesforce (2026-12-15): a first run against a real org (developer.salesforce.com refused
    automated reading while the client was written, so the REST, Analytics and OAuth details
    follow its documentation as known), the Navigator's M and column types against Desktop's,
    relationship columns (`CreateNavigationProperties=true`, "Include relationship columns"),
    summary and matrix reports, deleted records (`queryAll`), the Bulk API for large objects.
    Spark and Impala (2026-12-13): a first run against a real Spark
    Thrift server, Impala daemon or HiveServer2 (only the fake was available); Hive LLAP's
    Navigator shape against Desktop (its transport constants settled 2026-12-14; Learn announces
    the connector's deprecation from April 2026); a real Hive LLAP server or HDInsight cluster; `AzureSpark.Tables`; Kerberos
    (Windows sign-in); SASL quality of protection; compressed `binaryColumns` row sets; the
    navigation shape, type mapping and error texts against Desktop's connectors.
    Informix (2026-12-13): a first run against a real Informix server's DRDA listener (whether
    double-quoted names need `DELIMIDENT` there, how `DATETIME`, `INTERVAL`, `MONEY`, `LVARCHAR`
    and `BOOLEAN` are described over DRDA), owners of ANSI-compliant databases, names that are
    Informix keywords, `HierarchicalNavigation`, and the navigation shape, type mapping and
    error texts against Desktop's Informix connector.
    MariaDB (2026-12-13): a first run against a real MariaDB server (10.x with the `5.5.5-`
    version, 11.x without), MariaDB's `client_ed25519` and `parsec` sign-in, messages that name
    MariaDB instead of MySQL, a SQL statement from Get data (Learn lists none; `Value.NativeQuery`
    runs when a database is named), relationship columns (`CreateNavigationProperties`), and the
    Navigator's M, type mapping and error texts against Desktop's MariaDB connector (it needs
    MariaDB's ODBC driver, not installed).
    Vertica (2026-12-13): a first run against a real Vertica server (the startup parameters, the
    row description, the SHA-512 answer and the `v_catalog` query are from vertica-python and
    Vertica's SQL reference as known, unchecked), whether a database's locale compares texts
    byte for byte (assumed), sort folding (where Vertica puts nulls), foreign keys, complex types,
    intervals and `TIMETZ` (read as text), Kerberos and OAuth sign-in, load balancing and backup
    hosts, and the Navigator's M against Desktop's Vertica connector (it needs Vertica's ODBC
    driver, not installed).
    ClickHouse (2026-12-13): a first run against a real ClickHouse server or ClickHouse Cloud (the
    URL parameters, settings, error codes and `system` queries are from ClickHouse's documentation,
    unchecked), the Currency rounding's SQL against a real server (the fake applies ClickHouse's
    documented rules: a `Float64` literal, no `Decimal` with a float, case-sensitive function
    names written as documented), `DateTime` time zones, `Int128` and wider as
    numbers, arrays, maps and tuples as M values, a CA file added to the bundled roots, and the
    Navigator's M, type mapping and error texts against Desktop's ClickHouse connector.
    Google BigQuery (2026-12-14): a first run against real BigQuery (the requests, paging, error
    reasons and value encodings are from Google's REST reference, unchecked), service-account
    sign-in (a JWT signed with the JSON key), browser sign-in and token refresh, the Storage Read
    API, retries on `rateLimitExceeded` and 5xx answers, `Value.NativeQuery`,
    materialized views hidden as Desktop does, records and repeated fields as M values, and the
    Navigator's M, types and nested JSON text against Desktop's connector;
    `GoogleBigQueryAad.Database` (2026-12-16): a first exchange at Google's real STS with a real
    workforce pool (the form-encoded request and the JWT subject token type for an Entra access
    token are from Google's documentation, unchecked), Get data's entry for it, and its
    Navigator's M against Desktop's.
    Azure Data Explorer (2026-12-14): a first run against a real cluster (the frames, request
    properties, error codes and management commands are from Learn, unchecked, and the token's
    acceptance by a cluster untried), `AzureDataExplorer.KqlDatabase` (Fabric),
    `Value.NativeQuery`, `CaseInsensitive=true`, functions, materialized views and external tables
    in the Navigator, `timespan` as an M duration and `dynamic` as M lists and records, joins, row
    expressions and text order in folds, and the Navigator's M against Desktop's connector.
    Exasol (2026-12-13): a first run against a real Exasol server (the sign-in, the result-set
    layout, column by column as the documentation's prose says, and numbers sent as JSON numbers
    or strings are from Exasol's protocol documentation, unchecked); compression, the
    `subscribe`/`getHosts` commands and load balancing, `INTERVAL`, `GEOMETRY` and `HASHTYPE`
    values (read as text), access and refresh tokens and certificate sign-in, ODBC data source
    names (`DSN=`), and the Navigator's M against Desktop's Exasol connector (it needs Exasol's
    ODBC driver, not installed).
    IBM Netezza (2026-12-15): a first run against a real Netezza server (the protocol is read
    from IBM's nzpy and nzgo drivers, unchecked; nzpy's PBKDF2 sign-in of 2026-12-07 not
    followed), stored functions in the Navigator, sorts, groupings and joins
    folded, `INTERVAL` and `TIME WITH TIME ZONE` as typed values (read as text), Kerberos,
    external-table transfers, `Value.NativeQuery`, and the Navigator's M against Desktop's
    Netezza connector (it needs IBM's ODBC driver, not installed).
    Oracle Database (2026-12-15): a first run against a real Oracle server (every byte layout is
    read from python-oracledb's thin mode and checked only against BIcraft's own fake server);
    `tnsnames.ora` aliases, connect descriptors and Easy Connect parameters, wallets, Kerberos and
    Windows sign-in, Oracle's native network encryption and checksums; CLOB, NCLOB, BLOB, BFILE,
    intervals, ROWID, objects and XMLTYPE, JSON and VECTOR values; time zones given by region
    name; DirectQuery's grouped query and folded joins;
    the Navigator's M, the types and the error texts against Desktop's Oracle connector (it needs
    Oracle's client, not installed).
    Starburst (2026-12-14): a first run against a real Starburst or Trino server (the value shapes
    in `data` are BIcraft's reading of Trino's type pages, unchecked; `Role`'s `X-Trino-Set-Role`
    round trip and the bearer token (2026-12-15) too), the system proxy, Kerberos, OAuth, a
    Data source settings sign-in button for *Starburst secured by Entra ID*
    (`StarburstAad.Contents` runs since 2026-12-15; Entra single sign-on for DirectQuery), named
    time zones in `timestamp with time zone`, the spooling protocol, session properties
    (`X-Trino-Set-*`), and the Navigator's kinds, M, type mapping and error texts against
    Desktop's Starburst connector (it needs Starburst's ODBC driver, not installed).
    Azure (2026-12-12): a first run against a real Azure SQL database, Synapse pool, managed
    instance and Azure PostgreSQL and MySQL server (none was available; the TDS gateway redirect
    is parsed but never exercised), Entra sign-in with a service principal or managed identity
    and getting the Entra token for PostgreSQL and MySQL (the user pastes one), whether Desktop's
    Get data offers Azure Database for MySQL and SQL Managed Instance entries, and the Navigator
    queries of these entries against Desktop's.
    Amazon Redshift (2026-12-12): a first run against a real cluster or serverless workgroup (the
    `SVV_TABLES` listing, the dialect choices, text-format results and the type mapping, Redshift's
    `SUPER`, `GEOMETRY`, `VARBYTE` and `TIMETZ` types included, are unchecked), IAM and Microsoft
    Entra sign-in (`ProviderName`), a SQL statement from Get data (`Value.NativeQuery` runs), the
    system tables Learn says Desktop's Navigator shows, foreign keys, and the Navigator query
    against Desktop's.
    HDFS (2026-12-14): a first run against a real name node, Kerberos (SPNEGO) and delegation
    tokens, `LISTSTATUS_BATCH` paging of very large folders, the Get data entry's name and
    Navigator against Desktop's (Learn's HDFS connector page was not found on 2026-12-14).
    Google Sheets (2026-12-15): a first run against a real Google account, a browser sign-in
    (Google's OAuth consent; a token is pasted today, one per session, where Desktop keeps one per
    URL), spreadsheets over the Drive API's 10 MB export limit, the navigation table's shape, the
    Get data entry and the Navigator's M against Desktop's (Desktop's Google Sheets connector was
    not opened).
    Azure HorizonDB and SingleStore (2026-12-15): a first run against a real HorizonDB cluster
    and SingleStore server, their Navigators (Learn describes neither; BIcraft writes
    PostgreSQL's and MariaDB's shapes) and types against Desktop's, HorizonDB's service principal
    sign-in and getting an Entra token, SingleStore's Windows (Kerberos) sign-in, its native query
    from Get data and `SingleStoreODBC.Query` (signature undocumented).
    Data Virtuality LDW (2026-12-15, not started): `DataVirtuality.Database` stays refused; Learn
    and CData Virtuality's pages name a proprietary ODBC driver (ports 35432, 35433 for SSL) and
    no PostgreSQL protocol, catalog or dialect.
    Google Analytics (2026-12-15): a first run against a real Google account, Google's browser
    sign-in (a token is pasted today), the other cube functions (`Cube.Dimensions`,
    `Cube.Measures`, `Cube.ApplyParameter`, …), the Navigator and its M against Desktop's.
    Smartsheet (2026-12-17): a real account, `SmartsheetGlobal.Query`, Desktop's Navigator and
    column types compared, multi-contact and multi-picklist lists.
    Data Virtuality LDW (2026-12-17): a first run against a real server (the startup parameters,
    the `information_schema.tables` listing and the simple-query results are from its public
    documentation, unchecked), its text collation (text comparisons and sorts run locally until
    known), the options record's fields, the Navigator's M against Desktop's, DirectQuery's
    grouped query.
    Azure Synapse Analytics workspace (2026-12-17): a real tenant, Desktop's Navigator compared,
    national clouds, Spark pools as such.
    Denodo (2026-12-14, not started; checked again 2026-12-15): `Denodo.Contents` stays refused. Learn's Denodo connector
    page documents `Denodo.Contents(DSN, debug, options)` (a DSN name or a connection string
    `SERVER=…;PORT=…;DATABASE=…[;SSLmode=…]` without `Driver`, `debug` a nullable logical, the
    options `ConnectionTimeout`, `QueryTimeout`, `UserAgent`, `Compression` and
    `CreateNavigationProperties`, Basic, Kerberos and Entra sign-in); Denodo's ODBC interface
    follows PostgreSQL's protocol. What its catalogue answers over that protocol (`pg_catalog`, or
    `GET_VIEWS()`), which sign-in methods and query modes it takes, its default ODBC port and how
    much of VQL matches PostgreSQL's SQL could not be read from Denodo's public pages on
    2026-12-14 (on 2026-12-15 Denodo 9.1's ODBC page said only that its driver "is based on the
    ODBC PostgreSQL driver version 09.05"), so a client over `crates/postgres` would guess its navigation and folding; it
    waits for those facts (or a Denodo server to try).
    Bounded database clients (2026-12-13): PostgreSQL, MySQL and SQL Server messages read and
    discarded (notices, a later result set's rows, rows after an error) and Db2's warning-only
    rows are bounded by the statement deadline alone, with no count or byte budget; Hive's HTTP
    transport has a timeout per request but no total deadline across a statement's requests.
    Parquet: nested and repeated columns, LZO and Brotli pages, `FLOAT16` and `INTERVAL`
    values, encrypted files and columns stored in other files are refused; the file is read
    whole (no column pruning, row-group streaming or combine of a folder's `.parquet` files);
    the type mapping, the options and the error texts not compared with Desktop.
- **Where.** `crates/data`, `crates/parquet`, `crates/databricks`, `crates/snowflake`, `crates/postgres`, `crates/mysql`, `crates/db2`, `crates/hive`, `crates/clickhouse`, `crates/bigquery`, `crates/kusto`, `crates/cosmosdb`, `crates/resourcegraph`, `crates/oracle`, `crates/amazons3`, `crates/athena`, `crates/sigv4`, `crates/engine/src/refresh.rs`,
  `crates/engine/src/preview_eval*.rs`, `crates/engine/src/pbix_struct.rs`.
- **Connectors against Desktop 2.160 (2026-12-02).** Desktop 2.160.1151.0's Get data lists about
  211 connectors (counted on captures, ±3; [parity-checklist.md](parity-checklist.md) "Desktop UI
  inventory"). BIcraft runs 23: Excel workbook, Text/CSV, XML, JSON, Parquet, folder, SharePoint
  folder, SQL Server, PostgreSQL, MySQL, IBM Db2 (2026-12-11, fake server only), SAP HANA and IBM
  Informix (2026-12-13, fake servers only), Snowflake,
  Databricks, web, OData feed, SharePoint list, blank query, and since 2026-12-12 Azure SQL
  database, Azure Synapse Analytics SQL and Azure Database for PostgreSQL (fake servers only; the
  gallery's Azure SQL Managed Instance and Azure Database for MySQL entries are not counted, as
  they were not seen in Desktop's list), and Amazon Redshift (fake server only), and since 2026-12-13
  MariaDB (fake server only), and Vertica (fake server only), and ClickHouse (fake server only), and since 2026-12-14 Google
  BigQuery (fake server only), and since 2026-12-14 Starburst (fake server only), and since
  2026-12-14 Azure Data Explorer (fake server only), and since 2026-12-14 Dataverse (fake TDS
  server only), and since 2026-12-15 Common Data Service (legacy) and Dynamics 365 Business
  Central (fake OData services only), and since 2026-12-15 Azure Cosmos DB (fake server
  only), and since 2026-12-15 Azure Resource Graph (fake server only), and since 2026-12-15 Oracle Database (fake server only), and since 2026-12-15 Amazon S3 (fake
  server only), and since 2026-12-16 Amazon Athena (fake server only), and since 2026-12-16 Delta Sharing (fake server only), and since 2026-12-16 OpenSearch Project and Amazon OpenSearch Service (fake
  cluster only). Order for the rest, by what users
  connect to and what needs no closed service: first the other databases on the user's own
  servers (Oracle beyond its first part, Teradata, Sybase,
  Access) and the open forms (ODBC, PDF); then the third-party online services, each its own REST API; Fabric (8 entries),
  the rest of Azure and Microsoft's online services last, or out of scope where only a Microsoft
  sign-in reaches them.
- **Effort.** S for what is left.
- **Depends on.** G1.

### G22. Patent and OSP coverage

- **What.** ~~The `[MS-XLDM]` Open Specification Promise and the MIT-licensed XPress9 source,
  which has no patent grant, have not been reviewed for coverage.~~ **Researched** 2026-10-14 by
  the maintainers (private notes, not legal advice).
  - `[MS-XLDM]` and ECMA-376 (OPC) are on the OSP list, but the OSP covers only the parts that
    conform to the spec.
  - XPress9 is in no open spec and its MIT license grants no patents. No Microsoft patent on it
    was found; a candidate list is marked unverified.
- **Still open.**
  - Read the Patent and Program Map entries.
  - Have counsel review the XPress9 patent candidates and the MIT implied-license question.
  - Work through the maintainers' checklist.
- **Why it matters.** This is a project risk for redistribution, not an engineering task.
- **Where.** Legal review.
- **Effort.** Not an engineering estimate.
- **Depends on.** Nothing.

### G119. BIcraft visuals' format options against the standard visuals (2026-11-25)

- **Audit.** [formats/bicraft-visuals-format-gaps.md](formats/bicraft-visuals-format-gaps.md)
  compares the Format pane of each of BIcraft's 14 visuals with the closest standard visual:
  on `main` none offered a font family, bold / italic / underline, display units or decimal
  places; only the org chart had a text colour; axis labels and titles had no option outside the
  Spec visual's JSON.
- **Done (Spec 1.5.0.0).** The shared runtime's text cards (`runtime/textsettings.ts`,
  `crate::visual_runtime::TEXT_PROPS`): Data labels, X axis (labels and title), Y axis (labels,
  title, display units, decimals) and Legend, each with the font row (family, size, bold, italic,
  underline), a colour and a show switch, with Power BI's property names; the Spec visual takes
  them over its spec's new `text` key ([formats/spec-visual.md](formats/spec-visual.md) "Text").
  Every bound measure is drawn as its own series when the spec draws one plain series
  ("Series"), else the visual says how many measures it leaves out. Numbers follow the report's
  language ("Numbers in the report's language"). Every other visual's version was raised for the
  runtime it bundles; their own cards are unchanged.
- **Done (2026-12-02).** The 13 other visuals take the text cards of the text they draw, in
  both drawers (TypeScript and `bicraft_render`), with new golden cases per visual
  ([formats/bicraft-visuals-format-gaps.md](formats/bicraft-visuals-format-gaps.md) "Added on
  2026-12-02"); legend position on Line / Area+, Scatter+, Marimekko and Venn; Y axis start and
  end on Line / Area+, Scatter+ (and X) and Waterfall+. Versions raised for every visual (the
  runtime's text cards and `paint.ts` changed): histogram, bullet, box plot 1.3.4.0, dumbbell
  1.3.7.0, org chart, Marimekko, Venn 1.3.7.0, calendar 1.3.6.0, Sankey 1.3.9.0, Scatter+
  1.0.5.0, Line / Area+ 1.0.6.0, Waterfall+ 1.0.5.0, Gauge / KPI+ 1.0.6.0, Spec 1.5.2.0.
- **Left.** Opening the new cards of the bullet, dumbbell, Marimekko, calendar and Scatter+ in
  Power BI Desktop; legend position on the
  calendar and the dumbbell; axis titles beyond Scatter+; gridline options; the bullet's scale as
  constants; box plot value labels; legend titles; the Spec visual's legend position and axis
  range in the pane (JSON only); the text family is not measured (widths are estimated from
  character counts).
- **Seen in Desktop (2.160.1151.0, 2026-12-01, Spec 1.5.1.0).** The canvas draws two measures as two
  series, the label size and display units and French numbers (2026-11-25); the Format pane lists
  the new cards in French, the data labels card shows the size, bold and colour BIcraft wrote,
  and an option set there (italic) is saved by Desktop and read back by BIcraft
  ([formats/spec-visual.md](formats/spec-visual.md) "Seen in Desktop").
- **Seen in Desktop (2.160.1151.0, 2026-12-02, eight of the 13 others).** The Format pane of
  Line / Area+, Waterfall+, Gauge / KPI+, Sankey, the org chart, the histogram, the box plot and
  the Venn diagram lists the text cards with their own (in French: Étiquettes de données, Axe X,
  Axe Y, Légende, Étiquettes, Nombres, beside each visual's cards); on the Gauge / KPI+, Italique
  and Décimales 1 set in Desktop drew `15,0` in italics there, Desktop saved `labels.italic` and
  `labels.labelPrecision` (`1L`), and `bicraft-cli render` drew the saved file alike
  ([formats/bicraft-visuals-format-gaps.md](formats/bicraft-visuals-format-gaps.md) "Seen in
  Desktop").
- **Effort.** M (per visual: S to M).

### G161. SQLite database files as a data source (2026-12-14, issue #22)

- **Done (2026-12-14).** Get data › SQLite database (EN, FR), `source.navigate {kind: sqlite}`
  (`.db`, `.sqlite`, `.sqlite3`, `.db3`): the tables and views through
  `Odbc.DataSource("driver={SQLite3 ODBC Driver};database=…", [HierarchicalNavigation=true])` and
  a `<name>_Table = Source{[Name=…,Kind="Table"]}[Data]` step, the M a SQLite ODBC driver runs in
  Power BI Desktop; BIcraft evaluates `Odbc.DataSource` and `Odbc.Query` (`SELECT * FROM <table>`
  only) itself when the connection names a SQLite driver, reading the file with `bicraft-sqlite`;
  other ODBC drivers are never run. Preview, load, refresh, Data source settings (the file) and
  privacy levels as a file source; PBIX and PBIP keep the M as written. The reader gained
  `WITHOUT ROWID` tables and the committed frames of a `-wal` file
  ([formats/sqlite.md](formats/sqlite.md), *As a data source*, *WAL*).
- **Done, SQL views and queries (2026-12-17, with G164).** SQLite
  views and `Odbc.Query` statements run with BIcraft's own SQL subset, one parser and one
  evaluator for both SQLite and DuckDB (`crates/data/src/m/local_sql/`): `SELECT [DISTINCT]`,
  `*`, `t.*`, aliases, tables and views (expanded, 16 levels deep), `[INNER|LEFT] JOIN … ON`,
  `WHERE` with comparisons, `AND/OR/NOT`, `IN (list)`, `LIKE`, `IS [NOT] NULL`, `BETWEEN`,
  arithmetic and `||`, `CASE`, `CAST`, `COUNT/SUM/AVG/MIN/MAX` with `GROUP BY` and `HAVING`,
  `ORDER BY` with `NULLS`, `LIMIT/OFFSET`, `UNION ALL`, and `LOWER`, `UPPER`, `LENGTH`, `SUBSTR`,
  `ABS`, `ROUND`, `COALESCE`, `IFNULL`, `NULLIF`, each with its engine's rules where the two differ;
  SQL outside the subset is refused naming the construct, never run approximately. Parse depth,
  expression nodes and tree depth, view nesting and join rows are bounded; fuzz target `local_sql`
  and a fuzz smoke test ([formats/local-sql.md](formats/local-sql.md)). Every SQLite test
  statement also runs in SQLite itself (rusqlite) and must give the same names, storage classes and values.
- **Done, SQL stage 2 (2026-12-17, with G164).** Subqueries (as values, the first row when
  there are several as SQLite does; `[NOT] IN (query)` with the affinity of the subquery's
  column; `[NOT] EXISTS`; in `FROM`), correlated or not, a correlated one run for each row and
  an uncorrelated one once; `WITH` queries (several, each seen by the ones after it, column
  lists, `[NOT] MATERIALIZED`); window functions (`ROW_NUMBER`, `RANK`, `DENSE_RANK`, `NTILE`,
  `LAG`, `LEAD`, `FIRST_VALUE`, `LAST_VALUE`, the aggregates) with `PARTITION BY`, `ORDER BY`,
  the default frame and `ROWS`/`RANGE` frames, rows without `ORDER BY` in the window's order as
  SQLite gives them. Refused by name: `WITH RECURSIVE`, `RANGE` with offsets, `GROUPS`,
  `EXCLUDE`, named windows, windows in aggregate queries, a correlated subquery in an aggregate
  query's result, `SUM`/`AVG` of REAL values over a frame whose start moves. Every new statement
  agrees with SQLite itself (rusqlite); queries nest at most 32 deep, a subquery's expressions
  count toward its expression's depth, and correlated subqueries and windows spend the step
  budget ([formats/local-sql.md](formats/local-sql.md#subqueries)).
- **Done, SQL stage 3 (2026-12-17, with G164).** Functions: `TRIM`, `LTRIM`, `RTRIM`, `REPLACE`,
  `INSTR` (of blobs by bytes), `CONCAT`, `SIGN`, several-argument `MAX` and `MIN` (of equal values
  `MAX` keeps the first, `MIN` the last), `TYPEOF`, and `date`, `time`, `datetime` and `strftime`
  over text time values and `unixepoch` integers, with whole-amount modifiers, `start of …` and
  `weekday N`. Every new statement agrees with SQLite itself (rusqlite); a time value that reads
  the clock (`now`, a call without one), a Julian day, a time zone, `localtime`, a fractional
  amount, a year outside 0000 to 9999 and the other `strftime` formats are refused by name, and a
  built text is held to 16 MiB ([formats/local-sql.md](formats/local-sql.md#functions)).
- **Left.** The Navigator's shape and the M were not compared with Desktop: that needs a SQLite
  ODBC driver installed on the maintainers' machine (the maintainer's OK). SQL outside the subset
  (`FLOOR` and `CEIL`, which SQLite builds include only on request; other functions and
  modifiers; a REAL's text) is refused by name. A hot
  rollback journal (`-journal`) is not rolled back. BLOB columns, and text in a number column, do
  not load into the model (the item says so). Relative paths resolve from the first file root,
  where Desktop's driver uses its own working folder.
- **Effort.** S (the Desktop check), M (each further SQL construct, on demand).

### G162. Embedding a report in another site (2026-12-16)

- **Asked.** A user asked whether `bicraft-cli serve` can do what Power BI Report Server and
  Power BI's embedding do: show one report, view only, inside another web page or portal. The
  maintainer asked for it for release 0.9.0, together with a viewer for the server's readers.
- **What Power BI does** (public documentation on Microsoft Learn, in our words). Report Server
  takes options in a report's URL that drop the server's own frame and toolbars, so the report
  alone can be put in an `<iframe>` of another page. The Power BI service gives a report an
  address to put in an `<iframe>` of a secure portal: each person signs in with their own account,
  needs access to the report, and row-level security applies to them. Power BI Embedded lets an
  application's back end ask the service for an embed token: short-lived, naming the items it
  opens, and optionally carrying an effective identity (a user name and model roles) that the
  model's row-level security applies; the page hands the token to the client library, never to
  the viewer.
- **Before this lot.** `bicraft-cli serve` served the browser app; a reader signed in and got a read-only
  view, but it was the whole app window with the editing tools greyed out, and every page sent
  `frame-ancestors 'none'`, so no other site could frame it.
- **To build.** (1) A report-only view in the one UI (desktop and browser, pure view state): no
  ribbon, panes or status bar, the page filling the window, page tabs optional, every reader
  interaction working; chosen in the browser by the app URL (`embed=1`, `page=`, `tabs=`) and on
  the desktop by a View toggle. (1b) A viewer for the server's readers and for every caller of a
  `--read-only` server: the report with its page tabs, the Filters pane as a reader may use it,
  bookmarks, View as and the server's model roles as today, the exports and print a reader is
  allowed, and no editing tool; an editor keeps the full app and may switch to the viewer. (2)
  Framing only where the operator allows it: `--embed-origin ORIGIN` (repeatable, with its
  configuration file, variable and Helm forms) gives `frame-ancestors` those origins on the embed
  page only. (3) Embed tokens: issued by an owner, signed by the server with a secret of its own,
  short-lived, for one workspace and one file, reader access only, carrying model roles and the
  user name for `USERPRINCIPALNAME()`; passed by the embedding page in the URL fragment and sent
  by the app as a bearer header, so no login cookie is needed inside a frame. (4) Docs:
  `docs/embedding.md` and the server notes.
- **Done (2026-12-16, branch `feat/g162-embed-report`; [embedding.md](embedding.md)).** (1) The
  report-only view in the one UI (`crates/ui/src/reading.rs`, pure view state): no ribbon, pane,
  status bar or command palette, the page filling the window, page tabs optional, every reader
  interaction working; in the browser from the app URL (`embed=1`, `page=`, `tabs=`), on the
  desktop from View › Report only (Esc leaves it). (1b) The viewer: a server's reader, and every
  caller of a `--read-only` server, gets the report, its page tabs and a toolbar of the reader's
  tools (Filters, Bookmarks with View bookmark only, View as, Export to PDF, Print, Report only),
  with no editing ribbon, pane, palette or File view; an editor switches with View › Reading view
  and back with Edit report. (2) `--embed-origin ORIGIN` (repeatable; `BICRAFT_EMBED_ORIGINS`, the
  auth file's `embed_origins`, Helm `viewer.embed.origins`; `https://host[:port]`, `*` and paths
  refused) gives the embed page `/w/<id>/view/embed/` a `frame-ancestors` of those origins; every
  other page, the build without the browser app's 404 included, keeps `'none'`. (3) Embed tokens
  (`crates/auth/src/embed.rs`): HMAC-SHA-256 with the secret of `--embed-secret-file`
  (`BICRAFT_EMBED_SECRET_FILE`, `embed_secret_file`, Helm `viewer.embed.existingSecret`), 60 s to
  24 h, one workspace and one file, reader access, model roles and the user for
  `USERPRINCIPALNAME()`; issued by an owner at `POST /w/<id>/view/embed-token` or by
  `bicraft-cli serve token embed` (`serve token embed-secret` makes a secret); refused with 401
  (malformed, tampered, another secret, expired) or 403 (another workspace, not reader-scoped,
  another file), with no detail that leaks the token or the payload; accepted on the embed view's
  API only. The browser app reads the token from the address's fragment, takes it off the
  address, and sends it as `Authorization: Bearer`, its event stream read with `fetch`. (4) Docs:
  embedding.md, auth.md, server-mode.md, web-deployment.md, kubernetes.md, webui.md,
  threat-model.md, README.
- **Done (2026-12-17, branch `feat/g162-embed-renewal`).** (5) Revocation: a token carries its
  id (`jti`, answered by `embed-token` and printed by `serve token embed`); an owner revokes one at
  `POST /w/<id>/view/embed-revoke` (`{token}` or `{id}`; editors and readers 403), its views close
  at once and it is refused with 401 `embed token revoked`; the server keeps the revoked ids until
  each token's expiry, 4096 at most (`bicraft_auth::embed::RevokedIds`), in
  `--viewer-logins-dir`'s folder when set (`embed-revoked.json`, kept across a restart), else in
  memory. (6) Renewal in the frame: the embedding page posts `{type: "bicraft-embed-token",
  token}` to the frame; the app (`apps/bicraft-web`, `protocol::renewal` and a thin `message`
  listener) takes it only from its parent page at an origin the server allows to frame it (named
  in the embed page's `bicraft-embed-origins` slot) and only for the same workspace and file,
  answers that origin, and sends the new token on its next requests; the server lets a token of
  the same scope (workspace, file, roles, user) take over the frame's view. (7) The controller
  chart's `workspaces.pod.embed` values (origins, the secret from a Secret), passed to every
  workspace pod and to the controller, whose gateway forwards the embed page without credentials
  and an embed token once it has checked it, and names owners to the pods as owners. (8) Docs:
  embedding.md ("Revoking a token", "Renewal in the frame" with an example page),
  server-mode.md, kubernetes.md.
- **Checked in a browser (2026-12-21, release 0.10.0 on Windows, Chromium through a test host
  page on another local origin).** The embed page draws the report in the host's frame and its
  `Content-Security-Policy` names only the allowed origin in `frame-ancestors`; clicking a bar
  cross-highlights the other visuals; a token posted by the host for the same file is accepted
  (`accepted: true`) and keeps the frame working after the first token's expiry and leeway; one
  for another file is refused with its reason; an expired token, and an embed token on the MCP
  endpoint or the file routes, get 401; revoking the token in use closes the frame's event stream
  at once and its next requests get 401, the frame retrying with growing delays (1, 2, 4, 8,
  15 s).
- **Done (2026-12-21, branch `feat/g162-embed-access`): access ended, in plain words**
  ([embedding.md](embedding.md#when-access-ends)). A frame whose token is revoked or expires
  without renewal, and a reader's viewer whose sign-in ended or whose workspace is closed to them,
  stop asking, drop the report and say that access has ended, in a live region (`Update::Ended`,
  `reading::ended_view`, `protocol::access_ended`, `endAccess` in the HTML page); a renewed token
  brings the report back (`Browser::resume`); an unreachable server stays another message, retried.
  An embed view's event stream now ends when its token expires, so an idle frame notices. Not
  checked whole in a browser.
- **Done (2026-12-22, same branch): model roles from the command line**
  ([auth.md](auth.md#model-roles)). `--reader-grant SUBJECT=WORKSPACES:ROLES` and
  `BICRAFT_AUTH_READER_GRANTS` name model roles as the file's `model_roles` does
  (`Grant::parse_text_as`); the controller refused to start with a grant naming roles, which its
  gateway dropped (their readers saw every row), until the gateway passed them on (below).
- **Done (2026-12-22, same branch): `CUSTOMDATA()`** in role filters and measures
  ([auth.md](auth.md#model-roles), [embedding.md](embedding.md#issuing-a-token)), from an embed
  token's `custom_data` (signed, 1024 characters at most, part of the token's scope) or a reader
  grant's in the configuration file; blank without one. Secured states and the viewer's kept
  snapshots are kept per roles, user and text; a reader two grants give different texts to is
  refused (403).
- **Done (2026-12-22, same branch): the report in words for screen readers** in the browser's
  reading views, embed page included ([webui.md](webui.md#screen-readers)): a visually hidden HTML
  copy of the page's name, its visuals in keyboard order with their alt text, text and values, and
  the window's message in a live region (`crates/ui/src/outline.rs`,
  `bicraft_render::words::text_tables`, `write_words` in `apps/bicraft-web`).
- **Done (2026-12-22, branch `feat/g162-controller-roles`): model roles through the Kubernetes
  controller** ([kubernetes.md](kubernetes.md#the-gateway), [threat-model.md](threat-model.md)). The
  gateway computes a reader's roles, user name and custom data for each request and sends them in
  `X-Bicraft-Gateway-Scope` (`crates/auth/src/scope.rs`, `reader_scope` in
  `crates/controller/src/gateway.rs`); the pod takes them from the gateway only and closes the
  workspace on anything missing or at odds (`Authenticator::access`). A pod that does not announce
  it on `/readyz` gets no reader held by roles. A document view opened as an editor is refused to a
  caller who is now a reader (`view_of`).
- **Done (2026-12-22, branch `feat/g162-token-screen`): an owner's screen for tokens**
  ([embedding.md](embedding.md#the-owners-screen)). Desktop and browser: an **Embed** button for
  an owner only, a dialog that makes a token (shown once, with its `<iframe>`), lists the tokens
  this server process issued (`GET /w/<id>/view/embed-tokens`: file, roles, expiry, id; owner
  only, bounded, `crates/auth/src/embed.rs` `IssuedTokens`) and revokes them
  (`crates/ui/src/embed_tokens.rs`). Not tried in a browser or against a running desktop.
- **Done (2026-12-22, same branch): export and print in the frame**
  ([embedding.md](embedding.md#export-and-print)), off unless the token allows the page to PDF
  (and Print) or a visual's data (`export` in the request, `--allow-export`, two boxes in the
  owner's screen). The server refuses every other export from a frame, which also closes a
  whole-file Convert that a token without roles could ask for. Not tried in a browser.
- **Left.** Roles behind the controller come from its own grants, not from a workspace's
  `spec.readers`, and have not been tried in a cluster (`cargo xtask deploy controller-smoke` has no
  reader with roles). A screen reader reads the frame's report but does not operate it: pages, slicers and
  selections go through the canvas's own keys, without an announcement of the focus. Neither the
  hidden copy nor the ended-access message has been tried in a browser. Revocation is per server
  process (a `--read-only` server takes none; read replicas rotate the secret). Behind the
  controller, asking for a workspace's embed page wakes it without credentials. The list of issued
  tokens is in memory, per server process: no token made on the command line, before a restart or
  by another replica. A frame exports the page shown only, not a range of pages.
- **Effort.** M (operating the frame with a screen reader).

### G164. DuckDB database files as a data source (2026-12-16, issue #30)

- **Done, stage 1 (2026-12-16).** Get data › DuckDB database (EN, FR), `source.navigate {kind:
  duckdb}` (`.duckdb`, `.ddb`, or the kind for a `.db` file): each schema's tables and views
  through `Odbc.DataSource("driver={DuckDB Driver};database=…", [HierarchicalNavigation=true])` and
  one step per level (`<db>_Database`, `<schema>_Schema`, `<name>_Table`), the M DuckDB's ODBC
  driver runs in Power BI Desktop; BIcraft evaluates `Odbc.DataSource` and `Odbc.Query`
  (`SELECT * FROM [schema.]table` only) itself when the connection names that driver, reading the
  file with a new crate, `bicraft-duckdb` (L0). Preview, load, refresh, Data source settings (the
  file) and privacy levels as a file source; PBIX and PBIP keep the M as written. The reader
  covers storage version 64 (DuckDB's default), the Uncompressed, Constant, RLE, BitPacking,
  Dictionary and FSST compressions, overflow strings, row groups and deletes, and the types
  BOOLEAN, the signed and unsigned integers and HUGEINT, FLOAT, DOUBLE, DECIMAL, VARCHAR, BLOB,
  DATE, TIME, TIMESTAMP (with _S and _MS) and TIMESTAMPTZ, each with NULLs; checksums are checked
  and every size read from the file is bounded (fuzz target `duckdb_database`)
  ([formats/duckdb.md](formats/duckdb.md)).
- **Done, ALP and ALPRD (2026-12-16).** The two compressions DuckDB chooses by default for
  DOUBLE and FLOAT columns of real data are read for both types, bit for bit, with NULLs, several
  1024-value vectors per segment, a last vector partly filled, exceptions and deleted rows; every
  offset, count, exponent, factor and bit width is checked, and a hostile segment is an error
  naming the compression and the field. A synthetic sales-like table of 250,000 rows written with
  DuckDB's default settings holds only compressions the reader decodes (BitPacking, RLE, ALP,
  ALPRD, Dictionary, FSST;
  [formats/duckdb.md](formats/duckdb.md#what-duckdb-chooses-for-a-realistic-table)).
- **Done, stage 2 types (2026-12-17).** ENUM (one-, two- and four-byte indexes), INTERVAL,
  UUID and TIMESTAMP_NS columns, and the nested LIST, STRUCT, MAP, ARRAY and UNION columns at any
  depth, with NULLs at every level, read from DuckDB v1.5.6's layouts (list ends per row, an
  element column, struct field columns, a union's tag); in M, lists and records (a MAP's entries
  as `[Key, Value]` records), durations (a month as 30 days), text for UUID and ENUM, `datetime`
  for TIMESTAMP_NS, `any` for a UNION column; BIcraft's choice, since what DuckDB's ODBC driver
  hands Desktop for nested values was not observed. Every column of a row group is bounded to 16 M
  values, nested ones included; an ENUM index past its dictionary, list ends that go backwards and
  a union tag past its members are errors. A new fixture, `nested.duckdb`, two row groups with
  DuckDB's default compressions, joins the fuzz seeds ([formats/duckdb.md](formats/duckdb.md#types)).
- **Done, Chimp, Patas and 128-bit BitPacking (2026-12-17).** The deprecated Chimp and Patas
  compressions, which DuckDB wrote for FLOAT and DOUBLE up to v0.9.2 and v1.5.6 still reads, are
  read bit for bit (several 1024-value groups, NULLs, infinities, -0.0, NaN, groups whose packed
  words DuckDB aligns on an even address), and BitPacking of HUGEINT and UHUGEINT values (all four
  modes, widths past 64 bits). A Chimp or Patas group whose flags need more metadata than it
  holds, a count past the type's width or a Patas value referring past its group is an error.
  Two new fixtures, `chimp.duckdb` (written by DuckDB's v0.9.2 shell) and `bitpacking128.duckdb`,
  join the fuzz seeds ([formats/duckdb.md](formats/duckdb.md#chimp-and-patas)).
- **Done, storage versions 65 to 68 (2026-12-17).** Files DuckDB 1.2 to 1.5 write when a
  database is attached with their `STORAGE_VERSION` are read: the serialization version in the
  database header (4 to 7), the row-group and data-pointer fields those versions add or drop, the
  views' moved column comments; DictFSST, the string compression of version 66 and later, in its
  three modes (plain dictionary, FSST-encoded dictionary, one FSST entry per row), with the NULLs
  its strings record and the Empty NULL mask DuckDB writes for them. A version past 68 is refused
  by number. Four fixtures, `storage65.duckdb` to `storage68.duckdb`, read row by row; the last
  joins the fuzz seeds ([formats/duckdb.md](formats/duckdb.md#file-layout-storage-versions-64-to-68)).
- **Done, Roaring (2026-12-17).** NULL masks (storage versions 65 and later, chosen by default
  for masks with few NULLs or long runs) and BOOLEAN columns (version 68) in Roaring read in every
  container kind: bitmaps, lists of rows (as `u16`s or by 256-row part, inverted or not), lists of
  runs (as pairs or by part, a run open at its container's end written one row longer); every
  offset and count is checked. A new fixture, `roaring.duckdb`, joins the fuzz seeds
  ([formats/duckdb.md](formats/duckdb.md#roaring)).
- **Done, ZSTD (2026-12-17).** VARCHAR columns in ZSTD (storage versions 65 and later, chosen
  by default for long strings) read: each 2048-string vector's lengths and zstd frame, decoded by
  `ruzstd` (already the Parquet reader's), a frame running on over further blocks by the ids that
  end each part, vectors starting on those blocks, and segments sharing a block. Metadata, frame
  sizes, block ids and frames are checked. A new fixture, `zstd.duckdb`, joins the fuzz seeds
  ([formats/duckdb.md](formats/duckdb.md#zstd)).
- **Done, write-ahead log (2026-12-17).** The changes still in the `.wal` next to a database
  (DuckDB 1.1 to 1.5's log, version 2) are applied when it is read: rows added, deleted and
  updated (to NULL too, in the file and among the added rows), tables, views and schemas created
  and dropped, and the row groups DuckDB writes to the file for a large insert and names in the
  log; only committed transactions apply, a write cut short ends the log, entry checksums, the
  database's identifier and checkpoint count are checked, and the log of a checkpoint that
  finished is ignored. Sequences, macros, types and indexes are skipped. An entry BIcraft does not
  replay is refused by name, never giving stale rows; the M source also refuses an interrupted
  checkpoint's `.wal.checkpoint` or `.wal.recovery`. Two fixtures, `wal.duckdb` and
  `walalter.duckdb` with their logs, written by DuckDB's shell closed without a checkpoint; a new
  fuzz target, `duckdb_wal`, with its smoke test
  ([formats/duckdb.md](formats/duckdb.md#write-ahead-log)).
- **Done, ALTER entries in the log (2026-12-17).** ALTER TABLE in the `.wal` is replayed on the
  catalog and the rows: columns added (with a constant default, filled into the rows the file and
  the log already hold), dropped (with their updates) and renamed, tables and views renamed, and
  column types changed where DuckDB's cast is exact and BIcraft computes it the same way (integers
  to integers, FLOAT, DOUBLE, DECIMAL, BOOLEAN or VARCHAR, BOOLEAN to integers or VARCHAR, FLOAT
  to DOUBLE, a DECIMAL to one of at least its scale), the file's values converted as they are
  read. Defaults, NOT NULL, constraints, comments and table options change no row and are
  skipped. A USING conversion, another type change, a default that is not a constant, a
  generated column and a STRUCT field added, dropped or renamed are refused by name. A fixture,
  `walschema.duckdb`, chains all of these in one log, and BIcraft reads what DuckDB reads; three
  more (`walusing`, `walcast`, `walfield`) hold the refused ones; all join the fuzz seeds
  ([formats/duckdb.md](formats/duckdb.md#alter-entries)).
- **Done, STRUCT field updates in the log (2026-12-17).** DuckDB logs an updated STRUCT field by
  field, at any depth, with each field's NULL mask and the STRUCT's own; BIcraft keeps every row's
  changes in order and applies them as the row is read, in the file's rows and in the rows the
  log added, to a tree whose NULL STRUCTs keep their fields until made valid. A path into a LIST,
  ARRAY, MAP or UNION, which DuckDB logs as a delete and an insert, is refused by name. A fixture,
  `walstruct.duckdb`, read as DuckDB reads it, joins the fuzz seeds
  ([formats/duckdb.md](formats/duckdb.md#write-ahead-log)).
- **Done, interrupted checkpoints (2026-12-17).** A database DuckDB stopped in the middle of a
  checkpoint is read as DuckDB's own recovery reads it opened read-only: the `.wal` alone when it
  holds no checkpoint marker; when it does, the `.wal.checkpoint` (the commits made while the
  checkpoint ran) alone after a checkpoint that finished, or after the `.wal` when it did not and
  the `.wal` ends on the flush after its marker;
  `.wal.recovery`, a scratch copy DuckDB recreates, is never read. That log must belong to the
  database, carry the file's checkpoint count or the next, and hold no marker. The M DuckDB source
  reads the `.wal.checkpoint` under the same roots and byte cap and no longer refuses either file.
  This also fixes step 3's refusal of a marker followed by its flush, the form DuckDB writes. Two
  fixtures, `cpheader.duckdb` and `cptruncate.duckdb`, are checkpoints DuckDB's shell stopped on
  purpose (`debug_checkpoint_abort`); since the shell never commits while it checkpoints, the
  tests build a `.wal.checkpoint` from entries it wrote to `cpsrc.duckdb.wal`. The fuzz target
  `duckdb_wal` now takes the `.wal.checkpoint` as a third frame
  ([formats/duckdb.md](formats/duckdb.md#write-ahead-log)).
- **Done, SQL views and queries (2026-12-17, with G161).** DuckDB
  views and `Odbc.Query` statements run with BIcraft's own SQL subset, one parser and one
  evaluator for both SQLite and DuckDB (`crates/data/src/m/local_sql/`): `SELECT [DISTINCT]`,
  `*`, `t.*`, aliases, tables and views (expanded, 16 levels deep), `[INNER|LEFT] JOIN … ON`,
  `WHERE` with comparisons, `AND/OR/NOT`, `IN (list)`, `LIKE`, `IS [NOT] NULL`, `BETWEEN`,
  arithmetic and `||`, `CASE`, `CAST`, `COUNT/SUM/AVG/MIN/MAX` with `GROUP BY` and `HAVING`,
  `ORDER BY` with `NULLS`, `LIMIT/OFFSET`, `UNION ALL`, and `LOWER`, `UPPER`, `LENGTH`, `SUBSTR`,
  `ABS`, `ROUND`, `COALESCE`, `IFNULL`, `NULLIF`, each with its engine's rules where the two differ;
  SQL outside the subset is refused naming the construct, never run approximately. Parse depth,
  expression nodes and tree depth, view nesting and join rows are bounded; fuzz target `local_sql`
  and a fuzz smoke test ([formats/local-sql.md](formats/local-sql.md)). DuckDB's own rules: `/`
  always DOUBLE, `//`, exact DECIMAL literals and scales, integer widths and overflow errors, NULLs
  last, `ILIKE`, casts that round, Unicode case; an unqualified name in a view is looked up in the
  view's schema first. The answers DuckDB v1.5.6 gave to 84 statements on a new fixture,
  `localsql.duckdb`, are recorded next to it and must match.
- **Done, SQL stage 2 (2026-12-17, with G161).** Subqueries (values, `IN`, `EXISTS`, `FROM`;
  correlated or not), `WITH` queries and window functions run in DuckDB's dialect too, with
  DuckDB's types (BIGINT ranks and counts, the common type of `LAG`'s value and default), its
  documented error for a scalar subquery of several rows, and its `NULLS LAST` in window
  orders; the `ranked` view of `localsql.duckdb` now loads
  ([formats/local-sql.md](formats/local-sql.md#window-functions)).
- **Done, SQL stage 3 (2026-12-17, with G161).** DuckDB v1.5.6's answers to the stage-2
  statements (`localsql-queries2.sql`) are recorded as `localsql-answers2.json` and in the
  answer test; all 28 agree with BIcraft. They confirm the scalar subquery of several rows as an
  error and the BIGINT ranks and counts; `SUM`/`AVG` of DOUBLE over a window stays refused, since
  over 3,000 doubles DuckDB's window sums differ from row-order addition. A result column
  without `AS` now takes the name DuckDB prints for its expression (`(id + 1)`, `lower("name")`,
  `count_star()`, CASE and CAST spelled out, DuckDB's 489 keywords quoted), for `Odbc.Query`
  results and the queries under them, checked against v1.5.6's answers to
  `localsql-queries3.sql`; a window function, a subquery or a number with an exponent without
  `AS` is still refused, naming it ([formats/local-sql.md](formats/local-sql.md#names)).
  Functions, with DuckDB's types: `TRIM`, `LTRIM`, `RTRIM`, `REPLACE`, `STRPOS` and `INSTR`,
  `CONCAT`, `SIGN` (TINYINT), `FLOOR`, `CEIL` and `CEILING`, `GREATEST` and `LEAST`, `year`,
  `month`, `day`, `date_trunc` and `strftime`, each checked against v1.5.6's answers in
  `localsql-answers3.json`; `now()` and the other clock functions, other `date_trunc` parts and
  `strftime` formats (`%n`, which v1.5.6 prints with stray bytes) are refused by name
  ([formats/local-sql.md](formats/local-sql.md#functions)).
- **Done, more column types (2026-12-21).** TIME_NS and TIME WITH TIME ZONE columns load as M
  times (to the millisecond; the offset of a TIME WITH TIME ZONE, packed with the time in one
  word, is dropped), BIT as its bits in text and BIGNUM (any size) as a number, exact within 128
  bits, else the nearest double, an error cell past a double's range; alone, in LISTs and
  STRUCTs, in the file and in the rows its `.wal` adds; BIcraft's choice of M types, since what
  DuckDB's ODBC driver hands Desktop was not observed. A malformed BIT or BIGNUM makes the file
  damaged. GEOMETRY statistics are skipped, so that a table holding a GEOMETRY column reads its
  other columns, the GEOMETRY cells being error cells naming the type. A new fixture,
  `moretypes.duckdb` with its `.wal`, written by DuckDB's v1.5.6 shell, reads as DuckDB answers
  for every row (`moretypes.csv`) and joins the fuzz seeds
  ([formats/duckdb.md](formats/duckdb.md#types)).
- **Done, INTERVAL arithmetic and GREATEST's type (2026-12-21).** A DATE or TIMESTAMP plus or
  minus `INTERVAL n unit` (every unit DuckDB names, `n` a whole number, a string of one or an
  integer expression) or `INTERVAL 'text'` (whole amounts with their units) is a TIMESTAMP, the
  months applied first with the day clipped to the month's end, then the days, then the time, as
  DuckDB's `Interval::Add` does; DATE minus DATE is BIGINT days; such columns without `AS` take
  DuckDB's names (`(born + to_months(CAST(trunc(CAST(1 AS DOUBLE)) AS INTEGER)))`,
  `CAST('1 year' AS INTERVAL)`). `GREATEST` and `LEAST` type their result from the declared types
  of their integer columns on rows where those are NULL too. All checked against DuckDB v1.5.6's
  answers (`localsql-queries4.sql`, `localsql-answers4.json`)
  ([formats/local-sql.md](formats/local-sql.md#interval-arithmetic)).
- **Left (stage 2).** GEOMETRY values (as well-known text: DuckDB 1.5 stores them as WKB or in
  shredded layouts, and prints their numbers with its own shortest form) load as error cells; a
  table holding a VARIANT column is refused whole (its statistics follow the shredded type DuckDB
  chose for it); a `.wal` inserting into a table with a GEOMETRY or VARIANT column, and one
  holding an ALTER change listed as refused, an encrypted log, and one
  written before DuckDB 1.1 are refused (checkpoint first);
  encrypted files are refused. SQL outside BIcraft's subset (other functions, an INTERVAL result
  such as `TIMESTAMP - TIMESTAMP`, fractional interval amounts, typed literals) is refused by name,
  and so is an `Odbc.Query` result column without `AS` that holds a window function or a subquery:
  DuckDB prints a window's whole `OVER` clause (an `ASC` only when written, `count()` for
  `COUNT(*)`, a `RANGE` frame over everything as `ROWS`) and a subquery's whole statement in its
  own spelling (`INNER JOIN … ON ((…))`, `x = ANY(SELECT …)` for `IN`), checked with the v1.5.6
  shell but not yet reproduced. The Navigator's shape and the M were not
  compared with Desktop: that needs DuckDB's ODBC driver installed on the
  maintainers' machine (the maintainer's OK).
- **Effort.** S (the Desktop check).

### G165. Scrolling visuals whose content overflows (2026-12-17, issue #35)

- **Done (2026-12-17).** A table's or matrix's rows and a multi-row card's cards (classic and
  Fluent 2) scroll in the app: the renderer draws from the first item the reader scrolled to
  (`RenderOptions::scroll`, the app's view state) and records a `scroll_view` region
  (`bicraft_render::hits::scroll_view`); `crates/ui/src/visual_scroll.rs` lays a scroll bar widget
  there whose thumb drags, track pages, wheel scrolls and keys (arrows, Page Up / Page Down, Home,
  End) scroll, in the Report view, focus mode, Reading view and on the phone canvas; a press on a
  selected visual's scroll bar no longer moves it. The audit of every visual that draws a scroll
  bar or cuts its content is in [desktop.md](desktop.md#interactions)
  ("Which visuals scroll").
- **Done (2026-12-17, second lot).** Scroll bars run down or sideways (`ScrollView::across`, the
  accessibility tree's orientation, the arrows along the bar, the sideways wheel and Shift with
  the wheel). The category scroll bars of column, bar and combo charts (`axes::scroll_bar`) and of
  a waterfall's breakdown (`axes::stepped_scroll_bar` under Fluent 2) scroll: the chart draws its
  categories from the reader's first one (`axes::Bands::from`, the categories keeping their
  indices) and the wheel over the chart scrolls them; the value axis keeps the range of every
  category read. A table's or matrix's columns wider than the visual scroll sideways by whole
  columns (the second position `bicraft_render::hits::across_key`); a matrix's row headers scroll
  with its values. A selected chart scrolls instead of moving. Line and area charts need no bar:
  they fit every category.
- **Done (2026-12-18, slicers).** The classic list slicer (with its hierarchy chevrons), the new
  list slicer and the button slicer's rows of tiles scroll through the same mechanism
  (`crates/render/src/slicers.rs`, `scrolled`, unit `items`): their items are drawn from the
  reader's item with the thumb at the right, so the thumb drags, the track pages, the wheel
  scrolls and the keys scroll with the focus; an item clicked or Ctrl+clicked after scrolling is
  the one selected; a button slicer's tiles keep 32 px at least and scroll by rows. A slicer lists
  up to 1,000 values (300 before). The scroll bar is named after the slicer; a new search in the
  slicer shows its list from the top (`visual_scroll::searched`). Desktop's slicer scroll bar, its
  step and the least tile height are not observed (BIcraft's choices). Tests:
  `crates/ui/src/tests/slicer_scroll_ui_tests.rs`. The items are in the accessibility tree and
  reachable from the keyboard since G173 (closed 2026-12-18).
- **Done (2026-12-18, the rest).** A classic slicer's horizontal tiles past its width scroll
  sideways (`slicers.rs` `tiles`): a bar under the tiles, unit `items`, so the thumb, the track,
  the wheel (the plain wheel too: the slicer has no bar down) and the arrow keys scroll them, and
  a tile clicked after scrolling is the one selected, and the arrow keys walking the tiles from
  the keyboard (G173) scroll them sideways past the last tile shown (`visual_scroll::reveal` takes
  a visual's only bar when it runs sideways); BIcraft keeps a bar where Desktop may draw arrows at
  the sides (not observed). A matrix's row headers stay at the grid's left while its
  values scroll sideways (`grid_table`: column 0 frozen when it takes at most half the grid's
  width, BIcraft's choice; the sideways position then counts the columns that scroll, and a
  column group scrolled partly out keeps its name right of the row headers); the column headers
  already stayed on top while the rows scroll. Column, bar and combo charts and a waterfall with
  a breakdown read up to 1,000 categories (`charts::MAX_SCROLLED_CATEGORIES`, the snapshot's rows
  of a visual; 40, 60 and 400 before): the cap was the drawing's, not the query's, so the scroll
  bar reaches every category the snapshot gives, and the value axis spans them all. A line or
  area chart keeps 400 (it fits every category, no bar), a waterfall without a breakdown 60 (its
  steps share the plot's width). Tests: `a_classic_slicers_tiles_past_its_width_scroll_sideways`,
  `a_chart_scrolls_through_every_category_the_snapshot_holds` (`crates/render/src/tests.rs`),
  `a_matrix_scrolled_sideways_keeps_its_row_headers_and_column_headers` (`tables_tests.rs`),
  `a_classic_slicers_tiles_scroll_sideways` (`slicer_scroll_ui_tests.rs`),
  `the_arrows_past_the_tiles_shown_scroll_a_horizontal_slicer_sideways`
  (`slicer_items_ui_tests.rs`).
- **Done (2026-12-18, the HTML viewer).** `bicraft-cli view` (`crates/view/src/page.html`)
  scrolls a table's and matrix's rows and columns (a matrix's row headers frozen as in
  `grid_table`), a multi-row card's cards, list, new list and button slicers and a classic
  slicer's horizontal tiles: each bar is an element with the role `scrollbar`, its orientation,
  its value and range and a label naming what it scrolls (the app's words); its thumb drags, its
  track pages, the wheel over the visual scrolls (Shift or a sideways wheel for a bar that runs
  sideways), and the arrows, Page Up / Page Down, Home and End scroll it with the focus. The
  position is the page's view state, kept per visual across redraws. In high contrast, where the
  server draws the page, the page sends the positions as `s` (`GET
  api/contrast/<page>?s=<visual>.<first>[.<across>]-…`, also `api/drawn/<page>` and
  `bicraft-cli serve`'s routes): `scroll_of` (`crates/view/src/contrast.rs`) checks them as hostile input
  (digits only, visual index on the page, values at most 1,000,000, 64 entries; 400 otherwise)
  and passes them to `RenderOptions::scroll`, and the hit map now carries each `scroll_view`
  region (`Hit::to_json`, `scroll`), from which the page lays the same bars over the image, so
  there the charts' categories and a waterfall's breakdown scroll too. Tests:
  `drawn_pages_scroll_from_the_readers_positions` (crates/view/tests/server.rs),
  `hits_become_json_shapes` (crates/render/src/hits.rs),
  `a_views_tooltip_page_is_drawn_in_its_own_colours` (crates/mcp/tests/http_viewer.rs, a view's
  scroll and a bad one); page.html's bars checked by hand in a headless browser.
- **Done (2026-12-18, the column window).** A matrix draws every column group the snapshot gives
  (`MAX_MATRIX_COLUMNS`, 2,000 columns of groups and their subtotals; 60 before) and scrolls
  sideways to the last one and its total column. Past 60 groups, `matrix_body` builds the cells of
  a window only (`tables::ColWindow`): the row headers, the columns from the reader's first one
  through the visual's width, and the last columns, which end the scroll range; every column's
  width comes from its header, its total and the first 8 rows (fewer past 25,000 cells; BIcraft's
  choice: the same widths in every window, so the scroll range and the thumb span every column,
  and a value wider than the sample is cut with an ellipsis), and `grid_table` maps each row's
  cells to their grid columns. Totals and subtotals are read per column as before, so they are
  right in every window. A matrix of 60 groups or fewer keeps every cell, as before. The grid's
  body layer is cut to the visible width (a wide table's could exceed a canvas), and its header
  keys and column-group labels are laid out in one pass. BIcraft's own numbers (test profile, a
  loaded machine): 1,000 groups × 3 values × 200 items (5,000 rows) render in about 190 to 330 ms,
  as fast as 60 groups from as many rows (about 230 to 360 ms); the same 1,000 groups without the
  window took 1.85 s, and the first 60 of them under the old cap about 190 ms. Tests
  (`tables_tests.rs`): `a_matrix_scrolls_to_its_last_column_group_past_the_first_60`,
  `a_wide_matrixs_totals_are_right_in_every_window`,
  `a_wide_matrixs_thumb_follows_the_whole_column_range`,
  `a_wide_matrix_renders_no_slower_than_its_first_60_groups`.
- **Done (2026-12-18, the HTML viewer's charts).** Audit of the charts `page.html` draws with a
  category scroll bar, and what this lot does:

  | Chart (`page.html`) | Category scroll bar before | Now |
  |---|---|---|
  | Column: clustered, stacked, 100 % (`barChart`) | still, the first 60 categories | scrolls, up to 1,000 categories |
  | Bar: clustered, stacked, 100 % (`barChart`, `horiz`) | still, the first 40 | scrolls down, up to 1,000 |
  | Combo: line and clustered or stacked column (`lineChart`, `combo`) | still, the first 400 read | scrolls, up to 1,000 |
  | Waterfall with a Breakdown (`waterfallChart`) | none: the page read no Breakdown well and summed each category | the breakdown's steps, scrolling, up to 1,000 categories |
  | Waterfall without a breakdown, line, area (`lineChart`) | none (every category fits) | unchanged, as the app |
  | Column, bar or combo over a continuous axis (dates, numbers) | none (`contBands`) | unchanged, as the app |
  | A small multiple's panels | still | still (each panel keeps its first categories; not in the app either) |

  The chart draws its categories from the reader's first one (`scrolledBands`, as the renderer's
  `Bands::scroll_to`; the bands keep the categories' indices: `from`, `end`), with their labels,
  data labels and trend lines; the value axis keeps the range of every category read, as the
  app's. `scrollBar` draws the thumb at the reader's place, its length the share shown, and leaves
  its place to `liftText`, which lays the same `scBar` control as the tables' over it: role
  `scrollbar`, horizontal (vertical for bars), its value and range, a label naming the chart
  ("Scroll Sales: categories 21–36 / 80"; the label changes with the categories shown, not only
  the thumb), the thumb dragging, the track paging, the wheel over the chart and the keys with its
  focus, kept across redraws (the key the high-contrast page uses, so both share the position).
  The waterfall's breakdown is the renderer's (`waterfallBreakdown`, `steppedBands`, `stepLabels`:
  the items' changes, the five largest and an Other step, `waterfall.max_breakdowns`, the
  category's own column, the value axis over the steps, 90° labels when they scroll, the item in
  the step's tooltip); not ported: Fluent 2's thinner translucent bar under the steps and the plot
  moved right for a first 35° label (left below). Tests (`crates/view/tests/page.rs`,
  the page's own code drawn under node with a minimal DOM; skipped with a note without node):
  `column_bar_and_combo_charts_scroll_to_their_last_category`,
  `a_waterfalls_breakdown_scrolls_to_its_last_step`, `a_charts_thumb_follows_the_category_range`.
- **Done (2026-12-18, a table's rows past the snapshot's).** A table whose result has more rows
  than the snapshot gives (`SnapshotLimits::data_rows_per_visual`, 1,000) scrolls through all of
  them in the app: its scroll bar's range, thumb and accessible value span the whole result
  (`data.total_rows`), and past the rows held the app reads the rows around the scroll position
  with the new read-only command `visual.rows {page, visual, offset?, limit?}`
  (`crates/engine/src/visual_rows.rs`; at most 1,000 rows from an offset of at most
  2,000,000,000, refused otherwise). The engine reads and sorts the whole result as the snapshot
  does and leaves out the rows before the window (`PreviewLimits::offset`, `finish_data`), so
  `total_rows`, `truncated` and the table's total row are the whole result's in every window; a
  visual with visual calculations or "Show value as" is refused past offset 0. The app
  (`crates/ui/src/visual_rows.rs`) keeps one window of 1,000 rows per table of the page shown,
  from 200 rows above the first in view, dropped when the table's data in the snapshot changes or
  the page changes, one request per table at a time; the renderer draws the window at its place
  in the whole result (`RenderOptions::windows`, `read_further`; `tables::Layout::offset`,
  `further`). BIcraft's own numbers: scrolling to the end of a 100,000-row table reads one
  window, the app holding at most 1,000 rows. Tests: `a_table_of_5000_rows_scrolls_to_its_last_row_through_a_window`,
  `a_windowed_tables_thumb_follows_the_whole_row_count` (`tables_tests.rs`),
  `windows_read_a_tables_rows_past_the_snapshots`, `hostile_offsets_and_sizes_are_refused`
  (`visual_rows_tests.rs`), `a_table_of_5000_rows_scrolls_to_its_last_row`,
  `the_app_holds_one_window_of_rows_however_far_the_reader_scrolls`,
  `the_end_of_100000_rows_reads_one_window_not_the_table` (`visual_rows_ui_tests.rs`).
  Audit of the visuals whose rows or categories stop at the snapshot's cap:

  | Visual | Stops at | Past the cap since this lot |
  |---|---|:-:|
  | Table: rows | the snapshot's 1,000 rows | yes (`visual.rows` windows) |
  | Matrix: rows | the body rows built from the snapshot's 1,000 data rows | yes since the matrix lot (body-row windows, up to 100,000 data rows) |
  | Matrix: column groups | the groups among the same 1,000 data rows (then `MAX_MATRIX_COLUMNS`) | yes since the matrix lot (the grand total's levels list every group) |
  | Multi-row card: cards | 200 drawn of the snapshot's 1,000 rows | yes since the matrix lot |
  | Column, bar and combo charts: categories | the snapshot's 1,000 rows (`charts::MAX_SCROLLED_CATEGORIES`; fewer categories with a legend) | yes since the chart lot (category windows, up to 100,000 rows) |
  | Waterfall with a breakdown: categories | the same 1,000 (`MAX_SCROLLED_CATEGORIES`) | yes since the chart lot (windows of steps) |
  | Line and area charts: categories | 400 drawn (no scroll bar: they fit) | yes since the line lot, over a categorical axis (category windows) |
  | Slicers (list, new list, buttons, tiles): items | the snapshot's 1,000 rows (`slicers::MAX_ITEMS`) | yes since the matrix lot, a slicer of one field; a hierarchy slicer's top-level items since the line lot |
  | Gantt: tasks | the engine's 1,000 rows (`GANTT_MAX_ROWS`) | no |
  | HTML viewer (`page.html`): every visual above | the snapshot's rows | no |
- **Done (2026-12-18, matrices, multi-row cards and slicers past the snapshot's rows).** The
  `visual.rows` windows (one mechanism) now serve a matrix with row fields, a multi-row card and a
  slicer of one field (classic list, horizontal tiles, new list, buttons). A matrix's window is a
  range of its body rows: `visual_window` (`crates/engine/src/preview.rs`) reads a matrix's whole
  result (at most `visual_rows::MATRIX_SOURCE_ROWS`, 100,000 data rows, else `unsupported`) and
  `visual_rows::cut_matrix` builds its body rows with the renderer's own
  `bicraft_render::matrix_outline` (the members in the matrix's order, an expanded member's
  subtotal row on top or at the bottom, its children; `tables::outline`, which `matrix_body` uses
  too), then keeps the leaves and subtotal rows of the window's members and of the members above
  its first row, the grand total's levels whole, and says where it is (`data.body`: `rows`,
  `lead`, `count`, `depth`). The renderer drops the `lead` rows, draws the window at its place
  among every body row (`Layout::offset`, `rows`, `further`, as a table's), takes the deepest
  level from the whole matrix (bold levels alike in every window) and its column groups from the
  grand total's levels too (the same columns in every window). The app reads a matrix's body rows
  in windows from its first one when its result has more rows than the snapshot gives
  (`crates/ui/src/visual_rows.rs` `windowed`), a multi-row card's and a slicer's as a table's; the
  status bar says why when a window is refused. A matrix lays out up to 2,000 body rows and 1,008
  members a level (300 and 500 before), a multi-row card 1,000 cards (200 before); a slicer's
  items not read yet and a card not read yet are blank until they come (`slicers::Items`,
  `bodies::Cards`). Tests:
  `a_matrix_of_5000_body_rows_scrolls_to_its_last_row_through_a_window`,
  `a_matrix_windows_subtotal_rows_at_the_bottom_start_on_their_total` (`tables_tests.rs`),
  `a_multi_row_card_of_3000_cards_scrolls_to_its_last_through_a_window`,
  `list_slicers_of_3000_items_scroll_to_their_last_through_a_window`
  (`crates/render/src/tests.rs`), `windows_read_a_matrixs_body_rows_past_the_snapshots`
  (`visual_rows_tests.rs`), `a_matrix_of_5000_body_rows_scrolls_to_its_last_row`,
  `a_multi_row_card_and_a_list_slicer_of_3000_items_scroll_to_their_last`,
  `the_app_holds_one_window_per_visual_however_far_the_reader_scrolls`
  (`visual_rows_ui_tests.rs`).
- **Done (2026-12-18, charts' categories past the snapshot's).** The `visual.rows` windows serve
  column, bar and combo charts and a waterfall with a breakdown. A chart's rows are category ×
  series, so its window is a range of its categories, every series of each: `visual_window`
  reads a chart's whole result (at most `visual_rows::CHART_SOURCE_ROWS`, 100,000 rows, else
  `unsupported`) and `visual_rows::cut_chart` numbers its categories in order of first appearance
  (the renderer's order), keeps the rows of the window's (at most 1,000 categories and 5,000
  rows, the rows the renderer reads), and says where it is (`data.categories`: `all`, `offset`,
  `lead`, `count`, and `series`, the legend's values over the whole result). A waterfall scrolls
  by steps: `offset` and `limit` count its steps, counted per category by the renderer's own
  `bicraft_render::waterfall_steps` (`charts::item_sums`, `item_changes`, shared with
  `waterfall_breakdown`); its window starts on the category that holds step `offset`, gives the
  category before it (its first steps change from it, `lead`) and says where its steps lie
  (`categories.steps`). The renderer places a window's categories at their index among all of
  them (`data::chart_data_of`, `CatWindow`: those not held blank, without values), so the scroll
  bar's range, thumb and accessible value span every category, and takes the legend's series
  from `categories.series`, so the legend, the series' order and their colours are the same in
  every window; a waterfall draws the window's steps after the steps before it
  (`waterfall_chart`, `held`). The value axis spans the categories held (the window's, as it
  spanned the snapshot's before): Microsoft Learn's "Data point limits and strategies by visual
  type" does not say what Desktop's does, and it is not observed. The app reads a chart's
  categories in windows from its first one when its data in the snapshot is truncated
  (`crates/ui/src/visual_rows.rs` `windowed`; a chart sorted by its values counts no rows past
  those given, `total_rows` null), one window per visual of the page shown, a waterfall's
  window held in steps. Charts whose categories are not one to one with the scroll bar's stay on
  the snapshot's categories and the status bar says why: an axis expanded several levels, small
  multiples, a continuous axis (a date or number category whose axis is not set categorical; it
  lays out every category it reads), a waterfall without a breakdown (it fits its categories).
  Learn gives Desktop's windows as 500 categories for column and bar charts and 30 for a
  waterfall with a breakdown, and its series as the top 60; BIcraft reads 1,000 categories (or
  steps) a window and draws 12 series, unchanged by this lot. Tests:
  `a_column_chart_of_5000_categories_scrolls_to_its_last_through_a_window`,
  `a_clustered_bar_chart_of_3000_categories_and_3_series_keeps_its_legend_and_colours_across_windows`,
  `a_waterfalls_breakdown_scrolls_past_1000_categories_through_a_window`
  (`crates/render/src/tests.rs`), `windows_read_a_charts_categories_past_the_snapshots`,
  `windows_read_a_waterfalls_steps_past_the_snapshots`,
  `charts_whose_categories_are_not_one_to_one_are_refused` (`visual_rows_tests.rs`),
  `a_column_chart_of_5000_categories_scrolls_to_its_last_category`,
  `the_app_holds_one_window_per_chart_however_far_the_reader_scrolls`,
  `a_chart_over_a_continuous_axis_says_it_keeps_its_first_categories`
  (`visual_rows_ui_tests.rs`).
- **Done (2026-12-18, line and area charts, hierarchy slicers).** Microsoft Learn's "Data point
  limits and strategies by visual type" (read 2026-12-18, updated 2026-11-27) gives no numbers for
  line and area charts: it refers them to "High-density line sampling in Power BI" (read
  2026-12-18, updated 2026-11-20), whose sampling is for a continuous x-axis only (at most 3,500
  points shown, 60 series; other axes fall back to an older sampling it does not detail), and
  gives a combo chart the column chart's windows of 500 categories; slicers get windows of 200
  values. Neither page says what Desktop does with a line over a categorical axis of many
  categories (not observed: no Desktop in this lot). BIcraft scrolls it as a column chart (its
  choice): line, area, stacked area and 100 % stacked area charts over a categorical axis fit up
  to 400 categories as before (`charts::LINE_CATEGORIES`, `axes::Bands::at_most`, no least
  width), draw more 400 at a time from the reader's first one with the category scroll bar
  (thumb, track, wheel, keys, accessibility tree), read up to 1,000 categories from the snapshot
  (`charts::line_data`; 400 before) and past them the `visual.rows` category windows
  (`visual_rows::category_chart` now lists them), the legend's series and colours the whole
  result's. Over a continuous axis (dates, numbers not set categorical) they keep today's drawing,
  the first 400 categories without a bar, and the engine refuses their windows with the reason,
  said in the status bar. A hierarchy slicer (a slicer of several fields: BIcraft lists its top
  level, its chevrons do not expand, so no expanded level has to stay on the snapshot) reads its
  top-level items through the same windows: `visual_window` cuts its whole result (at most
  100,000 rows) by its first field's values with `cut_chart` (`ChartCut::items`), every row under
  each, and the renderer lists the window's items at their place among all of them
  (`slicers::Items` from `data.categories`); the app reads them from the first one when its data
  in the snapshot is truncated (`visual_rows::by_item`), one window per visual. Tests:
  `a_line_chart_of_5000_categories_scrolls_to_its_last_through_a_window`,
  `a_stacked_area_keeps_its_legend_and_colours_across_windows`,
  `a_line_over_a_date_axis_keeps_its_first_400_categories`,
  `a_hierarchy_slicers_top_level_items_scroll_past_1000_through_a_window`
  (`crates/render/src/tests.rs`), `windows_read_a_line_and_an_areas_categories_past_the_snapshots`,
  `windows_read_a_hierarchy_slicers_top_level_items_past_the_snapshots` (`visual_rows_tests.rs`),
  `a_line_chart_of_5000_categories_scrolls_to_its_last_category`,
  `a_line_over_a_date_axis_keeps_its_drawing_and_says_so`,
  `a_hierarchy_slicer_of_3000_top_level_items_scrolls_to_its_last` (`visual_rows_ui_tests.rs`).
- **Done (2026-12-19, one evaluation per scroll, dropdowns, visual calculations).** Scrolling a
  visual evaluates its result once, not once per window: `visual_window`
  (`crates/engine/src/preview.rs`) cuts every window from the visual's whole result, kept between
  window reads in the evaluation state (`visual_rows::Wholes`: at most 4 results and 400,000 rows
  together, the least recently used going first; a result larger than that alone is not kept).
  Its key is everything the result depends on, from the counters the session's caches already
  use: the data's generation (a refresh), the model's hash (a measure or any model edit), the
  visual's hash (its fields, query, formatting rules, expansion), the filters under the reader's
  state (`filters::collect` on the effective report: report, page and visual filters, slicer
  selections, cross-filters, bookmarks applied), the clock's day; View as and a server's model
  roles evaluate in a state of their own (`preview_rls.rs`), whose kept results are its own. A
  table's, a multi-row card's and a one-field slicer's window is now cut too
  (`visual_rows::cut_rows`, from a result of at most 100,000 rows, `TABLE_SOURCE_ROWS`; a window
  past those of a larger table is evaluated on its own, as before), so their visual calculations
  and "Show value as" are computed over the whole result, then cut: a running sum or a percent of
  the grand total on row 4,000 is the whole table's (a table of more than 100,000 rows with them
  still stops at the snapshot's rows). As a side effect a window's gradient and rule colours are
  scaled over the whole result, as the snapshot's are (they were scaled over the rows from the
  window's on). A dropdown slicer's open list scrolls through every value
  (`crates/ui/src/slicer_dropdown.rs`): it draws only the rows in view, those past the snapshot's
  read through the same windows as a list slicer's (the list's first row in view is the slicer's
  scroll position; the renderer gives the popup the items held with their place, `offset` and
  `all`), and its new search box searches every value: in place, by label, when the snapshot holds
  them all, else through the engine, `visual.rows {search}` (the rows whose first value holds the
  text, case ignored, as the engine writes the value: a date as an ISO date, a number without its
  format; BIcraft's choice), the list then scrolling through the matches. Range, before, after,
  single-value and relative-date modes need no list: range modes and the single-value slider
  already take their ends from the column's whole stored data (`slicer.domain`, `add_domain`,
  `crates/engine/src/snapshot_visual.rs`, not the snapshot's rows), and relative dates read no
  value. A matrix's body rows are laid out once with its result too (`visual_rows::matrix_outline`, kept
  beside it), not once per window. BIcraft's own numbers, measured on one Windows machine (AMD
  Ryzen AI 9 365, test profile without debug information, other builds running; `visual.rows`
  called 20 times at evenly spaced offsets, three runs each, the old code built from the same
  tree): a table of 45,000 rows (N and its sum) took 695 to 801 ms for its 20 windows before and
  45 to 69 ms now (the first window evaluates, the next 19 take under 1 ms each); a matrix of
  45,000 data rows (45 members of 1,000 leaves, with subtotals) 3.6 to 3.7 s before and 0.75 to
  0.79 s now (about 30 ms a window, the cut). 100,000 rows were not measured: BIcraft's
  evaluator refuses more than 50,000 groups of a table loaded from M, before and after this
  change alike. Tests (`visual_rows_tests.rs`):
  `scrolling_through_a_visual_evaluates_its_result_once`,
  `the_results_kept_for_windows_stay_within_their_cap`,
  `a_window_follows_every_change_of_what_its_result_depends_on` (a measure edit, a page filter, a
  slicer selection and its clearing, View as and back), `a_window_follows_a_refresh_of_the_data`,
  `running_sums_and_percents_of_the_total_past_the_snapshot_are_the_whole_tables`,
  `a_slicers_search_reads_every_value`; (`visual_rows_ui_tests.rs`)
  `a_dropdown_slicers_list_scrolls_past_the_snapshots_values`,
  `a_dropdown_slicers_search_reads_every_value`.
- **Done (2026-12-20, past 100,000 rows, the snapshot's matrix, slicers, server readers).** The
  whole results kept for windows are bounded by their memory, not their rows
  (`visual_rows::Wholes`: at most 4 results and 256 MiB together, estimated from their values,
  a matrix's row layout counted with it, the least recently used going first; 400,000 rows
  before), and a table's, a multi-row card's, a slicer's and a matrix's result is evaluated whole
  up to 1,000,000 rows (`TABLE_SOURCE_ROWS`, `MATRIX_SOURCE_ROWS`, the cap of visual calculations'
  rows; 100,000 before). BIcraft's choice, the simplest bound: one result per visual and reader
  state under the same key and eviction as before, so visual calculations and "Show value as"
  are computed over the whole table and cut, and a scroll never evaluates twice; a result larger
  than 256 MiB alone is not kept, its key is remembered (16 at most), and then a table's windows
  are evaluated on their own each (as past 100,000 rows before; a search there is refused as
  unsupported, it would read the first values only) and a matrix's rows past the snapshot's are
  refused as unsupported. A matrix of 150,000 data rows now scrolls to its last row and its
  subtotals; a window past the last row is empty, not an error. The snapshot's own matrix rows
  come from the kept whole result when there is one (`preview::kept_matrix_rows`: the rows of
  `visual.rows`'s first window, cached under its key), so the first screen and the windows agree
  without waiting for a scroll. A list slicer's "Select all" check box is computed over every
  value when a window of them is held (`slicers.rs` `select_all_state`: the selection's own count
  among all the values, inverted or not), no longer over the window's. A dropdown's search past
  the snapshot matches each value's label as the reader sees it (`visual_rows::Labels`: the
  field's format string, the model's culture, a blank as the UI's word, through
  `bicraft_render::value_text`, the renderer's own formatting): "4,999" finds 4999 under `#,0`.
  Under `bicraft-cli serve` a reader's `visual.rows` and `visual.records` read its own view: the
  browser app and the desktop app's remote mode send them as `view.interact {action: "rows" |
  "records"}` to the view's `api/interact` (`bicraft_ui::remote::view_read`), which answers
  without changing or rebroadcasting the view's state; `records_in` now also reads under the
  view's View as, as its snapshot and exports do. The kept results are already per reader state:
  their key holds the filters under the reader's slicers and selections, and View as or a
  server's model roles evaluate in a state of their own. BIcraft's own numbers, measured on one
  Windows machine (AMD Ryzen AI 9 365, test profile without debug information, other builds
  running; three runs; the old code built from the same tree): 20 windows at evenly spaced
  offsets past row 100,000 of a 300,000-row table (N and its sum) took 6.5 to 8.5 s before (each
  window evaluated on its own) and 0.37 to 0.40 s now (the first window evaluates, 0.36 to
  0.39 s, the next 19 are cut). Tests (`visual_rows_tests.rs`):
  `windows_past_100000_rows_are_cut_from_one_evaluation`,
  `running_sums_and_percents_of_the_total_past_100000_rows_are_the_whole_tables`,
  `a_matrix_of_150000_data_rows_scrolls_to_its_last_row`,
  `the_snapshots_matrix_rows_come_from_its_kept_result`,
  `a_slicers_search_matches_its_values_as_the_reader_sees_them`,
  `the_results_kept_for_windows_stay_within_their_cap` (now by bytes);
  `select_all_is_over_every_value_not_the_windows` (`crates/render/src/tests.rs`);
  `a_views_rows_and_records_follow_its_view_as` (`export_data_tests.rs`);
  `readers_read_the_rows_of_their_own_view` (`crates/mcp/tests/http_viewer.rs`).
- **Done (2026-12-20, charts past 100,000 rows and over a continuous axis).** A chart's
  categories are cut from results of up to 1,000,000 rows (`visual_rows::CHART_SOURCE_ROWS`,
  100,000 before), kept for windows under the same 256 MiB as a table's, and the renderer places
  a window among up to 1,000,000 categories (`data::MAX_WINDOWED_CATEGORIES`): a column chart of
  150,000 categories scrolls to its last; a window past the last category is empty. A continuous
  axis (dates, numbers not set categorical) is not scrolled, as in Power BI: a line, area,
  column or combo chart over one draws its whole range from its points reduced for drawing.
  Microsoft Learn's "High-density line sampling in Power BI" (read 2026-12-20, updated
  2026-11-20) gives 3,500 points a visual and the low and high of each bin, series by series;
  where it is silent (how many bins, the ends) BIcraft chose bins of equal numbers of categories
  in the axis' order, as many as 3,500 points allow for every line, the categories holding a
  line's low or high kept with all their rows, and the first and last categories kept
  ([render.md](render.md#continuous-axes-past-their-points-2026-12-20-35)). The engine reduces the
  whole result (`bicraft_render::continuous_keep`, `visual_rows::reduced`): `visual.rows` on
  such a chart answers its whole range (`data.categories.sampled`, every category of the result)
  instead of refusing it, the app reads it at once when the snapshot's rows are truncated, and
  the renderer draws every category of that window (`CatWindow::sampled`, up to 3,500); without
  one it draws every category the snapshot gives (1,000 at most; 400 before). BIcraft's own
  numbers (one Windows machine, AMD Ryzen AI 9 365, test profile without debug information,
  other builds running; three runs) for a line of 1,000,000 points (one
  series, numbers 0 to 999,999): the first draw is the snapshot's, as before (the snapshot 10.0 to
  12.9 s, most of it loading the table from M; drawing its points 10.8 to 13.6 ms for the 400
  drawn before, 11.5 to 16.4 ms for the 1,000 drawn now); the whole range follows, read in 3.0
  to 4.0 s (`visual.rows`: the whole result evaluated and reduced to 3,499 points) and drawn in
  10.5 to 16.4 ms. Before, the whole range was never drawn. Tests:
  `a_chart_of_150000_categories_scrolls_to_its_last_through_a_window`,
  `a_line_over_a_continuous_axis_gives_its_whole_range_reduced` (`visual_rows_tests.rs`),
  `a_line_over_a_continuous_axis_draws_its_whole_range_from_its_reduced_points`
  (`crates/render/src/tests.rs`), `a_line_over_a_date_axis_draws_its_whole_range` (50,000 days),
  `a_column_chart_over_a_number_axis_draws_its_whole_range` (`visual_rows_ui_tests.rs`).
- **Done (2026-12-21, small multiples and expanded axes).** A chart split into small multiples
  scrolls through every multiple: the grid orders them by value (`bicraft_render::multiple_ranks`,
  shared with the engine) and, past the panels it shows (its rows × columns, else up to 36 laid
  out as before), scrolls by rows of panels from the reader's position with a scroll bar at its
  right (`scroll_view` unit `multiples`, `per` the grid's columns: the app's arrows, pages,
  thumb, track and wheel go by rows, `crates/ui/src/visual_scroll.rs`); a panel no longer scrolls
  its own categories. Past the snapshot's rows `visual.rows` cuts windows of multiples from the
  kept whole result (`visual_rows::cut_multiples`, `data.multiples`, every row of each panel, at
  most 5,000 rows a window), which the app reads from 12 multiples above the first in view; the
  app no longer asks again for a window it already read from the same offset (a window cut short
  by its row cap would have been asked for in a loop). Before, the grid drew the first 36
  multiples the snapshot's rows held. A chart whose axis is expanded several levels now reads
  windows of its categories, numbered by their values at every level shown (up to four, as the
  renderer), each with its labels at every level, so a group cut by a window's edge keeps its
  label (the renderer joins the levels' labels); a waterfall expanded several levels is still
  refused. Desktop's grid scroll bar, its step and its default number of panels are not observed
  ([render.md](render.md#small-multiples-and-expanded-axes-past-the-snapshot-2026-12-21-35)).
  Tests: `small_multiples_scroll_through_500_multiples_to_the_last` (`crates/render/src/tests.rs`),
  `windows_read_a_charts_small_multiples_past_the_snapshots` (3,000 multiples),
  `windows_read_an_axis_expanded_two_levels_past_the_snapshots` (`visual_rows_tests.rs`),
  `a_charts_500_small_multiples_scroll_to_the_last` (`visual_rows_ui_tests.rs`).
- **Done (2026-12-21, exports and the HTML viewer).** A visual exported is drawn as on screen,
  from the reader's scroll position ([render.md](render.md#exports-drawn-as-on-screen-2026-12-21-35)):
  `report.render`, `report.export_pdf` and `report.print` take the reader's positions (`scroll`,
  `{visual name: first item}`; the app's Export to PNG, Export to PDF and Print send them, on the
  desktop and as a viewer of a server) and read, for each visual whose result has more rows than
  the snapshot gives, the window the app reads, through `visual.rows`'s own path under the
  export's view (`crates/engine/src/export_windows.rs`), so a chart over a continuous axis draws
  its whole range reduced to at most 3,500 points, a table's, a matrix's and a chart's scroll
  range spans the whole result, and small multiples, tables, matrices and charts scrolled past
  the snapshot's rows show the rows in view. The rule of which visual reads a window and from
  where is one function for the app and the exports (`bicraft_render::further`, moved from
  `crates/ui/src/visual_rows.rs`). `bicraft FILE --render` draws the app's window, which reads
  its windows as the app does (not covered end to end by a test). The HTML viewer (`page.html`): a waterfall breakdown's scroll bar
  takes the renderer's thinner, translucent look under Fluent 2 (`STEP_BAR`) and the plot moves
  right for a first 35° label (`turnedPlotLeft`); small multiples are ordered by value and scroll
  by rows of panels through every multiple (`smallMultiples`, `scBar`'s `per`), reading windows
  past the snapshot's rows through the view's `rows` interaction as the app does. Tests:
  `a_png_export_of_a_line_over_150000_numbers_draws_its_whole_range`,
  `a_pdf_export_of_a_line_over_150000_numbers_draws_its_whole_range`,
  `an_exported_table_keeps_the_readers_scroll_position_past_the_snapshot`
  (`visual_rows_tests.rs`), `a_waterfalls_breakdown_scrolls_over_the_fluent_2_bar`,
  `a_waterfalls_first_turned_label_moves_its_plot_right`,
  `small_multiples_scroll_through_every_multiple`,
  `small_multiples_read_their_window_past_the_snapshot` (`crates/view/tests/page.rs`).
- **Done (2026-12-21, compared with Desktop).** Power BI Desktop 2.161.851.0 drew a synthetic
  report of overflowing visuals (`cargo xtask oracle-gen overflow`, read with
  `oracles/render-oracle/overflow.mjs`; corpus `crates/engine/tests/desktop/overflow_g165.json`,
  docs/render.md "What Desktop drew of overflowing visuals"). Where a reader saw a difference,
  BIcraft now draws as Desktop: a line over a continuous axis keeps 3,500 points per legend
  series whatever its value fields (three value fields kept about 1,166 categories, Desktop
  about 3,477; `sampling::continuous_keep`); under Fluent 2 a column chart shows every text
  category that fits at the least category width before scrolling (one fewer before: 7 where
  Desktop showed 8; `axes::Bands::laid`, `page.html` `mkBands`); line and area charts over a
  categorical axis scroll past the least category width as columns do (they fitted up to 400
  categories; `charts::line_chart`, `page.html` `lineChart`). Seen to agree already: the
  spike and the ends of a reduced line, the value axis spanning every category read (not those
  in view, before and after scrolling), a wide matrix's columns sized to the wider of their
  header and values, and Export to PDF keeping the scroll position of the visual shown (rows
  167 to 176 of a table scrolled there). BIcraft's own choice kept: past the first 1,000 text
  categories, which Desktop alone reads, it reads windows so every category is reachable.
  Tests: `text_categories_scroll_where_desktop_scrolls_them`,
  `a_continuous_line_keeps_about_as_many_points_as_desktop_drew`
  (`crates/engine/tests/report/overflow_g165_tests.rs`; each failed before this change), and
  `a_line_chart_of_5000_categories_scrolls_to_its_last_through_a_window` updated (400 line
  categories no longer fit without a bar).
- **Left.** A chart's result past 1,000,000 rows is refused past the snapshot's
  categories. A table or matrix past 1,000,000 rows, or
  whose result exceeds 256 MiB: a table's windows are then evaluated one by one (its visual
  calculations and "Show value as" stop at the snapshot's rows), a matrix's rows past the
  snapshot's are refused; Desktop reads further rows as it scrolls. Desktop's search box
  in a dropdown is not compared.
  Not compared with Desktop (look, not files or results): the thumb's place once scrolled and
  the wheel's step; Desktop's tooltips over a reduced line; whether Desktop keeps a page's scroll
  positions once the page is left. The 90° category labels Desktop drew are G227.
- **Effort.** M.

### G234. Margins and other row expressions (2026-12-22)

- **Gap.** A `SUMX` whose row expression is not one product (a margin) runs row by row on one thread: 15–34 s at 10 M rows, refused on the canvas; split into exact terms it takes 0.09–0.54 s.
- **Evidence.** Finding 2 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** Iterators (`SUMX`, `AVERAGEX`, `COUNTX`) over sums and differences of whole-number or Currency products are one grouped scan per term, in queries and on the canvas, and are named in the Performance analyzer (a margin by month over 10 M rows: 29–35 ms, 15.2–18.0 s before).
- **Left.** Doubles, division, `VAR` inside the row expression, cells mixing Currency and whole-number rows, and `AVERAGEX` where blanks cannot be decided keep the general path; evaluating any expression by blocks is not started.
- **Effort.** S for sums of exact terms, L for evaluation by blocks.

### G236. Refresh of large text columns (2026-12-22)

- **Gap.** A refresh makes a large text column canonical again at each stage (59–68 s, 35–44 s in a prototype).
- **Evidence.** Finding 4 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** A text column made canonical once stays marked from loading to encoding, for every culture and import trimming; a relationship's unique side is checked on the column's distinct values. Files unchanged byte for byte (refresh of the customer table: 22.3–29.0 s, 46.6–54.4 s before).
- **Left.** Columns read back from storage are not marked, so the writer maps them at each use; `relationship.add` on a CSV table never saved still loads the whole file.
- **Effort.** S.

- **Fixed (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** The text columns of a file in another language than
  English said they followed en-US rules (`ColumnStorage.Locale` 1033): Desktop refused a tr-TR
  file, and regrouped fr-FR and de-DE texts when it refreshed them. They now carry the model
  culture's identifier (`bicraft_locale::lcid`, `Ctx::locale` in `crates/metadata`), and Desktop
  shows the texts, sums and relationships BIcraft shows, before and after its own refresh
  ([formats/vertipaq-system-tables.md](formats/vertipaq-system-tables.md) §5). A file saved by an
  earlier version is corrected by refreshing its tables and saving it.

### G238. Visuals of many cells and detail tables (2026-12-22)

- **Gap.** A visual asks for composite measures cell by cell and is refused past 20,000 combinations or 5 s; detail tables (date, customer, product) are refused though their export writes.
- **Evidence.** Finding 6 and 9 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** Composite measures are computed over all the cells of a grouping at once (`preview_eval_cells.rs`), in queries and visuals, up to 5,000,000 combinations when every value can be (by customer with last year's: 1.1–3.1 s, over 40 s before; the canvas shows what it refused). Tables, multi-row cards and one-field slicers past 2,000,000 groups show their first rows through the export's path and scroll to row 1,000,000.
- **Done (2026-12-23).** `RANKX` over `ALL` of a table or of columns, and `HASONEVALUE` and `SELECTEDVALUE` of a grouping column, are among the values computed over all the cells ([storage-engine.md](storage-engine.md#composite-measures-preview_eval_cellsrs-2026-12-22-g238)).
- **Left.** Cell by cell still: `RANKX` over other tables, iterators over `VALUES` of composites, table functions that read every cell, `SELECTEDVALUE` and `HASONEVALUE` of another column of the grouping's table (a product's category), `TOPN` and `ADDCOLUMNS` over composites, DirectQuery models and aggregation-table hits. Large tables still refused: measure filters, "Show value as", visual calculations, conditional formatting of cells, items with no data, measures only the general evaluator computes, windows past row 1,000,000, a sort by a value past 8,000,000 groups. A table by 2,000,000 customers is too large to keep, so each window is evaluated again (3.6–13.1 s).
- **Effort.** M.

### G239. A filter over the fact table (2026-12-22)

- **Gap.** `FILTER` over the fact table as a filter argument became a list of rows, hashed for each cell (1.9–6.1 s where the column form takes 0.04–0.10 s).
- **Evidence.** Finding 7 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Done (2026-12-23).** The filter keeps the filters that select the rows instead of the rows
  (`crates/engine/src/preview_eval_factrows.rs`; [storage-engine.md](storage-engine.md#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239)):
  by month over 10 M rows, 8.5–9.0 s → 0.04–0.06 s, same answers
  ([benchmarks.md](benchmarks.md#filters-over-the-fact-table-2026-12-23)).
- **Left.** These still make a list of rows for each cell: a measure or `CALCULATE` in the condition;
  a condition over several columns with a value of the filter context (`Sales[Amount] > MAX(…) &&`
  alone is one column, and is done; `Sales[Amount] * Sales[Qty] > MAX(…)` is not); a table variable
  evaluated before its use (`VAR f = FILTER(Sales, …) RETURN CALCULATE([M], f)`); a table at the one
  side of a relationship (order headers with lines). A condition with `||` over two columns takes
  0.6–0.9 s: its mask is made for 10 M rows, on one thread.
- **Effort.** S to M each.

### G256. Right-to-left reports (2026-12-22)

- **Gap.** Arabic, Hebrew, Persian and Urdu readers expect the first column of a table at the right, legends and axes mirrored and texts from right to left. Power BI Desktop has no such setting (its users ask for it on the public forums), and BIcraft has none either.
- **Want.**
  - A direction on a page or a visual (`auto` from the report's language, left to right, right to left), drawn by BIcraft everywhere: tables and matrices (columns, row headers and hierarchy at the right, scroll from the right), slicers, cards, titles, legends, category and value axes, tooltips, the export to PDF, the reader's and embedded views.
  - **Kept in Power BI Desktop.** Desktop does not know the direction, so BIcraft writes the file already turned, with settings Desktop has: fields of a table in the opposite order, alignments, legend and axis sides, an inverted axis range, visuals mirrored on the page. The file also holds, in an annotation Desktop keeps, that it was turned and what the author's order was, so that BIcraft reads back the author's report and turning twice changes nothing. An edit made in Desktop in between is kept.
  - What Desktop cannot show turned (a matrix's row headers stay at the left, for one, to be checked) is listed to the author when the file is written, visual by visual, never passed over in silence.
  - A command and its button turn an existing left-to-right report, as one undo step.
- **Depends on.** Shaping of Arabic and Hebrew text (G43).
- **To observe in Desktop** (black box, synthetic files): which settings invert each chart's axis, whether an annotation on a visual and on a page survives a save, how a mixed text is drawn.

- **Effort.** L.

## P3

### G29. Viewer interactivity — first lot done, aligned on the interaction oracle

- **Status.** Done on 2026-10-23 (M8.3, branch `feat/viewer-interactive`): `bicraft-cli view` is a
  report reader. Slicer clicks (list, dropdown, tiles, list and button slicers, range, relative
  date, text), synced slicers, cross-filtering and highlighting on data points (bars, columns,
  combo columns, line points, pie and donut slices, funnel stages, treemap tiles, table rows) with
  Ctrl+click and the page's `visualInteractions`, tooltips, page navigation (tabs,
  `pageNavigator`, `PageNavigation` and `Back` buttons), "Apply all slicers" (pending selections)
  and "Clear all slicers". The state lives in the session (`view.interact`, `view.interactions`),
  never in the files; the data are recomputed by BIcraft's evaluator ([view-snapshot.md](view-snapshot.md),
  "Interactions").
- **Checked** against the Desktop 2.159 interaction oracle ([interaction-oracle.md](interaction-oracle.md)):
  the 20 click states played on `view.interact` give 180 / 180 visuals and 12 / 12 slicer tick
  sets identical to Desktop (highlighted values included); the 19 file states 171 / 171
  (`cargo test -p xtask interaction`, floors 180, 12 and 171). The oracle corrected the first
  lot's assumptions: the default interaction is a highlight on visuals that can highlight
  (the types of the highlight probe, interaction-oracle.md), a filter elsewhere (`DataFilter`, `HighlightFilter`, `NoFilter` as
  Desktop names them); a click on a synced slicer reaches its copies; a selected value the other
  filters leave out stays listed and ticked.
- **What is left.**
  - A highlight is computed by a second evaluation of the visual, joined on the grouping values.
    Desktop asks for both in one query (`IGNORE(CALCULATE(m, KEEPFILTERS(<selection>)))`); the DAX
    evaluator now takes `IGNORE`, but visuals are evaluated by the visual evaluator, not as DAX
    queries, and its full values stay cached across clicks (only the highlighted part is computed
    at each click). Assessed 2026-12-02 and left: one evaluation would mean carrying two filter
    contexts per group through the visual evaluator's storage-engine paths and its caches, for
    no answer that differs.
  - Drawing of highlights **checked against Power BI Desktop 2.161.851.0 (Store) on
    2026-12-18** ([render.md](render.md#highlights-in-ribbon-charts-combo-lines-and-pies)): the
    pie's highlighted share of the slice's area was already Desktop's; its labels now show the
    highlighted value and its share of the whole pie, `(0%)` alone on a slice with nothing
    highlighted; a ribbon chart's segments fade with their highlighted part opaque from the axis
    side, its ribbons joining only highlighted parts of consecutive columns; a combo's lines are
    drawn through the highlighted values only, over the blanks
    (`highlighted_ribbons_combo_lines_and_pie_labels_draw_as_desktop`). Left: Q&A visuals
    (decomposition trees: G34); the combo's secondary ticks under a highlight differ
    ([G196](#g196-highlight-drawing-label-units-and-axes-2026-12-18); the pie labels' display
    unit and the ribbon chart's value axis are Desktop's since 2026-12-19).
  - A selection of several points over columns of several tables (2026-12-01): besides one `In`
    per table, the filter holds one `In` over the points' whole tuples, which the evaluator
    applies on each table whose many-to-one relationships reach all those tables
    (`preview_eval.rs` `cross_filters`), so a card or a highlighted chart sees exactly the
    clicked combinations (BIcraft's reading of a filter table over columns of several tables,
    view-snapshot.md "Interactions"). Since 2026-12-02, with no such table, each table is filtered
    by the tuples' part over the columns its relationships reach (the expanded-table rule:
    `preview_eval_cross.rs`, `projection_filters`), so a fact table under two of three clicked
    tables keeps exactly the clicked pairs (test
    `points_over_tables_no_one_table_reaches_keep_each_tables_part_of_the_tuples`). **Checked
    against Power BI Desktop 2.161.851.0 (Store) on 2026-12-18**: Ctrl+click on table rows over
    Product, Region and Channel, which no table reaches together, kept each fact's part of the
    tuples (Sales 1 312 and Budget 312, not 3 333 and 333), in cards, filtered tables and
    highlighted charts alike, and BIcraft shows the same values
    ([interaction-oracle.md](interaction-oracle.md#selections-over-several-tables-points-without-data-bookmarks-groups),
    `points_over_tables_no_one_table_reaches_as_desktop_shows_them`).
  - Points in matrices (value cells: row and column members), scatter charts (the row's grouping
    columns), waterfall steps (the category; the total is none) and small-multiple panels (the
    panel's value added) since 2026-12-01, in the app and both viewers: clicked, Ctrl+clicked,
    faded when left out (matrix cells under the white veil), and a highlighted small-multiple
    chart draws each panel's own highlighted part. As targets, matrices, scatter and waterfall
    charts stay filtered (Desktop 2.160's highlight probe).
    Since 2026-12-02 a matrix row header is a point
    (its member's path; the right click still opens its menu; the hit's menu carries the
    `select` action the app sends on a click, the HTML viewer draws a hit under its +/- button),
    a multi-row card's card is a point (its grouping columns) and a new card's category row too
    (each value tile naming its measure), faded under the white veil when left out (tests
    `matrix_row_headers_select_their_member`, `multi_row_and_categorized_new_cards_select_and_fade`,
    `a_click_on_a_matrix_row_header_selects_its_member`). Classic cards and gauges show one
    value with no grouping column, so they have no point to select, and a KPI's trend axis is
    drawn as a backdrop, not as points: Desktop 2.161.851.0 (2026-12-18) selected, dimmed and
    filtered nothing on a click on a card's value, a gauge's arc or a KPI's trend area, and such a
    click left another visual's selection in place, as BIcraft does
    (`cards_gauges_and_kpis_select_nothing_as_in_desktop`). Ribbon
    charts select their segments since 2026-11-20. Drill, matrix expand and collapse,
    drillthrough and report-page tooltips are done since 2026-11-06 (G51); bookmarks are applied
    by the readers since 2026-11-18 (G55).
  - Hierarchy slicers select on their first column; `strictSingleSelect` / `singleSelect` are
    not in the oracle corpus (kept from the format pane's names).
  - `mcp --view` is a report reader since 2026-12-01: its idle hook (now given the session to
    change) stays armed and answers the page's clicks with `view.interact` between tool calls,
    one at a time with them (`apps/bicraft-cli/src/view_cmd.rs`, docs/mcp.md); `--read-only`
    turns it off.
  - Edit interactions (2026-11-06, G47): the rules are edited in the app's mode, and the report
    setting `defaultFilterActionIsDataFilter` is honoured (no oracle state records it yet; the
    viewer's rule: a selection filters the visuals that could highlight unless their rule says
    `HighlightFilter`, which now highlights explicitly).
  - BIcraft's ten visuals (2026-11-24): done in the app and the viewer, both directions. Their
    layouts record which rows each mark stands for, as their TypeScript runtime does
    (`bicraft_render::own_hits`): a click sends `select {point, points?}` (a histogram bin, a
    Sankey node or a Venn set selects every point it covers), Ctrl adds, the same click or the
    background clears, the points left out are drawn at 40 %, hovering shows the visual's
    tooltip rows. A selection elsewhere highlights the nine with a measure field since
    2026-11-24 (G114, `supportsHighlight`); slicers filter them.
    The app walks a visual's points from the keyboard (Ctrl+Right, arrows, Enter or Space,
    Ctrl+Space, Escape; `crates/ui/src/point_keys.rs`, for every visual with data points). A
    data-point selection is captured in bookmarks as the container's `highlight` (public
    bookmark schema 2.1.0) and restored by `bookmark.apply` and the readers. Since 2026-12-18 it
    has the shape Desktop 2.161.851.0 wrote for the same selections (a chart's point one key per
    column, a table row one `And` scope under its first column, the visual's measures as
    `metadata`, `filterExpressionMetadata`), and the readers read both scopes
    (`a_bookmark_holds_a_selection_as_desktop_writes_it`). The viewer's page
    draws them from the publisher's `drawing` (view-snapshot.md "BIcraft visuals"). Since
    2026-11-24 See records on a mark of several points lists the rows of every point (the hit's
    `points` reach `visual.records`, a `UNION` of one `CALCULATETABLE` per point), and the org
    chart's collapse buttons are hit regions (`view.interact` `tree_toggle`: the app saves it
    with `visual.toggle_node`, a reader keeps it in the view state). Since 2026-12-18, checked
    against Desktop 2.161.851.0 ([interaction-oracle.md](interaction-oracle.md#matrix-cells-scatter-points-bookmark-options)):
    a matrix cell's `highlight` names only the clicked cell's measure in `metadata` (the click
    sends it, `view.interact select` `measure`), a scatter point's one key per grouping column,
    `valueMap` holds numbers and dates as text (the model culture's general date pattern), the
    bookmark's `explorationState.version` is `1.3` with a selection or drill and `1.0` without,
    `options` holds `targetVisualNames` (the selection's visual, or the visuals given) and only
    the suppress flags set (not Desktop's `preserveNewVisualVisibility`, which bookmark schema
    2.1.0 does not define; Desktop wrote it with schema 2.3.0, which Microsoft has not published:
    on 2026-12-18 the json-schemas repository's `main` and `live` branches held bookmark schemas
    up to 2.1.0 and the 2.2.0 and 2.3.0 schema URLs answered 404, so BIcraft keeps writing 2.1.0,
    the latest it can validate, reads Desktop's 2.3.0 bookmarks and validates them against 2.1.0,
    the newest vendored minor), and a bookmark of some visuals
    keeps every visual's state (`matrix_cells_scatter_points_and_table_rows_bookmark_as_desktop_writes_them`,
    `desktops_bookmarks_of_cells_points_and_rows_select_them_again`). Left: Ctrl+click on cells of
    two measures and a matrix row header's `metadata` not observed; a mark selects at most 1,000
    points; the viewer's
    image is redrawn by the publisher at each snapshot (64 visuals at most) and its hover is
    not drawn there.
- **Where.** `crates/engine/src/interact.rs`, `crates/view` (`POST /api/interact`, page),
  `crates/render/src/hits.rs` (the app's hit map), `apps/bicraft-cli/src/view_cmd.rs`,
  `xtask/src/oracles/interactions_tests.rs`.
- **Effort.** M for what is left.
- **Depends on.** `IGNORE` in the DAX evaluator, for the one-query highlight.

### G31. DAX evaluation speed on large models — fixed for the bench, next steps open

- **Status.** On 2026-10-24 (branch `feat/storage-engine`): a storage engine under the DAX
  evaluator (`docs/storage-engine.md`), checked on the engine bench (`docs/benchmarks.md`):
  22/22 queries identical to Desktop 2.159 from 10 k to 100 M rows, none refused, in each
  regime.
- **What.** The evaluator scanned the whole fact for each cell (cells × rows), refused work over
  20 billion row visits or 2 million groupings, decoded every column to one code per row, and
  refused backups over 1 GiB with a misleading message ("file access is disabled").
- **Left.** The grouped scans at 100 M (cold Q04, Q05) are the bare engine's slowest. Very high-cardinality
  groupings (one row per customer, Q17) build one row per group in the formula engine (time and
  memory). Result serialization costs about 4 ms per 1,000 rows. Data beyond RAM (decompressed
  backup held whole). BIcraft's own data snapshot (`model.refresh`) is still in row form.
  Next steps, in order (`ROADMAP.md`, "Storage engine: next steps"): automatic aggregations
  derived from the report (to become G32), halving BIcraft's times (profiling first), beyond RAM.
- **2026-11-19, column-store techniques** (`docs/storage-engine.md`, "Column-store techniques"):
  reused radix buffers, segment skipping for any id range with zone maps, predicate order with
  an early exit, and a parallel top-k for `TOPN` landed (measured at 10 M rows: ×1.2 to ×2.3
  on the cases they target, Q17 warm ×1.25); a parallel merge by group ranges measured no gain
  and was dropped. Not yet measured at 100 M or on Linux; columns read on demand have no zone
  map.
- **2026-12-01, result serialization** (branch `perf/g31-g32`, `docs/mcp.md` "Errors",
  `docs/benchmarks.md` "MCP replies in compact form"): a tool result's text content is the same
  compact JSON as its `structuredContent`, serialized once and escaped in one pass, instead of
  an indented copy. Q05's reply (2,000 rows) is 313 KiB instead of 428 KiB; measured at 10 M
  rows (3 alternating rounds), Q05 warm 7.9 → 6.5 ms and Q13 warm 3.1 → 2.4 ms without
  aggregations, Q05 warm 7.2 → 5.6 ms with them; the grouped scans themselves unchanged (Q17
  warm 33.9 against 34.3 ms). Not halved: about 2 ms of Q05's 6.5 ms is the evaluation, the
  rest building, sending and reading back rows written as objects keyed by column name, which
  a client reads as it is (a change of that shape would be a change of the reply's format).
- **2026-12-01, the 100 M tier rebuilt** (G50 lifted the 16,777,216-row cap that had stopped
  BIcraft from building it). `engine-bench gen --rows 100000000`, then BIcraft's import (182 s,
  10.69 GB peak), then the 22 queries once without aggregations on a shared machine
  ([benchmarks.md](benchmarks.md), *Tables over 16.7 M rows*): `file.open` 0.48 s, start 0.63 s,
  cold 34.6 ms, warm 0.61 ms (medians), peak 4.71 GB; Q17 cold 1,075 ms, warm 327 ms. The file is
  BIcraft-encoded and the answers were not compared with reference results; the quiet-machine
  rounds with aggregations were not run.
- **Left (2026-12-01).** Halving the bench's times is not reached. Q17 (one group per customer)
  is spent in the grouped scan and the top-k (34 ms warm, 88 ms cold at 10 M); the reply's rows
  as objects; data beyond RAM; the 100 M tier measured once only, without aggregations, on a
  shared machine and not against reference results.
- **2026-12-10, one group per customer** (branch `perf/g31-q17`, `docs/storage-engine.md` "One
  group per customer", `docs/benchmarks.md` "One group per customer"): a `TOPN` over
  `SUMMARIZECOLUMNS` whose first key is a sum, an average or a row count reads each group's
  value from the scans' sums and counts in two passes on the scan threads and builds only the
  candidates' values (`VecPlan::quick`, `quick_top`); a value-encoded column summed by more than
  65,536 groups sums its data ids through the radix partitions (`scan_groups_ids_within`,
  `IdSums`). Measured at 10 M rows (indicative, 3 alternating rounds, 22/22 the reference
  answers): Q17 warm 26.9 → 9.4 ms, cold 87.3 → 69.9 ms; the medians of the 22 queries
  unchanged (cold 3.10 → 3.00 ms). Reply rows: about 2 ms per 1,000 rows from the engine's
  answer to the client's parsed reply (Q05), so the rows stay objects keyed by column name.
- **Left (2026-12-10).** Q17 cold is now mostly its grouped scan of a million customers (about
  60 ms at 10 M rows); data beyond RAM; the 100 M tier measured once only (not run again here),
  without aggregations, on a shared machine and not against reference results.
- **Effort.** M (what is left).
- **Depends on.** Nothing.

### G32. Report-derived aggregations — done for the bench, some cases left to the fact

- **Status.** On 2026-10-24 (branch `feat/report-aggregations`, `docs/storage-engine.md`
  "Aggregations"): the report's visuals, filters (all levels), slicers and measures (with their
  dependency closure) give each visual's grain; a size rule (facts of 100,000 rows or more; each
  aggregation at most a tenth of the fact, all of them at most a quarter, at most 8) and a greedy
  choice by rows saved pick a small hierarchy of aggregations; every grouped scan of the storage
  engine is answered by the smallest one that covers it exactly (bitmaps and grouping code tables
  constant on its classes, a derivable aggregation), else by the fact. They are built in memory
  only (never written), by a background job that starts after the answer is sent and works while
  the session is idle, and dropped with any change of data, model or report. Tests: derivation,
  exactness on the bench's shapes, a random differential test against the fact (4,000 queries,
  cold and warm), one invalidation test per change (data, measure, column, relationship, report
  visual and filter), the background job (first query from the fact, later ones from the
  aggregations, a stale job dropped), and the oracles with aggregations forced
  (`BICRAFT_AGG_SYNC=1 BICRAFT_AGG_MIN_ROWS=0`: interaction oracle 438/438, 171/171, 180/180).
- **Measured** (`docs/benchmarks.md`, "With and without report-derived aggregations"): the cold
  median is about 2 times as fast with them at 1 M, 4 times at 10 M and 9 times at 50 M and
  100 M; start and warm unchanged (within run-to-run noise); aggregations 14–18 % of the fact's
  rows. A real project (local only, small
  fact, aggregations forced): every visual's data identical with and without.
- **2026-12-01** (branch `perf/g31-g32`, `docs/storage-engine.md` "Aggregations" and "Kept
  between sessions"): distinct counts of a fact column under filters or groupings on other
  tables are answered from per-row bitmaps of the column's codes (`DISTINCTCOUNT`, a PBIR
  `Count`, `COUNTROWS(SUMMARIZECOLUMNS(T[c], "n", …))` under `CALCULATETABLE` filters); sums are
  kept in 64 bits when they fit and counts only when they differ (half the memory); the plan
  keeps to a byte budget (1 GiB, or a quarter of the session's memory budget), so the job and
  `dax.aggregations {build}` build the same plan; the aggregations are kept between sessions in
  a per-user cache folder, keyed by the data's identity, the model's structure and BIcraft's
  version, read back as hostile input (`BICRAFT_AGG_CACHE`, `BICRAFT_AGG_CACHE_MAX_MB`); a
  successful `model.refresh` starts their jobs at once (`BICRAFT_AGG_EAGER=0` turns it off).
  Measured at 10 M (`docs/benchmarks.md`, "Distinct counts, compact and kept aggregations"):
  98 of 98 scans answered (90 before), memory 69.6 MB (139.3 MB), Q07 cold 41.0 → 3.0 ms, Q18
  16.5 → 2.6 ms, a second session reads them back (1.2–1.5 s) instead of building (2.5 s).
  Tests: off and on equal for the distinct shapes, kept files reused, a damaged or truncated
  file and another identity or structure rebuilt, the eager job after a refresh.
- **2026-12-02** (branch `perf/g32-more-aggs`, `docs/storage-engine.md` "Aggregations"):
  real-number `SUM` and `AVERAGE`, and `MEDIAN`, `STDEV.S/P`, `VAR.S/P`, are answered from
  rows per code kept per aggregation row (for spread columns read from `MEDIAN`, `STDEV`, `VAR`
  and PBIR `Median`, `StandardDeviation`, `Variance`, and for real-number value columns), only
  where the scan itself computes them from a histogram: the grouped histogram is then the
  scan's, and every value the same bits. A distinct count reached through a measure in
  `COUNTROWS(SUMMARIZECOLUMNS(T[g], "n", SUM(T[s])))` over a column `s` with blank values (the
  groups whose sum is blank are not counted) is answered from bitmaps kept over the rows where
  `s` is not blank (a measure whose item counts rows was already answered). The kept-file format
  carries both (version 2). Tests: randomized groupings, filters and data, with and without
  aggregations, cold and warm (36 queries over 3 random models: identical, more than half
  answered), a column of many real values left to the fact, the distinct counts through a
  measure, kept files read back with both. Measured at 10 M (`docs/benchmarks.md`, "Spread
  measures from aggregations"): `MEDIAN`, `STDEV`, `VAR` of the quantity by region, by category
  × year and under a category filter, cold 6–22 ms without aggregations, under 1 ms with them
  (shared machine).
- **Left.** Not measured at 100 M since the byte budget (the 2026-10-24 plan took 1.3 GB there,
  so the budget may now drop an aggregation at that size): the 100 M tier, buildable again since G50 lifted the 16,777,216-row cap (2026-12-01), has not been measured with aggregations.
  Real-number sums the scan computes in row order (compensated sums, a column of many values
  under a grouping: groups × codes over 2^22) stay on the fact by design: no per-row summary
  gives the same bits (`docs/storage-engine.md`, "What stays on the fact, and why"); so do
  `MEDIAN`, `STDEV`, `VAR` of such columns (the scan has no histogram for them either). Rows per
  code are built only from a dense histogram of the finest grain (groups × codes ≤ 2^22).
  Without aggregations, the grouped scans at 100 M (Q04 cold) stay the bare engine's slowest.
  Not run on Linux.
- **Effort.** S–M (what is left).
- **Depends on.** G31.

### G33. Key influencers visual — placeholder and opt-in estimate (2026-11-04)

- **What.** Power BI computes `keyDriversVisual` with its own models, which are not public and
  are not reproduced. BIcraft draws a placeholder laid out like Desktop's visual by default. On
  request (`key_influencers: "estimate"`) it draws its own badged estimate: Welch t-tests, slopes,
  equal-count bins and a regression tree ([key-influencers.md](key-influencers.md)).
- **Done (2026-12-02, branch `feat/g33-g56-g62`).** BIcraft's reading, documented in
  [key-influencers.md](key-influencers.md): a measure (or summarized column) in Explain by is
  evaluated per Expand by row and analysed as a numeric field (slope and bins, or bins for a
  class); for a categorical target, Expand by sets the rows at which those measures are
  evaluated, joined with the class counts so each row of the target's table counts once (without
  Expand by a measure is named in `notes`, not analysed). `view.interact`
  `key_influencers_select {page, visual, index}` drills into an influencer: its row highlighted,
  its detail card drawn, a click on a row sends it (snapshot `key_influencers.selected`, per
  viewer, cleared by reset). The visual's More options menu has Show BIcraft's estimate (EN, FR),
  checked while on, sending `view.interact` `key_influencers`. Tests (each seen failing first):
  engine `measures_in_explain_by_are_evaluated_per_expand_by_row`,
  `the_reader_drills_into_an_influencer`; render `a_click_on_an_influencer_drills_into_it`;
  kittest `more_options_toggles_the_key_influencers_estimate`.
- **What is left.** Counts and sorting by count. Measures in Explain by without Expand by (Desktop
  evaluates them at its own level; not reproduced). A pixel-level comparison of the layout and of
  the drill with Desktop (the layout copies one capture: formats/key-influencers-bb.md).
- **Keyboard (2026-12-02, branch `feat/g118-g33`).** In the egui app each influencer row of the
  estimate is a button over the drawn page (`crates/ui/src/decomp_ui.rs`, with the decomposition
  tree's controls): named by the text it shows (`Region is North`), selected while it is the one
  drilled into, reached with Tab, Enter or Space sending `key_influencers_select`, the status bar
  (a polite live region) saying "Influencer shown: …" ("Influenceur affiché"). Kittest
  `influencer_rows_are_focusable_buttons_named_by_their_text`, seen failing first. The live
  viewer's `page.html` does not draw key influencers (it gets drawings only for BIcraft's own
  visuals), so nothing changed there.
- **Effort.** S–M.
### G34. Decomposition trees — first lot done

- **Status.** On 2026-11-04 (branch `feat/decomposition-tree`): the snapshot evaluates a
  `decompositionTreeVisual` level by level from its saved expansion state (pinned levels, the
  selected path, "High value" / "Low value" levels chosen again for the current path, relative
  AI mode, sorting, blanks, filters and slicers; `data.decomp`, docs/view-snapshot.md), the
  renderer draws it with Desktop 2.159's geometry and options (docs/render.md, "Decomposition
  tree"), and the hit map selects (cross-filter), moves the path, expands (popup) and removes
  levels through `view.interact` (`decomp_path`, `decomp_expand`, `decomp_collapse`; reader
  state only). Checked against the decomposition tree oracle (23 trees recorded in Desktop,
  `cargo test -p xtask decomp`).
- **Second lot.** On 2026-11-26 (branch `feat/g34-decomp-tree`, docs/render.md "Scrolling and
  Collapse"): the egui UI's "+" opens an "Expand by" popup ("High value", "Low value", the fields
  left) that sends `decomp_expand`; the "+", the header crosses and the scroll arrows are
  labelled buttons over the page, reached with Tab (the popup's first item focused, Escape
  closes it). The scroll arrows are clickable: `view.interact` `decomp_scroll {level, start}`
  moves a level's window by one window, `decomp_scroll {shift}` scrolls a tree wider than the
  visual by one level (arrows on the cut sides; BIcraft's own steps, Desktop's not recorded);
  `tree.defaultClickAction: toggle` collapses the tree under an intermediate path member, as the
  public theme schema describes it.
- **Desktop details.** On 2026-12-17 (branch `fix/g146-g34-desktop-details`,
  [render.md](render.md#decomposition-tree-2026-11-04), "Negative bars, axis range, tooltips"):
  fourteen trees of ours read in Desktop 2.161.732.0 (X01–X14,
  [formats/decomposition-tree-bb.md](formats/decomposition-tree-bb.md#tests)). Drawn since:
  negative bars from the middle of the bar in #12239E, `axisStart`/`axisEnd`, the Tooltips
  fields in a bar's tooltip (evaluated per member, `preview_decomp::tooltip_fields`). Already
  matching and now tested on the recorded values: the window of a long level with no selected
  member (eleven more cases) and the scroll step (a full window per click, twenty clicks).
  Observed: `positiveBarColor` colours the root too; a `dataBarColor` from a measure leaves the
  default colour, as BIcraft draws it. Tests: `decomposition_bars_take_desktops_negatives_and_axis_range`,
  `decomposition_levels_open_and_scroll_as_desktop`, `decomposition_bar_tooltips_list_the_tooltip_fields`
  (bicraft-render), `tooltip_fields_are_evaluated_per_member` (xtask).
- **2.161 geometry.** On 2026-12-17 (branch `fix/g146-g34-desktop-rest`,
  [render.md](render.md#decomposition-tree-2026-11-04), "2.161 geometry, windows, measure
  colours"): D01–D23 recorded again on Desktop 2.161.732.0 with ten new trees (D24–D33), in
  `testsupport/decomp_oracle/corpus.json` (the 2.159.1231.0 recording kept as
  `corpus-2.159.json`, its values still compared). Drawn since: 2.161's geometry (10 px bars
  62 px apart, the bar area, the minimum layout height, the headers 9.8 px lower, the scroll
  arrows 27 px above and 60 px below), the window of a long level ending at the tenth member
  (15 to 42 members), an axis range's bars from zero, a measure on `positiveBarColor` evaluated
  at the total (`bound_values::Slot::DecompBarColor`). Observed and matching: parent and root
  scaling under a negative level, column tooltip fields per member, the down arrow under the
  visual's edge at 300 px. Tests: `trees_match_desktop` (now the 2.161 corpus with arrows),
  `trees_keep_the_2159_values`, `column_tooltip_fields_are_evaluated_per_member`,
  `a_measure_bar_colour_is_taken_at_the_total` (xtask), `decomposition_levels_open_on_desktops_window`
  (bicraft-render).
- **Tooltip names.** On 2026-12-17 (branch `fix/g146-g34-desktop-third`, Desktop 2.161.732.0,
  French UI, a synthetic report of ours): a text column's Min and Max read "Premier Product" and
  "Dernier Product" in a tooltip, both counts "Nombre de Product"; a number column's "Min de Qty",
  "Max de Qty", "Nombre de Qty". BIcraft names a text column's Min and Max "First …" and "Last …"
  (French "Premier …", "Dernier …"), the column's type read from the model in the snapshot
  (`ui_lang::UiLanguage::aggregation`; `a_text_columns_min_and_max_are_its_first_and_last`,
  bicraft-engine, red without it: "Min of Category").
- **Wide trees.** On 2026-12-17 (same branch and Desktop): seven trees of ours saved with two to
  five expanded levels, 300 to 1,000 px wide (W01–W07, generated for that reading, not
  committed), opened from the file. Desktop lays every level out at its usual pitch (185.25 px)
  whatever the visual's width and cuts the tree at the visual's right edge; it draws no scroll bar
  or arrow for it, no part of the visual overflows, and neither a sideways wheel nor Shift+wheel
  over the tree moved it. BIcraft clips the same way (D21); its sideways arrows are its own reader
  control.
- **Left.** The live viewer's `page.html` still shows a labelled box: not planned, page.html is
  being retired for the egui UI (docs/webui.md), which draws the tree. Not observed: whether
  Desktop pans a wide tree when a level is added by hand (the reading opened saved trees only); a
  highlighted tree's blank first-level member shares the root's highlight key.
- **Effort.** S (what is left).

### G39. UI control channel (M11.6) — done, on `bicraft-cli serve` too

- **Status.** On 2026-11-05 (branch `feat/m11-control`): agents drive the running app and take
  screenshots through an opt-in channel, the same methods on the desktop
  (`bicraft --control PORT`: JSON lines on loopback, a random token per launch in an
  owner-only file) and in the browser (`bicraft-cli view --control`: the server relays requests to
  the app page over an event stream). Requests run between frames through the code a click runs
  (`crates/ui/src/control.rs`); screenshots are egui's screenshot command. `bicraft-cli ui` is the
  client ([desktop.md](desktop.md), [webui.md](webui.md)).
- **Serve relay.** On 2026-11-05 (branch `feat/control-serve`): `bicraft-cli serve --viewer-control`
  relays the same methods to each workspace's app pages (`crates/mcp/src/http/viewer.rs` on the
  shared `bicraft_view::control::Relay`), behind the server's authentication: an editor
  credential plus the control token (`X-Bicraft-Control`), browsers refused; a request reaches
  only the caller's own pages, by default the last connected, by page view, or by document view
  (its file's tab first); `GET …/api/control` lists the caller's views; the server's caps apply.
  `bicraft-cli ui --serve | --url` is the client ([web-deployment.md](web-deployment.md), "UI
  control channel"). The Windows token file now has an explicit owner-only access list
  (`icacls`, before the token is written: the workspace forbids `unsafe`, so no Win32 call).
  Headless Firefox drove both `bicraft-cli view --control` and `bicraft-cli serve --viewer-control`
  through `bicraft-cli ui` (`apps/bicraft-cli/tests/browser_control.rs`, ignored by default:
  [webui.md](webui.md)), screenshots included.
- **Headless render.** On 2026-11-26 (branch `feat/g39-headless-render`):
  `bicraft FILE --render OUT.png [--size WxH] [--scale N] [--set JSON]` draws the whole
  window with no window, GPU or display. The app runs offscreen (`crates/ui/src/offscreen.rs`)
  and is driven by the channel's own `ui.wait`, `ui.set` and `ui.screenshot`; the screenshot is
  egui's triangles filled on the CPU, the same bytes on every run (tested,
  `apps/bicraft-desktop/src/tests/headless_tests.rs`, no `gpu-tests`; [desktop.md](desktop.md),
  "Headless render"). Not compared pixel by pixel with a wgpu screenshot.
- **Left.** No synthetic pointer or key
  input on purpose: requests name commands, tabs, pages and visuals; a click on a slicer item or
  a data point goes through `command view.interact`. The headless render is the desktop
  binary's (`bicraft-cli ui` has no `render` of its own; the browser app has none). The browser test needs Firefox and an embedded bundle, so it is not in CI.
  An agent addresses a document view by the id `server.views` lists; the window's own
  `ui.inspect` does not show view ids.
- **Deployment.** On 2026-11-05 (branch `chore/deploy-followups`): the chart's
  `viewer.control.*` and the controller's `workspaces.pod.viewerControl` pass `--viewer-control`
  with the token from a Secret (`BICRAFT_VIEWER_CONTROL_TOKEN`; the chart refuses it without the
  Secret or the viewer); the gateway forwards `X-Bicraft-Control` and the per-view routes as they
  are (tested); `/metrics` counts the relay's requests and errors
  (`bicraft_control_requests_total`, `bicraft_control_request_errors_total`). Not run in a cluster
  in this lot (`deploy controller-smoke` does not drive the channel).
- **Effort.** Done.

### G42. Report metadata as fields (last refresh, INFO functions) — done, not measured in Desktop

- **Status.** On 2026-11-05 (branch `feat/refresh-metadata-fields`): the DAX evaluator runs
  `INFO.TABLES`, `INFO.PARTITIONS`, `INFO.MODEL`, `INFO.COLUMNS`, `INFO.MEASURES`,
  `INFO.RELATIONSHIPS` and the four `INFO.VIEW.*` with the documented columns, the refresh times
  of the stored data (`RefreshedTime`, `ModifiedTime`, `StructureModifiedTime`; blank without
  data) and restrictions; the validator and the evaluator refuse the query-only ones outside DAX
  queries (`info-query-only`), as Microsoft's reference says Power BI does. The optional
  `table.add_refresh_info` (Model › Calculations › Refresh info table) adds a standard import
  table refreshed with the data (`DateTimeZone.UtcNow()`, `DateTime.LocalNow()`) and a
  `Last refresh` measure, the Desktop-compatible way to show the last refresh on a card or a
  table, since `INFO.PARTITIONS` is not allowed in a measure
  ([formats/dax-functions.md](formats/dax-functions.md), "INFO functions"; [mcp.md](mcp.md),
  "Refresh info table").
- **Local clock.** On 2026-11-05 (branch `chore/deploy-followups`): `DateTime.LocalNow()` and
  `DateTimeZone.LocalNow()` (the Refresh info table's local column) read the machine's time zone
  on the desktop and in the CLI, at each evaluation, as Desktop does; `bicraft-cli serve` keeps UTC, as
  the service, unless `--local-offset` or `TZ` says otherwise
  ([formats/data-sources.md](formats/data-sources.md), "Clock").
- **Left.** Where the INFO functions run and their columns are **documented, not measured**: the
  probes and the checklist for Desktop are in `tools/info-oracle/`. The `INFO.VIEW.*` text values
  (`DataType` names, `StorageMode`, the `Relationship` shape) and IDs differ from the engine's by
  design or are unverified; the other 62 `INFO.*` functions are validated but not evaluated; a
  report-level measure (a visual's extension measure) is not checked against the query-only rule
  by the evaluator; the Refresh info table's round trip was not opened in Desktop.
- **Effort.** S (the measurements).
### G43. Report text glyphs — mostly fixed

- **Status.** On 2026-11-05 (branch `fix/render-glyph-fallback`): a measure named `CA Δ N-1` drew
  as `CA   N-1` on the app's pages (bundled fonts only) and in `bicraft-cli render` without a system
  font that has Greek: Selawik is Latin only and the character was skipped. The renderer's chain
  now ends with OFL glyph subsets of Noto Sans (Regular, Bold), Noto Sans Mono (box drawing and
  block elements), Noto Sans Symbols 2, Noto Sans Math, Noto Sans Symbols and Noto Emoji
  (`crates/render/fonts/SOURCE.txt`, [render.md](render.md) "Bundled fallback faces"); the UI's
  chrome uses the same faces. A character no face has is drawn as a box and listed once per
  render (`missing_glyphs` and a warning of `report.render`). Tests: every character of the
  fixtures and a list of common report characters have a glyph
  (`crates/render/tests/glyph_coverage.rs`).
- **Found faces (2026-12-22, branch `feat/g43-system-fonts`).** The app draws the characters its
  bundled faces lack (Chinese, Japanese, Korean, Thai, the scripts of India, Arabic, Hebrew…), on
  its pages and in its own text: on the desktop with a face of `BICRAFT_FONT_DIRS` or of the
  system, in the browser with a font its server makes for the characters asked
  ([render.md](render.md#characters-the-bundled-faces-lack-in-the-app-2026-12-22),
  [webui.md](webui.md#characters-the-bundled-faces-lack-2026-12-22-g43)). The model's language, then
  the app's, chooses the face of Chinese characters. Without a face they stay boxes and the status
  line says once what to do.
- **Left.** No CJK face is bundled: a usable one is 15–20 MB, more than the whole browser bundle, so
  a computer or a server without such a font (`--font-dir`, Noto Sans CJK, OFL) still draws boxes,
  listed. A found face has one weight: bold text is drawn regular. `bicraft-cli render`, the
  images and the PDF choose the face of Chinese characters by a fixed order, not by the model's
  language. The server does not send a font with CFF outlines for a script whose letters join, nor
  one with CFF2 outlines. The app's own text first seen after a Korean face was found takes its
  Chinese characters from that face until a page asks for them. Checked with Windows'
  fonts only, by measures and not by eye: not on Linux or macOS, nor with Noto Sans CJK. Emoji are
  monochrome (Desktop shows colour emoji), and only a list of common ones is bundled (`EMOJI` in `xtask/src/font_subset.rs`); the symbol faces have one weight (bold
  text gets regular arrows and shapes). The rare characters of the bundled blocks left out are
  listed at the end of `SOURCE.txt`. The order of text written from right to left is
  [G254](#g254-text-written-from-right-to-left-is-not-reordered-2026-12-22).
- **Effort.** S.

### G47. Editing interactions by hand (M11.15) — done

- **Status.** On 2026-11-06 (branch `feat/ui-edit-interactions`): before, `page.interactions` was
  reachable only through the generic parameters form. Both shells now have Desktop's Edit
  interactions mode (`crates/ui/src/interactions.rs`, docs/design.md "Edit interactions"): the
  Visual tab's button is a toggle (Escape leaves; readers cannot enter); the selected visual is the
  source and every other visual with fields shows Filter, Highlight and None at its top-right
  corner, only the modes the pair can take (from the snapshot's `interactivity`, the engine's
  table of the types that highlight), the effective mode marked, the default lighter with a "Default: …"
  tooltip; a click runs `page.interactions` with one rule (the default removes it), one undo
  step. Data points stay clickable (live preview); leaving clears the selection. New command
  `report.settings` (`default_interaction`, `drill_filters_other_visuals` in `report.json`
  `settings`), on the Visual tab and the palette; the viewer follows the cross-filter default,
  and an explicit `HighlightFilter` now highlights under it.
- **Groups and keyboard (2026-11-26, branch `feat/g47-interactions`).** A visual group is a source
  and a target of `page.interactions`: the rule stands for every pair between the visuals inside
  it (nested groups too), each written as its own `visualInteractions` entry, a later rule of the
  same call winning for a pair; a group and one of its own visuals have no pair (refused), as has
  an empty group. No Desktop file with a group in `visualInteractions` has been seen, so BIcraft
  never writes a group's name there (unconfirmed whether Desktop would). In Edit interactions a
  selected group is the source: its visuals take no icons, the others show the modes any of them
  can take, nothing is marked when they differ (tooltip "the group's visuals differ here"), and a
  click writes the rule for all of them (the shared default removes them). The icons are reached
  with Tab and run with Enter or Space; targets with the same title are named "Title (name)".
- **Left.** Desktop draws its icons over the visual header; ours sit inside the visual's top-right
  corner and can cover a title there. A group is not a target in the mode itself (its visuals
  are, one by one; `page.interactions` takes it). Since M11.19 (G51) the reader's drill follows the per-visual
  "Apply drill down filters to" (`drillFilterOtherVisuals`, `visual.drill_filter`); since
  2026-12-01 a visual without it keeps its drill to itself whatever `drill_filters_other_visuals`
  says, as Desktop 2.160.1151.0 showed ([formats/drill-desktop.md](formats/drill-desktop.md)).
- **Effort.** S.

### G45. Editing DAX in a formula bar (M11.14) — done

- **Reclassified (2026-12-02).** The DAX error wording Desktop shows is no longer a goal: BIcraft
  keeps its own messages; only the commit behaviour and the stored DAX must match.
- **Status.** On 2026-11-05 (branch `feat/ui-formula-bar`): before, measures were edited only
  through the generic parameters form (`measure.set` on the Measure tab, `measure.add` on Home);
  the Data pane had no Edit. Both shells now have Desktop's formula bar under the ribbon
  (`crates/ui/src/formula.rs`, `dax_text.rs`): the selected measure, calculated column or
  calculated table as `Name = <DAX>` with the DAX colours, one line or expanded; Enter commits
  (`measure.set` with the rename in one step, `column.set`, `partition.set` then `table.rename`,
  `measure.add` for New measure), Esc cancels, Ctrl+Z restores; autocomplete over the engine's
  function list (new read command `dax.functions`), the model's names and the keywords; the
  signature of the call being typed; the live check (`dax.validate`, which now takes `kind`) with
  the error underlined and its message under the bar; Edit in the Data pane's menu and a double
  click in the diagram; readers read-only.
- **Second lot (2026-11-25, branch `feat/data-view-formula-bar`).** Invalid DAX is committed as
  Desktop commits it: the bar sends `force`, the object keeps its new expression and the error
  stays under the bar ("Saved with an error: …"). A click away from the bar, or another object
  picked while editing, commits the edit (a click on the bar's own buttons does not). **Format
  DAX** (the bar's button) runs `dax.format {style: "formula"}`: BIcraft's own layout following
  the DAX formatting conventions SQLBI describes publicly (functions and keywords in upper case,
  `SUM ( T[C] )`, one argument per line when a call does not fit, `RETURN`'s expression one level
  in); the text changes on the bar, not committed. The autocomplete shows the selected function's
  signature and BIcraft's one-sentence description of it in English or French (472 functions,
  `crates/dax/src/catalog/descriptions.rs`, written for BIcraft in its own words, not taken from
  Microsoft's reference; `dax.functions` `description`, `description_fr`). Tests:
  `the_formula_style_follows_the_public_conventions`,
  `every_function_has_a_description_in_both_languages`, `the_live_check_underlines_the_error`,
  `a_click_elsewhere_commits_the_edit`, `format_dax_lays_the_formula_out`,
  `the_completion_describes_the_selected_function`.
- **Third lot (2026-11-25, branch `feat/g45-formula-find`).** A calculated table's new
  expression re-derives its columns (`partition.set`, as Desktop does): the expression is
  evaluated over the session's data (`dax.evaluate`, one row kept); a column of the same source
  column (a field parameter's `[Value1]`) or name keeps its properties (lineage tag,
  description, format; its type and source column follow the expression), new ones are added as inferred calculated-table columns, data columns the
  expression no longer gives are removed with their relationships, sort-by settings and
  hierarchy levels (`columns: {added, removed, retyped}`); calculated columns stay; when the
  expression cannot be evaluated the columns are kept, with a note. `partition.set` takes
  `new_name` (and `update_report`, `update_dax`): the bar's expression and rename of a
  calculated table are one command, one undo step. The bar marks the bracket next to the cursor
  and its partner (background and line), opens find and replace with Ctrl+H or its search
  button (matches marked, Match case, Enter / Shift+Enter, Replace, Replace all; view state, the
  commit stays the bar's command), and underlines the error with a wavy line in the theme's
  error colour. Tests: `a_calculated_tables_new_expression_gives_its_columns`,
  `a_new_expression_and_name_are_one_undo_step`, `a_calculated_column_and_a_calculated_table`,
  `find_and_replace_in_the_bar`, `the_bracket_pair_at_the_cursor_is_marked`,
  `the_error_underline_is_wavy`, `the_bracket_at_the_cursor_finds_its_partner`,
  `find_ignores_ascii_case_unless_asked`.
- **Left.** The columns' order and the names of duplicate result columns after a re-derivation
  are BIcraft's (kept columns stay in place, new ones after the data columns; not compared with
  what Desktop writes), and visuals bound to a removed column are left as they are; Desktop's
  exact error wording under the bar is not reproduced (BIcraft shows its own diagnostic); the
  DAX query view and the dialogs' DAX boxes keep a straight underline; find does not scroll a
  long expression to the match; no folding or format-on-commit; Format DAX
  is BIcraft's formula style, not a copy of any other formatter's output, and has no options in
  the UI (width 100, four spaces); the descriptions of a few rarely used or undocumented functions
  (INFO.*, NATURALJOINUSAGE, SAMPLE* functions) stay generic; the autocomplete has no fuzzy
  matching beyond "contains"; the Measure contextual tab shows only in the Model view (the bar's gear opens the
  measure's properties form in the Report view); a 10,000-line expression takes about 56 ms a frame while typing in the
  optimized test build (`a_large_expression_stays_responsive`, accessibility tree included), not
  yet the 16 ms of a smooth frame.
- **Effort.** S–M.

### G41. Editing a visual's fields by hand (M11.12, M11.13) — done

- **Status.** On 2026-11-05 (branch `feat/ui-fields-panes`): the Report view's Data and Build
  panes in both shells (`crates/ui/src/panes.rs`): the field list (search, hidden toggle,
  display folders, hierarchies and levels), the visual's type picker and wells, drag and drop of
  fields to wells and onto visuals, reorder and move between wells, aggregation of a column,
  remove by × or by dragging out, the field's box; every edit an engine command (new:
  `visual.move_field`, `visual.set_aggregation`, `visual.set_type`), readers read-only.
- **Second lot (M11.13, 2026-11-05, `feat/ui-filters-pane`).** The Filters pane (filters on this
  visual, this page, all pages; basic with the engine's values, advanced, top N; clear, remove;
  a field dropped on a section adds an empty card), new commands `page.filter`,
  `page.clear_filters`, `report.filter`, `report.clear_filters`, `column.values`; the snapshot
  lists every level's cards. "Rename for this visual" (`visual.rename_field`, the projection's
  `displayName`, a double click on a well's field). A whole hierarchy dragged to a well or a
  visual (`visual.bind_hierarchy`, one `HierarchyLevel` projection per level, rendered as its
  columns). A field's box with nothing selected, or a drop on an empty part of the page, makes a
  new visual of Desktop's type.
- **Third lot (M11.13, 2026-11-18).** Relative date and relative time filtering on date columns
  (last / this / next N days to calendar years, minutes, hours, include today; PBIR
  `RelativeDate` / `RelativeTime` cards, `relative` param of the three `*.filter` commands);
  lock and hide icons on each card (`isLockedInViewMode` / `isHiddenInViewMode`, one command
  each), readers leave hidden cards out and see the lock. `page.filter` and `report.filter`
  refuse Top N (Desktop offers it on visual filters only). The relative shapes beyond "last N
  including today" are inferred, not yet checked against files Desktop writes.
- **Filters pane formatting (2026-11-19).** `page.format_filter_pane {page, card: pane |
  available | applied, …}` writes the page's `objects.outspacePane` and `objects.filterCard`
  (selector id `Available` / `Applied`) from the public page and theme schemas; the theme's
  `outspacePane` and `filterCard` are the defaults (snapshot `filter_pane_format`); the Format
  tab with nothing selected shows Desktop's Filter pane and Filter cards cards
  (`crates/ui/src/filter_pane_ui.rs`); the Filters pane draws the background, border, font and
  icon colour, title, header, search and text sizes, input boxes, the Apply colour and both card
  states, for an author and a reader. Left: the pane's `width` is written and read back but the
  app keeps its own pane width; the font family maps to the app's four Selawik weights (no other
  face is drawn); the `selector.id` of a page `filterCard` entry is the theme's `$id`, inferred,
  not compared with a file Desktop saved; the HTML viewer has no Filters pane.
- **Filters pane card order (2026-11-19).** `filter.order` writes a level's `filterSortOrder`
  (A to Z, Z to A, custom) and, in custom order, every card's `ordinal` (public
  `filterConfiguration` schema); the snapshot lists the cards in that order (`filter_sort`). In
  the Filters pane an author drags a card's header within its section (a line shows where it
  goes) and each section has a sort list; a reader can do neither. Left: an absent
  `filterSortOrder` is read as A to Z from Microsoft Learn, not compared with a file Desktop
  saved; a visual's bound fields without a card are sorted in by name (in custom order they come
  last) and cannot be dragged until they have a card; cards are not dragged between sections.
- **Reader filters (2026-11-26, `feat/g41-reader-filters`).** A reader (the `reader` role on a
  server, the browser viewer) changes a card the author neither locked nor hid, as in Power BI's
  reading view: `view.interact` `filter {page?, visual?, field, condition}` and `filter_clear`
  (`crates/engine/src/interact_reader.rs`, `filter_edit::reader_change`) keep the changed
  `filterConfig` as the reader's view state (the override an applied bookmark sets), so the
  visuals and the Filters pane show it while the report, the revision, the dirty flags and the
  saved files do not change; `reset` drops it, each server viewer has their own. Refused: a
  locked or hidden card, a field without a card (a visual's bound field counts as one), the
  view-mode flags, and a change of the filter type unless the report's "Allow users to change
  filter types" is on. In the Filters pane the reader's clicks, Apply filter and eraser send
  these actions; a locked card's controls are greyed with the reason; a reader has no ×. Checks:
  engine `interact::filters_tests` (4), kittest `reader_filters_ui_tests` (1), seen red first.
  Left: the reader's filters are not kept between sessions (Power BI's persistent filters).
- **Long names (2026-11-26, `fix/card-units-assets`).** A Filters pane card's field name and
  condition, and a Build pane well's field, are cut with an ellipsis where they do not fit (a
  long name was clipped mid-letter, "Revenue Targe", beside a selected visual's card icons) and
  shown whole on hover; the accessibility label keeps the whole name. Check: kittest
  `a_long_field_name_is_elided_on_its_card_and_shown_whole_on_hover`, seen red first.
- **Left.** Well captions are BIcraft's words for the common types, the role name for
  the others; the Filters pane has no "Require single selection" (relative date and time filters and the lock
  and hide icons landed on 2026-11-18, above; Top N stays visual-only, as in Desktop); a filter BIcraft does not read is shown as
  kept, not edited; a whole hierarchy dropped on an empty part of the page makes no visual; the
  empty card's `type` (`Categorical` / `Advanced`) is inferred, not checked against a card Desktop
  adds itself; the new visual's size (400 × 300) is BIcraft's.
- **Effort.** M (done).

### G46. Desktop features missing for parity — reviewed 2026-11-05, rescored 2026-11-18

- **Reclassified (2026-12-02).** Look and workflow differences from Desktop that leave files and
  results the same are no longer parity goals ([gaps.md](gaps.md), "Interoperability first"); the
  row now covers what changes files or results, lowered to P2.
- **Status.** Open. The gap review of [target-app-parity.md](target-app-parity.md) ("Gap review
  2026-11-05") rescored [parity-checklist.md](parity-checklist.md) on `main` at ccb96e3 and
  widened it to all of Desktop: authoring 63 of 129 rows done (49%, weighted 68%; on the
  2026-11-04 rows 57 of 91, 63%, weighted 78%), viewer done share `bicraft-cli render` 59%, web viewer
  46%, app 52% (weighted 74%, 61%, 65%). Every command has a button since M11, about half of them
  only through the generic parameters form.
- **Rescored 2026-11-18** on `main` at 816a4cb, after the lots M11.16–M11.25 (measured by `cargo
  xtask parity`, each row a judgement): authoring 79 of 129 rows done (61%, weighted 78%),
  `bicraft-cli render` 22 of 33 (67%, weighted 80%), web viewer 26 of 56 (46%, weighted 61%), app 38
  of 56 (68%, weighted 81%). Lots 1–10, 13 and 15 of the review landed (lot 7 without print, lot
  9 without the Analytics pane); lot 17 (the Data view, See records, Show as a table, M11.19).
- **Focus mode, Show as a table and Sort axis (M11.19)** are reader view state (`view.interact`
  focus / show_table, `interaction.focus`); Sort axis sends `visual.set_sort`, and for a reader
  `view.interact` `sort` (the reader's view only, dropped by `reset`, carried by bookmarks as
  `singleVisual.orderBy`). Spotlight (2026-11-19) is view state too (`view.interact` `spotlight`,
  the renderer dims the other visuals; Escape or a click outside ends it; bookmarks capture and
  apply `singleVisual.display.mode: "spotlight"`). Left: the header shows for the selected visual
  only (not on hover); no horizontal / vertical table layout switch; the table shows the snapshot
  rows only (no scroll, rows not clickable); single-field sort with no Remove sort and no
  Shift+click multi-column sort; the dim amount (15 % opacity) and the bookmark shapes
  (`singleVisual` without `visualType`) not compared with Power BI; focus mode (`maximize`) not
  captured in bookmarks; `bookmark.apply` (the editing one) ignores `orderBy` and spotlight; none
  of it in the HTML viewer (`crates/view`).
- **OAuth sign-in landed (2026-12-01, G68):** `source.sign_in` / `source.sign_out` and Sign in… /
  Sign out in Data source settings, Microsoft Entra ID in the browser (PKCE, loopback) or with a
  device code, refresh tokens kept in the Windows Credential Manager
  ([sign-in.md](sign-in.md)); not tried against a real tenant.
- **What is left**, as the review's order of lots (the SQL Server connector, lot 11, landed: G68; the Model explorer tree and layout tabs, lot 18, landed: G61; the DAX window functions, balances and `GROUPBY` landed with lot 20; groups and bins landed: G75; quick measures landed: G76): show value as, more point selections, keyboard
  access to visuals, visual calculations, storage mode, high contrast, more UI languages, and the
  rows found since: G56 (error bars and the other analytics), G57 (show items with no data), G58
  (Get data and Navigator), G59 (Enter data grid), G60 (Optimize ribbon), G61 (Model explorer),
  G62 (Analyze insights), G63 (report settings). Hard ones with open feasibility questions:
  DirectQuery, maps (tiles and geocoding), custom visuals (a JavaScript host), Q&A and the other
  AI visuals.
- **Power Query editor tools (2026-12-02, G67).** The editor's tools the review listed as missing
  landed: Expand offers the nested columns read from the data (`query.expand_columns`), the
  Advanced editor's Cancel asks before dropping changes, queries are dragged into groups and
  groups ordered (drag, Alt+Shift+↑ / ↓, Move up / Move down; `query_group.order`), and a PBIX
  save recalculates the calculated tables that read a table given new rows. What is left there is
  comparison with Desktop (G67).
- **Privacy firewall (2026-12-01).** Privacy levels saved with the model and enforced by the M
  evaluator, the per-file option to ignore them (`source.privacy`, `source.firewall`, Home › Data
  source settings, File › Options and settings › Privacy); what is left of it is in G69
  ([formats/data-sources.md](formats/data-sources.md), *Privacy levels and the firewall*).
- **Not assessed.** Depth within done rows, usability, the full connector catalog and Desktop's
  Options dialog item by item; no Desktop run.
- **Where.** `crates/ui`, `crates/engine`, `crates/render`, `crates/data`.
- **Effort.** XL: the top 20 lots were ~370–660 Opus 5.5 agent hours (estimated); the open ones
  ~170–330 h by the review's per-lot figures, lot 17's rest counted 5–10 h (estimated), the rest ~400–800 h.
- **Depends on.** Per lot, in the review's table.

### G51. Reader drill, drillthrough and report-page tooltips (M11.19) — done, documented not measured

- **Status.** Done on 2026-11-06 (branch `feat/viewer-drill`): items 5 and 8 of the gap review
  ([target-app-parity.md](target-app-parity.md)).
  - **Engine** (`crates/engine/src/interact_drill.rs`, `view.interact`): `drill_down` on a point,
    `drill_up`, `drill_next` (go to the next level), `drill_expand` (expand all down one level),
    `drill_mode` (a click then drills); a matrix's `matrix_expand` / `matrix_collapse` on a member,
    an entire level or all; `drillthrough` (the target's drillthrough filters from the point, "Keep
    all filters" carrying the source visual's page filters, own filters and slicer selections, the
    Back history) and Drillthrough buttons on the page's selection; `tooltip` (the visual's
    tooltip page, set or "Auto", under the hovered point and the visual's filters). The state is
    the reader's, applied with Desktop's saved fields (`active` flags, `howCreated: "Drill"`
    filters, `expansionStates`, filled drillthrough filters), so the evaluator reads it as a saved
    file; a visual's `drillFilterOtherVisuals` ("Apply drill down filters to", `visual.drill_filter`) makes a drill filter the page (absent: off, the report's "Drilling filters other visuals" not read, as Desktop 2.160.1151.0 showed on 2026-12-01); `view.keep_drill` writes the
    state into the report as Desktop saves it. A visual's stale query (a field bound after the
    query was written) is read rebuilt for its drill level.
  - **Renderer**: an axis expanded down a level groups by every level with concatenated labels;
    a matrix's +/- icons (`rowHeaders.showExpandCollapseButtons`) and row-header menu regions.
  - **App** (both shells, `crates/ui/src/drill.rs`): the header icons on hover, the right-click
    entries (Drill down, Drill up, Show next level, Expand to next level, Expand / Collapse >
    Selection, Entire level, All, Drill through > page, Keep drill state), report-page tooltips
    drawn small under the pointer.
- **Checked.** Engine tests (`crates/engine/tests/report/interact_drill_tests.rs`): drilled rows
  equal `dax.evaluate` of the same filter context, drill filters on other visuals only when
  turned on, `view.keep_drill` round trip, matrix expansion states, drillthrough with and without
  "Keep all filters", the Back button, a Drillthrough button, cross-report refused, tooltip pages
  under the point and "Auto"; render tests (`tables_tests.rs`) and the golden `drill.png`; kittest
  (`crates/ui/src/tests/drill_ui_tests.rs`). Desktop's behaviour comes from Microsoft Learn
  (drill mode, drillthrough, report tooltips, read 2026-11-06). **Seen in Desktop 2.160.1151.0 on
  2026-12-01** ([formats/drill-desktop.md](formats/drill-desktop.md)): on a synthetic report built
  by `bicraft-cli`, drill down, drill up, Show next level, Expand to next level (labels, titles,
  order), the drillthrough pages offered at each level, drillthrough and Back, a report-page
  tooltip and View as agree with BIcraft (engine test
  `drill_drillthrough_tooltip_and_view_as_agree_with_desktop`), after one fix: a visual without
  `drillFilterOtherVisuals` no longer filters the page from the report's setting (Desktop keeps
  its drill to itself).
  **Seen in Desktop 2.161.851.0 on 2026-12-17** (branch `fix/g51-drill-in-desktop`,
  [formats/drill-desktop.md](formats/drill-desktop.md#drill-mode-header-icons-matrix-expansion-and-the-saved-drill-state-21618510)):
  drill mode, the header icons and their enabled states, *next level* after a drill and drill
  up, a matrix's +/- on rows and columns, Expand / Collapse > Entire level and All, the header's
  expand all on Rows, a matrix drilled in drill mode, "Keep all filters" on and off, the drill and
  expansion state Desktop saves after each, and the property Desktop's new visuals take from the
  report's setting. Recorded as the corpus `crates/engine/tests/desktop/drill_g51.json`, played by
  `interact_drill_desktop_tests.rs` (`drill_mode_header_icons_and_matrix_expansion_agree_with_desktop`,
  `keep_drill_writes_what_desktop_saved`, `desktops_saved_drill_reads_back`,
  `new_visuals_take_the_reports_drilling_filters_setting`); repeatable with
  `oracles/interaction-oracle/drill_plan.mjs` and `drive.mjs`'s drill gestures
  ([interaction-oracle.md](interaction-oracle.md#drill)). Fixed after it: a click in drill mode at
  the lowest level no longer selects; *Show next level* is refused while levels are expanded and
  *Expand all down one level* after a skipped level (`drill.can_next`, `drill.can_expand`, used by
  both shells and page.html); *next level* hides the levels drilled into, their filter kept
  (`drill.hidden`); a drilled matrix keeps the member drilled into as an expanded parent row;
  Collapse > All leaves the lower levels inactive; a matrix's Rows and Columns keep their own
  reader drill (acting on one reset the other); a drill filter Desktop saved on a `HierarchyLevel`
  field is read back (it was skipped); `view.keep_drill` writes `identityKeys` and an empty `root`
  as Desktop does; `visual.add` and `report.apply` write `drillFilterOtherVisuals:
  true` while the report's "Drilling filters other visuals" is on (Desktop does it for every type
  it adds). "Keep all filters" agreed (the source visual's filter and its page filter carried).
- **What is left.**
  - Not observed in Desktop: summarized and cross-report drillthrough (below), drill on a visual
    with a legend, a hierarchy of three or more levels on a matrix axis, Collapse > Entire level's
    saved flags, buttons and shapes added with the setting on. The drill recording has no
    `collect` step: `readings.json` and the saved files are compared with the corpus by hand, and
    the menu entries are picked by position (Desktop 2.161.851.0, French); the drill plan's
    gestures were written from the recorded session and not yet replayed end to end.
  - A bookmark captures one drill axis of a matrix (the one in drill mode, else the first); the
    expansion `view.keep_drill` writes after Collapse > All lists the top level only (Desktop lists
    both, collapsed). BIcraft's auto title names two categories at most where Desktop names every
    level shown.
  - Since 2026-12-01 page.html (the web viewer) has the app's drill: the header icons (buttons
    shown on hover or keyboard focus, labelled, greyed from the drill state), the data point menu
    on right click, Shift+F10 or the context-menu key (Drill down / up, Show next level, Expand to
    next level, a matrix's Expand / Collapse, Drill through, Show as a table, See records through
    the new `view.interact records`), report-page tooltips drawn by the viewer (`GET
    api/drawn/<page>`, kept per point), and cross-report drillthrough, which `bicraft-cli view`
    follows by opening the other report in its session (`mcp --view` and served workspaces name
    the report to open). Checks: view `a_data_points_menu_follows_the_app`,
    `report_page_tooltips_are_drawn_by_the_server_and_kept_per_point`, server
    `pages_are_drawn_in_high_contrast` (the drawn route), CLI
    `view_follows_a_cross_report_drillthrough_and_its_back`. page.html's behaviour is checked by
    reading its script, not in a browser. Since 2026-12-12 `bicraft-cli serve`'s viewer answers
    `GET …/view/api/drawn/<page>?v=<view>` too (the view's own snapshot with the caller's model
    roles, the image to that view only; mcp `a_views_tooltip_page_is_drawn_in_its_own_colours`), so
    report-page tooltips are drawn in a served workspace as well.
  - Since 2026-12-01: summarized drillthrough fields (`asAggregation`, a measure) offer the page
    where the visual shows the field summarized and carry the point's grouping values;
    cross-report drillthrough follows `useCrossReportDrillthrough` and `referenceScope:
    CrossReport` across the files opened in the session and the open file's folder, by field name,
    as a handoff the app opens in another tab (`interact_cross.rs`; engine
    `cross_report_drillthrough_*` and `a_summarized_drillthrough_field_*` tests, kittest
    `right_click_drill_through_to_another_report_opens_it_filtered`). Both are BIcraft's reading of
    Microsoft Learn: the service's behaviour (which filters a summarized field passes, name
    matching, where it looks for reports) is not observed. Since 2026-12-01 the header's drill
    down on a selected point with drill mode off drills that point only (`drill_down` without
    `point`), and a matrix with hierarchies on Rows and Columns offers "Drill on" Rows / Columns in
    its header (snapshot `drill.roles`; engine `the_header_drill_down_drills_the_selected_point_only`,
    `a_matrix_drills_its_columns_from_the_canvas`, kittests
    `the_header_drill_down_on_a_selected_point_drills_it_only`,
    `a_matrix_drills_its_columns_from_its_header`); the reader keeps one drill state per visual, so
    drilling the Columns returns the Rows to their saved state; a right click on a matrix's column
    header offers no Columns entries (the header's choice does). The drill icons are drawn shapes, not
    Desktop's icon font; `drillFilterOtherVisuals` is read on the drilled visual, as Desktop's
    "Apply drill down filters to" sets it (the schema's text names the target).
  - Desktop saves the drill state with the file, and a drillthrough page's value (not the
    filters "Keep all filters" carried); BIcraft writes the drill state only on
    `view.keep_drill` and the drillthrough value not at all (the reader's view never changes the
    file on its own).
- **Effort.** S–M for what is left.
- **Depends on.** The interaction oracle's driver, for the measurement.

### G48. Canvas editing (M11.16) — done

- **Status.** On 2026-11-06 (branch `feat/ui-canvas-editing`): before, a click selected one
  visual and positions changed only through forms (`visual.set_position`, `visual.place`,
  `page.arrange`). Both shells now edit the canvas as Desktop does (`crates/ui/src/canvas.rs`):
  click, Ctrl+click, a rubber band and Ctrl+A select one or several visuals; a drag moves them,
  eight handles resize them, edges and centres snap to the other visuals and the page with smart
  guides (and to an 8 px grid with View › Snap to grid), arrows nudge 1 px (Shift 10 px), Delete
  removes the selection; the Visual tab's Arrange group aligns, distributes, orders, groups and
  ungroups; Ctrl+C, Ctrl+V, Ctrl+D and the menus copy, paste and duplicate across pages and open
  documents through the OS or browser clipboard with an in-app fallback. New engine commands
  `visual.copy` (read-only), `visual.paste`, `visual.duplicate`, `visual.move`, `visual.align`,
  `visual.group`, `visual.ungroup`; `visual.remove {visuals}` and `visual.order {visuals, to}`
  take a set. Each gesture is one command, so one undo step.
- **Since 2026-11-19.** A click on a grouped visual selects the outermost group, a click inside
  the selected group its next level down to the member (Ctrl+click toggles that level); Shift
  while resizing keeps the aspect ratio of the box taken; the canvas menu's Paste puts the
  clip's top-left corner at the right-clicked point (Ctrl+V and Home › Paste keep the copied
  place); `visual.cut` (Ctrl+X, the Visual menu) copies and removes in one undo step;
  `visual.remove` also removes a group whose members are all removed. The Selection pane landed
  on 2026-11-17 (M11.23, `crates/ui/src/selection_pane.rs`).
- **Since 2026-11-20.** View › Page options as Microsoft Learn describes them ("Apply page size
  and settings in a Power BI report", "Use gridlines and snap-to-grid"): Gridlines (the 8 px grid
  shown on the author's canvas), Snap to grid (moves and resizes) and Lock objects (no drag,
  resize or arrow nudge; clicks and rubber bands still select) are independent window
  preferences, since the published report schema has no property for them. View › Page view
  (Fit to page, Fit to width, Actual size) runs `page.set_display_option`, the page's
  `displayOption`; the status bar's zoom (fit buttons, Zoom out, a 10–400 % slider, Zoom in, the
  percentage) is a view setting of the window over it. The Learn pages describe no page
  thumbnails in Desktop, whose pages are tabs below the canvas (the app's page tabs).
- **Since 2026-11-27** (branch `feat/g48-canvas`, the parts that need no Desktop). View › Smart
  guides (on by default, a window preference like Gridlines) turns off snapping to the other
  visuals' and the page's edges and centres and the dashed guides; Snap to grid and Alt work as
  before. Gridlines is drawn by the renderer over the page background and image and under the
  visuals (`RenderOptions::grid`, the page image's key), no longer painted over the page image;
  the phone canvas keeps its drag-time grid overlay. `visual.copy` puts the report images its
  visuals show in the clip (`images: [{name, data}]`, base64, at most 4 MB, those left out named
  in `warnings`) and `visual.paste` registers them in the target (checked as `image.add` checks a
  file; the same name and bytes reused, another image of that name gets a file of its own), so
  an image visual pasted into another file keeps its picture. `visual.remove` refits a group to
  the members it keeps.
- **Checked in Desktop on 2026-12-18** (Power BI Desktop 2.161.851.0, Store, French UI; branch
  `feat/g48-canvas-desktop`; our synthetic project opened and driven through its DevTools port,
  [desktop.md](desktop.md) "Canvas editing"). Snapping: within 6 screen pixels (6 report pixels at
  100 %, 12 at 50 %), to the other visuals' edges and centres and the page's centre line, as
  BIcraft's `SNAP / zoom`; Snap to grid puts the corner, or a resized edge, on the nearest
  multiple of 8, and a visual's line within reach wins over the grid, as BIcraft's `GRID` and
  `update`. Desktop's guides switch is a global option (File › Options and settings › Options ›
  Report settings › Visual options, on by default); off, it stops every edge and centre snap and
  the dashed guides, as BIcraft's View › Smart guides (BIcraft keeps it on its View tab, its own
  place). Lock objects: no handles, and a drag, a handle drag and the arrow keys move nothing,
  while Delete, Cut, Align and Group still change the page and Gridlines and Snap to grid still
  toggle; it is not saved in the project. BIcraft already did the same; the observations are
  recorded in `crates/ui/tests/desktop/canvas_editing.json` and replayed by
  `canvas_desktop_tests.rs` (`drags_land_where_desktop_puts_them`,
  `lock_objects_stops_what_desktop_stops`). Seen on the way: Desktop writes a group member's
  position relative to its group, which BIcraft does not (G188).
- **Left.** Bookmarks and sync groups of pasted visuals: which bookmark or sync group a pasted
  copy joins is not documented (Microsoft Learn's bookmark and slicer pages, read 2026-12-18, say
  nothing of it) and could not be observed: Desktop's Copy and Paste need the Windows clipboard,
  which the agent session that drove Desktop on 2026-12-18 could not reach (Paste stayed disabled
  after Copy, also with the lock off). It needs a Desktop session with clipboard access: copy a
  slicer of a sync group and a visual named in a bookmark, paste each on the same and another
  page, save, and read the visuals' `syncGroup` and the bookmarks. Paste with Lock objects on
  is unobserved for the same reason.
- **Where.** `crates/ui/src/canvas.rs`, `crates/engine/src/canvas_edit.rs`.
- **Effort.** S.

### G50. PBIX refresh from local sources (M11.18) — done, opened in Desktop up to 10 M rows a table

- **Status.** On 2026-11-06 (branch `feat/pbix-refresh`): before, `model.refresh` refreshed
  PBIP projects only (into `.pbi/bicraft-data.bin`) and a PBIX kept its stored rows until
  Desktop refreshed it. Now `model.refresh` on an open PBIX
  (`crates/engine/src/refresh_pbix.rs`) runs its import partitions' M in BIcraft's evaluator
  (the same connector and `data_root` rules), evaluates its calculated tables and columns, and
  writes the new rows into its `DataModel` with the structural writer
  (`DataModelEditor::write_refreshed`): partitions Ready with the refresh time,
  `LASTCUBEDATACHANGE` raised. `tables` refreshes those and what reads them (calculated tables
  again, calculated columns of other tables over their stored rows); the other tables keep their
  storage files byte for byte. The file is written to a temporary sibling, reopened and checked
  (structure, row counts), then renamed; errors leave it as it was. `force` (unsaved edits),
  `backup`, read-only roles, the server's per-file check (`file_conflict`). Home › Refresh, F5
  and a table's "Refresh data" (Data pane, model diagram) in both shells, the answer window with
  a spinner, a summary line and the per-table grid. On the way: a replaced table with calculated
  columns and a new row count failed to save (the evaluator read the stored row count).
- **Measured** ([benchmarks.md](benchmarks.md), *PBIX refresh*): 10 M fact rows refreshed in
  10.2 s (×1.2 faster than building the PBIX, ×4.6 faster than the same data refreshed as a PBIP
  project), one dimension in 0.97 s. <!-- perf-guard: ok (BIcraft against BIcraft) -->
- **Seen in Desktop (2.160.1151.0, 2026-11-25).** Refreshed PBIX files whose tables hold up to
  1,048,576 rows open with the new data (rows, a measure over a calculated column through
  `RELATED`, a new key on the one side, a column chart and a table equal to `bicraft-cli dax-query`),
  `--table` and an unchanged refresh too, and Desktop's own Refresh then succeeds and saves.
  A table of more rows was then refused on open by Desktop's consistency check (fixed below).
- **Desktop open (2.160.1151.0, 2026-11-25, branch `fix/g50-multisegment`).** Desktop refused
  any BIcraft table over 1,048,576 rows, refreshed or new, with its consistency check (DBCC, on
  the data segments). Found by comparing BIcraft's 10 M-row PBIX with
  Desktop's refresh of it and swapping one value: a partition of several 2^20-row segments needs
  `SegmentMapStorage.Type` 1, BIcraft wrote 3 (the one-segment value). The writer now takes the
  type from the segment count (test
  `a_partition_of_several_segments_has_segment_map_type_1`); Desktop then opened PBIX files of
  1,048,577, 2,097,153 and 10,000,000 rows and a `bicraft-cli refresh` from 1,000 to 1,200,000 rows,
  with a card and a table of count and sum measures equal to the expected values
  ([formats/vertipaq.md](formats/vertipaq.md) §11, "Segment map type of a multi-segment
  partition").
- **RLS and Excel sources (2.160.1151.0, 2026-12-01).** A PBIX built by BIcraft from a CSV and
  an Excel sheet, with an RLS role, then refreshed by `bicraft-cli refresh` after its sources
  changed, opens in Desktop with the new data; Desktop's engine gives the same values as
  `bicraft-cli dax-query`, the role on the connection (`Roles=`) filters as expected, the
  partitions are Ready with BIcraft's refresh time, and Desktop's own refresh from the Excel
  source then succeeds ([formats/datamodel-fresh.md](formats/datamodel-fresh.md), *Refresh of an
  existing PBIX*). Nothing needed fixing.
- **2026-12-01, large tables** (branch `perf/g50-large-tables`). A structural save and a
  refresh write up to 1,999,999,997 rows a table, the format's limit (a column's most distinct
  values; the row-number column has one per row), instead of 16,777,216; the row-number column
  and the system tables follow, and the segment size can be lowered for tests
  (`DataModelEditor::with_segment_rows`; `synthetic_pbix_tables_of_several_segments` covers
  segment and partition boundaries). The loads keep each column coded (distinct values and a
  4-byte code a row) instead of one `CellValue` a cell, and a CSV file read by the fast path is
  handed over 64 MiB at a time; the encoder takes the coded columns and writes the same bytes
  ([storage-engine.md](storage-engine.md), "Writing large tables"). The M step budget of these
  loads now scales with the row cap (it refused near 100 M rows). Measured
  ([benchmarks.md](benchmarks.md), *Tables over 16.7 M rows*): at 30 M rows the peak goes from
  6.49 to 3.20 GB for a build and from 7.55 to 4.26 GB for a refresh; a 100 M-row PBIX is built
  in 182 s at a 10.69 GB peak and reads back 100,000,000 rows. <!-- perf-guard: ok (BIcraft against BIcraft) -->
- **Desktop round (2.160.1151.0, 2026-12-01).** A PBIX of 20,000,000 rows in one table, built by
  `bicraft-cli run` from the engine bench's CSV files, opens in Desktop; its engine's
  `COUNTROWS`, sums, distinct count, latest date and per-region counts and sums equal
  `bicraft-cli dax-query`'s, and the report's card shows the same totals. Modeling › View as,
  driven in Desktop on a BIcraft PBIX with an RLS role, filters the report as BIcraft's `view_as`
  does ([formats/datamodel-fresh.md](formats/datamodel-fresh.md), last outcome). Nothing needed
  fixing.
- **Left.** A PBIX whose data the Analysis Services engine wrote was not refreshed in the
  bench; a `bicraft-cli refresh` of a table over 16,777,216 rows was not opened in Desktop (a
  build was); sources other than a CSV file on the fast path (other M, DAX, workbooks) are
  evaluated whole before being coded, and the coded columns stay in memory until encoded
  (bounded by `BICRAFT_MEMORY_LIMIT` through refusal, not spilled to disk); loading codes each
  cell as it is read, slower than before at 30 M rows (24.6 s against 4.9 s, with a faster
  encoding); incremental-refresh policy partitions, DirectQuery and database connectors other
  than Databricks are not refreshed; `sources.rebase` still refuses a PBIX with stored rows (it
  could now offer a refresh); no per-table progress while it runs (a spinner).
- **Effort.** M (done); streaming the other sources and spilling coded columns M.
### G53. Export to PDF and of a visual's data (M11.21) — done, PDF/UA and PDF/A checked by veraPDF on synthetic files

- **Status.** Done 2026-11-06 on `feat/export-pdf-data`. `report.export_pdf` writes report
  pages to one PDF (all pages but hidden ones, the current page, a range, pages by name), one PDF
  page per report page at its size; shapes and charts as vector paths, text as real text with
  embedded TrueType subsets and a ToUnicode map (selectable, searchable), images and canvases
  too large to record as images ([render.md](render.md), "PDF"). Our own PDF writer and font
  subsetter (no new crate); a structural reader (`bicraft_render::pdf_read`) checks the files.
  `visual.export_data` writes a visual's summarized or underlying data to CSV (30,000 rows) or
  XLSX (150,000 rows, a minimal SpreadsheetML workbook through `bicraft-opc`), under its filters
  and the reader's slicers; `report.settings {export_data}` sets and the snapshot shows the report's
  `exportDataMode`, which the export honours. The app: File › Export › Export to PDF with the
  page choice, the Export data setting, the selected visual's More options (⋯) and right-click
  Export data dialog; the browser downloads the file the export wrote in the workspace.
  On 2026-11-19 the PDF got an outline (a bookmark per page that goes to it) and a tagged
  structure (`Document`, a `Sect` per page and per visual titled as it, a `P` per line of text,
  a `Figure` with the visual's alt text, `/Artifact` for the rest, `/Lang`, the parent tree;
  the snapshot now carries a visual's `alt_text`), and `report.print` with File › Export ›
  Print (the page choice of Export to PDF): the PDF written to the temporary folder and opened
  with the OS's PDF application on the desktop, printed from a hidden frame with the browser's
  print in the browser ([render.md](render.md), "PDF", "Print").
  On 2026-11-27 (`feat/g53-pdf`), the parts that need no Desktop: `report.export_pdf` takes
  `pdf_ua` (default on: an XMP metadata stream with `dc:title` and `pdfuaid:part` 1) and `pdf_a`
  (default off: `pdfaid` 2B and a `GTS_PDFA1` output intent with an sRGB ICC profile BIcraft
  builds from IEC 61966-2-1's parameters, `crates/render/src/icc.rs`); the trailer has an `ID`.
  Table visuals are `Table` / `TR` / `TH` (`Scope Column`) / `TD` structures, empty cells kept;
  a chart without alt text is a `Figure` labelled with its title, its labels still paragraphs;
  the visuals' sections are in tab order, then top to bottom and left to right; every glyph has
  a `ToUnicode` entry (U+FFFD for a ligature). CFF faces are embedded whole (`FontFile3`
  `OpenType`, `CIDFontType0`, up to 16 MB). The reader checks what it can see
  (`PdfInfo::ua_issues`, `pdfa_issues`). Export to PDF in the app has an Archival PDF
  (PDF/A-2b) box. `visual.export_data {kind: "current_layout"}` (XLSX only; the Export data
  dialog's first choice, EN and FR) writes a matrix with column fields as a cross table (header
  rows per column field, labels merged over their values) and other visuals as the summarized
  table, within 150,000 cells of values, as Microsoft Learn's "Export data from
  visualizations" describes the option. Tests (each seen red with its change undone): render
  `a_table_visual_is_tagged_as_a_table_of_header_and_data_cells`,
  `a_chart_without_alt_text_is_a_figure_labelled_with_its_title_and_keeps_its_text`,
  `the_reading_order_is_the_tab_order_then_top_to_bottom_and_left_to_right`,
  `the_default_file_is_identified_as_pdf_ua_and_passes_our_checks`,
  `pdf_a_2b_has_metadata_an_srgb_output_intent_and_an_id`,
  `a_cff_face_is_embedded_whole_as_opentype` (a CFF face built in the test), `icc::tests`;
  engine `current_layout_writes_a_matrix_as_a_cross_table`,
  `pdf_ua_by_default_and_pdf_a_on_request`; kittest `export_pdf_*` (the archival box).
  On 2026-12-01 (`feat/g53-export-leftovers`): a matrix is a tagged table (column-group
  headers spanning their columns with `ColSpan`, row headers `TH` with `Scope Row`, header
  `ID`s in an `IDTree` and `Headers` on every cell, so a row header names the levels above it);
  veraPDF 1.30.4, installed outside the repository, finds no failed rule in synthetic exports
  as PDF/UA-1 and PDF/A-2b ([render.md](render.md), "PDF"). `visual.export_data`: underlying
  data flattened as Microsoft Learn describes it, in BIcraft's reading (the other visible
  columns of the tables holding the visual's aggregated columns and measures, the visible
  measures of the tables holding its measures); an XLSX file starts with an `Applied filters:`
  row in BIcraft's words, and the result lists them. The viewer page (`bicraft-cli view`) exports:
  a visual's More options (⋯) › Export data and the page bar's Export to PDF run the same
  commands through the interaction route, and the viewer offers the file at
  `/api/download/<id>` ([view-snapshot.md](view-snapshot.md), "Exports"). Tests (each seen red
  first): render `a_matrix_is_tagged_as_a_table_with_spanning_column_headers_and_row_headers_per_level`;
  engine `underlying_data_is_flattened_to_the_rows_of_the_aggregated_columns_table`,
  `an_xlsx_export_starts_with_the_applied_filters_row`; view
  `offered_downloads_need_the_token_and_are_attachments`; CLI
  `a_slicer_click_on_the_page_recomputes_the_visuals` (now also exports data and a PDF from the
  page).
  On 2026-12-02 (`feat/g53-server-export`): exports from the server-mode viewer.
  `visual.export_data` and `report.export_pdf` take `out` as an option (without it the answer
  carries the file in base64 and nothing is written) and are read-only unless `out`, so readers
  run them over MCP; `Session::export_view` runs them under a view's own state (slicers,
  selections, View as) and returns the file. `bicraft-cli serve`'s viewer page offers Export data
  and Export to PDF to editors and readers (a reader passes `reader_check`), honours the report's
  `exportDataMode`, and offers the file to that view only at `api/download/<id>?v=<view>`,
  never writing into the workspace ([server-mode.md](server-mode.md) "Exports from the
  viewer"). Tests (seen red first): engine
  `without_out_the_file_comes_back_in_the_answer_and_nothing_is_written`,
  `a_views_export_follows_its_own_state_and_view_as`; mcp
  `readers_export_data_and_pdf_from_their_own_view_within_the_policy` (over HTTP).
  On 2026-12-12 (`feat/g53-reader-export-web`): the browser app on a server exports for every
  role. Its Export data dialog and File › Export › Export to PDF ask for no file name there
  (`Shell::view_exports`): `App::export_view` sends `Request::Export` to the tab's view, the
  browser shell posts it to the viewer's `api/interact`, fetches the offered file with the
  view's token and saves it as a download through a `blob:` link (Rust over `web_sys`, no new
  script); the answer comes back as the command's (`Update::Ran`), so the dialog says
  "Downloaded: <name>", and a refusal of the report's setting, of a reader's access or of a
  read-only viewer in EN or FR. `view_export_request` takes the app's PDF choices: a range or a
  list of page names, `hidden`, `pdf_a`, `high_contrast`. The desktop keeps its Save dialog
  ([server-mode.md](server-mode.md) "Exports from the viewer", [webui.md](webui.md)). Tests
  (seen red first): mcp `the_browser_apps_exports_reach_readers_as_downloads`,
  `a_readers_export_keeps_to_its_model_roles`; ui
  `a_served_reader_downloads_its_views_exports_without_naming_a_file`; web
  `an_export_offers_only_its_own_download_route`.
  Later on 2026-12-12 (`feat/g53-web-exports-2`): File › Export's Render to PNG, Print, Document
  the model and Convert reach readers too. On a server each asks for no file name: the app posts
  `{action: "export_png" | "print" | "document" | "convert", …}` to the view's `api/interact`;
  `view_export_request` maps them to `report.render` of the page (`render::png_on`, under the
  view's state), `report.export_pdf` (the PDF the browser prints from a hidden frame, downloaded
  when the frame cannot be set up), `model.document` as one file (`model_doc::document_on`) and
  a conversion of the view's saved file (`convert::convert_on`: a private session saves it under
  the server's temporary folder, a project zipped, the folder removed; no path in the answer).
  A reader under model roles is refused the documentation and the converted file
  (`ROLES_HIDE_EXPORT`, translated in the app): both hold what its roles hide and cannot be
  reduced; its PNG and PDF are evaluated through its roles. Readers without roles may convert
  (`Session::view_export_check`), since they may already download the saved file. The viewer
  offers PNG, HTML, Markdown, PBIX, PBIT and ZIP files (`bicraft_view::download_mime`). The
  desktop keeps its Save dialogs ([server-mode.md](server-mode.md) "Exports from the viewer",
  [webui.md](webui.md)). Tests (seen red first): mcp
  `the_browser_apps_other_exports_reach_readers_as_downloads`,
  `a_reader_under_model_roles_gets_no_export_holding_what_its_roles_hide`; ui
  `a_served_reader_downloads_the_backstage_exports_of_its_view`.
  Later on 2026-12-12 (`feat/g53-redact-download`): File › Export › Redact a copy is a download
  on a server too: the app posts `{action: "redact", data}`, `view_export_request` maps it to
  `file.redact` of the view's saved file (`redact::redact_on`: a session of its own writes the
  copy under the server's temporary folder, a project zipped, the folder removed; the answer is
  `file.redact`'s without `from`, `out` or any path). Same rule as Convert: refused to a reader
  under model roles (`ROLES_HIDE_EXPORT`, now naming the redacted copy, EN and FR), open to
  readers without roles and to editors. Save a copy as stays an editor's action: it writes the
  session, unsaved edits included, to a new workspace file that becomes the open one, so it has
  no file to download. The roles leak test now reads exported PDFs through
  `bicraft_render::pdf_read` (inflated content streams, glyphs through `ToUnicode`, outline and
  structure titles), not only as raw bytes, which show none of the drawn text. Tests (seen red
  first): mcp `the_browser_apps_redacted_copy_reaches_readers_as_a_download`, the redact cases of
  `a_reader_under_model_roles_gets_no_export_holding_what_its_roles_hide` and its decoded PDF
  check (red with a hidden name put in the PDF's page names on purpose; the raw check stayed
  green); ui `a_served_reader_downloads_the_backstage_exports_of_its_view` (Redact's Download).
  On 2026-12-13 (`feat/desktop-export-observations`): exports compared with Power BI Desktop
  2.160.1233.0 (Store, French display) on three synthetic PBIP projects
  ([formats/export-data.md](formats/export-data.md)). Desktop has **no per-visual Export data
  switch**: the Format pane's only per-visual control near it is the header's More options icon
  (`visualContainerObjects.visualHeader.showOptionsMenu` false, which BIcraft already reads and
  writes through `visual.format`), and in Desktop's editing view the visual still exports with it
  off. Desktop's Export data wrote a summarized CSV straight away (no underlying choice, no XLSX,
  even with underlying data allowed). `visual.export_data` now writes its CSV values as Desktop
  does: `true`/`false`, dates and date-times as `yyyy-mm-dd hh:mm:ss` whatever their format
  string, a number with a format string (column or measure) formatted by it without digit-group
  separators (`bicraft_locale::vb::format_ungrouped`) in `format_culture` (new, default the
  model's culture; Desktop uses its display culture), one without as its exact text.
  `query.export` keeps its own CSV text. Desktop's PDF (PDFium, PDF 1.4) has the same pages (hidden
  ones left out) and extractable Segoe UI text, but adds an 18 pt margin around each page and has no
  tags, outline or language; BIcraft keeps its page-sized, tagged files. Tests (each seen red
  first): engine `a_csv_export_writes_values_as_desktop_does` (Desktop's two CSV files),
  `cells_are_quoted_dated_and_lettered` (booleans); locale
  `ungrouped_formats_keep_everything_but_the_group_separator`.
  On 2026-12-15 (branch `feat/desktop-render-export`, Power BI Desktop 2.160.1233.0) Desktop's
  CSV of a table sorted by a text column of 90 synthetic words (case, accents, ligatures,
  symbols, digits, an empty text, a blank, six other scripts; `cargo xtask oracle-gen
  fluentparts`, exported with the new `oracles/render-oracle/export.mjs`) gave its text order:
  `-` and `'` passed over, symbols then digits then letters, `+ < = >` after `~`, case and
  accents ignored first, `æ œ ß` as `ae oe ss`, other scripts after Latin
  ([formats/export-data.md](formats/export-data.md#text-order)). `bicraft_locale::collation`
  (new) gives that order and the engine sorts text by it; an empty text is written `""`, a
  blank stays an empty field. Tests (each seen red first): locale
  `text_sorts_in_the_order_desktop_exported`, `hostile_text_keeps_a_total_order`; engine
  `a_csv_export_sorts_text_as_desktop_does` (both read
  `crates/engine/tests/desktop/export_text_order.json`).
  On 2026-12-15 (branch `feat/desktop-render-dax-order`, Power BI Desktop 2.161.732.0) DAX text
  comparisons were run on Desktop's engine (`cargo xtask oracle-gen fluentchecks`, queries
  through `oracles/interaction-oracle/replay.ps1`): `<`, `=`, `==` over 118 texts pairwise,
  `MINX`/`MAXX`/`CONCATENATEX` over ties, `TOPN` and `ORDER BY`
  ([formats/export-data.md](formats/export-data.md#dax-comparisons-of-text-desktop-21617320)).
  The evaluator's `cmp_text` now compares by `bicraft_locale::collation::compare_without_case`
  (case ignored in every script, accents kept, ligatures as their letters, `-` and `'` a last
  difference), so `<`, `=`, `MIN`, `MAX`, `TOPN` and `ORDER BY` follow Desktop; the collation
  orders acute before grave and sorts `Ǆ` as `dz`. Tests (each seen red first): engine
  `text_comparisons_follow_desktops_dax_order`, `text_min_max_topn_and_order_by_follow_desktop`,
  `cmp_text_is_the_collation_order_without_case` (all read
  `crates/engine/tests/desktop/dax_text_order.json`).
  Later on 2026-12-15 (branch `feat/g53-dax-text-one-spelling`) the evaluator's table
  constructor and the calculated columns it computes keep one spelling per value, the first
  met, under the model culture's `TextStorage` (en-US: ASCII case only), as Desktop's engine
  wrote `{"apple", "Apple"}` as `apple` twice; `SELECTCOLUMNS` and the other functions copy
  those values. Tests (each seen red first): engine
  `dax_texts_equal_up_to_ascii_case_take_the_first_spelling`, and
  `text_min_max_topn_and_order_by_follow_desktop` now compares the tie answers exactly and
  checks the observed `DISTINCT` count (110 of 118 words).
  On 2026-12-16 (branch `fix/g53-distinct-ascii-case`) `DISTINCT` and `VALUES` of a table, the
  groups of `SUMMARIZE` (and the rows of its levels) and `GROUPBY`, and the rows `INTERSECT` and
  `EXCEPT` match key text by that same storage identity (`TextStorage::equivalence_key` of the
  model's culture) instead of Unicode lowercase, so `Ω`/`ω` and `жук`/`ЖУК` stay two values while
  `apple`/`Apple` are one, the first spelling kept; `DISTINCT` of the 118 words gives Desktop's
  110 rows. `IN`, `CONTAINS`, `LOOKUPVALUE`, filters by value and `TOPN`'s ties still compare as
  `=` does. Tests (each seen red first): engine
  `distinct_and_grouping_tell_texts_apart_by_ascii_case_only` (storage engine on and off), and
  `text_min_max_topn_and_order_by_follow_desktop` now runs Desktop's `DISTINCT` query.
  On 2026-12-17 (branch `fix/g53-text-comparisons-observed`, Power BI Desktop 2.161.732.0) the
  rest of the DAX text comparisons were run on Desktop's engine (`cargo xtask oracle-gen
  daxcase`, new: an imported table of 322 texts, the 118 above plus every letter with the other
  accents and its capital, Greek and Cyrillic case pairs; 74 queries through `replay.ps1`;
  answers in `crates/engine/tests/desktop/dax_text_case.json`,
  [formats/export-data.md](formats/export-data.md#dax-comparisons-of-text-desktop-21617320)).
  `bicraft_locale::collation`: accents on one letter in Desktop's order (acute, grave, dot,
  circumflex, diaeresis, caron, breve, macron, tilde, ring, ogonek, double acute, cedilla,
  stroke), `ı` between `i` and `í`, a combining accent as its precomposed letter, and for DAX's
  `<` and `=` Greek tonos and dialytika as accents, `ς` as `σ`, `ё` next to `е`, `ґ`, `і`, `ї` in
  the Ukrainian alphabet's places; a column's own sort (`sort_key`) keeps Greek and the
  Ukrainian letters in code point order, as Desktop sorted the stored column. The evaluator: the
  columns `SELECTCOLUMNS`, `ADDCOLUMNS` and `UNION` compute keep one spelling per stored value
  (the first met; `UPPER` in a query included), `INTERSECT` of computed tables takes the second
  table's spelling; a model column against a constant (`=`, `==`, `<>`, `IN`, `CONTAINS`,
  `CONTAINSROW`, `LOOKUPVALUE`, in `FILTER`, filter arguments and row contexts, compiled
  predicates included) matches as the column stores texts, other values by `=`; the value index
  that `TREATAS` and tables of values used as filters look values up in keys texts by that
  storage identity (before, by Unicode lower case, which lost rows of a filter whose values
  differ only by case outside ASCII: `CALCULATETABLE(Words, Words[Word] <> "ωmega")` counted 233
  rows of 321); `ORDER BY` a model column sorts by the column's own order. Already as Desktop:
  `DISTINCT`, `SUMMARIZE`, `GROUPBY`, `EXCEPT`, `TOPN`'s ties (`=`), ranges. Tests (each seen
  red first): engine `text_order_of_other_accents_and_scripts_follows_desktop`,
  `text_matching_and_spelling_follow_desktops_answers` (storage engine on and off).
  Later on 2026-12-17 (branch `fix/g53-values-and-text-cases`, Power BI Desktop 2.161.732.0) the
  cases left were run on Desktop's engine (`cargo xtask oracle-gen daxmore`: a table of 164
  texts, 29 combining marks after `a`, `c`, `e`, precomposed letters, several marks on one
  letter, accents on two letters; a table of two text columns; 89 queries through
  `replay.ps1`; answers in `crates/engine/tests/desktop/dax_text_more.json`,
  [formats/export-data.md](formats/export-data.md#dax-comparisons-of-text-desktop-21617320)).
  The DAX validator refuses `VALUES`, `ALL` and `ALLNOBLANKROW` of a table expression or of a
  variable (`table-ref-expected`), as Desktop did, and takes a table's name, a query table's
  or a column ([formats/dax-functions.md](formats/dax-functions.md#values-all-and-allnoblankrow-take-a-reference));
  no template, quick measure or query BIcraft writes used such a form (one test did and now
  expects the refusal). `bicraft_locale::collation`: the marks' observed order (cedilla between
  ogonek and double acute, so after ring; the overlays, hook, double grave, inverted breve,
  horn, the marks below, perispomeni, ypogegrammeni), several marks on one letter adding up
  (`e` + U+0302 + U+0301 = `ế` = `e` + U+0335), the precomposed Latin Extended-B and
  Additional letters observed,
  U+034F passed over, a mark after no letter in a place of its own. The evaluator: a tuple on
  the left of `IN` matches texts as the columns store them when every item would alone, else by
  `=`; a variable counts as a constant only when its expression reads no column, measure, table
  or such variable (`Bind::C`). Already as Desktop: a stored column against a decomposed
  constant, `CONTAINS` over two columns, `TREATAS`, constants on both sides of `IN`. Tests
  (each seen red first, the collation, the tuple and the variable rule each reverted alone):
  dax `values_and_all_take_a_table_or_column_reference_only`,
  `infers_query_table_and_variable_columns`; engine
  `text_order_of_combining_marks_follows_desktop`,
  `combining_marks_tuples_variables_and_values_follow_desktops_answers` (storage engine on and
  off).
  Later on 2026-12-17 (branch `fix/g53-column-sort-marks`, Power BI Desktop 2.161.732.0) a
  stored column's own sort was read on a model we generated (`cargo xtask oracle-gen daxcol`:
  1,409 texts, every pair of two marks on one letter in both orders, three marks, marks after a
  capital and after no letter, U+034F in several places; `ORDER BY` both ways, `MIN`, `MAX`,
  `MINX`, `MAXX`, `TOPN`, `CONCATENATEX`, two table visuals sorted by the column and their Export
  data; answers in `crates/engine/tests/desktop/dax_text_col.json`,
  [formats/export-data.md](formats/export-data.md#a-stored-text-columns-own-sort-desktop-21617320)).
  The earlier column sorts were the order BIcraft's PBIX writer stores, read back by an engine
  that had not loaded the tables itself; after a refresh (`oracles/interaction-oracle/refresh.ps1`)
  the column, the visual and its export sort as DAX's `<` does, texts equal under `=` in an
  order that changed between loads. `bicraft_locale::collation` has one order again (the DAX
  key without the column-only branches), with the mark weights the 1,409 texts fit (ogonek =
  acute + grave, cedilla = acute + dot, double acute = grave + dot, the overlays after it, horn +
  hook above = perispomeni, `ø` among the pairs above) and a mark after no letter above every
  mark on a letter, more at the start of a text. `ORDER BY` a model column, a visual's sort and
  its export (`preview::sort_key`), and the storage engine's ranks behind `MIN` and `MAX`
  (`rank_table`, lower-cased code points before) use `collation::sort_key`: DAX's order, then
  code points. Tests (each seen red before its change): engine
  `order_by_a_stored_text_column_follows_desktops_own_sort` (storage engine on and off),
  `a_visual_sorted_by_a_text_column_and_its_export_follow_desktop`,
  `min_max_and_topn_of_a_stored_column_follow_desktop` (storage engine on and off). The
  `ORDER BY Words[Word]` answers of `dax_text_case.json` and `dax_text_more.json`, BIcraft's
  writer order, are no longer asserted.
  Later on 2026-12-17 (branch `fix/g53-writer-sort-order`, Power BI Desktop 2.161.732.0) the PBIX
  writer stores that order as a column's sort order. The linguistic collation and DAX's text
  order moved, unchanged, to a new foundation crate, `bicraft-collation` (below L0, used by
  `bicraft-vertipaq` and `bicraft-locale`), then became one order: the default collation's
  `SortKey` carries the weights the 1,409 texts fit, and `bicraft_collation::desktop` (re-exported
  by `bicraft_locale::collation`) is that key flattened (DAX's `=` without the ligature level,
  then that level, then code units). The `daxcol` model written again by this writer and opened
  without a refresh sorted, in `ORDER BY` both ways, both visuals and their exports, exactly as the
  file holds, which is Desktop's after-refresh order up to texts equal under `=`; `MIN`, `MAX`,
  `MINX`, `MAXX` and `TOPN` differed from their after-refresh answers only between such texts
  (`written_*` in `dax_text_col.json`). The 59 cultures' agreement is unchanged; tailorings and
  French accents move only the letters their rules name. The 2.160 `export_text_order.json`
  list sits in the same order under the earlier writer order, the earlier DAX order and this one.
  Tests (each seen red with the earlier collation): collation
  `the_default_order_is_desktops_own_sort_of_a_stored_column`, engine
  `the_sort_order_a_written_pbix_stores_is_desktops_own` (a written PBIX's `H$` order read back
  by `DataModelEditor::column_sort_order`).
- **What is left.**
  - A PAC run (Windows, not installed) and a validator run on exports of real reports; CFF faces
    are embedded whole, not subset. Print has no dialog of its own (page setup, printer): the OS's
    PDF application or the browser prints, and the browser's print from a hidden frame is not
    checked in every browser (the file is downloaded when it fails to load).
  - Faces whose `fsType` forbids embedding are drawn as outlines with invisible Helvetica text
    over them (searchable, not selectable as the face).
  - Underlying data: rows equal in every exported column are one row (the export groups, it
    has no row key); the related (many-to-one) tables' columns Learn also lists are not added,
    only those the visual uses; measures-only tables give no row-level data. The "Applied
    filters" row is BIcraft's wording, not checked against a workbook written by Power BI.
    Values are raw
    (numbers, ISO dates in CSV) rather than with their format strings; the current layout of a
    table is the summarized table, and its matrix has no subtotals.
  - Text order: over a column's values equal under `=`, `TOPN` keeps both and `MINX`, `MAXX`
    and a sorted `CONCATENATEX` keep the order met, where Desktop ranked them by the column's
    own order (whose order of such texts is not reproducible: it changed between loads).
    A tailoring matches precomposed letters only (a decomposed `a` + U+0308 in sv-SE sorts with
    `a`); Desktop was not asked
    ([formats/locales.md](formats/locales.md#collation)). Desktop's
    display culture (its language) is not known to a file, so `format_culture` defaults to the
    model's culture and the app does not pass its own language. Whether a visual whose header
    hides More options should refuse a reader's export (as a reader of the Power BI service
    cannot reach it) is a product decision; Desktop has no other per-visual switch. Desktop
    wrote neither underlying data nor XLSX to compare with.
  - In the browser app, Save a copy as writes into the workspace and makes the
    copy the open file, so it stays an editor's; a reader under model roles gets no model
    documentation, converted file or redacted copy (refused, not reduced to what its roles show).
- **Where.** `crates/render/src/{canvas,pdf,pdf_read,tables,ttf_subset}.rs`,
  `crates/engine/src/{export_pdf,export_data,preview,preview_filters,render,model_doc,convert,redact}.rs`,
  `crates/ui/src/{backstage,export_dialog,menus}.rs`, `apps/bicraft-web/src/web.rs`,
  `crates/view/src/{lib.rs,page.html}`, `apps/bicraft-cli/src/view_cmd.rs`.

### G54. Format visual pane in the sidebar (M11.22) — done, Desktop's shapes of the newer fx unchecked

- **Status.** Done 2026-11-09 on `feat/format-pane` (gap review item 9). Before, a visual was
  formatted from the contextual Visual ribbon tab (Title, Format visual, Axes, Series format,
  Conditional formatting, Tooltip page, Image buttons), each opening the generic parameters
  form, and the title's text was a JSON code box (the form drew `title`, declared JSON, as a code
  area with a `{ }` hint; the title only showed inside the visual picker's dropdown). Now the
  Build pane has Desktop's Build visual and Format visual sub-tabs (`crates/ui/src/format_pane.rs`):
  Visual and General cards, a search box, header switches, Reset to default (one command per
  card), the values read with `visual.props`; the ribbon keeps one Format button that opens the
  tab, the other formatting commands moved to the palette. `visual.set_title`'s form is a free
  text field holding the visual's title plus one field per property (the command takes them
  flat); title and subtitle take `font_family` and `underline` (subtitle `bold` and `italic`).
- **What is left.**
  - On 2026-11-18 the **fx buttons** landed (`crates/ui/src/conditional_dialog.rs`): beside a
    chart's Data colours › Colour (`data_color`), a table's or matrix's Values › Background and
    Text colour (`background`, `font_color`, with the series chosen) and a card's Callout value ›
    Colour (`font_color`), marked when `visual.props` lists a `conditional` there. The dialog
    offers Gradient (lowest, optional middle, highest colours), Rules (=, >, >=, <, <=, between,
    a colour each) and Field value, based on a measure or a summarized column; OK is one
    `visual.conditional`, Remove sends `rule: null`; it reads the visual's format back. Tests:
    `the_fx_*` in `format_ui_tests.rs` (seen red without the button, the send and the marker);
    captures `format-*-fx`, `format-*-fx-rules`, `format-*-fx-on`.
  - On 2026-11-19 **fx on more properties**: the General cards' Title and Subtitle text colour,
    Effects › Background and Visual border colour (Gradient, Rules, Field value), the Title and
    Subtitle text (Field value only: a title from a text measure or column, Microsoft Learn
    "Expression-based titles"), a chart's Data labels › Colour and a card's Category label ›
    Colour. `visual.conditional` names them `title_color`, `subtitle_color`,
    `visual_background`, `border_color`, `title_text`, `subtitle_text` (and `title_background`,
    with no row in the pane), `label_color`, `category_color`. The container's targets are one
    value for the whole visual, written in `visualContainerObjects.<object>` in the entry
    without selector, beside its plain properties (no series, no `apply_to`; an
    `{object, property}` target naming a container object the type has no visual object of that
    name goes there too); the label colours take the data colour's wildcard selector. The viewer
    draws them: the producer evaluates the whole-visual rules once in the visual's filter context
    without its grouping (`data.visual_styles`; a gradient whose stops have no value gives its
    lowest colour, since there is one value) and the label colours per point (`cell_styles`
    `label`, `cat`); column, bar and line charts' data labels and the card's category label use
    them. Tests: engine `container_targets_write_visual_container_objects`,
    `data_label_and_category_label_colours`, `container_and_label_conditional_formats_are_evaluated`,
    the M2.5 PBIR-in-PBIX and legacy PBIX save round trips; kittests
    `the_general_cards_fx_buttons_format_the_container`, `the_title_text_fx_takes_a_field`,
    `the_label_colours_have_their_fx`. Captures `format-fx-*`.
  - On 2026-11-20 the **dialog was completed** against Microsoft Learn ("Apply conditional
    table formatting in Power BI"): a table's and matrix's **Cell elements** card (Data bars,
    Icons, Web URL, each an fx button) opens the data bars dialog (Show bar only, minimum and
    maximum as the lowest / highest value or a number, positive and negative bar colours, axis
    colour, bar direction), the icons dialog (Rules: an icon list per rule with every icon of
    the sets drawn as the tables draw them; Icon layout left / right of data or icon only; Icon
    alignment; Style, an icon set filling three rules) and the web URL dialog (the field). The
    colour dialogs gained the gradient's Minimum / Center / Maximum as the lowest / middle /
    highest value or a number (a diverging scale with the middle colour), "How should we format
    empty values?" (don't format, as zero, a colour), Apply to (values only, values and totals,
    totals only) on tables and matrices, rules with a second condition ("If value >= 0 and < 50"),
    "is blank", Reverse colour (icon) order. A **preview** under the controls draws five sample
    values with the format, as the viewer evaluates it (RGB interpolation, first rule met, bars
    from the axis); its accessible name lists the samples and their colours. The viewer now
    draws data bars' axis line, right to left and Show bar only (`cell_styles` `bar.axis`,
    `axis_color`, `only`; before, they were written and read back but not drawn). Tests: engine
    `data_bars_axis_direction_and_bar_only_are_evaluated`,
    `dialog_conditional_formats_round_trip_through_pbip_and_pbix` (table and matrix, PBIP, PBIR
    PBIX, legacy PBIX); render `data_bars_draw_their_axis_and_show_bar_only`; the dialog's
    unit tests (rules, preview colours, read back); kittests
    `the_cell_elements_open_the_data_bars_icons_and_web_url_dialogs`,
    `the_data_bars_dialog_applies_its_settings`,
    `the_icons_dialog_applies_a_style_layout_and_alignment`, `the_web_url_dialog_applies_a_field`,
    `the_gradient_dialog_takes_numbers_blanks_and_totals`,
    `the_rules_take_a_second_condition_and_reverse_their_colours` (seen red with the card, the
    stops' numbers, Apply to and Reverse taken out); captures `condfmt-*`.
  - On 2026-11-25 **fx on axes, legend, gauges and KPIs, and Percent rules**
    (`feat/fx-bookmark-drill`): the X- and Y-axis Colour and Title colour, the Legend colour,
    a gauge's Target colour, Target label and Callout value colours, a KPI's Indicator colour,
    Goal and Distance colours and Colour coding's Good, Neutral and Bad colours have their fx
    button. `visual.conditional` names them `category_axis_color`, `category_title_color`,
    `value_axis_color`, `value_title_color`, `legend_color`, `target_color`,
    `target_label_color`, `callout_color`, `indicator_color`, `goal_color`, `distance_color`,
    `good_color`, `neutral_color`, `bad_color` (or their `{object, property}`); each is one value
    for the visual, written in the object's entry without selector ([pbir.md](formats/pbir.md)
    "Conditional formats of the container and of labels"), and refused on a type without that
    property. Rules take **Percent** bounds (`percent: true`, 0 to 100; the dialog's "Rule n
    type" Number / Percent), written as `Min + (Max - Min) * p/100` of the rule's field
    (BIcraft's shape from the semantic query schema). The producer evaluates them
    (`data.visual_styles`; a percent of the visual's lowest to highest value) and the renderer
    draws the axis label and title colours, the legend colour, the gauge's target, target
    label and callout and the KPI's indicator, goal, distance, good and bad colours. Tests:
    engine `whole_visual_targets_write_their_object_without_selector`,
    `rules_take_percent_bounds`, `whole_visual_colours_and_percent_rules_are_evaluated`; render
    `whole_visual_conditional_colours_are_drawn`; kittests
    `the_axes_and_legend_colours_have_their_fx`, `the_gauge_and_kpi_colours_have_their_fx`,
    `the_rules_take_percent_bounds`.
  - On 2026-11-27 **gradient Percent stops and the KPI's neutral colour** (`feat/g54-format`):
    a gradient's Minimum, Center and Maximum take a Percent (`{color, value, percent: true}`,
    0 to 100; the dialog's stop type Lowest / Number / Percent), the stop's `value` written as
    the Percent rules' `Min + (Max - Min) * p/100` expression over the gradient's input (an
    inference: no public shape) and read back only in that shape; the producer places the stop
    at that percent of the visual's lowest to highest value, the dialog's preview too. A KPI
    whose indicator equals its goal is drawn (value, trend area, status mark) in Colour coding's
    Neutral colour (`status.neutralColor`, or its fx) when one is set, else in the Good colour
    as before. Tests: engine `gradient_stops_take_percents`, `gradient_percent_stops_are_evaluated`,
    `preview::format::tests::gradients_and_rules`, the `dialog_conditional_formats_round_trip`
    PBIP / PBIR PBIX / legacy PBIX round trip; render
    `the_kpi_at_its_goal_is_drawn_in_the_neutral_colour`; ui
    `the_gradient_takes_percent_stops` (each seen red with its change undone).
  - **Checked in Desktop (2026-12-01, 2.160.1151.0, run g54d)** on a synthetic table, column
    chart and KPI BIcraft wrote, opened, formatted through the fx dialogs and saved: a Percent
    rule bound is a `RangePercent` of the field's lowest and highest value (`ScopedEval` /
    `Aggregation` 3 and 4 over `AllRolesRef`) with the fraction, not BIcraft's `Arithmetic`, with
    which Desktop drew the column chart empty; **fixed**: BIcraft writes Desktop's shape (rules
    and percent gradient stops) and still reads its older one (test
    `rules_take_percent_bounds`, `gradient_stops_take_percents`, seen red), and Desktop then
    drew the chart's rule colours ([pbir.md](formats/pbir.md) "Conditional formats of a table's
    values"). The rules' value types are Number and Percent; the gradient dialog has no Percent
    or Percentile stop (Lowest / Highest value or Custom), so Percentile stops are moot. The KPI
    (2.160's format pane: Trend axis › Direction "High is good" by default, "Low is good" the
    other; Good #1AAB40, Neutral #D9B300, Bad #D64554 shown as defaults) drew a value equal to
    its goal in the Good colour, as BIcraft does. Left: a gradient with a Percent **maximum**
    drew no colour in Desktop (a Percent minimum with the highest value drew), so BIcraft's
    Percent stops are only safe as a minimum; whether a set Neutral colour is used at the goal
    and the Low is good direction were not observed; the whole-visual targets' object shapes
    (no selector) were not compared with a file Desktop formatted.
  - Left (before 2026-12-01): these whole-visual and percent shapes (rules' bounds, gradient stops) are BIcraft's
    reading of the schemas; the KPI's `direction` (BIcraft reads every KPI as High is good); the legacy JavaScript viewer (`page.html`)
    does not draw the new targets; the new card's and button slicer's elements (Microsoft
    Learn's list; the engine takes them as `{object, property}`), icons by Field value (a custom icon from a URL), icon rules
    with an "else", the swatch (and the title's text box) still shown under an active format,
    title background drawn by the viewer (no title background is drawn at all yet), the
    pie, donut, treemap and area charts' per-point data label colours. The PBIR shapes of the
    container's and labels' formats follow the published schemas and Microsoft Learn; they were
    not compared with a file Desktop formats (black-box oracle to run).
  - On 2026-11-18 the Data colours card gained Desktop's **colour per series or value** under
    its own rows: one row per value field when a chart has several (`Y`, `Y2`), per legend value
    (`Series`), per category value for pies, donuts (`Category`) and treemaps (`Group`), and per
    category value when Show all (`dataPoint.showAllDataPoints`) is on. The catalog gives Show
    all to the line, area, funnel, scatter and map types only, so column and bar charts offer no
    per-category colours (Desktop 2.159 was not opened to compare). Values come from
    `column.values` (the first 100, a note when cut); each swatch writes `visual.series {target,
    color}` (`{field, value}` for a value), one undo step; the colour read back is the snapshot's
    `format.series_colors`; a row without its own colour shows the page's palette for its place
    (`bicraft_render::data_colors`, the same the renderer draws with, which also feeds the colour
    popups). Reset to default clears the card's own properties, not these per-series colours
    (the palette's Series format clears them). Tests: `the_data_colours_card_colours_each_value`
    (seen red without the rows), `the_data_colours_rows_follow_the_fields`; captures
    `format-*-colours` in `format_pane_screenshots`.
  - On 2026-11-17 the Visual group's cards were **generated from the visual catalog**
    (`bicraft_visuals`): each card is an object (`ObjSpec`) and its rows are the properties the
    catalog gives that object **for the selected type**, so the set of cards follows the type
    exactly (a pie no axis, a table no legend, a gauge a Gauge axis and a Target, a card a
    Callout value); a card's title is the catalog's object name, normalised and translated; each
    row writes one object property through `visual.format {objects}` (colour properties as
    `{color}`, numeric enumerations as numbers); a test
    (`the_visual_cards_follow_each_type`) checks every card's switch and rows name a property the
    catalog gives that type. `visual.axis` left the tab's commands (the cards write
    `visual.format`).
  - On 2026-11-17 the cards also **read their values back**: `visual.props` puts every plain
    object (no selector, no state) of the visual into `format.objects` as
    `{object, property, value}`, the value in the `visual.format` escape hatch's shapes (bool,
    number, text, `{color}`, `{literal}`, `{expr}`, `{solid}`); the values `format.objects`
    cannot write back (arrays such as a paragraph list) are left out. The pane finds a card's
    value there, so a switch, a list, a numeric list, a style button, a swatch and Reset to
    default all read what they wrote; a kittest
    (`the_generated_cards_controls_commit_their_object`) clicks each control kind of a column
    chart's generated cards and checks both the `visual.format` sent and the value read back.
  - Visual cards exist for every type of the Visualizations pane's gallery except the script
    visuals and RDL (and the non-data types: buttons, shapes, text boxes), which have General
    only and point to Format visual's form, where any catalog property can be written by name;
    a test (`every_gallery_type_has_visual_cards`) keeps the gallery and the cards in step.
    `image` keeps its own static card. The cards no longer carry every property of their object:
    the fx buttons and the per-series and per-category colours are still left (see above).
  - Not in the cards: General › Properties' size and position (the canvas does it), the
    divider and spacing of the title area, the header icons one by one, the tooltip's own text
    formatting, the analytics pane (`visual.analytics`, palette); the theme's colour grid has no
    tints and shades row; defaults shown when neither the visual nor the theme sets a value are
    BIcraft's reading of Desktop's, not measured.
  - Not compared with a file Desktop formats the same way (black-box oracle to run).
- **Where.** `crates/ui/src/{format_pane,panes,ribbon,control}.rs`,
  `crates/engine/src/visual_props.rs`, `crates/ui/src/tests/format_ui_tests.rs`.

### G49. Data view, query preview and See records (M11.17) — done

- **Status.** On 2026-11-06 (branch `feat/ui-data-view`): before, a table's rows were seen only
  through `dax.evaluate` in the answer window, a query's result only by loading it into a table
  (`table.import {m}`), and a data point's rows not at all. Both shells now have Desktop's Data
  view (`crates/ui/src/data_view.rs`): the Data pane's tables and queries, a virtualized grid
  paged from the new read `table.rows` (sort and filter as view state, from each header's menu;
  type tags; calculated columns computed by the DAX evaluator when the data does not hold them;
  cell selection, Ctrl+C as tab-separated text; the row count in the status bar), the Column tools
  on the Table tab (name, data type, format, summarization, data category, sort by column through
  `column.set`; New column and New measure on the formula bar, `column.add` taking the
  expression's type when `data_type` is left out), a query preview (`query.preview`, BIcraft's M
  evaluator, connectors only when allowed, refused to readers and without the server's network)
  and See records from a visual's right-click menu (`visual.records`, the point's values through
  the relationships). The three reads run shared and are skipped by recovery.
- **Filters (2026-11-18).** See records applies the report, page and visual filters and the
  slicers (`crates/engine/src/preview_records.rs`, as DAX `FILTER(ALL(..))` and
  `CALCULATETABLE(TOPN(..))` arguments); a condition that cannot filter rows (a measure, several
  tables) is listed in `not_applied`.
- **Measure filters, several tables, cross-highlight, text and number filters (2026-11-25,
  branch `feat/data-view-formula-bar`).** A filter on a measure or an aggregation keeps the
  visual's points it keeps (`CALCULATETABLE(FILTER(VALUES(<grouping column>) | SUMMARIZE(<records'
  table>, <grouping columns>), <condition>), <the column filters>)`, the measure computed under
  the other filters); a condition over several tables filters the records' rows with the other
  tables' columns through `RELATED` (when they are on the one side of active relationships); a
  visual cross-highlighted by another visual's selection shows the rows of its highlighted part
  (`cross_highlight` names the source; BIcraft's choice, not compared with Desktop yet). The Data
  view's header menu has Text, Number and Date filters (Equals, Begins with, Ends with, Contains,
  Greater than, Between…, Is blank, Custom filter…) and the Custom filter window (two tests, And
  or Or), sent as `table.rows` conditions (new ops `ends_with`, `not_ends_with`, and `any` for
  Or). Tests: `see_records_applies_the_filters_and_the_slicers`,
  `see_records_applies_a_condition_over_several_tables`,
  `a_measure_filter_on_a_card_is_named_not_applied`, `see_records_follows_a_cross_highlight`,
  `table_rows_reads_a_literal_table_with_a_calculated_column`,
  `a_headers_menu_has_text_and_number_filters`.
- **Cards, unreachable grouping columns, the records' table, sorting (2026-11-27, branch
  `feat/g49-filters`).** A measure filter on a card (no grouping column the records' table
  reaches) is computed once under the other filters, as the visual evaluator filters its one
  row: when it fails the card is blank and the records are empty (`FILTER(ALL(<a column>),
  FALSE())` in `query`), else every row is kept. Grouping columns the records' table cannot reach
  through `RELATED` (a table with no relationship, a table on the many side) no longer make the
  query fail (`SUMMARIZE` refused them): they do not filter the records' rows, and a point of the
  reached columns is kept when one of its combinations with their values meets the condition
  (`NOT(ISEMPTY(FILTER(VALUES(<their columns>), <condition>)))`, the measure computed per
  combination). The records' table is now the table the first measure's expression reads (the
  one `RELATED` reaches the others from when it reads several, its home table on a tie, the
  measures it calls followed when it reads no column), so a measure kept in another table than
  its columns' shows its columns' rows; when the measure has a detail rows expression, the
  records are that expression's rows under the point and the filters (`detail_rows: true`). A
  preview's and the records' header menus sort the rows read (view state, no request, Clear
  sort back to the order read). Tests:
  `a_measure_filter_on_a_card_keeps_or_drops_its_records`,
  `a_measure_filter_applies_to_columns_related_cannot_reach`,
  `see_records_reads_the_table_of_the_measures_columns`,
  `see_records_shows_a_measures_detail_rows` (engine),
  `see_records_rows_sort_from_a_headers_menu` (UI). Unobserved in Desktop, BIcraft's choices:
  the tie rule of the records' table when a measure reads several tables, what Desktop's See
  records shows for a card whose measure filter fails (BIcraft: no rows), whether Desktop puts a
  detail rows expression's rows under the visual's filters as BIcraft does, and whether Desktop's
  records window sorts.
- **The clicked measure, conjunctions (2026-11-30, branch `feat/g49-g64-g75`).** See records
  follows the measure of the clicked mark: a column or line chart's mark names its value's data
  column in its hit (`measure`, which `view.interact` ignores), the app sends it, and
  `visual.records {measure?}` (that data column, or a measure's name; default the first
  measure) takes the records' table and the detail rows expression from it; the answer names
  the `measure` followed. A conjunction that cannot be applied whole (a measure condition `&&` a
  condition on a column the visual does not group by; a condition over a table `RELATED` cannot
  reach `&&` others) is applied as its conjuncts, each on its own: a column conjunct as a column
  filter, which the evaluator carries through the model's relationships (both ways and
  many-to-many included), a measure conjunct over the visual's points. Tests:
  `see_records_follows_the_clicked_measure` (engine),
  `conjunctions_that_cannot_apply_whole_apply_as_their_conjuncts` (unit),
  `see_records_shows_the_rows_behind_a_data_point` (UI, the measure sent).
- **Rows under `||` and `NOT`, a table's clicked value, sorting the whole source (2026-12-01,
  branch `feat/g49-records-2`).** A measure condition that also reads columns the visual does not
  group by, under `||` or `NOT`, is tested per underlying row: `FILTER(SUMMARIZE(<the records'
  table>, <the reached grouping columns>, <those columns>), <condition>)`, the columns read from
  the row and the measure being the row's point's (`CALCULATE(<measure>, REMOVEFILTERS(<those
  columns>), <the filters on them>)`), when the records' table reaches those columns
  (BIcraft's choice: Desktop's filter pane does not write such conditions, and the visual
  evaluator leaves a condition mixing columns and measures unapplied). Each `not_applied` reason
  now ends with the condition written out. A table's value cell names its data column in its hit
  (`measure`), so See records from a cell follows that value's measure (area and combo charts
  already did, through the line and column marks). `query.preview` and `visual.records` take
  `sort: {column, descending?}`: the whole query (`Table.Sort` before `Table.FirstN`) or all the
  records (`ORDER BY`) sorted before the row limit; the Data view's header menu sends it when the
  grid holds fewer rows than the source (`truncated`), and sorts the rows it holds otherwise.
  Tests: `a_measure_condition_reading_an_ungrouped_column_applies_under_or_and_not`,
  `a_condition_not_applied_is_named`, `previews_and_records_sort_over_the_whole_source`
  (engine), `a_tables_value_cell_names_its_measure` (render),
  `a_cut_preview_sorts_over_the_whole_source` (UI).
- **Tables `RELATED` cannot reach under `||` and `NOT`, a matrix cell's measure (2026-12-02,
  branch `feat/g29-g49`).** A condition over several tables some of which `RELATED` cannot reach
  from the records' table (no relationship, the many side, many-to-many), under `||` or `NOT`, is
  applied as the visual evaluator now applies it (`preview_eval_cross.rs`): each table filtered
  by the condition's part over the columns it reaches, a row kept when some values of the other
  columns meet the condition with its own. The records' query holds one `FILTER(<table>, VAR … RETURN
  NOT(ISEMPTY(FILTER(<ALL of the other columns, crossed>, <condition>))))` for each table the
  evaluator filters. A matrix value cell names
  its value's data column in its hit, so See records from a cell follows that measure. Tests:
  `a_condition_over_a_table_related_cannot_reach_applies_under_or_and_not` (the records and the
  card's value agree), `a_condition_not_applied_is_named` (now on a measure condition reading an
  unreachable column, the case still not applied), `matrix_row_headers_select_their_member`
  (render). BIcraft's reading of a filter table over columns of tables no table reaches together,
  not compared with Desktop.
- **Left.** A measure condition reading a column the records' table cannot reach, or on a visual
  grouped by such columns, is still named in `not_applied`.
  Grouping columns `RELATED`
  cannot reach are taken not to filter the records' table, which is wrong when they do through a
  bidirectional or many-to-many relationship; on a visual grouped only by such columns the check
  asks whether any of their values meets the condition, not the clicked point's. Marks with no
  per-measure point still follow the first measure: a pie or donut of several measures (its
  slices have no grouping value, so no point to select), scatter charts (a point stands for its
  X, Y and size measures together), maps and BIcraft's own visuals. A sort of a preview or of records
  orders by one column; the rows returned stay capped (up to 10,000), and a sorted source is
  read whole by the evaluators (within their row caps) unless its connector folds the sort; the grid has no column statistics (Desktop
  shows none in the Data view either, but Power Query's profile is G46's row); the filter menu lists the
  first 1,000 distinct values (a search narrows them); its Text, Number and Date filters are
  sections of the menu, not Desktop's submenus, and their test names are BIcraft's own, not
  checked against Desktop's menu; sorting or filtering on a calculated column the data does not hold
  computes it over at most 2,000,000 rows; Format offers a fixed list of format strings (the
  Column tools have no custom format box or decimal places spinner); New table and Mark as date
  table stay on the Table and Model tabs' forms (Manage relationships has its dialog since
  2026-11-20, G61).
- **Effort.** M (done).

### G52. Rich content: text boxes, images, buttons, page format (M11.20) — done

- **Status.** On 2026-11-06 (branch `feat/ui-rich-content`): before, a text box's text, an
  image, a button's action and a page's background could only be written through `visual.format
  {objects}` JSON or kept from Desktop's files; no image could be stored. Now: seven commands
  (`textbox.add`, `textbox.set`, `image.add`, `image.set`, `button.add`, `visual.set_action`,
  `page.format`, all journaled as lines) write what Desktop writes
  ([formats/pbir.md](formats/pbir.md), "Text boxes, images, buttons and page format"), with an
  **Insert** ribbon tab, the text box editor in place on the canvas with its toolbar, the Buttons,
  Image, Action and Page format windows, and Ctrl+click on buttons in editing (a reader's plain
  click). Image bytes are checked by content, capped at 16 MB and decoded before they are stored;
  SVG references outside the bytes are no longer followed by the renderer (it used to read a file
  an SVG named, `svg_references_outside_the_bytes_are_not_read`). The viewer acts on web URL
  buttons; text boxes draw bulleted and numbered paragraphs.
- **Left.**
  - Lists are written as `listType` on the paragraph, a key BIcraft chose: no Desktop file with a
    list has been read (the public theme schema's `paragraphs` has no list key). Desktop is
    expected to ignore it and show plain paragraphs; a black-box check with the layout oracle is
    the next step.
  - Bookmark actions are applied since 2026-11-18 (`view.interact` `button` → `Bookmark`,
    `crates/engine/src/interact.rs`, G55); Q&A buttons are refused ("Q&A is not available in
    BIcraft"; Q&A is out of scope, and no small step short of a Q&A engine is open).
  - Button states drawn 2026-11-20 ([formats/buttons.md](formats/buttons.md),
    `crates/render/src/states.rs`, tests `buttons_tests.rs`, `buttons_ui_tests.rs`): the app tells
    the renderer where the pointer is and draws the page again over a button, shape or navigator
    button that has an On hover or On press look; a drillthrough button is disabled without one
    selected point (its disabled look, else dimmed to 45 %, BIcraft's choice), takes no click and
    shows its enabled / disabled tooltip; conditional (fx) destinations and tooltips
    (`visual.set_action {destination_field, tooltip_field}`) are evaluated by the snapshot and
    followed by the readers; the Format pane's "Apply settings to: State" writes the state picked.
    Fill images, custom icons, glow and shadow per state and the button's tile shape drawn
    2026-11-27 ([formats/buttons.md](formats/buttons.md) "Shape, glow and shadow of an action
    button"; snapshot `button.shape`, `button.show_glow`…, `fill_image`, `icon_image` per state;
    the Format pane's Shape, Glow and Shadow cards for buttons; render tests
    `action_buttons_draw_their_state_shadow_glow_and_shape`,
    `action_buttons_draw_their_state_fill_image_and_custom_icon`, seen red). Left: the Data
    function action (Fabric user data functions: out of scope); `page.html` (the legacy JS
    viewer, slated for removal) draws no state at all, not the disabled one either; exports have
    no pointer, so they draw the default and disabled states only; a custom icon placed above,
    below or custom, Icon size and the icon margins are not drawn (left or right of the text, at
    the built-in icon's size); a fill image is not cut to a tile shape; no command writes fill
    images or custom icons (kept from files); the fx `expr`, the 45 % dim, the effect defaults
    and the image placement not checked against Desktop.
  - Insert › Shapes landed on 2026-11-19 (`shape.add`, the 23 `tileShape` values of the theme
    schema's `visual-shape`; the Format pane's Shape, Rotation, Fill and Outline cards; the
    renderer draws each tile, `crates/render/src/shapes.rs`). Seen in Desktop 2.160.1151.0 on
    2026-12-01 without adjustments ([formats/pbir.md](formats/pbir.md) "Shapes in Desktop"): the
    default rounded and cut corners and the arrow head now take Desktop's sizes; the heart, the
    speech bubble and small offsets of the pentagon, hexagon, parallelogram and octagon still
    differ; how a written adjustment maps to a size, a turned shape and text in a shape were not
    compared; the Format pane offers Rounded corners for every tile (the other adjustment
    properties of the theme schema are read but have no control); text inside a shape is drawn
    since 2026-11-20 (upright, `rotation.textAngle` not applied); the legacy JS viewer still draws
    every shape as a rectangle.
  - The editor lays the text out with the app's bundled faces (the page uses the run's family),
    one alignment for the whole box only when every paragraph shares it, list markers as an
    indent; Desktop's editor has its own font list and paragraph spacing.
  - Images: BMP is not read; WebP is stored with a warning (Desktop's dialog does not offer it);
    the browser takes images from the workspace's files (no upload from the page itself).
  - Desktop's insertion positions are not reproduced (new items are centred on the page).
- **Effort.** S–M for what is left (lots 8 and 10, on which it waited, landed).

### G55. Bookmarks and Sync slicers panes (M11.24, M11.25) — done, button effects and a drilled matrix unchecked

- **Status.** On 2026-11-17 (`main`, unmerged): Desktop's last two report panes. **Bookmarks**
  (`crates/engine/src/bookmarks.rs`, `crates/ui/src/bookmarks_pane.rs`): the report's bookmarks in
  their saved order with groups foldable; Add / View / Update / Rename / Delete / Group / Ungroup,
  the in-group moves and Desktop's Data / Display / Current page options (written as the PBIR
  `suppressData` / `suppressDisplay` / `suppressActiveSection` flags; Current page off by default).
  A bookmark is captured as Desktop's PBIR `bookmark` document (`explorationState` with the active
  page, the hidden visuals' `display.mode` and the filters as `{"byName": {...}}`), kept in
  `report.bookmarks`, its order and groups in `definition/bookmarks/bookmarks.json`
  (`bookmarksMetadata` 1.0.0, `report.resources`); `bookmark.apply` restores the captured states
  within the options in one undo step. **Sync slicers**
  (`crates/engine/src/slicer_sync.rs`, `crates/ui/src/sync_pane.rs`): the report's slicers page by
  page, a group name, the Fields / Filters options and Synchronize / Unsync, writing each
  slicer's `visual.syncGroup` (`groupName`, `fieldChanges`, `filterChanges`) kept in
  `visual_extra` and written back by the PBIR writer; `slicer.sync_list` lists the groups. Both
  panes are closed until their strip is clicked (`panes.bookmarks`, `panes.sync`).
- **Left.**
  - Reader bookmarks done 2026-11-18 (`crates/engine/src/interact_bookmark.rs`, the renderer's
    `bookmark_nav_body`, `crates/ui/src/tests/navigator_ui_tests.rs`): `view.interact {action:
    "bookmark"}`, Bookmark buttons and the bookmark navigator apply a bookmark to the view only
    (page, per-visual visibility and filter overrides within Data / Display / Current page;
    `applyOnlyToTargetVisuals`; `reset` clears them; the report, its revision and dirty flags never
    change). The bookmark navigator is drawn (its group or every bookmark, the applied one
    highlighted); the page navigator leaves out hidden and tooltip pages unless its options show
    them and follows its orientation; in the editor both act on Ctrl+click, as buttons do.
    `allowDeselectionBookmark` / `deselectionBookmark` / `hideDeselectedBookmark` applied
    2026-11-20 (a click on the selected button launches the deselection bookmark or sends
    `view.interact {action: "bookmark_deselect"}`). Not applied: Desktop's captured drill states
    and cross-highlights, a page navigator's per-page `showPage`.
    The Bookmarks pane's View still writes the report (a reader could go through
    `view.interact`); `page.html` does not draw the bookmark navigator.
    Cross-highlights in bookmarks landed on 2026-11-24 (G29, `interact_highlight.rs`). **Drill
    states** since 2026-11-25 (`crates/engine/src/interact_drill.rs` "Bookmarks",
    `bookmarks.rs`): `bookmark.capture` / `bookmark.update` write a drilled visual's active
    levels (`singleVisual.activeProjections`), a matrix's expansion (`expansionStates`) and
    the drilled values (`filters.byExpr`, `howCreated` 2), and `bookmark.apply` and
    `view.interact {action: "bookmark"}` restore the view's drill, resetting it on a bookmark
    without one ([pbir.md](formats/pbir.md) "Bookmarks"). Test
    `a_bookmark_captures_and_restores_the_drill`. The drill mode since 2026-11-27, as a
    formatting-object update of BIcraft's own (`singleVisual.objects.merge.bicraftDrill`, valid
    against the bookmark schema, which has no property for it; [pbir.md](formats/pbir.md)
    "Bookmarks"), restored on and off by `bookmark.apply` and `view.interact` (test
    `a_bookmark_round_trips_the_drill_mode`, seen red). **Checked in Desktop (2026-12-01,
    2.160.1151.0, run g55d)** on a synthetic column chart drilled into one category and
    bookmarked: Desktop keeps the level drilled into `active` with the shown one (in
    `visual.json` and in `activeProjections`), with the `Drill` filter on it, and draws the shown
    level labelled with the value drilled into; it saves no drill mode, and applying a bookmark
    leaves the mode on or off as it was ([pbir.md](formats/pbir.md) "Bookmarks"). Fixed to match:
    BIcraft writes and reads that shape (it had read Desktop's file as both levels expanded) and
    no longer writes or applies its `bicraftDrill` object (tests
    `a_drill_reads_and_writes_desktops_saved_shape`, `a_bookmark_leaves_the_drill_mode_as_it_was`,
    seen red). Left: Desktop's extra bookmark content (`howCreated: 0` entries for the visual's
    other fields, `visualType`, `options.targetVisualNames` /
    `preserveNewVisualVisibility`, `outspacePane`, schema 2.2.0) is not written; a matrix drilled
    into a member was not checked; a chart hierarchy with no `active` flag shows its top level in
    Desktop but every level in BIcraft (G51).
  - Slicer selections done 2026-11-19 (`crates/engine/src/interact_bookmark.rs`,
    `bookmarks_slicer_tests.rs`, kittest `a_bookmark_captures_and_restores_a_slicer_selection`):
    `bookmark.capture` / `bookmark.update` write each slicer's selection as the session shows it
    (a reader's click included) as `singleVisual.objects` (`merge.general` filter, `merge.data`
    range properties, `remove` of `general.filter` when nothing is selected;
    [pbir.md](formats/pbir.md) "Bookmarks"); `bookmark.apply` writes it back into the slicer and
    drops the reader's own selection of it; `view.interact {action: "bookmark"}` makes it the
    reader's applied selection; both within the Data option. Kept by PBIR, PBIX and the legacy
    layout. Left: the empty-slicer shape
    (`remove`) is inferred from the schema, not seen in a Desktop file; text-slicer searches
    (`selfFilter`) are not captured.
  - Navigator styles done 2026-11-19 (`crates/render/src/bodies.rs`, `snapshot_visual.rs`,
    [render.md](render.md)): per-state `fill`, `outline`, `text`, `accentBar` (the
    `default` and `selected` states the report theme schema documents) and `layout.cellPadding`.
    Hover and press states drawn per navigator button since 2026-11-20 (press over hover over
    selected over default). Shapes, glow and shadow since 2026-11-25 (`feat/fx-bookmark-drill`):
    the navigator's `shape` object (`tileShape` and its corner adjustments, no selector) gives
    every button the shape visual's outline, filled and outlined along it; the per-state `glow`
    and `shadow` objects (report theme schema 2.159) reach `navigator.styles` and the renderer
    draws a glow (three widening strokes, the accent colour and 50 % transparency unless set)
    and a shadow (the outline moved by distance and angle, 3 px at 45° and 70 % transparency
    unless set) under each button; the Format visual pane has Shape, Shape glow and Shape shadow cards for
    both navigators (EN/FR). Tests: engine `navigator_shape_glow_and_shadow_reach_the_snapshot`,
    render `navigator_buttons_draw_their_shape_shadow_and_glow`, kittest
    `a_navigators_shape_glow_and_shadow_cards_format_it`. Left: these drawing defaults are
    BIcraft's (no public source gives Desktop's), inner shadows are drawn as outer ones (the
    action button's glow, shadow and shape are drawn the same way since 2026-11-27, G52), text alignment, theme `visualStyles`
    for navigators, Desktop's own default look; not compared with Desktop 2.159.
  - Sync groups are applied by the readers (checked 2026-11-18; the propagation existed since
    M8.3, this entry was stale): a click on a slicer item reaches every slicer of its group on
    every page, in the app and in the browser viewer, so another page shows the synced slicer
    ticked and its visuals filtered (`filterChanges`; oracle rule 6: joining a group copies no
    selection). Fields on (`fieldChanges`, M11.25, 2026-11-18): a field bound, removed or moved
    on a slicer of the group goes to the group in the same command, one undo step
    (`crates/engine/src/slicer_sync.rs`, tests `slicer_sync_view_tests.rs`,
    `sync_ui_tests.rs`, seen red then green); a group name typed in another case joins the
    existing group. Left: a slicer joining a group with Fields on is not aligned on the others'
    fields until the next change, and `fieldChanges` is inferred from the option's name, not
    checked against Desktop (the interaction oracle does not cover it).
  - No chapter or personal bookmark (service only: out of scope).
  - The three panes were laid out from `docs/design.md` §5 and the product's documented behaviour,
    not from a screenshot: the strips, pane widths, row heights, labels and their order have not been
    compared visually with Power BI Desktop 2.159 in this batch. Only the engine, the kittest checks
    and the CI gate are evidence here.
- **Effort.** S for what is left (button effects and a drilled matrix to compare in Desktop;
  the drilled-chart bookmark and the drill mode were checked on 2026-12-01); the reader's bookmarks and sync groups landed on
  2026-11-18, slicer selections in bookmarks and navigator styles on 2026-11-19, drill states
  in bookmarks and navigator shapes, glow and shadow on 2026-11-25.

### G56. Analytics beyond reference lines (2026-11-18)

- **Done (2026-11-18).** The Visualizations pane has Desktop's Analytics tab
  (`crates/ui/src/analytics_pane.rs`): a card per analytics kind the visual type allows, Add,
  options and Remove, each gesture one `visual.analytics` (one undo step), no tab for readers.
  `visual.analytics` takes `kind: "error_bars"` (`objects.error` per series: measure or
  aggregation bounds, `relative`, bar, marker, line-chart band), `ratio_line` (`ratioLine`) and
  `symmetry_shading` (`plotAreaShading`); the snapshot gives `data.error_bars`. The renderer draws
  error bars on clustered columns and bars and on lines, the line band, the scatter's constant
  and statistic lines, its ratio line and its symmetry shading.
- **Error bars per series, stacked and combo (2026-11-27, branch `feat/g56-errorbars`).** With a
  legend every legend series gets its bars at its own points, in its colour when the bars match
  the series' colour, else the error-bar formatting (the legend's value holds the one entry,
  `crates/render/src/data.rs`). On stacked and 100% columns and bars each series' bars sit at the
  top of its segment, each bound as far from that top as from the series' value: the `error`
  object has no property that chooses the stack's top or the segment's, so this is BIcraft's
  reading ([formats/pbir.md](formats/pbir.md) "Chart specifics"). Both combo charts draw them on
  the columns (clustered or stacked) and on the line. Render tests
  (`crates/render/src/analytics_tests.rs`) check each series' caps at its own bounds and bar in
  its colour, no cap inside a stacked segment where its unshifted bounds would be, and both
  parts of a combo; each failed before the change.
- **Combo line with a legend (2026-12-02, branch `feat/g33-g56-g62`).** A combo chart's line,
  one series summed over the legend's rows, takes its error bounds summed the same way and shows a
  bound only where every row of the category has one (BIcraft's reading, exact for bounds that add
  up like the line's measure; `crates/render/src/data.rs`). Render test
  `a_combo_line_with_a_legend_draws_its_error_bars`, failing before. Stacked areas: the public
  theme schema 2.159 gives no area chart an `error` object, so Power BI has no error bars there
  and `visual.analytics` refuses them; nothing to draw.
- **Left.** The `errorRange` shape, the error bars' defaults and the stacked placement are
  BIcraft's reading (no public source; "relative = value + bound" from community notes), not
  checked against a file Desktop saved or Desktop's drawing. No constant X line on a categorical
  axis.
- **Anomaly detection (2026-11-19).** `visual.analytics` takes `kind: "anomaly_detection"`
  (`objects.anomalyDetection`, the theme schema's properties, `selector.metadata` the series),
  refused where Microsoft Learn says Power BI has none (not a line chart, a legend, several or
  secondary values, beside a forecast or a min, max, average, median or percentile line). The
  Analytics tab has a Find anomalies card. The preview gives `data.anomalies` and the renderer
  draws the expected range and the markers: BIcraft's own estimate (a moving median and the
  residuals' median absolute deviation, `crates/render/src/anomaly.rs`), labelled as such in the
  card, the render note and the data, never Power BI's SR-CNN result. Left: the sensitivity's
  `transform` and the selector are BIcraft's reading, not checked against a file Desktop saved;
  the time-series axis is not required.
- **Anomaly explanations (2026-11-27, branch `feat/g56-errorbars`).** `visual.explain_anomaly
  {page, visual, point?, compare?, fields?, top?}` (`crates/engine/src/visual_analyze.rs`,
  [analyze-point.md](analyze-point.md#explain-an-anomaly)): BIcraft's own explanation, labelled
  as such. By default each candidate field's values go through the same detection as the line and
  the field is scored by how much of the deviations from their expected values one value carries
  (`visual.analyze`'s change score, with the expected value for the previous point); `compare:
  "previous"` is `visual.analyze`'s change. The app: an anomaly's right-click › Explain the
  anomaly (EN, FR), shown only on a flagged point. Checked: engine tests on a synthetic star (the
  planted region ranks first, ahead of the channel and the related table's colour; ordinary
  points refused) and a kittest (the entry only on the anomaly, its point sent). Left: no
  comparison with Desktop's explanations, Explain by's fields are not kept in the report, and a
  left click on the marker only selects the point.
- **Effort.** S–M.

### G58. Get data and the Navigator (2026-11-18)

- **Reclassified (2026-12-02).** What matters for interoperability is that the Navigator's M
  refreshes and opens in Desktop's editor; its step names and layout may stay BIcraft's own.
- **Transform data (2026-11-18).** The Navigator's Transform data and Home › Transform data now
  open the Power Query editor (lot 12, G67).

- **Done (2026-11-18).** Home › Get data opens a source gallery (Excel workbook, Text/CSV, JSON,
  Folder, Enter data, Blank query); the Navigator lists a source's items (`source.navigate`:
  sheets, tables and defined names, CSV with a guessed separator and encoding, JSON lists and
  records, a folder's files and a combined CSV item) with check boxes, a search and a preview
  (`query.preview`); Load sends one `source.load` (one undo step, all or nothing). M shapes:
  `crates/data/src/m/navigate.rs`, [formats/data-sources.md](formats/data-sources.md).
  `source.navigate` is a read open to readers, its paths resolved in the workspace like
  `query.preview {data_root}` (`roles_tests.rs` `UNGATED_READ_PATHS`).
- **Connectors in the gallery (lot 11).** SQL Server database (G68), Web, OData feed, SharePoint
  folder and SharePoint list (G69).
- **PostgreSQL database (2026-12-02, G21).** A gallery button (server, database, optional SQL
  statement, user and password) runs `source.credentials {kind: "postgresql"}` then
  `source.navigate {kind: "postgresql"}`; Home › Transform data › Data source settings lists the
  server and edits or clears its user and password.
- **MySQL database (2026-12-02, G21).** A gallery button (server, database, optional SQL
  statement, user and password) runs `source.credentials {kind: "mysql"}` then
  `source.navigate {kind: "mysql"}`; Data source settings lists the server and edits or clears
  its user and password ([formats/mysql.md](formats/mysql.md)).
- **Parquet file (2026-12-02, G21).** A gallery button beside JSON picks a `.parquet` file;
  `source.navigate {kind: "parquet"}` lists it as one item, `Parquet.Document(File.Contents(path))`
  with no type step ([formats/parquet.md](formats/parquet.md)).
- **Snowflake and Databricks (2026-12-10).** Gallery buttons (Snowflake: server, warehouse,
  optional role and database; Databricks: server hostname, HTTP path, optional catalog; both an
  access token) run `source.credentials {kind: snowflake | databricks, server, token}` then
  `source.navigate {kind: snowflake | databricks}`, which lists the tables and views
  (`database.schema.table`) with their navigation queries; the token typed is kept for the host
  in memory and used before `BICRAFT_SNOWFLAKE_TOKEN` / `BICRAFT_DATABRICKS_TOKEN` by previews,
  loads, refreshes and DirectQuery; Data source settings lists the host and edits or clears its
  token ([formats/data-sources.md](formats/data-sources.md), *Snowflake* and *Databricks*).
  Tested against the fake account and warehouse only, not a live Snowflake or Databricks account.
- **Azure databases (2026-12-12, G21).** Five entries after IBM Db2: Azure SQL database, Azure
  Synapse Analytics SQL and Azure SQL Managed Instance (`source.navigate {kind: sqlserver}`,
  `Sql.Database`), Azure Database for PostgreSQL and Azure Database for MySQL (`{kind:
  azure_postgresql | azure_mysql}`, `AzurePostgreSQL.Database` / `AzureDatabaseForMySQL.Database`,
  no SQL statement), each with its own server hint and sign-in note (EN, FR); the password field
  of the PostgreSQL and MySQL ones takes an Entra access token. Tested against the fake servers
  only (`the_azure_sql_entries_write_sql_database_and_read_rows`,
  `the_azure_postgresql_entry_writes_its_function_and_loads_rows`,
  `the_azure_mysql_entry_writes_its_function_and_loads_rows`, `the_azure_entries_speak_french`).
- **Amazon Redshift (2026-12-12, G21).** An entry after the Azure ones (`source.navigate {kind:
  amazon_redshift}`, `AmazonRedshift.Database(server, database, [Implementation="2.0"])` then
  Learn's schema and table steps, no SQL statement), with its server hint (default port 5439) and
  sign-in note (EN, FR). Tested against the fake PostgreSQL server only
  (`the_amazon_redshift_entry_writes_its_function_and_loads_rows`).
- **XML file (2026-12-10).** A gallery button beside JSON picks a `.xml` file;
  `source.navigate {kind: "xml"}` lists the root element and each nested element path as a table
  (`root/child/…`) over `Xml.Tables(File.Contents(path))`, each nested path's tables appended,
  the columns holding nested tables removed so every item loads; step names are BIcraft's own
  ([formats/data-sources.md](formats/data-sources.md), *Navigator*). The document goes through
  `Xml.Tables`'s caps (no DTD, node and depth caps).
- **SAP HANA database (2026-12-13, G21).** An entry after IBM Db2 (`source.navigate {kind:
  saphana}`, `SapHana.Database(server, [Implementation="2.0"])` then `Schema`/`Item` steps;
  server, optional SQL statement and user, no database field), with its server hint (default
  port 30015, HANA Cloud on 443) and sign-in note (EN, FR); Data source settings lists, edits and
  clears its credential. Tested against the fake SAP HANA server only
  (`get_data_sap_hana_signs_in_lists_and_previews`).
- **IBM Informix database (2026-12-13, G21).** An entry after IBM Db2 (`source.navigate {kind:
  informix}`, `Informix.Database(server, database)` then `Schema`/`Item` steps; server with its
  DRDA port, database, optional SQL statement, user), with its server hint and sign-in note (EN,
  FR); Data source settings lists, edits and clears its credential. Tested against the fake DRDA
  server's Informix mode only (`the_informix_entry_writes_its_function_and_loads_rows`).
- **Spark and Impala (2026-12-13, G21).** Entries after SAP HANA (`source.navigate {kind: spark
  | impala}`): a server, Spark's protocol (Standard (TCP) or HTTP, `ApacheSpark.Tables(server,
  SparkProtocol.Standard | SparkProtocol.HTTP)` then `Schema`/`Item` steps), Impala's anonymous
  access check box (`Impala.Database(server, [Implementation="2.0"])` then database and table
  steps), a user and password, no database or SQL statement; server hints and sign-in notes (EN,
  FR); Data source settings lists, edits and clears their credentials. Tested against the fake
  HiveServer2 server only (`get_data_spark_over_http_signs_in_lists_and_previews`,
  `get_data_impala_anonymous_lists_and_previews`).
- **Hive LLAP and Azure HDInsight Interactive Query (2026-12-13, G21).** Entries after Impala
  (`source.navigate {kind: hivellap | azurehivellap}`): a server, a database, Hive LLAP's Thrift
  transport (Standard (TCP) or HTTP; `ApacheHiveLLAP.Database(server, database, 0 | 2)`), the
  Azure one over HTTPS (`AzureHiveLLAP.Database(server, database)`), then a `<table>_Table` or
  `_View` step; a user and password, no SQL statement; server hints and sign-in notes (EN, FR);
  Data source settings lists, edits and clears their credentials. Tested against the fake
  HiveServer2 server only (`get_data_hive_llap_standard_signs_in_lists_its_database_and_previews`,
  `get_data_azure_hive_llap_signs_in_over_https_lists_and_previews`).
- **MariaDB (2026-12-13, G21).** An entry after MySQL database (`source.navigate {kind:
  mariadb}`): a server (`host:port;database` accepted), an optional database (empty: every
  database, `MariaDB.Contents(server)` then a `<database>_Database` and a `<table>_Table` step;
  else `MariaDB.Contents(server, database)` then the table step), a user and password, no SQL
  statement; server hint and sign-in note (EN, FR); Data source settings lists, edits and clears
  its credential. Tested against the fake MySQL server's MariaDB mode only
  (`the_mariadb_entry_lists_every_database_and_loads_rows`).
- **Vertica (2026-12-13, G21).** An entry after Amazon Redshift (`source.navigate {kind:
  vertica}`): a server (default port 5433), a database, a user and password, no SQL statement;
  `Vertica.Database(server, database)` then a `<schema>_Schema` and a `<table>_Table` or `_View`
  step; server hint and sign-in note (EN, FR); Data source settings lists, edits and clears its
  credential. Tested against the fake PostgreSQL server's Vertica mode only
  (`the_vertica_entry_writes_its_function_and_loads_rows`, `the_vertica_entry_speaks_french`).
- **ClickHouse (2026-12-13, G21).** An entry after Vertica (`source.navigate {kind:
  clickhouse}`): a server (`host:port`, port 8443 by default), an optional database (empty: every
  database, `ClickHouse.Database(server, port)` then a `<database>_Database` and a `<table>_Table`
  or `_View` step), a user and password, no SQL statement; server hint and sign-in note (EN, FR);
  Data source settings lists, edits and clears its credential. Tested against the fake ClickHouse
  server only (`the_clickhouse_entry_writes_its_function_and_loads_rows`,
  `the_clickhouse_entry_speaks_french`).
- **Azure Data Explorer (2026-12-14, G21).** An entry after Databricks (`source.navigate {kind:
  kusto}`), the cloud form without a warehouse: a cluster (its URL or host), an optional database
  (empty: every database, `AzureDataExplorer.Databases(cluster)` then a `<database>_Database` and a
  `<table>_Table` step; given, `AzureDataExplorer.Contents(cluster, database)`), an access token
  (kept in memory, emptied once sent), a cluster hint and a note on where the token comes from
  (EN, FR); Data source settings lists, edits, clears and signs in its credential. Tested against
  the fake Kusto server only (`the_kusto_entry_sends_its_token_and_loads_rows`,
  `the_kusto_entry_speaks_french`).
- **Dataverse (2026-12-14, G21).** An entry after Azure Data Explorer (`source.navigate {kind:
  dataverse, server}`): the environment's domain alone (no database, login or token field: it
  signs in with Microsoft Entra ID only, through the environment's sign-in) and a note saying so
  (EN, FR); Connect stores no credentials. Desktop groups it under Power Platform; BIcraft's
  gallery has no groups. Tested against the fake TDS server only
  (`the_dataverse_entry_navigates_with_its_domain_alone`, `the_dataverse_entry_speaks_french`).
- **Hadoop File (HDFS) (2026-12-14, G21).** An entry after SharePoint list (`source.navigate
  {kind: hdfs, url}`): the folder URL (the name node's WebHDFS address and the folder) and a
  credential, anonymous by default, as the Web entries; a note on the WebHDFS address and that
  Kerberos is not supported (EN, FR). The Navigator is a folder's (the file list from
  `Hdfs.Files(url)` and its CSV files combined). Tested against the fake name node only
  (`get_data_hdfs_lists_the_folder_and_loads_its_csv_files`; French labels in
  `the_sharepoint_entries_and_settings_speak_french`).
- **Google Sheets (2026-12-15, G21).** An entry after Google BigQuery (`source.navigate {kind:
  googlesheets, url}`): the spreadsheet's URL and an access token (a password field; Connect
  stores it with `source.credentials {kind: googlesheets, token}`), with a note that the token
  comes from Google and that `BICRAFT_GOOGLE_SHEETS_TOKEN` is read when none is stored (EN, FR). The
  Navigator lists the spreadsheet's sheets as a workbook's (BIcraft's own shape, not compared with
  Desktop). Tested against the fake Drive API only
  (`get_data_google_sheets_stores_the_token_lists_previews_and_loads`).
- **Google Analytics (2026-12-15, G21).** An entry after Google Sheets: an optional property id,
  the API names of its dimensions and measures (comma-separated) and an access token (a password
  field; Connect stores it with `source.credentials {kind: googleanalytics, token}`), with a note
  on the `analytics.readonly` scope and `BICRAFT_GOOGLE_ANALYTICS_TOKEN` (EN, FR). Without a
  property the Navigator lists the accounts' properties (cubes, not loadable as such); with one,
  its dimensions and measures, one item each; with dimensions and measures, one report table
  (`source.navigate {kind: googleanalytics, property, dimensions, measures}`; BIcraft's own shape
  and M, not compared with Desktop). Tested against the fake Admin and Data API only
  (`get_data_google_analytics_lists_properties_then_loads_a_report`).
- **Azure Table Storage and Azure HDInsight (HDFS) (2026-12-15, G21).** Two entries after Azure
  Data Lake Storage Gen2: Table Storage takes the account's name or URL and offers the account key
  or an organizational account only (`source.navigate {kind: azurestorage, account, service:
  table}`: the tables, kind Table, each `AzureStorage.Tables(account){[Name=…]}[Data]`);
  HDInsight (HDFS) the cluster's storage account and an optional container, with the account key
  or anonymous access (`service: hdinsight`: `HdInsight.Containers`, `HdInsight.Files`), EN and
  FR. Data source settings list an Azure Storage account (a query's, or one whose credential was
  entered), show its credential kind (account key, organizational account, shared access
  signature, anonymous) and change it on OK through `source.credentials` (the secret never shown
  back, emptied once sent, out of the history); Sign in…, Sign out and Clear Permissions run
  `source.sign_in`, `source.sign_out` and `source.credentials {clear}` for the account. Tested
  against the fake server only
  (`the_table_entry_lists_tables_and_settings_change_the_credential`,
  `the_hdinsight_entry_lists_a_container_anonymously`, `the_storage_entries_speak_french`).
- **Azure Cosmos DB and Azure Resource Graph (2026-12-15, G21).** Two entries after Azure
  HDInsight (HDFS). Azure Cosmos DB takes the account's URL, an optional database and the account
  key (a password field; Connect stores it with `source.credentials {kind: cosmosdb, url, key}`),
  then `source.navigate {kind: cosmosdb, url, database?}`: each collection one item,
  `DocumentDB.Contents(url, database, collection)`. Azure Resource Graph takes a query (a
  multi-line field), a scope (Default, Tenant, Subscription, Management group), the subscription
  and management group ids, *Every record* (`result_truncated: false`) and an access token
  (`source.credentials {kind: resourcegraph, token}`, else the sign-in), then `source.navigate
  {kind: resourcegraph, …}`: one item, `Query`, checked and previewed at once. EN and FR. Data
  source settings name both sources (they showed as files before), take a new account key or token
  on OK (never shown back, out of the history), clear them, keep their privacy levels in the app's
  settings, and offer Sign in… and Sign out for Resource Graph (`source.sign_in {kind:
  resourcegraph}`, no server). BIcraft's own Navigator shapes and M, not compared with Desktop.
  Left: a Cosmos DB collection's item has one `record` column (`Document`), so Load is refused
  (the dialog shows the engine's refusal) until the item expands its documents or the query is
  edited; `source.settings` lists a held Cosmos DB key only when a model query names the account.
  Tested against the fake Cosmos DB and Resource Graph endpoints only
  (`the_cosmos_db_entry_stores_the_key_lists_and_previews_collections`,
  `the_resource_graph_entry_runs_a_query_and_settings_take_its_token`,
  `the_azure_entries_speak_french`).
- **Common Data Service (legacy) and Dynamics 365 Business Central (2026-12-15, G21).** Two
  entries after Dataverse: the environment's URL (`source.navigate {kind: dataverse_legacy,
  url}`), and the environment with an optional company (`{kind: business_central, environment,
  company?}`), no login or token field (both sign in with Microsoft Entra ID only) and a note
  saying so (EN, FR); Connect stores no credentials. Tested without a sign-in only (the refusal
  stays in the gallery, nothing sent: `the_dynamics_entries_navigate_with_their_environment_alone`,
  `the_dynamics_entries_speak_french`); the Navigator itself is tested in the engine
  (`dataverse_legacy_navigator_needs_a_sign_in_then_lists_and_previews`) and webdata
  (`navigator_items_load`).
- **Exasol (2026-12-13, G21).** An entry after SAP HANA (`source.navigate {kind: exasol}`): a
  server (host list or range, default port 8563), an Encrypted (TLS) check box (on: `"Yes"`), a
  user and password, no database or SQL statement; `Exasol.Database(server, "Yes" | "No")` then a
  `<schema>_Schema` and a `<table>_Table` or `_View` step; server hint and sign-in note (EN, FR);
  Data source settings lists, edits and clears its credential. Tested against the fake Exasol
  server only (`get_data_exasol_signs_in_lists_and_previews`). With ClickHouse and Exasol the
  gallery holds 33 sources, more than a 900-pixel window shows: the source list now scrolls (at
  most 560 pixels), so the dialog and its *Other* entries stay on screen.
- **Google BigQuery (2026-12-14, G21).** An entry after Databricks (`source.navigate {kind:
  bigquery, project?, billing_project?}`): an optional billing project and project and an access
  token, emptied once sent (`source.credentials {kind: bigquery, token}`); sign-in note (EN, FR);
  Data source settings lists, edits and clears its token (kind `bigquery`, source
  `GoogleBigQuery`). Tested against the fake BigQuery REST server only
  (`get_data_bigquery_stores_the_token_lists_previews_and_loads`).
- **Salesforce objects and Salesforce reports (2026-12-15, G21).** Two entries after Business
  Central (`source.navigate {kind: salesforce, url?, reports, api_version?}`): an optional login URL
  (empty: production's) and API version, and an access token, emptied once sent
  (`source.credentials {kind: salesforce, url?, token}`); a note on the org's sign-in (EN, FR).
  Data source settings lists the login URL with its token, edits and clears it, and signs in
  (consumer key and callback port fields, EN, FR). Tested against the fake Salesforce server only
  (`get_data_salesforce_stores_the_token_lists_previews_and_loads`).
- **Starburst (2026-12-14, G21).** An entry after ClickHouse (`source.navigate {kind: starburst}`): a
  server (`host:port`, port 443 by default), an optional catalog (empty: every catalog,
  `StarburstPresto.Contents(host, port)` then a `<catalog>_Database`, a `<schema>_Schema` and a
  `<table>_Table` or `_View` step; a catalog adds `[Catalog="…"]`), a user and optional password,
  no SQL statement; server hint and sign-in note (EN, FR); Data source settings lists, edits and
  clears its credential. Tested against the fake coordinator only
  (`the_starburst_entry_writes_its_function_and_loads_rows`, `the_starburst_entry_speaks_french`).
  The gallery holds 34 sources.
- **Compared with Desktop (2026-12-14).** Desktop 2.160.1233.0's Get data was pointed at
  BIcraft's fake servers ([desktop-connectors.md](formats/desktop-connectors.md)): its PostgreSQL
  and SQL Server Navigators write the queries BIcraft writes; its Spark Navigator writes
  `ApacheSpark.Tables(server, 0 | 2, [BatchSize=null, HierarchicalNavigation=null,
  Implementation=null])` and its Impala Navigator `Impala.Database(server, [Implementation=null,
  ConnectionTimeout=null, CommandTimeout=null])` with `<db>_Schema` steps, which BIcraft now
  writes too; SQL Server's `dbo` and Spark's `default` items show without their schema, as
  BIcraft now lists them; the table of an item of such a flat list is named with its dots
  turned into spaces (`public sales`), as the Navigator dialog now names it. Tests read the recording
  (`crates/data/tests/desktop/connector_navigator.json`).
- **Hierarchical Navigators' table names (2026-12-14).** The Navigator dialog loads an item of a
  hierarchical Navigator (`database.table`, `catalog.schema.table`) under its table's own name,
  the name its query's last `{[Name=…]}` step navigates to (`table_names` in
  `crates/ui/src/get_data.rs`), with the ` (2)` suffix when two tables share it. Desktop was
  observed doing so for Impala only (`default › sales` loaded as `sales`); Db2's, Snowflake's,
  Databricks', BigQuery's, Starburst's, Azure Data Explorer's, ClickHouse's, Exasol's, Vertica's
  and the other hierarchical Navigators follow the same rule, not yet observed for them.
- **Spark's hierarchical navigation and more drivers (2026-12-14, second round).** Desktop
  2.160.1233.0's Spark Navigator with its hierarchical view writes `ApacheSpark.Tables(server, 0,
  [BatchSize=null, HierarchicalNavigation=true, Implementation=null])`, a `<db>_Schema` and a
  `<table>_Table` step; `source.navigate {kind: spark, hierarchical: true}` now writes the same and
  the Spark connector lists a hierarchical server's databases as `Schema` (a Desktop query of that
  shape failed in BIcraft before). Desktop's tree (a folder per database, listed when opened) is
  described in [desktop-connectors.md](formats/desktop-connectors.md) for the UI lot. Desktop's
  IBM Db2 and Informix connectors (its Microsoft DRDA client) signed in to the fake but read no
  level-7 description; MySQL's and Vertica's drivers are not installed with Desktop; Starburst's
  never reached the fake: no M recorded for them.
- **Hierarchical Navigators as a tree (2026-12-14).** The Navigator dialog draws the items of a
  hierarchical Navigator (Impala, Spark's hierarchical view, Snowflake, Databricks, BigQuery and
  the others whose queries navigate by `{[Name=…]}` more than once) as Desktop does, a closed
  folder per database or catalog (and schema, for three levels) holding its tables under their
  own names (`crates/ui/src/nav_tree.rs`); flat lists stay flat. A folder's row counts its
  checked tables; the search finds tables in closed folders and opens theirs (BIcraft's choice:
  Desktop searches the open folders only); arrows, Right/Left, Space and Enter work the tree, each
  row a tree item with its expanded or checked state. Pure view state: the queries and the
  loaded names do not change. Unlike Desktop, every database is listed at once, not when its
  folder opens ([desktop-connectors.md](formats/desktop-connectors.md)).
- **ODBC, Dynamics NAV, PDF, Python and R scripts (2026-12-15, branch `feat/g21-getdata-misc`).**
  Gallery entries for sources the engine already ran: *ODBC* (connection string, optional SQL
  statement, a Basic credential stored by the new `source.credentials {kind: odbc}` as the mapped
  connector's sign-in), *Dynamics NAV* (OData URL, company, the same Basic fields, stored as a
  web credential), *PDF* (a file entry; `source.navigate {kind: pdf}` and `NavKind::Pdf` list the
  pages and tables of `Pdf.Tables`, header row promoted, types detected), *Python script* and *R
  script* (`source.navigate {kind: python | r, script}`: the data frames, each
  `Source{[Name=…]}[Value]`; the entry says the script runs in the user's own interpreter and
  Connect stays off until the user ticks the allowance, which Connect, previews and Load pass as
  `allow_connectors`; the engine refuses without it, to readers and in server mode). EN and FR,
  every field labelled; tested with egui_kittest against the PostgreSQL and Dynamics fakes and a
  PDF file of our own (`crates/ui/src/tests/get_data_other_ui_tests.rs`); the Python run only
  where Python and pandas are installed, R not run (no R here).
- **Oracle, Netezza, Starburst (Entra ID), Cosmos DB v2, Business Central (on-premises), Active
  Directory, Amazon S3 and OLE DB (2026-12-16, branch `feat/g58-get-data-new-connectors`).**
  Gallery entries, together before ODBC, for sources the engine already ran: *Oracle database*
  (server, optional SQL statement, an Oracle user; `source.credentials {kind: oracle}` then
  `source.navigate {kind: oracle}`, no database), *IBM Netezza* (server, database, a Netezza user;
  `{kind: netezza}`), *Starburst (Microsoft Entra ID)* (Starburst's server and optional catalog,
  an access token instead of the login: `source.credentials {kind: starburst, authentication:
  token}`, then `{kind: starburst_entra}`), *Azure Cosmos DB v2* (the account's URL and key:
  `{kind: cosmosdb}` credentials, `{kind: cosmosdb_v2, url}`), *Dynamics 365 Business Central
  (on-premises)* (Dynamics NAV's fields, `{kind: business_central_onprem}`), *Active Directory*
  (a domain and an alternate credential: `{kind: activedirectory}` both), *Amazon S3* (an
  optional bucket or folder URL, an access key id, secret and optional session token: `{kind:
  amazons3}` both) and *OLE DB* (a connection string and an optional SQL statement, `{kind:
  oledb}`; no credential field: it signs in as the mapped connector, the SQL Server login held
  for the server). EN and FR, every field labelled, Tab moving egui's focus through them; tested
  with egui_kittest against the fakes of `bicraft-oracle`, `bicraft-postgres` (Netezza),
  `bicraft-trino`, `bicraft-cosmosdb`, `bicraft-webdata`, `bicraft-ldap`, `bicraft-amazons3` and
  `bicraft-sqlserver` (`crates/ui/src/tests/get_data_new_ui_tests.rs`): each writes its function,
  previews and loads rows (Active Directory previews a category; its Load shows the engine's
  refusal of the objects' `Attributes` record column in the window, the records being expanded in
  the Power Query editor first). Their Navigator M is BIcraft's own, not compared with Desktop's.
  Left: a credential field in the OLE DB entry (the engine has no `source.credentials {kind:
  oledb}`; the login is typed in the SQL Server entry or Data source settings), Data source
  settings' fields for Amazon S3's key, Starburst's sign-in button for its Entra ID server.
- **SQL database in Fabric, Fabric SQL analytics endpoint, OneLake Files, Amazon Athena, Delta
  Sharing, OpenSearch Project and Amazon OpenSearch Service (2026-12-16, branch
  `feat/g58-get-data-new-connectors-2`).** Gallery entries, together before ODBC, for sources the
  engine already ran: *SQL database in Fabric* (workspace ID and SQL database ID, `{kind:
  fabric_sql}`) and *Fabric SQL analytics endpoint* (workspace ID, item name, Lakehouse or
  Warehouse, `{kind: fabric_sql_analytics}`), both with no credential field (Microsoft Entra
  sign-in only, from the command palette); *OneLake Files* (a path from `/`, an optional access
  token stored as `source.credentials {kind: azurestorage, account: onelake, authentication:
  token}`, then `{kind: onelake}`); *Amazon Athena* (a DSN and an optional AWS access key, `{kind:
  amazonathena}` both); *Delta Sharing* (the profile's endpoint, an optional share and a bearer
  token, `{kind: deltasharing}` both); *OpenSearch Project* and *Amazon OpenSearch Service*
  (server, port, an Encrypted (SSL) box, and anonymous, user and password or an AWS key with its
  region, `{kind: opensearch | amazon_opensearch}`). Data source settings' window edits Athena's
  key, Delta Sharing's token and OpenSearch's three kinds of sign-in, and clears the first two.
  EN and FR, every field labelled, Tab moving egui's focus through them, secrets kept out of the
  command history; tested with egui_kittest against the fakes of `bicraft-sqlserver` (Fabric),
  `bicraft-azstorage` (OneLake), `bicraft-athena`, `bicraft-deltasharing` and
  `bicraft-opensearch` (`crates/ui/src/tests/get_data_service_ui_tests.rs`): each writes its
  function, previews and loads rows. Their Navigator M is BIcraft's own, not compared with
  Desktop's. Left: a credential field in the Fabric entries (SQL Server credentials hold no
  token); the token typed in OneLake's entry is tested as sent, not as used (the fake storage
  server's account is keyed by its loopback URL, so the test stores the token for it as a sign-in
  would).
- **Elasticsearch and FHIR (2026-12-16, branch `feat/g58-get-data-elastic-fhir`).** Two more
  service entries after the OpenSearch ones (73 to 75 entries): *Elasticsearch* (the cluster's
  URL, then anonymous or a user name and password, `source.credentials {kind: elasticsearch, url,
  authentication: basic}` then `{kind: elasticsearch, url}`; the Authentication list offers no AWS
  key, and the note says document identifiers are not read, so no `keyColumnName` field) and
  *FHIR* (the base URL, an optional search query and a pasted organizational access token,
  `source.credentials {kind: fhir, url, token}` then `{kind: fhir, url, search_query?}`). When a
  FHIR type's preview shows records, lists or nested tables, the Navigator names those columns in
  a plain warning (a live region): expand or remove them with Transform data before loading. Load
  does not refuse such a table (it keeps the query and columns, as for every connector; the rows
  are read at refresh), so the warning comes before it. Data source
  settings already edited both credentials. EN and FR, every field labelled, Tab through them,
  secrets emptied and kept out of the command history; tested with egui_kittest against
  `bicraft-opensearch`'s Elasticsearch mode and `bicraft-fhir`'s fake server. Their Navigator M
  is BIcraft's own (Desktop's category for both is not modelled: the gallery is one list). Left:
  a `keyColumnName` field (done 2026-12-17, below); Microsoft Entra sign-in for FHIR in the app
  (done 2026-12-16, below); the refresh's refusal of a nested FHIR column is read from the engine's
  code (`query_preview.rs`'s fallback, `bicraft_data::m` cells), not run in a UI test (the test
  model has no file to refresh); the nested-values warning for sources other than FHIR.
- **Intune Data Warehouse (v2) (2026-12-16, branch `feat/g58-get-data-intune`).** One more
  service entry after FHIR (76 to 77 entries): the feed URL, the days of history (a list: not
  set, 1 to 7, 14 or 30, Learn's `maxHistoryDays` values) and a pasted organizational access
  token, `source.credentials {kind: web, url, authentication: organizational, token}` then
  `{kind: intune, url, max_history_days?}`; Preview and Load with `allow_connectors: ["odata"]`.
  The Get data window has no Microsoft Entra sign-in of its own (the OData entry has none), so
  the note points to the sign-in to the feed's URL from the command palette, which the connector
  uses when no token is typed. EN and FR, every field labelled, Tab from the URL to the list to
  the token, the token emptied once sent and kept out of the command history; tested with
  egui_kittest against `bicraft_webdata::fake::intune`. Its Navigator M is the OData feed's
  shape, BIcraft's own, not compared with Desktop. Left: the sign-in from the entry itself (done
  2026-12-17, below); a real tenant.
- **Google BigQuery (Microsoft Entra ID) and Entra sign-in in Get data (2026-12-16, branch
  `feat/g58-get-data-bigquery-entra-fhir-sign-in`).** One more service entry, right after Google
  BigQuery (77 to 78 entries): the billing project ID, the advanced options Learn's page lists
  (Audience URI, Use Storage API, Connection and Command timeout in seconds) and a pasted Entra
  token, `source.credentials {kind: bigquery, server: GoogleBigQueryAad, token}` then
  `source.navigate {kind: bigquery_entra, billing_project, audience?, use_storage_api?,
  connection_timeout?, command_timeout?}` (the engine writes the options into
  `GoogleBigQueryAad.Database`'s record). FHIR's and this entry have a *Sign in with Microsoft
  Entra ID* section (`EntraSignIn`: the flow, application ID, tenant, authority, BigQuery's
  required scope, Stay signed in): `source.sign_in {kind: fhir, url}` (new in the engine: scope
  `<base URL>/user_impersonation`, Learn's FHIR page) or `{kind: bigquery, scope}`; the page
  opens in the browser, the sign-in is followed through `source.settings` once a second while
  pending, and the state shows as words with an icon. Data source settings' Sign in… now covers
  FHIR servers too. EN and FR, every field labelled, Tab through every new field to the button;
  tested with egui_kittest against `bicraft-auth`'s local provider, `bicraft-fhir`'s fake server
  and `bicraft-bigquery`'s fake STS and server (the issued tokens kept out of the command
  history), and in the engine (`fhir_sign_in_asks_for_the_servers_audience_and_sends_its_token_there_only`).
  Left: Learn's *Use new implementation* and the native query's *ProjectID* (no field: one
  implementation, no native query); a sign-in button for the other Entra entries (Intune, OData,
  Fabric, Dataverse) still in the command palette and Data source settings (done 2026-12-17,
  below); a real tenant.
- **Entra sign-in on more entries, Elasticsearch's key column (2026-12-17, branch
  `feat/g58-get-data-entra-buttons-es-key`).** The *Sign in with Microsoft Entra ID* section
  (`EntraSignIn`, one function for every entry) now also shows on Intune Data Warehouse (v2),
  OData feed, SQL database in Fabric, Fabric SQL analytics endpoint, Dataverse, Common Data
  Service (legacy) and Dynamics 365 Business Central, each running `source.sign_in` for its own
  source with the engine's default scope: `{kind: web, url}` for the Intune feed (Intune's API
  on an Intune host), the Common Data Service environment's URL and
  `https://api.businesscentral.dynamics.com/`; `{kind: odata, url}` for the OData feed; `{kind:
  sqlserver, server}` for the Dataverse environment and, on the Fabric entries, the host picked
  in a *Sign in to* choice (`api.fabric.microsoft.com`, which lists the items, by default, or
  `fabric.microsoft.com`, which reads them: both are needed, one after the other). Their texts
  point to the section instead of the command palette; picking another entry clears the sign-in
  state shown. *Elasticsearch* gets an optional *Key column name* field after the URL:
  `source.navigate {kind: elasticsearch, url, key_column}` (new in the engine, blank ignored,
  over 1,024 characters or a control character refused; registry table regenerated), each item
  writing `ElasticSearch.Database(url, "<name>")`, the identifiers read through the search API;
  the entry's text says so instead of "not read". `ALL` stays at 78 entries. EN and FR, every
  control labelled, Tab from the URL to the key column to the Authentication list, and through
  the Fabric host choice and OData's sign-in to the button; tested with egui_kittest against
  `bicraft-auth`'s local provider (OData against a shop feed that answers only the sign-in's
  token for its host, Dataverse against the fake TDS server taking only its tokens, the issued
  tokens kept out of the command history; the Intune, Common Data Service, Business Central and
  Fabric params checked as sent) and the fake cluster's Elasticsearch mode, and in the engine
  (`elasticsearch_from_navigator_to_load_with_basic_sign_in`). Left: the sign-in section on the
  other Entra entries (Azure Data Explorer, Azure Resource Graph, the Azure Storage entries,
  OneLake Files, Starburst (Microsoft Entra ID)), still in the command palette and Data source
  settings; Intune's, Fabric's, Common Data Service's and Business Central's sign-ins are tested
  as sent, not run against a fake (their fakes take one fixed token); a real tenant.
- **Cost Management, Outlook Calendar, AtScale and Analysis Services entries; Entra sign-in on the
  rest (2026-12-17, branch `feat/g58-get-data-new-connectors`).** Four gallery entries: *Azure
  Cost Management* (scope *Enrollment number* or *Manually input scope*, the scope value, the
  number of months, optional start and end dates: `source.navigate {kind: costmanagement}`),
  *Microsoft Outlook Calendar* (*Hierarchical navigation* and the *Basic*/*All* column view:
  `{kind: outlook_calendar}`), *AtScale cubes* (the endpoint's URL, a user name and password or
  an API token sent by `source.credentials` and emptied once sent, never in the command
  history: `{kind: atscale}`) and *SQL Server Analysis Services database* (the msmdpump.dll URL,
  an optional database, a user name and password, an access token or anonymous). The engine gets
  `source.navigate {kind: analysisservices, server, database?}`: it lists each database's cubes
  and perspectives (`AnalysisServices.Databases` or `.Database`, the AtScale entry's shape), each
  item carrying the message that it loads once dimensions and measures are chosen
  (`Cube.Transform`), so the Navigator shows it with a disabled box instead of offering to load
  it. The *Sign in with Microsoft Entra ID* section now also shows on Azure Data Explorer (the
  cluster), Azure Resource Graph and Cost Management (Azure Resource Manager), Azure Blob
  Storage, Azure Data Lake Storage Gen2 and Azure Table Storage (the account), OneLake Files,
  Starburst (Microsoft Entra ID) (the server and a new *Scope* field, which the coordinator's
  application needs), Analysis Services (the server's host) and Outlook Calendar (Microsoft
  Graph); their texts point to it instead of the command palette. `ALL` goes from 78 to 82
  entries (the Analysis Services entry is new too). The session gets `graph_root`, so tests point
  the OData connector's Microsoft Graph requests at a scripted server. EN and FR, every control
  labelled and reached by Tab; tested with egui_kittest against the Consumption fake, the
  Outlook fake, the fake XMLA endpoint (AtScale's `$system` answers and an Analysis Services
  cube with a perspective; the token and password kept out of the history), and in the engine
  (`analysis_services_navigator_lists_each_database_cubes`). Left: an Outlook calendar previews
  but does not load (its `start`, `end`, `location` and `organizer` columns are records, which the
  model does not take: Load says so; expanding them first is not offered); the new entries' sign-ins are tested as sent,
  not run against a provider; the Navigator's M not compared with Desktop's; real services.
- **A cube's fields in the Navigator (2026-12-17, branch `feat/g21-cube-navigator`).** In the
  *SQL Server Analysis Services database* and *AtScale cubes* entries' Navigator, a click on a cube
  or a perspective asks `source.navigate {…, view}` for its fields and shows them under it as a
  tree (`crates/ui/src/cube_tree.rs`): dimensions > hierarchies > levels, then *Measures* >
  display folders > measures, folders closed at first, a box per level and measure. Each change
  asks again with `fields`; the answer's query (`Cube.Transform`) becomes the item's, which is
  then ticked for Load and previewed; unchecking every field makes it not loadable again. Arrows
  move between rows, Right and Left open and close a folder or go to its parent, Space checks a
  field or opens a folder, every row is a Tab stop and moves egui's focus; folders are tree items
  with their expanded state, fields check boxes with theirs, each named `<caption>  (<kind>)`, EN
  and FR. Tested with egui_kittest against the fake XMLA endpoint
  (`a_cubes_fields_choose_its_view_which_previews_and_loads`,
  `a_cubes_fields_take_tab_and_speak_french`). Left: Desktop's Navigator not compared (BIcraft's
  own layout, step and column names); a field chosen does not say when two levels of one
  hierarchy will be refused before the preview does.
- **Smartsheet entry; AtScale and Analysis Services credentials in Data source settings
  (2026-12-17, branch `feat/g58-smartsheet-entry`).** A *Smartsheet* entry after the cube ones:
  the region (*US* or *EU*, Learn's two) and an access token, sent by `source.credentials {kind:
  smartsheet}` when typed, emptied once sent and never in the command history, then
  `source.navigate {kind: smartsheet, region}`; its hint says Desktop's OAuth sign-in is not
  available and a pasted token is used. The Navigator lists the root (workspaces, then every
  sheet and report); a workspace's row is disabled and says its sheets and reports are under
  Sheets and Reports. Data source settings: Edit Permissions of an AtScale endpoint (a user name
  and password or an API token) and of an Analysis Services endpoint (also anonymous access)
  opens on the kind held, never shows the secret, sends `source.credentials {kind, server,
  authentication}` (secrets out of the history) and Clear Permissions sends `{clear}` (it sent a
  web clear before); an Analysis Services row signs in and out for its endpoint. The engine lists
  an AtScale or Analysis Services endpoint as soon as its credential is entered, before any query
  uses it. `ALL` goes from 82 to 83 entries. EN and FR, every control labelled and reached by
  Tab; tested with egui_kittest against the fake Smartsheet API (EU region only, Navigator,
  preview, Load) and in the engine (`endpoint_credentials_entered_for_the_session_are_listed`).
  Left: a real Smartsheet account (the workspaces and folders open and a sheet loads under its
  own name since the next item).
- **Azure Synapse Analytics workspace and Data Virtuality LDW entries; containers open in the
  Navigator (2026-12-17, branch `feat/g58-synapse-dv-entries`).** Two entries after Smartsheet.
  *Azure Synapse Analytics workspace* has nothing to type (`Synapse.Contents()` takes no
  parameter) and the shared *Sign in with Microsoft Entra ID* section, which signs in to Azure
  Resource Manager (`source.sign_in {kind: resourcegraph}`, which lists the workspaces and pools)
  or to `sql.azuresynapse.net` (`{kind: sqlserver, server}`, the pools); Connect sends no
  credential and runs `source.navigate {kind: synapse_workspace}`, which now lists the
  workspaces, a workspace's pools (a paused pool with an error naming its status, never opened)
  and the serverless pool's databases, each with the `navigate` parameters that open it, then a
  database's tables with their `Synapse.Contents()…` query. *Data Virtuality LDW* is a database
  entry like Vertica's: server (`host[:port]`, 35433 by default) and database as Learn's dialog
  shows them, a user name and password sent by `source.credentials {kind: datavirtuality}` only
  when typed, the password emptied once sent and never in the command history, no SQL
  statement. The Navigator opens any item that holds others ([`Item::open`]: a Synapse
  workspace, pool or database, a Smartsheet workspace or folder through `within`): its check box
  is off, its row ends with ›, a click lists the next level, *Up one level* lists the one above,
  the path shows the way down, and the focus moves (`request_focus`) to the level's first item. A
  Smartsheet sheet or report under the root's `Sheets` or `Reports` loads under its own name
  (`Tasks`, not `Sheets › Tasks`). `ALL` goes from 83 to 85 entries. EN and FR, every control
  labelled and reached by Tab; tested with egui_kittest against the fake Azure Resource Manager
  and TDS servers (`the_synapse_workspace_entry_opens_each_level_then_previews_and_loads`,
  `the_synapse_workspace_entry_signs_in_to_both_hosts`), the fake PostgreSQL server
  (`the_data_virtuality_entry_writes_its_function_previews_and_loads`) and the fake Smartsheet API
  (`the_smartsheet_navigator_opens_workspaces_and_folders`), plus Tab order and French names.
  Left: the Navigator M and levels of both entries not compared with Desktop (BIcraft's own);
  a real tenant and a real Data Virtuality server.
- **SIS-CC SDMX, Cognite Data Fusion (OData) and Power BI datamarts entries (2026-12-17, branch
  `feat/g58-sdmx-cognite-datamarts-entries`).** Three entries after Data Virtuality LDW, for the
  connectors G21 ran the same day. *SIS-CC SDMX*: the data query URL, the display format as a
  choice of Learn's three values (written into the call in English whatever the UI language) and
  an optional label language preference. Its call is the table, so it follows Web's handling of
  a URL that answers one table: a new `source.navigate {kind: sdmx, url, option, language?}`
  checks the arguments with the connector's own check, reads the table once and answers one item
  (`SDMX.Contents(…)`, named after the URL's dataflow id), which the dialog shows checked and
  previewed at once; no credential, no sign-in section. *Cognite Data Fusion (OData)*: the *Data
  source identifier* and the optional *CDF API URL*, the description saying Cognite retires the
  connector on 2026-12-31; `source.navigate {kind: cognite, project, environment?}` lists the
  entity sets. *Power BI datamarts*: the server (a TDS endpoint); `source.navigate {kind:
  datamarts, server}`, whose `database.table` items show as a folder per database. Both sign in
  with Microsoft Entra ID only through the shared section: Cognite for the origin of the host that
  serves the project (a data model URL typed as the identifier, else the CDF API URL, else
  `https://api.cognitedata.com`), datamarts for the endpoint (`{kind: sqlserver, server}`). `ALL`
  goes from 85 to 88 entries. EN and FR, every control labelled and reached by Tab; tested with
  egui_kittest against the fake SDMX service
  (`the_sdmx_entry_writes_its_call_previews_and_loads`), the fake Cognite OData service
  (`the_cognite_entry_lists_the_entity_sets_previews_and_loads`) and the fake TDS server
  (`the_datamarts_entry_lists_databases_then_tables_previews_and_loads`), each writing its
  function, previewing and loading, plus `the_cognite_and_datamarts_entries_sign_in_for_their_host`,
  Tab order and French names, and in the engine
  (`sdmx_navigator_gives_the_call_as_one_item_previews_and_loads`). Left: the three entries'
  queries and table names not compared with Desktop (BIcraft's own); a real SDMX service, CDF
  project and datamart.
- **Left.** No other database or online connector in the gallery (beyond the Azure ones and Amazon
  Redshift of 2026-12-12, SAP HANA, IBM Informix, Spark, Impala, Hive LLAP, Azure HDInsight Interactive Query, MariaDB, Vertica, ClickHouse and Exasol of 2026-12-13, Google BigQuery, Starburst, Azure Data Explorer, Dataverse and Hadoop File (HDFS) of 2026-12-14, Google Sheets and Google Analytics of 2026-12-15, ODBC, Dynamics NAV, PDF and the Python and R script entries of 2026-12-15, Oracle, IBM Netezza, Starburst (Microsoft Entra ID), Azure Cosmos DB v2, Business Central (on-premises), Active Directory, Amazon S3 and OLE DB of 2026-12-16, SQL database in Fabric, Fabric SQL analytics endpoint, OneLake Files, Amazon Athena, Delta Sharing, OpenSearch Project, Amazon OpenSearch Service, Elasticsearch, FHIR and Intune Data Warehouse (v2) of 2026-12-16, their Navigator M BIcraft's own, not compared with Desktop's); Azure Blob Storage and Azure Data Lake Storage Gen2 have gallery entries (2026-12-14; their Navigator lists one container at a time as a folder, BIcraft's own shape, not compared with Desktop), and Data source settings show and change an Azure Storage account's credential kind (2026-12-15); Azure Table Storage and Azure HDInsight (HDFS) have gallery entries (2026-12-15; BIcraft's own Navigator shapes, not compared with Desktop); the SAP HANA entry's Navigator (no packages
  or calculation views), the Informix entry's (its Schema/Item step is BIcraft's choice) and the Hive LLAP (no entry in Desktop 2.160's gallery), MariaDB, Vertica, ClickHouse, Exasol, Google BigQuery, Starburst Azure Data Explorer, Hadoop File (HDFS), Google Sheets and Google Analytics
  entries' (BIcraft's own shapes) not compared with Desktop's (Informix, Vertica and Starburst tried 2026-12-14: Desktop's client or driver did not get through, see above); Azure Cosmos DB and Azure Resource Graph have gallery entries and Data source settings fields (2026-12-15; BIcraft's own Navigator shapes and M, not compared with Desktop); Microsoft Fabric's Warehouse and Lakehouse and its KQL Database run in M (2026-12-15) but have no `source.navigate` kind yet, so no gallery entry (each needs its Navigator in the engine first: Fabric the workspaces and items, KQL Database `AzureDataExplorer.KqlDatabase` items; SQL Server Analysis Services got its kind and entry 2026-12-17, its Data source settings credential form the same day); the Db2 entry's Navigator not compared (same reason); Get data's *Spark* entry has no hierarchical option (`source.navigate` has); the Azure and Amazon Redshift entries' Navigator queries not compared
  with Desktop's (Redshift's driver needs a certificate Windows trusts; on 2026-12-15 the prompt to
  trust a throwaway CA was not answered, [desktop-connectors.md](formats/desktop-connectors.md)); the XML Navigator's M not
  compared with what Desktop's XML Navigator writes; the Snowflake and Databricks Navigator queries not compared with
  what Desktop's Navigator writes; the Navigator's M (step names, `Csv.Document` without
  `Columns`, BIcraft's own folder combine) not compared with what Desktop writes; xlsx is tested
  in `crates/data` only.
- **Desktop 2.160 (2026-12-02).** The gallery covers 12 of the 15 connectors BIcraft runs (G21);
  Snowflake, Databricks and XML have no entry yet (Snowflake and Databricks added 2026-12-10: 14
  of 15; XML added 2026-12-10: 15 of 15). Desktop's ribbon Get data menu adds a switch
  to its new Power Query experience (look and workflow, not a goal).
- **Effort.** M (done).

### G60. Optimize ribbon (2026-11-18)

- **Done (2026-11-18).** Microsoft Learn's "Optimize ribbon in Power BI Desktop" and
  "DirectQuery optimization scenarios with the Optimize ribbon" (`crates/engine/src/optimize.rs`):
  - `report.pause_visuals {paused?}` writes `report.json` `settings.pauseQueries` (saved: Learn
    says a paused report stays paused when reopened). While paused, a visual whose data is not in
    the result cache is not evaluated: it keeps the data it last showed with `pending: true`, or
    gets the `pending` status (`preview::report_data`, `Pause`).
  - `report.refresh_visuals` (read-only): the next view evaluates every visual once, the report
    staying paused; the Performance analyzer's `perf.refresh` asks the same.
  - `report.query_reduction {preset?, disable_cross_highlighting?, slicers?, filters?}` writes
    `slowDataSourceSettings` (public schema `ExplorationSlowDataSourceSettings`): Query
    reduction = cross-highlighting off by default, a single Apply button on the Filters pane (the
    slicers' own Apply buttons off since 2026-12-01, below); Interactivity turns them all off. The viewer follows the first: a
    selection reaches only the visuals an Edit interactions rule names.
  - UI (`crates/ui/src/optimize_ui.rs`): Analyze › Optimize (Pause visuals toggle, Refresh all
    visuals, Optimization presets menu with Customize… opening File › Options and settings at its
    Query reduction section) and the banner "Visual queries are paused" with Refresh and Resume
    visual queries. Tests: engine `optimize_tests` (4), kittests `optimize_ui_tests` (4).
- **Done (2026-11-27, branch `feat/g60-optimize`).** From the same Learn pages, described in
  BIcraft's words:
  - An **Optimize** ribbon tab after View (`Tab::Optimize`, engine and UI): Pause visuals
    (Pause visuals, Refresh all visuals), Optimization presets, and the Performance analyzer
    button (the same pane as Analyze › Performance). The commands left Analyze › Optimize.
  - `visual.refresh {page, visual}` (read-only): the next view evaluates that visual once, the
    others staying paused (`PreviewCache::request_refresh_one`, `Pause::only`). UI: each waiting
    visual (`data.pending` or `status: "pending"`) shows a strip at its top while paused, with a
    pause icon, the words "Pending changes" and a focusable Refresh visual button; the visual's
    right-click menu has Refresh visual while paused.
  - While paused, measure-bound formatting values (`preview::report_bound`: titles, subtitles,
    button text and fill, text box runs, fx destinations) are not evaluated: the visual keeps the
    values it last showed, marked `pending`. `view.interact` refuses a report-page `tooltip`, and
    the app shows no tooltip on a waiting visual.
  - Query reduction's Apply buttons are honoured: with `isSlicerSelectionsButtonEnabled` every
    slicer's changes wait (`slicer.pending`, `slicer.apply_button` in the snapshot) until
    `view.interact` `slicer_apply {page, visual}` (the slicer's Apply button at its bottom right);
    with `isFilterSelectionsButtonEnabled` a basic Filters pane card's clicks wait in the pane,
    marked "Not applied", until its Apply filter; with `isApplyAllButtonEnabled` the pane's single
    Apply all runs every waiting edit.
  - Tests: engine `optimize_tests` (4 new), kittests `optimize_ui_tests` (6 new), each seen
    failing with its change undone.
- **Checked in Desktop (2026-12-01, Power BI Desktop 2.160.1151.0, Store edition).** A PBIP and a
  legacy-layout PBIX BIcraft wrote from the layout oracle's synthetic report, driven through the
  DevTools port, the `report.json` Desktop saved compared. The Optimize tab holds Pause visuals and
  Refresh visuals (group Queries), Optimization presets (Report), Performance analyzer (Review)
  and an *Apply all slicers* button (Apply); paused, Desktop shows a banner with Refresh and
  Resume visual queries and repeats "visual queries are paused" in its status bar, and saves
  `settings.pauseQueries: true` (**matches**). Its Query reduction preset saves
  `slowDataSourceSettings` with the four options, the slicers' Apply buttons **off**
  (`isCrossHighlightingDisabled: true, isSlicerSelectionsButtonEnabled: false,
  isFilterSelectionsButtonEnabled: false, isApplyAllButtonEnabled: true`; its notice suggests an
  Apply all slicers button instead), Interactivity the four set to `false`. BIcraft turned the
  slicers' Apply buttons on and left the options that are off out of the file: **fixed**
  (`crates/engine/src/optimize.rs`; tests `the_presets_write_query_reduction_and_turn_default_interactions_off`,
  `files_keep_the_pause_and_the_preset`, `the_query_reduction_section_sets_each_option`, the first
  seen red before); the status bar now says it too (`pause_visuals_shows_the_banner_and_resumes`,
  seen red before). The legacy PBIX was saved by Desktop as PBIR parts (`Report/definition/`, no
  `Report/Layout`, a backup of the report made), so the legacy key cannot be read from a file
  Desktop 2.160 saves. While paused, making a card's category label bold showed at once, with no
  pending mark.
- **Done (2026-12-02, branch `feat/g67-g60`).** While paused, a pure formatting change shows at
  once: each visual's last data keeps the key it was computed for without its pure formatting
  (`preview::visual_data_hash`: the `objects` properties whose value is only a literal or a
  theme colour left out, except in the groups the data reads, `general`, `analysis`,
  `keyDrivers`, `columnFormatting` and any `*total*` group, and in decomposition trees and key
  influencers, whose data carries their options), and a visual whose data key did not change
  shows that data, not pending (engine `a_pure_formatting_change_shows_at_once_while_paused`).
  The Optimize tab's *Apply all slicers* (group Apply) is `report.add_apply_all_slicers {page}`:
  the Apply all slicers button on the page shown, as Insert › Buttons inserts it (engine
  `the_optimize_tabs_apply_all_slicers_inserts_the_button_that_holds_the_slicers`, kittest
  `apply_all_slicers_inserts_its_button_on_the_page_shown`). With the Filters pane's single Apply
  all, an advanced, Top N or relative card's Apply filter waits there too, marked "Not applied"
  (kittest `the_single_apply_button_holds_an_advanced_cards_apply_filter_too`).
- **What is left.** Which literal properties a visual's data reads is BIcraft's list (above), not
  compared with Desktop beyond the bold label; with Apply buttons on each card, advanced, Top N
  and relative cards keep their own Apply filter (as before); the filters' waiting edits are view
  state of the window, not of the session, so automation applies a filter by running its
  command; a legacy layout keeps the options under `config.slowDataSourceSettings`, a name
  inferred from the PBIR one, not seen in a Desktop file (Desktop 2.160 upgrades a legacy PBIX to
  PBIR when it saves, so it cannot be observed there); the paused visuals' last data is a second
  copy in memory (bounded by the snapshot's limits).
- **Effort.** S.

### G61. Model explorer and calculation groups in the Model view (2026-11-18)

- **What.** Calculation groups and items are edited through the generic forms
  (`calculation_group.*`, `calculation_item.*`). Desktop's Model explorer tree (the semantic
  model's relationships, roles, cultures, perspectives, calculation groups, shared expressions)
  and the ordering of items by drag are not there.
- **Lot 18 part 1 (2026-11-18).** The diagram is editable: drag a card (`diagram.move`, one
  undo step, saved in the PBIP `diagramLayout.json` or the PBIX `DiagramLayout` part, see
  [formats/diagram-layout.md](formats/diagram-layout.md)), drop a column on another table's column
  (`relationship.add`), double-click a relationship (`relationship.set` form), Delete
  (`relationship.remove`). The Properties pane (`crates/ui/src/props_pane.rs`) edits the selected
  table, column, measure or relationship through their set and rename commands.
- **Autodetect relationships (2026-11-19).** `relationship.autodetect`
  (`crates/engine/src/relationship_autodetect.rs`): same column name and data type in two
  unrelated tables, a unique side read from the data (many-to-one single, or one-to-one both),
  one per pair of tables, none that makes paths ambiguous; a preview, then `apply` (one undo
  step). The Model explorer's Relationships menu › Autodetect relationships lists them to tick
  (`crates/ui/src/autodetect.rs`).
  Unchecked against Desktop: its name matching beyond equal names, which match wins in a pair,
  whether an ambiguous candidate is made inactive instead of left out
  ([formats/model-objects.md](formats/model-objects.md)).
- **Manage relationships (2026-11-20).** Modeling › Manage relationships opens Desktop's list
  (`crates/ui/src/relationships_dialog.rs`: active box, from, to, cardinality, cross filter; New,
  Autodetect, Edit, Delete) instead of a form and a grid; the Create / Edit window picks a table
  per end with a preview of its first five rows (`table.rows`), the column by a click on the
  preview's header, cardinality (four choices), cross filter direction, Make this relationship
  active, Assume referential integrity, Apply security filter in both directions. Each change runs
  `relationship.add` / `relationship.set` with `check: true` (`crates/engine/src/relationship_review.rs`):
  the errors and warnings show at once and a change of columns takes the suggested cardinality,
  direction and activity. `relationship.add` now refuses a "one" side with duplicates or blanks
  and no unique side (unless many-to-many), and adds a relationship inactive (with a note) when
  another is active between the two tables or paths would become ambiguous; `relationship.set`
  moves an end (`new_from` / `new_to`, PBIX storage rebuilt under the same name); both take
  `assume_referential_integrity` (DirectQuery or Dual tables) and `security_filtering`.
  Left, unchecked against Desktop: its exact messages and their order, whether it suggests
  many-to-many with single or both directions, whether it greys or unticks "Make this
  relationship active" when it cannot be active, its many-to-many cross filter default, whether
  Dual tables allow referential integrity; Delete removes without the confirmation Desktop asks
  (it can be undone); the review reads up to 5,000,000 values per column each time a column or
  option changes (no cache; a check is no undo step, journal line or new revision); the review's
  messages are the engine's, in English in the French window too; the diagram's drag and drop
  still creates many-to-one without the window.
- **Perspectives (2026-11-19).** `perspective.add`, `perspective.set` and `perspective.remove`
  (`crates/engine/src/perspective_edit.rs`) write a perspective's tables, columns, measures and
  hierarchies one by one; Manage perspectives (the Model explorer's Perspectives menu,
  `crates/ui/src/perspective_dialog.rs`) ticks them; the Model view's Perspective list filters
  the diagram (view state). Unchecked against Desktop: how its own diagram filters by
  perspective; an `includeAll` a file brought is rewritten as the members it stands for once
  the perspective is saved from the dialog.
- **Multi-selection and synonyms (2026-11-20).** `model.set_properties`
  (`crates/engine/src/set_properties.rs`) sets the same properties on several tables, columns
  and measures in one undo step; synonyms go into the model culture's Q&A schema
  (`crates/engine/src/synonyms.rs`). Ctrl+click in the diagram, Ctrl or Shift+click in the Data
  pane; the Properties pane shows what the selection shares, a differing value as "Multiple
  values" (`props_pane.rs` `multi`). Tests: engine `set_properties_tests` (6), kittests
  `model_multi_tests` (3). Unchecked against Desktop: Shift+click, the Data pane selection, the
  properties offered for a mixed selection, the synonym states written
  ([formats/model-objects.md](formats/model-objects.md)).
- **The explorer's other objects (2026-11-23).** A click on a calculation item, a hierarchy, a
  role, a culture, a shared expression or a data source selects it (`Sel::Item`) and the
  Properties pane edits it through its commands instead of opening a form: a calculation item's
  name, description, expression and format string expression (`calculation_item.set`), a
  hierarchy's name, description, display folder and hidden (`hierarchy.set`; levels listed), a
  role's name (`role.rename`), description and model permission (the new `role.set`), a shared
  expression's name, description, query group and M text (`expression.rename`,
  `expression.set`; kind Query or Parameter shown). A culture (model culture, linguistic schema)
  and a data source (type, provider, protocol; no connection string or credential in the
  snapshot) are read-only. The tree lists hierarchies with their levels under their table and a
  Data sources node (TMSL `dataSources`); a search box keeps the rows whose name holds its text.
  In a layout tab other than the one of all tables, a table's menu adds its related tables (one
  `diagram.move`) or removes it from the layout (the new `diagram.remove_tables`). The snapshot
  gives `calculation_item_details`, `expression_details`, `culture_details`, `data_sources`,
  role descriptions and hierarchy descriptions. Tests: engine `role_set_writes_…`,
  `tables_leave_a_layout_tab_…`, `the_snapshot_details_…`, kittests `model_explorer_ui_tests`
  (6). Unchecked against Desktop: which properties its pane offers for these objects, whether it
  lists data sources in the Model explorer, how its search matches, where Add related tables
  places the cards.
- **Key column and row label (2026-12-01).** A table's Properties pane has Row label and Key
  column lists (`(none)` and its columns) that send `table.set {row_label | key_column}`: one
  column each gets `isDefaultLabel` / `isKey` and the others lose it, in one undo step; outside a
  date table the key column's values must be unique and not blank (checked when the session has
  the data). The snapshot flags the columns `is_default_label`; TMDL, TMSL and PBIX keep both
  ([formats/model-objects.md](formats/model-objects.md#key-column-and-row-label)). Tests: engine
  `table_labels_tests` (3), kittests `table_labels_ui_tests` (2).
- **Left.** Is featured table: Learn documents no model property for it, says the XMLA endpoint
  cannot set it and that Desktop removed featured tables in June 2026, so its storage cannot be
  observed; a culture cannot be renamed; Remove from layout and Add
  related tables are in the Data pane's table menu, not the diagram card's; the written node
  height (300) and whether `nodeLineageTag` and `size` are required are unchecked against
  Desktop; a PBIX save that only moves cards still rewrites the DataModel metadata.
- **Effort.** M.

### G62. Analyze insights on a data point (2026-11-18)

- **What.** "Explain the increase / decrease" and "Find where the distribution is different" on
  a data point. Whether Desktop 2.159 still offers them was not re-read.
- **Done (2026-11-27, branch `feat/g62-analyze`).** `visual.analyze {page, visual, point, kind?,
  fields?, top?}` (`crates/engine/src/visual_analyze.rs`, [analyze-point.md](analyze-point.md)):
  BIcraft's own ranking, never presented as Desktop's. `change` (default on a date or number
  axis) compares the point with the previous point of its axis and scores each column by the
  share of the members' changes its top member carries; `distribution` (default on a
  categorical axis) scores each column by the total variation distance between its shares under
  the point and the mean of its shares under the other points. Grouped queries through the
  preview evaluator, so filters, slicers and relationships apply; bounded (40 fields, 100
  values each, 20,000 rows a query, 60 s), the rest listed in `skipped`; unsupported points
  are errors. Read-only, shared, allowed to readers and in server mode. UI: a data point's
  right-click › Analyze this point (EN, FR), the answer window's grid. Tests: engine
  `analyze_point_tests` (3: the planted field ranks first for an increase, a decrease and a
  different distribution, through a related table; refusals), kittest
  `analyze_runs_on_the_right_clicked_point`.
- **Done without Desktop (2026-11-30).** BIcraft's own design, documented as such in
  [analyze-point.md](analyze-point.md): `visual.analyze` takes `measure` (the measure analyzed),
  measures as candidates (named in `fields`, and by default the visual's other values: scored by
  their own change, or by how far their ratio to the analyzed measure at the point is from
  elsewhere), `pairs: true` (the pairs of the four best columns, members `[a, b]`) and `bins`
  (default 5: decimal columns, and whole-number columns with more than 100 values, cut into equal
  ranges, each evaluated under its own filter; `0` turns it off); the columns the measure reads are
  no longer candidates. Each candidate gives its `kind` and `fields`. New command
  `visual.add_analysis {…, rank?, x?, y?, width?, height?}` adds an explanation as a visual in one
  edit (a change: clustered columns of the field by the axis, filtered to the two points; a
  distribution: 100% stacked columns of the axis with the field as legend; a measure: both
  measures by the axis; a pair: filtered to its second member); a binned explanation is refused.
  UI: right-click › Add the explanation as a visual (EN, FR). Tests: engine
  `measures_and_pairs_are_candidates`, `numeric_columns_are_grouped_into_bins`,
  `the_explanation_is_added_as_a_visual_in_one_edit`; kittest
  `add_the_explanation_runs_on_the_right_clicked_point`.
- **Binned explanation as a visual (2026-12-02, branch `feat/g33-g56-g62`).**
  `visual.add_analysis` shows a field grouped into bins through a bin group column
  (`column.group {kind: bin, bin_count}`, `<column> (<n> bins)`) added in the same edit, or
  reused when the table has it; its ranges span the column's own minimum and maximum, which the
  answer's `bin_column.note` says can differ from the analysis's ranges under the visual's
  filters. A bin or group column is never cut into bins again. Engine test
  `a_binned_explanation_is_added_with_its_bin_column` (failing before), replacing the refusal's
  assertions in `numeric_columns_are_grouped_into_bins`.
- **What is left.** No comparison with Desktop's results (rankings, the visual Desktop adds,
  whether it bins or pairs the same way). A date axis in the added visual's filter is untested;
  `visual.explain_anomaly` keeps columns only.
- **Effort.** S for what is left (needs Desktop).

### G63. Report settings left (2026-11-18)

- **Done (2026-11-18).** `report.settings` (`crates/engine/src/report_settings.rs`) also writes
  `persistent_filters` (`isPersistentUserStateDisabled`), `personalize_visuals`
  (`allowInlineExploration`), `cross_report_drillthrough` (`useCrossReportDrillthrough`),
  `allow_change_filter_types` (`allowChangeFilterTypes`) and `filter_pane_visible`
  (`objects.outspacePane` `visible`), in PBIR and in a legacy layout
  (`docs/formats/pbir.md`, "Report settings"); the snapshot's `report.settings` shows them. UI:
  File › Options and settings (`crates/ui/src/options_page.rs`) and the Filters pane's eye; a
  reader's window has no Filters pane when the report hides it. Tests: engine
  `report_settings_tests` (5: written, undone, PBIP, PBIX, legacy layout), kittests
  `report_settings_ui_tests` (3).
- **Done (2026-12-01).** Every other `ExplorationSettings` key of the public report schema 3.3.0
  has a `report.settings` parameter (`hide_visual_header`, `filter_pane_search`, `comments`,
  `modern_visual_header`, `enhanced_tooltips`, `scaled_tooltips`, `filter_pane_hidden_in_edit_mode`,
  `pages_position`, `automated_insights`, `default_aggregate_names`, `developer_mode`,
  `query_limit`, `custom_memory_limit`, `custom_timeout_limit`, `default_perspective`, `locale`,
  `display_units_none`, `field_parameter_skip_levels`), shown by the snapshot and kept by PBIP
  and PBIX. The viewer acts on the ones that make sense locally: a reader's window has no visual
  header (neither More options and Focus mode nor the drill icons) when the report hides it, and
  the Filters pane has no search box when the report turns search off; it already applied the
  export data level, the Filters pane's visibility and the reader's filter types (G41). The
  Options page's Report settings gain the new switches and say which ones the viewer applies.
  The absent-key defaults are documented as inferred ([formats/pbir.md](formats/pbir.md) "Report
  settings"). Tests: `the_other_settings_keys_have_their_parameters`,
  `a_reader_has_no_visual_header_when_the_report_hides_it`,
  `the_filters_pane_loses_its_search_box_when_the_report_turns_it_off`.
- **What is left.** Not acted on, for want of the feature: persistent filters (no BIcraft host
  keeps a reader's filters between sessions), personalize visuals and cross-report drillthrough;
  the other service-side keys are kept, not applied. The defaults of an absent key are inferred,
  not compared with a file Desktop saved.
- **Effort.** S.

### G64. Field and what-if parameters left (2026-11-18)

- **Done.** `parameter.what_if` makes the `GENERATESERIES` table, its column, the
  `<name> Value` measure and a single-value slicer in one undo step; `parameter.fields` makes the
  tuple table with `NAMEOF`, its three columns and `ParameterMetadata`, and a slicer; the preview
  shows the fields the parameter's selection chooses (`crates/engine/src/parameters.rs`,
  `preview_field_params.rs`); Model › New parameter opens the two dialogs. Note:
  [formats/parameters.md](formats/parameters.md).
- **Checked in Desktop (2026-11-23, 2.159.1231.0 Store).** The model shapes match the field and
  what-if parameters Desktop made on the same model (`ParameterMetadata`, the group-by and sort
  of the label column, `GENERATESERIES`, `SELECTEDVALUE`); Desktop draws BIcraft's what-if
  slicers as its own (a value box and a slider) and BIcraft's field parameter slicer lists the
  labels ([formats/parameters.md](formats/parameters.md) "Desktop answers").
- **Done (2026-11-23).** A visual bound to a field parameter's label column is written as Desktop
  saves it: the parameter's fields as the role's projections (labels as `displayName`) and the
  role's `fieldParameters` entry, kept in step with the model after every edit
  (`field_param_queries.rs`); a `fieldParameters` range reads back as one binding of the label
  column (`bicraft_report::query::derive`), so the preview follows the slicer. Desktop
  2.159.1231.0 shows the fields and follows its slicer ([formats/parameters.md](formats/parameters.md)
  "Desktop answers, second session").
- **Done (2026-11-27, no Desktop needed).** The legacy layout writer writes a visual bound to a
  field parameter as the parameter's fields (one `Select` item and projection each, the labels as
  `columnProperties.displayName`) instead of refusing the save; the `fieldParameters` range is
  not written (no legacy key for it seen in a Desktop file), and a legacy report opened or read
  back after a save binds such a run of projections to the parameter again
  (`field_param_queries::adopt_legacy`). A slicer on a what-if column (`'Single'` mode, or no
  mode as Desktop writes its own) is drawn as a single-value slider at the selected value or the
  parameter's default; in the app the track is an accessible slider (drag, click, arrows) that
  sends `view.interact` `slicer_set`, so the measure follows (`crates/ui/src/value_slider.rs`;
  [formats/parameters.md](formats/parameters.md)).
- **Done (2026-11-30), without Desktop.** The what-if slider's value box is an input in the app
  (desktop and browser): Enter takes a typed number between the parameter's ends on one of its
  steps and sends `view.interact` `slicer_set` as the slider does; a value past the ends or
  between two steps is refused with the reason in the status line, and the selection stays. The
  renderer's slider spec now gives the box, the ends and the step. Test:
  `the_what_if_value_box_takes_a_typed_value`.
- **Done (2026-12-02), without Desktop.** The live viewer's HTML page (`page.html`) draws a
  what-if slicer as the renderer's single-value slider (value box, track, one handle) instead of
  a list. With interactions on, the track is a keyboard slider (`slider` role, value range and
  text; arrows, Page Up / Down, Home / End, drag or click; the focus kept across the redraw) and
  the value box opens a number input that refuses a value past the ends or between two steps with
  its reason in the status line; both send `view.interact` `slicer_set`
  ([formats/parameters.md](formats/parameters.md)). Test: `the_what_if_slicer_is_a_keyboard_slider`
  (a static check of the page, as the page's other tests; not driven in a browser here).
- **Left.** Desktop's own legacy form of a field parameter visual is *not seen in a Desktop
  file*: a legacy PBIX BIcraft wrote was not opened in Desktop, which may show the fields as
  plain columns. Whether Desktop's value box accepts a value between two steps (BIcraft refuses
  it) is not checked; the slider's sizes are the range slicer's. A file opened is rewritten only
  once edited. Small differences kept: no `formatString: 0` on the what-if measure and order
  column, `summarizeBy: none` (Desktop: `sum`) on the order column, the `'Single'` mode Desktop
  does not write for its own slicer. A field parameter's hierarchies (Desktop's auto-expanding
  axes) are not modelled: the model keeps hierarchies only as raw TOM JSON in a table's `extra`,
  and no Desktop-written field parameter that lists one, or its auto-expanding axis, has been
  observed, so there is no shape to implement without Desktop. No
  dedicated test of a model edit that succeeds while the slicer fails.
- **Effort.** S–M.

### G65. View as roles left (2026-11-18)

- **Done.** `view.interact {action: "view_as", roles, user?}` is view state (snapshot
  `interaction.view_as`, cleared by reset; one per server reader). Every evaluation (visuals,
  slicers, cards, `dax.evaluate`, `table.rows`, `visual.records`) reads the secured tables'
  rows filtered before any query, so `ALL` and `REMOVEFILTERS` cannot leave them; the filters
  follow active relationships (one to many always, many to one when both directions), several
  roles are united, an error in a role filter fails closed; `USERPRINCIPALNAME()` and
  `USERNAME()` return the other user (`crates/engine/src/preview_rls.rs`,
  `preview_eval_rls.rs`). Model › View as opens Desktop's dialog; a banner shows the roles with
  Stop viewing (`crates/ui/src/view_as.rs`). The server applies no model role to its readers
  today, so View as can only narrow what a reader sees; if the server maps callers to roles
  later, View as must intersect with them, never unite.
- **Object-level security (2026-11-19).** `role.set_permission` hides or shows a table or a
  column for a role (`metadataPermission`, refused on a table that would break a relationship
  chain; `crates/engine/src/role_permission.rs`); View as makes what every chosen role hides a
  missing object, and refuses row filters and object security from different roles; Manage
  roles (the Model explorer's Roles menu, `crates/ui/src/roles_dialog.rs`) edits filters and
  object security; TMDL, TMSL and PBIX keep them. Left: a relationship whose key column is
  secured fails under View as (Learn says it still works when its table is not secured); the
  union over several roles and View as's messages are not compared with Desktop
  ([formats/model-objects.md](formats/model-objects.md)).
- **Manage security roles (2026-11-20).** The dialog has Desktop's layout per Learn: roles (New,
  Rename `role.rename`, Delete), Select tables, Filter data in the default editor (rows of
  column / condition / value with And / Or, `crates/ui/src/role_filter.rs`) or the DAX editor
  (`crates/ui/src/dax_box.rs`: the formula bar's colours and completion), Check
  (`role.check_filter`, the errors and warnings with an icon and words, nothing saved), Revert
  and Save. Left: the default editor's conditions and the DAX it writes, its And / Or grouping
  and the messages are not compared with Desktop; an unsaved draft is dropped when another role
  or table is chosen; no Duplicate role; the DAX editor has no signature help (the formula bar's).
- **Engine check (2026-12-02**, branch `fix/g30-g65-g71`). 510 queries under roles recorded on
  Microsoft's engine (Power BI Desktop 2.160.1151.0) in `crates/engine/tests/dax_rls/`, checked by
  `rls_oracle_matches_the_engine`: 443 agree. Changed to follow the engine: a role filter is
  evaluated on the blank row too (keeping blanks keeps the unmatched facts); a filter reading
  another table sees it unsecured (as BIcraft already did); each table filter spreads on its
  own, never back into its table; one-to-one relationships carry filters both ways, their
  unmatched rows going with the other side's blank row; an unrestricted table keeps its blank
  row; only `none` roles, or a role filtering the one side of a both-direction security
  relationship, are errors, as the engine refuses them. Rules in
  [view-snapshot.md](view-snapshot.md) "View as".
- **One-to-one blank row (2026-12-02**, branch `fix/g65-g30-rest`). Both tables of an active
  one-to-one relationship have a blank row when either has one (also without roles), the two
  going together; a row without a partner goes with the other side's blank row, never the
  reverse. `rls_oracle_matches_the_engine`: 501 / 510 agree (58 known differences fewer).
- **Several roles (2026-12-02**, branch `fix/g65-two-roles`). With two roles or more, a table
  narrowed from the many side of a relationship shows its blank row only when a kept row's key
  is blank (an unmatched key that is not blank is not enough, even when each role alone keeps
  the blank row, the same filter twice included), and a one-to-one partner's rows without a
  partner follow that shown blank row; the facts whose key matches nothing stay and still group
  under the hidden blank row in `SUMMARIZECOLUMNS` with a measure and in `CALCULATE` filter
  arguments (`ISBLANK(…)`, `FILTER(ALL(…), …)`, `VALUES(…)`), while `VALUES`, `ALL`, the table and
  `SUMMARIZECOLUMNS` without a measure list none. A `none` role chosen with other roles reads
  like a role with its filters (one without filters opens every table). Probed on our own
  roles against Microsoft's engine (`rls_several_roles_keep_a_blank_row_only_for_a_blank_key`);
  `rls_oracle_matches_the_engine`: 510 / 510 agree, no known difference
  (`crates/engine/src/preview_eval_rls.rs`, the hidden blank row in `preview_eval.rs`).
- **Model roles for the server's readers (2026-12-12**, branch `feat/g65-serve-roles`). A reader
  grant of `bicraft-cli serve`'s configuration may name model roles (`"model_roles": ["West"]`,
  reader grants only; several matching grants unite their roles; editors and owners are never
  held). Each request applies its caller's roles on its thread (`bicraft_engine::served_roles`,
  `crates/engine/src/call_scope.rs`): every viewer snapshot, interaction and export and, over MCP,
  `dax.evaluate`, `table.rows`, `visual.records` and `visual.export_data` read through them, fail
  closed (a role the model lacks shows nothing, with the reason); any other command, the file
  routes (403) and the snapshot's download are refused to such a reader. `USERPRINCIPALNAME()` and
  `USERNAME()` return the identity's e-mail, else its subject (a token's name). View as
  intersects: only some of the reader's own roles, never another user, and stopping it goes back
  to the reader's roles. The secured state is keyed by the roles and the user, the viewer's kept
  snapshots by the roles, and the paused report's shared memory is not used under roles.
  `allow_cache_abf: false` (which read without row filters) is refused under View as or roles.
  Tests: `model_roles_hold_for_readers_and_view_as_only_narrows` and
  `kept_snapshots_key_by_the_callers_model_roles` (`crates/mcp/tests/http_viewer.rs`),
  `model_roles_unite_on_reader_grants_only` (`crates/auth/tests/modes.rs`);
  [auth.md](auth.md) "Model roles".
- **Metadata under model roles (2026-12-12**, branch `feat/g65-roles-metadata`). Under a server's
  model roles the snapshot's model part, and under those roles or View as the `INFO` functions,
  read a copy of the model without what the roles' object-level security hides: those tables and
  columns, the measures that read them (directly or through another measure; they still error
  when evaluated), the relationships, hierarchies, sort-by columns and perspective members naming
  them, and every role definition with its row filters (`crates/engine/src/role_metadata.rs`). The
  reader's snapshot also has no model validation and no saved DAX query or TMDL script tab; roles
  that cannot be applied list no table. A visual over a hidden object shows View as's error. Test:
  `model_roles_hide_the_metadata_their_object_security_hides` (`crates/mcp/tests/http_viewer.rs`).
- **What is computed from a hidden object (2026-12-12**, branch `feat/g65-roles-metadata-2`).
  Under roles the metadata also leaves out the calculated columns, calculated tables,
  calculation items and user-defined functions reading a hidden object (directly or through
  another such object, a measure calling such a function included), and the KPI, detail rows,
  format string and selection expressions of kept objects that read one (Learn restricts
  measures, KPIs and detail rows; the rest follows the same rule, Learn being silent); the
  translations of what is gone and the linguistic metadata; a query reading a derived calculated
  column fails, as it is computed under the roles. In the reader's report part a visual naming a hidden object
  keeps its place with "cannot find a field this visual uses (object-level security)" and no
  field, title, filter or formatting; filter cards naming one are not sent (the server still
  evaluates them, so the visuals they apply to show the error); under the server's roles an
  object-level security error names no object. Test:
  `model_roles_hide_what_is_computed_from_a_hidden_column` (`crates/mcp/tests/http_viewer.rs`);
  [auth.md](auth.md) "Model roles".
- **Bookmarks, M text and calculated tables (2026-12-12**, branch `feat/g65-roles-metadata-3`).
  Under the server's roles a bookmark still applies whole (its filter on a hidden column makes
  the visuals it reaches show the error, as a report filter does), but the interaction state the
  viewer sends back leaves out the restored filters, slicer, selection, drill, drillthrough,
  tooltip, sort and tree entries that name a hidden object or belong to a concealed visual
  (`Session::conceal_state`), and a concealed visual's snapshot entry has no drill or
  interaction details (`conceal_annotations`). The metadata copy leaves out the shared
  expressions whose M text names a hidden table or column, the M text of a kept table's
  partitions that does (`INFO.PARTITIONS`), and the annotations naming one: M and annotation
  values are not DAX, so a hidden name as a whole word, ignoring case, counts. A calculated table
  computed from a hidden object, which keeps its rows as stored, is hidden from the secured
  state too, so reading it fails (it was readable before:
  `role_metadata::derived_tables`, `preview_rls.rs`). Tests:
  `model_roles_hide_hidden_names_in_bookmarks_queries_and_calculated_tables`
  (`crates/mcp/tests/http_viewer.rs`), `the_copy_drops_m_text_and_annotations_naming_a_hidden_object`
  (`crates/engine/src/role_metadata.rs`).
- **Secured states per roles (2026-12-13**, branch `perf/g65-secured-states`). A session keeps
  one secured state per set of roles and user (the roles and user compared whole, no longer
  through a hash), up to 8, together at most a quarter of the memory budget when there is one
  (each counts its filtered copies of the secured columns, the columns it alone holds and its
  storage caches when its evaluation ends), the least recently used dropped first, never the one
  in use; readers with different roles evaluate side by side instead of rebuilding each other's
  state. A state built on other data (an edit, an undo, a refresh) is dropped when the next
  secured evaluation ends, and rebuilt when used. `dax.memory` reports them under `secured`
  (`states`, `bytes`, `builds`, `evictions`; `SecuredStates`, `crates/engine/src/preview_rls.rs`).
  Tests in `crates/engine/src/secured_states_tests.rs`: two roles taking turns build 2 states
  whatever the turns, an edit and an undo rebuild them (the stale one dropped), past 8 states and
  past the budget's share the least recently used goes and answers stay right.
- **Roles banner and metrics (2026-12-13**, branch `feat/g65-roles-banner`). A reader under the
  server's model roles sees, in the browser app (desktop app too) and the HTML viewer page, a
  banner with a lock icon and "Model roles applied by the server: N. The report shows only what
  they allow; they cannot be turned off." (EN, FR): the count, not the names, as the reader's
  model part lists no role; nothing on it lifts them; announced once through a polite live
  region, keyboard focusable (`view_as::served_banner`, `renderRoles` in `page.html`). The
  editor's View as banner is unchanged. `/metrics` sums the secured states over the process'
  sessions (`bicraft_secured_states`, `bicraft_secured_state_bytes`,
  `bicraft_secured_state_builds_total`, `bicraft_secured_state_evictions_total`; process-wide
  atomics in `crates/engine/src/obs.rs` that each session's `SecuredStates` keeps up to date and
  leaves when dropped). Tests: `a_reader_under_the_servers_model_roles_sees_and_hears_the_banner`
  (`crates/ui/src/tests/view_as_ui_tests.rs`), `the_servers_model_roles_show_in_a_live_banner`
  (`crates/view/tests/page.rs`), `metrics_count_the_secured_states_of_readers_under_model_roles`
  (`crates/mcp/tests/http_viewer.rs`); the snapshot's `view.model_roles` for a reader and not an
  editor was already checked by `model_roles_hold_for_readers_and_view_as_only_narrows`.
- **Per-workspace secured states and a narrower M rule (2026-12-13**, branch
  `feat/g65-workspace-metrics`). With `--metrics-workspace-label`, `/metrics` gives the secured
  states and their bytes per workspace (`bicraft_workspace_secured_states`,
  `bicraft_workspace_secured_state_bytes`, 1024 workspaces at most, as the other workspace
  series): every session the server opens on a workspace (its session, read-only copies,
  document views, a session replacing one after a file commit) counts in that workspace's gauge
  (`bicraft_engine::SecuredGauge`, `Session::set_secured_gauge`) beside the process' totals, read
  without locking a session. The metadata copy under roles reads M through the M parser
  (`role_metadata::m_leaks`; `bicraft_data::m::Analysis` now lists the text literals, the field
  names, the steps and parameters, and the comments): a comment naming a hidden table or column
  counts in any query; a hidden table counts where M reads it as a query or a text literal names
  it as a whole word (SQL text); a hidden column counts, in the queries linked to its table (its
  partitions, the queries it reads, the queries reading it), as a field, a step or parameter of
  its name, or a whole word of a text literal. A step named like a hidden table, another
  table's field or step of a hidden column's name, and a comment naming nothing hidden stay
  (rule tightened on review, same day). Text that does not parse, reads queries dynamically
  (`#shared`, `#sections`, `Expression.Evaluate`) or is not M keeps the whole-word rule. Tests:
  `secured_states_have_a_workspace_series_that_adds_up_to_the_total`
  (`crates/mcp/tests/http_metrics.rs`), `m_text_keeps_what_only_shares_a_hidden_name`
  (`crates/engine/src/role_metadata.rs`); [auth.md](auth.md) "Model roles", [kubernetes.md](kubernetes.md)
  "Observability".
- **Left.** The hidden blank row is listed in every table expression evaluated inside a filter
  argument (a measure there reading `VALUES` of that table sees it), which was not compared with
  the engine; the rule for a blank row reached only through a chain of several many-to-one
  spreads is not observed. The secured states copy the filtered columns in memory (not measured
  on large volumes); the roles banner gives a count while `view.model_roles` still names the
  reader's roles; the M rule still drops by whole word where the parser cannot settle (text that
  does not parse, dynamic query access, non-M partitions), and in the queries linked to a hidden
  column's table a step, parameter or text literal word of its name counts even where it is not
  that column, as does a text literal with a hidden table's name as a word in any query;
  `USERPRINCIPALNAME()` outside View as and model roles has no signed-in user; the browser app
  was not run live; DAX semantics come from the public documentation.
- **Effort.** S–M.

### G66. Performance analyzer left (2026-11-18)

- **Done.** `perf.start`, `perf.stop`, `perf.clear`, `perf.refresh`, `perf.results`,
  `perf.render` and `perf.export` record BIcraft's own times on a monotonic clock (evaluation per
  visual, render measured around the renderer's draw, the copy-query `SUMMARIZECOLUMNS` text,
  which runs in `dax.evaluate`); editors only, no revision; the pane is Analyze › Performance
  analyzer (`crates/ui/src/perf_pane.rs`). Never Desktop's times (AGENTS.md §1).
- **Desktop-free parts (2026-11-27).** Copy query writes every filter the viewer applies: top N
  filters as `TOPN` tables ranked under the column filters, measure and aggregation filters as a
  `FILTER` over the rows under the same filter tables (`KEEPFILTERS`), beside the report, page
  and visual filters, slicer selections, cross-filters and relative dates it already wrote; in
  `dax.evaluate` it returns the visual's rows under each (`perf_tests.rs`,
  `the_copied_query_returns_the_visuals_rows_under_every_filter`); View as applies to it as to
  any evaluation of the session. Render times without Refresh visuals: while a recording runs
  the snapshot's `perf.unrendered` names the visuals whose latest event has no render time, and
  the app sends the times of the first drawing of that snapshot (`perf.render`). The browser
  build times its draws with `web-time` (`performance.now()`; already in the graph through
  eframe).
- **Left.** The pane was not run in a live browser (wasm32 check only): that needs
  `cargo xtask webui` to build the page, `bicraft-cli view FILE --ui egui` and a browser driven
  through the control channel (`bicraft-cli ui --view …`) to start a recording, interact and read
  `render_ms` back. The copy-query text is BIcraft's, not compared with Desktop's; a condition
  mixing columns and measures is not applied by BIcraft and not written; when the evaluator
  falls back without its filters (an unsupported filter) the text still holds them; a
  cross-highlighted visual records its full and highlighted evaluations as two events; a
  snapshot whose drawing is skipped (a newer one drawn first) leaves its visuals without a
  render time.
- **Effort.** S.

### G67. Power Query editor left (2026-11-18)

- **Reclassified (2026-12-02).** Kept: the generated M opens in Desktop's editor with steps its
  settings gear reads, DAX and entity partitions reload, `PBI_QueryGroupOrder`. No longer goals:
  Desktop's French step names (BIcraft's own French is used), Cancel confirmation, group drag and
  drop as Desktop does it, the look of the folding indicators, the profile and the dependency view.
  BIcraft's own improvements are not gaps: the open ones are in [own-ideas.md](own-ideas.md).
- **French step names (2026-12-19).** At the maintainers' request, Desktop 2.161.851.0's French
  step names were read after all (they had been set aside on 2026-12-02): 99 actions of the
  editor's Home, Transform and Add column tabs that need no dialog, done on a synthetic query
  (corpus `crates/engine/tests/desktop/pq_step_names_fr.json`,
  [locales.md](formats/locales.md#power-query-step-names)). BIcraft's French names
  (`crates/data/src/m/step_names.rs`) now follow Desktop's for the 94 actions BIcraft writes
  (`Conserver les erreurs`, `Colonnes permutées`, `Majuscule à chaque mot`, `Total calculé`,
  `Élément sélectionné est pair`, `Total calculé des jours`…); English is unchanged. Test
  `a_french_editor_names_each_step_as_desktops_french_editor_does` (seen failing on 46 of 94 names
  first). Left: the steps whose action asks values in a dialog (filter, rename, replace values,
  group by, merge and expand, append, custom and conditional columns, split, pivot, prefix and
  suffix, characters and delimiters, Standard, Round, Power, row ranges, replace errors, merge
  columns), promoted headers, and the added-column forms but Uppercase: Desktop's editor was
  driven through its page while the session was locked, and after an internal error it stopped
  loading its preview, so those were not read; they keep BIcraft's own French.
- **Done.** Home › Transform data and the Navigator's Transform data open the editor
  (`crates/ui/src/pq_editor.rs`): the queries list, the applied steps from the `let` chain
  (select, rename with references rewired, delete, insert after), a 100-row preview per step
  (`query.preview {step}`), the editable formula bar and a transform ribbon writing M (18
  transforms: filter, remove or keep columns, rename, change type, promote headers, sort, remove
  duplicates, replace values, group by, merge, expand, append, custom column, split, unpivot,
  pivot, free M). The user's text, comments included, is kept for untouched steps
  (`crates/data/src/m/steps.rs`). Close & Apply is `query.apply`: one undo step, all or nothing,
  shared queries first, the tables that reach a changed query reloaded.
- **Data profiling (2026-11-19).** `query.profile` (`crates/engine/src/query_profile.rs`): each
  column's valid, error and empty shares (error values counted by the evaluator,
  `bicraft_data::m::load_m_counting_errors`), distinct and unique counts and most frequent
  values, and one column's statistics and value distribution, over the top 1000 rows or the
  entire data set (Microsoft Learn, "Using the data profiling tools"). The editor's View tab:
  Column quality and Column distribution under each header, Column profile in a bottom pane,
  the entire data set switch and the status line. Left: the statistics per type and the share
  rounding were not compared with Desktop's; "empty" counts null and empty text; no histogram
  by value range for numbers or dates (the most frequent values only); no Group by on the value
  distribution, no right-click actions on its bars; which error rows became blanks is not kept
  (the profile's errors are counts).
- **Query dependencies (2026-11-19).** `query.dependencies` (`crates/engine/src/query_deps.rs`):
  the model's queries or the editor's drafts, the data sources they call, their references and
  the model tables they load into, in layers (Microsoft Learn, "Query dependencies"); View ›
  Query dependencies draws it with zoom in, zoom out, fit and drag (`crates/ui/src/pq_deps.rs`).
  Left: the layout is BIcraft's own (layers, no crossing reduction), not compared with
  Desktop's; no selection highlighting of a node's chain, no layout direction choice; a source is
  labelled by its function and literal arguments (a computed path is shown as `…`).
- **M completion, hover and signature help (2026-11-23, M11.35).** The Advanced editor and the
  formula bar complete M, show the signature of the call being typed and say what the name
  under the pointer is (`crates/ui/src/m_box.rs`), from BIcraft's catalogue of the functions its
  evaluator runs (`crates/mlang`; `m.complete`, `m.signature`, `m.hover` for agents). Left: the
  descriptions are English only (the kind words are translated); functions the evaluator does
  not run (connectors, documented-only names) are not suggested; parameter types and return
  types are not shown; columns come from the preview of the step shown, not from the step the
  cursor is in; no colours in the M editors; not compared with Desktop's IntelliSense.
- **Left on 2026-11-18, all landed since:** the Advanced editor over the whole query, the type
  and filter menus on the column headers, the step settings gear, query management (new,
  duplicate, reference, rename, groups), a merge preview that sees the other queries' drafts,
  French step names (2026-12-02), Expand offering the nested columns read from the data and the
  Advanced editor's Cancel asking before it drops changes (2026-12-02).
- **Transform and Add column tabs (2026-11-23).** `query.apply_step` gains 21 kinds
  (`crates/data/src/m/transform_more.rs`, read by `crates/engine/src/query_transforms.rs`):
  Keep and Remove rows (top, bottom, range, alternate, blank, errors), Replace errors, Fill
  down and up, Transpose, Reverse rows, Use headers as first row, Move (reorder), Duplicate
  column, Index column, Merge columns (in place or added), Conditional column, and `column_op`:
  Format, Extract, Standard, Rounding, Date and Time items in place (`Table.TransformColumns`)
  or as a new column (`Table.AddColumn`), from the Microsoft Learn M function reference. The
  editor's Transform and Add column tabs and Home's Keep rows and Remove rows menus
  (`crates/ui/src/pq_tabs.rs`) ask their values in the window and run that command. Filters
  write `#date` / `#datetime` literals (`{"date": …}`, `{"datetime": …}`); `query.preview`
  gives a date/time column's M type (`date_kind`), so a date column's filter menu lists its
  values. The step settings gear: `query.steps` reads each step's `{kind, …}` back from its M
  (`crates/data/src/m/transform_parse.rs`, the text parsed, never evaluated) for the
  transforms that ask values; Step settings reopens the form filled, OK writes the step anew
  over the step it read (`query.edit_step {settings}`). `query.preview` and `query.profile`
  take the editor's drafts of the other queries (`queries`), which a merge or a reference
  reads. Left: the step and new column names (`Uppercased Text`, `Inserted Year`, `Merged`…),
  the M of Merge columns in place (every column typed as text first) and of the row
  reductions were not compared with Desktop's; Extract by delimiters with
  ranges, Split by number of characters, positions or case transitions, Column from examples,
  Detect data type, Count rows and Group by's advanced form with several aggregations are not
  offered (Advanced editor or Custom column); a conditional column's output is a value (not
  another column); the gear covers the transforms that ask values (not Merge queries' column
  name, Group by with several aggregations, a filter on a date value; Custom column since
  2026-12-19); a deleted query's name is still read from the model by a preview.
- **Number, date, time and duration menus; Export results (2026-11-23, G106).** `column_op`
  gains 41 operations: Standard (integer-divide, modulo, percentage, percent of), Scientific
  (power, square and cube as powers, square root, exponent, base-10 and natural logarithms,
  factorial), Trigonometry (sine, cosine, tangent and their inverses), Information (is even, is
  odd, sign), Date (age, start and end of quarter, week and day, days in month, week of month),
  Time (time only, start and end of hour), Duration (days, hours, minutes, seconds, total
  years, days, hours, minutes, seconds) and Extract › Text between delimiters, with the M
  reference's functions (`Number.Factorial` and `Number.Sin` … `Number.Atan` added to the
  evaluator); the gear reads integer-divide, modulo, power and between delimiters back. The
  Transform and Add column tabs gain Scientific, Trigonometry, Information and Duration menus.
  `query.export {out}` writes every row of a query to a CSV file (Home › Export results,
  Desktop's Output data). Left: Age reads the refresh clock (a preview without one shows
  errors); Start and End of day or hour are typed `datetime` even over a time column; total
  years is total days / 365 as Desktop's menu describes it, not compared with its M; the
  Standard menu over several columns of Add column (`[A] + [B]`) is not written; the step and
  column names (`Calculated Power`, `Inserted Calculated Sign`) were not compared with
  Desktop's; Export results writes only CSV and the whole query (not the step shown).
- **Query groups, Enable load, multi-partition reload (2026-11-30).**
  `crates/engine/src/query_groups.rs`: `query_group.add`, `query_group.rename`,
  `query_group.remove` (its queries and subgroups move to the parent group; no query is deleted)
  and `query.set_group` keep the model's query groups as TMSL `queryGroups[]` / a shared
  expression's or M partition's `queryGroup` (a nested group is `Parent\Child`); `query.list`
  gives each query's `group` and `load` and the model's `groups`. A PBIX built from scratch now
  links a partition to its `QueryGroup` row (it was always 0; `crates/metadata`
  `structural/add.rs`, `fresh.rs`), so groups round-trip through PBIP and PBIX.
  `query.set_load` (Enable load): off turns a table of one M partition into a shared M query of
  the same text and group (refused while it holds measures, calculated columns, hierarchies or
  relationships, or DAX or the report reads it), on loads a shared query (not a parameter) into a
  new import table. `query.apply` reloads a table of several M partitions: every partition runs,
  they must give the same columns, the rows add up. The editor's queries list shows the groups
  (folder rows with their counts, subgroups indented, "Other queries"), a New group button, a
  group's menu (Rename group, Delete group) and a query's menu (Move to group with New group…
  and Out of groups, an Enable load check box; a query not loaded is in italics and its tip says
  so). Tests: engine `query_steps_tests` (4 new), kittest `pq_editor_ui_tests` (1 new).
- **Step names, groups and load at Close & Apply, range partitions (2026-12-02).** A French
  editor names its steps in BIcraft's own French (`query.apply_step {ui_language: "fr"}`,
  `crates/data/src/m/step_names.rs`: `Lignes filtrées`, `Type modifié1`, `… (colonne insérée)`;
  [formats/locales.md](formats/locales.md), "Power Query step names"). The queries list's New
  group, Rename group, Delete group, Move to group and Enable load now wait in the window (the
  query marked `*`, the close question asked) and Close & Apply writes them with the queries,
  in its one undo step (`query.apply {groups, moves, loads}`); closing without applying drops
  them; a new query can join a group or turn its load off before it is applied (it is then
  written as a shared query). `query.apply` reloads a table with incremental refresh range
  partitions (`policyRange`): each runs the table's query with `RangeStart` and `RangeEnd` bound
  to its start and end in a `let` around the query, and the policy's `sourceExpression` follows
  the query; a table with a DAX or entity partition is refused while `refresh` is on, with the
  reason (it was written with a warning). Tests: engine `query_steps_tests` (4 new), kittests
  `pq_editor_ui_tests` (3 new, the groups test rewritten for the new behaviour).
- **Expand from the data, Cancel asks, group order and drag and drop, calculated tables after
  Close & Apply (2026-12-02).** Expand column reads the nested columns from the data
  (`query.expand_columns`, `crates/engine/src/query_expand.rs`: the nested tables' column names
  and the records' field names over the column's first 1000 values, in the order first seen) and
  lists them with check boxes, "(Select all columns)", "Use original column name as prefix" and,
  when more values exist, "The list may be incomplete" with Load more (100000 values); a column
  of records is expanded with `Table.ExpandRecordColumn` (`expand {record: true}`), and the
  step settings gear reads an expand step back (`Table.ExpandTableColumn` /
  `Table.ExpandRecordColumn` with or without the prefix, `transform_parse.rs`). BIcraft's own
  designs, not Desktop's workflow: the Advanced editor's Cancel asks before it drops changes
  (Discard / Keep editing), and queries are dragged onto
  a group's row to join it, onto Other queries to leave it (the query's menu, Move to group, is
  the keyboard's way); a group dragged onto a sibling takes its place, and Alt+Shift+↑ / ↓ on a
  focused group or its menu's Move up / Move down do the same; the order waits for Close & Apply
  (`query.apply {groups: [{op: order}]}`) and is kept by `query_group.order` in each sibling's
  `PBI_QueryGroupOrder` annotation, `query.list` giving the groups in that order, each followed by
  its subgroups. Calculated tables: when a PBIX's data is written, every calculated table whose
  DAX reads a table given new rows (directly, through a measure or another such table) is
  recalculated over them, as a refresh does (`pbix_struct::write_model`; before, it kept its
  stale rows after Close & Apply changed the table it reads); one BIcraft cannot evaluate keeps
  its stored rows; `query.apply` lists them (`recalculated: true`);
  a table that mixes M with a DAX or an entity partition is still refused while `refresh` is
  on, the error now naming each such partition and why. Tests: engine `query_steps_tests`
  (`expand_offers_the_nested_columns_read_from_the_data`,
  `query_groups_keep_the_order_they_are_given`,
  `close_and_apply_recalculates_the_calculated_tables_that_read_a_reloaded_table`, the DAX
  partition refusal's reason), kittests `pq_editor_ui_tests`
  (`queries_drag_into_groups_and_groups_take_their_order`,
  `cancel_in_the_advanced_editor_asks_before_dropping_its_changes`, the merge and expand test
  ticking the names read).
- **Opened in Desktop (2026-12-18).** Power BI Desktop 2.161.851.0 (Store) opened a PBIP and a
  PBIX of 19 queries BIcraft's `query.apply_step` wrote, in groups and a subgroup: no error,
  every table's rows equal BIcraft's preview, no step error; its save keeps a nested group as
  `queryGroup Parent\Child`, a query not loaded as a shared expression, and writes
  `PBI_QueryGroupOrder` on every group as the place among the siblings, which BIcraft now writes
  on a new group at once (`query_groups::number_groups`). The step settings gear now reads Pivot
  column and Append back, which Desktop's gear opens
  ([formats/data-sources.md](formats/data-sources.md), *The editor's M in Desktop's editor*;
  [formats/model-objects.md](formats/model-objects.md); corpus
  `crates/engine/tests/desktop/pq_g67.json`; tests in `crates/engine/src/query_function_tests.rs`).
- **The gear on every step Desktop opens one on (2026-12-19).** `transform_parse` reads back
  Choose columns (`Table.SelectColumns`: `keep_columns`), a filter's value list (`each ([C] = a
  or [C] = b)`, its `<>`/`and` form and `List.Contains`: `filter_values`), the column
  operations that take no value added as a new column (`Table.AddColumn(…, each
  Date.Year([Day]), Int64.Type)`, Month name, Start of…, Is even, Is odd…: `column_op {add,
  name}`, the type the operation's) and Custom column (`add_column`, its formula the M text as
  written, with or without a type; `add_column` takes `type`, a Change type name). `query.steps`
  names the step the settings read (`input`). In the editor the gear reopens Choose columns
  with the columns of the step it reads, ticked as kept; the column's filter menu with the
  values read where the step reads, ticked as the step keeps them; the operation's form with
  the new column's name; Custom column with its name, formula and data type (a new Data type
  list). Desktop lists Year and Is even added as a column as plain Add column steps (its kinds
  in the corpus) and Month name as its own kind; BIcraft reopens the operation's form for all
  three. Tests: data `choose_columns_value_lists_plain_new_columns_and_custom_columns_read_back`,
  engine `steps_desktop_opens_a_gear_on_offer_their_settings` (every step of the corpus Desktop
  opened a gear on) and `step_settings_read_back_and_rewrite_the_step`, kittest
  `the_gear_reopens_choose_columns_value_lists_new_columns_and_custom_columns`.
- **Left.** Desktop's French step names were not observed, BIcraft's may
  differ; what Desktop's own Choose columns and Custom column dialogs write when they change a
  step (the column order, the type) was not observed; nor are Desktop's drag and drop rules (a group dragged into another group is not
  offered: rename it to a path); Expand's list reads the first 1000 values (Load more 100000),
  and a column mixing tables and records expands as tables; turning load off is refused (not
  cascaded) when the table
  holds model objects, and is refused on a PBIX with data, as is moving a table's query to a
  group there (a Close & Apply that holds one is refused whole); a range partition's rows are
  BIcraft's evaluation of the query over its dates, not compared with a service refresh; a table
  mixing M with a DAX or an entity partition is not reloaded (refused with the reason: Power BI
  keeps a calculated table to its one DAX partition, and an entity partition's rows live in a
  source BIcraft does not read).
  Folding indicators: BIcraft's own (the query up to each step: folded, partially folded, not
  folded, unknown; [formats/data-sources.md](formats/data-sources.md), *Folding indicators*),
  not compared with Desktop's per-step indicators; each step is probed anew (navigation listings
  are read again per step); View native query is read-only and shows what BIcraft would send.
  Query diagnostics: one step (or each step in turn) at a time, BIcraft's own times; no recorded
  diagnostics session over a refresh, no diagnostics tables as Desktop writes them.
  Not compared with what Desktop writes: the `Changed Type1` naming, the generated M's spacing,
  `[PromoteAllScalars=true]`, rewiring after an insertion mid-chain.
- **Desktop 2.160 menus (2026-12-02).** The queries list's menu (15 items: duplicate, reference,
  create function and convert to parameter among them), a column header's menu (20) and an
  applied step's menu (11) were read in Desktop 2.160.1151.0 ([parity-checklist.md](parity-checklist.md)
  "Desktop UI inventory"). What they write in M counts here; their place and look do not.
  Include in report refresh is G130.
- **Effort.** M.

### G68. SQL Server connector left (2026-11-18)

- **Done.** `crates/sqlserver` (pure Rust, synchronous, std::net and rustls; TLS required):
  PRELOGIN, LOGIN7 with SQL authentication, SQL batches, the common column types, error tokens as
  M `DataSource.Error`, Azure routing, named instances through the SQL Server Browser; bounded
  reads, a fuzz target (`tds_tokens`). M: `Sql.Database` (navigation table of tables and views),
  `Sql.Databases`, `[Query=…]` as a native query; selecting columns, rows, `Table.FirstN` and
  (SQL Server only, non-text columns) `Table.Sort` fold into one `SELECT`. `source.credentials`
  keeps the user and password in session memory only (refused in server mode); Get data › SQL
  Server database and its Navigator; opt-in through `allow_connectors: ["sqlserver"]`. Note:
  [formats/tds.md](formats/tds.md).
- **Left.** Never run against a real SQL Server or Azure SQL (the opt-in test
  `BICRAFT_SQLSERVER_TEST_SERVER` was not run); Windows (NTLM) and Entra ID (`FEDAUTH`) logins
  landed 2026-12-01 ([sign-in.md](sign-in.md)) but were tried only against the test server, a local
  OAuth provider and, on Windows, the machine's own SSPI: a real tenant, Azure SQL and a domain
  SQL Server are left, Kerberos is not offered (NTLM only, through the `winauth` crate, unmaintained
  since 2019), Entra service principals and managed identities are not offered; the
  Navigator's M shape not compared with Desktop's; `Sql.Databases` is not in the gallery; datetime
  values to the millisecond; the options in `IGNORED_OPTIONS` have no effect; web, OData and
  SharePoint: G69. Privacy levels and the firewall landed on 2026-12-01 (G46, a server's level
  covers its queries; not compared with Desktop). (RUSTSEC-2026-0543, chrono unmaintained, which predated this
  lot, went with M11.43: chrono was replaced by jiff.)
- **Effort.** M.

### G69. Web, OData and SharePoint connectors left (2026-11-19, 2026-11-20)

- **Done.** `crates/webdata` (pure Rust, synchronous: ureq with rustls, roxmltree for CSDL):
  `Web.Contents` with `RelativePath`, `Query`, `Headers`, `Timeout`, `Content` (POST),
  `ManualStatusHandling`, `IsRetry`; status errors as catchable `DataSource.Error`; bounded
  bodies, deadlines, a response cache per connector. `OData.Feed` (JSON, OData v4; v3 JSON light
  names read): the service document as a navigation table (`Name`, `Data`, `Signature`, `Kind`),
  `$metadata` for the columns and types, an entity-set URL as a table; columns, whole-number,
  date, logical and null filters, sorts and row limits fold into `$select`, `$filter`,
  `$orderby`, `$top`; next links followed on the feed's origin. Get data › Web (a JSON document
  or delimited text at a URL) and OData feed, with their Navigator; opt-in through
  `allow_connectors: ["web"]` and `["odata"]`. Fuzz target `odata_payloads` and its smoke test.
  Note: [formats/odata.md](formats/odata.md).
- **Done (2026-11-20).** `SharePoint.Files`, `SharePoint.Contents` and `SharePoint.Tables` over
  the SharePoint REST API (`_api/web`, `odata=nometadata`, paged, same origin only), file
  `Content` and nested folders and list items read only when used; Learn's options checked.
  Credentials per URL prefix for Web, OData and SharePoint (`source.credentials {kind: "web"}`:
  anonymous, Basic, Web API key as `ApiKeyName` or a header, bearer token), in session memory
  only, scoped on redirects (followed by BIcraft, `Authorization` dropped across origins). Privacy
  levels None, Public, Organizational, Private recorded per data source (`source.privacy`) and
  listed with the credentials (`source.settings`). UI: Get data › SharePoint folder and
  SharePoint list, an Authentication choice in the URL forms, Home › Data source settings (Edit
  Permissions, Clear Permissions). Note: [formats/sharepoint.md](formats/sharepoint.md).
- **Done (2026-12-01).** `Web.Page` and `Html.Table` over BIcraft's own tolerant HTML reader
  (`crates/data/src/html.rs`: implied end tags, an implied `tbody`, character references, tables
  as grids with `rowspan`/`colspan` and header rows, a CSS selector subset; node, depth, grid,
  text and work caps; in the `odata_payloads` fuzz target and smoke test and the M token soup);
  Get data › Web lists an HTML page's tables (`Web.Page(Web.Contents(url)){n}[Data]`). OData v2
  and v3 services that answer in Atom XML (feeds, entries, AtomPub service documents) or verbose
  JSON (`{"d": …}`) are read through the same connector (`crates/webdata/src/legacy.rs`), dates
  folded as `datetime'…'` literals for them. SharePoint lists read with `ViewMode = "Default"`
  show lookup and person columns as their display texts (`$expand` of the lookup, `LookupField`
  else `Title`, several joined with `; `). `Xml.Tables` and `Xml.Document` landed with G108
  (2026-11-30). Notes: [formats/data-sources.md](formats/data-sources.md) (*Library*, Web pages;
  *Navigator*), [formats/odata.md](formats/odata.md) (*Formats*),
  [formats/sharepoint.md](formats/sharepoint.md) (*Lookup and person columns*).
- **Done (2026-12-01, privacy; 2026-12-02, levels per user).** Privacy levels are the user's:
  the session keeps them (`source.privacy`; a URL's or folder's level covers what is below it),
  never the file, and the desktop app keeps them in its settings. Every M evaluation of the model
  runs the data privacy firewall: a request (`Web.Contents`, an OData or SharePoint listing,
  lookup or folded query, a SQL Server query, a file read) that may carry the data of a source
  without a level to another source, an organizational source's data to a public source or one
  without a level, or a private source's data to any other source, is not sent and fails with
  `Formula.Firewall` (the query and the step named; for a source without a level, which sources
  need one and how to set it). The per-file option to ignore the levels is the model's
  `dataAccessOptions.fastCombine` (`source.firewall`, File › Options and settings › Privacy);
  found in an opened file, it applies only once the user confirms it in the session. Note:
  [formats/data-sources.md](formats/data-sources.md), *Privacy levels and the firewall*. Left:
  never compared with Desktop (which combinations it refuses, its messages' query and step names;
  Desktop asks for a missing level where BIcraft stops with an error saying how to set it); steps
  are followed, not single values, so one step reading a private and another source is refused
  even when no value passes; Desktop's own levels are not read; the browser app keeps no levels
  between sessions (the server session holds them while it lives); no level
  can be set for Databricks or Snowflake sources; Desktop's global privacy options (always
  combine, always ignore) are not offered; lazy contents a source listed are read without a check.
- **Done (2026-12-17, OData structured values).** An OData entity set's navigation properties are
  columns: one entity a record, a collection a table, each read from its navigation link (or the
  entity's URL and `/Nav`) only when its value is used, on the feed's origin, with its
  credentials, headers and caps; read once per evaluation; `$expand` in the URL or in `Query`
  (`#"$expand"`) read inline, next pages included. Complex properties are nested records,
  collection properties lists, `Edm.Duration` and v3 `Edm.Time` durations, typed from
  `$metadata` (v4 `NavigationProperty` `Type`, v3 `Association` ends).
  `Table.ExpandRecordColumn` and `Table.ExpandTableColumn` expand them (ExpandTableColumn also
  takes lazy tables, which it refused before). A navigation cycle stops at 32 links, a next-link
  loop inside an expansion and complex values nested past 32 are limit errors, collection values
  count toward the row cap. Fuzz seeds and smoke test cover the new payloads. A model load
  leaves these columns out, unread, and names them in its warnings, so an entity set loads the
  columns it loaded before (BIcraft's choice); an expanded column, or one built from them,
  loads; the editor's preview shows them as `[Record]`, `[Table]`, `[List]`. Note:
  [formats/odata.md](formats/odata.md#navigation-complex-and-collection-columns).
- **Done (2026-12-18, OData singletons and function imports).** The navigation table lists, after
  the entity sets, the service document's singletons that `$metadata` describes (`Data` the
  entity, a record read when used, its navigation properties read from its URL; `Signature`
  `"record"`, `Kind` `"Record"`) and the function imports of `$metadata` (v4 imports of unbound
  functions, each overload its own row; v2/v3 imports read with `GET`): `Data` an M function
  typed from `$metadata` (`Signature` its M function type, `Kind` `"Function"`), whose call checks
  its arguments, then sends `Name(p=v)` (v2/v3 `Name?p=v`, suffixed literals) through the privacy
  firewall and returns a table (pages followed, keyed under its `EntitySet`), a record, a list, a
  duration or a value by its return type. Action imports are not listed and are refused by name
  (`Source{[Name="Reset"]}`): a query does not change the service's data. Nested `$expand`
  options in `Query` (`Orders($expand=Customer($select=Name))`) are read inline level by level
  (tested), a single-valued chain read inline capped at 32 levels as links are. `Edm.Duration`
  (v2/v3 `Edm.Time`) columns are typed `duration` and load as a decimal number of days, as Learn
  says Power BI loads a duration. Caps: 1,000 function imports and 64 parameters read, 10,000
  calls per feed. The Get data Navigator lists the entity sets only. Fuzz seeds and the smoke
  test read function answers and nested expansions. Note:
  [formats/odata.md](formats/odata.md#singletons-and-function-imports).
- **Left.** Never run against a real service or SharePoint site (an in-process test server
  only); OAuth sign-in with Microsoft Entra ID landed 2026-12-01 (`source.sign_in`, bearer
  tokens for every URL under the signed-in prefix, [sign-in.md](sign-in.md)) but was tried only
  against a local provider, not SharePoint Online or a real tenant; no Windows authentication over
  HTTP (NTLM or Negotiate); the privacy firewall (2026-12-01, above) not compared with Desktop; no
  `Web.BrowserContents` (a page run as a browser, scripts included); `Web.Page`'s and
  `Html.Table`'s shapes (the `Document` tree, header names joined from several header rows,
  spanned cells repeated, the `[TextContent, Attributes]` record, the row stretch of
  `RowSelector`) are our reading of the reference, not compared with Desktop, and the HTML reader
  is not a conforming HTML5 parser (no foster parenting or adoption agency, a short list of named
  references); no binary metadata (`Value.Metadata` of a response); the shapes of OData singletons
  and function imports in the navigation table (`Signature`, `Kind`, a record for a singleton) are
  BIcraft's choice, not compared with Desktop (Learn does not describe them), `FunctionOverloads =
  false` (one union function) is not implemented, bound functions and actions are not offered,
  function parameters of date-and-time, binary, duration or structured types are refused, and the
  Navigator does not list singletons and functions; Atom inline expansions and Atom navigation
  links are not read; a model load leaves OData's navigation, complex and collection columns out
  (BIcraft's choice: what Desktop does with them on load was not observed); collection columns are
  typed `any`; a navigation cell's `is record` is true even when it reads as `null`;
  navigation reads run no privacy-firewall check (same origin as the feed); `$expand` in `Query`
  and the navigation shapes not compared with Desktop; no v2/v3 service
  was tried beyond the test server's; text comparisons are not folded (the service's collation
  is unknown); SharePoint `ApiVersion = 14` uses the version 15 endpoints,
  `DisableAppendNoteColumns` has no effect, list columns that are records (lookups, people) in
  the `All` view mode cannot be loaded into a model table (select or expand them first), the
  display text of a lookup is our reading (not compared with Desktop), nothing folds into a
  SharePoint request; the Navigator's M shapes (`Signature` and `Kind` columns, step names,
  `Csv.Document` without `Columns`, the SharePoint list step, the HTML table items) not compared
  with a file Desktop saved.
- **Effort.** M (OAuth sign-in: M; comparing the firewall with Desktop: S, black-box observations).

### G70. UI speed tests left (2026-11-19)

- **Done.** `crates/ui/src/tests/speed_ui_tests.rs` ([ui-perf.md](ui-perf.md)): the window over a
  generated report (8 pages of 10 visuals; 100,000 rows in the gate, 1,000,000 nightly), the
  engine on a worker thread and pages on the render thread as in the desktop; frame times and
  input-to-screen latencies of opening, idle, page tabs, dragging a visual, the Format pane, the
  formula bar, the Data view's scroll and the Power Query preview, asserted against generous
  budgets; an idle window requests no repaint.
- **Done (2026-11-25).** Resizing a visual (the content follows its outline on every frame) and
  opening a `.pbix` / `.pbip` from disk through the desktop's open path, stage by stage
  (`apps/bicraft-desktop/src/tests/open_speed_tests.rs`), measured in a release-like profile.
- **Done (2026-12-02).** Measured in the release profile itself (thin LTO), with the machine's
  state ([ui-perf.md](ui-perf.md) "Measured on 2026-12-02"): the report scenarios at 100,000 and
  1,000,000 rows, opening files from disk at 1,000,000 and 10,000,000 rows, the process's memory
  (working set and peak, after opening and at the end), the Model view's diagram over 300 tables
  (`a_model_of_hundreds_of_tables_stays_responsive`: drawn, idle without repaint, panned, zoomed,
  a card dragged), a soak of seeded random input with a mean frame budget and invariants every
  ten actions (`random_input_keeps_the_window_responsive`, 150 actions in the gate, 1,500 in
  `cargo xtask heavy`), and a saved baseline compared run to run (`BICRAFT_UI_BENCH_OUT`,
  `BICRAFT_UI_BASELINE`). No regression found; the diagram's idle frame (13 ms at 300 tables in
  view) is the heaviest, a quarter of it the Model pane laying out every row, left as is. Under
  a memory limit the row-by-row fallback counts its groups against the limit (512 bytes each,
  reserved in the session's pool) instead of capping them at 2,000,000
  (`under_a_memory_limit_the_fallback_makes_the_groups_it_admits`, seen failing with the cap).
- **Left.** The GPU's part of a frame (wgpu, texture uploads) and the OS event loop's latency
  (kittest has neither); the browser shell (wasm32, no clock in the tests); a soak driven through
  the running desktop app's control channel (the soak runs in kittest); numbers on Linux; the
  Model pane's tree laid out whole each frame. Without a memory limit, a visual the general
  evaluator cannot evaluate (more than 20,000 groups, more work than it allows) falls back to the
  row-by-row evaluator, which makes at most 2,000,000 groups a visual (the visual is then
  `unsupported`, its reason naming the cap; a visual of columns only of several tables, an
  `error` saying so); a top N kept while grouping would not lift it (every group's aggregate
  needs every row). View as (row-level security)
  still reads at most 2,000,000 rows a table. The Power Query preview of a step that is neither
  a row-by-row step nor a filter (a sort, a grouping, a join, a pivot) still evaluates its input
  whole; `Csv.Document` still reads and decodes its whole file for the first rows.
- **Done (2026-12-01).** The Power Query editor's preview and column profiling evaluate only the
  rows they show: `Table.FirstN` with a literal count runs the steps that allow it on their
  input's first rows (columns added, converted, renamed or removed, headers promoted, rows
  skipped, filled down), a filter on a few more rows, `Csv.Document` stops after them, and
  `Table.FromColumns` of `List.Numbers` / `List.Transform` lists reads their first items
  ([formats/data-sources.md](formats/data-sources.md) "First rows only",
  `crates/data/src/m/eval/prefix.rs`). Release-like build, BIcraft's own numbers, measured on a
  1,000,000-row CSV (Csv.Document, promoted headers, types, an added column, a filter):
  `query.preview` 8.1–10.1 s → 84–306 ms, `query.profile` (first 1,000 rows) 8.5–15.3 s →
  97–196 ms; the UI test's generated 1,000,000-row table, 11.1–11.3 s → 8–26 ms; the same rows
  each time ([ui-perf.md](ui-perf.md) "Power Query preview and the row-by-row fallback"). The
  row-by-row fallback reads tables of any size the storage engine reads: it streams the rows a
  block of 65,536 at a time (no key or code kept per row beyond the row's group number) and caps
  the groups instead of the rows (`SnapshotLimits::data_table_rows` now defaults to the storage
  engine's limit); a 100,000-group table visual over 3,000,000 and 10,000,000 rows, `unsupported`
  before, draws (warm evaluation 353–426 ms), peak memory unchanged. Tests:
  `crates/data/src/m/tests_prefix.rs` (the first rows equal the whole evaluation cut, over 22
  queries and 5 counts; a work budget the whole query exceeds still loads the first rows, seen
  failing without the change), `preview_grid_tests.rs` (the equivalence tests now cross blocks of
  1,000 rows; `the_row_by_row_fallback_caps_its_groups`, seen failing without the cap).
- **Done (2026-11-25).** The viewer's visuals through the storage engine
  ([ui-perf.md](ui-perf.md) "Visuals through the storage engine"): the general evaluator first,
  the row-by-row evaluator as the fallback; the 10,000,000-row files draw every visual (none
  before), the first snapshot at 1,000,000 rows 204–235 → 36–64 ms (release-like); tests in
  `crates/engine/src/preview_grid_tests.rs`. A top N filter beside a condition on the grouped
  table was dropped by the row-by-row evaluator (every row shown); fixed.
- **Effort.** S–M.

### G71. Visual calculations left (2026-11-19)

- **Done.** `visual.calculation.add`, `visual.calculation.set` (expression, rename, `hidden` on
  any field) and `visual.calculation.remove`, stored as PBIR `NativeVisualCalculation`
  projections and `hidden` flags that PBIP and PBIX round-trip; a binder of their own in
  `crates/dax/src/visual_calc.rs` (fields by name, axes, resets, cycles); evaluation over the
  visual matrix with axes, resets, the window shortcuts, `COLLAPSE`/`EXPAND` and their `ALL`
  forms, `ISATLEVEL`, `RANGE`, aggregations and scalar functions; tables, matrices and charts
  show them and drop hidden fields; the edit window (More options › New calculation) with the
  templates, the formula bar, the Hide switches and the visual matrix. Note:
  [formats/visual-calculations.md](formats/visual-calculations.md). 2026-11-23: `LOOKUP`
  (`EXPLICIT`) and `LOOKUPWITHTOTALS` over every level of the visual matrix, `OFFSET`, `INDEX`
  and `WINDOW` (as tables of `CALCULATE` and the `X` functions), `RANK` (`SKIP`, `DENSE`) and
  `ROWNUMBER`, `ORDERBY` of fields or expressions, `PARTITIONBY`, `ROWPAGES` and its
  combinations as walked axes (small multiples partition otherwise), and the axes ordered by the
  model's sort-by column; visits and positions capped, errors as blank cells or reasons
  (`preview_viscalc_tests.rs`: `lookup_and_window_functions_*`,
  `rowpages_walks_the_small_multiples`, `the_axis_follows_the_sort_by_column`,
  `window_arguments_out_of_reach_give_reasons`). 2026-11-24: `MATCHBY` of the visual's fields
  (they must single out the current cell in its partition, else an error in that cell) and
  `LOOKUP … INFERRED` (a field on a supplied field's axis with one value among the matching cells
  is inferred, not taken from the current cell) (`matchby_and_lookup_inferred_follow_the_matrix`, since 2026-12-10 `matchby_is_refused_and_lookup_inferred_follows_the_matrix`).
  2026-11-27: the small multiples as `ROWPAGES` levels: the visual matrix has levels without the
  small-multiple fields, so `COLLAPSE`/`COLLAPSEALL`/`EXPAND` along `ROWPAGES` (or to a
  small-multiple field), `ISATLEVEL` of one and `LOOKUPWITHTOTALS` without a value for each small
  multiple are evaluated (each was a reason); walks along `ROWS` restart on each multiple
  (`rowpages_navigates_across_the_small_multiples`, `rowpages_walks_the_small_multiples`). The edit
  window previews what is typed: `visual.calculation.add`/`set {preview: true}` evaluate the visual
  with the calculation and change nothing (no undo step, no revision); 400 ms after the last
  change the window sends it and shows the data in its matrix, or the error under the formula bar
  (`a_preview_evaluates_the_calculation_without_changing_the_report`, kittest
  `typing_previews_the_calculation_without_applying_it`).
- **Engine check (2026-12-02**, branch `fix/g30-g65-g71`). A table (18 calculations) and a
  matrix (14) recorded on Microsoft's engine (Power BI Desktop 2.160.1151.0) in
  `crates/engine/tests/visual_calculations/`, checked by `calculations_match_the_engine`: the 240
  cells the visuals show agree. Changed to follow the engine: `RANK`/`ROWNUMBER` are 1 on a total
  of the walked axes; a matrix is densified (every row member meets every column member, blank
  cells the walks see and the visual hides), which also changes `ROWNUMBER`/`MATCHBY` over
  sparse columns. [formats/visual-calculations.md](formats/visual-calculations.md).
- **Engine and Desktop check (2026-12-10**, branch `feat/g71-visual-calcs`, Power BI Desktop
  2.160.1233.0). The queries Desktop sent its engine for reports BIcraft wrote (a table, a
  matrix, column and line charts with a legend and with small multiples) were read from the
  engine's query trace; on the synthetic `trend.bim`, a two-column table, two matrices, a column
  chart, a line chart with a legend and two small-multiples charts (94 calculations: `LOOKUP`,
  `INFERRED`, no match, `LOOKUPWITHTOTALS`, `PARTITIONBY`, `ORDERBY` of several fields, blanks
  ordering, every reset, `ROWPAGES`) and 16 calculations the engine refuses are recorded in
  `crates/engine/tests/visual_calculations/` and checked by `calculations_match_the_engine`: every
  cell agrees (1,050), every refused calculation has a reason. Changed to follow the engine: a table's
  columns are one level of its rows; a relative reset on the deepest level stays at the first
  level at least; an error in any cell fails the whole calculation (its reason), and a lookup
  with no match is blank; `MATCHBY` is refused; `PARTITIONBY` takes only fields of the walked
  axes. The edit window: a field of its list dragged onto the formula bar is inserted in brackets
  where it is dropped, and a field clicked (or Enter) at the cursor (kittest
  `a_field_dragged_onto_the_formula_or_clicked_is_inserted`).
  [formats/visual-calculations.md](formats/visual-calculations.md).
- **Ranks at subtotals (2026-12-11**, branch `feat/g71-subtotals`). The engine's recordings above
  already hold `RANK` and `ROWNUMBER` at subtotal and total rows (each level ranked within its own
  level: a matrix's category subtotals among themselves, a column total's cells down the rows, a
  `ROWS COLUMNS` walk through the totals), and BIcraft agrees; `calculations_match_the_engine` now
  expands a matrix of two row levels, so the leaf rows under the column total are compared too
  (1,348 cells agree, 42 more). From Learn's pages of `RANK`, `ROWNUMBER`, `OFFSET`, `INDEX` and
  `WINDOW`: a reset combined with `ORDERBY` or `PARTITIONBY` is refused with a reason (it was
  evaluated), and an absolute reset at or above its level restarts on every cell, so `RANK` and
  `ROWNUMBER` are 1 on its subtotals (`rank_and_rownumber_reset_at_the_subtotals`). The pages
  say nothing of an error in one cell of a visual calculation, so the error scope is unchanged.
- **Errors as Desktop shows them (2026-12-13**, branch `feat/desktop-charts-observations`, Power
  BI Desktop 2.160.1233.0). On a synthetic report (`cargo xtask oracle-gen charts`), an `ERROR`
  in one cell, in every cell, or in one cell of a column chart's calculation puts the whole
  visual in error (the details name the calculation and pass on the engine's message); a chart
  with a legend and a second value is in error too (too many fields for the legend), and the same
  chart without a legend draws; `DIVIDE` by zero is a blank cell. BIcraft now evaluates
  `ERROR`, and the preview marks such a visual `data.error {kind: visual_calculation | legend_values,
  name?, reason}`; the renderer then draws its error state instead of its data (status
  `error`), in BIcraft's own words through the catalogue (`visual_error`,
  `visual_error_calculation`, `visual_error_legend`; English and French)
  (`a_calculation_error_or_a_legend_with_two_values_puts_the_visual_in_error`,
  `a_visual_in_error_draws_its_error_state_not_its_data`).
  [formats/visual-calculations.md](formats/visual-calculations.md#what-desktop-shows-2026-12-13).
- **Sort and row limit (2026-12-13**, branch `feat/g71-sort-orders`). `ORDERBY` of a field whose
  model column has a sort-by column orders it by that column, as the axis does (Learn says
  nothing of sort-by columns: BIcraft's reading; Desktop orders by the values, changed
  2026-12-14 below). The visual's own sort (by a measure) does not
  order the walks: Learn's `RUNNINGSUM` and `PREVIOUS` pages sort by the axis's grouping columns,
  ascending, when `ORDERBY` is omitted, so that rule stays and is now written down and tested.
  The rows past the visual's row limit are in the visual matrix (the overview lists data limits
  among what visual calculations do not support; BIcraft reads the matrix as the whole data):
  the evaluator hands them to the calculations, which the rows shown then see, up to a million
  rows, with a note when rows are left out (`orderby_of_a_field_follows_its_sort_by_column`,
  `the_visual_sort_leaves_the_axis_order`, `calculations_see_the_rows_past_the_row_limit`).
  [formats/visual-calculations.md](formats/visual-calculations.md#sort-and-row-limit-2026-12-13).
- **Sorts, row limit and lookups seen in Desktop (2026-12-14**, branch
  `feat/desktop-settle-readings`, Power BI Desktop 2.160.1233.0). On a synthetic project
  (`cargo xtask oracle-gen settle`), 17 tables and matrices read from Desktop's page: a sort by a
  measure leaves the walks on the grouping column ascending (BIcraft agreed); a sort by a grouping
  column orders the walks without `ORDERBY` (F to A; a table of Group and Region sorted by Region
  walks the regions across the groups), which BIcraft now follows (`Matrix::walk_order`);
  `ORDERBY` of a column with a sort-by column orders by the column's own values (month names
  alphabetically), which BIcraft now does, the axis keeping the sort-by order; calculations see
  every row past the row limit, and `LOOKUP`/`LOOKUPWITHTOTALS` on a matrix with subtotals give
  what BIcraft gives (both agreed). The cells are in
  `crates/engine/tests/visual_calculations/desktop_shown.json`, checked by
  `calculations_match_what_desktop_shows`; `orderby_of_a_field_orders_by_its_values_not_its_sort_by_column`
  replaces the earlier sort-by test.
  [formats/visual-calculations.md](formats/visual-calculations.md#sort-and-row-limit-2026-12-13).
- **Resets, multi-axis navigation and hidden grouping fields (2026-12-13**, branch
  `feat/desktop-resets-load-options`, Power BI Desktop 2.160.1233.0, Store). A synthetic report
  (`cargo xtask oracle-gen viscalc`, model `tests/visual_calculations/resets.bim`): ranks and row
  numbers under every reset form, running sums and moving averages with relative resets on a
  matrix with two row levels and one column level, `COLLAPSE`/`EXPAND` over `ROWS COLUMNS`, and a
  column chart with small multiples; each calculation's query run on Desktop's engine
  (`replay.ps1 -Queries`). Every reset without `ORDERBY` or `PARTITIONBY` is accepted, every one
  with them refused (18 refused calculations recorded). Two rules changed: a reset over several
  axes counts the levels of the axes' one hierarchy, the last axis outermost, and a relative reset
  skips the levels the cell is at the total of; `COLLAPSE`/`EXPAND` over several axes move each
  axis by the levels given. 670 cells differed before, none now (3,888 agree). A matrix whose row
  or column grouping field is hidden is drawn by Desktop as if it were not hidden; the preview now
  keeps those columns (`calculations_match_the_engine`,
  `a_matrix_draws_its_hidden_grouping_fields`).
  [formats/visual-calculations.md](formats/visual-calculations.md#resets-and-hidden-fields-2026-12-13).
- **Large visuals (2026-12-13**, branch `feat/g71-linear-windows`). A window function's partitions
  are found and ordered once per level and call (they were found and sorted again for every cell,
  so a running sum on more than about 4,500 rows gave the visit cap's reason), ranks read from
  the order, sums kept running along each partition, `EXPAND`'s children indexed once:
  `RUNNINGSUM`, `MOVINGAVERAGE`, `PREVIOUS`, `NEXT`, `FIRST`, `LAST`, `OFFSET`, `INDEX`, `RANK`,
  `ROWNUMBER`, `RANGE`, `WINDOW` (with `SUM`, `AVERAGE`, `COUNT`, their X forms and `COUNTROWS`)
  and `COLLAPSE`/`EXPAND` now take linear time (n log n with the ordering) up to the matrix's
  million rows; the cap is 64 million visits per calculation. A matrix's subtotal levels hold
  their rows past the row limit too (`window_functions_walk_a_hundred_thousand_rows`,
  `subtotal_levels_hold_the_rows_past_the_row_limit`).
  [formats/visual-calculations.md](formats/visual-calculations.md).
- **Left.** Desktop's own rendering of the recorded charts was not compared value by value (the
  values come from the engine with the query form Desktop sends, BIcraft's form adding totals the
  visual does not show). The app's live canvas shows the data marker as the renderer does only
  where it draws through `bicraft-render`; the edit window still shows the failing calculation's
  reason under the formula bar. A visual sorted by several fields, or by a column-axis field, was
  not observed (with "Show value as" the calculations see only the rows shown). Still visited
  cell by cell, so capped on large visuals:
  `LOOKUP`/`LOOKUPWITHTOTALS` (each scans its level), `MIN`/`MAX`/`COUNTA` over a wide window, an
  `ORDERBY` expression under `VAR`; a window of more than 1,024 cells not starting at its
  partition's first cell is summed as a difference of running sums (last bits may differ). `INFERRED` reads functional dependence from
  the visual matrix's values along the supplied fields' axes, not from the model (agrees on the
  recorded cases). Not evaluated (the column stays empty with its
  reason): a model table as a window function's relation, other DAX functions. The `queryRef`
  written for a calculation is its name (Desktop's choice is not documented). Desktop draws the
  calculations' values with two decimals under a measure formatted `0.##` (seen 2026-12-13, not
  compared with BIcraft's display).
  The live preview is not compared with Desktop's edit mode; fields dragged from the report's Data
  pane (rather than the window's list) are not taken.
- **Effort.** M (LOOKUP and the window functions over the matrix: M).

### G72. Mobile layout view left (2026-11-19)

- **Done.** View › Mobile layout: the phone canvas (portrait, Desktop's 324 × 3600 since 2026-11-24, below; first 323 per Microsoft
  Learn, at least 568 high), the Page visuals pane (drag or double-click a visual onto the
  phone), the canvas's gestures on the phone (move, the eight handles, Shift, arrows, the
  grid, 18 × 20 since 2026-11-24), Delete, the X and the menu to take a visual off, the Format pane writing the
  phone's own formatting (`visual.mobile_format`, `objects` and `visualContainerObjects` of
  `mobile.json`; `singleVisual.mobileObjects` / `mobileVcObjects` in a legacy layout) and
  *Clear mobile formatting*; `visual.mobile` takes a list of visuals in one step; the snapshot
  carries each visual's phone place and format; an option reads the phone layout in a narrow
  window ([desktop.md](desktop.md) "Mobile layout"). PBIR and PBIX round trips tested.
- **Checked in Desktop (2026-11-23, Power BI Desktop 2.159.1231.0, Store edition).** A project
  with a phone layout BIcraft wrote (`visual.mobile`, `visual.mobile_format`) opens, and Desktop's
  save writes each `mobile.json` back with the same content (CRLF line endings). View › Mobile
  layout (input events, the page's DOM read through the DevTools port) shows the card, the chart
  and the table at their `mobile.json` `x`, `y`, `width` and `height`, 1:1 in CSS pixels; the
  chart's title override from `mobile.json` `visualContainerObjects` shows on the phone while the
  desktop page keeps its default title. Desktop's phone canvas is 324 CSS pixels wide, scrolls to
  3600 high with 559 visible in that window, and its grid cells are 18 wide by 20 high.
- **Fixed (2026-11-24, maintainers' decision): the phone canvas is Desktop's.** It was 323
  wide (Learn's figure), at least 568 high, with an 8-point grid; it now takes the figures
  observed in Desktop 2.159.1231.0 above: 324 wide, 3600 high while the layout is edited (more
  only when visuals go further), a grid of cells 18 wide by 20 high, which the gestures snap
  to (move, resize, a drop from Page visuals, the next row of a double-click) and which
  `visual.mobile {snap: true}` applies for agents (x and width on the columns, y and height on
  the rows, at least one cell, kept inside the 324). The figures live in one place,
  `bicraft_render::phone`, read by the engine and the app. Not observed, so BIcraft's own
  choice and still open: how Desktop rounds a position onto its grid (BIcraft takes the nearest
  line), whether its canvas grows past 3600, whether it keeps a visual inside the width, and the
  559 visible pixels (that window's height, not a canvas figure; BIcraft fits about 568 points
  in the view when it picks the zoom). Positions already in a `mobile.json` are never moved by
  the change: files keep their bytes on a round trip. The narrow-window reading keeps its own
  height (at least 568, as tall as its visuals). Tests: `mobile_layout_snaps_to_desktops_phone_grid`
  (engine), `positions_go_to_the_nearest_grid_line_inside_the_phone` (render) and
  `mobile_ui_tests` (324 wide, 3600 high, drops and drags on the 18 × 20 grid), seen red before
  the change.
- **Done (2026-11-27): Auto-create, Remove all, copy, paste and duplicate on the phone.**
  `visual.mobile_auto {page}` lays out the page's shown visuals by BIcraft's own rule, not
  Desktop's: reading order of the desktop layout, stacked full width with one grid row between
  rows, the ratio kept between 120 and 480 high, two cards or slicers next in that order sharing
  a row at half width (60 to 240 high); mobile formatting kept, hidden visuals taken off.
  `visual.mobile_remove_all {page}` empties the phone layout. Both are View › Mobile layout
  buttons and canvas menu items, one undo step each. `visual.copy`'s clip carries the copied
  visuals' phone documents (`mobile`); `visual.paste` and `visual.duplicate` take `mobile:
  true` (the phone canvas's Ctrl+V, Ctrl+D and menu): the copy is a new visual of the same page
  that also goes on the phone canvas, at the copied phone place moved one grid cell while taken,
  with the copied mobile formatting ([desktop.md](desktop.md) "Mobile layout"). Tests:
  `mobile_auto_create_stacks_the_shown_visuals_inside_the_phone`,
  `mobile_remove_all_empties_the_layout_in_one_step`,
  `mobile_paste_and_duplicate_keep_the_visual_on_its_page_and_phone` (engine),
  `auto_create_and_remove_all_lay_out_and_empty_the_phone_in_one_step_each` and
  `copy_paste_and_duplicate_on_the_phone_keep_the_visual_on_its_page` (`mobile_ui_tests`), each
  seen red with the layout, removal or phone flag broken.
- **Checked in Desktop (2026-12-01, Power BI Desktop 2.160.1151.0, Store edition).** Two PBIPs
  BIcraft wrote from synthetic pages, driven by input events through the DevTools port, the
  canvas's DOM geometry read and the `mobile.json` files Desktop saved compared
  ([desktop.md](desktop.md) "Mobile layout" has the figures). Grid: with View › Snap to grid off
  Desktop moves and resizes its phone visuals freely (smart guides aside); with it on, a move puts
  the corner on the nearest grid lines, keeps the size and stops at the last grid line inside the
  phone, and a resize puts the corner and the size on the nearest lines. BIcraft snapped always and
  snapped a resize edge by edge: **fixed** (`crates/ui/src/canvas.rs`: the phone canvas follows
  Snap to grid, a snapped move stops on the last grid line inside, a snapped resize snaps corner
  and size; test `the_phone_canvas_follows_snap_to_grid_as_desktop_does`, seen red before). The
  canvas: a visual a file puts at y 3500 (300 high) or past the right edge stays where it is,
  Desktop's grid stopping at 3600 and its scroll reaching the visual: **matches** (BIcraft keeps
  positions; its canvas grows). Auto-create (*Optimize the page for mobile*) on three pages: 8
  points between rows and between two visuals sharing a row, two cards 158 + 158, a lone card or
  slicer full width, positions off the grid, `z` and `tabOrder` copied from the desktop layout.
  BIcraft left one 20-point grid row, set half widths of 162, kept a lone card or slicer half
  wide and numbered the layers in reading order: **fixed** to Desktop's (engine
  `visual.mobile_auto`; test `mobile_auto_create_stacks_the_shown_visuals_inside_the_phone`,
  seen red before). Desktop's heights follow a rule of its own (a 600 × 300 column chart 180
  high, a 400 × 300 table 300, a 200 × 350 table 446.4): BIcraft keeps its ratio rule. The Format
  pane's eraser (*reset to desktop*) saves a `mobile.json` with the position alone: **matches**
  *Clear mobile formatting*.
- **Left.** Desktop's Auto-create heights (above) and how it orders and pairs visuals in general
  (on one page it put a slicer before two cards higher on the desktop page and paired two cards
  of different rows, 100 and 216 wide); a drop from Page visuals is not compared with Desktop (BIcraft
  snaps it to the grid). No group on the phone canvas:
  the format notes do not say how a visual group appears in a mobile layout, `visual.mobile`
  refuses a group and the phone canvas draws every visual alone (Ctrl+G says so); no cut there
  (it would take the visual off the page). The override semantics
  of the other mobile `objects` (per selector, property by property: BIcraft's reading of Learn)
  are unchecked. No filter of
  the Page visuals pane by appearance, no shown/hidden toggle from the pane; the fx dialog and
  the image's scaling stay the visual's own on the phone; the phone's `tabOrder` is written by Auto-create only; the narrow-window
  option goes by the report area's width only (no device or orientation detection).
- **Effort.** S–M.

### G73. Themes and high contrast left (2026-11-19)

- **Done (2026-11-19 to 2026-11-20).** The View › Themes gallery of BIcraft's eight own themes,
  Customize current theme, the high-contrast UI theme and the view-only high-contrast report
  palette; the summary is in [history](history/gaps-done.md#summary-as-of-2026-11-25).
- **Done (2026-11-27): high contrast outside the window.** `report.render {high_contrast:
  true}` and `bicraft-cli render --high-contrast` draw the pages with the app's high-contrast
  palette (View › High-contrast colours; the report file does not change; [render.md](render.md)
  "High contrast"), so MCP and the CLI have it too. The desktop reads Windows contrast themes
  once at start (the per-user high-contrast flags, `windows-registry`'s safe API,
  `bicraft_desktop::contrast`): when they are on and no theme is stored, the window starts in
  High contrast with the pages in high contrast, as the browser does with `forced-colors`
  ([design.md](design.md) §8). Tests: `high_contrast_draws_the_high_contrast_palette` (engine:
  another picture, every text run at 7:1 or more on the black page) and
  `the_on_bit_turns_high_contrast_on` (desktop).
- **Done (2026-12-01): PDF, HTML viewer, live and Linux detection.** `report.export_pdf
  {high_contrast: true}` (File › Export › Export to PDF › High-contrast colours, checked while the
  pages are shown in high contrast): the PDF's vector operations record the colours as painted,
  so the PDF matches the PNG ([render.md](render.md) "High contrast"). The HTML viewer
  (`bicraft-cli view`, `mcp --view`) has a High contrast button that follows `forced-colors` /
  `prefers-contrast: more` until pressed: the viewer draws the page with the renderer's palette
  (`GET api/contrast/<page>`) and keeps its hit map ([view-snapshot.md](view-snapshot.md) "High
  contrast"); the page is not ported, the renderer draws it. The desktop re-reads the setting every
  2 s while it runs and follows a change both ways, keeping the user's stored theme; on Linux it
  reads the XDG desktop portal's `org.freedesktop.appearance` `contrast` over the session bus
  (`zbus`, already linked through AccessKit); the browser app follows its media queries live
  ([design.md](design.md) §8). Tests: `high_contrast_reaches_the_pdf` (render and engine, seen
  red), `pages_are_drawn_in_high_contrast` (view, seen red), `a_contrast_change_while_running_is_followed`
  (ui), `a_change_is_given_once_with_a_repaint` and `the_portal_asks_with_one` (desktop),
  `export_to_pdf_picks_pages_and_writes_the_file` (ui, the new box).
- **Done (2026-12-12): `bicraft-cli serve`'s viewer and the page's chrome.** `GET
  …/view/api/contrast/<page>?v=<view>` draws the page of that view's own snapshot in high contrast
  (`bicraft_view::draw_page`), its image served to that view only at `api/asset/<id>`; the HTML
  page's CSS applies the egui app's high-contrast tokens under `prefers-contrast: more` (unless
  the button is off) and while the button is on, and system colours under `forced-colors: active`,
  with visible focus rings ([view-snapshot.md](view-snapshot.md) "High contrast"). Tests:
  `a_views_page_is_drawn_in_high_contrast` (mcp), `high_contrast_follows_the_system_with_the_apps_palette`
  and `high_contrast_tokens_meet_the_contrast_ratios` (view), each seen red.
- **Left.** The built-in themes have not been opened in Desktop. The report palette is BIcraft's
  colour mapping (close hues share a colour, images unchanged), not compared with Power BI's
  high-contrast rendering. The Linux portal reader was compile-checked on Windows (zbus builds
  there) but not run against a Linux desktop's portal. The HTML page's high-contrast chrome was
  not looked at in a browser (static CSS checks only), and its boxes drawn by the page itself
  (wireframe mode, or when the drawing fails) keep the report's colours. `report.print` has no
  high-contrast option.
- **Effort.** S.

### G74. Web viewer regression checks left (2026-11-19)

- **Done.** `cargo xtask webcheck record|check` ([webcheck.md](webcheck.md)): `bicraft-cli view` on a
  completed copy of our synthetic `visuals` fixture, seven walkthroughs of the HTML viewer
  (opening, page tabs, a slicer, a data point, a drill, a bookmark, the page's own tabs) in Craft
  Anything's headless browser, screenshots compared with baselines kept outside the repository,
  a pass/fail table and diff images. Not part of `cargo xtask ci`; skipped without the tool.
- **Left.** The egui app (`bicraft-cli view --ui egui`, `/app/`): it needs the wasm bundle embedded,
  and its controls are drawn on a canvas, so Craft Anything's states capture finds nothing to
  click; its gestures would go through the control channel (`--control`) instead. Real clicks
  on the page's visuals: `web_walkthrough_record` reads the page (Deep mode), which is never
  used, so slicer, point, drill and bookmark gestures are sent as the page sends them
  (`POST /api/interact`) and only the click handlers of the tabs are exercised
  (`web_page_states_capture`, which found one tab to open in the proof run). No export
  walkthrough: `bicraft-cli view` has no export (the download link is `bicraft-cli serve`'s). Baselines
  depend on the machine (the browser's language and colour scheme come from the system; the
  screenshot is the browser's own window size, 750 x 485 in the proof run, not the 1280 x 800
  asked). No run on Linux yet.

### G75. Groups and bins left (2026-11-19)

- **Done.** `column.group` adds a list group (`SWITCH(TRUE, …)` with `(Blank)` and `Other`, or
  the ungrouped values kept) or bins (numbers by size or into a number of bins, dates by years,
  months, days, hours, minutes or seconds) as a calculated column with the `GroupingMetadata` extended property, in one
  undo step; `replace` edits a group; the snapshot reads a group's definition back (`group`).
  The evaluator now computes calculated columns that the data does not hold (literal
  partitions, or added after the data was stored), so groups work in queries and visuals before
  any save. The Groups dialog opens from the Data pane's column menu (New group), Column tools ›
  Data groups and the Model view's Table tab. Round trips through PBIP (TMDL) and PBIX tested.
  Note: [formats/groups.md](formats/groups.md).
- **Checked in Desktop (2026-11-23, 2.159.1231.0 Store).** Desktop computes and lists the groups
  and bins BIcraft writes. Its Edit groups opened a BIcraft list group without its groups: it
  reads them from the `GroupingDesignState` annotation, whose shape Desktop wrote for its own
  group; `column.group` now writes it for list groups ([formats/groups.md](formats/groups.md)
  "Desktop answers"). Desktop's SWITCH and `GroupingMetadata` match BIcraft's.
- **Done (2026-11-23, later).** Bins take the form Desktop 2.159.1231.0 saved for bins made in
  its own dialog: its DAX (numbers toward zero, a number of bins computed from the column's
  minimum and maximum so it follows a refresh, months restarting each year, days from day 1),
  its `binningMetadata` unit codes (4 year, 6 month, 8 day, 9 hour, 10 minute, 11 second; none
  for a number of bins), the format strings and a `GroupingDesignState` with a `BinItem`
  (`Floor` with the public `TimeUnit`, or `Discretize`); dates bin by hours, minutes and seconds
  too. Desktop's Edit groups then opened BIcraft's number, count, month and hour bins and its list
  group with their definitions, without error ([formats/groups.md](formats/groups.md)
  "Re-check"). The evaluator stores numbers as dates in a date/time calculated column.
- **Done (2026-11-27), without Desktop.** A blank listed in a list group is an explicit member:
  the design state lists the `semanticQuery` null literal in the group's `In` values and leaves
  out the `(Blank)` placeholder; it is written, saved to PBIP and read back. A number of bins on
  dates (`bin_count` on a date column) is written as a bin size in the date form, the data's span
  in the unit divided by the count and rounded up (without a unit, the largest the span holds
  that many times). Group data (`visual.group_points`, the menu of a data point) makes a list
  group of the category values of the points selected in a visual (Ctrl+click), else of the
  point right-clicked, and adds to an existing group column of the same column. All three are
  BIcraft's own forms, **not compared with Desktop** (not seen in a Desktop file)
  ([formats/groups.md](formats/groups.md) "BIcraft's own forms").
- **Done (2026-11-30), without Desktop.** Group data now shows the group in the visual: the group
  column takes the grouped column's place in each role of the visual that shows it (a role that
  already shows the group column only loses the grouped one), in the same undo step as the group,
  and the visual's point selection is cleared; the answer's `bound` lists the roles changed. Test:
  `group_data_groups_exactly_the_selected_points`.
- **Checked in Desktop (2026-12-01, 2.160.1151.0 Store), and fixed.** Desktop's Edit groups never
  finished loading a design state with the null literal; it opens the blank as the placeholder
  item named after the group that lists it, which `column.group` now writes (confirming the
  dialog sends the blank back to Desktop's own placeholder). Desktop offers Number of bins on
  dates and saves the numbers' `Discretize` form on the dates (bins that follow the data);
  `bin_count` on dates now writes that form, takes no unit, and the Groups dialog offers it.
  Desktop's Group data on two selected bars adds the group to the chart's Legend and keeps the
  axis; `visual.group_points` now does the same on a chart with the column in `Category` and an
  empty legend. Tests: `group_data_groups_exactly_the_selected_points`,
  `a_number_of_bins_on_dates_divides_the_span_of_the_dates`,
  `a_blank_listed_in_a_group_is_a_member_of_its_design_state_and_round_trips`,
  `a_date_column_takes_a_number_of_bins` (the Group data and dialog tests seen failing first)
  ([formats/groups.md](formats/groups.md) "Desktop answers (2026-12-01 …)").
- **Checked in Desktop (2026-12-18, 2.161.851.0 Store), and aligned.** Group data and New group
  on our synthetic report of two related tables (column charts by a text, a whole number, a date
  and a true/false column, a chart by Region with Category in the legend, a table, a matrix),
  recorded in `crates/engine/tests/desktop/group_data.json` ([formats/groups.md](formats/groups.md)
  "Group data"). `visual.group_points` now writes what Desktop wrote: the legend field is a
  `GroupRef`; Group data joins the group column the chart shows as a `GroupRef` of the column
  (the chart unchanged), else makes a new `<column> (groups)`, `… 2`, … (Desktop's rule: it joins
  only the group shown); it is refused where Desktop offers none (tables, matrices, points of two
  columns, a group shown as a plain `Column`, true/false columns) and the menu hides it on tables
  and matrices; a group of a group column is Desktop's too. Group columns get
  `SummarizationSetBy = Automatic`. Whole number, decimal and date literals in the DAX and the
  design state are the ones Desktop wrote. The snapshot and the viewer read a `GroupRef` as its
  group column (`grouped` lists the column it groups). Tests:
  `group_data_tests::group_data_include_and_exclude_write_what_desktop_wrote`,
  `group_data_tests::what_desktop_saved_reads_back`, `group_data_groups_exactly_the_selected_points`.
- **Left.** On a chart without a legend role, Group data puts the group in the column's place
  (BIcraft's own choice, not observed in Desktop); a visual that shows the field through a
  hierarchy level is left as it is. Desktop's `__PBI_SemanticLinks` annotation (the grouped
  column's link to its group) is not written (Desktop reads groups without it), and a rename of a
  group column does not follow into the visuals' `GroupRef` bindings. List groups of true/false
  columns are BIcraft's own (Desktop makes none). A structural PBIX save of a day or time bin
  (numbers in a date/time column) is not tested. The Data pane's menu says New group on a group
  column too (the dialog opens as Edit groups). A group of dates is named after its days
  (Desktop: long date texts in the machine's time zone).
- **Effort.** S.

### G76. Quick measures left (2026-11-19)

- **Done.** `measure.quick {kind, params, table?, name?}` writes an ordinary measure from
  BIcraft's own DAX template for 25 calculations (aggregates per category, filtered value and
  its differences, year-, quarter- and month-to-date, year-over-year, quarter-over-quarter and
  month-over-month change, rolling average, running total, totals for a category filtered or
  not, addition, subtraction, multiplication, division, percentage difference, star rating,
  concatenated list), validated by the DAX binder, in one undo step. The Quick measures dialog
  opens from Home › Quick measure and the Data pane's New quick measure (a table's menu, or a
  field's, which starts as the base value); a filter's values are ticked from the column's
  values. Evaluator tests on a small synthetic model with a date table. Note:
  [formats/quick-measures.md](formats/quick-measures.md).
- **Done (2026-11-24).** *Sales from new customers* (base, customer, date: the customers with
  nothing bought before the context's first date, whatever the other filters) and *Correlation
  coefficient* (Pearson's over a category, both values not blank), as Learn names them (Filters,
  Mathematical operations); `year_end_month` gives year-to-date a fiscal year end (`"6/30"`);
  time intelligence on a column with auto date/time walks its date table's dates
  (`T[C].[Date]`), and on a column that is neither that nor a marked date table's the result
  warns. Evaluator tests: `sales_from_new_customers`, `correlation_coefficient`,
  `fiscal_year_to_date`, `time_intelligence_on_a_fact_date_column`.
- **Left.** The rolling average counted on a calendar of every date when the date column has
  gaps. The templates are BIcraft's own and are not compared with the DAX or the results of a
  quick measure Desktop wrote (Learn gives neither the inputs nor the DAX of the two new ones).
  **Not relaxed, by design:** on a date column with gaps and neither auto date/time nor a marked
  date table, time intelligence still sees only the dates present: a template cannot tell a
  day's context from a month's or a year's when only the dates holding rows are known, so
  shifting them (`DATEADD`) misses dates without rows and snapping to whole periods would change
  results at finer grains; the fix is in the model (a date table holding every date, marked).
- **Effort.** S.

### G80. Custom visuals left (2026-11-19)

- **Done.** `visual.import_custom {path | data}` reads a `.pbiviz` as hostile input (32 MB at
  most, 256 entries, capped decompressed sizes and expansion ratio, plain names only, the guid
  checked; [formats/pbiviz.md](formats/pbiviz.md)) and stores it as Desktop stores an embedded
  visual: `CustomVisuals/<guid>/package.json` and `resources/<guid>.pbiviz.json` with a
  `CustomVisual` resource package in `report.json`; the same guid replaces it.
  `visual.remove_custom {name, force?}` removes it (refused while visuals use it, unless
  `force`). `report.custom_visuals` lists it; the snapshot carries `report.custom_visuals` and a
  visual's `custom_visual` with the package's icon; the Visualizations pane shows a cell per
  custom visual with its icon (a click adds or switches to that type) and Desktop's "…" menu
  (Import a visual from a file, Remove a custom visual), Insert › Import a visual too; the
  desktop reads the file through its dialog, the browser through a file upload. PBIP and PBIX
  round trips tested; a fuzz smoke test and a cargo-fuzz target (`pbiviz_read`) cover the reader.
- **Done (2026-11-20, M11.30): custom visual projects without Node.** `visual.scaffold` writes a
  project (`pbiviz.json`, `capabilities.json` with the data roles and format options of its form,
  a TypeScript visual with `getFormattingModel`, CSS, an icon we draw); `visual.build` compiles its
  TypeScript and bundles it with swc (`crates/tsbuild`, Apache-2.0 crates from crates.io) with a
  module registering the class under the guid; `visual.pack` writes the `.pbiviz`;
  `bicraft-cli visual new|build|pack`; Insert › Visuals › New visual project, Compile a visual, Package a
  visual. A packaged visual imports back through `visual.import_custom` and survives PBIP and PBIX
  round trips (engine tests); [formats/pbiviz.md](formats/pbiviz.md) "Visual projects".
- **Seen in Desktop (2026-11-23).** A `visual.pack` package embedded by `visual.import_custom`
  in a PBIX is drawn by Desktop 2.159.1231.0 with its engine's data, now that `visual.build`
  names the bundle after the guid (`var <guid> = …`, `default` = the plugin). Before that fix,
  the visual was registered but stayed empty. WebAssembly runs in the sandbox (M11.31).
  [formats/pbiviz.md](formats/pbiviz.md) "Seen in Desktop".
- **Left (projects).** Desktop's own import dialog given a `visual.pack` package, and its format
  pane cards, are not checked. The build strips types without checking them
  (no TypeScript type checker in Rust); npm packages are refused (no `node_modules`, the API
  package only for its types), as are `.tsx` (JSX), LESS styles, import cycles and dynamic
  `import()`; no source maps, minification, `stringResources` or `externalJS`; `package.json`
  has no `build` field. swc's crates are pinned to the newest that built with the workspace MSRV
  then (1.90); the browser app does not build them (the engine is native only).
- **Out of scope: AppSource (Get more visuals).** Desktop fetches AppSource visuals from
  Microsoft's store: it needs the network, a signed-in Microsoft service, its terms and its
  catalog. BIcraft never connects to Microsoft services at run time (AGENTS.md §4), so it does
  not build it. A report's `publicCustomVisuals` references are listed and kept, never fetched;
  a visual of that type is drawn as a labelled placeholder.
- **Left.** **A custom visual's JavaScript is never run**: its visuals are drawn as a placeholder
  with the package's icon and name, not as the visual (a sandboxed JavaScript host would be an
  XL project of its own, docs/target-app-parity.md). Its data roles are not offered as wells in
  the Build pane (the visual takes no fields there). A legacy layout (`Report/Layout`) is
  refused: its resource packages are not written. The browser uploads at most 5 MB (the bytes
  travel in base64 in one MCP request, whose body is capped at 8 MB). Not checked in Desktop:
  Desktop's own import dialog (whether it asks before replacing a visual of the same guid), a
  package whose `.pbiviz.json` is not named `<guid>.pbiviz.json`, a BIcraft-imported package
  opened in Desktop (only the layout of §11 of pbix-package.md, built by hand, was).
- **Effort.** — (AppSource: out of scope; the data roles' wells: S; the Desktop check of a
  packaged visual: S; npm packages and LESS: L).

### G81. DAX query view left (2026-11-20)

- **Done.** The app's DAX query view (`crates/ui/src/dax_query.rs`), from the status bar's view
  icons and Analyze › Run DAX query, as Microsoft Learn's "DAX query view" page describes
  Desktop's: query tabs along the bottom (new, rename by a double click or the tab's menu,
  duplicate, close; the last one closed leaves an empty tab), kept per document as view state;
  the DAX editor with the formula bar's colours; Run, Ctrl+Enter and F5 run the tab's query
  through `dax.evaluate`; the results grid (sortable, Copy as TSV) with the row count, a picker
  when the query has several EVALUATEs, and errors inline with an icon and the word Error. Each
  `DEFINE MEASURE Table[Name] = …` gets a lens, "Update model: Add new measure" or "Update model:
  Overwrite measure", and the tool bar's "Update model with changes" applies them all, through
  the new command `dax.apply_define {query, measures?, force?}` (`crates/engine/src/dax_define.rs`:
  the query parsed by `bicraft-dax`, the measures added or their expression replaced in one undo
  step, validated with every change made; an unknown table, a measure of another table, a query
  that does not parse or invalid DAX change nothing). The ribbon's Run DAX query and Update model
  open the view and act on its tab. PBIP (TMDL) and PBIX round trips tested.
- **Done (2026-11-23).** The tabs are the open file's: `file.open` reads a PBIP project's
  `<Name>.SemanticModel/DAXQueries/*.dax` and `.pbi/daxQueries.json` (tab order, tab shown) as
  Microsoft Learn's "Power BI Desktop project semantic model folder" describes them
  ([formats/dax-queries.md](formats/dax-queries.md); `crates/pbip/src/dax_queries.rs`); the view
  loads them from the snapshot's `dax_queries` and hands them back with the new command
  `dax.set_queries` 1.5 s after a change and before every save (`dirty.queries`, the tab's
  unsaved dot); `file.save` writes them (text bytes as typed, closed tabs' files removed,
  byte-identical on Windows and Linux), `file.save_as` / `project.new` into the new project
  (`crates/engine/src/dax_queries.rs`). Format query: `dax.format` (`crates/dax/src/format.rs`,
  our own layout; only white space changes, checked token for token and idempotent), a tool bar
  button and the command palette. Cancel: `dax.cancel` moves the session's cancel epoch, which
  the evaluator checks with its time budget, so every `dax.evaluate` started before it stops
  ("The query was cancelled."); read-only, so a server runs it beside the query; the desktop
  app's source also raises the session's cancel flag as the command is sent. Squiggles: the text
  is checked with `dax.validate_query` 0.35 s after typing stops, the first error underlined and
  told above the results (line, column, message), as the formula bar does.
- **Done (2026-11-27).** The view's editing tools (`crates/ui/src/dax_query_tools.rs`), pure
  view state like typing: **Comment** (the tool bar's button, Ctrl+/) puts `// ` before the
  lines the selection touches at their common indent, or removes the line comments (`//` or
  `--`) when every non-blank one has one, the selection kept on the lines; **Find and replace**
  (the tool bar's button, Ctrl+F, Ctrl+H for the replace field): a row above the editor with the
  match count, previous and next (Shift+Enter, Enter), Match case, Whole word, Replace, Replace
  all, Esc to close, the matches marked in the editor (background and underline) and the current
  one scrolled into view; a **Data pane** at the right of the view (the tool bar's Data pane
  button hides it; a search box): the model's tables with their columns and measures, hidden
  ones dimmed, Right / Left unroll and roll a table; a click or Enter on a column or a measure
  inserts `'Table'[Column]` or `[Measure]` at the editor's cursor; the right-click menu
  (Shift+F10) of a table, a column or a measure writes a **quick query** into a new tab and runs
  it with `dax.evaluate`: `TOPN(100, 'Table')`, `DISTINCT('Table'[Column]) ORDER BY` it,
  `ROW("Measure", [Measure])`, or inserts the reference. The shortcuts are in Shift+?'s list
  (none clashes: the formula bar's Ctrl+H is not shown in this view, the registry declares
  neither). EN/FR; the controls are named in the accessibility tree. Tests:
  `dax_query_ui_tests` (comment, find and replace, Data pane, quick queries, French) and
  `dax_query_tools::tests`, each seen failing with its feature disabled.
- **Done (2026-11-27, later).** **Define quick queries**: the new read-only command
  `dax.define_query {table?, measure?, references?}` (`crates/engine/src/dax_define.rs`) writes
  a `DEFINE` block, one `MEASURE 'Table'[Name] = expression` per measure as the model has it,
  and `EVALUATE ROW("Name", [Name], …)` of the measures asked for; with `references`, every
  measure they reference, transitively, after the binder's dependency graph
  (`bicraft_dax::deps`), each before the measures that use it (an iterative walk, a cycle walked
  once). The Data pane's menu of a table has **Define all measures**, a measure's **Define with
  references**; the query goes to a new tab and runs (the palette's entry opens the view; from
  the control channel with `table` or `measure` it does the same). `dax.evaluate` now accepts a
  query measure whose text is the model's own (nothing to replace), so these queries evaluate
  where a model measure uses one of them. The Data pane lists **hierarchies** (Right / Left
  unroll them; a level inserts its column) and a **calculation group's items** (an item inserts
  `'Group'[Column] = "Item"`, the group's first visible column). **Drag**: every field row
  (column, measure, level, item) drags into the editor, a caret shows where it lands and the
  reference is inserted at the drop point (a click or Enter still inserts at the cursor). The
  **lenses** sit on their own line above each DEFINE MEASURE, from MEASURE's column: the line's
  first blank is laid out taller (`dax_query_tools::lift`), so the text drops below the room
  the lens takes; a line without a blank (`DEFINE MEASURE…` at column 0 with no space) keeps
  its lens at the right end. EN/FR. Tests: engine
  `define_query_writes_a_tables_measures_or_a_measure_with_its_references` (the query validates,
  evaluates and applies back unchanged) and `define_query_with_references_walks_a_cycle_once`;
  kittests `define_quick_queries_write_the_measures_with_their_references_and_run`,
  `the_data_pane_lists_hierarchies_and_calculation_items`,
  `a_field_dragged_into_the_editor_lands_where_it_is_dropped`,
  `a_lens_sits_on_its_own_line_above_its_measure`; unit test
  `a_lifted_line_keeps_its_text_and_drops_below_the_room_for_its_lens`.
- **Done (2026-11-28).** The Data pane has two tabs, **Data** (the tree above) and **Model**: the
  model's objects grouped by kind (calculation groups with their items, cultures, data sources,
  functions, measures, perspectives, relationships, roles, shared expressions, tables with their
  columns, hierarchies and measures), each group with its count, drawn by the Model view's own
  Model tab (`model_explorer::Explorer::tree_ui` over the snapshot's model) with its search box.
  A measure, a column or a calculation item inserts its reference at the editor's cursor, as on
  the Data tab; every right-click menu item (Shift+F10) runs its engine command as in the Model
  view (rename, delete, new role, culture, query, TMDL script…), through the same dispatch
  (`App::explorer_run`, `App::explorer_form`). Keyboard: the tabs and rows take the focus, Enter
  activates them, Right / Left unroll and roll a focused branch, table or hierarchy (now in the
  Model view's tree too). EN/FR; rows, tabs and the search box are named in the accessibility
  tree. Tests: `the_data_panes_model_tab_lists_the_models_objects_by_kind`,
  `the_model_tab_in_french`, each seen failing before the tab existed.
- **Left.** A PBIX or PBIT keeps the tabs for the session only (a save warns): no public
  description of where a package holds them, so it needs a Desktop observation (save a PBIX with
  query tabs, read its parts) before BIcraft writes anything there; a thin report's
  `<Name>.Report/DAXQueries/` is not read; from the desktop app connected to a remote server,
  Cancel waits behind the running query (that source sends one request at a time; closing the
  request is what stops a server query there); a query that
  redefines a model measure with another text, where another model measure uses it, is still
  refused by the evaluator; Ctrl+F not checked in a browser, which may keep it for its own find;
  the text cursor on a lens line is as tall as the line and its lens. The Define queries' text is
  BIcraft's own, not compared with Desktop's. Desktop's own tab-name rules are not known.
- **Checked in Desktop (2026-11-23, 2.159.1231.0 Store).** A project BIcraft wrote opens with its
  tabs in order and the default tab shown; Desktop's save keeps the unchanged `.dax` files' bytes
  and rewrites `daxQueries.json` in the same shape with CRLF line endings
  ([formats/dax-queries.md](formats/dax-queries.md) "Desktop answers").
- **Effort.** M (PBIX storage, after a Desktop observation).

### G84. App keyboard navigation left (2026-11-20)

- **Done.** `crates/ui/src/keyboard.rs`, after Microsoft Learn's "Keyboard shortcuts in Power BI
  Desktop": Ctrl+F6 / Ctrl+Shift+F6 move between the window's sections (ribbon rows, formula bar,
  the view, each side pane, page tabs, status bar), F6 activates the Selection pane, Tab and
  Shift+Tab wrap inside a section, Right / Left unroll and roll the Data pane's tables, folders and
  hierarchies; every window is a modal dialog for the keyboard and the pointer (Tab trapped,
  Escape closes, the focus returns to the opener; first control focused when opened from the
  keyboard); a 2 px focus ring in the `focus` token (4.5:1 on every surface, light, dark and high
  contrast); the accessible names of every control in the views and the Manage relationships,
  Manage security roles and Customize theme dialogs, checked by a walk of the AccessKit tree
  (the Data and Filters panes' search boxes were unnamed). Since 2026-11-23: Alt (alone) or F10
  key tips on the ribbon, letters generated from the registry per tab and language, unique and
  prefix-free within a level, each running its button's command id (`crates/ui/src/key_tips.rs`);
  Shift+? lists the registry's shortcuts and the navigation keys, searchable, EN/FR
  (`crates/ui/src/shortcuts_list.rs`); Shift+F10 opens the focused control's right-click menu (the
  selected visual's on the report page), first item focused, focus back on close; the Model
  view's Properties and Data panes are sections of their own. Since 2026-11-27
  ([desktop.md](desktop.md) "Keyboard navigation and screen readers"): the Menu key opens the
  same menus as Shift+F10 (egui 0.37 reads it as `Key::Menu`, no shell mapping needed); the
  canvas's visuals take egui's focus one by one (`crates/ui/src/visual_focus.rs`), Tab and
  Shift+Tab in the report's tab order then reading order, the focused visual selected so the
  arrows move it, Ctrl+Right enters its points, Delete removes it, Escape returns to the page,
  each a figure in the AccessKit tree named after its title, selected, with its place in the
  order and read-only when the session cannot move it; Alt+Shift+1 collapses every table of the
  Data pane and Alt+Shift+9 expands them all (Desktop's keys; the Report and Model views' Data
  panes, listed by Shift+?); the status bar's message is a polite live region that names the
  section Ctrl+F6 or F6 moves to and says when the tables were collapsed or expanded.
- **Done (2026-11-28).** Alt+Shift+1 / 9 also collapse and expand the DAX query view's Data
  pane (its tables, their hierarchies rolled up too); on a Model tab (the DAX query view's or
  the Model view's) they roll up or unroll every branch of the tree, the model's row staying open,
  and the live region says "All branches collapsed" or "All branches expanded" (EN/FR). Tests:
  `alt_shift_1_and_9_collapse_and_expand_every_table` (the DAX query view added, EN/FR) and
  `alt_shift_1_and_9_collapse_and_expand_every_branch_of_a_model_tab`, each seen failing first.
- **Left.** Shift+F10 and the Menu key open nothing on a
  control without a right-click menu (the Selection pane's rows have none). Key tips are
  painted, not in the AccessKit tree. The name test covers the views and three dialogs, not
  every dialog. Not run with Narrator, NVDA or JAWS (only the AccessKit tree egui builds was
  read, including the live region); F6, Ctrl+F6, Alt, F10, the Menu key and Alt+Shift+digits
  not checked in a browser, which may keep them, nor in the running desktop window (whether
  Windows' Alt / F10 window-menu handling comes first, whether Alt+Shift switches the input
  language, whether winit delivers the Menu key on this keyboard).
- **Effort.** S (screen-reader and browser runs).

### G92. Map visuals left (2026-11-20)

- **Done.** [formats/maps.md](formats/maps.md): the four map types take their wells and format
  cards; `shape_map.set_map` stores a custom TopoJSON or GeoJSON map as a `ShapeMap` item of
  `RegisteredResources` (Format › Map settings › Add a map type in the app); the renderer
  (`crates/render/src/maps.rs`, PNG, PDF and the app) draws bubbles at their latitude and
  longitude on a Web Mercator base map of Natural Earth's 1:110m country outlines (public domain,
  bundled, 41 KB; drawing only) and a shape map's custom areas in its projection, coloured by
  Legend or Color saturation with a legend and tooltips (Zoom › Auto zoom fits the areas with
  data); a click on a bubble or an area selects it and cross-filters the page. Locations that
  are country names (English, French, long, formal) or ISO alpha-2 / alpha-3 codes are placed
  offline: bubbles at the country, or a filled map's countries filled. `shape_map.set_map
  {builtin: "world_countries"}` (Format › Map settings › World countries (Natural Earth)) writes
  Natural Earth's countries into the report as an ordinary custom TopoJSON `ShapeMap` resource.
  2026-11-23, Power BI Desktop 2.159.1231.0: a shape map with the World countries map opens,
  draws the matched countries and saves the `shape` object and the TopoJSON back unchanged
  (the property shape `shape.map.geoJson` and the file are confirmed); Desktop fills every
  matched area with one colour when only Color saturation is bound, so BIcraft no longer draws a
  gradient (regression test `shape_maps_colour_matched_areas_alike_and_select_them`).
- **Fixed (2026-11-24, by the maintainers' decision: an open basemap instead of Bing).** Maps,
  filled maps and Azure Maps draw on a free, open vector basemap
  ([formats/maps.md](formats/maps.md) "The open basemap's detailed layers"): under 90° of
  longitude, Natural Earth's 1:50m countries and lakes; under 70°, also the admin-1 boundaries
  of the nine countries Natural Earth splits at that scale and city names (never over a data
  bubble), all in theme colours, light and dark, marked "Made with Natural Earth"
  (`crates/render/geo/ne_50m_basemap.bin`, 329,555 bytes, public domain, made by
  `cargo xtask geo-bundle --basemap` from SHA-256-checked sources). Locations naming one of
  Natural Earth's 1,251 populated places (optionally `, country` or `, state`) are placed
  offline. Golden pages `maps.png` and `maps-dark.png` (bubbles on five continents, cities,
  a filled map), tests `geo` (+2), `maps_tests` (+1, Lake Geneva drawn as water: seen red at
  1:110m). Same renderer for PNG, PDF, the app and the browser app.
- **Left.** Places other than countries and Natural Earth's populated places (smaller towns,
  regions, postcodes) without latitude and longitude need geocoding by Bing or Azure Maps (a
  placeholder says so); a city name shared by several places takes the most populous unless
  qualified; a filled map's colour saturation by conditional formatting (Fill colours fx) is not
  applied; filled maps fill countries only (no states or provinces); Desktop's built-in shape
  maps (USA, Canada, …) are Microsoft's map data and are not bundled; maps from a URL are not
  fetched; no online map tiles (an opt-in tile server was left out: a synchronous renderer below
  the network layers, no synchronous fetch in the browser, PDF embedding third-party rasters,
  and OpenStreetMap's tile policy needing a cache and per-server opt-in; formats/maps.md);
  the detail stops at 1:50m (no streets, no 1:10m coasts). page.html draws a labelled box (web viewer). A custom
  map in a legacy-layout PBIX is refused on save: the legacy item type code of `ShapeMap` is not
  observed. The shading Colors › Color saturation sets (what Desktop writes, how it shades) is
  not drawn. Map and filled map were not compared with Desktop: its security option turning
  them off was left unchanged (it sends locations to Bing). Data labels on maps are BIcraft's
  reading; heat map, clustering, map styles and the other zoom options are kept but not drawn.
- **Effort.** M (page.html, a Desktop check of the property shape and the legacy code with the
  packaging oracle); L (geocoding would need the online service: out of scope offline).

### G99. Gantt visual (2026-11-20)

- **Done.** [formats/gantt.md](formats/gantt.md): the published report theme schema 2.159
  (vendored, replacing 2.157) adds `ganttChart`; BIcraft accepts it as a built-in type
  (`visual.add`, `report.apply`, themes), checks `visual.format` against its objects (`bar`,
  `milestone`, `progress`, `row`, `axis`, the column objects) and gives the Format pane Bars,
  Milestones, Progress, Rows and Axis cards. Files keep a Gantt visual byte for byte (PBIP and
  PBIR PBIX round trips tested). 2026-11-23: a wells test against Desktop 2.159.1231.0
  (gantt-A/B/C/R, docs/formats/visual-roles-bb.md) read the roles `Task` (grouping, 1),
  `StartDate` and `EndDate` (a date column summarized as earliest / latest, or a date measure;
  1 each), `Progress` (measure, 1), `Category` (grouping, up to 3), `Columns` and `Tooltips`
  (measures); no other well takes a field before `Task`. `crates/visuals/src/roles_bb.rs` holds
  them: the Build pane shows the wells, the gallery offers the Gantt, `visual.bind` checks them.
- **Done (2026-11-23, drawing).** The engine evaluates a Gantt one row per task (earliest start
  first without a saved sort, at most 1,000 rows); `format.gantt`, `gantt_rows` and
  `gantt_widths` carry its formatting, per-member collapse and column widths;
  `crates/render/src/gantt.rs` draws the task list and detail columns, category rows (70/80/90 %
  tints, chevron, plus/minus or caret, collapsed state read), bars, milestones (four shapes),
  progress, an auto-scaled (days, months, years) or two-level time axis with gridlines and
  shaded week days, top, bottom or both, inverted or not; a click selects a task or a category
  for cross-filtering, hover shows its fields. Tests:
  `crates/engine/tests/report/gantt_tests.rs`, `crates/render/src/gantt_tests.rs`, the `gantt`
  golden page.
- **Done (2026-11-27, reading).** A category's expand/collapse icon toggles it in the reader's
  view (`view.interact` `gantt_toggle`, listed last in `format.gantt_rows`; the report not
  changed, `reset` drops it). Rows that do not fit scroll (a scroll bar on the right of the time
  line) and the time line zooms (1 to 512 times, auto-scale picking the unit again, a window bar
  under the rows): both are the app's view state (`RenderOptions::gantt`, never in the file or
  the snapshot). The app lays labelled controls over them (`crates/ui/src/gantt_ui.rs`):
  Expand / Collapse buttons, the scroll bar (arrows, Page Up / Down, Home, End, track click,
  drag), the time line's zoom slider (+, -, left and right arrows, Home), the window bar, the
  wheel, horizontal scroll and Ctrl+wheel. Tests: render `gantt_tests` (scrolling, zoom, the
  icon's action), engine `the_readers_expand_collapse_hides_and_shows_a_categorys_tasks_in_the_view_only`,
  kittest `gantt_ui_tests` (4), each seen failing without its change.
- **Done (2026-12-02).** A today line: in the app, where the reader's local date falls in the
  time line's window, a dashed accent line across the rows and a mark in the header band whose
  tip says "Today" and the date (`RenderOptions::today`, view state: files, exports and goldens
  draw none; the shells give the machine's or the browser's time zone, `Shell::local_offset`;
  the phrase `today` in the snapshot's UI strings, 8 languages). BIcraft's own marker: neither
  Learn nor the 2.159 schema describe one. The Format pane offers the schema's enumerations as
  choices: milestone shape, primary and secondary date units, axis position, gridline and
  divider styles, the expand/collapse icon ([formats/gantt.md](formats/gantt.md)). Test: render
  `the_readers_today_is_a_line_across_the_rows_named_in_the_header`, seen failing with the line
  not drawn.
- **Left.** Sizes, colours and label formats are BIcraft's choices, not compared with Desktop's
  drawing (nor whether Desktop draws a today line); Desktop's zoom slider (`zoomShow`, `zoomMin`,
  `zoomMax`) is not read; how Desktop saves a per-member collapse and `shadingDays` in PBIR was
  not observed, so the reader's collapse is not saved. page.html does not draw the Gantt. The
  date-only restriction of Start and End is not checked (BIcraft's role kinds have no data
  type). Custom dash arrays are not offered.
- **Effort.** S (a Desktop comparison: drawing, zoom slider, saved collapse).

### G97. DAX user-defined functions left (2026-11-20)

- **Done.** [formats/dax-udf.md](formats/dax-udf.md): `function.add`, `function.set`,
  `function.rename` and `function.remove` (`crates/engine/src/udf.rs`), each one undo step;
  definitions parsed and validated by `bicraft_dax::udf` as `DEFINE FUNCTION` against the model
  (names, types, subtypes, pass modes, defaults, recursion); call sites checked by the binder
  (arity, scalar or table arguments); measures and `dax.evaluate` queries (with `DEFINE
  FUNCTION`) that call one are evaluated by inline expansion (val arguments bound once, expr
  arguments substituted); compatibility level raised to 1702; TMDL, TMSL and PBIX round trips
  tested. The Model explorer lists Functions with New, Edit (the DAX editor form), Rename,
  Delete and Script TMDL.
  2026-12-02: report-level measures follow `function.rename` (`report_calls_rewritten`);
  `model.validate` validates every function and lists one that stopped validating (`kind:
  "function"`); the DAX query view's Update model saves a `DEFINE FUNCTION` (`dax.apply_define
  {functions?}`, the "Update model: Add new function" / "Overwrite function" lens), tested in
  `crates/engine/tests/model/udf_tests.rs`, `apply_define_tests.rs` and
  `crates/ui/src/tests/dax_query_ui_tests.rs`.
  2026-12-12: reference parameters: a `ColumnRef`, `MeasureRef`, `TableRef` or `CalendarRef`
  argument must be a column, measure, table name or model calendar written as such, `AnyRef` any
  of them; the binder refuses any other argument (an expression, a call, a value, another kind)
  with `argument-type` naming the parameter, what it takes and what it got (`udf::check_call`);
  the arguments are inlined as written, so `CALCULATE`, `ALL`, `VALUES`, `SUMMARIZECOLUMNS` and
  `t[C]` in the body act on the real objects (evaluated against hand-written measures in
  `udf_tests.rs`); ref-typed signatures round-trip through TMDL, TMSL and PBIX as written.
- **Left.** No Quick queries on a function. Not checked in Desktop: the reference-argument rules
  (Learn gives none: BIcraft checks at the call even when the body leaves the parameter unused)
  and the Update model lens over a `DEFINE FUNCTION`.
- **Effort.** S (Quick queries, a Desktop round).

### G98. TMDL view left (2026-11-20)

- **Done.** [formats/tmdl-view.md](formats/tmdl-view.md): `tmdl.script {objects}` and
  `tmdl.apply {script}` (`crates/tmdl/src/script.rs`, `crates/engine/src/tmdl_script.rs`):
  createOrReplace of tables, members under `ref table`, functions, expressions, relationships,
  roles, perspectives, cultures, data sources, query groups and the whole model, one undo step,
  DAX validated before anything changes, errors as `line L, column C`. The app's TMDL view
  (`crates/ui/src/tmdl_view.rs`): script tabs, Apply (Ctrl+Enter), Script model, Copy, Go to the
  error; Script TMDL on the Data pane's and the Model explorer's menus fills the empty tab or
  opens a new one. PBIP and PBIX saves of an applied script tested.
  2026-12-02: `tmdl.check {script}` lists the problems at their lines and previews the changes
  (before and after TMDL) without changing the session; the view checks the text after a pause,
  underlines the first error, and has a Problems pane (a click goes to the line) and a Preview
  pane (removed and added lines); the editor colours TMDL with the theme's syntax tokens
  (`crates/ui/src/tmdl_text.rs`); `tmdl.scripts` / `tmdl.set_scripts` keep the tabs, saved in a
  PBIP project's `TMDLScripts/` with `.pbi/tmdlscripts.json` (Learn's folder; the JSON shape
  assumed to be `daxQueries.json`'s); KPIs, annotations, levels and calculation items under
  `ref measure`, `ref column`, `ref hierarchy` and `ref calculationGroup` are applied alone; an
  object carrying a model object's lineage tag under another name renames it (DAX and the report
  follow, one undo step).
- **Left.** No compatibility-level upgrade prompt (functions raise the level silently); the
  shape of `tmdlscripts.json` was not read from a project Desktop saved; Preview, the Problems
  pane, renames and nested objects not compared with Desktop; other nested kinds (perspective
  members, partitions' own children, extended properties alone) are refused under `ref`.
- **Effort.** S (a Desktop round: a saved `TMDLScripts` folder, Preview, renames), S (the
  upgrade prompt).

### G100. Excel Power Pivot import left (2026-11-20)

- **Done.** [formats/powerpivot.md](formats/powerpivot.md) (M11.33): `file.open` of an `.xlsx` /
  `.xlsm` reads `xl/model/item.data` (bare or XPress9-wrapped ABF, `ErrorCode` CRC markers,
  `ApplyCompression` Plain LZ77 per file with `crates/xpress8`), the ASSL metadata of
  compatibility levels 1100/1103 (tables, columns, calculated columns, hierarchies,
  relationships, measures) and every column's values with the VertiPaq decoder, and gives a
  new Power BI model held in memory, saved with `file.save_as` / `file.convert` as PBIX, PBIP,
  PBIT or model.bim (`file.save` never writes the workbook). The Open dialog offers Excel
  workbooks.
- **Done 2026-11-23.** A workbook Excel 16.0.20625 saved from our own synthetic worksheet tables
  (three tables, two relationships, three measures with formats and a description; built
  through Excel's COM object model by `oracles/powerpivot-excel/make-model.ps1`,
  its computer name scrubbed by the `scrub_workbook` example) is a fixture with its
  `SOURCE.txt`. Reading it found and fixed: the ABF reader named `<db>.0.db.xml` and the
  measure group / partition files `.xml` (a file whose name starts with its group folder's
  name was taken as inside it), which hid the compatibility level and the database name;
  measure format strings, descriptions, display folders and hidden flags are now read from the
  MDX script's `CalculationProperties`; the CRC end marker has a final XOR (CRC-32/BZIP2), so
  the synthetic writer's markers were wrong (fixture re-blessed). BIcraft's DAX results on the
  imported model, and after a save as PBIX, equal Excel's engine on the same queries.
- **Left.** Calculated columns, hierarchies, hidden columns and measures, display folders and
  KPIs are checked on synthetic workbooks only: Excel's object model cannot create them (the
  Power Pivot window can, on the user's screen). Not supported: backups holding
  `metadata.sqlitedb` (none seen: Excel 16.0.20625 still writes ASSL 1103), the workbook's
  connections (each table's M keeps the source query as a comment and raises an error on
  refresh; a worksheet-linked table has no query at all), KPIs, the model's culture,
  perspectives, and the sheet content. The CRC markers are dropped, not verified. BIcraft's
  synthetic workbook opens in Excel with an empty data model (no `x15:dataModel` extension nor
  connections), which is fine for a reader fixture. The parity row stays P for the connections
  and the objects not yet seen in an Excel-saved file.
- **Effort.** S for a second Excel-saved fixture (calculated column, hierarchy, hidden objects,
  through the Power Pivot window); M for connections and `metadata.sqlitedb`.
### G103. More readers left (2026-11-20)

- **Done.** [formats/import-sources.md](formats/import-sources.md): `file.open` reads a `.vpax`
  (its `Model.bim`, else `DaxModel.json`, plus the VertiPaq Analyzer statistics in the result),
  a `.pbids` (one query per connection), a `.pq`/`.m` section document or single expression, a
  `.pqt` template, a Dataflow Gen2 definition (`mashup.pq` with `queryMetadata.json`) and a CDM
  `model.json` (entities, typed columns, relationships) as a new, unsaved model;
  `objects.import` takes the same files as sources. Every reader is capped (file size, part
  sizes, objects, nesting) and fuzzed (`import_readers`); XML parts are never parsed.
- **Done without Desktop (2026-11-30).** A `.pbids` file leads into the Navigator of its source:
  `source.navigate {path: "….pbids", connection?}` maps each connection to Get data's Navigator
  parameters and lists a local file or folder at once (a relative path from the file's folder; in
  server mode under the root); a database or a URL is not contacted, its parameters come back
  (`navigate`) for Connect; `analysis-services`, a server without a database and other file types
  are refused with the reason; `file.open` lists the mapping in `connections`. In the app,
  opening a `.pbids` opens Get data on its first connection (the Navigator, or the SQL Server or
  address form filled in). A new model read from a `.vpax` and not saved yet answers
  `model.storage_stats` with the file's statistics (`source: "vpax"`, relationships with their
  columns; Analyze › Storage statistics is enabled through a new `stats` need), dropped by
  `file.open` or `model.new` ([formats/import-sources.md](formats/import-sources.md)). Tests:
  `pbids_leads_into_the_navigator_of_its_source`, `vpax_reads_back_with_and_without_model_bim`
  (storage statistics), `a_pbids_source_outside_the_root_is_refused`; kittests
  `open_a_pbids_file_gives_a_new_model` (now checks the source's table and the filled-in form)
  and `open_a_pbids_file_shows_the_navigator_of_its_file`.
- **Left.** Read from public descriptions only: no file exported by the service, Desktop or
  VertiPaq Analyzer was read, so the `.pqt` metadata part name, a real Dataflow export and a real
  `.pbids` or `.vpax` are unverified; whether Desktop's Navigator after a `.pbids` lists the same
  items is not compared. Tables read from a query have no columns until the query runs
  (`table.import` with `replace: true`, or a refresh in Desktop); a `.pbids`'s dataflow and other
  protocols are refused. A VPAX opens editable, not read-only.
- **Effort.** S per kind once a real export is at hand.

### G104. Redact secrets left (2026-11-20)

- **Done.** `file.redact {path, out, data?}`, `bicraft-cli redact` and File › Export › Redact a copy
  for sharing write a PBIX, PBIT or PBIP copy whose connection strings, credentials, servers,
  databases, paths and URLs (also URLs inside report text) are stable placeholders, and with
  `data` the stored text values too. The copy is reopened and every written byte (each part,
  the decompressed DataModel, every project file; UTF-8 and UTF-16LE) is scanned: a copy where
  a collected value survives is deleted and the command fails.
- **Done without Desktop (2026-11-28).** The names a query navigates to are redacted even when
  no source argument holds them: a database (`Source{[Name = "db"]}` after `Sql.Databases`, a
  `Kind = "Database"` record) everywhere, like a source's database argument, a schema or an item
  (`{[Schema = "dbo", Item = "Orders"]}`) as `schema_N` / `item_N` in the queries only, since it
  is often also a model table's name, which is kept. Paths inside a sentence (`C:\…`, `\\server\…`,
  `/a/b`; a Windows path over spaces while the next word continues it) are collected as URLs
  are. With `data`, Enter data's compressed rows (inflated, rewritten, compressed again),
  `#table` rows, calculated tables' DAX literal rows and stored text, and the stored text of
  import tables share one `value_N` per text. Numbers, dates, times and logicals stay, also as
  text (Enter data types its text cells in a later step): replacing them would change column
  types and the model's results. A PBIP copy keeps a `.pbi/cache.abf` rebuilt for the redacted
  model (its other `.pbi` files are machine and editor state, not copied); the post-write check
  also reads the decompressed cache and the copy's queries for navigated names
  ([formats/import-sources.md](formats/import-sources.md#fileredact);
  `navigation_names_and_paths_in_sentences_are_redacted`,
  `literal_data_and_calculated_tables_are_redacted_with_data`,
  `a_redacted_project_rebuilds_its_cache`).
- **Done without Desktop (2026-11-30).** A PBIX's `DataMashup` part ([MS-QDEFF] layout,
  `crates/pbix/src/mashup.rs`) is read and rewritten: its section documents' members are
  collected like the model's queries (also queries found only there), its M documents get the
  same placeholders as the model's partitions and expressions (with `data`, their literal data
  the stored data's `value_N`), its permissions and metadata XML and other text parts are
  redacted as text parts, and its permission bindings are kept as read. The post-write check
  opens the copy's `DataMashup` (each ZIP inside it too) and scans every decompressed part and
  its queries for navigated names; a `DataMashup` that does not read fails the command. With
  `data`, the text literals of measures and calculated columns get the stored data's
  `value_N` (a filter on a stored value still finds its rows), except `FORMAT`'s format
  argument (`the_data_mashup_part_is_redacted_like_the_model`,
  `measure_and_calculated_column_literals_are_redacted_with_data`).
- **Left.** Not tried on a Desktop-saved file, in particular one with a `DataMashup` part (the
  layout is read from the public spec on our own synthetic parts; whether Desktop accepts the
  copy's kept permission bindings is untested).
- **Effort.** S (a Desktop-saved file).

### G105. Spec visual left (2026-11-23)

- **Done.** `visual.set_spec {page, visual, spec}` checks a declarative chart spec (marks, encodings
  from the `category` and `values` roles, band, linear and time scales, axes, legend; capped,
  every error with its place), embeds the BIcraft Spec custom visual (its TypeScript compiled by
  `bicraft_tsbuild`) and stores the spec in the visual's `spec.json` property;
  `visual.spec_template` gives starting specs; `visual.scaffold {template: "spec"}` writes the
  visual's sources. `report.render`, PDF export and the app draw the spec with the renderer's own
  layout, which golden tests hold equal to the TypeScript's (run with Node where it is installed).
- **Seen in Desktop.** Power BI Desktop 2.159.1231.0 drew version 1.0.0.0 like `report.render`
  (a combo and a `Date` category on a time scale, 2026-11-23); 1.0.1.0 fixes the legend overlap and
  the cut tick label seen there (reopened: fixed), and the format pane shows the spec's text area.
- **Spec edited in Desktop (2026-11-23, same version).** The line's colour changed in the Format
  pane's Spec (JSON) text area (input events): the visual redraws with the new colour; Desktop's
  save stores the spec in `visual.json` as the same literal form BIcraft writes (the diff is line
  endings only), and BIcraft renders the saved project with the new colour. That save also wrote
  the `CustomVisualMetadata` item's `path` as its `name`: BIcraft had named the item by the guid,
  so the path became `<guid>` and the visual was not registered when the file was reopened.
  `visual.import_custom` now names the item `<guid>.pbiviz.json` like its path, and the Spec
  visual is reinstalled when its item has the old name; a project written that way kept the path
  through Desktop's save (`imports_lists_snapshots_and_round_trips`).
- **Default title (2026-11-23).** Desktop draws its default title ("Total et Target par K" in a
  French Desktop) above the Spec visual, in the same place and style as a built-in chart's, and
  the drawing below it. The renderer now keeps the container's title for the Spec visual (other
  undrawn custom visuals still show a labelled box without one):
  `the_spec_visual_has_the_default_title_above_its_drawing`.
- **Left.** A report written before the fix with another custom visual keeps the guid-named
  item until it is imported again. The runtime's tooltips, selection and cross-filtering,
  Ctrl+click, background clear, context menu and keyboard focus were seen in Desktop 2.159.1231.0
  on 2026-11-24 ([community-visuals.md](community-visuals.md) Runtime, "Seen in Desktop"; the
  focus is kept after a selection since 1.1.2.0); high contrast and the Spec visual's landing
  page were not checked there. Its roles read Catégorie and Valeurs in that Desktop's French Build
  pane, its Modern, Bold and Minimal looks (the spec's `style`) draw as `report.render` draws
  them, and a bookmark restores a selection in it (2026-11-24, G114). No
  small multiples or second y axis; the live viewer's HTML page draws it
  from the renderer's image since 2026-11-24 (G29); the two layouts and the runtime are run only where Node is on the PATH.
- **Stacked bars and sorting (2026-12-02, 1.6.0.0).** Both drawers
  ([formats/spec-visual.md](formats/spec-visual.md) "Stacked bars", "Sorting"): a bar mark with
  `"stack": true` shares one slot of its band with the other stacked bars and starts where they
  end on its side (negative values below zero; the y domain holds the stacks; only the outer
  segment keeps its rounded end; labels in the segment's middle; repeated series stack too);
  `x.sort {field, order}` orders a band scale's rows by the category or a measure (missing values
  last), the data points keeping their data row for selection and tooltips. Six golden layouts
  and five refused specs, the TypeScript equal to the Rust under Node; unit tests
  `stacked_bars_pile_up_in_one_slot`, `a_sorted_band_scale_orders_its_rows_and_keeps_their_points`,
  `stacking_and_sorting_are_checked` seen failing first. Not yet opened in Power BI Desktop. Left
  then: stacking areas or lines, 100 % stacks, sorting by a stack's total (the last two in 1.7.0.0).
- **Small multiples, right axis, 100 % stacks (2026-12-02, 1.7.0.0).** Both drawers
  ([formats/spec-visual.md](formats/spec-visual.md) "Small multiples", "Right axis", "100 %
  stacks", "Sorting"): a field in the new `facet` role (Small multiples / Petits multiples, bound
  with the category in one categorical `select`) splits the spec into a grid of titled panels
  (at most 36, the rest named in a notice; `facet {columns, scales}`, shared scales by default:
  every panel over the same categories and domains; independent: each panel its own); a mark's
  `y` `{"field": …, "axis": "right"}` is drawn on the right axis (`spec.y2`: title, grid, min,
  max, zero), its ticks right of the plot; `"stack": "percent"` stacks bars as shares of each
  row's sizes on a percent axis; `x.sort {field: "stack"}` orders rows by the stacked bars' total.
  The checker refuses misuse with its place (twelve refused golden specs: facet columns, scales
  and keys, an unused `y2`, an axis name, `axis` outside `y`, a right stacked bar, mixed stack
  kinds, a measure on a percent left axis, a stack value, a stack sort with no stack, an unknown
  sort field). Ten golden layouts, the TypeScript equal to the Rust under Node; unit tests
  `small_multiples_draw_a_panel_per_facet_value`, `a_mark_on_the_right_axis_has_its_own_scale`,
  `a_percent_stack_fills_every_row_alike`, `sorting_by_the_stack_orders_rows_by_their_total`
  seen failing with the feature taken out. The visual's selection id adds the small multiple's
  value, its tooltip a line for it. Not yet opened in Power BI Desktop (whether Desktop hands the
  two grouping roles of the `select` as described is the first thing to check there). Left:
  stacking areas or lines; `visual.set_spec` still drops a second grouping field of the chart it
  converts instead of binding it to `facet`; with independent scales a colour by category follows
  each panel's own rows.
- **1.7.0.0 in Desktop (2.160.1151.0, 2026-12-02).** Small multiples, the right axis, a 100 %
  stack and stacked bars sorted by their total drew as `bicraft-cli render` draws them; Desktop
  hands the category and the facet field as the two grouping roles of one `select`, and a bar of
  one panel filters the page to its (category, panel) row and highlights the other visuals
  ([formats/spec-visual.md](formats/spec-visual.md) "1.7.0.0 in Desktop"). Left: high contrast
  and the landing page in Desktop, stacking areas or lines.
- **Effort.** S–M.

### G109. Chart pack, part B left (2026-11-23)

- **Done.** Four of BIcraft's custom visuals ([formats/chart-pack.md](formats/chart-pack.md)):
  BIcraft Org Chart, Venn, Marimekko and Calendar Heatmap, each with its data roles, format pane,
  tooltips, selection ids, context menu, keyboard focus, high contrast and landing page from the
  M12.2 runtime; `chart_pack::install` embeds a package once; the snapshot's `chart_pack` lets
  `report.render`, PDF export and the app draw the same primitives as the TypeScript (21 golden
  layouts; each packaged visual run under Node with a stand-in host and document).
- **Seen in Desktop (2.159.1231.0, 2026-11-24).** The four draw as `report.render` draws them,
  with tooltips, selection and cross-filtering both ways, the context menu, the landing page, the
  French format pane, and the org chart's collapse saved in `tree.toggled` and read back by
  BIcraft ([community-visuals.md](community-visuals.md) Runtime, "Seen in Desktop"). Fixed then:
  the Venn circle selected one row (now every row of its set, 1.0.1.0), the renderer titled the
  org chart and calendar "Total" and the Venn diagram not at all (now Desktop's titles).
- **Layout options (2026-11-24, 1.0.2.0).** Both drawers, held equal by 9 more golden cases:
  the org chart's compact tidy tree (subtrees placed by their contours, `tree.compact`, on by
  default; off: leaves in equal slots), the area-proportional two-set Venn diagram
  (`sets.proportional`), the Marimekko's widest-first columns and width axis (`columns.sort`,
  `columns.widthAxis`), the calendar's months-with-data range and Sunday-first weeks
  (`range.months`, `range.sundayFirst`), each in the format pane (EN, FR).
- **1.0.2.0 in Desktop (2.159.1231.0, 2026-11-24).** A PBIX `bicraft` wrote with every new
  option on (the org chart compact, a two-set Venn proportional, the Marimekko sorted with its
  width axis, the calendar on months with data and Sunday-first; with the four part A visuals of
  G110 set to cumulative, vertical, horizontal and slope) opened without a message; each of the
  eight drew the same shapes as `bicraft-cli render` (Desktop's text in French: janv., lun.), and
  the format pane showed each new option as a toggle, on (French: Arbre compact; Surfaces selon
  les nombres (deux ensembles); Les plus larges d'abord, Axe des largeurs; Seulement les mois
  avec des données, Semaines commençant le dimanche; Cumulé; Vertical; Horizontal; Graphique de
  pente). No mismatch found.
- **Orientation, series colours, collapse buttons (2026-11-24, org chart and Marimekko
  1.3.3.0).** Both drawers, 3 more golden cases and unit tests seen failing first: the org chart
  drawn left to right (`tree.leftToRight`, "Left to right" / "De gauche à droite" in the format
  pane, `displayNameKey` `Object_tree_leftToRight`): levels across, slots down, connectors from
  the parent's right edge, the button on the box's right edge; the Marimekko's first six series
  take `colors.series1`–`series6` ("Series 1" / "Série 1" …) over the look's palette colour,
  which they keep otherwise (the theme's or BIcraft's, as the other visuals since 1.1.0.0). The
  org chart's collapse buttons are hit regions in BIcraft's app and viewer (G29): the app saves
  the click as the TypeScript does (`visual.toggle_node`, undoable), a reader keeps it in the
  view state (`view.interact` `tree_toggle`).
- **Left (2026-11-25).** High contrast in Desktop. 1.3.3.0 was seen in Desktop 2.160.1151.0 on
  2026-11-25: left to right, the series colours and the collapse saved in `tree.toggled`, as
  `bicraft-cli render` draws them ([formats/chart-pack.md](formats/chart-pack.md) "Seen in
  Desktop"). The data roles, in English in a French Desktop
  before `stringResources` were packaged, were seen in French in Desktop 2.159.1231.0 on
  2026-11-24 (1.1.0.0; Id, Id du parent, Étiquette, Valeur; Élément, Ensemble; Catégorie, Série,
  Valeur; Date, Valeur). Layout limits: the org chart
  has no images or drag, and its compaction packs to the left (no even spread of
  small subtrees between large ones); the Venn diagram is area-proportional for two sets only and
  draws four sets at most as a Venn diagram (five or more: a combination matrix since 1.4.0.0,
  below); the Marimekko's series
  past the sixth have no colour option. The live viewer's HTML page draws them from the
  renderer's image since 2026-11-24 (G29).
- **Four sets, week ranges, fiscal years (2026-12-01, Venn 1.3.6.0, calendar 1.3.5.0).** Both
  drawers, 5 more golden cases and tests seen failing first ([formats/chart-pack.md](formats/chart-pack.md)
  "Venn diagram", "Calendar heatmap"): the Venn diagram draws four sets as four tilted ellipses
  (BIcraft's own approximate layout, every one of the fifteen regions present with its count
  inside it; `sets.color4`, Fourth set / Quatrième ensemble); the calendar draws only the weeks
  with data (`range.weeks`) and fiscal years from any first month (`range.fiscalStart`, headed
  `FY2026` / `Ex. 2026`, months in fiscal order). Seen in Desktop 2.160.1151.0 on 2026-12-01 as
  `bicraft-cli render` draws them ([formats/chart-pack.md](formats/chart-pack.md) "Venn 1.3.6.0 and
  calendar 1.3.5.0 in Desktop").
- **Five sets or more (2026-12-02, Venn 1.4.0.0).** Both drawers ([formats/chart-pack.md](formats/chart-pack.md)
  "Venn diagram"): five sets or more are drawn as a combination matrix (the eight largest sets as
  rows with a bar of their size, each combination of sets holding items as a column with its
  bar, its count and a dot per set; no area stands for a count, so nothing suggests proportions
  it does not have); `sets.many` (Five sets or more / Cinq ensembles ou plus) keeps the four
  largest as ellipses instead. Golden cases `venn_matrix`, `venn_matrix_many_fr`,
  `venn_matrix_bold`; `venn_of_five_sets_or_more_draws_a_combination_matrix` seen failing first;
  the cases of five sets that test the four-ellipse drawing now ask for it with the option. Not
  yet opened in Power BI Desktop. Left: sets past the eighth and combinations past the 40th
  (or past what the width holds, 12 px a column) are only counted in the note.
- **Images and the matrix in Desktop (2.160.1151.0, 2026-12-02; org chart 1.4.0.0, Venn
  1.4.0.0).** The org chart drew the `data:` PNG pictures of the image role (our own 16 × 16
  images) round in each box, BIcraft's renderer the documented letter placeholders in the same
  places; six sets drew as the combination matrix as `bicraft-cli render` draws it; the Format
  pane listed Nœuds, Arbre, Étiquettes de données, Style and Ensembles, Nombres, Légende, Style
  ([formats/chart-pack.md](formats/chart-pack.md) "The 2026-12-02 changes in Desktop"). Left:
  the org chart's drag, its pictures in BIcraft's renderer, high contrast in Desktop.
- **Images (2026-12-02, org chart 1.4.0.0).** Both drawers ([formats/chart-pack.md](formats/chart-pack.md)
  "Organization chart", "Images"): the optional `image` role (Image URL / URL de l'image); a node
  whose image cell is a non-empty text gets a round avatar at its box's left (a tint of its colour
  and its label's first letter), its texts centred right of it; in Power BI the visual draws the
  picture over the avatar, clipped round, when the cell is a `data:` URL of a PNG, JPEG, GIF or
  WebP picture (no web access, `privileges` stay empty); an `https` address or any other text
  keeps the placeholder. Golden cases `org_images`, `org_images_bold_ltr`;
  `org_nodes_with_images_get_an_avatar_beside_their_label` and the Node run's `images` and
  `avatars` seen failing first. Not yet opened in Power BI Desktop.
- **Left for the org chart.** BIcraft's renderer draws the placeholder for every image, pictures
  inside the URL included (its primitives have no picture; it never fetches from the network);
  `https` pictures would need the WebAccess privilege; drag (moving or panning the tree) is not
  designed yet.
- **Effort.** M.

### G106. Sparklines and Data format (2026-11-23)

- **Done.** The Format pane's General › Data format card and `visual.set_data_format` write a
  field's format for one visual as the projection's `format` (public PBIR schema
  `RoleProjection.format`; a PBIX legacy layout's `columnProperties.formatString`); the preview's
  data column takes it and the renderer draws the values with it (scientific and General through
  the VB `FORMAT` rules). `visual.add_sparkline`, `visual.edit_sparkline` (Insert › Sparklines,
  a value field's menu in the Build pane, the palette) write a `SparklineData` projection and an
  `objects.sparklines` entry selected by its queryRef; the preview gives each row of a table or
  matrix its points and bicraft_render draws them as a line or columns with markers
  ([formats/sparklines.md](formats/sparklines.md)).
- **Checked in Desktop 2.159.1231.0 (2026-11-23).** BIcraft's sparklines (PBIX and PBIP, line
  and column, date and text X axis, markers) draw in Desktop and its Edit sparkline dialog and
  Sparklines card read them; a sparkline added with Desktop's own dialog has BIcraft's
  `queryRef` and selector. Fixed to match what Desktop saves: no `PointsPerSparkline`,
  `ApplyCalculationGroupTo: "Point"` by default (the Add dialog's choice), `markers` as a double
  literal with Desktop's bits (1 every point, 2 highest, 4 lowest, 8 first, 16 last, 32
  negative, 128 isolated; none written marks isolated points, drawn so too). The Data format
  card now writes Desktop's strings (`G`, `0.00E+000`, `d`/`D`/`G`/`T`/`t` for named dates, the
  three-section `$` and `€` currencies; percentage thousands off by default); every BIcraft
  format draws in Desktop with the same values, a negative value under a negative section is
  drawn by the VB rules (`($5.00)`). Formats Desktop's card shows as Custom: `0.00%` (its
  percentage takes the UI locale's `0.00 %` form), other currencies, and `G` on a date (yet
  Desktop's own choice). Details in [formats/sparklines.md](formats/sparklines.md) "Seen in
  Desktop".
- **Total row (fixed 2026-11-24).** The preview gives a table's and a matrix's Total row the
  sparkline's points in the total's filter context, and each matrix subtotal level the points
  per member of the fields it keeps; bicraft_render draws them in the table's Total row and the
  matrix's totals (`the_total_row_and_subtotals_have_their_sparklines`,
  `the_total_row_draws_its_sparkline`). The same test found that bicraft_render drew no
  sparkline column in a matrix at all (it kept only numeric value columns); it now draws it in
  every row.
- **Matrix subtotals in Desktop (2026-11-24, Desktop 2.159.1231.0).** A matrix with Dept › Name
  rows, Tier columns and a line sparkline of Total by Day, expanded one level: Desktop draws a
  sparkline in every leaf row, in each Dept subtotal row, in the column subtotal (the Total
  column group) and in the grand total, as BIcraft does. Its rendered DOM showed that a line
  places each point by its X value on one X range for the whole visual (the earliest to the
  latest Day of every cell; 4 px from the left, 6 px from the right of the cell) and its own Y
  range per cell (4 px from the top and bottom; one point at mid-height), so a row whose days fall
  in May and June draws in the right part of its cell. BIcraft spread every row's points over
  the whole cell; fixed: bicraft_render now places a line's points on the column's X range over
  its rows, totals and subtotals when every X is a number or a date
  (`sparkline_points_share_the_visuals_x_range`).
- **Fixed 2026-11-28.** The X axis follows its column's model sort-by column (a month name in
  month-number order) in the rows, totals and subtotals (`the_x_axis_follows_its_sort_by_column`);
  each point has a tooltip in the app, the X axis's name and the point's X, the values' name and
  its value, from the data column's new `x_name` and `y_name`, and a click on it still selects
  the row (`a_sparkline_point_shows_its_x_and_value`).
- **Not done, with the reason.** A Y scale shared across rows: no property for it in the public
  schemas BIcraft reads (`SparklineData` in `semanticQuery` 1.0.0–1.4.0, the theme schema's
  `sparklines`), so none is written or read.
- **Seen in Desktop 2.160.1233.0 and fixed (2026-12-13**, branch
  `feat/desktop-charts-observations`, synthetic report `cargo xtask oracle-gen charts`). Past 53
  X values in the whole visual Desktop keeps 53, evenly spaced and the same in every row and the
  total; the preview now does so (`past_52_points_the_visuals_x_values_are_sampled_evenly`; it
  kept each row's first 52). A text X axis places each row's points on the visual's X values
  (a row with c, d, e sits where c, d, e stand among a to h), and column sparklines span the cell
  with columns 0.8 of a slot wide (1.6 px at least) at their X places; bicraft_render does so
  (`text_and_column_sparklines_share_the_visuals_x_values`; it spread each row over its cell).
  With a calculation item selected, `ApplyCalculationGroupTo: "Point"` draws the item per point,
  while `"Sparkline"` or no value puts the whole visual in error; the preview marks it
  `data.error {kind: sparkline_calculation_group}` and the renderer draws its error state in
  BIcraft's own words (`a_calculation_group_over_whole_sparklines_puts_the_visual_in_error`).
  [formats/sparklines.md](formats/sparklines.md) "Seen in Desktop (2.160.1233.0, 2026-12-13)".
- **Left.** Desktop's point tooltip not compared: hovering a point through the DevTools port
  showed only accessibility hints, no tooltip.
- **Statistics, Parse, the editors' tools, Options (2026-11-30).** `query.apply_step` gains
  `statistics {op, columns, add?, name?}` (sum, minimum, maximum, median, average, standard
  deviation, count of values, count of distinct values with the M reference's `List.*`
  functions): on the Transform tab it reads one column and the query's value becomes that
  statistic (`List.Sum(Step[Column])`), on Add column a new column of each row's statistic over
  the columns picked (`each List.Max({[A], [B]})`); `query.preview {scalar: true}` (passed by the
  editor) previews a value that is not a table as one cell `Value`. Parse › JSON is `column_op`
  `parse_json` (`Json.Document`), in place or as a new column; Parse › XML (2026-11-30, G108)
  is `parse_xml` (`Xml.Tables`, typed `table`). The DAX query view and the TMDL
  view share one set of editing tools (`crates/ui/src/dax_query_tools.rs`, view state as typing):
  Cut, Copy and Paste (the shell's clipboard reader, so the browser too), Comment (always adds),
  Uncomment (removes one per line), Ctrl+/, Find and replace with Ctrl+F and Ctrl+H, match case,
  whole word and the matches marked, and the command palette; the DAX query view keeps its
  Format. File › Options and settings gains Regional settings (the model culture, `model.set
  {culture}`, from the cultures BIcraft formats with) and Save automatically with the
  auto-recovery journal. Tests: `statistics_steps_give_a_value_or_a_column`,
  `parse_json_reads_each_text_as_a_value`, `statistics_and_parse_menus_add_their_steps`,
  `the_editing_tools_comment_find_replace_cut_copy_and_paste`,
  `uncomment_removes_only_and_the_clipboard_buttons_are_there`,
  `regional_settings_set_the_model_culture_and_saving_is_on_the_page`.
- **TMDL Format, Options pages, Data format lists (2026-12-01).** `tmdl.format {script}`
  (read-only; the TMDL view's Format button, the palette) lays a script out anew with BIcraft's
  TMDL writer, as `tmdl.script` writes objects, and refuses a result that does not read back to
  the same objects and definitions ([formats/tmdl-view.md](formats/tmdl-view.md) "Format").
  File › Options and settings gains Data load (Detect column types and headers, a window
  preference Get data sends as `source.navigate {detect_types}`; the file's auto date/time,
  `model.set_annotation __PBI_TimeIntelligenceEnabled`, which BIcraft writes but does not apply),
  Privacy (the Data source settings dialog; levels recorded, not applied), Semantic model
  (discourage implicit measures, `model.set`) and Global options; relationships on load,
  parallel loading and Desktop's global pages are listed as not applied, with the reason, never
  as controls. The snapshot's model gains `discourage_implicit_measures` and `auto_date_time`.
  The Data format card lists 30 currencies (symbol and name) and 24 date and time formats built
  from the DAX `FORMAT` letters (BIcraft's own lists; [formats/sparklines.md](formats/sparklines.md)).
  Tests: `format_lays_a_script_out_as_script_writes_it`,
  `format_lays_the_tab_out_and_a_bad_script_says_where`, `format_speaks_french`,
  `data_load_privacy_and_model_pages_run_their_commands`, `the_new_pages_speak_french`,
  `every_listed_currency_and_date_round_trips`.
- **Left (Desktop UI groups).** Parse › XML: the M evaluator has no `Xml.Tables` (the menu shows
  XML greyed with the reason); Desktop's own TMDL Format layout not compared with BIcraft's
  writer's (typing into Desktop's TMDL view did not register, 2026-12-13); parallel loading and
  the relationships on load are applied by a project's refresh only (below), and the Build pane
  does not enforce discourage
  implicit measures; the currency and date entries beyond Desktop's `$`, `€` and named dates
  were not opened in Desktop's card (it may show them as Custom); the Statistics step names and M
  (`Calculated Sum`, `Inserted Maximum`, `List.NonNullCount(List.Distinct(…))`) were not compared
  with what Desktop writes; a statistic in place leaves a value, which the editor previews as one
  cell, not as Desktop's value view.
- **Desktop 2.160 inventory (2026-12-02).** Desktop 2.160.1151.0 read again as a black box on a
  synthetic multi-table report ([parity-checklist.md](parity-checklist.md) "Desktop UI
  inventory"): 183 groups and 1615 controls (93 and 538 on 2.159), coverage 64% (74%), most of
  the fall from Get data's connector list, now counted item by item (73% without it). New in
  2.160: the Visualizations pane's Theme tab, the Style presets card, the Model view's Cards
  group, the DAX query view's update-the-model button, twelve named themes, the switch to a new
  Power Query experience, a value filter default for new files (BIcraft already writes
  `valueFilterBehavior: independent` in new models), the file's default locale for format
  strings with display units none (both written by `report.settings`); export as a template is
  no longer offered. Not reached: the Format cards of the map, filled map, Azure map, R, Python
  and narrative visuals, the Sync slicers pane with a slicer, the Model view's column
  properties, the calendar editor (a preview feature), the paginated report dialog, the inside
  of Publish, Share and sign-in. Placement is G127; the look-only differences are G128.
- **Auto date/time applied (2026-12-10).** `model.set {auto_date_time}` (File › Options › Data
  load's checkbox now runs it) writes `__PBI_TimeIntelligenceEnabled` and applies it
  (`crates/engine/src/auto_date.rs`): on, each date column of an import table that is not the many
  side of a relationship gets a hidden calculated `LocalDateTable_<guid>` (Date, Year, MonthNo,
  Month, QuarterNo, Quarter, Day, Date Hierarchy, over the column's full years), a `datePartOnly`
  relationship and a default variation, so `'Sales'[Order Date].[Year]` validates and evaluates
  after a refresh; while it stays on, any model edit or `table.import` that brings a new date
  column gives it its table; off removes them all, refused while DAX uses one unless `force`
  (Microsoft Learn's rules; [formats/dax-functions.md](formats/dax-functions.md#auto-datetime-applied-g106)).
  Opened in Desktop 2.160.1233.0: a PBIX and a PBIP BIcraft wrote this way load, and a card over
  a measure that reads the variation's Day, QuarterNo and Year shows the value BIcraft computes.
  The Options page's Privacy text said the levels were not applied: the firewall (G46) has applied
  them since 2026-11; the text now says so. Test:
  `auto_date_time_gives_each_date_column_its_hidden_date_table`. Left (Desktop's template table written since 2026-12-13, below): a column that
  leaves the rules keeps its table; a schema refresh that retypes a column adds no table until the next edit.
- **Relationships on load (2026-12-12).** A PBIP's `.pbi/editorSettings.json` (Microsoft's
  schema `item/semanticModel/editorSettings` 1.0.0, vendored under `crates/pbip/schemas/` for
  tests) is read at `file.open` (`bicraft_pbip::read_editor_settings`,
  `crates/engine/src/editor_settings.rs`), kept with its unknown properties, and written back on
  save only when an option changed (else the file keeps its bytes; a project without it gets
  none). `model.set {relationship_import, relationship_refresh, autodetect_relationships}` sets
  them, undone with the model; the snapshot's model carries the three (null when not set), and
  File › Options › Data load shows them as checkboxes. Autodetect after load is applied:
  `model.refresh` on a project runs `relationship.autodetect`'s rules for the tables it loads for
  the first time (not in the previous `bicraft-data.bin`) and adds the candidates in the refresh's
  undo step (`new_tables`, `autodetected.added`); off or absent, nothing changes
  ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)). Tests:
  `editor_settings_keep_unknown_properties_and_their_bytes`,
  `a_refresh_autodetects_the_relationships_of_new_tables_when_the_option_is_on`,
  `a_refresh_adds_no_relationship_when_the_option_is_off`, `the_names_bicraft_writes_are_the_schemas`.
  Left: import from sources and update on refresh, applied since (below); a PBIX refresh does not
  autodetect (its `Settings` part is read and written since 2026-12-13, below); a project read
  from Desktop's `cache.abf` without a BIcraft snapshot gives no new tables (the cache's tables are
  not listed); which tables Desktop counts as new was not observed.
- **Load options and the template date table (2026-12-13**, branch
  `feat/desktop-resets-load-options`, Power BI Desktop 2.160.1233.0, Store). Seen on synthetic
  PBIX and PBIP files saved after each change of File › Options › Current file › Data load: a
  PBIX keeps the relationship options in its `Settings` part (`QueriesSettings`
  `RelationshipImportEnabled` and `RelationshipRefreshEnabled`, absent = off;
  `ReportSettings.IsRelationshipAutodetectionEnabled`, absent = on), parallel loading "One" as
  `ReportSettings.IsParallelQueryLoadingEnabled: false` plus `maxParallelismPerRefresh: 1` on the
  model, "Custom" as the model property alone; a PBIP's `.pbi/editorSettings.json` holds only the
  options that are on (an absent property reads as off when the file exists; with no file,
  Desktop's defaults). So a file BIcraft started with only the changed option turned type
  detection and parallel loading off in Desktop. Now a PBIX's `Settings` part is read at
  `file.open`, changed by `model.set`'s relationship options and written by `file.save` and a
  save as PBIX (the other keys, the encoding and the compression kept), and turned into the
  project's form on a save as PBIP; a new project file starts with Desktop's defaults
  (`crates/engine/src/editor_settings.rs`). Auto date/time now writes Desktop's shape: one
  private `DateTableTemplate_<guid>` per model, removed with the local tables, and in every date
  table Desktop's format strings, `SummarizationSetBy` and `TemplateId` annotations and partition
  text (`crates/engine/src/auto_date.rs`). Tests:
  `a_new_project_file_holds_the_defaults_desktop_writes`,
  `a_pbix_keeps_its_relationship_options_in_its_settings_part`,
  `auto_date_time_writes_desktops_template_table_and_column_shape`
  ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106),
  [formats/dax-functions.md](formats/dax-functions.md#auto-datetime-applied-g106)). Not
  observed: the TMDL Format comparison (text typed into Desktop's TMDL view through the DevTools
  protocol, the clipboard and key events did not register, so no script could be formatted
  there) and the Data format card's currency and date lists (not reached in this session). Left: a
  project saved as a PBIX gets the writer's default `Settings` part (its options reach the part at
  the next `file.save`). `model.set {parallel_loading: 1}` also turns `parallelQueryLoading` off
  in the editor settings (a PBIX's `IsParallelQueryLoadingEnabled: false`), as Desktop writes "One".
- **Relationships from the sources and parallel loading applied (2026-12-13).** A project's
  `model.refresh` applies the other two relationship options (`crates/engine/src/relationship_source.rs`):
  with `relationship_import` on, the foreign keys SQL Server, PostgreSQL and MySQL catalogs hold
  among the import tables (read as `Tables.GetRelationships` reads them, the queries evaluated
  together by `bicraft_data::m::source_keys`, which passes over what it cannot read instead of
  failing) become many-to-one relationships when a new table is at one end; with
  `relationship_refresh` on, a later refresh deletes a relationship imported so whose column no
  longer starts a key and moves its one side when the key now references another column; the
  imported ones are recorded in the data snapshot's notes, so relationships the user made are never
  touched; composite keys, unloaded key columns and tables already related are passed over with why
  (`source_relationships`). Parallel loading: the import tables of a project's refresh load on a
  bounded pool (`crates/engine/src/refresh_parallel.rs`), at most the model's
  `maxParallelismPerRefresh` (`model.set {parallel_loading}`: 0 default, the cores up to 8; 1 one
  at a time; up to 64), results and errors in model order, a panic in a load becoming that table's
  error; one at a time while a Databricks or Snowflake connector logs statements. File › Options ›
  Data load shows Parallel loading of tables as Default, One table at a time or Custom with the most
  tables at once (EN, FR) and the two relationship notes say what a refresh does
  ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)). Tests:
  `first_load_imports_a_sources_foreign_key_only_with_the_option_on`,
  `a_refresh_updates_or_deletes_imported_relationships_only_with_the_option_on`,
  `a_parallel_refresh_gives_the_serial_model_and_its_errors_in_order`,
  `results_keep_the_jobs_order_and_a_panic_is_an_error`, and the Options page test
  `data_load_privacy_and_model_pages_run_their_commands`. Left: `source.load` (Get data's Load) imports no
  relationship (only a refresh does); Desktop's own rules (which tables count as first loaded,
  whether an update adds keys that appear later) were not observed (where it keeps parallel
  loading was, above);
  keys are read only from queries that name `Sql.Database`, `PostgreSQL.Database` or
  `MySQL.Database` (in the table's query or a shared one).
- **Seen in Desktop (2026-12-14**, branch `feat/desktop-settle-readings`, Power BI Desktop
  2.160.1233.0). Four synthetic projects of two `#table` queries that autodetect relates, opened,
  refreshed and saved: with autodetect on, without a data cache, Desktop's refresh added no
  relationship; nor when BIcraft had added a third related table to the TMDL of a project Desktop
  had loaded. Desktop writes `editorSettings.json` with `version` "1.0" instead of `$schema` and
  only its true options (a false one is dropped, so absent is false), and gives a project without
  the file five options on (autodetect, parallel loading, type detection, relationship import,
  name-conflict notice) ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)).
  Left: BIcraft's `model.refresh` still autodetects for tables first loaded into its own snapshot,
  so it disagrees with Desktop on a project without a snapshot; Desktop's autodetect presumably
  belongs to loading a new query (Get data, Close & Apply; not observed), so it would move to the
  commands that add a table, a change to `editor_settings.rs` left for its own lot. Import from sources and update on refresh
  were not reachable: they need a SQL Server, PostgreSQL or MySQL service with foreign keys, and
  none runs on the observation machine.
- **Autodetect moved to the loads (2026-12-14**, branch `feat/desktop-autodetect-fluent2`, Power
  BI Desktop 2.160.1233.0, Store). Seen on a new report loading synthetic CSV files one at a time
  (Get data › Text/CSV › Load), a blank query applied with Close & Apply, the option turned off
  and on, a refresh: Desktop autodetects at Get data's Load and Close & Apply, between the table
  loaded and the tables already there, never at a refresh nor between two tables already loaded;
  names compare ignoring case and the digits that end them (`Pos2` and `Pos`, `Sx3` and `Sx2`;
  not `AlphaX` and `Alpha`); types must be equal; date/time keys are never related, with or
  without auto date/time; columns that share no value are not, one shared value is enough; a
  one-to-one pair makes the loaded table its "from" end and is kept over a many-to-one candidate
  whose path would be ambiguous with it. Now `source.load` and `query.apply` (for the tables it
  adds) run `relationship.autodetect`'s rules on the tables they add when the option is on (or not
  set at all), in their undo step (`autodetected.added`, a failure a warning); `model.refresh`
  autodetects nothing, on a project or a PBIX; the command follows the same name, type, value and
  order rules (`no_shared_value`). The steps and what Desktop added are recorded in
  `crates/engine/tests/desktop/autodetect_on_load.json`, replayed by
  `loads_autodetect_the_relationships_desktop_added_and_a_refresh_adds_none`
  ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)). Left: two CSV
  tables Desktop loaded without promoting their header (columns `Column1`, `Column2`, text only)
  stayed unrelated though their `Column1` values were the same unique texts, which BIcraft would
  relate (left out of the recorded steps); Enter data (`table.enter_data`) and Desktop's handling
  of several loaded at once in one Load were not observed.
- **A PBIX refresh applies them too (2026-12-13).** `model.refresh` on a PBIX loads its import
  tables up to `maxParallelismPerRefresh` at once (`crates/engine/src/pbix_struct.rs`,
  `load_in_parallel`: each over its own copy of the model, results and errors taken in model order,
  a panic that table's error), so it writes the bytes a serial refresh writes; the tables loading
  at once reserve their rows in the refresh's one memory budget under a lock, so the total stays
  within `BICRAFT_MEMORY_LIMIT` and a table that would exceed it fails alone with its reason while
  the others load. The two relationship options from the sources apply as on a project
  (`refresh_pbix.rs`, `source_relationships`; the result's `new_tables`, `parallel_loads`,
  `source_relationships`): a PBIX lists no earlier loads, so the tables loaded for the first time
  are those the file held no rows for; the relationships added, moved or deleted are written into
  the file with the rows, only between tables the refresh writes again (a table written again
  stores its key column as a relationship's "one" side needs; a relationship added after the
  refresh, as a session edit, was refused at `file.save` for a value-encoded key, seen while
  writing the test), and recorded in the model annotation `BIcraft_SourceRelationships` instead
  of the data snapshot's notes. The options come from the PBIX's `Settings` part as
  opened or changed by `model.set` (`editor_settings::get`, the one place a refresh reads them).
  Changed and not saved, they count as unsaved edits for saving and closing, yet a refresh right
  after applies them without refusing (as Desktop applies them at the next refresh), and they stay
  unsaved until `file.save` writes them; a model edit beside them is still refused
  (`Session::options_only`, `model_props::unsaved_options_only`)
  ([formats/pbip.md](formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)). Tests:
  `a_pbix_refresh_imports_a_sources_foreign_key_only_with_the_option_on`,
  `a_parallel_pbix_load_writes_the_serial_bytes`,
  `a_pbix_table_over_the_shared_memory_budget_fails_alone`,
  `a_panic_while_a_pbix_table_loads_is_that_tables_error`,
  `a_pbix_refresh_reads_the_import_option_from_its_settings_part`,
  `a_pbix_refresh_runs_with_unsaved_options_but_not_with_unsaved_model_edits`. Left: Autodetect after load on a PBIX
  (it needs the loaded rows, so it would run after the file is written, and its relationships
  could then be refused at `file.save` when their "one" column is value-encoded; the refresh warns
  instead); a relationship whose tables are not both refreshed is passed over; Desktop's own count of first-loaded tables in a PBIX.
- **Effort.** S.
- **Options dialog (2026-12-14**, branch `feat/options-dialog`**).** File › Options and settings is
  now Desktop's page of two entries (Options, Data source settings), and Options a modal dialog
  arranged as Desktop 2.160.1233.0's (observed that day on a synthetic PBIX): the page list under
  GLOBAL and CURRENT FILE, one page at a time, OK and Cancel; changes are pending until OK, which
  runs one command per target (`model.set`, `report.settings`, `report.query_reduction`,
  `source.firewall`), Cancel and Escape drop them. Every page is drawn from one table, which a
  search box (BIcraft's own) reads too: case and accent insensitive, in the window's language and
  English, results grouped by page, the option chosen focused and marked. New on the pages: Export
  data and the default locale for format strings (`report.settings`); display units none moved to
  Regional settings as in Desktop ([desktop.md](desktop.md#file--options-and-settings-g63-g106)).
  **Left:** Desktop's information icons, tooltips and Learn more links; Data source settings keeps
  its own layout (no scope radios, search or Export PBIDS).

### G111. BIcraft visuals built in left (2026-11-23)

- **Done.** `crates/engine/src/builtin_visuals.rs` registers BIcraft's nine visuals (the Spec visual and
  the first pack's parts A and B); the Visualizations pane lists them after the built-in types whether the report embeds
  them or not; `visual.add` and `visual.set_type` take their name or guid and embed the package on
  first use (a missing or older build replaced, a newer one kept); `report.custom_visuals`
  reports them; `file.save` and `file.save_as` drop the package of one the edited report no longer
  uses, and a PBIP save now removes the folder of a dropped custom visual.
- **Fixed 2026-11-24.** `report.apply` takes their names and guids as `visual.add` does (the
  guid stored, their own roles checked, each package embedded on first use before the plan is
  applied, `installed`); a Spec visual added by `visual.add`, `visual.set_type` or `report.apply`
  without a spec starts with `visual.spec_template`'s `combo` for two values or more, else `bar`
  (`report_apply_takes_bicraft_visual_names`, `a_new_spec_visual_starts_with_a_template_spec`).
  The template follows the number of values only, not the category's data type.
- **Left.** Not checked in Desktop: a report holding a package kept at a newer
  version. Seen in Desktop 2.159.1231.0 (2026-11-24): a PBIX whose three unused BIcraft packages
  were dropped on save opens without a message and its Visualizations pane lists only the embedded
  ones; that PBIX still held the dropped packages' `Report/CustomVisuals/` files (Desktop's own
  save keeps such files too), and the PBIX writer now removes a `Report/CustomVisuals/` part the
  report no longer lists (`a_dropped_custom_visual_leaves_no_parts`).
- **Icons, 2026-11-24.** Each of the ten visuals has its own drawing in BIcraft's icon style
  (`crates/visuals/src/icons.rs`), painted by the pane in the theme's ink and carried by its
  package as a 20 × 20 PNG (docs/community-visuals.md "Icons"). Seen in Power BI Desktop
  2.159.1231.0 (2026-11-24), light and dark: the ten icons are distinct in the Visualizations
  pane. Left: Desktop draws the PNG at its own size as a 20 × 20 CSS-pixel background, so on a
  scaled screen it is upscaled and soft, and the slate ink reads fainter than the built-in
  types' icons; a larger PNG would be cropped.
- **Fixed 2026-11-25 (darker, bolder ink, the maintainers' choice).** The package PNG keeps 20 ×
  20 and draws its ink in `#4a5058` (7.5:1 on Desktop's light pane, 2.3:1 on its dark one, where
  Desktop's own icons keep a darker ink), strokes 1.3 times the UI's rule (about 1.5 px) and
  fuller tones (ink `1 - (1 - a)³`, accent `1 - (1 - a)²`); the gallery is unchanged
  (`package_icons_have_dark_bold_ink`). Every visual's package version was raised for the new
  icon bytes (histogram, bullet chart, box plot 1.3.1.0, dumbbell 1.3.3.0, org chart and
  Marimekko 1.3.4.0, Venn 1.3.3.0, calendar 1.3.2.0, Sankey 1.3.5.0, Scatter+ 1.0.2.0, Line /
  Area+ 1.0.3.0, Waterfall+ 1.0.2.0, Gauge / KPI+ 1.0.1.0, Spec 1.4.1.0). Seen in Power BI
  Desktop 2.160.1151.0 (2026-11-25, dark theme, 150 % screen) on a PBIX `bicraft` wrote with the
  14 visuals: the Visualizations pane shows the new icons at about the weight of its own icons'
  ink and fills. Left: the light theme not seen in Desktop on this build (checked on the
  rasterized PNGs over its light pane colour); the PNG stays soft once Desktop upscales it.
- **Effort.** S.

### G112. BIcraft visuals outside BIcraft left (2026-11-24)

- **Done.** `visual.export_bicraft_visual {name, out}` writes the package BIcraft embeds for one
  of its nine visuals, a list or `all` (`<guid>.<version>.pbiviz` files in a folder); `bicraft
  visual export` and Insert › Visuals › Export a BIcraft visual run it; every exported file is read
  back by `visual.import_custom` as the current package and its capabilities validate against the
  API schema; `cargo xtask dist` writes the nine with the release binary under `visuals/` with a
  README naming their TypeScript sources, and its smoke test checks the folder.
- **Imported in Desktop (2026-11-24, Power BI Desktop 2.159.1231.0).** On a PBIX `bicraft`
  wrote without any BIcraft visual, the Visualizations pane "…" › Import a visual from a file
  showed Desktop's warning about custom visuals (Import, Cancel, "do not show again"), then the
  Windows Open dialog filtered on `*.pbiviz`; `bicraftHistogram….1.0.2.0.pbiviz` and
  `bicraftVenn….1.0.2.0.pbiviz` from `bicraft-cli visual export --all` each gave "Import succeeded"
  and an icon in the pane. Added to the page, the histogram showed its landing page, then drew
  Score's bins (Score dropped on Values; ticking a numeric column put its Sum in Frequency, as
  Desktop does with a measure role), People in Frequency; the Venn took S2 Id and Skill (ticked)
  and drew DAX 6, both 3, SQL 3. Saved from Desktop, the PBIX holds both packages at 1.0.2.0
  (`report.custom_visuals`: registered, no issue) and `bicraft-cli render` draws them alike. The
  warning and the success message are an embedded browser control without accessibility
  content: they were answered with posted mouse messages, the Open dialog with window messages.
  The Build pane's wells show the role names in English (Values, Frequency, Item, Set) while
  the landing page is French, as for the embedded packages (G109, G110).
- **Left.** Uploaded as an organizational visual in the Power BI service (needs a tenant
  administrator); `cargo xtask dist`
  with the new step not yet run end to end (release build, WSL). Out of scope by the maintainers'
  decision of 2026-11-23: any Microsoft Marketplace (AppSource) or Microsoft Store submission or
  certification.
- **Effort.** S.

### G113. BIcraft Sankey left (2026-11-24)

- **Done.** BIcraft Sankey (`bicraftSankey`, 1.0.0.0; [formats/chart-pack.md](formats/chart-pack.md)
  "Sankey"), added to the first pack at the user's request: source, destination and weight;
  nodes in columns by longest path, heights by flow, barycentre ordering, Bézier ribbons, cycles
  left out with a note, a format pane, role and option names (`displayNameKey`, `stringResources`) and date nodes (their column's format string) in English and French, the runtime's interactions, the
  Rust twin in `report.render`, PDF and the app (7 golden cases, the TypeScript compared under
  Node), registered for the Visualizations pane, `visual.add`, `report.apply` and
  `visual.export_bicraft_visual`. Since 1.2.0.0 (2026-11-24, the look's second pass): a link that
  skips columns runs through a waypoint in each column between its ends, the waypoints sorted
  with the nodes by the barycentre sweeps, so it passes beside the nodes, never over them (under
  every preset); each node's links keep their own slots of its height, ordered by the other end;
  since 1.3.4.0 (2026-11-25) the first twelve nodes seen take a colour option each
  (`colors.node1`–`node12`, the Node colors card, swatches named after the nodes in Power BI,
  EN/FR with `displayNameKey`) and the links coloured by a node follow it (golden case
  `sankey_node_colors`, `sankey_node_colour_options_colour_nodes_and_their_links` seen failing
  first);
  in a dense column a label closer than its size to a larger node's label is left out; the last
  two columns' labels share their gap only where they face each other, so a narrow visual keeps
  them whole. A regression test checks every Sankey case for shared slots and ribbons over nodes
  in Rust and TypeScript.
- **Steps (2026-12-02, 1.4.0.0).** Multi-level paths: the `steps` role (up to four fields) puts
  nodes between a row's source and destination, each consecutive pair of its path a link of its
  weight; a link selects the rows whose path runs through it ([formats/chart-pack.md](formats/chart-pack.md)
  "Sankey", golden cases `sankey_steps`, `sankey_steps_fr`,
  `sankey_steps_trace_each_row_through_its_steps` seen failing first). Not yet opened in Power BI
  Desktop.
- **A colour per node (2026-12-02, 1.4.1.0).** Every node, past the twelfth too, takes its own
  colour ([formats/chart-pack.md](formats/chart-pack.md) "Sankey", "A colour per node"): the Node
  colors card lists a swatch per drawn node whose selector is the identity of the node's first row
  (Power BI gives one identity per row of the categories) and whose property names the node's
  place in it (`sourceFill`, `destinationFill`, `step1Fill`–`step4Fill`); both drawers take the
  colours as `nodeColors` by node text, before the colours by place; BIcraft's snapshot reads the
  saved entries (`Comparison` alone or under `And`), and `visual.series` writes them. Golden case
  `sankey_named_colors`; `sankey_node_colours_by_value_colour_any_node` and
  `sankey_node_colours_saved_with_a_selector_reach_the_snapshot` seen failing first; the Node run
  checks the swatches' selectors and a row's colour reaching its node.
- **Seen in Desktop (2.160.1151.0, 2026-12-02, 1.4.1.0 and 1.4.2.0).** Steps (`Via`, `Via2`) drew
  as `bicraft-cli render` draws them; a link selects its row, a node its rows; the Node colors
  card lists a swatch per node, named after it. 1.4.1.0 built a swatch's selector from every
  category column, so Desktop saved the row's identity once per column and applied no colour;
  1.4.2.0 gives the identity once (the Node run of the package checks the selector), and Desktop
  then applies a pick at once and saves one `scopeId` (an `And` of the row's comparisons, an
  empty step as the literal `null`). Desktop saves a theme swatch as `ThemeDataColor`, which
  BIcraft's snapshot did not read; it now resolves it against the report's theme, or the
  swatches Desktop shows for a report without one (`colours_desktop_saves_from_the_theme_reach_the_layout`,
  seen failing first), and `bicraft-cli render` draws the saved file as Desktop does
  ([formats/chart-pack.md](formats/chart-pack.md) "The 2026-12-02 changes in Desktop").
- **Left.** A node's colour is kept with its first row, so a filter removing
  that row drops it, and a date node's saved colour is not read by BIcraft's snapshot; no node or
  link drag, no colour rule or legend;
  nodes are capped at 100 and links at 1,000; a label left out in a dense column is only in the
  tooltip; a cycle's left-out link is only counted, not drawn back; high contrast is not yet seen
  in Desktop.
- **Seen in Desktop (2.160.1151.0, 2026-12-01, 1.3.8.0).** The node colours of 1.3.4.0: the first
  and fourth nodes in the colours set, their links following them, drawn as `bicraft-cli render`
  draws them ([formats/chart-pack.md](formats/chart-pack.md) "The 2026-11-25 changes in Desktop").
- **Seen in Desktop (2.159.1231.0, 2026-11-24, the waypoint routing).** Links skipping one and
  two columns under Modern, Bold and Minimal, and visuals 220, 180 and 160 px wide or high: drawn
  as `bicraft-cli render` draws them. Fixed: Desktop drew the labels at 11 px under Modern where the
  renderer drew 12 px (and so left out a label Desktop kept), because the packaged Sankey,
  Marimekko, org chart and Venn read an unset `fontSize` as a fixed default; they now take the
  look's text size, the format pane shows it (pack 1.3.2.0, `the_packaged_visuals_run_under_node`,
  seen failing first). Since then seen in Desktop (2026-12-01, above).
- **Seen in Desktop (2.159.1231.0, 2026-11-24, before the waypoint routing).** Energy flows with a
  link skipping a column, a cycle page and date nodes: drawn as `bicraft-cli render` drew them then
  (the skipping ribbon behind the middle node, the French cycle note, midnight dates as
  `05/01/2026 00:00:00` like Desktop's table); node and ribbon tooltips; click, background click
  and cross-filtering both ways; the data point menu; Enter and Escape on a focused ribbon; the
  format pane, roles (Source, Destination, Poids) and the Couleur selon drop-down in French,
  `links.colorBy` saved by Desktop and drawn alike by `bicraft-cli render`
  ([formats/chart-pack.md](formats/chart-pack.md) "Seen in Desktop"). Fixed: Ctrl+click on a node
  sharing rows with the selection toggled the shared rows off; the runtime now adds only the ids
  not yet selected (`multiIds`), seen right in Desktop.
- **Effort.** M (multi-level).
### G114. BIcraft's look left (2026-11-24)

- **Done.** One look layer for BIcraft's ten visuals (docs/formats/visual-look.md): theme
  colours or BIcraft's palette, Modern / Minimal / Bold presets and their switches, decorated
  marks in the renderer (PNG and PDF) and in Power BI (SVG), the Style card, the entry animation
  and the hover dimming; Minimal reproduces the earlier drawings (the earlier golden files pass
  under it), 15 golden cases cover the presets and the theme. Second pass (2026-11-24, chart
  visuals and pack 1.2.0.0, Spec 1.3.0.0): a vivid eight-hue BIcraft palette (validated for
  colour-blind separation in light and dark), used by Modern and Bold also on Power BI's stock
  themes; dark report backgrounds get dark-surface text, grid and axis tokens (4.5:1 or more,
  tested); a card behind the plot (Style option, on in Modern and Bold) and value chips (on in
  Bold); larger tick, name and value text; the calendar heatmap fills its frame with month
  separators, weekday names and a stepped legend; the Spec visual has the Style card in its
  format pane (its settings over the spec's `style`), and its combo lines markers. Minimal draws
  as before except two deliberate changes listed in `look_minimal_tests.rs` (Sankey routing,
  BIcraft's palette when asked for); 9 more golden cases.
- **Seen in Desktop (2.159.1231.0, 2026-11-24, first pass).** The ten under Modern, Bold and
  Minimal and a custom report theme draw as `bicraft-cli render` draws them in the theme's colours;
  the entry animation runs on a data update, hovering dims the other points; the Style card and
  its drop-downs are in French and Desktop's save of a preset is drawn alike by `bicraft-cli render`
  ([formats/visual-look.md](formats/visual-look.md) "Seen in Desktop"). Fixed: a custom theme
  without a base theme keeps Desktop's classic titles (grey, regular), which the renderer drew
  dark and bold (the resolved theme's `classic`).
- **Interactions (2026-11-24, same Desktop).** With a column chart, a table, a card and two
  slicers: the ten's selections highlight the column chart and filter the others, slicers,
  page and report filters and drillthrough filter the ten, Edit interactions rules are honoured,
  a bookmark restores a Spec selection ([community-visuals.md](community-visuals.md)
  "Interactions with built-in visuals").
- **Highlights (2026-11-24, chart visuals and pack 1.3.0.0, Spec 1.4.0.0).** The nine with a
  measure role declare `supportsHighlight` (Microsoft Learn, "Highlight data points in Power BI
  visuals": the categorical values carry `highlights` beside `values`); the Venn diagram, without
  a value column, does not. The Spec visual's bars, the bullet's value bar, the Marimekko's
  segments, the calendar's days and the Sankey's ribbons draw the highlighted part over the full
  mark at 40 %; the histogram's bins, the box plot's boxes, the dumbbell's rows, the org chart's
  nodes and Sankey nodes without a highlighted link are dimmed
  ([formats/bicraft-visuals.md](formats/bicraft-visuals.md) "Highlights"). The renderer draws the
  same from the snapshot's `data.highlights` (twin layouts, held equal by 16 new golden cases under
  Node), and BIcraft's interactions highlight them (`interact::can_highlight`) instead of
  filtering them when a field is in a measure role; slicers still filter.
- **Seen in Desktop (2.159.1231.0, 2026-11-24, highlights and second pass).** Edit interactions
  offers Filter, Highlight and None on the nine, Highlight by default (Filter and None on the
  Venn); a column chart bar or a table row highlights the nine as `bicraft-cli render` draws the same
  selection and filters the Venn. A visual of the nine with no field in its measure roles gets
  all its rows and no `highlights` and stays unchanged: fixed, BIcraft filtered it and now leaves
  it as it is (`a_bicraft_visual_without_a_measure_field_is_highlighted_unchanged`, seen failing
  first). The card, value chips, Bold labels and the Spec visual's Style card (French, Fond en
  carte off saved and drawn alike) draw as `bicraft-cli render` draws them; inside their frames the
  dark-surface tokens too ([formats/visual-look.md](formats/visual-look.md) "Seen in Desktop").
- **Left.** Under a dark custom theme (`#1F1F1F` background, no base theme) Desktop keeps the
  page canvas and the visual containers white with grey titles, where `bicraft-cli render` paints
  page and containers in the theme's background (the built-in renderer's page and container
  backgrounds, not BIcraft's visuals). The org chart dims a node's card, not its texts, and the
  dimming is hard to see in Desktop and the render alike. The Spec combo template's legend shows
  its own field names ("First measure", "Second measure"). Not yet seen in Desktop: high
  contrast, reduced motion. The Spec visual's value-range colours keep their earlier default. Night tokens follow
  the theme's background only, not a page background set on its own. Seen beside them in the
  same run, for the built-in renderer: a column chart on a dateTime column is drawn by Desktop on
  a continuous time axis, and now by `report.render` too (2026-11-24, [render.md](render.md)
  "Continuous date axes"; its tick texts, eight-label limit and label room measured in Desktop
  later that day and followed; left there: Desktop's first-and-last labels on a narrow daily
  chart and its line value axes not starting at zero), with numeric categories, the axis
  `start` / `end` and the live HTML viewer following the same rules (render.md "Continuous
  numeric axes, axis start and end"; not compared with Desktop: numeric ticks, how Desktop saves
  a date `start`, whether a ribbon chart can be continuous); a classic slicer on a dateTime
  column without a mode is now a Between range in the snapshot, as in Desktop.
- **Effort.** S (the dark page and container backgrounds; high contrast and reduced motion in a
  Desktop session).

### G117. BIcraft Waterfall+ left (2026-11-24)

- **Done.** BIcraft Waterfall+ (`bicraftWaterfallPlus`, 1.0.0.0;
  [formats/waterfall-gauge.md](formats/waterfall-gauge.md)): vertical or horizontal steps from a
  running total, subtotals after each group, a flag column or every N steps, a total, colours by
  sign, step or a rule, up to eight measures as the steps, a target marker with the variance in
  the header, value and percent labels, connectors, BIcraft's look and Style card, highlights,
  format pane in English and French, the runtime's interactions, the Rust twin in
  `report.render`, PDF and the app, registered for the Visualizations pane, `visual.add` and
  `visual.export_bicraft_visual`.
- **Seen in Desktop (2.160.1151.0, 2026-11-25)** as `bicraft-cli render` draws it, with tooltips,
  selection both ways, highlights, the French format pane and options saved by Desktop read back
  ([formats/waterfall-gauge.md](formats/waterfall-gauge.md) "Seen in Desktop").
- **Done (1.0.1.0, 2026-11-25).** The value axis groups its digits by the culture in both drawers
  (`1 000` in French, a no-break space, as the tooltips write them), and a fall's label in the
  horizontal layout goes left of its bar only inside the plot, else right of the bar, else it is
  left out (golden cases `wf_thousands_fr`, `wf_small_fall_horizontal`; the test
  `waterfall_axis_follows_the_culture_and_fall_labels_clear_the_names` seen failing on 1.0.0.0).
- **Seen in Desktop (2.160.1151.0, 2026-12-01, 1.0.4.0).** 1.0.1.0's French axis grouping and fall
  labels drawn as `bicraft-cli render` draws them ([formats/chart-pack.md](formats/chart-pack.md)
  "The 2026-11-25 changes in Desktop").
- **Done (1.0.6.0, 2026-12-02).** `waterfall.breakdown` breaks several measures down by category
  (a step per row of each measure, a subtotal named after each measure), and with several
  measures each step's selection identity carries its measure (`withMeasure`), with its row's
  categories when broken down (golden cases `wf_breakdown`, `wf_breakdown_horizontal_hl`; the
  tests `several_measures_break_down_by_category` and the Node run of the package's
  `waterfall_measures` and `waterfall_breakdown` seen failing on 1.0.5.0;
  [formats/waterfall-gauge.md](formats/waterfall-gauge.md)). Not yet opened in Desktop.
- **1.0.6.0 in Desktop (2.160.1151.0, 2026-12-02).** Three measures and a breakdown of two
  drew as `bicraft-cli render` draws them. A step of a measure alone (not broken down) is
  selected and dims the others inside the visual, and filters or highlights no other visual: a
  measure in a selection id is not a filter in Desktop. A broken-down step (category c, measure
  Cost) filters the page's table to c and highlights c in a column chart (both measures) and in
  the other waterfall; the clicked visual dims the other measure's c step. BIcraft's own viewer
  (`view.interact`) ignores the measure: it keeps both c steps and a measure-only step selects
  nothing. Labels of a measure without a format string were written `1,490` on the French
  canvas, in both drawers; since 1.0.7.0 they take the report's marks (`1 490`, golden case
  `wf_unformatted_fr`, seen failing on the TypeScript and the Rust first; the Gauge / KPI+ too,
  `gauge_unformatted_fr`), not yet reopened in Desktop
  ([formats/waterfall-gauge.md](formats/waterfall-gauge.md) "1.0.6.0 and 1.0.7.0 in Desktop").
- **Done (1.0.8.0, 2026-12-02).** The tooltips write a measure without a format string as the
  labels do, with the culture's marks (`Cumul 1 490` in French, was the runtime's `1490`), in both
  drawers: the TypeScript through the layout's `fmtNum`, the renderer through `fmt_num` (it wrote
  `1 401,5` against the canvas's `1 401,50`); Node case `waterfall_unformatted_fr` and test
  `french_tooltips_group_measures_without_a_format` seen failing first. The Gauge / KPI+ alike
  (1.0.9.0, G118). Not yet reopened in Desktop
  ([formats/waterfall-gauge.md](formats/waterfall-gauge.md) "One input, two drawers").
- **Left.** BIcraft's viewer ignoring the measure of a selection (above): Desktop dims the
  other measure's step of the clicked category and filters other visuals by the category only,
  while `view.interact` keeps both steps and a measure-only step selects nothing. Following
  Desktop needs a design decision on how BIcraft's selection model carries a measure (a
  measure-only selection that dims within the visual and filters nothing elsewhere); it is left
  as it is until then. The axis ticks are not
  written with the measure's format string (no currency, no display units); high contrast not
  checked in Desktop. Summed (not broken down), a non-additive measure (a ratio, a distinct
  count) still gives a wrong step, as the rows' sum is all a custom visual receives without a
  grand total; subtotals, the total and the target have no
  rows of their own and select nothing; no drill-down; a label that does not fit is left out, not
  moved; at most 200 bars and 1,000 rows; number formats are held equal between the runtime and
  the renderer only on the tested format strings.
- **Effort.** S (a Desktop session; the measure format on the axis).

### G118. BIcraft Gauge / KPI+ left (2026-11-24)

- **Done.** BIcraft Gauge / KPI+ (`bicraftGaugeKpi`, 1.0.0.0;
  [formats/waterfall-gauge.md](formats/waterfall-gauge.md)): a radial arc, a linear bullet or a
  KPI card; colour bands from up to three thresholds (roles or the format pane), a target, the
  minimum and maximum from roles, the format pane or a rounded automatic maximum; the variance
  against the target or the previous value, good and bad in colour, sign and words, reversible
  with `lowerIsBetter`; a sparkline from an optional trend field; the value in its field's
  format; BIcraft's look, highlights, format pane in English and French, the runtime's
  interactions and the Rust twin, registered like the others.
- **Seen in Desktop (2.160.1151.0, 2026-11-25)**: arc, bullet and KPI card as `bicraft-cli render`
  draws them, with tooltips, selection, highlights, the French format pane and the style and
  preset saved by Desktop read back ([formats/waterfall-gauge.md](formats/waterfall-gauge.md)
  "Seen in Desktop").
- **Threshold ticks, needle, trend axis (2026-12-01, 1.0.5.0).** Both drawers, 6 more golden
  cases and three tests seen failing on 1.0.4.0 ([formats/waterfall-gauge.md](formats/waterfall-gauge.md)
  "Gauge / KPI+"), each off by default in the Gauge card (EN, FR): the arc's ticks across the
  bands at each threshold with their values outside the ring (`gauge.ticks`); a needle at the
  value that starts past the value and variance texts when they are in its way (`gauge.needle`);
  the sparkline's highest and lowest values beside a vertical axis line (`gauge.trendAxis`), in
  each style. Seen in Desktop 2.160.1151.0 on 2026-12-01 as `bicraft-cli render` draws them
  ([formats/waterfall-gauge.md](formats/waterfall-gauge.md) "Seen in Desktop"); the auto title
  then named only three of the measures where Desktop names all, fixed in the engine.
- **Small multiples (2026-12-02, 1.0.7.0, branch `feat/g118-g33`).** A `multiples` role
  (Grouping; Small multiples, Multiples) draws a gauge per value in a grid, each named above its
  cell and reading only its own rows, within the visuals API (the categorical data view, no
  Power BI small multiples); both drawers, three golden cases, tests seen failing on 1.0.6.0
  ([formats/waterfall-gauge.md](formats/waterfall-gauge.md) "Gauge / KPI+"). Not yet seen in
  Desktop.
- **Small multiples in Desktop (2.160.1151.0, 2026-12-02).** Arcs by region with a trend and KPI
  cards by category drew as `bicraft-cli render` draws them; a multiple's value filters the page
  to its latest row and highlights that category elsewhere. The trend's tooltip wrote the date
  as an ISO text there; since 1.0.8.0 the runtime writes a date column's text in its format,
  seen in Desktop on the reopened file (`dimanche 11 janvier 2026`, `gauge_iso_dates` seen
  failing first; [formats/waterfall-gauge.md](formats/waterfall-gauge.md) "1.0.6.0 and 1.0.7.0
  in Desktop").
- **Done (1.0.9.0, 2026-12-02).** The tooltips write a value without a format string as the
  labels do (`1 490,25` in French, was the runtime's `1490,25`), in both drawers (Node case
  `gauge_unformatted_fr`, test `french_tooltips_group_measures_without_a_format`, seen failing
  first; G117). Not yet opened in Desktop.
- **Left.** High contrast not checked in Desktop. Each
  multiple has its own automatic maximum (no shared scale), 36 at most;
  the bullet draws no tick per threshold; the sparkline has no target line and shows only the
  latest 60 dots; four bands at most; the thresholds are absolute values, not percentages of the
  target; number formats as for G117.
- **Effort.** M (small multiples).

### G127. Ribbon placement (2026-12-02)

- **Status.** Mostly done 2026-12-02 on `feat/g127-ribbon`; P3 since the "Interoperability first"
  rule (a placement difference changes no file or result). A UI change only: no command, file or
  result changes; every command stays reachable, the palette counting as reachable.
- **Done.** The proposal of [parity-checklist.md](parity-checklist.md) "Desktop UI placement",
  which now says what landed. The 21 ribbon commands the UI already runs by an interaction
  (`m.complete`, `m.signature`, `m.hover`, `m.validate`, `query.edit_step`, `query.preview`,
  `dax.validate`, `dax.validate_query`, each interaction checked in the UI first) or that are
  agent primitives (`query.steps`, `query.apply_step`, `expression.add`, `expression.set`,
  `table.set_data`, `sources.list`, `env.list`, `report_measure.list`, `translation.list`,
  `theme.get`, `visual.fix_query_refs`, `report.rebind`, `report.remove_reference`) are in the
  palette only. The Data tab is gone: its 14 Power Query commands are placed in the editor's own
  window (a new registry place, `query_editor`: its Home, View and a new Tools tab, the queries
  list and its menus); Change sources joins Home › Queries; New, Edit and Delete partition are on
  a table's menu (Data pane, model diagram; `partition.set` there rather than in the palette);
  the stored data file and the environment profiles are Analyze › BIcraft deployment. A Design
  tab holds the themes and the page format; New page is also on Insert, Mark as date table on
  Modeling › Calendars, create hierarchy and new group on a column's menu. In the Data view the
  contextual Table tab appears with the table shown. Tests: the palette-only commands are in the
  palette and not on the ribbon, the Tools tab runs `query.native` and `query.diagnose`, a
  table's menu adds, edits and deletes a partition, and the coverage test reaches the
  `query_editor` place through the editor's commands.
- **Done (2026-12-11).** Edit parameters: the arrow next to Home › Transform data opens its menu
  (Transform data, Data source settings, Edit parameters); Edit parameters is a dialog of the
  model's Power Query parameters (`parameter.list`, palette) whose OK runs the new
  `parameter.set {values}` (typed as `env.apply` types a profile's, one undo step; the palette's
  entry opens the same dialog). The Data pane's menus gained Delete from model on a measure, a
  column and a table (`measure.remove`, `column.remove`, `table.remove`), New column (in the
  formula bar) and Mark as date table (the form with the date category) on a table, and a
  calculated table's menu no longer offers Incremental refresh, which filters a Power Query
  query. Tests: `param_edit_ui_tests.rs` (the menu, the dialog's labelled boxes, OK and the model
  following, a wrong number keeping OK greyed, French, the palette),
  `the_data_pane_menus_delete_add_columns_and_mark_date_tables`, `param_values` engine tests.
- **Done (2026-12-23).** The placement table of
  [design-ui-audit-2026-12.md](design-ui-audit-2026-12.md#2-where-the-buttons-are): Save, Undo,
  Redo and Settings in the title row, Home and Modeling in Desktop's order, View › Show panes, the
  commands a pane does in that pane (a new place, `pane`), no Report tab, a name under each group.
  Tests in `ribbon_tests.rs`.
- **Left.** Mark as date table opens its parameters form, for want of a dialog. The Data pane's measure and calculated table menus compared item by item with a
  Desktop 2.160 session (the inventory did not list what they lack); Unhide all and Add to
  filters are not on those menus (each object's Hide / Unhide, and the Filters pane, reach the
  same commands).
- **Effort.** S (a Desktop session).

### G128. Desktop 2.160 surfaces reached another way (2026-12-02)

- **Status.** Open; look and workflow only ("Interoperability first"): the files and results are
  the same.
- **Left.** The Visualizations pane's Theme tab (BIcraft: Design › Themes › Customize) and named
  style presets (BIcraft writes the object as any other); Manage relationships' filter by
  cardinality and direction, column sort and per-row menu; a Manage aggregations dialog (the
  columns' `alternate_of` is written by `column.set`); the Model view's three card display
  options; the TMDL tree's menu (now the palette's `tmdl.script`); duplicate and hide on a page
  tab's menu; quick queries on a table's menu in the DAX query view.
- **Effort.** M.

### G129. Hide and duplicate a page (2026-12-02)

- **Corrected (2026-12-02).** The page tab's menu already hides and shows a page
  (`page.set_type {hidden}`), duplicates it (`report.extract` then `report.apply`) and moves it
  (`page.move`), in `crates/ui/src/page_tabs.rs`; the inventory row read it as missing. Lowered to
  P3: what is left changes no file BIcraft cannot already write.
- **Status.** Open; found by the Desktop 2.160 inventory (a page tab's menu: set as landing page,
  duplicate, rename, delete, hide, move to).
- **Done (2026-12-11).** Set as landing page on the page tab's menu runs the new
  `page.set_landing {page | clear}`, which writes `pages.json` `landingPageName` (the public
  pagesMetadata 1.1.0 schema: the page every reader opens on, over `activePageName`, which Open on
  this page writes); the landing page's tab says so in its tooltip and accessible name and its
  menu offers Clear landing page; removing the page clears it; a legacy layout, which has no such
  setting, is refused ([formats/pbir.md](formats/pbir.md#opening-page-and-landing-page-pagesjson)).
  Tests: `the_landing_page_is_written_read_and_cleared` (engine, through a PBIP),
  `a_page_tab_sets_and_clears_the_landing_page` (UI).
- **Left.** A file Desktop 2.160 saves with a landing page not compared (`landingPageName` comes
  from the public schema); compare a duplicated page with one Desktop writes (names, the copy's
  display name).
- **Effort.** S (a Desktop session).

### G130. Refresh scope (2026-12-02)

- **Status.** Mostly fixed (2026-12-03); found by the Desktop 2.160 inventory (Home › Refresh's
  menu: schema and data, schema only, data only; the queries list's "include in report refresh").
  `model.refresh` is the data-only refresh (rows into the columns the model has, as it always
  was), `model.refresh {schema: true}` schema and data, `model.refresh_schema` schema only (each
  query's columns and types read through `Table.Schema(Table.FirstN(query, 0))`, no rows; ribbon
  Home › Refresh schema). Include in report refresh is `query.set_refresh` and `query.apply
  {includes}` (the queries list's menu), written as the table's `excludeFromModelRefresh`, the
  documented TMSL/TMDL property, round-tripped through a PBIX's metadata and a PBIP's TMDL;
  a refresh without `tables` skips such a table, naming it refreshes it
  ([formats/data-sources.md](formats/data-sources.md), *Refresh scope*).
- **Observed (2026-12-18).** Power BI Desktop 2.161.851.0 (Store) saved a project of BIcraft's
  with Include in report refresh cleared (from a query's Properties and from the queries list's
  menu) as the table's `excludeFromModelRefresh: true`, as BIcraft writes it, and kept the flag
  BIcraft had written (corpus `crates/engine/tests/desktop/pq_g67.json`,
  `saved.exclude_from_model_refresh`).
- **Left.** Whether a PBIX Desktop saves keeps a flag of the mashup's own besides the metadata's
  `ExcludeFromModelRefresh` (BIcraft neither writes nor reads one); Desktop's schema-only
  behaviour on an untyped column (BIcraft keeps the model's type) not compared.
- **Effort.** S (a Desktop session).

### G132. File view and app chrome (2026-12-02)

- **Status.** Open; look and workflow only ("Interoperability first"): files and results stay the
  same.
- **Done (2026-12-11).** File › Info's About has Copy diagnostics: the new `about.diagnostics`
  answers BIcraft's version and build, the engine's system and the kind of file open (never a
  path, a file name or a model's names), and the app adds its shell, UI language and theme before
  copying the lines to the clipboard. Pinned recent files and the keyword filter were already
  there (the File view's Home and Open › Recent: Pin, a search box). Tests:
  `diagnostics_name_no_file_and_no_model_object` (engine),
  `copy_diagnostics_puts_the_report_lines_on_the_clipboard` (UI).
- **Left.** The File view's recommended files (look and workflow); an External tools registry
  that starts a registered tool on the open file (Desktop passes its own engine's address, which
  BIcraft does not have, so a tool would get the file). Shared files, OneDrive and SharePoint stay
  out of scope (closed services).
- **Effort.** S.

### G133. macOS built on GitHub's runners only (2026-12-02)

- **Status.** Open. BIcraft builds for `aarch64-apple-darwin` and `x86_64-apple-darwin`: both
  targets pass `cargo check` and clippy from Windows (docs/ci.md "macOS"); the CI test job runs on
  `macos-latest` and `release.yml` packages `bicraft-<version>-macos-arm64.tar.gz` (on
  `macos-latest`) and `-macos-x64.tar.gz` (on `macos-15-intel`), each smoke-tested on its runner
  (`--version`, a validated project, the desktop app's offscreen render, the MCP handshake, the
  install script). Settings, sign-ins and the control channel's token file live in
  `~/Library/Application Support/BIcraft`, the recovery journals in its `recovery` folder, the
  aggregation cache in `~/Library/Caches/BIcraft`; the app's chords take Cmd (egui's `command`
  modifier).
- **Done.**
  - 2026-12-11: shortcut labels follow the platform egui reports (the browser's on the web). Every
    label (the ribbon's tooltips, the command palette, the shortcut list, the hints written in
    sentences) goes through `bicraft_ui::chord_label::label`: on macOS a chord reads with the
    system's symbols in its order, Control, Option, Shift, Command (`Ctrl+Shift+P` reads `⇧⌘P`,
    `Ctrl+click` `⌘click`), elsewhere as written. `Ctrl` in a label is egui's `command`; the
    shortcut list's Ctrl+Tab, read from the Control key itself, is written `Control+Tab` and reads
    `⌃Tab` on macOS, `Ctrl+Tab` elsewhere. The bundled fonts draw the four symbols. Tests:
    `the_same_chord_reads_in_each_platforms_names`,
    `chords_inside_sentences_are_swapped_and_the_rest_kept`, `on_macos_no_row_says_ctrl`.
  - 2026-12-16: two macOS-only tests start the real app in a real window (docs/ci.md "The desktop
    app in a real window"), after public issue #29 (0.8.0 aborted while the native Open dialog
    was up, which no check caught: none opened a window). `macos_dialog`
    (`apps/bicraft-desktop/tests/macos_dialog.rs`, `BICRAFT_MACOS_GUI_TEST=1`) presses Cmd+O
    through egui's input with the Retail template open and wakes the event loop every 5 ms for
    10 s while the dialog is up; the release smoke test (`BICRAFT_SMOKE_WINDOW=1`) drives
    `bicraft --control 0` from the extracted archive through `bicraft-cli ui` (open, wait,
    screenshot, Model and Report views) and checks the app is still running and ends from its
    stop. Elsewhere both print a note and pass (seen on Windows).
  - 2026-12-17: the first run on a Mac by hand, the v0.9.0 Intel archive on a MacBook Air (early
    2014, macOS 10.12.6). `bicraft-cli --version` and `--help` run. `bicraft` stops at launch:
    dyld cannot load `UniformTypeIdentifiers.framework`, which macOS adds in 11 and which `rfd`
    and the `objc2` AppKit bindings link. The README, the archive's README, ci.md and
    releasing.md now say the desktop app needs macOS 11 (Big Sur) or later and the command-line
    tool also runs on older releases.
  - 2026-12-17: the desktop app on a GPU wgpu cannot use. On the same model of MacBook Air
    (early 2014, Intel HD Graphics 5000, Metal "GPUFamily macOS 1") with macOS 11.7.11, the v0.9.0
    Intel archive's `bicraft --version` runs and `bicraft Retail.pbip --render out.png` (no GPU)
    draws the report, but the window never opens: `eframe::run_native` returns at start with
    `WGPU error: Parent device is lost` (exit 1), launched from the user's own Terminal session.
    The app now also links eframe's OpenGL renderer (`glow`); `--renderer wgpu|gl` or
    `BICRAFT_RENDERER` chooses it, wgpu by default. When wgpu fails before the first frame
    (eframe's `Wgpu` error before the app is created), the app runs itself again once with the
    same arguments and `--renderer gl`, says so on one line with wgpu's error, and ends with that
    run's code; if OpenGL fails too, both errors are printed and the code is 1. The app, its file,
    the recovery journal and the control channel are now made in eframe's app creator, once the
    window is there, so the failed start opens nothing and binds no port (docs/desktop.md
    "Building and distribution"). Tests: `the_renderer_comes_from_the_flag_then_the_variable`,
    `only_a_wgpu_error_before_the_app_runs_starts_again_with_opengl_once`. On Windows 11 a real
    run of `bicraft --control 0` with `WGPU_BACKEND=metal` (no backend there) printed wgpu's
    `Failed to create surface for any enabled backend` and the restart line; the second run wrote
    the token file with its own `pid`, answered `ui.inspect` and `ui.screenshot` through
    `bicraft-cli ui` (the start screen drawn by OpenGL), and once that run was stopped the first
    one ended too, with both errors printed. Without `WGPU_BACKEND` the same build opened with
    wgpu and no restart. An OpenGL failure after a wgpu one was not reproduced (no way to make
    OpenGL fail on this machine): the pure function covers that no third run starts.
- **Left.**
  - The OpenGL fallback has not run on the Mac yet: it waits for the next macOS build (the
    archive of the next release); both macOS targets pass `cargo check` and clippy from Windows.
  - `macos_dialog` does not reproduce issue #29's abort: on GitHub's `macos-15-intel` runner
    (2026-12-16, a temporary branch of the public repository with the 0.8.0 tree and the test)
    the 0.8.0 code passed it (the dialog up, 531 wake-ups in 10 s, no abort); the Apple silicon
    runner was not available in three tries. The abort likely needs input events delivered
    while the dialog is up, which only an AppKit event posted from the test could give
    (`unsafe` code: the maintainers' decision). Neither test has run on the fixed code on a Mac
    yet; the release smoke test's window check runs at the next release.
  - No macOS build has run yet: the private repository's Actions are off, so the first one is the
    next release tag or a manual run of the workflows on the public repository. Tests that fail
    only on macOS (case-insensitive APFS, fonts, timing) would show there first.
  - The desktop app needs macOS 11: starting on 10.12 to 10.15 would need
    `UniformTypeIdentifiers` linked weakly and the dialogs' older calls there (not done).
  - The desktop app has not run on a Mac by hand: its window, its menu bar (winit's
    default app menu), the file dialogs, drag and drop, HiDPI and the control channel are
    unverified.
  - Not signed with an Apple Developer ID nor notarized (no Apple developer account): Gatekeeper
    blocks the first run until the user allows it ([install.md](install.md)).
  - No `.app` bundle, icon, file associations or Homebrew formula: the desktop app starts from a
    terminal.
  - Nobody has looked at the macOS labels (`⇧⌘P`) on a Mac.
  - The high-contrast setting is not read on macOS (Windows and Linux only).
- **Effort.** M (most of it needs a Mac or an Apple developer account).

### G141. DirectQuery rows read back (2026-12-02)

- **Status.** Open; partly fixed on 2026-12-02, 2026-12-03, 2026-12-08, 2026-12-09, 2026-12-10, 2026-12-12 and 2026-12-13. A DirectQuery table visual whose
  measure is not sent to the source (`SUMX`) reads the fact's rows back: 22.2 s and 2.71 GB at
  10 M rows from PostgreSQL (8.0 M rows after the filter), against 1.58 s when the sum is sent as
  a `GROUP BY` (measured, [benchmarks.md](benchmarks.md#recent-features-2026-12-02)).
- **Done.**
  - 2026-12-02: PostgreSQL extended queries ask `Execute` for every row and count the cap on the
    client: a row count there kept PostgreSQL from planning any query in parallel. The grouped
    visual went from 3.04 s to 1.58 s at 10 M rows; the rows path did not change.
  - 2026-12-03: a visual answered from the rows reads only the columns it can reach (its fields,
    filters and sort, the DAX of the measures it reaches, calculated columns, calculation groups,
    role filters, relationship keys and sort-by columns), sent as the query's `SELECT` list; it
    runs on a state of its own, and again over every column if its evaluation reaches one not
    read ([model-objects.md](formats/model-objects.md) "DirectQuery evaluation"; test
    `postgresql_rows_read_only_the_columns_a_visual_needs`, seen red first). The rows stream from
    the source into the table (G139). Measured on 2026-12-03, 3 runs, indicative (other agents
    were building): `dq.pg.rows` 8.25 s and 0.80 GB, against 29.06 s and 2.78 GB before the
    change in the same conditions; the `SELECT` reads 3 of the fact's 6 columns.
  - 2026-12-03: a measure `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or `COUNTX` of the fact over one of
    its columns is read as `SUM`, `AVERAGE`, … of it, and over a product of up to 8 of its
    columns (qualified, or bare when no measure has the name) as the same aggregate of a hidden
    column the source computes: `Table.Group` gets `List.Sum(Table.TransformRows(_, each [a] *
    [b]))`, which folds for PostgreSQL and MySQL (`Source::folds_products`, `AggFn::Products`)
    into `SUM(CAST("a" AS bigint) * CAST("b" AS bigint))` (all factors `double precision` when
    one is a double; MySQL `SIGNED`, or `1e0 * …`; a decimal stays exact). Only where SQL
    computes what DAX does: whole numbers with doubles or with one Currency column (DAX's
    Currency × whole number is exact); a Currency by a double (rounded to 4 decimals per row in
    DAX), two Currency columns (a double in DAX), sums, differences (`BLANK + x = x` in DAX, NULL
    in SQL), constants and `RELATED` keep the rows ([model-objects.md](formats/model-objects.md)
    "DirectQuery evaluation", [data-sources.md](formats/data-sources.md) "Query folding"; tests
    `postgresql_iterators_of_products_are_sent_in_the_group_by`,
    `mysql_iterators_of_products_are_sent_in_the_group_by`, seen red with the connectors not
    folding products: same values as the rows on blanks, negatives, fractions and decimals).
    Measured in `psql` only (the bench role was not available), 10 M rows, indicative: the
    grouped statement with the product 1.43–1.55 s against 2.15–2.41 s for the server to send
    the 8.0 M rows BIcraft then decodes (8.25 s in all) ([benchmarks.md](benchmarks.md) "After
    G141, iterators sent").
  - 2026-12-08: the iterators' row expressions grew from products of the fact's columns to
    sums, differences, negations and constants (`BLANK + x = x` kept with `CASE WHEN … IS NULL
    … ELSE COALESCE(…, 0) + … END`, `BLANK * x` blank as SQL's NULL), `RELATED` columns of a
    dimension joined many-to-one on the same connection (the grouped query's `LEFT JOIN`; not a
    group key when only `RELATED` reads it), and `FILTER(fact, …)` of comparisons (a blank
    compared as 0: `COALESCE(x, 0) op n`), `IN` lists of whole numbers (strict, as DAX) and
    `&&`, sent as `CASE WHEN … THEN e END` inside the aggregate (`AggFn::Row`, `RowExpr`,
    `crates/engine/src/preview_dq_row.rs`). Only where SQL computes what DAX does: a Currency
    with a double, two Currency values multiplied, divisions, constants that are not whole in a
    condition, text conditions, `||` and `NOT` keep the rows; the rule per operator and type is
    in [model-objects.md](formats/model-objects.md) "Iterators sent to the source". Tests
    `postgresql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by`,
    `mysql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by` (a fake SQL
    evaluator with SQL's NULL and number rules: the values of the rows by group, in totals and by
    a column of the joined dimension, seen red with the connectors not folding row expressions)
    and `postgresql_related_columns_of_another_connection_read_the_rows`; a both-direction,
    many-to-many or inactive relationship keeps the rows (each step seen red with `relation`
    accepting it). Run through BIcraft with the bench role on 2026-12-08, 10 M rows, 3 runs,
    medians, indicative, before and after the change: `dq.pg.sumx` 20.52 s and 20.49 s,
    `dq.pg.rows` 12.44 s and 12.99 s (8.0 M rows read back); the bench's measures are not among
    the new shapes, so their statements did not change ([benchmarks.md](benchmarks.md) "After
    G141, row expressions sent").
  - 2026-12-08: the 20.2 s of `dq.pg.grouped` and 20.5 s of `dq.pg.sumx` measured that morning
    were taken beside other agents' builds (on a quiet machine the same build took 1.80 s and
    2.00 s, the grouped statement tripling on the server under a CPU load alone); the bench
    now waits for a quiet machine and marks a case run beside a build `BUSY MACHINE`. The
    connectors of a session share their idle PostgreSQL connections, so a visual's evaluations
    sign in once instead of about ten times (about 50 ms each on a local server): 3 runs,
    indicative, `dq.pg.grouped` 1.16 s, `dq.pg.sumx` 1.49 s, `dq.pg.rows` 6.13 s, unchanged
    (6.12 s before, the fact's rows read back) ([benchmarks.md](benchmarks.md) "DirectQuery on a busy machine"; tests
    `postgresql_visual_evaluations_sign_in_once`, `sources_sharing_a_pool_sign_in_once`, seen
    red without the reuse).
  - 2026-12-08: Snowflake, SQL Server and Databricks fold the same row expressions
    (`folds_products`), each only where its SQL gives DAX's values: Snowflake in its exact
    `NUMBER` (a double as `DOUBLE`), SQL Server with every whole column and constant cast to
    `bigint` (its `int` fails past 2^31; conditions too; `COUNT_BIG`), Databricks to
    `DECIMAL(38,0)` (Spark's integers wrap without ANSI mode); `money` and `decimal(19,4)` by a
    whole number stay exact ([model-objects.md](formats/model-objects.md) "What each source
    computes"; `RowExpr::sql_typed`, `RemoteQuery::row_columns`). Single-precision columns and
    Snowflake's `NUMBER(38, 0)` multiplied keep the rows. Tests
    `snowflake_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by`,
    `sql_server_…` and `databricks_…` (the fake SQL evaluator with SQL Server's failing and
    Spark's wrapping `int`; measures past 2^31 in a product, a sum and a condition), each seen
    red with the source's `folds_products` false, and SQL Server's and Databricks' again with
    the constants and conditions written uncast. Not run on a real server.
  - 2026-12-08: the MySQL and SQL Server connectors of a session share their idle connections
    as PostgreSQL's do, through one pool type for both (`bicraft_data::pool`), so a visual's
    evaluations sign in once instead of about ten times. A connection goes back only when its
    last answer was read to the end without an error outside a transaction (MySQL's
    `SERVER_STATUS_IN_TRANS`, SQL Server's transaction `ENVCHANGE`s), never one of a native
    query; it answers `COM_PING` (MySQL) or `SELECT 1` (SQL Server) before reuse; the key holds
    every credential, so another password, domain account or access token never gets it
    ([data-sources.md](formats/data-sources.md) "MySQL", [tds.md](formats/tds.md) "Connection").
    Tests `sources_sharing_a_pool_sign_in_once` in both connectors (shared, native, stopped in
    the middle of an answer, after a server error, other credentials or token, a connection the
    server closed) and `mysql_visual_evaluations_sign_in_once`,
    `sql_server_visual_evaluations_log_in_once`, each seen red with the reuse off and with each
    guard removed. Against the fake servers only: not measured (the bench has no MySQL
    DirectQuery case, and no SQL Server is available).
  - 2026-12-08: a visual answered from the rows codes each column as its rows stream from the
    source, on the thread that decodes them: each chunk's values go into the column's distinct
    values and codes (`crates/engine/src/preview_dq_codes.rs`; numbers by their bits, small whole
    numbers through a table) instead of a table of one value per row that was then converted,
    copied and hashed row by row; the type conversion runs once per distinct value and the
    table's column is built from the codes (`ColData::from_coded`, merging the values the model
    stores as one). Whole numbers of an `Int64` column up to 15 digits are packed as they are
    read, without the general conversion (`wire.rs`). Coding on a second thread was slower: on
    this processor, whose cores run at different speeds, the decoding thread slowed down more
    than the coding saved ([model-objects.md](formats/model-objects.md) "DirectQuery
    evaluation", *Rows read*). Tests `a_column_from_its_codes_is_the_column_from_its_rows`,
    `coded_chunks_are_the_appended_ones` and `whole_numbers_load_as_their_conversion_does`, each
    seen red with its code broken (a value merged with an unequal one, a −0 read as +0, a
    16-digit number packed). 10 M rows, 3 runs, medians, indicative, quiet machine, before and
    after the change: `dq.pg.rows` 5.59 s to 4.17 s (3.25–4.79 s), peak 0.87 GB to 0.24 GB;
    `dq.pg.grouped` and `dq.pg.sumx` unchanged ([benchmarks.md](benchmarks.md) "After G141, rows
    coded as they stream").
  - 2026-12-08: PostgreSQL's idle connections are kept by `bicraft_data::pool` too (its own copy
    is gone). The liveness check before reuse waits at most 5 s for each read and write
    (`CHECK_TIMEOUT`, on the socket), not the command timeout (10 minutes by default), so a
    server that stopped answering without closing the connection costs a visual 5 s instead of
    stalling it; the command timeout is set back after a check that succeeds, and a connection
    whose check fails or times out is closed for a new one ([data-sources.md](formats/data-sources.md)
    "PostgreSQL", *Connections*). Tests `a_silent_pooled_connection_is_replaced_within_the_check_bound`
    in the three connectors (a fake server that never answers the check: the source answers
    within 10 s; with the bound removed each waited the 30 s command timeout and failed) and
    `keys_liveness_and_the_cap` (the check runs under the bound and the timeout comes back, seen
    red without the restore). PostgreSQL also writes a folded condition with `bigint` columns and
    constants (`RowExpr::sql_typed`, as SQL Server), so an `integer` product past 2^31 in a
    `FILTER` condition is answered by the grouped query (test
    `postgresql_integer_columns_past_2_31_are_sent_in_the_group_by`: a fake PostgreSQL over
    `integer` columns that fail past 2^31, seen red with the condition uncast).
  - 2026-12-09: the iterators' row expressions also take `||`, `OR` and `NOT` in conditions, `IF`
    and `SWITCH` bodies, `DIVIDE(x, y[, a])` and `/` by a constant other than 0, on the five
    sources (`RowExpr::If`, `RowExpr::Div`, `RowCond::Or`, `RowCond::Not`). Each keeps DAX's
    rule as BIcraft's evaluator computes it: a blank condition is false and an `IF` without
    else blank (`CASE WHEN c THEN v [ELSE w] END`); `SWITCH(x, n, …)` matches a blank with no
    arm (`x IN (n)`); under `NOT` a list is written `x IS NOT NULL AND x IN (…)`, since SQL's
    `NOT (NULL IN (…))` is NULL where DAX's `NOT` of a blank's list is true; `DIVIDE` is blank
    (or its alternate) for a blank or 0 divisor (`NULLIF(y, 0)`); every quotient starts from
    the source's double 1.0, as PostgreSQL and SQL Server truncate whole-number quotients and
    MySQL and Snowflake make them decimals. Kept on the rows: a division by a column with `/`
    (DAX's infinity on 0 or blank; SQL fails or gives NULL), a Currency in a division (DAX
    rounds the quotient to 4 places), and `IF` / `SWITCH` branches that mix a Currency with
    another kind (each row keeps its branch's type in DAX, so `AVERAGEX` of Currency and whole
    values is a double where the source's column would be a Currency rounded to 4 places: found
    by the new tests). Text conditions keep the rows on every source: DAX's text `=` lowers
    with Unicode's full mapping (case-insensitive, accent-sensitive, trailing spaces kept, the
    Kelvin sign equal to `k`), which no source's SQL gives without the column's collation
    (MySQL's default ignores accents, SQL Server's `=` trailing spaces, PostgreSQL's `LOWER`
    follows the locale) ([model-objects.md](formats/model-objects.md) "Iterators sent to the
    source", *Text conditions*). Tests `<source>_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by`
    for PostgreSQL, MySQL, Snowflake, SQL Server and Databricks (14 measures: divisions by 0 and
    by a blank, alternates, a `RELATED` divisor, a quotient in a condition, a blank `SWITCH`
    subject; the fake SQL evaluator gained `OR`, `NOT`, `NULLIF` and `/` with PostgreSQL's
    whole-number division and a failure on 0), seen red with the M parser not taking the new
    shapes, with the `NOT` guard removed (`NotIn`, `Floor` differ on all five), with `NULLIF`
    removed (every statement fails), and without the 1.0 (whole-number quotients on MySQL and
    Snowflake); `postgresql_iterators_the_source_would_not_compute_as_dax_read_the_rows` and the
    binder's and `bicraft_data::connect` unit tests (Currency quotients, column and 0 divisors,
    Currency branches beside another kind), seen red with the type and divisor guards removed.
    Against the fake servers only; not measured (the bench's PostgreSQL server was not
    available). The bench's `dq.pg.rows` and the test
    `postgresql_rows_read_only_the_columns_a_visual_needs` read the rows through `SUMX(…,
    IF(Quantite >= 0, …))`, which is now sent; they use `IF(NOT ISBLANK(…), …)` instead, the
    same value under their filters, still read from the rows.
  - 2026-12-10: divisions by a column with `/` and Currency arithmetic are sent on the five
    sources. `a / b` is written as `DIVIDE`'s `NULLIF` quotient, and a guard counts in the same
    grouped query the rows where a value that is not blank is divided by a blank or 0 (an
    infinity in DAX, which no source gives the same on every platform): any such row in the
    visual's groups takes it to the rows (`row::Bound::guard`, `Grouped::guards`; the test holds
    under the `FILTER`, `IF`, `SWITCH` and `DIVIDE` conditions that lead to the division, so
    `IF(b <> 0, a / b)` counts none). A Currency divided by, or multiplied by, a whole number or a
    double is a Currency computed as the evaluator does: the double of its ten-thousandths
    (`CAST(CAST(a * 10000 AS bigint) AS double)`, exact) divided or multiplied, rounded half away
    from zero in exact steps (`SIGN`, `FLOOR`, `ABS`; no source's `ROUND` of a double does so
    everywhere), times `0.0001` (`RowExpr::Units`, `RowExpr::Round`); a number divided by a
    Currency, and Currency by Currency, are doubles of those ten-thousandths over 10 000. The
    guard also counts a Currency past ±900 719 925 474 (its double would not be exact) and a
    rounded product or quotient past 2^52 ten-thousandths ([model-objects.md](formats/model-objects.md)
    "Iterators sent to the source", *Currency arithmetic* and *Guards*). Kept on the rows: a
    Currency added to a double (the evaluator types it by the double's values: one holding a
    whole number adds exactly), `IF` / `SWITCH` / `DIVIDE` alternates mixing a Currency with
    another kind (the evaluator's type of an iterator depends on the branches its rows take), a
    Currency rounding within another one. Tests
    `<source>_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by` for the five
    sources (13 measures: divisions by a column under a `FILTER`, an `IF` and a `SWITCH` arm,
    blank by blank, Currency quotients and products with ties at half a ten-thousandth, negative
    ones too, a number by a Currency, Currency by Currency; the fake SQL evaluator gained `SIGN`,
    `FLOOR`, `ABS` and exact decimal literals), `postgresql_rows_the_source_would_not_compute_as_dax_take_the_visual_to_the_rows`
    (a division by a blank over the table, in a `FILTER` and in an `IF` branch, a Currency past
    the double's exact range, a product past 2^52), and the binder's and `bicraft_data::connect`
    unit tests. Against the fake servers only; not measured.
  - 2026-12-12: `RELATED` through two many-to-one relationships (fact → middle table →
    dimension, e.g. `SUMX(Sales, Sales[Qty] * RELATED(Category[Rate]))` over Sales → Product →
    Category) is sent on the five sources: the middle table is joined first and the dimension
    on its joined column (`Dim::via`, `two_hops`; a `LEFT JOIN … ON` the first join's column),
    so a missing middle or outer row reads a blank as in DAX. Only when each step is a
    relationship one hop accepts, no relationship (active or not) links the fact and the
    dimension, and one middle table only links them; otherwise the rows. And a row whose value
    is a value divided by a blank or 0 (DAX's +∞, -∞, NaN for 0 / 0) no longer takes the visual
    to the rows where that quotient is the row's value (the iterator's value, an `IF` /
    `SWITCH` branch or `DIVIDE` alternate, negated or not), its dividend a whole number or a
    double and its divisor a whole number whose 0 is +0: the grouped query counts those rows by
    the dividend's sign (`row::Resolved`) and the measure on the groups gives the evaluator's
    `SUMX`, `AVERAGEX`, `COUNTX`, `MINX`, `MAXX` from the counts and the other rows' aggregate
    (`agg::infinite`); no source computes an infinity (SQL Server and MySQL have none)
    ([model-objects.md](formats/model-objects.md) "Iterators sent to the source", *Infinities*).
    `DIVIDE`, with or without an alternate, already gave DAX's blank or alternate. Tests
    `<source>_related_columns_through_two_relationships_are_sent_in_the_group_by` and
    `<source>_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by` for the five sources
    (the fake SQL evaluator over a Category table, missing for two products; nine measures of
    infinities over the table, in a `FILTER`, an `IF`, a `SWITCH`, negated, counted, minimum and
    maximum; on PostgreSQL and SQL Server each also alone, since a blank group drops its row
    and an infinite one keeps it: the visual's JSON writes both as null), `hostile_hops` (each
    step both-direction, many-to-many, inactive, and an inactive direct relationship) and
    `iterators_of_infinities_are_computed_from_their_counts` (the evaluator's iterators over
    rows with infinities against `infinite`, as text); seen red with `two_hops` off, with the
    counts off, and with `infinite` returning the other rows' value. Against the fake servers
    only; not measured.
  - 2026-12-12: `RELATED` through any chain of up to 5 many-to-one relationships (fact → `m1` →
    … → `d`, e.g. Sales → Product → Category → Segment) is sent on the five sources, each table
    joined after the one before it on that table's joined column, so a missing row at any step
    reads a blank. A path search replaces `two_hops` (`chain`, `MAX_HOPS`): a breadth-first walk
    over the relationships one hop accepts, then the path is kept only when no relationship but
    its own, active or not and in either direction, links each step's two tables through the
    rest of the model (`linked_around`), so a second path of any length keeps the rows; the
    two-hop refusals are the same cases, plus a longer second path the two-hop rule did not
    look for. Tests `<source>_related_columns_through_three_relationships_are_sent_in_the_group_by`
    for the five sources (the fake SQL evaluator over a Segment table reached through Category;
    five measures: a product, a sum, a condition, a division, beside a Category column; values
    equal to the rows', the third join's left key the second join's column) and, on PostgreSQL
    and SQL Server, `hostile_hops3` (the third step both-direction, many-to-many, inactive, and
    an inactive Sales → Category relationship making a two-step path beside the chain of three);
    seen red with the chain search capped at two steps (the five three-hop tests fail, the two-hop
    ones pass) and with the uniqueness check off (the ambiguous cases of `hostile_hops3` and of
    the two-hop `hostile_hops` send the grouped query); the two-hop tests unchanged and green. Against the fake servers only; not measured.
  - 2026-12-12: `IF` / `SWITCH` branches and `DIVIDE` alternates mixing a Currency with a whole
    number or a double are sent on the five sources where they are the row's value, for `SUMX`,
    `AVERAGEX` and `COUNTX`. The evaluator (`iterate_agg`) sums or averages a group as a Currency
    (exact, an average rounded to 4 places) only when every value is a Currency, and as doubles
    otherwise; the row expression is now bound twice (`row::Binder::join`, `Bound::cur`): every
    row as a double (a Currency branch as its ten-thousandths over 10 000, guarded) and the
    Currency rows alone (other branches blank), and the measure on the groups picks the Currency
    aggregate where the two counts are equal, else the double one (`preview_dq_agg.rs`)
    ([model-objects.md](formats/model-objects.md) "Iterators sent to the source", *Mixed kinds*).
    Rounded Currency branches (a Currency by a double, a Currency quotient) are among them. Tests
    `<source>_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by` for the five
    sources (nine measures: `IF` of a Currency with a double, with a whole constant, with a
    rounded product; `DIVIDE` with a Currency alternate and with a Currency quotient beside a
    whole alternate; nested `IF`s; a `SWITCH` with a rounded quotient arm; under a `FILTER`;
    `COUNTX`; groups and categories of Currency values only, whose averages round), the binder's
    `branches_mixing_a_currency_are_bound_as_doubles_and_as_the_currency_rows`, and
    `postgresql_iterators_the_source_would_not_compute_as_dax_read_the_rows` (a mix within a
    part, negated, in `MINX`); seen red with mixing turned off in `join` (the five and the
    binder's), with the groups' measure always taking the double aggregate (the five: rounded
    averages differ), and with negated mixes and `MINX` of a mix let through (the kept test).
    Against the fake servers only; not measured.
  - 2026-12-12: text conditions in iterators (`FILTER(Sales, Sales[Region] = "east")`, `IF(t[c]
    <> "West", …)`, `==`, `<`, `<=`, `>`, `>=`, `IN {"a", "b"}`, a text column of the fact against
    text constants) are sent on PostgreSQL, Snowflake, Databricks and SQL Server, by the filters'
    rule (G10) made exact: the column's distinct values are read with a folded grouping (which
    folds only where the source compares the column exactly: PostgreSQL under `COLLATE "C"`, a
    Snowflake text without a collation, a Databricks `UTF8_BINARY` string, a SQL Server `BIN` /
    `BIN2` collation read from the column's collation flags; the collation comes with every
    answer's column descriptions, so no separate query), each value is taken as the model stores
    it and the evaluator's own comparison (`compares`) says whether the condition holds, and the
    grouped query gets `c IN (…)` of the source's values that it keeps, or `NOT (c IS NOT NULL AND
    c IN (…))` of those it drops when it keeps a blank (`Binder::texts_kept`, `RowCond::Texts`,
    `RowSql::text` and `text_column`; Snowflake's and Databricks' texts are bound parameters, the
    select list's first). A group of values the model stores as one that the condition does not
    treat alike, a value stored empty answering otherwise than a blank, an empty or long list keep
    the rows ([model-objects.md](formats/model-objects.md) "Iterators sent to the source", *Text
    conditions*). Tests `<source>_iterators_of_text_conditions_are_sent_in_the_group_by` for
    PostgreSQL, Snowflake, SQL Server and Databricks (six measures over a REGION column holding
    `East`, `east`, `East ` (trailing space), `West`, `west`, `é`, `É`, `e` and a blank: `=`
    matching the case variants and the trailing space but not `e` beside `é`, `<>` keeping the
    blank, a strict `IN`, `==` in an `||`, an order with the column on the right; values equal to
    the rows'), each also with a column the source does not compare exactly reading the rows
    (Snowflake `en-ci`, SQL Server `Latin1_General_CI_AS`, Databricks `UTF8_LCASE`), and
    `mysql_text_conditions_read_the_rows`; seen red with `texts_kept` off (the four sent tests
    fail: the visuals read the rows) and with the collation gate open for text (`groupable`; the
    four kept cases fail: the grouped query is sent). The fakes gained text values, `'…'` and
    `N'…'` literals, `COLLATE` and a Snowflake column collation. Against the fake servers only;
    not measured.
  - 2026-12-13: text conditions on MySQL and on case- or accent-insensitive collations are sent.
    MySQL's result descriptions give the connection's collation, so the connector reads each text
    column's character set and collation from `information_schema.COLUMNS` (one query per table
    and connector call, cached with its columns; a failure leaves the text uncompared,
    `types::collated`): utf8mb4 `utf8mb4_0900_bin` / `utf8mb4_nopad_bin` compare exactly,
    `utf8mb4_bin` up to trailing spaces. A column of a non-binary collation now carries the
    binary collation its source documents as exact (`RemoteColumn::binary_collation`): SQL Server
    `Latin1_General_100_BIN2` for `nchar` / `nvarchar` and Windows-1252 `char` / `varchar`
    (`…_BIN2_UTF8` for UTF-8; other code pages keep the rows, `TypeInfo::binary_twin`), MySQL
    `utf8mb4_bin` (utf8mb4 only), Snowflake `COLLATE(c, 'utf8')`, Databricks
    `COLLATE UTF8_BINARY`; under DirectQuery's stored texts it folds as a group key and in a row
    expression's text list, the connector writing the collation on the key in the select list and
    the `GROUP BY` and on the list's column (`sql_text::key`, `key_item`, `Dialect::collate`), so
    the distinct values come apart by case and the evaluator's comparison decides as for a binary
    column; filters, joins and sorts never fold on it ([model-objects.md](formats/model-objects.md)
    "Iterators sent to the source", *Text conditions*; [mysql.md](formats/mysql.md),
    [tds.md](formats/tds.md), [data-sources.md](formats/data-sources.md) "DirectQuery's stored
    texts"). A visual grouped by such a column is grouped at the source the same way (as a `BIN2`
    column already was), the model merging the variants it stores as one. Tests: the
    `<source>_iterators_of_text_conditions_are_sent_in_the_group_by` cases of SQL Server
    `Latin1_General_CI_AS`, Snowflake `en-ci` and Databricks `UTF8_LCASE`, now sent with the rows'
    values; `mysql_text_conditions_on_binary_collations_are_sent_in_the_group_by`,
    `mysql_text_conditions_on_case_insensitive_collations_are_sent_under_a_binary_collation`,
    `mysql_text_conditions_read_the_rows` (the collation query failing, a latin1 column);
    `text_keys_of_a_case_insensitive_collation_are_grouped_under_its_binary_twin` (was
    `…_read_the_rows`); `collated_text_groups_only_for_stored_text_and_never_filters` (data),
    `non_binary_collations_group_under_their_binary_twin` (sqlserver),
    `utf8mb4_collations_say_how_text_compares` (mysql) and the Snowflake and Databricks column
    tests. The fakes gained a REGION collation that groups and compares case and accent variants as
    one (and an explicit `COLLATE`, padded on MySQL and SQL Server) and MySQL's
    `information_schema.COLUMNS`. Against the fake servers only; not measured.
  - 2026-12-13: a visual's or slicer's text filter on such a column is sent in `WHERE` under the
    same binary collation (`Pred::Collated`, written by `sql_text::predicate` on the column of an
    `=`, `<>` or `IN`; `atom` in `m/remote.rs` builds it for stored texts only). The filter's
    list is the one the filters already built (`text_condition`): every source value the
    distinct-values read returns whose class the model's comparison keeps, so the model's
    `East` sends `East`, `east` and `EAST` and the source keeps exactly the rows the model
    keeps; a list past 1 000 values, or a failed distinct read, sends no condition and the filter
    is applied locally. Joins and sorts keep refusing such a column (joins are on whole numbers,
    text sorts never fold). Databricks' `UTF8_BINARY_RTRIM` (trailing spaces ignored,
    Databricks "Collation", *RTRIM*) was taken as exact by the type text's `utf8_binary`; it is
    now padded text like SQL Server's `BIN2` (folded only for stored texts, whose trailing
    spaces the model drops), and only `UTF8_BINARY` itself, qualified or not, is exact
    ([model-objects.md](formats/model-objects.md) "DirectQuery evaluation", *Filters sent*;
    [data-sources.md](formats/data-sources.md) "DirectQuery's stored texts"). Tests
    `<source>_visual_text_filters_on_a_case_insensitive_column_are_sent_under_a_binary_collation`
    for SQL Server, MySQL, Snowflake and Databricks (a list `{"EAST"}` by group and `= "é"` as
    totals: the values the model's comparison gives, `WHERE <collated REGION> IN (…)` with 2 or
    3 source variants), seen red with `atom` not building the collated filter (the four visuals
    read the rows); SQL Server's also with more than 1 000 variants and with the distinct read
    failing, seen red with the list cut to 1 000 and with a failed read falling back to the
    model's own spelling (the `east` row lost); `databricks_text_conditions_and_filters_on_a_trimming_binary_collation_are_sent`;
    `collated_text_groups_and_filters_only_for_stored_text` (data, was `…_never_filters`, red
    with `atom` unchanged); the Databricks `column_types` test, red with the old
    `contains("utf8_binary")`. Against the fake servers only; not measured.
  - 2026-12-13: text conditions on `RELATED` text columns (`FILTER(Sales,
    RELATED(Product[Region]) = "east")`, `<>`, orders, `IN`, the column on either side), of a
    dimension one join away or through a chain (the joins and refusals of the numeric `RELATED`:
    same connection, each step a relationship the join follows, the only path), are sent on the
    five sources as the fact's own are: the distinct values come from the dimension's source
    (under its explicit binary collation when it has one), the evaluator's comparison picks them,
    and the list stands on the dimension's joined column (`Binder::text_column` returns the
    column's table, `texts_kept` lists on `related`'s column, the `texts` callback reads the
    dimension's values). A fact row without a dimension row reads a NULL there, which the list
    takes as DAX's blank. Two text columns compared with each other keep the rows: DAX compares
    the stored values lowered (`"East" = "east"`), no source compares two columns that way, and a
    binary comparison is exact only on data without case variants, under one collation on both
    sides ([model-objects.md](formats/model-objects.md) "Iterators sent to the source", *Text
    conditions*). Tests `<source>_related_text_conditions_are_sent_in_the_group_by` for the five
    sources (Product[REGION] holding `east`, `East ` and `É`, Category[REGION] through Product
    holding `é` beside an unused `e`; six measures: `= "EAST"`, `= "é"`, `<>` keeping the blank of
    a missing product, a strict `IN`, the chain with the constant on the left, beside a Sales
    condition; values equal to the rows', lists on the joined columns, each also on a
    case-insensitive collation; on PostgreSQL and SQL Server a relationship the join does not
    follow and an ambiguous path read the rows; three two-column measures read the rows), seen red
    with `RELATED` refused in `text_column` (the five fail: the visuals read the rows), with two
    columns let through (the five fail: grouped statements read REGION) and with the chain's
    uniqueness check off (PostgreSQL and SQL Server fail: the ambiguous path sends the grouped
    query). The fakes' Product and Category gained a REGION column, compared under the same
    collation as Sales'. Against the fake servers only; not measured.
  - 2026-12-13: two text columns compared with each other (`FILTER(Sales, Sales[REGION] =
    RELATED(Product[REGION]))`, two `RELATED` ones, `=`, `==`, `<>`, `<`, `<=`, `>`, `>=`, under
    `NOT`) are sent on the five sources as a comparison of two whole numbers, each column's rank:
    both columns' distinct values are read as for one column (only where the source compares
    them exactly, under the explicit binary collation when they need one), taken as the model
    stores them and put in classes by the evaluator's own equality, so `East`, `east` and `East `
    are one; a class's rank is its number (`=`, `==`, `<>`; the classes one column lacks share a
    rank) or the count of classes below it by the evaluator's `<` (orders; runs held by one column
    only share one); each column's rank is a `CASE` of lists of its own values, the blank's rank
    for a NULL (`if [a] <> null then … else r`, the largest class the inner else, when that is
    shorter), and the ranks are kept only when they give the evaluator's answer for every pair of
    the two columns' values, the blank on each side included (`Binder::texts_compared`, `ranked`,
    `ordered_ranks`). No source ever compares the two columns with each other, so no collation
    conflict arises. A text column may now be tested for null in a row condition
    (`RowCond::NotNull` of a text column, `IS NOT NULL`). Ranks past the 32 parts of a row
    expression keep the rows ([model-objects.md](formats/model-objects.md) "Iterators sent to the
    source", *Text conditions*). Tests `<source>_two_text_columns_compared_are_sent_in_the_group_by`
    for the five sources (eight measures: Sales[REGION] against Product[REGION], `East` equal to
    `east` and `é` to `É`, a blank equal to a blank; Category[REGION] against Product[REGION] with
    every operator and the column on either side, a missing category's blank below every text; a
    `NOT`; values equal to the rows', each also on a case-insensitive column under its binary
    collation; Sales[REGION] compared with itself, past the cap, reads the rows; MySQL latin1
    columns read the rows) and the row SQL unit test (a text column's `IS NOT NULL`); seen red
    with the two-column comparison refused in `cond_in` (the five: the visuals read the rows),
    with `NotNull` of a text column invalid (the unit test, and the five: the rank form does not
    fold) and with the cap raised to 64 (the five: the past-cap visual is sent). Against the fake
    servers only; not measured.
  - 2026-12-13: text conditions and visual or slicer text filters that keep or drop more values
    than a list holds are still sent when they can be written in few parts. A condition sends
    whichever side is shorter as a list (the values where it holds, or those where it does not
    behind `c IS NOT NULL` / `OR c IS NULL` as the blank's answer needs), and when no list fits
    the row expression, either side as its runs in the source's order: ranges `(c >= 'first'
    AND c <= 'last')` under the column's binary collation, single values `=` or one `IN`, behind
    `c IS NOT NULL` (`RowCond::TextCmp`, valid only behind that test; `text_set` in
    `preview_dq_row.rs`). A filter sends its list (at most 1 000), else the values it drops
    (`c <> 'v' AND …`, at most 100, which now also sends filters that keep blanks), else at most
    64 runs (`Pred::Or`, order comparisons of text in `atom`). The runs are found in code-point
    order and sent only when each is exactly a run in every order the source may use
    (`preview_dq_runs.rs`: code points, UTF-16 code units, Windows-1252 bytes, plain and padded
    with spaces, code points trimmed): SQL Server's `BIN2` orders Unicode data by code point
    (Microsoft Learn "Collation and Unicode support") but a collation without supplementary
    character support may order characters past U+FFFF as their surrogate code units, and pads
    with spaces; BIcraft does not need to know which. `Source::folds_text_order` says which
    sources order texts so (PostgreSQL, Vertica, MySQL, SQL Server, Snowflake, Databricks; not
    Amazon Redshift) ([model-objects.md](formats/model-objects.md) "Iterators sent to the
    source", *Text conditions*; *Filters sent*). Tests
    `<source>_text_conditions_past_a_list_are_sent_as_the_values_dropped_or_as_ranges` and
    `<source>_visual_text_filters_past_a_list_are_sent_as_ranges_or_the_values_dropped` for
    PostgreSQL, MySQL and SQL Server (the fakes' Sales[REGION] also holding 1 296 generated
    four-letter texts in their case variants, an empty text and two spaces; values equal to the
    rows'), `runs_cut_by_another_order_are_refused`, the row SQL unit test (a range only behind
    `IS NOT NULL`); the SQL Server filter test with more than 1 000 variants now also checks
    that no range is sent (its trailing control characters order differently when trimmed).
    The fakes gained an interner for texts and order comparisons of texts under their collation.
    Against the fake servers only; not measured.
- **Left.**
  - Iterators the fold does not take still read the rows: text conditions on a MySQL column
    whose `information_schema.COLUMNS` query fails and on a MySQL native query's columns (no
    collation is read for them; since 2026-12-21 a MySQL column outside utf8mb4 is compared
    converted to utf8mb4, and a SQL Server `char` / `varchar` in a code page without a binary
    collation of its own BIcraft uses as Unicode, G10); two text
    columns compared with each other whose ranks pass the 32 parts of a row expression (about 15
    distinct values in all: a binary comparison of the two columns, exact where no two of their
    values are equal for DAX but apart at the source and both sides stand under one collation,
    would take larger columns), text conditions whose lists of both sides and runs all pass
    the 32 parts of a row expression (values whose case variants scatter them in the source's
    order) and filters past 64 runs, runs some order of the source would cut (control
    characters, trailing spaces, characters from U+E000 on, Windows-1252's 0x80–0x9F
    characters where they change the order), ranges on Amazon Redshift, `IF` / `SWITCH` branches and `DIVIDE` alternates mixing a Currency with another
    kind within a part of the row's value (`IF(…) + 1`: each row's operation would depend on its
    type), negated (the evaluator's -0 of a Currency is +0) or under `MINX` / `MAXX` (the result
    keeps the winning row's type), a Currency with a double in a sum (the evaluator types it by
    the double's value: whole or not per row), a Currency rounding within another (its SQL would
    write its operand 16 times), `RELATED` through more than 5 relationships. A visual with a row divided by a blank or 0 still sends
    the grouped query and then reads the rows where the quotient is a part of the row's value
    (`a / b + 1`: its infinity would need the whole expression's IEEE rules), its dividend a
    Currency (DAX fails), its divisor a double or negated (a -0 divides into the opposite
    infinity, and no source's SQL shows a zero's sign), or a `MINX` / `MAXX` meets 0 / 0 (the
    evaluator's order of NaN is its own).
  - The bench has no MySQL or SQL Server DirectQuery case, so their connection reuse
    (2026-12-08) is not measured.
  - `dq.pg.rows` (4.17 s, within its 5 s budget since 2026-12-08) still reads the 8.0 M fact
    rows: about 2.5–2.9 s of it is decoding what the server sends, and its runs vary by 1.5 s.
  - Snowflake's `NUMBER(38, 0)` (its `INTEGER`) is an exact decimal among BIcraft's source
    types, so two of them multiplied, or one with a `FLOAT`, keep the rows (a whole-number source
    type wider than 64 bits would be needed).
  - The bench has no case for a `RELATED` or `FILTER` iterator (a change in `xtask/src/bench/`).
- **Effort.** M.

### G159. Export data of the general evaluator's measures, remaining shapes (2026-12-08)

- **Status.** Open, partly fixed 2026-12-09; split from G142 when it closed on 2026-12-08
  ([history/gaps-done.md](history/gaps-done.md#g142-export-data-at-scale-2026-12-02-closed-2026-12-08)).
  An export past the general evaluator's 20,000 combinations is written for most visuals; these
  shapes are still refused or slow, each for the reason given.
- **Done (2026-12-09).**
  - A sort by a value beside time intelligence finishes within its budget at 10 M rows. The
    time went to the grouped scans: each customer's `TOTALYTD` read its dates from a scan grouped
    by customer, too large to keep for 1,000,000 customers (1,826 dates each, past the 64 MB
    cap), so every customer scanned the fact on its own, and the aggregation's scan per
    year-to-date range held 1,000,000 groups (24 MB), so the 2 GB cache was emptied every 85
    ranges. Sorted by a value, the groups evaluated are known before they are: the export hands
    their codes to the storage engine (`Engine::wanted`, `storage::Wanted`), whose grouped scans
    and grouped distinct values by such a column number those codes' groups and put every other
    code's rows in one group (`Wanted::lut`, keyed by the codes' fingerprint, `EntryKey::wanted`),
    so 30,000 customers' scans hold 30,000 groups and stay cached and their dates fit one scan; a
    code not asked for (a filter argument naming another customer) reads the scan by code. The
    groups asked for hold the same rows, so their values are the same for every aggregation
    (double sums are merged in row order either way).
  - An ascending sort by a value with more groups that have a value than rows wanted no longer
    evaluates every candidate to find the blank ones: the row-by-row evaluator keeps every group
    with a value (up to 2,000,000, `valued`), the walk skips them, so only the groups whose value
    is blank are evaluated, and `total_rows` is counted.
  - An order that interleaves tables' columns (a table's column, another table's, then the first
    table's again) is written when no grouping column's values tie: the table met again gets a
    run of its columns so far, walked within the combination its earlier run picked (its rows
    whose earlier columns have that rank, `Level::prefix`).

  The rows are the full general evaluation's (tests
  `an_export_sorted_by_a_value_beside_time_intelligence_writes_the_rows_the_visual_shows`, three
  visuals over a 70,000-row fact of 3,001 and 1,001 customers, either direction, a measure reading
  one customer on every row, two grouping columns, a filter; seen red with two customers' codes
  put in one group, as was `an_export_sorted_by_a_value_past_the_grouping_caps_writes_its_first_rows`,
  whose measure reads a customer not asked for;
  `an_ascending_export_past_the_grouping_caps_finds_its_blank_values_among_every_group`, 60,000
  groups, 1,200 of them blank, seen red first: stopped at its 120 s budget with 6,897 rows and
  `total_rows` null; `an_export_whose_order_interleaves_tables_writes_the_rows_the_visual_shows`,
  three visuals over a fact and a dimension with a blank row, a saved sort, a filter, a slicer,
  seen red first: "more than 1 combinations of grouping values to evaluate", and with the run's
  rows not narrowed: 1,100 rows instead of 220). Measured on 2026-12-09 (3 runs, indicative, quiet
  machine): `export.data.measure_time_sorted` 1 M rows 7.61 s (1.93 GB) to 5.07 s (697 MB), 10 M
  rows stopped at 122.0 s with 5,279 rows (2.70 GB) to 10.28 s with its 30,000 rows (1.66 GB, the
  model's columns); `export.data.measure_time_crossed`, whose path did not change, 8.08 s and
  8.29 s at 1 M rows, 16.36 s and 17.01 s at 10 M
  ([benchmarks.md](benchmarks.md#after-g159-2026-12-09)).
- **Left.**
  - An order that interleaves tables' columns when a grouping column's values tie (a sort-by
    column with repeated keys): the tied combinations' order would depend on both runs of the
    table; refused.
  - A sort by a value the row-by-row evaluator cannot compute (time intelligence, a `CALCULATE`
    filter on a grouping column…), or a second sort key that is a value: the first rows by a
    value need every group's value and there is no exact bound short of evaluating every group,
    so it stays refused rather than unbounded. A value sort whose grouping columns tie in their
    order (a sort-by column with repeated keys) is refused too.
  - An ascending sort by a value with more than 2,000,000 groups that have a value still
    evaluates candidates in order to find the blank ones, against the time budget (120 s).
  - A measure blank in most groups (`SAMEPERIODLASTYEAR` alone over a first year of data), and a
    crossing of several tables whose combinations are mostly blank, evaluate every candidate they
    drop against the time budget: no cheaper exact test was found, since only evaluating a group
    says its value is blank (time intelligence reads other dates than the group's rows, and a
    combination no fact row holds can have a value, as a year to date does).
  - Values the row-by-row evaluator computes over several tables, in an order of a value, still
    group every combination (up to 2,000,000); a value-sorted export over 8,000,000 groups is
    refused.
- **Effort.** M.

### G146. Renderer limits from the report templates (2026-12-03)

- **Status.** Open, mostly fixed 2026-12-03. Found while designing BIcraft's built-in report
  templates: formatting the report sets that the renderer did not draw, and two editing
  defects. Each behaviour follows the report theme schema (`reportThemeSchema-2.159.json`, the
  object and property names below) and the PBIR visual objects; where Desktop's exact drawing was
  not observed, the choice is BIcraft's and says so.
- **Done (2026-12-03).**
  - Tables and matrices: the header (`columnHeaders`), row header (`rowHeaders`), values
    (`values`: `fontColor`, `backColor`, and the `fontColorPrimary` / `backColorPrimary` /
    `…Secondary` banding of alternate rows) and total (`total`) colours, bold and alignment; the
    totals switch (`total.totals`, tables); `values.fontSize` or `grid.textSize`; a column's
    `columnFormatting` alignment on its header, values and total; `defaultColumnWidth` when
    `autoSizeColumnWidth` is off (BIcraft's assumption: only then); text measures left aligned;
    a matrix draws all its value fields (up to 24) and keeps its column widths; neighbouring cell
    fills leave no seam.
  - Legend series, matrix column groups and scatter legends follow the model's sort-by column
    (`data.columns[].sort_keys`).
  - Value-axis gridlines take `gridlineColor`, `gridlineThickness` and `gridlineStyle`; a
    series' own label colour is kept inside bars, otherwise the inside colour is the one with the
    higher contrast; titles fall back to the theme's `title` text class.
  - Data labels with display units none keep the whole format string (scaling commas, signed
    sections, literal suffixes, also with auto units under 1,000) at the label precision; a
    quoted currency symbol gets no added space; the Dumbbell's labels use the measure's format
    string (Rust and TypeScript, the golden comparison run under Node).
  - Scatter: dots take their legend value's colour, the markers' transparency, `bubbleSize` (read
    as a percent change of the radius: BIcraft's assumption), category labels
    (`categoryLabels`), and the axes leave room for the largest dot. Funnel: `funnelLabelStyle`
    ("Percent of …", "Data, percent of …": value and percent, one decimal by default) and
    `percentBarLabel.show`.
  - Line charts: series labels (`seriesLabels`: show, `seriesPosition` left or right, `textSize`,
    `seriesColor` with `seriesMatchColor`) name each line beside its last (or first) point, pushed
    apart vertically, with room kept beside the plot (at most a third of the visual). Drawn only
    when `show` is set true (BIcraft's assumption for the default).
  - Category axes break all their labels alike: when one label goes over two lines, a shorter
    one with a space is broken too.
  - Cards: the classic card keeps the value size, colour and font family its `labels` set and the
    `categoryLabels` show, colour and size; the new card's tile drops its outline when
    `outline.show` is off, takes `outline` colour, weight and transparency, `fillCustom`'s colour
    or no fill, and the value's and label's `fontFamily`.
  - Classic slicers: `items` (`fontColor`, `background`, `textSize`) and `header` (`fontColor`,
    `background`) on the list, tiles and dropdown, theme `visualStyles` included.
  - Page and bookmark navigators: `text.horizontalAlignment`.
  - Filled maps: countries take their conditional fill (`dataPoint.fill` rules or gradient, as
    evaluated into `data.cell_styles`).
  - Text boxes: a bound number is written again in the culture the page is drawn in
    (`format_culture`), with its format string (scaling commas after decimals included).
  - `visual.mobile_auto`: a text box keeps its text's height (its desktop height, taller when it
    wraps on the phone; 24 to 240), two text boxes side by side on the desktop page share a row,
    and the phone page stops at its 3,600 height, the rows past it left off and listed in
    `left_out` (BIcraft's rule, not Desktop's).
  - The canvas: during a move or resize no selection ring or header stays at the old place;
    during a resize the visual is drawn again at the outline's size (a view-state render of the
    snapshot with the new rectangles, at most one in flight, from the cached query results), with
    no command, undo step or revision until the release sends one `visual.move`. Both shells.
  - The ribbon: when it is wider than the window, a thin bar under it shows the visible part and
    an arrow button at each edge with more beyond scrolls it (keyboard-reachable, labelled, EN and
    FR).
  - Constant lines (`y1AxisReferenceLine`, `xAxisReferenceLine`) whose `value` is a measure
    (`visual.analytics {value_measure}`, read back by `visual.props`) are drawn at the measure's
    value in the visual's filters, like a typed value; a blank measure draws no line.
  - A chart with one value field writes its conditional `dataPoint` colours with a selector
    without `metadata`, as Desktop does (docs/formats/pbir.md "Conditional formats of a chart's
    data points"); with several value fields the selector keeps the field.
  - Axis bounds bound to a measure (`categoryAxis` / `valueAxis` `start`, `end`, `secStart`,
    `secEnd` as a Measure expr; `visual.axis {min_measure, max_measure}`) are evaluated in the
    visual's filters into the drawn range.
  - BIcraft Bullet 1.4.0.0: bands in one translucent colour (`bands.color`, default the value's;
    `bands.opacity` for the lowest band, each next one lighter) instead of opaque grey shades;
    `bar.thickness`, `target.width` and `target.length`; a hidden value axis takes no room, so a
    32 px frame draws; ratios to a target of 1 read as percents; `colors.value` set by a measure
    row by row (`visual.set_bicraft_visual {options: {colors: {value: {measure}}}}`, the format
    pane's fx), evaluated into `data.row_colors`. Rust and TypeScript the same (the golden
    comparison under Node); format pane in English and French.
  - Histogram, box plot and dumbbell 1.4.0.0: every colour drawn from data has its option
    (density curve, median, mean, outliers, gridlines), defaults the earlier drawing; the
    dumbbell's start and end dots take a measure's colours row by row.
  - Histogram, box plot and dumbbell 1.5.0.0: a value axis card (`axis`: `start`, `end`,
    `gridlines`, and `title` on the histogram and box plot); a bound that would hide a value is
    moved out to it (docs/formats/bicraft-visuals.md "Value axis card", which also lists what was
    left out and why).
  - Bullet and dumbbell 1.6.0.0: a `tooltips` well (up to five measures) whose values the
    row's tooltip lists; a converted visual's Tooltips well goes there.
  - BIcraft's own Format pane has a card for every format option of the histogram, bullet, box
    plot and dumbbell (their own cards, Value axis, Style), in English and French, from the
    snapshot's `bicraft_visual.cards` as the chart pack's, with "Bind to a measure" under the
    colours a measure may set row by row; before, only the palette's Format visual reached them.
  - Audit of the outline, shadow, title and padding of the four chart visuals against the Style
    card and the visual's container (bicraft-visuals.md "Container and Style card"): no conflict;
    the container's drop shadow is not drawn by the renderer for any visual type.
  - R48 (a regression of the one-series selector above): a rule without a series formats the
    visual's only value field, so on a number or date axis the measure's bars keep their
    conditional colours instead of the axis column taking them.
  - R47: a constant line or axis bound to a measure on a visual with a measure filter is
    evaluated over the categories the filter keeps (the visual's grouping columns, a number, text
    or date axis), not on the grand total, where the filter could drop the one row and leave the
    line blank. A hierarchy on the axis counts at its shown level (its levels read as their
    columns, the levels drilled out left out). The SaaS Cohorts template's NRR chart (a date
    column, a measure filter "In last 12 months") now draws its target line.
  - R49: the x tick labels of BIcraft's chart visuals (1.5.0.0) stay 1 px inside the visual, a
    percent sign counted at its drawn width, so the bullet's last "150%" is no longer clipped.
  - R50: on column and bar charts, an outside data label of a negative bar that reaches the
    plot's edge goes inside the bar's end (left out when the bar is too short for it) instead of
    covering the category name (BIcraft's rule; Desktop's placement there was not observed).
  - R52: data-label backgrounds (`labels.enableBackground` or `background`, `backgroundColor`,
    `backgroundTransparency`, the theme schema's names) are drawn on the funnel's value labels
    and the pie's and donut's outside labels too, as on column, bar and line charts already;
    the funnel's labels inside a bar then take the ink that reads on the background. The
    Waterfall+ (1.0.13.0, 2026-12-04) takes them in its Labels card (`enableBackground`,
    `backgroundColor`, `backgroundTransparency`), drawn alike by the TypeScript and the renderer
    (golden cases `wf_label_chips`, `wf_label_chips_horizontal`; test
    `waterfall_labels_sit_on_their_background`).
  - R53: a constant or statistical line whose `position` is `back` (the analytics line's
    position) is drawn under the bars, columns, areas and lines of column, bar, line and combo
    charts, over the gridlines; `front` (the default) stays over the data. Data labels stay
    above both (R51: the reported line over the labels did not reproduce on column, bar, line,
    area and combo charts, where labels are drawn last; a test keeps that order). Scatter charts
    draw a `back` line under the dots and a `front` one over them (2026-12-04).
  - Tests seen red then green in `crates/render/src/tables_tests.rs`, `tests.rs`,
    `maps_tests.rs`, `fmt.rs`, `bvis_tests.rs`, `crates/engine/src/theme_format_tests.rs`,
    `preview_tests.rs`, `visual_extras_tests.rs` and `crates/ui/src/tests/canvas_ui_tests.rs`.
  - New card reference labels (2026-12-04): each `referenceLabel` entry's measure (`value`) is
    evaluated with its detail (`referenceLabelDetail.detailValue`) and drawn under the tile's
    value: the title (`referenceLabelTitle.titleText`, else the measure's name) and the detail
    in grey, the value bold, each part hidden by its own `show`; the snapshot lists them in
    `format.card.reference_labels`.
  - Spec visual (`bicraftSpec`, 2026-12-04): a `text` mark bound to a measure returning text
    shows that text (at its `y` when it is a number, else in the plot's middle); the spec data
    keeps each value cell's text beside its number, in Rust and in the TypeScript runtime.
  - A funnel value label placed after a bar too thin for it keeps the author's label colour when
    a label background is set (the chip is its backdrop); without one it still takes the muted
    ink that reads on the page (2026-12-04).
  - A combo's secondary axis tick strokes go with the value axis gridlines, as Desktop
    2.160.1151.0 draws them: kept when the axis labels take the page colour, gone with
    `gridlineShow` false ([formats/pbir.md](formats/pbir.md), "Line and clustered column
    combo"; 2026-12-04).
  - `table.add` with a calculated partition evaluates it at once and declares its columns as a
    save does (each column's lineage as its source); `force`, or a table that cannot be
    evaluated yet, keeps the table without columns until a refresh or a save (2026-12-04).
  - `visual.rename_field` finds a binding by the text the visual's field list gives it, so a
    sparkline (`sparkline of … by …`) is renamed as any other field (2026-12-04).
  - The small clustered column (92 × 40, both axes hidden) reproduced: BIcraft kept the outer
    padding of an axis, so it scrolled after two of five categories (the light band was its
    scroll bar). Desktop 2.160.1151.0 lays the categories edge to edge without axes (first
    bar at the plot's start, last bar's end at its end) and scrolls only below 20 px a
    category: four of five there; BIcraft now does the same, within 0.3 px of Desktop on five
    sizes ([render.md](render.md), "Categories"; 2026-12-04).
  - A column chart with both axes hidden draws its scroll bar's thumb in the darker tone
    Desktop 2.160.1151.0 drew (about #707070, a `Ctx` token) and no gridlines; with only the value
    axis hidden, the first 35° category name keeps no 8 px margin at the plot's start, so the
    first column of a 200 px chart of five regions sits 23 px from the edge as in Desktop (BIcraft
    32 px before; the rule is read from that one measurement, [render.md](render.md),
    "Categories" and "Category labels"; 2026-12-13).
  - The lower plot of a column chart with both axes hidden, measured in Desktop 2.160.1233.0
    on six sizes from 92 × 40 to 300 × 200 (synthetic report `cargo xtask oracle-gen charts`,
    page Bare, 2026-12-13): the plot starts 14 px below the visual's top and ends 6 px above its
    bottom, or 21 px above it when the chart scrolls (a 10 px thumb from 15 to 5 px above the
    bottom). bicraft_render now lays it out so, within a pixel on the six sizes, and keeps four
    columns on 92 × 40 (`a_column_chart_without_axes_has_desktops_plot_top_and_bottom`;
    [render.md](render.md), "Categories").
  - The base theme of a new report, seen in Power BI Desktop 2.160.1233.0 (2026-12-14, branch
    `feat/desktop-settle-readings`): Desktop's blank report references `Fluent2-CY26SU11` (with
    its file, which BIcraft must not ship), and Desktop draws a report that names it without the
    file in that theme all the same, while an empty `themeCollection` draws the classic look.
    `report.new` and `project.new` now write that reference alone (`NEW_REPORT_BASE_THEME`,
    `crates/pbip/src/create.rs`), so a new BIcraft report opens in Desktop as Desktop's own does
    ([formats/pbip.md](formats/pbip.md#base-theme-of-a-new-report-2026-12-13)).
  - Fluent 2's look measured and drawn (2026-12-14, branch `feat/desktop-autodetect-fluent2`,
    Power BI Desktop 2.160.1233.0): a synthetic report naming `Fluent2-CY26SU11` without its file
    (`cargo xtask oracle-gen fluent2`) captured in Desktop with `oracles/render-oracle` (texts,
    frames through the new `frames.mjs`, shapes); BIcraft's own measurements are kept as a theme
    document in `crates/engine/src/theme_fluent2.rs`, laid under a `Fluent2-…` base theme by
    `theme::resolve`: #F7F7F7 page, white containers with a 1 px #E6E6E6 border, 8 px radius and
    14/16 px padding, 20 px #242424 regular titles, 16 px #616161 subtitles, #616161 axis and legend
    labels, #F0F0F0 gridlines, a bottom legend without title, the card's 28 px semibold value,
    white table rows, slicers and text boxes without frame; an automatic chart title over an
    empty subtitle is split ("Total" / "par Region"). `render-compare` on that page: mean
    similarity 0.952 → 0.977, every chart text matched ([render.md](render.md), "Fluent 2 base
    theme"). Tests: `a_fluent2_base_theme_named_without_its_file_takes_desktops_drawn_values`
    (reads `crates/engine/tests/desktop/fluent2_drawn.json`),
    `an_empty_subtitle_takes_the_by_part_of_the_automatic_title`. A new report now opens in that
    look (`report.new` names the base theme); the app draws the selected visual's header before
    its right-click menu, which the header covered and blocked where they overlapped.
  - Fluent 2 lines, tables and slicers (2026-12-15, branch `feat/desktop-render-export`, Power BI
    Desktop 2.160.1233.0): a second synthetic report (`cargo xtask oracle-gen fluentparts`) read
    with `geometry.mjs` and the new `fonts.mjs`; the values are recorded in
    `crates/render/tests/desktop/fluent2_parts.json`. Line charts follow
    `lineStyles.lineChartType`: `smooth` is Desktop's monotone cubic (flat where the line turns,
    the controls equal to Desktop's to 0.01 px), `step` turns half-way between two points, and
    the Fluent 2 theme makes smooth the default, as Desktop does. Tables on that theme draw the
    40 px action band with its Filter button, a 37 px regular header over a 1 px rule, 27 px rows
    without rules, a 28 px bold total under a rule, natural column widths and Desktop's scroll
    bar. List slicers draw 16.8 px boxes 38 px apart with Desktop's grey outline, and single
    select (`strictSingleSelect`, now `strict_single` in the snapshot) draws radio buttons and no
    "Select all" row. The snapshot's theme carries `fluent2: true` for that base theme.
    ([render.md](render.md#line-shapes-tables-and-slicers-2026-12-15)). Tests:
    `a_smooth_line_bends_where_desktop_drew_it`, `a_step_line_turns_half_way_as_desktop_drew_it`,
    `a_fluent2_table_takes_desktops_rows_header_and_total`,
    `a_fluent2_list_slicer_takes_desktops_boxes_and_radio_buttons`, and the Fluent 2 snapshot test
    now checks the smooth default, the regular header and the `fluent2` flag.
  - A subtitle is drawn only under a shown title (2026-12-15, branch `fix/saas-card-trend`): under
    the Fluent 2 base theme, whose subtitles are shown, a chart with its title off drew the
    automatic title as its subtitle, which took the SaaS metrics template's 40 px KPI sparklines'
    whole height ("MRR by Month…" and no line) and wrote "Revenue by Mont…" over the finance
    template's. `bicraft_render` and the HTML viewer now skip the subtitle (and divider) when the
    title is off ([render.md](render.md), "Fluent 2 base theme"). Test:
    `a_hidden_title_hides_the_subtitle`.
  - Compared with Power BI Desktop 2.161.732.0 (the Store updated it; 2026-12-15, branch
    `feat/desktop-render-dax-order`, synthetic report `cargo xtask oracle-gen fluentchecks` read
    with the new `oracles/render-oracle/checks.mjs`; values in
    `crates/render/tests/desktop/fluent2_parts.json`): a visual whose title is off draws neither
    subtitle nor divider (line chart, card, 120 × 50 chart), as BIcraft already did; the default
    line is 3 px at every page zoom (the 2.5 px came from reading pixels), now the Fluent 2
    theme's `lineStyles.strokeWidth`; the action band counts: "Filter (n)" the visual's own
    filters with a condition (page filters, slicers and cross-filters not counted), and on tables
    a "Sort (n)" button left of it (new in 2.161) counting the sorted fields; matrices draw the band
    with Filter alone; a title shares the band's line and the grid keeps its place
    (`tables::action_band`, `action_buttons`, `Fmt::filters` / `sorts`, `draw_visual`). Single
    select with nothing selected filters the page by its first item in Desktop (recorded, not
    matched). Tests (each seen red first): render
    `a_fluent2_band_counts_the_visuals_filters_and_sorts`,
    `a_hidden_title_hides_the_subtitle_and_divider_as_desktop_does` (red with the title condition
    removed from the subtitle), engine `a_fluent2_base_theme_named_without_its_file_takes_desktops_drawn_values`
    (the line width) ([render.md](render.md#titles-line-width-action-buttons-and-single-select-2026-12-15-desktop-21617320)).
  - Single select's automatic first item (2026-12-15, branch `feat/g146-single-select-first-item`,
    from the Desktop 2.161.732.0 observation above): a slicer set to single select with nothing
    selected selects the first item it lists (in its own order, after its own filters), and the
    page's other visuals are filtered by it. One function, `interact::effective_shown` (over
    `preview::slicer_first_item`, cached like a visual's data), writes that item into the derived
    data, display and highlight reports, and every path that shows the report as the reader sees
    it goes through it: the snapshot (so the renderer, the app and the viewer draw the item
    selected in list, drop-down and tile styles), `visual.export_data`, see records, the
    Performance analyzer and `visual.analyze`. A saved or clicked selection wins; a cleared one
    gives the first item back; a multi-select slicer with nothing selected and a slicer showing
    no item filter nothing; the report and its files are unchanged (Desktop's observation does
    not say it saves the item). Tests (engine `interact_tests`):
    `single_select_with_nothing_selected_filters_the_page_by_its_first_item`,
    `a_saved_selection_wins_over_single_selects_first_item`,
    `a_single_select_slicer_without_items_filters_nothing`,
    `single_selects_first_item_is_drawn_selected`.
  - The render test report (2026-12-16, branch `feat/g146-render-test-report`): one stable
    synthetic PBIP, `cargo xtask oracle-gen rendertest` (19 pages: a page per visual family BIcraft
    draws and pages for titles, data labels, axes and gridlines, legends, conditional formatting,
    small multiples and page sizes; each visual keyed by what it shows), committed in
    `testsupport/rendertest/` and kept in step with its generator by a test, and checks over every
    page in the Fluent 2 base theme, the classic look and a dark theme over each (every visual
    drawn, texts inside their visual, no overlapping texts, the expected texts drawn, nothing
    outside the visuals, 4.5:1 text contrast); what they find is listed in
    `testsupport/rendertest/findings.txt`, so a regression or a fix fails the test until the list
    follows (`xtask/src/oracles/rendertest_tests.rs`; [render.md](render.md#render-test-report-2026-12-16)).
  - The render test report's layout findings (2026-12-16, branch `fix/g146-render-layout`): the
    waterfall keeps its legend in its own band (at the bottom, under the category labels; it drew
    it over them); the waterfall draws its breakdown (BIcraft's reading of Learn's waterfall
    page: each category's step split into the change of each breakdown item, the five largest by
    size first, the rest summed into one "Other" step, the category's label centred under its
    steps, each step's tip naming its item); the list, button and text slicers draw their header
    whole (its line box starts at the body's top: the letters' top was cut); text runs cut by
    the edge of the box they are drawn in are marked (`clipped` in `report.render`'s text dump)
    and the render checks list them. The slicers drawing one item were not a drawing fault: the
    report's single-select slicer takes its first item, as Desktop 2.161.732.0 does, and filtered
    the other Category slicers of its page down to it; the report now turns its interactions
    with them off (`page.interactions`), so they draw all their items. Tests seen red without
    their change: `a_waterfall_legend_at_the_bottom_stays_under_the_category_labels`,
    `a_waterfall_breakdown_splits_each_step_by_item`, `the_new_slicers_header_is_drawn_whole`,
    `runs_cut_by_a_composited_canvas_are_marked`, and the render checks (12 headers cut with the
    old baseline).
  - Theme colour classes (2026-12-16, branch `fix/g146-dark-theme-text`): a theme's structural
    colour classes come before a look's own colours, as Microsoft Learn ("Create custom report
    themes") ties them to texts and grids. `theme::resolve` keeps the classes the theme files set
    (snapshot `theme.color_classes`). The Fluent 2 base theme's measured styles are built from
    them: titles, table, card and slicer text, subtitles, axis and legend labels, card category
    labels, gridlines and table rows. In the classic look the renderer replaces its fixed greys
    with them (titles, axis and legend labels, slicers, tables, card labels, `Ctx::classic_ink`).
    The text slicer's hint takes the secondary class and Fluent 2's action buttons the
    background. A dark theme's texts now read on its page, with 169 render-test findings off the
    list ([render.md](render.md#theme-colour-classes-2026-12-16)). Tests
    `a_dark_theme_over_fluent2_colours_texts_and_grids_by_its_classes` and
    `a_dark_themes_colour_classes_replace_the_classic_greys`.
  - The render test report in Power BI Desktop 2.161.732.0 (2026-12-16, branch
    `feat/g146-render-desktop-capture`): every page captured as written (Fluent 2) and under
    BIcraft's dusk theme, and compared page by page and visual by visual
    ([render.md](render.md#desktop-capture-of-the-render-test-report-2026-12-16)). What Desktop
    answered, now drawn so: automatic inside data labels of columns, bars, funnels and treemaps
    take the theme's background colour on every fill (white under Fluent 2, #1E2130 under a dark
    theme); a met KPI's value and trend area, and a waterfall's increases and decreases, take the
    theme's `good` and `bad` colours (Fluent 2: #9FD89F, #EEACB2); a page navigator under Fluent 2
    has no frame and draws buttons in the theme's background outlined #D1D1D1 with its foreground
    text, the current page filled with the first data colour darkened by 40 % (#0A5599 under
    Fluent 2, #4C6B99 under dusk) and its text in the background; an automatic title without a
    "by" part (gauges, the filled map) draws no subtitle. The pairs under 4.5:1 that Desktop draws
    itself (white on #118DFF, #E66C37 and #E044A7, the KPI's #9FD89F on #ECF7EC, dusk's current
    page #1E2130 on #4C6B99) are accepted by the render checks with their reason
    (`DESKTOP_COLOURS`), so they left the findings. Tests:
    `inside_labels_take_the_themes_background_as_desktop_does`,
    `kpis_and_waterfalls_take_the_themes_sentiment_colours`,
    `a_fluent2_page_navigator_draws_desktops_buttons`,
    `an_automatic_title_without_a_by_part_draws_no_subtitle` (bicraft-render, reading
    `crates/render/tests/desktop/rendertest.json`),
    `a_fluent2_base_theme_gives_desktops_navigator_frame_and_sentiment_colours` (engine).
  - Differences the capture listed, drawn as Desktop drew them (2026-12-16, branch
    `fix/g146-render-desktop-diffs`, from the recorded comparison only, values in
    `rendertest.json` `fluent2_marks`): under the Fluent 2 base theme, a 1 px gap in the visual's
    background colour between stacked column and bar segments; smooth 3 px lines in area,
    stacked and 100 % area and both combo charts; pies and donuts with their legend shown
    (position right) and "value (percent)" labels; shapes and action buttons without a frame,
    filling the visual's box, a shape outlined in its fill darkened by a quarter (#0D6ABF round
    #118DFF), a button filled #0E71CC with white text and icon; the page navigator's labels
    wrapped onto two lines, the second cut with "…". In every look, the scatter's last X axis
    label ("1,020") and the gauge's maximum beside its end ("100.0%") stay inside the visual
    (10 render-test findings off the list). Tests seen red without their change:
    `fluent2_stacked_segments_are_parted_by_desktops_gap`,
    `a_fluent2_shape_takes_desktops_outline`,
    `a_fluent2_page_navigator_wraps_its_labels_on_two_lines`,
    `a_scatters_last_x_label_stays_whole`, `a_gauges_maximum_beside_its_end_stays_whole`
    (bicraft-render), `a_fluent2_base_theme_gives_desktops_area_pie_shape_and_button_defaults`
    (engine), and the render checks.
  - The capture's other differences, read again in Desktop 2.161.732.0 and drawn as measured
    (2026-12-16, branch `fix/g146-render-desktop-diffs-2`, values in `rendertest.json`
    `fluent2_layout`, rules in [render.md](render.md#second-reading-2026-12-16-desktop-21617320)):
    under the Fluent 2 base theme, columns and bars with a category gap of half the band, each bar
    `0.5 × plot / (n + 0.8)` wide and clustered series parted by a tenth of a bar (eight charts
    within half a pixel); the donut's hole 80 % of its radius and its total in the hole (28 px
    semibold); pie, donut and treemap legends in 14 px text, a pie's and a donut's a centred column
    at the right, a treemap's shown under the tiles; left and right legends of every chart as a
    column starting at a top legend's row; the KPI's value 28 px semibold and its goal and
    distance 16.8 px regular; treemap labels 14 px regular; matrices with regular headers, no
    banding and their + boxes; range slicer handles as 24 px white circles with a 2 px outline on
    a 3.5 px track; the title's divider 1 px #848484 across the visual; no gridlines with the
    value axis off. In every look, a log axis ends at its set end. The render checks listed eight new
    cut pie and donut labels (placed as Desktop does since, below). Tests seen red without their
    change: `fluent2_bars_take_desktops_width_and_step`,
    `fluent2_clustered_bars_are_parted_by_desktops_gap`,
    `a_fluent2_donut_writes_its_total_in_the_hole`, `side_legends_are_columns_as_desktop_draws_them`,
    `a_fluent2_kpi_takes_desktops_value_and_goal_sizes`,
    `a_fluent2_treemap_takes_desktops_labels_and_legend`,
    `a_fluent2_divider_runs_across_the_visual`, `a_log_axis_ends_at_its_set_end`,
    `a_fluent2_chart_without_its_value_axis_draws_no_gridlines`,
    `a_fluent2_range_slicer_draws_desktops_round_handles` (bicraft-render),
    `a_fluent2_base_theme_gives_desktops_bar_gap_legends_donut_and_matrix` (engine).
  - What the second reading recorded, drawn from the recorded values alone (2026-12-16, branch
    `fix/g146-recorded-items`, rules in
    [render.md](render.md#second-reading-2026-12-16-desktop-21617320)): a treemap's details
    nested in their group's block and coloured by their group, the legend listing the groups,
    each detail's name at its tile's bottom left (12.67 px under Fluent 2); a column or bar
    chart coloured by a gradient draws its gradient legend (lowest value, bar, highest value) in
    its legend's row, from the engine's new `data.gradient_legend`; small multiples of columns,
    bars, lines and areas share one value scale and draw its labels once; a scatter's automatic
    title names its X, Y and size measures; under Fluent 2 the ribbon chart draws its value axis
    and gridlines. The matrix's bold total header, its rules and its collapsed hierarchy were
    already drawn so. Tests seen red without their change:
    `treemap_details_are_grouped_and_coloured_by_their_group`,
    `a_gradient_coloured_column_chart_draws_its_gradient_legend`,
    `small_multiples_share_their_value_axis`,
    `a_fluent2_ribbon_draws_its_value_axis_and_gridlines` (bicraft-render),
    `a_gradient_data_colour_gives_its_legend_range`, `scatter_auto_titles_name_both_axes`
    (engine).
  - Pie and donut labels and the gauge's text as Desktop 2.161.732.0 draws them under the
    Fluent 2 base theme (2026-12-16, branch `fix/g146-pie-labels`, four synthetic pages of pies
    and donuts captured in Desktop, values in `rendertest.json` `fluent2_layout.pie_labels` and
    `gauge`, rules in [render.md](render.md#pie-and-donut-labels-2026-12-16-desktop-21617320)):
    outside labels 9.5 pt in the secondary text colour, a leader from the arc to a bend then
    12 px across, the label's lines 17.33 px apart centred on its end; a label that does not fit
    at its slice's middle moves to a quarter or three quarters along the slice, wraps after its
    value, is cut with "…" (a percentage inside its parentheses) or is left out
    (`pie_labels::place`); percentages of total show up to two decimals without trailing zeros.
    Replayed on Desktop's 23 recorded pies, 116 of 137 labels take Desktop's place and form. The
    gauge writes its ends and target 16.8 px and its callout in the light face in the secondary
    text colour. The eight cut pie and donut labels are off the render checks' list. Tests seen
    red without their change: `labels_move_wrap_and_cut_as_desktop_did`
    (`pie_labels::tests`, red with every label at its slice's middle),
    `fluent2_pie_labels_take_desktops_size_and_stay_whole`,
    `a_fluent2_gauge_takes_desktops_label_size_and_light_callout` (bicraft-render), and the
    render checks.
  - The render test report's third Desktop reading (Power BI Desktop 2.161.732.0, 2026-12-16,
    branch `fix/g146-render-third-reading`, four synthetic pages captured, values in
    `rendertest.json` `fluent2_layout`, rules in
    [render.md](render.md#third-reading-2026-12-16-desktop-21617320)), drawn under the Fluent 2
    base theme: the new card's tiles in a row without a frame (16 px label over a 28 px semibold
    value, 17 px in, rounded 8 px with a #E6E6E6 outline); the multi-row card's rule, #118DFF
    16 px titles and 16.8 px values and names at Desktop's pitch; the KPI goal 23 px under the
    value; pie labels #616161; inside pie labels two white lines on a light translucent box at
    half or three quarters of the radius by turns from the last slice, left out when they would
    overlap, cut at the pie's sides, and drawn outside under "prefer inside" (all 15 recorded
    labels); small multiples 25 px apart, parted by 1 px #D1D1D1 rules, their titles 12 px and
    5 px in; the gradient legend's 72 × 18 px bar and 12 px #616161 values, 3 px apart; a treemap
    group's name 5 px in and 3.66 px down; the ribbon's columns at a 60 % inner padding. Tests seen
    red without their change: `a_fluent2_new_card_draws_desktops_tiles`,
    `a_fluent2_multi_row_card_takes_desktops_text`,
    `a_fluent2_kpi_takes_desktops_value_and_goal_sizes`,
    `a_fluent2_pie_draws_desktops_inside_labels`,
    `inside_labels_take_desktops_distance_turns_and_cuts`,
    `a_fluent2_small_multiples_are_parted_by_desktops_rules`,
    `a_fluent2_gradient_legend_takes_desktops_bar_and_text`,
    `a_fluent2_treemap_group_label_sits_where_desktop_put_it`,
    `fluent2_columns_take_desktops_inner_padding` (bicraft-render) and
    `a_fluent2_base_theme_gives_desktops_area_pie_shape_and_button_defaults` (bicraft-engine).
  - What the third reading recorded and was left, drawn from the recorded values alone
    (2026-12-17, branch `fix/g146-waterfall-kpi-multiples`): a waterfall with a breakdown draws
    its first category as a column, then between two categories the items' changes, the
    `breakdown.maxBreakdowns` largest (5 when unset; the engine now sends it as
    `format.waterfall.max_breakdowns`) and the rest as one #FDCFB4 "Other" step, in decreasing
    order of their change, then the category's own column, no final total, Other in the legend
    (the three recorded cases replayed on the render test report's data give Desktop's steps
    and order); a Fluent 2 KPI's title sits on Desktop's 22 px line, so its body starts 6 px
    higher; Fluent 2 small multiples end the rule beside a panel 11 px above its title and 11 px
    under its plot, and column panels turn their category labels to −90° alike. Tests seen red
    without their change: `a_waterfall_breakdown_draws_desktops_steps`,
    `a_waterfall_breakdown_steps_by_the_items_changes` (the former
    `a_waterfall_breakdown_splits_each_step_by_item`, rewritten for Desktop's steps),
    `a_fluent2_kpi_title_takes_desktops_line`,
    `fluent2_small_multiples_rules_end_and_labels_stand_as_desktops` (bicraft-render) and
    `waterfall_max_breakdowns_reaches_the_format` (bicraft-engine).
  - Measured in Power BI Desktop 2.161.732.0 on a synthetic report of ours and drawn
    (2026-12-17, branch `fix/g146-g34-desktop-details`, [render.md](render.md#waterfall-breakdown-labels-kpi-title-lines-fluent-2-details-2026-12-17-desktop-21617320)):
    a waterfall breakdown labels every step (the item under a change, the category under its
    column), flat when they fit, else turned −35° when every step fits the plot and −90° over a
    scroll bar when not; past `⌊plot / 20 − 0.6⌋` steps it shows that many with 10 px bars at
    Desktop's step (eleven recorded plots within 0.1 px); its value axis leaves zero out and its
    automatic title names the breakdown ("Total by Region and Category"); a turned label is cut
    at the body's left edge. Under Fluent 2 a KPI's title line follows the five measured sizes
    (12 to 32 px), a lone area is filled at 40 % as Desktop fills every area, and a text box's
    text without a size is 14 px. Recorded, already as BIcraft drew them: 3 px area, stacked area
    and combo lines, areas following step and smooth lines. Tests seen red without their change:
    `a_waterfall_breakdown_turns_its_labels_as_desktop`,
    `a_waterfall_breakdown_steps_by_the_items_changes` (rewritten: a label per step),
    `waterfall_breakdown_steps_take_desktops_bands` (the new layout's own test),
    `a_fluent2_kpi_title_takes_desktops_line` (extended to the five sizes),
    `fluent2_areas_and_text_boxes_take_desktops_defaults` (bicraft-render) and
    `waterfall_auto_titles_name_the_breakdown` (bicraft-engine).
  - Read again in Power BI Desktop 2.161.732.0 (2026-12-17, branch `fix/g146-g34-desktop-rest`):
    a waterfall breakdown's steps scroll over Desktop's 8 px bar, its track #E1E1E1 at 50 % and
    its thumb black at 24 % (`axes::stepped_scroll_bar`; test seen red without it:
    `a_waterfall_breakdown_scrolls_over_desktops_bar`). Seven more waterfalls (480 to 720 px)
    measured the −35° plot shift and first-label cut, and 34 more pies
    (`rendertest.json` `pie_labels_more`) the outside labels' placing (render.md, *Waterfall
    breakdown labels* and *Pie and donut labels*); both drawn since (next entry).
  - Read again in Power BI Desktop 2.161.732.0 (2026-12-17, branch `fix/g146-g34-desktop-third`):
    73 pies (the 57 of the earlier readings made again and 16 more, 377 labels, each pie's own
    plot box) recorded in `rendertest.json` `pie_labels`, replacing `pie_labels_more`: every
    leader is straight and every label at its slice's middle, quarter or three quarters (the
    earlier "bent leaders" came from a wrong slice order); a label stays at the middle on one line
    when it fits with about 7 px to spare; on a tie three quarters come before a quarter.
    `pie_labels::place` now keeps the middle whenever it fits with 7 px to spare and tries three
    quarters before a quarter: 322 of the 377 labels take Desktop's place and form, against 307
    with the rule of 2026-12-16 (`labels_move_wrap_and_cut_as_desktop_did`, red at 85 % without
    it). 24 waterfall breakdowns (480 to 720 px, value axes 19.4 to 37.3 px wide, first labels of
    2 to 35 characters; `waterfall_labels.first_turned`): when the first −35° label does not fit,
    the plot starts 45 px past the plot box's left edge whatever the value axis (unless the axis
    takes more), and the label is cut to its bar's centre less 9.06 px; drawn
    (`charts::turned_plot_left`; `a_waterfall_moves_its_plot_for_its_first_turned_label`, red
    without it: first bars 10 px left and labels past the room).
- **Left.**
  - The waterfall breakdown's −35° labels: a 560 × 450 waterfall cut its first label shorter
    ("Central …") than the 250 and 330 px high ones, unexplained; a waterfall without a value
    axis starts its plot elsewhere (70.7 and 74.4 px, two cases), not drawn.
  - Under a dark theme: the report's own conditional formats (light gradient and rule fills, data bars, dark red
    font rules) under the theme's light text (a visual's own formatting comes first, as in
    Power BI), key influencers' fixed light panel and dark text, and Fluent 2's light frame
    border (#E6E6E6, no class tied to it). The colour classes' older names (`firstLevelElements`
    and the others) are not read. Desktop 2.161.732.0 draws a dark theme's titles in its
    `foreground` and axis labels and subtitles in its `foregroundNeutralSecondary` (render test
    report capture, 2026-12-16), the classes BIcraft now reads; the colours were not compared
    one by one.
  - Differences the Desktop capture showed and its second reading recorded but BIcraft does not
    draw yet (2026-12-16, the table and *Second reading* in
    [render.md](render.md#desktop-capture-of-the-render-test-report-2026-12-16), `not_drawn` in
    `rendertest.json`): Pie and donut labels: 55 of Desktop's 377 recorded outside labels are
    placed otherwise: 19 labels of the 2026-12-16 pies that fit at the middle with 7 to 28 px to
    spare were moved toward the nearer vertical or wrapped, and no reach, room, size or
    neighbour rule separates them from the 167 kept at the middle; in crowded pies Desktop cuts
    or leaves out labels where BIcraft finds room; where BIcraft's pie radius
    differs from Desktop's, its plot box does (the radius rule matched Desktop's six pies given
    Desktop's plot box). The gauge's ends and target were not placed again, only
    sized; the classic look's labels and gauge were not observed again. The classic
    look's bar width and gap were not observed again (it keeps its own rule). The maps were not compared:
    map visuals are turned off in that Desktop's security options (turning them on is the
    maintainers' call). The classic look was not captured. Families not in the report: Azure Maps
    and shape maps (Azure Maps needs the online service, a shape map its own TopoJSON), Gantt and
    BIcraft's own visuals, images, Q&A, paginated, R and Python visuals.
  - Fluent 2 details not drawn: Desktop's `wf_standard-font` title face (a web font named
    StandardFont, narrower than Segoe UI; not ours to ship, BIcraft draws Segoe UI); single
    select's first item in a drillthrough's "Keep all filters" and in a bookmark's captured state
    (both read the report without it); the Sort and Filter buttons' menus.
    Desktop has no reading view, so the action band was seen in editing view only.
- **Done (2026-12-10).** A French template is written with a `fr-FR` model culture
  (`template.new`, `Lang::culture`): the energy template's "Coûts et carbone" page wrote its axis
  dates ("Jan 2026") and data labels ("95.2%") in English in BIcraft, because the renderer follows
  the model culture and the templates' model was `en-US` with French translations only; Desktop
  wrote them in French from its regional settings ([formats/locales.md](formats/locales.md#visuals-which-culture)).
  The same page's other differences are G156's.
- **Effort.** M.
### G152. Value styles on the model (2026-12-03)

- **Status.** Open, colours done 2026-12-03. Asked by the maintainers: a colour (then an icon, an
  image, a marker) attached to a value, a list of values or a range of a column, used by every
  visual that shows the column, so the report stays consistent. Power BI has none: its theme
  colours go by order, and the workaround (a DAX colour measure and "Field value" formatting) is
  set again in every visual.
- **Done (2026-12-03).** The rules are kept on the column as the `BIcraft_ValueStyles`
  annotation (JSON: ordered `{when, style}` rules, a fallback, `auto`, the rule sets last applied;
  [formats/value-styles.md](formats/value-styles.md), new note). Conditions by type: blank, a
  value or list (text exact or ignoring case), starts with, contains, number and date intervals
  with open or closed bounds and thresholds, true/false. Styles: `color`, `background`,
  `font_color` (hex or a theme data colour). `column.set_value_styles`, `column.value_styles`
  (read-only, with a preview of other rules) and `model.apply_value_styles`
  ([mcp.md](mcp.md#value-styles)) write per-value `dataPoint.fill` entries on chart legends and on
  the categories of one-series bar and column charts, pies, donuts, funnels and treemaps, and a
  "Field value" background or font colour from a hidden generated measure on table and matrix
  cells, in one undo step, keeping the author's colours unless `override`, and report what was
  applied and skipped with the reason. They apply again when the rules change and when a visual
  gets the column (in that command's undo step). The app's Value styles dialog (Data pane and
  Model view column menus, Model › Value styles, the palette; EN, FR). Tests in
  `crates/engine/tests/report/value_styles_tests.rs` (matching for each type with bounds and
  blanks, PBIP and PBIX round trips, legend, category, pie, table and matrix, the author's colour
  kept and replaced, one undo step, the automatic application, the pixels BIcraft draws) and
  `crates/ui/src/tests/value_styles_ui_tests.rs`; the hostile-params sweep and the roles
  classification cover the three commands.
- **Done (icons, 2026-12-03).** Desktop 2.160.1151.0 was tested as a black box on a synthetic
  report (formats/value-styles.md, "What Desktop draws"): an SVG utf8 `data:` URL measure with the
  Image URL category is drawn in tables and matrices, and as Icons › Field value in a table's
  cells; base64 SVG is not, nor a Field value icon in a matrix; slicers and cards show the text.
  A style's `icon` (a Lucide name and its colour) becomes a hidden generated Image URL measure
  and an Icons › Field value format on a table's column cells (`visual.conditional`
  `{icon_url}`, read and written); matrices are skipped with that reason. The dialog's rules
  take an icon with its colour (matching names offered as buttons) and the preview shows it.
- **Done (images, 2026-12-04).** A style's `image` (`https://…`, a PNG as `data:image/png;base64,…`
  or an SVG as `data:image/svg+xml;utf8,…`, at most 32 KB each and 256 KB per column; base64 SVG
  and other `data:` types refused with the observation's reason) becomes a hidden generated Image
  URL measure bound to a table's values right after the column, or last among a matrix's values,
  unbound when no rule gives an image. The dialog takes an image URL per rule, or a PNG or SVG
  file through Choose file.
- **Done (drawn by BIcraft, 2026-12-04).** BIcraft's renderer draws Image URL measures and
  columns in tables and matrices and Field value icons before a table's text, as Desktop 2.160
  does (formats/value-styles.md, "What Desktop draws"); the snapshot gives a measure its
  `data_category`. Tests: `image_url_cells_draw_their_images` and
  `a_field_value_icon_is_drawn_before_a_text_cell` (render), `icon_measures_are_drawn_in_table_cells`
  (engine, through the generated measure).
- **Done (measure data category, 2026-12-04).** `measure.add` and `measure.set` take
  `data_category` (as `column.set`: `ImageUrl` among them, `null` clears, an unknown one kept
  with a warning), and the Properties pane has a measure's Data category list, so an author can
  make an Image URL measure without value styles. Tests: `measures_take_a_data_category`
  (engine), `a_measure_takes_its_data_category_in_the_properties_pane` (UI).
- **Fixed before 0.4.0 (2026-12-04).** Found in Desktop 2.160.1151.0 on synthetic files: (a) a
  table showing `Region[Region]` and `Sales[Region]` (with or without value styles) failed with a
  data retrieval error, both projections named `Region` in `nativeQueryRef`; a new projection now
  takes the name plus the first free number (`Region1`, what Desktop itself writes;
  [formats/pbir.md](formats/pbir.md)). (b) An icon with no colour of its own took the style's
  `color`, which is also the cell's background in a table, so `{color: "#E81123", icon: "flame"}`
  drew red on red; it now takes `color` only when the style has a `background`, else
  `font_color`, else the theme's foreground. (c) value-styles.md and `column.set_value_styles`'
  params text now describe `icon` and `image`. Tests:
  `same_named_fields_of_two_tables_get_distinct_native_refs`, `native_refs_already_written_are_kept`
  (report), `visual_add_names_same_named_columns_apart`, `an_icon_never_takes_its_cells_background`
  (engine).
- **Done (past 500 values, theme colours, renames, 2026-12-07).** (a) A bar or column chart,
  funnel or treemap whose category has more than 500 values gets a "Field value" data colour
  (`dataPoint.fill` from the hidden generated measure `<Column> value colour`, the wildcard
  selector `visual.conditional` writes), and BIcraft's own per-value colours go from it; the
  charts are those whose data colours take conditional formatting in Microsoft's report theme
  schema 2.159 (`dataPoint.fillRule`); pies, donuts and legends stay skipped with that reason.
  (b) A `{theme: n}` colour is written in a chart as a `ThemeDataColor` reference (the form
  Desktop saves for a swatch), drawn by BIcraft's renderer in the theme's colour, and every
  `theme.*` command that changes the theme rewrites the generated measures' colours in its undo
  step; an author's theme-coloured fill is now kept as the author's. (c) Generated measures carry
  their column's lineage tag and are found by it; `column.rename`, `column.set` and
  `table.rename` update their annotation, give a measure still named for the old column the new
  column's name (the report following) and rewrite their DAX in the rename's undo step, so no
  second measure is made. Tests: `a_chart_past_500_categories_takes_a_colour_measure`,
  `theme_colours_follow_the_theme`, `a_renamed_column_keeps_its_generated_measures` (each with
  PBIP and PBIX round trips where something is written; [formats/value-styles.md](formats/value-styles.md)).
- **Left.** (1) Labels and markers: a per-value data label colour or marker shape needs a selector
  form Desktop has not been seen to write; not attempted without that observation.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** The colours of column, bar, pie, funnel, treemap, table and
  matrix visuals, the theme colour and the Field value colour past 500 values are drawn as BIcraft
  draws them, and Desktop's save loses none
  ([formats/value-styles.md](formats/value-styles.md#what-desktop-draws-black-box-observation)).
- **Effort.** M (icons and images), S (the rest).
### G153. Report templates (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers: ready reports to start
  from, in English and French, that a new user can open and explore.
- **Done (2026-12-03).** Thirteen templates (retail, finance P&L, SaaS metrics, sales pipeline,
  supply chain, marketing campaigns, people analytics, hospital operations with phone layouts,
  project portfolio, plant, energy, charity, customer support) in `assets/templates/<id>/`, each
  a batch of BIcraft engine commands per language with synthetic data, measures, a theme and a
  finished report ([templates.md](templates.md)). A new L0 crate `bicraft-templates` embeds them
  (2,502,229 bytes measured). `template.list {lang?, thumbnails?}` (read-only) lists them;
  `template.new {id, lang?, name?, variant?, as_of?}` replaces the model and report in one
  all-or-nothing step, unsaved, with nothing to undo, and moves the data's dates forward by
  whole months to the last complete month before today (date tables rebuilt, derived columns
  computed again). File › New's gallery shows a card per template (first page, name,
  description), a category filter, Tab and arrow-key focus, Enter to pick, and the same
  unsaved-changes question as closing a document; with no document open the desktop opens the
  template in a tab of its own (EN, FR). `cargo xtask templates import|thumbs|check` refreshes
  and checks them. Tests: `crates/engine/tests/report/templates_tests.rs` (every template and
  layout replays in both languages, validates, saves to PBIP and PBIX that open again; the list;
  one step and nothing to undo; dates follow today) and
  `crates/ui/src/tests/template_gallery_ui_tests.rs` (the gallery, its filter, arrow keys, Enter,
  and the unsaved-changes question); the hostile-params sweep and the roles classification cover
  both commands. On 2026-12-04 the README gained a gallery of the thumbnails and its app
  screenshots show the Retail executive template; [templates.md](templates.md#gallery) shows every
  English page, drawn by `cargo xtask templates gallery`.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** The 26 files (13 templates, two languages) and Care's phone
  layout open and save with no message and no visual in error. Five templates held charts too small
  for Desktop to draw; they were enlarged ([templates.md](templates.md#opened-in-power-bi-desktop)).
- **Left.** (1) `bicraft-templates`' `build.rs` reads `assets/templates` from outside its
  crate folder, so the crate cannot be published to crates.io as is; the files would have to move
  into it. (2) The thumbnails show the English pages in both languages. (3) Only dates typed in
  with `table.enter_data` move; a template that computed dates in DAX or M would not. (4) The
  browser shell shares the gallery's code (the UI crate is checked for wasm32) but was not run
  live; with no document open it asks to open a file first. (5) `cargo xtask templates check` is
  not in the gate (the engine test replays the same batches).
- **Effort.** S (the Desktop check, the crate packaging).
### G150. Translation spreadsheets (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers: translators need a
  spreadsheet of a model's captions, descriptions and display folders instead of editing
  translations one by one.
- **Done (2026-12-03).** `translations.export {out?, format?, cultures?, missing_only?}` writes one
  row per translatable object and property (`Kind`, `Object` as a full name, `Property`,
  `Default`, one column per culture) to CSV (UTF-8 with a byte order mark, RFC 4180, formula
  guard) or XLSX (the Export data writer); `translations.import {path | data, format?, preview?}`
  reads it back (CSV with `,`, `;` or tab, or an XLSX's first sheet), matches rows by kind and
  full name, adds new culture columns checked against `bicraft_locale`, sets every non-empty
  cell in one undo step, and reports rows whose object is gone (`unknown`), whose default text
  changed (`stale`), unusable cells, duplicates and ignored columns; the preview changes nothing.
  No new stored shape: the translations are those of `translation.set`
  ([formats/translations.md](formats/translations.md), new note). The app's Export translations
  and Import translations dialogs (Model › Translations, the palette; desktop Save dialog or
  workspace download, the shell's upload; EN, FR; live-region results). Tests in
  `crates/engine/tests/model/translations_io_tests.rs` (CSV and XLSX round trips with no change and
  no undo step, an edited cell in one undo step with its preview, a new culture with a notes
  column ignored, unknown culture names refused, gone and stale rows, the formula guard, quotes
  and line breaks, TMDL and PBIX files that keep the imported translations) and
  `crates/ui/src/tests/translations_ui_tests.rs` (export through the Save dialog, import preview
  then apply, French); the hostile-params sweep, the sandbox path table and the roles
  classification cover both commands.
- **Done (2026-12-05).** A PBIX save keeps the translation of a perspective or a role it creates
  itself: the metadata writer queues the translation rows of a named object its base does not
  have yet and writes them once the save has inserted the object's row
  (`PendingTranslation`, `Lookups::add_named` in `crates/metadata/src/nested.rs`), because a
  culture is written before the perspectives and roles of the same edit. A shared expression
  needs no such row: a PBIX built from scratch writes its expressions before its cultures, and
  one with a `DataModel` cannot take a new expression at all (`expression.add` refuses it).
  Tests: `translations_tests.rs` (`pbix_keeps_translations_of_a_perspective_and_a_role_added_after_opening`,
  `a_first_pbix_save_keeps_every_translation`) and
  `translations_io_tests.rs` (`imported_translations_survive_tmdl_and_pbix` without its former
  workaround), seen red first.
- **Left.** (1) A culture column whose language is not among the 59 cultures of BIcraft's locale
  tables is refused; such a culture can still be added with `culture.add`.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** A PBIX with translations imported from an edited CSV, a new
  culture included, opens with no message and is saved with every translation kept.
- **Effort.** S (the PBIX lookups).
### G147. Icon gallery (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers:
  an Insert › Icons gallery and a command that puts an icon on a page as a standard Power BI
  object Desktop opens.
- **Done (2026-12-03).** The Lucide set (release 1.87.0, 2,177 icons, ISC with the Feather icons
  MIT) is vendored unmodified in `crates/lucide/vendor/` (`SOURCE.txt`, `LICENSE`, also under
  `licenses/lucide/` and in `about.licenses`) and packed, deflated, into the binary (152,189 bytes
  for 880,073 bytes of SVG; the French word list about 12 kB more). `icon.add` (Insert › Icons,
  CLI, MCP; [mcp.md](mcp.md) "Text boxes, images, buttons and page format") inserts an image
  visual whose SVG, recoloured (`color` or a theme swatch `theme_color`), sized and with its stroke
  width, is a registered `Image` resource, as `image.add` stores an SVG file, with the icon's name
  as alt text ([formats/icons.md](formats/icons.md), which also says why this form rather than a
  `data:` URL). `icon.search` (the palette's Find icons) matches English words of the names, tags,
  categories and former names, and French ones from BIcraft's own list. The gallery searches as
  you type, draws the icons in the chosen colour, says the match count and the insertion through
  the status bar, and is reached by keyboard. Tests: `crates/lucide` (catalogue, search, styling),
  `crates/engine/tests/report/icons_tests.rs` (recoloured SVG, theme colour, PBIP and PBIX round
  trips, bad params, search), `crates/ui/src/tests/icon_gallery_ui_tests.rs` (search in English and
  French, pick, insert, live region), and the hostile-params sweep.
- **Checked in Desktop (2026-12-22, Power BI Desktop 2.161.851.0, branch `feat/desktop-opens-our-files`).** A PBIX with icons in hex and theme colours opens
  with no message, draws them, and is saved with nothing lost
  ([formats/icons.md](formats/icons.md#what-desktop-draws-black-box-observation)).
- **Left.** The colour is written
  into the SVG, so a theme change does not recolour an inserted icon (insert it again); a Format
  pane card to recolour or resize an inserted icon in place is not offered.
- **Effort.** S (the Desktop check).
### G148. Model documentation export (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers: a data dictionary of the
  open model, as community documentation generators give, in BIcraft's own words.
- **Done (2026-12-03).** `model.document` (File › Export › Document the model, the command
  palette, CLI `bicraft-cli run` and MCP `run_command`; [mcp.md](mcp.md) "Model documentation")
  writes tables (description, kind, storage mode, row count when `model.storage_stats` reads one,
  partitions' M or DAX), columns (kind, type, format, folder, hidden, sort-by, data category,
  description, DAX), measures (DAX, format string, dynamic format string, folder, description),
  hierarchies, calculation groups, relationships (cardinality, direction, active), roles
  (permission, row filters; members only counted), perspectives, translations and shared queries,
  read through `model.get`'s shapes. "Used by" comes from `model.usage`'s graph
  (`usage::direct_usages`, no second analysis): visuals, filters, drillthrough and tooltip pages,
  bookmarks, row filters, other DAX, relationships, hierarchies, sort-by, M queries, perspectives
  and translations. Formats: Markdown (one file, or `split`: `index.md` and a file per table),
  one HTML file with its own light and dark style, contents and a search box (inline script, no
  external reference), XLSX with a sheet per kind (the workbook writer of `visual.export_data`,
  generalised to several sheets). `include_hidden: false` leaves hidden objects out;
  `m_source: redact` replaces connection values with `file.redact`'s logic
  (`redact::redact_model`), `omit` leaves the M text out. Output is deterministic (model order,
  `\n`, no time, path or user name, fixed ZIP timestamps) and capped (100,000 characters per text,
  32,000 per cell, 100 usages per object, 512 MB per document). Tests in
  `crates/engine/tests/model/model_doc_tests.rs` (every kind and its usage in Markdown and HTML,
  the HTML references nothing outside itself and escapes the model's text, the workbook read back
  by BIcraft's own reader through `source.navigate` and `query.preview`, hidden, redact and omit,
  byte-identical output and the folder layout, refused parameters) and
  `crates/ui/src/tests/backstage_tests.rs` (the task, its labelled choices, French, the command it
  runs); the hostile-params sweep, the sandbox path list and the reader classification cover it.
- **Fixed before 0.4.0 (2026-12-04).** A PBIX gives its model no name, so the document had an
  empty Name row and a title ending `Model documentation: `. The name now falls back to the open
  file's stem; with no file either, the Name row and the colon are left out. Test:
  `a_model_without_a_name_takes_the_files`.
- **Left.** Report usage covers the open file's report only (`model.usage` takes `reports`; this
  command does not yet). The workbook has been read back by BIcraft's reader, not opened in Excel.
  Row counts are `unknown` for a model without stored data.
- **Effort.** S.
### G149. Query detail (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. Asked by the maintainers: to tune DAX, a developer
  sees where a query spends its time in BIcraft's own engine, split between its column store and
  the rest of its evaluation, with each request the evaluator makes to the column store. These are
  BIcraft's measurements of itself only (AGENTS.md §1).
- **Done (2026-12-03).** `dax.evaluate {detail: true}` (CLI `dax-query --detail`, MCP
  `evaluate_dax_query {detail}`; [mcp.md](mcp.md#query-detail)) returns `detail`: the total, the
  column-store part and the rest, the requests (aggregations, several sums in one pass, kept `SUMMARIZECOLUMNS` tables,
  combinations, distinct values, visible rows, `ALL` tables) with table, columns, grouping
  columns, the filters pushed into them in words, rows scanned and returned, time and cache
  (`miss`, `hit`, `derived`, `aggregation`), and the rows handed to the evaluation. The hooks are
  on the column store's entry points (`preview_eval_storage.rs`) and record into a trace on the
  preview state (`preview_eval_trace.rs`) only while one is asked for; the evaluator's existing
  clock and limits are reused, no second timing system. Each Performance analyzer event carries
  the same detail for its visual (at most 500 requests). The app shows it in the DAX query view
  (the Query detail button, then Results or Time and requests over the answer) and in each unrolled row
  of the Performance analyzer: a bar of the two parts with both times and shares in words (also its
  accessible name), the counts and the table of requests, in English and French, from theme
  tokens. Overhead measured on the engine bench: [storage-engine.md](storage-engine.md#query-detail).
  Tests (structure only, never a duration): `crates/engine/src/preview_eval_trace_tests.rs`
  (requests with table, columns, grouping and rows; a repeat answered from the cache; the filters
  of a `CALCULATE` named in the request; no detail unless asked, none left behind by a failed
  query), `crates/engine/src/perf_tests.rs` (each recorded visual carries its detail),
  `crates/ui/src/tests/dax_query_ui_tests.rs` (the toggle, `detail: true` sent, the bar and table
  through the accessibility tree, EN and FR).
- **Left.** Row iterators over a fact (`SUMX`, `FILTER` scans in `preview_eval_iterx.rs` and
  `iterate_table`), the `TOPN` kernels and the per-model relationship indexes run inside the
  evaluator's part and are not listed as requests yet; DirectQuery tables' SQL is reported by
  `dax.evaluate`'s `direct_query` entry, not in the detail. With the detail on, each listed
  request costs some microseconds (a query of about 1,000 requests more than doubles, measured);
  repeated requests could be merged into one row. The browser shell shares the view's code (the UI
  crate checks for wasm32) but was not run live.
- **Effort.** S (the remaining hooks).

### G151. Chart pack format panes (2026-12-03)

- **Status.** Open, in progress 2026-12-03. Every colour, line and spacing BIcraft's chart-pack
  visuals draw should be settable in their format pane, stored in the PBIR visual `objects`, and
  drawn alike by the TypeScript visual in Power BI Desktop and by BIcraft's renderer; each card
  compared with the comparable built-in Power BI visual (the public report theme schema,
  `reportThemeSchema-2.159.json` `visualStyles`, and Microsoft Learn's format pane pages), with a
  property or field well added only where an author of that chart type would change it.
- **Done (2026-12-03).** Shared by the pack (`kit.ts` and `bicraft_render::chart_pack`):
  gridlines under Power BI's names (`valueAxis.gridlineShow`, `gridlineColor`,
  `gridlineThickness`, `gridlineStyle` solid, dashed or dotted), the axis line colour, a plot
  area background with its transparency (`plotArea.color`, `transparency`), a mark outline
  (`outline.show`, `color`, `width`), each defaulting to today's look. Waterfall+ 1.0.9.0: those,
  the subtotal colour, connector colour, bar width, target width, style and variance text colour.
  Gauge / KPI+ 1.0.10.0: the needle, threshold tick, secondary text, better / worse variance,
  trend line and trend axis colours and the target width. Tables per card in
  [formats/waterfall-gauge.md](formats/waterfall-gauge.md) "Format pane against Power BI's own".
  Defaults unchanged (no golden case moved); golden cases for every option, the TypeScript equal
  to the Rust; tests seen red first.
- **Done (2026-12-03, second part).** Scatter+ 1.0.9.0: gridlines in both directions, axis line,
  plot area, marker border, density, marginal, trend and quadrant line colours. Line / Area+
  1.0.11.0: gridlines, axis line, plot area, forecast mark colour. Marimekko 1.3.11.0:
  gridlines, axis line, plot area, segment outline. Org chart 1.4.4.0: connector colour and
  width, expand button and sign colours. Calendar 1.3.10.0: the line between months. Venn
  1.4.4.0: the combination matrix's bars and empty dots. The Sankey had no fixed ink left (its
  label halo stays the page surface). Tables per visual in
  [formats/chart-pack.md](formats/chart-pack.md) "Format panes against Power BI's own"; nine
  golden cases, no earlier one moved; tests seen red first.
- **Done (2026-12-03, BIcraft's Format pane).** The snapshot's `chart_pack.cards` lists each
  format object of a pack visual's capabilities with its properties, the control each takes and
  their English and French names (the strings its package carries); the app's Format tab draws
  them as Visual cards (`crates/ui/src/pack_cards.rs`): colours with the theme swatches and a hex
  box, lists with Default first for switches, choices and display units, a box for numbers,
  sizes, fonts and text (Enter commits, an empty box puts the default back), Reset to default
  per card, each a `visual.format` edit and each labelled for the accessibility tree. The org
  chart's toggled list, kept by clicks, has no row. Tests seen red first.
- **Done (2026-12-03, Tooltips well).** The Scatter+ 1.0.10.0, Line / Area+ 1.0.12.0, Marimekko
  1.3.12.0, Waterfall+ 1.0.10.0 and Gauge / KPI+ 1.0.11.0, whose built-in counterparts have one,
  take a Tooltips well of up to 10 measures, shown after a point's own tooltip lines by the
  TypeScript visual and by the renderer alike (not on a density cell, a whole line, a subtotal,
  the total or the target, which are no row of the data). The org chart, Venn, calendar and
  Sankey have none: no comparable built-in visual. The other visuals raise their version for the
  shared helpers. Tests seen red first.
- **Done (2026-12-03, titles, label fonts, fx).** The Waterfall+ 1.0.11.0 takes axis titles
  (the category field's name and the measures' names, hidden by default, in both orientations).
  The Gauge / KPI+ 1.0.12.0 takes Scale labels and Target label cards (font, size, colour),
  defaults unchanged. Colours bound to a measure (fx), the bullet's way: PBIR's measure
  expression on a data view wildcard, evaluated row by row by the engine (`data.row_colors`) and
  read by the TypeScript from the first category's `objects`: the Waterfall+ 1.0.12.0 rise and
  fall (steps of their own row, `sign` colouring), the Scatter+ 1.0.11.0 marker colour (new,
  every group), the Marimekko 1.3.13.0 default segment colour (new), the Gauge / KPI+ 1.0.13.0
  good and bad when it has rows (`multiples` or `trend`). The snapshot lists the bound ones as
  `chart_pack.rules`; BIcraft's Format pane has a Bind to a measure list under each. The shared
  reader moved to the runtime (`visual_runtime/fills.ts`), so the four chart visuals raise
  their version (1.4.1.0). Golden cases, the TypeScript equal to the Rust; tests seen red first.
- **Left.**
  - fx on the Waterfall+'s total (no data row, so no measure is evaluated for it) and on the
    gauge's value colour; per-category colours by selector exist only on the Sankey's nodes.
  - Report-page tooltips on the pack.
  - Not yet opened in Power BI Desktop: no render-oracle run, so Desktop is not yet observed
    applying the measure colours.
- **Effort.** L.

### G154. Desktop interoperability of the report templates (2026-12-03)

- **Status.** Open, mostly done 2026-12-03. The built-in report templates, opened in Power BI
  Desktop 2.160.1151.0 (Store, French UI), differed from BIcraft's drawing or failed in seven
  places; each was checked on synthetic or template files in Desktop as a black box.
- **Done (2026-12-03).**
  - A visual's own date format (`queryState` projection `format`) reads a lowercase `m` as
    minutes in Desktop, a model format string as the month: the renderer follows it and
    `model.validate` lists such fields (`format_strings`)
    ([formats/locales.md](formats/locales.md#visuals-a-fields-own-date-format)).
  - English models draw in French where Desktop's report locale is French: Desktop's setting,
    confirmed, nothing to change in the file ([formats/locales.md](formats/locales.md#visuals-which-culture)).
  - A bare `Segoe UI Bold` font drew serif: `visual.format`, `visual.set_title` and theme
    `visualStyles` edits write the Segoe UI faces as Desktop's fallback list
    ([formats/pbir.md](formats/pbir.md#font-families)).
  - A combo chart's measure colour on its columns now gets Desktop's selector (line values do
    not count as value fields); the renderer keeps the secondary axis when only the primary is
    hidden. A bullet's measure colours need a category, as in Desktop; the renderer draws the
    static colour without one ([formats/pbir.md](formats/pbir.md#conditional-formats-of-a-charts-data-points),
    [formats/bicraft-visuals.md](formats/bicraft-visuals.md#bullet-chart)).
  - The Gantt's start and end columns are bound as `Min` and `Max`, as Desktop binds them;
    plain columns drew no bars ([formats/gantt.md](formats/gantt.md)).
  - `ALL`, `ALLNOBLANKROW`, `ALLSELECTED` and `REMOVEFILTERS` over columns of two tables are a
    DAX validation error, as Desktop refuses them
    ([formats/dax-functions.md](formats/dax-functions.md#all-and-removefilters-over-several-columns)).
  - Auto data labels from 1 000 on are drawn in thousands with one decimal; a scatter's axis
    titles follow `showAxisTitle` ([formats/locales.md](formats/locales.md#visuals-display-units)).
  - The thin line under a text box's dynamic values is Desktop's own drawing; nothing in the
    file ([formats/pbir.md](formats/pbir.md#text-boxes-images-buttons-and-page-format)).
- **Left.**
  - The templates themselves: the Portfolio measure `Milestone in horizon` removes filters from
    two tables in one `REMOVEFILTERS`, the Plant Pareto should write `valueAxis.secShow: false`,
    a one-row bullet whose colour follows a measure needs a category; the template sources are
    being edited elsewhere.
  - Desktop omits the label of a stacked segment too narrow for it; the rule is not clear from
    the captures, so BIcraft still draws it.
  - Line charts already start their value axis where the data starts, as Desktop does; no change.
  - Thousands above 10 000 and labels in millions not compared with Desktop.
- **Effort.** S.

### G155. Desktop interoperability, second pass (2026-12-04)

- **Status.** Open, mostly done 2026-12-04. Five differences between Power BI Desktop
  2.160.1151.0 (Store, French UI) and BIcraft's drawing of the portfolio, finance and plant
  templates, each reproduced on variants of the templates' visuals opened in Desktop as a black
  box.
- **Done (2026-12-04).**
  - A stacked bar or column chart reads `labelPosition` `'OutsideEnd'` as the segment's centre;
    BIcraft draws it there ([formats/chart-labels.md](formats/chart-labels.md#stacked-charts-have-no-position-outside-the-segments)).
  - A label inside a column keeps 8 px of margin and is cut with an ellipsis past it, as
    Desktop cut "88,5%" in 33 px columns ([formats/chart-labels.md](formats/chart-labels.md#inside-labels-keep-a-margin-to-the-columns-edges)).
  - 100 % stacked bar and column charts draw their labels white at 10.8 px whatever the file
    sets ([formats/chart-labels.md](formats/chart-labels.md#100--stacked-charts-draw-their-labels-white)).
  - A BIcraft (spec) visual lower than about 17 px is drawn pushed down and cut, as Desktop
    draws it ([formats/spec-visual.md](formats/spec-visual.md#short-containers-desktop-216011510-2026-12-04)).
  - The Gantt: member colours from `row` entries with a data selector, `bar.color` only with
    its switch, progress as a light veil, no bar on category rows, the time line from the first
    date to the last with the primary unit on two rows unless the secondary is `none`, centred
    labels, every column at the default column width, 12 pt headers, and without a saved sort
    the tasks by category then name ([formats/gantt.md](formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04)).
- **Left.**
  - The templates' own files (edited elsewhere): the finance bridge needs a readable label
    colour on its total series and segments a text line high, the plant clustered column chart
    wider columns or `labelPrecision` 0, the plant English build a stacked `barChart` instead
    of a 100 % one, the KPI bar containers at least 18 px, and the Gantt the settings listed in
    [formats/gantt.md](formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04).
  - Desktop leaves out the label of a stacked segment lower than its text line; BIcraft still
    draws it.
  - A list cut by `columnPanel.width` has no scroll bar, and `visual.bind` writes no
    `sortDefinition` on the start (a Gantt category's `Columns` values landed with G156).
- **Effort.** S.

### G156. Desktop interoperability, third pass (2026-12-04)

- **Status.** Open, mostly done 2026-12-04 and 2026-12-08. Differences between Power BI Desktop 2.160.1151.0
  (Store, French UI) and BIcraft's drawing, each reproduced on a minimal synthetic report opened
  in Desktop as a black box (Gantts, clustered and stacked bars, scatters, line and combo charts,
  page navigators).
- **Done (2026-12-04).**
  - The Gantt's category rows show its `Columns` fields evaluated for the category (the engine's
    `data.subtotals`), and its time line follows Desktop: the secondary unit on the upper row,
    no label in a unit under 34 px, labels cut not thinned, months without a year, 12 pt labels,
    15 px bars, 22 px rows ([formats/gantt.md](formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04)).
  - A clustered bar thinner than 12.3 px has no inside label ([formats/chart-labels.md](formats/chart-labels.md#inside-labels-of-clustered-bars-need-a-bar-12-px-thick)).
  - A scatter without a legend ignores a `dataPoint` fill set for its X or Y measure, takes
    `defaultColor`, draws vertical gridlines by the X axis' `gridlineShow`, and makes both axes
    nice as value axes; a line chart's axis is not widened to zero; signed formats write the
    plus sign on axis ticks; a combo's hidden secondary axis with its own range keeps the line's
    scale; top-right and top-centre legends are aligned so; a page navigator's button shape
    comes from the `default` state ([formats/pbir.md](formats/pbir.md#chart-specifics-page-types-interactions-mobile-layout)).
- **Done (2026-12-08).**
  - A stacked column's segment gets its inside label when it is at least the label's text box
    high: 1.3 times the font size when the labels' first font family is Segoe UI, 1.0 times
    otherwise (Desktop's default label font; other fonts take its rule, BIcraft's choice). The
    renderer reads the labels' `font_family`, which the snapshot already carried
    ([formats/chart-labels.md](formats/chart-labels.md#a-stacked-segment-needs-its-labels-text-box)).
  - A short value axis (two tick intervals) takes d3's error-threshold step, so lines from 40,
    45, 50 or 55 to 100 on a 300 × 170 px chart have ticks 50 and 100 as in Desktop, where
    BIcraft wrote 40 to 100 by 20 ([formats/pbir.md](formats/pbir.md#chart-specifics-page-types-interactions-mobile-layout)).
  - From the final check of the templates: a right-aligned legend draws every entry that fits
    whole (the supply chain ABC split lost its one-letter "C" to a room check,
    `charts::place_legend`); an inside column label keeps a 7 px margin, not 8, so the people
    template's two-digit labels fit its 20.2 px stacked columns as in Desktop (the margin is over
    6.4 px and at most 7.2 px, [formats/chart-labels.md](formats/chart-labels.md#inside-labels-keep-a-margin-to-the-columns-edges));
    a value is rounded once on its shortest decimal form, so the retail league table's
    371160.4999999999 € shows 371,160 as in Desktop, not 371,161 (`fmt::round_digits`,
    [render.md](render.md)).
- **Done (2026-12-08, Desktop 2.160.1233.0).** Four synthetic reports BIcraft wrote from its own
  invented data, opened in Desktop 2.160.1233.0 (Store, French UI; the Store updated it from
  2.160.1151.0) and captured with `oracles/render-oracle/capture.ps1`
  ([formats/chart-labels.md](formats/chart-labels.md#inside-labels-are-white-unless-a-colour-is-set-2026-12-08)
  and the sections after it):
  - Inside labels take the colour the visual or series sets, else white on every fill: Desktop
    drew automatic labels white on 40 fills from black to `#FFFF00` and `#FFFFFF`, and a visual's
    `#333333` on black; BIcraft's contrast rule picked ink on greens and light greys
    (`axes::inside_color`).
  - Analytics lines without `transparency` are drawn at 50 % (constant, average and maximum
    lines of bar, column and line charts; the light grey target line of the template check);
    `transparency` 0 is opaque (`LINE_TRANSPARENCY`, `charts::ref_values`).
  - A series' `lineStyles.showMarker` counts only when the visual has more than one line: the
    plant pareto's markers (one line, `metadata` selector) are not drawn by Desktop either
    (`axes::line_styles`).
  - Category labels break one by one: "Jul 25" stays on one line beside "Aug" over "25", as
    Desktop 2.160 drew it (Desktop 2.158 broke them alike; `axes::cat_labels`).
  - Value axes write thousands past 2,000 ("0K" … "2K" on a 2,500 axis), not from 10,000
    (`fmt::axis_fmt_units`, `axes::axis_unit`); line axes' ticks already matched Desktop's on
    seven ranges and heights.
  - The Gantt auto-scales to months from 45 px a month (years at 44.2, months at 46.0) and labels
    its partial first and last units, cut to the part shown ("ja…", "d…"), when a whole unit is
    wide enough ([formats/gantt.md](formats/gantt.md#what-desktop-2160-draws-black-box-2026-12-04)).
  - A constant line crossing a stacked segment's label does not hide it, front or back: the
    sales forecast's missing "43%" has another cause.
- **Done (2026-12-10, Desktop 2.160.1233.0).** The French energy template's "Coûts et carbone"
  page compared with Desktop as a black box, then two synthetic reports
  ([formats/chart-labels.md](formats/chart-labels.md#an-axis-with-a-set-start-ends-at-the-data-2026-12-10),
  [formats/tooltips.md](formats/tooltips.md)):
  - A value axis whose start (or end) is set ends at the data's highest value, not made nice:
    Desktop ended axes starting at 0 at 161, 151, 132, 109 and 677 (`axes::scale`).
  - A custom theme without a base theme sets the axis label sizes: Desktop drew its `*`
    `categoryAxis` and `valueAxis` sizes (9 and 8 pt in the template, 14 and 6 pt in a probe);
    under a base theme they stay ignored (`theme.rs`, `visual_format`).
  - Default tooltips: a line chart's point shows its category in bold, then every line's value
    with a dot in its colour; the box takes the report theme's `visualTooltip` background, label
    and value colours and size (white, `#333333`, 9 pt without one), square, with 16 px of
    padding (`hits::line_tip`, `crates/ui/src/data_tip.rs`). BIcraft showed the hovered line
    only, in the app's own tooltip style.
  - Not BIcraft's: the colours (an sRGB capture of Desktop drew the file's exact values; the
    screenshot's shift was the display's colour profile, [render.md](render.md)) and the font
    weight (the app draws the bundled Selawik, whose Semibold has slightly thicker stems than
    Segoe UI Semibold, and Selawik has no Semilight, so Segoe UI Semilight text falls to its
    Light; a render with system fonts uses Segoe UI).
- **Left.**
  - From the energy page (2026-12-10): a line chart's category points (12 months on 584 px:
    47.1 px apart in Desktop, the first about 20 px in; BIcraft 43.7 px with the column charts'
    outer padding, 32 px in; [formats/chart-labels.md](formats/chart-labels.md#category-points-of-a-line-chart-2026-12-10-not-yet-followed));
    the legend's "━" line glyph about 9 px narrower in BIcraft (a fallback font), which shifts a
    right-aligned legend's texts; chart baselines 3 to 4 px lower than Desktop's; a date
    category's tooltip head in Desktop's long date form.
  - Smaller: the Gantt's month names follow Desktop's UI language, its year lines, the bare
    names and left-aligned numbers of its implicit aggregations.
  - The sales forecast's "43%" (the "Best case" segment of the stacked `barChart` "Path to
    quota", left out by Desktop 2.160.1151.0): not the constant line (settled 2026-12-08), not the
    length or the colour. Settle: the template's visual itself in Desktop, one property changed
    per variant (`categoryAxis.innerPadding` 40, the subtitle bound to a measure, the series'
    label colours).
  - A negative bar's label: Desktop keeps it outside the bar's end and gives the value axis room
    for it, where BIcraft moves it inside its end (R50); Desktop's lower end (the value itself
    down to about −30, −100 from about −45 when the highest is 100) has no rule yet. Settle: more
    axes, other highest values and heights
    ([formats/chart-labels.md](formats/chart-labels.md#negative-bars-keep-their-label-outside-2026-12-08)).
  - Seen 2026-12-08, not yet compared further: a clustered column chart of ten measures in one
    category (640 × 350 px) drew its group about 127 px wide in Desktop and about 295 px in
    BIcraft; a combo's secondary axis from about 20 % to 100 % had ticks 50 % and 100 % in
    Desktop, 20 % to 100 % by 20 % in BIcraft.
- **Effort.** S.

### G163. The Linux AppImage (2026-12-16, issue #31)

- **Done (2026-12-16).** `cargo xtask dist` writes `bicraft-<version>-x86_64.AppImage` next to the
  Linux archive, from the same binaries and `packaging/linux/` files: an AppDir (`AppRun`, the
  menu entry, the icon, `usr/bin`, `usr/share` with the metainfo, the licences) packed as a
  gzip SquashFS image by the `backhand` crate behind AppImage's type 2 runtime `20251108`
  (pinned, SHA-256 checked, MIT), the same bytes from the same files. `AppRun` starts the
  desktop app, or the CLI when called as `bicraft-cli` or with `cli` first. The smoke test runs
  it with `--appimage-extract-and-run`; `SHA256SUMS`, the bill of materials and the release
  workflow include it ([desktop.md](desktop.md#the-appimage)).
- **Left.** Not run in a full Linux desktop session with FUSE; its window was opened under Xvfb
  on Ubuntu 26.04 only (G260). What the app says when a library or the graphics driver is missing goes to
  standard error, so a start from the menu shows nothing. No update information (`.upd_info`, zsync) and no signature. The runtime links
  libfuse (LGPL-2.1) statically: the release ships its licence file, which names the libraries,
  but not their licence texts nor a written offer of their sources; the maintainers to decide
  what the release must carry. The desktop app has no `--register` on Linux, so the menu entry
  comes from an AppImage integration tool or the archive's `install.sh`. x86_64 only (no arm64
  AppImage, as there is no arm64 Linux archive).
- **Effort.** S.

### G190. Right-click menus: the smaller items left (2026-12-18)

What G166 ([closed](history/gaps-done.md#g166-right-click-menus-2026-12-17-closed-2026-12-18))
left; the inventory is the table in
[desktop.md](desktop.md#right-click-menus-inventory-2026-12-17). Every item below runs an
existing engine command unless said otherwise.

- **Done (2026-12-18).**
  - Unhide all is one undo step: a table's (the Report view's Data pane, the Data view's header
    and Data pane, the Model view's diagram and Data pane) and a display folder's send one
    `model.set_properties` over the hidden columns, measures and hierarchies (`panes::unhide_call`),
    which now takes hierarchies too (`{table, hierarchy}`: hidden, description, display folder,
    through `hierarchy.set`), so one Undo hides them all again. A table's Unhide all now shows
    its hidden hierarchies too.
  - A display folder's New measure: the formula bar opens on a new measure and its ✓ sends
    `measure.add` with the folder (`formula::new_measure_in`, the bar's `folder`).
  - The Bookmarks pane's menu on a bookmark: Data, Display and Current page (check boxes,
    checked as the bookmark applies them) and All visuals / Selected visuals (radio buttons;
    Selected visuals targets the visuals selected on the canvas, greyed with the reason when
    none is), each one `bookmark.set`. `bookmark.set` with `visuals: null` now drops the target
    list (before, it wrote `applyOnlyToTargetVisuals` with an empty list).
  - Canvas, a table's or matrix's cells (branch `feat/g190-cell-copy`): the hit map records
    every cell it draws (`Hit::cell`: its row in the whole grid, its grid column, its text and
    its column's header), a table's grouping cells and a matrix's row and column headers too,
    so Copy value copies the text the cell shows wherever the right click lands. A cell
    selection (`cell_select.rs`, view state): a click selects a cell, Shift+click the cells
    from the first one to it (without sending a selection to the engine), Ctrl+click adds or
    removes one; with a cell focused from the keyboard (Ctrl+Right), Shift and the arrows extend
    it. The selected cells are outlined in the theme's `selection` token and named as selected
    cells in the accessibility tree; Ctrl+C and the menu's Copy selection (when several cells are
    selected; else it still copies the row right-clicked) copy them as tab-separated text, one
    line per row, an empty field for a cell a Ctrl selection leaves out, under the columns'
    headers when every row of the columns is selected (BIcraft's choice); the selection clears
    when the visual's data changes, on Escape or on a click outside the cells. Microsoft Learn
    (the table visual's page) documents Copy value as the cell's value without its formatting
    and Copy selection as the selected cells with their formatting, Ctrl+click selecting cells
    that do not touch; it does not say whether headers are copied.
  - Create function is tied to its query, as Power BI Desktop 2.161.851.0 (Store) writes it
    (2026-12-18, synthetic model; [formats/model-objects.md](formats/model-objects.md), *Create
    function*): `let Source = (…) => … in Source` with the `FunctionQueryBinding` mAttributes, a
    group named after the function holding it, its query and the parameters, and a Close &
    Apply that changes the query writes the function anew (`query.apply` `function_of`,
    `functions`; `crates/engine/src/query_function.rs`). The queries' order after a move, a
    step's description as `//` lines and a query's description were compared with Desktop's
    save and match.
- **Done (2026-12-19, branch `feat/g190-menus-left`).**
  - Copy value copies the cell's value without its formatting (`hits::GridCell::value`, from
    `fmt::plain_cell`: a number's shortest decimal with the model culture's separator, no
    grouping, currency, percent or unit; a date in ISO 8601; the rule in
    [desktop.md](desktop.md#right-click-menus-inventory-2026-12-17)); Copy selection keeps the
    text the cells show. A selection over rows scrolled past is copied whole: the renderer
    exports every body row it built from the data it drew (`PageImage::grids`,
    `hits::GridRows`), and Ctrl+C or Copy selection first reads the rows still missing
    (`visual.rows`, drawn off screen; `cell_select::answer`), at most 25 windows.
  - Display folders in the Data view's and the Model view's Data panes, with the Report view's
    menu (`crates/ui/src/folder_menu.rs`, through `object_menus::Extra::Folder`); a folder's New
    folder: a dialog asks for the name and the fields to put in it (those selected in the pane
    ticked), Create greyed with the reason until one is ticked, one `model.set_properties` (one
    undo step); Rename is a dialog in the Data and Model views. Move to folder is not in the
    inventory.
  - DAX query view's Data pane: every quick query is written by an engine command,
    `daxq.quick_query {kind}` (top rows, distinct values, evaluate measure, define measures,
    define with references) and `daxq.column_statistics` (a column's Column statistics, new),
    so the CLI and MCP write the same queries; the menu runs them and the query goes to a new
    tab and runs.
- **Done (2026-12-19, branch `feat/g190-manage-aggregations`).**
  - Manage aggregations: `table.set_aggregations {table, columns: [{column, summarization,
    base_table?, base_column?}], precedence?}` (`crates/engine/src/user_aggs.rs`) writes each
    column's `alternateOf` as TMSL and TMDL hold it (`baseColumn` `{table, column}`, or
    `baseTable` with `count` for Count table rows) and the table's `alternateSourcePrecedence`,
    hides the aggregation table as Desktop's Apply all does, raises the compatibility level to
    1460; one undo step. It refuses what Learn's "User-defined aggregations" lists as the
    dialog's validations: data types (Count and Count table rows on whole numbers only),
    chained aggregations both ways, duplicate entries, an Import detail table, and the
    aggregation table as its own detail table. Learn's combined example maps one aggregation
    table to two detail tables, so BIcraft does not limit it to one. Saving into an opened PBIX
    now writes `AlternateSourcePrecedence` (`crates/metadata/src/apply.rs`). The dialog
    (`crates/ui/src/aggs_dialog.rs`), on a table's menu in the Report, Data and Model views' Data
    panes and on the diagram: one row per column with Summarization, Detail table and Detail
    column, filled from the snapshot's `aggregation`, the precedence, Clear, Apply all (one
    command); a refusal stays in the dialog under the rows. Facts in
    [formats/model-objects.md](formats/model-objects.md#user-defined-aggregations-2026-12-19).
- **Done (2026-12-20, branch `feat/g190-aggregation-hits`).**
  - Visuals are answered from the aggregation tables
    ([formats/model-objects.md](formats/model-objects.md#aggregation-hits-2026-12-20), the rules
    from Learn's "User-defined aggregations" in our words; `crates/engine/src/preview_user_aggs.rs`,
    called before the DirectQuery path): each value of a visual (a measure that is one `SUM`,
    `MIN`, `MAX`, `COUNT`, `COUNTA`, `AVERAGE`, `DISTINCTCOUNT` or `COUNTROWS`, an implicit
    aggregation, the measures and aggregations its filters test) is read from the aggregation
    table of highest precedence that answers at the visual's grain: the columns it groups, sorts
    or filters by reached through regular many-to-one relationships (relationship-based) or
    mapped by Group by columns (GroupBy-based, read from the aggregation table, taken only when
    that table answers every value). AVERAGE is Sum over Count, DISTINCTCOUNT needs a Group by
    entry; a filter on another column misses. Learn decides each subquery alone, so values that
    hit and values that miss mix in a visual (the misses still go to the DirectQuery source).
    The visual's data and the Performance analyzer's query detail carry an `aggregations` note
    (tables that answered, each value's table or why it missed). Under View as roles the visual
    reads the detail table. Tests on the fake Snowflake source with an aggregation table built
    to hold the detail's sums (`preview_user_aggs_tests.rs`).
  - The phone layout's tables and matrices select cells as the canvas's do (the same
    `cell_select.rs`): click, Shift and Ctrl clicks, Ctrl+C; Copy value and Copy selection on the
    phone canvas's menu while it is edited, and on a menu of their own on a cell when a narrow
    window reads the phone layout; Shift and the arrows from the cell focused with Ctrl+Right on
    the edited phone canvas (before its arrows nudge the visual).
- **Left.**
  - Aggregations: `dax.evaluate` queries (the DAX query view) still read the detail table; View as
    roles read it too (Learn: roles filtering both tables keep the hits; not checked); a
    measure of several aggregations (`[Sales] - [Cost]`, Learn's subqueries) is not split.
    Whether Desktop accepts a Dual detail table, and Desktop's answers on these models, were not
    observed (BIcraft refuses Import only): Desktop 2.161.851.0 opens and saves a file with
    aggregations unchanged (2026-12-22), but asks for the detail table's server before it draws
    anything, so the answers need a reachable DirectQuery source.
  - Phone layout read on a narrow window: no visual is selected there, so Shift and the arrows
    have no focused cell to start from (clicks, Ctrl+C and the menu work).
  - Power Query: Paste reads the query's M only (BIcraft's Copy copies the M, not Desktop's
    copy of the query with its name), so the query pasted is named `Query1`, `Query2`…; what
    Desktop's Copy puts on the clipboard was not observed (the clipboard was not reachable in
    the 2026-12-18 session).
- **Effort.** S–M.

### G196. Highlight drawing: label units and axes (2026-12-18)

What G29's check of highlight drawing against Power BI Desktop 2.161.851.0 (Store, French UI) on
2026-12-18 left ([render.md](render.md#highlights-in-ribbon-charts-combo-lines-and-pies), corpus
`crates/engine/tests/desktop/highlights_g29.json`). Only the look differs; the values drawn are
Desktop's.

- **Done (2026-12-19).**
  - Pie labels: in auto display units, every label of a pie takes the unit of its largest slice
    (`fmt::fmt_label_in`, `parts::slice_text`), so a highlighted 200 and 10 of a pie whose
    largest slice is 2 201 read `0,2K` and `0,01K` as Desktop wrote them (BIcraft wrote `200` and
    `10`). A set display unit or precision, a percentage or scientific format keep their rules.
  - Ribbon chart value axis: under a Fluent 2 base theme, where the axis is drawn, its scale is a
    column chart's (`axes::scale`: the domain made nice with a fine step, the ticks with a coarser
    one), so the tallest column of 2 020 gets a last tick of 2K as Desktop drew it (BIcraft ended
    at 4K). The hidden axis of the classic look keeps its round-up (156K to 200K).
  - Test: `highlighted_ribbons_combo_lines_and_pie_labels_draw_as_desktop` compares the pie's
    whole labels and the ribbon's last tick (it compared the labels' shares only).
- **Secondary value axis (2026-12-19).** Desktop 2.161.851.0's secondary ticks read on 281
  combo axes of synthetic reports (98 line ranges, visuals 180 to 700 px tall) and 16 combos
  highlighted from a column chart (corpus `crates/engine/tests/desktop/combo_secondary_g196.json`,
  [render.md](render.md#secondary-value-axis)). `axes::secondary`, used by `line_chart`'s
  `right_ticks`: the data range made nice twice for 3.2 intervals (one value widened by a
  fifth), plots under 150 px ticked for 2 intervals with an end tick far from the data dropped,
  plots from 150 to 300 px ticked for 3.2 intervals, one notch coarser when an end tick is half
  a step from the data or the domain crosses zero in three steps. It matches 256 of the 261
  axes under 300 px and every highlighted one; the highlighted 2 to 3 and 1 to 4 now tick
  2 / 2,5 / 3 and 2 / 4 as Desktop drew them there. Test
  `combo_secondary_axes_tick_as_desktop_drew_them` (seen failing on the primary's rule first).
- **Left.**
  - G29's own combo (a whole-number month axis, highlighted from a scatter point): Desktop wrote
    ticks 2 and 3 for 2 to 3 and 0, 2 and 4 for 1 to 4, and its primary domain went from 0–3 000
    to 0–4 000 with the click; BIcraft writes 2 / 2,5 / 3 and 2 / 4 there. Settle: a combo on a
    continuous axis highlighted from a scatter chart, its plot height and primary ticks.
  - Plots of 300 px and more keep the primary's rule: Desktop ticked 2 to 9 by 1, 1 to 4 by 0,5
    and -0,4 to 0,9 by 0,2 on plots of 495 to 555 px, and its primary changed step there too.
  - Whole numbers 4 to 6 tick 4, 5, 6 where the same decimals tick by 0,5; one value of -3 gave
    -3,01 / -3 / -2,99; -0,45 to 0,95 on a 267 px plot took the domain -1 to 1 by 0,5.
- **Where.** `crates/render/src/charts.rs` (`line_chart`'s `right_ticks`), `crates/render/src/axes.rs`
  (`secondary`, `scale`).
- **Effort.** S.

### G227. Category labels turned 90° where Desktop turned them (2026-12-21)

Power BI Desktop 2.161.851.0 drew the text category labels of 240 px column charts (8 categories
of about 22 px, labels of five characters such as K0001) at 90°; BIcraft draws them at 45°
(docs/render.md, "What Desktop drew of overflowing visuals"). The labels are look only: the
categories and values are the same. BIcraft's Fluent 2 chart plots were also 6 to 9 px wider than Desktop's in
the same charts (Desktop's 300 px column chart had a 236 px plot), so near a boundary BIcraft may
show one category more before it scrolls.

- **Want.** The plot's margins compared with Desktop's (value axis labels, scroll bar, title) and
  aligned. BIcraft's label angle rule (`axes::cat_labels`: 90° when categories are narrower
  than two label heights) compared with Desktop's on categories of 15 to 60 px and labels of 3 to
  20 characters, and aligned where they differ.
- **Where.** `crates/render/src/axes.rs`, `crates/view/src/page.html`.
- **Effort.** S.

### G241. Standard deviations by group (2026-12-22)

- **Gap.** `STDEV.P` and its family over a column of many values scan the fact once per group, on one thread (4.9–5.1 s, about 0.2 s estimated).
- **Evidence.** Finding 10 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Effort.** M.

### G235. Running totals and the constant part of a filter (2026-12-22)

- **Gap.** The constant part of a `FILTER` condition (`MAX(Date)` in a running total) is evaluated on every row: 6–12 s by day, about 0.1 s once.
- **Evidence.** Finding 3 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** The parts of a `FILTER` condition that read no row are evaluated once, when first reached, and comparisons over a whole table use the columns' sorted values (`ALL('Date'[Date])` by day: 203–230 ms, 4.7–5.5 s before).
- **Done (2026-12-22, second step).** Running totals over `ALL('Date')` and `ALLSELECTED('Date')` share one scan after 16 different filters (0.12–0.18 s by day, 5.5–5.8 s without it).
- **Left.** Outer-row columns, `RELATED`, `ALLSELECTED` parts and nested `VAR` in a condition are still evaluated per row; distinct counts and medians over many values keep one scan per cell.
- **Effort.** S.

### G244. Editing a large Power Query step above a group by (2026-12-22)

- **Gap.** The session keeps the tables a preview evaluated whole when each fits a quarter of its
  128 MiB (G221). Over a large file the steps above a group by do not, so editing the group by, or a
  step just above it, and showing a step below reads the file again.
- **Evidence.** Measured on G221's 1,000,000-row query (a release run, BIcraft's own numbers, one
  Windows machine beside other builds, a prototype since removed): editing the step just above the
  group by, then showing the last step, takes 30.2–30.6 s, and 7.5–8.1 s when the step above the
  edit is kept. Kept as rows, one such table takes 146–287 MB, more than the whole budget. Kept as
  columns (4-byte codes and the distinct texts, 8 bytes a number or date) it would take 31–64 MB
  (estimated from its cells), so one or two fit. Keeping all 19 of them made the first preview 59 s
  instead of 32 s, about 1.4 s a table.
- **Since G248 (2026-12-22).** The steps run on columns, so evaluating them all again is what
  opening the editor takes, 0.63–0.88 s on that query, and a kept table holds the columns
  themselves (9 bytes a cell and the texts). What keeps the large ones out is the size counted for
  them, still that of a cell held as a value.
- **Want.** The last large table before a small one (the group by's input) kept as columns, within
  the same 128 MiB and without dropping the small tables below it; the kept result equal to the
  evaluated one. Steps far above the group by stay evaluated again: their tables would not all fit.
- **Where.** `crates/data/src/m/eval/reuse.rs` (`Kept`, `keep_table`, `keep_steps`).
- **Effort.** S.

### G248. Power Query steps evaluated row by row (2026-12-22)

- **Gap.** The M evaluator passed every row through every step one by one, each cell an M value:
  opening the editor on G221's 30-step query over a 1,000,000-row CSV file took 26 to 32 s, and a
  refresh of the query as long.
- **Profile before** (2026-12-22, release build, 200,000 rows, one Windows machine beside other
  builds, share of the evaluation's time; the timers are removed since). Three queries of
  `crates/data/examples/m_steps_bench.rs`: `steps`, G221's 30 steps; `wide`, 24 columns with a
  type change on each, a filter and a computed column; `merge`, two large tables joined, one side's
  columns expanded, then a group by.

  | Work | `steps` | `wide` | `merge` |
  |---|---:|---:|---:|
  | Copying rows between steps | 20 % | 7 % | 12–13 % |
  | Freeing the tables of the steps | 17–18 % | 9 % | 13 % |
  | `each` expressions | 14–16 % | 5 % | — |
  | The record made of each row | 9 % | 3 % | — |
  | Reading and decoding the CSV text | 7–8 % | 32 % | 11–13 % |
  | Typing cells | 7–8 % | 25 % | 17–19 % |
  | `AddColumn`, `TransformColumnTypes`, `TransformColumns`, `SelectRows` beside those | 12 % | 7 % | 3 % |
  | `NestedJoin` and the expand | 7–8 % | — | 26–31 % |
  | `Group` and its aggregations | 2–3 % | — | 11 % |
  | The result as typed columns | — | 10 % | — |

  Nearly half of `steps` was making, copying and freeing rows of M values, which no faster
  expression would have removed: columns shared between steps came first, compiled expressions on
  them second. After M, a refresh encodes the rows: under 1 % of its time for the 24 rows of
  `steps`, 3 % for its 884,444 rows before the group by, 10 % for `wide`, 13 % for `merge`
  ([benchmarks.md](benchmarks.md#power-query-steps-by-blocks-2026-12-22)).
- **Done (2026-12-22, branch `perf/g248-m-blocks`).** A table's rows are held as columns of small
  cells between steps (`crates/data/src/m/cols.rs`), the functions of a row made of fields,
  literals, operators, `if` and pure library functions are compiled once and run over blocks on the
  scan pool (`m/eval/blocks.rs`), and the common steps have a columnar form (`m/lib/columns.rs`):
  the CSV read, `PromoteHeaders`, `SelectRows`, `AddColumn`, `TransformColumns`,
  `TransformColumnTypes`, rename, remove, reorder, `ReplaceValue`, fill, `Sort`, `Distinct`,
  `Group`, `NestedJoin` and its expand. The row evaluator stays the reference and does every row or
  step the others cannot: [formats/data-sources.md](formats/data-sources.md), *Steps by blocks*.
  Same binary, row by row then by blocks, 3 runs each, 1,000,000 rows (same section): opening the editor
  29.9–42.5 s → 0.63–0.88 s, refreshing the query into a PBIX 30.8–39.1 s → 0.80–0.91 s.
  Tests, each seen failing with deliberate mistakes in the columnar form: the nine of
  `crates/data/src/m/tests_columns.rs`, among them 600 generated tables and queries in seven
  cultures evaluated both ways.
- **Done (2026-12-22, branch `perf/g248-columns-to-encoder`): from the columns to the file.**
  Encoding after M was 46 to 70 % of a refresh storing many rows or texts. The profile gave sort
  keys of texts made again at each comparison of the hierarchy's sort (most of `merge` and
  `names`), the columns of a table encoded one after the other, and a `CellValue` per cell. M's
  columns now go to the encoder as coded columns (`crates/data/src/m/coded.rs`), a table's columns
  are encoded several at once, and the keys are made once. Same binary, off then on, 3 runs each
  ([benchmarks.md](benchmarks.md#from-the-columns-to-the-file-2026-12-22)): 884,444 rows of
  11 columns 1.98–2.22 s → 1.30–1.36 s, `wide` 1.39–1.51 s → 0.62–0.72 s, `merge` 2.44–2.55 s →
  0.79–0.81 s, 1,000,000 distinct names 14.2 s or more → 6.3–6.4 s; the table files are the same
  byte for byte. Tests, each seen failing with a deliberate mistake:
  `columns_held_as_cells_are_loaded_as_codes`, `blocks_put_together_are_the_rows_pushed`,
  `sort_bytes_order_as_the_keys`, `members_are_in_the_order_of_compare_values`,
  `synthetic_pbix_large_tables`.
- **Done (2026-12-22, same branch): aggregations and row functions.** The usual aggregations of
  `Table.Group` are read off the groups' cells by the workers (`crates/data/src/m/lib/grouped.rs`),
  and row functions with `let`, `try … otherwise`, `is`, `as`, `List.Contains` of a known list and
  `[A]?` are compiled (`m/eval/blocks.rs`). A query of these over 1,000,000 rows and 200,000 groups:
  7.0–7.6 s → 0.35–0.42 s, same binary, 3 runs each
  ([benchmarks.md](benchmarks.md#aggregations-and-row-functions-2026-12-22)). Tests, against the row
  evaluator: `aggregations_of_every_kind_of_values_are_the_same`,
  `types_and_lists_compare_every_value_the_same`, `names_of_nested_lets_are_the_evaluators` and the
  generated queries, seen failing with 16 deliberate mistakes.
- **Done (2026-12-22, same branch): steps that reshape tables.** `Table.Combine`, unpivot, pivot,
  `SplitColumn`, `CombineColumns`, `ExpandRecordColumn`, `Table.Join` and the right, full and anti
  kinds of `NestedJoin` have a columnar form (`crates/data/src/m/lib/reshape.rs`,
  `columns.rs`). A query of these over 1,000,000 rows: 19.6–20.9 s → 2.1–2.4 s, same binary, 3 runs
  each ([benchmarks.md](benchmarks.md#steps-that-reshape-tables-2026-12-22)). Tests, against the row
  evaluator: `reshaped_tables_are_the_evaluators`, `keys_of_every_kind_sort_group_and_join_the_same`
  and the generated queries, seen failing with 17 deliberate mistakes.
- **Left** (the first measured, the others in the order expected):
  - A refresh of many distinct texts (1,000,000 names, 6.3–6.4 s) spends about 2.0 s writing the
    text dictionary, on one thread and with a buffer per text
    (`crates/vertipaq/src/encode/dictionary.rs`), 1.0 s reading back what was written to check it,
    and 0.5 s on the hierarchy (one profiled run).
  - Row functions with `try … catch`, a list or a record as a value, or a function of the query take
    the evaluator for every row; so do, for each group, the aggregations of an expression
    (`List.Sum(List.Transform(…))`) and those not named in
    [formats/data-sources.md](formats/data-sources.md), *Steps by blocks*.
  - Steps without a columnar form: local grouping, comparers that ignore case,
    `AggregateTableColumn`; `SplitColumn` by another splitter than a delimiter, several, positions or
    lengths; `CombineColumns` by another function than a delimiter's; a combine, an unpivot or an
    outer join that would put nulls or other rows into a column of nested tables.
  - Other sources (Excel, Parquet, databases, JSON) give rows of values, turned into columns by the
    first step that has a columnar form.
  - The session's kept step tables ([G244](#g244-editing-a-large-power-query-step-above-a-group-by-2026-12-22)).
- **Where.** `crates/data/src/m`.
- **Effort.** L (left: S).

### G253. Texts still listed in another order than the model's language (2026-12-22)

What G250 ([gaps-done.md](history/gaps-done.md#g250-sorting-by-the-models-language-2026-12-22-closed-2026-12-22))
left.

- **Gap.**
  - A model in en-US, or without a language, lists texts by the code points of their lower case
    (`école` after `z`) in the Data view, a column's list of values, and the legends, matrix
    columns, small multiples and slicers the renderer orders, where `ORDER BY` and a visual's own
    sort follow Desktop's order (`TextOrder::listed_key` keeps the two apart). Other languages
    use theirs everywhere.
  - The plain web page sorts by the browser's language (`cmpRaw` in `crates/view/src/page.html`),
    and the desktop app sorts the rows of a query's result it holds by lower case (`cmp_cells`
    in `crates/ui/src/data_view.rs`).
  - A visual calculation's matrix tells the values of its axes apart by ASCII case whatever the
    language (`V::key` in `crates/engine/src/preview_viscalc.rs`): in a tr-TR model `ILIK` and
    `ilik`, two values, take one place in it (`ROWNUMBER` gives both the same number).
  - Not observed in Desktop: whether `<` between two texts follows the model's language (BIcraft:
    yes) and whether `=` does (BIcraft: no, the same in every language, so `I` = `i` in a tr-TR
    model though `ı` sorts between them); how Desktop orders the letters of languages other than
    fr, tr, de, es, pl and en-GB in a visual (BIcraft: the order its PBIX writer stores, which the
    engine of Desktop 2.158 gave for each language's own letters).
- **Want.** One order for every list in en-US too, seen in Desktop's Data view and slicers first;
  the page and the app's query results by the model's language; the comparisons observed in a
  tr-TR and a fr-FR model.
- **Where.** `crates/collation/src/desktop.rs` (`TextOrder`), the files above.
- **Effort.** S.

### G233. Sorting the rows of large visuals (2026-12-22)

- **Gap.** Sorting the rows of a large table, matrix or slicer builds text sort keys again at every comparison, on one thread (a table of 2 M customers: 111–129 s; 14–21 s in a prototype).
- **Evidence.** Finding 1 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** Rows of visuals, `ORDER BY`, `SAMPLE`, `TOPNSKIP`, `SUBSTITUTEWITHINDEX`, the Data view's sort and a filter's value list sort by keys made at most twice, in blocks on the scan pool, in the same order (a table of 2 M customers: 10.9–13.8 s, 93–122 s before). A `SUMMARIZE` past 2,000,000 rows is refused from its columns' codes before its rows are read.
- **Done (2026-12-22, second step).** Ranks of a large text column are sorted by blocks in parallel, their keys never all held; `MIN`, `MAX`, `FIRSTNONBLANK`, `LASTNONBLANK` and a small `TOPN` no longer rank the whole column (`MIN` of 2,000,000 names: 0.5–0.6 s, 13.3–17.7 s before).
- **Left.** `MIN` or `MAX` of a text over some rows or by group still ranks the column. A `SUMMARIZE` within its limit still reads every row as values (62–74 s and 4.2 GB for 60,000 groups of 10 M sales).
- **Effort.** S.

### G240. Sets of customers (2026-12-22)

- **Gap.** Sets of customers (new, returning, best, `RANKX`) are tables of values, not dictionary codes: 4 s to over 40 s, or refused.
- **Evidence.** Finding 8 of the [engine review of December 2026](design-engine-review-2026-12.md): its workload, load, places in the code and risks. BIcraft's own numbers.
- **Want.** The change that finding describes, with results identical to today's (last digits of doubles only where the review says so), checked against the general path.
- **Done (2026-12-22).** New, returning and over-an-amount customers and `RANKX(ALL(…))` stay dictionary codes, with one scan for all customers (new customers by year: 1.0–5.8 s, 9.2–47 s before; by month 3.9–10.9 s, no answer in 600 s before).
- **Left.** `RANKX` over `ALLSELECTED`, and a per-customer `CALCULATE` with `KEEPFILTERS`, with other filters that read the row or over several columns, take the general path.
- **Effort.** L.

### G257. Interface languages (2026-12-22)

- **Gap.** About 3,700 phrases and 400 command names are written in the code in English and French (`Lang::t`). Power BI Desktop 2.161 ships its licence in 42 languages.
- **Want.** One catalogue file per language with the English as the key, a missing phrase shown in English and listed by a check, so that a translator needs no code. First German, Spanish, Brazilian Portuguese, Japanese and Simplified Chinese, translated from the meaning of the English and marked as not reviewed until a native speaker has; then Arabic and Hebrew with the window laid out from right to left, which Desktop does not offer.
- **Done (2026-12-22), the catalogue.** One file per language under `crates/ui/lang/` ([translating.md](translating.md)): 4,197 phrases with parameters by name, CLDR plural forms, a context where one English has two meanings, notes for the translator; the French file is written from the code, where English and French stay side by side. About 400 phrases that were glued from pieces are whole. `cargo xtask lang` collects the phrases and fills the files, and its `--check` is in the gate. The language is chosen on the start screen, in Options, by `--lang`, else from the system or the browser; one not reviewed says so with a link to its file. A pseudo-language (`--lang qps-ploc`) finds cut labels.
- **Done (2026-12-22), phrases another language could not order.** Sentences around boxes and lists are one phrase, cut at each control by `around!` (automatic saves, the relative date filter, the rules of conditional formatting and of value styles, incremental refresh); a filter card's condition, “Sum of” a field, and every number beside a word are one phrase with parameters or plural forms, so “1 rows” is now “1 row”; five English words with two meanings and one French (Square, Type, Fit, After and Before, Basic) have a context of their own, written after `##` in the French ([translating.md](translating.md#in-the-code)). `cargo xtask lang --check` refuses controls in another order, a context two French texts share and one that is not needed.
- **Done (2026-12-22), five languages.** German, Spanish, Brazilian Portuguese, Japanese and Simplified Chinese: the 4,209 phrases, each with a glossary of established terms and the public page of each. All are marked automatic until a native speaker has read them, the French too.
- **Left.** Native speakers' reviews. Cut labels are looked for on the ribbon, the File view, the Options pages and the Report view's panes, not yet in the other dialogs, the Model view and the Power Query editor. The window laid out from right to left. Eleven phrases are still the piece of a longer line (they start or end with a space: “ · hidden”, “ ({skipped} skipped)”), and some lines join whole phrases with a symbol (`·`, a line break). In forms, a list of operators is followed by its box (“is greater than”, then the number), and accessible names put a card, a section and a property side by side: both keep the order of the English. A phrase with several numbers (`{count} rows removed, {count2} rows added`) has one plural form. In English and French only: the names and words of the report templates (`bicraft_templates`), the descriptions of DAX and M functions, the words of BIcraft's own visuals' cards (`crates/engine/src/chart_pack/`), and the commands' long descriptions, which are English. In English only: the CLI, the MCP server, engine errors and check messages. Apart, by design: words inside visuals follow the phrase tables of `view.set_language` and [formats/locales.md](formats/locales.md), and the HTML viewer (`crates/view/src/page.html`) has its own English and French.
- **Effort.** L.

### G258. Letters of the interface's languages (2026-12-22)

- **Gap.** No Japanese, Chinese, Korean or Thai font is bundled: on a system, or behind a server, without one, the interface in such a language falls back to English and names in it show boxes (the status line says what to do).
- **Done (2026-12-22).** The letters the bundled fonts lack come from the system's fonts on the desktop and from the server's in the browser (G43), so Japanese and Chinese are offered (`FOUND_FONT`, `crates/ui/src/i18n.rs`). Arabic, Hebrew, Persian and Urdu files are not offered before their text is reordered (G254).
- **Want.** A bundled subset per script, under its licence, with the letters the catalogue file uses (a few hundred kB), so that the interface never needs a font from elsewhere; the container image with a font of these scripts, or its page saying how to add one.
- **Effort.** S.

### G259. The browser app is larger than its budget (2026-12-22)

- **Gap.** The browser downloaded 9.60 MB in gzip (28.46 MB) before the first page, over the 8 MB budget of [webui.md](webui.md#size); 9.26 MB in v0.11.1, 3.95 MB on 2026-10-29. Later loads revalidate and download nothing.
- **Done (2026-12-23).** 7.17 MB in gzip (20.87 MB). What each part weighs is in [webui.md](webui.md#what-each-part-weighs). The icon gallery, the templates' names and pictures and the interface's languages are loaded from the server when they are used (`crates/parts`, `crates/ui/src/parts.rs`), with a message and "Try again" when it cannot answer; of the fonts egui brings only Hack is left, the server sends the glyphs of the others (`FaceServer::with_last`); `bicraft-ui` is compiled for size. 7.30 MB (21.19 MB) later the same day, with the app as the viewer.
- **Left.** The new bundle opened in Firefox without a window, in English and in German, and its three views answered through the control channel; nobody looked at it, nor opened the two galleries in it. `wasm-opt` was not tried (not installed). The next largest parts most readers never use are the four Carlito faces (0.33 MB) and the 1:50m map (0.22 MB): the renderer reads them while it draws, so a page would have to be drawn again once they are here.
- **Where.** `apps/bicraft-web`, `crates/view/src/webui.rs`, `xtask/src/webui.rs`.
- **Effort.** S.

### G254. Text written from right to left is not reordered (2026-12-22)

Found while giving Hebrew and Arabic text a face (G43). The page renderer and egui shape each run of
one face with harfrust (letters join, a run is laid from right to left), then lay the runs of a
line from left to right. Observed 2026-12-22 on Windows with Segoe UI, before the first lot, in the order
of the glyphs from left to right:

| Text (logical order) | Expected | Report page | The app's own text |
|---|---|---|---|
| two Hebrew words, three Arabic words | the first word at the right | as expected | the first word at the left: each word is right, their order is reversed (the space comes from another face, which cuts the run) |
| a Hebrew or Arabic word, then `2026` | the number at the left | the number at the right | the number at the right |
| `Sales`, a Hebrew word, `2026` | `Sales`, the number, the word | `Sales`, the word, the number | `Sales`, the word, the number |

- **Done (2026-12-22).** Pages, images and PDF, and the app's labels, buttons, lists, menus and tooltips
  draw the expected order of the three rows, with brackets turned, numbers and Latin words kept, and
  wrapping and ellipsis cutting the text as it is read, by the Unicode bidirectional algorithm
  (`unicode-bidi` 0.3.18; `crates/render/src/bidi.rs`, `crates/ui/src/bidi.rs`;
  [render.md](render.md#text-written-from-right-to-left-2026-12-22),
  [webui.md](webui.md#text-written-from-right-to-left-2026-12-22)). The status line's warning is gone.
- **Left.**
  - Text boxes: egui 0.38.1 places the caret and the selection by counting one glyph a character, and gives a
    word written from right to left more glyphs than it has characters, so a caret beside such a word is
    already misplaced and reordering what is drawn would part it further. They keep egui's order. It
    needs the algorithm in egui, or a text box of BIcraft's own.
  - A label being selected with the pointer shows egui's order until the selection ends.
  - In a PDF such text is drawn in visual order without an `ActualText`: what a reader copies or
    reads aloud depends on the reader. Not checked.
  - Alignment, and a window or a report laid out from right to left, are G257 and G256.
- **Effort.** M for the text boxes.

### G261. Loads that still hold one cell per value (2026-12-23)

Found while making CSV and Parquet files load faster: the cost there was one `CellValue` of 24 bytes per
value and one text per row, not the reading. The same pattern remains in the sibling readers.

- **Gap.**
  - JSON (`crates/data/src/m/fastjson.rs`) and Excel (`fastexcel.rs`) convert each field into a
    `Vec<CellValue>`, on one thread but for the inflating of a worksheet.
  - Rows of a connector that does not decode into columns (`fastremote.rs`) do the same; those that do
    (`wire.rs`) already hand over packed columns.
  - `table.import {csv}` (`read_csv`, `crates/data/src/csv_fast.rs`) holds the whole text and a cell per field.
  - DuckDB and SQLite files (`crates/data/src/m/lib/duckdb.rs`, `lib/odbc.rs`) make an M value per
    cell, then a cell of it.
- **Want.** Columns filled as `crates/data/src/m/csvrows.rs` fills them (one machine number per row,
  texts as their distinct values and codes), with its in-place forms of numbers and dates where the source
  is text, and the same values, errors and limits. Each reader measured before it is changed.
- **Where.** The files above; `Column` in `csvrows.rs`, `Values` in `crates/data/src/chunk.rs`.
- **Effort.** M for each reader.

### G262. A large import waits for its widest column (2026-12-23)

Found once loading CSV and Parquet files no longer took most of an import.

- **Gap.** Building a PBIX from CSV files of 10 M rows takes 6.0–6.5 s on 4 threads
  ([benchmarks.md](benchmarks.md#a-csv-file-into-a-pbix-2026-12-23)); loading is about 1.2 s of it. Measured
  2026-12-23 on Linux, same rows:
  - `encode_ahead` (`crates/pbix/src/structural.rs`) takes the columns by groups of as many as hold in
    512 MiB, 3 at 10 M rows, and waits for each group's slowest: a column of 999,961 distinct whole
    numbers takes 0.7 s to encode, one of 11 takes 0.08 s.
  - Compressing the data model (124 MB) takes 0.9 s and checking it 0.2 s, after all the columns.
  - The saved file is then read back whole (0.8 s with writing it).
- **Want.** The next column started as soon as one ends, the largest first, within the same memory; each part
  measured before it is changed. The files stay the same byte for byte.
- **Where.** `encode_ahead`; `crates/vertipaq/src/encode/`; `crates/xpress9`.
- **Effort.** S for the order of the columns, M for the rest.

### G263. What the first answer from a large file still waits for (2026-12-23)

Found while making `file.open` keep the data compressed ([storage-engine.md](storage-engine.md#only-the-blocks-a-query-reads-2026-12-23)).

- **Gap.** A filtered sum over 10 M rows, from the file to the answer, on 4 cores of the Windows laptop
  ([benchmarks.md](benchmarks.md#from-a-file-to-the-first-answer-2026-12-23)). Measured by step while other
  sessions built (indicative):
  - The whole `DataModel` part is read from the package and its CRC-32 taken (24–32 ms), though the query
    needs a quarter of its blocks, then copied to be kept by the store (7–9 ms), which also makes the peak
    memory 37 MB higher than before.
  - The blocks of the directory and of the metadata: about 20 ms.
  - A query's columns are decoded one after the other, and each column's bytes copied twice, out of its
    blocks then into its packed words.
- **Want.** The blocks read from the package file when needed, as under a memory budget, with the CRC still
  checked before a save copies the part and an error, never other bytes, when the file changed; the
  columns of a query decoded together; one copy of their bytes.
- **Where.** `open_ranged` in `crates/engine/src/preview.rs`, `VertipaqStore::from_ranges` and
  `column_packed` in `preview_store.rs`, `RangedDataModel` in `crates/xpress9/src/dec_ranges.rs`,
  `crates/opc/src/parread.rs`.
- **Effort.** M.

### G267. A frame can wait for the allocator on Linux (2026-12-23)

Found while looking for what made one frame of the speed test take 35 ms.

- **Gap.** On Linux, while a large column chart waits for its rows, one frame can take 30–68 ms instead
  of 1–4 ms ([ui-perf.md](ui-perf.md#measured-on-2026-12-23-frames-since-0120)): 2 runs of 5 with 0.12.0, 4 of 5
  with main after it. Too few runs to say that it became more frequent. Not seen on Windows.
- **Known.** In such a frame of 44.9 ms the window's thread used 3.3 ms of processor time, never waited
  for a processor and was in `futex` for the rest, at the end of egui's pass. In another run a wait of
  8.7 ms was on the lock of one of glibc's arenas (its address, 0x30 into a 64 MB heap) while the render
  thread ran. That the long waits are on the same lock is inferred, not seen. With
  `glibc.malloc.mxfast=0` or a raised `trim_threshold` the column chart's slowest frame stayed under 10 ms,
  in two runs of each: a hint, not a proof.
- **Want.** The window's thread not to share an arena's lock with the threads that free pages and rows.
  To try: large results dropped on the thread that made them; another allocator (a new dependency, the
  maintainers' decision).
- **Where.** `crates/ui/src/pages.rs`, `crates/ui/src/source.rs`, `apps/bicraft-desktop`.
- **Also left.** Other dialogs copy their state each frame as the Power Query editor did (Get data, Enter
  data, translations and others); not measured.
- **Effort.** S to M.

### G270. A project's tables are loaded again in every session (2026-12-23)

Found while timing the opening of files ([ui-perf.md](ui-perf.md#starting-the-app)).

- **Gap.** A PBIP project with no `cache.abf` and no `.pbi/bicraft-data.bin` gets its rows by running its
  Power Query queries: with 1 M rows made by M, 8.4 s from the double click to the first page with data, nearly
  all of it the query. The window shows the pages at once and says which table is loading, but the
  next session loads the same rows again. Only `model.refresh` keeps them, in the project's folder, because
  the person asked for it.
- **Want.** The rows a session loaded read back by the next one while the query, its parameters and its
  sources are the same, with the same answers and errors, and no secret on disk.
- **Why not done with the rest.** The aggregation cache keeps data only when it has an identity
  ([storage-engine.md](storage-engine.md#kept-between-sessions-cratesenginesrcpreview_eval_aggs_diskrs-2026-12-01)):
  a table loaded from its partition has none, and is never kept. A query over files could be known
  by their paths, sizes and times; one over a database or the web cannot be known unchanged without
  asking it, and its rows would be on disk without the person having asked. What identifies a query's result,
  where its rows go and who may read them has to be decided first.
- **Where.** `Ctx::literal` in `crates/engine/src/preview.rs`, `preview_eval_aggs_disk.rs`,
  `crates/data/src/store.rs`.
- **Effort.** M once decided.

### G271. The window is there later than 200 ms (2026-12-23)

Found while timing the start of the app ([ui-perf.md](ui-perf.md#starting-the-app)).

- **Gap.** The start screen is drawn about half a second after the double click on Windows, against an aim of
  200 ms. Most of it is outside BIcraft's code, measured with a program that only opens a window:
  listing the graphics cards (each one's driver starts) 160–210 ms, opening the card 35–85 ms, compiling egui's two
  shaders 67–95 ms, the window and its first drawing 60–75 ms. They follow one another; the listing is
  done ahead since 2026-12-23. OpenGL started 130 ms sooner than Direct3D 12 before that, Vulkan no sooner;
  none reaches the aim.
- **Also.**
  - BIcraft's first frame takes about 55 ms longer to reach the screen than an empty one, not explained.
  - The viewer and the server (`crates/view`) still compute every page and check the file before they
    send the first one: `SnapshotLimits::shown_page_only` and `validate` are there for them too.
  - A page is drawn again when only the checks or another page's data came.
  - In a window already open, a small report's page has its data 150–190 ms after its opening, against an
    aim of 100: its first chart 22–35 ms, its texts bound to measures 40 ms, evaluated one after the
    other, and its picture 40 ms.
- **Want.** Something of the app on screen within 100 ms. Two ways: a first picture drawn by the processor in
  the window before the graphics card is ready (at about 75 ms in the same measures; it needs a crate that
  puts pixels in a window, its own event loop around eframe's, and a decision on what it shows), or egui's
  shaders kept compiled between two starts, when wgpu offers it for Direct3D 12.
- **Where.** `apps/bicraft-desktop/src/graphics.rs` and `main.rs`; `crates/view`.
- **Effort.** M for the first picture.
