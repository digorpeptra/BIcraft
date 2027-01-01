# Known gaps: open entries

The full entry of every open gap, moved unedited from `gaps.md` on 2026-11-25 and kept up to date
since. The one-line summary of each is in [gaps.md](gaps.md); closed entries are in
[history/gaps-done.md](history/gaps-done.md).

## P1

### G10. Large-model storage layouts have not been seen — fixed

- **What.** Visuals over a database read live (DirectQuery) give what the same rows give imported, by random comparisons on PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino and Db2 ([model-objects.md](formats/model-objects.md#the-same-rows-imported-g285-2026-12-24)). None was set beside Power BI Desktop over the same database.
- **Why it matters.** Imported tables were compared with Desktop; what Desktop does otherwise over a live source (a sum past 64 bits, a NaN, a limited relationship) is read from its documentation only.
- **Left.**
  - **Waits for Desktop.** One star schema in PostgreSQL, about twenty visuals: totals, a blank member, a filter on a measure, a top N, a median, a distinct count, two facts, a text key spelt two ways. The same question for other values and sources is in G548 and G612.
  - **An incremental refresh that counts rows twice.** `table.set_refresh_policy` checks that the query filters on `RangeStart` and `RangeEnd`, not how (`filters_on_range`, `crates/engine/src/refresh_policy.rs`). With `>=` and `<=`, a row at the first moment of a period is in two partitions. To see it fail: a policy by month over a row dated the first of a month at midnight, `model.refresh {apply_refresh_policy: true}`, then count the rows. It should refuse, or say which sign to change.
- **Where else.** What a visual still reads many rows for: G1096. Queries of `dax.evaluate`: G1005. Roles: G1152.
- **Priority.** P2: nothing is known to be wrong in the visuals.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g10-large-model-storage-layouts-have-not-been-seen--fixed).

## P2

### G652. A PBIX over whole-number keys far apart is refused or takes all the memory (2026-12-24)

- **What.** The many side of a relationship on whole numbers far apart (customer or order numbers of nine digits) is stored with a dictionary since 2026-12-24 (`far_apart`, `crates/vertipaq/src/encode/mod.rs`: largest id past 65,536 and four times the number of values). Before, such a file was refused or took all the memory.
- **Why it matters.** Such keys are ordinary. The form is one that Desktop's own files have, yet no file so written has been opened there.
- **Left.** Desktop opens it, shows the right figures by key, refreshes and saves it; and a table written again for a relationship drawn later too. From which spread its engine uses a dictionary can be read from the file it saves ([vertipaq.md](formats/vertipaq.md)).
- **Measured.** 1,000 keys up to 2 × 10^9: saved in 43 ms with 43 MB of memory.
- **Priority.** P2: a check.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g652-a-pbix-over-whole-number-keys-far-apart-is-refused-or-takes-all-the-memory-2026-12-24).

### G14. Report validation does not check everything

- **What.** `report.validate` says what a report binds wrongly; two forms were never seen in Desktop.
- **Why it matters.** A finding that Desktop does not share cries wolf; a fault it refuses and BIcraft does not say stops the author later.
- **Left, in Desktop.** With map visuals switched on: a `.pbix` with a map, a filled map and an Azure map, one wrong kind of field each. An error there: `report.validate` says an error; drawn: no finding ([roles](formats/visual-roles-bb.md)).
- **Left, with an account.** Desktop signed in, a report on a published model saved in the legacy format with one report measure, a description and a folder: read `config.modelExtensions`. `report_measure.add` refuses description and folder there until then (`crates/engine/src/report_measures.rs`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g14-report-validation-does-not-check-everything).

### G16. `metadata.sqlitedb` objects that are not mapped — mostly fixed

- **What.** What BIcraft does not know in `metadata.sqlitedb` is kept byte for byte; a code of a newer engine is said when the file is opened (`crates/metadata/src/unknown.rs`).
- **Why it matters.** A file with a row left behind, or one too few, may not load.
- **Left, in Desktop.** A synthetic `.pbix` with these objects, edited by `bicraft-cli`, opened, refreshed and saved: no message.
- **Left, with an account.** A Fabric workspace with a lakehouse table and a Direct Lake model, its file downloaded: the filled framing rows and the `location` of the parquet source, mapped from TOM and a synthetic test alone ([metadata-sqlitedb.md](formats/metadata-sqlitedb.md)).
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g16-metadatasqlitedb-objects-that-are-not-mapped--mostly-fixed).

### G21. The connectors, met by real servers and real accounts

- **What.** 82 connectors run ([each one, how it was tested and what it leaves out](dev/FEATURES.md#data-sources-and-connectors)). Met by a real source: PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino, Db2, Spark, Hive, Impala, OpenSearch, FHIR, HDFS, in containers; Databricks and Snowflake on one account each. Every other one answers a server we wrote from the public documents, whose misreadings are the connector's own: most first meetings with a real server showed a fault. Files and the M language are in other rows.
- **Why it matters.** Somebody who connects to their company's source should not be the first to do so.
- **Left, in BIcraft.**
  - **Four more in free containers** (Docker, `oracles/real-servers/`, one script each like `opensearch.sh`): Elasticsearch (`library/elasticsearch`), a directory (Samba as a domain controller, for `crates/ldap`), Azure Storage (`azure-storage/azurite`, MIT; blobs and tables, not Data Lake folders: to check; `BICRAFT_AZURE_STORAGE_ENCRYPT=0`), Delta Sharing (`deltaio/delta-sharing-server` over files of ours). What is read is what was written; random folded steps give what the rows give. Oracle Database Free and Exasol have their scripts and wait for the owner: G1307. S each.
  - **Large texts.** A table with a `CLOB` or `NCLOB` is refused until the column is removed: `crates/db2/src/types.rs`, `crates/oracle/src/types.rs`, `crates/hana/src/types.rs`. Db2 first, its community container answers; read them in pieces, bounded by the cell size. M.
  - **Snowflake by key pair.** `crates/snowflake/src/api.rs` takes a programmatic access token only; companies often give a service a key. A JWT signed RS256 with a private key read from a file, never shown. S.
  - **Words that are no longer true.** `crates/ui/src/get_data.rs` says that nested columns of a Parquet file are not read, that views of SQLite and DuckDB files other than `SELECT *` do not load, and that encrypted PDF files are not read. S.
- **Left, with an account** (a small synthetic table and a read-only account each; `source.sign_in` or `source.credentials`, `source.navigate`, `model.refresh`): Azure SQL with a Microsoft Entra sign-in first, then Fabric, Dataverse, BigQuery, Google Sheets and Analytics, Salesforce, Azure Data Explorer, Cosmos DB, Amazon S3, Athena and Redshift, Smartsheet, Business Central, and the others of the list. The web, OData and SharePoint are in G69.
- **Left, to see in Power BI Desktop.** The steps, types and error texts Desktop writes for the same sources. Recorded so far: PostgreSQL, SQL Server, Spark and Impala ([what was seen, and what stopped the others](formats/desktop-connectors.md#not-observed)). The queries of the Navigator are followed in G58.
- **Kept, by the maintainers' decision of 2026-12-31.** The connectors BIcraft does not have (Teradata, Sybase, Denodo, SAP BW, Azure DevOps and others) are written when a user asks for one. The rarer options, types and sign-ins of each connector are refused by name and listed under *Not done* on its own page of `formats/`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g21-bicraft-data-evaluates-literals-only-mostly-fixed-2026-10-14).

### G22. Patent and OSP coverage

- **What.** `[MS-XLDM]` and OPC are under the Open Specification Promise, for the parts that conform. XPress9 is in no open specification and its MIT licence names no patents; the maintainers' search found none on it.
- **Why it matters.** A risk for who redistributes BIcraft, which no code settles.
- **Left.**
  - Counsel reads the XPress9 question (the patent candidates of the private notes, the implied licence of MIT) and the Patent and Program Map entries.
  - The answer is said in `docs/dev/interoperability.md`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g22-patent-and-osp-coverage).

### G161. SQLite and DuckDB files: functions of views, the Navigator compared with Desktop

- **What.** Tables of SQLite and DuckDB files load without a driver ([sqlite.md](formats/sqlite.md), [duckdb.md](formats/duckdb.md)); their views and `Odbc.Query` run in BIcraft's own subset of SQL ([local-sql.md](formats/local-sql.md)), and what is outside it is refused by name, never run approximately. This row also holds what was left of G164.
- **Why it matters.** A view is often the table somebody prepared for the report; refused, it has to be written again in Power Query.
- **Left, in BIcraft.**
  - **The functions views use most.** None of these is in `crates/data/src/m/local_sql/funcs.rs`. DuckDB: `EXTRACT(… FROM …)` and `date_part`, `date_diff`, `left`, `right`, `split_part`, `median`, `regexp_matches` and `regexp_replace`, `list` and `unnest` last. SQLite: `julianday`, `printf`, `total`, `LIKE … ESCAPE`. `LIMIT a, b` for SQLite, `WITH RECURSIVE` for both (bounded). Each against the engine itself: rusqlite in the tests, answers of DuckDB's shell recorded as `localsql-answers*.json`. Start with the dates. M.
- **Left, to see in Power BI Desktop.** With an ODBC driver of SQLite, then DuckDB's: the levels and keys of the Navigator, that our query refreshes there, and what comes for nested values, `UUID`, `TIME`, `VARIANT` and a schema inside another (`outer.inner` here). Installing them needs the owner's yes.
- **Priority.** P3: tables load; views have Power Query as a way round.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g161-sqlite-database-files-as-a-data-source-2026-12-14-issue-22).

### G162. Embedding a report in another site (2026-12-16)

- **What.** A report embedded in another site, and a viewer for a server's readers, work and are tried in Chromium, Firefox and WebKitGTK, through the controller on three nodes of kind too ([embedding.md](dev/embedding.md)).
- **Why it matters.** Who reads by ear hears rows that the page does not show.
- **Left.**
  - **Collapsed matrix, in words.** `cells` (`crates/render/src/words.rs`) gives every row of the data, where the drawing leaves out those under a collapsed one. To see it: collapse a row of a matrix in a frame, read the hidden copy.
  - **A real screen reader** (NVDA, VoiceOver) on a frame: name, visuals, values, slicer items, messages, the focus of the canvas. None was tried.
  - **For the owner**: the page that waits for a sleeping workspace (`crates/controller/src/waiting.rs`) has some twenty lines of handwritten JavaScript; the rules name `boot.js` alone. A fragment reaches no server, so only a script can show the token.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g162-embedding-a-report-in-another-site-2026-12-16).

### G256. Right-to-left reports (2026-12-22)

- **What.** BIcraft draws a page from right to left (`page.set_direction`). Desktop has no such setting, so the option `report.turn_for_desktop`, off by default, writes the file turned, by visual type, and BIcraft turns it back when it reads it ([how](dev/right-to-left.md#stage-2-the-file-turned-for-desktop)). No file written so has been opened in Desktop.
- **Why it matters.** The record that says what was turned travels in the file: if Desktop dropped it, a report would come back turned, its tables' columns in the other order.
- **Left, in Desktop**, with a report of every visual type, a bookmark that keeps a sort, and a phone layout:
  1. it opens without an error and is drawn as the save's list says;
  2. saved there, with a page and a visual copied, it comes back in BIcraft as the author had it, and turned once;
  3. then [what was not tried](formats/reading-direction.md#not-tried): a record cut in several ids, `growToFit`, several fields in a table's sort, the opposite sort on stacked columns, areas and combos, dates, categories that scroll.
- **Kept.** A setting that a bookmark takes away, or that a rule or a measure gives, is not turned: every save names it (`not_turned`).
- **Where.** `crates/engine/src/turn_rules.rs`, `turn.rs`, `turn_left.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g256-right-to-left-reports-2026-12-22).

### G274. BIcraft's visuals read from right to left (2026-12-23)

Readers of Arabic, Hebrew, Persian and Urdu expect a chart's axis, legend and lists to start at the
right. Power BI Desktop's built-in visuals turn only in part; what they cannot do, BIcraft's own do.

- **Done** (2026-12-23, branch `claude/g274-rtl-visuals`,
  [community-visuals.md](dev/community-visuals.md#reading-direction)). One setting in the shared Style card of the
  fourteen visuals, **Reading direction**: Left to right (the default, drawn as before), Right to left,
  Follow the language. A finished layout is mirrored once, in the shared runtime
  (`crates/engine/src/visual_runtime/direction.ts`) and in the renderer (`crates/render/src/direction.rs`);
  hit zones and the Left and Right keys follow, texts keep their letters in order, a gauge's dial stays
  clockwise.
- **Left.**
  - Nothing here has been opened in Power BI Desktop: the visuals turned, the drop-down in the format
    pane, `host.locale` of an Arabic or Hebrew Desktop, Arabic shaping in the texts.
  - A text starting with a sign whose first letter is Arabic or Hebrew has its sign at the right of the
    digits in the visuals' TypeScript (Power BI); BIcraft's renderer keeps it at the left since 2026-12-24. S.
- **Done (2026-12-31), branch `claude/words-and-keyboard`.** In the app the Left and Right keys follow a visual turned by its own setting, in the points of a
  chart as in its lists. The Sync slicers pane and its commands take BIcraft's list slicer beside Power BI's, in one group if asked.
- **Done, second step** (2026-12-23, branch `claude/g274-rtl-replacements`,
  [formats/table-pack.md](formats/table-pack.md)). BIcraft Card (one value, or a card per field or per item), BIcraft
  List slicer (a list or buttons, a search box) and BIcraft Matrix (expanded and collapsed rows, subtotals,
  headers in place), for what Power BI's built-in ones cannot turn. In BIcraft the slicer follows the engine's
  slicer rules and the matrix its matrix rules.
- **Left of the second step.**
  - Only Power BI Desktop can settle, from the public documentation alone: whether the filter's target is right
    for a renamed column, a date or a date hierarchy's level, and how dates and blanks go through
    `applyJsonFilter` and come back in `jsonFilters`; the order of a matrix row's `values` and
    `levelSourceIndex` with several values, and which nodes have `isCollapsed` and `canBeExpanded`; expanding through a
    second selection manager beside the runtime's; the text box's focus inside the visual's frame; the default
    title over the three.
  - In BIcraft's app the three read the rows the snapshot gives (30,000 since 2026-12-24, 1,000 before; the drawing
    says when there are more), where the built-in ones read further as they scroll (`crates/ui/src/visual_rows.rs`, `visual_rows::by_rows`). M.
  - The app's search box opens the list of values with its search rather than taking the text in place, and the
    matrix's widths are set in the Format pane, not dragged. S each.
  - Matrix: stepped rows only, no switch by level, no sorting by a click on a header, no icons or colours by rule. M. (Done 2026-12-31, branch `claude/our-visuals-tell`: a width for the columns of each
    value, the values on rows, a measure's colour on the card. A measure's dynamic format string is read since before.)
  - Found on the way, not fixed: the visuals' `formatNumber` (`visual_runtime/format.ts`) and the renderer write
    a number differently under a date format (`yyyy`: `1899` against `yyyy`) and, from 1e21 on, under
    `0.0E`; the three write numbers of 1e15 and more as `1.00E+300` to stay alike.
- **Effort.** S for what the setting lacks, M for what the second step lacks.

### G285. Every fast path gives the general evaluator's answer (2026-12-23)

- **Gap.** The engine gained many fast paths since 0.12, each tested against the evaluator on tame data. A
  wrong number is the worst defect BIcraft can have, and nothing compared all of them on data made to
  break their assumptions.
- **Done (2026-12-23).** Three random comparisons in the engine
  ([storage-engine.md](history/storage-engine.md#every-fast-path-against-the-general-evaluator-preview_eval_same_testsrs-2026-12-23-g285))
  and two in the loaders (`crates/data/src/m/tests_same.rs`), a few seconds in the gate and longer
  runs at night ([ci.md](history/ci.md)). The differences they found, each fixed with a named test seen failing:
  - **Two whole-number keys with one double were one key** (`Key::of`): a product and its neighbour of
    19 digits each showed the sales of both. Every path was wrong but the distinct values of an opened
    file, which gave the difference away.
  - **`RANKX(ALL(T), CALCULATE([M], FILTER(Sales, …)))`** ranked among values kept without the filters on
    the ranked columns, which the filter argument reads (`Engine::ranks_by_outer`). The general
    evaluator is right: filter arguments are evaluated before the context transition
    ([CALCULATE](https://learn.microsoft.com/dax/calculate-function-dax)).
  - **A visual grouped by a one-to-one partner, under a filter on the other table**, lost the rows
    of the products without a partner, though its total counted them; `SUMMARIZECOLUMNS` had them.
    Its combinations were narrowed by filters of other tables (`Narrowed` in `preview_eval.rs`).
  - **A sum of doubles past the largest one** was NaN instead of infinity (`compensated`,
    `crates/scan`).
  - **A Parquet column a type step makes `type any`** got its type from each row group: whole numbers
    beside fractions, or a first group of blanks that made a column of dates text.
  - **A damaged Parquet file** was refused in other words by the packed reader (a text length past its
    page, two columns of one name).
- **Done (2026-12-23, second lot,** branch `claude/g285-more-comparisons`**).** The same tests over models with
  many-to-many relationships, calculation groups (two, several items at once) and roles (one or two, filters on
  one to four tables, security both ways, the same session read with and without them); visuals drawn as
  matrices with their subtotals and as charts, with top N and measure filters and items with no data, the
  row-by-row evaluator as one more way; a continuous axis' points from the codes, from the evaluated rows and
  once written; JSON and Excel files in `tests_same.rs`. Found and fixed, each with a named test seen failing:
  - **A sheet with a cell right of its header after row 65,536** failed to refresh when the model has that
    cell's column: the rows already handed over lacked it (`fastexcel.rs`, `load_m_coded`).
  - **A blank row the roles hide** still grouped facts in a line chart's points read from the codes and in the
    row-by-row evaluator (`Eval::reach_column`): sales of no product under a blank legend that no other visual
    shows.
  - **"Show items with no data" listed identifiers of 17 to 19 digits twice**, once with their value and once
    blank (`add_items_with_no_data`): the evaluation gives them as doubles (G286).
  - **Past its 100,000 items, the same option left the first ones in the visual**, under a note saying that they
    could not be listed.
  - **The blank group several roles hide** (sales whose key matches no product) was in `SUMMARIZECOLUMNS` with a
    value, as Desktop gives it (`tests/dax_rls`), and left out of `TOPN` over that grouping and of every visual:
    their rows did not add up to their total (`Engine::listing`). Here the points from the codes were right and the
    general evaluator wrong.
- **Done (2026-12-23, a review of the evaluator's changes since 0.13.0,** branch `claude/review-evaluator`**).** Read
  as a whole once the day's lots were merged; most of what it found is two lots that each worked and did not
  together. Each was confirmed by a run first, and has a named test seen failing (the time of a check was measured):
  - **A sum of more than 128 operands** (the flat node of G317) was not looked into by the conditions read once
    and the tables iterated in the cells (G238): `SUMX(Cat, [M])` where `[M]` is such a sum around
    `CALCULATE([Units], ALL(Cat[Key]))` was 2,172,870 instead of 46, and a condition's variable in one was refused as
    unknown (`inside`, `preview_eval_once.rs`).
  - **`VAR m = CALCULATE(…, ALLSELECTED('Date')) RETURN 'Date'[Date] <= m`** in a `FILTER` restored what is around the
    `FILTER`, not its rows as the same expression in place does: 20 days instead of 14 (`Engine::for_rows`).
  - **Whole numbers past 2^53 iterated in the cells** (`SUMX(VALUES(Prod[Id]), [Units])` by name) were added as
    doubles (`over_node`).
  - **A column of the query's own table with the name of a measure**, read by a measure of the query or added by a
    `COLUMN`, was the measure: 8,691,480 instead of 20 (`heed_measure_names`).
  - **"Show items with no data"** listed an identifier of 17 to 19 digits twice beside a short one: a correction for
    doubles the evaluation no longer gives (G286) made one of it. The correction is gone.
  - **A visual calculation of more than 128 operands** kept as whole a number that a decimal operand makes decimal,
    and lost the type of its variables; those of a query's table with a visual shape (G318) did not know its whole-number
    columns, so that `RUNNINGSUM([n])` past 2^53 lost its last digits where a visual keeps them (`shaped_table`).
  - **Whether a few cells are computed at once** followed every path between measures that use one another many
    times, outside the time allowed: eight measures of thirty uses each did not end (`iterates_values`).
  - **Checking a query of 8,000 columns of its own tables** took 3.7 s, by copies of the list of columns for each one;
    now 0.3 s (`crates/dax/src/query.rs`; a debug build with optimisation 1).
  - The comparison itself: `SWITCH` was no longer drawn (two lots had numbered its case), long sums, such variables and
    such measures were not; all are now.
- **Done (2026-12-24, DirectQuery,** branch `claude/directquery-compared`**).** The same random models written into
  PostgreSQL 16.16 and MariaDB 10.11.14, and every query and visual asked of the tables in DirectQuery (some of them Dual
  or imported) and of the same tables imported ([model-objects.md](formats/model-objects.md#the-same-rows-imported-g285-2026-12-24),
  `preview_eval_dq_same_tests.rs`); a smaller run against the fake PostgreSQL server is in the gate. Found and fixed, each
  with a named test seen failing:
  - **A visual over DirectQuery tables ignored the roles**, under View as and under a server's model roles, when it did
    not need every column of the tables: it was evaluated on a state that did not have them (`isolated`, `compute_under`
    in `preview_dq.rs`). `dax.evaluate` and visuals reading every column kept them. Such a visual now reads every column.
  - **A sort by an implicit average or count** answered from the source's groups was lost: the field had become a
    hidden measure and the sort still named the column.
  - **An implicit minimum, maximum or sum of a relationship's own column** (the latest `Sales[Date]` by
    `Calendar[Year]`) showed the number the copy of the model gives the calendar's row: 1899-12-31.
  - **A filter on a value that a blank passes** (`[Units] <= 4`) dropped the products without a sale, which no group
    holds. A table of columns alone leaves them out again since
    [G355](history/gaps-done.md#g355-a-measure-filter-that-a-blank-passes-2026-12-23-closed-2026-12-28), imported or not, unless it shows the items with no data.
  - **`MIN` of a column that holds NaN**, and a condition on one in an iterator: PostgreSQL places NaN after every
    number. The maximum is asked too, and the rows are read when it is NaN.
  - **A whole-number sum past 64 bits on MySQL and MariaDB** was the largest whole number, without an error: the rows
    are read.
  - **A whole number past 2^53 written in an iterator** was sent as a double, without its last digit.
  - **A Currency past its range in a condition of an iterator** (`FILTER(Sales, Sales[Qty] * Sales[Amount] > 0)`) or in a value
    that `COUNTX` counts is an error of DAX's; the source's decimals went past it and gave a number. Such rows are
    counted, and the rows are read.
  - **A filter sent to the source dropped the rows that give a table its blank row**: `COUNTROWS(VALUES(Cal[Year]))` under a
    filter on the sales missed the blank year of the sales of an unknown day. Where a value may show that row, the filter is
    sent only when the keys at the source leave none (`no_blank_row`, `preview_dq_others.rs`).
  - **"Show items with no data"** lost the items without a sale when the groups joined their table.
  - **A column alone under a top N filter** listed a blank product for sales of no product.
- **Differences kept, not defects.** Sums of doubles added in another order differ in their last digits (the
  tests draw numbers whose sums are exact); when values of several columns do not convert, the
  packed load may name another of them, the first of its block.
- **Done (2026-12-23, second step).** The shapes of G239, G234, G235, G240 and G233 above are drawn
  too (conditions made of measures or of a value of each cell, functions and texts of a row, running
  distinct counts, a `CALCULATE` for each product with filters of its own, inline and in a measure,
  `SUMMARIZE` with expressions): 31 deliberate mistakes were planted, one at a time: 7 fail the
  short run of the gate, 4 more a run of 1,500 queries, and the named tests of these paths the
  others, `rare_rows_answer_as_the_general_evaluator` among them.
- **Done (2026-12-24, four speed lots on one tree,** branch `claude/merge-speed-lots`**).** The same comparisons
  at 2,400 cases from other seeds found one wrong answer of the lots, fixed with a named test
  (`numbered_cells_are_no_codes_of_a_grouping_column`): where a grouping has far more cells than rows, each row
  holds the number of its cell, and a total kept by date or an aggregation of the report took these numbers
  for the codes of the first column. The sums of products of a cell (`SUMX(Sales, Sales[Qty] * 2)` by date and
  product, after a chart by date) were another cell's, or blank (`Lut::numbers_rows`).
- **Done (2026-12-28, branch `claude/seams`).** The same questions with every cut of the loops and every choice of a way drawn at random, in the plan by blocks and in the engine as it is: [G919](#g919-bounds-of-the-parallel-loops-and-of-the-scans-that-no-random-comparison-of-the-engine-crosses-2026-12-27).
- **Left.**
  - DirectQuery: what the comparison does not reach is in
    [G548](history/gaps-done.md#g548-directquery-against-the-same-rows-imported-what-is-left-2026-12-24-closed-2027-01-01).
  - Not in the comparison: memory limits, database loads, visuals other than tables, slicers,
    matrices and line, area, column and bar charts. Each has its own differential test.
  - `dax.clear_cache` empties the session's own state, not those of roles (`SecuredStates`): a query under View
    as is not cold after it. The comparison drops them itself.
  - A measure filter that a blank passes (`[Units] <= 4`): [G355](history/gaps-done.md#g355-a-measure-filter-that-a-blank-passes-2026-12-23-closed-2026-12-28).
  - Corrected 2026-12-26: `MINX` or `MAXX` of a true or false expression over a table's rows, refused by the evaluator
    (`cannot work with values of type Boolean`, as Desktop does), was answered by the grouped paths
    (`Engine::weighted`). Test: `the_least_of_true_and_false_is_refused_on_every_path`.
  - Settled 2026-12-28 by Desktop, which lists no blank row there
    ([G778](history/gaps-done.md#g778-what-desktop-shows-of-a-partners-blank-member-under-a-measure-filter-2026-12-24-closed-2026-12-28)): a visual of columns alone, filtered by a column of the one-to-one partner and by a measure, showed the blank row of its table by the row-by-row evaluator and not by the general one, which answers first: a
    slicer of `Info[Grade]` with `Prod[Name]` in "AB" and `[Units]` over 1, for a product that `Info` does not
    know. With `[Units]` in the visual both show it.
    Found 2026-12-24 by
    `every_way_to_a_visuals_rows_gives_the_same_windows` from `BICRAFT_FUZZ_SEED=770115`, the same on the tree before the lots of that day. Test: `a_measure_filter_alone_lists_no_blank_member_of_a_partner`.
  - To check in Desktop: a sum past the largest
    double; two keys of 19 digits with one double.
- **Effort.** S to M each.

### G286. Whole numbers past 2^53 are doubles in queries (2026-12-23)

- **What.** Whole numbers past 2^53 (identifiers of 17 to 19 digits) stay whole in queries, filters, visuals, exports and saves ([dax-functions.md](formats/dax-functions.md)). Five rules are not in the public pages; today's answer was chosen.
- **Why it matters.** Two identifiers that share the nearest decimal number may be taken for one.
- **Left, for Desktop** (each other answer changes one rule of `crates/engine/src/preview_whole.rs`).
  - A whole sum or product past 64 bits: here the nearest decimal number.
  - `Prod[Id] = 1234567890123456782.0`, also true of …781 here; the same in `TREATAS` and relationships.
  - The text of more than 15 digits: `[Id] & ""` and `FORMAT([Id], "0")`, all the digits here.
  - `"1234567890123456782" + 0`: a decimal number here.
  - `IF([SB] = [SB], [SP], 1) + (-1234567890123456779)`, `[SP]` decimal: whole in a visual calculation, decimal in the measure of the same text (`calculations_on_whole_numbers_are_the_measures_in_dax`, seed 620240021).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23).

### G610. Sorts and conditional formats by a visual calculation (2026-12-24)

- **What.** A visual sorted by a visual calculation, or whose cells are coloured by one, is drawn so when its file says it; `visual.set_sort` and `visual.conditional` take the model's fields only, so nobody can ask for it in BIcraft, and a rule for the whole visual (its title, its background) by a calculation is not read.
- **Why it matters.** Sorting a table by its running total is an ordinary wish.
- **Left.** In Desktop, a table by month with `RUNNINGSUM`: sort by it, colour a column by it, bind the title to it, save as PBIP. Read `sortDefinition` and `objects` in `visual.json`. Supposed now: the calculation's own expression in `sortDefinition`, a `SelectRef` to its `queryRef` for a rule (`viscalc::Split::full`, `dress_calculated` in `crates/engine/src/preview.rs`). Then both commands, and the rules of a whole visual: half a day.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g610-sorts-and-conditional-formats-by-a-visual-calculation-2026-12-24).

### G479. What a PBIX with edits refuses or leaves stale at its save (2026-12-23)

- **What.** A save of a PBIX takes the edits the file can hold, writes again what they touch, and computes again what they make stale (`crates/engine/src/recalc.rs`, `crates/pbix/src/structural.rs`; [metadata-sqlitedb.md](formats/metadata-sqlitedb.md#rows-written-for-new-values-of-a-kept-column)). Random edits are compared with the same model refreshed whole (`crates/engine/tests/files/edits_with_data_tests.rs`).
- **Why it matters.** A file changed by BIcraft must open in Power BI Desktop; only our own reader has read these forms.
- **Left.**
  - **To check in Power BI Desktop**, one file each, opened, asked and refreshed there:
    - a file whose language changed (`model.set {culture}`: every stored text is written again in the new order);
    - a column whose data has a second version (a source column given another type: `DataVersion` 2, files named `2.…`);
    - a DirectQuery table stored without rows, also one added to a file Desktop wrote;
    - a table given new rows whose dates have automatic date tables (`Variation` rows).
  - **Here, small**: a column of a calculated table keeps the type it was declared with when the column it comes from takes another (`conform` in `calculated_data`, `crates/engine/src/refresh.rs`), where the engine infers it again. To see it: `T2 = SELECTCOLUMNS(T, "x", T[x])`, then `T[x]` from text to whole number; `T2[x]` stays a text and `SUM(T2[x])` fails. Follow the source where the column says `isDataTypeInferred`.
- **Refused, with the reason.** A named collation, a culture without a known identifier, `defaultMode`; a new import table whose source BIcraft cannot run; a table of a published model (composite) and Direct Lake.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g479-what-a-pbix-with-edits-refuses-or-leaves-stale-at-its-save-2026-12-23).

## P3

### G29. Viewer interactivity — first lot done, aligned on the interaction oracle

- **What.** A reader clicks, slices, highlights, drills and applies bookmarks as in Power BI Desktop ([interaction-oracle.md](dev/interaction-oracle.md)). Two things are left.
- **Why it matters.** A slicer by year and month is common, and its months are out of reach.
- **Left.**
  - **A slicer of several fields.** The renderer lists the values of the first field, each with an arrow that no click opens (`list` in `crates/render/src/slicers.rs`, test `hierarchy_slicer_shows_parents_with_chevrons`), and `view.interact` chooses by the first column alone (`slicer_field` in `crates/engine/src/interact.rs`).
    To do: open and close an item, draw the levels under it, choose a member by its path, a parent ticked in part, in the app, the browser and the phone's sheet (G1281 asks for the same second level). The stored filter is a list of tuples, which the evaluator already reads. To see it: a slicer with Year and Month, click the arrow.
  - **For Desktop**: the `highlight` of a bookmark taken after a click on a matrix row header, and after Ctrl+click on cells of two measures. Ours are written by `crates/engine/src/interact_highlight.rs`.
- **Known.** Bookmarks are written in schema 2.1.0: 2.2.0 and 2.3.0 were not published on 2026-12-31, and `cargo xtask schema-watch` tells when they are. Bookmarks of 2.3.0 are read.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g29-viewer-interactivity--first-lot-done-aligned-on-the-interaction-oracle).

### G438. A save and a refresh hold the whole DataModel (2026-12-23)

- **What.** A save, a calculated column and a refresh read what they need of the stored model by ranges, copy what did not change as compressed, hold one table's rows at a time and put the rest in a temporary file ([pbix-package.md](formats/pbix-package.md#writes-that-do-not-hold-the-backup-bicraft_pbixmetadata_save-g438-2026-12-24)).
- **Why it matters.** A large report must be saved and refreshed on an ordinary computer: 100 M rows with texts are saved under the default limit of a machine of 16 GB.
- **Left.**
  - **Calculated tables are still made a value at a time**, for a project and for a `.pbix`: the result of the evaluator (`EvalTable`) becomes one `CellValue` a cell (`calculated_data`, `crates/engine/src/refresh.rs`; `gather`, `crates/engine/src/pbix_struct.rs`), then is encoded. Give their columns as codes, as loaded tables have. To see it: `T = SELECTCOLUMNS(Sales, …)` of five columns over 10 M rows under `BICRAFT_MEMORY_LIMIT`, beside the same table loaded. M. Not measured.
  - **To check in Power BI Desktop**: since 2027-01-01 files that follow a table given rows of another size keep their compressed blocks, copied to their new place (`StoredBytes::moved`, `crates/xpress9/src/enc_reuse.rs`; [xpress9.md](formats/xpress9.md)). Only BIcraft read such a file. Take a `.pbix` Desktop wrote of two tables, add rows to the first, `model.refresh`, save, open and refresh it there.
- **Kept.** The rows of one table are held whole while it loads, and the unique end of a relationship, a level of a user hierarchy and a column another is sorted by until the write.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23).

### G33. Key influencers visual — placeholder and opt-in estimate (2026-11-04)

- **What.** Power BI computes `keyDriversVisual` with models that are not public. BIcraft draws its outline, and on request an estimate of its own, marked as such ([how it is worked out](dev/key-influencers.md), [for users](analyze-point.md#the-key-influencers-visual)).
- **Why it matters.** An amount, a price or a customer's total is often the field that explains, and has more than 20,000 values as soon as the table is large.
- **Left.**
  - A query of the estimate gives 20,000 rows at most (`FIELD_ROWS`, `crates/engine/src/preview_key_influencers.rs`): a numeric column with more distinct values, and a measure read for each row of a larger table, are not analysed; `notes` says so.
    To see it: 30,000 rows with a decimal column of distinct values in Explain by. A number is cut into bins of equal counts anyway, so its rows can be binned as they stream, or the limit raised for numbers within the time a visual has. The joint cells of the segments keep their own limit.
  - In Desktop: the place of the rows and bubbles, the rings of the counts and what a click draws, which copy one capture ([key-influencers-bb.md](formats/key-influencers-bb.md)). Look only.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g33-key-influencers-visual--placeholder-and-opt-in-estimate-2026-11-04).

### G34. Decomposition trees — first lot done

- **What.** BIcraft draws a decomposition tree as Desktop 2.161 does on 33 recorded trees and seven wide ones ([decomposition-tree-bb.md](formats/decomposition-tree-bb.md)), and cuts a tree wider than its visual at the right edge, with arrows of its own to go sideways.
- **Left.** A visual 400 px wide, five Explain by fields, two levels open: click + until the tree is wider than the visual. The view moves: `decomp_expand` moves the reader's view after it (`crates/engine/src/preview_decomp.rs`, `crates/render/src/decomp.rs`). Nothing moves: nothing to do.
- **Priority.** P3: BIcraft's arrows reach every level already.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g34-decomposition-trees--first-lot-done).

### G42. Report metadata as fields (last refresh, INFO functions) — done, not measured in Desktop

- **What.** The `INFO` functions of the model's metadata are evaluated with the documented columns and refused where the pages refuse them ([dax-functions.md](formats/dax-functions.md#info-functions)). G19 is joined to this entry.
- **Why it matters.** A report documented with `INFO.VIEW.MEASURES()` should list the same rows and words in both programs.
- **Left.**
  - Run the probes of `tools/info-oracle/probes.json` by its `README.md`: places (measure, column, table, role, query), columns and types in order, and the texts of `DataType`, `StorageMode`, `Type`, `State` and `Relationship`.
  - The rowsets `INFO.CALENDARS`, `.CALENDARCOLUMNGROUPS`, `.CALENDARCOLUMNREFERENCES`, `.DATACOVERAGEDEFINITIONS`, `.EXCLUDEDARTIFACTS` and `.USERDEFINEDFUNCTIONS`: refused by the edition asked (`PROBE_DEVIATIONS`, `crates/dax/tests/oracle/signatures.rs`); their columns from another edition, a workspace's for instance.
  - A PBIX with the Refresh info table (`table.add_refresh_info`) opened and refreshed there.
- **Elsewhere.** The 26 `INFO` functions not evaluated are in G442.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g42-report-metadata-as-fields-last-refresh-info-functions--done-not-measured-in-desktop).

### G43. Report text glyphs — mostly fixed

- **What.** The app's pages use the fonts in the program alone, so the window and the browser agree. Segoe UI's stand-in, Selawik, has its widths but only Latin letters; Greek, Cyrillic and Vietnamese ones come from Noto Sans, whose widths differ ([fonts](dev/render.md#fonts)).
- **Why it matters.** In those languages a title can be cut or broken here and not in Desktop, or the reverse.
- **Left.** Measure: a table of Greek, Russian and Vietnamese labels in Segoe UI, 9 to 20 pt; the width of each in Desktop beside `bicraft-cli render --no-system-fonts`. Large: narrow the face as `DIN_STAND_IN` does for DIN (`crates/render/src/fonts.rs`). Small: close. Arial, Times New Roman, Courier New, Cambria, Georgia and Calibri have stand-ins of their own widths, these letters included where the font has them.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g43-report-text-glyphs--mostly-fixed).

### G47. Editing interactions by hand (M11.15) — done

- **What.** *Edit interactions* and the report's default interaction are written from the published schema. Two cases were never read from Desktop.
- **Why it matters.** With another rule for the default, a click would filter other visuals there than here.
- **Left, for Desktop.**
  1. A report with `defaultFilterActionIsDataFilter` on: click a column and read the other visuals, a line, a card, a table, one with its own rule. The interaction corpus has no such state ([interaction-oracle.md](dev/interaction-oracle.md)).
  2. Interactions set while a group is selected: what `visualInteractions` names. BIcraft writes one rule for each visual of the group.
- **Where.** `crates/engine/src/interact.rs`, `report.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g47-editing-interactions-by-hand-m1115--done).

### G45. Editing DAX in a formula bar (M11.14) — done

- **What.** The formula bar edits measures, columns and calculated tables as Desktop's does. A calculated table's new formula gives its columns anew (`partition.set`): those that stay keep their place and properties, new ones come last.
- **Why it matters.** A table opened in both programs could list its columns in two orders, and two columns of one name could be told apart by two rules. Visuals go by name, so no figure changes.
- **Left, for Desktop.** A calculated table `SELECTCOLUMNS` of three columns, one put in front, one removed, then a table whose formula gives two columns of one name: the order and names it saves.
- **Where.** `crates/engine/src/partition.rs`; test `a_calculated_tables_new_expression_gives_its_columns`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g45-editing-dax-in-a-formula-bar-m1114--done).

### G318. Queries with a visual shape (2026-12-23)

- **What.** Queries with a visual shape are checked and evaluated, and agree with the recorded ones ([visual-calculations.md](formats/visual-calculations.md#queries-with-a-visual-shape-2026-12-23)). What the page does not say is refused, each with its reason (`crates/engine/src/preview_viscalc_shape.rs`).
- **Why it matters.** Somebody who copies the query of a visual with visual calculations out of Desktop may be refused here.
- **Left.**
  - Copy from Performance analyzer the queries of a matrix and of a chart with visual calculations, sorted by a measure, by a column off the axis, with ties: run them here.
  - Refused here: an `ORDER BY` of a column the axis does not group by; with a calculation, ties between two members, two rows for the same members, a `GROUP` or `ORDER BY` column written with a table name, a query variable in a calculation.
  - Accepted without a recording: a `GROUP` without `TOTAL`, an `ORDER BY` in another order than the groups.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g318-queries-with-a-visual-shape-2026-12-23).

### G41. Editing a visual's fields by hand (M11.12, M11.13) — done

- **What.** The Filters pane writes every kind of card Desktop has ([pbir.md](formats/pbir.md)). Only the relative date "last N days, today included" was compared with a file Desktop saved; the others come from the published schema.
- **Why it matters.** A relative date read otherwise by one of the two programs filters other days, and the figures differ without a word.
- **Left, for Desktop.** On a date column, save and read: last, this and next N days, weeks, calendar weeks, months and years, with and without today; relative minutes and hours; a card added and left empty (`type`); a card with *Require single selection*; a level without `filterSortOrder` (read as A to Z).
  Then open BIcraft's own file with the same cards and compare the days kept.
- **Where.** `crates/engine/src/filter_relative.rs`, `filter_edit.rs`.
- **Kept.** The Filters pane draws its font family with the app's own face; a visual's fields without a card are sorted among the others by name.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g41-editing-a-visuals-fields-by-hand-m1112-m1113--done).

### G51. Reader drill, drillthrough and report-page tooltips (M11.19) — done, documented not measured

- **What.** Drill, a matrix's expansion, drillthrough, Back and report-page tooltips agree with Desktop 2.160 and 2.161 on a recorded corpus ([drill-desktop.md](formats/drill-desktop.md), `interact_drill_desktop_tests.rs`). Three things are BIcraft's reading of the documentation.
- **Why it matters.** A drillthrough that carries other filters shows other figures.
- **Left.**
  - **In BIcraft.** After Collapse > All, the `expansionStates` that `view.keep_drill` writes lists the top level only; Desktop lists both, collapsed, with `root: {}`. The matrix shows the same. `keep_drill_writes_what_desktop_saved` passes over this case (`matrix_collapse_all`): take the exception out to see it fail. `crates/engine/src/interact_drill.rs`, "The `expansionStates` entry". S.
  - **In the service.** Drillthrough to another report: which filters the page opened has, how it is found by name. A summarized field: what it passes (`interact_cross.rs`).
  - **In Desktop.** Drill down, next level and expand on a chart with a legend; a matrix of three levels; the flags saved by Collapse > Entire level; `drillFilterOtherVisuals` of a button or shape added while the report's setting is on.
- **Kept.** The reader's drill is not written in the file unless asked (Keep drill state); the value of a drillthrough page is not either. A right click on a matrix's column header has no Columns entries: its header's "Drill on" has them.
- **Priority.** P2: the usual gestures were compared and agree.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g51-reader-drill-drillthrough-and-report-page-tooltips-m1119--done-documented-not-measured).

### G48. Canvas editing (M11.16) — done

- **What.** What becomes of a visual copied and pasted in Desktop when a bookmark names it, or when it is a slicer of a sync group; and Paste while Lock objects is on.
- **Why it matters.** A pasted slicer that stays in its group, or leaves it, filters other pages otherwise than its author expects.
- **Left.** Microsoft's pages say nothing of it. On 2026-12-18 Desktop's Paste stayed greyed: the session that drove it had no Windows clipboard, so it takes a person, or a session that has one. Snapping, guides and the other effects of Lock objects were compared that day and are the same ([desktop.md](history/desktop.md)).
- **Where.** `crates/engine/src/canvas_edit.rs` (`visual.paste`), `crates/engine/src/slicer_sync.rs`.
- **Priority.** P3: nothing is known to be wrong.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g48-canvas-editing-m1116--done).

### G50. PBIX refresh from local sources (M11.18) — done, opened in Desktop up to 10 M rows a table

- **What.** `model.refresh` on an open PBIX runs its queries and writes the new rows into the file ([datamodel-fresh.md](formats/datamodel-fresh.md)); every step goes a part at a time and the rows read are said everywhere, the browser included. Two things remain.
- **Why it matters.** Moving a report from a test server to the real one is an everyday gesture, and a file refreshed with many rows must open in Desktop.
- **Left.**
  - **Another database in a PBIX with rows.** `reload_pbix` (`crates/engine/src/sources.rs`) loads the tables again when they read files, and refuses a database, a new parameter and a table of several partitions, in words that send to Power BI Desktop for the refresh. A changed parameter value is already taken, and its tables are said to hold older rows until a refresh (`asked_otherwise`, `read_otherwise` in `crates/engine/src/newest_rows.rs`): the same would do here. The test that holds the refusal is `a_pbix_with_data_is_refused_but_previewed`. The sentence of [the guide](guide/sources-env.md#limits) goes with it. M.
  - **In Power BI Desktop**: a table of 20 million rows made by `bicraft-cli refresh` (a build of that size opens, and refreshes up to 1.2 million rows do).
- **Kept.** The coded columns of a table stay in memory until they are written, and one that does not fit is refused: G506.
- **Priority.** P2: what is refused is told, with a way round.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g50-pbix-refresh-from-local-sources-m1118--done-opened-in-desktop-up-to-10-m-rows-a-table).

### G53. Export to PDF and of a visual's data (M11.21) — done, PDF/UA and PDF/A checked by veraPDF on synthetic files

- **What.** `visual.export_data` with `kind: "underlying"` groups what it reads: a row for each distinct combination of the exported columns, since a model has no row key (`flatten` and `export_rows`, `crates/engine/src/preview.rs`; [the rules](formats/export-data.md)).
- **Why it matters.** Two sales equal in every visible column are one line in the file: its sum is lower than the visual's, without a word.
- **Left.**
  - Tell it, or write each row. To see it fail: a table of two equal rows, a card of their sum, the report's setting *Summarized and underlying data*, `visual.export_data {kind: "underlying"}`: one row, `total_rows` 1, no warning.
    The least is a warning in the answer and in the Export data window with the number of rows left out (the count of the table's rows under the same filters, beside the rows written), and a line in [images and PDF](images-and-pdf.md).
    Writing each row, when all the columns added come from one table, waits for the answer below.
  - In the Power BI service, which alone exports underlying data: the same two rows, *Export data*, *Underlying data*. One row in the file: the warning is enough. Two: each is to be written. The same workbook tells the words of its Applied filters row. It is also point 10 of G1042.
- **Ruled out.** A switch per visual: Desktop has none, and hiding *More options* stops no export (decided on 2026-12-31, [limits](limits.md#left-out-on-purpose)).
- **Where.** `crates/engine/src/export_data.rs`, `crates/engine/src/preview.rs`, `crates/ui/src/export_dialog.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g53-export-to-pdf-and-of-a-visuals-data-m1121--done-pdfua-and-pdfa-checked-by-verapdf-on-synthetic-files).

### G54. Format visual pane in the sidebar (M11.22) — done, Desktop's shapes of the newer fx unchecked

- **What.** Conditional colours that BIcraft writes and draws from the public schemas, and that no file saved by Desktop has confirmed.
- **Why it matters.** If Desktop keeps one of them elsewhere, a report made in BIcraft opens there without that colour, or a KPI is green where it should be red.
- **Left** (one file in Desktop answers all).
  - **A KPI's direction.** BIcraft reads `Negative` or `Low is good` from each object that may hold it, and writes `Positive` or `Negative` in `goals` (`crates/engine/src/visual_conditional.rs`).
  - **A KPI exactly at its goal**, with a Neutral colour set: BIcraft draws it in Neutral; seen in Desktop without one only (it took Good).
  - **Colours that are one for the whole visual** (axis, legend, title, border, gauge, KPI), written in the object's entry without a selector ([pbir.md](formats/pbir.md)).
  - **The button slicer.** The engine takes its elements by `{object, property}`; the dialog does not offer them, as it is not known whether each button takes the colour of its own item, nor where that is written.
- **Seen in Desktop on 2026-12-01.** Rules by percent, written as Desktop does since; a gradient whose maximum is a percent draws nothing there, which `visual.conditional` says.
- **Where.** `crates/engine/src/visual_conditional.rs`, `crates/render/src/bodies.rs`, `crates/ui/src/conditional_dialog.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g54-format-visual-pane-in-the-sidebar-m1122--done-desktops-shapes-of-the-newer-fx-unchecked).

### G49. Data view, query preview and See records (M11.17) — done

- **What.** See records lists the rows behind a figure, under its filters. One condition cannot be told to them: one on a measure that also reads a column the records' table does not reach through its relationships, or on a visual grouped by such columns. It is named in `not_applied`, written out.
- **Why it matters.** The rows shown can then be more than those the figure is made of. It is said, but the reader has to notice.
- **Left.**
  1. Apply it as the visual does: the points the condition keeps, worked out by the plan over the visual's own groups, then the rows of those points (`measure_arg`, `crates/engine/src/preview_records.rs`, whose two refusals end with "cannot reach through RELATED"). For a visual grouped only by columns out of reach, the check must be on the point clicked, not on any of their values. M.
  2. *For Desktop*: the rows it shows for a filter over two tables without a relationship; for a card whose measure filter fails (none here); whether the rows of a detail rows expression follow the visual's filters (they do here).
- **Where.** `crates/engine/src/preview_records.rs`, `see_records.rs`; tests `a_condition_not_applied_is_named`, `a_measure_filter_follows_a_relationship_both_ways`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g49-data-view-query-preview-and-see-records-m1117--done).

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
    function action (Fabric user data functions: out of scope); the old HTML page
    draws no state at all and will not: it is removed in 0.17.0 ([G1030](#g1030-what-the-docs-say-of-the-program-read-against-it-what-is-left-2026-12-28)); exports have
    no pointer, so they draw the default and disabled states only; an icon's placement above, below or custom, its size and margins are drawn since 2027-01-01; a fill image is not cut to a tile shape; no command writes fill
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
    since 2026-11-20 (turned by `rotation.textAngle` since 2027-01-01); the legacy JS viewer still draws
    every shape as a rectangle.
  - The editor lays the text out with the app's bundled faces (the page uses the run's family),
    one alignment for the whole box only when every paragraph shares it, list markers as an
    indent; Desktop's editor has its own font list and paragraph spacing.
  - Images: BMP is not read; WebP is stored with a warning (Desktop's dialog does not offer it);
    the browser takes images from the workspace's files (no upload from the page itself).
  - Desktop's insertion positions are not reproduced (new items are centred on the page).
- **Effort.** S–M for what is left (lots 8 and 10, on which it waited, landed).

### G55. Bookmarks and Sync slicers panes (M11.24, M11.25) — done, button effects and a drilled matrix unchecked

- **What.** Bookmarks, navigators and groups of slicers work in the editor and for readers ([pbir.md](formats/pbir.md), *Bookmarks*). Some of their stored shapes come from the published schema, not from a file Desktop saved.
- **Why it matters.** A bookmark made in one program is to give the same page in the other.
- **Left.**
  1. *For Desktop*: a matrix drilled into one member; a slicer with nothing selected (`remove` of `general.filter`, inferred); focus mode and spotlight (`singleVisual.display.mode`); a slicer that joins a group with Fields on, which BIcraft aligns at the next change only (`slicer_sync.rs`).
  2. *In BIcraft*: a slicer's own search (`selfFilter`) is not captured nor restored: its list comes back whole, the values selected are right (`capture_slicer`, `interact_bookmark.rs`). S.
- **Known.** BIcraft writes bookmark schema 2.1.0; 2.2.0 and 2.3.0, which Desktop uses, were not published on 2026-12-14. An option it does not know is kept.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g55-bookmarks-and-sync-slicers-panes-m1124-m1125--done-button-effects-and-a-drilled-matrix-unchecked).

### G56. Analytics beyond reference lines (2026-11-18)

- **What.** The Analytics pane writes reference lines, error bars, forecasts, ratio lines, symmetry shading and anomaly detection, and the renderer draws them. Forecasts, anomalies and their explanations are BIcraft's own estimate, and say so. What is not drawn is told in the pane, in every language ([render.md](dev/render.md)).
- **Why it matters.** An option that Desktop saves under another shape is not drawn, or is lost on opening there.
- **Left**, each in a file saved by Desktop:
  - Error bars: `errorRange` by percentage and symmetrical (no public source gives their shape); which label and tooltip format is the default; whether a relative bound is added to the value; where the bar of a stacked segment stands (BIcraft: at the top of its segment).
  - Forecast: its shape, and where it starts after "Ignore the last".
  - A constant X line: how it names a date or a category.
  - Anomaly detection: the `transform` of the sensitivity and the selector.
- **Where.** `crates/engine/src/preview_analytics.rs`, `crates/render/src/forecast.rs`, `anomaly.rs`, `limits.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g56-analytics-beyond-reference-lines-2026-11-18).

### G58. Get data and the Navigator (2026-11-18)

- **What.** Get data has an entry for every connector BIcraft runs, each with its Navigator, preview and load ([data-sources.md](formats/data-sources.md#navigator-get-data)). Its step names may stay BIcraft's own; the query has to open and refresh in Desktop.
- **Why it matters.** Somebody opens in Desktop a file made here and presses Transform data.
- **Left.**
  - A PBIP with one query for each kind of file (Excel, CSV, JSON, XML, PDF, folder), made by `source.navigate` then `source.load`: each opens in Desktop's editor without an error, the gear opens each step; the same sources loaded by Desktop itself, its text beside ours.
  - Databases, as [desktop-connectors.md](formats/desktop-connectors.md) did with BIcraft's test servers: Db2, Informix, MySQL, Vertica, Starburst and Redshift were tried and Desktop's own driver did not connect.
- **Elsewhere.** The online entries with a real sign-in: G21.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g58-get-data-and-the-navigator-2026-11-18).

### G61. Model explorer and calculation groups in the Model view (2026-11-18)

- **What.** The Model view's diagram, explorer and relationship window write what the documentation and the files read so far say ([diagram-layout.md](formats/diagram-layout.md)). Three points are BIcraft's guess.
- **Why it matters.** A diagram arranged in BIcraft could open empty or overlapped in Desktop.
- **Left, for Desktop.**
  1. A `diagramLayout.json` with two tabs, neither or both named "All tables"; a card without `nodeLineageTag` or `size`; the height of 300 BIcraft writes.
  2. The relationship window over two columns that repeat values: many to many with one or both directions, and whether *active* is greyed when the path would be ambiguous. Whether a Dual table can assume referential integrity.
- **Kept.** Deleting a relationship asks nothing, one Undo brings it back; a PBIX whose cards only moved has its model's description written again, with the same content.
- **Where.** `crates/engine/src/diagram_layout.rs`, `relationship_review.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g61-model-explorer-and-calculation-groups-in-the-model-view-2026-11-18).

### G63. Report settings left (2026-11-18)

- **What.** Every report setting of the public schema is read, written and shown, and those that mean something outside the service are followed ([pbir.md](formats/pbir.md), "Report settings"). A setting absent from the file has an assumed value, marked *inferred* there.
- **Why it matters.** A box may be shown ticked here and not in Desktop.
- **Left, for Desktop**: the value of each setting in a report whose `report.json` has no `settings`.
- **Where.** `crates/engine/src/report_settings.rs`.
- **Decided (2026-12-31).** A reader does not change a visual's type or fields for themselves ([limits.md](limits.md#left-out-on-purpose)).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g63-report-settings-left-2026-11-18).

### G64. Field and what-if parameters left (2026-11-18)

- **What.** What-if and field parameters are made, drawn and saved as Desktop's own ([parameters.md](formats/parameters.md)); two stored forms were never seen in a file of Desktop's.
- **Why it matters.** In the older report layout a chart could show fixed columns where its author expects it to follow the slicer.
- **Left.**
  - **Legacy layout.** The writer puts the parameter's fields as ordinary projections and no mark of the parameter, since no key for it was seen; BIcraft finds the link again on reading (`field_param_queries::adopt_legacy`). Open such a PBIX in Desktop and use the slicer. If the chart does not follow: say it at the save, or offer PBIR.
  - **A hierarchy inside a field parameter.** Make one in Desktop over a date hierarchy, bind it to a chart, save as PBIP, read the table's TMDL and `visual.json`; then `crates/engine/src/parameters.rs` and `field_param_queries.rs`.
- **Kept.** The value box of a what-if slicer refuses a number between two steps, and says why.
- **Priority.** P3: PBIR files, the usual ones, are right and were seen.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g64-field-and-what-if-parameters-left-2026-11-18).

### G65. View as roles left (2026-11-18)

- **What.** View as and a server's model roles answer as Microsoft's engine on 510 questions of 510 (`rls_oracle_matches_the_engine`, `crates/engine/tests/dax_rls`). Three points have no such question.
- **Why it matters.** Under two roles at once, a figure could differ from Power BI's.
- **Left.**
  - **The hidden blank row in a filter argument.** BIcraft lists it in every table expression inside a filter argument (a measure there that reads `VALUES` of the table sees it). Ask, under two roles that filter the products, with sales whose product is unknown: `EVALUATE ROW("n", CALCULATE([Units], FILTER(ALL(Prod[Id]), COUNTROWS(VALUES(Prod[Id])) > 0)))`. And the same row reached through a chain of several many-to-one relationships.
  - **The default role editor**: the DAX it writes for each condition, with And and Or (`crates/ui/src/role_filter.rs`).
  - **Objects hidden by two roles**: what the union hides, and the words of the message.
- **Kept.** In M text that the parser cannot settle, a hidden name found as a whole word takes the text out: too much is hidden, never too little. A reader outside View as and a server's roles has no user name.
- **Where.** `crates/engine/src/preview_eval_rls.rs`, `preview_rls.rs`, `role_metadata.rs`.
- **Priority.** P2: a figure under roles.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g65-view-as-roles-left-2026-11-18).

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
- **Done (2027-01-01, lot `checks-that-say`).** Of the two evaluations of a cross-highlighted visual, the second says that it is the part
  highlighted (`cause: "highlight"`).
- **Left.** The pane was not run in a live browser (wasm32 check only): that needs
  `cargo xtask webui` to build the page, `bicraft-cli view FILE --ui egui` and a browser driven
  through the control channel (`bicraft-cli ui --view …`) to start a recording, interact and read
  `render_ms` back. The copy-query text is BIcraft's, not compared with Desktop's; a condition
  mixing columns and measures is not applied by BIcraft and not written; when the evaluator
  falls back without its filters (an unsupported filter) the text still holds them; a
  snapshot whose drawing is skipped (a newer one drawn first) leaves its visuals without a
  render time.
- **Effort.** S.

### G67. Power Query editor left (2026-11-18)

- **What.** The Power Query editor has every window, and each was tried on tables drawn at random and read back by its gear (`every_window_is_tried_on_tables_drawn_at_random_and_read_back`). Two things are missing in it, and a few are to be seen in Power BI Desktop.
- **Why it matters.** Somebody who prepares data goes to the M text for what a window does not offer.
- **Left, in BIcraft.**
  - **Conditional column: a column as the result, or as the value compared.** `Rule` in `crates/data/src/m/transform_more.rs` holds `value` and `output` as `Literal`, and so does `otherwise`. Wanted: a column's name there (`then [Price]`, `if [A] > [B]`), the choice *a value / a column* in the form (`crates/ui/src/pq_tabs.rs`), read back by the gear (`transform_parse.rs`). Today: Custom column. S.
  - **M in colours.** `crates/ui/src/m_box.rs` draws its text in one colour; `dax_box.rs` has a layouter for DAX that shows the way (theme tokens, no colour alone for a fault). Words, texts, numbers, comments, the step under the cursor. S.
- **Left, to see in Power BI Desktop** ([what was seen already](formats/data-sources.md#the-editors-m-in-desktops-editor-g67-2026-12-18)).
  - Queries made by `query.combine_files` were loaded and refreshed by Desktop on 2026-12-28, but its editor was not opened: the groups, the link of *Transform Sample File*, the gear.
  - Its gear on a split by positions or by case, on Column from examples, Invoke custom function and `[A] + [B]`; what Choose columns and Custom column write when they change our step.
  - The French names of the steps whose action asks values in a dialog ([locales.md](formats/locales.md#power-query-step-names)): BIcraft's own French stands there.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g67-power-query-editor-left-2026-11-18).

### G68. SQL Server connector left (2026-11-18)

- **What.** The SQL Server connector ([tds.md](formats/tds.md)). SQL Server 2017, 2019 and 2022 were met in containers with a SQL login: types, steps, live visuals and cancels are right ([what was checked](formats/tds.md#checked-against-a-real-server)). Azure SQL and a real Microsoft Entra tenant are in G21.
- **Why it matters.** SQL Server with a Windows account is the usual source inside a company.
- **Left, with a company's network** (a device). Windows sign-in as the current user and as another account, NTLM, on a SQL Server of a domain; a named instance (`SERVER\INSTANCE`, found through the SQL Server Browser). Both ran on our scripted server only (`crates/sqlserver/src/sspi.rs`, [sign-in.md](dev/sign-in.md)).
- **Left, waits for the owner.** Kerberos: a domain that forbids NTLM refuses the sign-in. On Windows the system can give the tokens, if `sspi.rs` asks it for `Negotiate` instead of NTLM (the `winauth` crate wraps NTLM only; a part with `unsafe` of its own, or another crate); on Linux and macOS no Rust client fitted.
- **Left, in BIcraft.** A service's own sign-in to Microsoft Entra (client id and secret, or a certificate), for refreshes nobody attends: `crates/auth/src/signin.rs` has the browser, the device code and the renewal. The local provider of the tests (`fake_provider.rs`) can play it; the secret comes from the environment or the system's store, never from a file of the report. S to M.
- **Left, to see in Power BI Desktop.** What a load does with a binary column (left out here and told, [the rule](formats/data-sources.md#binary-columns)); how it names unnamed columns of a native query; whether its hierarchical navigation finds a schema by `Name`, as here, or by `Schema`.
- **Not tried.** SQL Server 2025: its container ends as it starts on the machine used.
- **Priority.** P1 for the domain.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g68-sql-server-connector-left-2026-11-18).

### G69. Web, OData and SharePoint connectors left (2026-11-19, 2026-11-20)

- **What.** The Web, OData and SharePoint connectors follow the public documents and were tried against test servers alone ([odata.md](formats/odata.md), [sharepoint.md](formats/sharepoint.md)).
- **Why it matters.** They are among the sources most used at work; a real service may answer in a shape the documents do not show.
- **Left, with an account or an open network.**
  - A SharePoint site with a small library and a list with a lookup and a person column: `source.sign_in {kind: odata, url}`, then `source.navigate {kind: sharepoint_list}`: sign-in, files, columns, lookup texts, pages past the first.
  - A public OData service, v4 and v3: singletons, functions, bound functions, `$filter` with dates, `OmitValues`. `services.odata.org` was out of reach of every session.
  - A Windows account (NTLM) on IIS and in a domain.
- **Left, for Power BI Desktop.**
  - The privacy firewall: which combinations of levels it refuses, two local web servers at different levels; the steps of one query are one partition here since 2026-12-31, as Learn describes.
  - Which navigation, complex and collection columns of a feed a load keeps (ours leaves them out and says so); `More Columns`, singletons, functions and their union in the navigation table.
  - `Web.Page` and `Html.Table` on a page with merged header cells; which headers `Value.Metadata` of an answer gives (seven here).
- **Priority.** P2: nothing known is wrong.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g69-web-odata-and-sharepoint-connectors-left-2026-11-19-2026-11-20).

### G71. Visual calculations left (2026-11-19)

- **What.** Visual calculations are written, evaluated and drawn ([visual-calculations.md](formats/visual-calculations.md)); 3,888 recorded cells of Power BI's engine agree (`calculations_match_the_engine`, `calculations_match_what_desktop_shows`).
- **Why it matters.** A refused calculation is an empty column with its reason; an assumed rule may be a wrong figure.
- **Left, in BIcraft.**
  - **Large visuals.** `LOOKUP` and `LOOKUPWITHTOTALS` read their whole level for each cell (`lookup` in `crates/engine/src/preview_viscalc.rs`), and `MIN`, `MAX` or `COUNTA` over a window that grows read the window again: the cap of 64 visits a cell (`MAX_PASSES`) refuses them past some thousands of rows. To do: an index of a level by the fields looked up, a running least and greatest. To see it: `LOOKUP([Sales], [Day], …)` in a table of 20,000 rows.
  - **An amount past 900 billion** loses its last decimal, in the calculation and in the measure beside it: a visual's cells are JSON numbers, doubles (`number_of`): 900,719,925,474.0993 is shown …0992. To do: send the digits of such an amount, as is done for whole numbers past 2^53.
- **For Desktop** (each other figure changes one rule of `preview_viscalc.rs`).
  - `ROUND`, `MOD`, `SQRT`, `EXP` of a blank; `RUNNINGSUM` past a division by zero, and of true and false values; a sum or average of dates; an amount divided by 0; the decimals drawn for a calculation of an amount, and under the format `0.##`.
  - A visual sorted by several fields, or a matrix by a field of its columns (`walk_order`); `LOOKUP … INFERRED` beyond the recorded cases; `RANKX` over a window.
- **Kept.** Table functions and what reads the model's filters or columns are refused with their reason.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g71-visual-calculations-left-2026-11-19).

### G72. Mobile layout view left (2026-11-19)

- **What.** View › Mobile layout makes a page's phone layout ([how](dev/interface.md#mobile-layout)). Its grid, gaps, widths and order were read from Desktop; the points below were not.
- **Why it matters.** Auto-create gives another arrangement than Desktop's, and a page whose visuals are in a group has them one by one on the phone.
- **Left, for Desktop.**
  1. Auto-create's heights (a 600 × 300 chart became 180 high, a 400 × 300 table 300, a 200 × 350 table 446.4) and its pairing (a slicer before two higher cards; two cards of different rows side by side, 100 and 216 wide): twenty pages of two visuals of varied sizes would give the rule.
  2. A group on the phone canvas: `visual.mobile` refuses one, for want of a description.
  3. Where a visual dropped from *Page visuals* lands, and how a setting given for the phone alone stands over the page's, property by property.
- **Kept.** An image's scaling, and a title or a border bound to a measure, are the page's on the phone too.
- **Where.** `crates/engine/src/visual_extras_mobile.rs`, `crates/ui/src/mobile.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g72-mobile-layout-view-left-2026-11-19).

### G73. Themes and high contrast left (2026-11-19)

- **Done (2026-11-19 to 2026-11-20).** The View › Themes gallery of BIcraft's eight own themes,
  Customize current theme, the high-contrast UI theme and the view-only high-contrast report
  palette; the summary is in [history](history/gaps-done.md#summary-as-of-2026-11-25).
- **Done (2026-11-27): high contrast outside the window.** `report.render {high_contrast:
  true}` and `bicraft-cli render --high-contrast` draw the pages with the app's high-contrast
  palette (View › High-contrast colours; the report file does not change; [render.md](history/render.md)
  "High contrast"), so MCP and the CLI have it too. The desktop reads Windows contrast themes
  once at start (the per-user high-contrast flags, `windows-registry`'s safe API,
  `bicraft_desktop::contrast`): when they are on and no theme is stored, the window starts in
  High contrast with the pages in high contrast, as the browser does with `forced-colors`
  ([design.md](history/design.md) §8). Tests: `high_contrast_draws_the_high_contrast_palette` (engine:
  another picture, every text run at 7:1 or more on the black page) and
  `the_on_bit_turns_high_contrast_on` (desktop).
- **Done (2026-12-01): PDF, HTML viewer, live and Linux detection.** `report.export_pdf
  {high_contrast: true}` (File › Export › Export to PDF › High-contrast colours, checked while the
  pages are shown in high contrast): the PDF's vector operations record the colours as painted,
  so the PDF matches the PNG ([render.md](history/render.md) "High contrast"). The HTML viewer
  (`bicraft-cli view`, `mcp --view`) has a High contrast button that follows `forced-colors` /
  `prefers-contrast: more` until pressed: the viewer draws the page with the renderer's palette
  (`GET api/contrast/<page>`) and keeps its hit map ([view-snapshot.md](history/view-snapshot.md) "High
  contrast"); the page is not ported, the renderer draws it. The desktop re-reads the setting every
  2 s while it runs and follows a change both ways, keeping the user's stored theme; on Linux it
  reads the XDG desktop portal's `org.freedesktop.appearance` `contrast` over the session bus
  (`zbus`, already linked through AccessKit); the browser app follows its media queries live
  ([design.md](history/design.md) §8). Tests: `high_contrast_reaches_the_pdf` (render and engine, seen
  red), `pages_are_drawn_in_high_contrast` (view, seen red), `a_contrast_change_while_running_is_followed`
  (ui), `a_change_is_given_once_with_a_repaint` and `the_portal_asks_with_one` (desktop),
  `export_to_pdf_picks_pages_and_writes_the_file` (ui, the new box).
- **Done (2026-12-12): `bicraft-cli serve`'s viewer and the page's chrome.** `GET
  …/view/api/contrast/<page>?v=<view>` draws the page of that view's own snapshot in high contrast
  (`bicraft_view::draw_page`), its image served to that view only at `api/asset/<id>`; the HTML
  page's CSS applies the egui app's high-contrast tokens under `prefers-contrast: more` (unless
  the button is off) and while the button is on, and system colours under `forced-colors: active`,
  with visible focus rings ([view-snapshot.md](history/view-snapshot.md) "High contrast"). Tests:
  `a_views_page_is_drawn_in_high_contrast` (mcp), `high_contrast_follows_the_system_with_the_apps_palette`
  and `high_contrast_tokens_meet_the_contrast_ratios` (view), each seen red.
- **Done (2026-12-23): texts on a dark page, looked at and kept.** A visual whose background is turned off, on a
  page made dark under a light theme, has its title at 1.16:1 and its axis labels at 2.91:1 on #14161F. The defaults
  that apply (the theme's text and colour classes, then Fluent 2's measured greys) never depend on the page, in the
  documentation as in what Desktop was seen to draw, so the drawing stays; with its default container the visual
  is white and reads ([render.md](history/render.md#texts-on-a-dark-page-background-2026-12-23-g73)). The contrast check of
  G343 (`report.contrast`) names such texts, as it judges the page drawn: seen on
  a local merge of its branch, five texts under 4.5:1 on the two see-through visuals, none on the chart with its container.
- **Left.** The built-in themes have not been opened in Desktop. Nor was a visual without a background on a dark page
  under a light theme: that its texts keep the theme's colours there is read from the documentation. The report palette is BIcraft's
  colour mapping (close hues share a colour, images unchanged), not compared with Power BI's
  high-contrast rendering. The Linux portal reader was compile-checked on Windows (zbus builds
  there) but not run against a Linux desktop's portal. The HTML page's high-contrast chrome was
  not looked at in a browser (static CSS checks only), and its boxes drawn by the page itself
  (wireframe mode, or when the drawing fails) keep the report's colours.
- **Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)**: `report.print {high_contrast}` and a box in the Print window print in high contrast.
- **Effort.** S.

### G74. Web viewer regression checks left (2026-11-19)

- **Done.** `cargo xtask webcheck record|check` ([webcheck.md](history/webcheck.md)): `bicraft-cli view` on a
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

- **What.** Groups, bins and Group data write what Desktop 2.161.851.0 wrote ([groups.md](formats/groups.md)), but for two cases it was not asked.
- **Why it matters.** A report edited in both programs should show the group in the same place.
- **Left.**
  - **Group data on a chart without a legend role (a map, a scatter), or on a level of a hierarchy.** BIcraft puts the group in the field's place, or in the empty legend (`crates/engine/src/groups.rs`, `group_data_shows_the_group_of_a_hierarchy_level`).
  - **`__PBI_SemanticLinks`**, the annotation Desktop puts on the grouped column, is not written; Desktop reads our groups without it. See whether something (Edit groups, a rename) needs it.
- **Priority.** P3: both are rare, and every group opens and computes.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g75-groups-and-bins-left-2026-11-19).

### G76. Quick measures left (2026-11-19)

- **What.** `measure.quick` writes ordinary measures from BIcraft's own templates for 27 calculations ([quick-measures.md](formats/quick-measures.md)). Each is tested on a small model; none was compared with the measure Desktop writes for the same inputs, whose DAX Learn does not publish.
- **Why it matters.** Two measures of one name could have two values, for a definition nobody told (what a rolling average does at its ends, what a total for a category keeps).
- **Left.** In Desktop, make each quick measure on the fields ours used, put both in one table, save and read the DAX. Code: `crates/engine/src/quick.rs`.
- **Kept.** On a date column with gaps and no date table, time calculations see only the dates present, and the answer says so: the cure is a date table.
- **Priority.** P3: the DAX is in sight, and ours to be read.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g76-quick-measures-left-2026-11-19).

### G80. Custom visuals left (2026-11-19)

- **What.** `visual new` and `visual pack` make a Power BI custom visual without Node ([pbiviz.md](formats/pbiviz.md)). Packages put in a report by BIcraft were seen in Desktop; its import dialog was not given one.
- **Why it matters.** An author gives the file to somebody else, who imports it by that dialog.
- **Left, in Desktop.** `bicraft-cli visual new`, then `visual pack`, plain and with `minify`, `source_map` and `externalJS`. Import each from a file, twice with the same guid; fill a well past its limit; open the format pane; replace in a PBIX a package BIcraft imported. Refused: note the message, and correct the package.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g80-custom-visuals-left-2026-11-19).

### G81. DAX query view left (2026-11-20)

- **What.** The tabs of the DAX query view are saved in a project, its own or that of a report over a published model ([dax-queries.md](formats/dax-queries.md)). A `.pbix` or `.pbit` has no described place for them.
- **Why it matters.** An author who writes queries in a `.pbix` loses them when the file is closed. A warning says so at each save; parts that Desktop wrote are kept as they are, and not shown.
- **Left, for Desktop.** Save a `.pbix` with two query tabs, list its parts and read the one that holds them ([pbix-package.md](formats/pbix-package.md)); then BIcraft reads and writes it. S once seen.
- **Where.** `crates/engine/src/dax_queries.rs`, `crates/pbix/src/lib.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g81-dax-query-view-left-2026-11-20).

### G84. App keyboard navigation left (2026-11-20)

- **What.** The window, the pages and the browser's copy in words are reached by keyboard and say what they are ([how](dev/interface.md#focus-keyboard-and-screen-readers)), checked in every frame a test draws. One reader was heard: Orca 46.1 on Linux.
- **Why it matters.** Most blind users of Power BI are on Windows, with Narrator, NVDA or JAWS.
- **Left, on Windows and a Mac.**
  - That a control's name, role and state are read once; that the table under a visual is reached with the reader's table keys and not read whole; that a live message is read once and does not cut the control's name (Ctrl+F6).
  - In the browser: that the spoken region is read while eframe's hidden input has the focus and does not double typed letters; that headings and lists are found with the reader's keys, and the button that asks for them early enough (it is at the end of the page).
  - Keys the system may take: Alt and F10 (Windows' own window menu), Alt+Shift+1 and 9 (it can change the keyboard's language), the Menu key, F6 in a browser's window.
- **Left, in BIcraft.** Ctrl+O says nothing where a Linux desktop has no file dialog (no portal): say it, and propose to type the path. S.
- **Kept.** Shift+F10 opens nothing on a control without a menu; key tips are painted only, a reader having the buttons themselves.
- **Where.** `crates/ui/src/keyboard.rs`, `spoken.rs`, `window_words.rs`, `apps/bicraft-desktop/src/lib.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g84-app-keyboard-navigation-left-2026-11-20).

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
- **Done (2026-12-23, regions and homonyms).** 4,639 regions, states and provinces of Natural
  Earth's 1:10m data with ISO 3166-2 codes, abbreviations and names in the interface's languages
  (`crates/render/geo/ne_10m_regions.bin`, public domain): placed, and filled on filled maps. The
  data category, a hierarchy's upper levels, the member drilled into, a legend of countries and the
  other names of the column say which place a name means; those not found, or that could be
  elsewhere, are counted on the map and named in the count's tooltip
  ([the rules](formats/maps.md#which-place-a-name-means)). Shape maps: `shape_map.set_map` takes a
  `key`, lists the properties a map can be matched by and reports what matches; `builtin:
  "country_regions"` writes the regions of a country; Albers USA has Alaska and Hawaii in insets.
  The browser app loads the detailed layers when a map needs them ([webui.md](history/webui.md#size)).
- **Done (2026-12-23, towns, continents, the form, the HTML viewer).** Natural Earth's 1:10m populated
  places, 7,342 (71 in France), with their names in the interface's languages and the continent of each
  country (`crates/render/geo/ne_10m_places.bin`, 236,014 bytes; `ne_50m_basemap.bin` loses its 1,251 towns,
  43,531 bytes): the binaries grow by about 195 KB (from the files' sizes), the browser app's first download
  by nothing, as the towns are a part of their own (156 KB in gzip). A small namesake (under a twentieth of the
  people) neither votes for a country nor makes a doubt. Continents are placed, filled and read beside a name
  ([formats/maps.md](formats/maps.md#towns-and-continents-2026-12-23)). The regions that group others have
  Japanese and Chinese names. `shape_map.properties` lists what a map can be matched by and how many of the
  visual's locations each property matches; the Add a map type form shows it before the map is added, and its
  `builtin` field is "Built-in map". `bicraft-cli view`'s page shows each map as the renderer draws it, a picture
  (the towns, regions and countries of its geometry would weigh more) with its tooltips and clicks, its places
  reached by the keyboard. On the way: that page left out every round or many-sided click area of
  BIcraft's own visuals too (`ownDrawing` skipped what is not a rectangle); it has them now.
- **Left.** Towns are Natural Earth's list (the Paris of Texas is not one); smaller ones and postal codes need
  another source with a licence that allows it, or Latitude and Longitude. Region names are as Natural Earth
  has them, some out of date or misspelt. A map stored without a key matches any property. The HTML page of a workspace
  of `bicraft-cli serve` has no drawing of maps nor of BIcraft's visuals: a labelled box. Not
  opened in Desktop: a map of a country's regions, a keyed map. The detail stops at 1:50m (no streets, no 1:10m coasts). A custom
  map in a legacy-layout PBIX is refused on save: the legacy item type code of `ShapeMap` is not
  observed. The shading Colors › Color saturation sets (what Desktop writes, how it shades) is
  not drawn. Map and filled map were not compared with Desktop, whose option for them is off. Waits for the owner: whether to turn that option on
  once, with invented towns, as it sends the places to Bing. Data labels on maps are BIcraft's
  reading; heat map, clustering, map styles and the other zoom options are kept but not drawn.
- **Decided by the maintainers on 2026-12-31.** Maps are drawn without the network: no online tiles, no map
  read from a web address, as [maps.md](formats/maps.md) explains (no place sent anywhere, no key, the same
  drawing in every output). Desktop's built-in shape maps (USA, Canada, …) are Microsoft's map data and are
  not bundled.
- **Effort.** M (a Desktop check of the property shape and the legacy code with the
  packaging oracle); L (geocoding would need the online service: out of scope offline).

### G99. Gantt visual (2026-11-20)

- **What.** BIcraft draws Power BI's Gantt chart with its own sizes ([gantt.md](formats/gantt.md)).
- **Why it matters.** A plan that reads otherwise in Desktop, and a collapse that is not saved.
- **Left.** What Desktop was seen to draw ([observed without a size](formats/gantt.md#not-yet-done)): lines between years, the bare name of a summed column, its numbers at the left (`crates/render/src/gantt.rs`). S.
- **Left, in Desktop.** A `.pbix` with a Gantt of 40 tasks in 5 categories: sizes, a today line; collapse a category, set shaded days and the zoom slider, save, read `visual.json`. The collapse and the zoom can then be written in the file.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g99-gantt-visual-2026-11-20).

### G97. DAX user-defined functions left (2026-11-20)

- **What.** DAX functions are written, checked, evaluated, renamed and saved in every format ([dax-udf.md](formats/dax-udf.md)); the argument rules come from the public page of 2026-08-18.
- **Why it matters.** A call accepted here and refused there makes a measure that fails for the next person who opens the report.
- **Left.**
  - `DEFINE FUNCTION f = (x : AnyRef) => 1 EVALUATE { VAR v = 1 RETURN f(v) }`: refused here (`udf::check_args`).
  - A function that never reads one of its parameters: a warning on the argument here.
  - Quick queries of a function with a reference parameter: the arguments written (`crates/engine/src/udf_quick.rs`).
  - Update model over a changed `DEFINE FUNCTION` with a `///` comment: whether the description follows.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g97-dax-user-defined-functions-left-2026-11-20).

### G98. TMDL view left (2026-11-20)

- **What.** The TMDL view applies, checks and previews scripts, nested objects included ([tmdl-view.md](formats/tmdl-view.md)). It was written from the documentation alone.
- **Why it matters.** Script tabs saved in a project are to open in both programs: with another shape of `.pbi/tmdlscripts.json`, Desktop would show the tabs in another order, or none.
- **Left, for Desktop.**
  - Two script tabs, the second shown, saved in a project: the files of `TMDLScripts/` and their JSON. BIcraft writes the shape of `daxQueries.json`.
  - An object with a known lineage tag under another name (BIcraft renames it and the report follows), a level of a hierarchy alone under `ref`, an object that needs a higher compatibility level (BIcraft asks).
- **Where.** `crates/pbip/src/dax_queries.rs`, `crates/engine/src/tmdl_script.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g98-tmdl-view-left-2026-11-20).

### G103. More readers left (2026-11-20)

- **What.** `.pbids`, `.pq`, `.m`, `.pqt`, Dataflow Gen2, CDM `model.json` and manifests, and `.vpax` are read, and `.pbids` and `.pqt` are written, from public descriptions alone ([import-sources.md](formats/import-sources.md)).
- **Why it matters.** A name of a part or a field that differs in a real export would leave something out; the import notes say what was not used.
- **Left.**
  - **Desktop.** Open a `.pbids` of BIcraft's for SQL Server, a folder and a web address (`source.export_pbids`): does it open, which Navigator does it show? Import a `.pqt` (`query.export_template`): are the queries and groups there?
  - **Files of others** (an account of the service, VertiPaq Analyzer, Power Query online): a synthetic dataflow exported as JSON, a Gen2 template, a `.vpax`, a CDM manifest; `file.open` on each, then compare tables, columns, relationships and the list of what was not read.
- **Kept.** Of a CDM manifest, the files that update or delete rows are told and not applied. Connections without a described M function (`ftp`, `hive`, `odbc`, `reporting-services`) are refused with the reason.
- **Where.** `crates/engine/src/readers.rs`, `cdm.rs`, `cdm_manifest.rs`; tests in `crates/engine/tests/files/import_fields_tests.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g103-more-readers-left-2026-11-20).

### G105. BIcraft's own visuals, one look at all of them in Desktop (2026-11-23)

- **What.** BIcraft draws its visuals twice, in Rust for the app and in TypeScript for Power BI, and tests hold the two equal. What only Power BI Desktop can say of them is gathered here. They were last seen there on 2026-12-29 ([the session](dev/desktop-session.md#done-on-2026-12-29)), before version 2.0.0.0.
- **Why it matters.** A reader in Power BI sees the TypeScript drawing, in Desktop's frame, which takes gestures and keys of its own.
- **The file.** `template.new {"id": "inspiration"}`, then `file.save_as` to a `.pbix`, in French too; the same pages by `bicraft-cli render` beside it.
- **Left, to look at.**
  - **High contrast**, a contrast theme of Windows on: every mark, text, legend, focus ring and highlighted part is seen and told apart without colour. One look answers for every gap of BIcraft's visuals. A mark missing: `visual_runtime/contrast.ts` and its twin `inks.rs`.
  - **Spec visual**: stacked areas and lines (`"stack": true`), and its page with no field.
  - **Small places**, 160 x 120 and 246 x 170 px: a low matrix shows its rows before its total, the notice of too little room, the page shown before the data.
  - **Scroll** of the bullet, the dumbbell, the box plot and the gauge: the wheel on a page that scrolls itself, the keys after a click, Desktop's own keyboard navigation, its PDF export; a finger on a touch screen.
  - **Redrawn in 2.0.0.0**: the calendar on several rows, the legend of the Venn, the bullet's column of values, the dumbbell's near dots, the histogram's curve, the box plot's notch, light and dark.
  - **Line / Area+, Card, Spec, Scatter+, Sankey, Marimekko**: a text measure as a note, notes typed in the pane, one series in colour, names clear of the lines.
  - **Histogram, bullet, box plot and dumbbell in French**: the line that says what is left out, `0,015` on the density axis.
- **Where.** `crates/engine/src/visual_runtime/`, `crates/engine/src/spec_visual/`, `crates/render/src/inks.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23).

### G108. M, queries to run in Desktop's engine, and Delta Lake

- **What.** The functions of BIcraft's M library follow the public reference: 756 of its 814 examples equal their page, and 1,914 calls at the edges of 540 functions agree with it ([data-sources.md](formats/data-sources.md#functions-at-their-edges-g586-2026-12-24)). Where a page says nothing, BIcraft took the plain reading. None of the points below was compared with Desktop.
- **Why it matters.** A query that gives other rows in Desktop's refresh than in BIcraft's.
- **Left.** One PBIP with a query for each, its answer written by `Json.FromValue`, beside `query.preview`; each other answer is one function and one case of `tests_desktop.rs` or `m_edges/cases.txt`.
  - **Edges.** A condition that gives null in `Table.SelectRows`, `List.Select`, `List.MatchesAny` (false here); `Number.Mod` and `Number.IntegerDivide` by zero (an error); `Value.Compare` and `List.Sort` of two types (by type); `Value.ReplaceType` of a value not of the type, `Value.ReplaceMetadata` with null (accepted);
    `Text.Length` and positions with an emoji (one); `Table.Join` of two tables with one name for a column; the types of `Csv.Document`'s columns (any); `Type.FunctionParameters` of an optional parameter without `nullable`; the messages of a number past its type, `Logical.FromText`, `Duration.FromText`.
  - **Comparers and keys.** `Table.Group`'s comparer gets the value when the key is a text, a record when it is a list, each row compared with the first of its group; an equation comparer answers true or 0; a key selector applies to both values; a text search with a comparer compares parts as long as the text searched for;
    what else a culture finds equal (`ß` and `ss`, a letter and its mark).
  - **Tables and lists.** `Table.Join` on two keys of one name (one column for an inner join, else an error) and its rows in the left table's order; `Table.ExpandTableColumn` over lists of records (null for a lacking field); `MissingField.UseNull` in `RenameColumns` and `RenameFields` (adds the name, null); `Table.TransformColumnNames` without a `Comparer` (by case);
    `List.Average` of dates (drops the fraction) and of datetimezones (the first's offset); `List.MinN` without nulls; `Table.FuzzyNestedJoin`'s similarity column (last); where `Table.FuzzyGroup` puts `SimilarityColumnName` (refused here).
  - **Texts.** `Text.BetweenDelimiters` counting an end index from the end; `Lines.FromText` with `QuoteStyle.Csv`; digits alone as a time (one or two the hour, four the hour and minutes); a column of times changed to `datetime` (an error here, where `DateTime.From` gives the day 0);
    `Csv.Document`: any delimiter of a list ends a field, white space at an end gives an empty field, quotes stay at positions, a list for `ExtraValues.List` in every row that reaches the last column.
  - **Answers of the pages** that Desktop may not give: `Number.From("12.3%")`, `Number.Log(2, 10)`, `Duration.TotalHours`, `List.Modes({})` and `List.LastN(list, null)` (errors), `Geography.ToWellKnownText` without a blank, `try` of an `Error.Record` (six fields), the local time of a `datetimezone`, and in `ar-SA` which Hijri calendar (arithmetic here), whether a text without a `Format` is Hijri (no), the last year of two digits (1451).
  - **Metadata.** Whether `as`, `??` and unary `+` drop it, and whether joined, pivoted, unpivoted, expanded, filled or replaced cells keep it (dropped here).
  - **`DeltaLake.Table`.** Whether `directory` may be a flat listing (`Folder.Files`); the types (`timestamp` is a datetimezone here) and the order of rows; a table without files; the options (`MaxDepth`, `UseStatistics`: any is refused); a partition `timestamp` without a zone (refused); the columns of `DeltaLake.Metadata`.
- **Where.** `crates/data/src/m/lib/`, `crates/data/src/m/convert.rs`, `hijri.rs`, `described.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g108-m-queries-to-run-in-desktops-engine-and-delta-lake).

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
  BIcraft ([community-visuals.md](dev/community-visuals.md) Runtime, "Seen in Desktop"). Fixed then:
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
- **Left (2026-11-25).** 1.3.3.0 was seen in Desktop 2.160.1151.0 on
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
  ([formats/chart-pack.md](formats/chart-pack.md) "The 2026-12-02 changes in Desktop"). Left then: the org chart's drag, its pictures in BIcraft's renderer.
- **Images (2026-12-02, org chart 1.4.0.0).** Both drawers ([formats/chart-pack.md](formats/chart-pack.md)
  "Organization chart", "Images"): the optional `image` role (Image URL / URL de l'image); a node
  whose image cell is a non-empty text gets a round avatar at its box's left (a tint of its colour
  and its label's first letter), its texts centred right of it; in Power BI the visual draws the
  picture over the avatar, clipped round, when the cell is a `data:` URL of a PNG, JPEG, GIF or
  WebP picture (no web access, `privileges` stay empty); an `https` address or any other text
  keeps the placeholder. Golden cases `org_images`, `org_images_bold_ltr`;
  `org_nodes_with_images_get_an_avatar_beside_their_label` and the Node run's `images` and
  `avatars` seen failing first. Not yet opened in Power BI Desktop.
- **Pictures in every drawing, an even spread, a tree that moves, twenty series colours
  (2026-12-23, org chart 1.4.9.0, Marimekko 1.3.17.0,** branch `claude/g109-org-chart-pictures`;
  [formats/chart-pack.md](formats/chart-pack.md) "Organization chart", "Marimekko", "Checks"). The
  renderer draws the pictures inside a `data:` URL round over their avatars, on screen, in PNG and
  in PDF, within limits of length and pixels; small subtrees are spread evenly between large ones; a
  tree that does not fit with legible boxes is moved (drag, wheel, bars, keys, a labelled button
  back), for the session only; every Marimekko series has a colour option.
- **Left (2026-12-23).** Needs Power BI Desktop: org chart 1.4.9.0 and Marimekko 1.3.17.0 have not
  been opened there (whether the host lets the wheel and a drag through in its editing view, the
  bars, a photo's drawing); high contrast is in [G105](#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23). Without Desktop: a photo's EXIF orientation is not read by
  the renderer; the live viewer's HTML page draws a large tree whole, as small as it takes, because it
  cannot redraw one that is moved; in the app's Report view a drag moves the visual, not its tree
  (the bars, the wheel and focus mode move it); BIcraft has no SVG export of a page, so none was
  checked.
  Earlier "Left" lines on images, drag, the spread and the series colours are superseded.

- **Decided by the maintainers on 2026-12-31.** A picture at an `https` address is not loaded: it would need
  the WebAccess privilege, and BIcraft's visuals ask for no network; a picture stored as a `data:` address is
  drawn ([visuals.md](visuals.md)).
- **Effort.** M.

### G106. Sparklines and Data format (2026-11-23)

- **What.** Sparklines, the Data format card, the options and the editors' tools are done and were compared with Desktop where a figure depends on them. One option that changes results was not.
- **Why it matters.** A relationship Desktop makes and BIcraft does not gives other totals.
- **Left, in Desktop.** A SQL Server or PostgreSQL database with foreign keys, and two CSV files that share a key. Load with *Import relationships* on; drop and move a key; refresh with *Update relationships* on. Load both CSV files in one Load. Type a table with Enter data whose column matches another. List the relationships each time: as BIcraft, closed; otherwise correct `crates/engine/src/relationship_source.rs`, or the autodetection after `table.enter_data`. What was recorded: `crates/engine/tests/desktop/autodetect_on_load.json` (Get data, Close & Apply).
- **Kept.** The look of a sparkline's tooltip and the layout of formatted TMDL are BIcraft's own.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g106-sparklines-and-data-format-2026-11-23).

### G112. BIcraft visuals outside BIcraft left (2026-11-24)

- **What.** BIcraft's visuals are exported as `.pbiviz` files, imported by hand in Desktop since 2026-11-24 ([visuals.md](visuals.md)). [How to give them to a whole organization](visuals.md#add-one-to-a-report) is written from Microsoft's public pages and was never done.
- **Why it matters.** An administrator who follows the page could meet a refusal we do not know of.
- **Left.** With a tenant administrator: `bicraft-cli visual export --all`, Admin portal, Organizational visuals, Add visual, one of the files; then use it from the pane and see it drawn in the service. Refused: correct the metadata of the package (`crates/engine/src/bvis.rs`, `chart_pack.rs`).
- **Kept.** No submission to the Microsoft Marketplace or Store (decided on 2026-11-23, kept on 2026-12-31).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g112-bicraft-visuals-outside-bicraft-left-2026-11-24).

### G114. BIcraft's look left (2026-11-24)

- **What.** Under a custom theme with a background `#1F1F1F` and no base theme, Power BI Desktop 2.159.1231.0 kept the canvas of the page and the grounds of the visuals white, with grey titles; `bicraft-cli render` and the app paint them in the theme's background ([visual-look.md](formats/visual-look.md#seen-in-desktop)).
- **Why it matters.** A report judged readable in BIcraft could be dark text on white, or the reverse, in Desktop.
- **Left.**
  - See it on today's Desktop, with `theme.set_colors` and a background `#1F1F1F`, without a base theme and over Fluent 2: the colour of the canvas, of a visual's ground and of its title. White confirmed: `crates/render/src/lib.rs` and `crates/engine/src/theme.rs` follow it when no base theme is named.
  - BIcraft's visuals with Windows' animations off: nothing moves, nothing is missing.
- **Kept.** BIcraft's night colours follow the theme's background, not a ground set on one page.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g114-bicrafts-look-left-2026-11-24).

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
- **Left.** (A selection carries the measure of the step clicked since 2026-12-31, as in Desktop, decided by the maintainers on 2026-12-31: `a_waterfalls_step_is_selected_with_its_measure`.) The axis ticks are not
  written with the measure's format string (no currency, no display units); high contrast not
  checked in Desktop. Summed (not broken down), a non-additive measure (a ratio, a distinct
  count) still gives the sum of its rows, all a custom visual receives without a grand total: since 2026-12-31 the visual says so under its
  drawing ([G1180](#g1180-drawings-that-add-up-rows-where-desktops-answer-is-not-known-2026-12-29)); subtotals, the total and the target have no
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
- **Left.** High contrast in Desktop is in [G105](#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23). Each
  multiple has its own automatic maximum (no shared scale), 36 at most;
  the bullet draws no tick per threshold; the sparkline has no target line and shows only the
  latest 60 dots; four bands at most; the thresholds are absolute values, not percentages of the
  target; number formats as for G117.
- **Effort.** M (small multiples).

### G128. Desktop 2.160 surfaces reached another way (2026-12-02)

- **What.** Two things of Desktop 2.160 that BIcraft writes or draws without having seen a file of Desktop's.
- **Why it matters.** A table formatted in Desktop with a named style preset is drawn in BIcraft without it; a card option set in BIcraft could do nothing in Desktop.
- **Left.**
  - **Style presets of a table or a matrix.** Desktop writes a name in `stylePreset`, which the public schema leaves a plain text. BIcraft keeps it and reads nothing of it (`crates/render/src` has no use of it for these visuals). One file saved by Desktop for each preset gives the names, and its picture what each draws.
  - **The three options of a diagram's cards.** `showExtraHeaderInfo`, `hideKeyFieldsWhenCollapsed` and `pinKeyFieldsToTop` were chosen by their names ([diagram-layout.md](formats/diagram-layout.md)). A file saved by Desktop with each one changed settles it.
- **Kept.** BIcraft's own six looks for tables (`crates/ui/src/style_presets.rs`) are plain formatting, so any program draws them. **Theme from visual** takes the whole of the visual's own formatting, by BIcraft's rule.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g128-desktop-2160-surfaces-reached-another-way-2026-12-02).

### G129. Hide and duplicate a page (2026-12-02)

- **What.** A page tab's menu duplicates a page (`report.extract` then `report.apply`) and sets the landing page (`page.set_landing`, `landingPageName` of the public schema). Neither was compared with a file Desktop saved ([pbir.md](formats/pbir.md#opening-page-and-landing-page-pagesjson)).
- **Why it matters.** A copy whose slicers stay synced, or not, where Desktop does the contrary would surprise an author.
- **Left.** In Desktop, duplicate a page that has a bookmark, an interaction between two visuals and a synced slicer, set the copy as the landing page, save as PBIP. Compare the display name, the folder names, the sync groups, the interactions and `pages.json`. Known already: Desktop leaves annotations out of a page it copies.
- **Where.** `crates/engine/src/report_apply.rs`, `crates/ui/src/page_tabs.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g129-hide-and-duplicate-a-page-2026-12-02).

### G130. Refresh scope (2026-12-02)

- **What.** Refresh has its three scopes (data, schema and data, schema only) and Include in report refresh, written as the table's `excludeFromModelRefresh`; Desktop's project save writes the same ([data-sources.md](formats/data-sources.md)).
- **Why it matters.** A table left out in one program should be left out in the other.
- **Left.**
  - Clear Include in report refresh in Desktop, save as `.pbix`, and compare the mashup part and the metadata with a file saved before: BIcraft reads and writes the metadata's flag alone (`crates/engine/src/refresh_scope.rs`).
  - A query with a column of no type, then Home › Refresh › schema only: BIcraft keeps the model's type.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g130-refresh-scope-2026-12-02).

### G133. macOS built on GitHub's runners only (2026-12-02)

- **Status.** Open. BIcraft builds for `aarch64-apple-darwin` and `x86_64-apple-darwin`: both
  targets pass `cargo check` and clippy from Windows (docs/dev/ci.md "macOS"); the CI test job runs on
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
  - 2026-12-16: two macOS-only tests start the real app in a real window (docs/dev/ci.md "The desktop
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
    window is there, so the failed start opens nothing and binds no port (docs/dev/desktop.md
    "Building and distribution"). Tests: `the_renderer_comes_from_the_flag_then_the_variable`,
    `only_a_wgpu_error_before_the_app_runs_starts_again_with_opengl_once`. On Windows 11 a real
    run of `bicraft --control 0` with `WGPU_BACKEND=metal` (no backend there) printed wgpu's
    `Failed to create surface for any enabled backend` and the restart line; the second run wrote
    the token file with its own `pid`, answered `ui.inspect` and `ui.screenshot` through
    `bicraft-cli ui` (the start screen drawn by OpenGL), and once that run was stopped the first
    one ended too, with both errors printed. Without `WGPU_BACKEND` the same build opened with
    wgpu and no restart. An OpenGL failure after a wgpu one was not reproduced (no way to make
    OpenGL fail on this machine): the pure function covers that no third run starts.
  - 2026-12-25: `macos_dialog` makes the abort of issue #29 instead of only waking the loop, which
    0.8.0's code passed (GitHub's `macos-15-intel` runner, 2026-12-16: 531 wake-ups, no abort). The
    maintainers reproduced the abort that day on GitHub's Macs with the published archives (0.8.0
    aborts, 0.10.0 lives): the main run loop has to run in its default mode while the dialog blocks
    inside winit's handler. The test does it with a small Objective-C library built by `clang` and
    loaded into copies of itself (`NSTimer`'s and `NSRunLoop`'s calls for it are `unsafe` in the `objc2` crates),
    for Open, Save As and New project's folder: the app's dialogs must live through a hundred nested
    runs, a blocking `rfd::FileDialog` must abort with winit's message ([ci.md](history/ci.md#the-desktop-app-in-a-real-window-issue-29)).
- **Left.**
  - The OpenGL fallback has not run on the Mac yet: it waits for the next macOS build (the
    archive of the next release); both macOS targets pass `cargo check` and clippy from Windows.
  - `macos_dialog` as rewritten on 2026-12-25 passes on GitHub's Macs, Apple silicon and Intel (macOS 15). The release
    smoke test's window check runs at the next release. The comment of its step in `ci.yml` still
    describes the test before (the loop woken for 10 s).
  - The desktop app has not run on a Mac by hand: its window, its menu bar (winit's
    default app menu), the file dialogs, drag and drop, HiDPI and the control channel are
    unverified.
  - Not signed with an Apple Developer ID nor notarized (no Apple developer account): Gatekeeper
    blocks the first run until the user allows it ([install.md](install.md)).
  - No `.app` bundle, icon, file associations or Homebrew formula: the desktop app starts from a
    terminal.
  - Nobody has looked at the macOS labels (`⇧⌘P`) on a Mac.
  - The high-contrast setting is not read on macOS (Windows and Linux only).
- **On purpose.** The desktop app needs macOS 11 and does not start on 10.12 to 10.15, as
  [install.md](install.md) and the README say: it would need `UniformTypeIdentifiers` linked weakly and the
  dialogs' older calls there.
- **Effort.** M (most of it needs a Mac or an Apple developer account).

### G141. DirectQuery rows read back (2026-12-02)

- **Status.** Open; partly fixed on 2026-12-02, 2026-12-03, 2026-12-08, 2026-12-09, 2026-12-10, 2026-12-12 and 2026-12-13. A DirectQuery table visual whose
  measure is not sent to the source (`SUMX`) reads the fact's rows back: 22.2 s and 2.71 GB at
  10 M rows from PostgreSQL (8.0 M rows after the filter), against 1.58 s when the sum is sent as
  a `GROUP BY` (measured, [benchmarks-log.md](history/benchmarks-log.md#recent-features-2026-12-02)).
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
    collation is read for them); two text columns ordered against each other (`<`, `>=`), or equal but for their case, past 1,000
    values in all; text conditions whose lists of both sides pass 1,000 values and whose runs pass the 32 parts;
    filters past 64 runs, runs some order of the source would cut (control characters, trailing spaces, characters from U+E000 on,
    Windows-1252's 0x80–0x9F characters where they change the order), ranges on Amazon Redshift; `DIVIDE` whose
    alternate and quotient are a Currency and a double within a part of the value, negated or under `MINX` / `MAXX` (each row keeps its type);
    a Currency rounding within another (its SQL would write its operand 16 times). A visual with a row divided by a blank or 0 still sends
    the grouped query and then reads the rows where the quotient is a part of the row's value
    (`a / b + 1`: its infinity would need the whole expression's IEEE rules), its dividend a
    Currency (DAX fails), its divisor a double or negated (a -0 divides into the opposite
    infinity, and no source's SQL shows a zero's sign), or a `MINX` / `MAXX` meets 0 / 0 (the
    evaluator's order of NaN is its own).
  - The bench has no MySQL or SQL Server DirectQuery case, so their connection reuse
    (2026-12-08) is not measured. Since 2026-12-23 visuals of these iterators ran on a real PostgreSQL
    and a real MariaDB (`live_queries_sent`, G10): each one `GROUP BY`, the values of the tables
    imported; since 2026-12-24 on a real MySQL, SQL Server, ClickHouse and Trino too (G482). None of the shapes above was changed then: they are rarer than the measures made of
    several aggregates, which read the rows until that day. The same visuals under measure
    and top N filters, and beside a second fact, are answered from groups since that day's second lot
    (G10).
  - `dq.pg.rows` (4.17 s, within its 5 s budget since 2026-12-08) still reads the 8.0 M fact
    rows: about 2.5–2.9 s of it is decoding what the server sends, and its runs vary by 1.5 s.
  - The bench has no case for a `RELATED` or `FILTER` iterator (a change in `xtask/src/bench/`).
- **Done (2026-12-31, branch `claude/less-asked-of-a-source`)**, how in [model-objects.md](formats/model-objects.md) "Iterators sent to the source".
  - `IF` and `SWITCH` that mix a Currency with other numbers have one type and go anywhere: in a sum, negated, in `MINX` and `MAXX`; so does a Currency added to a double.
  - The values listed in a condition are counted apart from its 32 parts, 1,000 at most: conditions on scattered texts, and two text columns compared by their ranks. Past that,
    two columns whose values are equal only when they are the same are compared by the source.
  - A decimal column without decimals that the model holds as a whole number (`NUMBER(38, 0)`, SQL Server's `decimal(38, 0)`) is read as one in products.
- **Decided by the maintainers on 2026-12-31.** `RELATED` through more than 5 relationships, and the divisions
  by zero above, keep reading the rows: the figures are right and the cases rare
  ([limits.md](limits.md#left-out-on-purpose)).
- **Effort.** M.

### G146. Renderer limits from the report templates (2026-12-03)

- **What.** Power BI's own visuals as BIcraft draws them, beside Desktop's drawing of the same synthetic reports. The values are the same; what differs is place and size. What was measured and followed is in [render.md](dev/render.md) and [chart-labels.md](formats/chart-labels.md).
- **Why it matters.** A page laid out in BIcraft should look the same in Desktop.
- **Left, in BIcraft.**
  - Over a table in the Fluent 2 look, *Sort (n)* and *Filter (n)* are drawn (`action_buttons`, `crates/render/src/tables.rs`) and have no click area: in the app nothing happens. Read in the code. Give them one: the visual's Sort menu, and the Filters pane on that visual; none in a picture or a PDF.
- **Left, for Desktop.** Look only.
  - **Pie labels** ([the rules](history/render.md#pie-and-donut-labels-2026-12-16-desktop-21617320)): 322 of 377 recorded labels agree. No rule of reach, room, size or neighbour explains the rest (19 that fit at the middle and were moved; crowded pies).
  - **Line charts**: the points of 12 text months on 584 px are 47.1 px apart, the first 20 px in; ours 43.7 and 32 ([one chart measured](formats/chart-labels.md#category-points-of-a-line-chart-2026-12-10-not-yet-followed)). Ask 5, 12 and 24 categories at 300, 584 and 900 px; on the way the width of the legend's line sign (about 9 px narrower here), the baselines (3 to 4 px lower here) and the head of a date's tooltip.
  - **Ten measures in one category**, 640 x 350 px: a group about 127 px wide, ours 295.
  - **Negative bars**: the end of the axis when labels stand outside ([the cases known](formats/chart-labels.md#negative-bars-keep-their-label-outside-2026-12-08)). Ask other highest values and heights.
  - **The "43%"** of *Best case* in the sales pipeline's *Path to quota*, left out there: not the constant line, the length nor the colour. Change one property at a time in that visual.
  - **A waterfall** without a value axis starts its plot elsewhere (70.7 and 74.4 px); a first label turned 35° is cut shorter at 560 x 450 px.
  - **A combo's second axis** with one row or only zeros; an axis whose format has too few decimals (`€0.001K` twice); a colour scale whose values are all equal (here the lowest colour).
  - **The classic look** (no Fluent 2 theme): bar width and gap, pie labels, gauge: not captured. Report: `cargo xtask oracle-gen rendertest` without the base theme.
- **Priority.** P3: the look only.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g146-renderer-limits-from-the-report-templates-2026-12-03).

### G334. Bar labels, hidden gridlines and dynamic formats as Desktop draws them (2026-12-23)

- **What.** BIcraft's renderer follows what Power BI Desktop 2.161 was seen to draw: labels of bars and their room ([chart-labels.md](formats/chart-labels.md#bars-without-a-value-axis-labels-their-room-and-the-themes-sizes-2026-12-23)),
  margins, angles and both value axes ([render.md](dev/render.md#charts-with-axes)). The cases below were never read there. No figure is wrong: a label, a tick or an edge can stand some pixels away.
- **Why it matters.** A page laid out to the pixel in Desktop can differ here: a label inside its bar in one and outside in the other.
- **Left, for Desktop**, in one synthetic report over the base theme Fluent2-CY26SU11.
  - *Bars* (a `clusteredBarChart` of one measure, 560 × 400 px, no padding, value axis hidden, labels at 10.5 pt in Segoe UI, no display units):
    - when a label goes inside: the longest bar at 29,900, 29,500, 29,000, 28,500, 28,000, 27,500 and 27,000, beside 30,000 on a series without labels. The room asked is between 1.7 and 20 px;
    - the same with `labelPosition` `'OutsideEnd'`, with the value axis shown, and in bars 10 px thick;
    - names of 40, 90, 135 and 200 px at 9 and 10.5 pt: the room beside them (BIcraft adds 11.9 px at every size); as columns at 9 pt, the names' row, the labels over columns, over a combo's columns and under a negative one;
    - a custom theme's `categoryAxis.fontSize` 14 and `valueAxis.fontSize` 6, over Fluent2-CY26SU11 and CY26SU08;
    - gridlines: value axis hidden by the visual, by the theme; `gridlineShow` true in the visual, in the theme.
  - *Axes*: the texts of value axes up to 100,000, 120,000 and 300,000 (BIcraft's labels are 6 px wider on waterfalls up to 120,000); the angle of names that do not scroll (20 to 30 px a category, 3 to 20 letters, 9 and 10.5 pt); the right margins of date axes, lines and scatter charts.
  - *The second axis of a combo* (`axes::secondary`, fitted to 281 recorded axes under 300 px): at 525 px, 95 to 140 and 120 alone tick by 20 (BIcraft 10), -0.2 to 0.9 by 0.5 (BIcraft 0.2), -0.3 to 0.9 and -0.4 to 0.8 by 0.2; 4 to 6 ticks by 1 in whole numbers and by 0.5 in decimals. No one rule was found.
    A combo on a whole-number axis highlighted from a scatter point wrote 2 and 3 for 2 to 3, and 0, 2, 4 for 1 to 4.
- **Known.** Both axes end on the nice number with and without labels, as ours (seen on 2026-12-28).
- **Where.** `crates/render/src/axes.rs`, `charts.rs` (`bar_chart`), `crates/render/src/plot_room_tests.rs`, `crates/engine/tests/desktop/combo_secondary_g196.json`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g334-bar-labels-hidden-gridlines-and-dynamic-formats-as-desktop-draws-them-2026-12-23).

### G315. Charts short of room: what is left (2026-12-23)

- **What.** Legends and funnels scroll, what is not drawn is said, lines are of every row. The rules are BIcraft's ([render.md](dev/render.md)); G309 is joined to this entry.
- **Why it matters.** A trend or a percentile read otherwise is another figure; the rest is how a chart looks.
- **Left.**
  - **Figures**: the trend line of a chart that scrolls over text categories (all of them here); the series an average line follows under a legend (the first here); a percentile of 37 % over five values.
  - **Looks**: which data labels are left out when they meet; the place and the unit of a waterfall's labels; what a chart too small for its axes gives up first; a gauge without a value; a visual too low for its subtitle; a line or a scatter of one value (the axis runs from 1,234 to 1,235 here); how many series are drawn (60 here); what is said of negative slices and stages, and a funnel of many stages; a card's tile too narrow for its value.
- **Where.** `crates/render/src/lines.rs`, `charts.rs`, `parts.rs`, `axes.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g315-charts-short-of-room-what-is-left-2026-12-23).

### G152. Value styles on the model (2026-12-03)

- **What.** Colours, icons and images attached to a column's values are applied to every visual that shows it ([value-styles.md](formats/value-styles.md)). A data label's colour and a marker's shape are not: nobody has seen how Desktop writes one of them for a single value.
- **Why it matters.** A line chart in black and white tells its lines by their markers.
- **Left.** In Desktop, a line chart and a column chart with a legend of three values, labels on: set the label colour and the marker of one value, save as PBIP, read the selector in `visual.json`. If there is one, write it from the styles (`crates/engine/src/value_styles_apply.rs`, M); if Desktop has no such setting, say so in value-styles.md and close.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g152-value-styles-on-the-model-2026-12-03).

### G153. Report templates (2026-12-03)

- **What.** Thirteen of the fourteen templates opened in Desktop 2.161.851.0 without a message on 2026-12-22. They were redrawn the day after, without a base theme, and Cash and receivables was added.
- **Why it matters.** They are the first thing a new user opens; [templates.md](templates.md#limits) says it was not looked at.
- **Left.** `template.new` for each in both languages, `file.save_as` to a `.pbix`, every page in Desktop: no band of buttons over a table's last rows; the page buttons of Donations and grants and Energy and utilities readable; the two pages of Cash and receivables; Tab goes from the title down on one page. A difference is corrected in the template's batch (`crates/templates/templates/<id>/`). The showcase reports are in G1405.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g153-report-templates-2026-12-03).

### G151. Chart pack format panes (2026-12-03)

- **What.** BIcraft's visuals take their colours, lines, texts, legends and gridlines from their format pane, in Power BI and in BIcraft alike ([what each has](formats/bicraft-visuals-format-gaps.md#state-on-2026-12-23-g151)). One page of options written by BIcraft was drawn as set by Desktop 2.161.851.0 on 2026-12-28. What an author sets there by hand was seen for some of them only.
- **Why it matters.** An option that Desktop does not list, save or give back is lost to who edits the report there.
- **The file.** `template.new {"id": "inspiration"}`, then `file.save_as` to a `.pbix`: it holds every visual at its version of today.
- **Left, in Desktop.**
  - The Spec visual's Y axis, Legend, Plot area and Outline cards, each set in the pane, saved and read back by BIcraft; its legend at the left and right, with small multiples and under a right-to-left language.
  - The text cards of the bullet, dumbbell, Marimekko, calendar and Scatter+: a size, a colour and italics set there (the others were seen on 2026-12-02).
  - A colour bound to a measure, row by row, and whether a rule without a selector is evaluated for a custom visual; a colour by name, which the pane shows as one text.
  - Gauge / KPI+ and Waterfall+ in a French Desktop: the tooltip of a measure without a format writes `1 490,25`, as its label.
  - In German, Spanish, Brazilian Portuguese, Japanese and Simplified Chinese: names of cards and roles, tooltips, numbers and dates.
  - A report saved with an earlier version of the visuals: nothing moves when it is opened and refreshed.
- **Beside it.** High contrast for all the visuals: G105. Native speakers: G257.
- **Where.** `crates/engine/src/visual_runtime/`, `crates/render/src/chart_pack/`, `crates/render/src/visual_words/`.
- **Also left** (G116 is joined to this entry).
  - Line / Area+ in a French Desktop: the numbers of its axis, thresholds and labels (`1 490,5`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g151-chart-pack-format-panes-2026-12-03).

### G154. Desktop interoperability of the report templates (2026-12-03)

- **What.** With automatic units a data label is in thousands from 1,000 on, with one decimal, as Desktop 2.160 wrote values up to 10,000 ([locales.md](formats/locales.md#visuals-display-units)). Above, one decimal in thousands and two from the million on are our reading.
- **Why it matters.** Nearly every chart of amounts has such labels; 1,23M beside 1.2M shows at once.
- **Left.** Read the labels of four values in Desktop, then `label_unit` in `crates/render/src/axes.rs` and `crates/render/src/fmt.rs`.
- **Priority.** P2: many would see it.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g154-desktop-interoperability-of-the-report-templates-2026-12-03).

### G163. The Linux AppImage (2026-12-16, issue #31)

- **Done (2026-12-16).** `cargo xtask dist` writes `bicraft-<version>-x86_64.AppImage` next to the
  Linux archive, from the same binaries and `packaging/linux/` files: an AppDir (`AppRun`, the
  menu entry, the icon, `usr/bin`, `usr/share` with the metainfo, the licences) packed as a
  gzip SquashFS image by the `backhand` crate behind AppImage's type 2 runtime `20251108`
  (pinned, SHA-256 checked, MIT), the same bytes from the same files. `AppRun` starts the
  desktop app, or the CLI when called as `bicraft-cli` or with `cli` first. The smoke test runs
  it with `--appimage-extract-and-run`; `SHA256SUMS`, the bill of materials and the release
  workflow include it ([desktop.md](history/desktop.md#the-appimage)).
- **Since (2026-12-24, G536).** Mounted with FUSE on Fedora and Debian, its window opened under X11
  and Wayland on Debian, Ubuntu, Fedora and Arch, in containers.
- **Left.** Not run by a person in a full Linux desktop session. What the app says when a library or the graphics driver is missing goes to
  standard error, so a start from the menu shows nothing. No update information (`.upd_info`, zsync). The runtime links
  libfuse (LGPL-2.1) statically: the release ships its licence file, which names the libraries,
  but not their licence texts nor a written offer of their sources. Waits for the owner: whether the release carries the text of the
  LGPL and the exact address of the sources. The desktop app has no `--register` on Linux, so the menu entry
  comes from an AppImage integration tool or the archive's `install.sh`.
- **Decided by the maintainers on 2026-12-31.** The AppImage is not signed (`SHA256SUMS` lists its
  fingerprint) and Linux is built for x86-64 only, as nobody asked for arm64: said in
  [install.md](install.md).
- **Effort.** S.

### G190. Right-click menus: the smaller items left (2026-12-18)

- **What.** Two things are left of the right-click menus and of user-defined aggregations ([model-objects.md](formats/model-objects.md#user-defined-aggregations-2026-12-19)).
- **Why it matters.** Aggregation tables are there to spare a live database; a server's readers do not profit by them.
- **Left.**
  1. *The owner.* An aggregation table is hidden, so a server tells its readers nothing of it and answers from the detail table ([auth.md](dev/auth.md)). View as is answered from one where the roles filter it as they filter the detail (since 2026-12-31): the same rule could serve readers (`crates/engine/src/preview_user_aggs.rs`). The answer could then tell, by its time alone, that such a table exists. M.
  2. *For Desktop, with a live source it can reach*: the values of a visual that hits an aggregation table, one that misses, an average past Currency's limit as sum over count; whether a Dual detail table is accepted.
  3. *For Desktop*: Copy of a query in the Power Query editor, pasted into a text editor: whether the name goes with the M text, so that BIcraft's Paste names it.
- **Kept.** A DAX query is read from aggregation tables whole or not at all.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g190-right-click-menus-the-smaller-items-left-2026-12-18).

### G253. Texts still listed in another order than the model's language (2026-12-22)

- **What.** One order and one identity of texts serve every list, sort and comparison ([text-order.md](dev/text-order.md)). Three of its rules are readings.
- **Why it matters.** If `=` follows the language in Desktop, a filter on `"i"` keeps other rows there in a Turkish model.
- **Left.** Two small PBIX (en-US, tr-TR) with a column of I, i, ı, İ, é, e, E, coop, co-op:
  - en-US: the order in the Data view, a legend and a slicer (ours: that of a sorted visual);
  - tr-TR: `T[c] = "i"`, `"I" = "i"` (ours: true, the same in every language) and `"h" < "ı"` (ours: by the language);
  - another language, Swedish or Czech: the order in a sorted visual (ours: what our PBIX writer stores).
- **Where.** `crates/collation/src/desktop.rs` (`TextOrder`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g253-texts-still-listed-in-another-order-than-the-models-language-2026-12-22).

### G257. Interface languages (2026-12-22)

- **What.** The window speaks seven languages ([translating.md](dev/translating.md)); all but English were translated by a program and are marked so.
- **Why it matters.** A wrong or odd word is seen by every user of that language, and by nobody here.
- **Left.**
  1. *Native speakers*, one a language. To read first: "Kept on this computer", "Room on the disk", "Split where", "Digit to non-digit", "The lineage tags that are no identifier", the name of a redacted copy, German's *Basistabelle*, and the [terms](terms/template.json) without a source.
  2. The reports the templates make (pages, labels, texts of measures, lists of data) are in English and French: in the five others a template is made in English (`crates/templates/templates/`, `crates/ui/src/template_gallery.rs`). About a day a language. L.
  3. *The owner*: Arabic and Hebrew, with the window laid out from right to left. Reports already are ([right-to-left.md](dev/right-to-left.md)); the window is not. L.
  4. *For Desktop*: whether our words for a report's parts are near those of its window in each language.
- **Kept.** A phrase with two numbers has one plural form; the command line, MCP and the commands' descriptions are in English (decided 2026-12-31). The engine's messages are G678's.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g257-interface-languages-2026-12-22).

### G254. Text written from right to left is not reordered (2026-12-22)

- **What.** Pages, files and the window put Hebrew and Arabic text in the order it is read, while it is typed too, with numbers, brackets, Latin words and formulas in place ([pages](dev/render.md#text-written-from-right-to-left), [window](history/webui.md#text-boxes-2026-12-23)). Tests and pictures hold it; nobody typed it on a real keyboard.
- **Left.**
  - On Windows, with a Hebrew or an Arabic keyboard: a measure, a text box, a filter value. The caret, the arrows, the selection, the composed letters, and what NVDA says of a line that mixes directions. Wrong: `crates/ui/src/text_box.rs`, `caret.rs`.
  - Three details that egui 0.38.1 leaves no way to do from outside:
    - its accessibility tree has one node a row, with one direction (`accesskit_text.rs`): the places of the letters of a mixed row are right but do not all grow that way;
    - the line under a text being composed goes from its first to its last letter (`paint_underlines`, private), beside the text when it mixes directions;
    - on Linux, a middle click can paste for one frame the word egui found on its own layout.
- **Kept.** The first Hebrew or Arabic letter of a text is placed one frame later; Ctrl+Backspace and Ctrl+Delete follow the order read; a label shows egui's order while it is being selected.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g254-text-written-from-right-to-left-is-not-reordered-2026-12-22).

### G261. Loads that still hold one cell per value (2026-12-23)

- **What.** CSV, JSON, Excel, whole tables of database files and one-table statements fill packed columns. Statements with a join, a group, an aggregate, a window, `DISTINCT`, `ORDER BY` or `LIMIT`, and a view over a view, are still run by `crates/data/src/m/local_sql/exec.rs` on rows of values.
- **Why it matters.** A `Value.NativeQuery` or a view over a large SQLite or DuckDB file takes seconds and many times the memory of its columns.
- **Left.**
  - Run a group, a sort and a limit over one table on columns, then a join by equality: `local_sql/stream.rs` lists what it refuses. 500,000 rows grouped by a text of 200,000 values: 2.0 to 2.1 s. The answers stay those of `exec.rs`, compared on drawn queries.
  - `database_contents` (`crates/data/src/m/lib/files.rs`) holds the whole file: a 3 GB database needs 3 GB for one small table, and is refused in words past the limit. Read its pages from the disk instead: blocks by number for SQLite and DuckDB, the log files beside them included.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g261-loads-that-still-hold-one-cell-per-value-2026-12-23).

### G270. A project's tables are loaded again in every session (2026-12-23)

- **What.** Rows that a session loaded are kept between sessions in the user's cache folder, and those of a refresh in the project (`.pbi/bicraft-data.bin`). On Linux and macOS both are readable by their owner only. On Windows they take what their folder gives (`owner_only`, `crates/engine/src/kept_here.rs`): the user's own profile is closed by Windows, another folder may not be.
- **Why it matters.** Rows of a database in a project under a folder every account reads would be private data shown. The folder's other files, and the `cache.abf` Desktop writes there, have the same readers.
- **Left.** On a Windows with two accounts: `icacls` of `%LOCALAPPDATA%\bicraft`, of a folder named by `BICRAFT_TABLE_CACHE` and of `.pbi\bicraft-data.bin` in a project under `C:\`; read each as the other account. Readable: an access list for the owner when the file is made (`unsafe` is forbidden: by `icacls`, or a crate). Closed: say it in [memory and files](dev/memory-and-files.md#where-and-when-nothing-is-kept). The same point of G976 goes with it.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g270-a-projects-tables-are-loaded-again-in-every-session-2026-12-23).

### G289. The visuals' download page, what is left (2026-12-23)

- **What.** [visuals.md](visuals.md) gives BIcraft's visuals to people who use Power BI alone. Its steps to import a `.pbiviz` file were taken from Microsoft's page of 2026-11-23, which turns on developer mode first.
- **Why it matters.** It is the first thing such a reader does; a step too many, or one missing, loses them.
- **Left.** In today's Desktop: import with developer mode off; import the file of a newer release over the older one, in a report that uses it. Then correct the steps.
- **Priority.** P2. The upload as a visual of an organization is in G112.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g289-the-visuals-download-page-what-is-left-2026-12-23).

### G312. High contrast draws every series and every value alike (2026-12-23)

- **Gap.** In high contrast a visual has one ink: its series and its values looked the same.
- **Done (2026-12-23).** Told apart without colour, in Power BI and in BIcraft's renderer
  ([visual-look.md](formats/visual-look.md#high-contrast)): hatchings by series (Marimekko, the Spec
  visual's bars and areas, stacked areas, Venn sets, the band between two values), dashes by line
  (Line / Area+, Spec), shapes by group (Scatter+, Spec points), a ring for the start of a dumbbell, a
  square sized by its value (calendar, Scatter+ density cells, Spec tiles), a fall of the Waterfall+
  hatched, the org chart's cards as outlines. The legends show the same marks, and texts keep clear of
  what they lie on. Outside high contrast nothing moves: the golden layouts are unchanged.
  The renderer's own charts too (columns, bars, ribbons, lines, areas, combos, waterfalls, scatter,
  pies, treemaps, funnels, maps), with their legends, on screen and in PDF, with the same drawings of
  `inks.rs` ([render.md](dev/render.md)); a highlighted part shows over its dimmed whole.
- **Reviewed (2026-12-23, branch `claude/review-render-ui`).** In a file, a PDF and the viewer a text over a light
  picture or shape was white on it (twelve of the fourteen report templates could not be read): it is black, as on
  screen. A column of a combo chart with a light colour of its own was black on the black page. A long
  dashed line stopped before its end. A marker drawn by its border alone kept its colour. Tests, each seen
  failing without its change: `high_contrast_text_reads_over_what_is_under_its_visual`,
  `a_combos_columns_of_their_own_colour_are_seen`, `a_long_dashed_line_reaches_its_end`,
  `the_typescript_draws_each_series_apart_with_two_colours` (extended). The templates' pictures are
  [G463](#g463-the-report-templates-in-high-contrast-another-theme-and-right-to-left-2026-12-23).
- **Left.**
  - High contrast in Power BI Desktop, whose visual host reads the Windows setting, is asked for in [G105](#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23), for all the visuals.
    Not tried by a reader who uses high contrast.
  - A Line / Area+ colour rule, the shading beyond a threshold and the Waterfall+'s colours by category
    or by rule are still told by colour alone; series past the sixth line or the eighth fill repeat a
    pattern, wider.
  - A point the selection dims becomes an outline, close to the ring that means the start of a pair.
  - In the renderer's own charts, points repeat their shape from the ninth series and bars their
    hatching from the seventeenth; colours on a gradient look alike; at 50 % a legend's swatch is about
    6 px wide, where a hatching is hard to read; the Gantt chart, the decomposition tree and the key
    influencers take no hatching (their colours name no series).
  - In a combo chart a line may cross a column's label, in high contrast as outside it.
- **Where.** `visual_runtime/contrast.ts`, `paint.ts`, `crates/render/src/inks.rs`.
- **Effort.** S.

### G463. The report templates in high contrast, another theme and right to left (2026-12-23)

- **What.** In the fourteen first templates the ground and the cards are a picture of the page, and labels are text boxes with their own colours and places. They are right as they are, and in high contrast.
- **Why it matters.** Turned from right to left (`page.set_direction`), a visual mirrors and the texts beside it stay: in `care`, page *Emergency*, 21:00 stands over midnight's column; in `project-portfolio`, page *Budget and risks*, *Very severe* stands under the lightest risks. A reader is told the contrary of the data.
- **Left.**
  - Keep these two visuals from left to right whatever the page's direction (a direction of their own, `ltr`, in the templates' `en.json` and `fr.json`), or give the grids the names of their own columns. To see it: `template.new` of each, `page.set_direction {"direction": "rtl"}`, `report.render`. The titles and legends that lie on one another then (Cash flow p. 2, Charity p. 2, Energy p. 2, Plant p. 1, Support) are look only.
  - For the owner: under a dark theme the texts stay dark and the cards light ([said to users](templates.md#limits)). To follow a theme, twenty-eight pages are to be built again in both languages, cards as shapes in theme colours (L); what Desktop writes for a text box in a theme colour is not known, so texts would become cards.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g463-the-report-templates-in-high-contrast-another-theme-and-right-to-left-2026-12-23).

### G287. Hostile files: what is read and not yet fuzzed long enough (2026-12-23)

AGENTS.md §3 asks that no input crash, hang or fill the memory ([fuzzing.md](history/fuzzing.md)).

- **Done (2026-12-23).**
  - Readers with no fuzz test before have one: report images and fonts, Arrow files, the data snapshot, the direct
    loaders of local files (CSV, JSON, Excel, Parquet, XML), best-practice rule files, script answers, format strings,
    a custom visual's TypeScript, sign-in and embed tokens, the data mashup, packages read by ranges, a
    PBIX with one damaged model file, and the texts given to an open report. The mutations are made after the
    compression, the checksum or the signature where those would refuse them at once. The connectors that had only a
    smoke test have a cargo-fuzz target too: 23 targets in all.
  - Inputs that are long, not only mutated, are run once each (`long_documents`, `long_expressions`,
    `long_rules_and_expressions`): small mutated inputs do not show a time that grows with the square of the size.
  - What they found is fixed, each with its test: reading stops at a bound for SVG images, XML documents, YAML test
    files, best-practice expressions and a visual's sources; long JSON objects, records, XML tables, repeated headers,
    DAX variables, `SWITCH` and diagnostics take a time in keeping with their size.
  - `hostile_params` shares its commands between one thread per core, and an atomic batch no longer measures the whole
    model after each of its steps (`crates/engine/src/history.rs`), which was most of `template.new`'s time.
- **Done (2026-12-24, branch `claude/g287-long-campaign`; the first brought here on 2026-12-31, lot `files-of-real-life`).** The `ORDER BY` of an Access query sorts by a total order, where texts whose order is refused, or NaN, could end the program past 20 rows. Every cargo-fuzz target ran 10 or 20 minutes there without a finding
  left. The best-practice rules that compare pairs read a collection once.
- **Left.**
  - Not run here: Windows, macOS and the wasm32 check of the browser app.
- **Where.** `fuzz/`, `testsupport/smoke.rs`, each crate's `tests/fuzz_smoke.rs`.
- **Effort.** S, plus machine time.

### G319. The build and test time of the workspace (2026-12-23)

A full test run takes 35 to 60 minutes on GitHub's 4-core machines, half of it building.

- **Done (2026-12-23, branch `claude/ci-build-time`).** The numbers are in
  [ci.md](history/ci.md#where-the-build-and-test-time-goes-2026-12-23), measured on a cloud session's machine.
  - `bicraft-ui`, `bicraft-cli`, the apps, `xtask` and `bicraft-tsbuild` build at `opt-level = 0` in the dev
    and test profiles; the release profiles are untouched.
  - The fake servers of the connector tests set `TCP_NODELAY` (`crates/data/src/wire/fake.rs`, Trino,
    BigQuery, ClickHouse).
  - Six engine tests of 65 to 146 s run on less data in the gate and at full size in the nightly long runs
    (`BICRAFT_RANK_PRODUCTS`, `BICRAFT_TOPN_ROWS`, `BICRAFT_EXPORT_ROWS`).
  - The worker pool's loops (`crates/scan/src/pool.rs`) and the model edits' checks (`edit::apply`) are
    compiled once instead of once per caller.
- **Done (2026-12-23, branch `claude/g319-build-time`).** The numbers are in ci.md, [the
  build](history/ci.md#what-the-build-spends-2026-12-23) and [the tests](history/ci.md#shorter-tests-2026-12-23).
  - The dev and test profiles leave out thin local LTO, cut a crate into 8 parts instead of 16 and build the
    procedural macros unoptimised: 37 % less processor time when every BIcraft crate changed
    (24:31 instead of 38:54, both crates and their tests), 39 % from nothing (32:54 instead of 54:08).
  - The engine's twelve test binaries are six (each links the whole engine, 130 MB), no file moved, and the
    gate no longer links the nine examples it never runs (`xtask/src/ci.rs`).
  - `every_command_survives_empty_and_hostile_params` takes 17 to 19 s alone on four cores instead of 43 to
    56, with the same 367 commands and the same values. What it showed was slow for users too: an atomic batch
    (an MCP `batch`, `template.new`) copied and compared the whole model and report after each step; each
    visual BIcraft exports looked for every phrase of the catalogue in every source; `objects.import` opened
    its source before reading its own lists.
  - Tests that compare many DirectQuery visuals took the whole page's snapshot once per visual
    (`compare_paths`): 5 to 8 s each instead of 14 to 31. Three tests of 33 to 149 s run fewer or other cases
    in the gate, and the rest at night. The longest tests start first.
- **Done (2026-12-24, branch `claude/distinct-and-ties`).** The random comparisons of the nightly run pass at
  full length, with the default seeds and three others
  ([G560](#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24) has what they left). The two
  failures seen on 2026-12-23:
  - `AVERAGEX` of one constant came out as -0.1, -0.09999999999999999 or -0.10000000000000002 by how its rows
    were added up, so `TOPN` and `RANKX` told products that tie apart, and not alike on every path. An average
    is now never past the least or the greatest value averaged (`Bounds` in `preview_eval.rs`).
  - A visual stopped at the preview's five seconds, a time that depends on the machine. `without_time_budget`
    now lifts that limit for visuals as for queries: the count of rows visited is what stops a comparison.
  - (2026-12-24, branch `claude/merge-speed-lots`) The average of a constant written out is that constant without
    adding it up (`iterator` in `crates/engine/src/preview_eval.rs`; test `a_constants_average_is_the_constant`). Undone on 2026-12-28: an average is the exact sum by the count, as Desktop has it ([G560](#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24)).
- **Left.**
  - `bicraft-engine` still compiles twice (library and test binary), `bicraft-data` too: the longest part of
    the build. Its generated code has no large piece left to thin: 5.7 million lines of LLVM IR in 159,000
    functions, no function over 7,515 lines (0.1 %), the largest generic family (`Vec` built from an iterator)
    3.3 % in 2,165 copies, the 143 stable sorts about 4 % together.
  - **Where the engine could be split (a study; nothing moved).** 202 of its 252 modules, 241,000 of 248,000
    lines without the tests, call one another in one circle, so no group of commands comes out as it is. The
    one line that shows is around the DAX evaluator and its column store: `preview_eval*.rs`, `dax_query.rs`,
    `preview_store*.rs`, `preview_memory.rs`, `preview_filters.rs`, `preview_whole.rs`, `preview_currency.rs`,
    `preview_columns.rs`. That is 47,500 lines (19 %), a quarter of the generated code that names a module,
    and 200 of the 1,346 tests inside the crate (15,900 of 72,600 lines). What holds it to the rest: 24 names
    of 15 modules (`datasrc`, `storage_mode`, `obs`, `refresh`, `udf`…), to pass in or move below; and `Ctx`
    and `State` of `preview.rs`, named in 9 of its files, which carry a `&Session` to open the data and read
    the clock, the roles and the source settings: a trait of what they ask for would replace it. Estimated,
    not measured: a change to a command would compile a quarter less engine, twice (about three minutes of
    processor time, under one on four cores); a change to the evaluator, or a full build on four cores, would
    gain nothing, a full build on more cores a little, since the evaluator waits for none of the thirty
    connectors. The other way, moving the tests that need private items out of the crate so that it compiles
    once, needs those items public under a feature: every one of its 1,346 tests would have to be looked at.
  - A quarter of the hostile parameters test is the PDF export, print and rendering
    ([G430](history/gaps-done.md#g430-the-pdf-export-draws-a-picture-of-each-page-it-does-not-keep-2026-12-23)), a tenth the 51
    whole templates of `template.new`. For a refused command, most of the time is the history's comparison of
    the live model and report with the last snapshot, before and after it.
  - The report templates' two tests (14 templates in two languages) take 36 and 41 s each, on one core.
  - **The workflows** (done on 2026-12-29 but for the split said not to pay, which does when each part builds its own crates:
    [G1162](#g1162-the-full-tests-in-parts-and-in-half-the-time-2026-12-29)). The Linux and macOS test jobs of `ci.yml` kept line
    tables, the Windows one does not (`CARGO_PROFILE_DEV_DEBUG=0`). Without them everywhere, the engine's test
    build takes 440 to 520 s of processor time instead of 597 and 5.5 GB of memory at its peak instead of
    6.7, its library 290 to 360 s instead of 340 to 370 and 3.9 GB instead of 4.8 (each measured twice; both
    compile at once). What it costs: a backtrace names its functions without their lines; a panic still says
    its own. One line to move out of its `if`. Two jobs that share the tests would not pay: each would build
    everything, and the build is the longer part.
  - The measure on GitHub's machines is in [G1162](#g1162-the-full-tests-in-parts-and-in-half-the-time-2026-12-29). Clippy 1.97 reports a lint in
    `crates/render/src/canvas.rs` (`manual_range_contains`) that the pinned 1.99.1 does not.
- **Where.** The root `Cargo.toml`, `crates/engine-tests/Cargo.toml`, `xtask/src/heavy.rs`, `xtask/src/ci.rs`,
  `.config/nextest.toml`.
- **Effort.** S for the workflow, L for splitting the engine.

### G332. A chart's tooltip near a point (2026-12-23)

- **Gap.** The pointer had to be on a line's point, a 7 px disc, for its tooltip to show. Power BI
  Desktop shows the nearest category's from anywhere in the plot, with a vertical line and a dot on
  each line ([formats/tooltips.md](formats/tooltips.md#between-the-points-of-a-line-chart)).
- **Done (2026-12-23).** Line and area charts, a combo's lines and Line / Area+ read the nearest
  category at any height of the plot; small marks are read from 5 px away; report-page tooltips
  follow the same point; clicks are unchanged. The rules and the audit of every mark:
  [formats/tooltips.md](formats/tooltips.md#near-a-point). The keyboard's focused point draws the
  same line and dots. The HTML viewer does the same with its own drawing. A stacked area's tooltip
  gave the running total: it gives the series' own value.
  Finding what is under the pointer on a page of 50,000 regions: 2.3 µs per move of the pointer instead of
  230 (test build, 4 threads busy elsewhere, 2,000 places), after 23 ms once per drawing, off the
  window's thread, to index them.
- **Left, for Power BI Desktop to settle.** Whether it does the same for area charts, a combo (its
  columns' values in the lines' tooltip or not) and small multiples; what it shows at a category
  without a value; which rows it keeps past its limit; how far from a thin column, a short bar, a
  thin slice or a small bubble it still shows a tooltip; the line's exact colour and the dots' size.
- **Done (2026-12-31), branch `claude/words-and-keyboard`.** The points walked from the keyboard are listed once for each page drawn, no longer at each frame
  (`the_keyboards_lists_are_made_once_for_what_is_shown`).
- **Left, without Desktop.**
  - BIcraft's visuals inside Power BI: their TypeScript shows a tooltip on the mark only.
  - Past 3,000 points Line / Area+ has one region per line, so only the line itself is read.
  - The Spec visual's lines are read from 5 px, not from anywhere in the plot.
  - The tooltip's box keeps the report theme's colours in high contrast, its rows' dots the series'
    own colours, while the page's lines and dots take the high-contrast ones.
  - Not run on a touch screen: a tap goes through the same lookup as the pointer.
- **Where.** `crates/render/src/hover.rs`, `charts.rs` (`line_chart`), `chart_pack/linearea.rs`
  (`stops`); `crates/ui/src/data_tip.rs`, `app.rs` (`page_input`), `point_keys.rs`;
  `crates/view/src/page.html` (`ixRead`).

### G440. Tables read from PDF files: what is left (2026-12-23)

- **What.** `Pdf.Tables` and Get data's PDF entry ([pdf.md](formats/pdf.md)). Of 300 tables drawn at random, 281 come out cell for cell. What cannot be read is an error on its page, but for the first point below.
- **Why it matters.** Many figures are published in PDF files only.
- **Left, in BIcraft.**
  - **Text from right to left.** A page draws Arabic and Hebrew from left to right of the paper; `crates/data/src/pdf/layout.rs` sorts the glyphs of a line by their place and joins them so, which gives each word reversed, and nothing says it. Wanted: runs of right-to-left letters put back in reading order, numbers and Latin inside kept, joined forms (U+FB50 to U+FEFF) back to plain letters. The app's own text engine already orders lines: see [right-to-left.md](dev/right-to-left.md). To see it fail: a PDF of a Hebrew table printed by LibreOffice. M.
  - **Fonts that say their letters in their own program only.** A symbolic TrueType font without `Encoding` nor `ToUnicode` (read its `cmap` and `post` tables, as `builtin.rs` does for Type 1 and CFF); a CMap built on another (`usecmap`) and the predefined ones of Chinese, Japanese and Korean (`crates/data/src/pdf/font.rs` takes Identity-H and embedded ones). Today the page says why it is not read. M.
- **Left, to see in Power BI Desktop.** On the same five files: the tables found, their `Id`, names and order, where the text of a merged cell goes, whether columns are named, what `EnforceBorderLines` changes.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g440-tables-read-from-pdf-files-what-is-left-2026-12-23).

### G343. Contrast and composition checks of a report (2026-12-23)

- **What.** The contrast and layout checks judge the colours BIcraft's renderer draws, half-transparent marks, gradients, colour scales and a theme's own styles included.
- **Why it matters.** A colour drawn otherwise in Desktop is judged wrongly.
- **Left, in Desktop.** A page under the Dusk theme with a page navigator, a scatter chart and a funnel, as a project; read the colours on a picture. BIcraft draws the navigator's current page in #1E2130 on the first data colour darkened by 40 % (under 4.5:1), and scatter axes and funnel stages in #777777 whatever the report says. Another colour: the renderer is corrected, and the check with it.
- **Kept.** The Problems pane does not run the contrast check, which draws every page: too slow after each edit.
- **Where.** `crates/engine/src/contrast.rs`, `citest_layout.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g343-contrast-and-composition-checks-of-a-report-2026-12-23).

### G345. Dynamic format strings on the page (2026-12-23)

- **What.** A measure's dynamic format is applied value by value everywhere BIcraft draws one ([render.md](dev/render.md)). Microsoft's page does not say what Desktop draws in some places, so those follow our reading.
- **Why it matters.** `2.0 h` read as `2.0` changes what a number says.
- **Left.** One PBIX: a measure whose format gives `$#,0`, `#,0 €` and `0.0 "h"` by category, in a card, a gauge, a column chart, BIcraft Bullet and BIcraft Matrix (two row levels, subtotals).
  - Automatic units over a format with words (ours: abbreviated, the currency kept, other words dropped): `settle_formats`, `crates/render/src/data.rs`.
  - The value axis (ours: the format when all its values write the same text, else plain numbers), and the highlighted part of a value.
  - Desktop's own CSV and XLSX exports.
  - In BIcraft's visuals: that Power BI fills `objects.general.formatString` for each row (`crates/engine/src/visual_runtime/data.ts`), and for a matrix's cells, subtotals and grand total (`crates/engine/src/table_pack/matrix_visual.ts`; was G377).
- **Kept.** A number a drawing works out itself (a ribbon's total, a box plot's median) is written as an axis is: it has no context to ask a format in.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g345-dynamic-format-strings-on-the-page-2026-12-23).

### G404. A query's own tables: what is left (2026-12-23)

- **What.** `DEFINE TABLE T = …` is a table like the model's: columns, measures of its own, definitions in any order, names that hide the model's ([DAX queries](formats/dax-queries.md)). Where a name stands for two things, today's choice is BIcraft's.
- **Why it matters.** A query written in Desktop may give another figure here. Few queries do it.
- **Left, for Desktop.**
  - With `TABLE Sales = …` over a model's `Sales`: do the model's measures read the query's table?
  - In a row of `T`, whose column `x` has the name of a measure: is `[x]` the column (ours) or the measure?
  - The name of an unnamed `SELECTCOLUMNS` column (`c` here), and whether two columns of one name are accepted (refused here).
- **Where.** `crates/dax/src/query.rs`, `crates/engine/src/dax_query.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g404-a-querys-own-tables-what-is-left-2026-12-23).

### G442. DAX functions still refused (2026-12-23)

- **What.** 438 of the 472 functions of the catalogue are evaluated; a test calls every one and holds [the list of the refused](formats/dax-functions.md#functions-refused) (`every_catalogued_function_is_evaluated_or_listed_as_refused`). Most of those that stay need the service or another engine's storage, and stay refused. What follows could be answered once seen in Desktop's DAX query view.
- **Why it matters.** The first list gives a figure today that nobody compared; the others are refused in words.
- **Left: figures given, never compared.** `ISONORAFTER` with blanks and with texts equal but for case; `XIRR` where it does not converge; `BETA.DIST(0, 1, 1, FALSE())`; `POISSON.DIST(1E11, 1E11, TRUE())`; the last digits of `YIELD`; `COLUMNSTATISTICS()` of a column with blanks; the codes of the `INFO.*` of `preview_eval_metadata.rs`.
- **Left: refused, a likely value there.**
  - `INFO.CALCDEPENDENCY`, `INFO.DEPENDENCIES`: the words of `OBJECT_TYPE`, whether relationships, roles and hidden columns are listed, whether what a measure's measure reads is. BIcraft's lineage has the rest. Ask over a measure that names a measure, a calculated column and table, a relationship, a role.
  - `APART` in `crates/engine/src/preview_eval_catalog_tests.rs`: a measure in place of the column of `MAXA`, `MINA`, `AVERAGEA`, `MEDIAN`, `PERCENTILE.INC`; `FIRSTNONBLANK` and `LASTNONBLANK` of a table of several columns; `SELECTEDMEASURE()` outside an item; two forms of `TOPNSKIP`; a table as the last day of `OPENINGBALANCEYEAR`; `TOCSV` and `TOJSON` of dates, decimals, logical values, blanks and quotes.
  - `COUNTROWS(ALLEXCEPT(Dim, Dim[a]))` where the filters kept leave the blank row; `USERCULTURE` in a role, a calculated table or column.
- **Left: refused, a rule to learn.** `EARLIER` and `EARLIEST` over several row contexts; `PATH` with an identifier on two rows, or a parent a filter hides; `ACOT` of a negative number; securities at the last day of a short month, actual day counts, `ODDFPRICE` with a long first coupon, `ACCRINT` with `calc_method` FALSE; `VDB` from the middle of a period; `XNPV` whose first row is not the first date; `T.*` and `BETA.*` of parameters that are not whole; `LINEST` with `const` FALSE; `AMORDEGRC`.
- **Where.** `crates/engine/src/preview_eval_{finance,bonds,stats,linest,outer,described,metadata}.rs`.
- **Priority.** P3: none of them was met in a report; each refusal says its reason.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g442-dax-functions-still-refused-2026-12-23).

### G461. OData and the firewall: what the review left (2026-12-23)

- **What.** Two choices of the OData reader that only others can confirm.
- **Why it matters.** With the wrong level, rows of a private host could be sent to a third source; with a filter a service refuses, a query fails.
- **Left.**
  - **A feed that redirects.** The firewall keeps the level of the address written in the query (`crates/data/src/m/firewall.rs`); credentials do not follow. Power Query may ask for the second host's level.
  - **A null test on a collection.** `each [Orders] <> null` is sent as `$filter=Orders ne null` (`crates/webdata/src/odata.rs`). If services refuse it: `Orders/any()`, or answered here.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g461-odata-and-the-firewall-what-the-review-left-2026-12-23).

### G474. An agent building a report through MCP: what is left (2026-12-23)

- **Done (2026-12-23, G46).** Three tasks were done with the tools of `bicraft-cli mcp` and their
  descriptions alone, on synthetic files: a sales report of four pages from CSV files, a finance report
  with time intelligence and a matrix, and an existing project corrected (a measure renamed, a page
  added, a wrong relationship). Measured on the transcripts, before and after the fixes:

  | Task | Calls | Failed calls | Characters returned |
  |---|---|---|---|
  | Sales report | 67 → 32 | 6 → 0 | 753,232 → 11,559 |
  | Finance report | 25 → 15 | 3 → 0 | 18,625 → 5,590 |
  | Correction | 23 → 14 | 2 → 1 | 49,228 → 11,518 |

  The second run was made by the same agent, which knew by then what to look for: part of the
  difference in calls is that. The descriptions `tools/list` gives grew from 42,203 to 46,819
  characters (37 → 41 tools).
- **What cost the calls, and what was done.**
  - `list_commands` gave 526,276 characters without a filter and 108,228 for `source`; it now gives
    18,826 and 11,449, the parameters of the closest commands first, and finds
    `table date` as `date_table`.
  - No tool said how to load a CSV file, add a date table, start a report or correct a relationship:
    `import_table`, `add_date_table`, `new_report`, `set_relationship`.
  - `matrix` and `table` were accepted as custom visuals that are not installed, and drawn as empty
    boxes; `column chart`, the roles `Values` of a donut and `Field` of a slicer, and `Total Sales`
    without brackets were refused. All are understood; a combo or scatter chart's `Values` is still
    refused, with its roles.
  - Charts by month showed made-up values until a refresh, with a message that said BIcraft does not
    evaluate DAX: a calculated table is evaluated over the other tables while the file holds no data.
  - A relationship the wrong way round, one that is not there, and a rename without `update_report`
    say what to write next.
  - The three tasks are tests that need no model (`crates/mcp/src/agent_tasks_tests.rs`).
- **Left.**
  - `model.validate` says nothing of a relationship whose keys mostly find no match (customers' keys
    related to products'): an agent told only "a relationship is wrong" has to find it by itself.
  - Done since: a calculated table that reads others is computed before the first refresh, 20 deep in the test (`a_table_that_needs_itself_or_a_long_chain_is_an_error`).
  - One agent, one run of each task: not tried by other models, nor on a model of a hundred tables.
  - The three files were not opened in Power BI Desktop.
- **Where.** `crates/mcp`, `crates/engine/src/command_listing.rs`, `visual_type_names.rs`.
- **Effort.** S–M. **Priority.** P3.

### G476. The documented commands, what the check found and does not run (2026-12-23)

- **Done (2026-12-23).** `cargo xtask doc-commands` ([ci.md](history/ci.md#the-documented-commands)) runs the
  `bicraft-cli` lines and the calls written in the README, `docs/` and `skills/` on synthetic files,
  and checks the options and parameters they name, `bicraft-cli help` and each command's own
  documentation. What it found wrong in the documents is corrected.
- **Done (2026-12-24, branch `claude/small-faults`).** `source.navigate` takes the `hierarchical` of Spark, and `view.interact` refuses a parameter
  it does not know (`pagee`).
- **Left, in the program** (found, not changed):
  - *Corrected (2027-01-01, lot `checks-that-say`).* `view.interact` refuses a parameter that only other actions take (`params_of` in
    `interact.rs`, held to the command's documentation by a test). `page` and `visual` are taken by all: a navigator's buttons say where
    they stand.
  - The refusal's "expected:" list is short for commands that take parameters by `kind`
    (`source.credentials`, `source.navigate`). (Those that take some apart, as `column.set` does `sort_by_column`, list
    them all since 2026-12-24, G678.)
  - *Corrected (2027-01-01, lot `checks-that-say`).* The form of `visual.axis` no longer offers `label_angle` and `ticks`, which are refused.
  - *Corrected (2026-12-26, branch `claude/wrong-answers-files`).* The descriptions of `table.set_storage_mode`, `source.navigate`, `report_measure.add` and `.set`
    told limits these commands no longer have.
  - *Corrected (2027-01-01, lot `checks-that-say`).* On a PBIX with data, the refusal of a database query (`partition.set`, a shared
    expression, `sources.rebase`) names `model.refresh` with the kinds of source to allow, beside Power BI Desktop.
- **Left, in the check.** 18 examples are not run: 8 need the app or a browser page, 8 a server,
  2 a database; their commands and options are checked. The answers told in prose ("Returns `{…}`")
  are not compared with the real ones. It has run on Linux only, not on Windows nor macOS. Neither the
  gate nor a workflow runs it.
- **Effort.** S. **Priority.** P3.

### G426. A covered window never tells an agent it is idle (2026-12-23)

Found by the long run of G70: two windows on one X11 display without a window manager, one over the other.

- **Gap.** When another window covers the app's, eframe runs what the app does before a frame and draws
  none. The control channel still takes requests, but the page asked for is never drawn, so `ui.wait`,
  `app.open` and `ui.set` with a page wait to their end (55 s) and answer with a timeout that does not say why.
- **Want.** Say that the window is covered, as for a minimized one, or count a page as shown when nothing
  can be drawn.
- **Where.** `idle` and the waits of `crates/ui/src/control.rs`; the window's state is in egui's
  `ViewportInfo::occluded`.
- **Not tried.** Windows, macOS, and a Linux desktop with a window manager, which may tell the app otherwise.
- **Effort.** S.

### G432. Several controllers and read replicas, away from a one-node test cluster (2026-12-23)

- **What.** Two controllers with one leader, read replicas and logins kept across restarts were tried on three nodes of kind, a node lost and a shared volume included ([kubernetes.md](dev/kubernetes.md#validation)).
- **Why it matters.** Without an enforced `NetworkPolicy`, any pod could reach a workspace's pod, which then trusts a range of addresses.
- **Left.**
  - `cargo xtask deploy controller-smoke` where policies hold: its two checks (a pod cannot reach the workspace, even with a forged identity) were only warnings so far. The workflow `.github/workflows/kubernetes.yml` runs it; Actions did not start a job on the private repository.
  - A managed cluster: a cloud's own volumes, under the rule that keeps a workspace's pods on one node and shared by several (`ReadWriteMany` was a folder the nodes share, not a network file system); logins through an idle stop; a take-over after a node is removed.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g432-several-controllers-and-read-replicas-away-from-a-one-node-test-cluster-2026-12-23).

### G435. Sign-in not checked with a cloud identity provider (2026-12-23)

- **What.** Sign-in is checked with Keycloak, Dex and oauth2-proxy ([auth.md](dev/auth.md#checked-against-real-providers)). A server with `--viewer-logins-dir` keeps the sessions a provider ended and shares them; the controller's gateway keeps them in memory.
- **Why it matters.** Somebody signed out by an administrator can read again after the gateway restarts, until the token's `exp`.
- **Left.**
  - **The gateway's ended sessions.** Keep them in an object of the cluster (a Secret or the `Lease`'s neighbour), with the right to write that object alone, and read them at a take-over. See it fail: end a session at Keycloak, restart the controller, ask with the token. A page already open lasts up to an hour besides.
  - **With an account**: Microsoft Entra ID, Okta, Auth0, Google, by the setups of [identity-providers.md](server/identity-providers.md): sign-in, groups to roles, audience, sign-out; an opaque access token if one gives them.
- **Where.** `crates/controller/src/gateway.rs`, `crates/auth`, `xtask/src/idp_check/`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g435-sign-in-not-checked-with-a-cloud-identity-provider-2026-12-23).

### G436. The server's second security review: what is left (2026-12-23)

- **What.** The server was read against its threat model twice; each weakness has a test seen failing, and who may do what is one tested table ([security.md](dev/security.md)).
- **Why it matters.** The metadata service of a cloud machine gives its credentials to who can ask it.
- **Left.**
  - On a machine of each provider with `serve --allow-network`: a workspace query `Web.Contents("http://169.254.169.254/…")`, the provider's name for it, and a redirect to it: each is refused before a connection (`crates/data/src/reach.rs`).
  - The same in a managed cluster with the chart's network policy.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g436-the-servers-second-security-review-what-is-left-2026-12-23).

### G545. Two readings of the `ALL` functions not observed (2026-12-24)

- **What.** Two rules on filters over several columns that no page states. BIcraft follows one reading of each, by every way of evaluating.
- **Why it matters.** Both change a figure: a share of what is selected, a list under pairs.
- **Left, in Desktop's DAX query view.**
  - **`ALLSELECTED` of several columns under a filter on another.** `crates/engine/tests/documented/shop.bim` converted to a PBIX: a slicer `Cal[Year] = 2024` and a table by `Town[Shop]` of `CALCULATE([Total], ALLSELECTED(Town[Land], Town[Shop]))` beside `ALLSELECTED(Town)`. Ours: the combinations left by every outer filter, as for one column (`crates/engine/src/preview_eval_context.rs`). Same value as `ALLSELECTED(Town)`: close; another: filters on other columns are not kept. In a query that lists the values, 2 says ours is right, 4 that they are not.
  - **A filter over columns of several tables, and a table that leads to some of them only** (was G642). A star `Sales`, `Product[Class]`, `Store[Town]`: `EVALUATE CALCULATETABLE(VALUES(Product[Class]), TREATAS({("A", "Lyon"), ("B", "Oslo")}, Product[Class], Store[Town]))`, and `COUNTROWS(Product)` under the same. Ours: classes A and B, each table filtered by its part (`crates/engine/src/preview_eval_together.rs`). Every class: the part is not applied; only pairs that have sales: it is read through the facts.
- **Known.** One column and a whole table: [what `ALLSELECTED` goes back to](formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29). Pairs across a bridge were answered (2026-12-29).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g545-two-readings-of-the-all-functions-not-observed-2026-12-24).

### G510. The user guide: what following it left (2026-12-23)

- **What.** [The user guide](guide/README.md) was followed page by page; what stopped it is corrected. Three things are left that nobody here can settle.
- **Why it matters.** On a computer, a reader of a server sees "Nothing open" until an editor has opened a report, and has no way from one report to another ([browser.md](browser.md#limits)). A phone has a list of them since 2026-12-31 (G1311).
- **Left.**
  1. *The owner.* `POST …/api/session`, which opens a file, takes no login cookie, on purpose ([auth.md](dev/auth.md)). The list of a phone goes round it: the page's own view opens another report by a signed action (`open_report`). The same could serve a window on a computer (`crates/mcp/src/http/reports.rs`, `crates/ui/src/phone_home.rs`). M once decided.
  2. *A Windows machine*: `bicraft-cli refresh` from Task Scheduler with the arguments of [the page](guide/scheduled-refresh.md); cron itself on Linux (its line was run by `sh` with an empty environment).
  3. *A real agent*: the request of [the agent's page](guide/agent.md).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g510-the-user-guide-what-following-it-left-2026-12-23).

### G486. Two people's changes to one project, merged (2026-12-24)

- **What.** Two people's changes to one project or `.pbix` merge by object and property, names followed ([diff.md](dev/diff.md#merging-branches)).
- **Why it matters.** People rename the folders of a PBIR report to read them; the colleague's change to that page then becomes a conflict.
- **Left.**
  - Match a page and a visual by the `name` in `page.json` and `visual.json`, where the folder has another name on one side (`crates/engine/src/merge_project.rs`), and keep the new folder. To see it fail: rename a page's folder on one side, move a visual of it on the other.
  - **In Desktop**: `bicraft-cli merge BASE OURS THEIRS -o OUT` of two copies of a synthetic project with a table renamed on one side and changed on the other, levels and calculation items numbered again, two fields added to one visual, a page kept by a conflict; the same of three PBIX. Opens without a message, with both changes?
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g486-two-peoples-changes-to-one-project-merged-2026-12-24).

### G508. Every file BIcraft writes against the published schemas (2026-12-24)

- **What.** Every file that the commands write is checked against Microsoft's published schemas, `.pbip`, `definition.pbir`, `definition.pbism` and `.platform` included (`crates/engine/tests/report/schemas_tests.rs`, [pbir.md](formats/pbir.md#validation)). An edit that needs a newer property raises the version of its own document alone.
- **Why it matters.** A report with documents of several versions is what an older file edited here becomes.
- **Left.**
  - A PBIR report of an older schema in which one visual gets a sparkline option of a newer one: opened, edited and saved in Desktop.
  - The same with the older version left declared by hand: whether the property is refused, dropped or read.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g508-every-file-bicraft-writes-against-the-published-schemas-2026-12-24).

### G526. Everyday measures against another engine (2026-12-24)

- **What.** 230 everyday measures written a second time in SQL agree with DuckDB's answers, 8,014 cells ([how](dev/dax-oracle.md#everyday-measures)). SQL settles what a question means; one rule of DAX is left to see.
- **Why it matters.** "Previous month" in the total of a table is a figure people read.
- **Left, for Desktop**: `CALCULATE([Units], OFFSET(-1, ALLSELECTED(Cal[Month]), ORDERBY(Cal[Month])))` in the rows and in the total of a table by month. Here the total adds up every month's previous one.
- **Where.** `crates/engine/src/preview_eval_window.rs`; the questions: `crates/engine/tests/model/everyday_tests.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g526-everyday-measures-against-another-engine-2026-12-24).

### G530. Text files: a code read as a number, fixed-width files, the files of statistics offices (2026-12-24)

- **What.** Text files as people and public offices write them are read, or remarked when a value may mean something else ([the rules](formats/data-sources.md#text-files-of-other-countries-g530-2026-12-24), [the page for people](guide/files.md)). 240 files drawn at random: each right or told; 333 public files agree with other readers. This row also holds what was left of G578 and G632.
- **Why it matters.** A CSV is the first thing most people load, and a value read wrong without a word is found too late.
- **Left, in BIcraft.**
  - **Zeros in front of a code, far down.** Get data looks at a local file's first 100,000 rows (`CHECKED_ROWS`, `crates/data/src/m/navigate.rs`). A column of whole numbers whose first `00123` comes later keeps its type: the code becomes 123, and neither the listing nor the load says it. The load already tells two cousins of this whichever row they are in: `rounded_columns` and `misgrouped_columns` of `Trace` (`crates/data/src/stamp.rs`), said by `crates/engine/src/refresh_cache.rs`. Same way: note a text with a zero in front that a numeric conversion read, tell the column and one value. To see it fail: 150,000 rows of `1`…, then `00123`. Mind the speed of the typed CSV path (`m/fastcsv.rs`, `m/convert.rs`). S.
  - **Fixed width past 256 MiB.** `Csv.Document` with places as `Delimiter` is evaluated whole, so a larger file is refused with the reason, where the same file with commas streams. Teach the block path of `m/fastcsv.rs` a list of places, then `Text.Trim`. Climate and census files are so made. M.
- **Left, waits for the owner.** Real files of Eurostat, INSEE, Destatis, ONS and the ECB: their hosts are refused by the network of the cloud sessions (tried again on 2026-12-31). Once allowed: list, load, compare each column's count, blanks and sum with Python's `csv`, as was done for the 333 others ([shapes found](formats/data-sources.md#shapes-of-real-files-g578-2026-12-24)). Keep no file. M.
- **Left, to see in Power BI Desktop.** Its origin, separator and types for the files of the ten countries; whether it promotes years to headers, skips title lines, keeps `01` as text, types a column blank in its first 200 rows; that our fixed-width, `Percentage.Type` and missing-mark queries load there, and the format it gives a percentage; whether `Number.FromText` reads `12-`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g530-text-files-as-ten-countries-write-them-2026-12-24).

### G502. The browser app outside Chromium (2026-12-24)

- **What.** Until 2026-12-23 the browser app and the embedded report had been tried in headless Chromium, and
  three tests of the control channel in Firefox.
- **Done (2026-12-24), branch `claude/other-browsers`.** The browser tests run in Chromium, Firefox and WebKit
  ([ci.md](history/ci.md#the-browser-tests)), fifteen in each, all passing on Linux with Chromium 159, Firefox 162.0
  (conda-forge's build) and WebKitGTK 2.52.6 (Ubuntu's). The pages drawn look the same in the three. Corrected:
  - *Firefox* took F6 and Ctrl+F6 for itself and the focus left the page: the sections could not be reached
    (`protocol::stops_browser_key`; `the_app_has_its_keys_before_the_browser` and, in Firefox,
    `the_page_says_what_the_focus_reached_in_a_browser`, both seen failing).
  - *Firefox* keeps Ctrl+Shift+P, marked reserved in its own table of keys: Alt+Q opens the palette in a browser
    (`the_palette_has_a_second_chord_in_a_browser`).
  - Ctrl+F and Ctrl+H, in every browser, were not kept from it where the app searches a text
    (`keyboard::finds`, `the_browsers_find_is_left_to_it_on_the_report`).
  - *WebKitGTK* names Shift+Tab `Unidentified`: Shift+Tab never left an embedded report
    (`a_frame_is_worked_by_keyboard_alone`, seen failing).
  - *WebKitGTK* holds the page's `frame-ancestors` against the PDF the page makes for Print, which it then may not
    print: Print did nothing and said it had printed. The PDF is saved and said to be downloaded
    (`print_bytes`; `a_frame_exports_what_its_token_allows`, seen failing), and so is one that has not
    loaded after 10 s: without that rule, WebKitGTK's PDF viewer never ends loading it (tried on a page of our own).
- **Looked at, nothing to correct.** Text through the clipboard both ways
  (`text_goes_through_the_clipboard_both_ways`); WebGL 2 drawn on the CPU, textures up to 16,384 pixels in both;
  downloads (Firefox opens a saved PDF in a tab of its own, its own setting); `print()` of a PDF's frame, which
  Firefox accepts. Memory of the browser with all its processes, a blank page then the app on the small
  `visuals.pbip`, two runs each: Firefox 470 then 733 MB, WebKitGTK 285 then 510 MB (drawn on the CPU).
- **Left.**
  - Safari, on a Mac or a phone, whose `safaridriver` the tests can use (`BICRAFT_WEBKIT_DRIVER`), not run: its
    clipboard, which it lets a page write only while a key or a click is handled, its PDF frame, Cmd keys.
  - Playwright's own builds of Firefox and WebKit: their download server was not reachable, and their protocols are
    not WebDriver.
  - Browsers with a window, on Windows above all: a driver's keys do not pass through the browser's own menus, so
    that Ctrl+F, Ctrl+M or Ctrl+H no longer opens anything of the browser's is read from the page (the key's
    default is prevented), not seen. Alt alone and F10, which show Firefox's menu bar on Windows and Linux, the
    print dialogs, and a graphics card's limits were not tried either.
  - The band "Visual queries are paused" (`crates/ui/src/optimize_ui.rs`) has the see-through fill the band of the
    roles had: read in the code, not seen. One word to change (`Tokens::band`).
  - The search button's tooltip still names Ctrl+Shift+P alone in Firefox.
  - Firefox and WebKitGTK are in no workflow; Chromium's job is written and has not run yet
    ([G39](history/gaps-done.md#g39-ui-control-channel-m116--done-on-bicraft-cli-serve-too-closed-2027-01-01)).
- **Done (2026-12-30), branch `claude/embedded-in-browsers`.** The tests of the embedded report pass on the code of
  0.16.0 in Chromium 159, Firefox 162.0.2 (conda-forge's; it found WebGL under Xvfb only on that machine) and WebKitGTK 2.52.6, and
  the rest of `browser_control` in Chromium. Corrected, both seen since 2026-12-24:
  - *The band of the roles* was see-through with nothing behind it: 1.1:1 in the light theme. It lies on the
    window's grey now (`Tokens::band`), as "Now viewing as" does, and its words go to a second line in a narrow frame, where
    their end was cut (`the_bands_over_a_report_alone_meet_their_contrast_in_every_theme`,
    `the_servers_banner_is_whole_in_a_narrow_window`, both seen failing). The contrast tests had a panel of the test
    harness under the app, which no window has: it is left out.
  - *A frame says what became of its file* beside the buttons, and to a screen reader: "Downloaded: …" or "Sent to your
    browser's print dialog: …", until the next export or another page (`a_frame_says_what_its_export_saved`,
    `a_frame_exports_what_its_token_allows` in the three browsers, both seen failing).
- **Where.** `apps/bicraft-cli/tests/browser_control/`, `apps/bicraft-web/src/{web,protocol}.rs`.
- **Effort.** S for Safari with a Mac.

### G516. Arabic and Hebrew cultures were not compared with Desktop (2026-12-24)

- **What.** Thirteen cultures written from the right hold CLDR 48's data; the short dates and separators of the Arabic ones and he-IL are those Desktop wrote ([locales.md](formats/locales.md#arabic-and-hebrew-2026-12-24)). The rest was not compared.
- **Why it matters.** A date or an amount written otherwise looks foreign to its reader; Persian years are another calendar.
- **Left.**
  - `FORMAT(1234.5, "Currency", "ar-SA")`, `"Long Date"`, `"Long Time"` for ar-SA, ar-EG, ar-AE, ar-MA, ar-JO, he-IL, fa-IR, ur-PK, ps-AF.
  - `FORMAT(DATE(2025, 3, 1), "Short Date", "fa-IR")`: 2025/3/1 here, 1403/12/11 if solar. Then the solar calendar is to be written, M (`crates/locale/src/calendar.rs`).
  - A text column `٠٣/٠١/٢٠٢٥` and `١٬٦٣٤٫٣٢` typed as a date and a number in Power Query: an error here, as .NET documents.
  - The first day of the week of a date slicer in ar-SA and he-IL.
- **Where.** `oracles/locale-oracle/gen_data.mjs`, `crates/locale/src/data.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g516-arabic-and-hebrew-cultures-were-not-compared-with-desktop-2026-12-24).

### G517. A day of work in Arabic: what is left (2026-12-24)

- **What.** Left by a day of work on Arabic, then Hebrew data, and true of other languages.
- **Why it matters.** A reader types a name without its accents or vowel marks and is told that there is none.
- **Left.**
  - **Search.** Lists of values compare small letters alone: the dropdown slicer (`crates/ui/src/slicer_dropdown.rs`), the values of the Filters pane (`crates/ui/src/filters_pane.rs`), the search over every value of `visual.rows {search}` (`crates/engine/src/visual_rows.rs`), BIcraft List slicer (`crates/engine/src/table_pack/slicer.ts` and its Rust twin).
    Leave out the marks over and under letters on both sides (decompose, then drop them), and take the forms of alef as one. Only the search: a value chosen is still chosen by its exact text. What Desktop's own slicer does is not known and changes no file: BIcraft may find more.
  - **Words.** BIcraft writes `by`, `and`, `Total`, `All`, `Increase` in nine languages (`SUPPORTED_LANGUAGES`, `crates/engine/src/ui_lang.rs`), in English elsewhere, so that an automatic title mixes two: `إجمالي المبيعات by المدينة`. The same words name what a PDF tells a screen reader (marked there as English), and the towns of a map.
    Some 200 phrases a language, by a translator, Arabic and Hebrew first.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g517-a-day-of-work-in-arabic-what-is-left-2026-12-24).

### G560. Averages of equal decimal numbers that do not tie (2026-12-24)

Found by the nightly comparisons at full length
([G319](#g319-the-build-and-test-time-of-the-workspace-2026-12-23)).

- **Gap.** `AVERAGE` of a decimal column is its sum divided by its count, and the sum is rounded: of 30 products
  sold 1 to 30 times at 0.1 each, four (3, 6, 12 and 24 sales) average 0.10000000000000002, so
  `TOPN(1, …, [Average])` keeps those four and not the 30. Every path of BIcraft gives the same rows, so no
  comparison fails. `AVERAGEX` gives 0.1 for all of them since 2026-12-24.
- **What the documentation says.** Decimal numbers are approximate, `RANKX` may rank equal ones apart, and
  `ROUND` or a fixed decimal number avoids it
  ([data types](https://learn.microsoft.com/power-bi/connect-data/desktop-data-types)). It does not say how an
  average is rounded.
- **To settle in Desktop.** The 30 products above, with `AVERAGE(Sales[Price])` and `AVERAGEX(Sales, Sales[Price])`:
  how many rows `TOPN(1, …)` keeps with each. If all 30 tie with `AVERAGE`, the grouped scans need the least and
  the greatest value of each group beside its sum (`Acc::Float` in `preview_eval_storage.rs`, `spread` in
  `preview_eval.rs`), or its rounding error.
- **Left, in BIcraft.**
  - Done since: two groups that hold the same decimal numbers in another order have the same sum, exact and rounded once ([G772](#g772-sums-of-doubles-what-is-left-2026-12-24)).
  - In `every_way_to_a_visuals_rows_gives_the_same_windows`, 4 to 6 % of the windows are refused by the reference
    ("the matrix's subtotals could not be evaluated") and so are compared with nothing. The refusal does not say
    why (`subtotals_reason` is dropped in `visual_rows.rs`). Read in the code, not tried: one level that fails, such
    as a grand total past Currency's limit, refuses them all.
- **Where.** `crates/engine/src/preview_eval.rs` (`Bounds`, `spread`), `preview_eval_storage.rs`,
  `preview_eval_same_tests.rs`.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](dev/desktop-session.md#done-on-2026-12-28)).** `AVERAGE`: 4 products tied, as BIcraft. `AVERAGEX`: **4 as well**, where BIcraft gives 30: it differs by the last bit there as `AVERAGE` does.
- **Corrected 2026-12-28, branch `claude/desktop-values`.** `AVERAGEX` is the sum divided by the count as `AVERAGE` is, by both engines: 4 products. The bounds that held an average between its values are gone, and so is the rule that
  took the average of a decimal constant for the constant. `an_average_is_the_sum_by_the_count`, seen failing. What Desktop's 4 says of its sums is in [G772](#g772-sums-of-doubles-what-is-left-2026-12-24). **Left**: the windows of the second point above.
- **Effort.** S to try in Desktop, S to M for the scans.

### G504. Saves cut short: what is left (2026-12-24)

- **What.** A save is the old file or the new one, whole, whatever stops it, and unsaved edits are offered back ([recovery.md](dev/recovery.md#saves-that-are-cut-short)). 200 rounds of kills for each kind of file, a file system of 24 MB filled up and a thousand drawn sequences of two programs lost nothing on Linux.
- **Why it matters.** Windows renames and locks files by other rules: a folder another program holds cannot be renamed, and the save is then undone.
- **Left.**
  - Windows and macOS: `BICRAFT_CRASH_ROUNDS=200 cargo test -p bicraft-cli --test crash`.
  - Windows: save a project while an editor holds one of its files open without sharing; save on a full volume; the recovery journal restarted while it is locked.
  - Windows: the same project open in Power BI Desktop, saved by both in turn; a project in a OneDrive folder while it synchronises.
  - Two machines on one shared folder: only the comparison before each save protects.
- **Where.** `crates/env/src/changes.rs`, `files.rs`, `crates/engine/src/recovery.rs`. Close to G684.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g504-saves-cut-short-what-is-left-2026-12-24).

### G528. Everyday Power Query queries: what is left (2026-12-24)

- **What.** 155 everyday Power Query queries agree with tables worked out apart (`crates/webdata/tests/everyday_queries.rs`). These answers rest on public pages that say nothing.
- **Why it matters.** An XML source made in Desktop, `Source{0}[Table]` or `Source{[Name = "…"]}[Table]`, fails here with "The field 'Table' of the record wasn't found".
- **Left.**
  - `Xml.Tables` of a few small documents (one child, repeated children, attributes, mixed): when its table has a row per kind of child with `Name` and `Table`. Then `crates/data/src/m/lib/xmldoc.rs` follows, S.
  - `Number.From("")`, `Date.FromText("")`, a column of empty texts or of one space changed to each type: null here for the empty text, an error for the space (`empty_is_null`, `convert.rs`).
  - `null[a]?` and `null{0}?`: errors here; Desktop's own Combine files query writes `[Attributes]?[Hidden]?`, which hints at null.
  - The type of the columns `Table.Pivot` makes, with and without an aggregation: none here.
  - `Table.RenameColumns(#table({"A", "B"}, {{1, 2}}), {{"A", "B"}, {"B", "A"}})`: the names are swapped here; Desktop may refuse.
  - `Comparer.Equals(Comparer.OrdinalIgnoreCase, "Straße", "STRASSE")`, and `"ı"` with `"I"`: equal here (`cmp_text`, `crates/data/src/m/eval.rs`), likely apart there.
  - `Duration.TotalSeconds(#duration(0, 0, 0, 0.1))`: 0.09999999999999999 here.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g528-everyday-power-query-queries-what-is-left-2026-12-24).

### G532. Exported files opened by other programs: what is left (2026-12-24)

- **What.** Exports to XLSX, CSV, PDF and VPAX were read by six free programs, and what they read wrong was corrected ([export-data.md](formats/export-data.md#xlsx-read-by-other-programs-2026-12-24)). The programs most people open them with were not at hand.
- **Why it matters.** A workbook that Excel repairs on opening, or a date it shows wrong, is seen at once.
- **Left.**
  - **Excel**: a long date (`[$-F800]`), widths, dates before March 1900 written as texts, a text that starts with `=`, pasted with its `'`.
  - **Acrobat**: links to a web address, to a bookmark's page and to a drillthrough's.
  - **DAX Studio and VertiPaq Analyzer**: a `.vpax` of `bicraft-cli vpax` opens and its sizes show.
  - **Power BI Desktop**: whether its CSV guards a column's name that starts with `=`, or a text after a tab.
- **Kept.** Brackets around Arabic text copied from a PDF with poppler come turned; browsers turn them back. A file that suits one is wrong in the other (tried on 2027-01-01).
- **Where.** `crates/engine/src/export_data.rs`, `crates/render/src/pdf.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g532-exported-files-opened-by-other-programs-what-is-left-2026-12-24).

### G536. The release files on Linux distributions (2026-12-24)

- **What.** The archive and the AppImage had been run on Ubuntu only, and nothing kept the glibc they need
  from growing.
- **Done (2026-12-24), branch `claude/linux-distributions`.** Both built on Ubuntu 22.04 with `cargo xtask dist` and run in
  containers of Debian 13, Ubuntu 22.04, 24.04 and 26.04, Fedora 45, Arch and Alpine 3.25: what each
  needs and what was tried is in [desktop.md](history/desktop.md#what-each-distribution-needs). Corrected:
  - `dist` refuses programs, or libraries of the AppImage, that need a newer glibc than 2.35 (`--any-glibc`
    for a local build; `the_programs_need_no_newer_glibc_than_documented`);
  - without a session, or with one that does not answer, the app printed a source path of the machine that built
    it: it says which variable names the session and what to do (`window_libs::no_window`);
  - a package was named twice in the Arch line for a Wayland window drawn with OpenGL;
  - on Alpine, `install.sh` copied everything before it failed, and the AppImage said "not found": both say
    that glibc is needed, and nothing is installed.
- **Proposed, for the maintainers (no workflow was changed).** In `release.yml`, after `dist` on Linux, a job per image
  (`debian:stable`, `ubuntu:24.04`, `fedora:latest`, `archlinux:latest`) that downloads the archive, runs `bicraft-cli --version`,
  `new-project`, `validate-model` and `bicraft --render`, then installs the packages of the table and Xvfb and
  opens the window as `xtask/src/dist/smoke.rs` does; and `alpine:latest`, where `install.sh` must refuse. The glibc check
  needs no change there: `dist` makes it.
- **Done (2026-12-31).** One main category, Office: a menu shows the app once (decided by the maintainers on 2026-12-31).
- **Left.**
  - Waits for the owner: a release job that runs the Linux files on the five distributions, in containers.
  - Fedora, Arch and Debian with only the packages the app names: their package servers were not reachable from
    the machine used, so ready-made desktop images stood in.
  - A person in a real GNOME or KDE session: the file manager's double click, the icon in the dock, the portal's
    file dialog, a screen moved between two scales, a graphics card.
  - glibc 2.34 (RHEL 9 and its rebuilds) lacks only the 2.35 versions of `hypot` and `hypotf` (read from the
    programs' symbols): building on such a system, or without those two, would add it. S.
  - No build of the app for musl, so none for Alpine (decided by the maintainers on 2026-12-31): a window's libraries are loaded at run time, which a static program cannot do. `install.sh` and [desktop.md](desktop.md) say so.
- **Where.** `xtask/src/dist/mod.rs`, `libs.rs`, `packaging/linux/`, `apps/bicraft-desktop/src/window_libs.rs`.
- **Effort.** S for the job.

### G538. Files of the released versions: what is left (2026-12-24)

- **What.** Files, settings and edits waiting to be recovered of older versions are read by the current one: samples of eight versions are tested on Linux (`crates/engine/tests/files/older_versions_tests.rs`), and a setting that a version does not know is written back. G1050 is joined to this entry.
- **Why it matters.** An update that loses settings or unsaved work is lost work.
- **Left, on Windows, then on a Mac**, with the published installers ([not tried so far](releases/0.16.0.md)).
  - Install 0.14.0, then 0.15.2; make a project and a `.pbix`, leave an edit unsaved; install the current version over it. Look at: settings, recent files, the edits offered, the entry of the Start menu, two windows on one file, the same figures. Then go back.
  - Open in Power BI Desktop a file saved by one version, then by the next.
  - A loss is corrected before the next release; none closes this entry.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g538-files-of-the-released-versions-what-is-left-2026-12-24).

### G482. Folded queries whose source still answers otherwise than its rows (2026-12-24)

- **What.** What a query folds must give what it gives over the rows imported. Random queries over difficult tables agree on PostgreSQL, MySQL, MariaDB, SQL Server 2017 to 2022, ClickHouse, Trino and Db2 ([data-sources.md](formats/data-sources.md), *Compared on real databases*).
- **Why it matters.** A count or a group other than the rows', without a word.
- **Left, seen on those servers.**
  - MySQL and MariaDB: a date with a zero month or day (`2020-00-10`) is null for M and a value at the source: `c >= DATE '0001-01-01'` lets it through, so a folded `COUNT` or group has one more (`crates/mysql/src/sql.rs`). It takes a server whose modes allow such dates.
  - PostgreSQL: a native query that later steps fold over (`EnableFolding`) does not say its columns' collations; one that finds unlike texts equal groups them as one. Do not fold a group, a join or a comparison of its texts where the database has such a collation (`collisdeterministic`, `crates/postgres/src/sql.rs`).
  - ClickHouse: an `IN` of decimals inside a row expression may be an error (code 69); equalities joined by `OR`, as elsewhere there.
  - The test of the editor's windows fails at times on ClickHouse and Trino by the last digits of an average near 10^14 (0.012 where it allows 0.01): a bound in proportion to the values.
- **Left, not reached.** Oracle and Exasol: free images whose vendors' terms the owner has to accept (`oracle.sh` and `exasol.sh` are ready). Snowflake, Databricks, BigQuery, Redshift, Azure SQL, SAP HANA: an account. Compare first the order of `NaN`, sums past 64 bits and the types of a union's columns, by `testsupport/folding.rs`.
- **In Desktop.** Whether a folded `Table.Group` gives its aggregates the type `any`, as here, or the source's.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g482-folded-queries-whose-source-still-answers-otherwise-than-its-rows-2026-12-24).

### G571. Time functions: what only Desktop can settle (2026-12-24)

- **What.** The time functions follow the reference over odd calendars (fiscal, ISO weeks, 52 and 53 weeks, days missing), imported and over a live source ([the readings](formats/dax-functions.md#odd-calendars)). Where the pages leave a doubt, a reading was taken.
- **Why it matters.** Each reading that Desktop does not share is a wrong figure on that kind of calendar.
- **Left, for Desktop**, on the models of `crates/engine/tests/odd_calendars/expected.json`:
  - `DATESBETWEEN` and `DATESINPERIOD` from a start with a time (`NOW()`), and `DATEADD` over dates with times;
  - `OPENINGBALANCEMONTH` when the table lacks the last day of the month before;
  - `"2/29"` as a year's end; the year ends written with a month's name, and `3/6` in a model without a culture;
  - `FIRSTNONBLANK` over a date table that only an inactive relationship leaves dates out of.
- **Answered (Desktop 2.161.851.0, 2026-12-28).** Last year over days that do not follow each other is refused, and so it is here; February 28 a month back and a year that ends on 2/28 are as ours.
- **Where.** `time_intelligence`, `shift_blocks` in `crates/engine/src/preview_eval.rs`; `year_end_text` in `preview_eval_math.rs`.
- **Priority.** P3: what most calendars meet was asked.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g571-time-functions-what-only-desktop-can-settle-2026-12-24).

### G572. A page against SQL: what is not settled or compared (2026-12-24)

- **What.** 330 pages over three synthetic models show the numbers and the orders SQL gives
  ([page-sql.md](dev/page-sql.md)); two defects found that way are corrected, and what only Power BI Desktop can settle, or was
  not drawn, is listed here.
- **Corrected (2026-12-24).**
  - A slicer did not list "(Blank)" for the rows of a related table whose key matches nothing, so they could not be
    chosen, while Desktop asks for `VALUES(column)`, which holds it ([interaction-oracle.md](dev/interaction-oracle.md), rule 3;
    `crates/engine/src/preview_slicer_items.rs`).
  - A chart with a legend or small multiples, or a matrix with columns or several levels, sorted by a value followed the largest (ascending: the smallest) piece of each
    member. It now follows the member's value whole, level by level in a matrix
    (`crates/engine/src/preview_axis_order.rs`).
- **Left, for Power BI Desktop (not available where this was done).**
  - Rows unmatched through an inactive relationship only: they give their dimension a blank member, as Microsoft's guidance says,
    since 2026-12-24; what Desktop shows is [G742](#g742-the-blank-member-of-an-inactive-relationship-what-waits-for-desktop-2026-12-24).
  - Whether a table or a chart of columns alone, and "Show items with no data", list the blank member of unmatched rows.
    BIcraft lists it in slicers only, elsewhere when it has a value.
  - The order of the categories of a chart sorted by an average or a distinct count with a legend, taken here from the
    category's own value.
  - Whether a single-select slicer with nothing selected starts on its blank item when it has one, since that is the first
    of its list; BIcraft does.
  - A calculation that walks an axis of negative numbers and a blank: it follows `ORDERBY`'s documented order (blank after the
    negative numbers) while the axis draws the blank first, so `PREVIOUS` is not always the mark at the left.
- **Done (2026-12-26, branch `claude/wrong-answers-measures`).** A slicer over several tables has the blank item of the one that leads to the others
  (rows of sales whose product is unknown: "(Blank)", "(Blank)"), and a slicer sorted downwards of which the first rows are read has it last and counts it. Test: `every_slicer_offers_the_blank_item`. A slicer over
  tables none of which leads to the others still keeps the items their rows hold.
- **Not compared.** Hierarchy slicers, clicks on a matrix cell or in a small multiple, charts drilled or expanded, pies with
  details, treemaps, waterfalls, KPIs and gauges, DirectQuery, roles; what the HTML viewer draws from the same data.
- **Effort.** S for the slicers, S to M for each kind of visual added to the comparison.

### G584. Every DAX function at its edges: what only Desktop can settle (2026-12-24)

- **What.** 13,325 calls of 343 functions with blanks, zeros, extreme numbers, old dates, ties and empty groups are compared with the public pages ([how](dev/dax-oracle.md#every-function-at-its-edges)). 840 are settled by no page: the corpus (`crates/engine/tests/dax_edges/cases.json`, the cases `{"?": reason}`) only asks that every way gives one answer.
- **Why it matters.** Some are in ordinary reports: a maximum over an empty group, a rounding at the last digit.
- **Left, in the DAX query view**, the likeliest first ([all of them, and what BIcraft gives](formats/dax-functions.md#every-function-at-its-edges)). Most need no table and go in one `EVALUATE ROW(…)`:
  - `FLOOR(0.3, 0.1)`, `QUOTIENT(0.6, 0.2)`, `LEFT("abc", 1.7)`, `BITAND(12.9, 7)`, `ACOSH(BLANK())`, `HOUR(-0.25)`, `EDATE(BLANK(), 1)`;
  - `MAXA` and `MINA` of a group without a value, `MEDIANX` over a blank, `RANK.EQ` of a value that is not there, `STDEV.S` of one amount;
  - `GCD(9007199254740992, 1)`, `PERMUT(0, 0)`, `REPT("a", 0)`.
- **Known.** Nine edges asked of Desktop 2.161.851.0 on 2026-12-28 are followed, `ROUND(1.005, 2)` and the deviation of one row among them (`tests/documented/desktop.json`).
- **Where.** `crates/engine/src/preview_eval_math.rs`, `preview_eval_calc.rs`; `oracles/dax-edges/`. An answer like ours settles the case; another corrects that function.
- **Also left** (G585 is joined to this entry).
  - Date literals ([the rules](formats/dax-functions.md)): `DT"2024-02-29"`, `dt "2024-02-29"`, `dt"2024-02-29T6:07:08"`, `dt"1850-01-01"`, a fraction of a second, a zone.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g584-every-dax-function-at-its-edges-what-only-desktop-can-settle-2026-12-24).

### G568. A server attacked by its own tests: what is left (2026-12-24)

- **What.** `bicraft-cli serve` is attacked by its own tests: requests, paths, sign-in, other sites, files that swell, time, disk ([security.md](dev/security.md)).
- **Why it matters.** Who wrote the defence also wrote the attack; everything ran on loopback, on Linux.
- **Left.**
  - An outside firm or person tries a server with the chart, an ingress and a sign-in proxy, by [the list of attacks](history/server-attacks.md) and beyond it.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g568-a-server-attacked-by-its-own-tests-what-is-left-2026-12-24).

### G566. No reader sees a row a role hides (2026-12-24)

- **What.** Nothing a server's reader can ask gives away a row that a role hides, judged on random models and reports (`crates/mcp/tests/http_viewer/unseen.rs`, and the twins of G1080's judge; [the rules](dev/auth.md#model-roles)).
- **Why it matters.** Where the service tells more or less than BIcraft, a report moved from one to the other surprises its author.
- **Left, in the Power BI service**: a report with a role on a dimension and a page filter that names a hidden member, opened by a member of the role: what the filter pane and the network answers hold, and the message of a visual over a hidden column. More hidden there: hide it here.
- **Decided (2026-12-31).** What an author types (titles, texts, the bounds of a filter on numbers or dates, a condition on a measure) is shown to readers as written ([auth.md](dev/auth.md#values-and-sizes-they-are-not-told)).
- **Where.** `crates/engine/src/role_values.rs`, `role_metadata.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g566-no-reader-sees-a-row-a-role-hides-2026-12-24).

### G546. Limits still without a word (2026-12-24)

- **What.** Every limit of a visual is said on it, in nine languages, but for these ([render.md](dev/render.md#limits-of-bicrafts-own-visuals)).
- **Why it matters.** A histogram of 200,000 orders counts 30,000 of them: the note says it, the axis does not.
- **Left.**
  - **In BIcraft**: the engine groups every row for a histogram, a box plot, a Marimekko and a 100 % area as it does for the cells of a Scatter+ (G1403), so their figures are of all rows; the line "First rows only" then goes.
  - **In Power BI**: call `fetchMoreData` (`crates/engine/src/chart_pack/base.ts`, `bvis/host.ts`) up to what it gives, and keep the note past it.
  - **Marks past `MAX_PRIMS`** (20,000 in `bvis/host.ts` and `table_pack/host.ts`, 40,000 in `chart_pack/base.ts`) are cut without a word: a box plot of many boxes with hundreds of outliers each. Say it on the line under the drawing.
  - **In Desktop**: that `metadata.segment` is set past 30,000 rows, and that a visual of 30,000 rows draws in the time given.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g546-limits-still-without-a-word-2026-12-24).

### G594. A report of a hundred pages: what is left (2026-12-24)

- **What.** A bookmark holds the page the reader is on, and the slicers synced with those it holds follow on the other pages ([pbir.md](formats/pbir.md#the-pages-a-bookmark-holds)). That rests on the public documentation, not on a file of Desktop's.
- **Why it matters.** A bookmark made in BIcraft should do the same in Power BI.
- **Left**, in Power BI Desktop: a PBIP of two pages with synced slicers; make a bookmark, save, and compare `bookmark.json` (the pages in `explorationState.sections`, `activeSection`) with BIcraft's; change the slicers, apply it from the other page, and see which slicers moved. Then open the report of `crates/engine/examples/many_pages.rs`.
- **Kept.** A page turned describes every page again: 0.29 s on one core for 100 pages and 2,170 visuals. Keeping the descriptions was weighed on 2026-12-31 and left: some 100 MB for each reader, and a part of their key forgotten would show a page that is no longer so.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g594-a-report-of-a-hundred-pages-what-is-left-2026-12-24).

### G542. Two people on one report for a day (2026-12-24)

- **What.** The editors of a server's workspace share one session: what one does while the other works must
  show for both, and nobody's change may go without a word
  ([web-deployment.md](dev/web-deployment.md#concurrency-on-one-workspace), "Two editors on one report").
- **Done (2026-12-24, branch `claude/two-editors-day`).** Found by acting at random, and corrected:
  - Undo took back the last change whoever made it, and one's edit threw away the other's redo. A step now
    has an author (`crates/engine/src/history.rs`); one's own is merged out of the session as it is
    (`history_merge.rs`), or refused where the other changed or uses the same thing.
  - A formula or a query edited while the other changed it replaced theirs unseen (`expected_expression`).
  - Opening another file, or starting a new model, dropped the other's unsaved edits and their history.
  - A recovery journal replayed an undo that went back past its last copy as an undo of the whole copy:
    edits made before an import or a refresh were lost.
  - A page whose request was carried out but whose answer the network lost said only that the server could
    not be reached, with the browser's stack.
- **With the undo of G478 (2026-12-24, branch `claude/merge-tools-again`).** A step knows its author and the
  stored rows it is over, so one's own undo goes back past the other's save: the rows that save dropped come
  back, the other's edits stay, and made again the session is the saved file. Where the session merges both,
  it is over the kept rows that hold the most of its tables. An atomic batch that opened another file and failed
  forgot that a step was someone else's: the next undo would have taken back both.
- **Done (2026-12-31, branch `claude/server-for-a-team`).** What a dialog or a script writes back from what it read keeps what the other did since, or is refused where both changed the same thing: any command takes `read_revision`,
  which the app's dialogs and scripted TMDL tabs send on a server ([web-deployment.md](dev/web-deployment.md#concurrency-on-one-workspace)). Tests: `a_list_written_back_keeps_what_the_other_changed_since_it_was_read`, `a_dialog_of_a_shared_session_says_when_it_was_read`. After a restart the workspace opens its last file by itself (G518).
- **Left, in BIcraft.**
  - Changes older than the undo history (100 steps, 256 MB) are not told apart: such a write replaces them.
  - When one editor's undo needs the rows from before a save and another's edits those loaded since, only one
    set is open: the tables of the other are read from their source, or are empty until a refresh.
  - Two document tabs on one file are two sessions: the second save is refused (`file_conflict`), and its
    author has Save As or starting again from the file; the merge of G486 is not offered there.
  - Callers the server does not tell apart (no authentication, two windows or an agent of one person) share
    their undo.
  - A refusal is worded in English by the engine, in a French window too.
- **Not tried.** Firefox and WebKit, Windows, macOS, an identity provider's own proxy.
- **Where.** `crates/engine/tests/model/two_editors_tests.rs`, `crates/mcp/tests/http_viewer/editors.rs`,
  `apps/bicraft-cli/tests/browser_control/editors.rs`.
- **Effort.** S for each.

### G582. Workbooks that Excel itself saved, and sheets compared with Desktop (2026-12-24)

- **What.** Workbooks of openpyxl, xlsxwriter, pandas, `xlwt` and LibreOffice are read as other readers read them, in five formats ([workbooks.md](formats/workbooks.md), [the page for people](guide/files.md)). No file saved by Excel was at hand, nor was Desktop. This row also holds what was left of G583.
- **Why it matters.** Excel writes most of the workbooks people load.
- **Left, with Excel** (no account of ours has one): the same synthetic workbook (dates of both systems, times, errors, a table, a named range, merged cells, formulas, a protected structure) saved as `.xlsx`, `.xlsb`, `.xls` and `.ods`, then `source.navigate` and `query.preview` on each: same items, rows and types. `.xlsb`, and tables in `.xls`, rest on the specification and on our own writer; the error cells of an `.ods` are known from LibreOffice alone.
- **Left, in Power BI Desktop.**
  - Learn says that Power Query follows a sheet's `dimension`: Desktop would keep blank formatted rows and columns that BIcraft drops, and lose cells outside a wrong `dimension` unless `InferSheetDimensions` is true (`crates/data/src/m/lib/source.rs`).
  - The items of defined names (`Print_Area`, whole columns), a chart sheet; the day and type of a time cell; `_x000D_`; a formula whose result is an empty text; the first rows it promotes; `00123` in a column of texts.
  - `.xls` and `.xlsb`: names (`Data$`?), types, headers. Whether an `.ods` is refused: a query that loads here may not load there.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g582-workbooks-as-people-make-them-2026-12-24).

### G616. The next Rust and the dependencies, what is left (2026-12-24)

The code passes with Rust 1.99.1 and 1.100.1 ([ci.md](history/ci.md#the-next-rust-2026-12-24),
[G475](history/gaps-done.md#g475-checks-that-fail-on-the-merged-tree-of-2026-12-23-2026-12-23-closed-2026-12-24)); this is what that work did not do.

- **The pin.** CI, the nightly, Kubernetes and plan-check workflows and the image (`deploy/docker/Dockerfile`, by digest) still
  name 1.99.1. Nothing in the code holds them there; a workflow change is a change of its own.
- **Not run.** The tests with 1.100.1 on Windows and macOS (clippy only, from Linux, with a stub for the C compiler), the
  nightly path, the browser tests, the release profiles.
- **Two versions of one crate: nothing to do here.** `Cargo.lock` holds 37 versions beyond the first of a crate, 39 before this work. Those left are asked for by
  the crates BIcraft uses, and no compatible update removes one: winit 0.30 (`calloop`, `rustix`,
  `smithay-client-toolkit`, the `objc2` family), `winauth` (`base64` 0.10, `getrandom` 0.1), wgpu (`rustc-hash` 1),
  swc (`petgraph`, `hashbrown`), `png` (`miniz_oxide`). A whole `cargo update` would bring the count to 42
  (`windows-sys`, `windows-link`, `cpufeatures`): it was not done.
- **Compile time.** The engine's library is the longest unit and nothing in it stands out
  ([ci.md](history/ci.md#the-next-rust-2026-12-24)): only a smaller crate would shorten it, by moving a part with few ties,
  such as the packaged visuals, below it. Not tried.
- **Effort.** S for the pin; L for the engine cut in two. **Priority.** P3.

### G590. Incremental refresh applied: what is left (2026-12-24)

- **What.** `model.refresh` applies incremental refresh policies when asked to, real time included as far as rows can be held ([model-objects.md](formats/model-objects.md#the-policy-applied)); three simulated years are compared with an independent program (`testsupport/policy_years.rs`).
- **Why it matters.** A PBIX refreshed so holds one partition a period: if Desktop refused it, the author would lose the way back to it.
- **Left, in Power BI Desktop.**
  - A PBIX after `model.refresh {apply_refresh_policy: true}`, and a PBIP whose TMDL declares the ranges: does each open, with the same values, and what does its own refresh do with the partitions? Refused: BIcraft warns before it applies a policy to a PBIX. Accepted: [limits.md](limits.md) and the guide say so, and the server may apply it unasked.
  - A wide table (201 columns) saved from three partitions, whose dictionaries are made in one go: same values, and a refresh there (from G490).
- **Left, with an account of the service.** A stretch of the archive never read (read once here), a year held when the policy turns to months (read again here, by months), the archive's start when only complete periods are refreshed (counted here from the current date), and the text of its `RefreshBookmark`.
- **Kept.** The policy is applied once a refresh is asked to, by our server too (decided by the maintainers on 2026-12-31). The rows of *real time* are read at each refresh, not at each question: a live partition beside imported ones would be L, and nobody asked for it. The table is encoded whole again at each refresh.
- **Where.** `crates/engine/src/refresh_ranges.rs`, `refresh_cached.rs`, `refresh_pbix.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g590-incremental-refresh-applied-what-is-left-2026-12-24).

### G534. Own visuals and templates with any data (2026-12-24)

- **What.** BIcraft's visuals and the templates were drawn with one row, none, thousands, long names, blanks, negative and huge values ([what the templates keep to](dev/templates.md#what-each-template-keeps-to)). One false reading is left.
- **Why it matters.** A grid without a risk looks like the worst one.
- **Left.** In the Spec visual, a colour (or a size) by value places each value between the least and the greatest, and gives 1, the darkest, when they are equal (`t_of`, `crates/render/src/spec.rs`, and its twin in `crates/engine/src/spec_visual/spec.ts`): right for one category of 40, wrong for zeros.
  Give the lightest when every value is 0. To see it: `template.new {"id": "project-portfolio"}`, every risk closed (`Risk[Open]` false), page *Budget and risks*. A test in both drawers, and a new version of the visual.
- **Elsewhere.** What Desktop does of three looks of Power BI's visuals is in G146; `metadata.segment` is point 8 of G1042.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g534-own-visuals-and-templates-with-any-data-2026-12-24).

### G592. Calculation groups everywhere: what is left (2026-12-24)

- **What.** Calculation groups, selection expressions, dynamic formats and field parameters give what the same measures rewritten by hand give, in every visual, sparklines, trees and influencers included (`crates/engine/tests/report/calc_groups_same_tests.rs`; [how](dev/engine.md#calculation-groups)). Three rules rest on the public page alone.
- **Why it matters.** A subtotal shown here and blank in Desktop is a difference a reader sees.
- **Left, for Desktop.**
  - **Subtotals** of a measure grouped by a calculation group: the page says they are hidden unless the model's `selectionExpressionBehavior` is `visual`; the engine returned them in a query (`cg-rollup` of `tests/dax_coverage`), and BIcraft shows them.
  - **Selection expressions**: a card with no item chosen, then two; `CALCULATE([Total], ALL(Show))` in a group that has a `noSelectionExpression`, applied once here.
  - `SUMX(VALUES(Town[Land]), SELECTEDMEASURE())` in an item: filtered by the row here.
- **Where.** `crates/engine/src/preview_eval_calc.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g592-calculation-groups-everywhere-what-is-left-2026-12-24).

### G620. The merges of the morning of 24 December (2026-12-24)

- **What.** The merges `7a7d7d18d..lead-merge-1224b` (`086fc9406`), read as [G596](history/gaps-done.md#g596-the-engine-after-a-night-of-merges-2026-12-24-closed-2027-01-01)
  and [G598](history/gaps-done.md#g598-review-of-the-server-the-files-and-the-app-after-the-merges-of-2026-12-23-and-24-2026-12-24-closed-2026-12-24) read those before
  them: each one that touches code made again and compared with what was committed (`git show --remerge-diff`),
  then what two lots mean together where they meet. The conflicts had lost nothing but one rule (the workbooks'
  types, below).
- **Found and corrected (2026-12-24,** branch `claude/review-morning-merges`**).** Each has a test seen failing without its
  correction:
  - **Undo × incremental refresh.** A refresh that applied a policy to a PBIX was a step whose undo gave the table its old
    partitions back: the next save loaded it from its definition, without its archive, or was refused. So was the save of
    edits a `force` refresh had left unsaved, and a failed batch left the old partitions in the session. The history's
    states and the live model take the new partitions with the rows (`history::refreshed`).
  - **The query a policy holds.** Once the policy is applied to a PBIX, the table's query is in `sourceExpression` alone, and
    what reads the partitions' M did not see it: `redact` left the server's and the database's names in the copy, `unused`
    counted a query it reads as unused, `sources.*`, renames and validation passed over it. In a project the
    policy's copy was preferred to the partition's text and followed neither `sources.rebase` nor `partition.set`: a refresh by
    ranges read the old source (`refresh_policy.rs`: `query_of`, `own_texts`, `each_text`, `follow_query`).
    The polling of detect data changes did not follow a renamed table.
  - **Memory of a write × ranges.** The rows stored and those put together beside them were counted once, after both had
    been held (`ranges_data`).
  - **Kept values of deep measures × selection expressions.** Their key left out the filters `ALLSELECTED` restores when a
    group's `multipleOrEmptySelectionExpression` or `noSelectionExpression` reads them (`CalcGroup::expressions`).
  - **Types told by branch × calculation items.** The type of a measure was its own, whatever the item in force: `([Amt] +
    [Units]) / 7` under `SELECTEDMEASURE() * 0.5` was cut to four decimals, a Currency (`type_under_items`).
  - **`ALLSELECTED` in a calculation item, a selection expression or a function of the model** restored no filter in a DAX
    query whose measures do not name it: a share of the selection was a share of all (`measure_facts_of`).
  - **A decimal column blank on every row, beside a Currency**, passed for whole numbers in the sums of terms, and a
    division of them was cut to four decimals (`preview_eval_linear.rs`); found by the random comparisons with
    new seeds, there before these merges.
  - **Workbooks × the check of the types.** The merge kept a sheet's remarks and lost what the rows past the 200th say of the
    types, which text files had just got: decimals were rounded, `2A` lost, late columns texts (`Check::add_cells`).
  - **The HTML viewer's spoken table × dynamic formats (G345).** Its values had the whole visual's format, not each its own.
  - **Unknown commands.** `bicraft-cli run` answered with a call of `list_commands`, which only an MCP client has.
  - **Tests.** Two failed on the merged tree: the undo property test compared the rows kept beside a project
    with a `model.bim`, which has none; the Parquet type steps expected a load to fail where a currency out of
    range is now an error of its cell (G586). Four comments did not say what the code under
    them does.
- **In the random comparisons.** Amounts are Currency in half of the models of `calc_groups_same_tests.rs`.
- **Looked at, and right.** The settlement of the command line's options, the memory pool of a write beside that of small
  models, the readers' revisions of a file, the viewer's seven languages (each phrase in each, `PAGE_LANG`), the
  caches a calculation group turns off.
- **Left, here.**
  - A table all of whose partitions are ranges is not a query of the Power Query editor, `query.*`, `m_export.rs`,
    `lineage.rs` or a query group; `table.remove_refresh_policy` gives it its M partition back.
  - *Corrected (2026-12-31, branch `claude/undo-merge-and-history`).* A PBIX table of ranges takes a column added or of another type at the save: its ranges are read again
    from their files, and a type alone converts the rows stored where the source has forgotten some. Over a database, which a save does not read, a
    new column is refused as it is for every table.
  - Types under calculation items do not follow the blocks over the rows of the group's own table. *Corrected (2026-12-31,
    branch `claude/true-figures-live-sources`)*: they follow a `CALCULATE` that selects another item by its name
    (`a_calculation_reads_the_type_its_measure_has_under_the_calculation_items`).
  - *Corrected (2026-12-26, branch `claude/wrong-answers-files`).* A source behind a connector (a file or a page at a URL, a remote folder, a Google sheet) and a PDF
    file got their columns' types from their first 200 rows alone: `599.5` in the 451st loaded as 600. 20,000 rows (5,000 of files appended or
    of a sheet) now say them, read in the one request (`the_later_rows_behind_a_url_say_the_types_too`). Past them nothing is said.
  - Slicer lists over DirectQuery without their blank row came up again with new seeds (620240021, 620240025, 620240032 of
    `a_fake_source_answers_as_its_rows_imported`): [G593](history/gaps-done.md#g593-three-lists-that-differ-from-the-same-rows-imported-2026-12-24).
  - *Done (2026-12-26, branch `claude/wrong-answers-measures`)*: in a visual, `ALLSELECTED` under an iterator restored the visual's filters alone; it restores the
    iterator's too, as in a DAX query and in the engine (`Engine::of_visual`). Test: `allselected_inside_an_iterator_is_the_same_in_a_visual`.
- **Not read line by line.** The readers of large CSV and Parquet files and the VertiPaq encoders (their tests and random
  comparisons ran), the visuals' TypeScript, the templates, the translated phrases, the app's panels.
- **For Desktop.** The type of an `IF` whose results are of two number types beside a whole number past 2^53:
  `IF([SB] = [SB], [SP], 1) + (-1234567890123456779)` is whole in a visual calculation and decimal in the measure of the same text
  (`calculations_on_whole_numbers_are_the_measures_in_dax`, seed 620240021 with `BICRAFT_FUZZ_CASES=12`; the same on the tree
  before these corrections). Otherwise nothing new: the partitions of a PBIX are G590's question, the type of a measure under an item was not
  seen on the engine (taken from the page's substitution, as [G592](#g592-calculation-groups-everywhere-what-is-left-2026-12-24)).
- **Effort.** S each, the first M.

### G602. An agent repairing a bad report: what is left (2026-12-24)

- **What.** An agent repairs a bad report through MCP alone, in 70 calls for six projects, and is told why a measure is slow and what to write instead.
- **Why it matters.** A repaired file that Desktop refuses is not repaired.
- **Left, in Desktop.** The projects the tests write, kept in a folder; they open without a message. The reports built through MCP (G474) in the same sitting.
- **Kept.** The description of a long command is read whole to use one of its steps (`query.apply_step`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g602-an-agent-repairing-a-bad-report-what-is-left-2026-12-24).

### G604. The PDF and the HTML page read with assistive tools: what is left (2026-12-24)

- **What.** A PDF and the HTML page say what each visual shows and give its values as a table; synthetic exports pass veraPDF (PDF/UA-1, PDF/A-2b), and the page passes axe ([render.md](history/render.md#pdf-reportexport_pdf-m1121)). No screen reader has read one.
- **Left.**
  - The same PDF (a report with a table, a matrix, a chart with a legend, a map and an org chart) in Acrobat with NVDA, then JAWS, in Edge, in Chrome, and in Preview with VoiceOver. What is said of a cell whose text is an `ActualText` over nothing drawn: pdf.js reads it. Silent: draw the text, unseen, under it (`crates/render/src/pdf.rs`).
  - PAC on Windows over the same file and over an export of a real report, which stays on that computer.
- **Elsewhere.** The words in other languages are in G517; the HTML page leaves in a later version.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g604-the-pdf-and-the-html-page-read-with-assistive-tools-what-is-left-2026-12-24).

### G512. The command line: what is left (2026-12-24)

- **Done.** Every subcommand and option of `bicraft-cli` tried with wrong, missing, repeated and
  contradictory arguments, with files that are absent, cut short, empty, of another type, and with closed
  pipes. One table (`apps/bicraft-cli/src/cli_spec.rs`) gives the help, the examples, the argument check and
  the completions; [cli.md](agents/cli.md) lists the exit codes, none of which changed. Tests:
  `apps/bicraft-cli/tests/misuse/`, among them every example of the help, run as written.
- **To settle on Windows.** A file another program holds open: the message adds "close it there" to
  Windows' own (errors 32 and 33), never seen on a real lock.
- **To settle with PowerShell.** The completion script for PowerShell was not run: it was not at hand.
- **Outputs on a full disk: closed with G504 (2026-12-24).** With a limit on the size of files
  (`ulimit -f`), `render`, `export-pdf`, `visual build`, `pack` and `export`, `merge -o`, `vpax` and `convert`
  to a `.pbix` or a `.bim` say that the file cannot be written, keep the one that was there and leave no
  temporary file.
- **Done (2026-12-24, branch `claude/small-faults`).** `render`, `export-pdf` and `view` say that they write in English when `--lang` names a
  language BIcraft has no words in (`warnings` of `report.render` and `report.export_pdf`).
- **Where.** `apps/bicraft-cli/src/`, `crates/engine/src/render.rs`.
- **Effort.** S.

### G506. Large files on a machine with little memory (2026-12-24)

- **What.** The programs follow the memory of the machine or of its container and refuse by name what does not fit ([memory-and-files.md](dev/memory-and-files.md)). G1068 is joined to this entry.
- **Why it matters.** What is not counted can still end the program, with the edits since the last recovery line.
- **Left.**
  - **Not counted**: the undo history (`DEFAULT_MAX_BYTES`, `crates/engine/src/history.rs`); `write_cache_abf` (`crates/pbip/src/extras.rs`), which copies the whole data for `Changes` when a `.pbix` becomes a project (`convert.rs`) or is redacted: 686 MB for a file of 335, it could go to a temporary file; `file.diff`, `file.redact` and the VPAX export, which read a `DataModel` whole. Run each with `cargo xtask small-machine run --memory 512M` on its large files.
  - **The desktop app with its window** under a small limit: under Xvfb in a container of 1 GB, a report of 10 million rows opened, edited, saved.
  - **A calculated column of 30 million nearly all different values** is refused under 4 GB after 7 to 11 s: values of 24 bytes with an index, then some 100 bytes a row (`into_coded`, `crates/engine/src/preview_eval_batch_callers.rs`). Goal: 3 GB.
  - `TOPN` over a whole table by expressions: counted and refused before the plan by blocks; to be seen again.
- **Elsewhere.** A table that does not fit in memory while it is loaded: G50. Windows and macOS: G1120.
- **Also left** (G845 is joined to this entry).
  - On a server, the import of a table too large for its memory says nothing; only the first question is refused, with the reason. Say it in the warnings of the import (`crates/engine/src/read_rows.rs`, `pbix_struct.rs`). S.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g506-large-files-on-a-machine-with-little-memory-2026-12-24).

### G478. Undo gives back exactly what was there (2026-12-23)

- **What.** Undo and redo give back the same file and the same answers over random sequences of every command that changes the session, saves included. One limit loses something: when a save of a `.pbix` replaces its data part, the history keeps the former one in memory, within its 256 MB. A larger part is let go of first (`trim` in `crates/engine/src/history.rs`).
- **Why it matters.** Remove a table of a large file, save, undo: the table is back and empty, and a source that is gone cannot fill it. The former file is in the `.bak`, which the next save replaces.
- **Left.** Keep the replaced part on the disk (a part set aside, `crates/env/src/aside.rs`, or the `.bak` itself, given another name while a step needs it) instead of dropping it; short of room, say at the undo which tables have no rows and where they are. To see it fail: `rows_kept_for_undo_go_before_the_steps` (`crates/engine/tests/files/undo_saved_tests.rs`) makes the case with a small limit, and asks of the table only that it is back: ask its rows too.
- **Kept.** Undo after a report edit does not bring back `SecurityBindings`, which Desktop writes anew. Reader's clicks, refreshes and live sources are not in the random sequences; an undo past a refresh has its own test.
- **Priority.** P3. M.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g478-undo-gives-back-exactly-what-was-there-2026-12-23).

### G612. DirectQuery against the same rows on the other sources: what is left (2026-12-24)

- **What.** Random models, queries and visuals asked of a live source give what the same rows give imported ([how](formats/model-objects.md#the-same-rows-imported-g285-2026-12-24)): without a difference on PostgreSQL, MySQL, MariaDB, SQL Server 2017 to 2022, ClickHouse, Trino and Db2 11.5.
- **Why it matters.** Each engine compared for the first time has shown some wrong figures (NaN, texts, sums past 64 bits).
- **Left.**
  - **Sources not compared.** With an account: Snowflake, Databricks, BigQuery, Redshift, SAP HANA. In a container whose vendor asks for its terms to be accepted: Oracle Database Free and Exasol (`oracle.sh` and `exasol.sh` of the maintainers' `real-servers` are ready). To do for each: a row of `KINDS` in `crates/engine/src/preview_eval_dq_same_tests.rs` (client command, types, constants), then `BICRAFT_<SOURCE>_TEST_SERVER`.
  - **For Desktop**, over a live table of its own:
    - what it shows for a sum past 64 bits, a NaN and an infinity;
    - whether the filter "is `é`", a comparison, keeps `É` too, as ours does over a live table ([on purpose](formats/model-objects.md#directquery-evaluation-bicrafts-own-design-2026-11-30)); a list of values keeps them apart everywhere. The total across a limited relationship is question 4 of G1042.
- **Kept.** An amount beyond 900 trillion on one row can give a number where DAX gives an error ([limits.md](limits.md)).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g612-directquery-against-the-same-rows-on-the-other-sources-what-is-left-2026-12-24).

### G660. Steps of the editor's windows that do not fold (2026-12-24)

- **What.** Steps of the editor's windows that are answered from the rows, not by the database ([the table](formats/data-sources.md#what-each-window-of-the-editor-folds)). The answers are the same either way, compared on four real servers with 6,000 random chains.
- **Why it matters.** Speed only, on large tables, and the limit of rows of a live table.
- **Left, in BIcraft** (`fold_step` and what follows in `crates/data/src/m/remote.rs`, `rows` in `crates/data/src/sql_text.rs`; `DIALOGS` in `testsupport/folding.rs` and `crates/data/tests/rows_folded.rs` compare with the rows).
  - **Merge.** `JoinKind.RightAnti`; `Table.AggregateTableColumn` after a merge (a grouped subquery joined); another table that is itself grouped, joined, sorted or changed (`over_rows` gives its text). M.
  - **A step over groups with aggregates** that is not a condition, a sort or top rows: a column removed, a merge. S.
  - **Fill down or up** after a sort without ties: a window function (MySQL 8 and later). S.
- **Left, to see in Power BI Desktop.** For each window, whether *View native query* is offered, and whether its folded Group By gives a column the type written. The same question for the type `any` is in G482.
- **Ruled out.** Several decimals of different scales unpivoted on SQL Server (one scale rounds them).
- **Priority.** P3: no figure is wrong.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g660-steps-of-the-editors-windows-that-do-not-fold-2026-12-24).

### G597. A visual shows a number where DAX gives an error (2026-12-24)

- **What.** A visual whose measure DAX gives an error for says which measure and why, and shows no value, whatever the way it is computed ([rules](formats/dax-functions.md#currency-arithmetic)). Desktop 2.161.851.0 does the same for a measure in error under a role (2026-12-28); three other cases are our reading.
- **Why it matters.** Too severe, we hide a visual Desktop shows; too kind, we show a number that is not one.
- **Left.** Two sales of 2,000 units at 2.00 and at 90,000,000,000,000.00, a table of `Prod[Id]` with, one at a time:
  - `SUMX(Sales, Sales[Qty] * Sales[Amount])`, `COUNTX` of the same, `SUM(Sales[Amount]) * 2000`, `SUM(Sales[Amount]) / 0`: an error on the whole visual here. (A *total* past the largest amount is no error either, there or here: it goes round in Desktop, and BIcraft shows the true total, decided in G820.)
  - a total in error with its total row turned off;
  - a background colour by a measure in error.
- **Where.** `crates/engine/src/preview.rs`; `crates/engine/src/preview_eval_errors_tests.rs` holds ours.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g597-a-visual-shows-a-number-where-dax-gives-an-error-2026-12-24).

### G772. Sums of doubles: what is left (2026-12-24)

- **Done (2026-12-24, branch `claude/cards-and-doubles`).** A sum of doubles is the double nearest to the exact sum, in the
  general evaluator and in every scan ([storage-engine.md](history/storage-engine.md#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)):
  the same bits whatever the order, the grouping and the threads. That closed
  [G493](history/gaps-done.md#g493-the-last-bit-of-a-sum-of-doubles-depends-on-the-way-it-is-added-2026-12-24-closed-2026-12-24).
  Values nearly all different are read by row, as numbers; deviations of such columns take two scans and no sort. Comparisons, `IF` and the conditions of a `FILTER`
  in a row expression are computed on blocks of numbers. [Measures](history/benchmarks-log.md#cards-sums-of-doubles-and-row-expressions-2026-12-25): cards over such columns
  up to 21 times faster, `SUMX` 2 to 5.
- **Row expressions (2026-12-25, branch `claude/expressions-with-exact-sums`).** The vectors of
  [G686](history/gaps-done.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24-closed-2027-01-01) add doubles the same way (`CellSums`), each thread the rows it reads, and
  those grouped through a bridge read the facts once: `survey 06` and `11` of seeds 543839 and 807154 287 → 25 and 80 → 16 ms at 1 M rows.
- **Left, speed.**
  - Sums by some 50,000 to 250,000 groups in a table of a few million rows are added by one worker, 25 % slower than before in two questions
    (`threads_for` counts 32 bytes a group, 24 are used). S.
  - A card over a column of a few thousand decimals counts its values; read as numbers it would take half the time, for 8 bytes a row. S.
  - Currency columns of nearly all different values are still read through a table of their values in a row expression; so is a comparison of
    an amount with a number whose sides `IF` mixes, which goes value by value. S.
- **Left, answers and code.**
  - Kept as it is (decided by the maintainers on 2026-12-31), and said in [limits.md](limits.md): the exact sum where Microsoft's engine rounds each step (`SUMX({1E16, 1, -1E16},
    [Value])`: 1 here, 0 there; the last point of this entry says why).
  - The rows of a visual calculation (`preview_viscalc.rs`), the regression (`LINESTX`), `GEOMEAN` and the
    financial functions add in their own order, each in one place only. S.
  - User-defined aggregations hold sums already rounded: their totals can differ in the last digit from the detail rows'. As in any engine.
  - The kernels these sums used before (`FloatSums`, `scan_ordered`, `ordered.rs` in `crates/scan`) are used by their own tests alone:
    to be removed with them, in a change of its own. S.
  - The aggregations derived from the report keep no sum of doubles, which they now could. M.
  - A deviation in a cell that adds up several groups of a scan (a slicer of several values) still reads the rows of each value. M.
  - Seen on the way, not about sums: when two columns of a query are errors, the scans may tell the second one where the general
    evaluator tells the first (`percentiles_deviations_and_sums…`, 2,400 cases, seed 7720002: `PERCENTILE.INC` against
    `PERCENTILE.EXC`, both out of range). S.
  - Seen on the way: `engine-bench unseen` does not ask other engines its "filter on a measure" as it asks BIcraft (its SQL compares the rows
    of the first column alone, its DAX those of each pair; `sensors 01` of seed 807154), so the answers differ and the question is not compared. In
    `xtask/src/engine_unseen/asks.rs`. S.
- **Effort.** S to M. **Priority.** P3.
- **Depends on.** Nothing.
- **Asked of Power BI Desktop 2.161.851.0 (2026-12-28, [the session](dev/desktop-session.md#done-on-2026-12-28)).** The sum of 10^16, 1 and -10^16 is **0** there and 1 here: each step is rounded. BIcraft's is the exact one.
- **Kept as it is, on purpose (2026-12-28, branch `claude/desktop-values`).** Following Desktop would mean a sum that depends on the order in which the rows are added, and that order is not the rows': `AVERAGE` of the 30 products of
  [G560](#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24) ties 4 of them there. Adding 0.1 one row at a time, as `SUMX({1E16, 1, -1E16}, [Value])` = 0 suggests, gives 3 products, and others (28, 29 and 30 sales); by 2, 4 or 8 lanes, 3, 3 and 2. One product, 0.1 × n, gives the 4,
  as the exact sum does (worked out by a script, not seen). So Desktop adds the rows of an iterator one after the other, and those of a column by runs of one value, whose length depends on how the file was compressed: no rule over the rows gives its last digit, two of its own ways of reading a
  column may differ, and a sum in one order would be read by one thread. The exact sum agrees with Desktop's on both averages, is the same in every way of reading, and is the number that DAX rounds. What a report shows, 15 digits at most, differs only where large numbers cancel out, as in the question.

### G636. A company proxy that must be named, and the system's certificates (2026-12-24)

- **What.** Every web request goes through the proxy named by `HTTPS_PROXY`, `BICRAFT_PROXY`, File › Options › Network or `serve --proxy`, with the system's certificates ([guide](guide/proxy.md), [how](dev/proxy.md)). Tried with Squid, tinyproxy and Dante on Linux.
- **Why it matters.** In a company the proxy is usually set once in Windows: a program that does not read it seems to have no network.
- **Left.**
  - **Read the system's proxy**: on Windows `ProxyEnable`, `ProxyServer` and `ProxyOverride` of the user's Internet Settings (a registry crate without `unsafe` of ours), on macOS `scutil --proxy`; after the variables and the option, before none, for the desktop app and the CLI, never for a server (`crates/env/src/proxy.rs`). When only `AutoConfigURL` is set, the error of a refused connection should say that a script is set and that the address has to be typed.
  - **For the owner**: a PAC script is JavaScript; reading one needs an engine for it.
  - **With a company's network**: NTLM against a proxy of a domain, the password kept in the Windows Credential Manager, the certificate stores of Windows and macOS (through `rustls-native-certs`).
- **Ruled out.** SOCKS 4. The responders of clients' certificates are asked directly.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g636-a-company-proxy-that-must-be-named-and-the-systems-certificates-2026-12-24).

### G640. The merges of 24 December before noon, read again: what is left (2026-12-24)

The merges after 086fc940e were read together (branch `claude/review-noon-merges`), each against its two parents.

- **Done (2026-12-24).** Eleven faults corrected, each with a test seen failing on the merged tree:
  - *Roles.* A filter that reads the clock (`[Date] >= TODAY() - 7`) kept the rows of the first day it was evaluated for as
    long as the file stayed open, and after a view of another date (`as_of`) those of that date. A calculated column
    the data does not hold yet (one just added, any of a DirectQuery table) could not be read under a role on its table, and one
    that reads a table with a role counted the rows kept only: it is computed over every row, as a refresh does. One computed from a
    column the roles hide is hidden with it, stored or not.
  - *Visual calculations.* A Currency value or a date lost its type through `DIVIDE`, `AVERAGEX`, a variable or an `IF` with a
    `BLANK()`; a matrix or a chart with small multiples sorted by a calculation put its members by their largest piece and its groups
    not at all; a walk followed another field than the one the visual is sorted by when the calculation stood before
    it; the styles of the rows as they were stayed after such a sort; an average of equal decimals was not that number; a running
    sum of dates was a date in a query.
  - *Power Query.* The first rows of a filter over a full join held right rows whose match was further down. An `.xls` of 513
    bytes stopped the evaluation by an overflow. A JSON column of truth values blank in the first 200 rows was text.
  - Corrected without a test: a column refused for want of memory under a role was refused until the state was built again
    (`Ctx::column` kept the refusal). No test makes another session hold the memory at that moment.
  - One expected answer of the pages against SQL changed (`retail 1.71`, `crates/engine/tests/page_sql/cases.json`): the moving average of
    `DIVIDE(Currency, whole number)` is a Currency value, rounded to four decimals
    ([dax-functions.md](formats/dax-functions.md), "Currency arithmetic"); `oracles/page-sql/pages.py` rounds it too.
- **Read, nothing found.** Undo kept in pieces with the rows undo keeps (`history_parts.rs`, `history.rs`), the snapshot shared by
  viewers, the items without data over DirectQuery, the readers of old workbooks but for the one above, the sort of Power Query's
  steps by columns.
- **Left.**
  - *Done (2026-12-26, branch `claude/wrong-answers-measures`)*: a role, a measure or a visual that reads `NOW()` or `UTCNOW()`, by itself or through another
    measure, kept the first answer of the day. What is kept of those is a minute's now (`preview_moment.rs`); the other visuals keep the day's. An answer may so be up to a minute old. Test: `what_reads_now_is_answered_at_the_time_of_the_question`.
  - *Done (2026-12-31, branch `claude/roles-at-speed`)*: two callers of one role who set different dates (`as_of`) by turns built its state again at each turn. Each date has its own now, four at most for a role. Test: `readers_of_different_dates_keep_a_state_each`.
  - Not read: most of `preview_dq_row.rs`, `preview_dq_composite.rs`, `preview_dq_codes.rs`, `preview_dq_runs.rs`,
    `preview_dq_formats.rs`, `crates/data/src/m/eval/carried.rs`, `stream.rs` and `reuse.rs`, the Db2 crate past its SQL.
- **Where.** `crates/engine/src/preview_rls.rs`, `preview.rs` (`computed`), `preview_viscalc.rs`, `crates/data/src/m/eval/prefix.rs`.
- **Effort.** S. **Priority.** P3.

### G672. The merges of 24 December after eight, read again: what is left (2026-12-24)

- **What.** A project opened over Desktop's `cache.abf` shows its stored rows under the names the model has now. When a rename rewrites the formula of a calculated column, that column and the calculated tables that read it are computed again, though their values are the same: the formulas are compared as text (`VertipaqStore::following`, `crates/engine/src/preview_store_names.rs`).
- **Why it matters.** A calculated table whose DAX BIcraft refuses shows no rows after an innocent rename. The file keeps them, and Desktop's refresh gives them back.
- **Left.** Compare the formulas after the renames, as an open PBIX does (`recalc::keeping_values`, used by `crates/engine/src/preview_stored.rs`). To see it fail: a project with a `cache.abf`, `Sales[Gross]` read by a calculated column, a calculated table over it that calls a refused function; `column.rename` of `Sales[Gross]`, then a question about the table. S to M.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g672-the-merges-of-24-december-after-eight-read-again-what-is-left-2026-12-24).

### G670. Aggregation tables: what they cannot be told to promise (2026-12-24)

- **What.** Aggregation tables give the figures of the detail table ([how a hit is told](formats/model-objects.md#aggregation-hits-2026-12-20)), but for one thing the model does not say: an aggregation table related to a dimension by a key that no Group by entry maps may hold another key than the detail table's (the ship date for the order date). BIcraft answers from it, and `table.set_aggregations` warns since 2026-12-31.
- **Why it matters.** Sales by month could be by ship date; the model's author built it so, and is told.
- **Left, for Desktop**: does it answer from the aggregation table
  - when the key is not mapped (sales by month, aggregation by ship date, detail by order date);
  - when the Group by entry maps one date and the relationship another;
  - under a conditional format that reads an aggregation the visual does not show.
- **Where.** `crates/engine/src/preview_user_aggs.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g670-aggregation-tables-what-they-cannot-be-told-to-promise-2026-12-24).

### G646. What is exported against what is shown: what is left (2026-12-24)

- **What.** A visual exports the values, order, names and formats it shows, in CSV and XLSX, checked on random reports (`crates/engine/src/export_agree_tests.rs`; [the rules](formats/export-data.md#exported-as-shown-g646-2026-12-24)). These rules are BIcraft's own: Desktop's files were not compared for the cases below.
- **Why it matters.** Somebody who moves from Desktop to BIcraft may find another header or another number format in the same export.
- **Left, for Desktop** ([Export data](formats/export-data.md#export-data-csv) has what was seen).
  - The CSV of a percentage of a grand total, of a field with its own Data format and of a matrix with a visual calculation: header, order of the rows, written format.
  - Whether the CSV scales `#,0.0,"K"`, and how `Currency` and `Percent` are written there.
- **Where.** `crates/engine/src/export_data.rs`, `export_rows` in `crates/engine/src/preview.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g646-what-is-exported-against-what-is-shown-what-is-left-2026-12-24).

### G588. Generated files through every format and back, what is left (2026-12-24)

- **What.** Models that run and random reports are taken through chains of conversions (TMDL, TMSL, `.pbix`, `.pbit`, `model.bim`, both report layouts), edited, undone and saved in between; each file must still hold the model, the report, the rows and twenty answers, but for what the command announced (`crates/engine/tests/files/chains_tests.rs`, 200 chains in the gate, 3,000 at night). It found some ten losses in December, all corrected.
- **Why it matters.** What is not drawn can be lost without a word.
- **Left.**
  - **Draw what is left out**: DirectQuery tables, ranges of a refresh policy, linguistic schemas over real names, diagrams (`diagram_layout: None` in `first`), DAX query tabs, Copilot files (`copilot: &[]`). In `testsupport/gen_run.rs` and `first`; the comparison is in `chains_tests.rs`. M.
  - **In Power BI Desktop**: a PBIX whose compatibility level a function raised, one with a calculated column of another formula, one with a column of a calendar removed, a calculated table with a column named `a]b` (how `sourceColumn` is written). Beside what G479 asks of such saves.
- **Kept.** A PBIX from a model with entries in `dataSources`, or with a parameter that takes its values from a column, is refused by name. Tables and measures are listed in the order they were made.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g588-generated-files-through-every-format-and-back-what-is-left-2026-12-24).

### G648. The desktop window left open for days: what is left (2026-12-24)

- **What.** Days of use were played on the desktop app on Linux, without a graphics card: threads, files, textures and memory at the end are those of the first rounds, and no edit is lost (`apps/bicraft-desktop/tests/long_day.rs`; [ui-perf.md](history/ui-perf.md#a-window-left-open-for-days-2026-12-24-linux)).
- **Why it matters.** Eight faults were found that way, some of them edits that seemed saved; Windows and macOS have their own sleep, file watching and graphics memory.
- **Left.** On each of the two: the window open for two days, the machine put to sleep in between, a file changed by another program, a document on a server. In the test the sleep is a clock that jumps.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g648-the-desktop-window-left-open-for-days-what-is-left-2026-12-24).

### G649. The browser app left open for days: what is left (2026-12-24)

- **Done (2026-12-24, branch `claude/window-for-hours`).** One page for days in Chromium
  (`apps/bicraft-cli/tests/browser_control/day.rs`): files in tabs, edits, themes, the network cut and back. With five
  files open (four with the control channel on) the page stopped answering for good: each document held an event stream,
  the workspace's own tab included, and a browser opens six connections to a server over HTTP/1.1. The document shown alone has one now; those behind are read again
  when they come back ([webui.md](history/webui.md), "Document tabs"). A tab whose view is gone opens a new one, unless it had unsaved edits.
- **Left.**
  - Browser pages share the six connections: six pages of the app on one server leave none for a request.
    HTTP/2, which a proxy in front of `serve` gives, has no such limit. A page nobody sees could let go of its stream.
  - The server takes a stream the browser closed for open until it writes to it twice, 30 seconds at the most, and
    counts it among the 32 a reader may have.
  - A document behind shows another editor's save (its unsaved mark, its rows) only once it comes back.
  - A tab whose view went with unsaved edits still says 404; with `--recovery-dir` it could open the file again and offer them.
  - The browser calls the app at each of its frames though nothing is drawn (eframe's loop); what that costs a laptop
    was not measured.
  - Not run in Firefox nor WebKit, which were not on the machine; nor a sleep of the computer.
  - Seen on the way, older than this lot: `a_frame_exports_what_its_token_allows` fails about one time in two in headless
    Chromium (5 of 8 runs with the interface from before, 4 of 8 with this one): the page answers DevTools no more
    once it prints, before the test has read what it waits for.
- **Effort.** S to M. **Priority.** P2.

### G664. Two ways of doing one thing: what is left (2026-12-24)

- **What.** `cargo xtask map --dupes` lists functions that look alike. Most of those of `bicraft-engine`, `bicraft-data`,
  `bicraft-dax` and `bicraft-view` that did one thing are one function now.
- **Done (2026-12-24, branch `claude/one-mechanism`).** Fifty groups, one commit each where it reads as a move:
  DAX names, texts and numbers (`bicraft-daxlang`), numeric constants (`Expr::constant_number`), an argument's parameter
  (`rename::param_index`), FNV-1a (`bicraft_env::files::fnv`), the sign-in ten databases take from the environment
  (`bicraft_env::sign_in`), the options and answers of 32 Navigators (`get_data::connector_opts`, `item_rows`), the
  checked reader and writer of the two caches kept between sessions (`crates/engine/src/preview_crc_file.rs`), the
  project of BIcraft's own visuals (`BuiltinProject`), entries, literals and resources of a report, tables and columns
  of a model. Measured with the map before and after: 65 groups of functions of these crates with the very same body, 20 now;
  near-duplicate clusters of the workspace 416 and 387, repeated blocks 18 and 14; about 1,000 lines fewer. No answer, file or command changes, but one: an aggregation cache file under four bytes is removed
  like any other damaged one.
- **Left, seen and not done.**
  - Each connector keeps its credentials in a type of its own (`crates/engine/src/oracle.rs`, `hana.rs`, `kusto.rs`,
    `amazons3.rs` and about twenty others): a map behind a lock with `set`, `clear`, `get` and, in eleven, the same
    limit on how many are kept. One generic store, given the key's function and the limit, would replace them; the
    types are public and named in `Session`, so their names must stay as aliases.
  - `source_credentials` of the databases with a user name and a password (`exasol.rs`, `hana.rs`, `netezza.rs`,
    `oracle.rs`, `clickhouse.rs`) read the same parameters under limits and messages of their own.
  - In files other lots hold: `folding::error` and `flow_error` (`crates/data/src/m/`), `off` of
    `preview_eval_blocks.rs` beside three others, `extension` of `save.rs` and `convert.rs`.
  - Outside these crates: percent-encoding is written fourteen times, `Settings::from_env`, `Client::new`, `literal`,
    `date` and `time` once for each connector's crate, `embed_token` and `embed_revoke` in `bicraft-mcp`, `hex32` in
    `bicraft-mcp` and `bicraft-view`.
- **Left as they are, since they differ on purpose.** The writers of M texts (which characters each escapes), of
  why an evaluation fails for a role, of the marks a turned page and a mirrored one leave, `iterated_row` of `rename.rs`
  and `typecheck.rs` (a table's name, a row's type), messages that name a parameter each in its way (`opt_index`).
- **Public functions nothing calls.** `duckdb_file` (`crates/data/src/m/sources.rs`) and
  `TlsAcceptor::verifies_client_certs` (`crates/http/src/tls.rs`) join the eight of
  [refactor-candidates.md](history/refactor-candidates.md#dead-code), kept for the same reason: they are the API of published
  crates. No private function is dead.
- **Options nobody sets.** None among the `Options`, `Config`, `Settings` and `Limits` of the four crates. Tests alone set
  `direct_query::Settings::rows_only` and `every_column`: they compare two ways of answering.
- **Tests that check the same thing twice.** None of 4,110 has the body of another. The closest, one check over two packs
  of visuals and so not twice the same: `french_layouts_write_french_marks`, `texts_stay_inside…`,
  `the_rust_layouts_match_the_golden_file` and `the_typescript_layouts_match_the_rust_ones` of `chart_pack_tests.rs` and
  `waterfall_gauge_tests.rs`. `an_export_…_writes_the_rows_the_visual_shows` (`export_data_tests.rs`) is written
  four times over four questions: one test over a list of questions would do.
- **Effort.** M for the credentials, S for each of the rest. **Priority.** P3.

### G676. Dates across time zones: what is left (2026-12-24)

- **What.** What a day is when machine, author, reader and source are in different zones is settled and tested ([data-sources.md](formats/data-sources.md#clock)); a zone is given by its name.
- **Why it matters.** A file of moments in UTC typed as date and time is a common export: an hour off moves rows to another day.
- **Left.**
  - `#table({"t"}, {{"2026-01-14T22:30:00Z"}})` with a type step to `type datetime`, on a machine in Paris: BIcraft keeps the clock as written, 22:30; 23:30 would be the local one.
  - `DateTimeZone.From(#datetime(2026, 10, 25, 2, 30, 0))` (shown twice) and `#datetime(2026, 3, 29, 2, 30, 0)` (skipped): the offset.
  - A page with a relative date slicer left open over midnight.
- **Where.** `crates/data/src/zone.rs`, `crates/data/src/m/convert.rs`, `crates/engine/src/preview_filters.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g676-dates-across-time-zones-what-is-left-2026-12-24).

### G684. One file, several programs at once: what is left (2026-12-24)

- **What.** What another program saves in an open file comes in beside the unsaved edits, and whose version stays of what both changed is chosen ([several-programs.md](dev/several-programs.md)).
- **Why it matters.** Two programs on one file is how people work with Desktop, Git and OneDrive.
- **Left, in BIcraft.**
  - **An editor in the browser.** The app looks at its files (`crates/engine/src/watch.rs`); a server tells its tabs of its own writes only (`disk_changed`, `crates/mcp/src/http/readview.rs`). Look at the files of the workspaces somebody edits, and offer `file.take_changes` in the window as the desktop app does (`crates/ui/src/other_program.rs`). Nothing is lost today: the save is refused and says what to do. S.
  - **A project written slowly.** After 300 ms without a change a state that reads is taken in, so a slow checkout or a cloud client shows parts. Wait longer while `.git/index.lock` is there, and take a project in only when two readings a little apart are the same. S.
- **Left, to see.**
  - **Power BI Desktop** with the project open while BIcraft saves, and with a PBIX it holds; the same in a OneDrive or Dropbox folder, and from two computers on a shared one: the message at Desktop's next save, the names of conflict copies, whether rows stay (`crates/engine/src/disk.rs`).
  - **Windows**: a file held open without sharing, whose reading is tried seven times in a minute and whose replacement for a second; the save then fails whole.
- **Kept.** Two changes that depend on each other without naming each other come together without a word, as in a Git merge.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g684-one-file-several-programs-at-once-what-is-left-2026-12-24).

### G678. What BIcraft says when it refuses: what is left (2026-12-24)

- **What.** A refusal says what is wrong and what to do, damaged files and broken database protocols included. The window says in its language those met first.
- **Why it matters.** A message in a language the reader does not read stops them.
- **Left.**
  - **Messages in the window's language.** Some 11,700 texts stand where an error's does; nobody counted which a window can show. List those met from the 2,000 refusals of `crates/engine/tests/hostile_params.rs`, then the warnings of `report.validate`, the names of the best-practice rules, the notes of an imported file and the reasons in a refresh's `skipped`; say the most met in `crates/ui/src/engine_phrases.rs`. G1092 has the errors of DAX in a visual. L.
  - **Read by somebody who does not know the program**: `cargo xtask messages --list`, a hundred of the most met, in the reader's language: what would you do now? With the reviews of G257.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g678-what-bicraft-says-when-it-refuses-what-is-left-2026-12-24).

### G681. What is broken and no check says: what is left (2026-12-24)

- **What.** Of 105 things broken one at a time, the checks say 102.
- **Why it matters.** The weight of five findings, an error or a warning, is BIcraft's guess.
- **Left, in Desktop.** The shop of `crates/engine/tests/files/checks_broken_tests.rs` saved as a project, one fault in each copy. Refused there: our check is an error; silent: a warning, or nothing.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g681-what-is-broken-and-no-check-says-what-is-left-2026-12-24).

### G674. Names nobody expects, everywhere a name goes: what is left (2026-12-24)

- **What.** Names hard to write are kept, or refused by name, through commands, renames, exports and every kind of file; a name is found whatever the case of its letters in every script.
- **Why it matters.** Two names that BIcraft takes for one cannot stand together in a model that Desktop would allow.
- **Left, in Desktop.** A project written by hand with the measures `Été` and `été`, then one with `é` in its two forms. It opens or refuses; `[été]` in a query. One name: our refusal stays; two: allow the pair (`crates/dax/src/index.rs`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g674-names-nobody-expects-everywhere-a-name-goes-what-is-left-2026-12-24).

### G666. A gate that answers sooner (2026-12-24)

The whole check takes 65 minutes on GitHub's Windows machine and 29 on Linux. What came before:
[G319](#g319-the-build-and-test-time-of-the-workspace-2026-12-23), [G600](history/gaps-done.md#g600-tests-on-a-slow-and-busy-machine-2026-12-24-closed-2027-01-01).

- **Done (2026-12-24, branch `claude/faster-checks`).** The numbers are in ci.md:
  [binaries](history/ci.md#fewer-test-binaries-2026-12-24), [the engine's tests](history/ci.md#the-engines-tests-a-package-of-their-own-2026-12-24),
  [the tests](history/ci.md#shorter-tests-again-2026-12-24). No test removed, ignored, moved to the nightly run or given fewer cases.
  - Forty-two test binaries of `bicraft-mcp`, `bicraft-cli` and `bicraft-webdata` are ten.
  - The engine's integration tests are the package `bicraft-engine-tests`, unoptimised; their files have not moved.
  - `measures_in_one_context_nest_a_thousand_deep`, killed after 300 s on the merged tree, passes in 2 s: what
    tells a blank cell followed each path to a measure (`empty_measure`, `crates/engine/src/preview_eval_held.rs`).
  - Work done over again, in the product as in the tests: the table of M's functions, the visual catalogue, the label
    of `EARLIER`, the end of a server, the reference of the refresh policies.
- **Left.**
  - **The workflows (a proposal for Windows).**
    - Done since: on macOS the window's test runs by nextest with what its part of the gate built (`tests.yml`).
    - Windows: the antivirus reads every file the build writes and every test binary each time it starts, and nextest starts one
      process for each of some 8,700 tests. Excluding `target` and `~/.cargo` from it, or a Dev Drive, before the build is
      a step of one line; what it gains is not measured.
    - Done since: `CARGO_PROFILE_DEV_DEBUG=0` on the three systems.
  - Two seeds of `a_saved_and_reopened_model_answers_as_before` (the seventh and eighth of its eight models) take nine tenths of
    its time, in the reference evaluator.
  - The doctests start rustdoc for each of the 78 libraries, five of which have any: 6 s for the six largest on
    Linux. `doctest = false` in the others would need a check that none gets a doctest unseen.
  - `bicraft-engine` and `bicraft-data` still compile twice (G319).
- **Not measured.** Windows, macOS and GitHub's machines; the whole workspace in one run (a cloud session builds the
  crates it changes).
- **Where.** `crates/engine-tests/Cargo.toml`, `tests/it/main.rs` of the three crates, `testsupport/binaries.rs`, the root
  `Cargo.toml`.
- **Effort.** S for the workflows. **Priority.** P3.

### G714. ZIP archives: what is left (2026-12-24)

- **What.** The files of a `.zip`, on the disk, behind a URL or in a folder, are listed and loaded by Get data ([archives.md](formats/archives.md)). Power Query has no function for archives, so the query reads the archive's list with `Binary.Range` and unpacks a file with `Binary.Decompress`, functions Microsoft Learn documents. Desktop never ran it.
- **Why it matters.** A report made here from an archive and then opened in Desktop must refresh there.
- **Left, to see in Power BI Desktop.** An archive of three small CSV files, one with an accented name not marked UTF-8, and one of a CSV of a million rows: the refresh ends, the rows are the same; `Text.FromBinary` takes code page 437.
- **Where.** `crates/data/src/m/navigate/archive.rs`, `crates/data/src/m/tests_archives.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g714-zip-archives-what-is-left-2026-12-24).

### G742. The blank member of an inactive relationship: what waits for Desktop (2026-12-24)

- **What.** Rows without a match through an inactive relationship give the other table its "(Blank)" member, as Desktop 2.161.851.0 does everywhere it was asked ([the rule](formats/dax-functions.md#the-blank-member-of-a-table-g687)).
- **Why it matters.** A model that Desktop accepts could have a column in error here. Very rare.
- **Left, for Desktop.** `Sales[own] = COUNTROWS(ALL(Dates))`, then an inactive relationship from it to a column of `Dates`. Here the column "depends on itself", as the key of an active relationship does.
- **Where.** `crates/engine/src/preview_eval.rs` (`has_blank_row`, `no_key`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g742-the-blank-member-of-an-inactive-relationship-what-waits-for-desktop-2026-12-24).

### G696. What 1,095 undone and redone sequences find in a PBIX since it takes every edit (2026-12-24)

- **What.** A PBIX lists its objects by number. Since 2026-12-30 what an undo gives back past a save (measures, roles, shared expressions, perspectives…) takes its former number again, or a free one between its neighbours (`Editor::places_of`, `crates/metadata/src/apply.rs`; `former.rs`). Tables, columns, relationships and hierarchies still go last: their storage files carry the number.
- **Why it matters.** A number used twice in the life of a file is a form we never saw Desktop write; if it refused it, a saved file would not open there.
- **Left.** In Desktop: remove a measure, `file.save`, `edit.undo`, `file.save`, open. Accepted: tables and the others may go back to their places too (M, hardly visible: the lists of the app and of Desktop are sorted by name), or close. Refused: give a new number, as before 0.16.2.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g696-what-1095-undone-and-redone-sequences-find-in-a-pbix-since-it-takes-every-edit-2026-12-24).

### G738. A slower engine seen before it is merged: what is left (2026-12-24)

- **What.** Nothing in the checks said that a change made the evaluator slower: the benches are run by hand, and
  times on shared machines are too noisy for a gate.
- **Done (2026-12-24, branch `claude/speed-kept`; [ci.md](history/ci.md#the-engines-work-counted)).** The test `work_counts`
  counts what 63 questions make the engine do (scans, passes, blocks, values, rows, steps, rows one by one, bytes
  allocated) and compares them with a reviewed file; `cargo xtask work-counts --accept` accepts new counts;
  `--instructions` counts the processor's, under valgrind, at the end of the nightly run. Red on three commits of
  2026-12-24 taken back one at a time.
- **Left, in BIcraft.**
  - The counts are those of one thread: work done twice, badly shared or waited for on several threads is not seen.
  - Values read straight from a slice of codes, outside the kernels, count as steps only where the evaluator says them.
  - Loading, refresh, saving and opening a file are not counted.
- **Left, for the maintainer.** GitHub's Linux runners have no valgrind unless `nightly.yml` installs it (`apt-get
  install valgrind`): without it the nightly run says that the instructions were not counted. The hardware's own
  counters (`perf`) were not offered by the machine this was written on, and are not used.

### G734. Loops on several threads: what still runs on one (2026-12-24)

- **What.** On models unlike the sales star, four threads answered the usual question of a million rows 1.4 to 1.6 times faster
  than one: tables with an entry for each value, sums added in the order of the rows, histograms, the combinations of a
  grouping and the order of texts were made by one thread, and a short query waited for the tasks of a long scan.
- **Done (2026-12-24, branch `claude/threads-well-used`; [storage-engine.md](history/storage-engine.md#worker-pool)).**
  Each parallel loop has workers of its own, taking its tasks by turns. The workers' states are merged by all of them, and
  a histogram is cut by value. The values of a row expression are dealt out by cell. The tables by value, the combinations
  a grouping lists, its first groups, the keys of its texts and the results of a histogram's groups are made on every thread.
  Joined to the newer loops in `claude/join-the-threads`. The small questions were slower there: the first rows of a
  grouping were cut in four parts however few its groups were, which woke three workers for nothing (`finer_shares`).
  On 52 questions over 20,000 rows, four threads, that correction alone takes 5 % off the time with nothing kept and 9 %
  with everything kept, and slows none.
  A histogram large beside the rows was cut by ranges of groups for all of them, whatever a filter kept: under one, one or
  two workers now count them whole (`whole_states`). On five months and two threads, the question took a fourth more
  time than before the lot, and now takes a fifth less.
  Measured against the newer code without the lot, on a seed drawn after the build (604411), 78 questions at 1 M rows,
  nothing kept, each binary twice, in random order: the time is 12 % less on four threads, 15 % on two, 4 % on one
  (geometric means); with everything kept, 3 %, 3 % and none. The same binary beside itself differs by 1 %. No answer
  was compared there: the random tests do that.
  The first texts of a column of a few thousand values are kept with it on several threads as on one: they were
  found again by every query, which four threads then answered slower than one.
  A query that finds another one evaluating for 10 ms or more starts beside it at once
  ([web-deployment.md](history/web-deployment.md), "A short wait before forking"); it waited 50 ms before.
- **Ruled out.** The workers that stay awake as the cause of slower small questions: the same times with and without.

- **Ruled out.** Keeping memory instead of giving it back to the system, and another allocator, change nothing over the
  whole of three models (each tried on 78 questions).
  A budget of threads for all the loops running, a worker leaving a long loop for a new one, moved the short
  query beside a long one by a tenth and slowed the long one by more: taken out.
- **Left, in BIcraft.**
  - The cells the evaluator computes one after the other (a measure for each member of a column, running totals by day): one
    thread, half of the time or more of the questions that gain least. L.
  - The sum of fractions of a single cell: its values are computed by all the threads, and added by one. S, if the order
    of a sum may ever change.
  - `MEDIAN` and the percentiles of one cell over a large column are selected by one thread; those of several groups are
    computed by all of them (`preview_eval_found.rs`). M.
  - Reading the combinations of a grouping of many texts in order, past the first groups. S.
  - `rows_per_thread` is set by the time a parked worker takes to answer, but the workers now stay awake between the loops
    that measure it, so the time is that of an awake one. Tried with a pause before each: no difference on 20,000 rows, not
    tried on more. S.
  - Counting blanks by a column (`calls 10` of that seed) takes 3.5 ms on two threads instead of 2.7; not looked for. S.
  - `claude/twice-as-fast-groups` (G722) is not joined: its docs did not say it was finished. It orders rows by numbers
    (`preview_eval_places.rs`) where this lot makes each text's key once (`top_by`): one way of the two is to be kept, and
    its loops of `sums.rs` meet the shared words of this one. M.
- **Not measured.** More than four threads, Windows and macOS; the other engines, since the lot was joined.
- **Where.** `crates/scan/src/pool.rs`, `crates/scan/src/lib.rs` (`Sink::merge`, `threads_for`),
  `crates/engine/src/preview_eval_blocks.rs`, `preview_eval_topn.rs`, `preview_eval_storage.rs`,
  `preview_eval_found.rs`.
- **Effort.** Given at each point.

### G770. Medians by group, texts searched in a large dimension: what is left (2026-12-24)

- **Gap.** Two seeds nobody had seen (319122 and 548650) were asked of BIcraft at 1 M and 10 M rows, and every question that
  still takes long was listed by cause; the comparison is kept by the maintainers. Most of the time is in causes
  other lots have ([G686](history/gaps-done.md#g686-the-slowest-questions-of-unseen-data-what-costs-them-2026-12-24-closed-2027-01-01)). Three had nobody:
  medians and percentiles of a column of many values, a text looked for among the names of a large dimension, and a visual by
  a column of the facts that has blanks, which read every row of the table to know where the blank comes.
- **Done (2026-12-24, branch `claude/behind-duckdb`; [storage-engine.md](history/storage-engine.md#medians-and-percentiles-by-group-cratesscansrcgroupedrs-2026-12-24-g770)).**
  - The numbers of each group are put side by side by one scan, and a median or a percentile is selected among them;
    every row was sorted by group and value, then selected again for each function.
  - A text with accents is searched where it is stored; it was copied as UTF-16 units first.
  - The values of a column without a filter, blank or not, come from the first row of each, kept with the column.
  - BIcraft's own times before and after, by turns, 4 threads, nothing kept, on a cloud machine of 4 processors:

| Question | 1 M rows | 10 M rows |
|---|---:|---:|
| Median and 90th percentile by 3,992 cities (`orders`) | 126 → 20 ms | 848 → 233 ms |
| The same by 200 families (`stock`) | 26 → 12 ms | 273 → 118 ms |
| The same by 701 projects, a column with blanks (`staff`) | 14.6 → 8.4 ms | 120 → 47 ms |
| A sum where a name contains "ñu", among as many names as rows (`members`) | 70 → 45 ms | 717 → 331 ms |

  On one thread the second takes 761 → 374 ms. The 26 questions of six other models of seeds drawn afterwards (364044 and 346234)
  give the same answers in the same time: their medians are over few values, which a histogram counts as before. In fourteen models of
  the same seeds no median is among the slow questions any more.
- **Left.**
  - The scan of the first question is now nearly all of its time: each row looks up a table of ten million numbers, in no order.
  - A median over groups added together (a period, a total) still goes by the lists of values. S.
  - A median of a column that holds a NaN, a negative zero or a whole number past 2^52 too. S.
  - Done since: a piece of text is searched in the bytes of whole blocks, no longer text by text (`preview_eval_sought.rs`, [G1126](#g1126-texts-compared-and-searched-by-their-bytes-2026-12-29)).
  - Two columns whose measures both end in an error: the error told is that of the first column, where the general evaluator
    tells that of the first row (seed 7001 of `percentiles_deviations_and_sums_of_doubles_are_the_bits_of_the_cells_one_by_one`,
    800 cases). There before; both refuse. S.
- **Where.** `crates/scan/src/grouped.rs`, `crates/engine/src/preview_eval_found.rs` (`Numbers`), `preview_eval_textof.rs`,
  `preview_eval_storage.rs` (`combos_scan`).
- **Effort.** Given at each point. **Priority.** P3.

### G722. Groups, ranks and first rows, what is left (2026-12-25)

- **Done** (branch `claude/twice-as-fast-groups`; how: [storage-engine.md](history/storage-engine.md#first-rows-of-many-groups-preview_eval_topn_narrowrs-2026-12-24-g722),
  measures: [benchmarks-log.md](history/benchmarks-log.md#groups-ranks-and-first-rows-2026-12-25)).
  - A sum by one to four keys looks each of them up in one loop, over tables and words of lengths the loop knows; several
    columns read one list of groups (`crates/scan/src/sums.rs`).
  - The first rows of many groups read the rows of the first values of the first key alone, as many as their rows make likely
    to be enough; subtotals are read level by level (`preview_eval_topn_narrow.rs`).
  - Rows are ordered by whole numbers, a text's collation key made once (`preview_eval_places.rs`).
  - A grouping asked under one family after another is read off one scan (`preview_eval_families.rs`).
  - Keys read through one column of the table are one key from fewer groups on (`fewer_as_one`).
- **Left.** (Done since: running and rolling totals by day are one reading, ratios of doubles by few groups add exact numbers, and the first texts of a key of many names are found without a key for each: [batch-evaluation.md](history/batch-evaluation.md), [storage-engine.md](history/storage-engine.md).)
  - The narrowing waits for 131,072 possible groups: under them, a scan more costs what it spares.
  - Values that are not blank without rows, items under `IGNORE`, level filters of `ROLLUPADDISSUBTOTAL`, and subtotals of items
    that are not one aggregation go the long way.
  - A rank within a family over doubles is read off the scan by both only when the visual made that scan, or when both ways add
    alike (G493).
  - A sum by two keys on several threads is held by memory, not by the loop: see the machine's limits in benchmarks.md.
- **Seen, not corrected.** The scan of some 900,000 groups of doubles (`AVERAGEX(VALUES(T[c]), …)`) takes 47 or 105 ms from one
  run to the next, with this lot or without; why was not looked for.
- **Not verified here.** Windows, macOS, Power BI Desktop.
- **Effort.** M. **Priority.** P2.

### G808. The drawn bench beside other engines, made as hard as real data: what is left (2026-12-25)

- **Done.** `engine-bench unseen` draws what real public data showed (`oracles/open-bench/REAL.md`, private): two more models, long calendars that grow and have
  a hole, marks for unknown numbers, blanks and ranges that depend on another column, a dimension mostly without facts, measures that leave out marked
  rows; and eight more kinds of questions. DuckDB, Polars and DataFusion are each asked every natural form of SQL, those that group by the key
  before the join too, and the fastest counts (`oracles/open-bench/METHOD.md`, private). No answer of BIcraft differs from the general evaluator's on 5,976 comparisons at 4,000 and
  100,000 rows.
- **What it says.** The figures are in `oracles/open-bench/RESULTS.md`, private.
- **Left.** (1) A real set of money with decimals: every source tried is refused by the network of the session, or by its terms; REAL.md lists them.
  Waits for the owner: `www.fec.gov` or `files.usaspending.gov` allowed on that network. (2) The drawn bench is still kinder than real data. (3) `wide` at 10 M rows beside the
  four at once needs more than 16 GB: since [G828](#g828-the-bench-beside-other-engines-counts-everything-what-is-left-2026-12-25) the engines go one after the other there. (4) 1 M rows and one thread were not measured on the new models.
  (5) `crates/engine/tests/work_counts/instructions.txt` still has the instructions of the former models, counted with Rust 1.99.1: it is not
  compared until `cargo xtask work-counts --instructions --accept` is run with the toolchain of CI. S.
- **Where.** `xtask/src/engine_unseen/`, `xtask/src/open_bench/unseen.rs`, `oracles/open-bench/`.
- **Effort.** S for each point (estimated). **Priority.** P3.

### G758. Distinct counts: what is left (2026-12-25)

- **Done (2026-12-25, branch `claude/distinct-counts-in-one-pass`; [storage-engine.md](history/storage-engine.md#combinations-counted-preview_eval_combinedrs-g580)).**
  - `COUNTROWS(SUMMARIZE(T, …))` over columns of `T` and of the tables it is related to is one scan for every cell of a visual: a bitmap of the
    combinations per group, or the rows' own combinations told apart by their hashes (`crates/scan/src/tuples.rs`). Ten times faster and more over two or three
    columns of many values at 10 M rows (0.68 s to 78 ms, 0.90 s to 0.10 s).
  - The groups of a distinct count are counted, and merged for the subtotals, by every worker. Lists of nearly a value a row are not merged: a
    subtotal is a scan of its own (356 to 128 ms over many values at 10 M rows).
  - The condition of a measure that every cell shares is left to the scan (`CALCULATE(DISTINCTCOUNT(…), T[c] = 2)`: 120 ms to 23 ms).
  - `COUNTROWS(VALUES(T[c]))` shares a scan when `T` has a virtual blank row (one scan for each cell before: 6.4 s to 56 ms).
  - A grouping column of more than 65,536 values, some rows blank, is listed without reading every row.
- **Joined to the newer engine (2026-12-25, branch `claude/distinct-counts-joined`).** Each part was measured beside the newer code
  (`oracles/open-bench/RESULTS.md`, private). One went: the numbers of values counted alone, without lists, which the lists by place of G728 do in two
  thirds of the time. The two shapes this work had made slower are no longer so.
- **Left.**
  - Done since: as many groups as rows, and the first rows by an identifier, are made in one reading ([storage-engine.md](history/storage-engine.md#every-group-in-one-reading-cratesscansrceveryrs-2026-12-29-g1072)).
  - **Many values by many groups**: about 100 instructions for each row, 130 to 180 ms for 10 M rows on 4 threads.
  - **The combinations of a column and of what it tells, by another of its attributes** (`COUNTROWS(SUMMARIZE(Calls, Calls[Day], Calendar[Month]))` by
    month number): 5 to 9 ms at 10 M rows. The rows of each place, counted before, read runs whole; the bitmaps do not.
  - **Filters that keep few rows**: every row is tested before the few kept are counted.
  - `COUNTROWS(SUMMARIZE(…))` by a million cells is evaluated cell after cell (4 to 6 s).
  - Not tried: a DirectQuery source, columns read on demand from a file under a small memory limit, Windows.
- **Effort.** S for the last shape, M for the rest (estimated). **Priority.** P3.

### G804. A measure that keeps other rows in each cell asked the store once for each (2026-12-25)

- **What.** `VAR last = MAX('Date'[Date]) RETURN CALCULATE([Sales], FILTER(ALL('Date'), 'Date'[Date] <= last))` by month made a filter, its groups and
  their sum for each month: 1,801 requests for a running total and its share over 594 months of real data
  (`oracles/open-bench/REAL.md`, scenes 22). Only a visual by the very column compared was read once.
- **Done (2026-12-25).** Conditions on the rows of a table against values of the cell: running totals by month, year, day or for one cell, years
  to date, last twelve months and years before written by hand, with variables, over `ALL` or `ALLSELECTED`, in measures several deep, and a running
  total read in the period before ([storage-engine.md](history/storage-engine.md#conditions-up-to-a-value-of-the-cell-preview_eval_uptors-2026-12-25-g804)).
  A sum and its value over other days share one scan by day, also under a filter of the measure's own and under a slicer of dates;
  a column's blanks and the table's rows are counted together.
- **Checked.** Against the general evaluator: `conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator`, random measures, slicers and
  groupings, and the shapes of `preview_eval_upto_tests.rs`, which also count the requests.
- **Figures.** Measured beside other engines, in `oracles/open-bench/CELLS.md`.
- **Left.**
  - A running distinct count or median by month still asks for each cell
    ([running distinct counts](history/storage-engine.md#running-distinct-counts-and-medians-preview_eval_runningrs-2026-12-23-g235)). M.
  - Conditions with `||`, `NOT`, `IN`, `<>` or a function of the column (`YEAR('Date'[Date]) = y`), a measure as a bound inside the `FILTER`, a table
    that has one row of another for each (a snowflake), an axis with values of 0 or below, a filter inside the total that replaces a
    column of the same table. S each.
  - `IF` or an iterator inside the `CALCULATE` of the total. S.
  - The least and the greatest of a column of many values read by few groups (scenes 18), and a sum of one by day (4 million different values over 10 M
    rows): one scan, not worked on. M.
- **Where.** `crates/engine/src/preview_eval_upto.rs`, `preview_eval_periods.rs`, `preview_eval_refold.rs`, `preview_eval_storage.rs`.
- **Effort.** Given at each point. **Priority.** P3.

### G810. What stays on one thread, and a size too small for the cache (2026-12-25)

- **What.** 389 questions on 1, 2 and 4 cores, real data and drawn models of 10 M rows (`oracles/open-bench/CORES.md`): the mean question gains 2.5 times from 1 to 4. Where
  much less is gained, stacks of the thread that answers say why:
  - **Combinations of the members of several columns**: a table by three columns of many values takes 7.5 s on one core and 6.8 s on 4, 6.6 of them in `Engine::combos`
    (`crates/engine/src/preview_eval.rs`), which hashes a small list for each combination into one map.
  - **The set of the rows a condition keeps** is put together by one thread (`Found::set`, `crates/scan/src/keep.rs`): most of 244 ms for the rank of countries by a filtered average over 45 M rows, 335 on one core.
  - **A measure for each cell, each with a filter of its own**: a running total over 600 months, 395 ms and 312.
  - **Sets of members joined group after group** (`fans`, `crates/engine/src/preview_eval_fan.rs`): 25 ms whatever the cores, a distinct count through both directions.
  - **Two threads slower than one**: a distinct count by month over 10 M rows, 29 ms on one core, 35 on two, 26 on four; the threads do 2.3 times the work of one.
- **The size.** `EVERY_GROUP_BYTES` (`crates/scan/src/sums.rs`, 512 KB of sums a thread holds before the rows are sorted by group): at 1 MB, five questions take 10 to 40 % less time on one core of a processor with
  2 MB of second-level cache, four of them also on 4 cores (9 to 20 %); the fifth loses 7 % there. 2 and 4 MB give what 1 MB gives. `BICRAFT_SCAN_EVERY_GROUP_BYTES=1048576` tries it.
- **Ruled out by measuring.** Reading the size of the caches at the start: half, double and four times `RANGED_MIN_BYTES`, `PARTITION_BYTES`, `OWN_BYTES`, `COUNTED` and `PART_ROWS` change nothing on four sets of
  data, on 1 and 4 cores. `PARALLEL_MIN_ROWS` and `ROWS_PER_THREAD` are well set: larger ones cost a tenth to a third on 0.3 M rows.
- **Done (2026-12-25, branch `claude/combinations-on-every-core`; [how](history/storage-engine.md#tables-by-several-columns-of-many-values-on-every-thread-2026-12-25-g810)).** The figures are kept by the maintainers.
  - The combinations of any columns are numbered by the workers; no list is made row by row. Few combinations beside the rows are numbered without a sort.
  - The set of the rows a condition keeps is put together once, by blocks; each cell that asked whether they were few made it again. Seen in the code, not timed on the 45 M rows it was found on.
  - A distinct count over rows in the order of its groups gains from a second thread.
  - Found on the way, on two drawn seeds, and done: sums and deviations of columns with nearly as many values as rows, ranges on a column under a slicer of another
    table, slicers whose first choice made the sums of every value, values whose ids lie far apart, tables through a many-to-many relationship, the next names of an order.
- **Done (2026-12-26, branch `claude/counts-of-the-joined-tree`).** Rows are added up by the key of a many-to-many relationship first (`added_by_key`) only when the filters leave eight or more for each
  value of the key, not when the table has four: under a filter that left fewer, the joined tree took 1.05 to 1.2 times as long as before at 1 to 7 M rows. The gains stay at 10 M rows (308 → 90 ms without
  a filter, 88 → 53 with half of the rows), except one at the very limit: with 8.0 rows for each value, a third of the rows, 71 ms as before where the joined tree took 47. BIcraft alone, `survey` seed 1, 4 threads.
- **Tried and dropped.** Workers that mark the same bitmaps for a distinct count: 1.4 to 4 times slower than parts, with 2 to 4 threads. The least and the greatest value read off
  marks of the values of each group: no faster on four models, slower on one. Few combinations numbered in one reading of the rows instead of two (each row's combination kept where its number
  goes): up to a quarter faster with few combinations, up to a quarter slower on one thread with millions of them.
- **Left.** (1) 1 MB for `EVERY_GROUP_BYTES`, once measured on a processor whose second-level cache is smaller. S. (2) A running total by month is one scan since
  [G804](#g804-a-measure-that-keeps-other-rows-in-each-cell-asked-the-store-once-for-each-2026-12-25); cells whose filters it does not follow still make one each. M. (3) Done 2026-12-31 (branch `claude/slicer-clicked-again`): the next choices of a slicer are read from one scan by its column ([G960](#g960-many-askers-and-little-memory-with-the-plan-by-blocks-what-is-left-2026-12-28)). (4) An average for each of 1.2 million members by year: 8.4 million groups in one scan (0.2 s of 0.8), then the members of
  each cell are listed and their values read one after the other, more than half of the time on one thread. M. A card of three values and small averages for each member are to be made faster. S. (5) A column's numbers by row take up to 4 bytes a row more, 8 for a deviation of Currency, kept until the memory is
  asked for. S. (6) One table by columns of many values (17 → 20 ms) and
  distinct counts by month (up to 12 %, on two questions) are slower with this change on 10 M rows; the steps are the same and the cause was not found. S. The rows ordered one by one are G800's.
- **Not measured.** 8 cores and more, cores of unlike speed, two threads a core, a second-level cache under 2 MB: `CORES.md` has the commands.
- **Effort.** Given at each point (estimated). **Priority.** P2.

### G828. The bench beside other engines counts everything: what is left (2026-12-25)

- **Done (2026-12-25, branch `claude/whole-cost-bench`).** `cargo xtask open-bench set` measures one set of data whole, a drawn seed or a real one, and `open-bench join` makes one
  table of the sets, from one machine or several alike: loading from the same Parquet files to the first answer, every question, the lists of rows and their total, with the most memory each
  engine held while it loaded and while it answered. A question or a load refused counts 30 s. Each engine's own file (the `.pbix`, DuckDB's) is made, weighed and opened again, cold and warm. The model of 201
  columns is in it at 10 M rows: the engines go one after the other when they do not fit in the memory together. The rules are in `oracles/open-bench/METHOD.md`, "Everything counted"; the figures in
  `oracles/open-bench/RESULTS.md`, both private.
- **Done (2026-12-26, branch `claude/loading-first`).** The questions are asked of the import itself, in no file: the loading that is counted, the form that is asked and the memory that is
  told are one and the same. What the first run of each question takes over its median, and what the `.pbix` costs to save, are said under the table.
- **Left.** (1) Closed with [G829](history/gaps-done.md#g829-what-the-bench-that-counts-loading-showed-of-loading-2026-12-25-closed-2026-12-26). (2) Whether several cloud machines of one kind say the same processor and memory, so that `join` takes their
  sets together, was not tried. (3) `weather` whole and one thread were run on 2026-12-29 ([G1036](#g1036-what-takes-the-plan-by-blocks-the-longest-on-every-question-of-the-bench-at-once-2026-12-29)); two threads and a second fresh seed were not. (4) The text of SQL that
  ranks the largest rows gave another answer once (`survey 14` of seed 609665, 100,000 rows): read, not tried, it leaves out the rows whose number is blank when there are fewer rows than asked for. The bench named
  it and counted the text that cuts, which is right there.
- **Where.** `xtask/src/open_bench/whole.rs`, `grand.rs`, `unseen.rs`; `oracles/open-bench/unseen.py`, `real.py`.
- **Effort.** S for each point (estimated). **Priority.** P3.

### G835. Saving a table just imported reads its file again (2026-12-26)

- **What.** A save of a `.pbix` takes the rows an import read, but only while the import still keeps them: the first question about the table takes them for itself (`read_rows.rs`, "They are given once"), and a save after it runs the table's query again.
- **Why it matters.** Import a large file, look at a visual, save: the usual order is the slow one.
- **Left.**
  - `preview_store.rs` (`read_table`) gives its rows back to the save when every source has the size and time it had (`read_rows::reads`), the file the same to the byte as today's. Calculated columns, several partitions and the memory limit need the care a refresh takes. To see it fail: import a CSV, ask a sum, count the reads of the file during `file.save`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g835-saving-a-table-just-imported-reads-its-file-again-2026-12-26).

### G832. The bench asks the forms of questions it lacked, and opens each file cold: what is left (2026-12-26)

- **Done (2026-12-26, branch `claude/bench-cold-and-forms`).** The drawn bench asks nineteen forms of questions the public benches have and it lacked: a text transformed or a moment cut in the query, then
  grouped by; a page deep in a list or a ranking; every table joined, most of them filtered; a dimension reached by two ways; 30 to 90 measures at once; one identifier; a text that must not be there; groups
  kept by their count; how many members have so many rows; members without a row; the three best of each group; a condition on one table or another; the rows above the average of their group
  ([benchmarks-log.md](history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23)). A seventeenth model, `freight`, has nine tables. The thirty questions of the sixteen others are what they were
  (`open-bench set --questions older`). `open-bench set` also opens each engine's file out of the page cache, in a new process, for three first questions, then asks the same again and the first of other
  columns. `engine-bench unseen answers` compares the added forms with the general evaluator: 2,691 answers at 300 rows (seed 1) and 3,156 at 4,000 (seed 745118), none wrong; at 4,000 rows 62 questions had no reference answer in
  the time allowed. The table of the kinds of work and who has them is in `oracles/open-bench/FORMS.md`, the rules in `METHOD.md`, the figures of the one run at 10 M rows in `RESULTS.md`, private.
- **Left.** (1) Kinds of work still not asked: members of one fact that are in another, every column of a few rows, the least text and the average length of a text. S each. (2) What `FORMS.md` says of
  TPC-H, TPC-DS and the Join Order Benchmark was written without their documents, which the network of the session refused: it says so itself, and that is enough
  for a private file that changes no result (decided by the maintainers on 2026-12-31). (3) The added forms were not asked of the real sets, nor on 1 and 2
  threads, nor of a second seed; a seed whole was not run, its 130 minutes are added up. (4) `engine-bench unseen run`, which needs a like on the sales star, does not ask them. S. (5) An average that is an exact
  half beside members equal at the cut is told as another answer (`freight N13` of seed 760894): the two allowances of the comparison are not made together. S. (6) Whether the host of a virtual machine keeps a file is not known: a cold disk needs a machine of
  one's own.
- **Where.** `xtask/src/engine_unseen/forms.rs`, `forms_sql.rs`; `xtask/src/open_bench/added.rs`, `cold.rs`; `oracles/open-bench/pagecache.py`.
- **Effort.** S for each point (estimated). **Priority.** P3.

### G852. A file opened cold: what is left (2026-12-26)

- **What.** The first answers of a large `.pbix` just opened. Only the blocks a question reads are decoded ([how](dev/memory-and-files.md#only-the-blocks-a-query-reads)), and an answer waits for the check of what it read alone, where the file allows it.
- **Why it matters.** Most files people open were saved by Desktop, and their blocks read one another.
- **Left.**
  - **Blocks that read one another.** Two drawn models of 5 M rows written so (`cargo run -p bicraft-pbix --example linked_blocks`), 30 first questions, 4 processors: 20.1 s for `events`, where the file BIcraft writes of the same rows takes 4.2. The blocks a column leads back to are decoded again for each column: nothing decoded for one column is kept for the next (`RangedDataModel`, `crates/xpress9/src/dec_ranges.rs`). To see it: count the blocks decoded for two columns asked one after the other. L.
    Ruled out on 2026-12-31: the copy of the matches on every thread by tiles, the first source of each match noted at once, the next piece decoded during the copy.
  - **A table visual** over a file just opened reads whole the columns that it shows in a few hundred rows. `TOPN(n, SELECTCOLUMNS(…))` reads them in its rows alone (`shown_alone`, `listed_in_rows`, `preview_eval_shownrows.rs`; test `a_list_reads_what_it_shows_in_its_rows_alone`), asked from `dax_query.rs` only. M.
  - **Not timed**: Windows, macOS, a slow disk, a file that Desktop itself saved. The file to make: 10 M rows, opened and saved once in Desktop, then `cargo xtask open-bench cold` on both.
- **Floors of the format, not to be tried again.** A card reads its columns whole, and a block of 2 MiB is decoded whole since its checksum is that of all its bytes. The last two blocks take 4 to 7 ms of an opening: read at once they would take 2, for 1 to 2 MB more in every file. More decoding threads than processors gain nothing. Smaller blocks for the columns themselves gain nothing.
- **Beside it.** Smaller blocks for the dictionaries wait for a trial in Desktop: G990.
- **Also left** (G1128 is joined to this entry).
  - **An amount multiplied by a column of few values**, at the first question: add up the amount, read as it was kept, for each value of the other column, without making the codes (`preview_eval_batch_asread.rs`, `crates/vertipaq/src/asread.rs`). M.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g852-a-file-opened-cold-what-is-left-2026-12-26).

### G830. A hundred million rows: what BIcraft refuses, and what grows faster than the rows (2026-12-25)

- **What.** A model of 100 million rows with texts loads, answers and is saved on 16 GB (8.2 GB at most, 48 s). Two limits stand just above.
- **Why it matters.** Who reaches them has hours of data behind: the first says it at the save, when the rows are loaded.
- **Left.**
  - **A data part over 4 GiB.** `MAX_PART_BYTES` (`crates/opc/src/package.rs`) and `MAX_BACKUP_BYTES` (8 GiB, `crates/engine/src/preview.rs`): past them the model is read but not its rows, and a save of the model is refused (`DataModelTooLargeToWrite`, `crates/engine/src/pbix_struct.rs`); the report can be edited and saved. Since then a part is read by the blocks a question needs and written through a temporary file, so that the two limits may go with little: see what still takes the part as one `Vec` (`Part::bytes`), lift both under the memory limit, and try 150 M rows made by `cargo xtask open-bench set`. [pbix-package.md](formats/pbix-package.md#packages-over-4-gib-bicraft) has the rules. L.
  - **Cells counted as steps.** `crates/data/src/m/fastdb.rs` counts one evaluation step for each cell of a SQLite or DuckDB table, and a query may take 500 million: 50 million rows of nine columns are refused as "M evaluation took more than 500000000 steps". Count one for 64 cells when the blocks are handed on, as `fastparquet.rs` does. Test: a table and a limit lowered by the same share. S.
- **Priority.** P2. What is slow at that size: G1003. What a table takes while it loads: G506.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g830-a-hundred-million-rows-what-bicraft-refuses-and-what-grows-faster-than-the-rows-2026-12-25).

### G876. A redacted copy: what is told and not settled (2026-12-26)

- **What.** `file.redact` keeps what is known to be harmless and takes out or lists the rest ([the rules](formats/import-sources.md#fileredact)). On 640 planted secrets none stayed without a word.
- **Why it matters.** The copy is made to be sent to somebody: what it keeps is seen, and what Desktop refuses is useless.
- **Left.**
  - **An option for the pictures and the texts of the report** (accepted by the maintainers on 2026-12-31; also said in G1331). Today they are kept and listed (`KEPT` and `UNCHECKED` in `crates/engine/src/redact.rs`), 20 to 80 places for a ready-made report. To do: `pictures` and `texts` of `file.redact`, `bicraft-cli redact` and the app's page: a picture becomes a plain one of its size, a text a placeholder of its length; names stay, since formulas name them. Its test: the planted cases of `crates/engine/tests/vectors/redact`. M.
  - **For Desktop**: a copy of a file Desktop saved, of one with a `DataMashup` part (queries, metadata and bindings are written anew) and of one with a live table, whose query is an empty table: do they open without a message, with their values?
- **Kept.** Names, stored rows unless `data` is asked, and words that are also words of the formats; the answer lists them and never says "verified". The shape of the queries is not offered (decided 2026-12-31).
- **Where.** `crates/engine/src/redact.rs`, `redact_strip.rs`, `redact_audit.rs`, `redact_known.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g876-a-redacted-copy-what-is-told-and-not-settled-2026-12-26).

### G840. Files named on Linux and Windows that a Mac refuses or takes for one: what is left (2026-12-25)

- **What.** Names that a Mac takes for one (`STRASSE`, `straße`) or refuses are told apart before anything is written, and a report that holds two is repaired ([pbip.md](formats/pbip.md#names-of-files-on-the-three-systems), `crates/env/src/names.rs`).
- **Why it matters.** One folder for two visuals loses one of them.
- **Left.**
  - Read the job `test (macos-latest)` of the last version on the public repository: the tests that failed on 2026-12-25 are `generated_folders_read_back_equal`, `generated_reports_read_back_equal`, `a_name_that_becomes_a_file_is_kept_or_refused_before_anything_is_written`, `hostile_names_answer_as_plain_ones`, `a_folder_renamed_by_case_keeps_the_files_that_do_not_change`, `the_open_file_is_known_by_another_name_of_its_folder`, `format_strings_are_written_as_the_renderer_does`.
  - On a Mac, write files named with letters added since Unicode 9.0 and two that differ by their case alone: whether they are refused or one. Apple's page speaks of 9.0 only; they are written as they are.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g840-files-named-on-linux-and-windows-that-a-mac-refuses-or-takes-for-one-what-is-left-2026-12-25).

### G838. A save of large tables: what is left (2026-12-25)

- **What.** Rows an import read are saved without being read again, columns and segments are encoded side by side, checksums are made on every thread. G262 is joined to this entry.
- **Why it matters.** Saving is what people wait for once a large model is loaded: 99 s for sixteen models of 10 million rows before, 28 % less now.
- **Left.**
  - Compress with one candidate a place (or none where the numbers hold few matches), then the check that each chunk reads back (`crates/xpress9/src/enc_lz77.rs`, `EncoderParams`). The stream stays valid XPress9 and the file may grow: measure both on the models of `engine-bench unseen`. Files with other parameters are opened in Desktop before it is the default, as blocks of other sizes were ([xpress9.md](formats/xpress9.md)).
- **Ruled out.** More threads: the compression keeps every one busy. Fewer arenas: a fifth less memory, time not known.
- **Also left** (G736 is joined to this entry).
  - A refresh over the same rows decompresses the stored files to compare them (`holds`, `crates/abf/src/writer.rs`): keep a hash of each file instead. M.
  - The refresh times of a project, and its storage statistics, are read by decompressing its whole `cache.abf`, again after each edit (`crates/engine/src/refresh_info.rs`, `storage::read_file`): read the blocks of the metadata alone. S.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g838-a-save-of-large-tables-what-is-left-2026-12-25).

### G856. Databricks results as Arrow files: what is left (2026-12-26)

- **What.** Results come as Arrow files, four at a time, through the workspace's storage when allowed: by default on the user's computer, by the administrator's choice on a server ([databricks-results.md](formats/databricks-results.md)). Databricks was met once by hand (2026-12-31), the rest by a fake server.
- **Why it matters.** Past 25 MB a result comes this way or not at all, and a type read otherwise in Arrow would be a wrong value.
- **Left.**
  - With a workspace: `BICRAFT_DATABRICKS_LIVE_DIR=DIR cargo test -p bicraft-databricks live_workspace` (`DIR` holds `host`, `http_path`, `catalog`, `token`): how each type comes in Arrow, whether files come compressed when nobody asked (LZ4 is refused, the statement runs again), what is answered when links are off.
  - With it: one load past 25 MB with the defaults, and the switch of Get data off then on.
  - A result with an `ARRAY`, `MAP`, `STRUCT`, interval or `VARIANT` runs twice, as Arrow then as JSON, which is billed twice: the text of a nested value has to be seen on a workspace before it is made from Arrow.
  - A preview of the Power Query editor that meets the limit shows the message alone; a refresh and a load ask, allow and start again (`crates/ui/src/large_results.rs`, `refused` is called from `data_load.rs`, `get_data.rs` and `app.rs`, not by the editor).
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g856-databricks-results-as-arrow-files-what-is-left-2026-12-26).

### G854. Loading from PostgreSQL: what is left (2026-12-26)

- **What.** Large tables, filtered and partitioned ones, views and queries are read by up to four connections that share a snapshot ([data-sources.md](formats/data-sources.md#postgresql)). What is held in memory and for whom: G1138.
- **Why it matters.** Loading a fact table from a database is the longest wait of a first report.
- **Left.**
  - The rows of a column of many different values wait until the table is read, then are numbered (`GrowingColumn::settle`, `crates/vertipaq/src/growing.rs`): number them while the rest is read. It counts for a load into a file, no longer for the first answer. A table of 14 columns and 10 million rows into a `.pbix`: 12.7 s against 4.7 held.
  - Redshift and Vertica share the code and use one connection: a server of each, to read a table of some millions of rows and compare its values.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g854-loading-from-postgresql-what-is-left-2026-12-26).

### G870. Questions composed at random: what they showed of the engine (2026-12-26)

- **What.** The bench asked forms of questions that are written down, so an engine can be tuned to them. The general way of evaluating needs an examination nobody can prepare.
- **Done (2026-12-26, branch `claude/forms-never-seen`; no engine code).** `cargo xtask open-bench set --questions composed` and `engine-bench unseen models|run|answers --questions composed`: twenty questions a model, put together from
  pieces by a seed, in DAX and in SQL written from the same pieces ([benchmarks-log.md](history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23)). A composition that the two languages would not mean alike is refused by a rule. The report tells each engine's
  total, median, 95th percentile and worst, the share stopped, and what the slowest questions have in common. The real `scenes` have them too. The mix, the rules and the figures beside the other engines are in
  `oracles/open-bench/COMPOSED.md` (private); the older questions are the same to the letter.
- **Answers.** 940 questions of two seeds and of `scenes` beside three other engines (seeds 418231 and 185183 at 1 M rows, six models of each at 10 M; 143501 over `scenes`): none of BIcraft's differs; four were stopped at 30 s. With the general evaluator, 3,831 answers at 2,000 rows (seeds 1 to 4), cold, warm and on one
  thread: none wrong; 83 questions had no reference answer in the 4 s allowed. One fault, found while the bench was written: [G871](history/gaps-done.md#g871-the-hour-of-a-moment-with-a-fraction-of-a-second-2026-12-26-closed-2026-12-28).
- **What the slow ones are made of.** BIcraft alone, 4 threads: a median of 4 ms at 1 M rows and 16 ms at 10 M, a 95th percentile of 0.42 and 4.6 s, a worst past 30 s: three questions, one of them at both sizes. One piece is in 158 of the 168 questions that take
  far more than their work asks, a key that is a column of the query; the others are nearly all a value for each member, folded.
- **Left, in the engine.**
  - **Done since 2026-12-29** ([G1124](history/gaps-done.md#g1124-a-key-that-the-question-itself-computes-what-is-left-2026-12-29-closed-2027-01-01)). **A key that is a column of the query** (`DEFINE COLUMN 'Sales'[Band] = SWITCH(TRUE(), …)`, `LEFT`, `UPPER`, `YEAR`, `HOUR`, `INT(DIVIDE(…))`): its values are computed for each row by the general evaluator, at each
    question; the store then groups by them. 0.2 to 2.3 s at 1 M rows, 2 to 10 s at 10 M. The expression is one of the column's values: computed once for each different value, or by blocks, it would cost a scan. M (estimated). A report has such a key as a calculated
    column, made at the refresh, and Microsoft's page advises against `DEFINE COLUMN`; a tool that writes queries does write it. The same key by `GROUPBY` over `ADDCOLUMNS` is not slow.
  - Done since: a value for each member folded under several keys, `IF([m] > k, [m])` included, is one reading. No composed question takes seconds at 1 M rows any more (2026-12-30, 340 questions in 3.6 s in all).
  - Done since, asked again at 10,000,000 rows on 2027-01-01 (seed 5518207, 340 questions over seventeen models, 4 threads): none stopped, 15.5 s in all, a median of 16 ms, a 95th percentile of 130 ms (4.6 s before), a worst of 1.2 s, the only one over a second. Last year's value beside the year's under three keys takes 21 ms, a sum of an expression by month 16.
    Members that pass a distinct count under a filter, by two keys, over 1,000,000 customers, take 1.8 s (past 30 before): ten million sets of products are counted.
- **Left, in the bench.** (1) The weights lean on what the public benches are known to ask, not on a count made on their documents: the network of the session refuses their sites. S. (2) Not composed: tables behind a many-to-many relationship, a second table of facts, inactive
  relationships, medians and percentiles, lists of rows, subtotals; the older questions ask them. S each. (3) 1 and 2 threads, and the real `weather` and `flights`, whose columns have no roles written in `real.py`. S. (4) A seed is kept unread for the judgement of the
  general way of evaluating: its SHA-256 is in `oracles/open-bench/METHOD.md`.
- **Where.** `xtask/src/engine_unseen/{compose,compose_sql,ground}.rs`, `xtask/src/open_bench/composed.rs`; the engine's side by its trace, not from a profile.
- **Priority.** P2.

### G913. Conditions and sums on columns of numbers nearly all different (2026-12-27)

- **What.** A condition or an expression of a row looked for each number in the table of its column's values, at random: 24 to 32 MB for 3 to 4 million values, past every cache, two thirds of the time of a question, most of all in conditions
  of several columns ([G868](history/gaps-done.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26-closed-2027-01-01)).
- **Done (2026-12-27, branch `claude/numbers-by-their-values`).** Whole numbers and amounts of such a column are read by expressions as sums already read them, one number a row in 32 bits or fewer (`scan::ByValue`), now divided by the step they share
  ([how](history/storage-engine.md#row-expressions-on-vectors-preview_eval_vectorsrs-2026-12-24-g686)). A comparison with a constant is a range of their ids and computes no number. Every operation over a block is compiled for the processor's vectors.
  The rows that a condition keeps are handed to the sum with the condition's own fingerprint, not copied twice and hashed on one thread. Rows kept are counted without a list of them where they are many. The least and the greatest of many members make a value for
  each group, not for each of the column's values, on one thread.
  Four sets known before and four models of a seed drawn after the build, 10 M rows, 4 threads: two columns together 21–38 → 13–22 ms, one condition or another 29–43 → 13–24, both with an average 25–66 → 16–25, a sum with an `IF` 21–66 → 11–33, the average of the
  members' least up to 455 → 133; the rest is level.
- **Tried, and left out.** Judging a block and adding it up at once, with no mask between the two: 1.1 to 2.1 times *slower* on six lines of two sets, since the vectors add by cell far slower than the scan does. It would pay after that adding is as good as the scan's.
- **Done (2026-12-27, branches `claude/engine-one-tree`, `-end`).** Decimal numbers are added in the pass as their column has them, and compared where the rows are; few groups take their sums in turns; blocks without a row are left out. A row asked for each value of a column read the numbers of other rows where the first and the last were as far apart as they were many: corrected, by a test that was there. **Tried, and left out**: sums of few values in one word a row, level with counting the rows of each value.
- **Left.** **A sum of decimal numbers** on one thread, on some columns (seeds 358882, 991733): it is exact, and cuts each number in two or counts the rows of each value. Numbers past 2^40 beside fractions (seed 991733, 35 ms) are added by the widest sums. To try: each value as a multiple of a
  step and a small rest, both in one word of 64 bits, so that one addition a row stays exact. Such numbers take 8 bytes a row and are read once for the condition, once for the sum. A condition on **one** such column is in [G1122](history/gaps-done.md#g1122-a-filter-around-the-rows-and-deviations-in-one-pass-what-is-left-2026-12-29-closed-2027-01-01), 1. A table that is read from its file on demand keeps the table of values. Whether the vectors' adding by cell can be that of the scan. M (estimated).
- **Where.** `crates/engine/src/preview_eval_blocks_held.rs`, `preview_eval_vectors.rs`; `ByValue` in `crates/scan/src/keep.rs`.
- **Priority.** P2.

### G919. Bounds of the parallel loops and of the scans that no random comparison of the engine crosses (2026-12-27)

- **What.** Since [G907](history/gaps-done.md#g907-new-members-of-a-period-are-miscounted-by-the-engine-as-it-is-where-members-and-periods-are-many-2026-12-27-closed-2026-12-27) the random comparisons ask each question past the bounds at which the evaluator takes another way. Two kinds stay out of their reach, no fault being known in either:
  - how many rows or members a task of a loop takes (`TASK`, `CHUNK` and `BLOCK` of `preview_eval_members.rs`, `_percell.rs`, `_vectors.rs`, `_once.rs`, `_rowmeasure.rs`, `_keyed.rs`, `_over.rs`, `_pred.rs`, `_fewrows.rs`: 1,024 to 524,288). Small models are one task, so that the seams between two are never asked, and the bound is read in the tasks, where the switch of the tests does not reach;
  - the choices of the kernels in `crates/scan` (rows held at once by the lists, the parts of bitmaps, tables of sums by id), which their own tests cross on random columns, not on questions.
- **Done (2026-12-28, branch `claude/seams`).** [Every such size](history/seams.md), 309 of them in `crates/scan`, `crates/vertipaq`, the plan by blocks and the store, is a constant in every program and may be drawn at random in the tests ([how](history/storage-engine.md#the-cuts-drawn-at-random-2026-12-28-g919)): the random questions of the
  other comparisons have the same answer to the bit wherever the loops are cut, on 1, 2, 3 and 7 threads, and so do the kernels' comparisons with plain loops. Each loop compiled for wider vectors is held to a plain one at every length.
  Six faults put on purpose at the seams are all found ([which](history/storage-engine.md#the-cuts-drawn-at-random-2026-12-28-g919)). In the engine users have, no fault was found.
- **Two faults found and corrected** in the plan by blocks (on by default since that day), both by `the_cuts_that_answered_otherwise_answer_as_the_general_evaluator`:
  1. *A wrong number instead of an error, over 4,096 rows and more* (since a4c23f8c7, 2026-12-26). `SUMX(ADDCOLUMNS(Sales, "g", VALUE(Sales[Tag])), IFERROR([g], -1))` is an error, since that of a made column is that of its table
     ([what DAX asks](history/batch-evaluation.md#what-dax-asks-of-them)); the single pass over the rows took a column read under `IF`, `COALESCE`, `&&` or `IFERROR` for one whose errors would be met. Such a column now goes that way only when it is seen to have a value everywhere.
  2. *A refusal, "a join of too many rows", over 2^24 pairs* (since be2f72907, 2026-12-26). `CALCULATETABLE(ADDCOLUMNS(VALUES(Team[Squad]), "v", [Units]), …)` under a filter on two columns: a row asked alone, which has no smaller part, kept the limit of rows asked together. It has its own, 2^27.
- **Left.**
  1. The cuts that nothing drew yet (`no` in [the table](history/seams.md)): most are of ways that only columns of thousands of values take. S (estimated).
  2. The sizes of arrays and the limits past which a question is refused are not drawn ([which](history/seams.md#not-drawn)). Version 0.16 has no evaluator to answer what the plan refuses: a comparison that lowers those limits and expects the words of the refusal is still to be made. S (estimated).
  3. Threads that load an opened file (`preview_eval_readied.rs`) start without the draw of the question; the comparisons ask models held in memory. S (estimated).
  4. The parts by which `XIRR`, `XNPV` and `LINEST` add doubles up (65,536 numbers each) are not drawn: these sums are compensated, not exact, so that other parts may change their last digit. They do not depend on the threads.
- **Not verified.** Nothing ran on Windows, macOS or in the browser; vectors narrower than 128 bits, as those of other processors, were not tried.
- **Where.** `crates/env/src/seams.rs`; `crates/engine/src/preview_eval_batch_seams_tests.rs`; `crates/scan/src/seams_tests.rs`, `widths_tests.rs`.
- **Effort.** S (estimated). **Priority.** P3.

### G946. What the plan by blocks still spends on numbers of many values and on members (2026-12-28)

- **What.** A condition on a column of two million amounts was computed for each of them, made a table of truths and looked up once a row; rows beside a number of their member were read three times; a member's last month was told by all the later ones again for each month; and a product of whole numbers past 2^53 was made a row at a time.
- **Done (2026-12-28, branch `claude/lines-first`).** Off by default as [G868](history/gaps-done.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26-closed-2027-01-01), but the first two, the fourth and the fifth, which the engine users have shares.
  1. [Limits on a column of many numbers](history/storage-engine.md#limits-on-a-column-of-many-numbers-preview_eval_limitsrs-scanspan-2026-12-28-g946) are two ends that the scan compares with the ids of its rows, not a truth for each value.
  2. The rows beside a number of their member (`VAR w = CALCULATE(AVERAGE(Sales[Amount])) RETURN CALCULATE(SUM(Sales[Amount]), KEEPFILTERS(Sales[Amount] > w))`) are judged and added in one reading (`scan::sums_between`).
  3. [Members seen for the last time, and few members a cell](history/batch-evaluation.md#members-of-a-period): each month's later days go on from the next one's, and the members of a small cell are judged one by one. What each way goes through is counted, and the lesser taken.
  4. A condition computed from one column with more than one value for sixteen rows is judged where the rows are.
  5. Whole numbers past 2^53 that 64 bits surely hold are multiplied, added and taken away on vectors.
  6. The bytes of a column made ready are measured once: a count of rows asked them of every column, value by value, at each question (found on the tree joined with `claude/engine-reunion`).
  - [Times, memory and answers](history/batch-evaluation.md#numbers-of-many-values-and-members-2026-12-28).
- **Left.** (1) Done since: an `IF` of an amount and a decimal number is computed on arrays, by vectors.
  (2) Done since: a long answer is written once as text, over HTTP and in a batch too since 2027-01-01 (G31), and copied with its escapes; a reply carries it twice because the protocol asks for both forms. (3) The mean of the least number of each of many days or members, by group (`AVERAGEX(VALUES(Sales[Day]), CALCULATE(MIN(Sales[Net])))`), makes a cell for each pair: 40 ms at 1 M rows, as in the engine users have. M (estimated). Asked again on 2027-01-01 (branch `claude/row-expressions`): 700,000 pairs over 5 M rows 87 → 75 ms, each least value being read anywhere in a dictionary of 5 M; 12 and 19 ms on two other sets. Nothing less than the pairs tells it.
  (4) One sum of decimal numbers under a condition over a million rows is 0.1 to 0.7 ms longer than an addition that is not exact, and ours is exact. (5) New members by group with ten thousand cells: the lists of members are most of it. (6) The questions `numbers_questions.py` asks of `ledger` (N2, M5) and `meters` (P3) name a column the model does not load, and are asked of nobody.
- **Found, not corrected.** `a_part_left_in_the_file_follows_it_or_fails` (`open_seed_tests.rs`) fails at times, for the words of an error: it is said in [G960](#g960-many-askers-and-little-memory-with-the-plan-by-blocks-what-is-left-2026-12-28).
  (7) Some fifty lines of the bench are 5 to 22 % slower than before the lot, most by under 0.7 ms ([which](history/batch-evaluation.md#numbers-of-many-values-and-members-2026-12-28)): not looked into further.
- **Not verified.** Nothing ran on Windows, macOS or in the browser. What Desktop answers to a product of whole numbers past 2^63 is not this gap's.
- **Where.** `crates/engine/src/preview_eval_limits.rs`, `preview_eval_factrows.rs` (`many_for_rows`), `preview_eval_vectors.rs` (`long_of`), `preview_store_waiting.rs`; `crates/scan/src/between.rs`, `membersets.rs`, `lib.rs` (`Span`).
- **Priority.** P3: what is left is milliseconds.

### G952. What is known of a column is kept until its data change: what is left (2026-12-28)

- **Done** (branch `claude/column-facts`, [storage-engine.md](history/storage-engine.md#facts-of-a-column-cratesenginesrcpreview_factsrs-preview_eval_factsrs-2026-12-28-g952)). Two facts are kept, both exact.
  1. **What a whole column adds up to**: sum, average, median, percentiles, deviations, ends, counts. Noted by the question that finds it, made behind for the columns of numbers in memory, kept between sessions for a file. A card without a filter is then answered without a row, and a file opened again without reading the column.
  2. **Whether one column tells another** (an id, its name, its town in one table without dimensions). A grouping by all of them is one by the id.
  The times are in the progress log and in `oracles/open-bench/FACTS.md`.
- **Looked at and not made**, each for its reason; none was measured by itself but where said.
  - *Samples of an expression, of several columns together* (`sampled_apart`, `come_again`): they are of what the question writes, not of a column: no fact of a column replaces one.
  - *Bounds that cut a column into ranges of equal rows, the values that come most*: a page deep in the rows would still read each row once to find those of its range; the bounds save the reading and the sorting of 32,768 of them. On 5 M rows such a page takes some 30 ms, the median of numbers nearly all different 170. Ranks, medians and pages are being changed by `claude/order-first`, which may ask for these bounds: they belong in `Facts`.
  - *Segments left out or taken whole by their least and greatest value*: the data ids of each 64 K rows do it now for a range; `claude/lines-first` works there.
- **Done (2026-12-31, branch `claude/large-files-opened`).** What is known of a table that Power Query loaded is kept with its rows; `bicraft-cli dax-query`, `run`, `render` and the PDF export write what their questions found.
- **Left.**
  - `COUNTROWS(SUMMARIZE(T, T[id], T[name]))` still reads the rows, though the ids are counted already. S. Tried in the evaluator, left out: leaving out of such a count the columns told gained nothing that was seen, and one question of `work_counts` took 1.7 times the steps.
  - Under a filter that leaves few rows, the groups of an id and its name are numbered as before. M.
  - The least and greatest of a column nobody asked for are not made behind, nor anything of a column of more than a million different values or read segment by segment. S.
- **Not run**: Windows, macOS, 100 M rows, a disk out of the page cache, a DirectQuery source, Power BI Desktop (nothing it reads or writes changes).
- **Effort.** Given at each point (estimated). **Priority.** P3.

### G953. Groups by an id and a number are slow where nearly every row is its own group (2026-12-28)

- **What.** `TOPN(100, SUMMARIZECOLUMNS(F[id], F[qty], "a", COUNTROWS(F)), …)` over 5 M rows, some 4 M different pairs and no column that tells the other: 0.7 to 1.5 s on 4 threads, 1.4 to 3.9 on one, with the plan by blocks or without. Found by the bench of [G952](#g952-what-is-known-of-a-column-is-kept-until-its-data-change-what-is-left-2026-12-28), there before it.
- **Where the time goes.** Not looked at. The combinations are told apart by sorting them (`scan::Combined::of`), listed in the order of their first rows, then counted by a second scan.
- **Left.** Count while telling them apart, and keep the hundred first rows without a list of all. M (estimated).
- **Priority.** P2.

### G936. A report opens on what it last showed: what is left (2026-12-27)

- **What.** A report opens on the page, slicers, filters and values it last showed while its data loads ([what is kept](dev/memory-and-files.md#the-last-state-of-a-report)). It is on by default (`BICRAFT_LAST_STATE=off`), and opens on the page last seen, not the one saved in the file: decided on 2026-12-31.
- **Why it matters.** Values of a report are written in the user's cache folder: they must be that user's alone.
- **Left, on a machine.** Linux was tried, and on Windows the tests and `bicraft-cli view`. Not tried: the app's window on Windows and macOS, and the rights of the kept folder under `%LOCALAPPDATA%` (outside Unix, BIcraft trusts the folder's own rights).
- **Where.** `crates/engine/src/preview_last.rs`, `crates/env/src/scratch.rs` (`is_private`), `apps/bicraft-desktop/src/local.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g936-a-report-opens-on-what-it-last-showed-what-is-left-2026-12-27).

### G960. Many askers and little memory with the plan by blocks: what is left (2026-12-28)

- **What.** The plan by blocks (on by default since 2026-12-28) asked by several at once, stopped, and given little memory.
- **Done (2026-12-28, branch `claude/askers-new-engine`).**
  - **Stopping.** The plan looked at the clock and at its caller between operators only: on 10 M rows a question went on for up to 2.8 s after its time was over (0.3 s at the median of fifteen heavy questions); 0.04 s at most now for fourteen of the fifteen, 0.14 s for a running total over each row. Every loop now looks for itself ([Worker pool](history/storage-engine.md#worker-pool), "Told to stop"). A question
    stopped after any number of looks leaves nothing wrong behind: `a_question_stopped_anywhere_changes_no_later_answer` stops 144 drawn questions at four moments each and asks them again.
  - **Memory that was not reserved.** The groups of many rows, the texts sorted, the columns that a query defines and the halves of a column of texts are reserved. A column that a query defines is made of its different values: `HOUR` of 10 M times by group takes 157 MB instead of 1,221, and 0.18 s instead of 2.2.
  - **Cells without room** are refused after half a billion rows read again, or 64 readings of the table. A question of 800,000 cells under a cap that held none of them went on until its time was over.
  - A question whose time runs out says in which measure, as the evaluator does; the plan did not.
  - A grouping whose list of combinations did not fit was refused for "more than N combinations": it says the memory now.
- **Left.**
  - (Done 2026-12-29, branch `claude/first-rows-016`.) The first rows of a table in the order of its own columns: [G992](history/gaps-done.md#g992-the-first-rows-of-a-large-grouping-with-the-plan-by-blocks-what-is-left-2026-12-28-closed-2027-01-01). The table of askers below is from before; it was not measured again.
  - Done 2026-12-31 (branch `claude/slicer-clicked-again`): a slicer clicked again no longer reads the rows, for sums, counts and averages ([how](history/storage-engine.md#a-slicer-clicked-again-engineby_choices-2026-12-31-g960-g810)). 3 M rows, 4 threads: a page of six visuals 15.6 to 16.9 ms a click before, 7.2 to 8.0 now.
    Left: a distinct count, and a visual by the very column of a slicer, still read the rows (2.5 to 3.2 ms each there). For the second the scan without that filter is tried and does not serve; why was not found. S to M.
  - Done since: measures that each read the two before in an `IF` are evaluated once each ([G957](history/gaps-done.md#g957-measures-that-read-the-one-before-twice-nested-take-two-seconds-by-blocks-2026-12-28-closed-2026-12-29)).
  - Seen on the way, not of this lot: `open_seed_tests::a_part_left_in_the_file_follows_it_or_fails` failed in two of ten runs of the engine's tests, one with the plan off and one with it on, and passes alone. A query answered `failed to fill whole buffer` where the test waits for words that say the file changed: the test writes the file
    again while the session that opened it may still read it (deduced, not shown). No wrong value, an unclear message. S.
  - (Done 2026-12-31, branch `claude/old-evaluator-leaves`.) The halves of a column of texts of one dictionary put together hold each different text once and a number for each row, and reserve that: they were refused for the texts of every row. Test: `halves_of_repeated_texts_hold_each_once`. Halves whose texts come from several dictionaries still write one for each row.
  - `TOPN(…, SUMMARIZECOLUMNS(…))` by ranges of groups: [G932](history/gaps-done.md#g932-the-plan-by-blocks-needs-more-memory-than-the-evaluator-under-a-small-cap-2026-12-27-closed-2026-12-28).
  - Done since: a rank of each of a million members by their sum, or a running total over as many, ends in under two seconds ([G1094](history/gaps-done.md#g1094-what-each-of-a-million-members-asks-of-the-others-2026-12-29-closed-2027-01-01)).
  - (Done 2026-12-31, the same branch.) The columns read before the plan begins, those of a file just opened and those an import left to make ready, are under the stop: once whoever asked has left, the next one is not begun. Test: `the_columns_named_ahead_are_not_read_for_an_asker_who_left`.
  - Tried, left out: what a server's evaluations allocate beyond what is reserved, counted once for all of them instead of by each (`bicraft_mem::Watch`). The process' resident memory holds what the allocator keeps, so that it refused more questions, not fewer.
- **For long.** Four askers for 70 minutes under a limit of 1 GB, 1 M rows, one question in five left before its answer, measures added and removed, the caches emptied and the model refreshed meanwhile: 65,880 answers, none wrong, 175 questions refused for want of memory, no deadlock, no growth of what the process holds.
- **Askers at once.** 10 M rows, 4 threads, thirty drawn questions, every answer right, none refused; answers a second and the wait that 95 % did not pass, `claims` then `events`:

  | Askers | Plan off | Plan before | Plan now |
  |---:|---|---|---|
  | 1 | 54 / 51 ms; 38 / 69 ms | 8.7 / 1.24 s; 10 / 112 ms | 8.7 / 1.28 s; 10 / 124 ms |
  | 4 | 67 / 181 ms; 49 / 217 ms | 12 / 5.6 s; 9.9 / 4.2 s | 12 / 5.3 s; 13 / 0.43 s |
  | 16 | 70 / 0.38 s; 49 / 0.48 s | 14 / 3.9 s; 18 / 2.1 s | 15 / 4.0 s; 21 / 1.3 s |
  | 64 | 70 / 1.2 s; 55 / 1.4 s | 23 / 6.7 s; 20 / 5.2 s | 26 / 11 s; 19 / 5.3 s |

  The process held 0.7 to 1.5 GB at most with the plan off, 1.7 to 4.8 with it. Asking costs nothing more for the looks: before and now are level within what two runs differ by.
- **Where.** `crates/scan/src/pool.rs`, `crates/engine/src/preview_eval_batch.rs` (`in_time`), `preview_eval_batch_run.rs` (`may_halve`, `halves_joined`, `combined`). Harness: `oracles/open-bench/askers.py`.
- **Priority.** P1 since the plan is on by default (2026-12-28).

### G961. A server asked by several takes more memory than its limit for moments: what is left (2026-12-28)

- **What.** A memory limit counts what the program really holds ([what the limit counts](dev/memory-and-files.md#what-the-limit-counts)). Under 24 limits and 216 gestures no program ended and none passed a pod's margin (the limit, half of it and 256 MiB; [measures](history/beyond-ram.md#memory-told-and-held-2026-12-31)). Beyond the limit, for moments, some things are still held.
- **Why it matters.** Without that margin the system ends the program; with it, memory is paid for that is rarely used.
- **Left.**
  - **A column of many values read for the first time** is numbered whole: three million different texts hold 190 to 330 MB under a limit of 128, ten million up to 0.6 GB over 768 MiB. To do: number it by parts (`crates/engine/src/preview_store.rs`, `crates/scan/src/pool.rs`). M.
  - **The numbers of a column** (`nums`, `currency`, `ints`, `wholes` in `preview_store.rs`) take 16 bytes a value; 9 would do. M.
  - **The peaks of the 26 drawn questions** (`cargo xtask engine-bench unseen`, 10 M rows; 1,214 MB median, 2,732 the highest on 2026-12-24) were not measured since the plan by blocks answers alone. Measure, then reserve what the worst takes unseen. S.
  - **Several readers at once** reserve up to a fifth more than the limit for a moment: what a question made of shared columns is counted once it ends. Hand its reservation over to what is kept (`sync_kept` in `preview.rs`). M.
  - **A column written again for a relationship** is counted once read, not before (`written_again` in `write_memory.rs`). S.
- **Ruled out.** Reading a large column a segment at a time: twice as long for 30 to 40 MB less. Giving freed memory back at once: 15 to 40 % longer.
- **Priority.** P3: the margin holds what is left.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g961-a-server-asked-by-several-takes-more-memory-than-its-limit-for-moments-what-is-left-2026-12-28).

### G968. The readers and writers of this version, attacked: what is left (2026-12-28)

- **Done** (branch `claude/new-readers-fuzz`; [fuzzing.md](history/fuzzing.md)). Three new cargo-fuzz targets, each with its smoke test: `xpress9_blocks`, `kept_files`, `waiting_columns`; a smoke test alone for the parts of columns (`column_parts`). Five hours of cargo-fuzz in all, no crash, hang or memory without a bound.
  - **Three faults, found by reading and corrected**: a file of kept aggregations whose count lies stopped the program, damage before its CRC-32 being enough (F19); classes that no value has, in such a file with a right CRC-32 (F20); decimals of a Databricks file with thousands of places (F21).
  - The writer of XPress9 is read back by our decoders and by the one ported from upstream at each size around 64 KiB, 1 MiB and 2 MiB, for data that compresses more or less than where literals of eight bits begin.
  - `a_damaged_file_that_answers_first_gives_no_other_value` failed: opening refused each of its files, so that no question was asked. Its file is larger now and damaged files are asked. No reader was wrong.
- **What a checksum does not promise.** A block's checksum and the CRC-32 of a kept file tell of damage. Who writes the file with a right one can give wrong figures, never a fault: that is what the tests assert.
- **Left.**
  - `kept_files` under ASan: the engine built so takes more than the 16 GB of this machine. The paths of the sources in a kept table are not fuzzed, for they would be read.
  - `waiting_columns` runs four inputs a second: a longer campaign on a machine of its own.
  - Not run: Windows, macOS, the crates' other suites, `cargo xtask heavy`.
- **Where.** `testsupport/xpress9_blocks.rs`, `waiting_columns.rs`, `kept_report.rs`; `crates/engine/src/preview_fuzz.rs`; `preview_eval_aggs_disk.rs`.
- **Effort.** S (estimated). **Priority.** P3.

### G956. The stored verdicts and the public pages asked of the plan by blocks: what is left (2026-12-28)

- **What.** The plan by blocks agrees with every stored verdict of Microsoft's engine and every example of the public pages asked of it. Two answers are readings that no page nor verdict settles.
- **Why it matters.** A wrong reading gives a wrong figure, in forms few reports hold.
- **Left**, in the DAX query view:
  - A function of the model that names a measure the query redefines: ours reads the model's (`keep_models_own`, `dax_rename.rs`). Model `shop.bim` of `crates/engine/tests/documented` with a function `f = () => [Total]`: `DEFINE MEASURE Sales[Total] = 1 EVALUATE ROW("a", f(), "b", [Total])`.
  - `LOOKUPVALUE` under `CALCULATE(…, USERELATIONSHIP(…))`, a filter on the table so reached: ours counts it among the tables whose filters are lifted, as `RELATED` follows it (`preview_eval_lookup.rs`, `lookup_removes`).
- **Elsewhere.** The blank member between an imported and a DirectQuery table is in G548; the calls no page describes in G442.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28).

### G962. The engine compiled for the browser: what is left (2026-12-28)

- **What.** The browser app asks its server every question. Whether the engine, and the plan by blocks above all, could run in the page itself was never tried: one thread, sizes of 32 bits, no clock nor
  files but those the page gives, the browser's own stack ([webui.md](history/webui.md#the-engine-and-the-browser-2026-12-28-g962)).
- **Done (2026-12-28, branch `claude/browser-new-engine`).** The engine compiles for `wasm32-wasip1` and for 32-bit Linux, and answers in Chromium as the native one does, by the plan and by the evaluator.
  - Limits of 4 and 8 GiB on what a file holds (`8 << 30` as a `usize`) were 0 on 32 bits: every data model was too large. Without a limit there now, but memory.
  - Measures nested deep ended the program: the stack of WebAssembly's calls is the browser's (about 1 MB) and cannot be enlarged. The levels of an expression are counted there, and past 300 refused
    ("measure references nest too deeply"): some 150 to 300 measures one in another by the evaluator, 75 to 150 by the plan. The desktop and the server answer a thousand, as before. Tried in Chromium on six shapes of measures at 70, 140, 290 and 1,000: answered or refused.
  - No sign-in is remembered where a file cannot be its owner's alone; a temporary file is not written by several threads where a place cannot be written alone.
  - `TOPN` by a column of numbers or dates in ascending order gave **other rows than the first ones** on 32 bits, without a word, by the general evaluator (seen in Chromium): what was not kept had the
    greatest `usize` for a place, left out because it does not fit an `i64`, and there it does. The plan by blocks had them right. 164 questions on first rows, at 100,000 and 1 million rows, on and off, are the native engine's now.
  - Exact sums of doubles counted the rows they add at once up to 2^40, which 32 bits do not hold: they were added in smaller pieces, slower and right.
  - The library tests of `bicraft-engine` on 32-bit Linux, the plan on: 281 of 2,041 failed, 2 do now, both on how many bytes a table of values takes (a value is smaller there), which are no fault.
- **The browser app holds no engine** (decided by the maintainers on 2026-12-31): the module as tried is 26 MB in gzip beside 7.5 for the app, and nobody asked for a report opened without a server. [limits.md](limits.md) says so. What it would take, for the record:
  - Power Query does not run there: it starts a thread for its stack ("could not start the M evaluation thread"). A saved file opens and answers; nothing can be imported or refreshed. S.
  - `rustls-native-certs` does not compile for WebAssembly: the trial used a changed copy, outside the repository. A session without its connectors would need none of it, and a smaller module. M.
  - `wasm32-unknown-unknown`, the target of the app, was not tried: its standard library has no clock, and the engine reads one for its time limits. S to M.
  - Tried in Chromium alone; other browsers have stacks of other sizes. S.
- **Left.** No check of the gate runs the engine on 32 bits, so what was corrected can come back: `cargo test -p bicraft-engine --lib --target i686-unknown-linux-gnu` tells it (5 min to build and 10 to run on 4 virtual cores; it needs `gcc-multilib`), nightly at the most. S.
- **Priority.** P3: nothing of it is in the product.

### G1003. What a hundred million rows show of the plan by blocks (2026-12-28)

- **What.** The plan by blocks asked, at 10 M and 100 M rows, the 22 questions of the bench and 60 of two drawn models (seed 931029: `stock`, 133 M rows; `survey`, 100 M rows and a bridge), beside the evaluator and a reference of the values, on 4 cores and 16 GB
  ([times](history/benchmarks-log.md#a-hundred-million-rows-by-the-plan-by-blocks-2026-12-28)). None is wrong; one is refused.
- **Done (2026-12-28, branch `claude/hundred-million`).**
  - **A sum by a column that rows lead to several values of was made three times and thrown away.** Past 67 million pairs of a group and a member the cells were given up, though nothing is kept for a pair on that way (`Engine::added`), then each member had a scan. Four columns, one through
    a bridge, 100 M rows: 7.1 → 2.2 s. The engine users have had the same fault: 6.9 → 2.2 s. Test: `pairs_that_are_added_and_not_kept_have_no_limit`.
  - **The keys of a large grouping were looked for one by one.** They were dealt out to 32 tables by bits of their hash that each table then placed them by, and the hash of a double had low bits of few values. Past some millions of different values a key took 1 to 6 µs for 0.06 to 0.1. The different values of
    an expression of a row: 2.3 → 1.0 s at 10 M rows, over 30 → 10.5 s at 100 M (84 M values). Test: `the_keys_of_a_part_have_places_of_their_own`.
- **Done (2026-12-29, branch `claude/past-memory`)**, points 2 to 4 of what was left. Our own figures: the star of the bench, eleven questions of nearly one group a row, 4 threads, each asked once.
  - **Groups past the memory go by ranges of a column** ([how](history/batch-evaluation.md#groups-past-memory)). 10 M rows: under `BICRAFT_MEMORY_LIMIT=1G` ten of the eleven were refused, five of them after 13 to 14 s; all are answered, in 0.1 to 8.1 s. Under 2 GB two were refused, after 3 and 19 s: 6.6 and 6.1 s. On one thread and 1 GB,
    0.2 to 25 s where refusals took up to 57. Under 512 MB nine are answered, two refused.
  - **100 M rows.** Ten of the eleven were refused under 12 GB and under 4. Under 12 GB all are answered: 4.6 to 11 s for two, 41 to 53 for six, 79 and 105 for two; the eleventh takes 2.2 as before. Under 4 GB nine are, in 50 to 91 s; an average beside a greatest of the groups and the different values of an expression are refused.
  - **More than 50 million groups** were refused however much memory there was. Where rows hold them all they go by parts too; a crossing that no row holds, and an answer of as many rows, are refused as before.
  - **Pairs through a bridge** that are too many are counted from the classes: they were made and thrown away three times. Not timed.
  - **The different values of an expression** of numbers, counted, 10 M rows: 1.1 → 0.36 s, the process 1.25 → 0.77 GB. 100 M rows under 12 GB: refused → 4.6 s.
  - **What fits is level**, by turns: the 22 questions of the bench 202 → 201 ms on 4 threads, 495 → 488 on one.
  - **A wrong answer of the lot itself**, never merged: a share of what is selected (`ALLSELECTED` in the rows of a table) was that of a part. Found by random questions on more seeds; such rows are not parted.
  - **Joined to what 0.16.0 ships (2026-12-29, branch `claude/past-memory-016`)**, beside the first cells by ranges of `claude/limits-held`: [two ways, which never nest](history/batch-evaluation.md#groups-past-memory). `past_memory.py`, 10 M rows, `BICRAFT_MEMORY_LIMIT=1G`, 4 threads: the version before
    the join refused eight of the eleven questions, four of them after 13 s; all are answered, in 0.04 to 5.9 s, the process at 940 MB at most. What fits is level, by turns: the 22 questions of the bench 154.5 → 154.3 ms on 4 threads, 485 → 483 on one.
  - **Random questions under four caps**, 512 KB to 4 MB over 50,000 rows, on 1 and 4 threads (`past_memory_drawn.py`): of 2,152 asked, 12 seeds, 668 were refused before and 344 are now; each answer is that without a cap, and none that was answered is refused. 380 more seen as a role: 136, then 90.
  - **A wrong answer of the first cells by ranges**, in no version published: a measure that lists the column the ranges are of, its filter taken away (`CALCULATE(COUNTROWS(TOPN(…, SUMMARIZECOLUMNS(Sales[Customer], …))), ALL(Sales[Customer]))`), saw the members of the range alone: 20 for 3,067.
    Test: `what_a_measure_lists_sees_no_range_of_the_cells_around`.
  - Tests: `preview_eval_batch_regions_tests.rs`, `pairs_that_are_too_many_are_counted_and_not_made`. `BICRAFT_FUZZ_SEED` draws other questions.
- **Left.**
  1. (Done 2026-12-29, branch `claude/first-rows-016`.) The first 502 rows of a table by its own columns at 100 M rows, 4 threads, 16 GB, each question asked once in a process of its own: by two columns 46 → 3.0 s, by three 43 → 3.0 (from the last value 42 → 3.1, by day first 44 → 1.9), by store, customer and day refused after 62 s → 2.3.
     The process held 5.4 to 6.4 GB and holds 2.2 to 2.8. How: [The first rows of many groups](history/batch-evaluation.md#the-first-rows-of-many-groups), what is left: [G992](history/gaps-done.md#g992-the-first-rows-of-a-large-grouping-with-the-plan-by-blocks-what-is-left-2026-12-28-closed-2027-01-01).
     Test: `first_rows_whose_groups_do_not_fit_come_from_the_first_values`.
  2. **50 s for 100 M groups** is long. The key of the parts is read for every row at each part, and the rows are not dealt out once; a first try at all the groups costs some 9 s before the parts. M (estimated).
  3. (Done, above.)
     Under a small cap, what is still refused: an answer whose own rows do not fit; a cap under the columns the question reads, 4 bytes a row each; a table read again for each of its rows (`FILTER(t, [v] >= AVERAGEX(t, [v]))`); groups with subtotals or in the cells of another grouping, and rows that `ALLSELECTED` goes back to,
     which go by halves up to a million rows and are refused beyond.
  4. (Done 2027-01-01, branch `claude/row-expressions`.) Texts that an expression makes have a number each already: their different values are told by these, without the group of each row. The names beside a kind, 5 M rows, 2.5 M names: 641 → 514 ms, most of it the making of the texts. In a language whose letters tell, as in en-US. Test: `different_texts_of_an_expression_are_told_without_groups`.
- **Found beside it, corrected 2026-12-28 on `claude/tests-that-outlive`.** `RANKX(ALL(Prod[Name]), TOTALYTD([Units], Cal[Date], ALL(Prod)))` had rank 1 by the plan and 2 by the general evaluator, as with `ALL(Cal[Month])` and `Cal[Month] > 2`. The plan was right. In an iterator the evaluator's `TOTALYTD`,
  `TOTALQTD` and `TOTALMTD` kept the row that had become a filter, and a measure turned it into one again: the year to date of a month was the month alone. `CALCULATE` with `DATESYTD` was right. Tests: `to-date-of-each-month` and `to-date-ranked` of `tests/documented/questions.json`.
- **Not measured.** Windows, macOS, Power BI Desktop's answers, models of texts at this size (`events`, [G830](#g830-a-hundred-million-rows-what-bicraft-refuses-and-what-grows-faster-than-the-rows-2026-12-25)).
- **Done (2026-12-29, branch `claude/decimals-and-counts`).** How many members a filtered `SUMMARIZECOLUMNS` keeps (Q18): since [G963](history/gaps-done.md#g963-counting-the-members-that-a-filtered-grouping-keeps-is-slower-by-the-plan-by-blocks-2026-12-28-closed-2026-12-28) no cell was made, but the store listed the values met, one after the other, to have them
  counted: ten million at 100 M rows. A column of the facts themselves is now counted as a distinct count, by every thread, and listed nowhere (`Run::counted_cells`). 4 threads: 14 → 11 ms at 10 M rows, 188 → 83 at 100 M (the evaluator 84); one thread 42 → 27, 513 → 321 (309). The sums of decimal numbers are [G1002](history/gaps-done.md#g1002-a-sum-of-decimal-numbers-takes-two-to-three-times-longer-for-each-row-past-32-rows-a-value-2026-12-28-closed-2026-12-29).
- **Priority.** P2 since point 1 is done.

### G1032. A second reading of what 0.16.0 changes (2026-12-28)

- **What.** The difference of `crates` and `apps` between 0.15.2 and `lead-merge-1225c` at b5909d1b (803 files, 150,466 lines added), read by one reader who wrote none of it, branch `claude/review-016`.
- **Found and corrected**, each with a test seen failing without its change:
  - The job that adds a report's sums up behind had no clock: a calculated column computed in the session (added and not saved, or a project's before its refresh) that reads `TODAY()` or `NOW()` had the values of 30 December 1899 there. On a `.pbix` of
    300,000 rows, a sum of 154,596 became −600,546 1.5 s after the first answer (`bicraft-cli mcp`), and stayed so. 0.15.2 has the same line. The job now takes the columns the session computed, and its clock (`background_jobs_read_the_day_as_the_session_does`).
  - The sums kept between sessions of a project were those of such a column too, and their key has no measure: `Qty * [Rate]` with `[Rate]` changed from 2 to 3 was answered 14,070 instead of 21,105 at the next opening. A model with a table or a column that the
    stored data do not hold now keeps none (`all_stored` in `preview.rs`, `aggregations_of_a_column_computed_here_go_with_the_measure_it_reads`).
  - The facts of columns were read from a folder others may write in, as the sums beside them are not (`facts_in_a_folder_others_may_write_in_are_not_believed`).
- **Read whole**: `kept_here.rs`, `preview_last.rs`, `preview_facts.rs`, `preview_eval_facts.rs`, `preview_eval_aggs_disk.rs`, `preview_store_known.rs`, `preview_kept.rs`, `preview_moment.rs`, `preview_crc_file.rs`, `newest_rows.rs`, `sums.rs`, `aside.rs`, but for their tests;
  the reading and checking code of `preview_store_part.rs` and `dec_ranges.rs`, most of `preview_kept_columns.rs`, `read_rows.rs`, `dec_heads.rs` and Databricks' `links.rs`; the changes of `save.rs`, `refresh.rs`, `refresh_cache.rs`, `refresh_pbix.rs`, `pbix_struct.rs`, `crates/abf`, `crates/opc`, `crates/pbip`,
  `crates/mcp`, `serve_cmd.rs`, `view_cmd.rs`, the first two thirds of `structural.rs` and of `dax_query.rs`. About 14,000 lines.
- **Tried, and right**, with the built `bicraft-cli`:
  - a `.pbix` of 43 MB with one bit changed in its data, 60 places, four questions each: 152 answers right, 88 refused, none wrong. From three such files, `.pbix` saves are refused; a project is written without rows and says so;
  - a save with too little room on the disk (three sizes): refused, the file the same, still read. A save killed at 16 moments: the former file each time, whole; once a whole `.bak` beside it, never a temporary file;
  - three files of this version read by the readers of 0.15.2 (`bicraft-pbix`, `bicraft-xpress9` at af10cd9cb): the same decompressed bytes as by this version's;
  - four programs at once on one file, asked again and again: one answer; what they keep is readable by its owner alone.
  - `bicraft-cli serve` with three readers whose rows go by who they are, on one shared copy: 225 questions at the same time, each answered with its reader's rows; a caller without a token has 401, `view.kept` is refused, and nothing is kept in the server's user folder.
- **Looked for in the added lines, by search, and not found**: a division, a shift, a cut or a step whose size comes from a file or a question and is not bounded before.
- **Done (2026-12-31, branch `claude/nothing-private-shown`): the three small things.** A kept folder is believed only when it belongs to this user and nobody else may write in it. The sums and facts of a project go by the system's own marks of its files too: written again under the size and the time they had, they are other data, and a session that read them before keeps nothing.
  Each write has a temporary name of its own. Tests, seen failing without it: `a_folder_of_another_user_is_not_believed`, `a_project_written_again_under_its_former_time_is_other_data`, `two_writers_of_one_kept_file_do_not_share_it`.
- **Left.** Not read: the plan by blocks (`preview_eval_batch*.rs`, `preview_eval_vectors.rs`, some 30,000 lines, read since in [G1038](#g1038-a-second-reading-of-the-plan-by-blocks-what-it-found-and-what-is-left-2026-12-28)), `crates/scan`, the rest of the storage engine, the renderer, the interface, the other connectors; `crates/vertipaq` but for the lines the search gave. Of the server, no more than the line above was asked.
  Windows and macOS not tried.
- **Priority.** P2: what is left is a risk, no fault seen.

### G1006. Answers judged by engines that share nothing with ours (2026-12-28)

- **What.** The random comparisons of the plan by blocks ([G868](history/gaps-done.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26-closed-2027-01-01)) have our general evaluator for a judge. A fault the two share is not seen, and the general evaluator leaves with 0.16.0.
- **Done (2026-12-28, branch `claude/judge-outside`).** A judge outside: questions as reports ask them, composed from a seed, each written in DAX and, from its meaning, in SQL answered by DuckDB and in part by PostgreSQL, over the same rows. It is the maintainers' (`oracles/judge-outside/`, a command that runs with a seed).
  Drawn: cards, charts, date hierarchies, matrices with subtotals, first cells, slicers, lists of rows; shares, 22 periods, running totals, ranks, medians, distinct counts, first members, windows, measures by name, `SWITCH` over a slicer, a calculation group; over models with blanks in keys and values, members without rows and rows without members,
  empty and one-row tables, duplicates, amounts of 15 digits, dates before 1900, texts that differ by case or accents, a snowflake, an inactive relationship, one that filters both ways, one of many to many, and on the public flights of 2013. The figures of the runs are in the [progress log](history/roadmap-log.md).
- **Found and corrected.** Outside a visual's groups, `FILTER(VALUES(Customer[Id]), NOT ISBLANK(CALCULATE(DISTINCTCOUNT(Sales[Product]))))`, alone or in `TOPN`, left out the members whose only rows have a blank there, whose distinct count is 1 (`DISTINCTCOUNT` [counts the blank](https://learn.microsoft.com/dax/distinctcount-function-dax)).
  The engine as it is alone, by its short way for members with rows (`preview_eval_absent.rs`, G833), never published; the plan by blocks was right.
- **Found and corrected, in every evaluator.** Over a relationship that filters both ways, a filter of the facts that keeps blanks (`CALCULATETABLE(VALUES(Store[City]), ISBLANK(Sales[Status]))`, a visual by `Sales[Status]`, a slicer of stores beside it) listed the "(Blank)" store although every sale kept has a store, and so did a visual by a column of another table, in the cell of its blank member (sales without a day):
  a filter on blanks lets pass the blank row of the facts, which they do not have, and the relationship took it for a sale without a store (`propagate_codes`, `led_codes`). The other comparisons could not see it, for all our evaluators share that rule. The blank member is that of
  the rows without a match ([Learn](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand), "Regular relationships"), and the same filter written `FILTER(Sales, …)` gave the right answer.
- **Settled, ours right.** Each had made the SQL differ: filters of another table leave the groups of `SUMMARIZECOLUMNS` alone ([Learn](https://learn.microsoft.com/dax/summarizecolumns-function-dax), "SelfValue", and the stored verdicts `sc-own-`); `COUNTBLANK` counts no empty text; `PARALLELPERIOD` gives every day between the first period and the last;
  `DATESBETWEEN` with a blank end has no end; an inactive relationship gives a blank member; the rows of a `FILTER` of the facts filter the tables they lead to.
- **Settled (2026-12-28, branch `claude/judge-roles`): no answer was found to depend on what was asked before, under a role.** The three questions told of here (`BICRAFT_FUZZ_SEED=124161136`, model 124161136071, queries 9, 13 and 18) had another cause. Which blank rows a table shows under roles is made whole with the
  reader's rows (`Security::blank_rows`), before any question; asked 1,541 times in 1,752 questions, it was known each time. The first form of the correction asked whether the table *shows* a blank row, and the answer is no for one that several roles hide, which still takes the facts without a match and leads them to the next table. `may_show_blank_row` asks both now, under a role as without one, and `loses_blank`
  asks instead of reading what is known. No answer changed by this was found.
- **Done (2026-12-28, branch `claude/judge-roles`): the judge draws roles**, and what it left out. Roles: a filter on a dimension, two tables, the facts, the calendar, the far table of a snowflake, a table of many to many, facts that hide the members of a dimension both ways, several roles at once, on one table or several,
  `USERPRINCIPALNAME()` and `USERNAME()`, a role that hides all. Each question is asked by two readers in a session they all share, and a share of them again, last first. Then texts as results, `ALLSELECTED` in the rows of an iterator, periods of days that are not whole months.
  Beside it, a twin of a model whose hidden rows are others: a reader must be told the same to the letter (values, order, counts, cut answers, error texts, pages of a table); and a server asked by all its readers at once.
- **Found and corrected: rows that a role should hide**, [G1052](history/gaps-done.md#g1052-a-role-left-the-rows-without-a-match-visible-two-tables-away-and-over-many-to-many-2026-12-28-closed-2026-12-28).
- **Found and corrected, in the plan by blocks alone.** `SUMX(FILTER(VALUES(P[Name]), CALCULATE(SUM(S[Q])) > 5), CALCULATE(COUNTROWS(S), ALLSELECTED(P[Name])))` in the rows of another iterator (`ADDCOLUMNS`, not a visual) went back to the rows of that one: 3 where 2 is right, and a number where nothing is kept.
  The fold over members has one row that stands for them all, and `ALLSELECTED` looked further out for its own (`goes_back`, `preview_eval_batch_fold.rs`); such a fold goes the general way.
- **Two stored questions** of `tests/judged` failed on the joined tree: `DATEADD` over a month of several years is an error since the answers of Desktop of 2026-12-28; they expect it.
- **Tests.** `a_blank_kept_by_a_filter_is_no_row_without_a_match`; `a_member_whose_rows_hold_only_a_blank_has_a_distinct_count`; `questions_of_reports_are_answered_as_other_engines_do`: 159 questions with the answers of the two other engines (`crates/engine/tests/judged/`), asked of the plan and of the engine as it is.
- **Found, and corrected the same day** by [G998](history/gaps-done.md#g998-a-short-list-of-a-file-read-cold-reads-a-column-whole-with-the-plan-by-blocks-2026-12-28-closed-2026-12-28): a list of twenty rows of a file opened cold, ordered by `[bytes]`, read the column `id` whole with the plan.
- **Seen, left as it is.** `1 / Sales[Weight]` of a weight of 0 is infinity or minus infinity by the zero, 0 or -0, that a column met first, in a row the reader may not see (one question of the 3,600 compared with the twin, by both ways). So is a text that differs by case alone. Neither tells a value.
- **Tests (2026-12-28, `claude/judge-roles`).** `a_blank_member_under_a_role_is_what_the_role_leaves_whoever_asked_before`, `allselected_goes_back_to_the_iterator_it_is_in`.
- **Judged by a twin since 2026-12-29** ([G1080](history/gaps-done.md#g1080-every-way-a-reader-is-told-something-judged-with-a-twin-2026-12-29-closed-2027-01-01)), which says that nothing hidden is told, not that a figure is right: DirectQuery, object-level security, `CUSTOMDATA()`, records and exports under a role, security both ways through two tables, several roles where a dimension that facts hide both ways has a blank member,
  `ALLSELECTED` in a table given to `ADDCOLUMNS` or `TOPN`.
- **Left.** That test. The figures of that list are still not compared with another engine's; nor are days one by one that do not follow each other. M (estimated).
- **Priority.** P2: a judge to run before each release that changes the engine.

### G1042. What only Power BI Desktop, a workspace or a real source can say outside measures (2026-12-28)

- **What.** Questions of exports, custom visuals and folded keys that neither the public pages nor a stored verdict settles. Followed elsewhere: a limited relationship (G548), an organization chart of 30,000 people (G534), a feed that redirects (G461), underlying rows equal in every column (G53).
- **Why it matters.** A join that loses rows, or an export that Desktop writes otherwise.
- **Left.**
  - **SQL Server**: a text key under `Turkish_BIN2` that holds `i` and `I`, joined by a folded query and by a DirectQuery relationship; the same rows imported say which is right. In a container, by `testsupport/folding.rs`.
  - **Desktop, exports**: a column of times with `23:59:59.500`, and a measure that gives the text `2024-02-29` in one row and a date in another, to CSV and XLSX. Ours keeps the fraction (2027-01-01) and writes the text as it is (2026-12-31).
  - **Desktop, a custom visual** (BIcraft Sankey) over two columns that spell a value `Nord` and `NORD`: the texts it gets, and whether both have one selection identity. Ours: one node, and a click selects the rows of both.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1042-what-only-power-bi-desktop-a-workspace-or-a-real-source-can-say-outside-measures-2026-12-28).

### G1038. A second reading of the plan by blocks: what it found and what is left (2026-12-28)

- **What.** The plan by blocks ([G868](history/gaps-done.md#g868-a-general-way-of-evaluating-by-blocks-2026-12-26-closed-2027-01-01)) answers alone in 0.16.0. Its 46 files that are no tests, and what they call in `bicraft-scan`, were read for the question each shortcut answers wrong or never; some 90,000 questions were asked of what the
  reading suspected, beside the engine as it is and the general evaluator, with the tests' thresholds and with those that ship. The random comparisons had found none of what follows.
- **Corrected (branch `claude/review-016-engine`)**, each with its question in `crates/engine/src/preview_eval_batch_review_tests.rs` unless said:
  - `ROW` made in each row of another table lost whose row it is once filtered, paired or searched: `GENERATE(T, FILTER(ROW("a", T[k]), [a] > 2))` gave the row of another `k`.
  - A filter whose value names the filter's own column inside an iterator (`CALCULATE([N], T[q] = MAXX(FILTER(ALL(D[k]), D[k] = T[q]), D[k]))`) took the column of the row around, or was an error without one.
  - `DISTINCT(SELECTCOLUMNS(T, "g", RELATED(D[g]), …))` as the members of a sum took the filter of a row further out for theirs.
  - `RAND` and `RANDBETWEEN` in the rows of a large table were drawn once for all of them.
  - `FIRSTNONBLANK` and `LASTNONBLANK` of a table that has a value several times gave several rows.
  - One cell's spelling of a text (`yes`, `YES`) was given to the others; a list of texts and numbers (`IN {"a", 1}`) was an error; `IN` did not find a whole number past 2^53 among decimal ones where `=` did.
  - Whole numbers added by a group of several cells, each short of 2^53, lost their last unit past it.
  - 63 texts or more changed or joined one in another (`SUBSTITUTE` for each character, an SVG written in pieces) were refused.
  - `TOPN(…, 0.0)` sorted upwards; `GROUPBY` without a column over no row gave no row.
  - **Members new in each period over 5,800 to 65,536 days** (`EXCEPT` of each day's members and those before) went past every limit, then for minutes and 10 GB of memory; the thresholds of the tests hid it.
  - **In the engine users have too**: a grouping by four to eight columns of many values of which one to three rows are left was an internal error (`crates/scan/src/combined.rs`, `groups_tests.rs`); a number compared (`==`) with a text was a blank, not the error, once the column had been searched.
- **Corrected since (branch `claude/limits-that-ship`, 2026-12-29)**: more than 64 calculation groups; the sign of a zero; the two least amounts, and amounts a ten-thousandth apart in every key of `TOPN`; what a question holds between two parts of itself; sorts of rows and `IN` that did not look at the time. How, and what was measured: [G1060](#g1060-the-plan-by-blocks-asked-with-the-sizes-that-ship-2026-12-29).
- **Left, not corrected.**
  - `AVERAGEX(CURRENTGROUP(), [v])` in a `GROUPBY`, `[v]` a column of a `SELECTCOLUMNS` that is an `IF` between a whole number (`SEARCH`) and an amount: the plan gives an amount (15.9201), the evaluator a decimal number (15.920136…). By the rule of `IF` ([the types](formats/dax-functions.md#an-iterator-over-amounts-and-whole-numbers)) the plan should be right. Found on 2026-12-29: `BICRAFT_FUZZ_SEED=2868632601 BICRAFT_FUZZ_CASES=150`, test `a_plan_answers_as_the_general_evaluator`. S.
  - Corrected on 2026-12-31 (branch `claude/dax-answers-left`): `GENERATESERIES` of an amount or a date gave a column of another type, and a third of its sum had other decimals. The column has the type of the values (`series_type`, test `a_series_has_the_type_of_its_values`).
- **Answered by Power BI Desktop 2.161.851.0 on 2026-12-29**:
  - `CONCATENATEX(…, TRUE())` is ascending (123), as ours, and **`FALSE()` descending (321), ours 123**. **`TOPN(1, …, TRUE())` gives the least value (1), ours the greatest (3)**; `FALSE()` gives 3 in both. So a call is read as an order, as the word is.
  - `DATEDIFF(BLANK(), "x", DAY)` is an error (the text is not a date), as here; with a date on the other side, a blank, as ours. `GENERATESERIES(TRUE(), 3)` is refused, "numeric or date/time"; ours 1, 2, 3. Of amounts and of dates: the values are as ours.
  - `TOTALYTD` and `TOTALQTD` in the rows of an iterator are the running totals (922 and 223), as `CALCULATE` with `DATESYTD`: the plan is right, and the engine as shipped gives them. The evaluators, which gave the month's value, were corrected on 2026-12-28 (`to-date-ranked` of `tests/documented/questions.json`).
- **Followed since** (2026-12-29, branch `claude/the-rest-as-desktop`), by the plan and both evaluators: a call of `TRUE` or `FALSE` after a key is its order, in `TOPN`, `CONCATENATEX`, `ORDERBY` and the functions of their kind (`descends` in `preview_eval.rs`); `GENERATESERIES` of `TRUE` is refused; `DATEDIFF` of a blank and a text is an error in the evaluators too. The questions are `rest` in `tests/documented/desktop.json`, seen failing.
- **Thresholds a test could not lower** are asked on both sides, by name or by a run at night ([G1060](#g1060-the-plan-by-blocks-asked-with-the-sizes-that-ship-2026-12-29)).
- **Not tried.** Calendars of the model, DirectQuery, a memory cap beside each fault, Windows, macOS, the browser, Power BI Desktop.
- **Priority.** P2: what is left is rare, or the same in the engine as it is.

### G1030. What the docs say of the program, read against it: what is left (2026-12-28)

- **What.** The browser app replaces the hand-written page `crates/view/src/page.html`, which is no longer completed nor translated and says that it goes in 0.17.0. What G34, G315 and G552 asked of it is closed.
- **Why it matters.** Two pages drawn by two programs are to be kept alike by tests until then.
- **Left.**
  - Remove `page.html`, `crates/engine/src/view_drawings.rs` where nothing else uses it, `--ui html` of `bicraft-cli view` and `serve` (with a message that names the app), the tests that compare the page with the renderer, and section "The older HTML page" of `docs/dev/interface.md`.
  - Keep what other parts use: the format strings' corpus (`format_strings_are_written_as_the_renderer_does`), the pictures of reports sent by mail or foretold on a phone.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1030-what-the-docs-say-of-the-program-read-against-it-what-is-left-2026-12-28).

### G1053. Roles and rows without a match: the questions for Desktop (2026-12-28)

- **What.** Over two relationships that apply security both ways, one after the other, the far table keeps no blank member in BIcraft where the facts kept have no match in the table between; the facts stay in the totals. Read, not seen in Desktop. The other questions of roles were answered on 2026-12-29 and are as ours.
- **Why it matters.** What a role shows. Ours hides, so nothing is told that should not be.
- **Left**, on `crates/engine/tests/documented/linked.bim` (`bicraft-cli convert`): `Sales[Product]` to `Product[Id]` and `Product[Family]` to `Family[Id]` filtering both ways, "Apply security filter in both directions" on for the two, a role `Sales[Status] = "Lost"` whose one sale (100) has a product that `Product` does not hold.
  As that role: `EVALUATE VALUES(Family[Name])` and `EVALUATE ROW("v", SUM(Sales[Qty]))`. Ours: no family, and 100. The other readings: a blank family beside the 100, or no 100.
- **Where.** `crates/engine/src/preview_eval_rls.rs`; the answers go to `tests/documented/desktop.json`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28).

### G1064. The publication of 0.16.0 rehearsed on Linux: what is left (2026-12-29)

- **What.** The tree as it would be exported, its scans, the archives of Linux made as `release.yml` makes them, and what the README and the [notes](releases/0.16.0.md) promise tried with these programs. On `lead-merge-1225c` at d92b9ada, branch `claude/release-rehearsal`. Nothing was published.
- **Corrected.**
  - The two programs are built one after the other ([releasing.md](dev/releasing.md#memory-of-a-release-build)): at the same time they were killed for memory on a machine of 16 GB.
  - Two files of timings named `1`, at the root and in `crates/engine`, left by test runs with `BICRAFT_TIMINGS=1` (the variable takes the name of a file).
  - Seven links to a folder that the public tree does not have; eleven closed gaps and two lines of open ones written twice by merges. `cargo xtask plan-check` reports such links, and an entry twice in `gaps-done.md`.
  - The notes, the changelog and FEATURES gave BIcraft's visuals 120 x 80 pixels, which is the room of the drawing alone ([G1065](history/gaps-done.md#g1065-five-of-bicrafts-visuals-are-empty-without-a-word-under-their-smallest-size-2026-12-29-closed-2026-12-29)). ROADMAP counted 368 commands: 380.
- **Seen right.** The checks of the archive and of the AppImage, in a window too; twenty-odd corrected answers, refusals and settings of the notes, asked one by one; 97 examples of the docs run, 2,712 mentions checked; the pictures of the README, of the seventeen visuals and of the 28 pages of templates, the same to the pixel; 191 addresses of Microsoft Learn; the bill of materials, where every component has a licence. No dependency was added since 0.15.2.
- **Sizes.** The archive of Linux is 122.4 MB, the AppImage 125.2, `bicraft` 136.8 and `bicraft-cli` 121.5 (0.15.2 is being built the same way to be compared).
- **Left.**
  - Built here with glibc 2.39: the archive for users is the one of Ubuntu 22.04. Windows and its portable archive, macOS, the installed menu entry in a real session. S.
  - A program holds the paths of the crates' sources on the machine that built it, the user's folder among them: what is published is to come from `release.yml`, not from a person's computer. `--remap-path-prefix` of rustc would take them out (not tried). S.
  - The browser app is 7.55 MB in gzip for a budget of 8.
  - Done since: the figures of the notes; `BICRAFT_BATCH` is gone ([G1010](history/gaps-done.md#g1010-the-old-evaluator-leaves-the-product-2026-12-28-closed-2026-12-31)).
  - Addresses outside Microsoft Learn were not followed: the network of the session refuses them. The entry of three days in the progress log is written twice (2026-11-05), older than this version.
- **Priority.** P2.

### G1062. What `ALLSELECTED()` goes back to when it is another calculation item (2026-12-29)

- **What.** `ALLSELECTED` goes back to what Power BI Desktop 2.161.851.0 does, by [one rule](formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29). Three forms were not asked of it; none is known to be wrong.
- **Why it matters.** A share or a rank of a group inside nested iterators or two calculation groups.
- **Left**, on `share.bim` of `crates/engine/tests/documented` (`bicraft-cli convert share.bim share.pbix --format pbix`):
  - Iterators one in another: ours takes the rows of each in the place of its row (`preview_eval_batch_back.rs`). By `Town[Shop]`: `SUMX(VALUES(Town[Land]), SUMX(VALUES(Cal[Year]), CALCULATE([Total], ALLSELECTED())))`. The other reading: the rows of the innermost alone.
  - A group of items on an axis with an expression for no selection, under an item of another group in a slicer, in a share by `ALLSELECTED()`: refused (`Spent::left_of`, `preview_eval_calc.rs`).
  - An item `RANKX(ALLSELECTED(Town[Land]), SELECTEDMEASURE())` beside a measure that has `ALLSELECTED()`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29).

### G1086. No visual is an empty box without a word: what is left (2026-12-29)

- **What.** A visual that has nothing to draw says why, in BIcraft and in its packages ([render.md](dev/render.md#a-visual-with-nothing-to-draw)). An infinite value is written "Infinity" and drawn to the end of its axis, as Desktop was seen to do for cards, tables and columns on 2026-12-29. The visuals below were not seen.
- **Why it matters.** A division by zero in a pie or a waterfall is left out here; if Desktop draws or refuses it, the two pages tell two stories.
- **Left, for Desktop.**
  - A value that is not a number (blank here); an infinite one in a pie, a donut, a treemap, a funnel, a waterfall, shares of 100 % (left out here) and a line; a category that is infinite (written here, not selected).
  - BIcraft's own packages with 120 x 80 px left for the drawing under Desktop's subtitle, and in high contrast: the words on two lines, the landing page.
- **Where.** `crates/render/src/fmt.rs` (`infinite`), `crates/render/src/nothing.rs`, `crates/engine/src/chart_pack/base.ts`; tests `an_infinite_value_is_written_and_drawn`, `an_infinite_value_is_neither_a_blank_nor_a_zero`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1086-no-visual-is-an-empty-box-without-a-word-what-is-left-2026-12-29).

### G1060. The plan by blocks asked with the sizes that ship (2026-12-29)

- **What.** A table shows `Info[Grade]`, a column of a table without a relationship, and `SUM(Sales[Qty])`, under a visual filter on that sum which no row passes. BIcraft shows no row and, as the total, the quantity of every sale, since no filter on `Info` reaches the sales; imported and over DirectQuery alike. A matrix does the same. By a column of a related table the total is blank.
- **Why it matters.** A total under an empty table would be a wrong figure if Desktop leaves it blank.
- **Left.** Look at it in Power BI Desktop. Our reading is held by `a_total_beside_a_table_tied_to_nothing_is_that_of_every_sale` (`crates/engine/src/preview_eval_dq_apart_tests.rs`), which gives the model. A blank there: the total of a visual without a row is blank, live (`crates/engine/src/preview_dq_having.rs`) and imported.
- **Kept.** `RANK` with two errors at once (a sort that overflows, a `MATCHBY` that does not tell the rows apart) names the second; no page says which.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1060-the-plan-by-blocks-asked-with-the-sizes-that-ship-2026-12-29).

### G1040. The engine on by default, run where no suite had run it: what is left (2026-12-29)

- **What.** The plan by blocks answers everybody since 2026-12-28. Lot `switched-on-checked` ran what the rehearsal had not: one thread and two, small memory caps, the nightly comparisons, the browsers, a reader's gestures ([each run with its counts](history/batch-evaluation.md#on-by-default-what-no-suite-had-run-2026-12-29)).
- **Corrected in the plan** (2026-12-29, branch `claude/switched-on-checked`).
  - A calculated column that counts the rows of its own table (`COUNTROWS(T)`, `CALCULATE(COUNTROWS(T))`, `ISEMPTY(T)`) and comes first among its columns "depends on itself": the file could not be saved. The rows were counted by the first column, whatever it is (`Engine::counted_col`). The nightly chains of conversions show it, seeds 1129 and 2245,
    but the list of nightly runs named the wrong crate and ran none: corrected too. Test: `a_calculated_column_that_counts_its_rows_does_not_depend_on_itself`.
  - NaN was in no list held by a variable or made by a table function (`VAR L = {0, 2} RETURN 0 / 0 IN L`), where it is in one written in place, as `=` finds it equal to every number (what Desktop does is asked in [G942](history/gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31)). Since 2026-12-29 it is in none, as Desktop answered. Test: `nan_is_in_no_list_of_numbers_however_it_is_held`.
  - A table too large said "a join of too many rows": the error has the limit and what makes such tables. Test: `a_table_too_large_says_its_limit_and_what_makes_it`.
- **Corrected in the evaluator**, the reference of the tests: a measure in `TOTALYTD`, `TOTALQTD` or `TOTALMTD` took the row of an iterator again as filters. The plan was right. Test: `a_total_to_date_is_the_calculate_it_stands_for`.
- **Corrected with little memory** (2026-12-29, branch `claude/little-memory-fast`; [the measures](history/beyond-ram.md#gestures-under-a-limit-2026-12-29)).
  - Measures nested by the thousand past 30 s under a budget: two causes. What was held was copied before each expression inside of another (variables, frames), for the square of the depth in time and in memory, under any budget or limit; a moment tells it now. And the stack was asked by 16 MB at a time: refused, each level asked those under it again. It is asked by 8, 4 or 2 MB
    where there is no room for more, and its refusal is final. Tests: `deep_measures_under_a_budget_note_what_is_held_in_proportion`, `deep_measures_take_the_stack_there_is_room_for`.
  - The save that read 16 times the names: it was the opening that follows it. Under a budget the data is opened with the file, and what the first page reads was looked for through the whole model, a measure at a time. Test: `a_pbix_opened_under_a_budget_reads_names_in_proportion_to_the_model`.
  - A reservation that lacked a few bytes let go of every result kept: the largest go now, a quarter at least. Test: `a_small_want_leaves_the_small_results_kept`. What is left: [G1098](history/gaps-done.md#g1098-a-server-with-little-memory-what-is-left-2026-12-29-closed-2027-01-01).
- **Left.**
  - `(a, b) IN` a table where a value is NaN: not looked at in the plan. S.
  - A top N answered by a DirectQuery source keeps one day more, as in [G629](history/gaps-done.md#g629-directquery-against-the-same-rows-imported-two-differences-the-long-comparisons-find-2026-12-24-closed-2027-01-01): `a_fake_source_answers_as_its_rows_imported`, seed 93565062, number 10. The nightly run is red on it.
  - Three nightly tests do not end in their time on 4 cores of a cloud machine: `unseen_answers_match_the_general_evaluator` (seventeen models: 79 min beside other runs), `topn_over_a_grouping_under_small_caps_gives_the_same_rows` (14 min), `undo_gives_back_what_was_there_and_redo_the_changed_one` (over 10). The first two pass without a limit of time. To do: fewer rows, or more time. S.
- **Where.** `crates/engine/src/preview_eval.rs` (`counted_col`, `total_to_date`), `preview_eval_batch_run.rs` (`X::In`), `xtask/src/heavy.rs`.
- **Priority.** P2.

### G1092. Figures nobody computed, drawn where a visual's question fails (2026-12-29)

- **What.** A visual without its data says why, in the window's language ([the cases](dev/render.md#a-visual-without-its-data)); the sentence of a DAX error itself stays in English.
- **Why it matters.** A reader who does not read English sees that something failed, not what.
- **Left.** Say the evaluator's own sentences in the window's seven languages (`crates/ui/src/engine_phrases.rs`, `crates/render/src/without.rs`). G678 has the rest of the engine's messages: one lot for both. M.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1092-figures-nobody-computed-drawn-where-a-visuals-question-fails-2026-12-29).

### G1088. Hostile questions to the plan by blocks: what is left (2026-12-29)

- **What.** Whether anything makes the plan by blocks stop, panic, hang or hold the machine: questions drawn to be hostile, on models as hostile, under limits of memory, on 1 to 8 threads, by several readers at once ([fuzzing.md](history/fuzzing.md#hostile-questions-the-plan-by-blocks), findings F22 to F26; branch `claude/never-stops-016`).
- **Done (2026-12-29).**
  - **The program ended** on a question under a calculation item applied within itself, or over measures that read each other in a ring, with or without a limit of memory: the rows of each level are found from those around by going up the levels, by calls that nothing counted. They are gone up one by one, and the levels let go of where there is room.
  - **A time limit** is looked at while a question is translated: 40 `RANKX` one in another, or 10,000 variables, took 8 to 12 s for a limit of 2 s; now 2.0 to 2.5.
  - **`CONCATENATEX` ordered by values of several types**, blanks among them, had an order that contradicted itself; the values of a cell are now joined in the order of their own type.
  - **A question served in its turn under a memory limit** waits for the memory of the others for a column too, not for its tables alone: it was refused now and then. The test of it had stopped meeting the case, its questions needing so little since other lots.
  - **A query that defines thousands of measures** is checked in seconds: 12,000, each reading the next, in under 3 s where it took 13.5 (test build).
- **Done (2026-12-31, branch `claude/memory-told-and-held`).** The time of a query counts while it is checked, from one expression to the next, and while its answer is written, from one row to the next. The name of each column was compared with all those before it: that is where 30,000 columns took their time. With 200 rows (test build, a busy machine) they take 6 s where they took 10, and stop at 1.6 s for a limit of 1.5 where they were answered after 9; 9,000 measures given 0.2 s stop then, after 4.4 s before.
- **Left.**
  - One operator over tens of millions of values still ends first: [G1011](history/gaps-done.md#g1011-a-time-limit-is-looked-at-between-two-operators-2026-12-28-closed-2026-12-28).
  - Not run: a cargo-fuzz campaign of `dax_answers` (it needs a nightly compiler and over 10 GB for one process), Windows, macOS, and the browser, whose stack has a size of its own (at most 300 levels, `preview_eval_stack.rs`).
- **Priority.** P2: a server's readers can write such questions; nothing known ends the program any more.

### G1036. What takes the plan by blocks the longest, on every question of the bench at once (2026-12-29)

- **What.** Every question of the bench asked on one build with everything joined (3d5bf069d, seed 815662, drawn after it was built; 1 M and 10 M rows, the three real sets, 4 threads and one). The list and its rules are private, in `oracles/open-bench/STAND.md`; what follows is BIcraft's own times, 10 M rows on 4 threads unless said.
- **Done (2026-12-29, branch `claude/where-we-stand`).** `oracles/open-bench/stand.py` runs each part with one command, sorts the lines by what they ask of an engine, and asks again those whose answers differ. No answer of the plan was found wrong: ranks of sums of doubles are those of the exact sums, computed apart; amounts are rounded where DAX rounds them.
- **Left**, each measured; costs are estimated:
  1. **A filter written around the rows**: done but for tests of other kinds, [G1122](history/gaps-done.md#g1122-a-filter-around-the-rows-and-deviations-in-one-pass-what-is-left-2026-12-29-closed-2027-01-01).
  2. **A standard deviation or a variance**: done, but for expressions of rows (same entry).
  3. **Done since** ([G1124](history/gaps-done.md#g1124-a-key-that-the-question-itself-computes-what-is-left-2026-12-29-closed-2027-01-01)). **A key that is a column of the query** (`DEFINE COLUMN`, [G870](#g870-questions-composed-at-random-what-they-showed-of-the-engine-2026-12-26)): `UPPER` of 1 M texts 2,210 ms, 698 when the same key is made by `GROUPBY`: made and hashed text by text on one thread. M.
  4. *(Done for the most part on 2026-12-29, [G1126](#g1126-texts-compared-and-searched-by-their-bytes-2026-12-29).)* **A computed text nearly all different** (`UPPER` of 10 M identifiers, grouped): 1,725 ms, a sort key of the culture made for each. Texts in ASCII and in one case are alike when their bytes are. M.
  5. *(Done on 2026-12-29, [G1126](#g1126-texts-compared-and-searched-by-their-bytes-2026-12-29).)* **A piece looked for in texts with accents** is searched a character at a time: 639 ms for a digit in the names of the members. A digit or a mark has one ASCII form and one full-width: both can be looked for in the bytes of a block. M.
  6. (Done since: an `IF` of an amount and a decimal number.) A product of three amounts by row, 134 ms at 1 M rows. M.
  7. **Pairs told apart by a sort**: a median of members 203 ms, their row numbers 211. M. (Tried again on 2026-12-31: a median of 100,000 members by 36 months, of which no value is sorted now, takes 0.18 s as before. What takes the time was not looked for.) (Done since: the first rows of a grouping by several columns, [G992](history/gaps-done.md#g992-the-first-rows-of-a-large-grouping-with-the-plan-by-blocks-what-is-left-2026-12-28-closed-2027-01-01).)
  8. **A first question makes a whole column ready to read little of it**: done on 2026-12-29 ([G1128](history/gaps-done.md#g1128-the-first-question-of-a-column-does-not-make-all-of-it-ready-what-is-left-2026-12-29-closed-2027-01-01)); the count of blanks waited for the texts of a relationship, not for its column.
  9. *(Followed in [G852](#g852-a-file-opened-cold-what-is-left-2026-12-26); its places are read together since 2026-12-31.)* A list read from a `.pbix` takes 375 ms with the file in memory and 414 without.
- **Not measured.** 100 M rows; the forms added to the bench at 10 M rows on one thread; composed questions past 1 M rows; Windows and macOS.
- **Found on the way**, in the bench: the composer of questions lets through one whose SQL keeps groups with nothing but blanks, which `SUMMARIZECOLUMNS` leaves out (`zones` C16); `numbers_questions.py` still names three columns that the model does not load (G946, 6).
- **Where.** `crates/engine/src/preview_eval_batch_onepass.rs` (1), `preview_eval.rs` (`spread`) (2), `preview_eval_batch_blocks.rs` (4), `preview_eval_textof.rs` (5), `crates/scan/src/combined.rs` (7); `oracles/open-bench/stand.py`.
- **Priority.** P2.

### G1106. The files BIcraft writes, opened by other programs (2026-12-29)

- **What.** Every file BIcraft writes for another program is read back, values compared, by programs that share nothing with it (the maintainers' `oracles/files-others-open`, one command, from a seed). TMDL is read by Microsoft's public library.
- **Why it matters.** A fault the writer and our own reader share, or that only size shows, is seen by nobody else.
- **Left.**
  - **Excel for Windows** (on 2026-12-29, 21 workbooks of 23 opened; only sheets and sizes were looked at): the texts, numbers, dates and number formats in the cells, and the two it refused for a number format with a long text, left out since (`FORMAT_TEXT`, `crates/engine/src/export_data.rs`).
  - **Power BI Desktop**: a `.pbids` and a `.pqt`. (A `.pbix` BIcraft made opened there; the `.pbiviz` are in G80.)
  - **Windows**: the `.vpax` in DAX Studio, the shortcut BIcraft writes.
- **Rule.** The tool is run before a release that changes a writer.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1106-the-files-bicraft-writes-opened-by-other-programs-2026-12-29).

### G1091. The window by gesture: what is left (2026-12-29)

- **What.** The window keeps 60 frames a second on Linux ([figures](history/ui-perf.md)). In the browser, which draws pages on its only thread and here without a graphics card, two gestures do not always.
- **Why it matters.** A reader on a modest computer feels the wheel hesitate over a long table.
- **Left.**
  1. The wheel over a table: one frame in twenty takes 22 ms. Every cell the table holds, up to 1,000 rows, is formatted at each frame, and every visual of the page is drawn again, changed or not (G1361). Format the rows in view (`crates/render/src/tables.rs`), the column widths kept with the data. M.
  2. A zoomed page of the editor is drawn whole, whatever part is in view: 100 to 200 ms when the zoom rests, and 59 MB at 400 %. On a phone only what is in sight is drawn (`phone_tiles.rs`): the same for the editor (`crates/ui/src/pages.rs`). M.
  3. *On real machines*: Windows, macOS, a graphics card (its part of a frame, the texture uploads, the system's events), Firefox, WebKit, a page left open for an hour.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1091-the-window-by-gesture-what-is-left-2026-12-29).

### G1108. The last lots of 0.16.0 read against each other (2026-12-29)

- **What.** The merges of `lead-merge-1225c` that the lot `review-joins-016` (up to bf96528b) had not seen, made again (`git show --remerge-diff`) and read against their two sides, by the lot `review-joins-016-b`: `share-of-total-item` (52099de3), `no-empty-box` (9d6be085), `limits-that-ship` (a3d154d9), `switched-on-checked` (3bd673a9), `faults-left-016` (e91441db), `server-on-plan` (cf59076e), `hidden-means-hidden` (849370ad), `no-made-up-figures` (7d940c48); then those that came meanwhile, `periods-one-scan` (7d783f051), `never-stops-016` (0b38875b8) `review-joins-016` itself (45009ff76), `small-machine-plan` (d4a8948f9), `where-we-stand` (93c86f2de) and `files-others-open` (b473bf7b7). No code of either side was lost in them.
- **The doubts, written down before any was tried, and what became of each.**

  | | Between | Doubt | What became of it |
  |---|---|---|---|
  | 1 | `share-of-total-item`, `limits-that-ship` | `Spent` holds the groups applied in words of 64 and what each applied in a list: `ALLSELECTED` goes through every group, past the 64th too | right, with 66 to 69 groups drawn |
  | 2 | `share-of-total-item`, `faults-left-016` | `ALLSELECTED` beside `ALLCROSSFILTERED` or `LOOKUPVALUE` in one `CALCULATE`: the filters given back are taken away again, or not, by the order of the effects | right: both evaluators take away first and give back last |
  | 3 | `switched-on-checked`, `limits-that-ship` | `IN` with NaN goes by a way of its own; what the other notes of whole numbers past 2^53 is asked over one column only | **wrong, corrected**: `(a, b) IN table` did not find such a number beside decimal ones, where `=` and a single column do |
  | 4 | `hidden-means-hidden`, `switched-on-checked` | the rows of a table are counted by a column that is not calculated, among those a role leaves: none may be left | right |
  | 5 | `hidden-means-hidden`, `faults-left-016` | what `LOOKUPVALUE` and `ALLCROSSFILTERED` take away is told by the columns of a row, and a hidden key is none of them | the figures are right; **an error misled, corrected**: `CROSSFILTER` or `USERELATIONSHIP` over a hidden key said that there is no relationship, and the visual that BIcraft cannot compute it, not that a field is hidden |
  | 6 | `hidden-means-hidden`, `share-of-total-item` | a calculation item that reads a hidden column, or a group that a role hides: what a reader is told | a server names nothing hidden; **View as was wrong, corrected**: it showed the items of a hidden group and applied them |
  | 7 | `faults-left-016`, `hidden-means-hidden` | a calculated column that reads the clock and a hidden one, under a role, on a server and in a fork | right |
  | 8 | `faults-left-016`, `limits-that-ship` | what was computed for another day goes: does the memory reserved for it | right: nothing is left reserved |
  | 9 | `no-made-up-figures`, `share-of-total-item`, `hidden-means-hidden` | the cause of a visual in error is read in the engine's words, which the other lots changed | the causes are right; **a figure was wrong, corrected**: where a calculation item is refused (question 3 of [G1062](#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29), a share and a change from last year chosen together), the visual showed the measure without any item, under a small "filters ignored". That way is gone since: [G1109](history/gaps-done.md#g1109-a-visual-whose-question-is-refused-under-a-filter-shows-the-figures-without-the-filter-2026-12-29-closed-2026-12-29) |
  | 10 | `no-made-up-figures`, `no-empty-box` | a visual without values that is too small says neither | read, not tried: one function holds the room for a word, the words come from one table |
  | 11 | `server-on-plan`, `limits-held` | two functions gave memory back, one is left | read: the one kept has the operator's setting of the other; its test on the process was not run here |
  | 12 | `never-stops-016`, `review-joins-016` | both wait for the memory of the others before a column is read, each its way; the merge kept one | right as read: the one kept stops with the question, with a server's command that wants the session, and at the time limit |
  | 13 | `periods-one-scan`, `share-of-total-item`, `hidden-means-hidden` | one scan for a number and its periods, under a role, an item of a calculation group and conditions on a column that reads the clock | right |
  | 14 | `small-machine-plan`, the base | a table refused for its size: the lot gives up where its first rows have no way of their own, the base lists them; the merge kept the base's | no figure differs: read, its comment corrected; the time and the memory of a refused table on a small computer were not measured again |
  | 15 | `switched-on-checked`, `never-stops-016`; `no-made-up-figures`, the tests of captions | words that one lot changed are asked by the tests of another | **two tests failed on the joined tree, corrected**: `a_question_of_any_depth_or_width_is_answered_or_told_why_not` did not know the new words of a product of tables too large, `the_snapshot_and_render_show_translated_captions` expected no warning on a report without data |
  | 16 | `limits-held`, `hidden-means-hidden` and the roles before it | found by the draws: the rows of a role are read once and kept, their refusal too | **wrong, corrected**: where there was no memory to read them, whoever holds the role was shown nothing until the model or the day changed, the memory back or not, in words that accuse the model. The refusal is not kept, and says that it is the memory, without a size |
  | 17 | all | tests that a merge left asking nothing | none found: see below |

- **Random questions** (`preview_eval_batch_together_tests.rs`): models of 2 or 66 to 69 calculation groups whose items go back to the selection, columns computed in the session that read the clock, roles that hide keys, columns and rows, little memory, NaN and whole numbers past 2^53 in lists, relationships both ways and by another date. A session asked under a role, by View as or as a server's reader, at one day after the other, is told what one just opened says by the general evaluator, without the role where it hides only what is not asked. The numbers of questions drawn were not written down by the lot.
- **Tests that still guard.** 22 changes of the lots up to `no-made-up-figures` were taken out, one at a time, and their tests asked: each is seen by one of them at least, 31 tests in all. `see_records_names_no_hidden_column` passes with its own change alone taken out, since a table is read without its hidden columns: two guards stand there, and it fails without both. Not tried so: the tests of the renderer, of the page and of the server, and those of the engine that ask on both sides of a size or guard an answer that was right (`rows_without_a_match_of_many_kinds_lead_where_they_do`, `tables_read_together_by_a_function_are_each_its_own`, `a_question_past_what_is_translated_says_so`, `a_table_too_large_says_its_limit_and_what_makes_it`, `values_made_by_the_query_are_numbered_with_looks_between`, `near_ids_are_numbered_by_sets_as_the_rows_meet_them`, the two of G959), and those of the lots that came meanwhile.
- **Left.** Doubts 10 and 11 on the screen and on a server's process. The pages of a server under several readers at once were not drawn here: `crates/mcp/tests/http_viewer` and `cargo xtask readers mixed` do it.
- **Priority.** P3 for what is left.

### G1134. A filter that could not be read or applied: what is left (2026-12-29)

- **What.** Every visual, title and text says when a filter could not be read or applied. Two points were not seen in Desktop.
- **Why it matters.** The members of a filtered tree could have other figures than Desktop's.
- **Left.**
  - Page `b5` of the session of 2026-12-29: a tree of `Amount sold` by kind then name, under `Amount sold > 100`. Its root follows Desktop (610, `root_of` in `preview_decomp.rs`); its members keep the condition on their own value. Open the first level: 459, 90 and 151 for the kinds, or the sums of the names that pass.
  - Whether Desktop writes a filter condition that mixes columns and measures: BIcraft writes none, reads one and says that it is not applied. A file with one settles it.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1134-a-filter-that-could-not-be-read-or-applied-what-is-left-2026-12-29).

### G1176. Long tables that 0.16.0 refused and 0.15.2 shows: what is left (2026-12-29)

- **What.** A table visual by columns of many values shows its first rows without making the others, in the order of its columns or from the largest sum, count, average or distinct count ([how](dev/engine.md#the-first-rows-of-many-groups)). Some orders and some values still need every group, and past the 5 million combinations evaluated at once the visual is refused.
- **Why it matters.** A reader clicks a column's header to see the smallest values first, and gets a refusal; told in [limits.md](limits.md).
- **Left.**
  - **From the least value** of a sum, an average or a measure made row by row. The rows of one value of a column bound their groups from above, not from below (`cut_by_value`, `bound_of`, `preview_eval_leading.rs`). A least sum of numbers none negative is bounded by nothing but 0; an average by the least number of its rows. To see it fail: day, customer and product over 10 M sales, sorted from the least `AVERAGE`. M.
  - **From the largest ratio or sum made row by row** (`DIVIDE([a], [b])`, `SUMX(T, T[q] * T[p])`): `parts_by_value` (`preview_eval_batch_leading.rs`) asks for a plain aggregation (`direct_agg`). A sum of products none negative is bounded as a plain sum is; a ratio by its largest numerator over its least denominator. M.
  - **Values of other days** (`preview_eval_first_moved.rs`) where the visual has a condition on a column that the table shows, a calendar that another of its filters reaches, or dates that filter the other tables through the facts: every combination is listed, so refused past the limit. S to M.
- **Kept.** Where a value may be an error in some group, every group is made, so that the error is told.
- **Measured** (10 M sales, 4 cores): a table by day, customer and product opens in 0.26 to 0.5 s where the first rows are found; from the largest average 3.4 s; of the rows themselves from the largest sum some 20 s.
- **Where.** `preview_eval_leading.rs`, `preview_eval_first.rs`, `preview_eval_leading_shown.rs`. Tests: `preview_eval_batch_leading_tests.rs`, `preview_eval_first_tests.rs`.
- **Also left** (G686, G746 is joined to this entry).
  - **A matrix whose levels have filters of their own**, or under `NONVISUAL`: its first rows alone (`preview_eval_batch_leading.rs`, `preview_eval_batch_cells.rs`). M.
  - **A table through a many-to-many relationship**: 59 ms for 18 at 1,000,000 rows (question 15 of `survey`, seed 7740613). M.
  - **First rows with measures of two tables of facts, by long names mostly without a value, and by a dimension larger than its facts**: to be timed again first, their figures are those of the evaluator that left. M.
- **Priority.** P2: a gesture of every day, on tables of millions of rows.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1176-long-tables-that-0160-refused-and-0152-shows-what-is-left-2026-12-29).

### G1180. Drawings that add up rows where Desktop's answer is not known (2026-12-29)

- **What.** Waterfalls, donuts, combos and deep axes follow what Desktop drew on 2026-12-29, for sums and for measures that do not add up. BIcraft's own visuals say when a sum may not be the total ([render.md](dev/render.md)).
- **Why it matters.** Names of five levels joined on one line are cut and hard to read on a bar chart.
- **Left.**
  - A bar chart's axis of five levels, or with "Concatenate labels" off: a column of names for each level at the left, as `crates/render/src/axis_rows.rs` does under columns.
  - In Desktop: a column chart whose axis shows three, then four levels at once: one line (as here) or a row for each.
  - Over a continuous axis whose points are reduced, a window read past the first rows says that its lit part was not read.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1180-drawings-that-add-up-rows-where-desktops-answer-is-not-known-2026-12-29).

### G1181. A filter on a measure and the groups whose value is blank, in a total (2026-12-29)

- **What.** A visual filtered by a measure it does not show keeps the groups Desktop 2.161.851.0 keeps, in rows, totals, titles, See records and exports (`crates/engine/src/preview_untotalled.rs`; figures of Desktop in `crates/engine/tests/report/measure_filter_tests.rs`).
- **Why it matters.** Another rule gives another total, without a word.
- **The rules seen.** A matrix with a field in Columns: its row groups, the filter's measure worked out over the cells that have a value shown. A combo with a legend: each pair of category and legend that a column has a value for. Tables, matrices of rows alone, waterfalls: each row shown.
- **Left, for Desktop**, under `[Lowest Sale] > 5`:
  - the same matrix or combo when the filter's measure **is shown**, beside a value blank in some cells, or is the line's or a tooltip's;
  - a matrix whose values are in rows;
  - a line or area chart with a legend and a second axis; small multiples and a treemap with details.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1181-a-filter-on-a-measure-and-the-groups-whose-value-is-blank-in-a-total-2026-12-29).

### G1183. A click in another visual, under a filter on the first N (2026-12-29)

- **What.** A click that lights up a part of a chart of its N largest leaves the N as they were, as Desktop does (`first_told`, `preview.rs`). Two near cases were not asked.
- **Why it matters.** Other bars than Desktop's after a click.
- **Left**, on the page of the two largest cities (Lyon and Oslo; Bike B sold in Berlin 95, Bern 17, Lyon 10):
  - Edit interactions set to Filter, click Bike B: ours looks for the N among what is chosen, Berlin and Bern; the other reading is Lyon alone, 10.
  - A chart by city filtered by `Amount > 100`, and the same click lighting it up: ours finds the groups under what is lit, so a city that passes on the whole and not in its part has none lit.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1183-a-click-in-another-visual-under-a-filter-on-the-first-n-2026-12-29).

### G1190. A table with a row for every combination: what is left (2026-12-30)

- **What.** A measure that has a value without a row (`AVERAGE(…) + 1`, `COALESCE(…, 0)`, a text, a rank) gives a table a row for every crossing. Past 5 million, a table whose columns of one table come apart in the visual's order (moment, sensor, pressure) is refused, at once, naming the measure and what to write.
- **Why it matters.** The user sees a refusal where the first 1,000 rows could be read.
- **Left.**
  - Show its first rows, as where the columns stand together. `Walk::blocks` (`preview_eval_first.rs`) reads the rows of the table once for each combination of the columns before, though the pressures of a moment are the same for every sensor: one reading could give those of the first moments.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1190-a-table-with-a-row-for-every-combination-what-is-left-2026-12-30).

### G1194. Questions that could end the program by their stack (2026-12-30)

- **What.** A question nested very deep must be refused in words, never end the program. The plan looks at what is left of the stack (`LOW`, 1 MiB, in `crates/engine/src/preview_eval_stack.rs`), and what runs between two looks was measured on Linux. G1136 is joined to this entry.
- **Why it matters.** A stack that overflows ends the program with the edits not saved.
- **Left, on Windows and on a Mac.** `cargo test -p bicraft-engine --lib stack`, in a test build and with `--release`; the logs of GitHub's machines are enough. A failure asks for a larger `LOW` on that system. On Linux every form that nests is bounded, and tried on a stack of 512 KB.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1194-questions-that-could-end-the-program-by-their-stack-2026-12-30).

### G1162. The full tests in parts, and in half the time (2026-12-29)

- **What.** The full tests are shared in five parts for each system ([ci.md](history/ci.md#the-tests-in-parts)); the longest takes 13 minutes on a cloud machine. The aim is some 35 minutes on GitHub's, where the whole took 41 on Linux, 75 to 89 on Windows and 142 on macOS (2026-12-29).
- **Why it matters.** A change waits for its slowest machine. The 25 to 35 minutes said for Windows are an estimate; macOS has none.
- **Left.** Push, and read the run of `ci.yml`, which calls `tests.yml`, step by step as [ci.md](history/ci.md#half-the-time-2026-12-29) says: a part too long is cut again; caches over 10 GB push one another out.
- **Where.** `.github/workflows/tests.yml`, `ci.yml`, `xtask/src/parts.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1162-the-full-tests-in-parts-and-in-half-the-time-2026-12-29).

### G1126. Texts compared and searched by their bytes (2026-12-29)

- **What.** In a model in Polish, `ń` and `ŋ` are one letter for BIcraft's collation; in Czech and Slovak `ë` and `ė`, `ï` and `ı`; in Czech `ä` and `ȧ`. Two words that differ only by them are one value of a column: one row in a visual, one in a distinct count.
- **Why it matters.** If Power BI tells them apart, such a count is one too low and two names share a row. The letters are rare in these languages.
- **Left.** In Power BI Desktop, a model of culture `pl-PL`, then `cs-CZ` and `sk-SK`, with a column of these letters, one a row, refreshed there: how many rows a table visual of the column has, and what `DISTINCTCOUNT` gives. Two values: change the weights in `crates/collation/src/tailoring.rs` and `linguistic.rs`, and the letters told one in `alike.rs`.
- **Kept.** Searching and grouping texts by their bytes is done ([engine.md](dev/engine.md)). Names mostly with accents put in capitals and grouped take 491 ms for 10 M rows; a column of a file whose blank is not its first value makes its capitals one by one (`Values::as_pool`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1126-texts-compared-and-searched-by-their-bytes-2026-12-29).

### G1226. Where a table's rows start under the Sort and Filter buttons, with its own font sizes and spacing (2026-12-30)

- **What.** Under the Fluent 2 base theme a table starts below a 40 px band that holds Sort and Filter, then 16 px ([render.md](history/render.md)). That was read in Power BI Desktop 2.161.732.0, in editing view, with the theme's own sizes.
- **Why it matters.** A report can lay a picture with holes over its table: with 8 pt headers, 12 pt values, a row padding of 6 and no totals, such a picture puts the first row about 26 px above ours and the rows 33 px apart where ours are 35. It is not known which release the picture was made for, so nothing was changed.
- **Left, for Desktop**, on a synthetic report: the top of the header, the first row and the distance between rows, with and without a title, at 8/12 pt and 10.5 pt, in Segoe UI and Arial, row padding 6, horizontal grid on and off, a custom theme with its own `spacing`;
  whether the band is there when the visual header is off, and when the report is read and not edited.
- **Where.** `crates/render/src/tables.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1226-where-a-tables-rows-start-under-the-sort-and-filter-buttons-with-its-own-font-sizes-and-spacing-2026-12-30).

### G1212. BIcraft's visuals: a plain look, a Bold for a presentation, legends anywhere (2026-12-30)

- **What.** The visuals of BIcraft were drawn anew on 2026-12-30 (version 2, [visual-look.md](formats/visual-look.md)): plain by default, Bold for a presentation, legends on any side; the matrix has bars and a line for each row ([table-pack.md](formats/table-pack.md#matrix)), the waterfall an income statement, the gauge its usual range ([waterfall-gauge.md](formats/waterfall-gauge.md)). Their packages run under Node in the tests; Power BI Desktop opened the version before only.
- **Why it matters.** They are made to be read in Power BI. A package refused there, or a date given as a text, would show an empty visual.
- **Left** (one sitting in Desktop).
  - A report that holds them all: each draws; the format pane has its cards; the text of the series in colour and the alignment of the legend answer.
  - The matrix: widths and expanding with a line for each row; what a member of Columns is there, a `Date` being expected (`crates/engine/src/table_pack/matrix_visual.ts`).
  - The income statement and the gauge over its usual range, with their tooltips.
  - A report of 0.16.0 whose package is replaced by this one (`report.update_visuals`): the old visuals keep working.
- **High contrast** of all of them is asked in G105, small places in G1016.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1212-bicrafts-visuals-a-plain-look-a-bold-for-a-presentation-legends-anywhere-2026-12-30).

### G1227. A served report in its reader's language (2026-12-30)

- **What.** One rule gives the language of each reader ([server-mode.md](dev/server-mode.md#the-readers-language)); the window on a server asks in its own since 2026-12-31.
- **Why it matters.** A French reader meets one English sentence in a visual that could not be computed.
- **Left.**
  - `crates/engine/src/preview_key_influencers.rs` gives reasons in English ("this kind of target field is not estimated", "the estimate did not finish within the time budget"…): a dozen phrases to be put in the visuals' nine languages where the reader sees them.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1227-a-served-report-in-its-readers-language-2026-12-30).

### G1218. Ranges, each value, and the year as stripes (2026-12-30)

- **What.** New shapes of BIcraft's own visuals, checked in BIcraft's two drawers and in Chromium, never in Power BI Desktop: the box plot's ranges and single values ([bicraft-visuals.md](formats/bicraft-visuals.md#ranges-and-each-value)),
  the calendar's year as stripes ([chart-pack.md](formats/chart-pack.md#calendar-heatmap)), the Card as a ranking ([table-pack.md](formats/table-pack.md#ranking)).
- **Why it matters.** The visuals are made to be used there.
- **Left.**
  - In Desktop: that each draws, its new lists in the format pane, a click, the keyboard over 365 stripes, and Windows' contrast theme (asked for all of BIcraft's visuals in G105).
  - With a screen reader: that a ranking row, a box and a stripe each say their name and value once.
- **How.** `bicraft-cli run --file examples/visuals-shapes.json` and `examples/visuals-stories.json`; open the projects they save.
- **Kept.** The histogram has no point for each value: its rows are values with a count, and one point would show forty as one. A stripe of a year in a visual under some 420 px is less than a pixel wide.
- **Where.** `crates/engine/src/bvis/box_plot_visual.ts`, `crates/engine/src/chart_pack/calendar_visual.ts`, `crates/engine/src/table_pack/ranking.ts`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1218-ranges-each-value-and-the-year-as-stripes-2026-12-30).

### G1120. The limit that follows the machine on a real Windows and a real Mac (2026-12-29)

- **What.** On the three systems BIcraft takes three quarters of what the other programs leave, never under 384 MB. On Windows and macOS the numbers come from `winsafe` and `sysinfo` ([the numbers of each system](history/beyond-ram.md)), and no real machine of these was looked at.
- **Why it matters.** Too high a limit makes the computer swap until nothing answers; too low a one refuses what would fit.
- **Left.**
  - `cargo test -p bicraft-mem`, then `cargo run -p bicraft-mem --example memory_seen -- 1G` beside the Task Manager or the Activity Monitor: physical and available (Windows) or used (macOS) about the same; *held by the process* up by 1 GB, *may hold now* about as it was.
  - The same while another program holds most of the memory: *BIcraft's limit* falls.
  - Windows, in a job that limits each process to 2 GB: *the process may use* is 2 GB.
  - A report of 10 million rows on a computer of 8 GB with 5 taken. A page file that Windows enlarges by itself counts for its size of now: a question may be refused that would have made it grow.
- **Where.** `crates/mem/src/machine.rs`, `crates/mem/examples/memory_seen.rs`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1120-the-limit-that-follows-the-machine-on-a-real-windows-and-a-real-mac-2026-12-29).

### G1096. What a visual over DirectQuery still reads many rows for (2026-12-29)

- **What.** Visuals over DirectQuery ask the source for groups, not rows ([what sixty-seven visuals ask](dev/directquery-visuals.md), [how](formats/model-objects.md#rows-with-their-number-g1096-2026-12-29)), under roles too ([how](formats/model-objects.md#groups-under-a-role-2026-12-29)). Some shapes still read the rows, and are refused past `max_rows` (one million by default).
- **Why it matters.** A refused visual is an empty one; a row read costs the network.
- **Left.**
  - **A row that may be missing** (not run again since): a matrix without a value, expanded, by an imported calendar and a live table that no sale reaches, had one row imported and none live. To see it: `visuals_of_a_source_answer_as_over_its_rows_imported` with `BICRAFT_FUZZ_SEED=72002 BICRAFT_FUZZ_CASES=12` on PostgreSQL. `listed_table` in `crates/engine/src/preview.rs`, corrected since for a near case, is the place to look. S.
  - **No answer at the default limit**: the pairs of a client and a day. M.
  - **Composite measures the groups do not hold** are computed cell by cell from them, and refused past the number of cells (`preview_dq_composite.rs`). M.
  - **MariaDB and MySQL** group by a joined table's columns slowly: past a million combinations the rows are asked for. M.
  - **Calculation groups** in a model read the rows (`every column`). M.
  - **Under a role**: a filter that compares two columns of the facts or reads a measure, one-to-one relationships, roles that hide objects, See records (`preview_eval_rls_exact.rs`, `preview_rls_groups.rs`; View as says which). M.
  - **A median** where grouping costs more than sending the rows: by year, 3.1 to 5.8 s on PostgreSQL over ten million sales on one machine. M.
- **Ruled out.** `GROUPING SETS` for the levels of a visual: 5.7 s against 2.3 for the statements sent together on PostgreSQL 16, and MariaDB has none.
- **Elsewhere.** Long tables: G1176.
- **Also left** (G1005, G1116 is joined to this entry).
  - **A query no visual could ask** (`SUMMARIZE`, `ADDCOLUMNS`, several `EVALUATE`) reads each live table whole, and is refused past `max_rows`: read the columns it names, or ask for groups (`preview_dq_query.rs`, `dax_query.rs`). L.
  - **A total refused under two roles** over Dual tables, when one of the roles keeps no row (MySQL, MariaDB, SQL Server): "the rows of a secured table changed under it", where the import gives blanks (`keep_rows`, `crates/engine/src/preview_rls.rs`). `BICRAFT_FUZZ_SEED=286695437 BICRAFT_FUZZ_CASES=12`. M.
  - **A role's condition that compares two columns of one table** is not sent: the table is read and filtered here (`preview_eval_rls_source.rs`). M.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1096-what-a-visual-over-directquery-still-reads-many-rows-for-2026-12-29).

### G1074. Queries of large files evaluated a piece at a time: what is left (2026-12-29)

- **What.** Files, folders and connectors' tables go through the steps in pieces, and sorts, groups, pivots and merges set rows aside on the disk ([data-sources.md](formats/data-sources.md#tables-read-in-pieces)).
- **Why it matters.** A folder of large files is the usual way to hold years of data; what is refused or held whole there ends a refresh.
- **Left.**
  - **A wrong first row**: seed 90050 of `files_read_in_pieces_give_the_evaluators_table` (`crates/data/src/m/tests_columns/pieces.rs`): the preview of a right anti merge whose column of tables a function then turns into an error shows a null where the whole query has the error. Cause not looked for.
  - One file of a folder over `max_bytes` (256 MiB, less under a memory limit) is refused, where the same file alone is read in regions: give `Folder.Files` the readers of `eval/stream.rs`.
  - Files of two drives, or with a privacy level of their own, are evaluated whole when the firewall is on.
  - An error of a query given back to the evaluator does not name the file it comes from.
- **Where.** `crates/data/src/m/eval/pieces.rs`, `eval/pieces/plan.rs`, `eval/stream.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1074-queries-of-large-files-evaluated-a-piece-at-a-time-what-is-left-2026-12-29).

### G1044. Row functions: what is still computed a row at a time (2026-12-28)

- **What.** Row functions, lookups and the steps of the menus run by blocks on every thread ([data-sources.md](formats/data-sources.md#steps-by-blocks)). What does not is right and slower. G248 is joined to this entry.
- **Why it matters.** A custom column written with such a form over millions of rows is waited for.
- **Left.**
  - A table looked up by conditions that are not comparisons joined by `and` (an `or`, a function of a column) goes through the whole column for each row, about 1 µs a row for a table of 200 (`crates/data/src/m/lib/lookup.rs`). Make an `or` of indexed comparisons the union of their rows, first.
  - `Record.TransformFields`, `Record.Field` of a name computed, and a row held inside another function (`List.Accumulate`) are called on the workers, 1 to 10 µs a row (`eval/carried.rs`).
  - An index made for a step table the editor keeps is not counted in the room those tables may take: up to 56 bytes a row of the table looked up (`lookup.rs`, `INDEXED`).
  - A file the evaluator reads itself (under 32 MiB, or a query given back to it) is read with the columns no step reads; an error in one of them must still be told first.
- **Ruled out.** A connector's table looked up in a row function may be asked of the source a row at a time: reading it once would change what is asked; `Table.Buffer` or a merge takes the fast way.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1044-row-functions-what-is-still-computed-a-row-at-a-time-2026-12-28).

### G1241. Events on a curve (2026-12-30)

- **What.** A price rise, a campaign or an outage shown on the line chart, from a table of events (date, title, optional end, kind, detail and link), under the filters of the report and the roles of the model.
- **Done (branch `claude/events-on-curves`).** The Line / Area+ 2.1.0.0, in both drawers: [chart-pack.md](formats/chart-pack.md#line--area) "Events". `visual.set_events` names the table; `visual.add_event` adds a row to an entered table made on
  the first use, in one undo step. Both are in the menu of the visual, the second with the date right-clicked.
- **Why a measure.** A custom visual gets one query, whose fields are joined: dates and titles in wells of their own would multiply the rows of the values, or drop the events of a day without a sale. A text measure is evaluated under the same filters and roles as the values.
- **Checked (2026-12-31, branch `claude/true-figures-visuals`).** The gap said that a filter of the visual by a measure which hides the first date hides every event. It does not: `ALLSELECTED` goes back to the dates that the filter keeps, and the events
  come with the first of them (`a_filter_that_hides_the_first_date_leaves_the_events`). With a legend of another table see [G1328](#g1328-a-group-that-a-measure-filter-leaves-out-comes-back-beside-allselected-2026-12-31).
- **Left.**
  - Not seen in Power BI Desktop: the measure's answer there, the role in its Build pane, `launchUrl`, and the speed of the measure over a large calendar. Not heard with a real screen reader.
  - An axis of a date hierarchy needs `calendar`, and events do not follow the levels a reader drills to.
  - A row is corrected or removed in the table (Edit data), not from its mark. The columns of the table made here are named in English.
- **Priority.** P3.

### G990. Files that say where their blocks are: to be opened in Desktop (2026-12-28)

- **What.** With `BICRAFT_SMALL_BLOCKS=1` a save writes blocks that say their length, and dictionaries in chunks of 256 KiB ([xpress9.md](formats/xpress9.md), §6.1.2). It is off: Desktop opened a trial of such sizes, never a file with the lengths.
- **Why it matters.** The first answers of large files come a seventh sooner. A file Desktop refused would be lost to its user.
- **The file to try.** A model of over 32 MiB with a column of a million different texts. Set the variable, then make the file with `bicraft-cli` in that window: its data must be loaded or refreshed, as what did not change keeps its blocks.
  1. Desktop opens it without a message, with the same values. Add a measure, save, open in both. Refresh, save, open again.
  2. The same with a project's `cache.abf`.
- **If it opens**, `asked` in `crates/pbix/src/cuts.rs` becomes true unless the variable is `0`. Measure first a list of every column of a wide table of ten million rows on one thread: it was 17 % slower once (5,865 → 6,884 ms, 2026-12-30), level on two other files the day after.
- **If it is refused**, one at a time says which: `says_lengths` (`crates/xpress9/src/datamodel.rs`), `ranges` (`cuts.rs`), `fine_cells` (`datamodel.rs`).
- **To know.** Versions up to 0.16.2 read such a file rightly, and its first card more slowly (151 → 965 ms on 1.5 GB).
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g990-files-that-say-where-their-blocks-are-to-be-opened-in-desktop-2026-12-28).

### G1240. Programs of a stopped script that are not found (2026-12-30)

- **What.** A Python or R script that is stopped ends with the programs it started ([scripts.md](formats/scripts.md#running), `crates/scripts/src/process.rs`). Two kinds of program are not found:
  - on Linux and macOS, one that left the script's process group (`setsid`, `subprocess.Popen(…, start_new_session=True)`): a daemon on purpose, most often;
  - on Windows, one whose starter has already ended when the script is stopped: `taskkill /T` goes down from parent to child. A job object holds them all; the safe crates for it are not in the lock file, and `unsafe` is forbidden.
- **Not seen.** Windows and macOS: the tests use a stand-in for Python and run there too, but this work was done on Linux. R was not run (no R).
- **To do.** On Windows, a job object by a safe crate, if one is taken into the tree. S (estimated).
- **Priority.** P3.

### G1231. A heat grid in one step, what is left (2026-12-30)

- **Asked** by users of other tools: days across, hours down, the colour by the value, without building a matrix, then its conditional format, its totals and its widths.
- **Done (2026-12-30, branch `claude/heat-grid-in-one-step`)**: `visual.heat_grid` (`crates/engine/src/heat_grid.rs`) adds a `pivotTable`, or turns a visual of two columns and a value into one. A command of its own and not a preset of `visual.add`: it reads the cells to choose the colours and the sizes, and it can change the model.
  - Colours: `values.backColor` by a gradient over the cells (`dataViewWildcard` 1), never the totals; one direction, or two around 0 when the cells have both signs; other ends on a dark background, by the visual's, the page's or the theme's. One ink reads at 4.5:1 or more on every colour between the ends, so it holds when the data change; ends no ink reads on are refused with figures.
  - Sizes: `columnWidth` for the row labels and the value, `grid.rowPadding` and the fonts, from the visual's size and the number of rows and columns when the command runs. Figures that do not fit are written in the colour of their cell.
  - Order (`crates/engine/src/calendar_order.rs`): a text column whose every value is a day, a month or an hour, in one of the languages of `bicraft_locale`, is sorted by a number column of its table that says the order, else the grid shows a hidden copy of it sorted by a hidden calculated column (a column cannot be sorted by one calculated from it: the circle is refused), and the column itself is left as it was. The answer (`model_changes`) and the status bar say it; one undo takes both back.
  - Window: Heat grid in the Visualizations pane's gallery, Turn into a heat grid in the menu of a visual that has the three fields.
- **Left.**
  - Not opened in Power BI Desktop: the look of the widths and of a row padding in half pixels, and the matrix edited there. The properties are those of Microsoft's report theme schema 2.159 and of matrices already opened there.
  - Sizes do not follow a visual resized later; the command run again on the visual does it.
  - The window has no "Suggest a visual" yet: when one comes, two columns and a value are the heat grid's.
  - A model whose data cannot be read keeps the order of its texts, and the colours take one direction.
- **Where.** The two modules above; `crates/ui/src/heat_grid_ui.rs`; tests in `crates/engine/tests/report/heat_grid_tests.rs`, `calendar_order_tests.rs`, `crates/ui/src/tests/heat_grid_ui_tests.rs`.
- **Priority.** P3.

### G1233. Pages that turn by themselves: what is left (2026-12-30)

- **What.** A report on a wall screen: the report alone, its pages in a loop, with fresh figures (`crates/ui/src/play.rs`; [desktop.md](history/desktop.md#pages-that-turn-by-themselves-2026-12-30), [server-mode.md](dev/server-mode.md#a-report-on-a-wall-screen)).
- **Done (2026-12-30, branch `claude/pages-by-themselves`).** Started from the View tab, the reading view, Ctrl+Shift+F, `?play=`, `bicraft --play`, `bicraft-cli view --play` and `ui.set`; pause, arrows, Escape; the next page drawn ahead; the figures kept while new ones are computed; a lost connection said on the page; the screen kept on; the choice of pages and time kept with the preferences.
- **Measured (Linux, 4 cores, other builds running; ten pages of a card, a chart and a table; a development build, software drawing).**
  - Browser (Chromium without a display, 1280 × 720, its clock moved by the test): 1,000 turns, no page skipped, no request sent; a turn takes 0.19 s at the median and 0.27 s at the 99th percentile, the steps of the test's clock included.
  - Window (under Xvfb, OpenGL in software, 1366 × 860, 5 s a page, in real time): 1,000 turns in 84 minutes, 5.03 s each; the page was the one its turn calls for each of the 168 times it was asked. The process takes 329 MB after 6 minutes, 317 to 335 MB until the end. Run on the build before the last corrections (the pointer left on the page, the browser's words, the greyed buttons).
  - The app's own memory there, over 3,000 more turns by the arrow key: 68 MB of WebAssembly after the first laps, 72 at the end; JavaScript 2.3 MB and the page's elements the same from the 500th turn on.
- **Left.**
  - **Not seen on a real screen**: full screen and the screen kept on were asked of a test's stand-in, and of Chromium without a display. Windows, macOS, a Linux desktop with its screen saver, Safari and Firefox are to be tried by hand: the window goes full screen, comes back at Escape, and the screen stays on past the system's delay. S.
  - **Chromium's own process grows by some 16 KB a turn** (265 MB at 1,000 turns, 297 at 3,000) while the app's memory in it stays: about 70 MB a day at 20 s a page (estimated). As many frames without a turn add nothing after the first 300. Not found: the page's picture handed to the browser, or the words written for screen readers, are what a turn changes. Until then a screen left on for weeks is better reloaded now and then. S.
  - **Filters a passer-by sets stay** once the loop goes on: the report's own state could come back with it. S, the owner's choice.
  - **The sign-in of a served report ends** (a login's or an embed token's life): the screen then says that the access has ended, and somebody has to sign in again. A reader token for screens would be a subject of its own. M.
  - **The HTML page** (`?ui=html`), to be removed, does not turn its pages.
- **Priority.** P3.

### G1220. The Inspiration report: what is left (2026-12-30)

- **What.** The owner asked for a report to take ideas from: every visual in its variants, by the question it answers.
- **Done (2026-12-30, branch `claude/visuals-inspiration`).** The template `inspiration`: a contents page by question and one page for each of 35 visuals, 174 variants, English and French, a phone layout; written from
  [`examples/inspiration.json`](../examples/inspiration.json) by `cargo xtask templates inspiration` ([inspiration.md](inspiration.md)). Every page was looked at in light in both languages and at the width of a phone in French, most in dark in English.
  On the way, the ranking of BIcraft's Card cut the title of its last column in four languages, and the live viewer wrote the figures that a table's data bars replace.
- **Done (2026-12-30, branch `claude/inspiration-beautiful-0162`).** The report was right and dull: up to six equal boxes on the same white page 35 times. Each page is now a composition, one large variant and two to four around it, on a ground of its own; the variants have clearly different characters (`looks` of `examples/inspiration.json`),
  near-duplicates went (174 variants, now 119), and the contents page is a cover. The colours, fonts and sizes are only those the visuals already have. Every page was looked at at full size in English and in French, and at the width of a phone in French.
  On the way, the live viewer (`bicraft-cli view`) wrote the figure of a card at the default size and in the default colour whatever the report said, with its own units, and left out the colours of a KPI: it reads them as the renderer does.
- **Done (2026-12-30, branch `claude/map-everywhere-0162`).** BIcraft Map has its page: 36 visuals, 123 variants. Looked at in English and French, and at its phone places and sizes on a page 324 wide.
- **Done (2026-12-30, branch `claude/identity-finish-016`).** BIcraft Ring has its page: 37 visuals, 126 variants.
- **Done (2026-12-31, branch `claude/inspiration-identities-016`).** The pages are in strong identities: 43 pages, 162 variants. Each page has one look (twenty in all: ground, inks, type, and the identity its BIcraft visuals are drawn in), and a header over the variants or in a column beside them. The six ready identities have a whole page each
  (figure, shares, columns, line, histogram); Columns, Bars, Areas and Pie and donut, whose own visuals cannot be hatched, begin with the same chart by BIcraft. Nothing was removed but the hexagons of BIcraft Map, a globe of flows in their place. The marks of the Plain page are darker than on the board (#868FA0 for #C9CDD6): 3:1 on white.
  On the way, the renderer and the live viewer draw a gauge's fill, the colours of a waterfall's steps and those of a scatter chart's axes; the renderer, the colour of a map's points and of each value of its legend. The Format pane offered them all.
- **Done (2026-12-31, branch `claude/gallery-sells-016`).** The report tells stories: 161 variants, whose title is what the data shows and whose small second line says when to use the visual; six invented worlds (a bike shop, a football league, a concert hall, a hospital,
  an island's power, a city's bicycles) in place of one shop; contents of eight panels, each with a real drawing. 63 titles carry their condition (`so`), held true by a test. No text is under 11 px on a page 1280 wide, by a test too. The pages redone and why are in the [progress log](history/roadmap-log.md).
  [visuals.md](visuals.md) has a cover, and for each visual a large picture and a strip of its other faces, all drawn from this report by `cargo xtask templates visuals`.
  On the way, the renderer draws the size of the labels of line and ribbon charts, of the names and values of a treemap, of a ribbon chart's axis, the units and decimals of a ribbon chart's labels, and the colour given to a treemap's group.
  It is made sooner, by itself in 2.7 s where it took 8.2 (debug build of `bicraft-cli`, 4 cores, best of three), 3.6 with its first page drawn (9.3), 2.9 inside a batch (22.3); in a release build 1.4 s and 1.9 with the first page. What is left of it: about half is the packages of BIcraft's nineteen visuals, which every report that uses them carries (2.6 s one after another in a release build, built side by side
  and once per run of the program); the first page is 0.5 s, the data 0.14 s, the 2,000 commands of the pages the rest. Only the page shown is asked and drawn.
- **Left.**
  - Not opened in Power BI Desktop. Its titles, the buttons of the contents and the variants of its own visuals are the first things to look at there. S.
  - **Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)**; settings of Power BI's visuals that BIcraft's renderer did not draw, met while choosing the variants and left out of them (the report does not use them yet): a KPI's direction, trend and distance to the goal, a map's theme and its names on the points, the gap between the columns of a ribbon chart, a logarithmic X axis of a scatter chart, the values of a matrix on rows. Met since, while giving the pages their colours: the colour of the names on a treemap (white, so light tiles cannot be used), the colour of a KPI's trend without a goal, the size of the figures on a funnel, the font of the axes and figures of a bar or line chart,
    and the colour of a ribbon chart's axis (grey on every ground, so it has only light grounds). A KPI writes its goal at a fixed 11 px and the button slicer its names at 8 pt: their pages are 960 wide instead of 1280, where they read larger.
  - Under a dark theme (Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)): the names of a treemap read on a dark tile as on a light one, and the gridlines are a quiet step from the background where the theme leaves them out. The figures inside stacked bars take the theme's background colour whatever the fill, as Power BI Desktop 2.161.732.0 draws them: they are white where only the visuals, not the theme, are dark.
  - BIcraft Card applies its display units to every figure: in millions, a growth of 13 % is written 0.0M. The report gives the amount a measure in millions instead. What Desktop writes for a percentage under display units is to be looked at first. S.
  - Met in `gallery-sells-016`: BIcraft Spec writes a percentage as 0.99 beside its bars (the report counts seats instead); a title of Power BI's visuals is cut where `titleWrap` would give it two lines; the text and the colours of the button slicer's tiles are fixed; the names of towns under a map are 9 px
    (its page is 960 wide). On a phone, a few names of rings, turned axes and dates are shortened. S each.
  - On a narrow combo chart, the room of the value axis is that of the ticks of an earlier pass: `1.0M €` lost its first letters at 324 px. The variants write thousands. S.
  - The axes of the Scatter+ write a percentage as 0.4, and the bullet chart's figures leave out the currency of the measure. S.
  - At the width of a phone, the Sankey leaves the names of its middle steps out and the Bold look of the dumbbell chart brings its labels close together. S.
  - The visuals that need Power BI's service or an analysis (key influencers, decomposition tree, smart narrative, Azure map) have no page.
  - The pictures of [inspiration.md](inspiration.md) are for the site's page, which is not in this repository.
- **Priority.** P3.

### G1261. A question that describes a table again (2026-12-30)

- **What.** While one question is answered, what a server says of its tables is kept and shared by the sources of that question (`bicraft_data::told`, `Told::of_call`), so each table is described once. PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino, Db2, Informix, SAP HANA, Oracle, Exasol, Spark, Hive, Impala, Snowflake and Databricks do it; five do not.
- **Why it matters.** Each description is a request to a cloud service before the first figure of a visual; over PostgreSQL with a round trip 20 ms longer, sharing them brought a first page from 8.8 to 5.1 s.
- **Left.**
  - `crates/bigquery`, `crates/athena` and `crates/kusto`: no `told` at all. Take it as `crates/clickhouse/src/lib.rs` does, and call `a_question_describes_a_table_once` (`testsupport/told.rs`) on the fake server of each; it fails before the change.
  - The SQL endpoints of Fabric (`crates/sqlserver/src/fabric.rs` has `told: None`) and of Synapse (`synapse.rs`), the same.
- **Not to be done.** Keeping the descriptions from one question to the next: a column whose type another program changed would be summed as the type it had (decided by the maintainers on 2026-12-31).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1261-a-question-that-describes-a-table-again-2026-12-30).

### G1114. Exporting the data behind a visual: what is left (2026-12-29)

- **What.** `visual.export_data` (CSV, XLSX) of the rows behind a visual. It makes the rows it writes and counts the others (`preview_eval_first.rs`, `preview_eval_chosen.rs`), in any order of columns and by one or several values.
- **Why it matters.** An export past a visual's own rows is how people take figures to a workbook; a refusal gives them nothing.
- **Left.**
  - **First rows of a live source.** For an export of 30,000 rows, or See records, the rows are all read: no `ORDER BY` with a limit is sent (`preview_records.rs`, `preview_dq*.rs`). A million sales over PostgreSQL, 2.7 to 3 s; 10,000 records of a million 1.4 s, nearly all of it the reading. Only where the source orders as BIcraft does: numbers and dates first. M.
  - **A sort by a value whose ties follow a column with repeated keys** (a month's name sorted by a number that two names share) is refused past the cap: the walk of the blank groups wants an order without ties (`walk.strict()`). M.
  - **A sort by several values, one of them ascending, over more than 2,000,000 groups** (`MAX_COUNTED`) is refused, and by one value ascending evaluates the groups in order to find the blank ones. S to M.
  - **Under a calculation group, or where the rows filter the calendar both ways**, every cell is looked at (`rows_behind`, `rows_shifted` give nothing). M.
- **Kept.** A measure blank nearly everywhere (last year's value over a first year of data) is evaluated at each combination until 120 s: only evaluating a group tells that it is blank. The file then holds the first rows of the order, and the answer says it stopped.
- **Measured.** 10 M sales, 4 threads: a sum and its month before 1 s, 16 measures 18 s. An XLSX of 150,000 rows with long texts 5.2 s, two thirds of it the measures.
- **Harness.** `crates/engine/examples/export_bench.rs`. Tests: `preview_eval_first_tests.rs`, `rows_sorted_by_several_fields_are_those_of_the_whole`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1114-exporting-the-data-behind-a-visual-what-is-left-2026-12-29).

### G1263. BIcraft Map (2026-12-30)

- **Asked** by the maintainer on 2026-12-30: one map visual of ours with its style as a choice, and no dependency for the map. The native map drawn offline looked dated, and no map was among BIcraft's own visuals.
- **Done (2026-12-30, branch `claude/bicraft-map-016`)**: BIcraft Map, the eighteenth, in both drawers ([chart-pack.md](formats/chart-pack.md#map)). Four styles under one setting; places by name, code or position; a place not found counted and named; zoom and moves by wheel, fingers, keys and buttons, in the app and in the packaged visual; selection, highlights, tooltips, high contrast.
  Its outlines and names are Natural Earth's, already bundled, carried as a text of 1.3 MB; the `.pbiviz` is 796 KB, and asks for no web access.
- **Done (2026-12-30, branch `claude/map-everywhere-0162`)**: its page in the Inspiration report ([inspiration.md](inspiration.md#mapplus)), its picture at the size of the others, the lists and documents that still counted seventeen visuals, and towns for the map on the Desktop session's page of our visuals, where names that are no places drew nothing.
- **Left.**
  - On a dark background of its own under a light theme, the map keeps the inks of a light page: a pale halo around light names (hard to read), and a scale whose greatest values are the darkest. `map.rs` and `map.ts` take both from the theme's surface, not from the visual's background nor from `map.seaColor`. The Inspiration page has light grounds for that reason. S (estimated).
  - Where bubbles are large and close, a name can stand nearer to a neighbour's bubble than to its own (Turin and Lyon at 324 px, bubbles at 130 %): only the points are kept free, not the discs. S (estimated).
  - Not opened in Power BI Desktop: whether its sandbox gives the wheel and two fingers to the visual, whether `type.geography` comes with the data category, and the time of the first drawing there.
  - The packaged visual is some ten times the size of the others. Without the towns' names it would lose 130 KB, without the regions' 190 KB: kept, since the places have to be those of the native map.
  - One field in Location: a hierarchy (country, then town) is not read as the native map reads it; a legend of countries or states does tell namesakes apart.
  - A department by its number alone (`33`) is found when a legend of countries stands beside it, as on the native map; `FR-33` and the names are found always.
  - One's own outlines, communes and postal codes: the drawing takes the outlines it is given (`map.rs` `drawn`, `layoutMap`), and only the bundled ones are given.
  - Washington as a state, Punjab: names that several regions have and nothing settles are said not found, as on the native map; the notice does not say that there are several.
  - A finger moves the map in the app in Reading view and focus mode only, as a drag does.
  - Done since: the land drawn as tiles or dots (the Density style). The tilted map with columns is not made (decided by the maintainers on 2026-12-31): its columns would hide one another.
- **Where.** `crates/render/src/chart_pack/map.rs`, `map_data.rs`; `crates/engine/src/chart_pack/map*`; `crates/ui/src/map_moves.rs`; tests in `crates/engine/tests/report/map_tests.rs`, `crates/ui/src/tests/map_moves_ui_tests.rs`.
- **Priority.** P3.

### G1166. The comparison with other engines, prepared to be published (2026-12-29)

- **What.** How BIcraft compares with other open source engines, on a page of its own, [comparison](comparison/README.md), published with 0.16.1 on 2026-12-31: measured on the code of 0.16.0 by the lot `public-bench`, then on that of 0.16.1 by `public-bench-0161`, which wrote the page anew.
- **Done.** The page; every line measured, and every question with its DAX beside the SQL that counted; one command that builds, draws the data from a seed, downloads the real public sets, asks the engines and writes the tables, run once from an empty folder by the page alone.
- **Done (2026-12-30, branch `claude/public-bench-0161`).** The page leads with what somebody does with a report: three reports of one page and eight visuals over the real sets, opened from the disk, clicked, their data loaded again (`run/scripts/whole_report.py`, in
  the one command). Questions that make their own groups stand apart, told by an example of three rows; none was left out. The losses are listed before the totals. The version before was measured on the same machine, by turns, and what changed is a table (`run/since.py`).
- **Left.** (1) The scripts are shorter copies of the maintainers' own: a change of one is to be made in the other. (2) One thread was measured at 1 M rows for the drawn models, not at 10 M; one seed for each version; one machine, a virtual one; Linux alone.
  (3) Files opened from a real slow disk were not measured: the disk of a cloud machine is a fast one.
  (4) The SQL of *largest rows under a slicer* (`xtask/src/engine_unseen/sql.rs`) leaves out the rows whose value is blank when fewer rows than asked have one, where `TOPN` keeps them (seed 117504 at 1 M rows, `stock` 10: 54 rows for 113). BIcraft is right; the question then counts for nobody. The text should keep the blanks.
  (5) The table of two versions takes `loading_turns.py`, which the public folder does not hold.
  (6) Whether Power BI Desktop rounds each product of a fixed decimal and a decimal number on a half as BIcraft does was not asked (`freight` 28, seed 935102).
- **Priority.** P3 for what is left.

### G1265. One visual identity for all of BIcraft's visuals (2026-12-30)

- **Asked.** General settings, no new visual, strong enough for a house or a magazine with a style of its own, set once for a whole report.
- **Done (2026-12-30, branch `claude/visual-identity-016`; [visual-identity.md](formats/visual-identity.md)).**
  - Sixty-seven settings in eight sections of the Format pane, each set alone or by an identity (fills, outline and shadow, bar ends rounded from 0 to 100 %, title, values, names, ground and lines, what stands out), on the seventeen visuals, each where it has a meaning. One table (`KEYS`, `crates/render/src/identity.rs`) gives the capabilities, the TypeScript's table, both format panes and `identity.list`; the two drawers give the same primitives.
  - `identity.apply`, `save`, `delete`, `import`, `export`, `list`; Design › Visual identity; Press, Poster, Soft, Comic, Night and Plain. Written in the report's theme (`visualStyles`), so a visual added later has it; what the theme and the titles were is kept in an annotation, so Plain gives the report back as it was.
  - Without a setting, nothing changes: the golden cases of before are untouched, and the seventeen packaged visuals drawn in Chromium by the version before and by this one give the same picture, to the byte.
- **Done (2026-12-30, branch `claude/identity-finish-016`)**, five faults seen in the pictures:
  - a slanted end no longer passes its value: its furthest corner is at it. One rule for every visual, no point of a mark past its value, whatever the end and the outline, held by a test in both drawers;
  - a text is measured with the width of its own font (monospaced, black, bold): on the Night board "4,80" and "janv. 2026" are whole. The value under a fall goes to the other side of its bar, or is smaller, when it would touch the name below ("-3" on "Retours");
  - BIcraft Map takes what has a meaning on a map ([visual-identity.md](formats/visual-identity.md#on-a-map)), and its Format pane offers nothing else. Its package said an earlier version, so a map in a report had no identity at all: 2.1.0.0;
  - the ring of the boards is ours ([G1287](#g1287-bicraft-ring-2026-12-30);
  - a flow over the edge of a globe, or of another round plan, stops 1 px inside the outline, which shows whole: it was drawn over the line and looked as if it left the world. The dot of a place at the very edge is whole, half of it outside.
- **Done (2027-01-01, branch `claude/left-on-branches`).** An identity with a ground put on a whole report gives every tile one container (background, outline, corners, shadow), where ours drew a card of their own, inset and with the lower edge of its shadow cut; Power BI's own visuals take the whole list
  of fonts of the names. A visual given an identity of its own keeps its own card, its container set aside until the next identity. Tests: `every_tile_has_the_same_container`, `a_visual_of_its_own_identity_leaves_the_reports_container`.
- **Measured (Linux, 4 cores, Chromium without a display, 460 × 300, 200 redraws of each packaged visual, 8 to 200 marks).**
  - A package is 89 KB instead of 69 on average (60 to 89 KB before, 77 to 109 now).
  - A redraw without an identity takes the same median time as before, to 0.1 ms (0.2 to 3.1 ms by visual); in Press, Poster, Soft and Comic 0.4 to 3.7 ms, the middle visual 0.9 to 1.1 instead of 0.5; in Night, whose bars and
    gridlines are gradients and dots, 0.4 to 6.8. One run each.
- **Left.**
  - **Not seen in Power BI Desktop**: that a theme's `visualStyles` reaches a custom visual's objects, that the report's annotation is kept by a save, that the theme passes Desktop's own check, the fonts it draws, and the format pane's eight cards. S, the owner's Desktop.
  - The colour that stands out follows a measure's rule on five visuals only (bullet, dumbbell, Waterfall+, Marimekko, Scatter+): the others do not receive a colour for each row. M.
  - A file names its fonts and does not carry them (decided by the maintainers on 2026-12-31), for many licences forbid it: a machine without them draws with the next of the list, and BIcraft says which.
  - Colours past the fourth are the theme's own, corrected only when the ground swallows them; an identity could give eight. S.
  - The Sankey, the calendar, the gauge, the card, the slicer and the matrix have no item that stands out. S each.
  - The width of a font is told by its name (monospaced, black, bold, a few round ones): one that is wider and has another name is measured as an ordinary one. S.
  - A hard shadow lies outside its bar, so on the side it falls to it passes the value by its offset (4 px at most in the ready ones): it is no part of the mark. S.
  - Power BI's own visuals have no pattern, outline or shadow on their marks, no bar ends and no item that stands out. Kept so (decided by the maintainers on 2026-12-31): Desktop would not draw them.
  - BIcraft draws the container's shadow (`dropShadow`) of Power BI's own visuals only in a report that has an identity; drawing every report's asks for a look at Desktop first. S.
  - The Data labels card keeps its own font row beside All values, which sets them all: two places for one text, the first wins. S.
  - An identity given to one visual hides its container's title for its own, and Plain given to that visual or to the report does not show it again (`switch_title` in `crates/engine/src/identity.rs` keeps nothing of what was; seen on 2027-01-01). S.
- **Seen on the way, not corrected**: in the Spec visual, a legend with more entries than its row shows its scroll bar over the lower edge of its names. It did before this work.
- **Where.** `crates/render/src/identity.rs`, `crates/engine/src/identity.rs`, `crates/engine/src/visual_runtime/{identity,marks,frame}.ts`, `crates/ui/src/identity_ui.rs`, `crates/visuals/identities/`; tests in `identity_tests.rs` (render, engine), `identity_drawing_tests.rs`, `identity_ui_tests.rs`.
- **Priority.** P3.

### G1072. Questions that need every group by several columns: what is left (2026-12-29)

- **Done** (branch `claude/groups-every-one`, [storage-engine.md](history/storage-engine.md#every-group-in-one-reading-cratesscansrceveryrs-2026-12-29-g1072), [batch-evaluation.md](history/batch-evaluation.md#pages-and-lists)). It is what [G980](history/gaps-done.md) left.
  The groups were listed, the rows numbered by them, then added up by these numbers once for each aggregation. All is read once now, a fold writes no list, and columns of a dimension go the same way. Synthetic sales with three dimensions, seeds drawn after the build, each engine by turns, 4 threads (1 thread),
  medians over the groupings in milliseconds, before → after; first by columns of the facts, then with a dimension's among them:

  | Question | 200,000 rows | 1 M rows | 10 M rows |
  |---|---:|---:|---:|
  | a table of every group, 500 rows shown | 33 → 7 (45 → 13) | 216 → 24 (338 → 66) | 2,609 → 241 (3,714 → 871) |
  | the same with a dimension | 56 → 7 (82 → 14) | 239 → 25 (453 → 70) | 3,155 → 250 (6,250 → 865) |
  | the largest sum | 10 → 3 (20 → 8) | 41 → 12 (119 → 38) | 517 → 112 (1,540 → 436) |
  | a sum of ratios | 21 → 5 (51 → 11) | 89 → 16 (269 → 56) | 973 → 166 (3,029 → 650) |
  | the 100 best among those over a limit | 15 → 4 (28 → 8) | 69 → 15 (160 → 43) | 755 → 126 (1,950 → 474) |
  | the 100 best with a dimension | 22 → 5 (49 → 11) | 99 → 15 (294 → 49) | 1,100 → 136 (3,759 → 532) |
  | how many groups with a dimension | 7 → 2 (11 → 3) | 28 → 4 (62 → 11) | 408 → 50 (1,066 → 177) |
  | a filter that leaves few rows, the largest sum | 2.0 → 1.6 (1.8 → 1.5) | 4.9 → 2.1 (7.0 → 2.4) | 21 → 4 (38 → 9) |

  The most memory held: 3,415 → 1,388 MB at 10 M rows, 465 → 243 at 1 M. No line is slower by 5 %.
- **100 M rows** (six questions, one drawn shape, 4 threads, 16 GB): the largest sum by order and customer 1.9 s (6.2 on one thread), the table of all groups 3.2 (10.6), how many are over a limit 1.2 (3.6), the largest sum by category and customer 1.4. All four were refused before: more than 50 million
  combinations. The hundred best take what they took (2.2 s), a filter that leaves few rows 25 ms instead of 216. At most 9.9 GB held.
- **The order of rows nobody ordered changed** where a grouping has columns of a dimension and so many groups: it is that of the facts' first rows, no longer that of the dimension's. A page whose keys leave ties keeps the former order, so that its pages follow one another.
- **Joined on 0.16.1** (2026-12-30, branch `claude/groups-every-one-016`, on `day-0162` at 3feb2522). Medians over the groupings, a seed drawn after the build (519479), the two builds by turns, 4 threads (1 thread), milliseconds, `day-0162` → now:

  | Question | 200,000 rows | 1 M rows | 10 M rows |
  |---|---:|---:|---:|
  | a table of every group, 500 rows shown | 68 → 11 (91 → 17) | 333 → 34 (637 → 87) | 4,619 → 342 (7,116 → 1,040) |
  | the 100 best by a sum | 31 → 9 (49 → 13) | 151 → 22 (337 → 54) | 1,768 → 176 (4,640 → 569) |
  | the largest sum | 30 → 5 (46 → 9) | 134 → 16 (332 → 45) | 1,381 → 150 (3,932 → 449) |
  | the 100 best among those over a limit | 51 → 7 (74 → 11) | 224 → 21 (446 → 48) | 2,689 → 224 (5,220 → 567) |
  | how many groups | 12 → 3 (20 → 4) | 51 → 8 (124 → 19) | 714 → 56 (1,788 → 189) |
  | a filter that leaves few rows, the 100 best | 4.8 → 2.8 (4.0 → 2.1) | 7.1 → 3.4 (8.0 → 3.3) | 43 → 5 (62 → 8) |

  The most memory held at 10 M rows: 3,347 → 1,417 MB. An average of the sums of the groups of two columns, which `day-0162` made in one reading already, takes the same time.
- **What the join itself made slower, and what was done.** Seen with other questions than those above, each now level or faster than `day-0162`:
  - The first groups by a value were looked for by a bound of each member (0.16.0), which gave up, then by the one reading: the reading comes first (195 → 229 ms at 10 M rows, now 9).
  - Numbers in the order of the first rows made what reads a group after the other in the order of a dimension jump about the memory: a distinct count by category and customer took 74 → 107 ms at 1 M rows. Columns that could make few combinations beside the rows are numbered in the order of their codes again (66).
- **Left.**
  - **A filter that leaves few rows on one thread**: 2.4 ms at 1 M rows. The filter reads its column whole; its table by value and that of the numbers added are made for all their values though a hundred rows are read. S.
  - **A table of ten million groups** spends most on looking up the code of each id for the columns shown, and on the memory of the answer: the codes of the rows not shown could wait. M (estimated).
  - The first groups of a `TOPN` by a least, a greatest or an expression are chosen among all the cells, made in one reading: only sums, counts and averages are cut as they are met. S.
  - Ties told apart by a column of more than 4,096 texts are all kept until the next step. S.
  - Several cells each with its own groups are folded as they are met up to 1,024 cells; past them, and for amounts in expressions, one group at a time or from a list. S to M.
  - Such groups are kept by nobody: a question asked again is computed again, in no more time than from the lists kept before (24 ms instead of 167 for a table of a million rows). M if it is worth it.
- **Not run**: Windows, macOS, Power BI Desktop (no file it reads changes).
- **Effort.** Given at each point (estimated). **Priority.** P3.

### G1279. BIcraft Map: the plan of the world and its centre (2026-12-30)

- **Asked** by the maintainer on 2026-12-30: a map that is not centred on Europe, and a plan that shows surfaces more truly than Mercator's, both the user's choice.
- **Done (2026-12-30, branch `claude/map-projections-016`)**: `map.plan` (Mercator, Equal Earth, Natural Earth, globe) and `map.center` (automatic, on the data, three regions, a longitude, and a latitude for the globe) in both drawers ([chart-pack.md](formats/chart-pack.md#map)). The four styles, zoom, drag, keys,
  hover and selection in each; outlines cut and closed at the new edge; flows over the cut go on from the other side; true areas offered in one click for coloured areas. Without the settings, the drawing is equal to the byte but for the density.
- **Done (2026-12-31, branch `claude/map-density-016`)**: the owner refused the hexagons, which lay over the coasts, and chose three drawings in their place: the world in tiles, dots without contact, a halo cut at the coasts, with the colours of one's choice in all three ([chart-pack.md](formats/chart-pack.md#map)).
- **Left.**
  - Not opened in Power BI Desktop: the switch "Compare areas fairly" is turned into the plan by the visual (`persistProperties`), seen under Node only; whether the pane shows the slices' `description` as a tip there is not known.
  - A globe pulled near its edge turns by what its middle needs, so the place under the pointer is not followed exactly there; the wheel near the edge keeps the middle.
  - On a plan other than Mercator's, the cells of the density are anchored to the middle of the view: dragged sideways, points far from it can change cells.
  - The halo's legend gives the value of a surface as large as a cell, smoothed: the cell under the pointer says its own sum, which can differ.
  - The island groups and overseas lands that Natural Earth counts as countries keep a pale tile each in the oceans, seen whole; no setting leaves them out.
  - On the default map (no plan, no centre), Russia's two outlines meet at the 180th meridian without going over it, so a hairline could show there (not seen in the view looked at); with a plan or a centre set they overlap. Left as it is, since that map stays equal to the byte.
  - No graticule, no other plan (polar, conic for one country).
- **Where.** `crates/render/src/chart_pack/map_plan.rs`, `map.rs` (`turned_of`, `turned_frame`, `land_on`); `crates/engine/src/chart_pack/map_plan.ts`, `map.ts`, `map_moves.ts`, `map_visual.ts`; `crates/ui/src/map_moves.rs`, `pack_cards.rs` (`map_rows`); `map_density.rs`, `map_density.ts`.
- **Priority.** P3.

### G1287. BIcraft Ring (2026-12-30)

- **Asked.** One general visual of ours for shares, ring and pie, so that a report in a visual identity has no visual of Power BI's own among ours.
- **Done (2026-12-30, branch `claude/identity-finish-016`)**: BIcraft Ring, the nineteenth, in both drawers ([chart-pack.md](formats/chart-pack.md#ring)): the hole from none to thin, gaps, round ends, start, order, Other past a number of parts; names and figures
  beside the ring, in the parts or in the legend; a figure in the middle; the identity whole; selection, tooltips, keyboard, highlights, high contrast, right to left, seven languages. Its picture in [visuals.md](visuals.md#bicraft-ring), its page in the Inspiration report ([inspiration.md](inspiration.md#ringplus)), and the boards of the identities use it.
- **Left.**
  - Not opened in Power BI Desktop: its Format pane, its colours by a measure's rule, its drawing at once under a theme's identity. S, the owner's Desktop.
  - One ring: no second field for a ring around the ring, no small multiples. M.
  - Other opens nothing: a click on it could show its categories, or select them all (up to the 1,000 rows a click selects). S.
  - A ring of one part has the line of an outline across it at its start, since the shape is cut there. S.
  - Read from right to left, the labels beside the ring keep the figure nearer to the ring on both sides, and the parts go clockwise, as a clock does; not compared with what Desktop does. S.
  - A figure past 10^21 is written with an exponent by the packaged visual and whole by the renderer, as in every visual of ours: seen here because the total is in the middle. S.
- **Where.** `crates/render/src/chart_pack/ring.rs`; `crates/engine/src/chart_pack/ring*`, `arcs.ts`; tests in `ring_tests.rs` (render, engine).
- **Priority.** P3.

### G1056. The type of `COALESCE`, `DIVIDE` and `LOOKUPVALUE` of two number types (2026-12-28)

- **What.** An expression has [one type](formats/dax-functions.md#one-type-for-an-expression), whichever result it takes. For these questions neither Microsoft's pages nor Desktop's recorded answers say which. BIcraft gives the first answer: each value keeps its own type.
- **Why it matters.** It shows past the fourth decimal, once such a value is divided.
- **Left**, each with `EVALUATE ROW("x", …)`; an amount divided has four decimals.

  | | Question | Ours | The other reading |
  |---|---|---|---|
  | 1 | `COALESCE(2, CURRENCY(3)) / 7` | 0.285714… | 0.2857 |
  | 2 | `COALESCE(IF(1 > 2, 1.5), CURRENCY(3)) / 7` | 0.4286 | 0.428571… |
  | 3 | `COALESCE(CURRENCY(3), 1.5) / 7` | 0.4286 | 0.428571… |
  | 4 | `DIVIDE(1, 0, CURRENCY(3)) / 7` | 0.4286 | 0.428571… |
  | 5 | `DIVIDE(CURRENCY(1), 2, 1.5) / 7` | 0.0714 | 0.071428… |
  | 6 | `LOOKUPVALUE(T[amount], T[key], 99, 2) / 7`, no row having 99 | 0.285714… | 0.2857 |
  | 7 | `(IF(1 > 2, TRUE(), 2) + CURRENCY(1)) / 7` | 0.4286 | the truth and the 2 are one type |
  | 8 | `MAXX({1, 2}, IF([Value] = 1, 4611686018427387905, CURRENCY(3)))` | that number | an error: no amount holds it |
  | 9 | `AVERAGEX(Sales, RELATED(Prod[Price]) + Sales[Qty])`, a Currency price blank on every row, quantities 1, 1, 2 | 1.3333, imported and in DirectQuery | 1.3333333333333333 |
- **Where.** `given_type` (`crates/engine/src/preview_eval_tables.rs`) for 1 to 5, 7 and 8; `looked_up` (`preview_eval_batch_functions.rs`) for 6.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1056-the-type-of-coalesce-divide-and-lookupvalue-of-two-number-types-2026-12-28).

### G1054. Decimal numbers by row take eight bytes where four would do (2026-12-29)

- **What.** A column of doubles with at most 32 rows for each value has its numbers by row from the first question on, in eight bytes (`RealValues::of_rows`). Where they are hundredths, four would hold them, as they do for columns of more rows a value since
  [G1002](history/gaps-done.md#g1002-a-sum-of-decimal-numbers-takes-two-to-three-times-longer-for-each-row-past-32-rows-a-value-2026-12-28-closed-2026-12-29). Sums would read half the memory; the expressions of rows and conditions that read these numbers as they are (`RealValues::by_rows`) would have to read them through `rows_at`.
- **Also.** Numbers that are no decimal ones (a quotient) take eight bytes a row from the fourth question on, 763 MB a column at 100 M rows; what an imported table that no file holds has of them is let go of when room is needed, but not counted with what the session keeps between two questions.
- **Where.** `crates/scan/src/reals.rs`, `Engine::real_values`, `numbers_by_row`. S (estimated). **Priority.** P3: memory, and some speed.

### G1293. The filters of a page under the thumb: what is left (2026-12-31)

- **What.** On a phone a report has one bar, its page laid out for it, pills and sheets for its filters, and a list of the server's reports ([browser.md](browser.md#on-a-phone), [how](dev/interface.md#on-a-phone)). All of it was tried in Chromium with emulated fingers.
- **Why it matters.** Most readers of a shared report open it on their phone first.
- **Left.**
  1. *On real phones*, an iPhone and an Android: the notch, Safari's bar at the foot and its own swipes, the keyboard on screen (Safari does not give its room back to the page), Firefox, the time until the page shows and until it answers.
  2. The sheet of a slicer of several fields gives the values of its first field only, as the slicer does on the page: a level under it is not chosen (`crates/ui/src/phone_choices.rs`, `phone_sheet.rs`). M.
- **Kept.** A KPI whose trend has more than 1,000 steps is not foretold: the button says "See the page". Scroll bars are thinner than a thumb: a finger scrolls the visual itself.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1293-the-filters-of-a-page-under-the-thumb-what-is-left-2026-12-31).

### G1273. The zones of a visual: title, legend, chart and axes placed exactly (2026-12-30)

- **Asked.** The owner, 2026-12-30: settings to lay out precisely the zones of a visual, chart, legend, title and the rest. Until then the drawing shared its room out by itself; a legend had four sides and an alignment, nothing a size.
- **Done (2026-12-30, branch `claude/visual-zones-016`; [visual-zones.md](formats/visual-zones.md)).**
  - Five cards of the Format pane (title, legend, chart, axes, notice) on the eighteen visuals, each where it has a meaning, and a line under the drawing's title. The layouts are not changed: they are run in a box chosen so that their plot falls where it is asked, the same in the two drawers.
  - Lay out by hand: the zones on the page, by the mouse, a finger or the keyboard, one gesture one undo step. `zones.same` and `zones.align`.
  - What could not be kept is said in BIcraft's Format pane. Without a setting nothing changes.
- **Done (2026-12-31, branch `claude/zones-joined-0162`)**: joined to BIcraft Ring and to the dressed map, nineteen visuals, the packages drawn in Chromium. The ring has its title, legend, chart and notice; its legend keeps the figures after the names. The map has its title's zone.
  In a packaged visual the ground of an identity no longer covers a drawing with a zone. In a narrow visual the line under a title gets smaller with it: it stayed at its size, up to twice that of the title. In a zone, a title and its line are measured in their own font, and the texts of an identity are kept in the room the title leaves, not only in the visual.
- **Left.**
  - **Not seen in Power BI Desktop**: the five cards, and the zones carried by a theme's `visualStyles`. S, the owner's Desktop.
  - **Done (2026-12-31, branch `claude/our-visuals-tell`)**: Power BI's own Format pane says it on the zone's card, *Chart zone (not enough room)* (`a_zone_without_room_is_said_on_its_card`, the nineteen).
  - The scale of the Calendar, and that of a Scatter+ as a density, stay with their drawing: no zone of their own. S each.
  - The names of a Line / Area+ stand at its lines' ends by default: it has a legend to place only once that is switched off, or in a narrow visual. So do those of a BIcraft Ring beside it, until its labels go to the legend. S, a word in the pane.
  - The axes' titles have no zone apart from the axes' names. S.
  - The Slope chart, the Venn, the Sankey, the Org Chart, the Gauge, the Card, the List slicer, the Matrix, the Calendar, the Map and the Ring have their whole drawing in the chart's zone, not an axis: `zones.align` lines up their boxes. S for the Slope and the Matrix.
  - **Done (2026-12-31)**: a legend on several rows, or in a column at one side, in a zone or not, scrolls by lines: wheel, thumb and keys, its title in place over a column. The bar lies in the visual's margin, so nothing moves.
    Tests: `a_legend_on_several_lines_scrolls_to_every_entry`, `a_legend_in_a_column_scrolls_down_in_the_packaged_visuals`, `the_typescript_legends_match_the_rust_ones`.
  - During a gesture the outline moves and the drawing follows at its end. S.
  - Letters set closer together (the title of the Poster identity, in pixels) stay so when the title gets smaller: at 12 px its words nearly touch, with a zone and without. S.
- **Where.** `crates/render/src/zones.rs`, `identity.rs` (the settings, the title), `crates/engine/src/visual_runtime/zones.ts`, `crates/engine/src/zones.rs`, `crates/ui/src/zones_ui.rs`; tests in `zones_drawing_tests.rs`, `zones_tests.rs`, `zones_ui_tests.rs`.
- **Priority.** P3.

### G1301. Zones coloured by thresholds in a scatter chart (2026-12-31)

- **Asked** by the owner: "Scatter plot: can one colour zones by thresholds?" Until then the Scatter+ had four named quadrants around one mark on
  each axis, drawn as lines without a fill, and the Line / Area+ shaded what a line has beyond a limit, not a band.
- **Done (2026-12-31, branch `claude/scatter-zones-016`; [chart-pack.md](formats/chart-pack.md#threshold-zones)).**
  - Scatter+ 2.2.0.0: none to four thresholds on X and on Y (a value, the average, the median, a percentile, a measure), up to 25 zones, each with a colour, an opacity and a name, or
    one choice for all (bad to good, pale to strong, one that stands out); names in the zones or in a legend with numbers; share or count; points in the colour of their zone; a click on
    a name selects its points; the tooltip says the zone, of a density cell too.
  - Line / Area+ 2.3.0.0: up to four zones between two values, or two dates or axis values.
  - The same in the two drawers, in the Format pane of both, in the seven languages. Without the setting every golden drawing is equal to the byte.
- **Choices.** A point on a threshold is in the zone to its right, or above. Average, median and percentiles are those of the points drawn. A measure's threshold must be one number for every point: a
  visual gets its measures by item, and adding them up or averaging them would be a made-up total; one that changes is left out and said.
- **Left.**
  1. **Not seen in Power BI Desktop**: the cards, the two wells of thresholds, a selection of many points by a zone's name. S, the owner's Desktop.
  2. The Scatter+ has no logarithmic axis and no reversed one, so the zones were not tried on them; they are placed by the axis's own scale. M for the axes themselves.
  3. The colour of a zone does not follow a measure (fx), nor its name. S.
  4. The zones' legend is over the plot whatever the side of the groups' legend, and does not scroll: past three rows it counts what is left. S.
  5. The edges of a point are kept readable, not a curve of the Line / Area+ under a zone at 50 %, the most it takes. S.
  6. Power BI's own scatter chart keeps its ratio line and shading, as its format has them. No more promised.
- **Where.** `crates/render/src/chart_pack/bands.rs`, `crates/engine/src/chart_pack/bands.ts`, `scatter.rs`, `linearea.rs` and their twins, `crates/ui/src/pack_cards.rs`; tests in `crates/engine/tests/report/scatter_zones_tests.rs`.
- **Priority.** P3.

### G1335. The documentation, read by people: what is left (2026-12-31)

- **What.** The documentation is short, found from indexes, and a check keeps it so (`xtask/src/page_length.rs`).
- **Why it matters.** Two pages for who works on the code are four sittings long; a link from another site to a moved page is dead.
- **Left.**
  - Cut `docs/dev/engine.md` (from text to rows; the column store and its questions; kept results and limits) and `docs/dev/interface.md` (shells; snapshot and viewer server; look). Comments of the code name their sections: `cargo xtask docs` finds them (`xtask/src/comment_links.rs`), then empty `LONG_CODE`.
  - For the owner: a page of one line at the most linked old addresses (`docs/dev/mcp.md`, `docs/dev/server-mode.md`, `docs/dev/kubernetes.md`, `docs/history/webui.md`), since GitHub does not redirect inside a repository.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1335-the-documentation-read-by-people-what-is-left-2026-12-31).

### G1307. The database connectors met by real servers: what is left (2026-12-31)

- **What.** `oracles/real-servers/` starts free servers with TLS and a sign-in, and live tests compare folded queries with the rows imported. Seven faults were corrected.
- **Why it matters.** What a fake server of ours misreads is the connector's own error: only another's server shows it.
- **Left.**
  - **Databricks, wrong figure**: it runs Spark SQL, where `NaN` is over every number, and `crates/databricks/src/sql.rs` writes `x > 5` bare. Do as `ordered`, `operand`, `grouped_as` and `sort_key` of `crates/hive/src/sql.rs` for `DOUBLE` and `FLOAT`, with a test of the SQL written; Databricks' pages say the same of `NaN`.
  - Spark, Hive, Impala: a filter or a group on a text column reads every row, though Spark compares texts by their bytes as M does (Hive and Impala to be looked at).
  - PostgreSQL, SQL Server, Db2, SAP HANA: a list of schemas that is empty says that the column is missing, not that the key matches no row: `Source::fields`, as `crates/mysql/src/lib.rs`, `hive` and `oracle` do.
  - Hive and Impala: a cancel looked at on the server, DirectQuery compared; Impala with a password (LDAP).
  - MariaDB accounts of `ed25519` are refused by the method's name (`crates/mysql/src/conn.rs`).
  - `oracles/real-servers/oracle.sh` and `exasol.sh` are written and wait for somebody who reads and accepts the terms of the images.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1307-the-database-connectors-met-by-real-servers-what-is-left-2026-12-31).

### G1327. A click on a mark of thousands of rows in Power BI: to be seen in Desktop (2026-12-31)

- **What.** A bin of the packaged Histogram, a density cell of the Scatter+ and a place of the Map give the host one selection id for each row they stand for: up to 30,000, 10,000 for the Scatter+. BIcraft filters by all of them; the host's side was not seen.
- **Why it matters.** If Power BI refuses or takes seconds, a click there does nothing, or freezes the page.
- **Left.** In Power BI Desktop, a Histogram of a column of 30,000 different values in 5 bins, beside a card of the count of rows: click a bin. The card gives the count of the bin's tooltip; how long it takes; Ctrl+click on a second bin adds it; the same bin again clears.
  If the host refuses or takes seconds, the packaged visuals need a limit again, with its words in the tooltip.
- **Where.** `crates/engine/src/bvis/host.ts`, `crates/engine/src/chart_pack/scatter.ts`, `map_visual.ts`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1327-a-click-on-a-mark-of-thousands-of-rows-in-power-bi-to-be-seen-in-desktop-2026-12-31).

### G1328. A group that a measure filter leaves out comes back beside `ALLSELECTED` (2026-12-31)

- **What.** A visual grouped by columns of two tables, filtered by a measure, that also shows a measure reading `ALLSELECTED`, has rows that the filter leaves out.
- **Why it matters.** Rows that should not be there, without a word; a running share or a rank over `ALLSELECTED` may be of too many groups.
- **What it was.**
  - Smallest question: a table by `Calendar[Day]` and `Countries[Country]` with `[Total]` and `IF(MIN(Calendar[Day]) = CALCULATE(MIN(Calendar[Day]), ALLSELECTED(Calendar)), 1)`, filter `[Total]` over 19. 18 rows, two of them of the calendar's first day with a blank `[Total]` and the 1; 16 are right, as `dax.evaluate` gives.
    By `Calendar[Day]` alone, or without `ALLSELECTED`, the visual is right.
  - Seen in the programs of 0.16.1 and 0.16.2 alike (2027-01-01), table, matrix and line chart with a legend: 3 countries by 4 days, `[Total]` over 19, four pairs kept. A running total (`FILTER(ALLSELECTED(Calendar), Calendar[Day] <= MAX(Calendar[Day]))`) gives 11 rows, `CALCULATE([Total], ALLSELECTED())` 12; with `ALL`, a constant, or both columns of the facts, 4.
  - `CALCULATE([Total], ALLSELECTED(Calendar))` differs too on a row that is kept: for one country the visual adds up the days kept for it (33), `dax.evaluate` the days kept for any (47). One of the two is wrong: settle which from the recorded verdicts of the engine before correcting.
  - `by_groups` (`crates/engine/src/preview_untotalled.rs`) gives the groups kept as a condition on columns of two tables; what evaluates the visual then holds it neither in the cell nor in `ALLSELECTED`.
- **Mind.** The events of a Line / Area+ with a legend stood on the chart thanks to this fault; they stand on the first day kept now, whose rows are shown.
- **Done (2027-01-01).** A list of values over columns of several tables filters a visual as the same list filters a query (`Engine::listed_filters`), and its groups are those the filters hold together (`combos_shown`). Each visual is compared with its query:
  `every_visual_has_the_rows_and_the_figures_of_its_query` (groups × filters × measures, in a table, a matrix, a line and a column chart), and `a_group_that_a_measure_filter_leaves_out_stays_out_beside_any_measure`.
- **Left.** (a) The comparison for a matrix with columns, cards, clicks between visuals and sources read live. (b) An exclusion of pairs (`Not` of a list) keeps the rows as before; a measure that changes one of its columns was not compared. (c) Beside Desktop: a running total over
  `ALLSELECTED(Calendar)` under a filter on days and countries together adds every country's rows of the days kept, as the rule of `CALCULATE` says; no answer of Desktop is recorded.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1328-a-group-that-a-measure-filter-leaves-out-comes-back-beside-allselected-2026-12-31).

### G1309. A served report opens on a phone: what is left (2026-12-31)

- **What.** On a phone a served report is read about a second after the tap, drawn by the server until the app is there (`crates/view/src/first.rs`; [interface.md](dev/interface.md#the-first-page-on-a-phone)), and a reader goes from one report of a server to another ([server-mode.md](dev/server-mode.md#the-reports-of-a-workspace)). Everything was seen in Chromium with simulated fingers.
- **Why it matters.** A reader judges the whole by the first ten seconds on their phone.
- **Left.**
  - **The first touch.** The app is 5.6 MB compressed, 5.5 s of the 8.0 to 8.4 s before a touch is answered (processor slowed four times, 9 Mb/s; 2.8 to 3.3 s on a second visit). A module for readers alone, without the editors, the formula bar and Power Query, is the next step; `cargo xtask webui` and `apps/bicraft-web`. L.
  - **No picture first** on a phone held on its side, nor for a page that the address names and that is not the one the report opens on (`first_route`, `crates/mcp/src/http/viewer.rs`). S to M.
  - **Waits for a device.** An iPhone (Safari) and an Android phone (Chrome): the first page, the touch given to the app, two fingers, and the way back from one report to another, where Safari's swipe and Chrome's rule on steps without a touch may do otherwise.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1309-a-served-report-opens-on-a-phone-what-is-left-2026-12-31).

### G1361. How fast BIcraft's visuals draw (2026-12-31)

- **What.** Every visual is drawn within [the limits](dev/visuals-speed.md#limits) up to 10,000 rows. But a click, a filter or a setting draws the whole page again, one visual after the other: 90 ms for ten visuals over 1,000 rows, 123 to 166 ms over 10,000 with a Scatter+ among them (Linux, 4 slow cores).
- **Why it matters.** The wait is that of the page, not of the visual that changed; the browser app draws on its only thread.
- **Left.**
  1. Keep each visual's picture while its data, its settings and its size hold, or draw several at once. In the way: the fonts' caches belong to one thread (`FontBook`), and the text of a low-density screen is drawn over what lies under it (`Canvas::layer`), so visuals that overlap depend on one another. M. Aim: a click that changes one visual of ten costs about that visual.
  2. For Desktop: the packages since 2.4.1.0 change their drawing in place and their scripts are made small; none was opened there. Filter, select, resize, undo, and a page with several of them.
- **Kept.** Two drawings are over the aim and within the limit ([figures](dev/visuals-speed.md#the-renderer-2026-12-31)): BIcraft's matrix over 10,000 rows (54 ms for 50) and five lines that cross the whole plot at each of 10,000 points (75 ms).
- **Where.** `crates/render/src/lib.rs`, `crates/ui/src/pages.rs`, `xtask/src/visuals_speed.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1361-how-fast-bicrafts-visuals-draw-2026-12-31).

### G1355. An image of one's own as a fill and as a ground: what is left (2026-12-31)

- **What.** Marks, a visual's ground and a page's background take an image of one's own laid as a mosaic, or a small icon or logo in one ink ([visual-identity.md](formats/visual-identity.md#an-image-of-ones-own)).
- **Why it matters.** The owner asked for both; an author meets the first three points below at the first try.
- **Left, in BIcraft.**
  1. A photo taken with the phone upright can lie on its side: the turn a JPEG notes (EXIF orientation) is not followed. Read it before the image is drawn anew as PNG (`crates/engine/src/patterns.rs`); seen with any JPEG of orientation 6. S.
  2. The page's format dialog has no field for the mosaic nor the motif: they are JSON boxes of the command's form (`background_mosaic`, `background_motif` of `page.format`). A page made larger afterwards stretches its picture; with the settings kept, it could be laid again. S.
  3. An image is brought down to 512 px on its longer side: drawn once over a large ground it is soft. A second, larger weight for grounds. M.
  4. A visual copied in Power BI itself to another report leaves its image behind: its marks are plain and nothing says why. Say it in the visual. S.
  5. A motif for one value alone is chosen by the command; the Format pane gives one to each value by its words, or none. S.
  6. In a minimal calendar over an identity's ground, without a first colour of its own, the empty days are `#EFEFEF` in the renderer and the ground's own shade in the packaged visual (`crates/render/src/chart_pack/calendar.rs`, `own`). S.
- **Left, for Desktop.** That a theme's `*` style reaches a custom visual's `idImages`, that texts of 120,000 characters (images) and 30,000 (motifs) are kept through a save, that a page takes the picture of a mosaic, and the motifs in a PDF it exports.
  Were the `*` style not to reach them, `patterns::put` would write the images under each visual's type.
- **Where.** `crates/render/src/pictures.rs`, `motif.rs`, `crates/engine/src/patterns.rs`, `motifs.rs`, `crates/engine/src/visual_runtime/pictures.ts`, `motifs.ts`, `crates/ui/src/pattern_ui.rs`, `motif_ui.rs`, `rich.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1355-an-image-of-ones-own-as-a-fill-and-as-a-ground-what-is-left-2026-12-31).

### G1356. An image in the plot area of Power BI's own visuals (2026-12-31)

- **What.** The published theme schema gives the plot area of fifteen of Power BI's own visuals an image (`plotArea.image`: name, address, `Normal`, `Fit` or `Fill`). BIcraft keeps it in the file, and neither draws nor writes it.
- **Why it matters.** A chart made in Desktop over a drawing (a map of a shop, a target) shows its points over nothing here, and nothing says so.
- **Left.**
  1. Draw it under the gridlines, in the renderer (`crates/render/src/charts.rs`): the image is a registered resource of the report, as a page's background is. S to M.
  2. Write it: `plotArea.image` in `visual.format` (`crates/engine/src/visual_props.rs`) and the Format pane, with a mosaic laid to the plot's size by `lay_mosaic` (`crates/engine/src/rich.rs`). M.
  3. For Desktop: how each of the three ways scales the image, and to which rectangle (the plot, or the plot with its axes).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1356-an-image-in-the-plot-area-of-power-bis-own-visuals-2026-12-31).

### G1357. An icon that goes with a value (2026-12-31)

- **What.** Seventeen of BIcraft's visuals put an icon beside each value, by name or by a rule on the figure ([visual-identity.md](formats/visual-identity.md#icons)).
- **Why it matters.** What the window cannot do, an author who uses no command does not find.
- **Left, in BIcraft.**
  1. The window *Icons of the values* (`crates/ui/src/value_icons_ui.rs`) offers the Lucide set only; `visual.icons` also takes one of the report's images (`{"image": name}`). S.
  2. The rules by the figure (`under`, `over`, `between`, `under_target`, `over_target`) have no place in that window. S.
  3. `column`, the icon's name read from a column, is read when the command runs: after a refresh that changes it, the icons are the old ones until the command runs again. Keep the column and read it at a refresh, or say it. S.
- **Left, for Desktop.** That it keeps and gives back a text property of 30,000 characters (`idIcons.list`), and the icons of a packaged visual in its pane and in a PDF it exports.
- **Where.** `crates/engine/src/value_icons.rs`, `crates/ui/src/value_icons_ui.rs`, `crates/render/src/value_icons.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1357-an-icon-that-goes-with-a-value-2026-12-31).

### G1369. A question stopped for memory sometimes names another error (2026-12-31)

- **What.** A question stopped for memory can name another cause ("a value of rows it does not come from", "a variable that is not a table"). No figure is given.
- **Why it matters.** The user looks for a fault in the formula when memory is what lacks.
- **Left.**
  - `a_question_stopped_anywhere_says_so_and_leaves_nothing_behind` with `BICRAFT_FUZZ_CASES=3000`: seeds 142147585081 question 6 and 142147585167 question 0. The stop is to be kept as the first cause where an operator turns a missing answer into an error of its own.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1369-a-question-stopped-for-memory-sometimes-names-another-error-2026-12-31).

### G1370. The word under a ring's total is cut while there is room (2026-12-31)

- **What.** The word under a ring's total is cut with an ellipsis where a smaller size would hold: `docs/images/visuals/icons-ring.png`, first ring, reads "Producti…".
- **Why it matters.** It is the one word that says what the large figure is.
- **Left.** In `middle` (`crates/render/src/chart_pack/ring.rs`) the name has the size of the other names and is cut by `room::name` to two thirds of the hole. Try smaller sizes, down to the smallest text BIcraft draws, before it is cut; the same in its twin `crates/engine/src/chart_pack/ring.ts`, then draw the pictures again. Check the gauge and the card for the same.
  A test: a hole where the word holds at a smaller size shows it whole, in both.
- **Priority.** P3. S.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1370-the-word-under-a-rings-total-is-cut-while-there-is-room-2026-12-31).

### G1331. What the choices of 2026-12-31 leave to see (2026-12-31)

- **What.** What the maintainers' choices of 2026-12-31 leave to make or to see.
- **Why it matters.** A copy made to be shared can still show a name in a picture or a text box, which the user has to remove by hand.
- **Left, in BIcraft.**
  - **Redacted copies**: options of `file.redact` to replace the report's pictures and texts, which are only listed in `check.unchecked` (question 21, accepted). `redact.rs`, `redact_audit.rs`.
  - **`BIcraft_RowsReadBy`** follows a table by its name (`newest_rows.rs`): one renamed since its refresh says nothing. Rename it with the table.
  - **The authority's file** (`ca_file`) is asked for PostgreSQL, MySQL, MariaDB and SQL Server only (`has_authority`, `get_data.rs`) and for the session; the SQL Server login of Data source settings has no field for it. The other databases have their environment variable.
  - **Group By's average** is read on SQL Server: run the editor's windows (`testsupport/folding.rs`, `DIALOGS`) on a real one with it.
- **Left, for Power BI Desktop.**
  - A PBIX refreshed by BIcraft: does the annotation `BIcraft_RowsReadBy` stay through a save there, and does Desktop's own refresh give the partitions another `RefreshedTime` (BIcraft then says nothing of the table)?
  - On a PBIX refreshed table by table on two days: which last-refresh time each table shows in the Data pane.
  - A step of BIcraft Waterfall+ clicked with Ctrl beside a step of another measure: BIcraft keeps both and gives the other visuals both categories.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1331-what-the-choices-of-2026-12-31-leave-to-see-2026-12-31).

### G1334. What the page of times does not say yet (2026-12-31)

- **What.** [benchmarks.md](benchmarks.md) says what a user waits for, measured on Linux with 4 processors; it says itself that Windows and macOS were not measured. The same is asked by what was left of G262, G271, G724 and G774.
- **Why it matters.** Most users are on Windows. A real doubt stands: freed memory and many threads behave otherwise under its allocator.
- **Left.**
  - On each: `cargo xtask bench everyday --rows 1000000,10000000` with nothing else running; times or peaks over twice those of the page are faults to look for, the others go on the page.
  - On Windows: a Parquet file of 10 million rows imported, then saved (`bicraft-cli` with `BICRAFT_TIMINGS=FILE`).
  - On Windows: `BICRAFT_TIMINGS=FILE bicraft`, then a small report opened: from the start to the window, and to the first page with its data (150 to 190 ms on 2026-12-23, half a second to the window).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1334-what-the-page-of-times-does-not-say-yet-2026-12-31).

### G1345. A report made by somebody who had only the program: what is left (2026-12-31)

- **What.** What stopped or misled an agent that knew nothing of BIcraft while it made a report from two CSV files with the app alone. All eight steps were done; these hesitations are left.
- **Why it matters.** Everybody meets them in the first hour.
- **Left** (the most serious first).
  - **A field dropped on a full well** (a card's value, a gauge's target) is refused, and the message speaks of `role` and `force`. It should take the place of the one that is there, as one undo step. `drop_on_well` in `crates/ui/src/panes.rs` sends `visual.bind`; the well already knows that it is full (`w.role.max`).
  - **A measure whose formula has a mistake** is kept with its error under the bar, and the status bar says "Measure added" in green beside it (`crates/ui/src/formula.rs`, `Step::Commit`, and `action_words.rs`). One line should say both: added, with a mistake.
  - **Names proposed after `SUM(Fa`**: FACT and FALSE come before `[Fare]`. `suggestions` in `crates/daxlang/src/lib.rs` sorts by the letters alone; where an argument takes a column, columns come first.
  - **Save As** opens a page named "Save a copy as" though the new file becomes the open one (`Task::SaveAs`, `crates/ui/src/backstage.rs`), and the system's dialog does not start in the report's folder (`save_dialog`, `apps/bicraft-desktop/src/lib.rs`).
  - **A date with its time on an axis** draws a point a minute, and nothing proposes the day or the month. Where a column of moments with more than some hundred values goes on an axis, offer them.
  - **Escape** closes the menu of a well and lets go of the visual with the same press.
  - **Words without a reason**: "Not folded" beside a step, and "6 · 0" on a table of the model.
  - **Waits for Desktop.** A new value filter shows every value ticked, so that the first click leaves one out (`crates/ui/src/filters_pane.rs`, `on_of`).
- **Also left** (G468, G618 is joined to this entry).
  - A message stays in the status bar until the next one: take it off after a while, or when the next action begins (`crates/ui/src/app.rs`). S.
  - In the browser, the rows of a table wait for Refresh after Get data's Load, where the desktop app loads them (`crates/ui/src/data_load.rs`). S.
  - To see in Desktop: the order of a new bar or column chart and whether a `sortDefinition` is written; the language a new model takes when those of the window and of Windows differ.
- **Priority.** P2: small things, on the path of every new user.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1345-a-report-made-by-somebody-who-had-only-the-program-what-is-left-2026-12-31).

### G1340. Seen in the code while its pages were written again (2026-12-31)

- **What.** Small faults seen while the code's pages were written. None changes an answer.
- **Why it matters.** A check that looks at the wrong thing lets a real fault through.
- **Left.**
  1. `REPORT_THEME_SCHEMA_VERSION` (`crates/versions/src/lib.rs`) says `2.157`; the file kept is `crates/visuals/schemas/reportThemeSchema-2.159.json`. `cargo xtask schema-watch` compares with the wrong one and the commands give it. A test should read the version from the file's name. S.
  2. Eight smoke tests (`tests/fuzz_smoke.rs` of access, hive, oracle, parquet, powerpivot, rdata, rdl, xpress8) have loops of their own instead of `testsupport/smoke.rs`, so the variables for more inputs, a replay or seeds do nothing there, and the night run (`LONG_RUNS`, `xtask/src/heavy.rs`) has none of them nor most connectors. S.
  3. The `.facts` files kept between sessions have one test of a damaged file (`crates/engine/src/preview_facts_tests.rs`) and no fuzzing. S.
  4. `LEFT` in `crates/engine/src/preview_eval_batch_catalogue_tests.rs` tolerates refusals of functions that are answered now (`ISINT64`, `ISDOUBLE`, `ISCURRENCY`…: `preview_eval_batch_plan.rs`): one that stopped being answered would not be seen. S.
  5. `METHODS` in `crates/ui/src/control.rs`, what `ui methods` tells an agent, leaves out `logo`, `buildTab` and `play` of `ui.set`. S.
  6. `publish_unless` (`apps/bicraft-cli/src/view_cmd.rs`) makes the drawings of the older HTML page at each publication, also when only the browser app is served. Goes with that page in 0.17.0 (G1030). S.
  7. Comments behind the code: "compensated sums" (`crates/engine/src/preview_eval_storage.rs`, `crates/scan/src/lib.rs`: the sums are exact); `crates/render/src/lib.rs` ("depends on no other bicraft crate": it has five); `view_cmd.rs` (`mcp --view` read-only); `crates/fhir/tests/fuzz_smoke.rs` (its target exists, `fuzz/fuzz_targets/fhir_answers.rs`). S.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1340-seen-in-the-code-while-its-pages-were-written-again-2026-12-31).

### G1405. The showcase reports: what is left (2026-12-31)

- **What.** Five templates in which BIcraft's own visuals lead ([templates.md](dev/templates.md#the-showcase)) were checked in BIcraft alone.
- **Why it matters.** They are the first ones a user of File, Home opens, and what they hold together (backgrounds, a map that fills the page, small charts over large ones) was never seen in Power BI.
- **Left.** `bicraft-cli run template.new` for each, saved as PBIX, in English and in French: opens without a message; every visual draws; nothing is cut; a click on a bar of `coffee` filters its page.
- **Where.** `crates/templates/templates/<id>/`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1405-the-showcase-reports-what-is-left-2026-12-31).

### G1406. Five visuals ignore the fixed format of a measure (2026-12-31)

- **What.** A share whose measure has the format `0%` is labelled `0.24` by BIcraft Bullet; Spec writes `7` and `6.10` side by side for a measure in `0.0`, and `2,017` for a year whose column is in `0`. Histogram, Box Plot and Dumbbell take the same path. Only a dynamic format string is followed, value by value.
- **Why it matters.** Every share and every amount with a currency is written otherwise than in the card beside it.
- **Left.**
  - Give the layouts the column's format when a value has none of its own, in the labels and on the value axis: `own`, near `has_own_formats`, in `crates/render/src/bvis.rs`, `formats` in `spec.rs`, and their twins `crates/engine/src/bvis/common.ts` and `spec_visual/visual.ts`.
  - Golden cases of the five visuals, then a test that walks every BIcraft visual with a measure in `0%`.
- **Meanwhile.** A dynamic format string on the measure gives the right text.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1406-five-visuals-ignore-the-fixed-format-of-a-measure-2026-12-31).

### G1407. Settings a careful page misses (2026-12-31)

- **What.** Met while composing the showcase reports; each would serve any report.
- **Why it matters.** The author has to go round each with a calculated column or a sentence.
- **Left.**
  - **Box Plot, order of the boxes.** A sort by the measure orders the boxes by their best sample, not by the middle value drawn. `crates/render/src/bvis_box.rs`, `crates/engine/src/bvis/box_plot.ts`.
  - **Card, ranking.** The column of the gap to the first cannot be left out in a wide visual (`wg`, `crates/render/src/chart_pack/ranking.rs`, `table_pack/ranking.ts`).
  - **Histogram past 200 classes.** `bins` (`crates/render/src/bvis_histogram.rs`) divides the range by 200, so that the classes no longer fall on the steps of the data and every few one holds a step more. Take the least multiple of the size asked that makes 200 or fewer, and say it as today. See it with whole numbers from 0 to 300 and a size of 1.
  - **Calendar Heatmap.** A limit of the author's (20 and 45 µg) marked on the legend. `crates/render/src/chart_pack/calendar.rs`.
  - **Histogram, durations.** The axis writes 3.5 for 3 h 30. `crates/render/src/bvis_histogram.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1407-settings-a-careful-page-misses-2026-12-31).

### G1409. Seen in the code while the pages of commands, visuals and tests were written again (2026-12-31)

- **What.** Points seen when the pages of commands, visuals and tests were read beside the code. Each was read again on 2027-01-01 and is still so.
- **Why it matters.** An agent reads the help of a command and nothing else; on a server, a dry run makes another caller's edit refused.
- **Left.**
  - **Help of three commands** (`commands.rs`, then `docs/agents/commands.md`): `visual.records` says "at most 1000" `points`, the code takes 100,000 (`MAX_POINTS`, `see_records.rs`); `visual.conditional` leaves out targets that work (axis and axis title colours, `legend_color`, gauge and KPI colours, `percent` in `rules`, `icon_url`); `visual.filter` does not say its limits.
  - **A dry run changes the revision**: `Session::execute` (`lib.rs`) leaves out `probe` and not `is_dry(params)` where it adds one to `revision`. To see it fail: a command with `dry_run: true`, then another caller's command with the `expected_revision` read before.
  - **`report.custom_visuals`** says `current` by the version alone (`report_json`, `builtin_visuals.rs`), where `ensure` replaces a package whose bytes differ.
  - **`SOURCE.txt`** missing in `crates/engine/tests/`: `dax_queries`, `dax_coverage`, `dax_leftovers`, `dax_rls`, `visual_calculations`, `calc_tables`, `table_functions`.
  - **Comments behind the code**: `chart_pack.rs` ("seven custom visuals", "at most one field"), `crates/mcp/src/http/viewer.rs` ("never the browser cookie", which the owner's embed routes take), `crates/dax/tests/oracle.rs`, `visual_extras.rs` (`min_measure`, `max_measure`).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1409-seen-in-the-code-while-the-pages-of-commands-visuals-and-tests-were-written-again-2026-12-31).

### G1410. What a quiet server keeps, and what the controller does not say (2026-12-31)

- **What.** Read in the code, not reproduced.
- **Why it matters.** Behind an ingress every reader has the same address: the 65th page open is refused.
- **Left.**
  - **The gateway's limits are fixed** (`crates/controller/src/gateway.rs`, `max_connections: 512`, `max_per_ip: Some(64)`), and the event stream of a page counts, which it does not on `serve`. An option and a value of the chart; do not count the streams, or trust the ingress' header as `serve` does.
  - **Copies for readers** and ended document views are dropped at a request or by the idle thread, which starts with `--idle-timeout` only (`crates/mcp/src/http.rs`, `reaper`; `ops::idle_loop`): start it always for these two, closing workspaces only with the option.
  - **No figures**: pods are started without `--metrics-listen` and the controller has none (`crates/controller/src/render.rs`): the option on pods, and on the controller requests, refusals, pods ready.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1410-what-a-quiet-server-keeps-and-what-the-controller-does-not-say-2026-12-31).

### G1371. Five browser tests fail in Chromium (2026-12-31)

- **What.** `shift_f10_opens_a_visuals_menu_at_every_press_in_a_browser`, `the_app_has_its_keys_before_the_browser`, `the_page_says_what_the_focus_reached_in_a_browser` and `the_panes_are_elements_of_the_page_in_a_browser` open `visuals.pbip` of the layout oracle, which has a group saved by BIcraft 0.9.0: the window "Import notes" covers the page and takes their keys.
- **Why it matters.** The nightly browser job would be red from its first run, and a true fault of the keyboard would hide behind it.
- **Left.** `pressed_page` in `apps/bicraft-cli/tests/browser_control.rs` opens a file without notes, or closes them before the first key: `ui.close` of the control channel has no word for that window (`crates/ui/src/control.rs`), which an agent lacks too. Seen in Chromium: `cargo test -p bicraft-cli --test browser_control -- --ignored chromium::` with `BICRAFT_CHROMIUM` and the app built by `cargo xtask webui`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1371-five-browser-tests-fail-in-chromium-2026-12-31).

### G1372. Two saves at the same moment, the wrong words (2026-12-31)

- **What.** Two programs that save one PBIX over and over: a save is refused at times with "no such file or folder; nothing was saved", where it should be made, or say that the file changed on the disk. The file is whole and the next save goes on.
- **Why it matters.** The user reads that the file vanished. And `two_programs_saving_one_project_never_lose_a_save` (`apps/bicraft-cli/tests/crash.rs`) fails 3 times of 40, which reddens a gate by chance.
- **Left.**
  - Likely (read in the message, not followed): the file is looked for in the moment when the other program puts its own in its place. Look once more before saying that it is not there (`crates/engine/src/disk.rs`, `crates/env/src/files.rs`); the test passes a hundred times in a row.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1372-two-saves-at-the-same-moment-the-wrong-words-2026-12-31).

### G1389. `GROUPBY` over a branch of amounts and whole numbers (2026-12-31)

- **What.** Over a column of `SELECTCOLUMNS` that is a whole number in some rows and an amount in others (`IF(…, Sales[Qty], Sales[Amount])`), `SUMX(CURRENTGROUP(), [v])` of the one row -9007199254740993 gives -9007199254740994: a whole number that no amount holds is added up as a decimal one.
- **Why it matters.** A wrong last digit, past 2^53 alone.
- **Left.**
  - `BICRAFT_FUZZ_SEED=27182818 BICRAFT_FUZZ_CASES=1500`, `rows_read_in_one_pass_answer_as_the_general_evaluator` and `a_plan_held_to_roles_answers_as_the_general_evaluator`. Look where `GROUPBY` types a column made in its table. Question 8 of G1056 asks Desktop what such a number becomes beside an amount: an error there would settle this too.
- **Settled.** `AVERAGEX(CURRENTGROUP(), [v] * [n])` with four decimals is right: a whole number beside an amount is an [amount](formats/dax-functions.md#one-type-for-an-expression).
- **Also left** (G492 is joined to this entry).
  - Under calculation groups, the type of a variable is not known: `SUMX(WINDOW(…), [Units] - m)` past 2^53 loses its last digit (`type_under_items`; `BICRAFT_FUZZ_SEED=710231`, `members_among_the_others_answer_under_calculation_groups_and_roles`). S.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1389-groupby-over-a-branch-of-amounts-and-whole-numbers-2026-12-31).

### G1403. Scatter charts of many points (2026-12-31)

- **What.** Up to 10,000 points each is drawn, past them a heat map of every row ([many-points.md](dev/many-points.md)), in Power BI's scatter chart and in BIcraft Scatter+.
- **Why it matters.** The cases below show a part of the points; the first says so, the second does not.
- **Left, in BIcraft.**
  1. A scatter chart with a play axis, small multiples, "Show value as" or a visual calculation keeps its first rows, as many as Power BI shows, and says so (`asked`, `crates/engine/src/preview_scatter.rs`, gives up on them). M.
  2. On an axis whose start or end is set, the cells past it are not drawn and nothing says how many points they hold (`crates/render/src/heat.rs`). Count them as the other cuts are. S.
  3. `general.dataVolume` set by a theme alone is not read (`volume`, the same file). S.
- **Left, for Desktop.**
  1. What `general.dataVolume` holds: BIcraft reads it as the number of points, as the public theme schema words it. A file saved there with the setting changed tells.
  2. That Desktop leaves the annotation `BIcraft_ScatterDrawing` in a file it saves.
  3. BIcraft Scatter+ 2.5.0.0 and later: the heat map, the words under it, and whether asking for more rows than the 30,000 of one data view (`fetchMoreData`) is worth its wait.
- **Kept.** Each of more than 10,000 points asked for one by one passes the limits of time: the chart says "slow to draw" and the heat map is one click away ([figures](dev/visuals-speed.md#ten-thousand-points-2026-12-31)).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1403-scatter-charts-of-many-points-2026-12-31).

### G1404. Visuals still drawn from their first 1,000 rows (2026-12-31)

- **What.** These visuals say "First rows only: 1,000 / 5,000" ([the table](dev/render.md#limits-of-the-built-in-charts)), but Power BI shows more or other rows.
- **Why it matters.** A map of 3,000 towns shows those whose names come first; a pie not sorted by value leaves out slices that may be large.
- **Left.**
  - **Maps by the names of places** (map, filled map, Azure map, shape map): Power BI samples 3,500 bubbles. The places are known once the names are found, in the renderer: the engine gives more rows, or finds them itself.
  - **Pie, donut, funnel, treemap, ribbon**: the rows past the 1,000 added up as one part, asked of the engine and not added up by the visual, so that the shares are of the whole.
  - **Gantt** (1,000 tasks), **matrix without rows**, **waterfall without a breakdown**: a window read as one scrolls, as the bar chart's.
- **Where.** `PreviewLimits::for_visual` in `crates/engine/src/preview.rs`, `crates/render/src/further.rs`, `crates/render/src/maps.rs`. BIcraft's own visuals: G546.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1404-visuals-still-drawn-from-their-first-1000-rows-2026-12-31).

### G1399. A visual does not show a measure of the report (2026-12-31)

- **What.** A measure kept in the report and not in the model (`reportExtensions.json`, `report_measure.add`) can be bound to a visual, and Power BI Desktop computes it. BIcraft does not draw the visual: `field 2 of role Values (hierarchy or expression)`, and refuses its export with the same words.
- **Why it matters.** A report over a published model holds its own measures so: its visuals are empty boxes here.
- **Left.**
  - Evaluate visuals, filters and exports over the model with the report's measures (`report_measures::extended_model`, which DAX queries and checks use already), when the report has some; what is kept between questions told apart. The binding has the schema `extension`, which the evaluator reads as `FieldRef::Other` (`preview.rs`, `preview_eval.rs`). Smallest case: a table of a text column and `[Total] + 1`.
  - Until then, name the measure in the reason.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1399-a-visual-does-not-show-a-measure-of-the-report-2026-12-31).

### G1385. A page that refreshes by itself: what is left (2026-12-31)

- **What.** `report.live_refresh` asks the live sources of a page again at an interval. Power BI Desktop has two more things on its [Page refresh card](https://learn.microsoft.com/power-bi/create-reports/desktop-automatic-page-refresh).
- **Why it matters.** A page made in Desktop with change detection stays as it is until something is done.
- **Left.**
  - The refresh that waits for a measure to change (`refreshType` `CDM`, its `measure` and `checkEvery`): ask the measure every `checkEvery`, and the page when it changed. `live_refresh.rs` leaves out every type but `APR`.
  - **In Desktop**: how it writes the interval (`duration` is a text, by the published theme schema). BIcraft reads `[days.]hours:minutes:seconds` and never writes the card.
- **Where.** `crates/engine/src/live_refresh.rs`, `direct_query.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1385-a-page-that-refreshes-by-itself-what-is-left-2026-12-31).

### G1386. Live tables have no source on a reader's copy of the saved file (2026-12-31)

- **What.** Readers beside an editor's unsaved edits read a copy of the saved file (`load_copy`, `crates/mcp/src/http/readview.rs`). It is opened by `Reopen`, which keeps the path, the languages and the date, and neither the connectors allowed nor the credentials. Read in the code, not seen on a server.
- **Why it matters.** A reader of a live report loses its figures each time somebody edits it.
- **Left.**
  - Give the copy what the workspace's session was told (`view.set_direct_query`, `source.credentials`): `direct_query::Settings` and the credentials shared in memory, never in `Reopen`'s key nor in a log; forgotten when the session forgets them.
  - A test beside `crates/mcp/tests/http_viewer/live.rs`: an editor changes a title without saving, a reader's page keeps the source's number; a credential taken back is taken from the copy too.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1386-live-tables-have-no-source-on-a-readers-copy-of-the-saved-file-2026-12-31).

### G1447. Commits left on their branches after a join: what each holds (2026-12-31)

- **What.** Every branch with a commit left after its join was read on 2026-12-31, and what was right is brought. Two changes of speed are left.
- **Why it matters.** Milliseconds on distinct counts of few rows by many groups; seconds on a large Parquet file with `datetimezone` columns.
- **Left.**
  - Distinct counts by lists where more than 16 bytes of bitmap a row (and 1 MiB) would be nearly empty: `sparse_bitmaps`, `crates/engine/src/preview_eval_storage.rs`, commit 64dc4355 of `twice-as-fast-joins`, ten lines. Taken only for a gain on three unlike data sets.
  - A `datetimezone` column of a Parquet file is read a value at a time by the evaluator (`cells`, `crates/data/src/m/lib/parquet.rs`); the branch `load-unlike-files` gave a date at offset 0 a cell of its own.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1447-commits-left-on-their-branches-after-a-join-what-each-holds-2026-12-31).

### G1448. Generated files and files of other programs: what only Desktop can settle (2026-12-31)

- **What.** Models, reports and source files as other programs write them are generated from a seed and read back equal. Where no public page settles the answer, BIcraft's choice is written down and was not compared.
- **Why it matters.** `0001-01-01`, which .NET and Go write for no date, is in many exports.
- **Left.**
  - `0001-01-01` and a date before year 100, typed `date`, `datetime` and `datetimezone`, from a CSV, a JSON and a Parquet file: what a refresh loads.
  - `12/31/24` as a date (1950 to 2049 here, a setting of the machine in Windows) and the text `20240131`; whether type detection offers a date for them: not here.
  - `Parquet.Document` of a group, a `LIST` and a `MAP`: a record, a list, a list of records of `key` and `value` here.
  - `1.6831987956024976e-22` typed `type number`: 1.683199e-22 here.
  - A TMDL project that holds `key = <JSON>` for values BIcraft does not know, and two names that differ by letter case: whether it opens.
- **Where.** `crates/data/src/m/written.rs`, `convert.rs`, `lib/parquet.rs`; `crates/tmdl/src/write.rs`; generators in `testsupport/`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1448-generated-files-and-files-of-other-programs-what-only-desktop-can-settle-2026-12-31).

### G1445. A calculated column refused for want of memory stays refused when there is some again (2027-01-01)

- **What.** A question that reads a calculated column which the data does not hold computes it. When the memory left is too little, the refusal is kept as the column's answer, and the next questions are told it whatever memory there is then, until an edit of the model or of the data.
- **Why it matters.** On a server with a memory limit, a visual goes on being refused after a busy moment.
- **Left.**
  - `Ctx::computed` (`crates/engine/src/preview.rs`) keeps every result but one stopped because its caller left. Keep no refusal for memory there, nor one for time; then look at calculated tables (`computed_table`, `computed_model`). `several_readers_at_once_are_told_what_each_is_alone` with `BICRAFT_FUZZ_SEED=727385209 BICRAFT_FUZZ_CASES=1`.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1445-a-calculated-column-refused-for-want-of-memory-stays-refused-when-there-is-some-again-2027-01-01).

### G1449. The ready-made reports in the fonts they name: what is left (2027-01-01)

- **What.** Two drawings seen while the ready-made reports were given room for the fonts they name.
- **Why it matters.** Both are in what a visitor looks at first.
- **Left.**
  - **A figure past its card.** Page 40 of `examples/inspiration.json`, Comic look: `3,091` passes the edge in DejaVu Sans Bold, which stands for Arial Black on Linux. Render the page with the fonts of Linux alone; the figure of a card should shrink to its room, whatever the font. Look for the cause in the card's drawer before the example.
  - **A name cut with room beside it.** `examples/visual-patterns.json`: the legend beside the ring writes *Succulents* shortened. Its width is asked in `crates/render/src/chart_pack/ring.rs` (`side_legend::width`); Power BI's drawing must agree.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1449-the-ready-made-reports-in-the-fonts-they-name-what-is-left-2027-01-01).
