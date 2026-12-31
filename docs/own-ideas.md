# BIcraft's own ideas, beyond Power BI

Features Power BI does not have. They are not gaps: [gaps.md](gaps.md) lists only what BIcraft
lacks against Power BI or has not verified. Some started as gaps and keep their old number
(G120, G124, G126) so the code comments that cite them still lead here. Each idea says what is
done and what is left; a finished one moves, whole, to the end of this file.

## Not started

- **Reference date kept in the file** (2026-12-04): a parameter that says which date counts as
  "today", the real date by default or a date the author fixes (a closing date), read by
  measures, relative date filters and slicers, the templates' date shift and the preview, so a
  report shows the same period on every machine. Today only the session's View › As-of date
  (`view.set_as_of`) exists, not saved in the file and unseen by Desktop. To settle first, as a
  black box: how to keep it so Desktop gives the same results (for example an M date parameter
  that measures read instead of `TODAY()`), and what Desktop does with a relative date filter,
  which follows the real clock.
- **Export to slides, in two modes** (2026-12-04): the report in its current state (pages,
  filters, slicers, selections, the bookmark applied, View as) written as a PowerPoint file or a
  DeckCraft document, one slide per page, the active filters in the notes or footer. *Picture
  mode*: each page, or each visual, as an image drawn by BIcraft's renderer. *Native mode*: charts
  as chart objects with their data, tables and matrices as tables, cards and text boxes as text,
  shapes and images as themselves, all editable. Power BI's own export writes pictures and its PowerPoint add-in
  embeds the live page; BIcraft would do it locally from its own engine, with no outside service.
  To settle first: visuals with no slide equivalent (Gantt, maps, custom visuals: drawn as shapes
  or a picture, and said so), the PPTX chart parts from the public Office Open XML specification,
  and whether DeckCraft is reached through its file format or its MCP server.

## Numbered when they were gaps (2026-12-02)

### G124. Clearer M errors (2026-12-02)

- **Status.** Mostly done 2026-12-03 on `feat/g124-m-errors`, and for `model.refresh`, a PBIP
  project's and a PBIX's, on 2026-12-04; BIcraft's own feature. The M error texts themselves stay
  as observed, since M code matches on them
  ([interoperability.md](dev/interoperability.md#power-query-error-messages)).
- **Done.** Around the error, not in it ([mcp.md](dev/mcp.md) "M error context", engine
  `m_error_context.rs`): the query is evaluated at each step from the last back to find the step
  where the error starts; for an error value in a cell, its 0-based row, its column and the value
  the step read there (cut to 60 characters); the step's M and its span (byte range, line,
  column); a suggested fix in BIcraft's own words for a type change over a value that is not a
  number or date, a column renamed or removed upstream (with the closest existing column), a
  missing file or folder, and a key not found in a record or a table. `query.preview {explain}`
  answers `errors: [{column, count, context}]` and, for a failing query, `error: {message,
  context}`; `query.check` gives each `errors` difference a `context`, and with `explain` a
  failing query is a difference of kind `error`; without `explain`, a failing call's message is
  followed by the context as text. The Power Query editor asks for it and shows it under the
  error (the step with a button that shows it, the cell and value, the step's M, the fix; EN and
  FR; the error line a polite live region). Tests: each suggestion kind and the step and row
  location (`m_error_context_tests.rs`), the editor in English and French
  (`pq_editor_ui_tests.rs`). A PBIP project's `model.refresh` failure now appends the same
  context as lines of text after the failing import table's message, one table per failure, found
  only for a table that fails (10 000 rows a step within 15 s); a failure that is not an M error
  (file access without a `data_root`, a connector not allowed) keeps its text and hint
  (`refresh_tests.rs`). A PBIX refresh's failure appends the same context after the failing
  table's message, found where its loader turns the load's error into text (`refresh_pbix_tests.rs`).
  The command framework returns errors as text, so the context is text there, not a field.
- **Left.** The editor's preview still shows an error value as null, with the count and context
  above the grid.
- **Effort.** S for what is left.

### G126. Cache between refreshes (2026-12-02)

- **Status.** Mostly fixed 2026-12-03 for `model.refresh`; BIcraft's own engine behaviour, the
  results unchanged ([formats/data-sources.md](formats/data-sources.md), *Cache between
  refreshes*). An import table whose M, the queries and parameters it references, the
  refresh's options and every local file or folder it read (size and modification time, taken
  before reading) did not change keeps its rows and is listed in `reused`; a query that read a
  connector or the clock, or a missing source, always runs; `full: true` (CLI `--full`, MCP
  `refresh_model {full}`, the `full` box of Refresh's form) runs every query. A project keeps
  the entries in its data snapshot (they last across sessions); a PBIX in the session and, since 2026-12-31, in this user's cache folder
  (`view.kept`, kind `refreshes`; `crates/engine/src/refresh_kept.rs`), so that a report opened again refreshes only the
  tables whose files changed, also after a save of the report alone; a
  refresh where every table is reused does not write the file. Measured (indicative): a project over a 1 M-row CSV file (18 MB, four columns), release build of `bicraft-cli run`, this Windows laptop: a full refresh 1.32 to 1.49 s, a refresh with nothing changed 0.10 s (the stamps checked, the snapshot read, not written; 3 and 4 runs).
- **Left.** Database sources have no stamp (no cheap, reliable one is used), so they always run, in a refresh and in
  the Power Query editor's preview, whose steps over local files are kept in the session (G221); a save of a PBIX that writes
  the model drops its entries, and Save As does not carry them to the new file, so the next refresh runs every query.
- **Effort.** S for what is left.

### G120. Live M preview (2026-12-02, done 2026-12-31)

- **Done.** While the Power Query editor's formula bar is edited, the preview follows the text as typed
  (`crates/ui/src/pq_live.rs`, [interface.md](dev/interface.md#power-query-editor)): 400 ms after the last change, the
  query with that formula (`query.edit_step`, which changes nothing) and its first rows (`query.preview`), the steps
  before it read from the tables the session keeps. A newer text stops what is being read. The rows shown stay until
  the new ones arrive; a formula that does not parse, or fails, says why under the bar. The query changes with Apply
  formula only. Tests: `crates/ui/src/tests/pq_live_ui_tests.rs`.
- **On purpose.** A query that reads a connector is not run as it is typed: each pause would ask a database or a
  service, some of which bill each question. The line under the bar says to apply the formula.
