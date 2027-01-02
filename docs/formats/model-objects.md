# Model objects authored from the Model view

Sources: Microsoft Learn ("Create and manage relationships in Power BI Desktop", the Autodetect,
manual creation and edit sections; "Object-level security (OLS)"), the public TMSL and TMDL references (roles,
perspectives), and BIcraft's own synthetic models. Nothing here
was compared with a file Power BI Desktop saved; each section lists what is unchecked.

## Autodetect relationships

`relationship.autodetect` (in BIcraft, the Model explorer's Relationships menu). Microsoft Learn
says Desktop looks at the column names of the tables, sets cardinality, cross filter direction and "make this
relationship active" from the data, and creates no relationship it cannot match with a high
level of confidence; at least one side of a relationship must hold unique values. BIcraft's
rules, applied in model order (tables, then columns):

| Rule | BIcraft |
|---|---|
| Match | Same column name (ignoring case and the digits that end it: `Pos2` and `Pos`, `Sx3` and `Sx2`) and same data type, not a date/time, in two different tables not related yet; calculation group tables are left out |
| Values | The two columns share at least one value in the session's data; none: passed over (`code: no_shared_value`) |
| One per pair | The first match of a pair of tables; the others are not proposed (a second relationship would be inactive) |
| Cardinality | Read from the session's data: one unique, non-blank side gives many-to-one (`fromCardinality` absent, the "one" side as `to`); both unique gives one-to-one (`fromCardinality: one`, the later table in model order as `from`) |
| Cross filter | Many-to-one single direction (Learn: "the most common, default direction"); one-to-one both (BIcraft only writes one-to-one in both directions, see `relationship.add`) |
| Ambiguity | One-to-one candidates are added first, then many-to-one ones; a candidate that, added active after the earlier ones, gives a table two filter paths to another is passed over (`code: ambiguous`) |
| No data | Passed over (`code: no_data`): there is nothing to infer the cardinality from |
| Name | A new GUID, as Desktop names relationships |

The preview (no `apply`) changes nothing; `apply: true` adds all candidates, or those `only`
names, in one undo step. Saves write ordinary relationships (TMSL `relationships[]`, TMDL
`relationship` blocks, PBIX `Relationship` rows), as `relationship.add` does.

**Unchecked.** How Desktop matches names (it may compare more than equal names, e.g. a key
suffix), which candidate wins between two matches of one pair, whether it creates an ambiguous
candidate inactive instead of leaving it out, and whether it proposes many-to-many.

## Manage relationships

Sources: Microsoft Learn, "Create and manage relationships in Power BI Desktop" (Create a
relationship manually, Edit a relationship, Configure more options, Wrong active relationship,
cross filter ambiguity) and "Apply many-many relationships in Power BI Desktop"; the public TMSL
and TMDL references (`relationships[]`: `isActive`, `crossFilteringBehavior`,
`fromCardinality` / `toCardinality`, `securityFilteringBehavior`,
`relyOnReferentialIntegrity`).

Learn describes the dialog: the list of relationships (an Active box per row, From and To as
Table (Column)) with New, Autodetect, Edit and Delete; the Create / Edit window with a table
picker per end, a preview of each table's data, the column chosen in it, then Cardinality (many
to one, one to one, one to many, many to many), Cross filter direction (single, both), Make this
relationship active, Assume referential integrity and Apply security filter in both directions.
It validates the relationship as columns are picked and offers the cardinality and direction the
data suggests. BIcraft's review (`relationship.add` / `relationship.set` with `check: true`;
without it the same rules refuse or warn):

| Rule | BIcraft |
|---|---|
| Suggestion | From the session's data: both ends unique → one to one, both directions; the second end unique → many to one, single; the first end unique → one to many, single (written as many to one with the ends swapped); neither → many to many, single |
| One side | A "one" end with duplicate (without regard to case) or blank values is refused (`not_unique`); neither end unique and not many to many is refused with Learn's rule that one of the columns must have unique values (`no_unique_side`) |
| Many to many | Allowed, with a warning (`many_to_many`) |
| Active | One active relationship between two tables, and none that gives a table two active filter paths to another. A new relationship without `active` is added inactive with a note (`made_inactive`); `active: true` is refused (`active_exists`, `ambiguous`), as an edit that makes it active or cross filters both ways into an ambiguity |
| Security filter both | Needs cross filtering both ways (`security_needs_both`); written `securityFilteringBehavior: bothDirections` |
| Referential integrity | Both tables DirectQuery or Dual, not many to many (`referential_integrity`); written `relyOnReferentialIntegrity: true` (TMSL, TMDL, the PBIX `Relationship` row) |
| Edit an end | `new_from` / `new_to` keep the relationship's name; a PBIX rebuilds its storage under that name (as a cardinality change) |
| Preview | The first five rows of each table through `table.rows` (stored data or partitions; a DirectQuery table shows none) |

**Unchecked against Desktop.** The exact messages and when each shows, the many-to-many cross
filter Desktop offers, whether it unticks or greys "Make this relationship active" when the
relationship cannot be active, whether Dual tables allow referential integrity, the number of
preview rows, and its confirmation before Delete (BIcraft deletes at once; Undo restores).

## Roles

Sources: Microsoft Learn, "Row-level security (RLS) with Power BI" (Define roles in Power BI
Desktop); the TMSL Roles object.

The Manage security roles dialog follows Learn's steps: a list of roles (New, rename, delete),
"Select tables", then "Filter data" with a default editor and "Switch to DAX editor"; the DAX
editor has completion and a check mark that validates the expression and an X that reverts it;
"Switch to default editor" warns when the filter cannot be shown there (Cancel keeps it); Save.

| Rule (Learn) | BIcraft |
|---|---|
| A role name cannot contain a comma | `role.add` and `role.rename` refuse one |
| The filter returns True/False for each row | `role.check_filter` validates it as a row filter of the table (its row context); a result that is not True/False is a warning (`runtime-non-boolean-filter`) |
| The check mark validates without saving | `role.check_filter` changes nothing; Save runs `role.set_filter`, which refuses invalid DAX unless `force` |
| Some filters (e.g. `USERPRINCIPALNAME()`) need the DAX editor | Such a filter opens in the DAX editor; switching back asks first and drops it |

`role.rename {name, new_name}` renames `roles[].name` (unique, case ignored); its table
permissions stay, and View as follows the new name. TMDL, TMSL and PBIX keep it
(`crates/engine/tests/model/manage_roles_tests.rs`).

`role.set {name, description?, model_permission?}` writes `roles[].description` (TMSL) and
`roles[].modelPermission` (`none`, `read`, `readRefresh`, `refresh`, `administrator`, the TMSL
spellings; the case of the value given is ignored), for the Model view's Properties pane of a
role. TMDL and TMSL keep both. Which of these fields Desktop's own Properties pane offers for a
role was not checked.

The default editor's rows are column / condition / value joined by And or Or, written as DAX
read left to right: `[C] = "x"` (a number, `TRUE()`/`FALSE()` or `DATE(y, m, d)` when the column
is of that type and the text reads as one), `<>`, `>`, `>=`, `<`, `<=`, `CONTAINSSTRING([C], "x")`,
`ISBLANK([C])` and their `NOT`; `a || b && c` is written `(a || b) && c`
(`crates/ui/src/role_filter.rs`). A saved filter of that shape reads back into rows.

**Unchecked against Desktop.** The conditions Desktop's default editor offers and the DAX it
writes for them, how it joins And and Or, its messages, and whether a draft survives a change of
table (BIcraft drops an unsaved draft when another role or table is chosen).

## Object-level security

Sources: Microsoft Learn, "Object-level security (OLS)" (Fabric / Power BI) and "Analysis
Services tabular model object-level security"; the TMSL Roles object.

`role.set_permission {role, table, column?, metadata_permission}` writes
`roles[].tablePermissions[{name, metadataPermission}]` for a table and
`…columnPermissions[{name, metadataPermission}]` for a column, with `none` (hidden from the role)
or `read` (visible); `null` (or `default`) removes the setting, and a table permission left with
nothing (no filter, no permission) goes. TMDL writes them as `tablePermission T` /
`metadataPermission: none` and `columnPermission C` blocks; PBIX keeps them in its
`TablePermission` and `ColumnPermission` rows (round trips in `crates/engine/tests/report/ols_tests.rs`).

| Rule (Learn) | BIcraft |
|---|---|
| "Table-level security cannot be set for a model if it breaks a relationship chain" | `metadata_permission: none` on a table related to two or more other tables is refused |
| Measures that reference a secured table or column are restricted | Under View as, reading the object fails, so a measure that reads it fails too; under View as and the server's model roles the `INFO` functions (and, for model roles, the snapshot's model part) leave out the secured objects and the measures that read them, directly or not (`role_metadata.rs`) |
| A visual using a secured object shows the message of a missing object | Under View as the visual's error reads "cannot find column 'T'[C] (object-level security)" |
| RLS and OLS cannot be combined from different roles (an error at query time) | View as with a role that filters rows and another that secures objects fails every read |
| "Relationships that reference a secured column work provided the table the column is in is *not* secured" | The relationship filters as before; no name reads the key (since 2026-12-29, [G1080](../history/gaps-done.md#g1080-every-way-a-reader-is-told-something-judged-with-a-twin-2026-12-29-closed-2027-01-01); such a relationship failed until then) |
| "It's as if the secured tables or columns don't exist" ("Object-level security (OLS) with Power BI") | A table is read without its hidden column: `EVALUATE Product`, See records, a table given to `TOPN` or `UNION` (since 2026-12-29; refused until then). A column sorted by a hidden one is in its own order |

A query that defines a column under the name of one its reader's role hides is refused, as in Power BI Desktop 2.161.851.0
(2026-12-29): the name is taken. The words name the column that the query wrote, and nothing of the hidden one.

Several roles: an object is hidden only when every role chosen hides it (a role that does not
secure it grants read). A role that hides a table hides its columns: where another role hides one of
them, no role shows it, and it stays hidden (since 2026-12-29; it was shown until then). **Unchecked**: that
union, and which message Desktop's View as shows,
were not compared with Desktop ([G1081](../history/gaps-done.md#g1081-object-level-security-the-questions-for-desktop-2026-12-29-closed-2026-12-29)). Desktop has no OLS editor of its own (Learn: TMDL view or
external tools); BIcraft's is the Manage roles dialog (the Model explorer's Roles menu).

## Perspectives

Sources: the TMSL Perspectives object and the TMDL `perspective` reference on Microsoft Learn.

`perspective.add {name, description?, tables?}`, `perspective.set {name, new_name?,
description?, tables?}` (the `tables` given replace the members) and `perspective.remove {name}`
write `perspectives[{name, description?, tables: [{name, columns: [{name}], measures: [{name}],
hierarchies: [{name}]}]}]`. A `tables` entry is a table name (every member), or `{table, all?,
columns?, measures?, hierarchies?}`; members are written one by one, in the order given (the
dialog: the model's order), never as `includeAll`. A perspective a file brought with
`includeAll: true` is read as every member the table has now. Renames follow and removals drop
members as before (`crates/engine/src/perspectives.rs`). TMDL, TMSL and PBIX round trips are in
`crates/engine/tests/model/perspective_edit_tests.rs`.

The Model view's Perspective list filters the diagram to the perspective's tables and their
members (view state, not saved). **Unchecked**: Desktop authors perspectives only through TMDL
view or external tools; how it filters its own diagram by perspective was not compared.
BIcraft's editor is the Manage perspectives dialog (the Model explorer's Perspectives menu).

## Properties of several objects

Sources: Microsoft Learn, "Use Model view in Power BI Desktop" (section "Set common
properties": Ctrl+click several tables, and a change in the Properties pane, such as Is hidden or
Storage mode, applies to all of them).

`model.set_properties {objects: [{table} | {table, column} | {table, measure}], props, force?}`
sets the same values on every object through its own setter (`table.set`, `column.set`,
`measure.set`, `table.set_storage_mode`), so their refusals apply; the first refusal puts the
session back as it was. It is one command, so one undo step. A property applies to some kinds
only: description, hidden and synonyms to all; display folder and format to columns and
measures; data category, summarize by and sort by column to columns; storage mode to tables. A
property that does not apply to one of the objects is refused. The written forms are those of the
single setters (TMDL, TMSL, PBIX round trips in
`crates/engine/tests/model/set_properties_tests.rs`).

In the Model view, Ctrl+click (or Shift+click) on the diagram adds an object to the selection or
takes it out; in the Data pane Ctrl+click does the same and Shift+click selects the rows from the
last one picked. The Properties pane then shows the properties the objects share; a value they
differ on is blank with "Multiple values" (a check box half ticked), and a change sets it on all.

**Unchecked**: Learn documents Ctrl+click on tables in the diagram only. Shift+click, selecting
columns and measures, selecting in the Data pane, which properties Desktop offers for a mixed
selection and how it shows differing values are BIcraft's choices. Switching several DirectQuery
tables to Import from the pane does not offer the Dual dialog a single table gets.

## Key column and row label

Sources: the TMSL and TMDL Column object (`isKey`, `isDefaultLabel`); Microsoft Learn, "Set
featured tables in Power BI Desktop to appear in Excel" (a table's Key column gives each row its
unique ID, its Row label is the value that names the row; the page says Desktop removed featured
tables in its June 2026 release, and that the XMLA endpoint cannot set them).

A table's key column is its column with `isKey: true`, its row label its column with
`isDefaultLabel: true`; BIcraft keeps one of each per table. `table.set {key_column}` moves
`isKey` (outside a date table the values must be unique and not blank, checked when the session
has the data; in a date table the date checks above apply) and `{row_label}` moves
`isDefaultLabel`; `null` clears either. TMDL writes them as the column properties `isKey` and
`isDefaultLabel`, TMSL as the same JSON members, the PBIX metadata as the `Column` row's `IsKey`
and `IsDefaultLabel` (round trips in `crates/engine/tests/model/table_labels_tests.rs`). The
snapshot flags the columns `is_key` and `is_default_label`; the Properties pane of a table offers
both as lists with `(none)`.

**Not done**: "Is featured table". Learn documents no model property for it, the XMLA endpoint
cannot set it, so it is not stored as a TMSL property, and Desktop dropped the feature in June
2026, so its storage cannot be observed in a file the current Desktop saves. **Unchecked**:
whether Desktop's pane showed Key column and Row label outside the featured-table dialog, and
whether it checked a key column's values.

## Synonyms

Sources: Microsoft Learn, "Edit Q&A linguistic schema and add phrasings in Power BI Desktop"
(the schema lists entities with their bindings and words; `State: Generated` items are
regenerated, `State: Deleted` keeps a generated one from coming back; items written by hand have
no state); the TMSL `linguisticMetadata` of a culture (`content`, `contentType`).

A table's, column's or measure's synonyms are the terms of the entity bound to it in the Q&A
schema of the model's culture (en-US when the model names none): `cultures[].linguisticMetadata
.content.Entities.<key>` with `Definition.Binding` `{ConceptualEntity, ConceptualProperty?}` and
`Terms: [{term: {State?}}]`. The snapshot's `synonyms` lists the terms not `Suggested` or
`Deleted`. `model.set_properties` with `synonyms: [...]`:

| Case | Written |
|---|---|
| A listed term the entity has | kept as it is; a `Deleted` or `Suggested` one loses its state |
| A listed term it has not | `{term: {}}` |
| A `Generated` term left out | kept with `State: Deleted` |
| A `Suggested` or `Deleted` term left out | kept |
| Another term left out | removed |
| No entity bound to the object | a new one, keyed `table` or `table.column` (lower case, `_` for spaces), as `rename_refs.rs` assumes Desktop keys |
| No schema in the model's culture | `{"Version": "1.0.0", "Language": culture, "Entities": {…}}`, `contentType: json`; the culture is added when the model has none |
| The schema is JSON text | written back as text |
| A legacy XML schema | refused |

**Unchecked**: no file Desktop saved after editing synonyms was compared: the state Desktop gives
a synonym typed in its Properties pane (none, as written here, is inferred from Learn), the new
entity's `State`, the schema `Version` and other root keys Desktop writes (`DynamicImprovement`),
and whether Desktop lists suggested terms as synonyms.

## Storage mode

Sources: Microsoft Learn, "Table storage mode in Power BI semantic models", "Use composite models
in Power BI Desktop" and "Model relationships in Power BI Desktop" (source groups, limited
relationships); the TMSL Partition object (`mode`).

`table.set_storage_mode {table, mode: import|directQuery|dual, dual_related?}` writes the `mode`
of every partition of the table (TMDL `mode: directQuery` under each `partition`, TMSL
`partitions[].mode`, the PBIX `Partition.Mode` code: 0 import, 1 directQuery, 4 dual). A table's
mode, in the snapshot's `model.tables[].storage_mode`, is its partitions' (`default` or none is
the model's `defaultMode`, Import when absent), `hybrid` when they differ (an incremental refresh
policy with real time). TMDL, TMSL and PBIX round trips are in
`crates/engine/tests/model/storage_mode_tests.rs`.

| Rule (Learn) | BIcraft |
|---|---|
| A calculated table is computed in the model (always Import) | DirectQuery or Dual is refused for a calculated table, a calculation group and a field parameter |
| DirectQuery and Dual need a source that supports them | Refused for a non-M partition and for a query that reaches no connector (Enter data, `#table`) |
| "You can change a DirectQuery table to an Import or Dual table"; Import cannot go back | An Import table is changed with a warning (Desktop would not), except in a PBIX that stores its rows: refused, with the advice to edit a PBIP |
| Switching a DirectQuery table to Import shows a warning and offers to set dimension tables to Dual; the propagation follows only the one side of one-to-many relationships | The Properties pane asks first; `dual_related: true` sets the DirectQuery tables reached that way to Dual in the same undo step; without it they are returned as `dual_candidates` |
| A relationship between tables of different source groups is limited; Dual belongs to both | A relationship of the table between Import and DirectQuery is listed in `limited_relationships`, with a warning; so is one between two DirectQuery tables whose queries name two sources (another connector, server or database; a server's case and a parameter's name make none, and a source the text does not tell is taken for the same). Since 2026-12-31 such a relationship is evaluated as limited: no blank member, its unmatched rows in the totals and under no member, and `RELATED` refused with the reason |
| Dual is for dimension tables | A warning when the table is on the many side of a relationship |
| A table with an incremental refresh policy is an Import table (hybrid: a DirectQuery partition added by the policy) | Refused while the table has a policy (`table.remove_refresh_policy` first) |

A new PBIX (`file.save_as` from a model without data) writes a DirectQuery table without rows.

### DirectQuery evaluation (BIcraft's own design, 2026-11-30)

A DirectQuery table stores no rows. By default it stays without them: its visuals are
`unavailable` with the reason "not evaluated: DirectQuery (… which this session does not do:
*why*)", and `dax.evaluate` fails with it; BIcraft contacts no source. `view.set_direct_query
{allow_connectors, max_rows?, max_age_seconds?}` (View › Preview › DirectQuery sources) lets the session query the
sources of the connector families it names, the same names as `model.refresh`'s
`allow_connectors`, with the same credentials and tokens. It lasts for the session; nothing is
saved or journaled.

This is BIcraft's own way of answering a DirectQuery table, not Desktop's (Desktop translates
each visual's query into the source's language; BIcraft does not generate SQL from DAX):

| Step | What BIcraft does |
|---|---|
| Which tables | A table whose every partition is DirectQuery and a Power Query partition, whose queries (or the queries they read) call only allowed connectors; else the reason names the connector to allow. Since 2026-12-17 (G10) a table of several partitions reads them as one query, `Table.Combine` of the partitions' queries in their order: when they are tables of one connection only selected and filtered, with the same columns (data-sources.md "Query folding"), the source gets one `UNION ALL` with the visual's filters in each branch, else each partition's source is read and the rows combined here; the note's table says `partitions` and `partitions_combined` ("at the source (UNION ALL)" or why not). A Dual table read without a DirectQuery table keeps its imported rows; when the session reads DirectQuery sources and the file stores no imported rows for it (a model never refreshed: the cache misses), it is read from its source as a DirectQuery table, as Microsoft Learn's "Manage storage mode" describes a Dual table the cache cannot answer |
| The query | The table's M query, wrapped: `Table.SelectColumns` of the model's data columns, then, for a visual, `Table.SelectRows` with the conditions it may send; query folding ([data-sources.md](data-sources.md) "Query folding") turns them into the source query where it can, and the rest runs locally. A model column the query does not name exactly drops the selection (one more request) |
| Filters sent | Only when they cannot change the answer: conjuncts of the visual's report, page, visual and slicer filters on one column of the table: a whole-number column (`=`, `<`, `<=`, `>`, `>=`, lists as `List.Contains`), a date column with whole days (the same, as `#date`), a logical column (`= TRUE`), whose source column has that type (a `Table.FirstN(query, 0)` request reads the types), that drop blank rows as DAX does (DAX compares blank as 0 or FALSE, M as null: `= 0`, `>= 0`, `< 1`… are not sent); in a visual whose measures (read from its JSON and followed through `[Name]` references) call nothing that removes or replaces filters (`CALCULATE`, `ALL*`, `REMOVEFILTERS`, `KEEPFILTERS`, `USERELATIONSHIP`, `CROSSFILTER`, `TREATAS`, `LOOKUPVALUE`, `RELATEDTABLE`, window functions, `RANKX`, time intelligence); without calculation groups, View as, calculated columns on the table or calculated columns and tables whose text names it. A condition on a text column (any operator DAX applies to text: `=`, `<>`, `contains`, `starts_with`, lists, `OR`s of them) is sent as a list of the source's own values: BIcraft reads the column's distinct values with a folded grouping (at most 100 000), keeps each value whose text as the model stores it (trailing spaces and control characters removed), or any value the model stores as the same text (the culture's text identity, case-insensitive in English), satisfies the condition, and sends `List.Contains` of those exact values (at most 1 000; since 2026-12-13, when there are more or the condition keeps blanks, the values it drops instead, `c <> 'v' AND …` with `c IS NOT NULL` unless blanks are kept, at most 100, else the runs of the values it keeps in the source's binary order, `(c >= 'first' AND c <= 'last') OR …` with `OR c IS NULL` when blanks are kept, at most 64, *Text conditions* below). The source then compares exactly, so its collation never decides: a column of a binary collation as it is (SQL Server `BIN`/`BIN2`, MySQL `utf8mb4_bin`, Databricks `UTF8_BINARY_RTRIM`: exact but for trailing spaces, which the model drops too), and since 2026-12-13 a case- or accent-insensitive SQL Server, MySQL utf8mb4, Snowflake or Databricks column under the explicit binary collation of *Text conditions* below, written on the column in the distinct values' `GROUP BY` and in the `WHERE` list (`WHERE c COLLATE Latin1_General_100_BIN2 IN (N'East', N'east')`): the list holds every source variant of each value the model keeps (`East`, `east`, `EAST` for the model's `East`), so the source keeps exactly the rows the model's comparison keeps. A condition whose variants cannot be listed, dropped or written as runs (or whose distinct values are not read) is not sent and is applied locally. Texts are always bound parameters (SQL Server: escaped `N'…'` literals), never written into a statement |
| Aggregations sent (2026-12-01) | A visual whose values are only implicit `Sum`, `Min`, `Max`, `Avg`, `CountNonNull` (not text) and distinct `Count` of the table's columns and measures that are exactly `SUM`, `MIN`, `MAX`, `COUNT`, `COUNTA` (not text), `AVERAGE` of a column or `COUNTROWS` / `DISTINCTCOUNT` of the table, or an iterator `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or `COUNTX` of the table over one of its columns (read as `SUM`, `AVERAGE`, …) or, of the table or of a `FILTER` of it, over a row expression the source computes as DAX does (2026-12-03 for products of the table's columns, 2026-12-08 for sums, differences, constants, `RELATED` and `FILTER`, 2026-12-09 for `\|\|`, `NOT`, `IF`, `SWITCH`, `DIVIDE` and `/` by a constant, G141: see "Iterators sent to the source" below), whose fields and filters read that one table (measure filters, top N filters and several facts since 2026-12-23: "Measure filters and top N at the source" and "Several facts" below), gets groups from the source instead of rows: the M query is wrapped in a `Table.Group` keyed by the visual's columns, their sort-by columns, the filtered columns and the distinct-counted columns, with `List.Sum`, `List.Min`, `List.Max`, `List.NonNullCount` and `Table.RowCount` aggregates (an iterator's row expression as the same list functions of `Table.TransformRows(_, each …)`, its hidden column a whole number, a Currency or a double as DAX types the values, a count of 0 blank, `AVERAGEX` as the summed sum over the summed count), which folds into a `GROUP BY` (data-sources.md "Query folding"). The visual runs on a state of its own over a copy of the model whose table holds the groups: an implicit aggregate's column holds the groups' sums, minimums or maximums; a measure reads a hidden column (`COUNTROWS` and counts summed, a count of 0 blank, `AVERAGE` as the summed sum over the summed count), so totals and subtotals stay exact; an implicit `Avg` or `CountNonNull` field is answered by a hidden measure of the same form, the field keeping its name, kind and type. **Joined dimensions:** the fact is the table the visual's aggregations and measures read; a column of another table (in a field, a sort-by column or a filter) is allowed when that table is a DirectQuery or Dual table of the same connection (same connector function and arguments) on the one side of the only active relationship between the two, many-to-one, single direction, on whole-number columns (or text ones, *Text keys* below), the fact's column not itself grouped. Since 2026-12-17 (G10) a dimension reached through middle tables (fact → `m1` → … → `d`, each step such a relationship of the same connection, the path the only one, at most 5 steps: a snowflake) is joined too, each table after the one before it on that table's joined column, in the same statement; every step's key is checked as below. When a fact row's chain is broken at a middle table (no row for its key), DAX puts it in the blank row of every later table, and which of the visual's groups take it depends on every row of those tables (a row whose grouped column is blank though no group names it takes those rows), which a copy holding only the rows the groups name does not reproduce: since 2026-12-18 (G10) such a visual still gets the fact's groups from the same statement, and the copy holds each dimension it reads as the source holds it, read whole with the filters that can be sent to it (the row path's read of those tables; the note gives them `path: rows`). Also since 2026-12-17, measures that activate an inactive relationship of the fact, `CALCULATE(SUM(t[c]), USERELATIONSHIP(t[k], d[k]))` (any aggregate or iterator above in place of `SUM`, the two columns in either order), are joined on that relationship instead of the active one: it must itself be many-to-one, single direction, on whole numbers or texts, from the fact, and the visual may have no implicit aggregate (those use the active relationship). Since 2026-12-18 (G10) a visual may mix them with measures of the active relationships, or with measures activating another relationship: each set of measures (those of one activated relationship, those of none) is a *pass* answered by a statement of its own over the same group keys (the note lists every statement), and the copy of the fact holds the groups of every pass one after the other, a pass's hidden columns blank in the other passes' groups and a relationship's column holding the joined key only in the groups of the passes that join it; the copy keeps the model's relationships and each activating measure becomes `CALCULATE(…, USERELATIONSHIP(…))` of its hidden columns, so each measure adds up its own pass's groups through its own relationship, and a group one pass has and another lacks is blank for the other's measures, as with the rows (an outer merge by the group keys). Beside another pass a `DISTINCTCOUNT` keeps the rows: its column is a key of every pass's groups, which the other passes' groups would count again in the blank row. A many-to-many relationship (a limited one: `toCardinality` many) has no blank row and repeats keys on both sides: a fact row belongs to every group of the dimension holding its key, to none when the dimension lacks its key, and the total counts it once. Until 2026-12-18 it kept the rows; since then (G10) one from the fact to a dimension the visual reads directly, active, on whole numbers or texts, in a visual of one pass, is not joined: the fact's column of the relationship becomes a group key of the fact's `GROUP BY` (no `JOIN` in it), and the copy holds the dimension as its source holds it (its key and the columns the visual reads, read whole with the filters that can be sent to it, the note giving it `path: rows`), so DAX relates each group to every dimension row of its key as it relates the rows, and every aggregate above stays exact, `DISTINCTCOUNT` and averages included (the distinct-counted column is a key of the groups too). Since 2026-12-19 (G10) also a many-to-many step of a snowflake (fact → product, many-to-one and joined, → a table related many-to-many from product's column: product's column a group key) and every table reached through one (fact → tag, many-to-many, → a table tag relates to many-to-one: read whole too, tag's column read with it), and a many-to-many dimension beside another pass (each pass's groups keyed by the fact's column; since 2026-12-20 also in a pass whose activated relationship links the two tables). A dimension whose relationship's column the groups hold as it is (the column of a many-to-many dimension too, or one the visual shows or counts) is read whole too, rather than joined, with every table joined after it, so the column holds its own values and DAX relates them as over the rows. A `RELATED` across a many-to-many relationship is an error in DAX (`RELATED` follows many-to-one relationships only), over the rows as over groups. Since 2026-12-20 a snowflake beside another pass is joined in each pass, its first step on the relationship the pass activates when that one links the fact to the step's table; a `RELATED` reaching a dimension through middle tables in such a pass keeps the rows (BIcraft's rows follow the active relationships there, G204). A both-direction relationship filters the dimension by the fact; since 2026-12-18 (G10) one from the fact to a dimension the visual reads (not a step of a snowflake, nor a dimension only `RELATED` reads) is joined as a single-direction one when every filter of the visual is on the fact's own columns or, since the same day's later lot, on a dimension joined to the fact directly that filters it one way only, and the visual has one pass. Since 2026-12-19 (G10) every active many-to-one relationship filtering both ways is joined as one filtering one way, whatever the filters (on the dimension itself, on a table reached through another one), in a snowflake (any step), beside another pass, and for a dimension only `RELATED` reads: the copy keeps the relationship, so the filters reach the dimension through the groups as they reach it through the rows. The groups hold every column a filter or the visual reads, every dimension row a group names is in the copy, and a dimension row no group names has no fact row any filter could keep, so it changes no value of the visual (its measures aggregate the fact); `RELATED` reads the row a fact row relates to, whatever the direction. Checked against the rows on the five fakes: a filter on the dimension, on a table reached through it, on a second dimension, a second pass, a snowflake step and a `RELATED`-only dimension filtering both ways. Since 2026-12-20 a relationship filtering both ways activated by `USERELATIONSHIP` is joined as one filtering one way (the copy keeps it, each activating measure activating it over the groups), and a many-to-many one so activated has its dimension read whole, the pass's groups keyed by the fact's column. **Text keys** (2026-12-18, G10): the model relates a fact row to the dimension row whose key it stores as the same value (its text identity: in English, ASCII letters without case, trailing blanks and control characters dropped; `datasrc::relationship_keys`), the source by its own comparison. BIcraft never joins under the column's case-insensitive collation, whose equivalences (accents in MySQL's `_ai_` collations, widths, `ß` = `ss`) are not the model's: the join compares the keys exactly or up to trailing spaces, under the column's binary collation (PostgreSQL `text`, Snowflake and Databricks by default, MySQL `utf8mb4_0900_bin`), its padded one (SQL Server `BIN`/`BIN2`, MySQL `utf8mb4_bin`, PostgreSQL `char`, Databricks `UTF8_BINARY_RTRIM`) or, for a column of a case- or accent-insensitive collation, the explicit binary collation the text conditions use, written on both sides (`ON k COLLATE Latin1_General_100_BIN2 = j COLLATE Latin1_General_100_BIN2`; MySQL `utf8mb4_bin`, Snowflake `COLLATE(…, 'utf8')`, Databricks `UTF8_BINARY`; two different collations do not join). That gives the model's matches when each value the model identifies with a dimension key is spelt one way among the distinct values of both keys at the source, read under the same comparison (at most 100 000 each, kept for the session): checked before the join is sent. `East` and `EAST` among the dimension's keys leave the visual on the rows; `East`, `east` and `East ` in the fact for the dimension's `east` did too until 2026-12-18: since then (G10) keys spelt several ways are joined on their upper-cased texts without trailing spaces when every distinct value of both keys is ASCII, where each source's `UPPER` agrees with M's `Text.Upper`: each side gets a `Table.AddColumn` of `Text.Upper(Text.TrimEnd(key, " "))`, which folds as the join's key (`UPPER(RTRIM(k))` on both sides of the `ON`, read under the key's explicit binary collation where it has one; PostgreSQL `UPPER(RTRIM(k) COLLATE "C")`, whose case mapping changes ASCII letters only whatever the database's locale), the added column read by nothing else. Before the join is sent, the distinct values must show that two values have the same upper-cased text exactly when the model identifies them, and that no two dimension keys do (a fact row would meet both). Values outside ASCII are upper-cased differently by each source (`é` to `É` by MySQL, SQL Server, Snowflake and Databricks, not by PostgreSQL's `UPPER` under `COLLATE "C"`; `ß` to `SS` or not; `ı` to `I`), so since 2026-12-19 (G10), for keys with a value outside ASCII and for a key joined on a column of a dimension joined before it, BIcraft assumes no upper-casing and reads the source's own back: the distinct pairs (value, dimension key met) of the same upper-cased `LEFT JOIN` of the relationship column's non-null values to the dimension's keys, one folded `GROUP BY` (at most 100 000 pairs, the verdict kept for the session). The join is sent when every distinct value of the column (as read before) meets exactly the dimension key the model relates it to, or none when the model relates it to none, and no two dimension keys are spelt the same once upper-cased by Unicode's case mapping (`é` and `É`, `ß` and `SS`, `ı` and `i`: a grouping of the pairs under the key's own collation could merge what each meets); else, since 2026-12-20, the dimension is not joined: the fact is grouped by its key as stored (under the explicit binary collation) and the dimension read whole, so DAX relates the two in the copy by the model's own comparison, as over the rows; a dimension only `RELATED` reads keeps the rows, the note's `rows_because` naming keys spelt otherwise than the model. So in an en-US model (`é` and `É` two values), `é` in the fact beside `É` among the dimension's keys is joined on PostgreSQL and answered from the fact's groups, the dimension read whole, on the four others; `é` and `É` in the fact beside ASCII keys only are joined everywhere. A key column of MySQL whose collation could not be read keeps the rows, the note's `rows_because` naming the collation; until 2026-12-21 so did a MySQL key outside utf8mb4, now compared converted to utf8mb4 under `utf8mb4_bin`, and SQL Server `char` or `varchar` in a code page without a known binary collation (Turkish 1254, whose `UPPER('i')` is `İ`, and the double-byte code pages), now compared as the Unicode text BIcraft reads, `CAST(… AS nvarchar(max)) COLLATE Latin1_General_100_BIN2`. Since 2026-12-20 SQL Server `char` and `varchar` in Windows code pages 1250, 1251, 1253, 1255 to 1258 and 874 are compared under the `_100_BIN2` Windows collation of the same code page (`Czech_100_BIN2`, `Cyrillic_General_100_BIN2`, `Greek_100_BIN2`, `Hebrew_100_BIN2`, `Arabic_100_BIN2`, `Lithuanian_100_BIN2`, `Vietnamese_100_BIN2`, `Thai_100_BIN2`), which converts no character. The dimension's M query, with `[key] <> null` and the filters on it that can be sent, is joined with `Table.NestedJoin` (`JoinKind.LeftOuter`) and `Table.ExpandTableColumn`, which fold into a `LEFT JOIN` in the same statement (data-sources.md), and its key and columns become group keys. In the model copy, the dimension holds one row per key the groups name and the fact's relationship column holds the joined key, so an order of no known customer goes to the blank row as with the rows; the dimension's key must hold each non-null value once at the source (checked before the first join with two folded queries, the count of its non-null rows and its distinct non-null keys, kept for the session): a key held twice would repeat the fact's rows in the join while DAX relates a fact row to every dimension row of its key, so such a dimension leaves the visual on the rows; a Dual dimension is read from the source with its fact (its imported rows are used when it is read alone). Only when the whole query folds (checked with `folding::probe`, kept for the session); otherwise, and for any other visual (a median, a column both grouped and summed, a dimension not joined as above, `CALCULATE`, sparklines, visual calculations, conditional formatting, show-value-as, field parameters, error bars, calculation groups, View as, calculated columns on or over the table), the rows are read as below. Filters that can be sent go in the same query's `WHERE` |
| Evaluation | DAX runs over the rows returned as over imported rows. A visual with filters sent runs on an evaluation state of its own, whose table holds just those rows, so no cache of the session keeps partial rows; every other visual reads the whole table, and `dax.evaluate` as "Queries from groups" says |
| Columns read (2026-12-03) | A visual answered from the rows reads only the columns it can reach: those its fields, filters, sort and hierarchies name, those named in the DAX of the measures it reaches (followed through `[Name]`), of every calculated column, calculation group and role filter, the relationships' keys and the sort-by columns (at least one column per table). They go in the query's `Table.SelectColumns`, so the source's `SELECT` names just them. The visual runs on a state of its own whose tables hold those columns; if its evaluation still reaches a column not read, it runs again over the whole table. Every other `dax.evaluate` reads every column |
| Rows read (2026-12-08) | A visual answered from the rows codes each column as its rows stream from the source, on the thread that decodes them, a chunk of 65,536 rows at a time: its distinct values in first-occurrence order and one code per row, the table never held as one value per row. A column of machine numbers (whole numbers, currency, doubles, dates) is coded by each number's bits (a −0 apart from a +0, as the coded columns compare them), whole numbers and currency units under 65,536 through a table indexed by the number; any other column through the coded column itself. The column's type conversion then runs once per distinct value, and the table's column is built from the distinct values and codes, merging the values the model stores as one (a whole number and a double of the same value, the culture's text identity). The values are those of reading the rows whole (G141). Coding on a second thread was slower on a processor whose cores run at different speeds: the decoding thread slowed down more than the coding saved |
| Row cap | `max_rows` (default 1 000 000, at most 50 000 000) rows per source query; more are refused with "too many rows for DirectQuery evaluation", never cut |
| Cache | The rows of each (table, query text, model queries and settings) stay for the session, at most 50 million cells (oldest first); `view.set_direct_query`, a successful `model.refresh` and any change to the table's query, columns or the model's queries read the source again, and since 2026-12-28 a change of the sources' settings (`source.credentials`, `source.sign_in`, `source.sign_out`, `source.privacy`, `source.firewall`, `source.proxy`) and a query put back as it was. So does the next command once they are older than `max_age_seconds` (0, the default: never). Otherwise what another program writes in the database is not seen; a source that the network failed is asked again by the first command 30 s later, one whose credentials were refused is not ([G1004](../history/gaps-done.md#g1004-what-another-program-changed-in-the-database-of-a-directquery-table-is-not-seen-2026-12-28-closed-2026-12-31)) |
| Saved file | Unchanged: a DirectQuery table keeps no rows; `model.refresh` still skips it |
| Shown | A visual's data and a `dax.evaluate` result that read such a table carry `direct_query: {live: true, note, tables: [{table, connectors, path, rows, queries (the native queries sent), filters_sent, ms, read_at}]}`, with `read_at`, when the oldest was read (since 2026-12-28), `path` being `aggregate` (groups, `rows` then counts them; the note adds that the source grouped and aggregated the rows), `counted` (since 2026-12-29: "Rows with their number") or `rows`, with a top N filter the source answered (2026-12-23) `top_n`, the statements sent for it, and since 2026-12-18 (G10) `rows_because`: why a visual the groups could otherwise answer reads the rows (text keys spelt several ways the source cannot match as the model does; until 2026-12-19 a both-direction relationship under a filter on another table), and since the same day's later lot for every visual that reads the rows once DirectQuery groups were tried: row-level security, a feature groups cannot answer, a measure or field that is not one aggregate the source computes, a filter that is not a condition on columns, a table that cannot be joined, measures activating relationships beside what passes cannot hold, a column or row expression the groups cannot hold, a dimension key held twice, or a grouped query not answered (each the stage the visual stopped at); the status bar of the Report view says "DirectQuery: values queried from the source live" while the page shown has one |

#### The roles' condition at the source (2026-12-29)

BIcraft's own design (G1116), for View as and a server's model roles. Before the rows the roles keep are found, each
DirectQuery table they restrict is read with a condition that **every row they keep meets**
(`crates/engine/src/preview_eval_rls_source.rs`); the filters are then evaluated here over what came, as before.

| Part of a filter | What the source is asked |
|---|---|
| Whole numbers and dates: `=`, `==`, `<>`, `<`, `<=`, `>`, `>=`, `IN` | The same, with `IS NULL` where DAX's blank passes (`= 0`, `< 1`) and `IS NOT NULL` where `<>` drops it |
| Two columns of the table compared: whole numbers, or dates | The same, each side's `IS NOT NULL`, or what the other is beside DAX's blank (0) where one is null. Two decimals or two doubles in an order: as a first cut, which is right before any rounding. Two amounts, or an amount and a whole number, where the source holds four decimals at most (`Source::cents`; PostgreSQL, MySQL and MariaDB, SQL Server, Snowflake): exactly, for groups. PostgreSQL, MySQL and MariaDB, SQL Server |
| Two texts of a row compared, whichever way | The different pairs its source holds are asked for, each is judged here, and those it holds for are listed (at most 64 groups of texts alike) |
| A measure compared with a value or another measure, `ISBLANK` of one, for groups (`preview_eval_rls_measures.rs`) | The measure by key of the filtered table, asked as a visual asks for it and without a role; the keys it holds for, up to 10,000, take the place of the condition. Measures of plain aggregates and arithmetic, on a table with a key of whole numbers or texts |
| Moments (a date with a time) | Compared with the days around the value. PostgreSQL, MySQL and MariaDB, SQL Server |
| A function or an order of **one** column of texts, whole numbers or days: `LEFT(…) = "a"`, `CONTAINSSTRING`, `PATHCONTAINS`, `< "n"`, `YEAR(…)`, `MOD(…)` | The different values its source holds are asked for (up to 100,000), each is judged here, and those it holds for are listed |
| `LOOKUPVALUE` in the filter's own table of what no row changes: the caller's own row | Found first, by a question for the rows that hold what is looked for; its value is sent |
| Numbers that are not whole at the source | The whole numbers around the value: the model may round the last digits. What is no number (NaN) is equal to none, as in DAX |
| Texts: `=`, `IN` | `UPPER(RTRIM(c)) IN (…)`, or any text that holds a character beyond printable ASCII, whose equals only DAX tells (`ß` and `ss`, a soft hyphen). PostgreSQL, MySQL and MariaDB, SQL Server, Databricks; elsewhere the column's distinct values are asked first and those DAX finds equal are listed |
| Texts: `<>` | The exact spelling is left out, the others come |
| Logical columns, `ISBLANK`, `&&`, `\|\|`, `NOT`, `AND`, `OR`, `IF`, `SWITCH`, `VAR` | The same, `NOT` carried to the comparisons |
| What no row changes: `USERPRINCIPALNAME()`, `CUSTOMDATA()`, `TODAY()`, `LOOKUPVALUE` of constants in a table the row does not filter, `IN` a table of values | Evaluated here, sent as a value |
| `RELATED(T[c])` of one table | The keys of the rows of `T` it holds for |
| A filter on a related table, security in both directions included | The keys it keeps, or where it keeps the blank row those it leaves out (up to 10,000, by lists of 1,000); else, for whole numbers and dates, at most 64 ranges that hold them |
| Several roles | What one of them keeps: the conditions of each, joined by `OR` |

A part that cannot be written (the sum of two columns in a comparison, a measure of more than aggregates, …) is left out where that keeps more rows, and
View as says which in `direct_query.tables[].role_filters_kept_here`, beside `queries` and `filters_sent`.

**The keys of the rows left out.** Whether a table shows a blank row, and which rows go with it, depends on rows no role
keeps. Where it matters, the distinct keys alone of the rows the condition leaves out are read, by its contrary
(`CASE WHEN … THEN 0 ELSE 1 END = 1`, null included): the answers stay those of the table read whole. A filter that reads
the rows of a related table (`FILTER`, `VALUES`) needs its blank row first: the distinct keys of the tables
that point at it are then asked for without a condition, and View as says so.

**Read whole, as before:** a table that a role held leaves open, that a role's filter, a calculated column or a calculated
table reads elsewhere than in its own row, whose filter looks a value up in a table its
rows filter (relationships in both directions), whose source takes none of the condition, or fails the statement that holds it. A text is spelt as in the
first row the source sends: under a role, a row it keeps.

Tests: `crates/engine/src/preview_eval_dq_roles_tests.rs`, `preview_eval_rls_source_tests.rs`.

#### Groups under a role (2026-12-29)

BIcraft's own design (G1152). A sum that counts a row a role hides cannot be put right here, so a visual asks for its groups under
roles only where the filters can be **written whole**: a condition that holds for the rows kept and for no other
(`crates/engine/src/preview_eval_rls_exact.rs`). The visual is then evaluated over a copy of the model whose tables hold these rows only
(`preview_rls_groups.rs`): the query of each table the roles restrict is wrapped in a `Table.SelectRows` with its condition, and
whatever is asked of it (groups, different values, whether a key is held once) is asked of the rows kept. The visual's own filters and
top N go too, and where it still needs rows, only the columns it reads come.

| Filter | Written whole |
|---|---|
| Whole numbers, dates, logical columns, `ISBLANK`, and what joins them | The condition of the table above, where no part is left out |
| A text of the table itself: `=`, `<>`, `IN` | Each spelling its source holds that DAX finds equal, listed (its different texts are asked first) |
| A function or an order of one column of texts, whole numbers or days | The values it holds for, listed, up to 10,000. A value that the source holds later is not listed: it is hidden until the source is read again, never shown unjudged |
| Decimal numbers and moments | The comparison itself, `= 2.5`, once the source says that it holds no other value so close that the model may round it to that one. PostgreSQL, MySQL and MariaDB, SQL Server, Databricks (its doubles only) |
| A table that filters others (a dimension) | Its rows are read, filtered here, and its related tables asked by the keys kept or left out, up to 10,000. Any filter will do, `LEFT(…)` or a decimal number too: the table itself is then asked by its keys, once the source says that no other row has them |
| The same, of more than 10,000 keys, whole numbers or dates | The source looks them up: `"Prod" IN (SELECT "Id" FROM "Prod" WHERE …)`, or none of those it leaves out. The same four connectors, where the dimension's own filter is written whole |
| A table whose rows are stored here (Import, or Dual) | Its rows are filtered here, and the tables read from a source are asked by its keys |
| Security in both directions, from the many side | The different keys of the rows kept, grouped by the source |
| A measure, or what an expression makes of some (`[Total] > 100`, `ROUND([Total] / 3, 0) >= 2`, `SUMX(VALUES(Dates[Year]), [Total]) > 50`) | The keys of the table it holds for: the value of each key is asked of the source as a visual's, without a role, and judged here (below) |
| Several roles | What one of them keeps, joined by `OR` |

Texts that are keys are matched as a relationship matches them, not as `=` does; a blank key goes with no row.

**Read as rows, as in the section above:** a condition on two columns of the facts other than those of the table above; one on a measure that the key does not stand for (below); more than 10,000 keys that are texts or that the
source cannot look up; a role that restricts a DirectQuery table with calculated columns, or one a filter reads elsewhere than in its own row; filters that reach a
table two ways; one-to-one relationships and relationships without security; roles that hide objects; a measure that
activates a relationship to a restricted table (an error under roles). Also `dax.evaluate`, See records and `table.rows`. View as says why (`rows_because`).

**A condition on measures** (`preview_eval_rls_measures.rs`; expressions around measures since 2027-01-02). Each side of a comparison, or the whole condition, is asked as one measure by the key of the table. A row of the table filters by all its columns and a key by itself alone. The two
give one value where every row has a key of its own and nothing in the measures takes the filter of the key away and leaves the others, or looks at which columns are filtered. So `CALCULATE` with filters on other columns, `ALL` of the table or of another of its
columns, iterators, time functions of a calendar that is not the table itself, and the usual functions of values are taken; `ALL(Products[Key])`, `ALLEXCEPT`, `ALLSELECTED`, `ISFILTERED`, `USERELATIONSHIP` and any function not named in the code are not. An iterator written in the role itself goes over the rows of no
filter (`CALCULATETABLE(…, ALL(table))` in what is asked), as the role's filter is evaluated under none. A whole number or an amount of the row may stand beside (`[Total] > Products[Target]`), once the source says that it holds each key once.
Sums of doubles depend on the order of what they add: where a function that jumps (`ROUND`, `IF`, a comparison, a difference) is made of one, or where one is as near to what it is compared with as its last digits, the rows are read.

**The blank row.** Whether a table shows one depends on keys of rows that a role hides (`general::rls`). Where the visual's values are of rows
that the table filters, it does not matter. Elsewhere (a slicer, a measure with a value everywhere) the source is asked for one row whose key has no row at the other end, of the
tables whole and of the rows kept, and the visual reads rows unless both say the same. Where the keys are texts, or the source looks none up,
the different keys at both ends are asked instead.

**The order and the spelling.** A source gives its groups in an order that its statistics choose, and these count hidden rows too. The groups of a table a role
restricts are put here in an order of their own values, and of the texts that differ by case alone the first in that order is the one shown, whichever came first.

**Checked here all the same:** a table that is read must hold no row its filters, evaluated here, leave out; an answer that fails is asked over the rows. What is
kept for a reader is kept by who they are, or by their roles where no filter reads it; readers for whom the sources are asked the same share the answers.

**Aggregation tables** answer under roles when each filter that reaches the detail table reaches them too, by the keys of the same table; not for a
server's readers, whom they are closed to.

Tests: `preview_eval_dq_roles_tests.rs` (`a_visual_under_a_role_asks_for_its_groups`, `a_role_both_ways_asks_for_groups`, `a_role_not_written_whole_is_asked_for_rows`, and drawn
roles over visuals, on the fake server and the real ones). What the visuals of [directquery-visuals.md](../dev/directquery-visuals.md#under-a-role) ask under nine kinds of roles is there.

Tests: `crates/engine/src/direct_query_tests.rs` over the fake Snowflake account (synthetic rows):
a visual reads the source with the model's columns selected, a visual filter folds into the
statement with the answer unchanged, a measure with `CALCULATE(…, ALL(…))` reads the whole table,
the cap refuses, a connector not allowed keeps the old reason without any request, and a refresh
reads the source again. `crates/engine/src/direct_query_agg_tests.rs` over the fake Snowflake
account, the fake Databricks warehouse and the fake TDS server: visuals answered from groups give
the values (rows and totals) of the same visuals answered from the rows, the statements sent hold
`GROUP BY` (with the `WHERE` of a sent filter, `HAVING COUNT(*) > 0` without keys), and visuals
that need more send none; implicit averages and counts; text (case variants, quotes, an
injection attempt, unicode, `#(lf)`), list and date filters sent bound, with the same values;
a dimension joined (DirectQuery and Dual) with the same values, a both-direction relationship
and a dimension with a duplicated key left on the rows; SQL Server text keys grouped at the source for a `BIN2` column and not for a
case-insensitive one; over the fake PostgreSQL server, the `SELECT`s of visuals answered from the
rows name only the columns they need, with the values a read of every column gives.
`crates/engine/src/direct_query_iter_tests.rs` and `direct_query_fold_tests.rs`, over the fake
PostgreSQL and MySQL servers (the second answers with a small SQL evaluator of its own, with
SQL's NULL and number rules): iterators of products, sums, differences, constants, negations,
`RELATED` columns and `FILTER` conditions give the values of the rows by group, in totals and by
a column of the joined dimension (blanks, negatives, fractions, Currency), and a `RELATED`
across a both-direction, many-to-many or inactive relationship, or to a table of another
connection, reads the rows. Since 2026-12-17 `direct_query_fold_tests.rs` also checks, over
the fake PostgreSQL, MySQL, TDS, Snowflake and Databricks servers, with the values of the same
visuals answered from the rows: a table of two partitions read in one statement with one
`UNION ALL`; a snowflake (fact → product → category → segment) joined in the `GROUP BY` with
two and three `LEFT JOIN`s, a both-direction step left on the rows; measures
activating an inactive relationship by `USERELATIONSHIP` joined on its column (since 2026-12-18
also visuals mixing them with measures of the active relationship and of a third one, one
statement per relationship, under a filter that leaves a group to one statement only; a
distinct count beside them left on the rows), snowflakes whose chain breaks answered from the
`GROUP BY` with the chain's tables read whole; and over PostgreSQL a Dual table read
alone from its source until a refresh stores its rows, then from them with no statement sent. Since
2026-12-18 it also checks a dimension related on text keys (`é` and `e`, each spelt one way in the
fact) joined in the `GROUP BY` with the rows' values, as it is on PostgreSQL and a SQL Server
`BIN2` column and under the explicit binary collation on both sides of the `ON` for a MySQL
`utf8mb4_0900_ai_ci`, SQL Server `CI_AS`, Snowflake `en-ci` and Databricks `UTF8_LCASE` column
(the fakes join under the column's own collation without it), and one whose key `east` the fact
spells three ways, beside values outside ASCII, left on the rows with its note's reason. Also
since 2026-12-18, over the five fakes: a key spelt several ways in ASCII (`East`, `east`,
`East ` for the dimension's `east`, `west` for `West`) joined on `UPPER(RTRIM(…))` with the
rows' values, and a both-direction relationship joined for a filter on the fact and left on the
rows, with its reason, for a filter on the dimension. Since the later lot of 2026-12-18, over the
five fakes: a many-to-many relationship (a key in two groups, fact keys the dimension lacks)
answered from the fact's `GROUP BY` of its key with no `JOIN`, the dimension read whole, with the
rows' values (no blank group, the total counting each sale once, a distinct count and an average
included), also under a filter on the dimension; the both-direction relationship joined for a
filter on a second dimension related one way to the fact, and left on the rows with its reason
for a filter on a table reached through the dimension; and a `RELATED` across a both-direction or
inactive relationship left on the rows with its note's reason. Since 2026-12-19, over the five
fakes, with the rows' values (`many_to_many_chained`, `joined_and_many`, `both_ways`,
`text_beyond_ascii` in `direct_query_fold_tests.rs`): a snowflake ending many-to-many (fact →
product → kind, product's category in two kinds), one through a many-to-many dimension (fact →
tag → tag group, a tag whose group is missing in the blank row), a many-to-many dimension beside a
measure activating an inactive relationship (two statements), a fact column joined to product and
grouped for a many-to-many dimension (product read whole); the both-direction relationship
under a filter on the dimension, on a table reached through it and beside a second pass, a
both-direction snowflake step and a both-direction relationship read only by `RELATED`
(`both_joined`: the same values as one way); keys spelt several ways beside `É` joined
upper-cased everywhere, beside `é` and `É` joined on PostgreSQL only (its fake upper-cases ASCII
under `COLLATE "C"`, the others every letter) and read as rows elsewhere with the reason, and a
key spelt several ways on a column of a dimension joined before it (fact → product → zone)
joined upper-cased.

#### Composite measures from the groups (G10, 2026-12-23)

A measure made of several aggregates of the fact is answered from the groups too
(`crates/engine/src/preview_dq_composite.rs`). Its *leaves* are the aggregates the row above
lists (`COUNTROWS(FILTER(t, c))` too, a constant counted on the rows kept); each is replaced where it
stands in the measure's text by the same aggregate of a hidden column of the groups, through the
measures it references, and the rest of the text is evaluated as written over the copy of the model
that holds the groups. The values are the rows' because the rest may read the fact only through what
the groups keep, the filter context and the group keys:

| Part of the measure | Rule |
|---|---|
| Functions | Those of a list (`FUNCTIONS`): scalars, `IF`, `SWITCH`, `DIVIDE`, `CALCULATE`, `FILTER`, `ALL` and the other modifiers, `VALUES`, `SELECTEDVALUE`, `ISINSCOPE`, `SUMX` and the other iterators, `RANKX`, `TOPN`, time intelligence; any other (`MEDIAN`, `RELATED`, `SUMMARIZE`, …) keeps the rows |
| A column of the fact it names (`Sales[Region] = "East"`) | A group key |
| A column of a dimension, a dimension itself (`FILTER(ALL(Calendar), …)`, `MAX(Calendar[Day])`) | Read with the dimension, which is joined |
| The fact itself | Only to remove its filters (`ALL(Sales)` as an argument of `CALCULATE`); its rows are not the groups' |
| `ALL(d)`, `REMOVEFILTERS(d[c])` as an argument of `CALCULATE` | Reads nothing: a table the visual does not read otherwise carries no filter |
| Aggregates of a dimension (`MAX(Calendar[Day])` beside `SUM(Sales[Qty])`) | Computed from the dimension's rows; the fact is the table every other one is a dimension of |
| `USERELATIONSHIP` | A leaf's own; beside it, only measures that are blank wherever their aggregates are |

A measure blank wherever its aggregates are, made of them and of constants (`[Amount] / [Units]`,
`DIVIDE(a, b)`, `a - b`, `IF(a > 1, a)`), has no value outside the groups, and the copy holds the
dimension rows the groups name, as for a lone aggregate. Any other (`a + 0`, `DIVIDE(a, b, 0)`,
`CALCULATE`, a comparison) may have one for a dimension row without a fact row, so the visual's
dimensions are read whole.

*Dynamic format strings (G345, 2026-12-23).* The format of each value comes from the groups with the
values (`crates/engine/src/preview_dq_formats.rs`): a format string expression is read as a measure,
its `SELECTEDMEASURE()` the measure formatted, so what it aggregates is sent too and the columns it names
are group keys. One that reads the value alone adds nothing to the query. One that needs more than the
groups (a `MEDIAN`, the measure's name) keeps the visual on the rows, and so does a window past the
snapshot's rows (`visual.rows`).

*Fewer groups.* A dimension related to the fact itself is grouped by the columns read and not by its
key (`slim`, `Dim::keyless`) when neither the visual, a filter nor a measure reads its key, and no
measure counts its rows (`COUNTROWS(Product)`, `SUMX(Product, …)`, `AVERAGE(Product[Rate])`): sales by
category and year come back as one row per category and year, not one per product and day. The copy
numbers the combinations of the dimension's columns, those of its rows when it is read whole, and
relates the groups on that number; a group whose columns are all blank and no row's belongs to the
blank row.

*Fewer joins.* A dimension of 100,000 rows at most, no `RELATED` through it, need not be joined: the
fact is grouped by its own key and the dimension read whole, which spares the source a join of every
row and a grouping by the dimension's texts (`fewer_joins`,
[benchmarks-log.md](../history/benchmarks-log.md#directquery-on-a-real-postgresql-and-a-real-mariadb-2026-12-23)). The
only dimension of a visual always is; of several, those that keep the groups within 10,000, a group per
key taking the place of one per combination of the columns read: by category and year, 500 products
are (500 × 3 years), and the 1,096 days are joined.

*On MySQL and MariaDB* (G281), whose servers look each row of the fact up in the joined table, the
groups may be up to 200,000, where each stands for 20 rows of the fact or more (counted by one more
query): 50 products and 1,096 days are 54,800 groups, related here. A dimension still joined, of
100,000 keys at most, is joined as its first million rows, which are all of them
(`Table.FirstN`, a `LIMIT` in the joined `SELECT`, `Dim::cut`): the server then keeps the joined rows
as a table of its own and indexes them by the key, whether the source's table has an index on it or
not, instead of merging the `SELECT` into the statement. A larger dimension is joined as before: kept
so, it cost more than its lookups. PostgreSQL hashes the joined table and gains nothing from either
([benchmarks-log.md](../history/benchmarks-log.md#directquery-measure-filters-two-facts-and-joins-2026-12-23)).

*As many groups as rows.* Where the dimensions are read whole and would spread the fact's rows over
more groups than half of them (last year's value by customer needs a group per customer and day), the
rows are read instead (`spread`): the combinations of the dimensions are counted first, and past a
million the fact's rows, by one more query.

*Many cells.* Past the number of cells the evaluator computes one by one, those of the groups are
computed all at once ([engine.md](../dev/column-store.md#measures-computed-for-all-the-cells)),
unless a measure activates a relationship.

*Dates.* Since the same day a relationship on two `date` columns is joined as one on whole numbers
is. On a column with a time of day the join does not fold; since 2026-12-31 the fact is grouped by that column and the dimension read beside it, related here as over the rows (a source tells
its moments apart at least as finely as the model holds them).

*Filters that keep blanks.* A condition a blank satisfies (`<> "Bikes"`, "is blank") on a table that is
the one side of a relationship is not sent: the rows it drops would leave the dimension, and their
fact rows would join its blank row, which the condition keeps. Until 2026-12-23 it was sent, and
the totals counted them.

*Filters the source does not take.* A text condition is sent as a list of the values the source holds, one
of each set its collation finds equal (`East` for `East ` too under MySQL's `utf8mb4_bin`), so only the
source may apply it. Where the conditions of a table do not all fold (a `TINYINT(1)` column of MySQL
beside a text), only those that do are sent, and DAX applies every one to the rows that come back
(2026-12-24, G482; before, the list was applied here and lost `East `).

*DirectQuery and imported texts.* A constant of a DAX expression, or of a filter's comparison ("is", "is after"), is
compared with a DirectQuery column by DAX's `=` (`é` equal to `É`), with an imported one by how the model stores texts (`é`
apart from `É`), so the two can differ on such values; and a value spelt several ways shows the first spelling the source
sends. The *list* of a filter is of members (the items picked in a slicer, a mark clicked, the first N, the groups that
a filter on a measure keeps) and is matched as the model stores texts on either way, here and in what is sent to the
source: the column shows `É` and `é` as two (2026-12-30, G1204; before, by `=`, so that a total counted a group left out).

Tests: `<source>_measures_made_of_several_aggregates_are_answered_from_groups` over the fake
PostgreSQL, MySQL, Snowflake, SQL Server and Databricks servers (the rows' values by group, by a
column of the product and as totals, under four filters),
`postgresql_date_keys_are_joined_in_the_group_by`, and against real servers when they are named,
`live_answers_are_those_of_the_data_imported` (`direct_query_live_tests.rs`): random measures under
random filters, compared with the same tables imported.

#### Calculation groups from the groups (G1096)

A calculation item puts its expression in the place of a reference to a measure, and its `SELECTEDMEASURE()` is that measure
([calculation groups](https://learn.microsoft.com/analysis-services/tabular-models/calculation-groups)). Over the copy of the model that holds the groups it does so of the measures as the groups give them (`preview_dq_items.rs`):

- where the visual, its filters and its measures name no calculation group, and none has an expression for no selection, nothing applies: the visual is asked as in a model without one, and its filters are sent;
- else the expressions of the items are taken apart with the measures ("Composite measures from the groups"), what they aggregate comes with the groups, and they go back to their items. A filter that chooses items leaves the others unread: an error stands in their place, which would send the visual to the rows;
- a measure that an item may change is no longer the aggregate its expression is, so no filter or top N on it is sent.

The rows are read for an aggregation of the visual's own beside an item, and for an item whose format string reads more than the value it writes.

#### Measure filters and top N at the source (G10, 2026-12-23)

A filter on a measure or an implicit aggregation, and a top N filter, are answered from the groups
(`preview_dq_having.rs`): what they read are aggregates and keys of the groups like the visual's own.
An aggregation a filter reads has a hidden column of its own, so a visual may show the largest amount
under a bound on their sum. The source also applies them (`Source::folds_having`: PostgreSQL, MySQL and
MariaDB; since 2026-12-31 SQL Server, ClickHouse, Trino and Starburst, Db2, BigQuery, Snowflake, Databricks and Amazon
Redshift; since 2027-01-02 Spark, Hive and Impala), where that cannot change the answer. Not asked: SAP HANA, Exasol, Vertica, the warehouses that
speak T-SQL in part (Synapse, Fabric, Dataverse). The groups are a table in parentheses, so a filter, an order and
a limit over them read the same everywhere (`sql_text::of_groups`); the order says where the blanks go in words, or by a
key of its own on SQL Server; BigQuery's puts the values that are no number (NaN) last as well. In the table:

| Sent | When | How |
|---|---|---|
| A bound on a value (`>`, `>=`, `<`, `<=`, `=` with a number, alone or in an `and`) | The value is one aggregate (`SUM`, `MIN`, `MAX`, `COUNT`, `COUNTROWS`, an iterator the source computes), a blank does not pass the bound, and each group of the source is one row of the visual: every key is a column the visual shows, or one a filter keeps a single value of, with one spelling of each value (whole numbers, dates, logicals, texts without case or trailing-space variants); no dimension is read whole; the measures have no value outside the groups; not for a matrix with columns, whose filter is on the groups of its rows | `Table.SelectRows` over the `Table.Group`: `SELECT … FROM (SELECT … GROUP BY …) AS bicraft_groups WHERE …`, which is a `HAVING`. The bound is one unit wide but for a count, and the filter is applied again here, to the value as the model stores it |
| A top N filter (N up to 1,000) | No filter is on a measure (the total then tells its own first N, among what that filter keeps; since 2026-12-31), its measure is one such aggregate, the filters beside it are all sent and keep one value of any other column, and its column has more than 1,000 values (100,000 where the visual shows columns of that dimension only): with fewer, the groups hold them all and one query is better than two | A query of its own: the column grouped, `Table.Sort` by the value and `Table.FirstN` of N + 100 (`ORDER BY … LIMIT`), blanks left out. The values found replace the filter as a list, sent like any other; `direct_query.top_n` holds the statement |

`TOPN` keeps every value tied for the last place and `LIMIT` does not: the values past N that equal
the last one are kept too. When every value sent past N is tied, and when a kept value is blank, 0, FALSE
or an empty text (which a list would match with a blank), the filter is evaluated here. MySQL and MariaDB are not asked for a top N over a text of a joined dimension:
grouping by it takes them far longer than sending the rows (100,000 customer names: over a minute). A
top N the source did not answer, over more than 10,000 values of a column the visual does not show, is told before the visual since 2026-12-31 (`told_here`): the table of that column and of the value,
which has its own groups (by the clients' numbers, their names read beside), gives the values kept, and the visual is asked with them as a list. Where that table has no groups
either, the rows are read (`crowded`), as before. A visual under a filter on a value has no total here (as over imported
tables), so nothing needs the groups dropped. When the evaluator gives a filter up (too many
combinations) and shows the visual without it, that is no answer from the groups: the cells are
computed all at once, else the rows are read.

#### Several facts (G10, 2026-12-23)

Measures of several facts (sales and returns by product and year, `[Sales] - SUM(Returns[Cost])`) are
answered by one `GROUP BY` per fact (`Grouped::several`), each keyed by the columns that fact reaches
through its relationships: a column it does not reach does not filter it, so the visual repeats its
value there, as DAX does. The dimensions are read whole and both facts related to them by the same keys
or the same numbers (`same_keys`). The facts must be apart (`apart_facts`): no filter goes from one to another, nor to one
from a table of the visual that it does not reach by many-to-one relationships, whatever the other relationships of the model
(`preview_dq_flows.rs`; until 2026-12-29 one relationship filtering both ways, or many to many, anywhere in the model kept the rows).

*Facts that filter each other, and what no join of the source reproduces* (G1096, 2026-12-29, `Way::Apart`). The sales filter
the stores both ways and the stores filter the visits: a group of the visits then depends on which stores have sales. Each fact is
grouped by its own columns of the relationships to the tables a filter may cross between those of the visual (`flows::between`), and by
the columns the visual names; those other tables are read whole, imported ones being the session's own. The copy then relates
them all as the model does, both ways or many to many, active or activated by a measure, a key held twice included, since
the propagation of filters reads nothing but these columns. It is done where the groups are few beside the rows ("Rows with their number").
A table related to nothing the visual aggregates (a budget that `TREATAS` filters) is read whole beside the groups.

*Tables the visual does not read* (`preview_dq_others.rs`). A second fact related to the visual's
dimensions matters to it only by the blank row its unmatched keys give them. Before, it was read whole
for that, and where the copy numbered a dimension without its key the comparison gave a blank row that
is not there (`[Units] + 0` by month, in a model with returns, had a row without a month). Now its
relationship is left out where the measures have no value outside the groups, or where a filter on the
dimension is sent; else the distinct keys of both columns are grouped at the source, kept for the
session, and its rows replaced by one of blanks when a key is unmatched. A dimension of the fact that
nothing reads or filters is not read either. Since 2026-12-24 (G687) an inactive relationship is treated
alike, as it gives a blank row too; between two tables of the groups, it is kept where a key is unmatched,
and the rows are read when the source does not tell the keys.

Tests: `<source>_filters_on_values_are_applied_to_the_groups_at_the_source` and
`<source>_measures_of_two_facts_are_answered_from_the_groups_of_each` over the fake PostgreSQL and MySQL
servers (`sql_server_filters_on_values_are_answered_from_groups`: nothing sent), and against real servers
`live_filters_on_values_and_two_facts_are_those_of_the_data_imported`: random visuals under random
bounds, top N and column filters, compared with the same tables imported.

#### Rows with their number (G1096, 2026-12-29)

*Measures that see how many rows have each value.* `MEDIAN`, `PERCENTILE.INC`, `PERCENTILE.EXC`, `STDEV.*`, `VAR.*`, `GEOMEAN` and `PRODUCT` of a column
make it a key of the groups, which come with their number of rows: `SELECT category, amount, COUNT(*) … GROUP BY category, amount`. The
copy holds each group as many times as it has rows, its sums and counts the first time only (`counted::repeated`, `ColData::repeated`:
the codes are runs, so millions of repeated rows take little memory), and the evaluator's own function runs over it: nothing is translated to SQL,
so interpolation, blanks and types are those of the rows imported.

*Functions over the rows and over combinations* (`composite::Reading`). When a visual cannot be answered from sums alone, its measures are taken apart
further: iterators over the table (`MEDIANX(Sales, …)`, `SUMX` of an expression the source does not compute), `SUMMARIZE` of its columns, `ADDCOLUMNS`,
`TREATAS`, a `FILTER` of its rows as a filter. The columns they name are keys and the groups stand for all the rows. Three things keep that exact:
the copy lacks the columns it was not given, and an evaluation that asks for one is void (`State::dq_short`); a measure evaluated in the row context of the
table (two rows alike would be one filter) and functions that compare whole rows are refused (`Composite::told_apart`); and every group is
repeated as counted.

*Rows read otherwise* (`preview_dq_counted.rs`). What still needs the rows of a table (under roles, where "Groups under a role" does not hold, it reads them all) asks for the different combinations
of the columns it reads and their number (`path: counted`), whatever the measures and the relationships: DAX over a table's rows depends on nothing
else. `rows` in the note is then the number of combinations.

*When* (`counted::way`, `counted::spares`). The table has 50,000 rows or more, is not the one side of a relationship, and the combinations
are at most a quarter of its rows, as far as the number of values of each column tells (the rows of the dimension for a key, the distinct values counted
at the source for another column, each asked once a session). Where the rows are more than `max_rows`, which was an error, the combinations are asked for up to four
times that estimate, in a table of any size, and the error comes only if they are too many too.

#### Distinct counts at the source (G1096, 2026-12-29)

A distinct count does not add up, so from the groups `DISTINCTCOUNT(Sales[Client])` by category needs a group per category and client, and beside another
distinct count one per category, client and product: as many as the rows. Where the column has 10,000 values or more, the source counts them itself
(`preview_dq_levels.rs`): `SELECT category, COUNT(*) FROM (SELECT category, client … GROUP BY category, client) GROUP BY category`, one statement for the
rows of the visual and one for each level of its totals (a matrix has a level per depth of its rows and columns; at most 12 statements). The visual's own groups come with
a mark each, a number drawn from the group's place, and each level's counts are put on the first group of its cell in hidden columns beside the sum of that cell's marks. The measure takes the count
that stands once in the cell beside the sum its own groups have: two different sets of groups do not add up to the same but by one chance in a thousand million, so
whatever filters the evaluator applies, a count is not shown for other rows than its own (the number of rows, compared until 2026-12-31, is the same for a year and
for the same days moved by one, where each day has as many sales). A cell without such a level is an error and the visual goes
the next way. Not for other measures that change the filters, filters on values, nor a text column the source and
the model do not tell apart alike.

Last year's clients are those of another cell of a chart by year, or of a table filtered on one year. The total of a table of several years reads the same days a year
before, which is no cell of it: since 2026-12-31 such a level is kept to those days (`Within`: `WHERE day >= … AND day <= …`), found from the calendar as the function of the measure moves it, and so
is the total of the years that a filter keeps. The marks tell here too whether the days are the right ones.

Counted the same way since 2026-12-31: a field's own "Count (Distinct)"; `COUNTROWS(SUMMARIZE(Sales, Sales[a], Sales[b]))`, the combinations of columns of the
fact; `AVERAGEX(SUMMARIZE(Sales, Sales[a]), [m])` where `[m]` is a sum of a column or the number of rows, which is the sum of all
by the number of combinations that have a value.

#### Dates grouped by period (G238, 2026-12-31)

Last year's sales by client read the days of the calendar, so the source grouped them by client and day: nearly as many groups as rows. Where the visual and
its filters tell the days apart by the year or the month only, and the measures read them only to move them by whole periods (`SAMEPERIODLASTYEAR`, `DATEADD` and `PARALLELPERIOD` by months,
quarters or years, `DATESYTD`, `TOTALYTD` and the like, the previous and the next month, quarter or year), the source groups by those columns (`preview_dq_periods.rs`), and each group stands on the first day of its period. The columns read of the
calendar make the periods, with one more whole number of its own (its year, its month) where they do not do. Checked before: the calendar has every day once from its first to its last, each period is one run of whole
months, and what each function gives for each period is whole periods. Otherwise, and where the groups by day would be fewer than 200,000, the days are the key as before.

#### Queries from groups (G1005, 2026-12-31)

`dax.evaluate` asks a live fact for groups too, where the query is one a visual could ask (`preview_dq_query.rs`): one `EVALUATE` of `SUMMARIZECOLUMNS(columns, filters, "name", value, …)`, of the same within `TOPN`, or of
`ROW("name", value)`, sorted by what it gives. Its filters are lists of constants (`TREATAS({…}, t[c])`, which go to the source as a visual's) or `FILTER`, `ALL` and `VALUES` that compare columns with constants. Its values are made
measures of the copy of the model that holds the groups, and the query is evaluated over that copy; the `direct_query` note tells the statement, as a visual's.

Queries written by hand ask for groups too: `SUMMARIZE(table, columns, "name", value, …)`, where the table is the one its values aggregate, and `ADDCOLUMNS` of such a `SUMMARIZE` or of `VALUES` (`DISTINCT`, a `CROSSJOIN` of these), within `FILTER` on what it gives,
`CALCULATETABLE` and `TOPN`. In `ADDCOLUMNS` each value has to be one that takes the filters of its row: measures, `CALCULATE`, and arithmetic of them (`SUM(t[c])` alone is that of every row). Values of columns have a row whatever is beside them, so their tables are read whole.

`UNION` of such tables, and `GENERATE` or `GENERATEALL` of one for each row of another, ask for the groups of all their columns together (2027-01-02, `several`): each table of the query is then a grouping of these groups, evaluated over the copy as the query
writes it. In the second table of a `GENERATE` each value has to take the filters of the row around it, as in `ADDCOLUMNS`. A list of constants goes to the source only where every table of a `UNION` has it. Two tables of a `UNION` whose values differ in type, or that
list the combinations of two facts, read the rows.

Any other query (several `EVALUATE`, `ROW` of an expression over `ALL`) reads, of each table of 50,000 rows or more, the columns it names, those alike once each with their number where they are few (`columns` in `preview_dq_query.rs`). One that gives the rows of a table, or compares them whole, reads
every column, and so does one with `detail`. Smaller tables, and those read whole already, are read whole: they serve the queries that follow.

Under roles that the source can be told whole ("Groups under a role"), a query goes the same way over the tables as the roles leave them (`answer_query` in `preview_rls_groups.rs`), See records among them; not one that asks what the model is made of (`INFO.`), nor one that the blank row of a table may change.

A dimension grouped by its key, not joined, multiplied the keys a distinct count makes (10 million groups for the clients by category); it is joined where that makes three times fewer groups.
MySQL and MariaDB join slowly and write large groupings to disk: past a million groups there, the keys and then the rows are asked for as before, while `max_rows` allows them (`joined_slowly`). The different values of one column are not grouped there since 2026-12-31:
the connector writes `COUNT(DISTINCT c) + MAX(c IS NULL)` in place of the rows of the two groupings (`one_level`, `crates/mysql/src/sql.rs`), which counts the clients of twelve categories over three million sales in 4 s where they took 32 (MariaDB 10.11).

The levels of a visual are statements of their own, sent together, and not one with `GROUPING SETS`: PostgreSQL 16 runs that one without its parallel workers, in 5.7 s where the four levels of the clients by category and year take 2.3, 1.8, 0.9 and 0.3 s; MariaDB has none.

*Statements sent together* (`preview_dq.rs`, `together`). The statements of a visual that do not depend on each other (one per fact, one per level of
a distinct count) are sent four at a time, fewer where the model says so (`dataSourceDefaultMaxConnections`, `maxParallelismPerQuery`,
[TOM Model properties](https://learn.microsoft.com/dotnet/api/microsoft.analysisservices.tabular.model)). A cancelled visual stops them all.

Tests: `counted_rows_of_a_source_answer_as_its_rows_imported` (real servers) and `counted_rows_of_a_fake_source_answer_as_its_rows_imported`: random visuals of random
models, however few their rows, against the same tables imported; `visuals_ask_for_their_groups`: what sixty-seven visuals ask over ten million rows
([directquery-visuals.md](../dev/directquery-visuals.md)).

#### First rows (G1114)

See records and `EVALUATE Table` show a thousand rows at most of a table that may hold millions. Where the query is one table, alone or in `CALCULATETABLE` under filters on columns, in no order or in
that of one of its columns of numbers or dates, the source filters, orders and sends the first rows, and another statement counts them all (`preview_dq_firsts.rs`): `Table.FirstN(Table.Sort(…), n)` and a
`Table.RowCount`. The query is then evaluated over these rows on a state of its own, its `row_count` being the source's. So a table of more rows than `max_rows` shows its first ones too.

- A filter on a column of the table is sent as a visual's. One on a table it leads to, by the one active relationship between them, is read first: the keys it keeps, 1,000 at most, are a list sent for the relationship's column.
- The table is read whole as before where a part cannot be sent alone: a condition that blanks meet (unless another one on the column drops them), a text compared by `=` (`é` is `É` there, and not in a list of members), an order of texts or of two columns, a relationship that
  filters both ways, calculated columns, roles, tables under 50,000 rows, those read already, and a column of doubles that holds "not a number", which sources order in their own ways.

**The first groups of an export** (`may_cut`, `first_groups`, `preview_dq_having.rs`). Where the visual is a table in the order of a whole number, an amount or a day first, each group of the source is a row of it, and its values read no
other group, the source orders the groups by that column and sends half as many again as the rows wanted. The groups of the last value sent may have others beside them, so they are left out; if too few are left, every group is asked for as
before. The export then says that there are more rows, not how many. Not asked where so many groups have one value that these would be too many.
In the order of a value, the largest first, they are asked for too (2027-01-02, `largest_groups`): where the value is one sum, minimum or maximum, its groups without a value left out, as they come last. If fewer come than were asked for, every group is asked for.

Tests: `first_rows_of_a_list_are_asked_of_the_source`, `an_export_asks_its_source_for_the_first_groups`; on real servers, `live_first_rows_are_those_of_the_table`, `live_exports_ask_for_the_first_groups`.

#### The same rows imported (G285, 2026-12-24)

`preview_eval_dq_same_tests.rs` writes the random models of G285's comparison
([engine.md](../dev/column-store.md#tests-of-the-store))
into a real PostgreSQL, MySQL or MariaDB, SQL Server, ClickHouse, Trino or Db2 and asks random queries and visuals twice: of the tables in DirectQuery, some of them
Dual or imported, and of the same tables imported. Texts come under four collations of each server, whole numbers in 32 or
64 bits, days as `date` or with a time, NaN on PostgreSQL, dates from 1800 to 9999, and now and then a `max_rows` below the tables' rows, whose
answers must be refused and never cut. A difference is printed with its query and its rows shrunk.

```sh
export BICRAFT_POSTGRESQL_TEST_SERVER=host:port BICRAFT_POSTGRESQL_USER=… BICRAFT_POSTGRESQL_PASSWORD=…
export BICRAFT_MYSQL_TEST_SERVER=host:port BICRAFT_MYSQL_USER=… BICRAFT_MYSQL_PASSWORD=…
# also BICRAFT_SQLSERVER_…, BICRAFT_CLICKHOUSE_…, BICRAFT_STARBURST_… and BICRAFT_DB2_… (SQL Server's as host,port)
export BICRAFT_CLICKHOUSE_TEST_CLIENT="docker exec -i -e CLICKHOUSE_PASSWORD NAME clickhouse-client --user …"
cargo test -p bicraft-engine --lib of_a_source_answer    # BICRAFT_FUZZ_CASES, _SEED, _FAILURES
```

The rows are written by the servers' own clients (`psql`, `mysql`, `sqlcmd`, `clickhouse-client`, `trino`, `db2`), or by the
command `BICRAFT_…_TEST_CLIENT` names (one inside a container), which reads the statements on its input and finds
the password in the client's usual variable; in a schema or a database the test makes and drops, so the user must be allowed to
create one. Without these variables the tests print a note; `a_fake_source_answers_as_its_rows_imported` runs a few
seconds of the same against the fake PostgreSQL server on every run.

What is read as rows since: a visual under row-level security whose filters cannot be written whole ("Groups under a role") reads every column (the roles keep rows by their place in what
was read); a minimum or maximum of a double column that holds NaN, and an iterator's condition on one, where NaN is the
source's greatest number (PostgreSQL, Snowflake, Databricks: the column's maximum is asked with the groups); a sum at a bound of 64
bits; a Currency past its range in a condition or a counted value. The dimensions are read whole, as for a measure with a value
everywhere, for a filter on a value that a blank passes, "Show items with no data" and a column of a dimension alone. A filter
on a table whose keys give a related table its blank row is not sent where a value may show that row, nor is
any filter beside "Show items with no data".

*The other sources* (G612, 2026-12-24). The same on SQL Server 2022, ClickHouse 26.12, Trino 484, MySQL 8.0 and 8.4 and
Db2 11.5.8, now with infinities beside NaN (PostgreSQL, ClickHouse, Trino), reserved words, spaces and every quote in
the source's names, `money`, `datetime`, `datetimeoffset`, `timestamp with time zone` and `LowCardinality` columns, zero dates
of MySQL. Corrected: a minimum, a maximum or a condition over a NaN on ClickHouse and Trino; sums past 64 bits that ClickHouse wraps;
a NaN of a joined dimension under a condition or in a `MAXX`, on every source that holds one; and, on every source, the
"(Blank)" item of a slicer whose table is related to a DirectQuery one: its keys are grouped at the source
(`preview_dq_others.rs`, `distinct_keys`, `unmatched`), or that column of its rows read where the source does not group it as DAX does (a moment).
Keys past 2^53 that share a double are two keys there.

#### Lists of columns alone (G593, 2026-12-24)

A slicer lists what `VALUES` of its column holds, the blank member of a related table's unmatched rows among it
([interaction-oracle.md](../dev/interaction-oracle.md), rule 3). Over DirectQuery the related rows are not read for this: the source groups the
distinct keys of the relationship's two columns (kept for the session), and they are compared as the model relates them, along the
snowflake and through one-to-one relationships. A column the source does not group (a date with a time) is read alone. An imported table
beside a DirectQuery one gives its own keys. `data.blank_item_reason` says why when the keys cannot be had.

The combinations of columns of several tables, without a value, are those of the rows of one table: one of them that reaches the others by many-to-one
relationships, else the first of the model that reaches them all. A top N filter by a measure of another table does not change which: such a
visual reads the rows (`rows_because`), and one answered from aggregation tables keeps its detail table related.

#### Iterators sent to the source (G141)

A measure `SUMX(t, e)` or `SUMX(FILTER(t, c), e)` (also `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`)
of the visual's DirectQuery fact `t` is answered from the groups when `e` and `c` are made of the
parts below, and the source folds row expressions (`folds_products`: PostgreSQL and MySQL, and
since 2026-12-08 Snowflake, SQL Server and Databricks). `e`
becomes the M body of `Table.TransformRows(_, each …)` in the grouping, `c` its `if c then e else
null`, and the source computes `SUM(e)`, `SUM(CASE WHEN c THEN e END)`, … in the same `GROUP BY`
([data-sources.md](data-sources.md) "Query folding"). At most 32 parts, and since 2026-12-31 the values of its lists apart, 1,000 at most (`MAX_ROW_CONSTANTS`); anything else keeps the
rows. The DAX rule is the engine's (`crates/engine/src/preview_eval.rs`, the Currency table in
[dax-functions.md](dax-functions.md) "Currency arithmetic"); the SQL is what each source computes
("What each source computes" below).

| Part | DAX rule | Sent as | Kept on the rows |
|---|---|---|---|
| `t[c]`, `[c]` | a whole number, double or Currency column of `t` (`[c]` only when no measure has that name) | the column; whole numbers cast to `bigint` / `SIGNED` (Snowflake: as they are; SQL Server `bigint`; Databricks `DECIMAL(38,0)`), every column to `double precision` (Snowflake and Databricks `DOUBLE`, SQL Server `float`; MySQL: a product from `1e0`) when the value has a double | text, dates, logical columns |
| `RELATED(d[c])` | the column of `d`'s row the fact row relates to, blank when none (also when a row is missing at any step of a chain of relationships) | the column joined from `d` (`LEFT JOIN`, `d` joined once even when the visual also reads it; not a group key when only `RELATED` reads it); since 2026-12-12 also a `d` reached through middle tables (fact → `m1` → … → `d`, each step such a relationship, at most 5 steps): each table joined after the one before it, on that table's joined column (`LEFT JOIN … ON m_column = d_key`), so a fact row whose row at any step is missing reads NULL | `d` not a DirectQuery or Dual table of the same connection, not on the one side of the only active, single-direction, many-to-one relationship on whole numbers, or a key held twice; through middle tables, also another path between the fact and `d` through relationships active or not, in either direction (a relationship between the fact and `d`, two middle tables that both link them, a shorter or longer second chain: an ambiguous path), a step inactive, both-direction or many-to-many, or more than 5 steps |
| a constant | a whole number (below 2^53), or a double | `(2)` (SQL Server `CAST(2 AS bigint)`, Databricks `CAST(2 AS DECIMAL(38,0))`); a double `CAST(2.5 AS double precision)` / `2.5e0` (Snowflake and Databricks `CAST(2.5e0 AS DOUBLE)`, SQL Server `float`) | a double in a condition |
| `-a` | blank for blank | `(-a)` | |
| `a * b` | blank when either side is; whole × whole whole, × double double, Currency × whole Currency (exact); Currency × double a Currency: the double of its ten-thousandths times the double, rounded half away from zero (2026-12-10); Currency × Currency a double | `a * b` (NULL when either is); Currency × double as *Currency arithmetic* below; Currency × Currency as the product of their doubles (*Currency arithmetic*) | a rounding within another (`a / 2 * p`); a product whose Currency is past 900 719 925 474 or whose ten-thousandths pass 2^52 on some row (*Guards* below) |
| `a + b`, `a - b` (chains flattened: `a - (b + c)` is `a - b - c`) | blank only when every term is; a blank term counts as 0; whole + whole whole, + double double, Currency + whole or Currency Currency (exact) | `CASE WHEN a IS NULL AND b IS NULL THEN NULL ELSE COALESCE(a, 0) + COALESCE(-b, 0) END` | since 2026-12-31 Currency + double is sent, as the sum of two doubles: the expression has one type, a double, whatever its rows hold |
| `a / b` (2026-12-09 by a constant, 2026-12-10 by a column or an expression) | a double; blank for a blank `a`; a value divided by a blank or 0 is an infinity (NaN for 0 / 0); a Currency divided by a whole number or a double a Currency, rounded (*Currency arithmetic*); a number divided by a Currency, or Currency by Currency, a double | `(1.0 * (a) / n)` by a constant other than 0, else `(1.0 * (a) / NULLIF(b, 0))`, the double 1.0 first so no source divides whole numbers (PostgreSQL and SQL Server truncate, MySQL and Snowflake give a decimal); a value divided by a blank or 0 is counted by sign (*Infinities* below, 2026-12-12) or by the guard (*Guards* below) | `a / 0`; a visual with a row that divides a value by a blank or 0 where the quotient is a part of the row's value, its dividend a Currency (DAX fails) or its divisor a double or negated (its 0 may be -0, which gives the opposite infinity; no source's SQL shows a zero's sign), or a `MINX` / `MAXX` with a 0 / 0 (SQL has no infinity on every source: PostgreSQL and SQL Server fail on 0, MySQL and Spark give NULL); a Currency past 900 719 925 474, or a rounded quotient past 2^52 ten-thousandths (*Guards*) |
| `DIVIDE(x, y)`, `DIVIDE(x, y, a)` (2026-12-09; Currency 2026-12-10) | blank (or `a`) when `y` is blank or 0; else blank for a blank `x`; else `x / y`, typed as `/` | `(1.0 * (x) / NULLIF(y, 0))` (NULL for a NULL or 0 `y`, and for a NULL `x`), a Currency `x` as for `/`; with `a`, `CASE WHEN COALESCE(y, 0) = 0 THEN a ELSE … END`; a Currency `a` beside a double as *Mixed kinds* below | a double `a` where the quotient is a Currency; one with `a` added to a value of the other of the two kinds |
| `IF(c, v)`, `IF(c, v, w)` (2026-12-09) | `c` true: `v`; else `w`, blank without it; a blank condition is false; each row keeps its branch's type | `CASE WHEN c THEN v END`, `CASE WHEN c THEN v ELSE w END` (the conditions below are never NULL); a Currency `v` or `w` beside a value of another kind as *Mixed kinds* below | `c` not one of the conditions below (a number, text) |
| `SWITCH(TRUE(), c1, v1, …, e)`, `SWITCH(x, n1, v1, …, e)` (2026-12-09) | the first arm whose condition is true, or whose `n` equals `x` (a blank `x` matches no number), else `e`, blank without it | a chain of `CASE WHEN`, each arm of `SWITCH(x, …)` as `x IN (n)` | arms that are not whole numbers (`BLANK()`, text, doubles) |
| `x = n`, `<>`, `<`, `<=`, `>`, `>=` in `FILTER` | a blank compares as 0 | `COALESCE(x, 0) op n` (SQL Server and Databricks with `x`'s columns and the constants cast as in a value) | a constant that is not a whole number; `==` of numbers |
| `t[d] >= DATE(2026, 1, 1)`, `t[d] < dt"2026-02-01"`, the other operators, the constant on either side (2026-12-31; `RELATED(m[d])` too) | a date compared with a date; a blank is the day 0, 1899-12-30 | `d >= DATE '2026-01-01'` in each source's words, with `OR d IS NULL` where the day 0 passes, `NOT (…)` of the opposite under a `NOT` | two date columns compared with each other; a date with a part that is not constant (`TODAY()`); a source or a column whose filters by date are not sent either; a moment within a day, where the source's column holds days only |
| `t[c] = "x"`, `==`, `<>`, `<`, `<=`, `>`, `>=`, `t[c] IN {"x", "y"}` (2026-12-12; `RELATED(d[c])` too, 2026-12-13) | DAX's text comparison (*Text conditions* below) | `c IN (…)` of the source's values of `c` the evaluator keeps, or `NOT (c IS NOT NULL AND c IN (…))` of those it drops when a blank is kept; since 2026-12-13 the other side when it is shorter, or the runs of either side in the source's binary order as ranges (*Text conditions*) | a column the source does not compare exactly even under an explicit binary collation (a MySQL column outside utf8mb4 or whose collation is unknown, a SQL Server `char` / `varchar` in a code page other than 1252 or UTF-8); lists of both sides past 1,000 values and their runs past the 32 parts, runs some order of the source would cut (Amazon Redshift: no ranges); since 2026-12-13 two text columns compared with each other are sent as their ranks (*Text conditions*) |
| `x IN {n1, n2}` | strict: a blank matches no number | `x IN (n1, n2)` (NULL matches nothing); under a `NOT`, `(x IS NOT NULL AND x IN (n1, n2))`, so `NOT` of a blank's list is true as in DAX (SQL's `NOT (NULL IN (…))` is NULL, which `CASE WHEN` takes as false) | a list with `BLANK()` or tuples |
| `&&`, `AND(a, b)`; `\|\|`, `OR(a, b)`, `NOT(a)`, `NOT a` (2026-12-09 for the last three) | both; either; the opposite (each side a comparison or a list, never blank) | `AND`; `OR`; `NOT` (every condition is two-valued: comparisons of `COALESCE`d sides, lists as above) | a side that is not a comparison, a list or one of these |
| `SUMX` … `COUNTX` | blanks skipped; `COUNTX` counts the values that are not blank, a count of 0 blank; `AVERAGEX` their sum over their count | `SUM`, `MIN`, `MAX`, `COUNT` of the value (PostgreSQL and MySQL: `CAST(SUM(…) AS bigint)` for whole numbers; SQL Server `COUNT_BIG`) | `PRODUCTX`, `MEDIANX`, … |

*Currency arithmetic* (2026-12-10). The evaluator (`crates/engine/src/preview_currency.rs`,
[dax-functions.md](dax-functions.md) "Currency arithmetic") holds a Currency as a whole number
of ten-thousandths `u`. A Currency times a double `d` is `round(u × d)` ten-thousandths, divided by
a whole number or a double `b` `round(u / b)`, the product or quotient computed as doubles
(`u` as a double, exact below 2^53) and rounded half away from zero; a number divided by a
Currency, and Currency by Currency (divided or multiplied), are doubles with the Currency taken
as `u / 10000.0`. The source computes the same IEEE doubles: `u` is the Currency times 10 000 cast
to the 64-bit integer and then to the double (exact: no source's decimal-to-double conversion is
relied on), the product or quotient is the source's double `*` or `/`, and the rounding is
`CAST(SIGN(q) * (FLOOR(ABS(q)) + CASE WHEN ABS(q) - FLOOR(ABS(q)) >= 0.5 THEN 1 ELSE 0 END) AS
bigint) * 0.0001`: the fraction `ABS(q) - FLOOR(ABS(q))` of a double is exact, so a tie at half a
ten-thousandth goes away from zero as in DAX (no source's `ROUND` of a double does so on every
platform: PostgreSQL's rounds half to even, MySQL's follows the C library), and the bigint times
the decimal `0.0001` is an exact decimal of 4 places, summed exactly as the evaluator sums
Currency values. The M carrying it is `Currency.From(Number.RoundAwayFromZero(Double.From(a *
10000) * d) / 10000)` (`RowExpr::Round` of `RowExpr::Units`). A rounding within another one
keeps the rows (its SQL writes its operand four times).

*Mixed kinds* (2026-12-12, one type since 2026-12-31). `IF` and `SWITCH` have one type, whatever the row
([dax-functions.md](dax-functions.md)): a Currency beside a whole number is a Currency, beside a double a double. The
branches are sent in that type (`Binder::join`): the whole number as the exact decimal it is, the Currency as the
double of its ten-thousandths over 10 000, its range guarded. So a mix may stand anywhere: within a sum or a product, negated,
in `MINX` and `MAXX`.

`DIVIDE(x, y, a)` is of the type of its quotient, whatever `a` is (Power BI Desktop 2.161.851.0, 2027-01-01): beside a quotient that is a double, a
Currency `a` is sent as one. Beside a quotient that is a Currency, an `a` that is a double would be rounded to one: the rows are read.
Double sums keep the source's order of additions, as every double sum sent does.

*Guards* (2026-12-10). A row expression may carry a guard: the M of a row expression that is 1
for a row the source would not compute as DAX does, sent as a hidden `COUNT(CASE WHEN … THEN 1
END)` in the same grouped query; when any group counts one, the visual reads the rows. A guard
counts the rows where a value that is not blank is divided with `/` by a blank or 0 (`x <> null`
is `RowCond::NotNull`, SQL's `IS NOT NULL`), where a Currency turned into ten-thousandths is past
±900 719 925 474 (its double would not be exact), and where a product or quotient to round passes
±2^52 ten-thousandths (unless a whole divisor, a constant divisor of at least 1 or a constant
factor of at most 1 keeps it within the Currency's own). Each test holds under the conditions
that lead to it: a `FILTER`'s condition, an `IF` branch's condition (or its negation), the
earlier `SWITCH` arms not matching and the arm's matching, a `DIVIDE`'s blank or 0 divisor for
its alternate; so `IF(b <> 0, a / b)` and `SUMX(FILTER(t, b <> 0), a / b)` count no row. A
visual whose guarded rows exist sends the grouped query and then reads the rows.

*Infinities* (2026-12-12). DAX divides a value that is not blank by a blank or 0 into +∞ or -∞
by its sign, and 0 by 0 into NaN (`/` in `crates/engine/src/preview_eval.rs`: the IEEE quotient,
a blank divisor +0); SQL Server and MySQL have no infinity, and the others' NaN orders unlike the
evaluator's, so the source never computes one. Where the quotient is the row's value (the
iterator's value, an `IF` / `SWITCH` branch of it or a `DIVIDE` alternate, negated or not), the
dividend a whole number or a double and the divisor a whole number whose 0 is +0 (columns,
`RELATED` columns and constants added and subtracted, never negated), the grouped query counts
those rows instead of guarding them, three hidden `COUNT(CASE WHEN … THEN 1 END)` under the
same conditions as a guard plus `COALESCE(a, 0) > 0`, `< 0` or `= 0` (the sign flipped under a
`-`); the quotient itself is `NULLIF`'s, so the aggregate of the other rows is unchanged. The
measure on the groups is then the evaluator's over the rows: `SUMX` and `AVERAGEX` NaN with a
NaN row or rows of both infinities, else the infinity there is, else the other rows' value;
`COUNTX` counts those rows too; `MINX` -∞ with a -∞ row, else the other rows' minimum, else +∞
(`MAXX` the other way round); a `MINX` or `MAXX` with a NaN row reads the rows, as the
evaluator's order of NaN is its own (`infinite` in `crates/engine/src/preview_dq_agg.rs`).
`DIVIDE` never gives an infinity (blank or its alternate for a blank or 0 divisor), so it needs
neither.

*Text conditions* (checked 2026-12-09; sent since 2026-12-12). DAX's `=` on text (BIcraft's
evaluator, `cmp_text` in `crates/engine/src/preview_eval.rs`) compares the strings lowered
character by character with Unicode's full lower-case mapping, so it ignores case, keeps
accents (`é` is not `e`) and counts a blank as `""`; the Kelvin sign `K` (U+212A) lowers to
`k`, so it equals `k`; `==` and `IN` match a blank with a blank only. No source's own text
comparison is that one: PostgreSQL's `LOWER` follows the database's locale (ASCII only under
`C`); MySQL's default collation (`utf8mb4_0900_ai_ci`) ignores accents, its `PAD SPACE`
collations trailing spaces, and its `LOWER` lowers `İ` to `i`; SQL Server's `=` ignores
trailing spaces under every collation, and its `_CI_AS` collations, case-insensitive and
accent-sensitive, also ignore widths (`Ａ` = `A`) and group case variants as one value;
Snowflake and Databricks columns may carry a case-insensitive collation (`COLLATE 'en-ci'`,
`UTF8_LCASE`). So the condition is not translated: the rule of the filters' text conditions
(*Filters sent* above, `text_condition` in `preview_dq.rs`) is reused, exact. BIcraft reads the
column's distinct values with a folded grouping (`SELECT c … GROUP BY c`, at most 100 000,
cached for the session), which folds only on a column the source compares exactly (the
column's collation comes with each answer's column descriptions: PostgreSQL under
`COLLATE "C"`, a SQL Server `BIN` / `BIN2` collation from its collation flags, a Snowflake text
without a collation, a Databricks `UTF8_BINARY` string; MySQL's from `information_schema.COLUMNS`,
since a result's descriptions give the connection's: `utf8mb4_0900_bin`, or `utf8mb4_bin` up to
trailing spaces). Since 2026-12-13 a column of a case- or accent-insensitive collation is grouped
and listed under an explicit binary collation the source documents as exact (up to trailing
spaces, which the model drops): SQL Server `COLLATE Latin1_General_100_BIN2` (code-point
comparison of Unicode data and byte comparison of Windows-1252 data, Microsoft Learn "Collation
and Unicode support"; `…_BIN2_UTF8` for UTF-8 `varchar`; other code pages keep the rows, since
`COLLATE` could convert their characters), MySQL `COLLATE utf8mb4_bin` (utf8mb4 columns only),
Snowflake `COLLATE(c, 'utf8')` (its UTF-8 byte comparison, the function outranking the column's
collation; Snowflake "Collation support") and Databricks `COLLATE UTF8_BINARY` (an explicit
collation outranks the column's; Databricks "Collation"). The collation stands on the key in the
distinct values' `SELECT` and `GROUP BY` and on the column of the grouped query's list, so the
values are the stored ones, each case variant apart, and the evaluator's comparison decides as for
a binary column (`RemoteColumn::binary_collation`, `sql_text::key`). A visual's or slicer's text
filter on such a column goes in `WHERE` the same way (*Filters sent* above, `Pred::Collated`).
Joins and sorts do not use the collation: DirectQuery joins only on whole numbers, and text sorts
are not sent. It takes each value
as the model stores it (trailing spaces and control characters removed, then the first of the
values the model's culture stores as one, case-insensitive in English) and asks the evaluator's
own comparison (`compares`, the operators' `compare_vals` and `strictly_equal`) whether the
condition holds for it and for a blank. The grouped query then holds `c IN (…)` of the source's
values where it holds, or, when it holds for a blank, `NOT (c IS NOT NULL AND c IN (…))` of the
values where it does not (SQL's `IN` never matches a NULL); the texts are literals (PostgreSQL
`'…'` with the column under `COLLATE "C"`, SQL Server `N'…'`) or bound parameters (Snowflake,
Databricks), as a filter's. The source compares them exactly (SQL Server up to trailing spaces,
which the model drops too), so each row gets the evaluator's answer. Kept on the rows: values the
model stores as one that the condition does not treat alike, a value stored empty whose answer
differs from a blank's (`==`, `IN`), a condition whose lists pass 1,000 values and whose runs (below) pass the 32
parts of a row expression, and every
column the source does not compare exactly even under an explicit collation (a MySQL column whose
`information_schema.COLUMNS` query fails; since 2026-12-21 a MySQL column outside utf8mb4 is
compared converted to utf8mb4, and a SQL Server code-page column without a binary collation of
its own code page BIcraft uses as Unicode, `CAST(… AS nvarchar(max))`, G10). Like a filter's list, the values are those the source
held when they were read: a value added to the source later within the session is missed until
the session's DirectQuery cache is cleared.

Since 2026-12-13 a condition that keeps or drops many values is still sent when it can be written
in few parts (`texts_kept`, `text_set` in `preview_dq_row.rs`). Each side is a candidate: the
values where it holds (`c IN (…)`, `OR c IS NULL` when it holds for a blank: `List.Contains … or
not ([c] <> null)`) or those where it does not (`NOT (c IS NOT NULL AND c IN (…))`, `c IS NOT
NULL AND NOT (…)` when it is false for a blank; `c IS NOT NULL` alone when every value is kept),
and the one with the fewest parts that fits the row expression is sent (the list of the values
where it holds first, as before). When no list fits, either side is sent as its runs in the
source's order (`preview_dq_runs.rs`): the distinct values are sorted by code point, the
consecutive ones of the side make runs, and each run of two values or more becomes a range
`(c >= 'first' AND c <= 'last')` under the column's binary collation, a single value `c = 'v'`
(several single values one `IN` list), joined by `OR` behind `c IS NOT NULL` (a range is a
`RowCond::TextCmp` pair the fold accepts only behind that test, so it never meets a NULL, which M
and SQL treat differently). A source's binary order is not always code points: SQL Server's
`BIN2` orders Unicode data by code point per Microsoft Learn ("Collation and Unicode support")
but stores characters past U+FFFF as surrogate pairs, which a collation without supplementary
character support may order as two UTF-16 code units; a `varchar` in Windows-1252 orders by byte
(`€` is 0x80, before `é`); SQL Server and MySQL's `PAD SPACE` collations pad the shorter text with
spaces (a tab then sorts before the end of a text); Databricks' `UTF8_BINARY_RTRIM` trims trailing
spaces. BIcraft does not decide which one a column uses: a run is sent only when, in every one of
these orders (code points, UTF-16 code units, Windows-1252 bytes, each plain and padded, code
points trimmed; the orders checked only when some value holds what makes them differ), its first
and last values bound exactly the values of the run. The ranges then pick the same values
whichever order the source uses, so each row gets the evaluator's answer, and the staleness rule
of the lists applies. Sources that order texts so (`Source::folds_text_order`): PostgreSQL
(`COLLATE "C"`, the bytes of the database's encoding: UTF-8, Latin-1 and Windows-1252 databases
order as above), Vertica (binary collation), MySQL (`_bin` collations), SQL Server (`BIN` /
`BIN2`), Snowflake (`utf8`) and Databricks (`UTF8_BINARY`); not Amazon Redshift, whose
`COLLATE(c, 'case_sensitive')` order is not documented. Visuals' and slicers' text filters use
the same runs (`text_condition` in `preview_dq.rs`: past 1 000 values kept and 100 dropped, at most
64 runs, `Pred::Or` of `Pred::Compare` with an order on a text column, folded only for a caller
that stores text as a model does). Tests
`<source>_text_conditions_past_a_list_are_sent_as_the_values_dropped_or_as_ranges` and
`<source>_visual_text_filters_past_a_list_are_sent_as_ranges_or_the_values_dropped` for
PostgreSQL, MySQL and SQL Server (fake servers only, Sales[REGION] also holding 1 296 generated
texts of four letters among `a`, `A`, `n`, `N`, `z`, `Z`, an empty text and two spaces: `> "aaaa"`
sent as the 18 values it drops (17 under a padded collation, where the empty text and the
spaces are one), `< "N"` as the two runs of the values it drops (`É` and `é` sort with `e`,
before `N`, in DAX's order since 2026-12-15), `<>` keeping the blank as before,
`< "aaN"`, whose case variants scatter it in nine runs, reading the rows; a filter `>= "aN"`
keeping about 1 160 values sent as four ranges, `<> "East"` as the three values it drops; values equal
to the rows'), `runs_cut_by_another_order_are_refused` and the row SQL unit test (a range only
behind `IS NOT NULL`).

Tests
`<source>_iterators_of_text_conditions_are_sent_in_the_group_by` (fake servers only:
`East`, `east` and `East ` against `= "east"`, `e` apart from `é` and `É`, `<>` keeping the blank,
`IN`, `==`, an order with the column on the right; each also on a case-insensitive column, whose
fake groups and compares case and accent variants as one unless an explicit `COLLATE` is there),
`mysql_text_conditions_on_binary_collations_are_sent_in_the_group_by`,
`mysql_text_conditions_on_case_insensitive_collations_are_sent_under_a_binary_collation` and
`mysql_text_conditions_read_the_rows` (the collation query failing, a latin1 column).

A `RELATED` text column (since 2026-12-13), of a dimension joined one relationship away or
through a chain of them (*Iterators sent to the source* above: same connection, each step a
relationship the join follows, the only path), is listed the same way: its distinct values are
read from the dimension's own source (under its explicit binary collation when it has one), and
the list stands on the dimension's joined column in the grouped query (`"bicraft_dq_d0_v0"
COLLATE "C" IN ('east', 'East ')`), so a fact row whose dimension row is missing reads a NULL,
which the list treats as the blank DAX's `RELATED` gives (`<>` keeps it through the `NOT` form).
Tests `<source>_related_text_conditions_are_sent_in_the_group_by` for the five sources (fake
servers only: `RELATED(Product[REGION])` holding `east`, `East ` and `É` against `= "EAST"`,
`= "é"`, `<>` keeping the blank of a missing product, a strict `IN`, beside a condition on
Sales[REGION]; `RELATED(Category[REGION])` through Product, `é` listed apart from `e`; each also
on a case-insensitive collation; on PostgreSQL and SQL Server a relationship the join does not
follow and an ambiguous path read the rows).

Two text columns compared with each other (since 2026-12-13: `t[a] = t[b]`, a column with a
`RELATED` one, two `RELATED` ones; `=`, `==`, `<>`, `<`, `<=`, `>`, `>=`, each column one the lists
above take) are sent as a comparison of two whole numbers, each column's rank. DAX compares the two
stored values lowered (`"East" = "east"` is true), and no source compares two columns that way:
under a binary collation `East` and `east` differ, under the column's own case-insensitive
collation other things merge (accents on MySQL's default, trailing spaces and widths on SQL
Server), and no source documents its `LOWER` as Unicode's full mapping; SQL Server and MySQL also
refuse to compare two columns of different implicit collations. So the columns are never compared
with each other at the source: each is compared with constants, as above. BIcraft reads both
columns' distinct values, takes each as the model stores it, and puts them in classes by the
evaluator's own equality (`East`, `east`, `East ` in one), the blank in a class of its own or with
the values it equals. A class's rank is, for an order, the number of classes below it by the
evaluator's `<`, consecutive classes held by one column only sharing the lowest of their ranks; for
`=`, `==` and `<>`, the class's number, all the classes one column holds and the other lacks
sharing one rank per column. Each column's rank is a `CASE` of lists of its own values, under the
column's binary collation as a list of *Text conditions* is (`CASE WHEN COALESCE("a", '') COLLATE "C" IN
('East', 'east', 'East ') THEN 1 … ELSE 0 END`; the blank's rank is the `ELSE`), and the grouped query
compares the two ranks. In M it is `Record.FieldOrDefault([East = 1, …], [a] ?? "", 0)`, one part of the row expression
whatever the list holds (`RowExpr::Rank`, since 2026-12-31). The ranks are kept only when comparing them gives the evaluator's answer
for every pair of the two columns' values, the blank on each side included, so each row gets
DAX's answer whatever the case of its values (`Binder::texts_compared`, `ranked`).

Past 1,000 values, `=`, `==` and `<>` are still sent where no two values of the columns are equal without being
the same (`alike_only_when_same`: names that differ by their case only are): the source compares the two columns itself, under a binary collation, a null as the empty text (`COALESCE("a", '') = COALESCE("b", '')`,
`RowCond::SameTexts`, since 2026-12-31).

Kept on the rows, as for one column: a column the source does not compare exactly even under an explicit
collation, values the model stores as one that fall in different classes, a value stored empty
that is not the blank's equal, and past 1,000 values an order (`<`, `>=`) or values that are alike. Tests
`<source>_two_text_columns_compared_are_sent_in_the_group_by` for the five sources (fake servers
only: Sales[REGION] against `RELATED(Product[REGION])`, `East` equal to `east`, `é` and `É` to `É`, a
blank equal to a blank; `RELATED(Category[REGION])` against `RELATED(Product[REGION])` with every
operator, `é` equal to `É`, a blank below every text; under a `NOT`; values equal to the rows',
each also on a case-insensitive collation under its explicit binary one; Sales[REGION] compared
with itself; on MySQL a latin1 column reads the rows).

Not sure, so kept as the source computes them: whole numbers are exact 64-bit integers at the
source where the engine computes them in doubles (they differ past 2^53; past 2^63 the query
fails and the visual reads the rows); a Currency product past ±922 337 203 685 477.5807 wraps in
DAX where the source's `numeric` / `DECIMAL` does not; a sum of doubles is the source's, whose
order of additions may change the last digits; a model column whose type differs from the
source's (a source `numeric` modeled as a whole number) is computed with the source's values.

##### What each source computes (2026-12-08)

Sources: Snowflake's documentation ("Numeric data types", "Scale and precision in arithmetic
operations", "Conversion functions"); Microsoft Learn for Transact-SQL ("int, bigint, smallint,
and tinyint", "Data type precedence", "Precision, scale, and length", "money and smallmoney",
"COUNT_BIG"); Databricks' and Apache Spark's SQL references ("ANSI compliance", "DECIMAL type",
"Numeric literals"). Checked: the SQL text and, over BIcraft's fake servers (a small SQL evaluator
with each source's integer rule: SQL Server's `int` fails past 2^31, Spark's wraps), the values,
which equal the rows' (`crates/engine/src/direct_query_fold_tests.rs`). **Unchecked**: no
Snowflake, SQL Server or Databricks server ran these statements.

| Part | Snowflake | SQL Server | Databricks (Spark SQL) |
|---|---|---|---|
| whole numbers | `NUMBER(p, 0)`: exact to 38 digits, an error past them; sent as they are | `int` × `int` and `int` + `int` fail past 2^31 (an `int` sum too), so every whole column and constant is cast to `bigint` (fails past 2^63), conditions included | `INT` and `BIGINT` keep the low bits past their width without ANSI mode (an error with it), so every whole column and constant is cast to `DECIMAL(38,0)`: exact, its products and sums stay `DECIMAL(38,0)`, past 38 digits a NULL without ANSI mode (an error with it) |
| doubles | `FLOAT` is a double; with a double among the parts every column is cast to `DOUBLE` (a constant `2.5` is a `NUMBER(2, 1)`, so it is `CAST(2.5e0 AS DOUBLE)`) | `float` is a double (`real`, single precision, keeps the rows); every column cast to `float` | `DOUBLE`; every column cast to `DOUBLE` (`FLOAT`, single precision, keeps the rows) |
| Currency (`NUMBER(19, 4)`, `decimal(19,4)`, `money`) | `NUMBER(p, s)` × or + a whole number keeps scale `s`, exact | `decimal(19,4)` × `bigint` keeps scale 4 (at most 38 digits; under 6 places the scale is never cut), `money` × `bigint` is `money` (the same range as DAX's Currency, an error past it where DAX wraps); sums exact | `DECIMAL(19,4)` × `DECIMAL(38,0)` is `DECIMAL(38,4)` (scale 4 kept), exact, past 34 digits before the point a NULL without ANSI mode |
| blanks | `COALESCE`, `CASE WHEN … IS NULL`, `IN` (a NULL matches nothing) as in the table above | the same | the same |
| Currency arithmetic (2026-12-10) | `CAST(CAST((a) * 10000 AS BIGINT) AS DOUBLE)` (exact `NUMBER` product, then the cast); `CAST(… AS BIGINT) * 0.0001` is a `NUMBER(38, 4)` | `CAST(CAST(CAST((a) AS decimal(38,4)) * 10000 AS bigint) AS float)`: a `money` times 10 000 is a `money`, which fails past 922 337 203 685 477, so the decimal first; `bigint` × `0.0001` (`numeric(4,4)`) is a `decimal(24,4)` | `CAST(CAST((a) * 10000 AS BIGINT) AS DOUBLE)` (a `DECIMAL` past `BIGINT` would be NULL without ANSI mode: the guard keeps those rows off); `FLOOR` of a `DOUBLE` is a `BIGINT`, exact below 2^52 |
| divisions (2026-12-09) | `FLOAT` divided by `NUMBER` or `FLOAT` is a `FLOAT` (a `NUMBER` by a `NUMBER` would be a decimal); the double `CAST(1e0 AS DOUBLE)` first; `NULLIF` | `float` first (`CAST(1e0 AS float)`; `bigint` / `bigint` truncates); a division by 0 fails, so `NULLIF` | `DOUBLE` first; `DOUBLE` / `DECIMAL(38,0)` is a `DOUBLE`; `NULLIF` (a division by 0 is NULL without ANSI mode, an error with it) |
| `CASE`, `OR`, `NOT` (2026-12-09) | a `CASE` of `FLOAT` and `NUMBER` is a `FLOAT`, of two `NUMBER`s of scale 0 a whole `NUMBER`, of two of scale 4 one of scale 4 | `CASE` takes the type of highest precedence: `float` over `bigint`, `decimal` over `money` (both exact to 4 places) | `CASE` widens a `DECIMAL(38,0)` beside a `DOUBLE` to `DOUBLE`, two `DECIMAL`s of scale 4 to one of scale 4 |
| aggregates | `SUM` of `NUMBER` exact (`NUMBER(38, s)`), `COUNT` | `SUM` of `bigint` is `bigint`, `COUNT_BIG` | `SUM` of `DECIMAL(38,0)` is `DECIMAL(38,0)`, read back as a whole number |

PostgreSQL writes a Currency's ten-thousandths as `CAST(CAST((a) * 10000 AS bigint) AS double
precision)` (`numeric` exact, its cast to `bigint` fails past 2^63: the guard keeps those rows
off) and MySQL as `(1e0 * CAST((a) * 10000 AS SIGNED))` (MySQL's `CAST(… AS DOUBLE)` needs 8.0.17;
its `CAST(… AS SIGNED)` clamps past 2^63 with a warning, which the guard's bound keeps off); both
round with `CAST(… AS bigint)` / `SIGNED` of the exact whole double, times `0.0001`, an exact
`numeric` / `DECIMAL`.

PostgreSQL and MySQL divide as the first column says: PostgreSQL's `double precision` divided
by `bigint` is a double and fails on 0 (`NULLIF`), MySQL's `1e0` makes the quotient a `DOUBLE`
(its `/` of whole numbers is a `DECIMAL` of 4 more places) and gives NULL on 0. Each source's
double division is IEEE's, as the engine's: a row's quotient is the same double; only the sums
of quotients may differ in their last digits (the order of additions). A quotient past the
largest double fails the statement at PostgreSQL and MySQL where DAX gives an infinity; the
visual then reads the rows.

Kept on the rows for these sources too: everything the table above keeps; single-precision
columns; Snowflake's `NUMBER(38, 0)` (its `INTEGER`) is an exact decimal among BIcraft's source
types; since 2026-12-31 a column the model holds as a whole number is read as one (`Int64.From([c])`, `CAST(c AS
NUMBER(38, 0))` or the double of it), so its products are sent; so are SQL Server's `decimal(p, 0)` past 18 digits. Not sure: Databricks' products of three or more whole
columns can pass 38 digits where DAX computes in doubles (a NULL without ANSI mode, so a blank
where DAX gives a number; only past 10^38).

Since 2026-12-21 a MySQL key outside utf8mb4 is compared converted to utf8mb4 under
`utf8mb4_bin` (`CONVERT(c USING utf8mb4) COLLATE utf8mb4_bin`), and SQL Server `char` or
`varchar` in the Turkish (1254), a double-byte (932, 936, 949, 950) or an unknown code page as
the Unicode text BIcraft reads (`CAST(c AS nvarchar(max)) COLLATE Latin1_General_100_BIN2`):
joined, joined upper-cased or answered beside the dimension read whole as other keys are.

Left (2026-12-21): measures beyond one aggregate of a column, a `RELATED` through middle tables
in a pass activating a relationship (G204), a dimension only `RELATED` reads whose keys the
source's upper-casing meets otherwise than the model, and a MySQL key whose collation could not
be read keep the rows; a condition on several columns (`a = 1 || b = 2`) is applied locally; nothing was
compared with Desktop's DirectQuery answers or queries.

**Unchecked**: the files were not opened in Power BI Desktop; Desktop's dialog text and its exact
choice of tables to set to Dual (its "minimum set") were not compared; whether Desktop opens a
PBIP whose Import table BIcraft turned into DirectQuery was not tried.

## Incremental refresh policy

Sources: Microsoft Learn, "Incremental refresh and real-time data for semantic models",
"Configure incremental refresh and real-time data" and "Advanced incremental refresh and
real-time data with the XMLA endpoint"; the TMSL `refreshPolicy` object (BasicRefreshPolicy).

`table.set_refresh_policy {table, store: {n, unit}, refresh: {n, unit}, detect_changes?,
only_complete_periods?, realtime?}` writes the table's `refreshPolicy`; `table.remove_refresh_policy
{table}` removes it. Units are `day`, `month`, `quarter` and `year`.

| Dialog (Learn) | `refreshPolicy` |
|---|---|
| Archive data starting *n units* before refresh date | `rollingWindowPeriods` *n*, `rollingWindowGranularity` *unit* |
| Incrementally refresh data starting *n units* before refresh date | `incrementalPeriods` *n*, `incrementalGranularity` *unit* |
| Only refresh complete days (or periods) | `incrementalPeriodsOffset: -1` |
| Get the latest data in real time with DirectQuery (Premium) | `mode: hybrid`; it turns complete periods on |
| Detect data changes (a date/time column) | `pollingExpression`: BIcraft writes its own M, the column's `List.Max` (a fixed date when it is null) |
| — | `policyType: basic`; `sourceExpression`: the table's M query |

The rules BIcraft checks, each named in the error with what to do:

- the model has the `RangeStart` and `RangeEnd` parameters, names case-sensitive, of type
  Date/Time (`meta [IsParameterQuery=true, Type="DateTime"]`);
- the table is Import (or already hybrid by its policy) and has one M partition;
- the query references `RangeStart` and `RangeEnd` in a `Table.SelectRows` step (Learn: an equal
  sign on one bound only; BIcraft does not check which);
- the change detection column exists, is date/time and is not calculated.

Warnings: a refresh period longer than the archive period, a change detection column the range
filter also uses, real time needing a Premium, Premium Per User or Fabric capacity. The
compatibility level is raised to 1550 (1565 for real time) when lower. The service applies the policy
when it refreshes the published model, Desktop never, BIcraft when a refresh is asked to (below).
The snapshot's `model.tables[].refresh_policy` and `range_filtered`, and
`model.incremental_refresh`, feed the dialog (a table's menu › Incremental refresh). TMDL, TMSL and
PBIX round trips are in `crates/engine/tests/model/refresh_policy_tests.rs`.

### The policy applied

`model.refresh {apply_refresh_policy: true}` does what those pages and "Refresh command (TMSL)" say of the
service (`crates/engine/src/refresh_ranges.rs`). Asked for once: a table whose policy was applied
follows it at each later refresh. A table it was never applied to is loaded from `RangeStart` to `RangeEnd`, as
in Desktop, and the refresh's `warnings` say so.

| What | How |
|---|---|
| The current date | the refresh's local date: UTC on a server unless `--local-offset` or `TZ`, `utc_offset_minutes`, or `effective_date` itself |
| The refresh period | the last `incrementalPeriods` periods, the current one included; ending with the last complete one with `incrementalPeriodsOffset: -1`. Each is a partition, read whole at every refresh |
| Detect data changes | the `pollingExpression` is evaluated over each of them; one that gives what it gave when its rows were read is not read (`refreshBookmark`). Rows deleted without another change are not seen, as the maximum does not move |
| The archive | starts `rollingWindowPeriods` whole periods before the current one, up to the refresh period; each partition the largest whole period (year, quarter, month, day) that fits, never larger than the archive's unit. Not read again: a closed period's partitions are merged from the rows held |
| Names | `2026`, `2027Q1`, `2027Q204`, `2027Q20415` |
| Out of the archive | the partition is removed |
| One partition | `{tables: ["Sales"], partitions: ["2026Q3"]}` reads it again whole (late rows), the others kept |
| `apply_refresh_policy: false` | no partition changes, all are read |

Not said by Learn, and BIcraft's choice: a stretch of the archive that was never read (refreshes missed for
weeks, a longer archive, periods finer than the partitions held after a change of policy) is read once,
by itself, beside the rows held for the rest of its partition. A period read before it ended and archived since keeps
what it had then, as Learn's description has it; the refresh says so in `warnings`.

Every query of a range has `RangeStart` and `RangeEnd` bound to its bounds, in the queries it reads too.
Either every range loads and the file is replaced, or nothing changes. Where the ranges are kept:

- **PBIX**: `policyRange` partitions of the model (`Type` 6, `RangeStart`, `RangeEnd`, `RangeGranularity`,
  `RefreshBookmark`), each with its segments and its own `RefreshedTime`; the query stays in `sourceExpression`.
  Whatever reads or rewrites the model's queries (validation, unused objects, `sources.*`, renames, `redact`)
  reads that one too, and while a partition holds the query, the policy's copy follows it. Undo does not
  bring the old partitions back: the steps made before the refresh, and edits left unsaved over it (`force`),
  take the new ones, with which the rows are stored.
- **PBIP**: a `ranges` note beside the rows in `.pbi/bicraft-data.bin`, so that rows and ranges are replaced
  together and a daily refresh changes no file under source control. The TMDL keeps its M partition;
  `INFO.PARTITIONS()` gives the ranges. A project whose TMDL has `policyRange` partitions is read
  the same way.

**Real time** (`mode: hybrid`). The service queries the rows after the refresh period live, in a DirectQuery partition without
an end. BIcraft has no live partition beside imported ones: the complete periods are held as above, and the rows after them
are read at each refresh into a last partition, up to 9999-01-01, never kept from one refresh to the next. The refresh says so
in `warnings`. The policy stays `hybrid`, so the service makes its own live partition.

`schema: true` reads the columns of such a table from the query its policy holds; when they change, every range is read again.
A project saved as a PBIX, and a PBIX saved as a project, keep the ranges.

**Unchecked**: the files were not opened in Power BI Desktop nor published; a PBIX whose partitions are
ranges was read back by BIcraft only; Desktop's own `pollingExpression` text was not compared; the dialog's exact wording in Desktop was not compared.

## User-defined aggregations (2026-12-19)

Sources: Microsoft Learn, "User-defined aggregations" (Power BI, the Manage aggregations dialog
and its validations, page updated 2026-05-21); the TOM `AlternateOf` reference (`BaseColumn` or
`BaseTable`, never both; `Summarization`: GroupBy 0, Sum 1, Count 2, Min 3, Max 4; compatibility
level 1460 and above); the TMSL and TMDL Column object (`alternateOf`).

An aggregation table is an ordinary table whose columns each say which detail column they
summarize: the column's `alternateOf`. In TMSL it is `{"baseColumn": {"table", "column"},
"summarization"}`, or `{"baseTable", "summarization": "count"}` for Count table rows (the rows
of the detail table are counted); TMDL writes it as a nested `alternateOf` block with
`summarization`, `baseColumn: Table.Column` or `baseTable`; `metadata.sqlitedb` as an
`AlternateOf` row ([metadata-sqlitedb.md](metadata-sqlitedb.md)). The table's precedence is the
Table's `alternateSourcePrecedence` (a higher one is tried first; absent: 0).

`table.set_aggregations {table, columns: [{column, summarization, base_table?, base_column?}],
precedence?}` sets or removes (`none`, or an empty summarization) the mapping of each column
listed; the others keep theirs. The summarizations are `groupBy`, `sum`, `min`, `max`, `count`
and `countTableRows`. The rules are the dialog's validations as Learn lists them, checked on the
table's mappings after the change:

- a detail column of the aggregation column's data type, except for Count and Count table rows,
  which are only for whole-number aggregation columns;
- no chained aggregations: the detail table has no aggregations itself, and the aggregation
  table is not the detail table of another table's aggregations (Learn: a table A over a table B
  that has aggregations over a table C is refused); nor is it its own detail table;
- no two entries with the same summarization, detail table and detail column;
- the detail table is DirectQuery, not Import (Learn's words). BIcraft refuses an Import table
  only and lets a Dual one through; Learn names no rule for Dual.

Learn's combined example maps one aggregation table to two detail tables (Group by columns of
the date table and Sum columns of the sales table), so BIcraft allows several detail tables.
Desktop hides the aggregation table when the dialog's Apply all runs (Learn: aggregation tables
are hidden), so the command does too. The compatibility level is raised to 1460 when lower.
The snapshot gives each column's mapping as `model.tables[].columns[].aggregation`
(`{summarization, base_table, base_column}`) and the table's `aggregation_precedence`. TMDL,
TMSL and PBIX round trips (a new PBIX and an opened one) are in
`crates/engine/tests/model/aggregations_tests.rs`.

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a PBIX with a DirectQuery
detail table (a server that does not exist) and an Import aggregation table mapped by
`table.set_aggregations` (`groupBy`, `sum`, `countTableRows`, precedence 5). Desktop first shows
the prompt it shows for any model of several data sources, then opens the file; the file it saves
holds the mappings and the precedence unchanged. It asked how to connect to the detail table's
server before it drew any visual, also one the aggregation table could answer alone, so which
queries it answers from the aggregation table was not observed.

**Unchecked**: the dialog's wording, the order of its summarization list and whether Desktop
allows a Dual detail table were not compared.

### Aggregation hits (2026-12-20)

Sources: Microsoft Learn, "User-defined aggregations" (page updated 2026-05-21): its sections
on relationship-based and GroupBy-based aggregations, aggregation precedence, the functions
answered, the query-processing event that reports a rewrite, and row-level security. What Learn
does not state is marked as BIcraft's choice. No observation of Desktop.

What Learn states, in our words:

- A query is split into subqueries (one per `SUM`, `MIN`, `MAX`, `COUNT`), and each one is
  checked on its own: one subquery may be answered by an aggregation table while another reads
  the detail table. Learn notes that the query plan does not always split so.
- **Relationship-based**: the aggregation table and the detail table are both related to the
  dimension tables the query groups by. A dimension column answers when it is at or above the
  aggregation's grain (a column of a table the aggregation table reaches, not of a table below
  it). The relationships must be regular: many-side and one-side Import with Import or Dual,
  DirectQuery with DirectQuery or Dual, Dual with Dual (cross-source relationships are regular
  only between Import tables; many-to-many are always limited). A grouping on an inactive
  relationship (`USERELATIONSHIP`) is not answered.
- **GroupBy-based**: without relationships, the aggregation table's Group by columns map the
  detail columns; a query grouping only by mapped columns is answered. The Group by entries are
  then mandatory.
- **Functions**: `SUM`, `MIN`, `MAX` and `COUNT` of a mapped detail column; `COUNTROWS` of the
  detail table with a Count table rows column; `AVERAGE` as Sum over Count when both are mapped;
  `DISTINCTCOUNT` of a column a Group by entry maps.
- **Precedence**: the aggregation table of higher precedence is tried first; what it cannot
  answer may go to the next one; what none answers reads the detail table. Learn names no rule
  for ties.
- **Row-level security**: roles should filter both the aggregation table and the detail table; a
  role filtering only the detail table gets no hits.

BIcraft (`crates/engine/src/preview_user_aggs.rs`) answers a visual's values so, before the
detail table is read:

- each value (a field that is a measure or an implicit aggregation, and the measures and
  aggregations its filters and top N filters test) is taken apart into the aggregates of detail
  tables it is made of, through the measures it refers to (2026-12-23,
  `preview_user_aggs_parts.rs`), and each part is matched with the aggregation tables in
  precedence order (BIcraft's choice on ties: model order);
- a part is `SUM`, `MIN`, `MAX`, `COUNT` or `COUNTA` of a detail column, `COUNTROWS` of the detail
  table, `AVERAGE` (Sum and Count needed) or `DISTINCTCOUNT` (a Group by entry needed); a visual's
  implicit Sum, Min, Max, Count, Average and Count (Distinct) likewise. A count of 0 is blank, as
  DAX's `COUNT` gives no value;
- an aggregation table answers a part when every column the visual groups, sorts (sort-by columns)
  or filters by, and every column or table read by what may change the filters around the part in its
  measure (the other arguments of its `CALCULATE`, the table of an iterator, the `VAR`s of its
  block), is of a table it reaches through active many-to-one regular relationships (and the part's
  detail table reaches it too), or a detail column one of its Group by columns maps. Any other column
  (a slicer, a page, report or visual filter, `ALL` of the detail table) means that table does not
  answer: Learn states no filter rule, and BIcraft treats a filtered column like a grouped one. What
  stands beside a part under an operator, `DIVIDE`, `IF` and the like sets no filter and does not
  matter. `USERELATIONSHIP` and `CROSSFILTER` around a part miss. The aggregation table's own columns,
  grouped or filtered by, miss too: they do not filter the detail table;
- following Learn's subqueries, parts that hit and parts that miss mix in one visual and in one
  measure: with only Sales summarized, `[Sales] - [Cost]` reads its Sales from the aggregation table
  and its Cost from the detail table. A measure also read where the detail table must answer (inside
  an iterator over it, say) keeps its detail expression everywhere in the visual. A GroupBy-based
  answer reads the group columns from the aggregation table, which then no longer filter the detail
  table, so BIcraft takes it only when that table answers every part and nothing else reads the
  detail table (BIcraft's choice);
- a `dax.evaluate` query (2026-12-23) is answered from the aggregation tables when they answer every
  part of it, in its own text and in the measures it names (its `DEFINE MEASURE`s included), and
  nothing else in it reads a detail table; else the whole query reads the detail table (BIcraft's
  choice: Learn's subqueries could mix). Group columns read from the aggregation table keep the names
  the query gives them; a query where the other names could show (`UNION`, `NATURALINNERJOIN`,
  `NAMEOF`, a `DEFINE TABLE`, `[Column]` without its table) misses when it needs them;
- a relationship of the aggregation table whose column maps a detail column must be the detail
  table's own: when that column (the order date) relates the detail table to nothing active there
  (it is related by its ship date), the detail table answers (2026-12-24, BIcraft's choice; a
  column that maps nothing cannot be checked, G670);
- the aggregations a visual's conditional formats, error bars and sort read are matched like its
  values, and each field the visual names is read where its value is (2026-12-24);
- under View as roles an aggregation table answers when each filter of a role that reaches the detail table reaches it too, by
  the keys of the same table, its own key being the Group by of the detail table's, and the filters can be written whole for the
  source ([how](#groups-under-a-role-2026-12-29)); else the visual reads the detail table, as a `dax.evaluate` query does. A server's
  readers are answered from the detail table: the aggregation tables are closed to them ([auth.md](../dev/auth.md)) (2026-12-31);
- while a calculation group has a `noSelectionExpression`, which changes every measure, everything
  reads the detail table (G592).

A hit evaluates a copy of the model whose covered parts read the aggregation table and whose
covered implicit aggregations read hidden measures of it; the values left to the detail table
still go through the DirectQuery path (filters and groups sent to the source). A miss evaluates
the visual as without aggregations, and so does a hit the evaluator cannot answer (a limit it meets over the
aggregation tables and not over the detail table), whose note then says why. The visual's data then carries an `aggregations` note,
`{hit, tables, values: [{value, table} | {value, missed} | {value, parts: [{value, table} |
{value, missed}]}], reasons}`: the aggregation tables that answered, each value's table or why it
missed (part by part when they differ), and why each table could not answer; the
Performance analyzer's query detail (`perf.refresh`, `perf.results`, G149) carries the same
note. Visuals whose values read no detail table get none. A `dax.evaluate` result carries it in
`aggregations`, and in its `detail`. Tests on the fake Snowflake source and an aggregation table
built to hold the detail's sums (`crates/engine/src/preview_user_aggs_tests.rs`), and random models,
queries and visuals over three aggregation tables, compared with the detail table's answers
(`user_defined_aggregations_answer_as_the_detail_table` in `preview_eval_same_tests.rs`).

**Unchecked**: whether Desktop accepts a Dual detail table, and Desktop's answers on these
models, were not observed.

## Power Query: the queries' order and a step's description (2026-12-18)

Sources: the TMDL files of Desktop-saved projects (the model's `PBI_QueryOrder` annotation, see
[tmdl.md](tmdl.md)); Microsoft Learn's Power Query user interface page (a step's Properties holds
its name and a description, shown as the step's tooltip); Power BI Desktop 2.161.851.0 (Store,
French UI), which opened a PBIP and a PBIX BIcraft wrote from a synthetic model and saved the
project after a Move up, a step's and a query's description, Include in report refresh cleared
and Create function (2026-12-18; corpus `crates/engine/tests/desktop/pq_g67.json`).

- **Order.** `PBI_QueryOrder` is a JSON list of every query's name (the tables loaded by M and
  the shared queries and parameters). BIcraft reads it as the editor's order: `query.list`
  gives the queries it lists in its order, then any it does not list in model order. Move up and
  Move down (`query.move`, `query.apply` `order`) move a query among the queries of its query
  group, the queries in no group among themselves; the group's queries take their new order in
  the places they held in the list, so the other groups' queries keep theirs. A model without
  the annotation gets it on the first move.
  Desktop's save after a Move up matched: the query took the place of the query above it in its
  group in the one list, the other queries kept theirs, the editor listed the groups first (each
  followed by its subgroups, then its queries in that order) and the queries in no group last.
- **Group order.** Desktop's save wrote `PBI_QueryGroupOrder` on every query group, the place
  among the siblings from 0 (two top-level groups 0 and 1, a subgroup 0 under its parent), and
  kept a nested group as one `queryGroup Parent\Child` entry. BIcraft numbers a new group the
  same way when it is made (`query_group.add`, `query.set_group` to a new group): after its
  siblings that have a place.
- **Step description.** BIcraft writes a step's description as line comments right above the
  step's name in the query's `let`, one `// text` line per line of the description, indented as
  the name, and reads back the `//` lines that sit directly above a step's name on their own
  lines (a comment after the step before, on its line, is not a description; a block comment
  stops the reading). The rest of the text is kept byte for byte, and a step moved takes its
  description with it.
  Desktop's save matched: a description typed in a step's Properties on two lines was written as
  two `// ` lines right above the step, indented as the step; it read BIcraft's back as one
  description of two lines.
- **Query description.** A query's Properties description was written as the table's
  description (`///` lines in TMDL), as `query.apply {descriptions}` writes it.
- **Not loaded.** A query whose load is off stays a shared expression in Desktop's save, as
  BIcraft writes it. Desktop added `PBI_NavigationStepName = Navigation` and `PBI_ProTooling =
  ["DevMode"]` annotations to the tables it touched; BIcraft neither needs nor writes them.

## Power Query: Create function (2026-12-18)

Sources: Power BI Desktop 2.161.851.0 (Store, French UI): Create function on a synthetic query
`BigSales` that reads the parameter `Threshold`, the project saved after Close & Apply, then
after deleting the sample's last step (2026-12-18; corpus
`crates/engine/tests/desktop/pq_g67.json`, `create_function`).

- **The dialog** listed the parameters the query reads (here one, `Threshold`) and asked the
  function's name.
- **The function** was written as a shared expression `let Source = (Threshold as number) =>
  <the sample's M> in Source` (the parameter typed from its `Type`), not loaded, with the
  expression's `mAttributes` `[ FunctionQueryBinding = "{""exemplarFormulaName"":""BigSales""}" ]`
  (an M record whose text is JSON naming the sample query).
- **Its group.** Desktop made a query group named after the function and moved the sample, the
  parameter and the function into it; the group got the next `PBI_QueryGroupOrder` and the
  function was appended to `PBI_QueryOrder`.
- **It follows its sample.** After the sample's last step was deleted, Desktop's save held the
  function written anew from the sample: `() => let Source = Sales in Source` (no parameter left,
  since the sample no longer read one; its own line breaks and indentation).
- **BIcraft.** `query.create_function {of}` gives that text, binding and group; `query.apply`
  with `function_of` writes the binding, and each later Close & Apply that changes the sample
  writes the function anew (BIcraft lays out the text as `query.create_function` does; the
  tokens match Desktop's). A renamed sample follows into the binding. An edit of the function's
  own text unties it (BIcraft's rule: Desktop's behaviour there was not observed). The binding
  is kept through PBIP and PBIX.
- **Not observed.** Copy and Paste of a query (the clipboard was not reachable in the session).
