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
- **Done (2027-01-01, branch `claude/figures-right-again`).** An incremental refresh whose query compares with both bounds by a sign with "equal", which counts a row at the first moment of a period twice, or with neither, which loses it, is refused with the sign to change, when the policy is set and when a model that has one is refreshed
  (`wrong_signs`, `crates/engine/src/refresh_policy.rs`; `the_bounds_of_a_policy_have_one_equal_sign`). A comparison it cannot read as one of these is let through, as before.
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

- **What.** 82 connectors run ([each one, how it was tested and what it leaves out](dev/FEATURES.md#data-sources-and-connectors)). Met by a real source: PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino, Db2, Spark, Hive, Impala, OpenSearch, Elasticsearch, FHIR, HDFS, Delta Sharing, a directory (Samba), Azure's blobs and tables (Azurite), in containers; Databricks and Snowflake on one account each. Every other one answers a server we wrote from the public documents, whose misreadings are the connector's own: most first meetings with a real server showed a fault. Files and the M language are in other rows.
- **Why it matters.** Somebody who connects to their company's source should not be the first to do so.
- **Left, in BIcraft.**
  - Oracle Database Free and Exasol have their scripts and wait for the owner: G1307. S each.
  - **Large texts of Oracle and SAP HANA on a real server.** They are read since 2027-01-01 as Oracle's and SAP's own open clients read them, met by our test servers only; `oracle.sh` asks for one. S, with G1307.
  - **Snowflake's key in the window.** `source.credentials` and the environment take a user's key pair (done 2027-01-01, `crates/snowflake/src/keypair.rs`, tried with the fake account only); Get data's Snowflake page asks for a token only, and an encrypted key is refused. S.
- **Done (2027-01-01).** Elasticsearch 8.17, Samba's directory, Azurite and the Delta Sharing server answered as written, each by a script of `oracles/real-servers/`. One fault: a directory that names a whole search by one cookie, as Samba does and RFC 2696 allows, was refused past 500 objects ("the same paged results cookie twice"); corrected in `crates/ldap/src/conn.rs`, guarded by `one_cookie_for_every_page_reads_them_all`. The same check in Amazon S3, Athena, Azure Storage, Delta Sharing and Resource Graph is right: there a token names the next page.
- **Done (2027-01-01), large texts.** `CLOB`, `NCLOB` and `DBCLOB` of Db2, Oracle and SAP HANA are read whole instead of refusing the table ([db2.md](formats/db2.md#types), [oracle.md](formats/oracle.md#types), [hana.md](formats/hana.md)), and `BLOB` by a query that asks for it. Db2 11.5.8 answered as written: null, empty, and up to 900,000 bytes, a row's held at a time.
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
- **Done (2027-01-01).** The functions views use most ([local-sql.md](formats/local-sql.md#functions)). DuckDB: `EXTRACT`, `date_part` and the functions named after a part, `date_diff`, `dayname`, `monthname`, `last_day`, `make_date`, `left`, `right`, `split_part`, `contains`, `starts_with`, `ends_with`, `median`. SQLite: `julianday`, `unixepoch`, `printf`, `total`, `LIMIT a, b`. Both: `LIKE … ESCAPE`, `WITH RECURSIVE`, bounded by the caps on rows and steps. Each against the engine's own answers (`localsql-answers11.json`, and SQLite at test time).
- **Left, in BIcraft.**
  - **`regexp_matches`, `regexp_replace`, `regexp_extract` of DuckDB.** They need the crate `regex` in `bicraft-data`; `bicraft-engine` has it already, so nothing new is shipped. Recommended; a new dependency of a crate is the maintainers' choice. DuckDB's own engine is RE2, whose syntax `regex` follows closely: compare the character classes and the flags with recorded answers. S.
  - `list`, `unnest`, `MEDIAN` of texts or over a window, `lpad`, `rpad`, `reverse`, `repeat` of DuckDB; a recursive query with an aggregate, or whose columns change type. S each, when a view asks for one.
- **Left, to see in Power BI Desktop.** With an ODBC driver of SQLite, then DuckDB's: the levels and keys of the Navigator, that our query refreshes there, and what comes for nested values, `UUID`, `TIME`, `VARIANT` and a schema inside another (`outer.inner` here). Installing them needs the owner's yes.
- **Priority.** P3: tables load; views have Power Query as a way round.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g161-sqlite-database-files-as-a-data-source-2026-12-14-issue-22).

### G162. Embedding a report in another site (2026-12-16)

- **What.** A report embedded in another site, and a viewer for a server's readers, work and are tried in Chromium, Firefox and WebKitGTK, through the controller on three nodes of kind too ([embedding.md](dev/embedding.md)).
- **Why it matters.** Who reads by ear must hear what the page shows, in its order.
- **Left.**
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
  - **Seen in Power BI Desktop (2.161.851.0, 2027-01-01)**: Inspiration in French, its pages set to `rtl` and `report.turn_for_desktop` on. The nineteen visuals, and the identity Press, are turned there as in `render`, on a page turned too. With the
    direction of the page alone they stay from left to right, as told. Not seen: the drop-down of the format pane, a click or a search in a turned visual, `host.locale` of an Arabic or Hebrew Desktop, Arabic shaping in the texts.
- **Done (2027-01-01), branch `claude/our-charts-finished`.** The packaged visuals write a number as the renderer does, whatever the format string: a number under a date format (`yyyy` of 1 is 1899 in both), one past 10^21 in
  full, `Currency`, `Yes/No` and `Scientific`, text between the decimals, a value that a section rounds to zero (`format.ts`, `fmt.rs` `number_label`; `numbers_match_the_renderer`, 10,000 cases, 6,000 of them formats made at random; of 60,000 random ones 21,394 were written
  otherwise before). The sign of an amount stays at its left in a text read from the right (`signsKept`), as in the renderer.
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
  - In BIcraft's app the matrix reads the 30,000 rows the snapshot gives, and says when there are more; so does a ranking of cards. To go on, a window (`Held::cut_matrix`) must also tell the columns of every row, the widest texts and the
    ends of the scales of its bars and rules: `Pivot::read` takes all three from the rows it holds, so they would change as the reader scrolls. M. (Done 2027-01-01, branch `claude/own-visuals-exact`: the List slicer and the cards of a category read further as they scroll, in the app and in an export; `a_list_and_cards_scroll_past_the_rows_given`.)
  - In the app the matrix's widths are set in the Format pane, not dragged. S. (Done 2027-01-01, branch `claude/own-visuals-exact`: the slicer's search is typed in its own box, the values that hold it under it; `our_slicer_takes_its_search_in_place`.)
  - Matrix: stepped rows only, no switch by level. M. (Done 2027-01-01, branch `claude/own-visuals-exact`: colours and icons by rule in the cells of one value, `a_matrix_colors_its_cells_by_rule`; a click on the header of a value or of the rows sorts by it, an arrow says which;
    `a_matrix_sorts_by_its_headers`, `a_matrix_shows_what_it_is_sorted_by`, `a_header_of_our_matrix_sorts_the_report`. In Desktop: that `applyCustomSort` sorts a matrix's data view. A single value under a field of Columns has no header to click.) (Done 2026-12-31, branch `claude/our-visuals-tell`: a width for the columns of each
    value, the values on rows, a measure's colour on the card. A measure's dynamic format string is read since before.)
  - The three write numbers of 1e15 and more as `1.00E+300`, in both drawers; the other visuals write them in full. S.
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
- **Done (2026-12-28, branch `claude/seams`).** The same questions with every cut of the loops and every choice of a way drawn at random, in the plan by blocks and in the engine as it is: [G919](history/gaps-done.md#g919-bounds-of-the-parallel-loops-and-of-the-scans-that-no-random-comparison-of-the-engine-crosses-2026-12-27-closed-2027-01-01).
- **Done (2027-01-01, branch `claude/nightly-tests-whole`).** What the comparison left out is asked too (`preview_eval_same_more_tests.rs`, `preview_eval_dq_same_tests.rs`): pies, donuts, treemaps, funnels, scatter and ribbon charts, cards, gauges, KPIs; every kind of visual and the questions under
  roles with limits of memory from what they need down to a byte; rows loaded from a PostgreSQL, the tests' own and a real one (16), beside the same rows held. Found and corrected:
  - **A table related many-to-many, as a filter, lost the group** where it filters one way and has no key: `CALCULATE(COUNTROWS(Sales), Team)` by `Sales[Tag]` gave every tag the 271 sales of all, for 76, 25, 19… (`led_by_rows`, `a_table_related_many_to_many_as_a_filter_keeps_the_group`). With any memory.
  - **`USERELATIONSHIP` around rows kept as a filter**: `SUMMARIZECOLUMNS` by a column of these rows had no group and `FILTERS` no value: their filters were read by the relationship that is off (`FCtx::of_filters`, `rows_kept_as_a_filter_under_a_changed_relationship_have_their_groups`).
  - **Under a limit of memory**: a sum or a count over the first rows of a table made by parts added the first rows of each part (`SUMX(TOPN(2, …), …)` 180 for 40); columns that there was no room to read were taken for empty by the evaluation after (a top N, a total); a list of one
    column filtered by a measure had a blank member more; a role's filter that could not be judged on the blank row hid, without a word, the facts without a match. All say now that memory is short, or have the answer (`attempted` in `preview.rs`, `blank_stays` in `preview_eval_rls.rs`).
- **Left.**
  - DirectQuery: what the comparison does not reach is in
    [G548](history/gaps-done.md#g548-directquery-against-the-same-rows-imported-what-is-left-2026-12-24-closed-2027-01-01).
  - Not in the comparison: maps, decomposition trees and key influencers, which have tests of their own.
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
- **Answered (Power BI Desktop 2.161.851.0, 2027-01-01, asked through the public client on its local port).** All as ours but the first: `SUMX({9000000000000000000, 9000000000000000000}, [Value])` is -446744073709551616 there (it goes round past 64 bits), 1.8E+19 here. Ours is kept until somebody decides otherwise: theirs is a wrong number without a word.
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
- **Done (2027-01-01, lot `saves-and-projects`).** A column of a calculated table whose type is inferred takes the new type of the column it is, through the tables made from one another, in the same undo step (`crates/engine/src/inferred_types.rs`). Test: `a_column_of_a_calculated_table_follows_the_type_of_its_source`.
- **Refused, with the reason.** A named collation, a culture without a known identifier, another type for the only column of a table whose rows are stored, `defaultMode`; a new import table whose source BIcraft cannot run; a table of a published model (composite) and Direct Lake.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g479-what-a-pbix-with-edits-refuses-or-leaves-stale-at-its-save-2026-12-23).

## P3

### G29. Viewer interactivity — first lot done, aligned on the interaction oracle

- **What.** A reader clicks, slices, highlights, drills and applies bookmarks as in Power BI Desktop ([interaction-oracle.md](dev/interaction-oracle.md)). Two things are left.
- **Why it matters.** A bookmark made in one program is to give the same page in the other.
- **Left.**
  - **For Desktop**: a slicer of Year and Month, one month chosen, then a year but for one of its months; save as PBIP. Compare `objects.general.filter` and `expansionStates` with what BIcraft writes in a bookmark (`In`, `Not`, `Or`: `crates/engine/src/interact_levels.rs`). BIcraft reads its own shape and a list of tuples; a filter of
    another shape filters the page and ticks nothing.
  - **For Desktop**: the `highlight` of a bookmark taken after a click on a matrix row header, and after Ctrl+click on cells of two measures. Ours are written by `crates/engine/src/interact_highlight.rs`.
- **Done (2027-01-01), branch `claude/readers-words-and-slicers`.** A slicer of several fields opens: the arrow of an item shows the level under it, a member is chosen at any level, a parent is ticked in part ([how](dev/viewer.md#slicer-fields)). In a list, the newer list slicer, a dropdown and a phone's sheet, by the pointer, from the keyboard (Right opens, Left closes) and by `view.interact`.
  Tiles and buttons have no room for an arrow: they keep the first field. The items open are not kept in a bookmark nor for a reader's next visit; the choice is.
- **Known.** Bookmarks are written in schema 2.1.0: 2.2.0 and 2.3.0 were not published on 2026-12-31, and `cargo xtask schema-watch` tells when they are. Bookmarks of 2.3.0 are read.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g29-viewer-interactivity--first-lot-done-aligned-on-the-interaction-oracle).

### G438. A save and a refresh hold the whole DataModel (2026-12-23)

- **What.** A save, a calculated column and a refresh read what they need of the stored model by ranges, copy what did not change as compressed, hold one table's rows at a time and put the rest in a temporary file ([pbix-package.md](formats/pbix-package.md#writes-that-do-not-hold-the-backup-bicraft_pbixmetadata_save-g438-2026-12-24)).
- **Why it matters.** A large report must be saved and refreshed on an ordinary computer: 100 M rows with texts are saved under the default limit of a machine of 16 GB.
- **Left.**
  - **To check in Power BI Desktop**: since 2027-01-01 files that follow a table given rows of another size keep their compressed blocks, copied to their new place (`StoredBytes::moved`, `crates/xpress9/src/enc_reuse.rs`; [xpress9.md](formats/xpress9.md)). Only BIcraft read such a file. Take a `.pbix` Desktop wrote of two tables, add rows to the first, `model.refresh`, save, open and refresh it there.
- **Done (2027-01-02).** A calculated table is held by its codes, as a loaded one ([how](dev/memory-and-files.md#columns-computed-in-the-session)), for a project, a `.pbix` and `table.import`. [Measured](history/benchmarks-log.md#a-calculated-table-and-a-calculated-column-of-many-rows-2027-01-02) on three unlike tables of 5 million rows, in a `.pbix`: 484 MB for 1,420, 616 for 2,029 and, of nearly all different values, 1,808 for 2,437; the same table loaded takes 434 to 448, 891 to 931 and 1,607 to 1,708.
  The time it still takes beyond the same table loaded is the evaluation, made twice in a `.pbix`: when the table is added, and when it is saved.
- **Kept.** The rows of one table are held whole while it loads, and the unique end of a relationship, a level of a user hierarchy and a column another is sorted by until the write.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23).

### G33. Key influencers visual — placeholder and opt-in estimate (2026-11-04)

- **What.** Power BI computes `keyDriversVisual` with models that are not public. BIcraft draws its outline, and on request an estimate of its own, marked as such ([how it is worked out](dev/key-influencers.md), [for users](analyze-point.md#the-key-influencers-visual)).
- **Why it matters.** The same figures read otherwise in Desktop.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** A number or a measure is analysed up to 1,000,000 different values, for 20,000 (`a_number_different_on_each_row_is_analysed`); past 20,000 it takes no part in the segments. A text keeps its limit of 20,000, which `notes` says.
- **Left.**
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

- **What.** `model.refresh` on an open PBIX runs its queries and writes the new rows into the file ([datamodel-fresh.md](formats/datamodel-fresh.md)); every step goes a part at a time and the rows read are said everywhere, the browser included. It can be given another database. One thing remains.
- **Why it matters.** Moving a report from a test server to the real one is an everyday gesture, and a file refreshed with many rows must open in Desktop.
- **Left.**
  - **In Power BI Desktop**: a table of 20 million rows made by `bicraft-cli refresh` (a build of that size opens, and refreshes up to 1.2 million rows do).
  - **In Power BI Desktop** too: a file given another database here (below) opens, refreshes, and what becomes of the annotation.
- **Done (2027-01-01, lot `saves-and-projects`).** `sources.rebase` and `env.apply` give a PBIX with rows another database, a new parameter, or a table of several partitions another place: each table keeps its rows (`rows_kept`), said to be older than the model in the session, in the file, in a project made from it and after undo and redo past the save, until a refresh (`crates/model/src/rows_kept.rs`, annotation `BIcraft_RowsKept`, [the rule](formats/data-sources.md#bicraft-data-snapshot-bicraft_datastore)). The warnings of both commands, lost once the edit was made, are given. Tests: `a_pbix_with_rows_moves_to_another_server`, `a_pbix_with_data_takes_another_server_and_keeps_its_rows`.
- **Kept.** The coded columns of a table stay in memory until they are written, and one that does not fit is refused: G506.
- **Priority.** P2: what is refused is told, with a way round.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g50-pbix-refresh-from-local-sources-m1118--done-opened-in-desktop-up-to-10-m-rows-a-table).

### G53. Export to PDF and of a visual's data (M11.21) — done, PDF/UA and PDF/A checked by veraPDF on synthetic files

- **What.** `visual.export_data` with `kind: "underlying"` groups what it reads: a row for each distinct combination of the exported columns, since a model has no row key (`flatten` and `export_rows`, `crates/engine/src/preview.rs`; [the rules](formats/export-data.md)).
- **Why it matters.** Two sales equal in every visible column are one line in the file: its sum is lower than the visual's.
- **Done (2027-01-01, branch `claude/figures-right-again`).** It is said: the answer has a warning with how many rows are behind the visual and how many were left (`rows_behind`; a sentence without the number where the rows cannot be counted), and the Export data window shows a line before the file is written
  (`rows_exported`, `crates/engine/src/preview_records.rs`; `an_underlying_export_says_how_many_rows_it_wrote_once`).
- **Left.** In the Power BI service, which alone exports underlying data: a table of two equal rows, a card of their sum, *Export data*, *Underlying data*. One row in the file: the warning is enough. Two: each is to be written, when all the columns added come from one table. The same workbook tells the words of its Applied filters row. It is also point 10 of G1042.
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

- **What.** See records lists the rows behind a figure, under its filters. What Desktop shows was not seen for three questions.
- **Why it matters.** The rows shown can then be others than Desktop's.
- **Done (2027-01-01, branch `claude/figures-right-again`).** A condition on a measure that reads a column the records' table does not reach, or on a visual grouped by such columns, is applied as the visual applies it: to the point clicked, whose rows are then listed, and no more named in `not_applied`
  (`RecordScope::clicked`, `crates/engine/src/preview_records.rs`; `a_measure_condition_over_a_column_out_of_reach_applies_to_the_points`, `a_measure_filter_is_that_of_the_point_clicked`).
- **Left, for Desktop**: the rows it shows for a filter over two tables without a relationship; for a card whose measure filter fails (none here); whether the rows of a detail rows expression follow the visual's filters (they do here).
- **Where.** `crates/engine/src/preview_records.rs`, `see_records.rs`.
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
    no pointer, so they draw the default and disabled states only; an icon's placement above, below or custom, its size and margins are drawn since 2027-01-01; a fill image is not cut to a tile shape (both are written since 2027-01-01 by
    `image.set {part, state}`, Format pane › Fill or Icon › Image); the fx `expr`, the 45 % dim, the effect defaults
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
  - Images: BMP is read since 2027-01-01; WebP is stored with a warning (Desktop's dialog does not offer it);
    the browser takes images from the workspace's files (no upload from the page itself).
  - Desktop's insertion positions are not reproduced (new items are centred on the page).
- **Effort.** S–M for what is left (lots 8 and 10, on which it waited, landed).

### G55. Bookmarks and Sync slicers panes (M11.24, M11.25) — done, button effects and a drilled matrix unchecked

- **What.** Bookmarks, navigators and groups of slicers work in the editor and for readers ([pbir.md](formats/pbir.md), *Bookmarks*). Some of their stored shapes come from the published schema, not from a file Desktop saved.
- **Why it matters.** A bookmark made in one program is to give the same page in the other.
- **Left.**
  1. *For Desktop*: a matrix drilled into one member; a slicer with nothing selected (`remove` of `general.filter`, inferred); focus mode and spotlight (`singleVisual.display.mode`); a slicer that joins a group with Fields on, which BIcraft aligns at the next change only (`slicer_sync.rs`).
  2. *For Desktop*: whether its bookmark holds a slicer's own search (`selfFilter` in `objects.merge.general`), as BIcraft's does since 2027-01-01.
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

### G67. Power Query editor left (2026-11-18)

- **What.** The Power Query editor has every window, and each was tried on tables drawn at random and read back by its gear (`every_window_is_tried_on_tables_drawn_at_random_and_read_back`). A few things are to be seen in Power BI Desktop.
- **Why it matters.** Somebody who prepares data goes to the M text for what a window does not offer.
- **Done (2027-01-01, lot `first-hour-again`).** A conditional column gives another column, or compares with one (`Operand` in `crates/data/src/m/transform_more.rs`, `{column}` in `query.apply_step`), and its gear reads it back. M has the colours of DAX in the formula bar and the Advanced editor, and the step under the cursor is marked wherever the text names it (`bicraft_mlang::pieces`).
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
- **Done (2027-01-01, lot `server-and-sign-in`).** A service's own sign-in to Microsoft Entra, for refreshes nobody attends: `source.sign_in {flow: "service"}` with a secret or a certificate that the program's environment gives (`crates/auth/src/service.rs`; [sign-in.md](dev/sign-in.md)), signed in again when its token ends. Tried with the provider of the tests only; a real tenant is in G21.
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
  - **An amount past 900 billion** loses its last decimal, in the calculation and in the measure beside it: a visual's cells are JSON numbers, doubles (`number_of`): 900,719,925,474.0993 is shown …0992. To do: send the digits of such an amount, as is done for whole numbers past 2^53.
- **Done (2027-01-01).** `LOOKUP`, `LOOKUPWITHTOTALS`, and `MIN`, `MAX` and `COUNTA` over any wide window, in visuals of 100,000 rows.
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
- **Done (2027-01-01, branch `claude/judged-from-outside`): the older HTML page looked at in Chromium**, on a light, a dark and a high-contrast system and under a system's own colours. Corrected: the counts on the tabs
  could not be read there (white on amber, 1.8:1 to 3.4:1; under the system's colours not at all), nor the line under the page in high contrast, nor "Export" and "Cancel" in the dark theme; menus and tooltips
  were white in high contrast. No text outside the charts is under 4.5:1 now (`the_html_page_reads_in_every_contrast`, seen failing on the page as it was).
  A Linux portal of the first version of the interface, which has no `ReadOne`, tells its contrast too (`a_portal_tells_its_contrast`, over a bus of the test's own).
- **Left, for Power BI Desktop.** The built-in themes, a visual without a background on a dark page under a light theme (that its texts keep the theme's colours is read from the documentation), and the high-contrast
  palette, which is BIcraft's own mapping of colours.
- **Left, for a Linux desktop.** The setting changed in GNOME or KDE while the app runs, with the desktop's own portal.
- **Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)**: `report.print {high_contrast}` and a box in the Print window print in high contrast.
- **Effort.** S.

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
- **Done (2027-01-01, lot `first-hour-again`).** Where a Linux desktop has no file dialog (no portal, no `zenity`), the window says so and asks for the path, for every file it opens, saves or chooses but pictures and macros (`crates/ui/src/typed_path.rs`). To try on such a desktop.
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
- **Done (2027-01-01, branch `claude/map-and-identity`): small towns, postal codes, the served page.** 55,023 towns of more
  than 5,000 people and the postal codes of 23 countries, GeoNames' (CC BY 4.0;
  [maps.md](formats/maps.md#smaller-towns-and-postal-codes)), on the native maps and BIcraft Map, credited on the map;
  a small town neither takes a department's name nor is put elsewhere without a word. The HTML page of a workspace of
  `bicraft-cli serve` has the pictures of its maps and of BIcraft's visuals, each view its own.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** The heat map of a map and of an Azure map, and an Azure map's clusters, are drawn ([maps.md](formats/maps.md#heat-map-and-clusters)): `a_map_draws_its_heat_map`, `an_azure_map_gathers_its_bubbles`. Their look was not compared with Desktop.
- **Left.** Towns under 5,000 people and the postal codes of other countries need Latitude and Longitude. An address is not placed. Region names are as Natural Earth
  has them, some out of date or misspelt. A map stored without a key matches any property. Not
  opened in Desktop: a map of a country's regions, a keyed map. The detail stops at 1:50m (no streets, no 1:10m coasts). A custom
  map in a legacy-layout PBIX is refused on save: the legacy item type code of `ShapeMap` is not
  observed. The shading Colors › Color saturation sets (what Desktop writes, how it shades) is
  not drawn. Map and filled map were not compared with Desktop, whose option for them is off. Waits for the owner: whether to turn that option on
  once, with invented towns, as it sends the places to Bing. Data labels on maps are BIcraft's
  reading; the other zoom options, and an Azure map's styles, are kept but not drawn.
- **Decided by the maintainers on 2026-12-31.** Maps are drawn without the network: no online tiles, no map
  read from a web address, as [maps.md](formats/maps.md) explains (no place sent anywhere, no key, the same
  drawing in every output). Desktop's built-in shape maps (USA, Canada, …) are Microsoft's map data and are
  not bundled.
- **Effort.** M (a Desktop check of the property shape and the legacy code with the
  packaging oracle); L (geocoding would need the online service: out of scope offline).

### G99. Gantt visual (2026-11-20)

- **What.** BIcraft draws Power BI's Gantt chart with its own sizes ([gantt.md](formats/gantt.md)).
- **Why it matters.** A plan that reads otherwise in Desktop, and a collapse that is not saved.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** Lines between years, the bare name of a summed column and its numbers at the left are drawn (`years_are_parted_and_a_summed_column_keeps_its_name`).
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
  - **Org chart and Marimekko** in the editing view (from [G109](history/gaps-done.md#g109-chart-pack-part-b-left-2026-11-23-closed-2027-01-01)): the pictures, a photo turned as its camera was held, a tree that is moved.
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
  - **Seen in Power BI Desktop (2.161.851.0, 2027-01-01)**, `theme.set_colors` with the background `#1F1F1F`, a column chart:
    - without a base theme: page and ground of the visual white, title grey, bars `#01B8AA` (the classic colours), light gridlines. Ours: page and ground dark, bars `#118DFF`, light gridlines;
    - over Fluent 2: page `#F7F7F7`, ground white, border and gridlines light, labels grey. Ours: the same page and ground, but border, gridlines and labels dark.
    In both, the filter pane alone takes the dark ground, its texts dark on it.
    Left: `crates/render/src/lib.rs` and `crates/engine/src/theme.rs` follow it.
  - BIcraft's visuals with Windows' animations off: nothing moves, nothing is missing.
- **Kept.** BIcraft's night colours follow the theme's background, not a ground set on one page.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g114-bicrafts-look-left-2026-11-24).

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
- **Left.** High contrast in Desktop is in [G105](#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23). 36
  small multiples in view at most, the others scroll;
  the bullet draws no tick per threshold; the sparkline has no target line and shows only the
  latest 60 dots; four bands at most; the thresholds are absolute values, not percentages of the
  target; number formats as for G117.
- **Done (2027-01-01, branch `claude/our-charts-finished`).** `gauge.sameScale` (Same scale in all small multiples, off by default): every arc and bullet has the ends of the widest scale, and the lines of the Zone style share their heights. The multiples out of view
  count, so the scale stays while they scroll. Tests: `the_multiples_share_one_scale_when_asked`, two golden cases.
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
    smoke test's window check runs at the next release. Waits for a change of the workflows: the comment of its step in `tests.yml` still
    describes the test before ("the event loop woken for 10 s" is "the main loop run again inside the dialog, a hundred times").
  - The desktop app has not run on a Mac by hand: its window, its menu bar (winit's
    default app menu), the file dialogs, drag and drop, HiDPI and the control channel are
    unverified.
  - Not signed with an Apple Developer ID nor notarized (no Apple developer account): Gatekeeper
    blocks the first run until the user allows it ([install.md](install.md)).
  - `BIcraft.app` ([releasing.md](dev/releasing.md#what-is-inside)), made on 2027-01-01 and looked at on Linux only: Finder, the Dock, Launchpad, its signature without a name (`codesign --sign -`) and the first start of a download. The smoke
    test of the release starts it on GitHub's Macs.
  - A report double-clicked in Finder is not opened by BIcraft, which declares no file type: macOS gives the file by an event (`application:openURLs:`) that winit 0.30 leaves to a delegate of the program's own, and that takes `unsafe` code, which this repository
    forbids. To do when winit gives the event, or when the owner allows one module. No Homebrew formula.
  - Nobody has looked at the macOS labels (`⇧⌘P`) on a Mac.
  - "Increase contrast" is read since 2027-01-01 (`contrast.rs`): compiled for macOS, not seen on a Mac.
- **On purpose.** The desktop app needs macOS 11 and does not start on 10.12 to 10.15, as
  [install.md](install.md) and the README say: it would need `UniformTypeIdentifiers` linked weakly and the
  dialogs' older calls there.
- **Effort.** M (most of it needs a Mac or an Apple developer account).

### G146. Renderer limits from the report templates (2026-12-03)

- **What.** Power BI's own visuals as BIcraft draws them, beside Desktop's drawing of the same synthetic reports. The values are the same; what differs is place and size. What was measured and followed is in [render.md](dev/render.md) and [chart-labels.md](formats/chart-labels.md).
- **Why it matters.** A page laid out in BIcraft should look the same in Desktop.
- **Done (2027-01-01, lot `first-hour-again`).** *Sort (n)* over a table opens its sort menu, and *Filter (n)* the Filters pane on it, in the app and in a browser.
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
- **Done (2027-01-01, lot `installed-everywhere`).** What stops the app before its window is shown in a box when nobody reads standard error
  ([interface.md](dev/interface.md#linux-and-the-appimage)): seen under Xvfb with the program of the archive, a library missing, and `zenity`; `kdialog`, the notification, Windows' and macOS' own boxes were not seen. `cargo xtask dist --updates` writes the update information and the `.zsync` file
  ([releasing.md](dev/releasing.md#updates-of-the-appimage)), read by the public `zsync` client.
- **Left.** Not run by a person in a full Linux desktop session.
  The runtime links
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
  2. The reports the templates make (pages, labels, texts of measures, lists of data) are in English and French: in the five others a template is made in English (`crates/templates/templates/`, `crates/ui/src/template_gallery.rs`). Counted on 2027-01-01: some 9,200 texts a language, 280,000 characters, half of them names of data in `sales-pipeline`;
     they must also fit their boxes in the fonts the pages name. To begin with the showcase templates, a language at a time. About a day a language. L.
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

- **What.** CSV, JSON, Excel, whole tables of database files and statements over them fill packed columns. What is left is a file that changes while it is read.
- **Why it matters.** A load of a SQLite file that another program writes to at that moment fails, and has to be tried again.
- **Done (2027-01-02).** Joins, windows, whole sorts, `DISTINCT` and set operators of a statement over a SQLite or DuckDB file hold their rows by column, and a join's rows are made one after the other ([how](formats/local-sql.md#evaluation-and-limits)); `IN` a subquery looks its value up.
  - Measured before and after, 4 cores, the best of three runs, the same rows and the same order in each: **A**, SQLite, 500,000 rows of numbers and days with a table of 5,000 products; **B**, SQLite, 200,000 rows of long texts, NULLs and mixed kinds with a table as long; **C**, DuckDB, 400,000 rows of decimals and dates with a table of 2,000.

    | | A | B | C |
    |---|---|---|---|
    | joined and grouped | 0.77 → 0.26 s, 609 → 39 MB | 0.80 → 0.29 s, 358 → 72 MB | 0.60 → 0.30 s, 485 → 101 MB |
    | joined, every row | 0.77 → 0.36 s, 609 → 85 MB | 0.80 → 0.44 s, 358 → 133 MB | 0.62 → 0.38 s, 486 → 120 MB |
    | `DISTINCT` | 0.80 → 0.40 s, 245 → 71 MB | 0.32 → 0.18 s, 132 → 91 MB | 0.43 → 0.29 s, 167 → 101 MB |
    | sorted whole | 0.64 → 0.26 s, 191 → 75 MB | 0.54 → 0.36 s, 182 → 113 MB | 0.72 → 0.34 s, 199 → 107 MB |
    | window function | 1.34 → 0.68 s, 416 → 102 MB | 0.66 → 0.41 s, 200 → 131 MB | 0.96 → 0.52 s, 317 → 129 MB |
    | `IN` a subquery | 1.65 → 0.20 s | 5.30 → 0.11 s (3,000 rows) | 2.66 → 0.22 s |
    | a group | 0.44 → 0.29 s, 38 → 36 MB | 0.18 → 0.13 s, 52 → 50 MB | 0.44 → 0.33 s, 137 → 133 MB |
    | first rows of a sort | 0.45 → 0.22 s, 36 → 37 MB | 0.16 → 0.14 s, 50 → 54 MB | 0.30 → 0.20 s, 103 → 100 MB |

    Level: a recursion of 100,000 turns, 0.14 and 0.13 s; a correlated subquery, 0.33 and 0.25.
  - Guarded by `drawn_sorts_windows_and_different_rows_are_sqlites`, `joins_and_limits_cost_their_rows`, `what_is_held_comes_out_the_same` and `what_a_sort_begins_with_is_the_order_of_the_values`.
  - Looked at for the same: the set operators, the recursive `WITH`, the generated columns of both files and the groups now hold their rows by the same store. A correlated subquery is still run for each row.
- **Done (2027-01-01).**
  - A group, a limit and a sort with a limit read their one table as they go; a join by an equality looks its rows up ([how](formats/local-sql.md#evaluation-and-limits)). A SQLite table of 500,000 rows, before and after, 4 cores beside a build: grouped by a text of 200,000 values 1.6 and 1.2 s, 545 and 194 MB; by 5,000 numbers 0.7 and 0.35 s, 403 and 37 MB; its first 100 rows 0.8 and 0.01 s; the 100 largest 1.0 and 0.45 s; joined with 5,000 rows and grouped, refused after 86 s ("more than 500000000 steps") and 1.2 s, 633 MB. The choice made: rows one at a time rather than columns, for the answers stay those of one evaluator.
  - The pages of a file over 32 MiB are read from the disk ([how](formats/sqlite.md#reading-from-the-disk)): 10,000 rows of a file of 1.5 GB took 0.7 s and 1,477 MB, and take 0.01 s and 12 MB.
  - Guarded by `joins_and_limits_cost_their_rows`, `drawn_joins_groups_and_limits_are_sqlites`, `a_table_of_a_database_larger_than_the_memory_loads`, `a_file_on_the_disk_gives_what_it_gives_in_memory`.
- **Left.**
  - A file written to while it is read from the disk is an error to try again; SQLite's own readers take a lock instead. Seen in the code. S.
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
- **Done (2027-01-01, branch `claude/our-charts-finished`).** A stretch of a line under a colour rule is thicker, the side beyond each threshold has a hatching, the Waterfall+'s steps are hatched by category or by the side of the rule's value, and in Power BI
  a point the selection leaves out is a dashed outline (`rules_thresholds_and_categories_are_told_without_colour`, `a_rule_and_a_dimmed_point_are_told_without_colour`).
- **Left.**
  - High contrast in Power BI Desktop, whose visual host reads the Windows setting, is asked for in [G105](#g105-bicrafts-own-visuals-one-look-at-all-of-them-in-desktop-2026-11-23), for all the visuals.
    Not tried by a reader who uses high contrast.
  - Series past the sixth line or the eighth fill repeat a pattern, wider.
  - In the renderer's own charts, points repeat their shape from the ninth series and bars their
    hatching from the seventeenth; colours on a gradient look alike; at 50 % a legend's swatch is about
    6 px wide, where a hatching is hard to read; the Gantt chart, the decomposition tree and the key
    influencers take no hatching (their colours name no series).
  - In a combo chart a line may cross a column's label, in high contrast as outside it.
- **Where.** `visual_runtime/contrast.ts`, `paint.ts`, `crates/render/src/inks.rs`.
- **Effort.** S.

### G463. The report templates in high contrast, another theme and right to left (2026-12-23)

- **What.** In the fourteen first templates the ground and the cards are a picture of the page, and labels are text boxes with their own colours and places. They are right as they are, and in high contrast.
- **Why it matters.** Under a dark theme, white cards on a dark page.
- **Done (2027-01-01, branch `claude/figures-right-again`).** Turned from right to left (`page.set_direction`), the heat map of `care` and the risk grid of `project-portfolio` stay from left to right, under the headings beside them, which are texts of the page (`a_grid_stays_under_its_headings_from_right_to_left`).
  The titles and legends that lie on one another then (Cash flow p. 2, Charity p. 2, Energy p. 2, Plant p. 1, Support) are look only.
- **Left.**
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
  left ([the table](history/fuzzing.md#campaign-results)). The best-practice rules that compare pairs read a collection once.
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
  ([G560](history/gaps-done.md#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24-closed-2027-01-01) has what they left). The two
  failures seen on 2026-12-23:
  - `AVERAGEX` of one constant came out as -0.1, -0.09999999999999999 or -0.10000000000000002 by how its rows
    were added up, so `TOPN` and `RANKX` told products that tie apart, and not alike on every path. An average
    is now never past the least or the greatest value averaged (`Bounds` in `preview_eval.rs`).
  - A visual stopped at the preview's five seconds, a time that depends on the machine. `without_time_budget`
    now lifts that limit for visuals as for queries: the count of rows visited is what stops a comparison.
  - (2026-12-24, branch `claude/merge-speed-lots`) The average of a constant written out is that constant without
    adding it up (`iterator` in `crates/engine/src/preview_eval.rs`; test `a_constants_average_is_the_constant`). Undone on 2026-12-28: an average is the exact sum by the count, as Desktop has it ([G560](history/gaps-done.md#g560-averages-of-equal-decimal-numbers-that-do-not-tie-2026-12-24-closed-2027-01-01)).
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
    *Looked at again on 2027-01-01, not done*: with the former evaluator gone the evaluator and its store are 161,000 lines without the tests, and name `preview` 739 times and 29 other modules of the engine some 150
    times. The cut is several days' work that touches every file the other lots hold; it is to be done alone, when none of them runs.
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
- **Done.** In Power BI the lines of Line / Area+ and of the Spec visual are read from anywhere in their plot, with the line and the dots (`lines_are_read_from_anywhere_in_their_plot_in_power_bi`,
  the packaged visuals under Node). Line / Area+ past 3,000 points and the Spec visual's lines are read the same way in BIcraft (`a_line_of_thousands_of_points_is_read_between_them`,
  `a_specs_lines_are_read_from_anywhere_in_their_plot`). In high contrast the tooltip is white on black and its dots have the lines' colours (`a_tooltip_over_a_high_contrast_page_has_its_colours`).
- **Left, without Desktop.**
  - Not run on a touch screen: a tap goes through the same lookup as the pointer.
  - In Power BI, a thin mark of BIcraft's other visuals is read on the mark, not from 5 px beside it.
- **Where.** `crates/render/src/hover.rs`, `charts.rs` (`line_chart`), `chart_pack/linearea.rs`
  (`stops`); `crates/ui/src/data_tip.rs`, `app.rs` (`page_input`), `point_keys.rs`;
  `crates/view/src/page.html` (`ixRead`).

### G440. Tables read from PDF files: what is left (2026-12-23)

- **What.** `Pdf.Tables` and Get data's PDF entry ([pdf.md](formats/pdf.md)). Of 300 tables drawn at random, 281 come out cell for cell. What cannot be read is an error on its page.
- **Why it matters.** Many figures are published in PDF files only.
- **Done (2027-01-01).** Arabic and Hebrew text is in the order it is read in, with its numbers and Latin names, and its joined forms are plain letters ([the rules](formats/pdf.md#text-from-right-to-left)).
- **Done (2027-01-01), fonts.** A TrueType font without an encoding, and a composite one without `ToUnicode`, are read by the tables of their program; the predefined CMaps of Chinese, Japanese and Korean by their character set; a CMap built on another with it ([the rules](formats/pdf.md#what-is-read)). Seen on files of ReportLab in the four scripts and on two subsets of free fonts.
- **Left, in BIcraft.**
  - **Japanese, Chinese or Korean text by CID alone** (`Identity-H`, a character collection of Adobe's such as Adobe-Japan1, no `ToUnicode`, glyphs without names): it takes Adobe's table of the characters of each CID, BSD-3-Clause, some hundreds of KB in the program. Recommended only when such a file is met: a file's own tables are enough for those seen. S, the owner's choice.
  - Text written vertically, small capitals of `MacExpertEncoding`, `CNS-EUC` and `KSC-Johab`: refused with the reason. None was met.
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

### G442. DAX functions still refused (2026-12-23)

- **What.** 439 of the 472 functions of the catalogue are evaluated; a test calls every one and holds [the list of the refused](formats/dax-functions.md#functions-refused) (`every_catalogued_function_is_evaluated_or_listed_as_refused`). Most of those that stay need the service or another engine's storage, and stay refused. What follows could be answered once seen in Desktop's DAX query view.
- **Why it matters.** The first list gives a figure today that nobody compared; the others are refused in words.
- **Left: figures given, never compared.** `COLUMNSTATISTICS()` of a column with blanks; the codes of the `INFO.*` of `preview_eval_metadata.rs`. `YIELD`: 0.06500000688075 here and 0.06500000688073 there, 4 × 10⁻¹³ of its size apart, left.
- **Left: refused, a likely value there.**
  - `INFO.CALCDEPENDENCY`, `INFO.DEPENDENCIES`: the words of `OBJECT_TYPE`, whether relationships, roles and hidden columns are listed, whether what a measure's measure reads is. BIcraft's lineage has the rest. Ask over a measure that names a measure, a calculated column and table, a relationship, a role.
  - `APART` in `crates/engine/src/preview_eval_catalog_tests.rs`: a measure in place of the column of `MAXA`, `MINA`, `AVERAGEA`, `MEDIAN`, `PERCENTILE.INC`; `FIRSTNONBLANK` and `LASTNONBLANK` of a table of several columns; `SELECTEDMEASURE()` outside an item; two forms of `TOPNSKIP`; a table as the last day of `OPENINGBALANCEYEAR`; `TOJSON` of dates, decimals, logical values and blanks; `TOCSV` of a fixed decimal number, a moment of the day, a text on several lines, and of dates and decimals in another culture.
  - `USERCULTURE` in a role, a calculated table or column.
- **Left: refused, a rule to learn.** `EARLIER` and `EARLIEST` over several row contexts; `PATH` with an identifier on two rows, or a parent a filter hides; securities at the last day of a short month, actual day counts, `ODDFPRICE` with a long first coupon, `ACCRINT` with `calc_method` FALSE; `T.DIST.2T`, `T.DIST.RT`, `T.INV` and `T.INV.2T` of 2.5 degrees (`T.DIST` takes them for 3); `BETA.DIST(1, 1, 1, FALSE())` and `BETA.DIST(0, 1, 3, FALSE())`; `LINESTX` over a blank, `LINEST` over a blank x; the last periods of `AMORDEGRC`.
- **Where.** `crates/engine/src/preview_eval_{finance,bonds,stats,linest,outer,described,metadata}.rs`.
- **Done 2027-01-01** (lot `as-desktop-answers`; Desktop 2.161.851.0). The twelve questions that were not as ours are followed, but for the last digits of `YIELD`, and are cases of `tests/documented/desktop.json`; `LINEST` takes a blank y for 0. `INFO.CALCDEPENDENCY()` answers there, and lists the active relationships (`ACTIVE_RELATIONSHIP`, with the key columns as `CALC_COLUMN`): still refused here.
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
  - The three files were not opened in Power BI Desktop.
- **Done (2027-01-01): tried by another, smaller model**, from the tools' descriptions alone, its files then read again apart. The sales report of four pages from CSV files: 31 calls, 2 refused (`Date[Year]` without quotes, and the
  message says what to write), and the total of the CSV. A model of a hundred tables with a relationship on the wrong column, a measure, a name, a page: 17 calls, none refused, the relationship found and corrected.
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
- **Done (2027-01-01, branch `claude/judged-from-outside`).** The examples of a server run: `bicraft-cli serve …` on free ports of the computer, the `curl` lines that follow with a reader's token, and what a line says it
  answers is compared (`xtask/src/doc_commands/server.rs`). Seven faults found on the way are corrected (four commands in no page, three files the examples name).
- **Left, in the check.** `nightly.yml` runs it on Linux since 2027-01-01. Not run, for what they need: two servers with a certificate, two with an identity provider,
  one over files of the machine, two calls to a server on the network, the two of the app's window, two that name files of the reader and two of a database. Run on Linux only.
- **Effort.** S. **Priority.** P3.

### G432. Several controllers and read replicas, away from a one-node test cluster (2026-12-23)

- **What.** Two controllers with one leader, read replicas and logins kept across restarts were tried on three nodes of kind, a node lost and a shared volume included ([kubernetes.md](dev/kubernetes.md#validation)).
- **Why it matters.** Without an enforced `NetworkPolicy`, any pod could reach a workspace's pod, which then trusts a range of addresses.
- **Left.**
  - `cargo xtask deploy controller-smoke` where policies hold: its two checks (a pod cannot reach the workspace, even with a forged identity) were only warnings so far. The workflow `.github/workflows/kubernetes.yml` runs it; Actions did not start a job on the private repository.
  - A managed cluster: a cloud's own volumes, under the rule that keeps a workspace's pods on one node and shared by several (`ReadWriteMany` was a folder the nodes share, not a network file system); logins through an idle stop; a take-over after a node is removed.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g432-several-controllers-and-read-replicas-away-from-a-one-node-test-cluster-2026-12-23).

### G435. Sign-in not checked with a cloud identity provider (2026-12-23)

- **What.** Sign-in is checked with Keycloak, Dex and oauth2-proxy ([auth.md](dev/auth.md#checked-against-real-providers)). A server with `--viewer-logins-dir` keeps the sessions a provider ended and shares them; the controller's gateway keeps them in a Secret of the cluster.
- **Why it matters.** Each provider says groups, audiences and sign-outs in its own way.
- **Left.**
  - **With an account**: Microsoft Entra ID, Okta, Auth0, Google, by the setups of [identity-providers.md](server/identity-providers.md): sign-in, groups to roles, audience, sign-out; an opaque access token if one gives them.
- **Done (2027-01-01, lot `server-and-sign-in`).** The gateway reads the sessions ended from a Secret of its own before it lets anybody in, and writes each one there (`--sign-outs NAME`, `crates/controller/src/signouts.rs`); the chart makes that Secret with sign-in by OpenID Connect, and the right to read and write that one alone. A restart was played with a cluster of ours, not with Keycloak. A page already open lasts up to an hour, as before.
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
- **Why it matters.** People rename the folders of a PBIR report to read them; the colleague's change to that page has to follow.
- **Done (2027-01-01, lot `saves-and-projects`).** A page and a visual are matched by the `name` in their file, whatever their folder is called on each side, and keep the new folder, two that exchanged their names too (`folders_followed`, `crates/engine/src/merge_project.rs`). Two pages of one name, or two that would share a folder, are merged by folder as before. Test: `folders_renamed_by_hand_are_followed`.
- **Left.**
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

### G530. Text files: a code read as a number, fixed-width files, the files of statistics offices (2026-12-24)

- **What.** Text files as people and public offices write them are read, or remarked when a value may mean something else ([the rules](formats/data-sources.md#text-files-of-other-countries-g530-2026-12-24), [the page for people](guide/files.md)). 240 files drawn at random: each right or told; 333 public files agree with other readers. This row also holds what was left of G578 and G632.
- **Why it matters.** A CSV is the first thing most people load, and a value read wrong without a word is found too late.
- **Done (2027-01-01).** A code such as `00123` read as a number by a type step is told by every load, with its column and the code, whichever row it is in (`note_zeros`, `crates/data/src/stamp.rs`; text, JSON and Parquet files, databases, pages, and what the evaluator converts).
- **Done (2027-01-01), fixed width past 256 MiB.** `Csv.Document` with places as `Delimiter` is read in pieces (`eval/stream.rs`), and so is a text file in any code page of one byte a character (Windows-1250, 850…), which was held whole with commas too. Guarded by `a_file_of_fixed_width_is_read_in_pieces`.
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
  - Firefox and WebKitGTK are in no workflow: to be added to `browser.yml` in a change of the workflows alone. Chromium's job is written and has not run yet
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
- **Why it matters.** A title half in Arabic, half in English reads as a fault.
- **Left.**
  - **Words.** BIcraft writes `by`, `and`, `Total`, `All`, `Increase` in nine languages (`SUPPORTED_LANGUAGES`, `crates/engine/src/ui_lang.rs`), in English elsewhere, so that an automatic title mixes two: `إجمالي المبيعات by المدينة`. The same words name what a PDF tells a screen reader (marked there as English), and the towns of a map.
    Some 200 phrases a language, by a translator, Arabic and Hebrew first.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g517-a-day-of-work-in-arabic-what-is-left-2026-12-24).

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
  - Done since (2027-01-01, lot `installed-everywhere`): glibc 2.34. `dist` has the programs take `hypot` and `hypotf` in the version every glibc has ([releasing.md](dev/releasing.md#binary-sizes-and-portability)); built on Ubuntu 22.04 with `dist`, both programs and `install.sh` run on Rocky Linux 9, a picture of the window included, where
    the program without it was refused (`GLIBC_2.35` not found). The window itself was not opened there.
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
- **Done (2027-01-01).**
  - **MySQL and MariaDB**: a date with a zero month or day (`2020-00-10`) is a null in every folded filter, group, count, extreme and sort: `TO_DAYS(c) >= 366` is asked, not `c >= DATE '0001-01-01'`. It costs the index where the order or the extreme was read from it: over a million rows the first ten by an indexed date take 0.13 s and the last date 0.11 s, next to nothing before; a filter on a range of dates keeps its index (0.036 s). A server whose modes forbid such dates pays it too: a `NO_ZERO_DATE` read at the sign-in says nothing of rows written before. Recommended as it is.
  - **PostgreSQL**: the columns of a statement of the user's own are looked up by their collation, where the database has one that finds unlike texts equal; those are grouped, joined and compared as the texts they are. One statement more the first time, only for a statement that gives a text.
  - **ClickHouse**: a list of decimals, or of whole numbers beside decimals, and a comparison with a whole number past the type, are answered (code 69 before); the two zeros are one value in a group, a list and a join, and the smallest value is not `NaN`. Comparing in 256 bits takes 0.19 s for 0.05 s over 50 million rows.
  - The test of the editor's windows compares large averages in proportion to them.
- **Left, not reached.** Oracle and Exasol: free images whose vendors' terms the owner has to accept (`oracle.sh` and `exasol.sh` are ready). Snowflake, Databricks, BigQuery, Redshift, Azure SQL, SAP HANA: an account. Compare first the order of `NaN`, sums past 64 bits and the types of a union's columns, by `testsupport/folding.rs`.
- **In Desktop.** Whether a folded `Table.Group` gives its aggregates the type `any`, as here, or the source's.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g482-folded-queries-whose-source-still-answers-otherwise-than-its-rows-2026-12-24).

### G571. Time functions: what only Desktop can settle (2026-12-24)

- **What.** The time functions follow the reference over odd calendars (fiscal, ISO weeks, 52 and 53 weeks, days missing), imported and over a live source ([the readings](formats/dax-functions.md#odd-calendars)). Where the pages leave a doubt, a reading was taken.
- **Why it matters.** Each reading that Desktop does not share is a wrong figure on that kind of calendar.
- **Left, for Desktop**, on the models of `crates/engine/tests/odd_calendars/expected.json`:
  - `DATEADD` over dates with times;
  - `OPENINGBALANCEMONTH` when the table lacks the last day of the month before;
  - `"2/29"` with a sale on a day of January: read as February 1 here, as Desktop's 136 says at least; `"3/6"` and `"Jun 30"` on an English Windows;
  - `FIRSTNONBLANK` over a date table that only an inactive relationship leaves dates out of.
- **Answered (Desktop 2.161.851.0, 2026-12-28).** Last year over days that do not follow each other is refused, and so it is here; February 28 a month back and a year that ends on 2/28 are as ours.
- **Where.** `time_intelligence`, `shift_blocks` in `crates/engine/src/preview_eval.rs`; `year_end_text` in `preview_eval_math.rs`.
- **Done 2027-01-01** (lot `as-desktop-answers`; Desktop 2.161.851.0). A start with a time was as ours. `"2/29"` is followed, and a month's name in another language than the culture's is refused. `"3/6"` (176.5, the 3rd of June) and `"Jun 30"` (refused) were asked of a French Windows, on a model in `en-US`: ours are the same on a model in `fr-FR`, and that of a reader in English on this one ([the readings](formats/dax-functions.md#odd-calendars)).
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
- **Compared since 2027-01-01** (branch `claude/judged-from-outside`): slicers of two levels, clicks on a cell or a header of a matrix, in a small multiple, an opened chart, a pie or a treemap, charts drilled and
  expanded, pies and treemaps with details, waterfalls with a breakdown, KPIs, gauges, and every kind read under one or two roles. 4,404 new pages of five seeds, no wrong figure; 153 of them are stored, and the test runs 483.
  DirectQuery is judged by [G1006](history/gaps-done.md#g1006-answers-judged-by-engines-that-share-nothing-with-ours-2026-12-28-closed-2027-01-01). The older HTML page is not compared: it leaves in 0.17.0.
- **Effort.** One Desktop session, for the questions above.

### G584. Every DAX function at its edges: what only Desktop can settle (2026-12-24)

- **What.** 13,325 calls of 343 functions with blanks, zeros, extreme numbers, old dates, ties and empty groups are compared with the public pages ([how](dev/dax-oracle.md#every-function-at-its-edges)). 815 are settled by no page, nor by an answer of Desktop: the corpus (`crates/engine/tests/dax_edges/cases.json`, the cases `{"?": reason}`) only asks that every way gives one answer.
- **Why it matters.** Some are in ordinary reports: a maximum over an empty group, a rounding at the last digit.
- **Left, in the DAX query view** ([all of them, and what BIcraft gives](formats/dax-functions.md#every-function-at-its-edges)). First the neighbours of what was answered:
  - `REPT("a", 1.7)`, `REPLACE("abcd", 1.7, 1.7, "x")`, `SUBSTITUTE("aaa", "a", "b", 1.7)`, `FIND("a", "aaa", 1.7)`, `TOPN(1.7, …)`, `INDEX(1.7, …)`: a whole number asked for is rounded by `LEFT`, `RIGHT` and `MID`, cut by these here. `LEFT("abcd", 2.5)`: 3 here, 2 if a half goes to the even number;
  - `MEDIANX({BLANK()}, [Value])` (a blank here), `PERCENTILEX.INC({1, BLANK(), 4}, [Value], 0.5)` (blanks left out here); `ACOTH(BLANK())`;
  - `DAY(-0.25)`, `FORMAT(-0.25, "hh:nn")`, `HOUR(dt"1899-12-29T06:00:00")`;
  - a fraction of a second of more than three digits in a date literal, and whether it is kept in the value.
- **Known.** Nine edges asked of Desktop 2.161.851.0 on 2026-12-28 are followed, `ROUND(1.005, 2)` and the deviation of one row among them (`tests/documented/desktop.json`).
- **Where.** `crates/engine/src/preview_eval_math.rs`, `preview_eval_calc.rs`; `oracles/dax-edges/`. An answer like ours settles the case; another corrects that function.
- **Done 2027-01-01** (lot `as-desktop-answers`). Desktop 2.161.851.0 answered 24 questions; the twelve that were not as ours are followed by every way, and are cases of `tests/documented/desktop.json`. `oracles/dax-edges` has them too. `HOUR(-0.25)` being 6, `MINUTE` and `SECOND` read the same time.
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
- **Why it matters.** In Power BI, a histogram of 200,000 orders counts 30,000 of them: the note says it, the axis does not.
- **Done (2027-01-01, branch `claude/figures-right-again`).** In BIcraft, a histogram, a box plot, a Marimekko and a Line / Area+ of more than 30,000 rows draw the figures of every row, up to what the evaluator holds ([how](dev/many-points.md#figures-of-every-row)); a click on a bin selects all its rows, and a selection elsewhere lights the part of each mark.
  Tests: `whole_tests.rs` (the drawing of every row and the one of what is told are the same), `every_row_tests.rs` (45,000 rows).
- **Left.**
  - **In Power BI**: call `fetchMoreData` (`crates/engine/src/chart_pack/base.ts`, `bvis/host.ts`) up to what it gives, and keep the note past it.
  - Done (2027-01-01, branch `claude/own-visuals-exact`): in the packages, the marks past 20,000 (chart pack: 40,000) are counted on the line under the drawing, and the axes and words drawn after them stay (`the_marks_a_package_leaves_out_are_counted`). The Spec visual and the three of the table pack
    have limits of their own that stop before theirs.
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

### G592. Calculation groups everywhere: what is left (2026-12-24)

- **What.** Calculation groups, selection expressions, dynamic formats and field parameters give what the same measures rewritten by hand give, in every visual, sparklines, trees and influencers included (`crates/engine/tests/report/calc_groups_same_tests.rs`; [how](dev/engine.md#calculation-groups)). Three rules rest on the public page alone.
- **Why it matters.** A subtotal shown here and blank in Desktop is a difference a reader sees.
- **Left, for Desktop.**
  - **Subtotals** of a measure grouped by a calculation group: the page says they are hidden unless the model's `selectionExpressionBehavior` is `visual`; the engine returned them in a query (`cg-rollup` of `tests/dax_coverage`), and BIcraft shows them.
  - **Selection expressions**: a card with no item chosen, then two; `CALCULATE([Total], ALL(Show))` in a group that has a `noSelectionExpression`, applied once here.
  - `SUMX(VALUES(Town[Land]), SELECTEDMEASURE())` in an item: filtered by the row here.
- **Where.** `crates/engine/src/preview_eval_calc.rs`.
- **Answered (Power BI Desktop 2.161.851.0, 2027-01-01, asked through the public client on its local port; `share.bim`).** The subtotals of a measure grouped by a calculation group, in a query, and `SUMX(VALUES(Town[Land]), SELECTEDMEASURE())` in an item: as ours. Left: the same subtotals in a visual, and the selection expressions.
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
- **Read line by line since (2027-01-01, branch `claude/read-a-second-time`).** The readers of CSV and Parquet files and the VertiPaq encoders. Nothing was found in the CSV reader. Corrected, each with a test seen failing:
  - *Parquet.* A file of 109 bytes that claims 400 million blanks in a nested column took 1.5 GB before it was refused, and ended the program where there was less; a compressed page of
    blanks without a byte of values, a flat column whose pages give repetition levels, and a page without rows were refused; a logical type this reader does not know, or on a type that cannot hold it, refused the whole file: the column has its physical type, as the format asks.
  - *VertiPaq.* Whole numbers and amounts all multiples of 10^18 decoded to a number beside (the save refuses a column that does not read back); two equal numbers near 2^63 had two codes when they came in parts; a part
    of blanks alone changed the last digits of the doubles of the others; a key of 9.0E18 or more did not meet the same number stored as a decimal one; a damaged compressed text read as empty by one of the two readers.
- **Not read line by line.** The visuals' TypeScript, the templates, the translated phrases, the app's panels (some 240,000 lines).
- **Seen there, not proven.** A dictionary of a few kilobytes may claim some 65 times its size in tables (`crates/vertipaq/src/huffman.rs`, `from_lengths`), a footer of 64 MB some 9 GB of descriptions of columns
  (`crates/parquet/src/meta.rs`); a time out of its day in an entry of a dictionary that no row reads refuses the column by one path and not by the other; LZ4 as Hadoop writes it in several blocks under one size is refused.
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
- **Done (2027-01-01, lot `installed-everywhere`).** The completion script was run in PowerShell 7.4 on Linux, and is by a test wherever `pwsh` is installed (GitHub's three systems have it). Where a file may come it offered the options
  alone until a letter was typed: it offers both, as the other shells do. Windows PowerShell 5.1 was not run.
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
- **Done 2027-01-01** (lot `nothing-lost-to-memory`). Every operation of `cargo xtask small-machine` on a report of 10 million rows (109 MB), at 512 MB and at 300: done or refused by name, none ended by the system; the ones it did not have are in it now (`undo`, `diff`, `vpax`, `redact`, and `window` with `--app`).
  - The undo steps count in the limit and take a quarter of it at most; the rows that a save drops are kept on the disk ([G478](history/gaps-done.md#g478-undo-gives-back-exactly-what-was-there-2026-12-23-closed-2027-01-01)).
  - A conversion to a project copies the data by way of the disk: 186 MB at most at 512 MB. A comparison never held it (160 MB); nor did the VPAX of a `.pbix` (160 MB), and that of a project reads its `cache.abf` as it comes when it does not fit.
  - **A redacted copy was ended by the system** at 750 to 850 MB, with a peak of 879 MB. It writes the tables as a save does now, lets go of what it has read, and counts the rest: 563 MB, done from 800 MB on and refused by name below. Three files tried (numbers, 60 columns, long texts: 2,416 MB before, 1,654 after) at fifteen limits, none ended.
  - The desktop app with its window, under Xvfb: a page of the report drawn, a measure added, saved, undone, drawn again, at 1 GB and 512 MB, on the three files. At 400 MB the one of 10 million rows is ended by the system.
  - `TOPN` over the 10 million rows by expressions: never ended by the system; refused by name at 512 MB, and at 1 GB for the first hundred by two expressions.
  - A server's import says in its warnings that the table cannot be held (`Reading::only_to_tell`), when the source tells how much of it was read.
- **Done 2027-01-02** (lot `large-work-little-memory`; [figures](history/benchmarks-log.md#a-calculated-table-and-a-calculated-column-of-many-rows-2027-01-02)).
  - **A calculated column of 30 million values** is saved in 3 GB, where decimal numbers needed 6 and texts were ended by the system at 3 and at 8. Below what it needs it is refused by name.
  - **A redacted copy cleans, searches and checks the stored data by ranges**; it was decompressed whole. Done from 600 MB on for 30 million rows of two columns (800 before).
  - **Texts made by an expression** look at the memory there is as they come, and before they are numbered. At 2 GB, 30 million of them were ended by the system.
- **Left.**
  - **A redacted copy writes its tables again a column at a time**: a column of long texts is read whole for it, and sets the least memory (1.9 GB for 1.5 million texts nearly all different). M.
  - **A text column made of 30 million rows** whose memory does not hold it at once is asked for half after half, then refused for the room of the halves together, at 256 bytes a row (`halves_joined`, `preview_eval_batch_run.rs`): refused at 2.5 GB, done at 2.8. Halves joined by their texts, as `texts_of` holds them, would take less. S.
- **Elsewhere.** A table that does not fit in memory while it is loaded: G50. Windows and macOS: G1120.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g506-large-files-on-a-machine-with-little-memory-2026-12-24).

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
- **Done (2027-01-02, lot `left-out-and-said`).** A right anti merge by keys that may be null on both sides; the aggregation of a right, full, left anti or right anti merge; an index column after a sort without ties, from a whole number by another
  (`ROW_NUMBER`). Where the source could answer otherwise the rows are read: a sort with ties or none, a start or a step that is a fraction, a type other than a number. 10,000 random chains with these steps and those of 2027-01-01, on PostgreSQL 16.16, MySQL 8.4,
  MariaDB 10.11 and SQL Server 2022 in containers: no difference with the rows imported. Tests: `crates/data/tests/rows_folded.rs`, `DIALOGS` in `testsupport/folding.rs`.
- **Done (2027-01-01).** A right anti merge; a merge with an aggregation, or with a table that is grouped, merged, cut, sorted or changed; any step over groups with totals; *Keep duplicates*; Fill down and up after a sort without ties. 4,800 random chains more on the two servers.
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

### G636. A company proxy that must be named, and the system's certificates (2026-12-24)

- **What.** Every web request goes through the proxy named by `HTTPS_PROXY`, `BICRAFT_PROXY`, File › Options › Network or `serve --proxy`, else by Windows' or macOS's own settings, with the system's certificates ([guide](guide/proxy.md), [how](dev/proxy.md)). Tried with Squid, tinyproxy and Dante on Linux.
- **Why it matters.** In a company the proxy is usually set once in Windows: a program that does not read it seems to have no network.
- **Left.**
  - **For the owner**: a PAC script is JavaScript; reading one needs an engine for it.
  - **With a company's network**: the settings of Windows (`ProxyServer`, `ProxyOverride`) and of macOS (`scutil --proxy`) read on a computer that has them (the texts are read by tests on every system, and the code is checked for both systems, `crates/env/src/system_proxy.rs`, 2027-01-01); NTLM against a proxy of a domain, the password kept in the Windows Credential Manager, the certificate stores of Windows and macOS (through `rustls-native-certs`).
- **Ruled out.** SOCKS 4. The responders of clients' certificates are asked directly.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g636-a-company-proxy-that-must-be-named-and-the-systems-certificates-2026-12-24).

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
  - **In Power BI Desktop**: a PBIX whose compatibility level a function raised, one with a calculated column of another formula, one with a column of a calendar removed, a calculated table with a column named `a]b` (how `sourceColumn` is written). Beside what G479 asks of such saves.
- **Done (2027-01-01, lot `saves-and-projects`).** The chains draw tables queried live, tables in the ranges of their refresh policy, a linguistic schema over names of the model, layouts of the diagram, tabs of the DAX query view and of the TMDL view, and Copilot files, and compare each after every step (`testsupport/gen_run.rs`, `chains_tests.rs`). Found and corrected: a tab whose text starts with a byte order mark lost it in a project.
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

- **Done (2026-12-24 to 2027-01-02).** Five files in tabs, a page nobody sees, a closed stream on `serve`, another editor's save in a tab behind and the edits of a tab whose view went ([browser-app.md](dev/browser-app.md#document-tabs-in-the-browser)).
- **Done (2027-01-02, branch `claude/window-open-for-days`).**
  - **Six windows side by side**: the pages of a server share four places for their streams, and one without a place looks every two seconds ([how](dev/browser-app.md#several-windows-side-by-side)), the app, a framed report and the HTML page alike. Without the places a request had no answer in 8 s; with them, 1 to 4 ms. `six_windows_side_by_side`, in Chromium and Firefox.
  - **A closed stream is let go of at once** by `bicraft-cli view` and by the control channel too; they took it for open until the second write, 30 s at the most.
  - **The HTML page** holds no stream while nobody sees it, as the app.
  - **A window nobody touches**: the browser gave the app 60 frames a second with nothing to draw. Measured in headless Chromium (Linux, drawn by the processor, two rounds of 8 s each): 29 to 33 ms of processor a second for the whole browser, 11 in the page; 15 to 18 and 4 now, with ten frames a second ([how](dev/browser-app.md#a-window-nobody-touches)).
  - **Firefox** (162, in a window under `xvfb-run`): 28 of 30 browser tests pass, `six_windows_side_by_side` and the tabs among them; that a window at rest has few frames there was not reached. The two others are in [G1535](#g1535-the-window-says-that-it-rests-before-the-page-has-what-a-command-changed-2027-01-02).
- **Left.** WebKit, which was not on the machine; a sleep of the computer. Over plain HTTP from another computer a browser has no locks: nothing is shared there, and six windows still take all the connections.
- **Effort.** S. **Priority.** P3.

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
- **Done (2027-01-01, lot `saves-and-projects`).** The window of a server is told within seconds that another program changed the file, and brings the changes in as the desktop app does (`crates/mcp/src/http/outside.rs`, `view.changed_outside`). A project that is being written is taken in once it has been still for 1.5 s, and 10 s while Git holds its lock (`watch.rs`). Tests: `an_editor_hears_that_another_program_changed_the_file`, `a_file_changed_beside_the_server_is_brought_in`, `a_project_written_slowly_comes_in_whole`, `a_checkout_is_waited_for`.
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
  - **Messages in the window's language.** 506 phrases are known (`crates/ui/src/engine_phrases.rs`). Read on 2027-01-01: the 672,000 refusals of `crates/engine/tests/hostile_params.rs` have some 2,600 shapes, and about 2,000 of them answer parameters that no button sends (a wrong type, an unknown key). To say next, the most met first: the findings of `report.validate` and of the model's checks that name
    a field (`report_lint.rs`, `model_lint.rs`), the notes of an imported file, the reasons in a refresh's `skipped`, the rarer errors of DAX (542 texts in `crates/engine/src/preview*.rs`, 41 said). A picture or a PDF that the engine makes alone writes an error of DAX in English. M.
  - **Read by somebody who does not know the program**: `cargo xtask messages --list`, a hundred of the most met, in the reader's language: what would you do now? With the reviews of G257.
- **Done (2027-01-01), branch `claude/readers-words-and-slicers`.** Said in the seven languages: the names of the 98 rules of the checks, Microsoft's and BIcraft's, which a test walks; 41 errors of DAX, drawn in a visual too; what is refused when nothing is open, for an empty name, a missing file, a picture that cannot be read; what the check of a report says of pages and visuals.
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

### G808. The drawn bench beside other engines, made as hard as real data: what is left (2026-12-25)

- **Done.** `engine-bench unseen` draws what real public data showed (`oracles/open-bench/REAL.md`, private): two more models, long calendars that grow and have
  a hole, marks for unknown numbers, blanks and ranges that depend on another column, a dimension mostly without facts, measures that leave out marked
  rows; and eight more kinds of questions. DuckDB, Polars and DataFusion are each asked every natural form of SQL, those that group by the key
  before the join too, and the fastest counts (`oracles/open-bench/METHOD.md`, private). No answer of BIcraft differs from the general evaluator's on 5,976 comparisons at 4,000 and
  100,000 rows.
- **What it says.** The figures are in `oracles/open-bench/RESULTS.md`, private.
- **Left.** (1) A real set of money with decimals: every source tried is refused by the network of the session, or by its terms; REAL.md lists them.
  Waits for the owner: `www.fec.gov` or `files.usaspending.gov` allowed on that network. (2) The drawn bench is still kinder than real data. (3) `wide` at 10 M rows beside the
  four at once needs more than 16 GB: since [G828](history/gaps-done.md#g828-the-bench-beside-other-engines-counts-everything-what-is-left-2026-12-25-closed-2027-01-01) the engines go one after the other there. (4) Done on 2027-01-01: 1 M rows and one thread were measured on the new models, each added form and composed question with them.
  (5) Done on 2027-01-01: the instructions were counted again, on the models and the engine of the day, with the toolchain of CI (Rust 1.99.1).
- **Where.** `xtask/src/engine_unseen/`, `xtask/src/open_bench/unseen.rs`, `oracles/open-bench/`.
- **Effort.** S for each point (estimated). **Priority.** P3.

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
- **Done (2027-01-02, branch `claude/quick-on-every-core`).** Two threads slower than one in a distinct count by month: each row's bit was written to a part of the bitmaps, which costs more than one thread that marks them. Each worker
  now marks bitmaps of its own up to 8 MiB and, all the workers' together, 8 bytes a row (`own_bytes`, `crates/scan/src/distinct.rs`); it was 5 MiB and half a byte a row for each, whatever the threads. Drawn rows, `marked` alone: 3 M rows by 49 groups and 600,000 values 16.8 → 9.3 ms on 2 threads and 11.4 → 5.8 on 4,
  by 365 groups and 100,000 values 16.0 → 8.8 and 8.4 → 5.8, 10 M rows by 49 and 1,000,000 60 → 28 and 29 → 15; one thread as before, and rows in the order of their groups. Left: past 8 MiB of bitmaps the parts are kept, since at 21 MiB and 10 M rows a worker's own take a fifth longer; measured on one processor with 2 MB of second-level cache a core.
- **Left.** (1) 1 MB for `EVERY_GROUP_BYTES`, once measured on a processor whose second-level cache is smaller. S. (2) A running total by month is one scan since
  [G804](history/gaps-done.md#g804-a-measure-that-keeps-other-rows-in-each-cell-asked-the-store-once-for-each-2026-12-25-closed-2027-01-01); cells whose filters it does not follow still make one each. M. (3) Done 2026-12-31 (branch `claude/slicer-clicked-again`): the next choices of a slicer are read from one scan by its column ([G960](#g960-many-askers-and-little-memory-with-the-plan-by-blocks-what-is-left-2026-12-28)). (4) Closed 2027-01-02, measured on three drawn models of 3 M rows: a card of three values under a slicer takes 0.6 to 1.4 ms on 4 threads for 0.4 to 1.4 of one value (one scan); an average for each of up to 1.5 million members by year 6 to 30 ms on 4 threads and 20 to 105 on one. (5) A column's numbers by row take up to 4 bytes a row more, 8 for a deviation of Currency, kept until the memory is
  asked for. S. (6) One table by columns of many values (17 → 20 ms) is slower with this change on 10 M rows, the cause not found; on 2027-01-02 tables by three columns took 3.7 to 4.1 times less on 4 threads than on one. The distinct counts by month are done, below. S. The rows ordered one by one are G800's.
- **Not measured.** 8 cores and more, cores of unlike speed, two threads a core, a second-level cache under 2 MB: `CORES.md` has the commands.
- **Effort.** Given at each point (estimated). **Priority.** P2.

### G852. A file opened cold: what is left (2026-12-26)

- **What.** The first answers of a large `.pbix` just opened. Only the blocks a question reads are decoded ([how](dev/memory-and-files.md#only-the-blocks-a-query-reads)), and an answer waits for the check of what it read alone, where the file allows it.
- **Why it matters.** Most files people open were saved by Desktop, and their blocks read one another.
- **Left.**
  - **Blocks that read one another.** Done 2027-01-01 (branch `claude/long-tables-again`): the blocks that columns lead back to are kept from one column and one question to the next, 128 MB at most (`LINKED_BYTES`, `crates/xpress9/src/dec_ranges.rs`; test `blocks_that_columns_lead_back_to_are_decoded_once_for_all_of_them`: 79 decoded for 414). Measured on one drawn model of 10 M rows:

    | | Before | Now | The same rows, in BIcraft's file |
    |---|--:|--:|--:|
    | A page's table, file just opened | 0.81 to 0.87 s | 0.57 to 0.58 s | 0.5 s |
    | Five questions in turn | 1,556 ms | 1,013 ms | 800 to 830 ms |
    Left: what remains between the two is the copy of the matches, on one thread. Ruled out on 2026-12-31: that copy on every thread by tiles, the first source of each match noted at once, the next piece decoded during the copy. `events` (20.1 s for 4.2 on 30 first questions) was not timed again.
  - **A table visual** over a file just opened reads whole the columns that it shows in a few hundred rows. Looked at again on 2027-01-01: it says how many rows it has, for which the columns it groups by are read whole in any case, so that those of its values alone could be read in its rows; on 10 M sales by three columns these take some 15 of 470 ms. Not made: little to gain. `TOPN(n, SELECTCOLUMNS(…))` reads them in its rows alone (`shown_alone`, `listed_in_rows`, `preview_eval_shownrows.rs`; test `a_list_reads_what_it_shows_in_its_rows_alone`), asked from `dax_query.rs` only. M.
  - **Not timed**: Windows, macOS, a slow disk, a file that Desktop itself saved. The file to make: 10 M rows, opened and saved once in Desktop, then `cargo xtask open-bench cold` on both.
- **Floors of the format, not to be tried again.** A card reads its columns whole, and a block of 2 MiB is decoded whole since its checksum is that of all its bytes. The last two blocks take 4 to 7 ms of an opening: read at once they would take 2, for 1 to 2 MB more in every file. More decoding threads than processors gain nothing. Smaller blocks for the columns themselves gain nothing.
- **Beside it.** Smaller blocks for the dictionaries wait for a trial in Desktop: G990.
- **Also left** (G1128 is joined to this entry).
  - **An amount multiplied by a column of few values**, at the first question: add up the amount, read as it was kept, for each value of the other column, without making the codes (`preview_eval_batch_asread.rs`, `crates/vertipaq/src/asread.rs`). Looked at on 2027-01-02: of a table just imported the two columns are multiplied row by row without a code since 2026-12-29 (`preview_eval_batch_products.rs`). Of a file just opened (three drawn models of 3 M rows, 4 threads) the
    product takes 10.4, 17.4 and 15.4 ms for 7.8, 14.6 and 8.6 of the amount alone: the other column is read too, and decimal amounts are multiplied by pair of values (the third model). Little to gain but there. S (estimated).
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g852-a-file-opened-cold-what-is-left-2026-12-26).

### G830. A hundred million rows: what BIcraft refuses, and what grows faster than the rows (2026-12-25)

- **What.** A model of 100 million rows with texts loads, answers and is saved on 16 GB (8.2 GB at most, 48 s). One limit stands just above.
- **Why it matters.** Who reaches them has hours of data behind: the first says it at the save, when the rows are loaded.
- **Left.**
  - **A data part over 4 GiB.** `MAX_PART_BYTES` (`crates/opc/src/package.rs`) and `MAX_BACKUP_BYTES` (8 GiB, `crates/engine/src/preview.rs`): past them the model is read but not its rows, and a save of the model is refused (`DataModelTooLargeToWrite`, `crates/engine/src/pbix_struct.rs`); the report can be edited and saved. Since then a part is read by the blocks a question needs and written through a temporary file, so that the two limits may go with little: see what still takes the part as one `Vec` (`Part::bytes`), lift both under the memory limit, and try 150 M rows made by `cargo xtask open-bench set`. [pbix-package.md](formats/pbix-package.md#packages-over-4-gib-bicraft) has the rules. L.
- **Done (2027-01-01).** The cells of a SQLite or DuckDB table count one step for 64 when its blocks are handed on, as a Parquet file's (`fastdb.rs`), and so do the rows a statement goes through (`local_sql/stream.rs`): 50 million rows of nine columns took 450 million steps of the 500 a query has, and take 7 million. Guarded by `blocks_given_on_are_counted_by_64_cells`.
  - **Cells counted as steps.** `crates/data/src/m/fastdb.rs` counts one evaluation step for each cell of a SQLite or DuckDB table, and a query may take 500 million: 50 million rows of nine columns are refused as "M evaluation took more than 500000000 steps". Count one for 64 cells when the blocks are handed on, as `fastparquet.rs` does. Test: a table and a limit lowered by the same share. S.
- **Done (2027-01-01, lot `saves-and-projects`).** The data part of a PBIX is opened, asked, edited, refreshed and saved by its blocks whatever its size: what it may hold in memory (4 GiB, `may_hold` in `crates/engine/src/preview.rs`) and the 8 GiB of a backup decompressed whole no longer refuse a part that is read where it is. A part that is not written in such blocks is still refused, and so is a project's `cache.abf` over 4 GiB. Test, with both limits lowered to nothing: `a_part_too_large_to_hold_is_read_and_written_by_blocks`. Tried with a file of 180 million rows and a data part of 9.4 GiB, as much decompressed (numbers that do not compress), made one table of 30 million at a time: opened, asked, a measure added, a table renamed, saved, one table refreshed, asked again, 107 s in all under a memory limit of 4 GB, a sum the same as another program's. Not opened in Desktop.
- **Priority.** P2. What is slow at that size: G1003. What a table takes while it loads: G506.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g830-a-hundred-million-rows-what-bicraft-refuses-and-what-grows-faster-than-the-rows-2026-12-25).

### G876. A redacted copy: what is told and not settled (2026-12-26)

- **What.** `file.redact` keeps what is known to be harmless and takes out or lists the rest ([the rules](formats/import-sources.md#fileredact)). On 640 planted secrets none stayed without a word.
- **Why it matters.** The copy is made to be sent to somebody: what it keeps is seen, and what Desktop refuses is useless.
- **Left.**
  - **For Desktop**: a copy of a file Desktop saved, of one with a `DataMashup` part (queries, metadata and bindings are written anew) and of one with a live table, whose query is an empty table: do they open without a message, with their values?
- **Kept.** Names, stored rows unless `data` is asked, and words that are also words of the formats; the answer lists them and never says "verified". The shape of the queries is not offered (decided 2026-12-31).
- **Done (2027-01-01, lot `server-and-sign-in`).** `texts` and `pictures` of `file.redact`, `bicraft-cli redact --texts --pictures` and two boxes of the app's page: a text becomes another of its length, a picture a plain one of its size, in a file, a theme or a text. Names stay, and the values filters compare with; both are listed. The planted cases run with the two options as well.
- **Where.** `crates/engine/src/redact.rs`, `redact_strip.rs`, `redact_audit.rs`, `redact_known.rs`, `redact_plain.rs`.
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
  - Nothing of the compression: see what is ruled out.
- **Ruled out.** One candidate a place (2027-01-01): `Fast` looks at two since December. With one, the best of three runs on four cores: backups of 213 MB of numbers that do not compress, of 96 MB of sales and of 56 MB of texts take as long, 24 % and 20 % less, for parts of the same size, 2.2 % and 0.2 % larger. That is a few hundredths of a save, against bytes never seen in Desktop. Another way to search would be needed. More threads: the compression keeps every one busy. Fewer arenas: a fifth less memory, time not known.
- **Also left** (G736 is joined to this entry).
  - A refresh over the same rows decompresses the stored files to compare them (`holds`, `crates/abf/src/writer.rs`): keep a hash of each file instead. M. The checksum each chunk already says (CRC-32, G950) tells that a file differs without reading it, never that it is the same: 32 bits are too few to keep a file on. A longer hash has to live beside the file, in what this computer keeps.
- **Done (2027-01-01, lot `saves-and-projects`).** The refresh times of a project, its storage statistics and the model its rows were written for are read from the blocks that hold them (`ranged`, `crates/pbix/src/storage.rs`), those of a PBIX too. Test: `the_rows_of_a_backup_are_not_read_for_its_times_and_sizes`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g838-a-save-of-large-tables-what-is-left-2026-12-25).

### G856. Databricks results as Arrow files: what is left (2026-12-26)

- **What.** Results come as Arrow files, four at a time, through the workspace's storage when allowed: by default on the user's computer, by the administrator's choice on a server ([databricks-results.md](formats/databricks-results.md)). Databricks was met once by hand (2026-12-31), the rest by a fake server.
- **Why it matters.** Past 25 MB a result comes this way or not at all, and a type read otherwise in Arrow would be a wrong value.
- **Left.**
  - With a workspace: `BICRAFT_DATABRICKS_LIVE_DIR=DIR cargo test -p bicraft-databricks live_workspace` (`DIR` holds `host`, `http_path`, `catalog`, `token`): how each type comes in Arrow, whether files come compressed when nobody asked (LZ4 is refused, the statement runs again), what is answered when links are off.
  - With it: one load past 25 MB with the defaults, and the switch of Get data off then on.
  - A result with an `ARRAY`, `MAP`, `STRUCT`, interval or `VARIANT` runs twice, as Arrow then as JSON, which is billed twice: the text of a nested value has to be seen on a workspace before it is made from Arrow.
- **Done (2027-01-01, lot `first-hour-again`).** A preview of the query editor refused for its size has the button that allows large results.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g856-databricks-results-as-arrow-files-what-is-left-2026-12-26).

### G854. Loading from PostgreSQL: what is left (2026-12-26)

- **What.** Large tables, filtered and partitioned ones, views and queries are read by up to four connections that share a snapshot ([data-sources.md](formats/data-sources.md#postgresql)). What is held in memory and for whom: G1138.
- **Why it matters.** Loading a fact table from a database is the longest wait of a first report.
- **Left.**
  - The rows of a column of many different values wait until the table is read, then are numbered (`GrowingColumn::settle`, `crates/vertipaq/src/growing.rs`): number them while the rest is read. It counts for a load into a file, no longer for the first answer. A table of 14 columns and 10 million rows into a `.pbix`: 12.7 s against 4.7 held. Not begun by `saves-and-projects` (2027-01-01): to be measured against a real server first, for numbering in several turns counts the values already known again each time.
  - Redshift and Vertica share the code and use one connection: a server of each, to read a table of some millions of rows and compare its values.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g854-loading-from-postgresql-what-is-left-2026-12-26).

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
    Done 2027-01-02 (branch `claude/quick-on-every-core`): distinct counts, `COUNTBLANK`, and several sums read in one scan, which was why a visual by a slicer's own column read the rows ([how](history/storage-engine.md#distinct-counts-and-several-sums-under-a-slicer-clicked-again-2027-01-02-g960)).
    Left: a distinct count whose values by every choice would take more than 8 bytes a row (customers by region under a year and a category: 600,000 customers over 3 M rows), the least and the greatest of a column not put in order yet, medians and deviations, and a visual by columns of two tables whose
    rows are listed from the facts read the rows at each click. S to M each.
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
  - **A column of many numbers read for the first time**, measured again on 2027-01-01 (the process, some 150 MB of which are the program). Three million different texts no longer pass the limit: 201 to 251 MB under 128. Ten million different whole numbers do: 592 to 625 MB under 128 MB, then refused after 6 to 10 s of processor; 406 to 809 under 768. The refusal is not needed for a count or a sum: without a limit the same column is held in some 50 MB, its codes made later (`Numbering`), which a budget allows only when its codes take a quarter of it (`small_beside`, `codes_later` in `preview.rs`); else its ids and their table are made, 13 bytes a value, twice over, before it is told that they do not fit. To do: keep such a column with its codes to be made when a quarter is passed too, count them when they are, and number by parts what is left (`crates/engine/src/preview_store.rs`, `preview_store_lazy.rs`, `crates/scan/src/pool.rs`). M.
  - **The numbers of a column** (`nums`, `currency`, `ints`, `wholes` in `preview_store.rs`) take 16 bytes a value; 9 would do. M.
  - **Several readers at once** reserve up to a fifth more than the limit for a moment: what a question made of shared columns is counted once it ends. Hand its reservation over to what is kept (`sync_kept` in `preview.rs`). M.
- **Done 2027-01-01** (lot `nothing-lost-to-memory`).
  - **The peaks of drawn questions, measured again**: 90 questions of `survey`, `claims` and `events` (seed 20260712, 10 M rows, a build without all its optimisations): 242 MB for the median and 604 the highest, where 26 took 1,214 and 2,732 on 2026-12-24. What a question takes beyond what is reserved is at most 222 MB, the program itself included: nothing more to reserve.
  - A column written again for a relationship, and one of a table read back to be written again, are counted before they are read (`Again::Rows`, `Reading`, `write_memory.rs`).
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
  - Settled (2027-01-01): `waiting_columns` ran four hours more, 109,000 inputs, no finding ([the campaigns](history/fuzzing.md#cargo-fuzz-campaigns-linux)).
  - Not run: Windows, macOS, the crates' other suites, `cargo xtask heavy`.
- **Where.** `testsupport/xpress9_blocks.rs`, `waiting_columns.rs`, `kept_report.rs`; `crates/engine/src/preview_fuzz.rs`; `preview_eval_aggs_disk.rs`.
- **Effort.** S (estimated). **Priority.** P3.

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

### G1042. What only Power BI Desktop, a workspace or a real source can say outside measures (2026-12-28)

- **What.** Questions of exports, custom visuals and folded keys that neither the public pages nor a stored verdict settles. Followed elsewhere: a limited relationship (G548), an organization chart of 30,000 people (G534), a feed that redirects (G461), underlying rows equal in every column (G53).
- **Why it matters.** A join that loses rows, or an export that Desktop writes otherwise.
- **Done (2027-01-01).** On a real SQL Server 2022, text keys that hold `i`, `I`, `İ` and `ı` under `Turkish_BIN2` and `Turkish_100_CI_AS` are joined by a folded query and by a DirectQuery relationship as the same rows imported are. Only the spelling shown may be another of the same value (`BURSA` for `bursa`), as when imported in another order.
- **Left.**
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
- **When.** The day of 0.17.0: the version is 0.16.3 on 2027-01-01, and the page is promised until then.
- **Left.**
  - Remove `page.html`, `crates/engine/src/view_drawings.rs` where nothing else uses it, `--ui html` of `bicraft-cli view` and `serve` (with a message that names the app), the tests that compare the page with the renderer, and section "The older HTML page" of `docs/dev/interface.md`.
  - Keep what other parts use: the format strings' corpus (`format_strings_are_written_as_the_renderer_does`), the pictures of reports sent by mail or foretold on a phone.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1030-what-the-docs-say-of-the-program-read-against-it-what-is-left-2026-12-28).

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
  - Done since (2027-01-01, lot `installed-everywhere`): a program no longer holds the paths of the machine that built it ([releasing.md](dev/releasing.md#the-paths-of-the-building-machine)). Not seen: the programs of Windows and macOS, where the C code of a crate may still name a folder; `dist` says which.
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
- **Answered (Power BI Desktop 2.161.851.0, 2027-01-01, asked through the public client on its local port).** The first form (iterators one in another) and the third (an item `RANKX(ALLSELECTED(…), SELECTEDMEASURE())`) are as ours. The second was not asked.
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
  - Settled (2027-01-01): the cargo-fuzz campaign of `dax_answers` ran, two processes for two hours: 19.7 million questions, no crash, no answer that says "internal error", none that took a minute ([the campaigns](history/fuzzing.md#cargo-fuzz-campaigns-linux)). The browser app holds no engine, on purpose: nothing is asked there.
  - Not run: Windows, macOS.
- **Priority.** P2: a server's readers can write such questions; nothing known ends the program any more.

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

- **What.** The window keeps 60 frames a second on Linux ([figures](history/ui-perf.md)). The browser draws pages on its only thread. Every visual of a page is drawn again at each frame of the wheel, changed or not (G1361).
- **Why it matters.** A reader on a modest computer feels a gesture hesitate.
- **Done (2027-01-01, lot `server-and-sign-in`).** A table or a matrix is formatted once, and found again by what it comes from at the next frame (`crates/render/src/kept_grid.rs`): 1,000 rows are drawn in the time of 30 (table of eight columns 19 ms, now 13; matrix 36 ms, now 10; a build that is not optimised). The editor draws the part in sight of a page brought nearer, as readers had it (`crates/ui/src/near_part.rs`).
- **Left.**
  1. *On real machines*: Windows, macOS, a graphics card (its part of a frame, the texture uploads, the system's events), Firefox, WebKit, a page left open for an hour.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1091-the-window-by-gesture-what-is-left-2026-12-29).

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
- **Done (2027-01-01, branch `claude/long-tables-again`; [how](dev/engine.md#the-first-rows-of-many-groups)).**
  - **From the least value** of an average, of a sum of numbers none negative, of a sum made row by row or of a ratio, and **from the largest** of these: the rows of the least or the largest numbers tell the groups, and no other is made (`preview_eval_leading_near.rs`). On a page, in an export, a window further down and `TOPN`.
    The refusal of the entry was met for the sum by row alone: the average showed after 4 s.
  - **Values of other days** beside a condition on a column shown, when it is the only one of the facts, and under a filter that reaches the calendar from a table of its own (`preview_eval_first_moved.rs`).
  - **A matrix whose levels have filters of their own**, or under `NONVISUAL` (G686): its first rows were made alone already, but for a value that goes back to all the members selected (`ALLSELECTED`), which had every group made. Test `levels_with_filters_of_their_own_are_made_for_the_first_groups_alone`.
  - **A measure with a `VAR`** followed by a plain `SUM(T[c])` was not seen to be blank without a row, so that every crossing was listed (`names_none`, `preview_eval_leading.rs`).
- **Left.**
  - **A sum of numbers on both sides of zero**, a ratio whose divisor may be zero, and the largest sum of decimal numbers (not amounts) whose greatest number is on many rows: every group is made, and the visual is refused past some sixteen million rows. M.
  - **Values of other days** under conditions on two of the facts' columns shown, or dates that filter the other tables through the facts: every combination is listed. M.
- **Done (2027-01-02, lot `large-work-little-memory`).** **The largest sums of whole numbers or amounts**, though the greatest number is on many rows: the sums are told apart to the last unit, and those that tie by the first values of the column that orders them.
  10 M sales: 2.7 s before, 1.45 now, and 1.14 for a window further down; 20 M: refused before, 2.45 s now; the largest amount 1.9 then 1.3 s. The largest average (0.52 s) and ratio (0.69) did not change. **Values of other days** beside two or three columns of the facts, one under a condition.
  Not tried: more than 20 million rows.
- **Kept.** Where a value may be an error in some group, every group is made, so that the error is told.
- **Measured** (10 M sales of 1,461 days, 100,000 customers, 2,000 products, about a row for each group; release build without link-time optimisation, 4 cores, a file just opened, once each; `cargo run --release -p bicraft-engine --example long_tables_bench`), by day, customer and product:

  | From | Before (s) | Now (s) |
  |---|--:|--:|
  | the least average | 4.0 | 0.54 |
  | the largest average | 3.4 | 0.56 |
  | the least sum of a quantity | 2.7 | 1.4 |
  | the largest sum of a quantity | 2.4 to 3.0 | 2.7 |
  | the least amount, made row by row | 49.5 | 0.61 |
  | the largest amount | 6.0 | 1.9 |
  | the least ratio | 52 | 0.64 |
  | the largest ratio | not timed | 0.68 |
  | the least margin | 4.4 | 1.9 |
  | the least average, beside another value | 4.0 | 0.59 |

  A window further down takes 0.3 to 1.5 s (1.7 to 4.8 before); the first hundred rows by `TOPN` from the least average, 126 ms.
- **Where.** `preview_eval_leading.rs`, `preview_eval_first.rs`, `preview_eval_leading_shown.rs`. Tests: `preview_eval_batch_leading_tests.rs`, `preview_eval_first_tests.rs`.
- **Timed again on 2027-01-01** (G686, G746 joined to this entry): first rows with the plan, 1 M sales, 4 cores, the median of five with nothing kept (`long_tables_bench … several`). In the order of the columns nothing is left to shorten: 4.5 ms for customers and products, 13 to 16 through a many-to-many relationship, 11 to 17 with measures
  of two tables of facts, 5 to 6 by 400,000 long names of which a fifth have a value (44 where about one in forty has), 5 for that dimension four times as large as its facts.
- **Also left.**
  - **From the largest value through a many-to-many relationship**: every group is made, 475 ms for 14 through a relationship of many to one, as a row is in several groups. With measures of two tables of facts, 190 ms. M.
- **Priority.** P2: a gesture of every day, on tables of millions of rows.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1176-long-tables-that-0160-refused-and-0152-shows-what-is-left-2026-12-29).

### G1180. Drawings that add up rows where Desktop's answer is not known (2026-12-29)

- **What.** Waterfalls, donuts, combos and deep axes follow what Desktop drew on 2026-12-29, for sums and for measures that do not add up. BIcraft's own visuals say when a sum may not be the total ([render.md](dev/render.md)).
- **Why it matters.** Names of several levels joined on one line are cut and hard to read.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** A bar chart's axis of five levels, or with "Concatenate labels" off, has a column of names for each level (`a_bar_charts_deep_axis_has_a_column_of_names_for_each_level`); how wide Desktop makes them was not observed.
- **Left.**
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
  - **MariaDB and MySQL** group by a joined table's columns slowly: past a million combinations the rows are asked for. M. For the owner: a setting, off by default, that raises `tmp_table_size` and `max_heap_table_size` for BIcraft's own session. It is the one thing that helped (see below), and it takes the server's memory.
  - **Under a role**: a condition on measures whose value by key is not that of the row (`ALL` of the key, `ALLEXCEPT`, `ALLSELECTED`, `ISFILTERED`, `USERELATIONSHIP`, functions not named in `preview_eval_rls_measures.rs`), one that rounds or compares a sum of doubles, a text or a date of the row beside a measure, a table without a key of whole numbers or texts; two amounts of a source that does not tell
    how many decimals it holds (all but PostgreSQL, MySQL, MariaDB, SQL Server and Snowflake); two texts of more than 64 groups of alike ones; one-to-one relationships; roles that hide objects (`preview_eval_rls_exact.rs`, `preview_eval_rls_measures.rs`, `preview_rls_groups.rs`; View as says which). M.
  - **A doubt under a role**: a condition on a sum of doubles sends the visual to the rows when the sum is within one part in 10^12 of the bound. The margin is taken on the result: where large amounts cancel out (`1e16`, `1` and `-1e16`, whose sum is 0 or 1 by the order), the source and the import may be farther apart than it, and `SUM(Sales[Weight]) > 0.5` may keep a product on one side and not on the other.
    No drawn question showed it, and it was so for a plain measure before. To do: ask the sum of the absolute values beside it, and take the margin on that (`Asked::list`, `preview_eval_rls_measures.rs`). S.
  - **A median** where grouping costs more than sending the rows: by year, 3.1 to 5.8 s on PostgreSQL over ten million sales on one machine. The choice needs the speed of the network, which BIcraft does not measure. M.
- **Run again (2027-01-01, branch `claude/figures-right-again`): no row is missing.** The expanded matrix without a value, by an imported calendar and a live table that no sale reaches (`BICRAFT_FUZZ_SEED=72002 BICRAFT_FUZZ_CASES=12` on PostgreSQL 16), has a year that only its total gives, and the seed's source was held to 60 rows: its totals are refused,
  which the matrix says. The comparison left the totals out of both answers then, and not the count of rows that goes with them; it does now.
- **Did not happen (2027-01-01).** Composite measures refused past the number of cells: over three million sales on PostgreSQL 16, a sum over the clients of a condition on each one's total, by category (618,252 pairs), and the unit price by client and category are answered at the default limit, in 4 and 5 s. A measure with a value for every pair of millions is refused as it is over imported rows.
- **Done (2027-01-01).** From groups now: calculation groups, the pairs of a client and a day, a median at the default limit, the queries of `dax.evaluate` written with `SUMMARIZE`, `ADDCOLUMNS`, `CALCULATETABLE` or several `EVALUATE`, queries under a role, and a role's filter that compares two columns of a row
  ([how](formats/model-objects.md#rows-with-their-number-g1096-2026-12-29)). The totals under two roles over Dual tables are the import's.
- **Done (2027-01-02).** From groups, with the figures of the rows imported: a role's filter that compares a measure (`[Total] > 100`), two texts of a row, or two amounts of four decimals at most ([how](formats/model-objects.md)). Random roles agree on PostgreSQL 16, MariaDB 10.11 and SQL Server 2022. Corrected on the way: under a role such as
  `Size >= 1`, a live table kept the rows that are no number (`NaN`), which the import leaves out as Desktop does (G942).
- **Done (2027-01-02, lot `live-sources-same-answers`).** From groups, with the figures of the rows imported: a role's condition on what an expression makes of measures (`ROUND([Total] / 3, 0) >= 2`, `SUMX(VALUES(Dates[Year]), [Total]) > 50`, `CALCULATE([Total], …) > 4`, `[Total] > Products[Target]`), and queries written with `UNION`, `GENERATE` or `GENERATEALL`
  ([roles](formats/model-objects.md#groups-under-a-role-2026-12-29), [queries](formats/model-objects.md#queries-from-groups-g1005-2026-12-31)). Over a million sales on PostgreSQL 16, each of 79 visuals under two such roles brought 1.36 M rows in 2.7 s; the median is now 20,027 and 30,294 rows, in 0.9 and 0.8 s ([the table](dev/directquery-visuals.md#under-a-role)). Compared with the same rows imported on PostgreSQL 16 and MariaDB 10.11: no difference.
- **Ruled out.** `GROUPING SETS` for the levels of a visual: 5.7 s against 2.3 for the statements sent together on PostgreSQL 16, and MariaDB has none.
  On MariaDB 10.11, three million sales grouped by the category and the client of two joined tables (618,252 groups): over 50 s with the 16 MB of memory its temporary tables have by default, 41 s with 64 MB, 7.3 s with 512 MB; `SQL_BIG_RESULT` 46 s, the facts' own two keys first 33 s, the join alone 2.5 s (2027-01-01).
- **Elsewhere.** Long tables: G1176.
- **Also left** (G1005, G1116 is joined to this entry).
  - **A query no visual could ask** that is none of the above (a table of several variables, `SELECTCOLUMNS`, a `UNION` of values of two types or of the combinations of two facts) reads the columns it names of each live table, and is refused past `max_rows` (`preview_dq_query.rs`, `dax_query.rs`). M.
- **Priority.** P2.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1096-what-a-visual-over-directquery-still-reads-many-rows-for-2026-12-29).

### G1074. Queries of large files evaluated a piece at a time: what is left (2026-12-29)

- **What.** Files, folders and connectors' tables go through the steps in pieces, and sorts, groups, pivots and merges set rows aside on the disk ([data-sources.md](formats/data-sources.md#tables-read-in-pieces)).
- **Why it matters.** A folder of large files is the usual way to hold years of data; what is refused or held whole there ends a refresh.
- **Done (2027-01-01).** The wrong first row of a right anti merge (seed 90050 of `files_read_in_pieces_give_the_evaluators_table`) came from a function of a merge's cell that was given null for its table; it is right since the function is given the table (`eval/blocks.rs`, guarded by `a_function_of_a_merged_cell_is_given_its_table`). The seed passes, and fails with that part taken out.
- **Done (2027-01-01), the same day.**
  - A file of a folder over `max_bytes` (256 MiB, less under a memory limit) goes through *Combine files* in pieces; it was refused (`large_file`, `pieces.rs`; guarded by `a_large_file_of_a_folder_is_read_in_pieces`).
  - Files of two drives, or with a level of their own, are read in pieces with the firewall on when no order of the requests could be refused ([how](formats/data-sources.md#tables-read-in-pieces)); guarded by `files_of_two_places_are_read_in_pieces` and levels drawn in `files_read_in_pieces_give_the_evaluators_table`, where a refusal had to stay the evaluator's, its step included.
  - The evaluator's errors name the file of a folder too, to the person and not to `try`.
- **Done (2027-01-02, lot `left-out-and-said`).** With the privacy firewall on, a connector's query goes a piece at a time. What each table's query carries was settled by the step that made it; every table of the query is noted before any is asked for
  its rows, and the evaluator has the query as soon as one of them might be refused, in any order ([how](formats/data-sources.md#tables-read-in-pieces)). The rules are unchanged: `queries_of_connectors_are_read_in_pieces_under_the_firewall` compares the rows, the refusals and the requests sent
  with the evaluator's, for six queries under the 25 pairs of levels. **Found so and corrected**, both seen on the code before: a source was asked twice for the
  rows of a query whose steps it does not all take, once by the pieces, which were then given up, and once by the evaluator; what a tree that was given up had looked up stayed in the judgement of the evaluator's own requests, so that two sources appended in one step, one without a level and the other with none that counts, could be refused where they are allowed.
- **Left.**
  - Without an expand (`Table.Combine(T[File])`), an error does not name its file, and a file over `max_bytes` is refused with its size. S.
- **Where.** `crates/data/src/m/eval/pieces.rs`, `eval/pieces/plan.rs`, `eval/stream.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1074-queries-of-large-files-evaluated-a-piece-at-a-time-what-is-left-2026-12-29).

### G1044. Row functions: what is still computed a row at a time (2026-12-28)

- **What.** Row functions, lookups and the steps of the menus run by blocks on every thread ([data-sources.md](formats/data-sources.md#steps-by-blocks)). What does not is right and slower. G248 is joined to this entry.
- **Why it matters.** A custom column written with such a form over millions of rows is waited for.
- **Left.**
  - A row held inside another function (`List.Accumulate`), and a `Record.TransformFields` by a function that reads the whole row, are called on the workers, 1 to 10 µs a row (`eval/carried.rs`).
  - A table looked up by a comparison other than an equality of a function of a column (`Date.Year([From]) <= r[Year]`), and a list made of a column by a function for each row (`List.Contains(List.Transform(T[Code], Text.Lower), [Code])`), are gone through for each row.
  - A CSV file under 32 MiB is read with the columns no step reads, as its bytes are gone through anyway.
- **Done (2027-01-02).** An equality with a function of a row of the other table (`Text.Lower([Code]) = r[Code]`) is looked up in the column it makes (`Made`, `lookup.rs`); a `Record.TransformFields` of the row or of a record written there is written field by field (`changed`, `eval/blocks.rs`). Before and after, the same values:
  - lookups: 100,000 sales of a CSV file by 200 rates in lower case 1.26 → 0.12 s, by their year 0.74 → 0.10, 2,000 sales by 10,000 clients of two fields 2.28 → 0.02; 20,000 rows of a SQLite file by 300 names 0.47 → 0.12; 5,000 rows of a DuckDB file by 2,000 numbers 0.99 → 0.15;
  - records: 100,000 of the CSV file 0.19 → 0.10 s, 200,000 of the SQLite file 0.34 → 0.20, 400,000 of the DuckDB file 0.64 → 0.34; a lookup by a column itself is as before.
  - Guarded by `rows_looked_up_by_a_value_are_not_gone_through`, `a_record_with_changed_fields_is_written_field_by_field` and the drawn steps of `row_functions_over_drawn_tables_are_the_evaluators`.
- **Done (2027-01-01).** An `or` of equalities is looked up by the index of each column (`equalities`, `lookup.rs`); `Record.Field` and `Record.FieldOrDefault` of the row by a computed name are compiled (`Node::Pick`, `eval/blocks.rs`); a Parquet file of 4 MiB or more leaves out the columns no step reads when they are half of them at least, by the path of the larger files. What is broken in a column that no step reads is then not told, as for these.
- **Ruled out.** A connector's table looked up in a row function may be asked of the source a row at a time: reading it once would change what is asked; `Table.Buffer` or a merge takes the fast way.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1044-row-functions-what-is-still-computed-a-row-at-a-time-2026-12-28).

### G1241. Events on a curve (2026-12-30)

- **What.** A price rise, a campaign or an outage shown on the line chart, from a table of events (date, title, optional end, kind, detail and link), under the filters of the report and the roles of the model.
- **Done (branch `claude/events-on-curves`).** The Line / Area+ 2.1.0.0, in both drawers: [chart-pack.md](formats/chart-pack.md#line--area) "Events". `visual.set_events` names the table; `visual.add_event` adds a row to an entered table made on
  the first use, in one undo step. Both are in the menu of the visual, the second with the date right-clicked.
- **Why a measure.** A custom visual gets one query, whose fields are joined: dates and titles in wells of their own would multiply the rows of the values, or drop the events of a day without a sale. A text measure is evaluated under the same filters and roles as the values.
- **Checked (2026-12-31, branch `claude/true-figures-visuals`).** The gap said that a filter of the visual by a measure which hides the first date hides every event. It does not: `ALLSELECTED` goes back to the dates that the filter keeps, and the events
  come with the first of them (`a_filter_that_hides_the_first_date_leaves_the_events`). With a legend of another table see [G1328](history/gaps-done.md#g1328-a-group-that-a-measure-filter-leaves-out-comes-back-beside-allselected-2026-12-31-closed-2027-01-01).
- **Done.** An event is corrected or removed from its mark, in the form of a command with what it says already written; on the mark of several, each has its own entry (`visual.edit_event`, `visual.remove_event`,
  `an_event_is_corrected_and_removed_from_its_mark`). The table made here and its columns are named in the model's language. The axis can be a level of a hierarchy, of the calendar or of a date (`events_stand_on_a_level_of_a_hierarchy`).
- **Left.**
  - Not seen in Power BI Desktop: the measure's answer there, the role in its Build pane, `launchUrl`, and the speed of the measure over a large calendar. Not heard with a real screen reader.
  - Events do not follow the levels a reader drills to.
  - An event of a table loaded from a source is corrected in that source.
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

### G1231. A heat grid in one step, what is left (2026-12-30)

- **Asked** by users of other tools: days across, hours down, the colour by the value, without building a matrix, then its conditional format, its totals and its widths.
- **Done (2026-12-30, branch `claude/heat-grid-in-one-step`)**: `visual.heat_grid` (`crates/engine/src/heat_grid.rs`) adds a `pivotTable`, or turns a visual of two columns and a value into one. A command of its own and not a preset of `visual.add`: it reads the cells to choose the colours and the sizes, and it can change the model.
  - Colours: `values.backColor` by a gradient over the cells (`dataViewWildcard` 1), never the totals; one direction, or two around 0 when the cells have both signs; other ends on a dark background, by the visual's, the page's or the theme's. One ink reads at 4.5:1 or more on every colour between the ends, so it holds when the data change; ends no ink reads on are refused with figures.
  - Sizes: `columnWidth` for the row labels and the value, `grid.rowPadding` and the fonts, from the visual's size and the number of rows and columns when the command runs. Figures that do not fit are written in the colour of their cell.
  - Order (`crates/engine/src/calendar_order.rs`): a text column whose every value is a day, a month or an hour, in one of the languages of `bicraft_locale`, is sorted by a number column of its table that says the order, else the grid shows a hidden copy of it sorted by a hidden calculated column (a column cannot be sorted by one calculated from it: the circle is refused), and the column itself is left as it was. The answer (`model_changes`) and the status bar say it; one undo takes both back.
  - Window: Heat grid in the Visualizations pane's gallery, Turn into a heat grid in the menu of a visual that has the three fields.
- **Done (2027-01-01, branch `claude/our-charts-finished`).** A heat grid given another size takes the sizes of its new room, in the same undo step, by the mouse, the arrows, a command or an arrangement of the page (`heat_grid::following`): the grid still has the sizes the command gave it, recognised by giving them again. One size set by hand and none follows any more; its figures stay shown or hidden.
  Test: `the_sizes_follow_a_grid_given_another_size`.
- **Left.**
  - Seen in Power BI Desktop (2.161.851.0, 2027-01-01), a grid of 24 hours by 7 days on a light and a dark page: widths, rows, figures and colours as `render`. Not seen: the matrix edited there. The properties are those of Microsoft's report theme schema 2.159 and of matrices already opened there.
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
  - **Chromium's own process, settled** (2027-01-01): nothing of the page is left behind by a turn. Asked of Chromium itself (its `memory-infra` dump, after its collector ran) before and after 900 turns of the same report: what its allocator holds for the page is the same to 0.2 MB, the objects it collects take 0.7 MB more, that is 0.8 KB a turn.
    The process is larger because the browser keeps pages it has emptied (14 MB there, once) and one buffer of 16.8 MB for pictures, once. Without the words written for screen readers it is the same. A screen need not be reloaded.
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
- **Done (2027-01-01, branch `claude/our-charts-finished`).** Every axis and short label of BIcraft's visuals has the currency, the unit or the percent sign of its measure ([chart-pack.md](formats/chart-pack.md#units-of-an-axis)); display units leave a percentage a percentage; the value axis of a combo chart has the room of its last ticks;
  in a narrow Sankey the name of a middle step stands along its node. Tests: `a_number_on_an_axis_keeps_its_unit`, `both_drawers_write_the_same_units`, `a_combo_chart_gives_its_value_axis_the_room_of_its_last_ticks`.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** A title or a subtitle of any visual goes on under its first line where its "Text wrap" asks (`titleWrap`): at most four lines and half of the visual; `visual.set_title {wrap}` and the Format pane set it (`a_title_wraps_where_its_setting_asks`). Without the setting it is cut, as before: what Desktop does then was not looked at.
- **Left.**
  - Not opened in Power BI Desktop. Its titles, the buttons of the contents and the variants of its own visuals are the first things to look at there. S.
  - **Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)**; settings of Power BI's visuals that BIcraft's renderer did not draw, met while choosing the variants and left out of them (the report does not use them yet): a KPI's direction, trend and distance to the goal, a map's theme and its names on the points, the gap between the columns of a ribbon chart, a logarithmic X axis of a scatter chart, the values of a matrix on rows. Met since, while giving the pages their colours: the colour of the names on a treemap (white, so light tiles cannot be used), the colour of a KPI's trend without a goal, the size of the figures on a funnel, the font of the axes and figures of a bar or line chart,
    and the colour of a ribbon chart's axis (grey on every ground, so it has only light grounds). A KPI writes its goal at a fixed 11 px and the button slicer its names at 8 pt: their pages are 960 wide instead of 1280, where they read larger.
  - Under a dark theme (Done (2027-01-01, branch `claude/power-bi-visuals-drawn`)): the names of a treemap read on a dark tile as on a light one, and the gridlines are a quiet step from the background where the theme leaves them out. The figures inside stacked bars take the theme's background colour whatever the fill, as Power BI Desktop 2.161.732.0 draws them: they are white where only the visuals, not the theme, are dark.
  - What Power BI's own cards write for a percentage under display units is not looked at; BIcraft's visuals keep it a percentage. S, the owner's Desktop.
  - Met in `gallery-sells-016`: BIcraft Spec writes a percentage as 0.99 beside its bars (the report counts seats instead); the text and the colours of the button slicer's tiles are fixed; the names of towns under a map are 9 px
    (its page is 960 wide). On a phone, a few names of rings, turned axes and dates are shortened. S each.
  - At the width of a phone, the Bold look of the dumbbell chart brings its labels close together. S.
  - The labels of BIcraft Map in thousands or millions leave the currency of the measure out. S.
  - The visuals that need Power BI's service or an analysis (key influencers, decomposition tree, smart narrative, Azure map) have no page.
  - The pictures of [inspiration.md](inspiration.md) are for the site's page, which is not in this repository.
- **Priority.** P3.

### G1114. Exporting the data behind a visual: what is left (2026-12-29)

- **What.** `visual.export_data` (CSV, XLSX) of the rows behind a visual. It makes the rows it writes and counts the others (`preview_eval_first.rs`, `preview_eval_chosen.rs`), in any order of columns and by one or several values.
- **Why it matters.** An export past a visual's own rows is how people take figures to a workbook; a refusal gives them nothing.
- **Left.**
  - **First rows of a live source.** In the order of a text, of the smallest values or of a column that few values tell, an export has every group sent, and See records every row; so does a page's own table, which shows how many rows it has and their total. M.
  - **Under an item of a calculation group, or where the rows filter the calendar both ways**, every cell is looked at (`rows_behind`, `rows_shifted` give nothing). M.
- **Done (2027-01-02, lot `left-out-and-said`).**
  - **An export says everything that its file lacks, where it is asked for.** The engine told it, and the window did not show it: an export stopped by its time was said to be past the format's limit, and column groups left out, texts cut, filters not applied or another order were not said at all. The Export data window,
    the File view and a page in a frame show each of these, in French too (`export_dialog::warnings`). `query.export` tells the rows that a service left out and the cells in error, which it writes empty.
  - **The largest values first**: an export of a live visual in the descending order of one sum, minimum or maximum asks its source for the first groups (`largest_groups`, `preview_dq_having.rs`), where every group came. Not where many groups have one value (a count, a quantity from 1 to 10), nor for a value of several aggregates. Measured on PostgreSQL by `live_exports_ask_for_the_first_groups`.
  - Tests: `an_export_tells_everything_its_file_lacks`, `writes_every_row_of_the_query_or_of_a_step`, `a_report_that_salesforce_cuts_is_told`, `an_export_asks_its_source_for_the_first_groups`, `live_exports_ask_for_the_first_groups`.
- **Done (2027-01-01, branch `claude/long-tables-again`).**
  - See records, and a query of a table's rows, ask a live source for the first ones in the order of a number or a date, and for how many there are ([how](formats/model-objects.md#first-rows-g1114), `preview_dq_firsts.rs`).
    PostgreSQL 16 on this machine, 1,020,000 sales: 1,000 of them in 0.04 to 0.1 s in any of these orders, under a filter or not; the table read whole took 1.5 s at first, and 0.25 to 0.4 s once held.
  - An export of a live visual in the order of a number or a day asks for its first groups alone (`first_groups`, `preview_dq_having.rs`): 30,000 rows by day, product and customer of the same sales in 1.3 to 1.9 s, where the rows were read and took 13 to 15.
  - Where the values that order the rows are all that these show, none is without one: no blank group is looked for, whatever the ties and the number of groups (`value_of_each`, `preview_eval_first.rs`). Beside other values, past 2,000,000 groups or where the column that orders the ties has repeated keys (a month's name sorted by a number that two names share), every value is made at once instead (`of_every_value`); the second was refused past the cap.
  - A calculation group that no filter, column nor measure of the visual names leaves its rows found as in a model that has none (`preview_eval_calc_aside.rs`): every crossing of the columns was listed.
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
- **Done (2027-01-01, branch `claude/map-and-identity`)**: names, scales and buttons take the inks of a land of one's own colour (`over_land`); a name takes the side of its bubble where it is the most clearly its own; a name several regions have and a department's
  number alone are told apart from a name nobody knows, with what to add; small towns and postal codes ([G92](#g92-map-visuals-left-2026-11-20));
  the country and the region of a location in a well of their own, Country, region (`within`, up to three fields, the widest first); outlines of one's own (`shape_map.set_map`, `map.outlines`).
- **Left.**
  - The background of the visual itself (Power BI's General › Effects) is not told to a visual: a dark one under a light theme needs Land color, or an identity's ground.
  - Of [G1279](history/gaps-done.md#g1279-bicraft-map-the-plan-of-the-world-and-its-centre-2026-12-30-closed-2027-01-01): in Desktop, whether "Compare areas fairly" turned into the plan by the visual is kept, and whether the pane shows the tips of the choices.
  - Not opened in Power BI Desktop: whether its sandbox gives the wheel and two fingers to the visual, whether `type.geography` comes with the data category, and the time of the first drawing there.
  - The packaged visual is some twenty times the size of the others (1.8 MB). Without the postal codes and the small towns it would lose half of it: kept, since the places have to be those of the native map.
  - Outlines of one's own are given by BIcraft, not in Power BI's pane, which has no way to choose a file; whether Desktop keeps a setting of some hundred KB was not seen there. They have no holes: a lake is the land around it.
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
  (4) Done on 2027-01-01: the SQL of *largest rows under a slicer* keeps the rows whose value is blank, so that the question counts again.
  (5) Done on 2027-01-01: the table of two versions is made by the public folder alone (`run/scripts/two_versions.py`), and `run.py --before BICRAFT-CLI` does all of it. One thread was measured at 10 M rows on 2027-01-01, two seeds, three models, beside the public page, which was not changed; what is left of (2) is one machine, a virtual one, and Linux alone.
  (6) Answered by Desktop on 2027-01-01: the sums of halves of amounts are not ours; the rule found and what it asks for are [G1497](#g1497-the-products-of-amounts-that-sumx-adds-up-are-rounded-otherwise-in-power-bi-desktop-2027-01-01).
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
- **Done (2027-01-01, branch `claude/map-and-identity`)**: eight colours; a flow of a Sankey and a day of a calendar stand out; the rule of a measure on the ring (offered, and without effect until then), the map, the org chart, the Sankey and the calendar; a hard shadow stops at the value; wider fonts by name.
- **Measured (Linux, 4 cores, Chromium without a display, 460 × 300, 200 redraws of each packaged visual, 8 to 200 marks).**
  - A package is 89 KB instead of 69 on average (60 to 89 KB before, 77 to 109 now).
  - A redraw without an identity takes the same median time as before, to 0.1 ms (0.2 to 3.1 ms by visual); in Press, Poster, Soft and Comic 0.4 to 3.7 ms, the middle visual 0.9 to 1.1 instead of 0.5; in Night, whose bars and
    gridlines are gradients and dots, 0.4 to 6.8. One run each.
- **Left.**
  - **Seen in Power BI Desktop (2.161.851.0, 2027-01-01)**: a theme's `visualStyles` reaches the objects of a custom visual, the fonts are drawn, and the pane shows its cards. An identity for the whole report (Night), saved there and read again, goes with Plain: the report is then the one that never had it, but for the base theme's file that Desktop adds. Not seen: a change of theme made there, and its own import of a theme file with long texts.
  - The colour that stands out follows a measure's rule on ten visuals. Left without one: Spec, Line / Area+ and the histogram, the box plot and the Venn, whose marks are of several rows.
  - A file names its fonts and does not carry them (decided by the maintainers on 2026-12-31), for many licences forbid it: a machine without them draws with the next of the list, and BIcraft says which.
  - The gauge, the card, the slicer and the matrix have no item that stands out: one figure, the reader's choice, cells with rules of their own.
  - The width of a font is told by its name: a wide one that is not among the names known is measured as an ordinary one.
  - Power BI's own visuals have no pattern, outline or shadow on their marks, no bar ends and no item that stands out. Kept so (decided by the maintainers on 2026-12-31): Desktop would not draw them.
  - BIcraft draws the container's shadow (`dropShadow`) of Power BI's own visuals only in a report that has an identity; drawing every report's asks for a look at Desktop first. S.
  - The Data labels card keeps its own font row beside All values, which sets them all: the nearer setting wins, as elsewhere in the pane. Kept: taking it away would take a setting from reports that use it.
- **Done (2027-01-01, branch `claude/own-visuals-exact`).**
  - A title that the drawing took from its container comes back, as it was, with Plain given to the visual or to the report, with another identity without a title, and when the drawing's own title is switched off; what was is kept with the report (`titles`). A copy of
    such a visual, and a report saved before this, get the report's default title back. Tests: `a_title_comes_back_when_the_identity_that_hid_it_goes`, `a_copied_visual_has_its_title_back`, `a_plain_visual_under_the_reports_identity_keeps_the_words_of_its_title`.
  - The scroll bar of a legend in a row is 3 px lower, clear of the names, in the Spec visual and in the Dumbbell, in both drawers; the chart pack's was right. Test: `a_legends_scroll_bar_is_clear_of_its_names`.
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
- **Done (2027-01-01, branch `claude/kernels-of-the-scan`).** 4 M rows, 4 threads, before → after on three synthetic tables of 0.5 to 3.5 M groups:
  - The hundred first groups by a greatest 91 → 44, 45 → 35 and 101 → 67 ms, by a quotient of two sums 181 → 66, 94 → 70 and 213 → 103: the groups that enough others are already before are left out as they are met (`Leading`).
  - Ties told apart by 120,000 names: 662 → 107 ms where nearly all the groups tie, 102 → 58 where many do, 38 → 39 where few do (`scan::Then`).
  - A filter that leaves few rows makes the numbers of these rows alone: 3.7 → 2.8, 1.6 → 1.3 and 5.4 → 4.0 ms.
  - Tests: `the_first_groups_by_any_number_leave_the_others_out`, `a_dear_order_is_made_where_many_groups_tie`.
- **Left.**
  - **A table of ten million groups** spends most on looking up the code of each id for the columns shown, and on the memory of the answer: the codes of the rows not shown could wait. M (estimated).
  - Several cells each with its own groups are folded as they are met up to 1,024 cells; past them, and for amounts in expressions, one group at a time or from a list. S to M.
  - Such groups are kept by nobody: a question asked again is computed again, in no more time than from the lists kept before (24 ms instead of 167 for a table of a million rows). M if it is worth it.
- **Not run**: Windows, macOS, Power BI Desktop (no file it reads changes).
- **Effort.** Given at each point (estimated). **Priority.** P3.

### G1287. BIcraft Ring (2026-12-30)

- **Asked.** One general visual of ours for shares, ring and pie, so that a report in a visual identity has no visual of Power BI's own among ours.
- **Done (2026-12-30, branch `claude/identity-finish-016`)**: BIcraft Ring, the nineteenth, in both drawers ([chart-pack.md](formats/chart-pack.md#ring)): the hole from none to thin, gaps, round ends, start, order, Other past a number of parts; names and figures
  beside the ring, in the parts or in the legend; a figure in the middle; the identity whole; selection, tooltips, keyboard, highlights, high contrast, right to left, seven languages. Its picture in [visuals.md](visuals.md#bicraft-ring), its page in the Inspiration report ([inspiration.md](inspiration.md#ringplus)), and the boards of the identities use it.
- **Done (2027-01-01, branch `claude/our-charts-finished`).** A click on Other selects every category it adds up, however many, and its tooltip names the five largest with their figures.
  A second field splits each part in a ring around (`around`), a third gives a ring for each of its values (`multiples`), in both drawers (`a_ring_around_splits_each_part_and_a_category_keeps_its_colour`, 24 golden cases).
  A figure past 10^21 is written whole by the packaged visual too ([G274](#g274-bicrafts-visuals-read-from-right-to-left-2026-12-23)).
  A ring of one part is an outline and its hole's, so no line crosses it at its start, with an edge or in high contrast (`a_ring_of_one_part_has_no_line_across`).
- **Left.**
  - Not opened in Power BI Desktop: its Format pane, its colours by a measure's rule, its drawing at once under a theme's identity. S, the owner's Desktop.
  - Read from right to left, the labels beside the ring keep the figure nearer to the ring on both sides, and the parts go clockwise, as a clock does; not compared with what Desktop does. S.
- **Where.** `crates/render/src/chart_pack/ring.rs`; `crates/engine/src/chart_pack/ring*`, `arcs.ts`; tests in `ring_tests.rs` (render, engine).
- **Priority.** P3.

### G1293. The filters of a page under the thumb: what is left (2026-12-31)

- **What.** On a phone a report has one bar, its page laid out for it, pills and sheets for its filters, and a list of the server's reports ([browser.md](browser.md#on-a-phone), [how](dev/browser-app.md#on-a-phone)). All of it was tried in Chromium with emulated fingers.
- **Why it matters.** Most readers of a shared report open it on their phone first.
- **Left.**
  1. *On real phones*, an iPhone and an Android: the notch, Safari's bar at the foot and its own swipes, the keyboard on screen (Safari does not give its room back to the page), Firefox, the time until the page shows and until it answers.
  2. The sheet of a slicer of several fields has the first 1,000 rows of the slicer, and says so when there are more: three years of days. Its search does not ask the engine for the others, as that of one field does (`levels`, `crates/ui/src/phone_sheet.rs`). S.
- **Done (2027-01-01), branch `claude/readers-words-and-slicers`.** The sheet shows the items of a slicer of several fields a level under another, each opened by its arrow, and its search finds them at every level.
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
- **Done (2027-01-01, branch `claude/map-and-identity`)**: the scale of a Calendar and that of a Scatter+ as a density have the legend's zone: five steps, the lowest and the highest value beside the first and the last.
- **Left.**
  - **Not seen in Power BI Desktop**: the five cards, and the zones carried by a theme's `visualStyles`. S, the owner's Desktop.
  - **Done (2026-12-31, branch `claude/our-visuals-tell`)**: Power BI's own Format pane says it on the zone's card, *Chart zone (not enough room)* (`a_zone_without_room_is_said_on_its_card`, the nineteen).
  - The names of a Line / Area+ stand at its lines' ends by default: it has a legend to place only once that is switched off, or in a narrow visual. So do those of a BIcraft Ring beside it, until its labels go to the legend. S. Done (2027-01-01, branch `claude/own-visuals-exact`): a legend's zone without a legend is said, in BIcraft's pane and on Power BI's card.
  - The axes' titles have no zone apart from the axes' names: a title goes with the names it is of. S if one is asked for.
  - The Slope chart, the Venn, the Sankey, the Org Chart, the Gauge, the Card, the List slicer, the Matrix, the Calendar, the Map and the Ring have their whole drawing in the chart's zone, not an axis: `zones.align` lines up their boxes. S for the Slope and the Matrix.
  - **Done (2026-12-31)**: a legend on several rows, or in a column at one side, in a zone or not, scrolls by lines: wheel, thumb and keys, its title in place over a column. The bar lies in the visual's margin, so nothing moves.
    Tests: `a_legend_on_several_lines_scrolls_to_every_entry`, `a_legend_in_a_column_scrolls_down_in_the_packaged_visuals`, `the_typescript_legends_match_the_rust_ones`.
  - During a gesture the outline moves and the drawing follows at its end. S.
  - Done (2027-01-01, branch `claude/own-visuals-exact`): the space between a title's letters follows its size when it is written smaller, with a zone and without (`the_letters_of_a_smaller_title_are_as_much_closer`).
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
- **Done (2027-01-01, branch `claude/our-charts-finished`).** The names and the colours of the zones follow measures: two wells, Zone names and Zone colors, whose first measure is for zone 1, the second for zone 2; a text that changes from point to point or that is no
  `#RRGGBB` is left out and said. Wells and not the fx of a setting: what a data view gives is documented, a rule on a setting without a row is not. In a legend the names stand on its side, under the groups' at the left or right, over them at the foot, and scroll past three rows.
  The Scatter+ has a logarithmic and a reversed scale on each axis, and its zones, quadrants, trend line, marginals and heat map follow them ([chart-pack.md](formats/chart-pack.md#logarithmic-and-reversed-axes)). A point of zero or less is left out of a logarithmic one, and counted under the drawing.
- **Choices.** A point on a threshold is in the zone to its right, or above. Average, median and percentiles are those of the points drawn. A measure's threshold must be one number for every point: a
  visual gets its measures by item, and adding them up or averaging them would be a made-up total; one that changes is left out and said.
- **Left.**
  1. **Not seen in Power BI Desktop**: the cards, the two wells of thresholds, a selection of many points by a zone's name. S, the owner's Desktop.
  2. The edges of a point are kept readable, not a curve of the Line / Area+ under a zone at 50 %, the most it takes. S.
  3. Power BI's own scatter chart keeps its ratio line and shading, as its format has them. No more promised.
  4. A point past the start or the end set on an axis of the Scatter+ is drawn outside the plot, over the labels (seen on 2027-01-01, in both drawers, linear axis included); a cell of the heat map is left out. S.
- **Where.** `crates/render/src/chart_pack/bands.rs`, `crates/engine/src/chart_pack/bands.ts`, `scatter.rs`, `linearea.rs` and their twins, `crates/ui/src/pack_cards.rs`; tests in `crates/engine/tests/report/scatter_zones_tests.rs`.
- **Priority.** P3.

### G1335. The documentation, read by people: what is left (2026-12-31)

- **What.** The documentation is short, found from indexes, and a check keeps it so (`xtask/src/page_length.rs`).
- **Why it matters.** A link from another site to a moved page is dead.
- **Done (2027-01-01).** `engine.md` and `interface.md` are cut by subject: [the column store](dev/column-store.md), [kept results and limits](dev/kept-results.md), [the browser app and the phone](dev/browser-app.md), [the snapshot and the viewer server](dev/viewer.md). No page of the code passes 700 lines and `LONG_CODE` is empty.
- **Left.**
  - For the owner: a page of one line at the most linked old addresses (`docs/dev/mcp.md`, `docs/dev/server-mode.md`, `docs/dev/kubernetes.md`, `docs/history/webui.md`), since GitHub does not redirect inside a repository.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1335-the-documentation-read-by-people-what-is-left-2026-12-31).

### G1307. The database connectors met by real servers: what is left (2026-12-31)

- **What.** `oracles/real-servers/` starts free servers with TLS and a sign-in, and live tests compare folded queries with the rows imported. Seven faults were corrected.
- **Why it matters.** What a fake server of ours misreads is the connector's own error: only another's server shows it.
- **Done (2027-01-01).** A condition "more than" sent to Databricks leaves `NaN` out, as Spark's does; Snowflake and Oracle, which put it over every number too by their documentation, had the same fault and have the same correction (`over_numbers`, `crates/data/src/sql_text.rs`). Read in their pages, not met on their servers.
- **Done (2027-01-01), texts.** Filters, lists, groups, sorts and joins of texts are answered by Spark, Hive and Impala, which compare them by their bytes. Spark fills a `CHAR` with spaces and may hold a collation: its columns' types are asked first, and each comparison has an exact one beside it ([how](formats/hiveserver2.md#sql-and-folding)).
- **Done (2027-01-01), servers.** A statement given up, or past its time, is gone from Hive (TCP and HTTP) and from Impala, which went on with it for up to a quarter of an hour: it keeps the session of a connection that is closed. Impala with a password of an LDAP directory signs in; a long answer, which it then sends in several pieces, was refused and is read; a wrong password, on which it hangs up, is told. Random DirectQuery visuals of Hive and Impala show what the rows imported do.
- **Done (2027-01-01), keys and sums.** A key looked for in an empty list matches no row, on every connector. A join by doubles finds `-0.0` beside `0.0` on Hive and ClickHouse, and is read on Impala and BigQuery, where two `NaN` are not equal. A whole-number sum past 64 bits is a number on Spark, Hive, Impala and Databricks, where Spark refused it.
- **Done (2027-01-02).** A condition on a measure, and a first N by one, are applied to the groups by Spark, Hive and Impala (`folds_having`), and seen on a real Spark 4.3.0: the same visuals as the rows imported. Sums of whole numbers past 64 bits are numbers on Db2, BigQuery and SAP HANA too, not met on their servers.
- **Left.**
  - **MariaDB accounts of `ed25519`** are refused by the method's name (`crates/mysql/src/conn.rs`). The password takes the place of the key's seed, at any length, which `aws-lc-rs` does not allow: it takes either curve arithmetic written here or the crate `curve25519-dalek` (BSD-3-Clause). Recommended: the crate, behind this one method. S, the owner's choice: a dependency.
  - `oracles/real-servers/oracle.sh` and `exasol.sh` are written and wait for somebody who reads and accepts the terms of the images.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1307-the-database-connectors-met-by-real-servers-what-is-left-2026-12-31).

### G1327. A click on a mark of thousands of rows in Power BI: to be seen in Desktop (2026-12-31)

- **What.** A bin of the packaged Histogram, a density cell of the Scatter+ and a place of the Map give the host one selection id for each row they stand for: up to 30,000, 10,000 for the Scatter+. BIcraft filters by all of them; the host's side was not seen.
- **Why it matters.** If Power BI refuses or takes seconds, a click there does nothing, or freezes the page.
- **Left.** In Power BI Desktop, a Histogram of a column of 30,000 different values in 5 bins, beside a card of the count of rows: click a bin. The card gives the count of the bin's tooltip; how long it takes; Ctrl+click on a second bin adds it; the same bin again clears.
  If the host refuses or takes seconds, the packaged visuals need a limit again, with its words in the tooltip.
- **Where.** `crates/engine/src/bvis/host.ts`, `crates/engine/src/chart_pack/scatter.ts`, `map_visual.ts`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1327-a-click-on-a-mark-of-thousands-of-rows-in-power-bi-to-be-seen-in-desktop-2026-12-31).

### G1309. A served report opens on a phone: what is left (2026-12-31)

- **What.** On a phone a served report is read about a second after the tap, drawn by the server until the app is there (`crates/view/src/first.rs`; [interface.md](dev/browser-app.md#the-first-page-on-a-phone)), and a reader goes from one report of a server to another ([server-mode.md](dev/server-mode.md#the-reports-of-a-workspace)). Everything was seen in Chromium with simulated fingers.
- **Why it matters.** A reader judges the whole by the first ten seconds on their phone.
- **Left.**
  - **The first touch.** The app is 5.6 MB compressed, 5.5 s of the 8.0 to 8.4 s before a touch is answered (processor slowed four times, 9 Mb/s; 2.8 to 3.3 s on a second visit). A module for readers alone, without the editors, the formula bar and Power Query, is the next step; `cargo xtask webui` and `apps/bicraft-web`. L.
    Measured on 2027-01-01 (lot `server-and-sign-in`): without the ways into the editors, by one constant in `window_ui` (`crates/ui/src/app.rs`), the module is 15 % smaller (9.1 to 7.8 MB by gzip), some 0.8 s of the 8. Of the 18.8 MB of code left, the renderer is 6.5, the interface 4.6, the graphics and the fonts most of the rest: cutting the interface further gives about as much again. Against it: a second module in every program that serves (some 14 MB) and five minutes more for each release. Recommended: not to be done for 15 %; look first at what the renderer could load when asked for. Waits for the owner. The module is past its budget of 8 MB by gzip (8.40), as it was before this lot (24 KB less).
  - **No picture first** for a report set in another site's page, on a phone held on its side: the frame's size says nothing of how the phone is held. S.
  - **Waits for a device.** An iPhone (Safari) and an Android phone (Chrome): the first page, the touch given to the app, two fingers, and the way back from one report to another, where Safari's swipe and Chrome's rule on steps without a touch may do otherwise.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1309-a-served-report-opens-on-a-phone-what-is-left-2026-12-31).

### G1361. How fast BIcraft's visuals draw (2026-12-31)

- **What.** Every visual is drawn within [the limits](dev/visuals-speed.md#limits) up to 10,000 rows. A change of every visual of a page draws them one after the other: 90 ms for ten visuals over 1,000 rows, 123 to 166 ms over 10,000 with a Scatter+ among them (Linux, 4 slow cores).
- **Why it matters.** A filter still changes every visual of its page; the browser app draws on its only thread.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** The window keeps the picture of each visual and draws again only those whose data, settings, size or ground changed (`crates/render/src/kept_visuals.rs`, `a_page_of_kept_visuals_is_the_page_drawn_anew`). On a page of ten, one setting changed is drawn in 12 ms where the whole page takes 110 (1,000 rows), 35 ms for 250 (10,000) and 38 for 240 (100,000).
- **Done (2027-01-02, branch `claude/window-open-for-days`).** A filter of the page or of the report, and a theme that styles one type of visual, draw again the visuals that they change, and no other: the filter cards, the theme's name and its styles by type made all of them new.
  On a page of ten, a filter that changes two: 86 to 87 ms before and 21 to 22 now over 1,000 rows, 192 to 236 and 68 to 103 over 10,000, 177 to 179 and 80 to 82 over 100,000 (`cargo xtask visuals-speed --only "page of ten" --runs 9`, both builds in turns, twice; the other columns are as they were).
  The Performance analyzer draws each visual while it records: a refresh that changed no figure gave 0 ms (`the_performance_analyzer_times_the_pages_drawing`).
- **Left.**
  1. What changes every visual (a filter on all of them, a theme's colours, another size) draws them one after the other. Several at once: the fonts' caches belong to one thread (`FontBook`). M.
  2. For Desktop: the packages since 2.4.1.0 change their drawing in place and their scripts are made small; none was opened there. Filter, select, resize, undo, and a page with several of them.
- **Kept.** Two drawings are over the aim and within the limit ([figures](dev/visuals-speed.md#the-renderer-2026-12-31)): BIcraft's matrix over 10,000 rows (54 ms for 50) and five lines that cross the whole plot at each of 10,000 points (75 ms).
- **Where.** `crates/render/src/lib.rs`, `crates/ui/src/pages.rs`, `xtask/src/visuals_speed.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1361-how-fast-bicrafts-visuals-draw-2026-12-31).

### G1355. An image of one's own as a fill and as a ground: what is left (2026-12-31)

- **What.** Marks, a visual's ground and a page's background take an image of one's own laid as a mosaic, or a small icon or logo in one ink ([visual-identity.md](formats/visual-identity.md#an-image-of-ones-own)).
- **Why it matters.** The owner asked for both; what is left is to be seen in Power BI Desktop.
- **Done (2027-01-01, branch `claude/own-visuals-exact`).** A visual whose image is not in its report names it on the line under its drawing (`an_image_the_report_does_not_hold_is_named`); the empty days of a minimal calendar take the shade of an identity's ground in both drawers (`the_empty_days_take_the_ground_of_an_identity`).
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** A page's pattern has its rows in the window of the page's format, and is laid again when the page's size changes, or its colour under a small motif: its settings and its image are kept in the picture itself
  ([how](formats/visual-identity.md#a-page-and-power-bis-own-visuals)). The image of a ground keeps up to 1,600 px. *For one value…* of the Format pane gives a motif to one value alone. The turn of a photograph was followed already, since `claude/map-and-identity`: the test stays. Tests: `a_mosaic_follows_the_size_of_its_page`,
  `a_page_takes_a_motif_in_one_picture`, `a_ground_keeps_a_larger_picture`, `a_photo_held_upright_is_kept_upright`, `page_background_and_size`, `a_motif_is_chosen_in_the_pane_by_colour_and_by_value`.
- **Left, for Desktop.** That a theme's `*` style reaches a custom visual's `idImages`, that a ground's text of 387,000 characters, those of 120,000 (images) and 30,000 (motifs) are kept through a save, that a page takes the picture of a mosaic, and the motifs in a PDF it exports.
  Were the `*` style not to reach them, `patterns::put` would write the images under each visual's type.
- **Where.** `crates/render/src/pictures.rs`, `motif.rs`, `crates/engine/src/patterns.rs`, `motifs.rs`, `crates/engine/src/visual_runtime/pictures.ts`, `motifs.ts`, `crates/ui/src/pattern_ui.rs`, `motif_ui.rs`, `rich.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1355-an-image-of-ones-own-as-a-fill-and-as-a-ground-what-is-left-2026-12-31).

### G1356. An image in the plot area of Power BI's own visuals (2026-12-31)

- **What.** The published theme schema gives the plot area of fifteen of Power BI's own visuals an image (`plotArea.image`: name, address, `Normal`, `Fit` or `Fill`). BIcraft draws it and writes it.
- **Why it matters.** A chart over a drawing (a map of a shop, a target): an image a little off its place tells another thing.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** Drawn under the gridlines with the plot's colour (`crates/render/src/plot_ground.rs`), written by `image.set` `part` `plot_area` and the Format pane, with a mosaic ([visual-options.md](formats/visual-options.md#the-plot-areas-image)).
  Tests: `a_chart_is_drawn_over_the_image_of_its_plot_area`.
- **Left.**
  1. The older HTML page (`--ui html`) draws charts without it; that page goes in 0.17.0 (G1030).
  2. For Desktop: how each of the three ways scales the image, and to which rectangle (the plot, or the plot with its axes).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1356-an-image-in-the-plot-area-of-power-bis-own-visuals-2026-12-31).

### G1357. An icon that goes with a value (2026-12-31)

- **What.** Seventeen of BIcraft's visuals put an icon beside each value, by name or by a rule on the figure ([visual-identity.md](formats/visual-identity.md#icons)).
- **Why it matters.** A list of icons that Desktop cut short would take them all away.
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** The window *Icons of the values* offers the report's images and a file, and has the rules by the figure; `column` is kept and read again at each refresh, which leaves the icons chosen by hand and says what it could not read (a column since renamed).
  Tests: `images_and_rules_by_the_figure_are_set_in_the_window`, `a_refresh_reads_the_icons_of_the_column_again`.
- **Left, for Desktop.** That it keeps and gives back a text property of 30,000 characters (`idIcons.list`), and the icons of a packaged visual in its pane and in a PDF it exports.
- **Where.** `crates/engine/src/value_icons.rs`, `crates/ui/src/value_icons_ui.rs`, `crates/render/src/value_icons.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1357-an-icon-that-goes-with-a-value-2026-12-31).


### G1331. What the choices of 2026-12-31 leave to see (2026-12-31)

- **What.** What the maintainers' choices of 2026-12-31 leave to make or to see.
- **Why it matters.** A copy made to be shared can still show a name in a picture or a text box, which the user has to remove by hand.
- **Done (2027-01-01).** The editor's windows, Group By with its average among them, give on a real SQL Server 2022 what they give over the rows imported.
- **Left, in BIcraft.**
  - **Redacted copies**: options of `file.redact` to replace the report's pictures and texts, which are only listed in `check.unchecked` (question 21, accepted). `redact.rs`, `redact_audit.rs`.
  - **`BIcraft_RowsReadBy`** follows a table by its name (`newest_rows.rs`): one renamed since its refresh says nothing. Rename it with the table.
  - **The authority's file** (`ca_file`) is asked for PostgreSQL, MySQL, MariaDB and SQL Server only (`has_authority`, `get_data.rs`) and for the session; the SQL Server login of Data source settings has no field for it. The other databases have their environment variable.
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

- **What.** What stopped or misled an agent that knew nothing of BIcraft while it made a report from two CSV files with the app alone. Everything it met is corrected; three questions are for Desktop.
- **Why it matters.** Everybody meets these things in the first hour.
- **Done (2027-01-01, lot `first-hour-again`).** Each has its test, seen failing without it.
  - A field dropped on a full well, or on a card on the page, takes the place of the one there, as one undo step; so does *Move to* in a field's menu (`replace` of `visual.bind`, `visual.move_field` and `visual.bind_hierarchy`, `Entering` in `crates/engine/src/visual_fields.rs`).
  - A formula kept with a mistake is told so beside what was done (`mistake` of the snapshot's `last_command`), whatever the command. Columns are proposed first where an argument takes one, in the language server too (`takes` of `dax.functions`).
  - *Save As* has its name in File › Export, and a Save dialog starts in the report's folder. A message leaves the status bar with the next action, or after 30 seconds. In a browser, the rows follow Get data's Load.
  - An axis with more than 300 moments offers the day and the month, and a date field's menu *Show dates by* year, month, day or hour (`visual.group_dates`, `crates/engine/src/date_axis.rs`).
  - Escape closes a menu and keeps the visual. The indicators of the query steps say what they mean and are not shown where the source can do no step (a file); the two numbers of a table of the model are named.
- **Waits for Desktop.**
  - A new value filter shows every value ticked, so that the first click leaves one out (`crates/ui/src/filters_pane.rs`, `on_of`): which boxes are ticked there?
  - The order of a new bar or column chart, and whether a `sortDefinition` is written; the language a new model takes when those of the window and of Windows differ.
- **Priority.** P3: nothing is known to be wrong.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1345-a-report-made-by-somebody-who-had-only-the-program-what-is-left-2026-12-31).

### G1405. The showcase reports: what is left (2026-12-31)

- **What.** Five templates in which BIcraft's own visuals lead ([templates.md](dev/templates.md#the-showcase)) were checked in BIcraft alone.
- **Why it matters.** They are the first ones a user of File, Home opens, and what they hold together (backgrounds, a map that fills the page, small charts over large ones) was never seen in Power BI.
- **Left.** `bicraft-cli run template.new` for each, saved as PBIX, in English and in French: opens without a message; every visual draws; nothing is cut; a click on a bar of `coffee` filters its page.
- **Where.** `crates/templates/templates/<id>/`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1405-the-showcase-reports-what-is-left-2026-12-31).

### G1403. Scatter charts of many points (2026-12-31)

- **What.** Up to 10,000 points each is drawn, past them a heat map of every row ([many-points.md](dev/many-points.md)), in Power BI's scatter chart and in BIcraft Scatter+.
- **Why it matters.** An author must know which points are shown, here and in Power BI.
- **Done (2027-01-01).** The points of the cells past a set end of an axis are counted under the heat map (`points_past_the_end_of_an_axis_are_counted`, lot `own-visuals-exact`); the number of points that a theme sets (`visualStyles`, `general.dataVolume`) is read as the chart's own, which wins (lot `tidied-up`).
- **Done (2027-01-02, branch `claude/images-icons-and-charts`).** A play axis, "Show value as" and visual calculations have a heat map of every row, at the values shown; the small multiples a file may give one (Power BI offers none on a scatter chart) a sample in which each panel keeps its own points ([many-points.md](dev/many-points.md)).
  A heat map in each panel is not drawn. Tests: `points_worked_out_later_are_a_heat_map_of_every_row_too`, `each_small_multiple_keeps_its_own_points`.
- **Left, for Desktop.**
  1. What `general.dataVolume` holds: BIcraft reads it as the number of points, as the public theme schema words it. A file saved there with the setting changed tells.
  2. That Desktop leaves the annotation `BIcraft_ScatterDrawing` in a file it saves.
  3. BIcraft Scatter+ 2.5.0.0 and later: the heat map, the words under it, and whether asking for more rows than the 30,000 of one data view (`fetchMoreData`) is worth its wait.
- **Kept.** Each of more than 10,000 points asked for one by one passes the limits of time: the chart says "slow to draw" and the heat map is one click away ([figures](dev/visuals-speed.md#ten-thousand-points-2026-12-31)).
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1403-scatter-charts-of-many-points-2026-12-31).

### G1385. A page that refreshes by itself: what is left (2026-12-31)

- **What.** `report.live_refresh` asks the live sources of a page again at an interval. Power BI Desktop has one more thing on its [Page refresh card](https://learn.microsoft.com/power-bi/create-reports/desktop-automatic-page-refresh).
- **Why it matters.** An interval chosen in BIcraft is not Desktop's.
- **Left.**
  - **In Desktop**: how it writes the interval (`duration` is a text, by the published theme schema). BIcraft reads `[days.]hours:minutes:seconds` and never writes the card.
    Also in which form it writes the measure of change detection (read as a field of the report's own form, by its published schema), and how often it asks at most.
- **Done (2027-01-01).** A page whose card waits for a measure to change (`refreshType` `CDM`) asks the measure every `checkEvery` and its visuals when it changed, in the app, `view` and a server's pages.
- **Where.** `crates/engine/src/live_refresh.rs`, `direct_query.rs`.
- **Priority.** P3.
- **Before 2027-01-01:** [the former entry](history/gaps-told.md#g1385-a-page-that-refreshes-by-itself-what-is-left-2026-12-31).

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

### G1427. Answers that fresh drawn questions find wrong (2027-01-01)

- **What.** The random comparisons of the plan by blocks with the general evaluator, asked from seeds that no test uses, find these on the code of `day-0163` at db49007bf. None comes from the lot that found them, whose base answers the same. All are forms no report was seen to send.
  1. `SUMMARIZECOLUMNS(Sales[Tag], "a", COUNTROWS(FILTER(Team, ISBLANK(CALCULATE(SUM(Sales[Qty]))))))` gives no row where the evaluator gives twelve: the members without a sale are not counted. Model seed 7719031000, query 8 of the lists (`BICRAFT_FUZZ_SEED=7719031`, `lists_and_pages_answer_as_the_general_evaluator`).
  2. `COUNTROWS(SUMMARIZECOLUMNS(Prod[Cat], Sales, "@x", AVERAGE(Info[Grade])))` in the subtotals of `ROLLUPADDISSUBTOTAL`, under a filter that leaves no sale, gives 1 in three rows where the evaluator gives no row. Seed 50112877003, query 12 of the levels (`levels_drawn_answer_as_the_general_evaluator`).
  3. `MAXX(CURRENTGROUP(), [v])`, `v` being an `IF` between a decimal column and a whole one, gives whole numbers past 2^53 as doubles: 4.611686018427388e18 for 4,611,686,018,427,387,905. Which one is right is for Power BI Desktop to say: the type of the `IF` is decimal. Seed 50112877000, query 15 of the passes (`rows_read_in_one_pass_answer_as_the_general_evaluator`).
  4. Errors of divisions, in columns of edges (`every_way_gives_the_same_error_for_the_same_cell`, `BICRAFT_FUZZ_CASES=9000`, seeds 88, 601, 4242001 and 99120034). `AVERAGEX(T, COALESCE(T[C], 2) / (T[C] - T[P]))` is a division by zero where the evaluator gives a number, as is `PRODUCTX` of `COALESCE(T[N], 2) / (T[N] * CURRENCY(T[R]))`; the other way round, no error is told where the evaluator has one: `SUMX(T, (9007199254740993 + T[C]) / T[P])`,
     `SUMX(T, (T[P] * 9007199254740993) / (T[W] + T[N]))`, `AVERAGEX(T, T[C] * T[R])` past the largest amount. Nine expressions of 36,000.
- **The versions people have (2027-01-01).** Asked of the programs of 0.16.1 and 0.16.2, with the answers counted apart from the engine:
  1. Right in both: the very model and question give the twelve rows, and 900 questions of the same kind to each (members without a sale, one-to-many and many-to-many, filtered one way or both, up to 300,000 sales and 20,000 members) have no wrong figure. The fault came with the work on 0.16.3: it is to be corrected before that version.
  2. Not met in either, in 1,296 questions of such subtotals where no row is.
  3. In both: past 9 quadrillion the last digits of a whole number are lost when `IF` chooses between it and an amount.
  4. In both, at the edges alone (amounts near 922 thousand billion, or a zero or a blank under a division): an error where a number is due, or a number where an error is. No figure of ordinary amounts was wrong in 840 drawn models.
- **Want.** The first two and the fourth are corrected, each with a test; the nightly run draws its seeds from the date, so that such forms are met.
- **Done (2027-01-01, lot `members-without-a-sale`), for 0.16.3.**
  1. The first form was corrected by ed2db300b, merged after this entry was written: rows of a table that reach the facts by a many-to-many relationship filtered one way took the place of the group on its column, so that each group was given the sales of all. With that line put back, the question gives no row again. Members without a row are now drawn in every form: `ISBLANK`, `= 0`, `NOT`, `ISEMPTY`, `EXCEPT`, a measure, a variable, an iterator, subtotals, a filter on a measure.
  2. The second was wider than the subtotals it was found in. A `SUMMARIZECOLUMNS` written in a measure, under the rows of a table (`Sales`, `FILTER(Sales, Sales[Qty] > 3)`), was filtered by the columns of that table alone, not by what its rows lead to: counts of products, prices, stocks or dates there were those of every product or date, in ordinary data too. Corrected where the filter is made (`under_filters_of`, `preview_eval_batch_cells.rs`). `CALCULATE`, `ALLSELECTED` and a grouping of one cell were read for the same fault and are right.
  4. Two faults, in every version so far: an amount past 922 thousand billion divided by an amount that is zero or blank gave a number, not the error that a smaller one gives (`preview_currency.rs`, shared by every way); and by the row-by-row evaluator of visuals, an average of amounts whose sum is past 128 bits gave a number. The errors told where a number seemed due, all of `COALESCE(amount, 2)` divided by zero, are right: its 2 is an amount ([one type](formats/dax-functions.md#one-type-for-an-expression)), which the evaluator of the tests does not know, and the comparison now says so.
- **Left.**
  - Form 3 waits for Power BI Desktop.
  - The nightly run draws its seeds from the date, so that such forms are met.
- **Where.** Form 3: `crates/engine/src/preview_eval_batch_fold.rs` (to be confirmed). The nightly run: `xtask/src/heavy.rs`.
- **Effort.** S each (estimated). **Priority.** P3, once P1: what is left is a question for Power BI Desktop and the nightly run.

### G1486. The Windows part of the nightly run stops at its time limit: what is left (2027-01-01)

- **What.** The nightly run of 2027-01-01 on 0.16.2 had parts stopped at their 120 minutes on Windows. Its other findings (three drawn questions, four tests of the window, lints) are corrected: below.
- **Done in the workflow (2027-01-02), to be seen on the next nightly run.** Windows Defender leaves the build alone, as in `tests.yml`; Windows has five parts; the last Linux part draws the window with a graphics card in software (`mesa-vulkan-drivers`).
- **Left, to be seen:** whether `a_crash_leaves_edits_the_next_window_recovers` fails on Windows again. It passes on Linux, 30 times in a row beside a build. What it says when it fails was not kept here; a wait of a minute that ends too soon is likely, for two other tests of the window did so beside the engine's tests. The waits are of three minutes now.
- **Where.** `.github/workflows/nightly.yml`; `xtask/src/heavy.rs` (`share`); `apps/bicraft-desktop/src/tests/recovery_tests.rs`.
- **Effort.** S (estimated). **Priority.** P3, once P2: no figure is in doubt any more.
- **Done (2027-01-02, lot `drawn-questions-settled`).**
  1. `the_plan_asks_no_more_beside_aggregation_tables`, seed 268742665, `VAR t = [Units] EVALUATE SUMMARIZECOLUMNS(Prod[Id], Sales[Paid], "v0", [Share], "v1", [Share] - t)`: two rows is right, and was BIcraft's answer. `Prod` is imported and has no row; the sales stay at their source, so their relationship to it is limited and gives it no blank member ([Learn](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand#limited-relationships)). The aggregation tables are imported, and theirs is a regular one: the keys that `Prod` lacks give it a blank member.
     `[Share] - t` is a blank less 173 there, for each of the two values of `Paid`: two rows at -173. The comparison was wrong: it asked an imported model without these tables. It has them now.
  2. `user_defined_aggregations_answer_as_the_detail_table`, seeds 1514057761 and 1514057818: no figure was wrong. Past the number of groups that a total is filtered by (a million; 50 in the tests), a total is not computed, and the rows stand for it where they add up to it. Answered by an aggregation table they add up too, and the visual said that the total was missing: the tables grouped by were looked for around the detail table, not the one that answered (`adding` in `preview_eval_adds.rs`, which tables, matrices, charts and waterfalls all ask).
  3. `drawn_roles_over_a_fake_source_keep_the_rows_of_its_tables_imported`, seed 286654599: the role reads `RELATED(Cat[Rank])` through a limited relationship, which is an error; every question is refused on both sides, and no row is shown. The table read to judge the role was not told, and the test took it for a table read without a condition. It is told now.
  4. Each seed is a test, seen failing before: `a_summary_gives_an_imported_table_its_blank_member`, `a_total_that_rows_of_an_aggregation_table_add_up_to_is_not_missing`, `a_role_that_fails_tells_what_was_read_for_it`.
  5. The tests of the window. `redact_shots` and `import_notes_shots` looked for words that the window no longer has; `hover_shots` read the page that the file was closed on, which it opens on since G936. Five more were out of date since (`buttons`, `mobile`, `maps`, `shapes`: the tabs of the format pane; `kept`: the version of a kept table), and `workbook` and `redact` needed a system with dialogs. All are corrected; the window itself was right.
  6. Two of the three Windows parts compiled the engine with the limits that ship in the middle of their lists, then again as before: four builds of the engine and of all that holds it. These runs are together now, first in one part: one build more. The comparisons of figures are still asked first.
  7. Rust 1.101 finds no lint in the engine, its tests, the drawing and `xtask`: the five named, and five more in the last two.

### G1479. What a visual shows, beside its query: what is left (2027-01-01)

- **What.** Every kind of visual is compared with the query that says the same: groups, filters, clicks, live sources, nine shapes of model ([what a visual asks](dev/visual-queries.md)). Each difference found was corrected ([G1328](history/gaps-done.md#g1328-a-group-that-a-measure-filter-leaves-out-comes-back-beside-allselected-2026-12-31-closed-2027-01-01)). What follows was not compared, or is kept.
- **Why it matters.** A figure that no error signals: the reader believes it.
- **Left.**
  - **The lit part of a visual with visual calculations, "Show value as", sparklines or a field parameter, or in a model with a calculation group,** is read as the visual filtered by the click: a group outside the click shows nothing lit, where a total of everything or a constant has a value there (`compute`, `crates/engine/src/preview_lit.rs`). S to M.
  - **Pairs excluded among more than 250,000 combinations** of the values of their columns filter the rows of the facts, as before: a measure of another period then leaves out too much in the groups of a pair excluded (`MAX_COMBINATIONS`, `crates/engine/src/preview_eval_together.rs`). S.
  - **Not compared**: clicks under a role, a calculation group or a bridge; a hierarchy bound as one field. The nightly run draws more cases of what is compared, not these. S.
  - **The lit part, over a live source, of a combo with a legend filtered by a measure** is read the same way: its groups are those that have a column, and the source is not asked for them apart (`compute`, `preview_lit.rs`). S.
  - **See records of a visual filtered to its first N, under several marks of two tables**, ranks the members with each read alone (`top_arg`, `preview_records.rs`), where the visual groups by them: a member whose mark has no sale may be among the first. S.
  - **`visual.rows` of BIcraft Matrix** gives the totals of as many columns as rows were asked; the window reads it whole. S.
  - **Waits for Desktop**: the filter it writes for an Exclude of pairs over two tables; which members of a tree's level a filter on a measure keeps (the root has the groups of all its columns), and whether a tooltip's value keeps one; a table filtered by "less than" on a measure it does not show, where the measure is blank; whether a visual has figures when its measure fails only in groups that its filter leaves out (ours says the error).
  - **A tooltip that is zero, lit by a click in a combo chart with a legend**: bars `[Until]` by `Land[Zone]`, line `[Zone]`, tooltip `[Plus]` (`[Total] + 0`), filtered by a measure. In the zone that the click leaves without a sale the query says 0 and the chart has nothing. Found on 2027-01-01 by three more measures in the drawn cases, on the code before G1487 too. S.
- **Priority.** P3: nothing shown by default is known to be wrong.

### G1453. A filter on a measure of the report: what Desktop writes (2027-01-01)

- **What.** A measure kept in the report (`report_measure.add`) is taken by the commands wherever they name a measure of the model, and is written with the report as its source. What Power BI Desktop writes in the `From` of a filter on one was not seen.
- **Why it matters.** The author of a report over a published model has no other measures.
- **Done (2027-01-02, lot `small-things-authors-meet`).** Before, `visual.filter`, `visual.set_sort` and the Filters pane answered "no measure named".
  - **One place** (`crates/engine/src/report_measures_bind.rs`): an edit is made on a copy where the report's measures are the model's, then what it wrote of them gets its source ([pbir.md](formats/pbir.md#filters)). So filters, top N, sorts, conditional formats, titles and subtitles by a measure, a goal line and error bars,
    the mobile layout, `report.apply` and `report.extract` follow, and a reader's sort and filter (`view.interact`, within what a server's roles show). Without a model in the session too.
  - **Looked at one by one** and corrected: a button's address and tooltip by a measure (`visual.set_action`), a figure in a text box, a sparkline, the colour of a BIcraft visual by a measure. Right before: fields bound to a visual (`visual.bind`).
    Right before, as fields bound: a tooltip's fields, the goal of a KPI or a gauge. Right to take columns alone: page and report filters, drillthrough and tooltip pages. Right to refuse: field parameters and quick measures, which are of the model and cannot read the report.
  - **Found on the way and corrected**: a title, a button, a text box, a goal line or the end of an axis that such a measure gives had no value, in a file made elsewhere too (`bound_values.rs`); all read the expression by one function now (`own::named`).
  - **In the app**: these measures are in the Data pane under their table, with a menu of their own, so they are dragged onto the Filters pane or a well; they are in the forms, the conditional formatting, the analytics lines and the figures of a text box.
  - **Tests**: `report_measures_named_tests.rs` (each command writes and shows what it does of a measure of the model), `a_measure_of_the_report_filters_a_visual_from_the_data_pane`.
- **Left.** In Desktop, on a report over a published model or with a local model: a visual filtered by a measure of the report, and a top N by one; save as PBIR and read the `From` (`Schema`, its place, one alias or two). Then open one of ours. Needs Desktop. XS.
  The commands that do not take one yet are [G1527](#g1527-three-commands-that-do-not-take-a-measure-of-the-report-2027-01-02).
- **Priority.** P3.

### G1437. The least text of a group, and every column of the rows of one identifier: what is left (2027-01-01)

- **What.** Two kinds of questions the bench did not ask until 2027-01-01 ([G832](history/gaps-done.md#g832-the-bench-asks-the-forms-of-questions-it-lacked-and-opens-each-file-cold-what-is-left-2026-12-26-closed-2027-01-01)) take BIcraft far longer than their work asks. Right answers; 1 M rows, one thread, measured.
- **Left.**
  1. `SUMMARIZECOLUMNS(T[G], "a", MIN(T[Text]), "b", AVERAGEX(T, LEN(T[Text])))` over a text of many values: 295 and 268 ms (two drawn models), 0.72 s over the 9.6 M rows of a real set. Looked at on 2027-01-02, over a drawn million of nearly as many texts (development build, four threads busy elsewhere): 58 ms for both, 51 for the length alone and 4 for the least alone, which is looked for among the ids already. The length is made once for each distinct text already (`Op::Len` in `preview_eval_batch_blocks.rs`), so what takes the time is to read a million texts where they are compressed; where the store knew how long each is, they would not be read. M (estimated).
  2. `SELECTCOLUMNS(CALCULATETABLE(T, T[Id] = x), …)` with a dozen columns, a few rows: 9 ms a question on two threads, the mean of sixteen models. Looked at on 2027-01-02 in the same way: 20 ms the first time the columns are read and 3 ms after, of which 1 finds the rows; one column in the place of twelve takes as long after the first time. So the time is that of columns opened for the first time, all their rows for four. S to M (estimated).
     Tried on 2027-01-02 and dropped: the columns shown read in the rows kept alone, as `TOPN` has them (`shown_alone`). One customer's rows, file just opened: 12 M rows 169 → 143 ms on 4 threads and 449 → 362 on one, but 3 M rows 47, 28 and 83 → 54, 28 and 79 on 4, a column being one or two blocks there; where the filter keeps thousands of rows, up to
     14 % longer, since how many is known too late to read the columns beside the filter's. The column of the identifier, read whole, is most of the time.
- **Where.** `crates/engine/src/preview_eval_text.rs`, `preview_eval_batch_fold.rs` (1), the lists of rows of the plan by blocks (2); the questions: `xtask/src/engine_unseen/forms.rs` (`Lengths`, `WholeRows`).
- **Priority.** P3.

### G1489. What Power BI Desktop answers to `ALLSELECTED` beside pairs, where the questions of G1487 do not tell (2027-01-01)

- **What is left.** On `crates/engine/tests/documented/shop.bim`, PAIRS being those of [G1487](history/gaps-done.md#g1487-a-filter-on-pairs-of-columns-of-two-tables-is-undone-by-allselected-of-one-of-them-where-the-query-has-groups-2027-01-01-closed-2027-01-01), Power BI Desktop 2.161.851.0 on 2027-01-01 says what no rule gives. Rows: groups, `[Total]`, then what is asked.

  | Question | Setting of the model | Desktop | BIcraft |
  |---|---|---|---|
  | `SUMX(VALUES(Town[Land]), CALCULATE([Total], ALLSELECTED(Cal)))` under PAIRS, by land | none, *automatic*, *coalesced* | DE 96, **136**; FR 276.5, 276.5 | DE 96, 96; FR 276.5, 316.5 |
  | the same by land and year | each of the three | DE 2008, 96, **136**; FR 2007, 170.5, **276.5**; FR 2009, 106, **276.5** | DE 96; FR 316.5 twice |
  | `COUNTROWS(FILTER(ALLSELECTED(Cal), TRUE()))` under `FILTER(Sales, Sales[Qty] > 1)`, by land and year | *independent* | DE **3**; FR 6 each year | 6 in each |

  The first two are *the years of the cell's land, for every land of the pairs* (136 is 2008 of DE and FR; NO, 7 in 2009, is not in 276.5). By year the same words would give 412.5, where Desktop has the land of the year. Told by whether the land is a group they fit; nothing says why. They are cases of `tests/documented/desktop.json`, marked `open`: the test says when one is given.
- **Done.** Ten of fourteen answers on branch `claude/pairs-answered-by-desktop`, then the rest by the model's value filter behavior ([G1501](history/gaps-done.md#g1501-filters-on-columns-of-one-table-are-not-made-one-as-the-models-value-filter-behavior-says-2027-01-01-closed-2027-01-01), where the answers are), on `claude/filters-as-the-model-says`: in a cell, a filter on several columns has the rows of the cell alone, unless the model is *independent*. The rule: [dax-functions.md](formats/dax-functions.md#filters-given-to-a-query-and-the-models-value-filter-behavior-2027-01-01).
- **Left in BIcraft**: a running total over `ALLSELECTED(Cal)` under pairs asks for its days member by member (`T::Shown`, `table_one_by_one`), about half a millisecond each: 128 ms for 629 cells asked twice. To be made for all the members at once. S.
- **Priority.** P3: what is left takes unusual measures, which no visual writes.

### G1490. The report's base theme changes BIcraft's own visuals in Power BI Desktop, over the identity (2027-01-01)

- **What.** A report made by `report.new` has the base theme `Fluent2-CY26SU11`. Power BI Desktop (2.161.851.0, 2027-01-01) gives the settings it has for every visual (`visualStyles."*"."*"`) to BIcraft's visuals as if the report had set them, and our visuals put such a setting before the identity. `bicraft-cli render` and the app do not pass them, so the author sees another picture.
- **Seen**, the two examples opened in Desktop beside `render --lang fr-FR`; the same file without its `baseTheme` is as our render:
  - `examples/visual-motifs.json`: the ring's legend goes from the side to the bottom, where it holds fewer names ("+1"); gridlines stand behind the histogram although the identity says `ground.grid: none`; on the dark page the axis and legend labels are a grey hard to read (Marimekko, histogram).
  - `examples/visual-patterns.json`: the same three.
  - Beside them: a visual alone in `report.new` has its legend at the bottom (ours: on the side or at the top) and a subtitle written by Desktop ("par Kind et Country"); Scatter+ shows no axis title; the boxes of the box plot lose their outline.
- **The settings passed**, read in the visuals themselves: our own script, in a copy of the file, kept the `metadata.objects` it was given (the dark page of visual-motifs, and Scatter+). Only properties that our capabilities declare come:

  | Object | Property | Value | Effect in our visuals |
  |---|---|---|---|
  | `legend` | `position` | `"Bottom"` | the place of the legend |
  | `legend` | `showTitle` | `false` | |
  | `valueAxis` | `gridlineColor`, `gridlineStyle` | `#F0F0F0`, `"solid"` | gridlines over `ground.grid: none` |
  | `valueAxis`, `categoryAxis` | `labelColor` | the theme's secondary text: `#616161`, `#4F5B6E` under the identity's theme | over `names.color` and `values.color`: hard to read on `#17211E` |
  | `valueAxis`, `categoryAxis` | `fontSize`, `titleFontSize` | `"10.5"`, a text | over `names.size` and `values.size` |
  | `valueAxis`, `categoryAxis` | `showAxisTitle` | `false` | no axis title |
  | `plotArea` | `transparency` | `0` | |
  | the container's `subTitle` | `show` | | a line more above the visual |

  (`labelColor` of the legend, which `theme_fluent2.rs` has, was not passed.)
- **Decided (the lead's choice, 2027-01-01, can be undone).** What the author chose, an identity or a setting of the visual, wins over the base theme; the theme serves only what is not set.
- **Done (2027-01-01).** `identity.apply` says the identity by the older settings too, in the theme under each visual's type or in the one visual, and takes them away with it ([visual-identity.md](formats/visual-identity.md#over-the-base-theme)); test, seen failing without it: `an_identity_wins_over_the_base_theme`. The two examples in Desktop, light and dark pages: no gridline behind the histogram, the legend of the Marimekko at the top, the labels of the axes readable on the dark ground, the legend of the ring where the ring puts it. Two identities for a whole report (Comic and Night) there: as `render`
- **Done (2027-01-02, branch `claude/as-the-author-saw-it`).** `render` and the app give BIcraft's visuals what the theme sets for every visual, as the table says: the properties our capabilities declare, where neither the visual nor its type sets them
  (`theme::with_styles`, [visual-identity.md](formats/visual-identity.md#over-the-base-theme)). A visual without an identity has its legend at the bottom, no axis title and the title and subtitle that Power BI writes ("by Kind and Country"). The sizes of a theme's texts are left aside, as they come as texts there.
  The places where the author chose and the base theme won: what a BIcraft Spec says of its legend, axes and gridlines is said in the visual too (`visual.set_spec`), and `report.update_visuals` says over the base theme the identities and the specs of an earlier BIcraft
  (`said_over_theme` in its answer); every report made before 2.7.0.0 is told to run it.
- **Left, for Desktop.**
  1. The same file there and here: a page of our visuals without an identity, a Spec with a legend at the right and axis titles.
  2. The boxes of the Box plot lost their outline there; here they keep it. No setting of the table explains it.
  3. Whether the sizes of a *custom* theme reach our visuals as numbers; they are left aside here.
- **Priority.** P3: to be seen again; nothing known is drawn otherwise but the outline of a box.

### G1493. Small differences of the showcase reports in Power BI Desktop (2027-01-01)

- **What.** The five showcase reports and Inspiration, opened in Power BI Desktop 2.161.851.0 in French on 2027-01-01, every page, beside `render`. All open and every visual draws. What is not as here:
  - **Inspiration, "Colonnes et courbe"**: the columns of the combo chart keep the default blue there.
  - **Inspiration**: the value chosen in a slicer ("Vital") is selected in `render` and not in Desktop.
  - Labels of the treemap and of bars placed otherwise; the matrix of annual-letter, page 2, a little otherwise.
- **Not a fault.** Power BI's own maps are switched off in that Desktop, so their places are empty.
- **Done (2027-01-02, branch `claude/as-the-author-saw-it`).**
  - **Text boxes.** A line of a text box has the height of its font, as in Desktop (Segoe UI 1.33 times its size, where every font had 1.25; `text_lines.rs`), in the renderer and in the HTML page. A box whose text is too tall is noted by `report.render`, and a test
    asks it of every template, in both languages, on a page and on a phone. The check finds the reports that showed a scroll bar there; 2 px to spare are asked, which Museum lacked. 92 boxes of eight reports have their height, and those of their phone pages.
  - **Marathon** gives its filter pane its own colours; a test asks 4.5:1 of every template.
  - **The names of the fields** are written in the visuals in the language of the template, for Desktop shows a field under its name in the model.
  - **"(%) (%)"**: Power BI writes the unit of a slider after its name; the name has none any more.
  - **The line of a ring**: a name of which one letter was left is no longer written, and where the words have no room it says "Approximate total" and not "+1".
- **Left, for Desktop.** The five reports and Inspiration opened again there.
- **Priority.** P3: looks.

### G1495. Which groups Power BI Desktop lists beside pairs, where its answers of G1494 do not tell (2027-01-01)

- **Waits for Desktop.** On `crates/engine/tests/documented/shop.bim`, with a value that every group has (`"n", COUNTROWS(ALL(Sales))`). Each has the answer that BIcraft gives now, which is a choice:
  1. `SUMMARIZECOLUMNS(Good[Item], Cal[Year], TREATAS({("Tools", 2007), ("Wood", 2008)}, Kind[Kind], Cal[Year]), …)`: the item leads to its kind and is no column of its table. Every item beside every year of a pair, as a filter on `Kind[Kind]` alone does not narrow the items.
  2. `SUMMARIZECOLUMNS(Sales[Qty], Cal[Date], TREATAS({(1, 2007), (2, 2008)}, Sales[Qty], Cal[Year]), …)`: a quantity sold in the year of its pair has every day of that year, those when it was not sold too; one never sold in that year has none.
- **Why it matters.** Such a group has a row only by a measure that gives a value without its sales (a running total, a share of everything).
- **Want.** The answers as cases of `tests/documented/desktop.json`, then the rule in [dax-functions.md](formats/dax-functions.md#filters-windows-and-roles-as-desktop-answers-2026-12-28) told for them.
- **Priority.** P3.

### G1500. A page given a colour is lighter in Power BI Desktop (2027-01-01)

- **What.** `page.format` with `background_color` `#1F1F1F` alone writes the colour without a `transparency`. Power BI Desktop (2.161.851.0, 2027-01-01) then shows the page `#3B3B3B`; `render` shows `#1F1F1F`. With `transparency` 0, as the pages of `examples/visual-motifs.json`, the colour is the one asked.
- **Done (2027-01-02, branch `claude/as-the-author-saw-it`).** A colour given to a page or its wallpaper (`page.format`), to its filter pane or the pane's cards (`page.format_filter_pane`), says `transparency` 0 where the page says none; with the colour it goes. A page
  whose file gives a colour alone, under a Fluent 2 base theme, is drawn with an eighth of white: `#1F1F1F` is `#3B3B3B`. Looked at too, and right: the container of a visual and its plot area, whose transparency the base theme says; the page of an identity, of a pattern and of every template,
  which say 0.
- **Left, for Desktop.** That a second colour is as light there (one was seen: 12.5 % is what gives it exactly); a page with a colour alone and an image, and one without a base theme, are drawn as before.
- **Priority.** P3: a shade, seen on dark pages. S.

### G1511. The packaged scripts slower than in 0.16.2 (2027-01-01)

`cargo xtask visuals-speed` with a Chromium, 0.16.2 and 0.16.3 in turn on one machine, twice: BIcraft Scatter+, which draws every one of its 10,000 points since 0.16.3 (370 marks before), passed the limits, and 109
measures of 462 were slower by more than a tenth and a millisecond.

- **Done (2027-01-01, branch `claude/as-quick-as-0162`; the scripts are 2.6.2.0).** What they shared: each number of a tooltip or of a name was turned into its 15 digits twice, and its format read again for each (`format.ts`). Then, for
  all: new elements are copies, a filter leaves the marks that stay (`sheet.ts`), the line under the pointer is a drawing of its own (`near.ts`; 42 ms of painting a move, and none), the ids of *Other* and of a cell are made when it is chosen.
  The map reads its smaller towns and its near outlines when they are needed. Figures and method: [visuals-speed.md](dev/visuals-speed.md#the-packaged-scripts-after-0163-2027-01-01).
- **Left.**
  - Scatter+ at 10,000 points is under the limits, not at the aims of 100 ms for a first drawing and 50 after a filter: 178 and 66 on a cloud machine (222 and 107 before). Some 110 ms of the first are Chromium's, making, styling (38 ms) and painting 10,000 elements; less asks for fewer elements, and
    each point is one the keyboard and a screen reader reach.
  - The map's script takes 31 ms to load for 17 (38 before): it carries 3.3 MB of text, for 1.2, since it knows small towns and postal codes. Loaded and drawn it is there sooner than in 0.16.2. The other scripts are a tenth longer, and load 1 to 2 ms later.
  - A click takes 1 to 3 ms more on the dumbbell, the bullet and the box plot: the keyboard goes on from there.
- **Priority.** P3: nothing passes a limit. S for the map (its text packed), M for fewer elements.

### G1503. What Power BI Desktop was not asked of the value filter behavior (2027-01-01)

- **Waits for Desktop.** The rule of [G1501](history/gaps-done.md#g1501-filters-on-columns-of-one-table-are-not-made-one-as-the-models-value-filter-behavior-says-2027-01-01-closed-2027-01-01) is followed as it is worded where no answer tells. On `crates/engine/tests/documented/catalog.bim` (no setting) and `shop.bim`, each with what BIcraft gives now:
  1. **Two years and two colours, by year**: `SUMMARIZECOLUMNS('Catalog'[Year], TREATAS({2023, 2024}, 'Catalog'[Year]), TREATAS({"Red", "Blue"}, 'Catalog'[Colour]), "a", [every year])`. Both parts of the rule: 2023 has both colours, 11111; 2024 has Red alone, 111. Without the second part, 11111 twice.
  2. **Three columns**: the same with `TREATAS({"A"}, 'Catalog'[Product])` and no group, for 2024: Red A is the only product, so 11.
  3. **A group on a column that the filter does not have**: by product under the year and the colours, `CALCULATE([m], ALL('Catalog'[Year], 'Catalog'[Product]))`: Red, 111, for A and for B. By month under PAIRS of a land and a year, `CALCULATE([Total], ALL(Cal))`: every pair's lands, 412.5.
  4. **Two tables that lead one to the other** (a product and its kind, `Good` and `Kind` of `shop.bim`), a filter on each: two filters.
  5. **A filter of the filters pane** (visual, page, report) beside a slicer on the same table, and a filter on a measure beside a slicer: one filter.
  6. **A role's filter** on one column and a slicer on another of the same table: the role hides rows and is no filter of the query.
  7. **DirectQuery**: as the same rows imported.
  8. **The part that a click lights up**, the click on a column of the slicer's table: two filters, for the click is one of a `CALCULATE`.
- **Why it matters.** A figure that no error signals, in a report whose measure takes a filter away.
- **Want.** The answers as cases of `tests/documented/desktop.json`, in the words of its `says`.
- **Priority.** P3: nothing is known to be wrong.

### G1469. A KPI has a row for a value that its indicator lacks, where SQL has none (2027-01-01)

- **What.** `pages_show_what_sql_gives` (`bicraft-engine-tests`, suite `report`) fails on `day-0163` at 263c88ebf for one of its 483 cases, `sensors 1.L3 KPI`: indicator `[Alerts per reading]`, trend `Alert[Severity]`, goal `[Total weight]`. The page has a third row, `high`, without an indicator and with the goal (325), which no severity filters. The figures written from SQL have `low` and `mid` alone.
- **Why it matters.** A KPI says the value of its last row: with `high` in the trend it could be a blank one. Here the values told are not compared, the rows being apart first.
- **Left.** Which of the two is right: a query of the three fields has the row, as a table would, and only Power BI Desktop says whether a KPI keeps it. Then correct `cases.json` or the rows of a KPI. Seen by lot `long-tables-again`, which changed nothing of it: the same on its base. S.
- **Priority.** P2: a suite of the gate fails.

### G1497. The products of amounts that `SUMX` adds up are rounded otherwise in Power BI Desktop (2027-01-01)

- **What.** On ten amounts 0.0001, 0.0003 … 0.0019 (`crates/engine/tests/documented/halves.bim`), `SUMX(Hlf, Hlf[a] * 0.5)` and `SUMX(Hlf, Hlf[a] / 2)` are 0.0054 in Power BI Desktop 2.161.851.0 (2027-01-01) and 0.0055 here; `SUMX(Sales, Sales[Qty] * CURRENCY(0.0001) * 0.5)` on `shop.bim` is 0.0017 there, 0.0018 here. By 0.125 and by 0.45 both agree, and so does each row alone.
- **The rule found** (worked out, it gives the five sums): within `SUMX`, the amount is read as a decimal number, multiplied or divided, then rounded: `round((units / 10000 * x) * 10000)`, each step in doubles. So 0.0003 × 0.5 is 1.4999999999999998 ten-thousandths, and rounds down. A row alone is computed on the units, and is exact.
- **Why it matters.** More than was written here. A half needs no amount of three or four decimals: a price in cents by a rate of three decimals falls on one half the time. Worked out (2027-01-02) on 200,000 prices drawn between 0.01 and 100,000: by 0.825 the rule gives another ten-thousandth in 18% of the rows,
  by 0.0725 in 10%, by 0.055 in 6%, by 0.125 in 3%, the smaller one (by 0.0725 in six of ten); by 0.9, 0.15, 1.2, 0.196 or a third, in none. If the rule holds there, `SUMX(Sales, Sales[Price] * 0.825)` over a million sales is some 18 less in Desktop, of tens of billions.
- **Looked at again and left as it is (2027-01-02, lot `small-things-authors-meet`): the paths cannot be made to agree on what is known.**
  - Desktop answered for a product or a quotient written in `SUMX`, and for a row alone, which differ. It was not asked of the forms in between, which BIcraft reads as the same sum: a measure inside the iterator, a variable, an `IF`, `a * x + b * y`, the sum of an added column. Each evaluator turns one into another to read the rows once. To follow the five sums alone would give one figure for `SUMX(T, T[a] * 0.5)` and another for `SUMX(T, [Half])`, and an `AVERAGEX` that is not its sum over its rows.
  - No expression of DAX says the rule, so it cannot be one rewriting before all the paths: `SUMX(Hlf, CURRENCY(CONVERT(Hlf[a], DOUBLE) * 0.5))` is 0.0049 here, for `CURRENCY` rounds the exact double. It is a new operation in the plan (`preview_eval_batch_numbers.rs`), the store's blocks and vectors (`times`, `Do::TimesReal`, `Do::OverCur`), the judge of the tests and the M sent to a source.
  - Over DirectQuery nothing would read every row: the product is sent as doubles already (`Binder::round`, `preview_dq_row.rs`), and could be sent so. But Desktop writes its own SQL there and the source rounds, so that its answer is not that of an import, and was not asked.
- **Left: asked of Desktop first**, on `halves.bim`, each beside 0.0054 (the rule) and 0.0055 (ours): `SUMX(Hlf, [Half])` with `Half = MAX(Hlf[a]) * 0.5`; `SUMX(Hlf, VAR x = Hlf[a] * 0.5 RETURN x)`; `SUMX(Hlf, IF(Hlf[a] > 0, Hlf[a] * 0.5))`; `SUMX(ADDCOLUMNS(Hlf, "h", Hlf[a] * 0.5), [h])`; `SUMX(FILTER(Hlf, Hlf[a] > 0), Hlf[a] * 0.5)`;
  `SUMX(Hlf, Hlf[a] * 0.5 + Hlf[a] * 0.5)` (0.0108 or 0.011); `AVERAGEX(Hlf, Hlf[a] * 0.5) * 10` and `MAXX(FILTER(Hlf, Hlf[a] = 0.0003), Hlf[a] * 0.5)` (0.0001 or 0.0002); a rate held by a column; and prices of two decimals by 0.825. Then the first over DirectQuery to SQL Server. With these, M: one operation, in the places above.
- **Priority.** P2 (P3 before 2027-01-02): a figure that an everyday rate touches, by less than one part in a billion.

### G1498. What the answers of 2027-01-01 leave to ask (2027-01-01)

- **Waits for Desktop.** Each has the answer that BIcraft gives now. On `crates/engine/tests/documented/shop.bim`, but for the last two:
  1. `CALCULATETABLE(ROW("v", COUNTROWS(ALLSELECTED(Town[Town]))), Town[TK] IN {1, 3})`: 2, where two columns give 5 ([G545](history/gaps-done.md#g545-two-readings-of-the-all-functions-not-observed-2026-12-24-closed-2027-01-01)).
  2. A window function without a relation, `ORDERBY(Cal[Year], Cal[Month])`, under a filter on `Cal[Date]`: its months are those of the dates kept.
  3. `CALCULATETABLE(ROW("v", COUNTROWS(ALLSELECTED(Good[Item], Good[Tint]))), Kind[Kind] = "Tools")`: 2, the filter on another table being kept.
  4. `LOOKUPVALUE(Good[Cost], Good[IK], 99, 1.5) / 7`: 0.214285…, a decimal number ([G1056](history/gaps-done.md#g1056-the-type-of-coalesce-divide-and-lookupvalue-of-two-number-types-2026-12-28-closed-2027-01-01)). `AVERAGEX(Sales, RELATED(Good[Cost]) + Sales[Qty])` where every cost is blank: four decimals.
  5. On `lost.bim`, as two roles at once, "Lost" and one that keeps `Sales[Qty] = 1`: whether the blank family is listed. Not listed here ([G1053](history/gaps-done.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28-closed-2027-01-01)).
- **Why it matters.** A list one row longer, or the digits past the fourth decimal.
- **Want.** The answers as cases of `tests/documented/desktop.json`, then the rule.
- **Priority.** P3.

### G1516. An aggregation table answers for a detail table whose relationship is limited, with other figures for the blank member (2027-01-02)

- **What.** The facts stay at their source, a dimension and the aggregation tables are imported. The relationship of the aggregation table to the dimension is regular, that of the facts is limited (two sources). A key that the dimension lacks is then under its blank member where an aggregation table answers, and under no member where the facts do ([Learn](https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand#limited-relationships)). The same visual has other figures by who answers.
- **Seen**, by 2,400 drawn questions of `the_plan_asks_no_more_beside_aggregation_tables` (`BICRAFT_FUZZ_SEED=20270102 BICRAFT_FUZZ_CASES=2400`): 26 of them differ, in 13 of 200 models. The code before the lot `drawn-questions-settled` differs on 51: these but one, and those that its comparison judged wrongly. The live answer of that one (20270229, number 4) is the same before and after. Three, small:
  - 20270137, number 3: `EVALUATE ADDCOLUMNS(VALUES(Cat[Name]), "v0", [Lines])` gives 259 for the blank name, where the sales that lead to one are 198. Read apart: `Cat`, `Prod` and `Cal` are imported; with the aggregation tables the source is asked for nothing and the blank name has 259, without them it is asked for rows and has 198, as the same model imported.
  - 20270137, number 7: a column chart of `[Lines]` by `Cal[Date]` has a column without a date, 66 sales. The sales themselves show none.
  - 20270294, number 0: `SUMMARIZECOLUMNS(Prod[Name], Prod[Id], "v0", DISTINCTCOUNT(Sales[Tag]))` has one row, a blank with 8, for none.
- **Who is right is not known.** Learn says that hits based on relationships "require regular relationships", and not whether that of the detail table is one of them. BIcraft asks it of the aggregation table alone (`same_filters` in `crates/engine/src/preview_user_aggs.rs`: `reaches(…, false)`).
- **Waits for Desktop:** such a model, the facts in DirectQuery, the products and the summary imported, a product key missing among the products: the rows of a table by product, and whether the summary is hit.
- **To do.** If it is not hit: `true` in the place of `false`, and the facts are asked. It is the safer answer, as the one of the facts; it is slower for whoever imported the dimensions instead of setting them to Dual, hence not changed without an answer.
- **Beside it**, without a figure in doubt: one of the 26 differs by the words of an error alone (20270131, number 5), and two questions under roles are an error over imported tables and answered live, for what fails is not needed there (20270364, number 4: a role that fails beside one that lets every row in; 20270202, number 1: an amount too large in a group that the filter leaves out).
- **Where.** `crates/engine/src/preview_user_aggs.rs`; the comparison: `preview_eval_dq_asked_tests.rs`, `preview_eval_dq_roles_tests.rs`.
- **Effort.** S (estimated). **Priority.** P2: a figure that no error signals, where keys are missing in an imported dimension.

### G1527. Three commands that do not take a measure of the report (2027-01-02)

- **What.** `visual.heat_grid` (`measure: "[Plus]"`, `Plus` kept in the report) says that it "must be a measure"; `visual.analyze` (`measure`, `fields`) and `visual.replace_fields` (`to`) say "no measure named". Read in the code while [G1453](#g1453-a-filter-on-a-measure-of-the-report-what-desktop-writes-2027-01-01) was done.
- **Why it matters.** Small: such a measure can be put on a matrix, formatted, filtered and sorted without them.
- **Also.** A page of a DirectQuery report that Desktop refreshes when a measure changes: where that measure is the report's, it is not asked (`watch`, `live_refresh.rs`).
- **Left.** The first two ask figures of a visual that they make, where the measure must have its source (`read_cells` of `heat_grid.rs`; `chosen_measure` of `visual_analyze.rs`); the third compares the fields of a visual with the model (`target`, `field_swap.rs`). `Own` of `report_measures_bind.rs` gives all three the model to read and the source to write. S.
- **Priority.** P3.

### G1528. The greatest of two texts that sort alike is the one or the other (2027-01-02)

- **What.** `EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Team[Squad]), "v0", LEN(MAX(Sales[Tag]))), FILTER(Sales, Sales[Tag] <= "X"))`, over sales whose `Tag` is `strasse`, `1` and `straße`: 7 by the plan, 6 by the judge of the tests. The two words have the same place in the order of texts of the model, so either is the greatest; only their length, or a text shown, tells them apart.
- **Found** by `every_fast_path_answers_as_the_general_evaluator` with `BICRAFT_FUZZ_SEED=1229716 BICRAFT_FUZZ_CASES=1500` (its model 1229771, question 1, under a role), while [G1389](history/gaps-done.md#g1389-groupby-over-a-branch-of-amounts-and-whole-numbers-2026-12-31-closed-2027-01-02) was closed, which has no part in it: no column made in the question, no amount.
- **Why it matters.** Hardly: two spellings of one word in a column, and a measure that reads the greatest.
- **Left.** Choose one rule for `MIN` and `MAX` of texts that sort alike (the first row's, as a column keeps the first spelling), in the plan and in the judge, and ask Power BI Desktop: `MAX` over `strasse` then `straße`, and the reverse. S.
- **Priority.** P3.

### G1525. Rows that tie entirely come in another order in the first rows than in the whole table, where a column is sorted by another (2027-01-02)

- **What.** In a table visual with a column sorted by another whose values repeat, rows of equal places may not come in the same order when the first rows are made alone and when the whole table is: a page further down could then show a row twice and leave one out (not seen, read from the cause).
- **To see it.** `BICRAFT_FUZZ_CASES=800 BICRAFT_FUZZ_SEED=424242 cargo test -p bicraft-engine --lib rows_of_equal_places_come_in_one_order`: 11 tables differ, of the models drawn from 424298 and 424311. The same with the code of before this lot; the 240 tables of the usual seed agree.
- **Where.** The last key of a tie, in `preview_eval_leading.rs` and `preview_eval_first.rs`; the test is in `preview_eval_first_tests.rs`.
- **Priority.** P3: the values are right, and no row is lost when the whole table is shown. S.

### G1531. A difference of a difference loses its last digits when a live source computes it (2027-01-02)

- **What.** In an iterator sent to a source, `a - (b - c)` is written as `a + -b + c` (`terms`, `crates/engine/src/preview_dq_row.rs`). Beside a double the three are added as doubles from the left, where the rows imported take `b - c` first. Past 2^53 the figure is another: `SUMX(Sales, Sales[Weight] - (Sales[Qty] - Sales[Qty]))` over one sale of weight -8 and quantity
  4,611,686,018,427,387,905 is -8 imported and 0 from the source. Smaller numbers differ by their last digits at most.
- **Found by** `a_fake_source_answers_as_its_rows_imported`, `BICRAFT_FUZZ_SEED=15310013`, number 6; the only difference of 888 cases drawn from that seed on. The 2,400 cases of each of the seeds that the test draws by itself show none. Seen on the fake PostgreSQL server; the statement is the same on a real one.
- **To do.** Keep the parentheses where the terms are of two kinds, and a blank counted as 0 as now. Look at `a + (b - c)` and at the iterators of a role's condition, which are written by the same code. S (estimated).
- **Priority.** P3: whole numbers past 2^53 beside a double.

### G1532. A table whose query names a parameter that was removed answers with its older rows in the session, and with an error once opened again (2027-01-02)

- **What.** `model.remove_unused {"force": true}`, then `expression.remove {"name": "RangeEnd", "force": true}` on the test's PBIX whose table `Log` is refreshed by a range: `EVALUATE 'Log'` gives no row and a warning in the session ("the rows of Log are older than the model"), and "The import RangeEnd matches no exports" in a new session over the saved file.
- **Found by** the nightly run of `undo_gives_back_what_was_there_and_redo_the_changed_one` (`BICRAFT_FUZZ_CASES=1095`), case 710 of seed 1, start 4; the 1,094 other sequences pass. It fails so on `next` at 53a928e44 too.
- **To do.** Say which of the two is right: a table that can no longer be refreshed keeps the rows it has, with the warning, or has the error. Then one answer, in the session and after it is opened again. S (estimated). **Where.** the warning `older_rows`, and where a saved file's tables are read.
- **Priority.** P3: both say that something is wrong; the nightly run is red on it.

### G1533. A short loop shared with workers that sleep takes milliseconds on some systems (2027-01-02)

- **What.** Seen while G960 was done: 18 bitmaps of 75 KB put together, 0.1 ms of one thread, took 3 ms when shared with the workers, on 2 and 4 threads alike, in every question of a session whose workers were asleep (Linux 6.18, 4 processors of a virtual machine). A possible cause, not shown: the system starts a woken worker on the processor of the
  thread that waits for it, for a slice of its time.
- **Done.** Bitmaps are put together and counted on one thread under 2 MiB (`SHARED_WORDS`, `crates/scan/src/distinct.rs`): 3.1 → 0.65 ms in that question.
- **Left.** The other short loops of `crates/scan/src/pool.rs`: `worth` decides for some by the steps, others share whatever their length. A loop of two empty tasks after 0.1 to 2 ms of rest takes 44 to 50 µs at the median and 63 at most of nineteen in twenty on the same machine with nothing beside it; while a build ran, one in twenty took 2.3 to 4.2 ms. So the 3 ms need something more that a session has and that loop has not: to be found first, then measured on Windows and macOS. M (estimated).
- **Where.** `crates/scan/src/pool.rs` (`by_turns`, `linger`, `worth`).
- **Priority.** P2.

### G1535. The window says that it rests before the page has what a command changed (2027-01-02)

- **What.** In the browser a command is answered (`Update::Ran`) as its page asks for the new snapshot, and `ui.wait` (`idle`, `crates/ui/src/control.rs`) does not know that it is on its way. For a moment the window says that it rests, with the state from before.
- **Seen** in Firefox 162, at each of four runs: a file just opened or saved is not yet so for the next step (`a_page_open_for_days`), and a page just added is not there to turn to (`the_page_by_gesture`). Both fail alike with the shared places and the held-back frames of the lot `window-open-for-days` taken out. The cause was read in the code, and no correction tried.
- **Also.** Firefox's clock goes by whole milliseconds: the Performance analyzer shows 0 ms for a visual drawn in less. The test allows it there.
- **Why it matters.** An agent that waits and then acts can act on what was; a person sees the new state a moment later.
- **Want.** `idle` is false from the answer of a command that changed something to the snapshot that follows it. S.
- **Priority.** P3.
